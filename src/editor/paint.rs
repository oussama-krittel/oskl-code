use super::*;

impl Editor {
    // ------------------------------------------------------------ layout

    /// One-line fields read like the rest of the interface; code (highlighted or with brackets
    /// that close themselves) keeps the code font.
    pub(super) fn mono(&self) -> Font {
        if self.mode == EditorMode::SingleLine && self.lang.is_none() && !self.pairs && !self.code {
            return gpui::font(theme::ui_font());
        }
        theme::mono()
    }

    pub(super) fn shape_highlighted(&self, window: &mut Window, row: usize, display: String, map: &[usize]) -> ShapedLine {
        let spans = self.spans.as_ref().and_then(|s| s.get(row)).filter(|s| !s.is_empty());
        // Focus mode dims the rows outside the cursor's paragraph.
        let dim = self.md_dimmed(row);
        let tone = |c: Hsla| if dim { c.opacity(0.3) } else { c };
        let Some(spans) = spans.filter(|_| !display.is_empty()) else {
            return self.shape(window, display, tone(theme::fg()));
        };
        let mono = self.mono();
        let mut italic = mono.clone();
        italic.style = FontStyle::Italic;
        let run = |len: usize, color: Hsla, f: &Font| TextRun { len, font: f.clone(), color: tone(color), background_color: None, underline: None, strikethrough: None };
        let last = map.len() - 1;
        let mut runs = Vec::new();
        let mut pos = 0;
        for (cols, h) in spans {
            let b0 = map[cols.start.min(last)];
            let b1 = map[cols.end.min(last)];
            if b0 < pos || b1 <= b0 {
                continue;
            }
            if b0 > pos {
                runs.push(run(b0 - pos, theme::fg(), &mono));
            }
            let f = if highlight::is_comment(*h) { &italic } else { &mono };
            runs.push(run(b1 - b0, highlight::color(*h), f));
            pos = b1;
        }
        if pos < display.len() {
            runs.push(run(display.len() - pos, theme::fg(), &mono));
        }
        window.text_system().shape_line(display.into(), px(self.text_px()), &runs, None)
    }

    pub(super) fn shape(&self, window: &mut Window, text: String, color: Hsla) -> ShapedLine {
        let runs = if text.is_empty() {
            vec![]
        } else {
            vec![TextRun { len: text.len(), font: self.mono(), color, background_color: None, underline: None, strikethrough: None }]
        };
        window.text_system().shape_line(text.into(), px(self.text_px()), &runs, None)
    }

