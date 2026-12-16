//! Text buffer: a rope plus a main selection (and extra cursors), undo/redo and all cursor motions.
//! Positions are char indices into the rope.

use ropey::Rope;
use std::ops::Range;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
}

impl Sel {
    pub fn at(pos: usize) -> Self {
        Self { anchor: pos, head: pos }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// A merge conflict block, by rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub start: usize,
    pub base: Option<usize>,
    pub mid: usize,
    pub end: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    Insert,
    Delete,
    Other,
}

struct Edit {
    at: usize,
    old: String,
    new: String,
}

struct Txn {
    edits: Vec<Edit>,
    before: Sel,
    after: Sel,
    kind: EditKind,
    time: Instant,
}

/// Rows touched by an edit: `start..=old_end` became `start..=new_end`.
#[derive(Clone, Copy, Debug)]
pub struct RowChange {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
    Newline,
}

fn class(c: char) -> CharClass {
    if c == '\n' {
        CharClass::Newline
    } else if c.is_whitespace() {
        CharClass::Space
    } else if c.is_alphanumeric() || c == '_' || c == '$' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

/// What a char is for moving by the parts of a name (camelCase, snake_case).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Upper,
    Lower,
    Digit,
    Under,
    Other(CharClass),
}

fn part(c: char) -> Part {
    if c == '_' || c == '$' {
        Part::Under
    } else if c.is_uppercase() {
        Part::Upper
    } else if c.is_lowercase() {
        Part::Lower
    } else if c.is_numeric() {
        Part::Digit
    } else {
        Part::Other(class(c))
    }
}

pub struct Buffer {
    pub rope: Rope,
    pub sel: Sel,
    /// Extra cursors (multi-cursor), besides the main `sel`. Never overlapping.
    pub extra: Vec<Sel>,
    /// ⌘D started on an empty selection: next occurrences must be whole words.
    pub occurrence_word: bool,
    /// Inside `each_cursor`: every edit gets its own undo entry, grouped afterwards.
    grouping: bool,
    pub goal_col: Option<usize>,
    version: u64,
    saved_version: u64,
    undo: Vec<Txn>,
    redo: Vec<Txn>,
    pub crlf: bool,
    pub indent: String,
    pub tab_width: usize,
    changes: Vec<RowChange>,
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        let crlf = text.contains("\r\n");
        let text = if crlf { text.replace("\r\n", "\n") } else { text.to_string() };
        let indent = detect_indent(&text);
        Self {
            rope: Rope::from_str(&text),
            sel: Sel::default(),
            extra: Vec::new(),
            occurrence_word: false,
            grouping: false,
            goal_col: None,
            version: 0,
            saved_version: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            crlf,
            indent,
            tab_width: 4,
            changes: Vec::new(),
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// New text in place of this buffer's, unmodified, its version moving on from this one so
    /// what was worked out from the old text (wrapping, colours) isn't taken for the new.
    pub fn replaced(&self, text: &str) -> Self {
        let mut b = Self::new(text);
        b.version = self.version + 1;
        b.saved_version = b.version;
        b
    }

    pub fn is_dirty(&self) -> bool {
        self.version != self.saved_version
    }

    pub fn mark_saved(&mut self) {
        self.saved_version = self.version;
    }

    pub fn take_changes(&mut self) -> Vec<RowChange> {
        std::mem::take(&mut self.changes)
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn text_for_disk(&self) -> String {
        let text = self.rope.to_string();
        if self.crlf { text.replace('\n', "\r\n") } else { text }
    }

    /// Replaces the whole text (e.g. after an external change or a formatter),
    /// as one undoable step, keeping the cursor on the same line/column.
    pub fn set_text(&mut self, text: &str, undoable: bool) {
        let text = text.replace("\r\n", "\n");
        if text == self.text() {
            return;
        }
        self.extra.clear();
        let (row, col) = self.pos_to_rc(self.sel.head);
        if undoable {
            let len = self.len();
            self.replace(0..len, &text, None, EditKind::Other);
        } else {
            let old_end = self.line_count().saturating_sub(1);
            self.rope = Rope::from_str(&text);
            self.undo.clear();
            self.redo.clear();
            self.version += 1;
            self.changes.push(RowChange { start: 0, old_end, new_end: self.line_count().saturating_sub(1) });
        }
        let row = row.min(self.line_count().saturating_sub(1));
        self.sel = Sel::at(self.rc_to_pos(row, col));
    }

    pub fn len(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn line(&self, row: usize) -> String {
        if row >= self.line_count() {
            return String::new();
        }
        let mut s = self.rope.line(row).to_string();
        if s.ends_with('\n') {
            s.pop();
        }
        s
    }

    pub fn line_len(&self, row: usize) -> usize {
        if row >= self.line_count() {
            return 0;
        }
        let line = self.rope.line(row);
        let n = line.len_chars();
        if n > 0 && line.char(n - 1) == '\n' { n - 1 } else { n }
    }

    pub fn line_start(&self, row: usize) -> usize {
        self.rope.line_to_char(row.min(self.line_count()))
    }

    pub fn pos_to_rc(&self, pos: usize) -> (usize, usize) {
        let pos = pos.min(self.len());
        let row = self.rope.char_to_line(pos);
        (row, pos - self.rope.line_to_char(row))
    }

    pub fn rc_to_pos(&self, row: usize, col: usize) -> usize {
        let row = row.min(self.line_count().saturating_sub(1));
        self.line_start(row) + col.min(self.line_len(row))
    }

    pub fn char_at(&self, pos: usize) -> Option<char> {
        (pos < self.len()).then(|| self.rope.char(pos))
    }

    pub fn slice(&self, range: Range<usize>) -> String {
        let end = range.end.min(self.len());
        let start = range.start.min(end);
        self.rope.slice(start..end).to_string()
    }

    // ------------------------------------------------------------ display columns

    /// Column on screen for a char column, with tabs expanded.
    pub fn display_col(&self, row: usize, col: usize) -> usize {
        let mut d = 0;
        for (i, ch) in self.line(row).chars().enumerate() {
            if i >= col {
                break;
            }
            d = if ch == '\t' { (d / self.tab_width + 1) * self.tab_width } else { d + 1 };
        }
        d
    }

    pub fn col_for_display(&self, row: usize, target: usize) -> usize {
        let mut d = 0;
        for (i, ch) in self.line(row).chars().enumerate() {
            let next = if ch == '\t' { (d / self.tab_width + 1) * self.tab_width } else { d + 1 };
            if next > target {
                return if target - d > (next - d) / 2 { i + 1 } else { i };
            }
            d = next;
        }
        self.line_len(row)
    }

    /// The line as displayed (tabs expanded) and the byte offset in it of every char column.
    pub fn display_line(&self, row: usize) -> (String, Vec<usize>) {
        expand_tabs(&self.line(row), self.tab_width)
    }

    // ------------------------------------------------------------ editing core

    pub fn replace(&mut self, range: Range<usize>, text: &str, sel_after: Option<Sel>, kind: EditKind) {
        let range = range.start.min(self.len())..range.end.min(self.len());
        let before = self.sel;
        let old = self.slice(range.clone());
        let start_row = self.rope.char_to_line(range.start);
        let old_end = self.rope.char_to_line(range.end);
        self.rope.remove(range.clone());
        self.rope.insert(range.start, text);
        let new_end = start_row + text.matches('\n').count();
        self.changes.push(RowChange { start: start_row, old_end, new_end });
        let after = sel_after.unwrap_or_else(|| Sel::at(range.start + text.chars().count()));
        self.sel = after;
        self.goal_col = None;
        self.version += 1;
        self.redo.clear();

        let edit = Edit { at: range.start, old, new: text.to_string() };
        let now = Instant::now();
        if let Some(last) = self.undo.last_mut()
            && !self.grouping
            && kind != EditKind::Other
            && last.kind == kind
            && last.after == before
            && now.duration_since(last.time) < Duration::from_millis(1000)
            && !(kind == EditKind::Insert && text.contains('\n'))
        {
            last.edits.push(edit);
            last.after = after;
            last.time = now;
            return;
        }
        self.undo.push(Txn { edits: vec![edit], before, after, kind, time: now });
        if self.undo.len() > 2000 {
            self.undo.remove(0);
        }
    }

    /// An edit that belongs to the one just made (a closing tag renamed along with its opening
    /// tag): same undo step, and the cursors keep their place in the text.
    pub fn replace_linked(&mut self, range: Range<usize>, text: &str) {
        let range = range.start.min(self.len())..range.end.min(self.len());
        let old = self.slice(range.clone());
        let delta = text.chars().count() as isize - old.chars().count() as isize;
        let shift = |p: usize| if p >= range.end { (p as isize + delta).max(0) as usize } else { p };
        let start_row = self.rope.char_to_line(range.start);
        let old_end = self.rope.char_to_line(range.end);
        self.rope.remove(range.clone());
        self.rope.insert(range.start, text);
        self.changes.push(RowChange { start: start_row, old_end, new_end: start_row + text.matches('\n').count() });
        self.sel = Sel { anchor: shift(self.sel.anchor), head: shift(self.sel.head) };
        for s in self.extra.iter_mut() {
            *s = Sel { anchor: shift(s.anchor), head: shift(s.head) };
        }
        self.version += 1;
        self.redo.clear();
        let edit = Edit { at: range.start, old, new: text.to_string() };
        match self.undo.last_mut() {
            Some(last) => {
                last.edits.push(edit);
                last.after = self.sel;
            }
            None => self.undo.push(Txn { edits: vec![edit], before: self.sel, after: self.sel, kind: EditKind::Other, time: Instant::now() }),
        }
    }

    pub fn undo(&mut self) -> bool {
        self.extra.clear();
        let Some(txn) = self.undo.pop() else { return false };
        for e in txn.edits.iter().rev() {
            let n = e.new.chars().count();
            let start_row = self.rope.char_to_line(e.at);
            let old_end = self.rope.char_to_line(e.at + n);
            self.rope.remove(e.at..e.at + n);
            self.rope.insert(e.at, &e.old);
            self.changes.push(RowChange { start: start_row, old_end, new_end: start_row + e.old.matches('\n').count() });
        }
        self.sel = txn.before;
        self.version += 1;
        self.redo.push(txn);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.extra.clear();
        let Some(txn) = self.redo.pop() else { return false };
        for e in &txn.edits {
            let n = e.old.chars().count();
            let start_row = self.rope.char_to_line(e.at);
            let old_end = self.rope.char_to_line(e.at + n);
            self.rope.remove(e.at..e.at + n);
            self.rope.insert(e.at, &e.new);
            self.changes.push(RowChange { start: start_row, old_end, new_end: start_row + e.new.matches('\n').count() });
        }
        self.sel = txn.after;
        self.version += 1;
        self.undo.push(txn);
        true
    }

    // ------------------------------------------------------------ multi-cursor

    /// Main selection and extra cursors, sorted by position.
    pub fn all_sels(&self) -> Vec<Sel> {
        let mut all: Vec<Sel> = std::iter::once(self.sel).chain(self.extra.iter().copied()).collect();
        all.sort_by_key(|s| s.range().start);
        all
    }

    /// Runs a single-cursor operation once per cursor, last cursor first so earlier positions
    /// stay valid, and makes the whole thing one undo step. With `rows`, cursors sharing a row
    /// with one already handled are skipped (line operations like comment or indent).
    pub fn each_cursor(&mut self, rows: bool, mut f: impl FnMut(&mut Buffer)) {
        if self.extra.is_empty() {
            return f(self);
        }
        let mut all: Vec<(Sel, bool)> = std::iter::once((self.sel, true)).chain(self.extra.iter().map(|s| (*s, false))).collect();
        all.sort_by_key(|(s, _)| std::cmp::Reverse(s.range().start));
        let before = self.sel;
        let undo_len = self.undo.len();
        let goal = self.goal_col;
        let mut done: Vec<(Sel, bool)> = Vec::with_capacity(all.len());
        let mut handled_rows: Vec<(usize, usize)> = Vec::new();
        self.grouping = true;
        for (s, primary) in all {
            self.sel = s;
            if rows {
                let span = self.selected_rows();
                if handled_rows.iter().any(|(a, b)| span.0 <= *b && *a <= span.1) {
                    continue;
                }
                handled_rows.push(span);
            }
            self.goal_col = if primary { goal } else { None };
            let len0 = self.len() as isize;
            f(self);
            let delta = self.len() as isize - len0;
            if delta != 0 {
                // The edit happened before every cursor handled so far: shift them.
                let shift = |p: usize| (p as isize + delta).max(0) as usize;
                for (d, _) in done.iter_mut() {
                    *d = Sel { anchor: shift(d.anchor), head: shift(d.head) };
                }
            }
            done.push((self.sel, primary));
        }
        self.grouping = false;
        let primary_goal = self.goal_col;
        self.sel = done.iter().find(|(_, p)| *p).map(|(s, _)| *s).unwrap_or(before);
        self.extra = done.iter().filter(|(_, p)| !*p).map(|(s, _)| *s).collect();
        self.goal_col = primary_goal.or(goal);
        self.merge_cursors();
        if self.undo.len() > undo_len {
            // One undo step for all cursors.
            let txns: Vec<Txn> = self.undo.drain(undo_len..).collect();
            let kind = if txns.iter().all(|t| t.kind == txns[0].kind) { txns[0].kind } else { EditKind::Other };
            let edits: Vec<Edit> = txns.into_iter().flat_map(|t| t.edits).collect();
            let now = Instant::now();
            // Keep typing at several cursors in one undo step, like with one cursor.
            if let Some(last) = self.undo.last_mut()
                && kind != EditKind::Other
                && last.kind == kind
                && last.after == before
                && now.duration_since(last.time) < Duration::from_millis(1000)
            {
                last.edits.extend(edits);
                last.after = self.sel;
                last.time = now;
            } else {
                self.undo.push(Txn { edits, before, after: self.sel, kind, time: now });
            }
        }
    }

    /// Drops cursors that ended up overlapping (or on the same spot) after a motion or edit.
    pub fn merge_cursors(&mut self) {
        let len = self.len();
        let clamp = |s: Sel| Sel { anchor: s.anchor.min(len), head: s.head.min(len) };
        let mut all: Vec<(Sel, bool)> = self.extra.iter().map(|s| (clamp(*s), false)).chain(std::iter::once((clamp(self.sel), true))).collect();
        all.sort_by_key(|(s, _)| (s.range().start, s.range().end));
        let mut out: Vec<(Sel, bool)> = Vec::with_capacity(all.len());
        for (s, primary) in all {
            if let Some((last, last_primary)) = out.last_mut() {
                let (lr, r) = (last.range(), s.range());
                if r.start < lr.end || r == lr {
                    let m = lr.start..lr.end.max(r.end);
                    let forward = if primary { s.anchor <= s.head } else { last.anchor <= last.head };
                    *last = if forward { Sel { anchor: m.start, head: m.end } } else { Sel { anchor: m.end, head: m.start } };
                    *last_primary |= primary;
                    continue;
                }
            }
            out.push((s, primary));
        }
        let ix = out.iter().position(|(_, p)| *p).unwrap_or(0);
        self.sel = out.remove(ix).0;
        self.extra = out.into_iter().map(|(s, _)| s).collect();
    }

    /// Collapses to the main cursor.
    pub fn single_cursor(&mut self) {
        self.extra.clear();
    }

    /// Adds a cursor at `pos`, or removes the one already there (⌥-click).
    pub fn toggle_cursor(&mut self, pos: usize) {
        if let Some(i) = self.extra.iter().position(|s| s.range().contains(&pos) || s.head == pos) {
            self.extra.remove(i);
            return;
        }
        if self.sel.head == pos && self.sel.is_empty() && !self.extra.is_empty() {
            self.sel = self.extra.pop().unwrap();
            return;
        }
        self.extra.push(self.sel);
        self.sel = Sel::at(pos);
        self.merge_cursors();
    }

    /// A cursor on the line above the top one, or below the bottom one, in the same column
    /// (the one the cursor was moved with, across short lines); it becomes the main cursor.
    pub fn add_cursor_vertical(&mut self, down: bool) {
        let all = self.all_sels();
        let edge = if down { all.last() } else { all.first() }.copied().unwrap_or(self.sel);
        let (row, col) = self.pos_to_rc(edge.head);
        let target = if down { row + 1 } else { row.wrapping_sub(1) };
        if target >= self.line_count() {
            return;
        }
        let goal = if edge == self.sel { self.goal_col } else { None }.unwrap_or_else(|| self.display_col(row, col));
        self.extra.push(self.sel);
        self.sel = Sel::at(self.rc_to_pos(target, self.col_for_display(target, goal)));
        self.merge_cursors();
        self.goal_col = Some(goal);
    }

    /// One cursor at the end of each line a selection covers (selections inside a line stay).
    pub fn split_selection_into_lines(&mut self) {
        let mut out = Vec::new();
        for s in self.all_sels() {
            let r = s.range();
            let (a, _) = self.pos_to_rc(r.start);
            let (mut z, zcol) = self.pos_to_rc(r.end);
            if z > a && zcol == 0 {
                z -= 1;
            }
            if a == z {
                out.push(s);
            } else {
                out.extend((a..=z).map(|row| Sel::at(self.line_start(row) + self.line_len(row))));
            }
        }
        self.sel = out.pop().unwrap_or(self.sel);
        self.extra = out;
        self.merge_cursors();
        self.goal_col = None;
    }

    fn occurrences(&self, needle: &str, whole_word: bool) -> Vec<Range<usize>> {
        if needle.is_empty() {
            return Vec::new();
        }
        let text = self.text();
        let n = needle.chars().count();
        let mut out = Vec::new();
        let mut char_ix = 0;
        let mut last_byte = 0;
        for (b, _) in text.match_indices(needle) {
            char_ix += text[last_byte..b].chars().count();
            last_byte = b;
            let r = char_ix..char_ix + n;
            let is_word = |p: Option<char>| p.is_some_and(|c| class(c) == CharClass::Word);
            if whole_word && (is_word(r.start.checked_sub(1).and_then(|p| self.char_at(p))) || is_word(self.char_at(r.end))) {
                continue;
            }
            out.push(r);
        }
        out
    }

    /// ⌘D: selects the word under the cursor, then each next occurrence of the selection.
    /// Returns false when every occurrence is already selected.
    pub fn select_next_occurrence(&mut self) -> bool {
        if self.sel.is_empty() && self.extra.is_empty() {
            let r = self.word_range_at(self.sel.head);
            if r.is_empty() {
                return false;
            }
            self.sel = Sel { anchor: r.start, head: r.end };
            self.occurrence_word = true;
            return true;
        }
        if self.sel.is_empty() {
            return false;
        }
        if self.extra.is_empty() && !self.occurrence_word_matches() {
            self.occurrence_word = false;
        }
        let Some(r) = self.next_free_occurrence() else { return false };
        self.extra.push(self.sel);
        self.sel = Sel { anchor: r.start, head: r.end };
        true
    }

    /// The occurrence ⌘D would add next: the first unselected one after the main selection,
    /// wrapping to the top. None once every occurrence is selected.
    pub fn next_free_occurrence(&self) -> Option<Range<usize>> {
        if self.sel.is_empty() {
            return None;
        }
        let needle = self.slice(self.sel.range());
        let found = self.occurrences(&needle, self.occurrence_word);
        let taken = self.all_sels();
        let after = self.sel.range().end;
        let free = |r: &Range<usize>| !taken.iter().any(|s| s.range() == *r);
        found.iter().find(|r| r.start >= after && free(r)).or_else(|| found.iter().find(|r| free(r))).cloned()
    }

    /// Makes the selection covering `range` the main one (the one the view follows).
    pub fn make_primary(&mut self, range: Range<usize>) {
        if let Some(ix) = self.extra.iter().position(|s| s.range() == range) {
            std::mem::swap(&mut self.extra[ix], &mut self.sel);
        }
    }

    /// The single selection is exactly a whole word (so ⌘D keeps matching whole words).
    fn occurrence_word_matches(&self) -> bool {
        self.occurrence_word && self.word_range_at(self.sel.range().start) == self.sel.range()
    }

    /// ⌘⇧L: a cursor on every occurrence of the selection (or of the word under the cursor).
    pub fn select_all_occurrences(&mut self) {
        let mut whole = false;
        if self.sel.is_empty() {
            let r = self.word_range_at(self.sel.head);
            if r.is_empty() {
                return;
            }
            self.sel = Sel { anchor: r.start, head: r.end };
            whole = true;
        }
        let needle = self.slice(self.sel.range());
        let found = self.occurrences(&needle, whole);
        let main = self.sel.range();
        self.extra = found.iter().filter(|r| **r != main).map(|r| Sel { anchor: r.start, head: r.end }).collect();
    }

    /// Column (box) selection between two (row, display column) corners; the main cursor is on `to`'s row.
    pub fn select_columns(&mut self, from: (usize, usize), to: (usize, usize)) {
        let (r0, r1) = (from.0.min(to.0), from.0.max(to.0));
        let mut sels = Vec::new();
        for row in r0..=r1.min(self.line_count().saturating_sub(1)) {
            let a = self.rc_to_pos(row, self.col_for_display(row, from.1));
            let h = self.rc_to_pos(row, self.col_for_display(row, to.1));
            // Skip short lines the box doesn't reach (unless it's a plain column of cursors).
            if from.1 != to.1 && a == h && self.display_col(row, self.line_len(row)) < from.1.min(to.1) {
                continue;
            }
            sels.push((row, Sel { anchor: a, head: h }));
        }
        let main = sels.iter().position(|(r, _)| *r == to.0).unwrap_or(sels.len().saturating_sub(1));
        if sels.is_empty() {
            return;
        }
        self.sel = sels.remove(main).1;
        self.extra = sels.into_iter().map(|(_, s)| s).collect();
    }

    // ------------------------------------------------------------ motions

    pub fn move_to(&mut self, pos: usize, extend: bool) {
        let pos = pos.min(self.len());
        if extend {
            self.sel.head = pos;
        } else {
            self.sel = Sel::at(pos);
        }
    }

    pub fn move_horizontal(&mut self, forward: bool, extend: bool) {
        self.goal_col = None;
        if !extend && !self.sel.is_empty() {
            let r = self.sel.range();
            self.sel = Sel::at(if forward { r.end } else { r.start });
            return;
        }
        let h = self.sel.head;
        let pos = if forward { (h + 1).min(self.len()) } else { h.saturating_sub(1) };
        self.move_to(pos, extend);
    }

    pub fn move_vertical(&mut self, delta: isize, extend: bool) {
        let (row, col) = self.pos_to_rc(self.sel.head);
        let goal = self.goal_col.unwrap_or_else(|| self.display_col(row, col));
        let last = self.line_count().saturating_sub(1) as isize;
        let target = row as isize + delta;
        let pos = if target < 0 {
            0
        } else if target > last {
            self.len()
        } else {
            let r = target as usize;
            self.rc_to_pos(r, self.col_for_display(r, goal))
        };
        if !extend && !self.sel.is_empty() && delta.abs() == 1 {
            // Collapse first, like VS Code, then move from the relevant edge.
            self.sel = Sel::at(self.sel.head);
        }
        self.move_to(pos, extend);
        self.goal_col = Some(goal);
    }

    pub fn word_left_pos(&self, from: usize) -> usize {
        let mut pos = from;
        while pos > 0 && class(self.rope.char(pos - 1)) == CharClass::Space {
            pos -= 1;
        }
        if pos > 0 {
            let cls = class(self.rope.char(pos - 1));
            if cls == CharClass::Newline {
                return pos - 1;
            }
            while pos > 0 && class(self.rope.char(pos - 1)) == cls {
                pos -= 1;
            }
        }
        pos
    }

    pub fn word_right_pos(&self, from: usize) -> usize {
        let len = self.len();
        let mut pos = from;
        while pos < len && class(self.rope.char(pos)) == CharClass::Space {
            pos += 1;
        }
        if pos < len {
            let cls = class(self.rope.char(pos));
            if cls == CharClass::Newline {
                return pos + 1;
            }
            while pos < len && class(self.rope.char(pos)) == cls {
                pos += 1;
            }
        }
        pos
    }

    /// The end of the next part of a name: `camel|Case`, `snake|_case`, `HTML|Parser`, `v|2`.
    pub fn part_right_pos(&self, from: usize) -> usize {
        let len = self.len();
        let at = |p: usize| part(self.rope.char(p));
        let mut pos = from;
        while pos < len && class(self.rope.char(pos)) == CharClass::Space {
            pos += 1;
        }
        if pos < len && class(self.rope.char(pos)) == CharClass::Newline {
            return pos + 1;
        }
        while pos < len && at(pos) == Part::Under {
            pos += 1;
        }
        if pos >= len {
            return pos;
        }
        let first = at(pos);
        let start = pos;
        while pos < len && at(pos) == first {
            pos += 1;
        }
        if first == Part::Upper && pos < len && at(pos) == Part::Lower {
            if pos - start > 1 {
                // `HTMLParser`: the last capital starts the next part.
                pos -= 1;
            } else {
                while pos < len && at(pos) == Part::Lower {
                    pos += 1;
                }
            }
        }
        pos
    }

    /// The start of the part of a name before `from` (the mirror of `part_right_pos`).
    pub fn part_left_pos(&self, from: usize) -> usize {
        let at = |p: usize| part(self.rope.char(p));
        let mut pos = from;
        while pos > 0 && class(self.rope.char(pos - 1)) == CharClass::Space {
            pos -= 1;
        }
        if pos > 0 && class(self.rope.char(pos - 1)) == CharClass::Newline {
            return pos - 1;
        }
        if pos > 0 && at(pos - 1) != Part::Under {
            let last = at(pos - 1);
            while pos > 0 && at(pos - 1) == last {
                pos -= 1;
            }
            if last == Part::Lower && pos > 0 && at(pos - 1) == Part::Upper {
                pos -= 1;
            }
        }
        while pos > 0 && at(pos - 1) == Part::Under {
            pos -= 1;
        }
        pos
    }

    pub fn move_part(&mut self, forward: bool, extend: bool) {
        self.goal_col = None;
        let pos = if forward { self.part_right_pos(self.sel.head) } else { self.part_left_pos(self.sel.head) };
        self.move_to(pos, extend);
    }

    /// ⌃⌥⌫: deletes the part of a name before the cursor.
    pub fn delete_part(&mut self) {
        if !self.sel.is_empty() {
            return self.backspace();
        }
        let p = self.sel.head;
        let start = self.part_left_pos(p);
        if start < p {
            self.replace(start..p, "", Some(Sel::at(start)), EditKind::Other);
        }
    }

    pub fn move_word(&mut self, forward: bool, extend: bool) {
        self.goal_col = None;
        let pos = if forward { self.word_right_pos(self.sel.head) } else { self.word_left_pos(self.sel.head) };
        self.move_to(pos, extend);
    }

    /// Home: first non-blank char, or column 0 if already there.
    pub fn move_line_start(&mut self, extend: bool) {
        self.goal_col = None;
        let (row, col) = self.pos_to_rc(self.sel.head);
        let indent = self.line(row).chars().take_while(|c| *c == ' ' || *c == '\t').count();
        let target = if col == indent { 0 } else { indent };
        self.move_to(self.line_start(row) + target, extend);
    }

    pub fn move_line_end(&mut self, extend: bool) {
        self.goal_col = None;
        let (row, _) = self.pos_to_rc(self.sel.head);
        self.move_to(self.line_start(row) + self.line_len(row), extend);
    }

    pub fn select_all(&mut self) {
        self.sel = Sel { anchor: 0, head: self.len() };
    }

    pub fn word_range_at(&self, pos: usize) -> Range<usize> {
        let len = self.len();
        let probe = if pos >= len || (pos > 0 && class(self.rope.char(pos)) == CharClass::Newline) {
            pos.saturating_sub(1)
        } else {
            pos
        };
        let Some(ch) = self.char_at(probe) else { return pos..pos };
        let cls = class(ch);
        if cls == CharClass::Newline {
            return pos..pos;
        }
        let mut start = probe;
        while start > 0 && class(self.rope.char(start - 1)) == cls {
            start -= 1;
        }
        let mut end = probe + 1;
        while end < len && class(self.rope.char(end)) == cls {
            end += 1;
        }
        start..end
    }

    /// Range of whole rows `a..=b`, including the trailing newline when there is one.
    pub fn rows_range(&self, a: usize, b: usize) -> Range<usize> {
        let start = self.line_start(a);
        let end = if b + 1 < self.line_count() { self.line_start(b + 1) } else { self.len() };
        start..end
    }

    pub fn select_line(&mut self) {
        let r = self.sel.range();
        let (a, _) = self.pos_to_rc(r.start);
        let (mut b, bcol) = self.pos_to_rc(r.end);
        if !self.sel.is_empty() && bcol == 0 && b > a {
            // Selection already ends at a line start: extend by one more line.
            b = b.min(self.line_count() - 1);
        }
        let range = self.rows_range(a, b);
        self.sel = Sel { anchor: range.start, head: range.end };
    }

    /// The rows covered by the selection (a selection ending at column 0 doesn't include that row).
    pub fn selected_rows(&self) -> (usize, usize) {
        let r = self.sel.range();
        let (a, _) = self.pos_to_rc(r.start);
        let (mut b, bcol) = self.pos_to_rc(r.end);
        if b > a && bcol == 0 {
            b -= 1;
        }
        (a, b)
    }

    // ------------------------------------------------------------ edits

    pub fn insert(&mut self, text: &str) {
        let r = self.sel.range();
        let kind = if text.chars().count() == 1 { EditKind::Insert } else { EditKind::Other };
        self.replace(r, text, None, kind);
    }

    /// Typing one character in a code editor: auto-closes brackets and quotes, types over a
    /// closer that's already there, and wraps a selection in a pair.
    pub fn type_char(&mut self, text: &str) {
        let mut chars = text.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else { return self.insert(text) };
        let close = match ch {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '"' | '\'' | '`' => Some(ch),
            _ => None,
        };
        let r = self.sel.range();
        if let Some(close) = close
            && !r.is_empty()
        {
            // Wrap the selection, keeping it selected inside the pair.
            let inner = self.slice(r.clone());
            let n = inner.chars().count();
            let after = if self.sel.anchor <= self.sel.head { Sel { anchor: r.start + 1, head: r.start + 1 + n } } else { Sel { anchor: r.start + 1 + n, head: r.start + 1 } };
            return self.replace(r, &format!("{ch}{inner}{close}"), Some(after), EditKind::Other);
        }
        let pos = r.start;
        let next = self.char_at(pos);
        let prev = pos.checked_sub(1).and_then(|p| self.char_at(p));
        let is_word = |c: Option<char>| c.is_some_and(|c| class(c) == CharClass::Word);
        // Type over the closer (or closing quote) right after the cursor.
        if matches!(ch, ')' | ']' | '}' | '"' | '\'' | '`') && next == Some(ch) {
            self.sel = Sel::at(pos + 1);
            self.goal_col = None;
            return;
        }
        if let Some(close) = close {
            let quote = close == ch;
            let ok = if quote {
                // Not inside a word (don't → don''t) and not right before one.
                !is_word(prev) && !is_word(next) && prev != Some(ch)
            } else {
                next.is_none_or(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';' | ':' | '.'))
            };
            if ok {
                return self.replace(r, &format!("{ch}{close}"), Some(Sel::at(pos + 1)), EditKind::Insert);
            }
        }
        self.insert(text)
    }

    /// Bracket under/before the cursor and its match (char positions), if any.
    pub fn matching_bracket(&self, pos: usize) -> Option<(usize, usize)> {
        let pair = |c: char| match c {
            '(' => Some((')', true)),
            '[' => Some((']', true)),
            '{' => Some(('}', true)),
            ')' => Some(('(', false)),
            ']' => Some(('[', false)),
            '}' => Some(('{', false)),
            _ => None,
        };
        let at = [Some(pos), pos.checked_sub(1)].into_iter().flatten().find(|p| self.char_at(*p).and_then(pair).is_some())?;
        let open = self.char_at(at)?;
        let (other, forward) = pair(open)?;
        let mut depth = 0usize;
        let limit = 100_000;
        if forward {
            for (i, c) in self.rope.chars_at(at + 1).enumerate().take(limit) {
                if c == open {
                    depth += 1;
                } else if c == other {
                    if depth == 0 {
                        return Some((at, at + 1 + i));
                    }
                    depth -= 1;
                }
            }
        } else {
            let mut it = self.rope.chars_at(at);
            let mut p = at;
            while let Some(c) = it.prev() {
                p -= 1;
                if at - p > limit {
                    break;
                }
                if c == open {
                    depth += 1;
                } else if c == other {
                    if depth == 0 {
                        return Some((p, at));
                    }
                    depth -= 1;
                }
            }
        }
        None
    }

    /// Display width of a line's leading whitespace, or None for a blank line.
    pub fn indent_width(&self, row: usize) -> Option<usize> {
        let line = self.line(row);
        if line.trim().is_empty() {
            return None;
        }
        let n = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        Some(self.display_col(row, n))
    }

    /// Rows a fold starting at `row` would hide (`row+1..=end`): the following lines indented
    /// deeper than it (trailing blank lines stay visible). None when nothing is nested under it.
    pub fn fold_range(&self, row: usize) -> Option<(usize, usize)> {
        let base = self.indent_width(row)?;
        let mut end = None;
        for r in row + 1..self.line_count() {
            match self.indent_width(r) {
                None => continue,
                Some(w) if w > base => end = Some(r),
                Some(_) => break,
            }
        }
        end.map(|e| (row, e))
    }

    /// A Markdown heading's section as a fold (`row+1..=end`): up to the next heading of the same or
    /// a higher level, trailing blank lines left out. A `#` line inside a fenced code block is
    /// code, not a heading. None when `row` isn't a heading or its section is empty.
    pub fn heading_fold(&self, row: usize) -> Option<(usize, usize)> {
        let level = md_heading(&self.line(row))?;
        let (mut open, mut end) = (None, None);
        for (r, line) in self.rope.lines().enumerate() {
            let line = line.to_string();
            let fenced = md_in_fence(&line, &mut open);
            if r < row {
                continue;
            }
            if r == row {
                if fenced {
                    return None;
                }
                continue;
            }
            if !fenced && md_heading(&line).is_some_and(|l| l <= level) {
                break;
            }
            if !line.trim().is_empty() {
                end = Some(r);
            }
        }
        end.map(|e| (row, e))
    }

    /// Merge conflict blocks (`<<<<<<<` … `=======` … `>>>>>>>`, optionally with a `|||||||` base).
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut out = Vec::new();
        let mut open: Option<Conflict> = None;
        for (row, line) in self.rope.lines().enumerate() {
            let starts = |p: &str| line.len_chars() >= 7 && line.slice(..7).chars().eq(p.chars());
            if starts("<<<<<<<") {
                open = Some(Conflict { start: row, base: None, mid: 0, end: 0 });
            } else if let Some(c) = open.as_mut() {
                if starts("|||||||") && c.mid == 0 {
                    c.base = Some(row);
                } else if starts("=======") && c.mid == 0 {
                    c.mid = row;
                } else if starts(">>>>>>>") && c.mid != 0 {
                    c.end = row;
                    out.push(open.take().unwrap());
                }
            }
        }
        out
    }

    /// Text of rows `a..b` (b exclusive), each with its newline.
    fn rows_text(&self, a: usize, b: usize) -> String {
        if a >= b {
            return String::new();
        }
        let mut t = self.slice(self.rows_range(a, b - 1));
        if !t.ends_with('\n') {
            t.push('\n');
        }
        t
    }

    /// The current (ours) and incoming (theirs) sides of a conflict.
    pub fn conflict_sides(&self, c: &Conflict) -> (String, String) {
        (self.rows_text(c.start + 1, c.base.unwrap_or(c.mid)), self.rows_text(c.mid + 1, c.end))
    }

    /// Replaces a conflict block with the chosen side(s).
    pub fn resolve_conflict(&mut self, c: &Conflict, current: bool, incoming: bool) {
        let (ours, theirs) = self.conflict_sides(c);
        let mut text = String::new();
        if current {
            text.push_str(&ours);
        }
        if incoming {
            text.push_str(&theirs);
        }
        let range = self.rows_range(c.start, c.end);
        if !self.slice(range.clone()).ends_with('\n') && text.ends_with('\n') {
            text.pop();
        }
        let at = range.start;
        self.replace(range, &text, Some(Sel::at(at)), EditKind::Other);
    }

    pub fn newline(&mut self) {
        let r = self.sel.range();
        let (row, col) = self.pos_to_rc(r.start);
        let line = self.line(row);
        let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').take(col).collect();
        let before = self.char_at(r.start.wrapping_sub(1)).filter(|_| r.start > 0);
        let after = self.char_at(r.end);
        // `<div>|</div>` opens up like a bracket pair.
        let tags = before == Some('>') && after == Some('<') && self.char_at(r.end + 1) == Some('/');
        let opens = tags || matches!(before, Some('{' | '[' | '('));
        let closes = tags || matches!((before, after), (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')')));
        if opens {
            let inner = format!("{indent}{}", self.indent);
            if closes {
                let text = format!("\n{inner}\n{indent}");
                let cursor = r.start + 1 + inner.chars().count();
                self.replace(r, &text, Some(Sel::at(cursor)), EditKind::Other);
            } else {
                self.replace(r, &format!("\n{inner}"), None, EditKind::Other);
            }
        } else {
            self.replace(r, &format!("\n{indent}"), None, EditKind::Other);
        }
    }

