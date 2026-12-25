use super::*;

// ---------------------------------------------------------------- Markdown drawing

pub(super) struct Renderer {
    /// The folder of the Markdown file (relative links and images).
    pub(super) base: PathBuf,
    /// Opens a linked file.
    pub(super) open: Opener,
    pub(super) n: usize,
    pub(super) color: Hsla,
    /// The picture each diagram showed last (covering while a sharper loads).
    pub(super) boxes: Rc<std::cell::RefCell<std::collections::HashMap<PathBuf, Bounds<Pixels>>>>,
    pub(super) ready: Rc<std::cell::RefCell<std::collections::HashMap<PathBuf, f32>>>,
    pub(super) decoded: std::collections::HashSet<PathBuf>,
    pub(super) sharp_zoom: f32,
    /// How much bigger than normal the text is (pictures keep their own size), and the width of
    /// a line of it (at its normal size): diagrams fit in it.
    pub(super) text_scale: f32,
    pub(super) text_w: f32,
    /// Each diagram on show, the step it wants and that step's tiles: checked after drawing,
    /// to know when all of them have loaded.
    pub(super) wanted: Vec<(PathBuf, f32, Vec<PathBuf>)>,
    pub(super) images: Entity<RetainAllImageCache>,
    /// Pictures this page shows now, and the part of the window near the screen.
    pub(super) shown: Vec<PathBuf>,
    pub(super) near: Bounds<Pixels>,
    /// Diagrams that have a picture keep it while they're within this.
    pub(super) keep: Bounds<Pixels>,
    /// Paragraphs drawn so far (for their test names).
    pub(super) paras: usize,
    /// Every diagram is drawn, wherever it is (outside the preview, which tracks where they are).
    pub(super) everywhere: bool,
    /// Goes to a heading or footnote of the page (a `#section` link). None: such links do nothing.
    pub(super) jump: Option<Jump>,
    /// A click on a task's box. None: the boxes are only drawn.
    pub(super) toggle: Option<Toggle>,
    /// Opens a diagram (its Mermaid text) in a tab. None: no button for it.
    pub(super) enlarge: Option<Enlarge>,
    /// Only measured, far from the screen: code isn't colored.
    pub(super) plain: bool,
    /// How many lists the block being drawn is inside (its bullet changes with it).
    pub(super) list_depth: usize,
    /// Code blocks wrap their long lines (the chat) instead of scrolling sideways.
    pub(super) wrap: bool,
    /// How heavy bold text is: a page's big headings are a step heavier.
    pub(super) strong: FontWeight,
    /// The page's selectable text (None: plain text), the lines given out so far, and the
    /// table row and column being drawn (its cells are one line, joined by tabs).
    pub(super) sel: Option<crate::sel::Selection>,
    pub(super) line: u64,
    pub(super) cell: Option<(u64, u32)>,
}

/// Opens a file link: the file and the line it names, if any.
pub type Opener = Rc<dyn Fn(PathBuf, Option<usize>, &mut Window, &mut App)>;

/// Goes to a heading (or footnote) of a page by a link's address: `#part` in this page, or
/// `other.md#part`.
pub(super) type Jump = Rc<dyn Fn(&str, &mut App)>;

/// Ticks or unticks the task on a source line (0-based); whether it was ticked.
pub(super) type Toggle = Rc<dyn Fn(usize, bool, &mut Window, &mut App)>;

/// Opens a diagram in a tab of its own, from its Mermaid text.
pub(super) type Enlarge = Rc<dyn Fn(&str, &mut App)>;

/// A link on the page: `#part` scrolls to that heading (or footnote), `other.md#part` opens that
/// page there, anything else opens.
pub(super) fn follow_link(url: &str, base: &Path, open: &Opener, jump: Option<&Jump>, window: &mut Window, cx: &mut App) {
    // `[[name#heading]]`: the project's page of that name (the nearest), at that heading.
    if let Some(wiki) = url.strip_prefix("wiki:") {
        let (name, heading) = wiki.split_once('#').unwrap_or((wiki, ""));
        let at = if heading.is_empty() { String::new() } else { format!("#{}", slug(heading)) };
        let target = if name.is_empty() { Some(at) } else { crate::md_links::resolve(base, name).map(|p| format!("{}{at}", p.display())) };
        return match target {
            Some(t) if !t.is_empty() => follow_link(&t, base, open, jump, window, cx),
            _ => {}
        };
    }
    match (url.strip_prefix('#'), jump) {
        (Some(_), Some(jump)) => jump(url, cx),
        (Some(_), None) => {}
        (None, Some(jump)) if page_anchor(url).is_some() => jump(url, cx),
        (None, _) => open_link(url, base, open, window, cx),
    }
}