    pub(super) fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> EditorPaint {
        let font_size = self.text_px();
        let line_h = self.line_height();
        let char_w = match self.char_w {
            // Themes have their own code fonts, so a theme change measures again.
            Some((size, t, w)) if size == font_size && t == theme::current() => w,
            _ => {
                let w = self.shape(window, "0".repeat(20), theme::fg()).width / px(1.) / 20.;
                self.char_w = Some((font_size, theme::current(), w));
                w
            }
        };
        let full = self.mode == EditorMode::Full;
        let focused = self.focus.is_focused(window);
        let left = bounds.left() / px(1.);
        let top = bounds.top() / px(1.);
        let width = bounds.size.width / px(1.);
        let height = bounds.size.height / px(1.);
        self.md_focus_frame(height);
        let line_count = self.buf.line_count();

        // Gutter geometry.
        let blame_w = if full && self.blame_gutter { (char_w * 26.).round() } else { 0. };
        let digits = line_count.to_string().len().max(3) as f32;
        let numbers_w = if full { (digits * char_w + 26.).round() } else { 0. };
        // Room between the numbers and the text for the fold chevrons.
        let text_pad = if full { 18. } else { 2. };
        let text_left = left + blame_w + numbers_w + text_pad;
        let mini = self.minimap_active() && width > 400.;
        let mini_w = if mini { MINI_W } else { 0. };
        let text_w = (width - blame_w - numbers_w - text_pad - 10. - mini_w).max(10.);
        let pad_top = if self.mode == EditorMode::SingleLine { ((height - line_h) / 2.).max(0.) } else { 0. };

        // Word wrap at the editor's width (monospace: a column count).
        let wrap_on = self.wrap_active();
        if wrap_on {
            // A full editor keeps room for its scrollbar; a box (a chat, a commit message) uses
            // its whole width.
            let wrap_w = if full { text_w - 6. } else { width - text_pad - 2. };
            self.ensure_wrap((wrap_w / char_w).floor().max(if full { 20. } else { 8. }) as usize);
            self.scroll_x = 0.;
        } else {
            self.wrap_data = None;
        }

        // Room kept after the text: a field only needs its cursor, or short text slides out of a narrow one.
        let spare = if self.mode == EditorMode::SingleLine { 2. } else { char_w * 8. };

        // Scrolling.
        let disp_count = self.disp_count();
        let content_h = if full { (disp_count.saturating_sub(1)) as f32 * line_h + height } else { disp_count as f32 * line_h };
        // The box was sized at the last frame's width: when the new width wraps to another row
        // count, it's sized again next frame (a refresh asked for while drawing is ignored).
        if (self.chat || self.wrap) && (disp_count.clamp(1, 10) as f32 * line_h - height).abs() > 0.5 {
            window.on_next_frame(|window, _| window.refresh());
        }
        let max_scroll = (content_h - height).max(0.);
        let (row, col) = self.buf.pos_to_rc(self.buf.sel.head);
        let cursor_disp = self.disp_of(row) + seg_index(self.seg_starts(row), col);
        if let Some(link) = &self.scroll_link {
            let (v, g) = link.get();
            if g != self.link_gen {
                self.scroll_y = v;
                self.link_gen = g;
            }
        }
        if std::mem::take(&mut self.center_on_next_layout) {
            self.scroll_y = cursor_disp as f32 * line_h - height / 3.;
            if self.md_typewriter() {
                self.scroll_y = cursor_disp as f32 * line_h + (line_h - height) / 2.;
            }
            self.autoscroll = None;
        }
        if let Some(tight) = self.autoscroll.take() {
            let y = cursor_disp as f32 * line_h;
            let margin = if full && !tight { (line_h * 3.).min(height / 3.) } else { 0. };
            if y < self.scroll_y + margin {
                self.scroll_y = y - margin;
            }
            if y + line_h > self.scroll_y + height - margin {
                self.scroll_y = y + line_h - height + margin;
            }
            // Focus mode: the cursor's line stays in the middle.
            if self.md_typewriter() {
                self.scroll_y = y + (line_h - height) / 2.;
            }
            let x = if self.mode == EditorMode::SingleLine {
                let (text, map) = self.buf.display_line(row);
                self.shape(window, text, theme::fg()).x_for_index(map[col.min(map.len() - 1)]) / px(1.)
            } else {
                self.buf.display_col(row, col) as f32 * char_w
            };
            if !wrap_on && x < self.scroll_x {
                self.scroll_x = (x - char_w * 8.).max(0.);
            }
            if !wrap_on && x > self.scroll_x + text_w - spare.min(char_w * 2.) {
                self.scroll_x = x - text_w + spare;
            }
        }
        self.scroll_y = self.scroll_y.clamp(0., max_scroll);
        if let Some(link) = &self.scroll_link {
            let (v, g) = link.get();
            if (v - self.scroll_y).abs() > 0.01 {
                self.link_gen = g + 1;
                link.set((self.scroll_y, self.link_gen));
                window.request_animation_frame();
            }
        }

        let decor = self.view_decor().cloned();
        let first = (self.scroll_y / line_h) as usize;
        let visible = ((height / line_h).ceil() as usize + 1).min(disp_count.saturating_sub(first));
        let scroll_y = self.scroll_y;
        let y_disp = move |d: usize| top + pad_top + d as f32 * line_h - scroll_y;
        let y_for = |row: usize| y_disp(match &decor { Some(d) => disp_of(d, row), None => row });

        // `.env` values hidden except on the lines with a cursor; colour swatches elsewhere.
        let env_masks = if self.masks_env() { Some(self.env_masks_now()) } else { None };
        let revealed: std::collections::HashSet<usize> = if focused { self.buf.all_sels().iter().map(|s| self.buf.pos_to_rc(s.head).0).collect() } else { Default::default() };
        let mut swatches: Vec<(usize, usize, Hsla)> = Vec::new();
        let mut lines = Vec::with_capacity(visible);
        let mut max_line_w: f32 = 0.;
        let mut fillers: Vec<f32> = Vec::new();
        let mut phantoms: Vec<(f32, usize, ShapedLine, Vec<usize>)> = Vec::new();
        let mut gaps: Vec<(f32, ShapedLine)> = Vec::new();
        let mut tints: Vec<(f32, LineTint)> = Vec::new();
        for d in first..first + visible {
            let row = match decor.as_ref().map(|dec| dec.rows[d]) {
                None => d,
                Some(DRow::Line(r)) if r < line_count => {
                    let tint = decor.as_ref().and_then(|dec| dec.tint.get(r).copied()).unwrap_or(LineTint::None);
                    if tint != LineTint::None {
                        tints.push((y_disp(d), tint));
                    }
                    r
                }
                Some(DRow::Cont(r, _)) if r < line_count => {
                    // A wrapped line's next segment: its line is shaped once (maybe here, if its
                    // first segment is scrolled off the top).
                    if lines.last().map(|l: &(usize, ShapedLine, Vec<usize>)| l.0) == Some(r) {
                        continue;
                    }
                    r
                }
                Some(DRow::Phantom(i)) => {
                    let (text, map) = expand_tabs(decor.as_ref().and_then(|dec| dec.phantom.get(i)).map_or("", String::as_str), self.buf.tab_width);
                    phantoms.push((y_disp(d), i, self.shape(window, text, theme::fg()), map));
                    continue;
                }
                Some(DRow::Gap(n)) => {
                    let text = format!("⋯ {n} unchanged {}", if n == 1 { "line" } else { "lines" });
                    gaps.push((y_disp(d), self.shape(window, text, theme::fg_muted())));
                    continue;
                }
                Some(_) => {
                    fillers.push(y_disp(d));
                    continue;
                }
            };
            let (mut display, mut map) = self.buf.display_line(row);
            if self.secret && map.len() > 1 {
                (display, map) = mask_cols(&display, &map, 0, map.len() - 1);
            } else if let Some(m) = env_masks.as_ref().and_then(|m| m.get(row).cloned().flatten()).filter(|_| !revealed.contains(&row)) {
                (display, map) = mask_cols(&display, &map, m.start, m.end);
            } else if full {
                for (col, color) in self.colors_in(row).into_iter().rev() {
                    (display, map) = insert_gap(&display, &map, col, 2);
                    swatches.push((row, col, color));
                }
            }
            if display.len() > 6000 {
                let mut cut = 6000;
                while !display.is_char_boundary(cut) {
                    cut -= 1;
                }
                display.truncate(cut);
                for b in map.iter_mut() {
                    *b = (*b).min(cut);
                }
            }
            let shaped = self.shape_highlighted(window, row, display, &map);
            max_line_w = max_line_w.max(shaped.width / px(1.));
            lines.push((row, shaped, map));
        }
        let max_scroll_x = if wrap_on { 0. } else { (max_line_w - text_w + spare).max(0.) };
        self.scroll_x = self.scroll_x.clamp(0., max_scroll_x.max(self.scroll_x.min(max_scroll_x + 1.)));
        if self.scroll_x > max_scroll_x && self.drag.is_none() {
            self.scroll_x = max_scroll_x;
        }

        let text_x = text_left - self.scroll_x;
        let x_for = |shaped: &ShapedLine, map: &Vec<usize>, col: usize| -> f32 {
            shaped.x_for_index(map[col.min(map.len() - 1)]) / px(1.)
        };
        // Wrap-aware geometry: a column's (x, y), and a column range split into on-screen pieces.
        // Without wrap every row is one segment and these are the plain x_for / y_for.
        let wd = self.wrap_data.clone().filter(|_| wrap_on);
        let starts = |r: usize| -> Vec<usize> { wd.as_ref().and_then(|w| w.starts.get(r).cloned()).unwrap_or_else(|| vec![0]) };
        let ind = |r: usize, k: usize| if k == 0 { 0. } else { wd.as_ref().and_then(|w| w.indent.get(r)).copied().unwrap_or(0) as f32 * char_w };
        let at = |r: usize, shaped: &ShapedLine, map: &Vec<usize>, col: usize| -> (f32, f32) {
            let st = starts(r);
            let k = seg_index(&st, col);
            (text_x + ind(r, k) + x_for(shaped, map, col) - x_for(shaped, map, st[k]), y_for(r) + k as f32 * line_h)
        };
        let spans = |r: usize, shaped: &ShapedLine, map: &Vec<usize>, c0: usize, c1: usize| -> Vec<(f32, f32, f32)> {
            let st = starts(r);
            let mut out = Vec::new();
            for k in 0..st.len() {
                let (s, e) = (st[k], st.get(k + 1).copied().unwrap_or(usize::MAX));
                let (a, b) = (c0.max(s), c1.min(e));
                if a > b || (a == b && c0 != c1) {
                    continue;
                }
                let base = text_x + ind(r, k) - x_for(shaped, map, s);
                out.push((base + x_for(shaped, map, a), base + x_for(shaped, map, b), y_for(r) + k as f32 * line_h));
            }
            out
        };
        let nsegs = |r: usize| starts(r).len();

        let mut p = EditorPaint::default();
        p.bounds = bounds;
        // Text stops where the minimap starts.
        p.text_clip = Bounds::new(point(px(text_left - text_pad / 2.), bounds.top()), size(px(width - (text_left - left) + text_pad / 2. - if mini { mini_w + 12. } else { 0. }), bounds.size.height));
        p.line_h = px(line_h);

        if full {
            p.background = Some(theme::bg_editor());
        }

        // Diff decorations.
        let full_w = size(px(width), px(line_h));
        let gutter_tints: Vec<(f32, LineTint)> = tints.iter().copied().chain(phantoms.iter().map(|(y, ..)| (*y, LineTint::Removed))).collect();
        for (y, tint) in &tints {
            let color = if *tint == LineTint::Added { theme::diff_ins_line() } else { theme::diff_del_line() };
            p.quads_under.push(fill(Bounds::new(point(px(left), px(*y)), full_w), color));
        }
        for y in &fillers {
            p.quads_under.push(fill(Bounds::new(point(px(left), px(*y)), full_w), theme::diff_filler()));
        }
        for (y, shaped) in gaps {
            p.quads_under.push(fill(Bounds::new(point(px(left), px(y)), full_w), theme::diff_filler()));
            p.text.push((point(px(text_x), px(y)), shaped));
        }
        for (y, i, shaped, map) in phantoms {
            p.quads_under.push(fill(Bounds::new(point(px(left), px(y)), full_w), theme::diff_del_line()));
            for r in decor.as_ref().and_then(|d| d.phantom_words.get(i)).into_iter().flatten() {
                let (x0, x1) = (x_for(&shaped, &map, r.start), x_for(&shaped, &map, r.end));
                p.quads_under.push(fill(Bounds::new(point(px(text_x + x0), px(y)), size(px(x1 - x0), px(line_h))), theme::diff_del_char()));
            }
            p.text.push((point(px(text_x), px(y)), shaped));
        }
        // Changed words inside changed lines, like VS Code.
        if let Some(dec) = &decor {
            for (r, shaped, map) in &lines {
                let Some(words) = dec.words.get(r) else { continue };
                let color = if dec.tint.get(*r) == Some(&LineTint::Added) { theme::diff_ins_char() } else { theme::diff_del_char() };
                for w in words {
                    let x0 = x_for(shaped, map, w.start);
                    let x1 = x_for(shaped, map, w.end);
                    if x1 > x0 {
                        p.quads_under.push(fill(Bounds::new(point(px(text_x + x0), px(y_for(*r))), size(px(x1 - x0), px(line_h))), color));
                    }
                }
            }
        }

        // Current line highlight.
        if full && self.buf.sel.is_empty() && lines.iter().any(|(r, _, _)| *r == row) {
            p.quads_under.push(fill(
                Bounds::new(point(px(left + blame_w), px(y_for(row))), size(px(width - blame_w), px(line_h * nsegs(row) as f32))),
                theme::line_highlight(),
            ));
        }

        // The lines "find in selection" is limited to.
        if let Some(scope) = &self.find_scope {
            for (row, _, _) in &lines {
                let rs = self.buf.line_start(*row);
                if rs < scope.end && scope.start <= rs + self.buf.line_len(*row) {
                    p.quads_under.push(fill(Bounds::new(point(px(text_left - text_pad / 2.), px(y_for(*row))), size(px(width - (text_left - left) + text_pad / 2.), px(line_h * nsegs(*row) as f32))), theme::ghost_fill().opacity(0.5)));
                }
            }
        }

        // Find bar matches (the current one stronger).
        if !self.find_matches.is_empty() {
            for (row, shaped, map) in &lines {
                let rs = self.buf.line_start(*row);
                let re = rs + self.buf.line_len(*row);
                let first = self.find_matches.partition_point(|m| m.end <= rs);
                for (i, m) in self.find_matches.iter().enumerate().skip(first) {
                    if m.start > re {
                        break;
                    }
                    let c0 = m.start.max(rs) - rs;
                    let c1 = m.end.min(re) - rs;
                    let current = self.find_current == Some(i);
                    for (x0, x1, y) in spans(*row, shaped, map, c0, c1) {
                        let b = Bounds::new(point(px(x0), px(y)), size(px((x1 - x0).max(2.)), px(line_h)));
                        p.quads_under.push(if current {
                            fill(b, theme::warning().opacity(0.4)).border_widths(px(1.)).border_color(theme::warning())
                        } else {
                            fill(b, theme::find_match())
                        });
                    }
                }
            }
        }
        // Old command-line search highlight.
        if let Some(q) = self.search.as_ref().filter(|q| !q.is_empty() && self.find_matches.is_empty()) {
            let lo = lines.first().map(|l| l.0).unwrap_or(0);
            let hi = lines.last().map(|l| l.0 + 1).unwrap_or(0);
            for (row, cols) in self.buf.find_all(q, lo..hi) {
                if let Some((_, shaped, map)) = lines.iter().find(|(r, _, _)| *r == row) {
                    for (x0, x1, y) in spans(row, shaped, map, cols.start, cols.end) {
                        p.quads_under.push(fill(Bounds::new(point(px(x0), px(y)), size(px((x1 - x0).max(2.)), px(line_h))), theme::find_match()));
                    }
                }
            }
        }

        // ⌘-hover: the name or path a click would follow.
        if let Some((link, color)) = self.link.clone() {
            let (row, c0) = self.buf.pos_to_rc(link.start);
            let c1 = c0 + (link.end - link.start);
            if let Some((_, shaped, map)) = lines.iter().find(|(r, _, _)| *r == row) {
                for (x0, x1, y) in spans(row, shaped, map, c0, c1) {
                    p.quads_under.push(fill(Bounds::new(point(px(x0), px(y + line_h - 2.)), size(px(x1 - x0), px(1.))), color));
                }
            }
        }

        // Selections (every cursor's).
        let color = if focused { theme::selection() } else { theme::selection_inactive() };
        // The current find match is drawn in its own colour, not hidden under the selection.
        let current_match = self.find_current.and_then(|i| self.find_matches.get(i)).cloned();
        for sel in self.buf.all_sels().into_iter().map(|s| s.range()).filter(|r| !r.is_empty() && Some(r) != current_match.as_ref()) {
            for (row, shaped, map) in &lines {
                let rs = self.buf.line_start(*row);
                let re = rs + self.buf.line_len(*row);
                if sel.start > re || sel.end < rs || (sel.end == rs && sel.start < rs) {
                    continue;
                }
                let s = sel.start.max(rs) - rs;
                let e = sel.end.min(re) - rs;
                let pieces = spans(*row, shaped, map, s, e);
                let n = pieces.len();
                for (i, (x0, mut x1, y)) in pieces.into_iter().enumerate() {
                    if sel.end > re && i + 1 == n {
                        x1 += char_w * 0.6;
                    }
                    if x1 <= x0 {
                        continue;
                    }
                    p.quads_under.push(fill(
                        Bounds::new(point(px(x0), px(y)), size(px(x1 - x0), px(line_h))),
                        color,
                    ));
                }
            }
        }

        // Merge conflicts: current (green) and incoming (blue) blocks, actions on the <<<<<<< line.
        self.conflict_hits.clear();
        if full {
            self.refresh_conflicts();
        }
        if full && !self.conflicts.is_empty() {
            let width_all = px(width);
            let (cur_head, cur_body) = (theme::diff_ins_char(), theme::diff_ins_line());
            let (inc_head, inc_body) = (theme::gutter_modified().opacity(0.43), theme::gutter_modified().opacity(0.15));
            let base_tint = theme::fg_dim().opacity(0.13);
            let first_row = lines.first().map(|l| l.0).unwrap_or(0);
            let last_row = lines.last().map(|l| l.0).unwrap_or(0);
            for (ix, c) in self.conflicts.clone().iter().enumerate() {
                if c.end < first_row || c.start > last_row {
                    continue;
                }
                for (row, shaped, map) in &lines {
                    let tint = if *row == c.start {
                        cur_head
                    } else if *row < c.base.unwrap_or(c.mid) && *row > c.start {
                        cur_body
                    } else if c.base.is_some_and(|b| *row >= b) && *row < c.mid {
                        base_tint
                    } else if *row == c.mid {
                        gpui::transparent_black()
                    } else if *row > c.mid && *row < c.end {
                        inc_body
                    } else if *row == c.end {
                        inc_head
                    } else {
                        continue;
                    };
                    p.quads_under.push(fill(Bounds::new(point(bounds.left(), px(y_for(*row))), size(width_all, px(line_h * nsegs(*row) as f32))), tint));
                    if *row == c.start {
                        let (end_x, end_y) = at(*row, shaped, map, self.buf.line_len(*row));
                        let mut x = end_x + char_w * 3.;
                        let y_row = end_y;
                        let actions = [
                            ("Accept Current", ConflictAction::Current),
                            ("Accept Incoming", ConflictAction::Incoming),
                            ("Accept Both", ConflictAction::Both),
                            ("Compare", ConflictAction::Compare),
                            ("Merge Editor", ConflictAction::MergeEditor),
                        ];
                        for (i, (label, action)) in actions.into_iter().enumerate() {
                            if i > 0 {
                                let sep = self.shape(window, "|".into(), theme::fg_muted());
                                p.overlay_text.push((point(px(x), px(y_row)), sep.clone()));
                                x += sep.width / px(1.) + char_w;
                            }
                            let shaped = self.shape(window, label.into(), theme::fg());
                            let w = shaped.width / px(1.);
                            let hit = Bounds::new(point(px(x), px(y_row)), size(px(w), px(line_h)));
                            p.overlay_text.push((point(px(x), px(y_row)), shaped));
                            self.conflict_hits.push((hit, ix, action));
                            x += w + char_w;
                        }
                    }
                }
            }
        }

        if full {
            // Indent guides (blank lines take the indent of the next line with text).
            let unit = if self.buf.indent.starts_with('\t') { self.buf.tab_width } else { self.buf.indent.chars().count() }.max(1);
            for (row, _, _) in &lines {
                let w = self.buf.indent_width(*row).or_else(|| (row + 1..(row + 200).min(line_count)).find_map(|r| self.buf.indent_width(r))).unwrap_or(0);
                for k in 0..w / unit {
                    let x = text_x + (k * unit) as f32 * char_w;
                    if x >= text_left - 1. {
                        p.quads_under.push(fill(Bounds::new(point(px(x.round()), px(y_for(*row))), size(px(1.), px(line_h * nsegs(*row) as f32))), theme::indent_guide()));
                    }
                }
            }
            // Matching bracket.
            if focused
                && self.buf.extra.is_empty()
                && let Some((a, b)) = self.buf.matching_bracket(self.buf.sel.head)
            {
                for pos in [a, b] {
                    let (r, c) = self.buf.pos_to_rc(pos);
                    if let Some((_, shaped, map)) = lines.iter().find(|(lr, _, _)| *lr == r) {
                        let (x0, y0) = at(r, shaped, map, c);
                        let w = x_for(shaped, map, c + 1) - x_for(shaped, map, c);
                        let bb = Bounds::new(point(px(x0), px(y0)), size(px(w.max(2.)), px(line_h)));
                        p.quads_under.push(fill(bb, theme::bracket_match()).border_widths(px(1.)).border_color(theme::bracket_match_border()));
                    }
                }
            }
            // "⋯" after a folded line.
            for (row, shaped, map) in lines.iter().filter(|(r, _, _)| self.is_folded(*r)) {
                let (ex, ey) = at(*row, shaped, map, self.buf.line_len(*row));
                let x = ex + char_w;
                let label = self.shape(window, " ⋯ ".into(), theme::fg_dim());
                let bb = Bounds::new(point(px(x), px(ey + 2.)), size(label.width, px(line_h - 4.)));
                p.quads_under.push(fill(bb, theme::hover()).corner_radii(px(3.)));
                p.text.push((point(px(x), px(ey)), label));
            }
        }

        // Colour swatches, in the gap opened before each colour.
        let sw = (char_w * 1.5).min(line_h * 0.7).round();
        for (srow, scol, color) in &swatches {
            if let Some((_, shaped, map)) = lines.iter().find(|(r, _, _)| r == srow) {
                let (x, y) = at(*srow, shaped, map, *scol);
                let gap = 2. * char_w;
                let b = Bounds::new(point(px((x - gap + (gap - sw) / 2.).round()), px((y + (line_h - sw) / 2.).round())), size(px(sw), px(sw)));
                p.quads_under.push(fill(b, *color).corner_radii(px(2.)).border_widths(px(1.)).border_color(theme::fg_muted().opacity(0.7)));
            }
        }

        // Text.
        for (row, shaped, map) in &lines {
            let st = starts(*row);
            if st.len() == 1 {
                p.text.push((point(px(text_x), px(y_for(*row))), shaped.clone()));
                continue;
            }
            // Each segment paints the whole line shifted left, clipped to that segment's text.
            for k in 0..st.len() {
                let x0 = x_for(shaped, map, st[k]);
                let x1 = st.get(k + 1).map(|e| x_for(shaped, map, *e)).unwrap_or(shaped.width / px(1.));
                let y = y_for(*row) + k as f32 * line_h;
                let left_x = text_x + ind(*row, k);
                // Exactly the segment: any wider shows a sliver of the next one's first letter.
                let clip = Bounds::new(point(px(left_x), px(y)), size(px(x1 - x0), px(line_h)));
                p.text_clipped.push((point(px(left_x - x0), px(y)), shaped.clone(), clip));
            }
        }
        if self.buf.len() == 0 && !self.placeholder.is_empty() {
            let ph = self.shape(window, self.placeholder.to_string(), theme::fg_muted());
            p.text.push((point(px(text_left), px(top + pad_top)), ph));
        }

        // Extra cursors.
        if focused {
            for s in &self.buf.extra {
                let (r, c) = self.buf.pos_to_rc(s.head);
                if let Some((_, shaped, map)) = lines.iter().find(|(lr, _, _)| *lr == r) {
                    let (x, y) = at(r, shaped, map, c);
                    p.quads_over.push(fill(Bounds::new(point(px(x), px(y)), size(px(2.), px(line_h))), theme::cursor()));
                }
            }
        }

        // Cursor.
        if focused
            && let Some((_, shaped, map)) = lines.iter().find(|(r, _, _)| *r == row)
        {
            let (x, y) = at(row, shaped, map, col);
            p.cursor = Some(fill(Bounds::new(point(px(x), px(y)), size(px(2.), px(line_h))), theme::cursor()));
        } else if focused && self.buf.len() == 0 {
            p.cursor = Some(fill(Bounds::new(point(px(text_left), px(top + pad_top)), size(px(2.), px(line_h))), theme::cursor()));
        }

        // Variables (`{{name}}` in an API field): underlined when nothing sets them; hovering opens their card.
        let mut var_hits = Vec::new();
        for d in self.diagnostics.iter().filter(|d| d.source == "variable") {
            let Some((_, shaped, map)) = lines.iter().find(|(r, _, _)| *r == d.row) else { continue };
            for (x0, x1, sy) in spans(d.row, shaped, map, d.col, d.end_col) {
                var_hits.push((Bounds::new(point(px(x0), px(sy)), size(px(x1 - x0), px(line_h))), d.row));
                if d.severity == Severity::Info {
                    continue;
                }
                let mut pb = PathBuilder::stroke(px(1.));
                let base = sy + line_h - 2.5;
                pb.move_to(point(px(x0), px(base)));
                let (mut x, mut up) = (x0, true);
                while x < x1 {
                    x = (x + 2.).min(x1);
                    pb.line_to(point(px(x), px(if up { base - 2. } else { base })));
                    up = !up;
                }
                if let Ok(path) = pb.build() {
                    p.paths.push((path, d.severity.color()));
                }
            }
        }
        if !full {
            self.diag_hits = var_hits.clone();
        }

        if full {
            let gutter_w = blame_w + numbers_w;
            p.gutter_bg = Some(fill(Bounds::new(bounds.origin, size(px(gutter_w + text_pad / 2.), bounds.size.height)), theme::bg_editor()));

            // The change's color runs through the gutter, with a solid edge.
            for (y, tint) in gutter_tints {
                let (line, edge) = if tint == LineTint::Added { (theme::diff_ins_line(), theme::git_added()) } else { (theme::diff_del_line(), theme::git_deleted()) };
                p.quads_over.push(fill(Bounds::new(point(px(left + blame_w), px(y)), size(px(numbers_w + text_pad / 2.), px(line_h))), line));
                p.quads_over.push(fill(Bounds::new(point(px(left + blame_w), px(y)), size(px(3.), px(line_h))), edge));
            }

            // Line numbers.
            let numbers_right = left + blame_w + numbers_w - 14.;
            for (r, _, _) in &lines {
                let color = match decor.as_ref().and_then(|d| d.tint.get(*r)) {
                    _ if *r == row => theme::line_number_active(),
                    Some(LineTint::Added) => theme::git_added(),
                    Some(LineTint::Removed) => theme::git_deleted(),
                    _ => theme::line_number(),
                };
                let label = self.shape(window, (r + 1).to_string(), color);
                let x = numbers_right - label.width / px(1.);
                p.overlay_text.push((point(px(x), px(y_for(*r))), label));
            }

            // Fold chevrons: ▸ on folded lines, a faint ▾ where something is nested below.
            let chevron_x = left + blame_w + numbers_w + 1.;
            for (r, _, _) in lines.iter().filter(|_| self.decor.is_none()) {
                let folded = self.is_folded(*r);
                if !folded && !self.foldable_quick(*r) {
                    continue;
                }
                let (glyph, color) = if folded { ("▸", theme::fg()) } else { ("▾", theme::line_number()) };
                let label = self.shape(window, glyph.into(), color);
                p.overlay_text.push((point(px(chevron_x), px(y_for(*r))), label));
            }

            // Git change markers.
            let mark_x = left + blame_w + numbers_w - 8.;
            for (r, _, _) in lines.iter().filter(|_| self.decor.is_none()) {
                let color = match self.marks.get(*r) {
                    Some(&MARK_ADDED) => theme::gutter_added(),
                    Some(&MARK_MODIFIED) => theme::gutter_modified(),
                    Some(&MARK_DELETED) => {
                        p.quads_over.push(fill(
                            Bounds::new(point(px(mark_x - 2.), px(y_for(*r) - 2.)), size(px(7.), px(4.))),
                            theme::gutter_deleted(),
                        ));
                        continue;
                    }
                    _ => continue,
                };
                p.quads_over.push(fill(Bounds::new(point(px(mark_x), px(y_for(*r))), size(px(3.), px(line_h))), color));
            }

            // Blame gutter.
            if self.blame_gutter {
                p.quads_over.push(fill(
                    Bounds::new(bounds.origin, size(px(blame_w), bounds.size.height)),
                    theme::bg_side(),
                ));
                let blame = self.blame.as_ref();
                let mut prev_sha: Option<&str> = None;
                for (r, _, _) in &lines {
                    let commit = blame.and_then(|b| b.get(*r)).and_then(|c| c.as_ref());
                    let sha = commit.map(|c| c.sha.as_str());
                    let y = y_for(*r);
                    if let Some(c) = commit {
                        let age_days = (util::now() - c.time) as f64 / 86400.;
                        let bar = if c.is_uncommitted() { theme::warning() } else { theme::blame_age(age_days) };
                        p.quads_over.push(fill(Bounds::new(point(px(left), px(y)), size(px(3.), px(line_h))), bar));
                    }
                    let first_line = lines.first().map(|l| l.0) == Some(*r);
                    if sha != prev_sha || first_line {
                        if !first_line {
                            p.quads_over.push(fill(Bounds::new(point(px(left), px(y)), size(px(blame_w), px(1.))), theme::border()));
                        }
                        if let Some(c) = commit {
                            let label = blame_label(c, self.user_email.as_deref(), 26);
                            let shaped = self.shape(window, label, theme::fg_muted());
                            p.overlay_text.push((point(px(left + 8.), px(y)), shaped));
                        }
                    }
                    prev_sha = sha;
                }
            }

            // Diagnostics: wavy underline, faint line tint and the message at the end of the line.
            let mut diag_rows = std::collections::HashSet::new();
            let mut hits = Vec::new();
            for d in self.diagnostics.iter().filter(|d| d.source != "variable") {
                for (r, shaped, map) in lines.iter().filter(|(r, _, _)| *r >= d.row && *r <= d.end_row) {
                    let y = y_for(*r);
                    let len = self.buf.line_len(*r);
                    let c0 = if *r == d.row { d.col.min(len) } else { 0 };
                    let mut c1 = if *r == d.end_row { d.end_col.min(len) } else { len };
                    if c1 <= c0 {
                        // Point diagnostics (tsc) underline the word they point at.
                        let pos = self.buf.rc_to_pos(*r, c0);
                        let w = self.buf.word_range_at(pos);
                        let ls = self.buf.line_start(*r);
                        c1 = if w.end > pos { w.end - ls } else { c0 + 1 };
                    }
                    let color = d.severity.color();
                    for (x0, x1, sy) in spans(*r, shaped, map, c0, c1) {
                        let x1 = x1.max(x0 + char_w);
                        hits.push((Bounds::new(point(px(x0), px(sy)), size(px(x1 - x0), px(line_h))), d.row));
                        let mut pb = PathBuilder::stroke(px(1.));
                        let base = sy + line_h - 2.5;
                        pb.move_to(point(px(x0), px(base)));
                        let mut x = x0;
                        let mut up = true;
                        while x < x1 {
                            x = (x + 2.).min(x1);
                            pb.line_to(point(px(x), px(if up { base - 2. } else { base })));
                            up = !up;
                        }
                        if let Ok(path) = pb.build() {
                            p.paths.push((path, color));
                        }
                    }
                    if *r == d.row && diag_rows.insert(*r) {
                        p.quads_under.push(fill(Bounds::new(point(px(left + blame_w), px(y)), size(px(width - blame_w), px(line_h * nsegs(*r) as f32))), color.opacity(0.07)));
                        let more = self.diagnostics.iter().filter(|o| o.row == *r).count();
                        let text = tserror::label(&d.message, d.source == "ts");
                        let label = if more > 1 { format!("● {text}  (+{})", more - 1) } else { format!("● {text}") };
                        let shaped_label = self.shape(window, label, color.opacity(0.85));
                        let (ex, ey) = at(*r, shaped, map, len);
                        hits.push((Bounds::new(point(px(ex + char_w * 3.), px(ey)), size(shaped_label.width, px(line_h))), d.row));
                        p.text.push((point(px(ex + char_w * 3.), px(ey)), shaped_label));
                    }
                }
            }

            hits.extend(var_hits);
            self.diag_hits = hits;
            if self.blame_gutter || diag_rows.contains(&row) {
            } else if focused
                && self.buf.sel.is_empty()
                && let Some(c) = self.blame.as_ref().and_then(|b| b.get(row)).and_then(|c| c.clone())
                && let Some((_, shaped, map)) = lines.iter().find(|(r, _, _)| *r == row)
            {
                // Inline blame for the current line, GitLens-style.
                let who = blame_author(&c, self.user_email.as_deref());
                let label = if c.is_uncommitted() {
                    format!("{who}, Uncommitted changes")
                } else {
                    format!("{who}, {} • {}", util::relative_time(c.time), c.summary)
                };
                let shaped_label = self.shape(window, label, theme::fg_muted());
                let (ex, ey) = at(row, shaped, map, self.buf.line_len(row));
                p.text.push((point(px(ex + char_w * 4.), px(ey)), shaped_label));
            }

            // Minimap: each line's words as small bars in their colors, the part on screen
            // shaded. Taller files than it can show scroll inside it along with the view.
            self.layout_minimap = None;
            if mini {
                let mini_left = left + width - 12. - mini_w;
                let mini_bounds = Bounds::new(point(px(mini_left), bounds.top()), size(px(mini_w), bounds.size.height));
                p.quads_over.push(fill(mini_bounds, theme::bg_editor()));
                p.quads_over.push(fill(Bounds::new(point(px(mini_left), bounds.top()), size(px(1.), bounds.size.height)), theme::border().opacity(0.6)));
                let rows_fit = (height / MINI_LINE_H).floor().max(1.) as usize;
                let first_vis = lines.first().map(|l| l.0).unwrap_or(0);
                let last_vis = lines.last().map(|l| l.0).unwrap_or(first_vis);
                let frac = if max_scroll > 0. { self.scroll_y / max_scroll } else { 0. };
                let first_row = (line_count.saturating_sub(rows_fit) as f32 * frac).round() as usize;
                let cols = ((mini_w - 8.) / MINI_CHAR_W) as usize;
                for (i, row) in (first_row..line_count.min(first_row + rows_fit)).enumerate() {
                    let y = top + i as f32 * MINI_LINE_H;
                    let text = self.buf.line(row);
                    let spans = self.spans.as_ref().and_then(|s| s.get(row));
                    let color_at = |col: usize| {
                        spans.and_then(|sp| sp.iter().find(|(r, _)| r.contains(&col))).map(|(_, h)| highlight::color(*h)).unwrap_or(theme::fg())
                    };
                    let mut col = 0usize;
                    let mut run: Option<(usize, Hsla)> = None;
                    let flush = |start: usize, end: usize, color: Hsla, p: &mut EditorPaint| {
                        let x = mini_left + 4. + start as f32 * MINI_CHAR_W;
                        p.quads_over.push(fill(Bounds::new(point(px(x), px(y)), size(px((end - start) as f32 * MINI_CHAR_W), px(MINI_LINE_H - 0.5))), color.opacity(0.75)));
                    };
                    // `col`: where it's drawn (tabs are 4 wide); `ci`: the char, for its color.
                    for (ci, ch) in text.chars().enumerate() {
                        if col >= cols {
                            break;
                        }
                        let w = if ch == '\t' { 4 } else { 1 };
                        if ch.is_whitespace() {
                            if let Some((s, c)) = run.take() {
                                flush(s, col, c, &mut p);
                            }
                        } else {
                            let c = color_at(ci);
                            match run {
                                Some((_, rc)) if rc == c => {}
                                Some((s, rc)) => {
                                    flush(s, col, rc, &mut p);
                                    run = Some((col, c));
                                }
                                None => run = Some((col, c)),
                            }
                        }
                        col += w;
                    }
                    if let Some((s, c)) = run {
                        flush(s, col.min(cols), c, &mut p);
                    }
                }
                // The lines on screen.
                if last_vis + 1 > first_row {
                    let a = first_vis.saturating_sub(first_row) as f32 * MINI_LINE_H;
                    let b = ((last_vis + 1).saturating_sub(first_row) as f32 * MINI_LINE_H).max(a + MINI_LINE_H);
                    let shade = if self.minimap_drag { 0.16 } else { 0.09 };
                    p.quads_over.push(fill(Bounds::new(point(px(mini_left + 1.), px(top + a)), size(px(mini_w - 1.), px((b - a).min(height - a)))), theme::fg().opacity(shade)));
                }
                self.layout_minimap = Some(MinimapGeom { bounds: mini_bounds, first_row });
            }

            // Scrollbar.
            if max_scroll > 0. {
                let track = Bounds::new(point(px(left + width - 12.), bounds.top()), size(px(12.), bounds.size.height));
                let thumb_h = (height * height / content_h).max(24.);
                let thumb_y = top + (self.scroll_y / max_scroll) * (height - thumb_h);
                let thumb = Bounds::new(point(px(left + width - 11.), px(thumb_y)), size(px(10.), px(thumb_h)));
                p.quads_over.push(fill(Bounds::new(point(px(left + width - 8.), px(thumb_y)), size(px(6.), px(thumb_h))), theme::scrollbar()).corner_radii(px(3.)));
                // Cursor position tick.
                let tick_y = top + (cursor_disp as f32 * line_h / content_h.max(1.)) * height;
                p.quads_over.push(fill(Bounds::new(point(px(left + width - 12.), px(tick_y)), size(px(12.), px(2.))), theme::cursor().opacity(0.6)));
                self.layout_scrollbar = Some(ScrollbarGeom { track, thumb, max_scroll });
            } else {
                self.layout_scrollbar = None;
            }
        }

        // Sticky scroll: the declarations scrolled off the top stay there, over the first lines.
        let mut sticky = Vec::new();
        if full && sticky_scroll() && self.decor.is_none() && self.diff_role == DiffRole::None && self.path.is_some() && self.folds.is_empty() && !wrap_on {
            let symbols = self.symbols();
            let at = |n: usize| lines.get(n).map_or(usize::MAX, |l| l.0);
            let pinned: Vec<(usize, usize)> = crate::symbols::pinned(&symbols, at, STICKY_MAX).iter().map(|s| (s.row, s.col)).collect();
            if !pinned.is_empty() && pinned.len() as f32 * line_h < height / 2. {
                let right = left + width - 12. - mini_w;
                let (n, edge) = (pinned.len() as f32, top);
                p.sticky_quads.push(fill(Bounds::new(point(px(left), px(edge)), size(px(right - left), px(n * line_h))), theme::bg_editor()));
                p.sticky_quads.push(fill(Bounds::new(point(px(left), px(edge + n * line_h - 1.)), size(px(right - left), px(1.))), theme::border()));
                let numbers_right = left + blame_w + numbers_w - 14.;
                for (i, (r, c)) in pinned.into_iter().enumerate() {
                    let y = edge + i as f32 * line_h;
                    let (mut display, mut map) = self.buf.display_line(r);
                    if display.len() > 1000 {
                        let cut = (0..=1000).rev().find(|b| display.is_char_boundary(*b)).unwrap_or(0);
                        display.truncate(cut);
                        map.iter_mut().for_each(|b| *b = (*b).min(cut));
                    }
                    let shaped = self.shape_highlighted(window, r, display, &map);
                    p.sticky_text.push((point(px(text_left), px(y)), shaped));
                    let label = self.shape(window, (r + 1).to_string(), theme::line_number());
                    p.sticky_nums.push((point(px(numbers_right - label.width / px(1.)), px(y)), label));
                    sticky.push((Bounds::new(point(px(left), px(y)), size(px(right - left), px(line_h))), r, c));
                }
            }
        }

        self.layout = Some(Layout {
            bounds,
            sticky,
            text_left,
            gutter_left: left,
            blame_w,
            line_h,
            char_w,
            pad_top,
            lines,
            scrollbar: self.layout_scrollbar.take(),
            minimap: self.layout_minimap.take(),
        });
        p
    }
}

