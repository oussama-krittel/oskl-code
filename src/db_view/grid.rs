//! The grid: header, rows, sorting, column widths and the open row.

use super::*;

impl DbView {
    /// A grid of rows (Table) or, for MongoDB documents, cards (List / JSON). Rows open in
    /// place when clicked; only what's on screen is drawn.
    pub(super) fn render_grid(&self, which: Option<usize>, gv: &GridView, sortable: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mode = self.doc_mode(gv);
        // Only text drawn in this frame is under the pointer (rows scrolled away aren't).
        self.sel.begin_frame();
        // A drag past the top or bottom of the rows scrolls them, the selection following.
        let edge_scroll = {
            let (sel, list) = (self.sel.clone(), gv.list.clone());
            move |ev: &gpui::MouseMoveEvent, window: &mut Window, _: &mut App| {
                if !ev.dragging() || !sel.dragging() {
                    return;
                }
                let vb = list.viewport_bounds();
                let step = if ev.position.y < vb.top() + px(12.) {
                    -px(18.)
                } else if ev.position.y > vb.bottom() - px(12.) {
                    px(18.)
                } else {
                    return;
                };
                list.scroll_by(step);
                sel.drag_to(ev.position, window);
                window.refresh();
            }
        };
        let body = list(gv.list.clone(), cx.processor(move |v: &mut DbView, ix: usize, _w, cx| v.render_item(which, ix, cx))).with_sizing_behavior(gpui::ListSizingBehavior::Auto).flex_1();
        if mode != DocMode::Table {
            let sel = self.sel.clone();
            return div()
                .id(SharedString::from(format!("db-docs-{}", which.map(|i| i.to_string()).unwrap_or_default())))
                .debug_selector(|| "db-grid".into())
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                // A press beside the text (an empty part of a line) starts a selection there too.
                .on_mouse_down(MouseButton::Left, move |ev, window, _| sel.press(ev, window))
                .on_mouse_move(edge_scroll)
                .child(body)
                .into_any_element();
        }
        let g = gv.grid.clone();
        let total_w: f32 = gv.widths.iter().sum::<f32>() + 44.;
        let sort = match &self.body {
            Body::Data(d) if sortable => d.spec.sort.clone(),
            _ => None,
        };
        // Scrolled sideways: the row numbers and an id column stay on the left (drawn over the rest).
        let shift = -gv.hscroll.offset().x;
        let pin_first = pinned_first(&g.columns);
        let pinned_head = (shift > px(0.)).then(|| {
            div()
                .absolute()
                .top(px(0.))
                .left(shift)
                .h_full()
                .flex()
                .bg(theme::bg_editor())
                .border_r_1()
                .border_color(theme::border())
                .child(div().w(px(44.)).flex_none())
                .when(pin_first, |d| {
                    d.child(div().w(px(gv.widths[0])).flex_none().flex().items_center().px(px(8.)).text_size(theme::text_sm()).font_weight(FontWeight::MEDIUM).text_color(theme::fg_dim()).overflow_hidden().whitespace_nowrap().child(g.columns[0].clone()))
                })
        });
        let header = div()
            .relative()
            .flex()
            .flex_none()
            .h(px(30.))
            .border_b_1()
            .border_color(theme::border())
            .bg(theme::bg_editor())
            .text_size(theme::text_sm())
            .text_color(theme::fg_dim())
            .child(div().w(px(44.)).flex_none())
            .children(g.columns.iter().enumerate().map(|(i, c)| {
                let arrow = match &sort {
                    Some((s, false)) if s == c => " ↑",
                    Some((s, true)) if s == c => " ↓",
                    _ if sortable => " ↕",
                    _ => "",
                };
                let col = c.clone();
                let id = format!("db-col-{i}");
                let ty = gv.types.get(i).cloned().unwrap_or_default();
                let numeric = gv.numeric.get(i).copied().unwrap_or(false);
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id.clone())
                    .flex_basis(px(gv.widths[i]))
                    .flex_grow(1.)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(numeric, |d| d.justify_end())
                    .when(sortable, |d| d.hover(|s| s.bg(theme::ghost_hover())).on_click(cx.listener(move |v, _, _, cx| v.sort_by(col.clone(), cx))))
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().font_weight(FontWeight::MEDIUM).child(c.clone()))
                    .when(!ty.is_empty(), |d| d.child(div().flex_none().text_size(theme::text_sm()).font_weight(FontWeight::NORMAL).text_color(theme::fg_muted()).child(ty)))
                    .child(div().flex_none().text_color(theme::fg_muted()).child(arrow))
                    // Its right edge: dragged, the column's width; double-clicked, its width as at first.
                    .relative()
                    .child(
                        div()
                            .id(("db-col-resize", i))
                            .debug_selector(move || format!("db-col-resize-{i}"))
                            .absolute()
                            .top(px(0.))
                            .right(px(0.))
                            .w(px(6.))
                            .h_full()
                            .cursor(gpui::CursorStyle::ResizeLeftRight)
                            .hover(|s| s.bg(theme::ghost_fill()))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |v, ev: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let Some(gv) = v.grid_of_mut(which) else { return };
                                if ev.click_count == 2 {
                                    gv.widths[i] = gv.auto_widths[i];
                                    v.col_drag = None;
                                } else {
                                    v.col_drag = Some((which, i, ev.position.x, gv.widths[i]));
                                }
                                cx.notify();
                            }))
                            .on_click(|_, _, cx| cx.stop_propagation()),
                    )
            }))
            .children(pinned_head);
        div()
            .id(SharedString::from(format!("db-hscroll-{}", which.map(|i| i.to_string()).unwrap_or_default())))
            .debug_selector(|| "db-grid".into())
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            // Up and down scroll the rows, never the columns sideways.
            .restrict_scroll_to_axis()
            .track_scroll(&gv.hscroll)
            .child(crate::ui::scrollbar(&gv.hscroll))
            // The rows' scrollbar at the visible right edge, not at the end of the wide rows.
            .child({
                use gpui::{point, size, Bounds};
                use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis, ScrollbarHandle};
                let (h, l) = (gv.hscroll.bounds(), ScrollbarHandle::viewport_bounds(&gv.list));
                Scrollbar::new(&gv.list).axis(ScrollbarAxis::Vertical).viewport_bounds(Bounds::new(point(h.left(), l.top()), size(h.size.width, l.size.height)))
            })
            .on_mouse_down(MouseButton::Left, { let sel = self.sel.clone(); move |ev, window, _| sel.press(ev, window) })
            .on_mouse_move(edge_scroll)
            // At least as wide as the pane: few columns share its width.
            .child(div().min_w(px(total_w)).w_full().h_full().flex().flex_col().text_size(theme::text_md()).child(header).child(body))
            .into_any_element()
    }

    /// How a grid's rows show: MongoDB documents as chosen, the rest as a table.
    pub(super) fn doc_mode(&self, gv: &GridView) -> DocMode {
        match &self.body {
            Body::Data(d) if gv.grid.trees.is_some() => d.doc_mode,
            _ => DocMode::Table,
        }
    }

    pub(super) fn grid_of(&self, which: Option<usize>) -> Option<&GridView> {
        let Body::Data(d) = &self.body else { return None };
        match which {
            Some(AGG) => d.compass.as_ref().and_then(|c| c.agg.as_ref()),
            Some(i) => d.results.get(i),
            None => d.grid.as_ref(),
        }
    }

    pub(super) fn grid_of_mut(&mut self, which: Option<usize>) -> Option<&mut GridView> {
        let Body::Data(d) = &mut self.body else { return None };
        match which {
            Some(AGG) => d.compass.as_deref_mut().and_then(|c| c.agg.as_mut()),
            Some(i) => d.results.get_mut(i),
            None => d.grid.as_mut(),
        }
    }

    pub(super) fn render_item(&mut self, which: Option<usize>, ix: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(gv) = self.grid_of(which) else { return div().into_any_element() };
        match self.doc_mode(gv) {
            DocMode::Table => self.render_row(which, ix, cx),
            mode => self.render_card(which, ix, mode == DocMode::Json, cx),
        }
    }

    pub(super) fn render_row(&mut self, which: Option<usize>, r: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(gv) = self.grid_of(which) else { return div().into_any_element() };
        let first = match (&self.body, which) {
            (Body::Data(d), None) => d.spec.offset,
            _ => 0,
        };
        let (grid, widths, sel, open) = (gv.grid.clone(), gv.widths.clone(), gv.sel, gv.open);
        // The part of the table in view (it scrolls sideways): an opened row's fields stay in it.
        let (shift, view_w) = (-gv.hscroll.offset().x, gv.hscroll.bounds().size.width);
        let Some(row) = grid.rows.get(r) else { return div().into_any_element() };
        // Edited and not saved yet: shown as edited.
        let working = gv.edits.get(&r).map(|e| e.working.clone());
        let mark = gv.edits.get(&r).filter(|e| e.error.is_some() || !e.ops.is_empty() || !e.removed.is_empty()).map(|e| if e.error.is_some() { theme::danger() } else { theme::warning() });
        let tree = working.as_ref().or_else(|| grid.trees.as_ref().and_then(|t| t.get(r)));
        let editable = which.is_none() && matches!(&self.body, Body::Data(d) if d.compass.is_some() && !d.conn.read_only);
        // SQL: a double-click types into the cell; a right-click opens its menu.
        let sql_edit = which.is_none() && self.edit_block().is_none();
        let sql_menu = self.rows_pickable();
        let picked = gv.rows.contains(&r);
        let typing = self.cell_editor_at(which, r);
        let pend_row = self.pending_cell(which, r, usize::MAX);
        let sql_mark = if pend_row.2 { Some(theme::danger()) } else if pend_row.1 { Some(theme::success()) } else if (0..row.len()).any(|c| self.pending_cell(which, r, c).0) { Some(theme::warning()) } else { None };
        let mark = mark.or(sql_mark);
        let edit_col = self.editing.as_ref().filter(|e| e.which == which && e.row == r).and_then(|e| e.anchor_col);
        let fields: Option<&Vec<(String, Tree)>> = match tree {
            Some(Tree::Object(f)) => Some(f),
            _ => None,
        };
        // The edit box stays inside the part of the table in view: no wider than it, and moved
        // left when its cell is near the right edge.
        let edit_place = edit_col.map(|c| {
            let unit = px(1.);
            let vw = view_w / unit;
            if vw <= 0. {
                return (px(440.), px(0.));
            }
            let bases: f32 = widths.iter().sum();
            let grown = ((vw - 44. - bases).max(0.)) / widths.len().max(1) as f32;
            let x = 44. + widths.iter().take(c).sum::<f32>() + grown * c as f32 - shift / unit;
            let w = 440f32.min(vw - 12.).max(220.);
            (px(w), px((vw - 6. - w - x).min(0.).max(-x)))
        });
        let line = div()
            .relative()
            .flex()
            .w_full()
            .h(px(26.))
            .when(picked, |d| d.bg(theme::selected_focused()))
            .when(open == Some(r), |d| d.bg(theme::accent_soft()))
            .when(pend_row.2, |d| d.bg(theme::soft(theme::danger())).text_color(theme::fg_muted()))
            .hover(|s| s.bg(theme::ghost_hover()))
            .when_some(mark, |d, c| d.child(div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(c)))
            .child(div().w(px(44.)).flex_none().flex().items_center().justify_end().pr(px(8.)).text_color(theme::fg_muted()).text_size(theme::text_sm()).child((first + r + 1).to_string()))
            .children(row.iter().enumerate().map(|(c, v)| {
                let on = sel == Some((r, c));
                // MongoDB: the value with its type (colored); else the text.
                let typed = fields.and_then(|f| f.iter().find(|(k, _)| Some(k) == grid.columns.get(c)).map(|(_, t)| t));
                let (changed, new_row, _) = self.pending_cell(which, r, c);
                let (text, color, italic) = match (typed, v) {
                    (Some(t), _) => (table_text(t), tree_color(t), matches!(t, Tree::Null)),
                    // A long value is drawn cut; copying and the open row have it whole.
                    (None, Some(s)) => (sql_ui::drawn(s, db::MAX_CELL).replace(['\n', '\r', '\t'], " "), theme::fg(), false),
                    (None, None) if new_row && !changed => ("default".into(), theme::fg_muted(), true),
                    (None, None) => ("null".into(), theme::fg_muted(), true),
                };
                let text = if fields.is_some() && typed.is_none() { String::new() } else { text };
                let container_cell = matches!(typed, Some(Tree::Array(_) | Tree::Object(_)));
                let numeric = gv.numeric.get(c).copied().unwrap_or(false) && !italic;
                div()
                    .id(("db-cell", r * 1000 + c))
                    .flex_basis(px(widths.get(c).copied().unwrap_or(100.)))
                    .flex_grow(1.)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(numeric, |d| d.justify_end().font_family(theme::mono_font()))
                    .when(changed || (new_row && pend_row.1), |d| d.bg(theme::soft(theme::warning())))
                    .when(on, |d| d.bg(theme::selected_focused()))
                    .text_color(color)
                    .when(italic, |d| d.italic())
                    .on_click(cx.listener(move |v, ev: &ClickEvent, window, cx| {
                        // A collection's cell double-clicked: typed into, like Compass.
                        // (Not an array or object: those open with the row, to look at.)
                        if editable && ev.click_count() == 2 && !container_cell {
                            let col = v.grid_of(which).and_then(|g| g.grid.columns.get(c).cloned());
                            if let Some(col) = col.filter(|c| c != "_id") {
                                // The first click of the two opened (or closed) the row: as it was.
                                if let Some(before) = v.open_before.take()
                                    && let Some(gv) = v.grid_of_mut(which)
                                    && gv.open != before
                                {
                                    for row in [gv.open, before].into_iter().flatten() {
                                        gv.list.splice(row..row + 1, 1);
                                    }
                                    gv.open = before;
                                }
                                v.edit_anchor = Some(c);
                                return v.start_edit(which, r, vec![Seg::Key(col)], false, false, window, cx);
                            }
                        }
                        // ⌘-click picks a row (or lets it go), ⇧-click picks the rows from the last one clicked.
                        let keys = ev.modifiers();
                        if sql_menu && (crate::keybindings::cmd(&keys) || keys.shift) {
                            return v.pick_rows(which, r, keys.shift, cx);
                        }
                        if sql_edit && ev.click_count() == 2 {
                            return v.edit_by_double_click(which, r, c, window, cx);
                        }
                        // More clicks select a word or the line (the first opened the row).
                        if ev.click_count() > 1 {
                            return;
                        }
                        window.focus(&v.focus, cx);
                        // A drag selected text: not a click on the row.
                        if !v.sel.has_selection() {
                            v.open_before = v.grid_of(which).map(|g| g.open);
                            v.toggle_row(which, r, Some(c), cx);
                        }
                    }))
                    .when(sql_menu, |d| d.on_mouse_down(MouseButton::Right, cx.listener(move |v, ev: &gpui::MouseDownEvent, _, cx| v.open_cell_menu(which, r, c, ev.position, cx))))
                    .when(edit_col == Some(c), |d| d.relative().overflow_hidden().child(self.cell_editor(which, r, edit_place.unwrap_or((px(440.), px(0.))), cx)))
                    .map(|d| match &typing {
                        Some((col, editor)) if *col == c => d.child(ui::field(editor.clone(), true).w_full().h(px(22.))),
                        _ => d.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(self.sel.text_piece(((r * 100_000) as u64, c as u32), text, color, false).join("\t"))),
                    })
            }));
        // Scrolled sideways: its number and id stay on the left (over the cells scrolled under them).
        let line = if shift > px(0.) {
            let pin_first = pinned_first(&grid.columns);
            let id_text = pin_first.then(|| match fields.and_then(|f| f.iter().find(|(k, _)| Some(k) == grid.columns.first()).map(|(_, t)| t)) {
                Some(t) => (table_text(t), tree_color(t)),
                None => (row.first().cloned().flatten().unwrap_or_default(), theme::fg()),
            });
            let w0 = widths.first().copied().unwrap_or(100.);
            line.relative().child(
                div()
                    .id(("db-pinned", r))
                    .debug_selector(move || format!("db-pinned-{r}"))
                    .absolute()
                    .top(px(0.))
                    .left(shift)
                    .h_full()
                    .flex()
                    .bg(if open == Some(r) { theme::accent_soft() } else { theme::bg_editor() })
                    .border_r_1()
                    .border_color(theme::border())
                    .on_click(cx.listener(move |v, _, window, cx| {
                        window.focus(&v.focus, cx);
                        v.toggle_row(which, r, Some(0), cx);
                    }))
                    .child(div().w(px(44.)).flex_none().flex().items_center().justify_end().pr(px(8.)).text_color(theme::fg_muted()).text_size(theme::text_sm()).child((first + r + 1).to_string()))
                    .when_some(id_text, |d, (t, c)| d.child(div().w(px(w0)).flex_none().flex().items_center().px(px(8.)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(c).child(t))),
            )
        } else {
            line
        };
        let bar = self.doc_bar(which, r, cx).map(|b| if view_w > px(0.) { b.ml(shift).w(view_w) } else { b });
        if open != Some(r) {
            return match bar {
                Some(b) => div().flex().flex_col().w_full().child(line).child(b.justify_end()).into_any_element(),
                None => line.into_any_element(),
            };
        }
        // Open: every field one under another; long values stay on one line and scroll.
        let detail: Vec<gpui::AnyElement> = match tree {
            Some(t @ Tree::Object(_)) => self.tree_lines(which, r, t, false, cx),
            _ => grid
                .columns
                .iter()
                .zip(row.iter())
                .enumerate()
                .map(|(i, (col, val))| {
                    let copy = val.clone().unwrap_or_else(|| "NULL".into());
                    div()
                        .id(("db-field", i))
                        .group("db-field")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(24.))
                        // Picks the cell the viewer under the fields shows.
                        .when(sel == Some((r, i)), |d| d.bg(theme::accent_soft()))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Some(gv) = v.grid_of_mut(which) {
                                gv.sel = Some((r, i));
                                gv.list.splice(r..r + 1, 1);
                            }
                            cx.notify();
                        }))
                        .child(div().w(gpui::relative(0.3)).min_w(px(80.)).max_w(px(200.)).flex_none().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg_dim()).child(col.clone()))
                        .child(one_line(("db-field-value", i), match val {
                            Some(v) => div().child(self.sel.text_piece(((r * 100_000 + 1 + i) as u64, 1), sql_ui::drawn(v, 100_000).replace(['\n', '\r'], " ⏎ "), theme::fg(), false).join("\t")),
                            None => div().italic().text_color(theme::fg_muted()).child("NULL"),
                        }))
                        .child(copy_button(("db-field-copy", i), copy))
                        .into_any_element()
                })
                .collect(),
        };
        let cell_view = self.render_cell_view(which, r, cx);
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(line)
            .child(
                div()
                    .debug_selector(|| "db-fields".into())
                    .flex()
                    .flex_col()
                    .ml(shift)
                    .when(view_w > px(0.), |d| d.w(view_w))
                    .when(view_w <= px(0.), |d| d.w_full())
                    .px(px(52.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(theme::border())
                    .bg(theme::bg_card())
                    .text_size(theme::text_md())
                    .relative()
                    .children(detail)
                    .children(cell_view)
                    // Closes it again (like clicking the row).
                    .child(
                        ui::icon_button(("db-fields-close", r), "collapse-all")
                            .debug_selector(move || format!("db-fields-close-{r}"))
                            // In the margin left of the fields: it never covers a value.
                            .absolute()
                            .top(px(4.))
                            .left(px(12.))
                            .tooltip(ui::tooltip("Collapse (Esc)"))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(gv) = v.grid_of_mut(which)
                                    && gv.open == Some(r)
                                {
                                    gv.open = None;
                                    gv.list.splice(r..r + 1, 1);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .children(bar)
            .into_any_element()
    }
}