/// `plan.md#section` → the file and the section; not for a line (`a.md#L12`) or a web address.
pub(super) fn page_anchor(url: &str) -> Option<(&str, &str)> {
    let (file, frag) = url.split_once('#')?;
    let page = !url.contains("://") && !url.starts_with("mailto:") && is_markdown(Path::new(file));
    (page && !frag.is_empty() && !(frag.starts_with('L') && frag[1..].starts_with(|c: char| c.is_ascii_digit()))).then_some((file, frag))
}

pub(super) fn open_link(url: &str, base: &Path, open: &Opener, window: &mut Window, cx: &mut App) {
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") {
        return cx.open_url(url);
    }
    let (rel, line) = split_file_ref(url);
    if rel.is_empty() {
        return;
    }
    let path = base.join(rel);
    if path.exists() {
        open(path, line, window, cx);
    }
}

/// `src/a.rs:12:3`, `src/a.rs#L12-20`, `a.md#part` → the path and the line (1-based).
pub(super) fn split_file_ref(url: &str) -> (&str, Option<usize>) {
    let (path, frag) = url.split_once('#').unwrap_or((url, ""));
    let line = frag.strip_prefix('L').and_then(|l| l.split('-').next()?.parse().ok());
    let (p, rest) = crate::system::split_place(path);
    match rest.split(':').next().and_then(|l| l.parse().ok()) {
        Some(l) => (p, Some(l)),
        None => (path, line),
    }
}

/// Inline code naming a file under `base` (`src/a.rs`, `src/a.rs:12`): drawn as a link to it.
pub(super) fn is_file_ref(t: &str, base: &Path) -> bool {
    let t = t.trim();
    let inside = |p: &Path| crate::system::canonical(&p).ok().zip(crate::system::canonical(&base).ok()).is_some_and(|(p, b)| p.starts_with(b));
    !t.is_empty() && t.len() < 300 && !t.contains(char::is_whitespace) && (t.contains('/') || t.contains('.')) && !t.contains("://") && {
        let p = base.join(split_file_ref(t).0);
        p.is_file() && inside(&p)
    }
}

impl Renderer {
    pub(super) fn id(&mut self) -> usize {
        self.n += 1;
        self.n
    }

