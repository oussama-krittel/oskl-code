use super::*;

impl Editor {
    // ------------------------------------------------------------ mouse

    pub(super) fn disp_for_y(&self, y: Pixels) -> usize {
        let Some(l) = &self.layout else { return 0 };
        let rel = (y - l.bounds.top()) / px(1.) - l.pad_top + self.scroll_y;
        if rel < 0. {
            // Above the top edge: one row above the first visible row.
            ((self.scroll_y / l.line_h) as usize).saturating_sub(1)
        } else {
            (rel / l.line_h) as usize
        }
    }

    pub(super) fn row_for_y(&self, y: Pixels) -> usize {
        self.line_at_disp(self.disp_for_y(y))
    }

    pub fn pos_for_point(&self, p: Point<Pixels>) -> usize {
        let Some(l) = &self.layout else { return self.buf.sel.head };
        if let Some(w) = self.wrap_data.as_ref().filter(|_| self.wrap_active()) {
            // Wrapped: find the segment under the pointer, then the column inside it.
            let disp = self.disp_for_y(p.y).min(w.decor.rows.len().saturating_sub(1));
            let (row, k) = match w.decor.rows.get(disp) {
                Some(DRow::Cont(r, k)) => (*r, *k),
                Some(DRow::Line(r)) => (*r, 0),
                _ => return self.buf.len(),
            };
            let st = &w.starts[row];
            let indent = if k == 0 { 0. } else { w.indent[row] as f32 * l.char_w };
            let x = p.x / px(1.) - l.text_left - indent;
            let col = match l.lines.iter().find(|(r, _, _)| *r == row) {
                Some((_, shaped, map)) => {
                    let x0 = shaped.x_for_index(map[st[k].min(map.len() - 1)]) / px(1.);
                    let byte = shaped.closest_index_for_x(px((x + x0).max(x0)));
                    map.iter().position(|b| *b >= byte).unwrap_or(map.len() - 1)
                }
                None => st[k],
            };
            let end = st.get(k + 1).map(|e| e - 1).unwrap_or(self.buf.line_len(row));
            return self.buf.rc_to_pos(row, col.clamp(st[k], end.max(st[k])));
        }
        let row = self.row_for_y(p.y);
        let x = p.x / px(1.) - l.text_left + self.scroll_x;
        if x <= 0. {
            return self.buf.line_start(row);
        }
        let col = match l.lines.iter().find(|(r, _, _)| *r == row) {
            Some((_, shaped, map)) => {
                let byte = shaped.closest_index_for_x(px(x));
                map.iter().position(|b| *b >= byte).unwrap_or(map.len() - 1)
            }
            None => self.buf.col_for_display(row, (x / l.char_w).round() as usize),
        };
        self.buf.rc_to_pos(row, col)
    }

