use super::*;

impl Editor {
    // ------------------------------------------------------------ edit plumbing

    pub(super) fn after_move(&mut self, cx: &mut Context<Self>) {
        self.marked = None;
        self.completion = None;
        if self.hover_diag.is_some_and(|(_, _, keyboard)| keyboard) {
            self.hover_diag = None;
        }
        if self.hover_info.as_ref().is_some_and(|h| h.keyboard) {
            self.hover_info = None;
        }
        self.autoscroll = Some(false);
        cx.notify();
    }

    pub(super) fn after_edit(&mut self, cx: &mut Context<Self>) {
        let changes = self.buf.take_changes();
        self.splice_folds(&changes);
        self.splice_blame(&changes);
        self.splice_decorations(&changes);
        self.schedule_highlight(Duration::from_millis(30), cx);
        let delay = if self.diff_role == DiffRole::None { Duration::from_millis(120) } else { Duration::ZERO };
        self.schedule_marks(delay, cx);
        self.autoscroll = Some(false);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    /// A cursor motion, applied to every cursor.
    pub(super) fn motion(&mut self, cx: &mut Context<Self>, f: impl FnMut(&mut Buffer)) {
        self.buf.each_cursor(false, f);
        if !self.folds.is_empty() {
            let (row, _) = self.cursor_rc();
            self.reveal_row(row);
        }
        self.after_move(cx);
    }

    /// Up/down over folded regions: hidden rows are skipped, not opened.
    pub(super) fn vertical(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        if self.wrapped_vertical(delta, extend) {
            let (row, _) = self.cursor_rc();
            self.reveal_row(row);
            return self.after_move(cx);
        }
        if self.folds.is_empty() || self.mode != EditorMode::Full {
            return self.motion(cx, |b| b.move_vertical(delta, extend));
        }
        let step = delta.signum();
        let mut left = delta.abs();
        let last = self.buf.line_count().saturating_sub(1);
        let (mut row, _) = self.cursor_rc();
        let mut moves = 0isize;
        while left > 0 {
            let mut next = row as isize + step;
            while next >= 0 && (next as usize) <= last && self.row_hidden(next as usize) {
                next += step;
            }
            if next < 0 || next as usize > last {
                moves += next - row as isize - step;
                break;
            }
            moves += next - row as isize;
            row = next as usize;
            left -= 1;
        }
        let moves = if moves == 0 { step } else { moves };
        self.buf.each_cursor(false, |b| b.move_vertical(moves, extend));
        self.after_move(cx);
    }

    /// An edit, applied at every cursor as one undo step.
    pub(super) fn edit(&mut self, cx: &mut Context<Self>, f: impl FnMut(&mut Buffer)) {
        if self.read_only {
            return;
        }
        let link = self.tag_link();
        self.buf.each_cursor(false, f);
        self.sync_tag(link);
        self.after_edit(cx);
    }

    /// An edit that must not drag a tag partner along (undo / redo restore both themselves).
    pub(super) fn edit_unlinked(&mut self, cx: &mut Context<Self>, f: impl FnMut(&mut Buffer)) {
        if self.read_only {
            return;
        }
        self.buf.each_cursor(false, f);
        self.after_edit(cx);
    }

    /// A line edit (comment, indent, move…): once per line even with several cursors on it.
    pub(super) fn edit_rows(&mut self, cx: &mut Context<Self>, f: impl FnMut(&mut Buffer)) {
        if self.read_only {
            return;
        }
        self.buf.each_cursor(true, f);
        self.after_edit(cx);
    }

    pub(super) fn page_rows(&self) -> isize {
        self.layout
            .as_ref()
            .map(|l| ((l.bounds.size.height / px(1.)) / l.line_h) as isize - 2)
            .unwrap_or(20)
            .max(1)
    }

    // ------------------------------------------------------------ actions

    pub(super) fn move_left(&mut self, _: &MoveLeft, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_horizontal(false, false)) }
    pub(super) fn move_right(&mut self, _: &MoveRight, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_horizontal(true, false)) }
    pub(super) fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_horizontal(false, true)) }
    pub(super) fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_horizontal(true, true)) }
    pub(super) fn move_word_left(&mut self, _: &MoveWordLeft, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_word(false, false)) }
    pub(super) fn move_word_right(&mut self, _: &MoveWordRight, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_word(true, false)) }
    pub(super) fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_word(false, true)) }
    pub(super) fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_word(true, true)) }
    pub(super) fn move_part_left(&mut self, _: &MovePartLeft, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_part(false, false)) }
    pub(super) fn move_part_right(&mut self, _: &MovePartRight, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_part(true, false)) }
    pub(super) fn select_part_left(&mut self, _: &SelectPartLeft, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_part(false, true)) }
    pub(super) fn select_part_right(&mut self, _: &SelectPartRight, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_part(true, true)) }
    pub(super) fn delete_part_left(&mut self, _: &DeletePartLeft, _: &mut Window, cx: &mut Context<Self>) { self.edit(cx, |b| b.delete_part()) }
    pub(super) fn move_line_start(&mut self, _: &MoveLineStart, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_line_start(false)) }
    pub(super) fn move_line_end(&mut self, _: &MoveLineEnd, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_line_end(false)) }
    pub(super) fn select_line_start(&mut self, _: &SelectLineStart, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_line_start(true)) }
    pub(super) fn select_line_end(&mut self, _: &SelectLineEnd, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_line_end(true)) }
    pub(super) fn move_doc_start(&mut self, _: &MoveDocStart, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_to(0, false)) }
    pub(super) fn move_doc_end(&mut self, _: &MoveDocEnd, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_to(b.len(), false)) }
    pub(super) fn select_doc_start(&mut self, _: &SelectDocStart, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_to(0, true)) }
    pub(super) fn select_doc_end(&mut self, _: &SelectDocEnd, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.move_to(b.len(), true)) }
    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) { self.buf.single_cursor(); self.buf.select_all(); cx.notify() }
    pub(super) fn select_line(&mut self, _: &SelectLine, _: &mut Window, cx: &mut Context<Self>) { self.motion(cx, |b| b.select_line()) }
    pub(super) fn select_next_occurrence(&mut self, _: &SelectNextOccurrence, _: &mut Window, cx: &mut Context<Self>) {
        let start = self.buf.extra.is_empty().then_some(self.scroll_y);
        let added = self.buf.select_next_occurrence();
        if let Some(y) = start {
            let first = self.buf.extra.first().unwrap_or(&self.buf.sel).range();
            self.occurrence_origin = Some((first, y));
        }
        if added {
            self.after_move(cx);
        }
        // ⌘D again once every occurrence is selected: go back to the one the run started on, at
        // the scroll it started at, ready to type.
        if !added && !self.buf.extra.is_empty() {
            if let Some((first, y)) = self.occurrence_origin.clone() {
                self.buf.make_primary(first);
                self.scroll_y = y;
                self.autoscroll = None;
                cx.notify();
            }
        }
    }
    pub(super) fn select_all_occurrences(&mut self, _: &SelectAllOccurrences, _: &mut Window, cx: &mut Context<Self>) {
        self.buf.select_all_occurrences();
        self.after_move(cx);
    }
    pub(super) fn add_cursor_above(&mut self, _: &AddCursorAbove, _: &mut Window, cx: &mut Context<Self>) {
        self.buf.add_cursor_vertical(false);
        self.after_move(cx);
    }
    pub(super) fn add_cursor_below(&mut self, _: &AddCursorBelow, _: &mut Window, cx: &mut Context<Self>) {
        self.buf.add_cursor_vertical(true);
        self.after_move(cx);
    }
    pub(super) fn split_selection_into_lines(&mut self, _: &SplitSelectionIntoLines, _: &mut Window, cx: &mut Context<Self>) {
        self.buf.split_selection_into_lines();
        self.after_move(cx);
    }

    pub(super) fn grow_state(&self) -> (u64, Sel, Vec<Sel>) {
        (self.buf.version(), self.buf.sel, self.buf.extra.clone())
    }
    pub(super) fn grow_selection(&mut self, _: &GrowSelection, _: &mut Window, cx: &mut Context<Self>) {
        if self.grow_state() != self.grow_after {
            self.grow.clear();
        }
        let before = (self.buf.sel, self.buf.extra.clone());
        let lang = self.lang.or_else(|| self.path.as_deref().and_then(highlight::detect));
        if crate::grow::grow(&mut self.buf, lang) {
            self.grow.push(before);
            self.grow_after = self.grow_state();
            self.after_move(cx);
        }
    }
    pub(super) fn shrink_selection(&mut self, _: &ShrinkSelection, _: &mut Window, cx: &mut Context<Self>) {
        if self.grow_state() != self.grow_after {
            self.grow.clear();
        }
        if let Some((sel, extra)) = self.grow.pop() {
            (self.buf.sel, self.buf.extra) = (sel, extra);
            self.grow_after = self.grow_state();
            self.after_move(cx);
        }
    }

    /// A text command (`:sort`, `:snake`…) on the lines or selections here.
    pub fn text_command(&mut self, cmd: crate::textcmd::Cmd, cx: &mut Context<Self>) {
        let version = self.buf.version();
        if !self.read_only {
            crate::textcmd::run(&mut self.buf, cmd);
        }
        if self.buf.version() != version {
            self.after_edit(cx);
        }
    }

    /// Where the view is (cursor row and column, scroll), to come back to it.
    pub fn view_state(&self) -> (usize, usize, f32) {
        let (row, col) = self.cursor_rc();
        (row, col, self.scroll_y)
    }

    pub fn restore_view(&mut self, (row, col, scroll): (usize, usize, f32), cx: &mut Context<Self>) {
        self.go_to(row, col, cx);
        self.scroll_y = scroll;
        self.center_on_next_layout = false;
        self.autoscroll = None;
    }

    pub(super) fn move_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.completion {
            c.sel = c.sel.checked_sub(1).unwrap_or(c.shown.len() - 1);
            return cx.notify();
        }
        if self.mode == EditorMode::SingleLine {
            return cx.emit(EditorEvent::Up);
        }
        self.vertical(-1, false, cx)
    }
    pub(super) fn move_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.completion {
            c.sel = (c.sel + 1) % c.shown.len();
            return cx.notify();
        }
        if self.mode == EditorMode::SingleLine {
            return cx.emit(EditorEvent::Down);
        }
        self.vertical(1, false, cx)
    }
    pub(super) fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) { self.vertical(-1, true, cx) }
    pub(super) fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) { self.vertical(1, true, cx) }
    pub(super) fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        let n = self.page_rows();
        self.scroll_y -= n as f32 * self.line_height();
        self.motion(cx, |b| b.move_vertical(-n, false))
    }
    pub(super) fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        let n = self.page_rows();
        self.scroll_y += n as f32 * self.line_height();
        self.motion(cx, |b| b.move_vertical(n, false))
    }
    /// ⌃⌘↑ / ⌃⌘↓ (and ⌃⌥↑ / ⌃⌥↓): scroll the view a few lines, leaving the cursor where it is.
    pub(super) fn scroll_line_up(&mut self, _: &ScrollLineUp, _: &mut Window, cx: &mut Context<Self>) {
        // In one-line inputs (finder, command line, search) this moves through the options.
        if self.mode == EditorMode::SingleLine {
            return cx.emit(EditorEvent::Up);
        }
        self.scroll_y = (self.scroll_y - self.line_height() * SCROLL_STEP).max(0.);
        cx.notify();
    }
    pub(super) fn scroll_line_down(&mut self, _: &ScrollLineDown, _: &mut Window, cx: &mut Context<Self>) {
        if self.mode == EditorMode::SingleLine {
            return cx.emit(EditorEvent::Down);
        }
        self.scroll_y += self.line_height() * SCROLL_STEP;
        cx.notify();
    }

    pub(super) fn select_page_up(&mut self, _: &SelectPageUp, _: &mut Window, cx: &mut Context<Self>) { let n = self.page_rows(); self.motion(cx, |b| b.move_vertical(-n, true)) }
    pub(super) fn select_page_down(&mut self, _: &SelectPageDown, _: &mut Window, cx: &mut Context<Self>) { let n = self.page_rows(); self.motion(cx, |b| b.move_vertical(n, true)) }

    pub(super) fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |b| b.backspace());
        if self.completion.is_some() {
            self.refresh_completion(false);
        }
    }
    pub(super) fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) { self.edit(cx, |b| b.delete_forward()) }
    pub(super) fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) { self.edit(cx, |b| b.delete_word(false)) }
    pub(super) fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) { self.edit(cx, |b| b.delete_word(true)) }
    pub(super) fn delete_to_line_start(&mut self, _: &DeleteToLineStart, _: &mut Window, cx: &mut Context<Self>) { self.edit(cx, |b| b.delete_to_line_start()) }
    pub(super) fn kill_line(&mut self, _: &KillLine, _: &mut Window, cx: &mut Context<Self>) {
        let (row, _) = self.cursor_rc();
        let line_end = self.buf.line_start(row) + self.buf.line_len(row);
        let killed = self.buf.slice(self.buf.sel.head..line_end);
        if !killed.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(killed));
        }
        self.edit(cx, |b| b.kill_line())
    }

    pub(super) fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        // In a chat box, a suggestion already typed out in full (`/clear`) leaves Enter to send.
        let typed_out = self.chat && self.completion.as_ref().is_some_and(|c| c.shown.get(c.sel).is_some_and(|&ix| c.items[ix].label == c.ctx.prefix()));
        if typed_out {
            self.completion = None;
        }
        if self.completion.is_some() {
            if !self.enter_submits {
                return self.accept_completion(cx);
            }
            self.completion = None;
        }
        match self.mode {
            EditorMode::SingleLine => cx.emit(EditorEvent::Submit),
            EditorMode::MultiLine if self.chat && !window.modifiers().shift => cx.emit(EditorEvent::Submit),
            _ => {
                let markdown = self.lang == Some(Lang::Markdown);
                self.edit(cx, |b| {
                    if !(markdown && b.newline_markdown()) {
                        b.newline()
                    }
                })
            }
        }
    }
    pub(super) fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        match self.mode {
            EditorMode::Full => self.edit(cx, |b| b.newline_below()),
            _ => cx.emit(EditorEvent::Submit),
        }
    }
    pub(super) fn newline_above(&mut self, _: &NewlineAbove, _: &mut Window, cx: &mut Context<Self>) {
        if self.mode == EditorMode::Full {
            self.edit(cx, |b| b.newline_above())
        }
    }
    pub(super) fn indent(&mut self, _: &Indent, _: &mut Window, cx: &mut Context<Self>) {
        if self.try_emmet(cx) {
            return;
        }
        if self.completion.is_some() {
            return self.accept_completion(cx);
        }
        if self.md_table_tab(false, cx) {
            return;
        }
        match self.mode {
            EditorMode::SingleLine => cx.emit(EditorEvent::Tab),
            _ => self.edit_rows(cx, |b| b.indent_lines(false)),
        }
    }
    pub(super) fn outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        if self.md_table_tab(true, cx) {
            return;
        }
        if self.mode != EditorMode::SingleLine {
            self.edit_rows(cx, |b| b.indent_lines(true))
        }
    }
    pub(super) fn move_line_up(&mut self, _: &MoveLineUp, _: &mut Window, cx: &mut Context<Self>) { self.edit_rows(cx, |b| b.move_lines(false)) }
    pub(super) fn move_line_down(&mut self, _: &MoveLineDown, _: &mut Window, cx: &mut Context<Self>) { self.edit_rows(cx, |b| b.move_lines(true)) }
    pub(super) fn duplicate_line_down(&mut self, _: &DuplicateLineDown, _: &mut Window, cx: &mut Context<Self>) { self.edit_rows(cx, |b| b.duplicate_lines(true)) }
    pub(super) fn duplicate_line_up(&mut self, _: &DuplicateLineUp, _: &mut Window, cx: &mut Context<Self>) { self.edit_rows(cx, |b| b.duplicate_lines(false)) }
    pub(super) fn delete_line(&mut self, _: &DeleteLine, _: &mut Window, cx: &mut Context<Self>) { self.edit_rows(cx, |b| b.delete_lines()) }
    pub(super) fn toggle_comment(&mut self, _: &ToggleComment, _: &mut Window, cx: &mut Context<Self>) {
        match tools::comment_style(self.path.as_deref()) {
            tools::CommentStyle::Line(prefix) => self.edit_rows(cx, |b| b.toggle_comment(prefix)),
            tools::CommentStyle::Block(open, close) => self.edit_rows(cx, |b| b.toggle_block_comment(open, close)),
        }
    }

    pub(super) fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) { self.buf.single_cursor(); self.edit_unlinked(cx, |b| { b.undo(); }) }
    pub(super) fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) { self.buf.single_cursor(); self.edit_unlinked(cx, |b| { b.redo(); }) }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.secret {
            return;
        }
        if !self.buf.extra.is_empty() {
            // One line per cursor; pasting with the same number of cursors puts one at each.
            let parts: Vec<String> = self.buf.all_sels().iter().map(|s| self.buf.slice(s.range())).collect();
            self.line_copy = None;
            return cx.write_to_clipboard(ClipboardItem::new_string(parts.join("\n")));
        }
        let text = if self.buf.sel.is_empty() {
            let (row, _) = self.cursor_rc();
            let line = format!("{}\n", self.buf.line(row));
            self.line_copy = Some(line.clone());
            line
        } else {
            self.line_copy = None;
            self.buf.slice(self.buf.sel.range())
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    pub(super) fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.secret {
            return;
        }
        self.copy(&Copy, window, cx);
        if !self.buf.extra.is_empty() {
            return self.edit(cx, |b| b.insert(""));
        }
        if self.buf.sel.is_empty() {
            self.edit_rows(cx, |b| b.delete_lines())
        } else {
            self.edit(cx, |b| b.insert(""))
        }
    }
    pub(super) fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if self.md_paste_picture(cx) {
            return;
        }
        let clip = cx.read_from_clipboard();
        let Some(mut text) = clip.and_then(|c| c.text()) else { return };
        if self.mode == EditorMode::SingleLine {
            text = text.replace(['\n', '\r'], " ");
        }
        let text = text.replace("\r\n", "\n");
        let cursors = self.buf.extra.len() + 1;
        let lines: Vec<&str> = text.split('\n').collect();
        if cursors > 1 && lines.len() == cursors {
            // Cursors are visited last-first, so hand out the lines from the end.
            let mut next = cursors;
            return self.edit(cx, |b| {
                next -= 1;
                b.insert(lines[next]);
            });
        }
        if self.buf.sel.is_empty() && self.line_copy.as_deref() == Some(text.as_str()) {
            // A whole line copied with an empty selection is pasted above the current line.
            let (row, col) = self.cursor_rc();
            let start = self.buf.line_start(row);
            let after = Sel::at(self.buf.rc_to_pos(row, col) + text.chars().count());
            return self.edit(cx, |b| b.replace(start..start, &text, Some(after), crate::buffer::EditKind::Other));
        }
        self.edit(cx, |b| b.insert(&text))
    }

    pub(super) fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        if self.completion.take().is_some() | self.hover_diag.take().is_some() | self.hover_info.take().is_some() | self.peek.take().is_some() {
            return cx.notify();
        }
        if !self.buf.extra.is_empty() {
            self.buf.single_cursor();
            return cx.notify();
        }
        if self.mode == EditorMode::Full && (!self.buf.sel.is_empty() || self.search.is_some()) {
            self.buf.sel = Sel::at(self.buf.sel.head);
            self.search = None;
            cx.notify();
        } else {
            cx.emit(EditorEvent::Cancel);
        }
    }

    pub(super) fn show_character_palette(&mut self, _: &ShowCharacterPalette, window: &mut Window, _: &mut Context<Self>) {
        window.show_character_palette();
    }

}

