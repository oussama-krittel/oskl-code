//! Shows pages: read down one after another, or one at a time (a presentation). Only the ones on
//! screen are drawn, and the pictures of the others are let go of.

use super::{Cmd, Item, Order, Page, Pages, Paint, Shape};
use crate::theme;
use crate::ui::px;
use gpui::prelude::*;
use gpui::{AnyElement, Bounds, Context, KeyDownEvent, ListAlignment, ListOffset, ListState, Pixels, StyledText, Window, div, img, list, point};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// Room around a page.
const GAP: f32 = 16.;

pub struct PagesView {
    pages: Pages,
    error: Option<String>,
    list: ListState,
    pub zoom: f32,
    /// One page at a time, filling the view.
    single: bool,
    at: usize,
    /// Nothing but the page (full screen).
    bare: bool,
    /// Scrolled sideways, when a page is wider than the view.
    hx: f32,
    sideways: Option<bool>,
    last_scroll: Option<std::time::Instant>,
    /// Pictures drawn in the last frame, and the ones decoded (let go once off screen).
    seen: Rc<std::cell::RefCell<HashSet<PathBuf>>>,
    loaded: HashSet<PathBuf>,
    /// Every piece of text by its place in the reading order: (page, item).
    index: Vec<(Order, u32, u32)>,
    pub sel: crate::sel::Selection,
    pub area: Rc<std::cell::Cell<Bounds<Pixels>>>,
}

fn index(pages: &Pages) -> Vec<(Order, u32, u32)> {
    let mut out: Vec<_> = pages.pages.iter().enumerate().flat_map(|(p, page)| page.items.iter().enumerate().filter_map(move |(i, it)| if let Item::Text(t) = it { Some((t.order?, p as u32, i as u32)) } else { None })).collect();
    out.sort_unstable();
    out
}

impl PagesView {
    pub fn new(result: Result<Pages, String>) -> PagesView {
        let (pages, error) = match result {
            Ok(p) => (p, None),
            Err(e) => (Pages::default(), Some(e)),
        };
        PagesView {
            error,
            list: ListState::new(pages.pages.len(), ListAlignment::Top, gpui::px(1200.)),
            zoom: 1.,
            single: false,
            at: 0,
            bare: false,
            hx: 0.,
            sideways: None,
            last_scroll: None,
            seen: Default::default(),
            loaded: Default::default(),
            index: index(&pages),
            pages,
            sel: Default::default(),
            area: Default::default(),
        }
    }

    /// The file changed: shown again, at the same place.
    pub fn replace(&mut self, result: Result<Pages, String>, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top();
        let (pages, error) = match result {
            Ok(p) => (p, None),
            Err(e) => (Pages::default(), Some(e)),
        };
        self.list.reset(pages.pages.len());
        self.index = index(&pages);
        self.pages = pages;
        self.error = error;
        self.at = self.at.min(self.pages.pages.len().saturating_sub(1));
        self.sel.clear();
        self.list.scroll_to(top);
        cx.notify();
    }

    pub fn len(&self) -> usize {
        self.pages.pages.len()
    }

    pub fn is_slides(&self) -> bool {
        self.pages.slides
    }

    /// The page at the top (or the one shown).
    pub fn current(&self) -> usize {
        if self.single {
            return self.at;
        }
        let top = self.list.logical_scroll_top();
        // Mostly scrolled away: the next one is the one being read.
        let past = self.pages.pages.get(top.item_ix).is_some_and(|p| top.offset_in_item / gpui::px(1.) > p.h * self.scale(p) * 0.6);
        (top.item_ix + past as usize).min(self.len().saturating_sub(1))
    }

    pub fn show(&mut self, page: usize, cx: &mut Context<Self>) {
        self.at = page.min(self.len().saturating_sub(1));
        self.list.scroll_to(ListOffset { item_ix: self.at, offset_in_item: gpui::px(0.) });
        cx.notify();
    }

    /// One page at a time, or all of them one after another.
    pub fn set_single(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.single != on {
            self.at = self.current();
            self.single = on;
            self.zoom = 1.;
            self.hx = 0.;
            self.list.reset(self.len());
            self.show(self.at, cx);
        }
    }

    pub fn set_bare(&mut self, on: bool, cx: &mut Context<Self>) {
        self.bare = on;
        let at = self.current();
        self.list.reset(self.len());
        self.show(at, cx);
    }