    /// Enter in a Markdown list, checklist, numbered list or quote: the next line starts the same
    /// way (numbers count up, a checkbox is unticked). On an empty item it ends the list instead.
    /// False (nothing done) when the cursor isn't after such a mark, or is in a code fence.
    pub fn newline_markdown(&mut self) -> bool {
        if !self.sel.is_empty() {
            return false;
        }
        let (row, col) = self.pos_to_rc(self.sel.head);
        let line = self.line(row);
        let Some(MdStart { next, len, .. }) = md_start(&line) else { return false };
        if col < len {
            return false;
        }
        let mut open = None;
        if self.rope.lines().take(row + 1).fold(false, |_, l| md_in_fence(&l.to_string(), &mut open)) {
            return false;
        }
        if line.chars().skip(len).all(char::is_whitespace) {
            let start = self.line_start(row);
            self.replace(start..start + self.line_len(row), "", Some(Sel::at(start)), EditKind::Other);
        } else {
            let at = self.sel.head;
            self.replace(at..at, &format!("\n{next}"), None, EditKind::Other);
        }
        true
    }

    pub fn newline_below(&mut self) {
        let (row, _) = self.pos_to_rc(self.sel.head);
        let indent: String = self.line(row).chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let end = self.line_start(row) + self.line_len(row);
        self.sel = Sel::at(end);
        self.replace(end..end, &format!("\n{indent}"), None, EditKind::Other);
    }

