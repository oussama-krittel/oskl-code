use super::*;

impl Editor {
    // ------------------------------------------------------------ merge conflicts

    /// Re-reads conflict blocks when the text changed (cheap check: only files with markers).
    pub fn refresh_conflicts(&mut self) {
        if self.conflicts_ver == Some(self.buf.version()) {
            return;
        }
        self.conflicts_ver = Some(self.buf.version());
        self.conflicts = if self.mode == EditorMode::Full && self.buf.len() < 4_000_000 { self.buf.conflicts() } else { Vec::new() };
    }

    pub fn resolve_conflict(&mut self, ix: usize, action: ConflictAction, cx: &mut Context<Self>) {
        self.refresh_conflicts();
        let Some(c) = self.conflicts.get(ix).copied() else { return };
        match action {
            ConflictAction::Compare => return cx.emit(EditorEvent::CompareConflict),
            ConflictAction::MergeEditor => return cx.emit(EditorEvent::OpenMergeEditor),
            _ if self.read_only => return,
            ConflictAction::Current => self.buf.resolve_conflict(&c, true, false),
            ConflictAction::Incoming => self.buf.resolve_conflict(&c, false, true),
            ConflictAction::Both => self.buf.resolve_conflict(&c, true, true),
        }
        self.buf.single_cursor();
        self.after_edit(cx);
    }

    pub(super) fn jump_conflict(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.refresh_conflicts();
        let (row, _) = self.cursor_rc();
        let target = if forward {
            self.conflicts.iter().find(|c| c.start > row).or(self.conflicts.first())
        } else {
            self.conflicts.iter().rev().find(|c| c.start < row).or(self.conflicts.last())
        };
        if let Some(c) = target.copied() {
            self.go_to(c.start, 0, cx);
        }
    }

    pub(super) fn next_conflict(&mut self, _: &NextConflict, _: &mut Window, cx: &mut Context<Self>) { self.jump_conflict(true, cx) }
    pub(super) fn prev_conflict(&mut self, _: &PrevConflict, _: &mut Window, cx: &mut Context<Self>) { self.jump_conflict(false, cx) }

}

/// Unchanged lines kept around each change when a diff shows only the changes.
pub const DIFF_CONTEXT: usize = 3;