// ---------------------------------------------------------------- input handler (typing, IME)

impl EntityInputHandler for Editor {
    fn text_for_range(&mut self, range_utf16: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let r = self.chars_from_utf16(&range_utf16);
        actual.replace(self.utf16_from_chars(&r));
        Some(self.buf.slice(r))
    }

    fn selected_text_range(&mut self, _ignore_disabled: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16_from_chars(&self.buf.sel.range()),
            reversed: self.buf.sel.head < self.buf.sel.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.utf16_from_chars(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let range_utf16_none = range_utf16.is_none() && self.marked.is_none();
        let typed_at_cursors = range_utf16_none && !self.buf.extra.is_empty();
        let range = range_utf16
            .map(|r| self.chars_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or(self.buf.sel.range());
        self.marked = None;
        let text = if self.mode == EditorMode::SingleLine { text.replace('\n', " ") } else { text.to_string() };
        let code = (self.mode == EditorMode::Full || self.pairs) && range_utf16_none;
        if typed_at_cursors {
            return self.edit(cx, |b| if code { b.type_char(&text) } else { b.insert(&text) });
        }
        self.buf.single_cursor();
        self.buf.sel = Sel { anchor: range.start, head: range.end };
        let link = self.tag_link();
        if code {
            self.buf.type_char(&text);
            self.sync_tag(link);
            self.after_type(&text);
        } else {
            self.buf.insert(&text);
            self.sync_tag(link);
        }
        self.after_edit(cx);
    }

    fn replace_and_mark_text_in_range(&mut self, range_utf16: Option<Range<usize>>, text: &str, new_sel_utf16: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let range = range_utf16
            .map(|r| self.chars_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or(self.buf.sel.range());
        self.buf.sel = Sel { anchor: range.start, head: range.end };
        self.buf.insert(text);
        let n = text.chars().count();
        self.marked = (n > 0).then(|| range.start..range.start + n);
        if let Some(sel) = new_sel_utf16 {
            let local: Vec<u16> = text.encode_utf16().collect();
            let to_chars = |u: usize| String::from_utf16_lossy(&local[..u.min(local.len())]).chars().count();
            self.buf.sel = Sel { anchor: range.start + to_chars(sel.start), head: range.start + to_chars(sel.end) };
        }
        self.after_edit(cx);
    }

    fn bounds_for_range(&mut self, range_utf16: Range<usize>, _element_bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let l = self.layout.as_ref()?;
        let r = self.chars_from_utf16(&range_utf16);
        let (row, col) = self.buf.pos_to_rc(r.start);
        let x = l.text_left - self.scroll_x + self.buf.display_col(row, col) as f32 * l.char_w;
        let y = l.bounds.top() / px(1.) + l.pad_top + row as f32 * l.line_h - self.scroll_y;
        Some(Bounds::new(point(px(x), px(y)), size(px(l.char_w), px(l.line_h))))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let pos = self.pos_for_point(point);
        Some(self.buf.rope.char_to_utf16_cu(pos))
    }
}

impl Editor {
    pub(super) fn chars_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let total = self.buf.rope.len_utf16_cu();
        self.buf.rope.utf16_cu_to_char(r.start.min(total))..self.buf.rope.utf16_cu_to_char(r.end.min(total))
    }

    pub(super) fn utf16_from_chars(&self, r: &Range<usize>) -> Range<usize> {
        let len = self.buf.len();
        self.buf.rope.char_to_utf16_cu(r.start.min(len))..self.buf.rope.char_to_utf16_cu(r.end.min(len))
    }
}

impl Editor {
    // ------------------------------------------------------------ linked tags, abbreviations

    /// The tag name the cursor is in, with the matching tag that should follow it (one cursor).
    pub(super) fn tag_link(&self) -> Option<complete::TagLink> {
        let fl = self.flavor()?;
        if !self.buf.extra.is_empty() || self.read_only {
            return None;
        }
        complete::tag_link(&self.buf, self.buf.sel.range(), fl)
    }

    /// After an edit inside a tag name: the matching tag gets the same name, in the same undo step.
    pub(super) fn sync_tag(&mut self, link: Option<complete::TagLink>) {
        if let Some(link) = link
            && let Some((range, name)) = complete::linked_rename(&self.buf, &link)
        {
            self.buf.replace_linked(range, &name);
        }
    }

    /// Tab right after an abbreviation (`View.card>Text*2`) in JSX or HTML: expands it.
    pub(super) fn try_emmet(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(fl) = self.flavor() else { return false };
        if fl == Flavor::Script || self.read_only || !self.buf.extra.is_empty() || !self.buf.sel.is_empty() {
            return false;
        }
        let pos = self.buf.sel.head;
        let (row, col) = self.buf.pos_to_rc(pos);
        let line: Vec<char> = self.buf.line(row).chars().collect();
        if line.get(col).is_some_and(|c| !c.is_whitespace() && !matches!(c, ')' | '}' | ']' | ';' | ',')) {
            return false;
        }
        let before: String = line[..col.min(line.len())].iter().collect();
        let start_col = emmet::abbreviation_start(&before);
        if start_col >= col {
            return false;
        }
        let start = self.buf.line_start(row) + start_col;
        if complete::emmet_blocked(&self.buf, start) {
            return false;
        }
        // In scripts, only where markup can start (`const x = a.b` stays code).
        let lead: String = line[..start_col].iter().collect();
        let lead = lead.trim_end();
        let markup_spot = lead.is_empty() || lead.ends_with(['(', '>', '{', '?', ':']) || ["return", "&&", "||", "=>"].iter().any(|w| lead.ends_with(w));
        if fl == Flavor::Jsx && !markup_spot {
            return false;
        }
        let target = match fl {
            Flavor::Html => emmet::Target::Html,
            _ if complete::is_react_native(&self.buf) => emmet::Target::ReactNative,
            _ => emmet::Target::Jsx,
        };
        let abbr: String = line[start_col..col].iter().collect();
        // With suggestions open, Tab picks one, unless what's typed is clearly an abbreviation.
        if self.completion.is_some() && !abbr.contains(['.', '#', '>', '+', '*', '[', '{', '^', '(']) {
            return false;
        }
        let base: String = line.iter().take_while(|c| **c == ' ' || **c == '\t').collect();
        let Some((text, cursor)) = emmet::expand(&abbr, target, &self.buf.indent, &base) else { return false };
        self.completion = None;
        self.buf.replace(start..pos, &text, Some(Sel::at(start + cursor)), crate::buffer::EditKind::Other);
        self.after_edit(cx);
        true
    }
}