    pub fn newline_above(&mut self) {
        let (row, _) = self.pos_to_rc(self.sel.head);
        let indent: String = self.line(row).chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let start = self.line_start(row);
        let cursor = start + indent.chars().count();
        self.replace(start..start, &format!("{indent}\n"), Some(Sel::at(cursor)), EditKind::Other);
    }

    pub fn backspace(&mut self) {
        if !self.sel.is_empty() {
            self.replace(self.sel.range(), "", None, EditKind::Delete);
            return;
        }
        let pos = self.sel.head;
        if pos == 0 {
            return;
        }
        let (row, col) = self.pos_to_rc(pos);
        let line = self.line(row);
        let in_indent = col > 0 && line.chars().take(col).all(|c| c == ' ');
        let unit = self.indent.chars().count();
        let start = if in_indent && !self.indent.starts_with('\t') && unit > 1 {
            let back = match col % unit {
                0 => unit,
                n => n,
            };
            pos - back
        } else {
            // Delete matching pair: "(|)" -> "|"
            let prev = self.rope.char(pos - 1);
            let next = self.char_at(pos);
            if matches!((prev, next), ('(', Some(')')) | ('[', Some(']')) | ('{', Some('}')) | ('"', Some('"')) | ('\'', Some('\'')) | ('`', Some('`'))) {
                self.replace(pos - 1..pos + 1, "", None, EditKind::Delete);
                return;
            }
            pos - 1
        };
        self.replace(start..pos, "", None, EditKind::Delete);
    }

