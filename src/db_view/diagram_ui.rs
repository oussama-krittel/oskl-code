//! A schema's diagram tab: its tables as boxes (name, columns, key and foreign key marks) with a line
//! for each foreign key. Drag to pan, scroll to pan, ⌘-scroll or the buttons to zoom, click a table to open it.

use super::*;
use crate::db::diagram::{self, Diagram, Layout};
use gpui::{Bounds, PathBuilder, Pixels, Point, ScrollEvent, canvas, fill, point, size};
use std::cell::Cell;
use std::rc::Rc;

pub(super) struct Loaded {
    diagram: Diagram,
    layout: Layout,
}

pub(super) struct DiagramTab {
    pub(super) conn: Conn,
    pub(super) schema: Vec<String>,
    data: Option<Result<Arc<Loaded>, String>>,
    zoom: f32,
    pan: (f32, f32),
    /// A drag of the background: where the pointer was, the pan then, and whether it has moved enough to not be a click.
    drag: Option<(Point<Pixels>, (f32, f32))>,
    moved: bool,
    /// The area the diagram is drawn in (set while drawing).
    area: Rc<Cell<Bounds<Pixels>>>,
    fitted: bool,
    hover: Option<usize>,
    task: Option<Task<()>>,
}

impl DiagramTab {
    pub(super) fn new(conn: Conn, schema: Vec<String>) -> DiagramTab {
        DiagramTab { conn, schema, data: None, zoom: 1., pan: (20., 20.), drag: None, moved: false, area: Default::default(), fitted: false, hover: None, task: None }
    }

    /// Zoom and pan that show the whole diagram in the area (not bigger than it is).
    fn fit(&mut self) {
        let Some(Ok(l)) = &self.data else { return };
        let a = self.area.get().size;
        let (aw, ah) = (f32::from(a.width), f32::from(a.height));
        if aw < 50. || ah < 50. || l.layout.width <= 0. {
            return;
        }
        self.zoom = ((aw - 40.) / l.layout.width).min((ah - 40.) / l.layout.height.max(1.)).clamp(0.25, 1.);
        self.pan = (((aw - l.layout.width * self.zoom) / 2.).max(20.), 20.);
        self.fitted = true;
    }

    /// Zooms to `z`, keeping the point at `at` (in the area) where it is.
    fn zoom_to(&mut self, z: f32, at: (f32, f32)) {
        let z = z.clamp(0.25, 2.5);
        let k = z / self.zoom;
        self.pan = (at.0 - (at.0 - self.pan.0) * k, at.1 - (at.1 - self.pan.1) * k);
        self.zoom = z;
    }
}

impl DbView {
    fn diagram_mut(&mut self) -> Option<&mut DiagramTab> {
        match &mut self.body {
            Body::Diagram(t) => Some(t),
            _ => None,
        }
    }