    pub(super) fn run(&self, len: usize, st: Style, bold: bool) -> TextRun {
        let mut f = font(if st.code { theme::mono_font() } else { PROSE_FONT });
        if st.bold || bold {
            f.weight = self.strong;
        }
        if st.italic {
            f.style = FontStyle::Italic;
        }
        TextRun {
            len,
            font: f,
            color: if st.link { theme::accent_text() } else if st.code { theme::fg_bright() } else { self.color },
            // A soft tint of the text color, so code reads as code on light and dark themes alike.
            // Selectable text draws it rounded (see `chips`).
            background_color: (st.code && self.sel.is_none()).then(|| theme::fg().opacity(0.07)),
            underline: st.link.then(|| UnderlineStyle { thickness: px(1.), color: Some(theme::accent().opacity(0.35)), wavy: false }),
            strikethrough: st.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(theme::fg_dim()) }),
        }
    }

    pub(super) fn inline(&mut self, inl: &Inline, bold: bool) -> AnyElement {
        let runs: Vec<TextRun> = inl.runs.iter().map(|(len, st)| self.run(*len, *st, bold)).collect();
        let styled = StyledText::new(inl.text.clone()).with_runs(runs);
        if let Some(sel) = self.sel.clone() {
            let (order, join) = match self.cell {
                Some((line, c)) => ((line, c), "\t"),
                None => {
                    self.line += 1;
                    ((self.line, 0), "")
                }
            };
            let ranges: Vec<Range<usize>> = inl.links.iter().map(|(r, _)| r.clone()).collect();
            let urls: Vec<String> = inl.links.iter().map(|(_, u)| u.clone()).collect();
            let (base, open, jump) = (self.base.clone(), self.open.clone(), self.jump.clone());
            let on_link: crate::sel::OnLink = Rc::new(move |ix, window, cx| {
                if let Some(url) = urls.get(ix) {
                    follow_link(url, &base, &open, jump.as_ref(), window, cx);
                }
            });
            let mut at = 0;
            let mut chips: Vec<Range<usize>> = Vec::new();
            for (len, st) in &inl.runs {
                if st.code {
                    match chips.last_mut().filter(|c| c.end == at) {
                        Some(c) => c.end += len,
                        None => chips.push(at..at + len),
                    }
                }
                at += len;
            }
            return sel.styled_piece(order, inl.text.clone(), styled).join(join).links(ranges, on_link).chips(chips).into_any_element();
        }
        if inl.links.is_empty() {
            return styled.into_any_element();
        }
        let ranges: Vec<Range<usize>> = inl.links.iter().map(|(r, _)| r.clone()).collect();
        let urls: Vec<String> = inl.links.iter().map(|(_, u)| u.clone()).collect();
        let (base, open, jump) = (self.base.clone(), self.open.clone(), self.jump.clone());
        InteractiveText::new(("md-text", self.id()), styled)
            .on_click(ranges, move |ix, window, cx| {
                if let Some(url) = urls.get(ix) {
                    follow_link(url, &base, &open, jump.as_ref(), window, cx);
                }
            })
            .into_any_element()
    }

    pub(super) fn block(&mut self, b: &Block) -> AnyElement {
        match b {
            Block::Heading(level, inl) => {
                // Beside the interface (`wrap`) they're closer to the text's own size.
                let size = match (level, self.wrap) {
                    // Over the 16 px body.
                    (1, false) => 30.,
                    (2, false) => 24.,
                    (3, false) => 20.,
                    (4, false) => 17.5,
                    (5, false) => 16.,
                    (_, false) => 14.5,
                    (1, true) => 19.,
                    (2, true) => 16.5,
                    (3, true) => 14.5,
                    (_, true) => 13.,
                };
                let color = std::mem::replace(&mut self.color, if *level >= 5 { theme::fg_dim() } else { theme::fg_bright() });
                // A page's parts are ruled off, as on GitHub.
                let ruled = *level <= 2 && !self.wrap;
                let strong = std::mem::replace(&mut self.strong, if ruled { FontWeight::BOLD } else { FontWeight::SEMIBOLD });
                let text = self.inline(inl, true);
                (self.color, self.strong) = (color, strong);
                div()
                    .text_size(px(size))
                    .line_height(relative(1.3))
                    .when(ruled, |d| d.pb(px(8.)).border_b_1().border_color(theme::border()))
                    .child(text)
                    .into_any_element()
            }
            Block::Para(inl) => {
                let n = self.paras;
                self.paras += 1;
                div().debug_selector(move || format!("md-para-{n}")).child(self.inline(inl, false)).into_any_element()
            }
            Block::Code(text, lang) => {
                let id = self.id();
                let spans = lang.as_deref().filter(|_| !self.plain).and_then(|l| code_spans(l, text));
                code_block(id, text, lang.as_deref(), spans.as_deref(), self.wrap, self.sel.clone().map(|s| (s, &mut self.line)))
            }
            Block::Front(rows) => {
                let rows: Vec<AnyElement> = rows
                    .iter()
                    .map(|(k, v)| {
                        self.line += 1;
                        let line = self.line;
                        let mut cell = |c: u32, text: &str, color: Hsla| {
                            let inl = Inline { text: text.to_string(), runs: vec![(text.len(), Style::default())], links: Vec::new() };
                            self.cell = Some((line, c));
                            let old = std::mem::replace(&mut self.color, color);
                            let el = self.inline(&inl, false);
                            (self.color, self.cell) = (old, None);
                            el
                        };
                        let (k, v) = (cell(0, k, theme::fg_muted()), cell(1, v, theme::fg()));
                        div().flex().gap(px(16.)).child(div().flex_none().w(px(120.)).child(k)).child(div().flex_1().min_w_0().child(v)).into_any_element()
                    })
                    .collect();
                div()
                    .debug_selector(|| "md-front".into())
                    .px(px(16.))
                    .py(px(12.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .text_size(px(13.))
                    .line_height(relative(1.5))
                    .children(rows)
                    .into_any_element()
            }
            Block::Quote(Some(kind), blocks) => {
                let (title, icon, tint) = match kind {
                    BlockQuoteKind::Note => ("Note", "dot", theme::accent_text()),
                    BlockQuoteKind::Tip => ("Tip", "sparkle", theme::success()),
                    BlockQuoteKind::Important => ("Important", "error", theme::c(0x9a6ef0)),
                    BlockQuoteKind::Warning => ("Warning", "warning", theme::warning()),
                    BlockQuoteKind::Caution => ("Caution", "error", theme::danger()),
                };
                let children: Vec<AnyElement> = blocks.iter().map(|b| self.block(b)).collect();
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .border_1()
                    .border_color(tint.opacity(0.3))
                    .bg(tint.opacity(0.07))
                    .rounded(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().flex().items_center().gap(px(6.)).font_weight(FontWeight::SEMIBOLD).text_color(tint).child(ui::small_icon(icon, tint)).child(title))
                    .children(children)
                    .into_any_element()
            }
            Block::Footnote(label, blocks) => {
                let color = std::mem::replace(&mut self.color, theme::fg_dim());
                let children: Vec<AnyElement> = blocks.iter().map(|b| self.block(b)).collect();
                self.color = color;
                div()
                    .relative()
                    .flex()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .child(div().flex_none().min_w(px(18.)).text_color(theme::fg_muted()).child(format!("{label}.")))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).children(children))
                    .into_any_element()
            }
            Block::Quote(None, blocks) => {
                let children: Vec<AnyElement> = blocks.iter().map(|b| self.block(b)).collect();
                div()
                    .relative()
                    .pl(px(18.))
                    .child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(theme::fg().opacity(0.2)))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(children)
                    .into_any_element()
            }
            Block::List(start, items) => {
                let mut rows = Vec::new();
                self.list_depth += 1;
                let bullet = ["•", "◦", "▪"][(self.list_depth - 1) % 3];
                for (k, item) in items.iter().enumerate() {
                    let marker: AnyElement = match (item.task, start) {
                        (Some(done), _) => {
                            let tick = div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .mt(px(if self.wrap { 2. } else { 5.5 }))
                                .size(px(15.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(if done { theme::accent() } else { theme::border_input() })
                                .when(done, |d| d.bg(theme::accent()).child(ui::small_icon("check", theme::on(theme::accent())).size(px(11.))));
                            match self.toggle.clone() {
                                Some(toggle) => {
                                    let line = item.line;
                                    tick.id(("md-task", line))
                                        .debug_selector(move || format!("md-task-{line}"))
                                        .cursor_pointer()
                                        .hover(|s| s.border_color(theme::accent()))
                                        .on_click(move |_, window, cx| toggle(line, done, window, cx))
                                        .into_any_element()
                                }
                                None => tick.into_any_element(),
                            }
                        }
                        (None, Some(n)) => div().text_color(theme::fg_dim()).child(format!("{}.", n + k as u64)).into_any_element(),
                        (None, None) => div().text_color(theme::fg_dim()).child(bullet).into_any_element(),
                    };
                    let content: Vec<AnyElement> = item.blocks.iter().map(|b| self.block(b)).collect();
                    rows.push(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_none().min_w(px(20.)).flex().justify_end().pr(px(2.)).child(marker))
                            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(if self.wrap { 4. } else { 6. })).children(content))
                            .into_any_element(),
                    );
                }
                self.list_depth -= 1;
                div().flex().flex_col().gap(px(3.)).children(rows).into_any_element()
            }
            Block::Rule => div().h(px(1.)).bg(theme::border()).into_any_element(),
            Block::Table(align, rows) => {
                // Columns share the width by how much they hold (like a browser's table), every
                // row the same, and text wraps inside its cell. Too many columns to fit: the
                // table keeps a readable width per column and scrolls sideways.
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                // What each column needs: its letters and the cell's padding.
                let weights: Vec<f32> = column_weights(rows, cols).into_iter().map(|w| (w * if self.wrap { 8.2 } else { 10. } + 28.).max(MIN_COL_W)).collect();
                let natural: f32 = weights.iter().sum();
                let table_id = self.id();
                let mut out = Vec::new();
                for (r, row) in rows.iter().enumerate() {
                    let mut cells = Vec::new();
                    // A row copies as one line, its cells joined by tabs.
                    self.line += 1;
                    let row_line = self.line;
                    for (c, weight) in weights.iter().enumerate() {
                        let a = align.get(c).copied().unwrap_or(Alignment::None);
                        self.cell = Some((row_line, c as u32));
                        let text = row.get(c).map(|cell| self.inline(cell, r == 0));
                        self.cell = None;
                        let selector = format!("md-cell-{table_id}-{r}-{c}");
                        let text_sel = format!("md-cell-text-{table_id}-{r}-{c}");
                        cells.push(
                            div()
                                .debug_selector(move || selector)
                                .flex_basis(px(0.))
                                .min_w(px(MIN_COL_W))
                                .px(px(12.))
                                .when(c > 0, |d| d.border_l_1().border_color(theme::border()))
                                .py(px(if self.wrap { 5. } else { 8. }))
                                .overflow_hidden()
                                .map(|mut d| {
                                    d.style().flex_grow = Some(*weight);
                                    d.style().flex_shrink = Some(*weight);
                                    d
                                })
                                .child(
                                    div()
                                        .debug_selector(move || text_sel)
                                        .w_full()
                                        .min_w_0()
                                        .line_height(relative(1.45))
                                        .when(a == Alignment::Center, |d| d.text_center())
                                        .when(a == Alignment::Right, |d| d.text_right())
                                        .children(text),
                                )
                                .into_any_element(),
                        );
                    }
                    out.push(
                        div()
                            .flex()
                            .w_full()
                            .when(r > 0, |d| d.border_t_1().border_color(theme::border()))
                            .when(r == 0, |d| d.bg(theme::fg().opacity(0.07)))
                            .when(r > 0 && r % 2 == 0, |d| d.bg(theme::fg().opacity(0.025)))
                            .children(cells)
                            .into_any_element(),
                    );
                }
                div()
                    .id(("md-table", table_id))
                    .w_full()
                    .max_w(px(natural))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme::border())
                    .overflow_x_scrollbar()
                    .id(("md-table-scroll", table_id))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(cols as f32 * MIN_COL_W))
                            .children(out),
                    )
                    .into_any_element()
            }
            Block::Img { url, alt, w, h, link } => self.image(url, alt, *w, *h, link.as_deref()),
            Block::Row(items) => {
                let children: Vec<AnyElement> = items.iter().map(|b| self.block(b)).collect();
                div().flex().flex_wrap().items_center().gap(px(6.)).children(children).into_any_element()
            }
            Block::Align(a, blocks) => {
                let children: Vec<AnyElement> = blocks.iter().map(|b| self.block(b)).collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .when(matches!(a, Alignment::Center), |d| d.items_center().text_center())
                    .when(matches!(a, Alignment::Right), |d| d.items_end().text_right())
                    .children(children)
                    .into_any_element()
            }
            Block::Mermaid(Ok(d), src) => {
                // Fitted to the page and zoomed with it. Only diagrams on or near the screen get
                // a picture (drawn for that size, in steps); the rest are boxes of the same size,
                // and their pictures are freed. Until a sharper picture is ready, the last one
                // shows, stretched to fit.
                let fit = (self.text_w / d.w).min(1.);
                let (w, h) = (px(d.w * fit), px(d.h * fit));
                let drawn = self.ready.borrow().contains_key(&d.path);
                // Drawn elsewhere than the preview (a pull request, a chat), nothing tracks where
                // it is: it always counts as on screen.
                let near = self.everywhere || self.boxes.borrow().get(&d.path).is_some_and(|b| b.intersects(&self.near) || (drawn && b.intersects(&self.keep)));
                let id = self.id();
                let boxes = self.boxes.clone();
                let key = d.path.clone();
                let measure = canvas(
                    move |b, window, _| {
                        let before = boxes.borrow_mut().insert(key, b);
                        if before != Some(b) {
                            // Now its place is known: draw again to decide whether it's near.
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full();
                let body: AnyElement = if near {
                    // Drawn in tiles of at most TILE pixels: GPUI keeps pictures in 1024-pixel
                    // textures, and bigger ones (long diagrams, zoomed in) went missing on screen.
                    let step = sharp_step(d, fit * self.text_scale * self.sharp_zoom, self.sharp_zoom > 1.01);
                    let want = tiles(d, step);
                    self.wanted.push((d.path.clone(), step, want.iter().map(|t| t.path.clone()).collect()));
                    // On screen only tiles that have loaded: the last full set, stretched, while
                    // the next one loads out of sight (GPUI draws nothing while an image loads).
                    let ready_of = |x: &Diagram| self.ready.borrow().get(&x.path).copied().map(|s| (s, tiles(x, s))).filter(|(_, t)| t.iter().all(|t| self.decoded.contains(&t.path)));
                    // Its own loaded picture, else the one it replaces (stretched to its size).
                    let shown_by = ready_of(d).map(|r| (d, r)).or_else(|| d.stand_in.as_deref().and_then(|o| ready_of(o).map(|r| (o, r))));
                    let first_load = shown_by.is_none();
                    let (by, (show_step, show)) = shown_by.unwrap_or((d, (step, want.clone())));
                    self.shown.extend(show.iter().map(|t| t.path.clone()));
                    if show_step != step || by.path != d.path {
                        self.shown.extend(want.iter().map(|t| t.path.clone()));
                    }
                    let (rw, rh) = (by.w * show_step, by.h * show_step);
                    let mut layer = div().debug_selector(move || format!("md-mermaid-tiles-{id}")).relative().w(w).h(h);
                    for (k, t) in show.into_iter().enumerate() {
                        // A hair of overlap so no seam shows between tiles.
                        let pic = img(t.path)
                            .image_cache(&self.images)
                            .object_fit(ObjectFit::Fill)
                            .absolute()
                            .left(w * (t.x / rw))
                            .top(h * (t.y / rh))
                            .w(w * (t.w / rw) + gpui::px(0.5))
                            .h(h * (t.h / rh) + gpui::px(0.5))
                            .with_fallback(move || div().debug_selector(move || format!("md-mermaid-failed-{id}")).into_any_element());
                        let pic = if first_load && k == 0 { pic.with_loading(move || div().debug_selector(move || format!("md-mermaid-blank-{id}")).into_any_element()) } else { pic };
                        layer = layer.child(pic);
                    }
                    layer.into_any_element()
                } else {
                    div().w(w).h(h).flex_none().into_any_element()
                };
                let enlarge = self.enlarge.clone().map(|open| {
                    let src = src.clone();
                    div().absolute().top_0().right_0().child(
                        ui::icon_button(("md-mermaid-open", id), "maximize")
                            .debug_selector(move || format!("md-mermaid-open-{id}"))
                            .tooltip(ui::tooltip("Open in a tab, to zoom and move around"))
                            .on_click(move |_, _, cx| open(&src, cx)),
                    )
                });
                div()
                    .debug_selector(move || format!("md-mermaid-{id}"))
                    .relative()
                    .flex()
                    .justify_center()
                    // The button's own strip: it never covers the drawing.
                    .pt(if enlarge.is_some() { theme::row_h() } else { px(4.) })
                    .pb(px(4.))
                    // (Nothing keeps where it is, where it counts as on screen: asked, it would be drawn again without end.)
                    .child(div().relative().flex_none().w(w).h(h).child(body).when(!self.everywhere, |d| d.child(measure)))
                    .children(enlarge)
                    .into_any_element()
            }
            Block::MermaidPending => {
                let id = self.id();
                div()
                    .debug_selector(move || format!("md-mermaid-pending-{id}"))
                    .flex()
                    .justify_center()
                    .items_center()
                    .h(px(120.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme::border())
                    .text_size(px(12.))
                    .text_color(theme::fg_muted())
                    .child("Drawing diagram…")
                    .into_any_element()
            }
            Block::Mermaid(Err(e), src) => {
                let id = self.id();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().debug_selector(move || format!("md-mermaid-error-{id}")).text_size(px(12.)).text_color(theme::git_deleted()).child(format!("Mermaid diagram not drawn: {e}")))
                    .child({
                        let id = self.id();
                        code_block(id, src, None, None, self.wrap, self.sel.clone().map(|s| (s, &mut self.line)))
                    })
                    .into_any_element()
            }
        }
    }

    /// A picture: its own size (or the `width`/`height` HTML asked for), no wider than the page.
    pub(super) fn image(&mut self, url: &str, alt: &str, want_w: Option<f32>, want_h: Option<f32>, link: Option<&str>) -> AnyElement {
        // Its number and line, whether it's here or not (see `Index`).
        let id = link.map(|_| self.id()).unwrap_or(0);
        let web = url.starts_with("https://") || url.starts_with("http://");
        let local = !url.contains("://") && !url.starts_with("data:");
        // A picture on the web: shown once downloaded (asked for now, drawn again when it's here).
        let cached = web.then(|| remote_image_file(url)).filter(|f| f.is_file());
        if web && cached.is_none() && !REMOTE_FAILED.lock().unwrap().contains(url) {
            REMOTE_WANTED.with(|w| w.borrow_mut().push(url.to_string()));
        }
        let path = cached.clone().unwrap_or_else(|| self.base.join(url.split(['?', '#']).next().unwrap_or(url)));
        if (local || cached.is_some()) && path.is_file() {
            self.line += 1;
            let alt = alt.to_string();
            let el = img(path.clone()).image_cache(&self.images).object_fit(ObjectFit::Contain).with_fallback(move || div().text_color(theme::fg_dim()).child(format!("[{alt}]")).into_any_element());
            let natural = image_size(&path)
                .map(|(w, h)| (w as f32, h as f32))
                .or_else(|| std::fs::read_to_string(&path).ok().and_then(|t| svg_size(&t)))
                .filter(|(w, h)| *w > 0. && *h > 0.);
            let size = match (natural, want_w, want_h) {
                (Some((w, h)), Some(ww), None) => Some((ww, ww * h / w)),
                (Some((w, h)), None, Some(hh)) => Some((hh * w / h, hh)),
                (_, Some(ww), Some(hh)) => Some((ww, hh)),
                (Some(n), None, None) => Some(n),
                (None, _, _) => None,
            };
            // Its own size, narrower with the page (keeping its shape).
            let el = match size {
                Some((w, h)) => el.w(px(w / self.text_scale)).max_w(relative(1.)).aspect_ratio(w / h),
                None => el.max_w(relative(1.)),
            };
            let pic = div().max_w_full().flex_none().child(el);
            return match link {
                Some(target) => {
                    let (target, base, open, jump) = (target.to_string(), self.base.clone(), self.open.clone(), self.jump.clone());
                    pic.id(("md-img-link", id)).cursor_pointer().on_click(move |_, window, cx| follow_link(&target, &base, &open, jump.as_ref(), window, cx)).into_any_element()
                }
                None => pic.into_any_element(),
            };
        }
        // Not here (yet): a quiet box saying so, its text a link to the picture.
        let waiting = web && !REMOTE_FAILED.lock().unwrap().contains(url);
        let what = if alt.is_empty() { ui::file_name(url.split(['?', '#']).next().unwrap_or(url)).to_string() } else { alt.to_string() };
        let label = if waiting { format!("Loading picture: {what}") } else if web { format!("Picture not available: {what}") } else { format!("Picture not found: {what}") };
        let inl = Inline { runs: vec![(label.len(), Style { link: !waiting, ..Default::default() })], links: if waiting { Vec::new() } else { vec![(0..label.len(), url.to_string())] }, text: label };
        let color = std::mem::replace(&mut self.color, theme::fg_muted());
        let text = self.inline(&inl, false);
        self.color = color;
        div()
            .debug_selector(move || if waiting { "md-img-loading".to_string() } else { "md-img-missing".to_string() })
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::fg().opacity(0.03))
            .text_size(px(12.5))
            .child(ui::small_icon(if waiting { "refresh" } else { "warning" }, theme::fg_muted()))
            .child(text)
            .into_any_element()
    }
}