    pub fn delete_forward(&mut self) {
        if !self.sel.is_empty() {
            self.replace(self.sel.range(), "", None, EditKind::Delete);
        } else if self.sel.head < self.len() {
            let p = self.sel.head;
            self.replace(p..p + 1, "", Some(Sel::at(p)), EditKind::Delete);
        }
    }

    pub fn delete_word(&mut self, forward: bool) {
        if !self.sel.is_empty() {
            return self.backspace();
        }
        let p = self.sel.head;
        let range = if forward { p..self.word_right_pos(p) } else { self.word_left_pos(p)..p };
        if !range.is_empty() {
            let start = range.start;
            self.replace(range, "", Some(Sel::at(start)), EditKind::Other);
        }
    }

    pub fn delete_to_line_start(&mut self) {
        if !self.sel.is_empty() {
            return self.backspace();
        }
        let p = self.sel.head;
        let (row, col) = self.pos_to_rc(p);
        let start = if col == 0 { p.saturating_sub(1) } else { self.line_start(row) };
        self.replace(start..p, "", None, EditKind::Other);
    }

    /// ctrl-k: delete to end of line, or join with the next line at EOL.
    pub fn kill_line(&mut self) {
        let p = self.sel.head;
        let (row, _) = self.pos_to_rc(p);
        let eol = self.line_start(row) + self.line_len(row);
        let end = if p == eol { (eol + 1).min(self.len()) } else { eol };
        if end > p {
            self.replace(p..end, "", Some(Sel::at(p)), EditKind::Other);
        }
    }

