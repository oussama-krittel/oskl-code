use super::*;

impl Editor {
    // ------------------------------------------------------------ problems card

    /// ⌘K ⌘I: the card for what's at the cursor: the name's declaration and docs, and the
    /// problems on the line.
    pub(super) fn show_hover(&mut self, _: &ShowHover, _: &mut Window, cx: &mut Context<Self>) {
        let pos = self.buf.sel.head;
        let (row, _) = self.cursor_rc();
        if self.diagnostics.iter().any(|d| d.row == row)
            && let Some(at) = self.anchor_below(pos)
        {
            self.hover_diag = Some((row, at, true));
            cx.notify();
        }
        if let Some(range) = self.name_at(pos) {
            self.find_hover(range, true, cx);
        }
    }

    /// The name at `pos` worth a card (not a keyword, string, comment…).
    pub(super) fn name_at(&self, pos: usize) -> Option<Range<usize>> {
        if self.mode != EditorMode::Full {
            return None;
        }
        match crate::definition::hit_at(&self.buf, pos)? {
            crate::definition::Hit::Name(_, r) if !self.inert(&r) => Some(r),
            _ => None,
        }
    }

    /// Where a card for the text at `pos` hangs: right under it.
    pub(super) fn anchor_below(&self, pos: usize) -> Option<Point<Pixels>> {
        let l = self.layout.as_ref()?;
        let (row, col) = self.buf.pos_to_rc(pos);
        let st = self.seg_starts(row);
        let k = seg_index(st, col);
        let x = l.text_left - self.scroll_x + (self.buf.display_col(row, col) - self.buf.display_col(row, st[k])) as f32 * l.char_w;
        let y = l.bounds.top() / px(1.) + l.pad_top + (self.disp_of(row) + k + 1) as f32 * l.line_h - self.scroll_y;
        Some(point(px(x), px(y)))
    }

    /// The name right under the mouse, if any.
    pub(super) fn word_at_point(&self, p: Point<Pixels>) -> Option<Range<usize>> {
        let l = self.layout.as_ref()?;
        if !l.bounds.contains(&p) || p.x / px(1.) < l.text_left {
            return None;
        }
        let range = self.name_at(self.pos_for_point(p))?;
        let (a, b) = (self.anchor_below(range.start)?, self.anchor_below(range.end)?);
        let (x, y) = (p.x / px(1.), p.y / px(1.));
        let bottom = a.y / px(1.);
        (x >= a.x / px(1.) - 1. && x <= b.x / px(1.) + 1. && y <= bottom && y >= bottom - l.line_h).then_some(range)
    }

