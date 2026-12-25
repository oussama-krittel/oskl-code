//! Drawing on a note's diagram: shapes added with a click, dragged, resized, joined by pulling an
//! arrow out of a side, copied as shapes and as a picture.

use super::board::{self, Board, End, Form, Shape};
use super::doc::Kind;
use super::page::{Drag, NotePage, Pos, Step};
use super::rich::Rich;
use super::NoteEvent;
use crate::theme;
use crate::ui::{self, px};
use gpui::prelude::*;
use gpui::*;

/// Shapes last copied, and the picture of them that's on the clipboard.
static COPIED: std::sync::Mutex<Option<(u64, Board)>> = std::sync::Mutex::new(None);

/// The middles of a shape's sides, where arrows are pulled from.
fn sides(s: &Shape) -> [(f32, f32); 4] {
    let (cx, cy) = s.center();
    [(cx, s.y), (s.x + s.w, cy), (cx, s.y + s.h), (s.x, cy)]
}

fn dark() -> bool {
    theme::current().is_dark()
}

impl NotePage {
    fn board(&self, b: usize) -> Option<&Board> {
        match &self.doc.blocks.get(b)?.kind {
            Kind::Board(x) => Some(x),
            _ => None,
        }
    }

    fn board_mut(&mut self, b: usize) -> Option<&mut Board> {
        match &mut self.doc.blocks.get_mut(b)?.kind {
            Kind::Board(x) => Some(x),
            _ => None,
        }
    }

    /// The one shape picked or written in.
    pub(super) fn one_shape(&self) -> Option<(usize, u32)> {
        if let Some(id) = self.shape {
            return Some((self.head.b, id));
        }
        match &self.picked {
            Some((b, ids)) if ids.len() == 1 => Some((*b, ids[0])),
            _ => None,
        }
    }

    /// Writes in a shape (or on an arrow), after what's there.
    pub(super) fn write_in(&mut self, b: usize, id: u32, cx: &mut Context<Self>) {
        let Some(x) = self.board(b) else { return };
        let n = x.shape(id).map(|s| s.text.len()).or_else(|| x.arrows.iter().find(|a| a.id == id).map(|a| a.text.len()));
        let Some(n) = n else { return };
        self.shape = Some(id);
        self.picked = None;
        self.head = Pos { b, at: n };
        self.anchor = Pos { b, at: 0 };
        cx.notify();
    }

    /// Done writing in a shape: it's picked.
    pub(super) fn end_shape(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.shape.take() {
            self.picked = Some((self.head.b, vec![id]));
            self.head.at = 0;
            self.anchor = self.head;
            cx.notify();
        }
    }

    /// Out of the diagram.
    pub(super) fn leave_shape(&mut self) {
        if self.shape.take().is_some() || self.picked.take().is_some() {
            self.head.at = 0;
            self.anchor = self.head;
        }
    }

    pub(super) fn remove_picked(&mut self, b: usize, ids: &[u32], cx: &mut Context<Self>) {
        self.step(Step::Other);
        if ids.is_empty() {
            // The diagram itself, when there's nothing on it.
            if self.board(b).is_some_and(|x| x.shapes.is_empty()) {
                self.doc.blocks.remove(b);
                self.doc.fill();
                self.set_cursor(Pos { b: b.min(self.doc.blocks.len() - 1), at: 0 }, false, cx);
                return self.changed(cx);
            }
            return self.unstep();
        }
        if let Some(x) = self.board_mut(b) {
            x.remove(ids);
        }
        self.picked = Some((b, Vec::new()));
        self.changed(cx);
    }

    /// The arrow keys move what's picked; false when nothing is.
    pub(super) fn nudge(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) -> bool {
        let Some((b, ids)) = self.picked.clone() else { return false };
        let start = self.starts(b, &ids);
        if !start.is_empty() {
            self.step(Step::Other);
            if let Some(x) = self.board_mut(b) {
                x.move_by(&start, dx * board::GRID, dy * board::GRID);
            }
            self.changed(cx);
        }
        true
    }

    fn starts(&self, b: usize, ids: &[u32]) -> Vec<(u32, f32, f32)> {
        self.board(b).into_iter().flat_map(|x| &x.shapes).filter(|s| ids.contains(&s.id)).map(|s| (s.id, s.x, s.y)).collect()
    }