    pub fn indent_lines(&mut self, outdent: bool) {
        if self.sel.is_empty() && !outdent {
            let (row, col) = self.pos_to_rc(self.sel.head);
            let text = if self.indent.starts_with('\t') {
                "\t".to_string()
            } else {
                let unit = self.indent.len().max(1);
                let d = self.display_col(row, col);
                " ".repeat(unit - d % unit)
            };
            self.replace(self.sel.range(), &text, None, EditKind::Other);
            return;
        }
        let (a, b) = self.selected_rows();
        let unit = self.indent.clone();
        let mut out = Vec::new();
        let mut deltas = Vec::new();
        for row in a..=b {
            let line = self.line(row);
            let new_line = if outdent {
                let strip = if line.starts_with('\t') {
                    1
                } else {
                    line.chars().take(unit.chars().count().max(1)).take_while(|c| *c == ' ').count()
                };
                line.chars().skip(strip).collect::<String>()
            } else if line.is_empty() {
                line.clone()
            } else {
                format!("{unit}{line}")
            };
            deltas.push(new_line.chars().count() as isize - line.chars().count() as isize);
            out.push(new_line);
        }
        let shift = |(row, col): (usize, usize)| -> (usize, usize) {
            if row < a || row > b || col == 0 {
                return (row, col);
            }
            (row, (col as isize + deltas[row - a]).max(0) as usize)
        };
        let anchor = shift(self.pos_to_rc(self.sel.anchor));
        let head = shift(self.pos_to_rc(self.sel.head));
        let range = self.line_start(a)..self.line_start(b) + self.line_len(b);
        self.replace(range, &out.join("\n"), None, EditKind::Other);
        self.sel = Sel { anchor: self.rc_to_pos(anchor.0, anchor.1), head: self.rc_to_pos(head.0, head.1) };
    }

