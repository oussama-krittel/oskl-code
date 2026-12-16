//! The output panel, its history, and the toasts (messages, undo). A child of `workspace`.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

impl Workspace {
    pub(super) fn flash(&mut self, msg: String, err: bool, cx: &mut Context<Self>) {
        self.message = Some((msg, err));
        self.message_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(if err { 8 } else { 4 })).await;
            this.update(cx, |ws, cx| {
                ws.message = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// A toast with Undo for the last git action (it stays a few seconds; `:undo-git` still works after).
    pub(super) fn offer_undo(&mut self, repo: Entity<Repo>, msg: String, cx: &mut Context<Self>) {
        self.undo_toast = Some((repo, msg));
        self.undo_toast_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(7)).await;
            this.update(cx, |ws, cx| {
                ws.undo_toast = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Takes back the last git action of the repository the toast is about (else the current one).
    pub(super) fn undo_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let repo = self.undo_toast.take().map(|t| t.0).unwrap_or_else(|| self.git.clone());
        self.undo_toast_task = None;
        cx.notify();
        let Some((label, ask_first)) = repo.read(cx).undo_state() else {
            return self.flash("Nothing to undo yet: commit, discard or stash something first".into(), false, cx);
        };
        if !ask_first {
            return repo.update(cx, |r, cx| r.undo_last(false, cx));
        }
        self.open_ask(
            crate::dialog::Ask {
                title: format!("Undo \"{label}\"?"),
                detail: "You have uncommitted changes, and undoing replaces the files. They go into a stash first, so nothing is lost.".into(),
                buttons: vec!["Stash and Undo".into()],
                danger: false,
                cancel_default: false,
                cancel_label: None,
                output: None,
                on_answer: std::rc::Rc::new(move |_, _, cx| {
                    repo.update(cx, |r, cx| r.undo_last(true, cx));
                }),
            },
            window,
            cx,
        );
    }

    pub(super) fn render_undo_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, msg) = self.undo_toast.as_ref()?;
        Some(
            div()
                .absolute()
                .bottom(px(GAP * 2.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .px(px(8.))
                .child(
                    div()
                        .id("undo-toast")
                        .debug_selector(|| "undo-toast".into())
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .max_w_full()
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(theme::r_lg())
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(theme::border())
                        .shadow_lg()
                        .text_size(theme::text_md())
                        .text_color(theme::fg_bright())
                        .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(msg.clone()))
                        .child(
                            ui::button("undo-button", "Undo", None, ui::Btn::Ghost)
                                .debug_selector(|| "undo-button".into())
                                .h(theme::row_h())
                                .px(px(8.))
                                .on_click(cx.listener(|ws, _, window, cx| ws.undo_git(window, cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The lines of the output shown.
    pub(super) fn output(&self) -> &[OutputLine] {
        self.outputs.get(self.output_shown).map(|e| e.lines.as_slice()).unwrap_or(&[])
    }

    pub(super) fn show_output(&mut self, title: String, text: &str, err: bool, cx: &mut Context<Self>) {
        let mut lines: Vec<OutputLine> = text
            .lines()
            .take(20_000)
            .map(|l| OutputLine { text: l.to_string().into(), loc: util::parse_location(l), err: false })
            .collect();
        // ESLint's default output lists the file once, then "line:col" rows under it.
        let mut current_file: Option<String> = None;
        for line in lines.iter_mut() {
            let t = line.text.to_string();
            if !t.starts_with(' ') && (t.starts_with('/') || t.contains('.')) && !t.contains(' ') {
                current_file = Some(t.trim().to_string());
            } else if line.loc.is_none()
                && let Some(file) = &current_file
            {
                let mut parts = t.split_whitespace().next().unwrap_or("").split(':');
                if let (Some(Ok(r)), Some(Ok(c))) = (parts.next().map(str::parse::<usize>), parts.next().map(str::parse::<usize>)) {
                    line.loc = Some((file.clone(), r, c));
                }
            }
            line.err = err && line.loc.is_none() && !t.trim().is_empty();
        }
        if lines.is_empty() {
            lines.push(OutputLine { text: "(no output)".into(), loc: None, err: false });
        }
        // The same command with the same result again replaces it rather than piling up.
        let same = self.outputs.last().is_some_and(|e| e.title == title && e.lines.len() == lines.len() && e.lines.iter().zip(&lines).all(|(a, b)| a.text == b.text));
        if same {
            self.outputs.pop();
        }
        self.outputs.push(OutputEntry { title, lines, err, time: util::now(), force_push: None });
        while self.outputs.len() > OUTPUT_KEEP || (self.outputs.len() > 1 && self.outputs.iter().map(|e| e.lines.len()).sum::<usize>() > OUTPUT_KEEP_LINES) {
            self.outputs.remove(0);
        }
        self.output_shown = self.outputs.len() - 1;
        self.output_visible = true;
        self.shell.problems = false;
        self.output_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.output_sel = 0;
        cx.notify();
    }

    /// ⌘J: open the output panel and put keyboard focus in it; again to close it.
    pub(super) fn toggle_output(&mut self, _: &ToggleOutput, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.shell.zen) && self.output_visible {
            return cx.notify();
        }
        self.output_visible = !self.output_visible;
        if self.output_visible {
            window.focus(&self.output_focus, cx);
        } else if self.output_focus.is_focused(window) {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// Shows another entry of the output history.
    pub(super) fn show_output_entry(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.outputs.len() {
            self.output_shown = ix;
            self.output_sel = 0;
            self.output_scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    /// Takes one entry out of the history (None: all of them).
    pub(super) fn remove_output(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        match ix {
            Some(ix) if ix < self.outputs.len() => {
                self.outputs.remove(ix);
                if self.output_shown > ix || self.output_shown >= self.outputs.len() {
                    self.output_shown = self.output_shown.saturating_sub(1);
                }
            }
            Some(_) => return,
            None => {
                self.outputs.clear();
                self.output_shown = 0;
            }
        }
        self.output_sel = 0;
        if self.outputs.is_empty() {
            self.output_history_open = false;
        }
        cx.notify();
    }

    pub(super) fn output_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = if self.shell.problems { self.problem_rows().len() } else { self.output().len() };
        if n == 0 {
            return;
        }
        self.output_sel = (self.output_sel as isize + delta).clamp(0, n as isize - 1) as usize;
        self.output_scroll.scroll_to_item(self.output_sel, ScrollStrategy::Top);
        cx.notify();
    }

    pub(super) fn output_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shell.problems {
            return self.open_problem(self.output_sel, window, cx);
        }
        let Some((file, row, _)) = self.output().get(self.output_sel).and_then(|l| l.loc.clone()) else { return };
        let root = self.root(cx);
        self.open_file(resolve(&root, &file), Some(row), false, window, cx);
    }

    pub(super) fn render_output(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.output().len();
        let page = ((self.output_h - 40.) / 18.).max(1.) as isize;
        let title = self.outputs.get(self.output_shown).map(|e| e.title.clone()).unwrap_or_default();
        let (shown, total) = (self.output_shown, self.outputs.len());
        let problems = self.shell.problems;
        let (errors, warnings) = self.problem_counts();
        let tab = |id: &'static str, label: &'static str, on: bool| {
            ui::tab(id, label, on).debug_selector(move || id.into())
        };
        div()
            .key_context("Output")
            .track_focus(&self.output_focus)
            .on_action(cx.listener(|ws, _: &OutputDown, _, cx| ws.output_move(1, cx)))
            .on_action(cx.listener(|ws, _: &OutputUp, _, cx| ws.output_move(-1, cx)))
            .on_action(cx.listener(move |ws, _: &OutputPageDown, _, cx| ws.output_move(page, cx)))
            .on_action(cx.listener(move |ws, _: &OutputPageUp, _, cx| ws.output_move(-page, cx)))
            .on_action(cx.listener(|ws, _: &OutputTop, _, cx| ws.output_move(isize::MIN / 2, cx)))
            .on_action(cx.listener(|ws, _: &OutputBottom, _, cx| ws.output_move(isize::MAX / 2, cx)))
            .on_action(cx.listener(|ws, _: &OutputOpen, w, cx| ws.output_open(w, cx)))
            .on_action(cx.listener(|ws, _: &OutputLeave, w, cx| ws.focus_active(w, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, w, cx| w.focus(&ws.output_focus, cx)))
            .flex()
            .flex_col()
            .flex_none()
            .h(px(self.output_h))
            .relative()
            .bg(theme::bg_editor())
            .border_t_1()
            .border_color(theme::border())
            // Like the sidebar's edge: wide to grab, centered on the line, over what's above.
            .child(deferred(
                ui::gap_splitter("output-resize", false, self.resizing_output, GRAB_W)
                    .debug_selector(|| "output-resize".into())
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(gpui::px(-GRAB_W / 2.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                        ws.resizing_output = true;
                        let b = ws.window_bounds.get();
                        ws.resize_grab = (b.bottom() - ev.position.y) / gpui::px(1.) - ws.output_h * ui::scale();
                        cx.stop_propagation();
                    })),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(theme::h_bar())
                    .px(px(12.))
                    .gap(px(8.))
                    .text_size(theme::text_sm())
                    .child(tab("output-tab", "Output", !problems).on_click(cx.listener(|ws, _, _, cx| {
                        ws.shell.problems = false;
                        ws.output_sel = 0;
                        cx.notify();
                    })))
                    .child(
                        tab("problems-tab", "Problems", problems)
                            .when(errors + warnings > 0, |t| t.child(ui::badge((errors + warnings).to_string(), if errors > 0 { Severity::Error.color() } else { Severity::Warning.color() })))
                            .on_click(cx.listener(|ws, _, _, cx| ws.show_problems(cx))),
                    )
                    .child(div().flex_1().min_w_0().text_color(theme::fg_dim()).overflow_hidden().text_ellipsis().whitespace_nowrap().child(if problems { String::new() } else { title }))
                    // Earlier commands' output: older / newer, and the whole list.
                    .when(total > 1 && !problems, |d| {
                        d.child(
                            ui::icon_button("output-older", "chevron-left")
                                .tooltip(ui::tooltip("Older output"))
                                .when(shown == 0, |b| b.opacity(0.4))
                                .on_click(cx.listener(move |ws, _, _, cx| ws.show_output_entry(shown.saturating_sub(1), cx))),
                        )
                        .child(div().text_color(theme::fg_muted()).child(format!("{} / {total}", shown + 1)))
                        .child(
                            ui::icon_button("output-newer", "chevron-right")
                                .tooltip(ui::tooltip("Newer output"))
                                .when(shown + 1 >= total, |b| b.opacity(0.4))
                                .on_click(cx.listener(move |ws, _, _, cx| ws.show_output_entry(shown + 1, cx))),
                        )
                    })
                    .when(total > 0 && !problems, |d| {
                        d.child(
                            ui::icon_button("output-history", "list-flat")
                                .debug_selector(|| "output-history".into())
                                .tooltip(ui::tooltip("Output history: earlier commands in this window"))
                                .when(self.output_history_open, |b| b.bg(theme::selected()))
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.output_history_open = !ws.output_history_open;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(ui::icon_button("output-close", "close").on_click(cx.listener(|ws, _, _, cx| {
                        ws.output_visible = false;
                        cx.notify();
                    }))),
            )
            .when(self.output_history_open && total > 0 && !problems, |d| d.child(deferred(self.render_output_history(cx)).with_priority(2)))
            .child(if problems { self.render_problems(cx) } else if let Some(repo) = self.outputs.get(self.output_shown).and_then(|e| e.force_push.clone()) {
                self.render_rejected_push(repo, cx)
            } else {
                crate::ui::scrolled(uniform_list(
                    "output",
                    count,
                    cx.processor(|ws, range: Range<usize>, _window, cx| {
                        range
                            .map(|ix| {
                                let Some(line) = ws.output().get(ix) else { return div().id(("out", ix)) };
                                let loc = line.loc.clone();
                                let selected = ix == ws.output_sel && ws.output_focus.is_focused(_window);
                                div()
                                    .id(("out", ix))
                                    .when(selected, |d| d.bg(theme::selected_focused()))
                                    .px(px(12.))
                                    .h(px(18.))
                                    .whitespace_nowrap()
                                    .font_family(theme::mono_font())
                                    .text_size(theme::text_sm())
                                    .text_color(if line.err { theme::danger() } else if loc.is_some() { theme::fg() } else { theme::fg_dim() })
                                    .when_some(loc, |d, (file, row, _col)| {
                                        d.hover(|s| s.underline()).on_click(cx.listener(move |ws, _, window, cx| {
                                            let root = ws.root(cx);
                                            ws.open_file(resolve(&root, &file), Some(row), false, window, cx);
                                        }))
                                    })
                                    .child(line.text.clone())
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.output_scroll)
                .flex_1(), &self.output_scroll)
                .into_any_element()
            })
    }

    /// A rejected push's output (short), with Force Push right under the text, where you're
    /// reading: it replaces the remote branch only if nobody pushed since you last fetched.
    pub(super) fn render_rejected_push(&self, repo: WeakEntity<Repo>, cx: &mut Context<Self>) -> AnyElement {
        let busy = repo.upgrade().is_some_and(|r| r.read(cx).busy.is_some());
        let branch = repo.upgrade().map(|r| r.read(cx).branch_label()).unwrap_or_default();
        div()
            .id("output-rejected")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .py(px(4.))
            .children(self.output().iter().map(|line| {
                div()
                    .px(px(12.))
                    .min_h(px(18.))
                    .font_family(theme::mono_font())
                    .text_size(theme::text_sm())
                    .text_color(if line.err { theme::danger() } else { theme::fg_dim() })
                    .child(line.text.clone())
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .pt(px(8.))
                    .child(
                        (if busy {
                            ui::button("force-push", "", None, ui::Btn::Danger).opacity(0.6).child(crate::pr_panel::spinner("force-push-spinner", 12.)).child("Pushing…")
                        } else {
                            ui::button("force-push", "Force Push", Some("arrow-up"), ui::Btn::Danger).on_click(cx.listener(move |ws, _, _, cx| {
                                let Some(repo) = repo.upgrade() else { return };
                                if let Some(e) = ws.outputs.get_mut(ws.output_shown) {
                                    e.force_push = None;
                                }
                                repo.update(cx, |r, cx| r.run_git(vec!["push".into(), "--force-with-lease".into()], cx));
                                cx.notify();
                            }))
                        })
                        .debug_selector(|| "force-push".into()),
                    )
                    .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("Replaces {branch} on the remote with yours (--force-with-lease: only if nobody pushed since your last fetch)"))),
            )
            .into_any_element()
    }

    /// The output history: newest first, each with when it ran and a ×; Clear all at the bottom.
    pub(super) fn render_output_history(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.outputs.iter().enumerate().rev().map(|(ix, e)| {
            let on = ix == self.output_shown;
            let row_sel = format!("output-entry-{ix}");
            let x_sel = format!("output-remove-{ix}");
            ui::menu_item(("output-entry", ix), true)
                .debug_selector(move || row_sel)
                .group("output-entry")
                .when(on, |d| d.bg(theme::selected_focused()))
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.output_history_open = false;
                    ws.show_output_entry(ix, cx);
                }))
                .child(div().size(px(8.)).flex_none().rounded_full().bg(if e.err { theme::danger() } else { theme::success() }))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(if on { theme::fg_bright() } else { theme::fg() }).child(e.title.clone()))
                .child(div().flex_none().text_color(theme::fg_muted()).child(util::relative_time(e.time)))
                .child(
                    ui::icon_button(("output-remove", ix), "close")
                        .debug_selector(move || x_sel)
                        .tooltip(ui::tooltip("Remove from the history"))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            cx.stop_propagation();
                            ws.remove_output(Some(ix), cx);
                        })),
                )
        });
        ui::menu()
            .id("output-history-list")
            .occlude()
            .absolute()
            .top(px(32.))
            .right(px(8.))
            .w(px(380.))
            .max_w(relative(0.94))
            .max_h(px((self.output_h - 36.).max(120.)))
            .on_mouse_down_out(cx.listener(|ws, _, _, cx| {
                ws.output_history_open = false;
                cx.notify();
            }))
            .child(div().px(px(12.)).py(px(4.)).text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_muted()).child("Output history · this window"))
            .child(div().id("output-history-rows").flex_1().min_h_0().overflow_y_scrollbar().children(rows))
            .child(ui::menu_separator())
            .child(
                ui::menu_item("output-clear-all", true)
                    .debug_selector(|| "output-clear-all".into())
                    .text_color(theme::danger())
                    .on_click(cx.listener(|ws, _, _, cx| ws.remove_output(None, cx)))
                    .child("Clear all"),
            )
    }
}