impl Editor {
    // ------------------------------------------------------------ env values, colours

    /// The width drawn into last frame, and how far the text is scrolled sideways.
    #[cfg(test)]
    pub fn drawn_width(&self) -> (f32, f32) {
        (self.layout.as_ref().map_or(0., |l| l.bounds.size.width / px(1.)), self.scroll_x)
    }

    /// The open hover card's declaration and description.
    #[cfg(test)]
    pub fn hover_card(&self) -> Option<(String, String)> {
        self.hover_info.as_ref().map(|h| (h.info.sig.clone(), h.info.doc.text.clone()))
    }

    /// The middle of the character at `pos`, on screen.
    #[cfg(test)]
    pub fn point_of(&self, pos: usize) -> Option<Point<Pixels>> {
        let l = self.layout.as_ref()?;
        let a = self.anchor_below(pos)?;
        Some(point(a.x + px(l.char_w / 2.), a.y - px(l.line_h / 2.)))
    }

    /// Whether the problems card is open.
    #[cfg(test)]
    pub fn problem_card_open(&self) -> bool {
        self.hover_diag.is_some()
    }

    /// Where problems were drawn in the last layout (underlines, then labels).
    #[cfg(test)]
    pub fn problem_spots(&self) -> Vec<Bounds<Pixels>> {
        self.diag_hits.iter().map(|(b, _)| *b).collect()
    }