    pub fn move_lines(&mut self, down: bool) {
        let (a, b) = self.selected_rows();
        let last = self.line_count() - 1;
        if (down && b >= last) || (!down && a == 0) {
            return;
        }
        let block: Vec<String> = (a..=b).map(|r| self.line(r)).collect();
        let Sel { anchor, head } = self.sel;
        let (range, text, shift) = if down {
            let next = self.line(b + 1);
            let range = self.line_start(a)..self.line_start(b + 1) + self.line_len(b + 1);
            (range, format!("{next}\n{}", block.join("\n")), next.chars().count() as isize + 1)
        } else {
            let prev = self.line(a - 1);
            let range = self.line_start(a - 1)..self.line_start(b) + self.line_len(b);
            (range, format!("{}\n{prev}", block.join("\n")), -(prev.chars().count() as isize + 1))
        };
        let sel = Sel { anchor: (anchor as isize + shift) as usize, head: (head as isize + shift) as usize };
        self.replace(range, &text, Some(sel), EditKind::Other);
    }

    pub fn duplicate_lines(&mut self, down: bool) {
        let (a, b) = self.selected_rows();
        let block: Vec<String> = (a..=b).map(|r| self.line(r)).collect();
        let text = block.join("\n");
        let end = self.line_start(b) + self.line_len(b);
        let shift = if down { text.chars().count() + 1 } else { 0 };
        let Sel { anchor, head } = self.sel;
        self.replace(end..end, &format!("\n{text}"), Some(Sel { anchor: anchor + shift, head: head + shift }), EditKind::Other);
    }

    pub fn delete_lines(&mut self) {
        let (a, b) = self.selected_rows();
        let mut range = self.rows_range(a, b);
        if range.end == self.len() && a > 0 {
            range.start -= 1; // also remove the preceding newline on the last line
        }
        let row = a.min(self.line_count().saturating_sub(2));
        let col = self.pos_to_rc(self.sel.head).1;
        self.replace(range, "", None, EditKind::Other);
        self.sel = Sel::at(self.rc_to_pos(row, col));
    }

    /// ⌘/ for languages without line comments (HTML, CSS…): wraps each line as `<!-- line -->`.
    pub fn toggle_block_comment(&mut self, open: &str, close: &str) {
        let (a, b) = self.selected_rows();
        let lines: Vec<String> = (a..=b).map(|r| self.line(r)).collect();
        let non_empty: Vec<&String> = lines.iter().filter(|l| !l.trim().is_empty()).collect();
        if non_empty.is_empty() {
            return;
        }
        let commented = |l: &str| {
            let t = l.trim();
            t.starts_with(open) && t.ends_with(close) && t.len() >= open.len() + close.len()
        };
        let all_commented = non_empty.iter().all(|l| commented(l));
        let out: Vec<String> = lines
            .iter()
            .map(|l| {
                if l.trim().is_empty() {
                    return l.clone();
                }
                let ws = l.len() - l.trim_start().len();
                let (indent, body) = l.split_at(ws);
                let body = body.trim_end();
                if all_commented {
                    let inner = &body[open.len()..body.len() - close.len()];
                    let inner = inner.strip_prefix(' ').unwrap_or(inner);
                    let inner = inner.strip_suffix(' ').unwrap_or(inner);
                    format!("{indent}{inner}")
                } else {
                    format!("{indent}{open} {body} {close}")
                }
            })
            .collect();
        let had_selection = !self.sel.is_empty();
        let (row, col) = self.pos_to_rc(self.sel.head);
        let delta = out[row - a].chars().count() as isize - lines[row - a].chars().count() as isize;
        let range = self.line_start(a)..self.line_start(b) + self.line_len(b);
        self.replace(range, &out.join("\n"), None, EditKind::Other);
        if had_selection {
            self.sel = Sel { anchor: self.line_start(a), head: self.line_start(b) + self.line_len(b) };
        } else {
            let open_shift = if all_commented { 0 } else { open.chars().count() as isize + 1 };
            let new_col = (col as isize + if col == 0 { 0 } else { open_shift.min(delta.max(-(col as isize))) }).max(0) as usize;
            self.sel = Sel::at(self.rc_to_pos(row, new_col));
        }
    }

    pub fn toggle_comment(&mut self, prefix: &str) {
        let (a, b) = self.selected_rows();
        let lines: Vec<String> = (a..=b).map(|r| self.line(r)).collect();
        let non_empty: Vec<&String> = lines.iter().filter(|l| !l.trim().is_empty()).collect();
        if non_empty.is_empty() {
            return;
        }
        let all_commented = non_empty.iter().all(|l| l.trim_start().starts_with(prefix));
        let min_indent = non_empty.iter().map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
        let out: Vec<String> = lines
            .iter()
            .map(|l| {
                if l.trim().is_empty() {
                    return l.clone();
                }
                if all_commented {
                    let ws = l.len() - l.trim_start().len();
                    let rest = &l[ws + prefix.len()..];
                    let rest = rest.strip_prefix(' ').unwrap_or(rest);
                    format!("{}{}", &l[..ws], rest)
                } else {
                    format!("{}{} {}", &l[..min_indent], prefix, &l[min_indent..])
                }
            })
            .collect();
        let range = self.line_start(a)..self.line_start(b) + self.line_len(b);
        let had_selection = !self.sel.is_empty();
        let (row, col) = self.pos_to_rc(self.sel.head);
        let delta = out[row - a].chars().count() as isize - lines[row - a].chars().count() as isize;
        self.replace(range, &out.join("\n"), None, EditKind::Other);
        if had_selection {
            let end_row = b;
            self.sel = Sel { anchor: self.line_start(a), head: self.line_start(end_row) + self.line_len(end_row) };
        } else {
            let new_col = (col as isize + delta).max(0) as usize;
            self.sel = Sel::at(self.rc_to_pos(row, new_col));
        }
    }

    // ------------------------------------------------------------ search

    pub fn find(&self, query: &str, from: usize, forward: bool) -> Option<Range<usize>> {
        if query.is_empty() {
            return None;
        }
        let text = self.text();
        let ci = !query.chars().any(|c| c.is_uppercase());
        let (hay, needle) = if ci { (text.to_lowercase(), query.to_lowercase()) } else { (text.clone(), query.to_string()) };
        if hay.len() != text.len() {
            // Lowercasing changed byte lengths; fall back to case-sensitive search.
            return self.find_in(&text, query, from, forward);
        }
        self.find_in(&hay, &needle, from, forward)
    }

    fn find_in(&self, hay: &str, needle: &str, from: usize, forward: bool) -> Option<Range<usize>> {
        let from_byte = self.rope.char_to_byte(from.min(self.len()));
        let found = if forward {
            hay[from_byte..].find(needle).map(|i| i + from_byte).or_else(|| hay.find(needle))
        } else {
            hay[..from_byte].rfind(needle).or_else(|| hay.rfind(needle))
        }?;
        let start = self.rope.byte_to_char(found);
        let end = self.rope.byte_to_char(found + needle.len());
        Some(start..end)
    }