thread_local! {
    /// Diffs show only the changes: the last choice, so every diff opens that way. Per UI thread, like word wrap.
    static DIFF_CHANGES_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Diffs show both versions in one column (inline) rather than side by side: the last choice.
    static DIFF_INLINE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn diff_inline() -> bool {
    DIFF_INLINE.with(|c| c.get())
}

pub fn set_diff_inline(on: bool) {
    DIFF_INLINE.with(|c| c.set(on));
}

pub fn diff_changes_only() -> bool {
    DIFF_CHANGES_ONLY.with(|c| c.get())
}

pub fn set_diff_changes_only(on: bool) {
    DIFF_CHANGES_ONLY.with(|c| c.set(on));
}

/// Which rows of a diff show when it shows only the changes: those within `context` of a
/// changed one. A hidden run shorter than two rows isn't worth a gap row, so it shows.
pub fn diff_keep_mask(n: usize, changed: impl Fn(usize) -> bool, context: usize) -> Vec<bool> {
    let mut keep = vec![false; n];
    for i in (0..n).filter(|&i| changed(i)) {
        keep[i.saturating_sub(context)..(i + context + 1).min(n)].iter_mut().for_each(|k| *k = true);
    }
    let mut i = 0;
    while i < n {
        let start = i;
        while i < n && !keep[i] {
            i += 1;
        }
        if i - start < 2 {
            keep[start..i].iter_mut().for_each(|k| *k = true);
        }
        i = i.max(start + 1);
    }
    keep
}

/// The same diff with long runs of unchanged lines folded into one `Gap` row each, `context`
/// lines kept on both sides of every change. The two sides keep the same rows, so they stay aligned.
pub fn changes_only(d: DiffDecors, context: usize) -> DiffDecors {
    fn changed(d: &DiffDecor, i: usize) -> bool {
        match d.rows[i] {
            DRow::Line(r) => d.tint.get(r).is_some_and(|t| *t != LineTint::None),
            _ => true,
        }
    }
    fn trim(d: &DiffDecor, keep: &[bool]) -> DiffDecor {
        let mut rows = Vec::new();
        let mut new_of_old = vec![0; d.rows.len()];
        let mut i = 0;
        while i < d.rows.len() {
            if keep[i] {
                new_of_old[i] = rows.len();
                rows.push(d.rows[i]);
                i += 1;
                continue;
            }
            let start = i;
            while i < d.rows.len() && !keep[i] {
                new_of_old[i] = rows.len();
                i += 1;
            }
            rows.push(DRow::Gap(i - start));
        }
        let disp_of_line = d.disp_of_line.iter().map(|&o| new_of_old.get(o).copied().unwrap_or(o)).collect();
        DiffDecor { rows, disp_of_line, tint: d.tint.clone(), phantom: d.phantom.clone(), hunks: d.hunks.clone(), words: d.words.clone(), phantom_words: d.phantom_words.clone() }
    }
    let (left, right, inline) = (&*d.left, &*d.right, &*d.inline);
    let n = left.rows.len().min(right.rows.len());
    let side = diff_keep_mask(n, |i| changed(left, i) || changed(right, i), context);
    let one = diff_keep_mask(inline.rows.len(), |i| changed(inline, i), context);
    DiffDecors { left: Arc::new(trim(left, &side)), right: Arc::new(trim(right, &side)), inline: Arc::new(trim(inline, &one)), ..d }
}

/// Aligns `base` (left) against `current` (right) for side-by-side and inline diffs.
pub fn compute_decors(base: Arc<String>, current: &str) -> DiffDecors {
    compute_decors_ws(base, current, false)
}

/// `ignore_spaces`: lines that differ only in spaces are matched as unchanged (both sides still show the real text).
pub fn compute_decors_ws(base: Arc<String>, current: &str, ignore_spaces: bool) -> DiffDecors {
    use similar::{DiffOp, TextDiff};
    let base_lines: Vec<&str> = base.split('\n').collect();
    let cur_lines: Vec<&str> = current.split('\n').collect();
    let cur_count = cur_lines.len();
    let mut left = DiffDecor { tint: vec![LineTint::None; base_lines.len()], disp_of_line: vec![0; base_lines.len()], ..Default::default() };
    let mut right = DiffDecor { tint: vec![LineTint::None; cur_count], disp_of_line: vec![0; cur_count], ..Default::default() };
    let mut inline = DiffDecor { tint: vec![LineTint::None; cur_count], disp_of_line: vec![0; cur_count], ..Default::default() };
    let (mut added, mut removed) = (0, 0);
    let (b, c) = if ignore_spaces { (crate::diff_view::without_spaces(&base), crate::diff_view::without_spaces(current)) } else { (String::new(), String::new()) };
    let diff = TextDiff::configure().timeout(Duration::from_millis(300)).diff_lines(if ignore_spaces { b.as_str() } else { base.as_str() }, if ignore_spaces { c.as_str() } else { current });
    fn push_line(d: &mut DiffDecor, row: usize, tint: LineTint) {
        if row < d.disp_of_line.len() {
            d.disp_of_line[row] = d.rows.len();
            d.tint[row] = tint;
        }
        d.rows.push(DRow::Line(row));
    }
    for op in diff.ops() {
        let (old_index, old_len, new_index, new_len) = match *op {
            DiffOp::Equal { old_index, new_index, len } => {
                for i in 0..len {
                    push_line(&mut left, old_index + i, LineTint::None);
                    push_line(&mut right, new_index + i, LineTint::None);
                    push_line(&mut inline, new_index + i, LineTint::None);
                }
                continue;
            }
            DiffOp::Delete { old_index, old_len, new_index } => (old_index, old_len, new_index, 0),
            DiffOp::Insert { old_index, new_index, new_len } => (old_index, 0, new_index, new_len),
            DiffOp::Replace { old_index, old_len, new_index, new_len } => (old_index, old_len, new_index, new_len),
        };
        added += new_len;
        removed += old_len;
        left.hunks.push(old_index);
        right.hunks.push(new_index.min(cur_count.saturating_sub(1)));
        inline.hunks.push(new_index.min(cur_count.saturating_sub(1)));
        let n = old_len.max(new_len);
        let mut old_words = Vec::new();
        for i in 0..old_len.min(new_len) {
            let (o, nw) = (old_index + i, new_index + i);
            let (lw, rw) = word_ranges(base_lines.get(o).unwrap_or(&""), cur_lines.get(nw).unwrap_or(&""));
            left.words.insert(o, lw.clone());
            right.words.insert(nw, rw.clone());
            inline.words.insert(nw, rw);
            old_words.push(lw);
        }
        for i in 0..n {
            if i < old_len {
                push_line(&mut left, old_index + i, LineTint::Removed);
            } else {
                left.rows.push(DRow::Filler);
            }
            if i < new_len {
                push_line(&mut right, new_index + i, LineTint::Added);
            } else {
                right.rows.push(DRow::Filler);
            }
        }
        for i in 0..old_len {
            inline.phantom.push(base_lines.get(old_index + i).unwrap_or(&"").to_string());
            inline.phantom_words.push(old_words.get(i).cloned().unwrap_or_default());
            inline.rows.push(DRow::Phantom(inline.phantom.len() - 1));
        }
        for i in 0..new_len {
            push_line(&mut inline, new_index + i, LineTint::Added);
        }
    }
    DiffDecors { base, left: Arc::new(left), right: Arc::new(right), inline: Arc::new(inline), added, removed }
}

/// Char ranges that differ between two versions of a line (word granularity).
pub(super) fn word_ranges(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (l, r) = crate::diff_view::word_highlights(old, new);
    let chars = |s: &str, v: Vec<Range<usize>>| v.into_iter().map(|b| s[..b.start].chars().count()..s[..b.end].chars().count()).collect();
    (chars(old, l), chars(new, r))
}

pub(super) fn compute_marks(base: &str, current: &str) -> Vec<u8> {
    use similar::{DiffOp, TextDiff};
    let lines = current.split('\n').count();
    let mut marks = vec![0u8; lines];
    let diff = TextDiff::configure().timeout(Duration::from_millis(200)).diff_lines(base, current);
    for op in diff.ops() {
        match *op {
            DiffOp::Insert { new_index, new_len, .. } => {
                for m in marks.iter_mut().skip(new_index).take(new_len) {
                    *m = MARK_ADDED;
                }
            }
            DiffOp::Replace { new_index, new_len, .. } => {
                for m in marks.iter_mut().skip(new_index).take(new_len) {
                    *m = MARK_MODIFIED;
                }
            }
            DiffOp::Delete { new_index, .. } => {
                if let Some(m) = marks.get_mut(new_index)
                    && *m == 0
                {
                    *m = MARK_DELETED;
                }
            }
            DiffOp::Equal { .. } => {}
        }
    }
    marks
}
