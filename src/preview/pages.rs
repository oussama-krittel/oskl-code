use super::*;

impl PreviewView {
    /// Frees the diagram pictures the page stopped showing (scrolled far away, zoomed past,
    /// edited), then gives the memory back to macOS once decoding has settled.
    /// Remembers the pictures that have finished loading: each covers for its diagram until
    /// the next one has, so a diagram is never blank while a sharper picture loads.
    pub(super) fn note_loaded(&mut self, wanted: Vec<(PathBuf, f32, Vec<PathBuf>)>, window: &mut Window, cx: &mut Context<Self>) {
        for (diagram, step, tiles) in wanted {
            if self.ready.borrow().get(&diagram) == Some(&step) {
                continue;
            }
            let mut all = true;
            for t in &tiles {
                let res = Resource::Path(Arc::from(t.as_path()));
                let state = self.images.update(cx, |c, cx| c.load(&res, window, cx));
                all &= state.is_some_and(|r| r.is_ok());
            }
            if all {
                self.ready.borrow_mut().insert(diagram, step);
                cx.notify();
            }
        }
    }

    pub(super) fn keep_pictures(&mut self, shown: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let shown: std::collections::HashSet<PathBuf> = shown.into_iter().collect();
        if shown == self.decoded {
            return;
        }
        let gone: Vec<PathBuf> = self.decoded.difference(&shown).cloned().collect();
        let blocks = self.blocks.clone();
        self.ready.borrow_mut().retain(|d, step| find_diagram(&blocks, d).is_some_and(|dd| tiles(&dd, *step).iter().all(|t| !gone.contains(&t.path))));
        self.images.update(cx, |c, cx| {
            for p in gone {
                c.remove(&Resource::Path(Arc::from(p.as_path())), window, cx);
            }
        });
        self.decoded = shown;
        self.relief = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            give_memory_back();
        }));
    }

    /// The page's headings beside it (when there are a few and there's room), the one being read
    /// marked; a click goes there.
    pub(super) fn outline(&self, tops: &[f32], cx: &mut Context<Self>) -> Option<AnyElement> {
        let heads: Vec<(u8, usize, SharedString)> = self.index.heads.iter().filter(|h| h.level <= 3).map(|h| (h.level, h.block, h.text.clone().into())).collect();
        // Room beside a page that stays comfortable to read.
        let least = OUTLINE_PAGE_W * self.text_scale() + 2. * PAGE_PAD_X + ui::px(OUTLINE_W) / gpui::px(1.);
        if heads.len() < 3 || self.view_w.get() < least {
            return None;
        }
        if ui::is_folded(OUTLINE_KEY) {
            return Some(
                div()
                    .flex_none()
                    .p(ui::px(8.))
                    .child(ui::icon_button("md-outline-show", "outline").debug_selector(|| "md-outline-show".into()).tooltip(ui::tooltip("Show the outline")).on_click(cx.listener(|_, _, _, cx| {
                        ui::toggle_fold(OUTLINE_KEY);
                        cx.notify();
                    })))
                    .into_any_element(),
            );
        }
        let count = heads.len();
        let least = heads.iter().map(|h| h.0).min().unwrap_or(1);
        let read = -f32::from(self.scroll.offset().y) + 40.;
        let end = f32::from(self.scroll.max_offset().y);
        // At the end of the page: its last heading, even when it can't reach the top.
        let here = if end > 0. && read - 40. >= end - 1. { heads.len() - 1 } else { heads.iter().rposition(|h| tops[h.1] <= read).unwrap_or(0) };
        if self.outline_at.replace(here) != here {
            self.outline_scroll.scroll_to_item(here, ScrollStrategy::Center);
        }
        let view = cx.entity().downgrade();
        let row = move |i: usize| {
            let (level, block, text) = heads[i].clone();
            let (on, view) = (i == here, view.clone());
            div()
                .w_full()
                .id(("md-outline", i))
                .debug_selector(move || format!("md-outline-{i}"))
                .pl(ui::px(12. + 12. * (level - least) as f32))
                .pr(ui::px(8.))
                .py(ui::px(4.))
                .border_l(gpui::px(2.))
                .border_color(if on { theme::accent() } else { theme::border().opacity(0.6) })
                .text_color(if on { theme::fg_bright() } else { theme::fg_muted() })
                .hover(|s| s.text_color(theme::fg_bright()))
                .cursor_pointer()
                .truncate()
                .child(text)
                .on_click(move |_, _, cx| {
                    view.update(cx, |v, cx| v.jump_to_block(block, cx)).ok();
                })
        };
        Some(
            div()
                .flex_none()
                .w(ui::px(OUTLINE_W))
                .h_full()
                .pt(ui::px(28.))
                .pr(ui::px(16.))
                .flex()
                .flex_col()
                .gap(ui::px(8.))
                .font_family(PROSE_FONT)
                .text_size(theme::text_sm())
                .line_height(relative(1.4))
                .debug_selector(|| "md-outline".into())
                .child(
                    div().flex().items_center().justify_between().text_color(theme::fg_dim()).child("On this page").child(
                        ui::icon_button("md-outline-hide", "close").debug_selector(|| "md-outline-hide".into()).tooltip(ui::tooltip("Hide the outline")).on_click(cx.listener(|_, _, _, cx| {
                            ui::toggle_fold(OUTLINE_KEY);
                            cx.notify();
                        })),
                    ),
                )
                .child(uniform_list("md-outline-list", count, move |range, _, _| range.map(&row).collect::<Vec<_>>()).track_scroll(&self.outline_scroll).flex_1().min_h_0().mb(ui::px(16.))).child(ui::scrollbar(&self.outline_scroll))
                .into_any_element(),
        )
    }

    pub(super) fn render_markdown(&self, cx: &mut Context<Self>) -> (AnyElement, Vec<PathBuf>, Vec<(PathBuf, f32, Vec<PathBuf>)>) {
        let blocks = self.blocks.clone();
        // Every size on the page follows the zoom while it's built (see `px`).
        let text_scale = self.text_scale();
        PAGE_SCALE.with(|s| s.set(self.zoom * text_scale));
        // The text's width on the page now (not known before it's first drawn).
        let text_w = Some(self.page_w.get() / self.zoom - 2. * PAGE_PAD_X).filter(|w| *w > 0.).unwrap_or(PAGE_W * text_scale);
        self.sel.begin_frame();
        let mut r = Renderer {
            sel: Some(self.sel.clone()),
            line: 0,
            cell: None,
            base: self.path.parent().map(Path::to_path_buf).unwrap_or_default(),
            open: {
                let weak = cx.entity().downgrade();
                Rc::new(move |path, line, _, cx| {
                    // Another page of the docs reads rendered too; anything else opens as text.
                    let req = if line.is_none() && has_preview(&path) { Request::ShowRendered(path, None) } else { Request::OpenFile { path, line, preview: false } };
                    weak.update(cx, |_, cx| cx.emit(req)).ok();
                })
            },
            n: 0,
            color: theme::fg(),
            boxes: self.boxes.clone(),
            ready: self.ready.clone(),
            decoded: self.decoded.clone(),
            sharp_zoom: self.sharp_zoom,
            text_scale,
            text_w: text_w / text_scale,
            wanted: Vec::new(),
            images: self.images.clone(),
            shown: Vec::new(),
            // Drawn a screen and a half before they scroll in; kept until four screens away, so
            // scrolling back and forth never waits for a diagram to be drawn again.
            everywhere: false,
            enlarge: {
                let (weak, path) = (cx.entity().downgrade(), self.path.clone());
                Some(Rc::new(move |src, cx| {
                    weak.update(cx, |_, cx| cx.emit(Request::OpenDiagram(path.clone(), src.to_string()))).ok();
                }))
            },
            jump: {
                let (weak, dir) = (cx.entity().downgrade(), self.path.parent().map(Path::to_path_buf).unwrap_or_default());
                Some(Rc::new(move |url, cx| match url.strip_prefix('#') {
                    Some(anchor) => {
                        weak.update(cx, |v, cx| v.jump_to(anchor, cx)).ok();
                    }
                    // Another page, at its section.
                    None => {
                        if let Some((file, anchor)) = page_anchor(url).map(|(f, a)| (dir.join(f), a.to_string())).filter(|(f, _)| f.is_file()) {
                            weak.update(cx, |_, cx| cx.emit(Request::ShowRendered(file, Some(anchor)))).ok();
                        }
                    }
                }))
            },
            // A page from git isn't the file: nothing to write.
            toggle: self.rev.is_none().then(|| {
                let weak = cx.entity().downgrade();
                Rc::new(move |line, done, window: &mut Window, cx: &mut App| {
                    weak.update(cx, |v, cx| v.toggle_task(line, done, window, cx)).ok();
                }) as Toggle
            }),
            plain: false,
            near: around(self.area.get(), 1.5),
            keep: around(self.area.get(), 4.),
            paras: 0,
            list_depth: 0,
            wrap: false,
            strong: FontWeight::SEMIBOLD,
        };
        // A block above the screen turned out taller (or shorter) than thought: what's being
        // read stays where it is.
        let shift = std::mem::take(&mut self.heights.borrow_mut().shift);
        if shift.abs() >= 1. {
            let off = self.scroll.offset();
            self.scroll.set_offset(point(off.x, off.y - gpui::px(shift)));
        }
        let zoom = self.zoom;
        let tops = self.tops();
        let top = -f32::from(self.scroll.offset().y);
        let screen = match f32::from(self.area.get().size.height) {
            h if h > 0. => h,
            _ => 1200.,
        };
        // Only blocks near the screen are drawn (a diagram a bit longer, see `keep`); the others
        // are empty boxes as tall as they were drawn last. Those never drawn at this width are
        // measured a few at a time, so even a very long page opens at once.
        let width = self.page_w.get() / zoom - 2. * PAGE_PAD_X;
        let mut to_measure = 150;
        let mut waiting = false;
        let mut gap = 0.;
        let mut children: Vec<AnyElement> = Vec::new();
        self.heights.borrow_mut().first = tops.partition_point(|t| *t <= top).saturating_sub(1);
        for (i, b) in blocks.iter().enumerate() {
            let (h, w) = self.heights.borrow().blocks[i];
            let reach = screen * if self.index.diagrams[i] { 4. } else { 1.5 };
            let near = tops[i + 1] > top - reach && tops[i] < top + screen + reach;
            if !near && (w - width).abs() < 2. {
                gap += h * zoom;
                continue;
            }
            if !near {
                if to_measure == 0 {
                    waiting = true;
                    gap += h * zoom;
                    continue;
                }
                to_measure -= 1;
            }
            if gap > 0. {
                children.push(div().flex_none().h(gpui::px(std::mem::take(&mut gap))).into_any_element());
            }
            let start = &self.index.starts[i];
            (r.line, r.n, r.paras, r.plain) = (start.line, start.n, start.paras, !near);
            let heights = self.heights.clone();
            children.push(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .flex()
                    .flex_col()
                    .pt(px(space_above(i.checked_sub(1).map(|p| &blocks[p]), b)))
                    .child(canvas(move |b, _, _| heights.borrow_mut().measured(i, b.size, zoom), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                    .child(r.block(b))
                    .into_any_element(),
            );
        }
        if gap > 0. {
            children.push(div().flex_none().h(gpui::px(gap)).into_any_element());
        }
        if self.rev.is_none() && !self.linked.is_empty() {
            let links = self.linked.iter().enumerate().map(|(i, (path, title))| {
                let target = path.clone();
                div()
                    .id(("md-linked", i))
                    .flex()
                    .gap(px(8.))
                    .cursor_pointer()
                    .text_color(theme::accent_text())
                    .hover(|s| s.text_color(theme::fg_bright()))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::ShowRendered(target.clone(), None))))
                    .child(title.clone())
                    .child(div().text_color(theme::fg_muted()).child(path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()))
            });
            children.push(
                div()
                    .debug_selector(|| "md-linked-from".into())
                    .flex_none()
                    .w_full()
                    .mt(px(28.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(px(13.)).text_color(theme::fg_muted()).child("Linked from"))
                    .children(links)
                    .into_any_element(),
            );
        }
        let area = self.area.clone();
        let (page_w, view_w) = (self.page_w.clone(), self.view_w.clone());
        // Zoomed, the page keeps the width it had at 100% and everything (that width too) grows
        // by the zoom: lines break exactly as before, it's only bigger, and scrolls both ways.
        let locked = self.locked_w.filter(|_| zoom > 1.);
        let wide = locked.is_some_and(|w| w * zoom > self.area.get().size.width / gpui::px(1.));
        let column = div()
            .debug_selector(|| "preview-page".into())
            .child(
                canvas(
                    move |b, window, _| {
                        // A new width: everything is measured again.
                        if page_w.replace(b.size.width / gpui::px(1.)) != b.size.width / gpui::px(1.) || waiting {
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        let column = match locked {
            Some(w) => column.w(gpui::px(w * zoom)),
            // A comfortable line to read, narrower when the pane is: a definite width either way,
            // so tables (sized against it) stay as wide as the page.
            None => column.w(gpui::px(PAGE_W * text_scale + 2. * PAGE_PAD_X)).max_w(relative(1.)),
        };
        let page = div()
            .id("markdown")
            .debug_selector(|| "preview-markdown".into())
            .size_full()
            .when(locked.is_some(), |d| d.overflow_scroll())
            .when(locked.is_none(), |d| d.overflow_y_scroll())
            // A sideways swipe over a code block or table moves only that, not the page too.
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .when(!wide, |d| d.w_full().flex().justify_center())
                    // Wider than the pane: as wide as the zoomed page, so it scrolls to its edges.
                    .when_some(locked.filter(|_| wide), |d, w| d.flex_none().w(gpui::px(w * zoom)))
                    .child(
                        column
                            .relative()
                            .flex_shrink_0()
                            .px(gpui::px(PAGE_PAD_X * zoom))
                            .pt(gpui::px(PAGE_PAD_Y * zoom))
                            .pb(gpui::px(PAGE_PAD_Y * 2. * zoom))
                            .flex()
                            .flex_col()
                            .font_family(PROSE_FONT)
                            .text_size(px(16.))
                            .line_height(relative(1.62))
                            .text_color(theme::fg())
                            .children(children),
                    ),
            )
            .into_any_element();
        PAGE_SCALE.with(|s| s.set(1.));
        let el = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(page)
            .vertical_scrollbar(&self.scroll)
            .child(canvas(move |bounds, _, _| area.set(bounds), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            // While zoomed: how much, and a click to go back.
            .when((zoom - 1.).abs() > 0.01, |d| {
                d.child(
                    div()
                        .id("preview-zoom")
                        .debug_selector(|| "preview-zoom".into())
                        .absolute()
                        .top(ui::px(8.))
                        .right(ui::px(16.))
                        .px(ui::px(8.))
                        .py(ui::px(2.))
                        .rounded(theme::r_sm())
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(theme::border())
                        .shadow_md()
                        .text_size(theme::text_sm())
                        .text_color(theme::fg_muted())
                        .hover(|s| s.text_color(theme::fg_bright()))
                        .on_click(cx.listener(|v, _, _, cx| v.reset_zoom(cx)))
                        .child(format!("{}% · click for 100%", (zoom * 100.).round())),
                )
            })
            .into_any_element();
        let el = div()
            .relative()
            .size_full()
            .flex()
            .child(
                canvas(
                    move |b, window, _| {
                        if view_w.replace(b.size.width / gpui::px(1.)) != b.size.width / gpui::px(1.) {
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(el)
            .children(self.outline(&tops, cx))
            .into_any_element();
        (el, r.shown, r.wanted)
    }
}