    /// The mouse over a name: its card opens once it rests there a moment.
    pub(super) fn hover_word(&mut self, p: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        const DELAY: Duration = Duration::from_millis(350);
        let range = self.word_at_point(p);
        if self.hover_info.as_ref().is_some_and(|h| Some(&h.range) == range.as_ref()) {
            return;
        }
        if self.hover_info.as_ref().is_some_and(|h| !h.keyboard) {
            self.hover_info = None;
            cx.notify();
        }
        if self.hover_wait == range {
            return;
        }
        self.hover_wait = range.clone();
        let Some(range) = range else { return };
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(DELAY).await;
            this.update_in(cx, |ed, window, cx| {
                if ed.hover_wait.as_ref() == Some(&range) && ed.word_at_point(window.mouse_position()).as_ref() == Some(&range) {
                    ed.find_hover(range, false, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Finds where the name at `range` is declared (maybe across the project, in the background)
    /// and opens its card.
    pub(super) fn find_hover(&mut self, range: Range<usize>, keyboard: bool, cx: &mut Context<Self>) {
        if let Some(task) = crate::lsp::hover(self, range.start, cx) {
            cx.spawn(async move |this, cx| {
                let info = task.await;
                this.update(cx, |ed, cx| {
                    // Only if that name is still what the card is wanted for.
                    let wanted = if keyboard { range.contains(&ed.buf.sel.head) || range.end == ed.buf.sel.head } else { ed.hover_wait.as_ref() == Some(&range) };
                    match info {
                        Some(info) if wanted => {
                            if let Some(at) = ed.anchor_below(range.start) {
                                ed.hover_info = Some(HoverCard { range, at, keyboard, info });
                                cx.notify();
                            }
                        }
                        None if wanted => ed.own_hover(range, keyboard, cx),
                        _ => {}
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        self.own_hover(range, keyboard, cx);
    }

    pub(super) fn own_hover(&mut self, range: Range<usize>, keyboard: bool, cx: &mut Context<Self>) {
        use crate::definition::Found;
        match crate::definition::find(&self.buf, range.start, self.path.as_deref(), self.root.as_deref()) {
            Found::At(t) => self.open_hover(range, t, keyboard, cx),
            Found::Nothing => {}
            Found::Search(name) => match self.cached_definition(&name) {
                Some(Some(t)) => self.open_hover(range, t, keyboard, cx),
                Some(None) => {}
                None => self.search_definition(name, Then::Hover(range, keyboard), cx),
            },
        }
    }

    pub(super) fn open_hover(&mut self, range: Range<usize>, t: crate::definition::Target, keyboard: bool, cx: &mut Context<Self>) {
        let here = t.path.as_os_str().is_empty() || self.path.as_ref() == Some(&t.path);
        // A whole module (`import * as x`, or an export we couldn't place) has no declaration to show.
        if !here && (t.row, t.col) == (0, 0) {
            return;
        }
        let text = if here {
            self.buf.text()
        } else {
            match std::fs::read_to_string(&t.path) {
                Ok(s) => s,
                Err(_) => return,
            }
        };
        let path = if here { self.path.clone().unwrap_or_default() } else { t.path };
        let Some(info) = crate::signature::info(&text, &path, t.row, t.col) else { return };
        let Some(at) = self.anchor_below(range.start) else { return };
        self.hover_info = Some(HoverCard { range, at, keyboard, info });
        cx.notify();
    }

    /// The mouse on a problem's underline or label opens its card; moving off it closes it.
    pub(super) fn hover_problems(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let hit = self.diag_hits.iter().find(|(b, _)| b.contains(&p)).map(|(b, row)| (*row, point(b.left(), b.bottom())));
        match (hit, self.hover_diag) {
            (Some((row, _)), Some((r, _, _))) if r == row => {}
            (Some((row, at)), _) => {
                self.hover_diag = Some((row, at, false));
                cx.notify();
            }
            (None, Some((_, _, false))) => {
                self.hover_diag = None;
                cx.notify();
            }
            _ => {}
        }
    }

    /// One card for both: the name's declaration and docs, then the line's problems.
    pub(super) fn hover_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let info = self.hover_info.as_ref();
        let info_row = info.map(|h| self.buf.pos_to_rc(h.range.start).0);
        let diag = self.hover_diag.filter(|(row, _, _)| info_row.is_none_or(|r| r == *row));
        let mut diags: Vec<&Diag> = diag.map(|(row, _, _)| self.diagnostics.iter().filter(|d| d.row == row).collect()).unwrap_or_default();
        if info.is_none() && diags.is_empty() {
            return None;
        }
        diags.sort_by_key(|d| d.severity);
        let at = info.map(|h| h.at).or(diag.map(|d| d.1))?;
        let problems = !diags.is_empty();
        Some(
            deferred(
                anchored().position(at).snap_to_window().child(
                    div()
                        .id("problem-card")
                        .debug_selector(move || if problems { "problem-card" } else { "hover-card" }.into())
                        .occlude()
                        .max_w(px(580.))
                        .max_h(px(400.))
                        .overflow_y_scroll()
                        .p(ui::px(12.))
                        .flex()
                        .flex_col()
                        .gap(ui::px(12.))
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(theme::border())
                        .rounded(theme::r_lg())
                        .shadow_lg()
                        .font_family(theme::ui_font())
                        .text_size(theme::text_md())
                        .text_color(theme::fg())
                        .on_hover(cx.listener(|ed, hovered: &bool, _, cx| {
                            if *hovered {
                                return;
                            }
                            let mouse_diag = ed.hover_diag.is_some_and(|(_, _, keyboard)| !keyboard);
                            let mouse_info = ed.hover_info.as_ref().is_some_and(|h| !h.keyboard);
                            if mouse_diag {
                                ed.hover_diag = None;
                            }
                            if mouse_info {
                                ed.hover_info = None;
                                ed.hover_wait = None;
                            }
                            if mouse_diag || mouse_info {
                                cx.notify();
                            }
                        }))
                        .children(info.map(|h| self.info_card(h, cx)))
                        .when(info.is_some() && problems, |d| d.child(div().h(px(1.)).flex_none().bg(theme::border())))
                        .children(diags.into_iter().map(problem_card)),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The declaration in colour, its docs, and where it is (click to go there).
    pub(super) fn info_card(&self, h: &HoverCard, cx: &mut Context<Self>) -> AnyElement {
        let i = &h.info;
        let code_color = highlight::color(highlight_index("type"));
        let rich = move |s: &str| {
            let (text, code) = crate::signature::inline_code(s);
            let style = HighlightStyle { color: Some(code_color), ..Default::default() };
            StyledText::new(text).with_highlights(code.into_iter().map(|r| (r, style)))
        };
        let sig = div().font_family(theme::mono_font()).flex().flex_col().children(i.sig.lines().enumerate().map(|(n, line)| {
            let spans = i.syntax.as_ref().and_then(|s| s.get(n)).map(|v| v.as_slice()).unwrap_or(&[]);
            div().min_h(px(16.)).child(crate::diff_view::styled_line(line, spans, &[]))
        }));
        let d = &i.doc;
        let label = |s: &str| div().flex_none().text_color(theme::fg_dim()).child(s.to_string());
        let docs = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(d.text.lines().map(|p| div().child(rich(p))))
            .children(d.params.iter().map(|(name, desc)| {
                div()
                    .flex()
                    .gap(px(6.))
                    .child(label("@param"))
                    .child(div().flex_none().font_family(theme::mono_font()).text_color(code_color).child(name.clone()))
                    .when(!desc.is_empty(), |r| r.child(div().flex_1().min_w_0().child(rich(desc))))
            }))
            .children(d.returns.iter().map(|r| div().flex().gap(px(6.)).child(label("@returns")).child(div().flex_1().min_w_0().child(rich(r)))))
            .children(d.tags.iter().map(|(tag, text)| {
                div()
                    .flex()
                    .gap(px(6.))
                    .child(label(&format!("@{tag}")).when(tag == "deprecated", |l| l.text_color(theme::warning())))
                    .child(div().flex_1().min_w_0().flex().flex_col().children(text.lines().map(|l| div().child(rich(l)))))
            }));
        let target = crate::definition::Target { path: i.path.clone(), row: i.row, col: i.col };
        let shown = self.root.as_deref().and_then(|r| i.path.strip_prefix(r).ok()).unwrap_or(&i.path).to_string_lossy().to_string();
        let place = (!shown.is_empty()).then(|| {
            div()
                .id("hover-card-place")
                .debug_selector(|| "hover-card-place".into())
                .text_size(theme::text_sm())
                .text_color(theme::fg_muted())
                .cursor_pointer()
                .hover(|s| s.text_color(theme::accent_text()))
                .child(format!("{shown}:{}", i.row + 1))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ed, _, _, cx| {
                        cx.stop_propagation();
                        ed.hover_info = None;
                        ed.hover_wait = None;
                        ed.land(target.clone(), cx);
                    }),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(sig)
            .when(!d.is_empty(), |c| c.child(div().h(px(1.)).flex_none().bg(theme::border())).child(docs))
            .children(place)
            .into_any_element()
    }
}

/// One problem in the hover card: severity, code or rule, and the message laid out (TypeScript
/// chains as indented steps, long types formatted).
pub(super) fn problem_card(d: &Diag) -> AnyElement {
    let ts = d.source == "ts";
    let code = tserror::code(&d.message);
    let tag = match (&code, ts) {
        (Some(c), true) => c.clone(),
        (Some(c), false) => format!("{} · {c}", d.source),
        (None, _) => d.source.clone(),
    };
    let head = ui::hint(tag);
    let body: Vec<AnyElement> = if ts {
        tserror::steps(&d.message).iter().flat_map(step_elements).collect()
    } else {
        vec![div().child(tserror::body(&d.message)).into_any_element()]
    };
    div().flex().flex_col().gap(ui::px(4.)).pl(ui::px(8.)).border_l_2().border_color(d.severity.color()).text_color(theme::fg()).child(head).children(body).into_any_element()
}

/// A step of a TypeScript explanation: prose with the short types coloured inline, and long
/// types as their own formatted block.
pub(super) fn step_elements(st: &tserror::Step) -> Vec<AnyElement> {
    let type_color = highlight::color(highlight_index("type"));
    let pad = ui::px(st.depth as f32 * 12.);
    let mut out = Vec::new();
    let mut text = String::new();
    let mut hl: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    fn flush(text: &mut String, hl: &mut Vec<(Range<usize>, HighlightStyle)>, pad: Pixels, out: &mut Vec<AnyElement>) {
        if !text.trim().is_empty() {
            let styled = StyledText::new(std::mem::take(text)).with_highlights(std::mem::take(hl));
            out.push(div().pl(pad).child(styled).into_any_element());
        }
        text.clear();
        hl.clear();
    }
    if st.depth > 0 {
        text.push_str("↳ ");
    }
    for part in &st.parts {
        match part {
            tserror::Part::Text(t) => text.push_str(t),
            tserror::Part::Code(c) if c.chars().count() > 60 => {
                flush(&mut text, &mut hl, pad, &mut out);
                out.push(
                    div()
                        .ml(pad + ui::px(12.))
                        .px(ui::px(8.))
                        .py(ui::px(6.))
                        .rounded(theme::r_sm())
                        .bg(theme::ghost_fill())
                        .font_family(theme::mono_font())
                        .text_color(type_color)
                        .child(tserror::format_type(c))
                        .into_any_element(),
                );
            }
            tserror::Part::Code(c) => {
                let start = text.len();
                text.push_str(c);
                hl.push((start..text.len(), HighlightStyle { color: Some(type_color), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }));
            }
        }
    }
    flush(&mut text, &mut hl, pad, &mut out);
    out
}