    /// The text drawn for a row in the last layout (masks and swatch gaps included).
    #[cfg(test)]
    pub fn shown_row(&self, row: usize) -> Option<String> {
        self.layout.as_ref()?.lines.iter().find(|(r, _, _)| *r == row).map(|(_, s, _)| s.text.to_string())
    }

    /// `.env` files show their values as dots, except on the line being edited.
    pub(super) fn masks_env(&self) -> bool {
        self.mode == EditorMode::Full && self.path.as_deref().is_some_and(secrets::is_env_path)
    }

    pub(super) fn env_masks_now(&mut self) -> Arc<Vec<Option<Range<usize>>>> {
        let version = self.buf.version();
        if let Some((v, m)) = &self.env_masks
            && *v == version
        {
            return m.clone();
        }
        let m = Arc::new(secrets::env_masks(&self.buf.text()));
        self.env_masks = Some((version, m.clone()));
        m
    }

    /// Colours written on a row: the column the swatch goes before (the opening quote when the
    /// colour is the whole string) and the colour.
    pub(super) fn colors_in(&self, row: usize) -> Vec<(usize, Hsla)> {
        let Some(lang) = self.lang else { return Vec::new() };
        let line = self.buf.line(row);
        if line.len() > 3_000 || !(line.contains('#') || line.contains("rgb") || line.contains("hsl")) {
            return Vec::new();
        }
        let chars: Vec<char> = line.chars().collect();
        let spans = self.spans.as_ref().and_then(|s| s.get(row)).filter(|s| !s.is_empty());
        let in_string = |col: usize| match spans {
            Some(sp) => sp.iter().any(|(r, h)| r.contains(&col) && highlight::name(*h).starts_with("string")),
            None => col > 0 && matches!(chars.get(col - 1), Some('\'' | '"' | '`')),
        };
        colors::find(&line, matches!(lang, Lang::Css | Lang::Html), in_string)
            .into_iter()
            .map(|f| {
                let quote = f.cols.start.checked_sub(1).and_then(|i| chars.get(i)).filter(|q| matches!(q, '\'' | '"' | '`'));
                let whole = quote.is_some() && chars.get(f.cols.end) == quote;
                let [r, g, b, a] = f.rgba;
                (if whole { f.cols.start - 1 } else { f.cols.start }, Hsla::from(Rgba { r, g, b, a }))
            })
            .collect()
    }
}