/// The narrowest a table column gets before the table scrolls sideways instead.
pub(super) const MIN_COL_W: f32 = 90.;

/// How much of a table's width each column gets: its longest cell, within limits, so a column
/// of short dates doesn't take as much as one of sentences (and long ones wrap).
pub(super) fn column_weights(rows: &[Vec<Inline>], cols: usize) -> Vec<f32> {
    (0..cols)
        .map(|c| {
            let longest = rows.iter().filter_map(|r| r.get(c)).map(|cell| cell.text.chars().count()).max().unwrap_or(0);
            (longest as f32).clamp(6., 60.)
        })
        .collect()
}

pub(super) fn code_block(id: usize, text: &str, lang: Option<&str>, spans: Option<&LineSpans>, wrap: bool, mut sel: Option<(crate::sel::Selection, &mut u64)>) -> AnyElement {
    let lines: Vec<AnyElement> = text
        .split('\n')
        .enumerate()
        .map(|(i, line)| {
            let shown = if line.is_empty() { " " } else { line };
            let runs = code_runs(shown, spans.and_then(|s| s.get(i)));
            let styled = StyledText::new(shown.to_string()).with_runs(runs);
            let el = match &mut sel {
                // Each line of code its own line (an empty one copies as empty).
                Some((s, n)) => {
                    **n += 1;
                    let piece = if line.is_empty() { s.styled_piece((**n, 0), "", StyledText::new(" ")) } else { s.styled_piece((**n, 0), shown.to_string(), styled) };
                    piece.into_any_element()
                }
                None => styled.into_any_element(),
            };
            div().when(!wrap, |d| d.whitespace_nowrap()).child(el).into_any_element()
        })
        .collect();
    let copy = text.to_string();
    let copy = ui::icon_button(("md-copy", id), "copy").debug_selector(move || format!("md-copy-{id}")).tooltip(ui::tooltip("Copy")).on_click(move |_, _, cx| {
        cx.stop_propagation();
        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
    });
    // `js {1,3}`, `rust,ignore`: the language is the first word.
    let lang = lang.and_then(|l| l.split([' ', ',', '{']).next()).filter(|l| !l.is_empty()).map(str::to_lowercase);
    // Opaque, so the corner's label covers a long line that runs under it.
    let bg = theme::bg_editor().blend(theme::fg().opacity(0.06));
    // The language in the corner, and Copy beside it while the pointer is on the block.
    let corner = div()
        .absolute()
        .top(px(6.))
        .right(px(8.))
        .pl(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .bg(bg)
        .text_size(px(11.))
        .line_height(relative(1.3))
        .text_color(theme::fg_muted())
        .child(div().invisible().group_hover("md-code", |s| s.visible()).child(copy))
        .children(lang);
    let block = div()
        .relative()
        .debug_selector(move || format!("md-code-{id}"))
        .group("md-code")
        .flex()
        .flex_col()
        .rounded(px(8.))
        .bg(bg);
    let body = div()
        .id(("md-code", id))
        .px(px(16.))
        .py(px(14.))
        .font_family(theme::mono_font())
        .text_size(px(if wrap { 12. } else { 13.5 }))
        .line_height(relative(1.55))
        .child(div().flex().flex_col().children(lines));
    // Unwrapped: a long line scrolls sideways (the kit's scroll area keeps a swipe to one axis, so
    // the page doesn't move with it).
    let body = if wrap { body.into_any_element() } else { body.overflow_x_scrollbar().id(("md-code-scroll", id)).into_any_element() };
    block.child(body).child(corner).into_any_element()
}

/// Coloured runs for a code line from its highlight spans (char columns).
pub(super) fn code_runs(line: &str, spans: Option<&Vec<(Range<usize>, u8)>>) -> Vec<TextRun> {
    let mono = theme::mono();
    let run = |len: usize, color: Hsla| TextRun { len, font: mono.clone(), color, background_color: None, underline: None, strikethrough: None };
    let offsets: Vec<usize> = line.char_indices().map(|(b, _)| b).chain(std::iter::once(line.len())).collect();
    let byte = |col: usize| offsets[col.min(offsets.len() - 1)];
    let mut runs = Vec::new();
    let mut pos = 0;
    for (cols, h) in spans.into_iter().flatten() {
        let (b0, b1) = (byte(cols.start), byte(cols.end));
        if b0 < pos || b1 <= b0 {
            continue;
        }
        if b0 > pos {
            runs.push(run(b0 - pos, theme::fg()));
        }
        runs.push(run(b1 - b0, highlight::color(*h)));
        pos = b1;
    }
    if pos < line.len() {
        runs.push(run(line.len() - pos, theme::fg()));
    }
    runs
}