    /// Tab: a box like this one after it, joined to it, ready to write in.
    pub(super) fn next_shape(&mut self, b: usize, id: u32, cx: &mut Context<Self>) {
        let Some(s) = self.board(b).and_then(|x| x.shape(id)).cloned() else { return };
        self.step(Step::Other);
        let Some(x) = self.board_mut(b) else { return };
        // To the right of it; under the ones already there.
        let mut at = (s.x + s.w * 1.5 + 64., s.y + s.h / 2.);
        while x.shapes.iter().any(|o| (o.x + o.w / 2. - at.0).abs() < (o.w + s.w) / 2. && (o.y + o.h / 2. - at.1).abs() < (o.h + s.h) / 2. + 8.) {
            at.1 += s.h + 24.;
        }
        let new = x.add(s.form, at.0, at.1, s.color);
        x.join(End::On(id), End::On(new), 0);
        self.write_in(b, new, cx);
        self.changed(cx);
    }

    pub(super) fn add_shape(&mut self, b: usize, form: Form, cx: &mut Context<Self>) {
        let width = self.boards.borrow().get(&b).map_or(640., |(r, k)| r.size.width / gpui::px(1.) / k);
        self.step(Step::Other);
        let color = if form == Form::Text { 0 } else if form == Form::Note { 3 } else { self.color };
        let Some(x) = self.board_mut(b) else { return };
        let (cx_, cy) = x.free_spot(form, width - 24.);
        let id = x.add(form, cx_, cy, color);
        self.write_in(b, id, cx);
        self.changed(cx);
    }

    pub(super) fn double_shapes(&mut self, cx: &mut Context<Self>) {
        let Some((b, ids)) = self.picked.clone().filter(|p| !p.1.is_empty()) else { return };
        self.step(Step::Other);
        let Some(x) = self.board_mut(b) else { return };
        let part = x.part(&ids);
        let new = x.paste(&part, 24., 24.);
        self.picked = Some((b, new));
        self.changed(cx);
    }

    // ------------------------------------------------------------ copy and paste

    fn picture(part: &Board, cx: &App) -> Option<Vec<u8>> {
        let (svg, ..) = part.svg(dark(), if cfg!(target_os = "macos") { "Helvetica Neue, Helvetica, Arial, sans-serif" } else { theme::UI_FONT });
        Self::png_of(&crate::assets::drawable(svg), 1., cx)
    }