    pub fn is_single(&self) -> bool {
        self.single
    }

    pub fn pinch(&mut self, magnify: f32, cx: &mut Context<Self>) {
        let old = self.zoom;
        self.zoom = (old * (1. + magnify)).clamp(if self.single { 1. } else { 0.5 }, 4.);
        let top = self.list.logical_scroll_top();
        self.list.reset(self.len());
        self.list.scroll_to(ListOffset { item_ix: top.item_ix, offset_in_item: top.offset_in_item * (self.zoom / old) });
        cx.notify();
    }

    /// Points to pixels on screen: the page fits the view, at the zoom.
    fn scale(&self, p: &Page) -> f32 {
        let area = self.area.get().size;
        let (w, h) = (area.width / gpui::px(1.), area.height / gpui::px(1.));
        if w <= 0. || p.w <= 0. || p.h <= 0. {
            return 1.;
        }
        let around = if self.bare { 0. } else { GAP * 2. };
        let fit = if self.single {
            ((w - around) / p.w).min((h - around) / p.h)
        } else if self.pages.slides {
            ((w - around) / p.w).min((h - around) / p.h).min(1.6)
        } else {
            ((w - around) / p.w).min(if self.bare { 1.8 } else { 1.333 })
        };
        fit.max(0.1) * self.zoom
    }