pub(super) fn blame_author(c: &BlameCommit, user_email: Option<&str>) -> String {
    if c.is_uncommitted() || user_email.is_some_and(|e| e == c.email) {
        "You".into()
    } else {
        c.author.clone()
    }
}

pub(super) fn blame_label(c: &BlameCommit, user_email: Option<&str>, width: usize) -> String {
    if c.is_uncommitted() {
        return "You · uncommitted".into();
    }
    let when = util::short_time(c.time);
    let who = blame_author(c, user_email);
    let room = width.saturating_sub(when.len() + 2);
    let who: String = if who.chars().count() > room {
        who.chars().take(room.saturating_sub(1)).chain(std::iter::once('…')).collect()
    } else {
        who
    };
    format!("{who:<room$} {when}")
}

/// Hides char columns `c0..c1` of a displayed line behind dots (one per char), keeping `map`
/// (char column → byte offset) right.
pub(super) fn mask_cols(display: &str, map: &[usize], c0: usize, c1: usize) -> (String, Vec<usize>) {
    let last = map.len() - 1;
    let (c0, c1) = (c0.min(last), c1.min(last).max(c0.min(last)));
    let (b0, b1) = (map[c0], map[c1]);
    let dot = '•';
    let n = c1 - c0;
    let mut out = String::with_capacity(display.len() + n * 2);
    out.push_str(&display[..b0]);
    out.extend(std::iter::repeat_n(dot, n));
    out.push_str(&display[b1..]);
    let delta = (n * dot.len_utf8()) as isize - (b1 - b0) as isize;
    let map = map
        .iter()
        .enumerate()
        .map(|(k, &b)| if k < c0 { b } else if k <= c1 { b0 + (k - c0) * dot.len_utf8() } else { (b as isize + delta) as usize })
        .collect();
    (out, map)
}