    /// Right-click in a code file: the usual edit commands, and Compare with Clipboard.
    pub(super) fn context_menu(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != EditorMode::Full || self.decor.is_some() || self.diff_role != DiffRole::None || self.path.is_none() {
            return;
        }
        window.focus(&self.focus, cx);
        self.completion = None;
        let pos = self.pos_for_point(ev.position);
        if !self.buf.sel.range().contains(&pos) {
            self.buf.single_cursor();
            self.buf.sel = Sel::at(pos);
        }
        let items = vec![
            ui::pop_item("Cut", "⌘X", |v: &mut Self, w, cx| v.cut(&Cut, w, cx)),
            ui::pop_item("Copy", "⌘C", |v: &mut Self, w, cx| v.copy(&Copy, w, cx)),
            ui::pop_item("Paste", "⌘V", |v: &mut Self, w, cx| v.paste(&Paste, w, cx)),
            None,
            ui::pop_item("Select All", "⌘A", |v: &mut Self, w, cx| v.select_all(&SelectAll, w, cx)),
            None,
            ui::pop_item("Compare with Clipboard", "", |_: &mut Self, _, cx| cx.emit(EditorEvent::CompareClipboard)),
        ];
        // What the clicked text points to elsewhere in the app: SQL, a web address, a commit.
        let (row, col) = self.buf.pos_to_rc(pos);
        let line = self.buf.line(row);
        let picked = { let r = self.buf.sel.range(); (!r.is_empty()).then(|| self.buf.slice(r)) };
        let word = crate::util::word_around(&line, col);
        let sql = picked.clone().or_else(|| crate::util::quoted_at(&line, col)).filter(|t| crate::util::sql_like(t));
        let url = picked.as_deref().or(word.as_deref()).and_then(crate::util::url_in).map(str::to_string);
        let sha = word.map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()).to_string()).filter(|w| crate::util::sha_like(w));
        let mut items = items;
        if sql.is_some() || url.is_some() || sha.is_some() {
            items.push(None);
        }
        if let Some(sql) = sql {
            items.push(ui::pop_item("Open as Query in Database", "", move |_: &mut Self, _, cx| cx.emit(EditorEvent::QuerySql(sql.clone()))));
        }
        if let Some(url) = url {
            items.push(ui::pop_item("Open in API Client", "", move |_: &mut Self, _, cx| cx.emit(EditorEvent::OpenInApi(url.clone()))));
        }
        if let Some(sha) = sha {
            items.push(ui::pop_item("Show Commit", "", move |_: &mut Self, _, cx| cx.emit(EditorEvent::OpenCommit(sha.clone()))));
        }
        self.menu = Some(ui::PopMenu::new(ev.position, items));
        cx.notify();
    }

    pub(super) fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.completion = None;
        self.hover_info = None;
        self.hover_wait = None;
        let peek = self.peek.take();
        if let Some((_, ix, action)) = self.conflict_hits.iter().find(|(b, _, _)| b.contains(&ev.position)).cloned() {
            return self.resolve_conflict(ix, action, cx);
        }
        let Some(l) = &self.layout else { return };
        let (x, text_left) = (ev.position.x / px(1.), l.text_left);
        if let Some((_, row, col)) = l.sticky.iter().find(|(b, _, _)| b.contains(&ev.position)).copied() {
            return self.go_to(row, col, cx);
        }
        if let Some(m) = l.minimap
            && m.bounds.contains(&ev.position)
        {
            self.minimap_drag = true;
            self.scroll_to_minimap(ev.position.y);
            return cx.notify();
        }
        if let Some(sb) = &l.scrollbar
            && sb.track.contains(&ev.position)
        {
            let thumb_h = sb.thumb.size.height / px(1.);
            let grab = if sb.thumb.contains(&ev.position) {
                (ev.position.y - sb.thumb.top()) / px(1.)
            } else {
                thumb_h / 2.
            };
            self.scroll_drag = Some(grab);
            self.drag_scrollbar(ev.position.y);
            return;
        }
        if self.blame_gutter && x < l.gutter_left + l.blame_w && x >= l.gutter_left {
            let row = self.row_for_y(ev.position.y);
            if let Some(Some(commit)) = self.blame.as_ref().and_then(|b| b.get(row))
                && !commit.is_uncommitted()
            {
                cx.emit(EditorEvent::OpenCommit(commit.sha.clone()));
            }
            return;
        }
        if self.mode == EditorMode::Full && self.decor.is_none() && !self.chat && x >= text_left - 28. && x < text_left - 18. && self.click_change_mark(ev.position.y, peek, cx) {
            return;
        }
        if self.mode == EditorMode::Full && self.decor.is_none() && x >= text_left - 18. && x < text_left - 2. {
            // Fold chevron.
            let row = self.row_for_y(ev.position.y);
            if self.is_folded(row) || self.foldable_quick(row) {
                return self.toggle_fold(row, cx);
            }
        }
        let in_numbers = self.mode == EditorMode::Full && x < text_left;
        let pos = self.pos_for_point(ev.position);
        self.buf.goal_col = None;
        if !in_numbers && ev.modifiers.platform && ev.click_count <= 1 && self.mode == EditorMode::Full {
            self.link = None;
            return self.go_to_definition(pos, cx);
        }
        if !in_numbers && ev.modifiers.alt && ev.click_count <= 1 {
            if ev.modifiers.shift {
                // ⌥⇧-drag: box selection.
                let (row, col) = self.buf.pos_to_rc(pos);
                let dcol = self.buf.display_col(row, col);
                self.buf.single_cursor();
                self.buf.sel = Sel::at(pos);
                self.drag = Some(DragMode::Column(row, dcol));
            } else {
                // ⌥-click: add a cursor (or remove the one there).
                self.buf.toggle_cursor(pos);
                self.drag = None;
            }
            self.marked = None;
            return cx.notify();
        }
        self.buf.single_cursor();
        if in_numbers {
            let row = self.row_for_y(ev.position.y);
            let range = self.buf.rows_range(row, row);
            self.buf.sel = Sel { anchor: range.start, head: range.end };
            self.drag = Some(DragMode::Line(row));
        } else {
            match ev.click_count {
                0 | 1 => {
                    self.buf.move_to(pos, ev.modifiers.shift);
                    self.drag = Some(DragMode::Char);
                }
                2 => {
                    let r = self.buf.word_range_at(pos);
                    self.buf.sel = Sel { anchor: r.start, head: r.end };
                    self.drag = Some(DragMode::Word(r));
                }
                _ => {
                    let (row, _) = self.buf.pos_to_rc(pos);
                    let range = self.buf.rows_range(row, row);
                    self.buf.sel = Sel { anchor: range.start, head: range.end };
                    self.drag = Some(DragMode::Line(row));
                }
            }
        }
        self.marked = None;
        cx.notify();
    }

    /// The lines sticky scroll pinned: where each is, and its row (tests).
    #[cfg(test)]
    pub fn sticky_view(&self) -> Vec<(Bounds<Pixels>, usize)> {
        self.layout.as_ref().map(|l| l.sticky.iter().map(|(b, r, _)| (*b, *r)).collect()).unwrap_or_default()
    }

    /// Where the minimap was drawn, and the first line on screen (tests).
    #[cfg(test)]
    pub fn minimap_view(&self) -> Option<(Bounds<Pixels>, usize)> {
        let l = self.layout.as_ref()?;
        Some((l.minimap?.bounds, l.lines.first().map(|x| x.0).unwrap_or(0)))
    }

    /// Centers the view on the minimap's line under `y`.
    pub(super) fn scroll_to_minimap(&mut self, y: Pixels) {
        let Some(l) = &self.layout else { return };
        let Some(m) = l.minimap else { return };
        let i = ((y - m.bounds.top()) / px(1.) / MINI_LINE_H).max(0.) as usize;
        let row = (m.first_row + i).min(self.buf.line_count().saturating_sub(1));
        let height = l.bounds.size.height / px(1.);
        self.scroll_y = (self.disp_of(row) as f32 * l.line_h - height / 2.).max(0.);
    }

    pub(super) fn drag_scrollbar(&mut self, y: Pixels) {
        let (Some(grab), Some(l)) = (self.scroll_drag, &self.layout) else { return };
        let Some(sb) = &l.scrollbar else { return };
        let track_h = sb.track.size.height / px(1.);
        let thumb_h = sb.thumb.size.height / px(1.);
        let top = (y - sb.track.top()) / px(1.) - grab;
        let frac = (top / (track_h - thumb_h).max(1.)).clamp(0., 1.);
        self.scroll_y = frac * sb.max_scroll;
    }

    pub(super) fn extend_drag(&mut self, p: Point<Pixels>) {
        let Some(mode) = self.drag.clone() else { return };
        let pos = self.pos_for_point(p);
        match mode {
            DragMode::Char => self.buf.move_to(pos, true),
            DragMode::Column(row0, col0) => {
                let row = self.row_for_y(p.y);
                let col = self.layout.as_ref().map(|l| ((p.x / px(1.) - l.text_left + self.scroll_x) / l.char_w).round().max(0.) as usize).unwrap_or(0);
                self.buf.select_columns((row0, col0), (row, col));
            }
            DragMode::Word(r) => {
                let w = self.buf.word_range_at(pos);
                self.buf.sel = if pos < r.start {
                    Sel { anchor: r.end, head: w.start }
                } else {
                    Sel { anchor: r.start, head: w.end.max(r.end) }
                };
            }
            DragMode::Line(row0) => {
                let (row, _) = self.buf.pos_to_rc(pos);
                self.buf.sel = if row >= row0 {
                    Sel { anchor: self.buf.line_start(row0), head: self.buf.rows_range(row, row).end }
                } else {
                    Sel { anchor: self.buf.rows_range(row0, row0).end, head: self.buf.line_start(row) }
                };
            }
        }
        self.autoscroll = Some(true);
    }

    pub(super) fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.last_mouse = ev.position;
        self.cmd_held = ev.modifiers.platform && !ev.dragging();
        self.update_link(cx);
        if !ev.dragging() {
            self.drag = None;
            self.scroll_drag = None;
            self.minimap_drag = false;
            self.hover_problems(ev.position, cx);
            self.hover_word(ev.position, window, cx);
            return;
        }
        if self.minimap_drag {
            self.scroll_to_minimap(ev.position.y);
            return cx.notify();
        }
        if self.scroll_drag.is_some() {
            self.drag_scrollbar(ev.position.y);
            cx.notify();
            return;
        }
        if self.drag.is_none() {
            return;
        }
        self.extend_drag(ev.position);
        cx.notify();
        let outside = self
            .layout
            .as_ref()
            .is_some_and(|l| ev.position.y < l.bounds.top() || ev.position.y > l.bounds.bottom());
        if outside && self.autoscroll_task.is_none() {
            self.autoscroll_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(16)).await;
                    let keep = this
                        .update(cx, |ed, cx| {
                            let Some(l) = &ed.layout else { return false };
                            let p = ed.last_mouse;
                            if ed.drag.is_none() || (p.y >= l.bounds.top() && p.y <= l.bounds.bottom()) {
                                return false;
                            }
                            ed.extend_drag(p);
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                }
                this.update(cx, |ed, _| ed.autoscroll_task = None).ok();
            }));
        }
    }

    pub(super) fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.drag = None;
        self.scroll_drag = None;
        if std::mem::take(&mut self.minimap_drag) {
            cx.notify();
        }
    }

    pub(super) fn scroll_wheel(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lh = self.line_height();
        let d = ev.delta.pixel_delta(px(lh));
        if self.mode != EditorMode::Full && self.buf.line_count() as f32 * lh <= self.layout.as_ref().map(|l| l.bounds.size.height / px(1.)).unwrap_or(0.) {
            return;
        }
        self.scroll_y -= d.y / px(1.);
        self.scroll_x -= d.x / px(1.);
        self.hover_diag = None;
        self.hover_info = None;
        self.hover_wait = None;
        self.peek = None;
        if let Some(link) = &self.scroll_link {
            let (_, g) = link.get();
            self.link_gen = g + 1;
            link.set((self.scroll_y, self.link_gen));
        }
        cx.stop_propagation();
        cx.notify();
    }

}
