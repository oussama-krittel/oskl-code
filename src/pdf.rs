//! PDF files, drawn by macOS (`pdf_mac.rs`), or by the app itself elsewhere (`pdf_other.rs`). Only the pages on screen are drawn, at the
//! size they're shown; pages scrolled away are let go, so a long PDF costs a few pages.

use crate::theme;
use crate::ui::px;
use gpui::prelude::*;
use gpui::{Bounds, Context, ListAlignment, ListOffset, ListState, Pixels, RenderImage, Task, Window, div, img, list};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(not(target_os = "macos"))]
use crate::pdf_other::Doc;
#[cfg(target_os = "macos")]
use crate::pdf_mac::Doc;

/// The widest a page is drawn (pixels): sharp enough, and a page stays a few MB.
const MAX_PX: f32 = 1800.;
/// Pages kept drawn besides the ones on screen.
const KEEP: usize = 1;

pub struct PdfView {
    pub path: PathBuf,
    doc: Option<Arc<Mutex<Doc>>>,
    /// Each page's size in points (turned as it's shown).
    sizes: Vec<(f32, f32)>,
    pub error: Option<String>,
    list: ListState,
    /// Drawn pages: (pixel width, picture).
    drawn: HashMap<usize, (u32, Arc<RenderImage>)>,
    drawing: HashSet<usize>,
    /// Pages to let go of (the GPU's copy is freed when next drawn).
    dropped: Vec<Arc<RenderImage>>,
    /// Pages laid out in the last frame.
    on_screen: Rc<std::cell::RefCell<Vec<usize>>>,
    pub zoom: f32,
    /// The zoom pages are drawn for (it follows the zoom once a pinch pauses).
    sharp_zoom: f32,
    settle: Option<Task<()>>,
    /// Scrolled sideways, when a page is wider than the view, and which way this gesture goes.
    hx: f32,
    sideways: Option<bool>,
    last_scroll: Option<std::time::Instant>,
    pub area: Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// Nothing but the pages (full screen), each as tall as the screen; and the zoom and place before it.
    bare: bool,
    before: Option<(f32, usize, f32, f32)>,
    width: f32,
    tall: f32,
    scale: f32,
    /// The text, read by PDFKit on the first press (selecting, copying).
    text: Option<crate::pdf_text::PdfText>,
    /// What's selected, where the press started, and whether it's being dragged.
    picked: Option<crate::pdf_text::Picked>,
    press: Option<crate::pdf_text::Spot>,
    dragging: bool,
    /// Where each page on screen was last drawn (to find the place under the pointer).
    boxes: Rc<std::cell::RefCell<HashMap<usize, Bounds<Pixels>>>>,
}

impl PdfView {
    pub fn new(path: PathBuf, cx: &mut Context<Self>) -> PdfView {
        let mut v = PdfView {
            path,
            doc: None,
            sizes: Vec::new(),
            error: None,
            list: ListState::new(0, ListAlignment::Top, gpui::px(1000.)),
            drawn: HashMap::new(),
            drawing: HashSet::new(),
            dropped: Vec::new(),
            on_screen: Default::default(),
            zoom: 1.,
            sharp_zoom: 1.,
            settle: None,
            hx: 0.,
            sideways: None,
            last_scroll: None,
            area: Default::default(),
            bare: false,
            before: None,
            width: 0.,
            tall: 0.,
            scale: 2.,
            text: None,
            picked: None,
            press: None,
            dragging: false,
            boxes: Default::default(),
        };
        v.reload(cx);
        v
    }