    pub fn find_all(&self, query: &str, rows: Range<usize>) -> Vec<(usize, Range<usize>)> {
        let mut out = Vec::new();
        if query.is_empty() {
            return out;
        }
        let ci = !query.chars().any(|c| c.is_uppercase());
        let needle = if ci { query.to_lowercase() } else { query.to_string() };
        for row in rows {
            let line = self.line(row);
            let hay = if ci { line.to_lowercase() } else { line.clone() };
            if hay.len() != line.len() {
                continue;
            }
            let mut start = 0;
            while let Some(i) = hay[start..].find(&needle) {
                let b = start + i;
                let c0 = line[..b].chars().count();
                let c1 = c0 + line[b..b + needle.len()].chars().count();
                out.push((row, c0..c1));
                start = b + needle.len().max(1);
            }
        }
        out
    }
}

/// How a Markdown line starts, if it's a list item, checklist item, numbered item or quote.
pub struct MdStart {
    /// What the next line starts with (numbers count up, a checkbox is unticked).
    pub next: String,
    /// How many chars this line's own start takes (marks and the spaces after them).
    pub len: usize,
    /// A checklist item's box: the column of the char inside `[ ]`, and whether it's ticked.
    pub task: Option<(usize, bool)>,
}

pub fn md_start(line: &str) -> Option<MdStart> {
    let c: Vec<char> = line.chars().collect();
    let spaces = |from: usize| c[from.min(c.len())..].iter().take_while(|x| **x == ' ').count();
    let mut i = c.iter().take_while(|x| matches!(x, ' ' | '\t')).count();
    let quoted = c.get(i) == Some(&'>');
    while c.get(i) == Some(&'>') {
        i += 1;
        i += spaces(i);
    }
    let mut next: String = c[..i].iter().collect();
    let digits = c[i.min(c.len())..].iter().take_while(|x| x.is_ascii_digit()).count();
    let mark_end = if matches!(c.get(i), Some('-' | '*' | '+')) && c.get(i + 1) == Some(&' ') {
        next.push(c[i]);
        i + 1
    } else if (1..10).contains(&digits) && matches!(c.get(i + digits), Some('.' | ')')) && c.get(i + digits + 1) == Some(&' ') {
        let n: u64 = c[i..i + digits].iter().collect::<String>().parse().ok()?;
        next.push_str(&format!("{}{}", n + 1, c[i + digits]));
        i + digits + 1
    } else {
        return quoted.then_some(MdStart { next, len: i, task: None });
    };
    let gap = spaces(mark_end);
    next.extend(&c[mark_end..mark_end + gap]);
    let mut len = mark_end + gap;
    let mut task = None;
    if c.get(len) == Some(&'[') && matches!(c.get(len + 1), Some(' ' | 'x' | 'X')) && c.get(len + 2) == Some(&']') && c.get(len + 3).is_none_or(|x| *x == ' ') {
        let gap = spaces(len + 3);
        task = Some((len + 1, c[len + 1] != ' '));
        next.push_str("[ ]");
        next.extend(&c[len + 3..len + 3 + gap]);
        len += 3 + gap;
    }
    Some(MdStart { next, len, task })
}

/// A Markdown heading line's level (`## Title` is 2): `#`s, then a space or the line's end.
pub fn md_heading(line: &str) -> Option<usize> {
    let t = line.trim_end_matches(['\r', '\n']);
    let lead = t.len() - t.trim_start_matches(' ').len();
    let hashes = t[lead..].chars().take_while(|c| *c == '#').count();
    (lead < 4 && (1..=6).contains(&hashes) && t[lead + hashes..].chars().next().is_none_or(|c| c == ' ')).then_some(hashes)
}

/// Feed a Markdown file's lines in order: whether this one is part of a fenced code block (its
/// opening and closing lines too). `open` is the fence being inside of, between calls.
pub fn md_in_fence(line: &str, open: &mut Option<(char, usize)>) -> bool {
    let t = line.trim();
    let mark = t.chars().next().filter(|c| matches!(c, '`' | '~')).map(|c| (c, t.chars().take_while(|x| *x == c).count())).filter(|(_, n)| *n >= 3);
    match (*open, mark) {
        // Closing: the same mark, at least as long, and nothing else on the line.
        (Some((c, n)), Some((m, run))) if m == c && run >= n && t.chars().all(|x| x == c) => {
            *open = None;
            true
        }
        (Some(_), _) => true,
        // A backtick fence's info string has no backtick, else it's `code` in a line.
        (None, Some((c, run))) if c == '~' || !t[run..].contains('`') => {
            *open = Some((c, run));
            true
        }
        (None, _) => false,
    }
}

fn detect_indent(text: &str) -> String {
    let (mut tabs, mut spaces2, mut spaces4) = (0, 0, 0);
    for line in text.lines().take(500) {
        if line.starts_with('\t') {
            tabs += 1;
        } else {
            let n = line.chars().take_while(|c| *c == ' ').count();
            if n > 0 && line.len() > n {
                if n % 4 == 0 {
                    spaces4 += 1;
                }
                if n % 2 == 0 && n % 4 != 0 {
                    spaces2 += 1;
                }
            }
        }
    }
    if tabs > spaces2 + spaces4 {
        "\t".into()
    } else if spaces2 > 0 || spaces4 == 0 {
        "  ".into()
    } else {
        "    ".into()
    }
}

/// A line as displayed (tabs expanded to the next stop) and the byte offset in it of every char column.
pub fn expand_tabs(line: &str, tab_width: usize) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(line.len());
    let mut map = Vec::with_capacity(line.len() + 1);
    let mut d = 0;
    for ch in line.chars() {
        map.push(out.len());
        if ch == '\t' {
            let next = (d / tab_width + 1) * tab_width;
            for _ in d..next {
                out.push(' ');
            }
            d = next;
        } else {
            out.push(ch);
            d += 1;
        }
    }
    map.push(out.len());
    (out, map)
}

#[cfg(test)]
mod tests {
    #[test]
    fn tabs_expand_to_the_next_stop() {
        // A highlight at char 2 ('a') must land after both tabs, at byte 8.
        assert_eq!(super::expand_tabs("\t\ta", 4), ("        a".to_string(), vec![0, 4, 8, 9]));
        assert_eq!(super::expand_tabs("ab\tc", 4).1, vec![0, 1, 2, 4, 5]);
    }

    use super::*;

    #[test]
    fn insert_and_undo_groups_typing() {
        let mut b = Buffer::new("");
        for ch in "hello".chars() {
            b.insert(&ch.to_string());
        }
        assert_eq!(b.text(), "hello");
        b.undo();
        assert_eq!(b.text(), "");
        b.redo();
        assert_eq!(b.text(), "hello");
    }

    #[test]
    fn newline_keeps_indent_and_splits_braces() {
        let mut b = Buffer::new("  if (x) {}");
        b.sel = Sel::at(10);
        b.newline();
        assert_eq!(b.text(), "  if (x) {\n    \n  }");
        assert_eq!(b.pos_to_rc(b.sel.head), (1, 4));
    }

    #[test]
    fn word_motion() {
        let b = Buffer::new("foo.bar  baz");
        assert_eq!(b.word_right_pos(0), 3);
        assert_eq!(b.word_right_pos(3), 4);
        assert_eq!(b.word_right_pos(7), 12);
        assert_eq!(b.word_left_pos(12), 9);
    }