    pub(super) fn load_diagram(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.diagram_mut() else { return };
        t.data = None;
        t.fitted = false;
        let work = engine::run(diagram::load(t.conn.clone(), t.schema.clone()));
        t.task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Some(t) = v.diagram_mut() {
                    t.data = Some(r.map(|d| {
                        let layout = diagram::layout(&d);
                        Arc::new(Loaded { diagram: d, layout })
                    }));
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Fits the diagram to the area once it is read and the area is known (before it is drawn).
    pub(super) fn fit_diagram(&mut self) {
        if let Some(t) = self.diagram_mut()
            && !t.fitted
        {
            t.fit();
        }
    }

    pub(super) fn render_diagram(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Body::Diagram(t) = &self.body else { return div().into_any_element() };
        let (conn_id, mark, title) = (t.conn.id.clone(), t.conn.mark(), t.schema.last().cloned().unwrap_or_default());
        let summary = match &t.data {
            Some(Ok(l)) => format!("{} table{}, {} foreign key{}{}", l.diagram.nodes.len(), if l.diagram.nodes.len() == 1 { "" } else { "s" }, l.diagram.links.len(), if l.diagram.links.len() == 1 { "" } else { "s" }, if l.diagram.left_out > 0 { format!(" · {} more tables left out", l.diagram.left_out) } else { String::new() }),
            _ => String::new(),
        };
        let (zoom, pan) = (t.zoom, t.pan);
        let head = ui::bar()
            .h(crate::theme::h_header())
            .px(px(12.))
            .gap(px(8.))
            .bg(theme::bg_editor())
            .when_some(mark, |el, c| el.border_t_2().border_color(theme::c(c)))
            .child(ui::small_icon("table", theme::fg_dim()))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(format!("Diagram: {title}")))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(summary))
            .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{}%", (zoom * 100.).round())))
            .child(ui::icon_button("db-dia-out", "minus").debug_selector(|| "db-dia-out".into()).tooltip(ui::tooltip("Zoom out")).on_click(cx.listener(|v, _, _, cx| {
                if let Some(t) = v.diagram_mut() {
                    let a = t.area.get().size;
                    t.zoom_to(t.zoom / 1.25, (f32::from(a.width) / 2., f32::from(a.height) / 2.));
                }
                cx.notify();
            })))
            .child(ui::icon_button("db-dia-in", "plus").debug_selector(|| "db-dia-in".into()).tooltip(ui::tooltip("Zoom in")).on_click(cx.listener(|v, _, _, cx| {
                if let Some(t) = v.diagram_mut() {
                    let a = t.area.get().size;
                    t.zoom_to(t.zoom * 1.25, (f32::from(a.width) / 2., f32::from(a.height) / 2.));
                }
                cx.notify();
            })))
            .child(ui::icon_button("db-dia-fit", "maximize").debug_selector(|| "db-dia-fit".into()).tooltip(ui::tooltip("Fit the whole diagram")).on_click(cx.listener(|v, _, _, cx| {
                if let Some(t) = v.diagram_mut() {
                    t.fit();
                }
                cx.notify();
            })))
            .child(ui::icon_button("db-dia-refresh", "refresh").debug_selector(|| "db-dia-refresh".into()).tooltip(ui::tooltip("Read the tables again")).on_click(cx.listener(|v, _, _, cx| v.load_diagram(cx))));
        let Body::Diagram(t) = &self.body else { return div().into_any_element() };
        let body: gpui::AnyElement = match &t.data {
            None => div().p(px(12.)).text_color(theme::fg_muted()).child("Reading the tables…").into_any_element(),
            Some(Err(e)) if e.contains("Not connected") => ui::empty_state("database", "Not connected", format!("Connect to {} to draw its tables.", t.conn.title())).into_any_element(),
            Some(Err(e)) => div().m(px(12.)).p(px(8.)).rounded(theme::r_md()).bg(theme::soft(theme::danger())).text_color(theme::fg()).child(e.clone()).into_any_element(),
            Some(Ok(l)) if l.diagram.nodes.is_empty() => ui::empty_state("table", "No tables", "This schema has no tables to draw.").into_any_element(),
            Some(Ok(l)) => {
                let (l, area, hover) = (l.clone(), t.area.clone(), t.hover);
                // Only the boxes in view are made.
                let view = area.get().size;
                let (vw, vh) = if view.width > px(10.) { (f32::from(view.width), f32::from(view.height)) } else { (2000., 1400.) };
                let lines = canvas(|_, _, _| (), {
                    let (l, area) = (l.clone(), area.clone());
                    move |bounds, _, window, _| {
                        // The first time it is drawn (or when it is resized) the diagram is fitted to it, which needs another frame.
                        if area.get().size != bounds.size {
                            window.refresh();
                        }
                        area.set(bounds);
                        paint_links(&l, bounds, zoom, pan, hover, window);
                    }
                })
                .absolute()
                .size_full();
                let boxes = l.layout.boxes.iter().enumerate().filter_map(|(i, b)| {
                    let (x, y, w, h) = (pan.0 + b.x * zoom, pan.1 + b.y * zoom, b.w * zoom, b.h * zoom);
                    (x + w > -20. && y + h > -20. && x < vw + 20. && y < vh + 20.).then(|| (i, x, y, w, h))
                });
                let boxes: Vec<gpui::Stateful<gpui::Div>> = boxes.map(|(i, x, y, w, h)| table_box(&l.diagram.nodes[i], i, (x, y, w, h), zoom, hover == Some(i), &conn_id, cx)).collect();
                div()
                    .id("db-diagram")
                    .debug_selector(|| "db-diagram".into())
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .bg(theme::bg_editor())
                    .child(lines)
                    .children(boxes)
                    .on_mouse_down(MouseButton::Left, cx.listener(|v, ev: &gpui::MouseDownEvent, _, _| {
                        if let Some(t) = v.diagram_mut() {
                            t.drag = Some((ev.position, t.pan));
                            t.moved = false;
                        }
                    }))
                    .on_mouse_move(cx.listener(|v, ev: &gpui::MouseMoveEvent, _, cx| {
                        let Some(t) = v.diagram_mut() else { return };
                        let Some((from, pan)) = t.drag else { return };
                        if !ev.dragging() {
                            t.drag = None;
                            return;
                        }
                        let (dx, dy) = (f32::from(ev.position.x - from.x), f32::from(ev.position.y - from.y));
                        if dx.abs() + dy.abs() > 3. {
                            t.moved = true;
                        }
                        if t.moved {
                            t.pan = (pan.0 + dx, pan.1 + dy);
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| {
                        if let Some(t) = v.diagram_mut() {
                            t.drag = None;
                        }
                    }))
                    .on_scroll(cx.listener(|v, ev: &ScrollEvent, window, cx| {
                        let d = ev.delta.pixel_delta(window.line_height());
                        let Some(t) = v.diagram_mut() else { return };
                        if ev.modifiers.platform || ev.modifiers.control {
                            let o = t.area.get().origin;
                            let at = (f32::from(ev.position.x - o.x), f32::from(ev.position.y - o.y));
                            t.zoom_to(t.zoom * (1. + f32::from(d.y) * 0.01), at);
                        } else {
                            t.pan = (t.pan.0 + f32::from(d.x), t.pan.1 + f32::from(d.y));
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            }
        };
        div().flex().flex_col().size_full().child(head).child(div().flex_1().min_h_0().child(body)).into_any_element()
    }
}

/// One table's box, `(x, y, w, h)` on screen. Clicking it opens the table.
fn table_box(n: &diagram::Node, i: usize, (x, y, w, h): (f32, f32, f32, f32), z: f32, hover: bool, conn: &str, cx: &mut Context<DbView>) -> gpui::Stateful<gpui::Div> {
    let (conn, path) = (conn.to_string(), n.path.clone());
    let detail = z >= 0.55;
    div()
        .id(("db-dia-box", i))
        .debug_selector(move || format!("db-dia-box-{i}"))
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w))
        .h(px(h))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(6. * z))
        .bg(theme::bg_card())
        .border_1()
        .border_color(if hover { theme::accent() } else { theme::border() })
        .cursor_pointer()
        .text_size(px((11. * z).max(4.)))
        .text_color(theme::fg())
        .on_hover(cx.listener(move |v, on: &bool, _, cx| {
            if let Body::Diagram(t) = &mut v.body {
                t.hover = on.then_some(i);
            }
            cx.notify();
        }))
        .on_click(cx.listener(move |v, _, _, cx| {
            if matches!(&v.body, Body::Diagram(t) if t.moved) {
                return;
            }
            cx.emit(Request::Db(DbRequest::Open(Open::Data { conn: conn.clone(), path: path.clone() })));
        }))
        .child(div().flex().flex_none().items_center().h(px(diagram::HEAD_H * z)).px(px(8. * z)).bg(theme::bg_card_head()).font_weight(FontWeight::SEMIBOLD).overflow_hidden().text_ellipsis().whitespace_nowrap().child(n.name.clone()))
        .when(detail, |el| {
            el.children(n.rows.iter().map(|r| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4. * z))
                    .h(px(diagram::ROW_H * z))
                    .px(px(8. * z))
                    .overflow_hidden()
                    .child(div().flex_none().w(px(16. * z)).font_family(theme::mono_font()).text_color(if r.key { theme::warning() } else { theme::accent_text() }).child(if r.key { "PK" } else if r.fk { "FK" } else { "" }))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(r.name.clone()))
                    .child(div().flex_none().text_color(theme::fg_muted()).child(r.ty.clone()))
            }))
            .when(n.hidden > 0, |el| el.child(div().h(px(diagram::ROW_H * z)).px(px(8. * z)).text_color(theme::fg_muted()).child(format!("+ {} more columns", n.hidden))))
        })
}