    /// Opens the file again (it changed).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        match Doc::open(&self.path) {
            Ok((doc, sizes)) => {
                self.doc = Some(Arc::new(Mutex::new(doc)));
                self.sizes = sizes;
                self.error = None;
            }
            Err(e) => {
                self.doc = None;
                self.sizes.clear();
                self.error = Some(e);
            }
        }
        self.dropped.extend(self.drawn.drain().map(|(_, (_, i))| i));
        (self.text, self.picked, self.press) = (None, None, None);
        self.list.reset(self.sizes.len());
        cx.notify();
    }

    #[cfg(test)]
    pub fn pages(&self) -> usize {
        self.sizes.len()
    }

    /// The selected text (⌘C).
    pub fn selected_text(&self) -> String {
        self.picked.as_ref().map(|p| p.text.clone()).unwrap_or_default()
    }

    /// ⌘A: the whole document.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.text_reader() {
            self.picked = t.everything();
        }
        cx.notify();
    }

    fn text_reader(&mut self) -> Option<&crate::pdf_text::PdfText> {
        if self.text.is_none() && self.error.is_none() {
            self.text = crate::pdf_text::PdfText::open(&self.path);
        }
        self.text.as_ref()
    }

    /// The page and the place on it under `pos` (fractions of the page). Off the pages (while
    /// dragging): the nearest page, at its edge.
    fn spot(&self, pos: gpui::Point<Pixels>, nearest: bool) -> Option<crate::pdf_text::Spot> {
        let boxes = self.boxes.borrow();
        let frac = |n: usize, b: &Bounds<Pixels>| (n, ((pos.x - b.left()) / b.size.width).clamp(0., 1.), ((pos.y - b.top()) / b.size.height).clamp(0., 1.));
        if let Some((n, b)) = boxes.iter().find(|(_, b)| b.contains(&pos)) {
            return Some(frac(*n, b));
        }
        if !nearest {
            return None;
        }
        let dist = |b: &Bounds<Pixels>| if pos.y < b.top() { b.top() - pos.y } else if pos.y > b.bottom() { pos.y - b.bottom() } else { gpui::px(0.) };
        boxes.iter().min_by(|a, b| dist(a.1).partial_cmp(&dist(b.1)).unwrap_or(std::cmp::Ordering::Equal)).map(|(n, b)| frac(*n, b))
    }

    /// A press on a page: starts a selection there; twice selects the word, three times the
    /// line; with shift, the selection reaches here.
    fn press(&mut self, ev: &gpui::MouseDownEvent, cx: &mut Context<Self>) {
        let Some(at) = self.spot(ev.position, false) else {
            self.picked = None;
            return cx.notify();
        };
        let anchor = self.press;
        let Some(t) = self.text_reader() else { return };
        self.picked = match ev.click_count {
            1 if ev.modifiers.shift && anchor.is_some() => anchor.and_then(|a| t.between(a, at)),
            1 => None,
            2 => t.around(at, false),
            _ => t.around(at, true),
        };
        if ev.click_count == 1 && !(ev.modifiers.shift && anchor.is_some()) {
            self.press = Some(at);
        }
        self.dragging = ev.click_count == 1;
        cx.notify();
    }

    fn drag(&mut self, ev: &gpui::MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.dragging || !ev.dragging() {
            return;
        }
        let (Some(a), Some(b)) = (self.press, self.spot(ev.position, true)) else { return };
        let picked = self.text.as_ref().and_then(|t| t.between(a, b));
        self.picked = picked;
        cx.notify();
    }

    /// Zooms `by` times from the fitted size (half to five times), the place at `at` staying there;
    /// sharp once it pauses.
    pub fn zoom_at(&mut self, at: gpui::Point<Pixels>, by: f32, cx: &mut Context<Self>) {
        let (old, area) = (self.zoom, self.area.get());
        let new = (old * by).clamp(0.5, 5.);
        if (new - old).abs() > 1e-4 && !self.sizes.is_empty() {
            let k = new / old;
            let x = f32::from(at.x - area.center().x);
            let to = crate::pinch::stay(self.list.logical_scroll_top(), f32::from(at.y - area.top()), self.sizes.len(), k, |n| self.room(n, old), |n| self.room(n, new));
            self.zoom = new;
            let most = self.wide() / 2.;
            self.hx = ((x + self.hx) * k - x).clamp(-most, most);
            self.list.reset(self.sizes.len());
            self.list.scroll_to(to);
            self.settle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                this.update(cx, |v, cx| {
                    v.sharp_zoom = v.zoom;
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    /// The room page `n` takes in the list at a zoom, and the empty part of it over the page.
    fn room(&self, n: usize, zoom: f32) -> (f32, f32) {
        let h = self.shown(n, zoom).1;
        if self.bare {
            let tall = f32::from(self.area.get().size.height).max(h);
            return (tall, (tall - h) / 2.);
        }
        let over = px(8.) / gpui::px(1.);
        (h + 2. * over, over)
    }

    /// The most the pages can be scrolled sideways.
    fn wide(&self) -> f32 {
        let widest = (0..self.sizes.len()).map(|n| self.shown(n, self.zoom).0).fold(0f32, f32::max);
        (widest + if self.bare { 0. } else { 32. } - f32::from(self.area.get().size.width)).max(0.)
    }

    /// Scrolling sideways, when a page is wider than the view. (Up and down is the list's.)
    fn scroll(&mut self, ev: &gpui::ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(window.line_height());
        let (mut dx, mut dy) = (f32::from(d.x), f32::from(d.y));
        // (A mouse's wheel goes sideways with Shift. macOS turns it itself.)
        if ev.modifiers.shift && dx == 0. {
            (dx, dy) = (dy, 0.);
        }
        // Each gesture goes one way, the way it starts.
        let paused = self.last_scroll.is_none_or(|t| t.elapsed() > Duration::from_millis(150));
        self.last_scroll = Some(std::time::Instant::now());
        if matches!(ev.touch_phase, gpui::TouchPhase::Started) || paused {
            self.sideways = None;
        }
        let most = self.wide() / 2.;
        if *self.sideways.get_or_insert(dx.abs() > dy.abs()) {
            cx.stop_propagation();
            let hx = (self.hx - dx).clamp(-most, most);
            if hx != self.hx {
                self.hx = hx;
                cx.notify();
            }
        }
    }

    /// The page being read: the next one when the first on screen is mostly scrolled away.
    pub fn current(&self) -> usize {
        let top = self.list.logical_scroll_top();
        let past = top.offset_in_item / gpui::px(1.) > self.shown(top.item_ix, self.zoom).1 * 0.6;
        (top.item_ix + past as usize).min(self.sizes.len().saturating_sub(1))
    }

    /// Full screen: the page being read, whole, whatever the zoom was. And back: as it was, at the
    /// page got to.
    pub fn set_bare(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.bare {
            return;
        }
        let at = self.current();
        let top = self.list.logical_scroll_top();
        // (Measured before anything changes.)
        let mut to = ListOffset { item_ix: at, offset_in_item: gpui::px(0.) };
        if on {
            // (Where on its page, as a part of it: the view may be another size on the way back.)
            self.before = Some((self.zoom, top.item_ix, top.offset_in_item / gpui::px(1.) / self.shown(top.item_ix, self.zoom).1.max(1.), self.hx));
            (self.zoom, self.bare, self.hx) = (1., true, 0.);
        } else if let Some((zoom, page, part, hx)) = self.before.take() {
            (self.zoom, self.bare, self.hx) = (zoom, false, hx);
            // The same page: the same place on it.
            if page == at || page + 1 == at && part > 0.6 {
                to = ListOffset { item_ix: page, offset_in_item: gpui::px(part * self.shown(page, zoom).1) };
            }
        }
        self.sharp_zoom = self.zoom;
        self.list.reset(self.sizes.len());
        self.list.scroll_to(to);
        cx.notify();
    }

    /// Keys that move through the pages. True when it was one.
    pub fn key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let m = &ev.keystroke.modifiers;
        if m.platform || m.control || m.alt || self.sizes.is_empty() {
            return false;
        }
        let at = self.list.logical_scroll_top().item_ix;
        let screen = self.area.get().size.height * 0.9;
        let go = |v: &mut Self, n: usize| v.list.scroll_to(ListOffset { item_ix: n.min(v.sizes.len() - 1), offset_in_item: gpui::px(0.) });
        match ev.keystroke.key.as_str() {
            // Whole pages, one after another.
            "down" | "pagedown" | "space" | "enter" if self.bare && !m.shift => go(self, at + 1),
            "up" | "pageup" | "space" | "backspace" if self.bare => go(self, at.saturating_sub(1)),
            "right" => go(self, at + 1),
            "left" => go(self, at.saturating_sub(1)),
            "home" => go(self, 0),
            "end" => go(self, usize::MAX),
            "down" => self.list.scroll_by(gpui::px(60.)),
            "up" => self.list.scroll_by(gpui::px(-60.)),
            "space" if m.shift => self.list.scroll_by(-screen),
            "pageup" => self.list.scroll_by(-screen),
            "pagedown" | "space" => self.list.scroll_by(screen),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Pages are another size now (`was`: how tall the first on screen was): the same place stays.
    fn relayout(&mut self, was: f32) {
        let top = self.list.logical_scroll_top();
        let now = self.shown(top.item_ix, self.zoom).1;
        self.list.reset(self.sizes.len());
        self.list.scroll_to(ListOffset { item_ix: top.item_ix, offset_in_item: if self.bare || was <= 0. { gpui::px(0.) } else { top.offset_in_item * (now / was) } });
    }

    /// How tall the first page on screen is.
    fn first_tall(&self) -> f32 {
        self.shown(self.list.logical_scroll_top().item_ix, self.zoom).1
    }

    /// Draws page `n` off the main thread, at the width it's shown (on this screen's pixels).
    fn draw(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        let px_w = (self.shown(n, self.sharp_zoom).0 * self.scale).min(MAX_PX).round() as u32;
        if self.drawing.contains(&n) || self.drawn.get(&n).is_some_and(|(w, _)| (*w as f32 - px_w as f32).abs() < 4.) {
            return;
        }
        self.drawing.insert(n);
        let work = cx.background_executor().spawn(async move { doc.lock().ok()?.draw(n, px_w) });
        cx.spawn(async move |this, cx| {
            let page = work.await;
            this.update(cx, |v, cx| {
                v.drawing.remove(&n);
                if let Some((w, h, data)) = page
                    && let Some(buf) = image::RgbaImage::from_raw(w, h, data)
                {
                    let pic = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
                    if let Some((_, old)) = v.drawn.insert(n, (w, pic)) {
                        v.dropped.push(old);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// How big page `n` is shown, at a zoom: as wide as the view leaves; in full screen, whole.
    fn shown(&self, n: usize, zoom: f32) -> (f32, f32) {
        let (pw, ph) = self.sizes.get(n).copied().unwrap_or((612., 792.));
        let w = if self.bare {
            let area = self.area.get().size;
            ((area.height / gpui::px(1.)) * pw / ph).min(area.width / gpui::px(1.)).max(200.)
        } else {
            (self.width - 48.).clamp(200., 900.)
        } * zoom;
        (w, w * ph / pw)
    }

    fn render_page(&mut self, n: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.on_screen.borrow_mut().push(n);
        let (w, h) = self.shown(n, self.zoom);
        if self.drawn.get(&n).is_none_or(|(dw, _)| (*dw as f32 - (self.shown(n, self.sharp_zoom).0 * self.scale).min(MAX_PX)).abs() >= 4.) {
            self.draw(n, cx);
        }
        let pic = self.drawn.get(&n).map(|(_, p)| p.clone());
        let boxes = self.boxes.clone();
        // The selected text on this page, highlighted as in Preview.
        let marks: Vec<[f32; 4]> = self.picked.as_ref().and_then(|p| p.boxes.get(&n).cloned()).unwrap_or_default();
        div()
            .w_full()
            .flex()
            .justify_center()
            .when(!self.bare, |d| d.py(px(8.)))
            .when(self.bare, |d| d.items_center().min_h(self.area.get().size.height))
            .child(
                div()
                    .debug_selector(move || format!("pdf-page-{n}"))
                    .relative()
                    .left(gpui::px(-self.hx))
                    .w(gpui::px(w))
                    .h(gpui::px(h))
                    .flex_none()
                    .bg(theme::c(0xffffff))
                    .shadow_md()
                    .cursor_text()
                    .child(gpui::canvas(move |b, _, _| { boxes.borrow_mut().insert(n, b); }, |_, _, _, _| {}).absolute().size_full())
                    .children(pic.map(|p| img(p).size_full()))
                    .children(marks.into_iter().map(move |[l, t, r, b]| {
                        div().absolute().left(gpui::px(l * w)).top(gpui::px(t * h)).w(gpui::px((r - l) * w)).h(gpui::px((b - t) * h)).bg(theme::c(0x3390ff).opacity(0.35))
                    })),
            )
            .into_any_element()
    }
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Pages scrolled far away are let go of (their memory, and the GPU's copy).
        let seen: Vec<usize> = std::mem::take(&mut *self.on_screen.borrow_mut());
        if let (Some(lo), Some(hi)) = (seen.iter().min(), seen.iter().max()) {
            let (lo, hi) = (lo.saturating_sub(KEEP), hi + KEEP);
            let far: Vec<usize> = self.drawn.keys().copied().filter(|n| *n < lo || *n > hi).collect();
            for n in far {
                if let Some((_, p)) = self.drawn.remove(&n) {
                    self.dropped.push(p);
                }
            }
        }
        for p in self.dropped.drain(..) {
            window.drop_image(p).ok();
        }
        self.scale = window.scale_factor();
        let width = self.area.get().size.width / gpui::px(1.);
        let tall = self.area.get().size.height / gpui::px(1.);
        if ((width - self.width).abs() > 1. || self.bare && (tall - self.tall).abs() > 1.) && width > 0. {
            let was = if self.width > 0. { self.first_tall() } else { 0. };
            self.width = width;
            self.relayout(was);
        }
        self.tall = tall;
        let most = self.wide() / 2.;
        self.hx = self.hx.clamp(-most, most);
        if let Some(e) = &self.error {
            return div().size_full().flex().items_center().justify_center().text_color(theme::fg_dim()).child(format!("Can't show this PDF: {e}."));
        }
        let (area, me) = (self.area.clone(), cx.entity().downgrade());
        let first = self.list.logical_scroll_top().item_ix + 1;
        // Pages drawn this frame put their places back.
        self.boxes.borrow_mut().clear();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::c(0x3a3d41))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|v, ev: &gpui::MouseDownEvent, _, cx| v.press(ev, cx)))
            .on_mouse_move(cx.listener(|v, ev: &gpui::MouseMoveEvent, _, cx| v.drag(ev, cx)))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|v, _, _, _| v.dragging = false))
            .child(
                div()
                    .debug_selector(|| "pdf".into())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        gpui::canvas(
                            move |b, window, _| {
                                if area.get() != b {
                                    area.set(b);
                                    window.refresh();
                                }
                                b
                            },
                            move |_, b, window, _| {
                                window.on_mouse_event(move |ev: &gpui::ScrollEvent, phase, window, cx| {
                                    if phase == gpui::DispatchPhase::Capture && b.contains(&ev.position) {
                                        me.update(cx, |v, cx| v.scroll(ev, window, cx)).ok();
                                    }
                                });
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .child(list(self.list.clone(), cx.processor(|v: &mut PdfView, ix: usize, _, cx| v.render_page(ix, cx))).size_full()),
            )
            .children((!self.bare).then(|| {
                div()
                    .flex_none()
                    .h(px(24.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .border_t_1()
                    .border_color(theme::border())
                    .bg(theme::bg_editor())
                    .text_size(px(11.))
                    .text_color(theme::fg_dim())
                    .child(format!("Page {} of {}", first.min(self.sizes.len()), self.sizes.len()))
                    .children(crate::ui::zoom_label(self.zoom).map(|l| l.on_click(cx.listener(|v, _, _, cx| v.zoom_at(v.area.get().center(), 1. / v.zoom, cx)))))
            }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pages_are_drawn_at_the_width_asked() {
        // A one-page PDF, written by hand.
        let pdf = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R>>endobj\n4 0 obj<</Length 26>>stream\n0 0 1 rg 0 0 100 100 re f\nendstream endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";
        let p = std::env::temp_dir().join(format!("oskl-{}.pdf", std::process::id()));
        std::fs::write(&p, pdf).unwrap();
        let (doc, sizes) = super::Doc::open(&p).unwrap();
        assert_eq!(sizes, [(200., 100.)]);
        let (w, h, data) = doc.draw(0, 400).unwrap();
        assert_eq!((w, h), (400, 200));
        // BGRA: the left half is blue, the right half white.
        let px = |x: usize, y: usize| &data[(y * 400 + x) * 4..(y * 400 + x) * 4 + 4];
        assert_eq!(px(50, 100), [255, 0, 0, 255]);
        assert_eq!(px(350, 100), [255, 255, 255, 255]);
        std::fs::remove_file(p).ok();
    }
}
