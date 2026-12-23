use super::*;

// ---------------------------------------------------------------- pictures and diagram tabs

impl PreviewView {
    /// A picture, or an SVG.
    pub(super) fn render_image(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let natural = {
            let mut n = self.natural.borrow_mut();
            if n.as_ref().is_none_or(|(p, _)| *p != self.shown) {
                *n = Some((self.shown.clone(), natural_size(&self.shown)));
            }
            n.as_ref().and_then(|(_, s)| *s)
        };
        let picture = img(self.shown.clone()).size_full().object_fit(ObjectFit::Contain).with_fallback(|| {
            ui::empty_state("file", "Can't show this image", "The file may be damaged or in a format that cannot be shown.").size_full().into_any_element()
        });
        // Fitted: as big as the pane allows, its proportions kept.
        let size = natural.and_then(|n| self.fit(n, f32::INFINITY));
        self.picture_pane(size, picture.into_any_element(), cx)
    }

    /// A diagram: what's in view drawn as sharp as the screen at any zoom, over all of it drawn
    /// more roughly (seen while the sharp parts load).
    pub(super) fn render_diagram(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let d = match &self.drawn {
            None => return ui::empty_state("refresh", "Drawing the diagram", "It shows as soon as it is drawn.").size_full().into_any_element(),
            Some(Err(e)) => return ui::empty_state("warning", "Can't draw this diagram", e.clone()).size_full().into_any_element(),
            Some(Ok(d)) => d.clone(),
        };
        // A small one isn't blown up to fill the pane.
        let Some((w, h)) = self.fit((d.w, d.h), 1.5) else { return self.picture_pane(None, div().into_any_element(), cx) };
        let scale = w / d.w;
        let rough = sharp_step(&d, scale / self.zoom, false);
        let whole = tiles(&d, rough);
        // The part in view, in the diagram's own size.
        let (area, off) = (self.area.get().size, self.scroll.offset());
        let (aw, ah) = (f32::from(area.width), f32::from(area.height));
        let (x, y) = (-f32::from(off.x) - ((aw - w) / 2.).max(0.), -f32::from(off.y) - ((ah - h) / 2.).max(0.));
        let step = step_for(scale.min(scale / self.zoom * self.sharp_zoom));
        let sharp = if step > rough { tiles_within(&d, step, (x / scale, y / scale, (x + aw) / scale, (y + ah) / scale)) } else { Vec::new() };

        let mut shown: Vec<PathBuf> = whole.iter().map(|t| t.path.clone()).collect();
        let mut layer = div().relative().size_full();
        let place = |t: &Tile, step: f32| {
            let at = |v: f32, of: f32, full: f32| gpui::px(full * v / of);
            let (rw, rh) = (d.w * step, d.h * step);
            // A hair of overlap so no seam shows between tiles.
            div().absolute().left(at(t.x, rw, w)).top(at(t.y, rh, h)).w(at(t.w, rw, w) + gpui::px(0.5)).h(at(t.h, rh, h) + gpui::px(0.5))
        };
        for t in &whole {
            layer = layer.child(place(t, rough).child(img(t.path.clone()).image_cache(&self.images).object_fit(ObjectFit::Fill).size_full()));
        }
        for t in &sharp {
            shown.push(t.path.clone());
            let file = Resource::Path(Arc::from(t.path.as_path()));
            if self.images.update(cx, |c, cx| c.load(&file, window, cx)).is_some_and(|r| r.is_ok()) {
                // On its own background: it covers the rough one.
                layer = layer.child(place(t, step).bg(theme::bg_editor()).child(img(t.path.clone()).image_cache(&self.images).object_fit(ObjectFit::Fill).size_full()));
            }
        }
        self.keep_pictures(shown, window, cx);
        self.picture_pane(Some((w, h)), layer.into_any_element(), cx)
    }