/// A line for each foreign key, from the column that points to the one it points at; a hovered table's lines stand out.
fn paint_links(l: &Loaded, bounds: Bounds<Pixels>, z: f32, pan: (f32, f32), hover: Option<usize>, window: &mut gpui::Window) {
    let o = bounds.origin;
    let at = |x: f32, y: f32| point(o.x + px(pan.0 + x * z), o.y + px(pan.1 + y * z));
    for link in &l.diagram.links {
        let (c, p) = (l.layout.boxes[link.from], l.layout.boxes[link.to]);
        let (cy, py_) = (c.y + diagram::row_y(link.from_row), p.y + diagram::row_y(link.to_row));
        // Normally the child is right of its parent: from the child's left side to the parent's right side.
        let (a, b, bulge) = if c.x >= p.x + p.w { ((c.x, cy), (p.x + p.w, py_), -(c.x - (p.x + p.w)) / 2.) } else { ((c.x + c.w, cy), (p.x + p.w, py_), 40.) };
        let lit = hover.is_none_or(|h| h == link.from || h == link.to);
        let color = if hover.is_some() && lit { theme::accent() } else if lit { theme::fg_muted().opacity(0.7) } else { theme::fg_muted().opacity(0.2) };
        let mut pb = PathBuilder::stroke(px(if hover.is_some() && lit { 1.8 } else { 1.2 }));
        pb.move_to(at(a.0, a.1));
        // Self references and same-column ones go out to the right and back.
        let (ca, cb) = if bulge < 0. { (at(a.0 + bulge, a.1), at(b.0 - bulge, b.1)) } else { (at(a.0 + bulge, a.1), at(b.0 + bulge, b.1)) };
        pb.cubic_bezier_to(at(b.0, b.1), ca, cb);
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
        // A dot where the child's column starts, a bar across the parent's end.
        let r = 3. * z.max(0.6);
        let d = at(a.0, a.1);
        window.paint_quad(fill(Bounds::new(point(d.x - px(r), d.y - px(r)), size(px(r * 2.), px(r * 2.))), color).corner_radii(px(r)));
        let e = at(b.0, b.1);
        window.paint_quad(fill(Bounds::new(point(e.x - px(1.5), e.y - px(4.)), size(px(3.), px(8.))), color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let mut t = DiagramTab::new(Conn::new(Kind::Postgres), vec!["db".into(), "public".into()]);
        t.pan = (30., 40.);
        let before = ((100. - t.pan.0) / t.zoom, (100. - t.pan.1) / t.zoom);
        t.zoom_to(2., (100., 100.));
        let after = ((100. - t.pan.0) / t.zoom, (100. - t.pan.1) / t.zoom);
        assert!((before.0 - after.0).abs() < 1e-3 && (before.1 - after.1).abs() < 1e-3);
        t.zoom_to(50., (0., 0.));
        assert_eq!(t.zoom, 2.5, "zoom stops at a limit");
    }
}