    #[test]
    fn parts_of_names() {
        let b = Buffer::new("fooBar_baz HTMLParser v2 x");
        let right: Vec<usize> = std::iter::successors(Some(0), |p| Some(b.part_right_pos(*p)).filter(|n| n != p)).collect();
        // foo|Bar|_baz| HTML|Parser| v|2| x|
        assert_eq!(right, [0, 3, 6, 10, 15, 21, 23, 24, 26]);
        let left: Vec<usize> = std::iter::successors(Some(26), |p| Some(b.part_left_pos(*p)).filter(|n| n != p)).collect();
        assert_eq!(left, [26, 25, 23, 22, 15, 11, 6, 3, 0]);
        let mut b = Buffer::new("snake_case");
        b.sel = Sel::at(10);
        b.delete_part();
        assert_eq!(b.text(), "snake");
        b.delete_part();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn vertical_motion_keeps_goal_column() {
        let mut b = Buffer::new("abcdef\nab\nabcdef");
        b.sel = Sel::at(5);
        b.move_vertical(1, false);
        assert_eq!(b.pos_to_rc(b.sel.head), (1, 2));
        b.move_vertical(1, false);
        assert_eq!(b.pos_to_rc(b.sel.head), (2, 5));
    }

    #[test]
    fn move_and_duplicate_lines() {
        let mut b = Buffer::new("a\nb\nc");
        b.sel = Sel::at(0);
        b.move_lines(true);
        assert_eq!(b.text(), "b\na\nc");
        assert_eq!(b.pos_to_rc(b.sel.head), (1, 0));
        b.duplicate_lines(true);
        assert_eq!(b.text(), "b\na\na\nc");
        assert_eq!(b.pos_to_rc(b.sel.head), (2, 0));
    }

    #[test]
    fn toggle_comment_round_trips() {
        let mut b = Buffer::new("  let a = 1;\n  let b = 2;");
        b.select_all();
        b.toggle_comment("//");
        assert_eq!(b.text(), "  // let a = 1;\n  // let b = 2;");
        b.toggle_comment("//");
        assert_eq!(b.text(), "  let a = 1;\n  let b = 2;");
    }

    #[test]
    fn block_comment_round_trips() {
        let mut b = Buffer::new("  <div>hi</div>\n  <p/>");
        b.select_all();
        b.toggle_block_comment("<!--", "-->");
        assert_eq!(b.text(), "  <!-- <div>hi</div> -->\n  <!-- <p/> -->");
        b.toggle_block_comment("<!--", "-->");
        assert_eq!(b.text(), "  <div>hi</div>\n  <p/>");
    }

    #[test]
    fn tabs_expand_for_display() {
        let b = Buffer::new("\tx");
        let (s, map) = b.display_line(0);
        assert_eq!(s, "    x");
        assert_eq!(map, vec![0, 4, 5]);
        assert_eq!(b.col_for_display(0, 4), 1);
    }

    #[test]
    fn soft_tab_backspace() {
        let mut b = Buffer::new("    x");
        b.sel = Sel::at(4);
        b.indent = "  ".into();
        b.backspace();
        assert_eq!(b.text(), "  x");
    }

    #[test]
    fn find_wraps_around() {
        let b = Buffer::new("one two one");
        assert_eq!(b.find("one", 1, true), Some(8..11));
        assert_eq!(b.find("one", 9, true), Some(0..3));
        assert_eq!(b.find("ONE", 0, true), None);
    }

    #[test]
    fn cmd_d_selects_word_then_next_occurrences() {
        let mut b = Buffer::new("foo bar foobar foo\nfoo");
        b.sel = Sel::at(1);
        assert!(b.select_next_occurrence());
        assert_eq!(b.sel.range(), 0..3, "first ⌘D selects the word");
        assert!(b.select_next_occurrence());
        assert_eq!(b.sel.range(), 15..18, "skips 'foobar' (whole word)");
        assert!(b.select_next_occurrence());
        assert_eq!(b.sel.range(), 19..22);
        assert!(!b.select_next_occurrence(), "all taken");
        assert_eq!(b.extra.len(), 2);
    }

    #[test]
    fn typing_at_every_cursor_is_one_undo() {
        let mut b = Buffer::new("a\nb\nc");
        b.sel = Sel::at(1);
        b.extra = vec![Sel::at(3), Sel::at(5)];
        b.each_cursor(false, |b| b.insert("!"));
        assert_eq!(b.text(), "a!\nb!\nc!");
        assert_eq!(b.all_sels(), vec![Sel::at(2), Sel::at(5), Sel::at(8)]);
        b.each_cursor(false, |b| b.backspace());
        assert_eq!(b.text(), "a\nb\nc");
        b.each_cursor(false, |b| b.insert("xy"));
        assert_eq!(b.text(), "axy\nbxy\ncxy");
        b.undo();
        assert_eq!(b.text(), "a\nb\nc", "one undo for all cursors");
    }

    #[test]
    fn cursors_merge_when_they_meet() {
        let mut b = Buffer::new("abc");
        b.sel = Sel::at(1);
        b.extra = vec![Sel::at(2)];
        b.each_cursor(false, |b| b.move_horizontal(false, false));
        b.each_cursor(false, |b| b.move_horizontal(false, false));
        assert!(b.extra.is_empty(), "both cursors reached 0 and merged");
        assert_eq!(b.sel, Sel::at(0));
    }

    #[test]
    fn select_all_occurrences_and_columns() {
        let mut b = Buffer::new("x = 1\nx = 2\ny = x");
        b.sel = Sel::at(0);
        b.select_all_occurrences();
        assert_eq!(b.all_sels().len(), 3);
        b.single_cursor();
        b.select_columns((0, 4), (1, 5));
        let r: Vec<_> = b.all_sels().iter().map(|s| b.slice(s.range())).collect();
        assert_eq!(r, vec!["1", "2"]);
    }

    #[test]
    fn cursors_above_and_below_keep_their_column() {
        let mut b = Buffer::new("abcdef\nab\nabcdef");
        b.sel = Sel::at(5);
        b.add_cursor_vertical(true);
        b.add_cursor_vertical(true);
        let at: Vec<_> = b.all_sels().iter().map(|s| b.pos_to_rc(s.head)).collect();
        assert_eq!(at, [(0, 5), (1, 2), (2, 5)]);
        b.add_cursor_vertical(true); // nothing below the last line
        assert_eq!(b.all_sels().len(), 3);
        b.add_cursor_vertical(false); // above the top one: none
        assert_eq!(b.all_sels().len(), 3);
        b.single_cursor();
        b.goal_col = None;
        b.sel = Sel::at(9); // end of "ab"
        b.add_cursor_vertical(false);
        assert_eq!((b.pos_to_rc(b.sel.head), b.all_sels().len()), ((0, 2), 2));
    }

    #[test]
    fn selection_splits_into_one_cursor_per_line() {
        let mut b = Buffer::new("one\ntwo\nthree\n");
        b.sel = Sel { anchor: 1, head: 8 }; // "ne\ntwo\n"
        b.split_selection_into_lines();
        let at: Vec<_> = b.all_sels().iter().map(|s| b.pos_to_rc(s.head)).collect();
        assert_eq!(at, [(0, 3), (1, 3)]);
    }

    #[test]
    fn line_ops_run_once_per_line() {
        let mut b = Buffer::new("one\ntwo");
        b.sel = Sel::at(0);
        b.extra = vec![Sel::at(2), Sel::at(5)];
        b.each_cursor(true, |b| b.toggle_comment("//"));
        assert_eq!(b.text(), "// one\n// two");
    }

    #[test]
    fn auto_closes_and_types_over() {
        let mut b = Buffer::new("");
        b.type_char("(");
        assert_eq!((b.text().as_str(), b.sel.head), ("()", 1));
        b.type_char("a");
        b.type_char(")");
        assert_eq!((b.text().as_str(), b.sel.head), ("(a)", 3), "typed over the closer");
        let mut b = Buffer::new("dont");
        b.sel = Sel::at(3);
        b.type_char("'");
        assert_eq!(b.text(), "don't", "no pair inside a word");
        let mut b = Buffer::new("x");
        b.select_all();
        b.type_char("\"");
        assert_eq!(b.text(), "\"x\"", "wraps the selection");
        assert_eq!(b.sel.range(), 1..2);
    }

    #[test]
    fn enter_continues_markdown_lists() {
        let enter = |text: &str| {
            let mut b = Buffer::new(text);
            b.sel = Sel::at(b.len());
            let done = b.newline_markdown();
            (done, b.text(), b.sel.head)
        };
        assert_eq!(enter("- one").1, "- one\n- ");
        assert_eq!(enter("  * nested").1, "  * nested\n  * ");
        assert_eq!(enter("9. nine").1, "9. nine\n10. ");
        assert_eq!(enter("- [x] done").1, "- [x] done\n- [ ] ", "a new checkbox starts unticked");
        assert_eq!(enter("> quoted").1, "> quoted\n> ");
        assert_eq!(enter("> - in a quote").1, "> - in a quote\n> - ");
        assert_eq!(md_start("  - [x] a").unwrap().task, Some((5, true)));
        assert_eq!(md_start("> 3) [ ] a").unwrap().task, Some((6, false)));
        assert!(md_start("- [] a").unwrap().task.is_none() && md_start("text").is_none());
        // An empty item ends the list; plain text and fenced code are left to the normal Enter.
        assert_eq!(enter("- one\n- "), (true, "- one\n".to_string(), 6));
        assert_eq!(enter("1. one\n2. [ ] ").1, "1. one\n");
        assert!(!enter("just text").0);
        assert!(!enter("```\n- in code").0);
        assert!(enter("```\ncode\n```\n- after").0);
        // In the middle of an item the rest moves down with the mark.
        let mut b = Buffer::new("- ab");
        b.sel = Sel::at(3);
        assert!(b.newline_markdown());
        assert_eq!(b.text(), "- a\n- b");
        // Before the mark it's a plain Enter.
        let mut b = Buffer::new("- ab");
        b.sel = Sel::at(1);
        assert!(!b.newline_markdown());
    }

    #[test]
    fn markdown_headings_fold_their_section() {
        let b = Buffer::new("# A\ntext\n\n## B\nb1\n\n```\n# not a heading\n```\n\n# C\nc\n```\n# open fence");
        assert_eq!(b.heading_fold(0), Some((0, 8)), "up to the next # heading, the fence's # skipped, blank lines left out");
        assert_eq!(b.heading_fold(3), Some((3, 8)));
        assert_eq!(b.heading_fold(7), None, "inside a fence");
        assert_eq!(b.heading_fold(1), None, "not a heading");
        assert_eq!(b.heading_fold(10), Some((10, 13)));
        assert_eq!(Buffer::new("# Empty\n# Next").heading_fold(0), None);
    }

    #[test]
    fn brackets_and_folds() {
        let b = Buffer::new("fn a() {\n    if x {\n        y();\n    }\n\n}\nz");
        assert_eq!(b.matching_bracket(7), Some((7, 40)));
        assert_eq!(b.matching_bracket(41), Some((7, 40)), "cursor right after the closer");
        assert_eq!(b.fold_range(0), Some((0, 3)));
        assert_eq!(b.fold_range(1), Some((1, 2)));
        assert_eq!(b.fold_range(2), None);
    }

    #[test]
    fn finds_and_resolves_conflicts() {
        let text = "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> feature\nz\n";
        let mut b = Buffer::new(text);
        let c = b.conflicts();
        assert_eq!(c, vec![Conflict { start: 1, base: None, mid: 3, end: 5 }]);
        assert_eq!(b.conflict_sides(&c[0]), ("ours\n".into(), "theirs\n".into()));
        b.resolve_conflict(&c[0], true, true);
        assert_eq!(b.text(), "a\nours\ntheirs\nz\n");
        b.undo();
        b.resolve_conflict(&c[0], false, true);
        assert_eq!(b.text(), "a\ntheirs\nz\n");
        let diff3 = Buffer::new("<<<<<<< HEAD\nx\n||||||| base\nb\n=======\ny\n>>>>>>> o");
        let c = diff3.conflicts();
        assert_eq!(diff3.conflict_sides(&c[0]), ("x\n".into(), "y\n".into()));
    }
}