    /// Draws the diagram in the theme's colors, off the main thread; the old one shows meanwhile.
    pub(super) fn draw_diagram(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = theme::current();
        self.info = "Mermaid diagram".into();
        let job = mermaid_job(&self.diagram, cx.entity_id().as_u64());
        let draw = cx.background_executor().spawn(async move {
            match job {
                Ok(job) => job.draw(),
                Err(key) => DIAGRAMS.lock().unwrap().get(&key).cloned().unwrap_or_else(|| Err("it was closed".into())),
            }
        });
        self.table_task = Some(cx.spawn_in(window, async move |this, cx| {
            let drawn = draw.await;
            this.update_in(cx, |v, window, cx| {
                let file = drawn.as_ref().ok().map(|d| d.path.clone());
                for old in std::mem::take(&mut v.diagrams).into_iter().filter(|p| Some(p) != file.as_ref()) {
                    forget_diagram(&old, window, cx);
                }
                v.diagrams.extend(file);
                v.drawn = Some(drawn);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The size on screen of a picture of this size: the biggest that fits the pane (grown at
    /// most `grow` times), times the zoom. None until the pane has been measured.
    fn fit(&self, (w, h): (f32, f32), grow: f32) -> Option<(f32, f32)> {
        let area = self.area.get().size;
        let (aw, ah) = (f32::from(area.width), f32::from(area.height));
        if aw <= 0. || ah <= 0. || w <= 0. || h <= 0. {
            return None;
        }
        let k = (aw / w).min(ah / h).min(grow);
        self.fitted.set((w * k, h * k, k));
        Some((w * k * self.zoom, h * k * self.zoom))
    }

    /// The pane a picture is looked at in: pinch, ⌘ scroll or the buttons zoom it, dragging or
    /// scrolling moves it. `size`: the picture's on screen (None: not known, it fills the pane).
    fn picture_pane(&self, size: Option<(f32, f32)>, picture: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let bg = if self.light { theme::c(0xf3f3f3) } else { theme::bg_editor() };
        let area = self.area.clone();
        let pane = self.area.get().size;
        let (aw, ah) = (f32::from(pane.width), f32::from(pane.height));
        let button = |id: &'static str, icon: &'static str, tip: &'static str, by: f32| {
            ui::icon_button(id, icon).size(ui::px(20.)).debug_selector(move || id.into()).tooltip(ui::tooltip(tip)).on_click(cx.listener(move |v, _, _, cx| v.zoom_by(by, cx)))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("image-area")
                    .debug_selector(|| "preview-image".into())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .p(ui::px(20.))
                    .bg(bg)
                    .when(self.zoom > 1., |d| d.cursor(if self.pan.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand }))
                    // A diagram is drawn for the theme's background.
                    .when(self.kind != Kind::Diagram, |d| {
                        d.tooltip(ui::tooltip("Click to switch between a dark and a light background")).on_click(cx.listener(|v, _, _, cx| {
                            if !v.panned {
                                v.light = !v.light;
                                cx.notify();
                            }
                        }))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, e: &MouseDownEvent, _, cx| {
                            (v.pan, v.panned) = (Some(e.position), false);
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                        let Some(last) = v.pan else { return };
                        if !e.dragging() {
                            v.pan = None;
                        } else if v.zoom > 1. && e.position != last {
                            (v.pan, v.panned) = (Some(e.position), true);
                            v.move_picture(v.scroll.offset() + (e.position - last));
                        }
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|v, _, _, cx| {
                            v.pan = None;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .size_full()
                            // The pane's size, for fitting the picture: drawn again when it changes.
                            .child(
                                canvas(
                                    move |bounds, window, _| {
                                        if area.get() != bounds {
                                            area.set(bounds);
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
                            .child(
                                div()
                                    .id("image-scroll")
                                    .size_full()
                                    .overflow_scroll()
                                    .track_scroll(&self.scroll)
                                    .child(ui::scrollbar(&self.scroll))
                                    .child(
                                        // Centered while it's smaller than the pane, from the corner once it's bigger.
                                        match size {
                                            Some((w, h)) => div()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .w(gpui::px(w.max(aw)))
                                                .h(gpui::px(h.max(ah)))
                                                // Its size set exactly: left to itself, a picture's layout takes its
                                                // height from its width and spills out of the pane.
                                                .child(div().debug_selector(|| "picture".into()).w(gpui::px(w)).h(gpui::px(h)).flex_none().child(picture)),
                                            None => div().size_full().child(picture),
                                        }
                                        .on_scroll(cx.listener(|v, e: &ScrollEvent, window, cx| {
                                            if crate::keybindings::cmd(&e.modifiers) {
                                                cx.stop_propagation();
                                                let by = f32::from(e.delta.pixel_delta(window.line_height()).y);
                                                v.zoom_at(e.position, (by / 200.).exp(), cx);
                                            }
                                        })),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .h(theme::row_h())
                    .px(ui::px(12.))
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(theme::border())
                    .text_size(theme::text_sm())
                    .text_color(theme::fg_muted())
                    .child(div().flex_1().min_w_0().truncate().child(self.info.clone()))
                    .child(button("image-zoom-out", "minus", "Zoom out (−)", 1. / ZOOM_STEP))
                    .child(
                        div()
                            .id("image-zoom")
                            .debug_selector(|| "image-zoom".into())
                            .min_w(ui::px(48.))
                            .px(ui::px(4.))
                            .rounded(theme::r_sm())
                            .text_center()
                            .hover(|s| s.bg(theme::ghost_hover()))
                            .tooltip(ui::tooltip("Fit to the pane (0)"))
                            .on_click(cx.listener(|v, _, _, cx| v.zoom_by(0., cx)))
                            .child(if self.zoom > 1.001 { format!("{}%", (self.zoom * 100.).round()) } else { "Fit".into() }),
                    )
                    .child(button("image-zoom-in", "plus", "Zoom in (+), or pinch", ZOOM_STEP)),
            )
            .into_any_element()
    }

    /// The zoom buttons and keys: around the middle of the pane. 0 fits it again.
    pub(super) fn zoom_by(&mut self, by: f32, cx: &mut Context<Self>) {
        self.zoom_at(self.area.get().center(), by, cx);
    }

    /// Zooms a picture `by` times, from its fitted size (never smaller), the spot at `at`
    /// staying put; past the pane it scrolls both ways.
    pub(super) fn zoom_at(&mut self, at: Point<Pixels>, by: f32, cx: &mut Context<Self>) {
        let area = self.area.get();
        let (w, h, k) = self.fitted.get();
        let old = self.zoom;
        // A big one fitted small still gets to four times its own size.
        let most = if k > 0. { IMAGE_ZOOM_MAX.max(4. / k) } else { IMAGE_ZOOM_MAX };
        let new = (old * by).clamp(1., most);
        if (new - old).abs() < 1e-4 {
            return;
        }
        self.zoom = new;
        let (rel, off) = (at - area.origin, self.scroll.offset());
        // It's centered while it's smaller than the pane: the spot is counted from its own corner.
        let along = |rel: Pixels, off: Pixels, pane: Pixels, fitted: f32| {
            let lead = |zoom: f32| ((pane - gpui::px(fitted * zoom)) / 2.).max(gpui::px(0.));
            rel - (rel - off - lead(old)) * (new / old) - lead(new)
        };
        self.move_picture(point(along(rel.x, off.x, area.size.width, w), along(rel.y, off.y, area.size.height, h)));
        self.sharpen_soon(cx);
        cx.notify();
    }

    /// Scrolls the picture there, no further than its edges.
    fn move_picture(&self, to: Point<Pixels>) {
        let (w, h, _) = self.fitted.get();
        let pane = self.area.get().size;
        let keep = |to: Pixels, pane: Pixels, fitted: f32| to.max((pane - gpui::px(fitted * self.zoom)).min(gpui::px(0.))).min(gpui::px(0.));
        self.scroll.set_offset(point(keep(to.x, pane.width, w), keep(to.y, pane.height, h)));
    }

    /// Sharp pictures for this zoom, once it stops changing.
    pub(super) fn sharpen_soon(&mut self, cx: &mut Context<Self>) {
        self.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(180)).await;
            this.update(cx, |v, cx| {
                v.sharp_zoom = v.zoom;
                cx.notify();
            })
            .ok();
        }));
    }
}
