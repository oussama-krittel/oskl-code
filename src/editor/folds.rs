use super::*;

impl Editor {
    // ------------------------------------------------------------ folding

    pub(super) fn rebuild_folds(&mut self) {
        self.folds.sort();
        self.folds.dedup();
        if self.folds.is_empty() || self.decor.is_some() {
            self.fold_decor = None;
            return;
        }
        let n = self.buf.line_count();
        let mut rows = Vec::with_capacity(n);
        let mut disp_of_line = Vec::with_capacity(n);
        let mut hidden_until: Option<usize> = None;
        for r in 0..n {
            if hidden_until.is_some_and(|e| r <= e) {
                disp_of_line.push(rows.len().saturating_sub(1));
                continue;
            }
            disp_of_line.push(rows.len());
            rows.push(DRow::Line(r));
            if let Some((_, e)) = self.folds.iter().find(|(s, _)| *s == r) {
                hidden_until = Some(hidden_until.map_or(*e, |h| h.max(*e)));
            }
        }
        self.fold_decor = Some(Arc::new(DiffDecor { rows, disp_of_line, ..Default::default() }));
    }

    /// What folds at `row`: in Markdown a heading's section, else (and for anything else there)
    /// the lines indented deeper.
    pub(super) fn fold_range(&self, row: usize) -> Option<(usize, usize)> {
        let heading = (self.lang == Some(Lang::Markdown)).then(|| self.buf.heading_fold(row)).flatten();
        heading.or_else(|| self.buf.fold_range(row))
    }

    /// Cheap check for the gutter: the next line with text is indented deeper.
    pub(super) fn foldable_quick(&self, row: usize) -> bool {
        // shortcut: a `#` line in a code fence shows a fold arrow that does nothing, upgrade by caching where fences are if that bothers.
        if self.lang == Some(Lang::Markdown) && crate::buffer::md_heading(&self.buf.line(row)).is_some() {
            return true;
        }
        let Some(base) = self.buf.indent_width(row) else { return false };
        (row + 1..(row + 50).min(self.buf.line_count())).find_map(|r| self.buf.indent_width(r)).is_some_and(|w| w > base)
    }

    pub fn is_folded(&self, row: usize) -> bool {
        self.folds.iter().any(|(s, _)| *s == row)
    }

    pub(super) fn row_hidden(&self, row: usize) -> bool {
        self.folds.iter().any(|(s, e)| row > *s && row <= *e)
    }

    /// Folds the region at `row` (or the innermost one containing it); unfolds it if already folded.
    pub fn toggle_fold(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(i) = self.folds.iter().position(|(s, _)| *s == row) {
            self.folds.remove(i);
        } else if let Some(f) = self.fold_range(row) {
            self.folds.push(f);
        }
        self.rebuild_folds();
        cx.notify();
    }

    /// Opens every fold hiding `row` (when the cursor or a search lands inside one).
    pub(super) fn reveal_row(&mut self, row: usize) {
        let before = self.folds.len();
        self.folds.retain(|(s, e)| !(row > *s && row <= *e));
        if self.folds.len() != before {
            self.rebuild_folds();
        }
    }

    /// Keeps folds on the right rows after an edit; folds an edit touched are opened.
    pub(super) fn splice_folds(&mut self, changes: &[RowChange]) {
        if self.folds.is_empty() {
            return;
        }
        for ch in changes {
            let delta = ch.new_end as isize - ch.old_end as isize;
            self.folds.retain(|(s, e)| ch.old_end < *s || ch.start > *e);
            for (s, e) in self.folds.iter_mut() {
                if *s > ch.old_end {
                    *s = (*s as isize + delta).max(0) as usize;
                    *e = (*e as isize + delta).max(0) as usize;
                }
            }
        }
        self.rebuild_folds();
    }

    pub(super) fn fold(&mut self, _: &Fold, _: &mut Window, cx: &mut Context<Self>) {
        let (row, _) = self.cursor_rc();
        // The innermost region containing the cursor.
        let target = (0..=row).rev().filter_map(|r| self.fold_range(r)).find(|(s, e)| *s == row || (row > *s && row <= *e));
        if let Some(f) = target
            && !self.folds.contains(&f)
        {
            self.folds.push(f);
            self.buf.single_cursor();
            if row != f.0 {
                let col = self.buf.line_len(f.0);
                self.buf.sel = Sel::at(self.buf.rc_to_pos(f.0, col));
            }
            self.rebuild_folds();
            self.after_move(cx);
        }
    }

    pub(super) fn unfold(&mut self, _: &Unfold, _: &mut Window, cx: &mut Context<Self>) {
        let (row, _) = self.cursor_rc();
        self.folds.retain(|(s, e)| !(row >= *s && row <= *e));
        self.rebuild_folds();
        cx.notify();
    }

    pub(super) fn fold_all(&mut self, _: &FoldAll, _: &mut Window, cx: &mut Context<Self>) {
        // Top-level regions only (nested ones are inside anyway).
        let mut r = 0;
        self.folds.clear();
        while r < self.buf.line_count() {
            match self.fold_range(r) {
                Some(f) => {
                    self.folds.push(f);
                    r = f.1 + 1;
                }
                None => r += 1,
            }
        }
        let (row, _) = self.cursor_rc();
        if let Some((s, _)) = self.folds.iter().find(|(s, e)| row > *s && row <= *e) {
            let s = *s;
            self.buf.single_cursor();
            self.buf.sel = Sel::at(self.buf.line_start(s));
        }
        self.rebuild_folds();
        self.after_move(cx);
    }

    pub(super) fn unfold_all(&mut self, _: &UnfoldAll, _: &mut Window, cx: &mut Context<Self>) {
        self.folds.clear();
        self.rebuild_folds();
        cx.notify();
    }

}