/// Opens a gap of `n` spaces before char column `col` of a displayed line (for a swatch).
pub(super) fn insert_gap(display: &str, map: &[usize], col: usize, n: usize) -> (String, Vec<usize>) {
    let col = col.min(map.len() - 1);
    let b = map[col];
    let mut out = String::with_capacity(display.len() + n);
    out.push_str(&display[..b]);
    out.extend(std::iter::repeat_n(' ', n));
    out.push_str(&display[b..]);
    let map = map.iter().enumerate().map(|(k, &x)| if k >= col { x + n } else { x }).collect();
    (out, map)
}

/// The index of a capture name, for its colour.
pub(super) fn highlight_index(name: &str) -> u8 {
    (0..u8::MAX).find(|i| highlight::name(*i) == name).unwrap_or(0)
}

// ---------------------------------------------------------------- element

#[derive(Default)]
pub struct EditorPaint {
    bounds: Bounds<Pixels>,
    text_clip: Bounds<Pixels>,
    line_h: Pixels,
    background: Option<Hsla>,
    quads_under: Vec<PaintQuad>,
    text: Vec<(Point<Pixels>, ShapedLine)>,
    /// Segments of wrapped lines: the line, where to paint it, and the part to show.
    text_clipped: Vec<(Point<Pixels>, ShapedLine, Bounds<Pixels>)>,
    gutter_bg: Option<PaintQuad>,
    overlay_text: Vec<(Point<Pixels>, ShapedLine)>,
    quads_over: Vec<PaintQuad>,
    paths: Vec<(Path<Pixels>, Hsla)>,
    cursor: Option<PaintQuad>,
    /// Sticky scroll, painted last over everything: its background, line numbers and lines.
    sticky_quads: Vec<PaintQuad>,
    sticky_nums: Vec<(Point<Pixels>, ShapedLine)>,
    sticky_text: Vec<(Point<Pixels>, ShapedLine)>,
}