    /// A drawing as a picture, `scale` times its size.
    pub(super) fn png_of(svg: &str, scale: f32, cx: &App) -> Option<Vec<u8>> {
        let drawn = cx.svg_renderer().render_single_frame(svg.as_bytes(), scale).ok()?;
        let size = drawn.size(0);
        let mut px = drawn.as_bytes(0)?.to_vec();
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        let img = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, px)?;
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).ok()?;
        Some(out.into_inner())
    }

    /// The picked shapes (all, with none picked), as shapes for here and as a picture for elsewhere.
    pub(super) fn copy_shapes(&mut self, b: usize, ids: &[u32], cx: &mut Context<Self>) -> bool {
        let Some(x) = self.board(b) else { return false };
        let part = if ids.is_empty() { x.clone() } else { x.part(ids) };
        if part.shapes.is_empty() {
            return false;
        }
        let Some(png) = Self::picture(&part, cx) else { return false };
        let image = Image::from_bytes(ImageFormat::Png, png);
        *COPIED.lock().unwrap_or_else(|e| e.into_inner()) = Some((image.id, part));
        cx.write_to_clipboard(ClipboardItem::new_image(&image));
        true
    }

    /// The clipboard's picture is of shapes copied here: puts the shapes. In a line of text, a
    /// diagram of its own.
    pub(super) fn paste_shapes(&mut self, picture: u64, cx: &mut Context<Self>) -> bool {
        let Some((_, part)) = COPIED.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|c| c.0 == picture) else { return false };
        let on_board = self.picked.as_ref().map(|p| p.0).or(self.shape.map(|_| self.head.b));
        let b = match on_board {
            Some(b) => b,
            None => {
                self.add_board(cx);
                let Some((b, _)) = self.picked.clone() else { return false };
                b
            }
        };
        self.step(Step::Other);
        self.shape = None;
        let Some(x) = self.board_mut(b) else { return false };
        // Beside where they were when they're still there.
        let taken = part.shapes.iter().any(|p| x.shapes.iter().any(|s| (s.x - p.x).abs() < 4. && (s.y - p.y).abs() < 4.));
        let by = if taken { 24. } else { 0. };
        let new = x.paste(&part, by, by);
        let moved = x.part(&new);
        // Pasted again, a step further.
        if let Some(c) = COPIED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            c.1 = moved;
        }
        self.picked = Some((b, new));
        self.changed(cx);
        true
    }

    fn save_picture(&mut self, b: usize, cx: &mut Context<Self>) {
        let Some(x) = self.board(b).filter(|x| !x.shapes.is_empty()) else { return };
        let Some(png) = Self::picture(x, cx) else { return };
        self.save_png(png, cx);
    }

    /// Asks where, and saves a picture there.
    pub(super) fn save_png(&self, png: Vec<u8>, cx: &mut Context<Self>) {
        let dir = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default().join("Downloads");
        let ask = cx.prompt_for_new_path(&dir, Some(&format!("{}.png", self.label())));
        cx.spawn(async move |p, cx| {
            if let Ok(Ok(Some(to))) = ask.await {
                let done = std::fs::write(&to, png);
                p.update(cx, |p, cx| match done {
                    Ok(()) => p.send(NoteEvent::Say(format!("Saved {}", to.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()), false), cx),
                    Err(e) => p.send(NoteEvent::Say(format!("Couldn't save the picture: {e}"), true), cx),
                })
                .ok();
            }
        })
        .detach();
    }

    // ------------------------------------------------------------ the mouse

    /// A place in the window as a place on the diagram.
    fn on_board(&self, b: usize, p: Point<Pixels>) -> (f32, f32) {
        let boards = self.boards.borrow();
        let Some((r, k)) = boards.get(&b) else { return (0., 0.) };
        ((p.x - r.left()) / gpui::px(1.) / k, (p.y - r.top()) / gpui::px(1.) / k)
    }

    /// The side of the shape under the pointer that's grabbed, if it's one.
    fn side_at(&self, b: usize, x: f32, y: f32) -> Option<u32> {
        let (_, over) = self.over.filter(|o| o.0 == b)?;
        let s = self.board(b)?.shape(over?)?;
        sides(s).iter().any(|p| (p.0 - x).hypot(p.1 - y) < 9.).then_some(s.id)
    }

    fn board_down(&mut self, b: usize, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle(cx), cx);
        cx.stop_propagation();
        let (x, y) = self.on_board(b, ev.position);
        let Some(bd) = self.board(b) else { return };
        let hit = bd.hit(x, y);
        // Clicked in the text being written: the cursor goes there.
        if let Some(id) = self.shape.filter(|id| self.head.b == b && hit == Some(*id)) {
            let l = self.layouts.borrow().get(&(b, Some(id))).cloned();
            if let Some(l) = l.filter(|l| l.bounds().contains(&ev.position)) {
                let at = match l.index_for_position(ev.position) {
                    Ok(i) | Err(i) => i,
                };
                return self.set_cursor(Pos { b, at }, ev.modifiers.shift, cx);
            }
        }
        if let Some(id) = self.side_at(b, x, y) {
            self.end_shape(cx);
            self.drag = Some(Drag::Arrow { b, id, at: (x, y) });
            return cx.notify();
        }
        // The corner of the picked one.
        if let Some((_, id)) = self.one_shape().filter(|o| o.0 == b)
            && let Some(s) = self.board(b).and_then(|bd| bd.shape(id))
            && (s.x + s.w + 3. - x).abs() < 9.
            && (s.y + s.h + 3. - y).abs() < 9.
        {
            let start = (s.w, s.h);
            self.end_shape(cx);
            self.drag = Some(Drag::Size { b, id, from: (x, y), start, moved: false });
            return cx.notify();
        }
        let more = ev.modifiers.shift || crate::keybindings::cmd(&ev.modifiers);
        let mut ids = self.picked.clone().filter(|p| p.0 == b).map(|p| p.1).or(self.shape.filter(|_| self.head.b == b).map(|s| vec![s])).unwrap_or_default();
        self.leave_shape();
        self.head = Pos { b, at: 0 };
        self.anchor = self.head;
        match hit {
            Some(id) if ev.click_count > 1 => return self.write_in(b, id, cx),
            Some(id) => {
                if more && ids.contains(&id) {
                    ids.retain(|i| *i != id);
                } else if more {
                    ids.push(id);
                } else if !ids.contains(&id) {
                    ids = vec![id];
                }
                let start = self.starts(b, &ids);
                self.picked = Some((b, ids));
                self.drag = Some(Drag::Shapes { b, from: (x, y), start, moved: false });
            }
            None if ev.click_count > 1 => {
                self.step(Step::Other);
                let color = self.color;
                if let Some(bd) = self.board_mut(b) {
                    let id = bd.add(Form::Box, x, y, color);
                    self.write_in(b, id, cx);
                }
                self.changed(cx);
            }
            None => {
                self.picked = Some((b, if more { ids } else { Vec::new() }));
                self.drag = Some(Drag::Area { b, from: (x, y), at: (x, y) });
            }
        }
        cx.notify();
    }

    pub(super) fn drag_on_board(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(mut d) = self.drag.take() else { return };
        // One undo step for the whole drag, taken once it really moves.
        match &mut d {
            Drag::Shapes { b, from, start, moved } => {
                let (x, y) = self.on_board(*b, p);
                let (dx, dy) = (x - from.0, y - from.1);
                if !start.is_empty() && (*moved || dx.hypot(dy) > 3.) {
                    if !std::mem::replace(moved, true) {
                        self.step(Step::Other);
                    }
                    if let Some(bd) = self.board_mut(*b) {
                        bd.move_by(start, dx, dy);
                    }
                }
            }
            Drag::Size { b, id, from, start, moved } => {
                let (x, y) = self.on_board(*b, p);
                if !std::mem::replace(moved, true) {
                    self.step(Step::Other);
                }
                if let Some(bd) = self.board_mut(*b) {
                    bd.resize(*id, start.0 + x - from.0, start.1 + y - from.1);
                }
            }
            Drag::Arrow { b, id, at } => {
                *at = self.on_board(*b, p);
                let over = self.board(*b).and_then(|bd| bd.shapes.iter().rev().find(|s| s.id != *id && s.holds(at.0, at.1)).map(|s| s.id));
                self.over = Some((*b, over));
            }
            Drag::Area { b, from, at } => {
                *at = self.on_board(*b, p);
                let ids = self.board(*b).map(|bd| bd.inside(*from, *at)).unwrap_or_default();
                self.picked = Some((*b, ids));
            }
            Drag::Height { b, from, start, moved } => {
                let y = self.on_board(*b, p).1;
                if !std::mem::replace(moved, true) {
                    self.step(Step::Other);
                }
                let (h, b) = (*start + y - *from, *b);
                if let Some(bd) = self.board_mut(b) {
                    bd.h = h.max(board::MIN_H);
                    bd.fit();
                }
            }
            Drag::Text | Drag::Block { .. } => {}
        }
        self.drag = Some(d);
        cx.notify();
    }

    pub(super) fn end_on_board(&mut self, d: Drag, _: Point<Pixels>, cx: &mut Context<Self>) {
        match d {
            Drag::Shapes { moved, .. } | Drag::Size { moved, .. } | Drag::Height { moved, .. } if moved => self.changed(cx),
            Drag::Arrow { b, id, at } => {
                let Some(s) = self.board(b).and_then(|x| x.shape(id)).cloned() else { return };
                // Let go where it started: nothing.
                if s.holds(at.0, at.1) || sides(&s).iter().any(|p| (p.0 - at.0).hypot(p.1 - at.1) < 16.) {
                    return;
                }
                self.step(Step::Other);
                let to = self.over.and_then(|o| o.1).filter(|o| *o != id);
                let Some(x) = self.board_mut(b) else { return };
                match to {
                    Some(to) => match x.join(End::On(id), End::On(to), 0) {
                        Some(a) => self.picked = Some((b, vec![a])),
                        None => return self.unstep(),
                    },
                    // On nothing: a new one there, joined.
                    None => {
                        let new = x.add(s.form, at.0, at.1, s.color);
                        x.join(End::On(id), End::On(new), 0);
                        self.write_in(b, new, cx);
                    }
                }
                self.changed(cx);
            }
            _ => {}
        }
        cx.notify();
    }

    // ------------------------------------------------------------ drawing

    /// Around a picked shape: a frame in the theme's color, a little off it, with its corners marked.
    fn frame(s: &Shape, k: f32) -> AnyElement {
        const OFF: f32 = 5.;
        const DOT: f32 = 7.;
        let id = s.id;
        let corner = |right: bool, bottom: bool| {
            div()
                .absolute()
                .map(|d| if right { d.right(gpui::px(-DOT / 2. - 0.75)) } else { d.left(gpui::px(-DOT / 2. - 0.75)) })
                .map(|d| if bottom { d.bottom(gpui::px(-DOT / 2. - 0.75)) } else { d.top(gpui::px(-DOT / 2. - 0.75)) })
                .size(gpui::px(DOT))
                .rounded(gpui::px(2.))
                .bg(theme::bg_editor())
                .border(gpui::px(1.5))
                .border_color(theme::accent())
        };
        div()
            .debug_selector(move || format!("note-picked-{id}"))
            .absolute()
            .left(gpui::px(s.x * k - OFF))
            .top(gpui::px(s.y * k - OFF))
            .w(gpui::px(s.w * k + OFF * 2.))
            .h(gpui::px(s.h * k + OFF * 2.))
            .rounded(gpui::px(3.))
            .border(gpui::px(1.5))
            .border_color(theme::accent())
            .bg(theme::accent().opacity(0.07))
            .children([(false, false), (true, false), (false, true), (true, true)].map(|(r, b)| corner(r, b)))
            .into_any_element()
    }

    fn paint_form(s: &Shape, k: f32, picked: bool) -> impl IntoElement + use<> {
        let line = board::color(s.color, dark());
        let (form, w, h) = (s.form, s.w * k, s.h * k);
        canvas(|_, _, _| {}, move |b, _, window, _| {
            let at = |x: f32, y: f32| b.origin + point(gpui::px(x), gpui::px(y));
            let draw = |window: &mut Window, f: &dyn Fn(&mut PathBuilder), back: bool| {
                if back {
                    let mut p = PathBuilder::fill();
                    f(&mut p);
                    if let Ok(p) = p.build() {
                        window.paint_path(p, line.opacity(0.14));
                    }
                }
                let mut p = PathBuilder::stroke(gpui::px(if picked { 2.2 } else { 1.5 } * k.max(0.7)));
                f(&mut p);
                if let Ok(p) = p.build() {
                    window.paint_path(p, line);
                }
            };
            if form == Form::Diamond {
                draw(window, &|p| {
                    p.move_to(at(w / 2., 0.));
                    p.line_to(at(w, h / 2.));
                    p.line_to(at(w / 2., h));
                    p.line_to(at(0., h / 2.));
                    p.close();
                }, true);
            } else {
                let d = board::LID * k;
                // A half circle's height is about 4/3 of its curve's.
                let c = d * 4. / 3.;
                draw(window, &|p| {
                    p.move_to(at(0., d));
                    p.cubic_bezier_to(at(w, d), at(0., d - c), at(w, d - c));
                    p.line_to(at(w, h - d));
                    p.cubic_bezier_to(at(0., h - d), at(w, h - d + c), at(0., h - d + c));
                    p.close();
                }, true);
                draw(window, &|p| {
                    p.move_to(at(0., d));
                    p.cubic_bezier_to(at(w, d), at(0., d + c), at(w, d + c));
                }, false);
            }
        })
        .absolute()
        .size_full()
        .left_0()
        .top_0()
    }

    fn render_shape(&self, b: usize, s: &Shape, k: f32) -> AnyElement {
        let writing = self.shape == Some(s.id) && self.head.b == b;
        let picked = writing || self.focused && self.picked.as_ref().is_some_and(|p| p.0 == b && p.1.contains(&s.id));
        let target = matches!(self.drag, Some(Drag::Arrow { b: on, .. }) if on == b) && self.over == Some((b, Some(s.id)));
        let line = board::color(s.color, dark());
        let id = s.id;
        let at = |v: f32| gpui::px(v * k);
        let text = Rich::plain(s.text.clone());
        let label = self.styled(b, Some(s.id), &text, |_| HighlightStyle::default(), Vec::new());
        let hollow = matches!(s.form, Form::Diamond | Form::Store);
        div()
            .debug_selector(move || format!("note-shape-{id}"))
            .absolute()
            .left(at(s.x))
            .top(at(s.y))
            .w(at(s.w))
            .h(at(s.h))
            .flex()
            .items_center()
            .justify_center()
            .when(!hollow && s.form != Form::Text, |d| {
                let r = if s.form == Form::Circle { s.w.max(s.h) } else { board::radius(s.form, s.h) };
                d.rounded(at(r)).bg(line.opacity(if s.form == Form::Note { 0.32 } else { 0.14 })).border_color(line).map(|d| if picked { d.border_2() } else { d.border_1() })
            })
            .when(s.form == Form::Text && (picked || s.text.is_empty()), |d| d.rounded(at(4.)).border_1().border_dashed().border_color(if picked { theme::accent() } else { theme::border() }))
            .when(hollow, |d| d.child(Self::paint_form(s, k, picked)))
            .when(target, |d| d.shadow(vec![BoxShadow { color: theme::accent().opacity(0.6), offset: point(gpui::px(0.), gpui::px(0.)), blur_radius: gpui::px(0.), spread_radius: gpui::px(3.), inset: false }]))
            .child(
                div()
                    .max_w(at(s.w - if s.form == Form::Diamond { s.w * 0.3 } else { 14. }))
                    .when(s.form == Form::Store, |d| d.pt(at(board::LID)))
                    .text_size(at(if s.form == Form::Text { 14. } else { 13. }))
                    .line_height(at(18.))
                    .when(!writing, |d| d.text_center())
                    .text_color(theme::fg_bright())
                    .child(label),
            )
            .into_any_element()
    }

    pub(super) fn render_board(&self, ix: usize, x: &Board, cx: &mut Context<Self>) -> AnyElement {
        // Clicked away from, it's only its drawing: the tools and what's picked show while it's in use.
        let active = self.focused && (self.picked.as_ref().is_some_and(|p| p.0 == ix) || self.shape.is_some() && self.head.b == ix);
        let ids: Vec<u32> = self.picked.clone().filter(|p| active && p.0 == ix).map(|p| p.1).or(self.shape.filter(|_| self.head.b == ix).map(|s| vec![s])).unwrap_or_default();
        // Drawn smaller when the page is narrower than what's on it.
        let room = self.scroll_width() - 48. * ui::scale() - 72. * ui::scale() - 2.;
        let k = (room.clamp(200., 780. * ui::scale()) / (x.extent().0 + 8.)).min(ui::scale()).max(0.25);
        let stop = |d: Stateful<Div>| d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        // Over the page above the diagram, so nothing moves when it comes and goes.
        let bar = div()
            .debug_selector(move || format!("board-bar-{ix}"))
            .occlude()
            .absolute()
            .left_0()
            .right_0()
            .bottom_full()
            .mb(px(6.))
            .flex()
            .items_center()
            .gap(px(2.))
            .h(px(34.))
            .px(px(6.))
            .cursor_default()
            .rounded(px(9.))
            .border_1()
            .border_color(theme::border_input())
            .bg(theme::bg_popup())
            .shadow_md()
            .children(Form::ALL.map(|(form, icon, tip)| {
                stop(ui::icon_button(SharedString::from(format!("{icon}-{ix}")), icon)).debug_selector(move || format!("board-{icon}")).tooltip(ui::tooltip(tip)).on_click(cx.listener(move |p, _, w, cx| {
                    w.focus(&p.focus_handle(cx), cx);
                    p.add_shape(ix, form, cx);
                }))
            }))
            .child(div().w(px(6.)))
            .when(active, |d| {
                let one = ids.first().and_then(|id| x.shape(*id).map(|s| s.color).or_else(|| x.arrows.iter().find(|a| a.id == *id).map(|a| a.color)));
                d.children((0..board::COLORS as u8).map(|c| {
                    let on = one.unwrap_or(self.color) == c;
                    let ids = ids.clone();
                    stop(div().id(("board-color", c as usize)).debug_selector(move || format!("board-color-{c}")).flex().items_center().justify_center().size(px(18.)).rounded(px(9.)).border_1().border_color(if on { theme::fg_dim() } else { transparent_black() }).cursor_pointer().child(div().size(px(11.)).rounded(px(6.)).bg(board::color(c, dark())))).on_click(cx.listener(move |p, _, _, cx| {
                        p.color = c;
                        if !ids.is_empty() {
                            p.step(Step::Other);
                            if let Some(bd) = p.board_mut(ix) {
                                bd.shapes.iter_mut().filter(|s| ids.contains(&s.id)).for_each(|s| s.color = c);
                                bd.arrows.iter_mut().filter(|a| ids.contains(&a.id)).for_each(|a| a.color = c);
                            }
                            p.changed(cx);
                        }
                        cx.notify();
                    }))
                }))
            })
            .child(div().flex_1())
            .when(active && !ids.is_empty(), |d| {
                let ids = ids.clone();
                d.child(stop(ui::icon_button(("board-delete", ix), "trash")).debug_selector(|| "board-delete".into()).tooltip(ui::tooltip("Delete (⌫)")).on_click(cx.listener(move |p, _, _, cx| {
                    p.end_shape(cx);
                    p.remove_picked(ix, &ids, cx);
                })))
            })
            .when(!x.shapes.is_empty(), |d| {
                d.child(stop(ui::icon_button(("board-copy", ix), "copy")).debug_selector(|| "board-copy".into()).tooltip(ui::tooltip("Copy as a picture")).on_click(cx.listener(move |p, _, _, cx| {
                    if p.copy_shapes(ix, &[], cx) {
                        p.send(NoteEvent::Say("Copied as a picture".into(), false), cx);
                    }
                })))
                .child(stop(ui::icon_button(("board-save", ix), "download")).tooltip(ui::tooltip("Save as a picture…")).on_click(cx.listener(move |p, _, _, cx| p.save_picture(ix, cx))))
            });

        // Arrows under the shapes, and what the mouse is drawing.
        let mut lines: Vec<((f32, f32), (f32, f32), Hsla, f32)> = x
            .arrows
            .iter()
            .map(|a| {
                let (p, q) = x.line(a);
                // One between two picked shapes goes with them.
                let with = |e: End| matches!(e, End::On(s) if ids.contains(&s));
                let on = ids.contains(&a.id) || with(a.from) && with(a.to);
                (p, q, if on { theme::accent() } else { board::color(a.color, dark()) }, if on { 2.4 } else { 1.6 })
            })
            .collect();
        if let Some(Drag::Arrow { b, id, at }) = &self.drag
            && *b == ix
            && let Some(s) = x.shape(*id)
        {
            let from = sides(s).into_iter().min_by(|p, q| (p.0 - at.0).hypot(p.1 - at.1).total_cmp(&(q.0 - at.0).hypot(q.1 - at.1))).unwrap_or(s.center());
            lines.push((from, *at, theme::accent(), 2.));
        }
        let area = match &self.drag {
            Some(Drag::Area { b, from, at }) if *b == ix => Some((*from, *at)),
            _ => None,
        };
        let boards = self.boards.clone();
        let dots = theme::fg_muted().opacity(0.28);
        let ground = canvas(
            move |b, _, _| _ = boards.borrow_mut().insert(ix, (b, k)),
            move |b, _, window, _| {
                let at = |p: (f32, f32)| b.origin + point(gpui::px(p.0 * k), gpui::px(p.1 * k));
                if active {
                    let step = board::GRID * 3. * k;
                    let (cols, rows) = ((b.size.width / gpui::px(step)) as usize, (b.size.height / gpui::px(step)) as usize);
                    for i in 1..=cols {
                        for j in 1..=rows {
                            window.paint_quad(fill(Bounds::new(b.origin + point(gpui::px(i as f32 * step), gpui::px(j as f32 * step)), size(gpui::px(1.), gpui::px(1.))), dots));
                        }
                    }
                }
                for (p, q, color, w) in &lines {
                    let mut l = PathBuilder::stroke(gpui::px(w * k.max(0.7)));
                    let [l1, l2] = board::head(*p, *q);
                    l.move_to(at(*p));
                    l.line_to(at(*q));
                    l.move_to(at(l1));
                    l.line_to(at(*q));
                    l.line_to(at(l2));
                    if let Ok(l) = l.build() {
                        window.paint_path(l, *color);
                    }
                }
            },
        )
        .absolute()
        .size_full()
        .left_0()
        .top_0();

        // Words on arrows, over the line.
        let words = x.arrows.iter().filter(|a| !a.text.is_empty() || self.shape == Some(a.id) && self.head.b == ix).map(|a| {
            let (p, q) = x.line(a);
            let (mx, my) = ((p.0 + q.0) / 2., (p.1 + q.1) / 2.);
            let t = self.styled(ix, Some(a.id), &Rich::plain(a.text.clone()), |_| HighlightStyle::default(), Vec::new());
            div()
                .absolute()
                .left(gpui::px((mx - 80.) * k))
                .top(gpui::px((my - 10.) * k))
                .w(gpui::px(160. * k))
                .flex()
                .justify_center()
                .text_size(gpui::px(12. * k))
                .line_height(gpui::px(18. * k))
                .child(div().px(gpui::px(4. * k)).min_w(gpui::px(12. * k)).rounded(gpui::px(3.)).bg(theme::bg_editor()).text_color(theme::fg()).child(t))
                .into_any_element()
        });
        let handles = self.over.filter(|o| o.0 == ix && !matches!(self.drag, Some(Drag::Shapes { moved: true, .. } | Drag::Size { .. }))).and_then(|o| x.shape(o.1?)).map(|s| {
            sides(s).map(|p| div().absolute().left(gpui::px(p.0 * k - 5.)).top(gpui::px(p.1 * k - 5.)).size(gpui::px(10.)).rounded(gpui::px(5.)).bg(theme::accent()).border_2().border_color(theme::bg_editor()).cursor(CursorStyle::Crosshair).into_any_element())
        });
        let frames: Vec<AnyElement> = if active && self.shape.is_none() { x.shapes.iter().filter(|s| ids.contains(&s.id)).map(|s| Self::frame(s, k)).collect() } else { Vec::new() };
        let corner = self.one_shape().filter(|o| active && o.0 == ix).and_then(|o| x.shape(o.1)).map(|s| div().absolute().left(gpui::px((s.x + s.w) * k + 0.5)).top(gpui::px((s.y + s.h) * k + 0.5)).size(gpui::px(9.)).rounded(gpui::px(2.)).bg(theme::bg_editor()).border_1().border_color(theme::accent()).cursor(CursorStyle::ResizeUpLeftDownRight));
        let shapes: Vec<AnyElement> = x.shapes.iter().map(|s| self.render_shape(ix, s, k)).collect();
        let words: Vec<AnyElement> = words.collect();

        div()
            .relative()
            .my(px(8.))
            .debug_selector(move || format!("note-board-{ix}"))
            .rounded(px(9.))
            .border_1()
            .border_color(if active { theme::accent().opacity(0.55) } else { theme::border() })
            .child(
                div()
                    .id(("board-ground", ix))
                    .debug_selector(move || format!("board-ground-{ix}"))
                    .relative()
                    .w_full()
                    .h(gpui::px(x.h * k))
                    .overflow_hidden()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |p, ev: &MouseDownEvent, w, cx| p.board_down(ix, ev, w, cx)))
                    .on_mouse_move(cx.listener(move |p, ev: &MouseMoveEvent, _, cx| {
                        if p.drag.is_some() {
                            return;
                        }
                        let (x, y) = p.on_board(ix, ev.position);
                        // A little outside still counts: the dots are on the edge.
                        let over = p.board(ix).and_then(|bd| bd.shapes.iter().rev().find(|s| x > s.x - 8. && x < s.x + s.w + 8. && y > s.y - 8. && y < s.y + s.h + 8.).map(|s| s.id));
                        if p.over != Some((ix, over)) {
                            p.over = Some((ix, over));
                            cx.notify();
                        }
                    }))
                    .on_hover(cx.listener(move |p, on: &bool, _, cx| {
                        if !on && p.drag.is_none() && p.over.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .child(ground)
                    .children(words)
                    .children(shapes)
                    .children(frames)
                    .children(handles.into_iter().flatten())
                    .children(corner)
                    .children(area.map(|(p, q)| div().absolute().left(gpui::px(p.0.min(q.0) * k)).top(gpui::px(p.1.min(q.1) * k)).w(gpui::px((p.0 - q.0).abs() * k)).h(gpui::px((p.1 - q.1).abs() * k)).border_1().border_color(theme::accent()).bg(theme::accent().opacity(0.08))))
                    .when(x.shapes.is_empty(), |d| {
                        d.child(div().absolute().size_full().flex().flex_col().items_center().justify_center().gap(px(4.)).text_size(px(12.5)).text_color(theme::fg_muted()).child(if active { "Click a shape above, or double-click here" } else { "Click to draw" }).when(active, |d| d.child("Pull an arrow from a shape's side · Tab adds the next one")))
                    })
                    .child(stop(div().id(("board-height", ix)).absolute().bottom_0().left_0().w_full().h(px(7.)).cursor(CursorStyle::ResizeUpDown)).on_mouse_down(MouseButton::Left, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                        let from = p.on_board(ix, ev.position).1;
                        let start = p.board(ix).map_or(0., |x| x.h);
                        p.drag = Some(Drag::Height { b: ix, from, start, moved: false });
                        cx.stop_propagation();
                        cx.notify();
                    }))),
            )
            .when(active, |d| d.child(bar))
            .into_any_element()
    }
}
