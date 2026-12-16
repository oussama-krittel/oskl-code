use super::*;

impl Editor {
    // ------------------------------------------------------------ word wrap

    /// The minimap: plain code files only (not diffs, previews of other versions, or inputs).
    pub(super) fn minimap_active(&self) -> bool {
        minimap() && self.mode == EditorMode::Full && self.decor.is_none() && self.diff_role == DiffRole::None && self.path.is_some() && !self.read_only
    }

    pub(super) fn wrap_active(&self) -> bool {
        (word_wrap() && self.mode == EditorMode::Full && self.decor.is_none()) || self.chat || self.wrap
    }

    /// Recomputes wrap points when the text, the width (in columns) or the folds changed.
    pub(super) fn ensure_wrap(&mut self, cols: usize) {
        let key = (self.buf.version(), cols, self.folds.clone());
        if self.wrap_data.as_ref().is_some_and(|w| w.key == key) {
            return;
        }
        let n = self.buf.line_count();
        let mut starts = Vec::with_capacity(n);
        let mut indent = Vec::with_capacity(n);
        let mut rows = Vec::with_capacity(n);
        let mut disp_of_line = Vec::with_capacity(n);
        for r in 0..n {
            let (st, ind) = wrap_points(&self.buf, r, cols);
            if self.row_hidden(r) {
                disp_of_line.push(rows.len().saturating_sub(1));
            } else {
                disp_of_line.push(rows.len());
                rows.push(DRow::Line(r));
                rows.extend((1..st.len()).map(|k| DRow::Cont(r, k)));
            }
            starts.push(st);
            indent.push(ind);
        }
        let decor = Arc::new(DiffDecor { rows, disp_of_line, ..Default::default() });
        self.wrap_data = Some(Arc::new(WrapData { key, starts, indent, decor }));
    }

    /// Segment starts of a row (just `[0]` without wrap).
    pub(crate) fn seg_starts(&self, row: usize) -> &[usize] {
        match self.wrap_data.as_ref().filter(|_| self.wrap_active()) {
            Some(w) => w.starts.get(row).map(|v| v.as_slice()).unwrap_or(&[0]),
            None => &[0],
        }
    }

    /// Up/down by screen row when lines are wrapped (keeps the column inside the segment).
    pub(super) fn wrapped_vertical(&mut self, delta: isize, extend: bool) -> bool {
        let Some(w) = self.wrap_data.clone().filter(|_| self.wrap_active() && self.buf.extra.is_empty()) else { return false };
        let (r, c) = self.buf.pos_to_rc(self.buf.sel.head);
        let st = &w.starts[r.min(w.starts.len() - 1)];
        let k = seg_index(st, c);
        let goal = self.buf.goal_col.unwrap_or_else(|| self.buf.display_col(r, c) - self.buf.display_col(r, st[k]));
        let disp = disp_of(&w.decor, r) + k;
        let last = w.decor.rows.len().saturating_sub(1) as isize;
        let target = disp as isize + delta;
        let pos = if target < 0 {
            0
        } else if target > last {
            self.buf.len()
        } else {
            let (tr, tk) = match w.decor.rows[target as usize] {
                DRow::Cont(tr, tk) => (tr, tk),
                DRow::Line(tr) => (tr, 0),
                _ => return false,
            };
            let ts = &w.starts[tr];
            let base = self.buf.display_col(tr, ts[tk]);
            let end = ts.get(tk + 1).map(|e| e - 1).unwrap_or(self.buf.line_len(tr));
            let col = self.buf.col_for_display(tr, base + goal).clamp(ts[tk], end.max(ts[tk]));
            self.buf.rc_to_pos(tr, col)
        };
        if !extend && !self.buf.sel.is_empty() {
            self.buf.sel = Sel::at(self.buf.sel.head);
        }
        self.buf.move_to(pos, extend);
        self.buf.goal_col = Some(goal);
        true
    }

    /// Display rows: the diff layout, or the folds of a plain file.
    pub(super) fn view_decor(&self) -> Option<&Arc<DiffDecor>> {
        self.decor.as_ref().or(self.wrap_data.as_ref().map(|w| &w.decor)).or(self.fold_decor.as_ref())
    }

    pub(super) fn disp_count(&self) -> usize {
        match self.view_decor() {
            Some(d) => d.rows.len().max(1),
            None => self.buf.line_count(),
        }
    }

    pub(super) fn disp_of(&self, row: usize) -> usize {
        match self.view_decor() {
            Some(d) => disp_of(d, row),
            None => row,
        }
    }