    /// ⌘A: the whole document (pages scrolled away too).
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let (Some(first), Some(last)) = (self.index.first(), self.index.last()) {
            let len = self.text(last).map_or(0, |t| t.1.len());
            self.sel.select_between(first.0, last.0, len);
        }
        cx.notify();
    }

    fn text(&self, at: &(Order, u32, u32)) -> Option<(Order, &str, &'static str)> {
        match self.pages.pages.get(at.1 as usize)?.items.get(at.2 as usize)? {
            Item::Text(t) => Some((at.0, &t.text, t.join)),
            _ => None,
        }
    }

    /// What ⌘C copies: the selection as it reads, over pages never drawn too.
    pub fn selected_text(&self) -> String {
        let text = self.sel.text_of(self.index.iter().filter_map(|a| self.text(a)));
        text.split('\n').map(str::trim_end).collect::<Vec<_>>().join("\n")
    }

    /// The most the page can be scrolled sideways.
    fn wide(&self) -> f32 {
        let w = self.area.get().size.width / gpui::px(1.);
        let widest = self.pages.pages.iter().map(|p| p.w * self.scale(p)).fold(0f32, f32::max);
        (widest + GAP * 2. - w).max(0.)
    }

    fn scroll(&mut self, ev: &gpui::ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(window.line_height());
        let (dx, dy) = (d.x / gpui::px(1.), d.y / gpui::px(1.));
        let paused = self.last_scroll.is_none_or(|t| t.elapsed() > std::time::Duration::from_millis(150));
        self.last_scroll = Some(std::time::Instant::now());
        if matches!(ev.touch_phase, gpui::TouchPhase::Started) || paused {
            self.sideways = None;
        }
        let fresh = self.sideways.is_none();
        let side = *self.sideways.get_or_insert(dx.abs() > dy.abs());
        if self.single {
            cx.stop_propagation();
            // One swipe (or turn of the wheel), one slide.
            let by = if side { dx } else { dy };
            if fresh && by.abs() > 0.5 {
                self.step(by < 0., cx);
            }
            return;
        }
        if side {
            cx.stop_propagation();
            let hx = (self.hx - dx).clamp(-self.wide() / 2., self.wide() / 2.);
            if hx != self.hx {
                self.hx = hx;
                cx.notify();
            }
        }
    }

    /// The next page, or the one before.
    pub fn step(&mut self, on: bool, cx: &mut Context<Self>) {
        let at = self.current();
        self.show(if on { at + 1 } else { at.saturating_sub(1) }, cx);
    }

    /// Keys that move through the pages. True when it was one.
    pub fn key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let m = &ev.keystroke.modifiers;
        if m.platform || m.control || m.alt || self.len() == 0 {
            return false;
        }
        let paged = self.single || self.pages.slides;
        match ev.keystroke.key.as_str() {
            "right" => self.step(true, cx),
            "left" => self.step(false, cx),
            "down" | "enter" if paged => self.step(true, cx),
            "up" | "backspace" if paged => self.step(false, cx),
            "space" if paged => self.step(!m.shift, cx),
            "pagedown" if paged => self.step(true, cx),
            "pageup" if paged => self.step(false, cx),
            "home" => self.show(0, cx),
            "end" => self.show(self.len() - 1, cx),
            k @ ("down" | "up" | "pagedown" | "pageup" | "space") => {
                let page = self.area.get().size.height * 0.9;
                let by = match k {
                    "down" => gpui::px(60.),
                    "up" => gpui::px(-60.),
                    "pageup" => -page,
                    "space" if m.shift => -page,
                    _ => page,
                };
                self.list.scroll_by(by);
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    fn page(&self, ix: usize) -> AnyElement {
        let Some(p) = self.pages.pages.get(ix) else { return div().into_any_element() };
        let k = self.scale(p);
        let at = |v: f32| gpui::px(v * k);
        let mut out = div().debug_selector(move || format!("page-{ix}")).relative().flex_none().w(at(p.w)).h(at(p.h)).overflow_hidden().bg(theme::c(0xFFFFFF)).text_color(theme::c(0));
        if !self.bare {
            out = out.shadow_sm();
        }
        // Shapes one after another are drawn together.
        let mut shapes: Vec<(f32, f32, Arc<Shape>)> = Vec::new();
        let flush = |shapes: &mut Vec<(f32, f32, Arc<Shape>)>, out: gpui::Div| if shapes.is_empty() { out } else { out.child(draw(std::mem::take(shapes), k)) };
        for item in &p.items {
            if !matches!(item, Item::Shape { .. }) {
                out = flush(&mut shapes, out);
            }
            match item {
                Item::Shape { x, y, shape } => shapes.push((*x, *y, shape.clone())),
                Item::Fill { x, y, w, h, color } => out = out.child(div().absolute().left(at(*x)).top(at(*y)).w(at(*w).max(gpui::px(0.5))).h(at(*h).max(gpui::px(0.5))).bg(theme::c(*color))),
                Item::Image { x, y, w, h, path, crop } => {
                    self.seen.borrow_mut().insert(path.clone());
                    let [l, t, r, b] = *crop;
                    let (fw, fh) = (w / (1. - l - r).max(0.01), h / (1. - t - b).max(0.01));
                    let picture = img(path.clone()).absolute().left(at(-l * fw)).top(at(-t * fh)).w(at(fw)).h(at(fh)).object_fit(gpui::ObjectFit::Fill);
                    out = out.child(div().absolute().left(at(*x)).top(at(*y)).w(at(*w)).h(at(*h)).overflow_hidden().child(picture));
                }
                Item::Text(t) => {
                    let styled = StyledText::new(t.text.clone()).with_runs(
                        t.runs
                            .iter()
                            .map(|r| {
                                let mut r = r.clone();
                                if let Some(u) = &mut r.underline {
                                    u.thickness = (u.thickness * k).max(gpui::px(0.5));
                                }
                                if let Some(s) = &mut r.strikethrough {
                                    s.thickness = (s.thickness * k).max(gpui::px(0.5));
                                }
                                r
                            })
                            .collect(),
                    );
                    let cell = div().absolute().left(at(t.x)).top(at(t.y)).text_size(at(t.size)).line_height(at(t.h)).whitespace_nowrap();
                    out = out.child(match t.order {
                        Some(o) => cell.child(self.sel.styled_piece(o, t.text.clone(), styled).join(t.join)),
                        None => cell.child(styled),
                    });
                }
            }
        }
        flush(&mut shapes, out).into_any_element()
    }

    fn render_item(&mut self, ix: usize, _: &mut Context<Self>) -> AnyElement {
        let last = ix + 1 == self.len();
        div().w_full().pt(gpui::px(GAP)).when(last, |d| d.pb(gpui::px(GAP * 2.))).flex().justify_center().child(div().relative().left(gpui::px(-self.hx)).flex_none().child(self.page(ix))).into_any_element()
    }
}

/// Shapes on a page: their paths, filled and outlined.
fn draw(shapes: Vec<(f32, f32, Arc<Shape>)>, k: f32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            for (x, y, s) in shapes {
                let at = |px: f32, py: f32| b.origin + point(gpui::px((x + px) * k), gpui::px((y + py) * k));
                let build = |mut path: gpui::PathBuilder| {
                    for c in &s.cmds {
                        match *c {
                            Cmd::Move(x, y) => path.move_to(at(x, y)),
                            Cmd::Line(x, y) => path.line_to(at(x, y)),
                            Cmd::Curve([ax, ay, bx, by, x, y]) => path.cubic_bezier_to(at(x, y), at(ax, ay), at(bx, by)),
                            Cmd::Close => path.close(),
                        }
                    }
                    path.build().ok()
                };
                if let Some(fill) = &s.fill
                    && let Some(path) = build(gpui::PathBuilder::fill())
                {
                    match fill {
                        Paint::Solid(c, a) => window.paint_path(path, theme::c(*c).opacity(*a)),
                        Paint::Gradient(stops, angle) => {
                            let stop = |s: &(f32, u32, f32)| gpui::linear_color_stop(theme::c(s.1).opacity(s.2), s.0);
                            if let (Some(a), Some(z)) = (stops.first(), stops.last()) {
                                window.paint_path(path, gpui::linear_gradient(angle + 90., stop(a), stop(z)));
                            }
                        }
                    }
                }
                if let Some((c, w, a, dashed)) = s.stroke {
                    let w = (w * k).max(0.5);
                    let mut pen = gpui::PathBuilder::stroke(gpui::px(w));
                    if dashed {
                        pen = pen.dash_array(&[gpui::px(w * 4.), gpui::px(w * 3.)]);
                    }
                    if let Some(path) = build(pen) {
                        window.paint_path(path, theme::c(c).opacity(a));
                    }
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl Render for PagesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Pictures scrolled off screen are let go of (decoded, they can be big).
        let seen: HashSet<PathBuf> = std::mem::take(&mut *self.seen.borrow_mut());
        for gone in self.loaded.difference(&seen).cloned().collect::<Vec<_>>() {
            crate::preview::release(&gone, window, cx);
            self.loaded.remove(&gone);
        }
        self.loaded.extend(seen);
        self.sel.begin_frame();
        let most = self.wide() / 2.;
        self.hx = self.hx.clamp(-most, most);
        let area = self.area.clone();
        let me = cx.entity().downgrade();
        let count = self.len();
        let body: AnyElement = match &self.error {
            Some(e) => div().size_full().flex().items_center().justify_center().text_color(theme::fg_dim()).child(format!("Can't show this file: {e}.")).into_any_element(),
            None if self.single => div().size_full().flex().items_center().justify_center().overflow_hidden().child(self.page(self.at)).into_any_element(),
            None => list(self.list.clone(), cx.processor(|v: &mut PagesView, ix: usize, _, cx| v.render_item(ix, cx))).size_full().into_any_element(),
        };
        let sel = self.sel.clone();
        let bar = !self.bare && count > 0;
        let back = match (self.bare && (self.single || self.pages.slides), self.pages.slides || self.bare) {
            (true, _) => 0x000000,
            (_, true) => 0x3a3d41,
            _ => 0xE3E4E6,
        };
        div()
            .debug_selector(|| "pages".into())
            // A press starts afresh: the old selection goes (a drag makes a new one).
            .capture_any_mouse_down(move |_, window, _| {
                if sel.has_selection() {
                    sel.clear();
                    window.refresh();
                }
            })
            // In a presentation a click goes on to the next slide.
            .when(self.bare && self.single, |d| d.on_mouse_down(gpui::MouseButton::Left, cx.listener(|v, _, _, cx| v.step(true, cx))))
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .bg(theme::c(back))
                    .child(
                        gpui::canvas(
                            move |b, window, _| {
                                if area.get().size != b.size {
                                    window.refresh();
                                }
                                area.set(b);
                                b
                            },
                            move |_, b, window, _| {
                                let me = me.clone();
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
                    .child(body),
            )
            .when(bar, |d| {
                let name = if self.pages.slides { "Slide" } else { "Page" };
                d.child(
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
                        .child(format!("{name} {} of {count}", self.current() + 1))
                        .when((self.zoom - 1.).abs() > 0.01, |d| d.child(format!("{}%", (self.zoom * 100.).round())))
                        .when(self.pages.slides, |d| {
                            d.child(div().flex_1()).child(
                                crate::ui::link("pages-single", if self.single { "All slides" } else { "One at a time" })
                                    .debug_selector(|| "pages-single".into())
                                    .on_click(cx.listener(|v, _, _, cx| v.set_single(!v.single, cx))),
                            )
                        }),
                )
            })
    }
}