pub struct EditorElement {
    pub(super) editor: Entity<Editor>,
}

impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        // Wrapped rows count (the chat box): a long line grows the box instead of hiding. The wrap
        // is redone for the text as it is now (at the last width), so the box fits it this frame.
        let (mode, lh, rows, fill) = self.editor.update(cx, |ed, _| {
            if let Some(cols) = ed.wrap_data.as_ref().map(|w| w.key.1).filter(|_| ed.mode == EditorMode::MultiLine && ed.wrap_active()) {
                ed.ensure_wrap(cols);
            }
            (ed.mode, ed.line_height(), ed.disp_count().clamp(1, ed.max_rows.max(1)) as f32, ed.fill_height)
        });
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = match mode {
            EditorMode::Full => relative(1.).into(),
            EditorMode::SingleLine => px(lh + 6.).into(),
            EditorMode::MultiLine if fill => relative(1.).into(),
            EditorMode::MultiLine => px(rows * lh).into(),
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> EditorPaint {
        self.editor.update(cx, |ed, _| ed.layout(bounds, window))
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), p: &mut EditorPaint, window: &mut Window, cx: &mut App) {
        let focus = self.editor.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(bg) = p.background {
                window.paint_quad(fill(p.bounds, bg));
            }
            for q in p.quads_under.drain(..) {
                window.paint_quad(q);
            }
            window.with_content_mask(Some(ContentMask { bounds: p.text_clip }), |window| {
                for (origin, line) in &p.text {
                    line.paint(*origin, p.line_h, gpui::TextAlign::Left, None, window, cx).ok();
                }
                for (origin, line, clip) in &p.text_clipped {
                    window.with_content_mask(Some(ContentMask { bounds: *clip }), |window| {
                        line.paint(*origin, p.line_h, gpui::TextAlign::Left, None, window, cx).ok();
                    });
                }
                for (path, color) in p.paths.drain(..) {
                    window.paint_path(path, color);
                }
                if let Some(c) = p.cursor.take() {
                    window.paint_quad(c);
                }
            });
            if let Some(g) = p.gutter_bg.take() {
                window.paint_quad(g);
            }
            for q in p.quads_over.drain(..) {
                window.paint_quad(q);
            }
            for (origin, line) in &p.overlay_text {
                line.paint(*origin, p.line_h, gpui::TextAlign::Left, None, window, cx).ok();
            }
            for q in p.sticky_quads.drain(..) {
                window.paint_quad(q);
            }
            for (origin, line) in &p.sticky_nums {
                line.paint(*origin, p.line_h, gpui::TextAlign::Left, None, window, cx).ok();
            }
            window.with_content_mask(Some(ContentMask { bounds: p.text_clip }), |window| {
                for (origin, line) in &p.sticky_text {
                    line.paint(*origin, p.line_h, gpui::TextAlign::Left, None, window, cx).ok();
                }
            });
        });
    }
}