    pub(super) fn line_at_disp(&self, disp: usize) -> usize {
        let last = self.buf.line_count().saturating_sub(1);
        let Some(d) = self.view_decor() else { return disp.min(last) };
        let disp = disp.min(d.rows.len().saturating_sub(1));
        let line = |r: &DRow| match r {
            DRow::Line(l) | DRow::Cont(l, _) => Some(*l),
            _ => None,
        };
        let found = d.rows[disp..].iter().find_map(line).or_else(|| d.rows[..disp].iter().rev().find_map(line));
        found.unwrap_or(0).min(last)
    }

    /// Keeps highlight spans and diagnostics lined up with rows until they're recomputed.
    pub(super) fn splice_decorations(&mut self, changes: &[RowChange]) {
        if let Some(spans) = self.spans.as_mut() {
            let spans = Arc::make_mut(spans);
            for ch in changes {
                let start = ch.start.min(spans.len());
                let end = (ch.old_end + 1).min(spans.len()).max(start);
                // Keep the old colors of the first edited line; it usually still mostly matches.
                let keep = spans.get(ch.start).cloned().unwrap_or_default();
                let mut new: Vec<Vec<(Range<usize>, u8)>> = vec![Vec::new(); ch.new_end - ch.start + 1];
                // A CSV's columns move with every letter typed: those rows are colored again now
                // (not a later line of a cell over several, which a row alone can't tell).
                let in_cell = keep.first().is_some_and(|(_, h)| *h > highlight::COLUMN_BASE);
                match self.lang {
                    Some(lang @ (Lang::Csv | Lang::Tsv)) if !in_cell => {
                        let sep = if lang == Lang::Tsv { b'\t' } else { crate::table::separator(std::path::Path::new("x.csv"), &self.buf.line(0)) };
                        let text: Vec<String> = (ch.start..=ch.new_end).map(|r| self.buf.line(r).trim_end_matches(['\r', '\n']).to_string()).collect();
                        new = highlight::columns(&text.join("\n"), sep);
                    }
                    _ => new[0] = keep,
                }
                spans.splice(start..end, new);
            }
        }
        for ch in changes {
            let delta = ch.new_end as isize - ch.old_end as isize;
            if delta == 0 {
                continue;
            }
            for d in &mut self.diagnostics {
                if d.row > ch.old_end {
                    d.row = (d.row as isize + delta).max(0) as usize;
                    d.end_row = (d.end_row as isize + delta).max(0) as usize;
                }
            }
        }
    }

    pub(super) fn splice_blame(&mut self, changes: &[RowChange]) {
        let Some(lines) = self.blame.as_mut() else { return };
        for ch in changes {
            let start = ch.start.min(lines.len());
            let end = (ch.old_end + 1).min(lines.len()).max(start);
            lines.splice(start..end, std::iter::repeat_n(None, ch.new_end - ch.start + 1));
        }
    }

}

/// Which segment of a wrapped line a column is in.
pub(super) fn seg_index(starts: &[usize], col: usize) -> usize {
    starts.partition_point(|s| *s <= col).saturating_sub(1)
}

/// Where a line wraps at `cols` columns: after the last space that fits (else mid-word), with
/// continuation rows indented like the line itself (unless that leaves too little room).
pub(super) fn wrap_points(buf: &Buffer, row: usize, cols: usize) -> (Vec<usize>, usize) {
    let line = buf.line(row);
    let chars: Vec<char> = line.chars().collect();
    let mut dcols = Vec::with_capacity(chars.len() + 1);
    let mut d = 0;
    for ch in &chars {
        dcols.push(d);
        d = if *ch == '\t' { (d / buf.tab_width + 1) * buf.tab_width } else { d + 1 };
    }
    dcols.push(d);
    let mut starts = vec![0];
    if d <= cols {
        return (starts, 0);
    }
    let lead = chars.iter().take_while(|c| **c == ' ' || **c == '\t').count();
    let indent = if dcols[lead] * 2 < cols { dcols[lead] } else { 0 };
    let mut seg_start = 0;
    let mut room = cols;
    let mut last_break: Option<usize> = None;
    for i in 0..chars.len() {
        if dcols[i + 1] - dcols[seg_start] > room && i > seg_start {
            let b = last_break.filter(|b| *b > seg_start && *b <= i).unwrap_or(i);
            starts.push(b);
            seg_start = b;
            room = cols - indent;
            last_break = None;
        }
        if chars[i] == ' ' && i >= lead {
            last_break = Some(i + 1);
        }
    }
    (starts, indent)
}

pub(super) fn disp_of(d: &DiffDecor, row: usize) -> usize {
    match d.disp_of_line.get(row) {
        Some(v) => *v,
        None => {
            let last = d.disp_of_line.last().copied().unwrap_or(0);
            last + row + 1 - d.disp_of_line.len()
        }
    }
}
