//! A new version, in the window: a label at the end of the status bar, and a card over it with
//! what's new and Update / Later / Skip. Every window shows the same (the state is the app's).
//! A child of `workspace`.

use super::*;
use crate::update::{self, Release, State};
use std::sync::atomic::{AtomicU8, Ordering};

impl Workspace {
    /// Looks for a new version now. By hand (`:update`, the menu, Settings), it says what it
    /// found, even nothing.
    pub(super) fn check_for_updates(&mut self, by_hand: bool, cx: &mut Context<Self>) {
        if matches!(update::state(), State::Downloading(..) | State::Installing(_)) {
            self.update_open = true;
            return cx.notify();
        }
        if by_hand {
            update::set_state(State::Checking);
            self.flash("Looking for a new version…".into(), false, cx);
        }
        let task = cx.background_executor().spawn(async { update::latest() });
        self.update_task = Some(cx.spawn(async move |this, cx| {
            let found = task.await;
            this.update(cx, |ws, cx| {
                match found {
                    Ok(Some(rel)) => {
                        if by_hand {
                            // Asked for: shown even if it was skipped before.
                            ws.settings.skip_version.clear();
                            ws.settings.save();
                            ws.update_open = true;
                        }
                        update::set_state(State::Found(rel));
                    }
                    Ok(None) => {
                        update::set_state(State::Quiet);
                        if by_hand {
                            ws.flash(format!("OSKL Code {} is the newest version", update::current()), false, cx);
                        }
                    }
                    Err(e) => {
                        update::set_state(State::Quiet);
                        if by_hand {
                            ws.flash(e, true, cx);
                        }
                    }
                }
                cx.refresh_windows();
            })
            .ok();
        }));
    }

    /// The release shown, unless it was skipped.
    fn update_shown(&self) -> Option<(Release, State)> {
        let state = update::state();
        let rel = match &state {
            State::Found(r) | State::Downloading(r, _) | State::Installing(r) | State::Failed(r, _) => r.clone(),
            State::Quiet | State::Checking => return None,
        };
        (!(matches!(state, State::Found(_)) && rel.version == self.settings.skip_version)).then_some((rel, state))
    }

    pub(super) fn render_update_item(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (rel, state) = self.update_shown()?;
        let label = match state {
            State::Downloading(_, pct) => format!("Downloading {pct}%"),
            State::Installing(_) => "Installing…".to_string(),
            State::Failed(..) => "Update failed".to_string(),
            _ => format!("Update to {}", rel.version),
        };
        // A filled button, the only one in the bar: a new version isn't to be missed.
        let failed = matches!(update::state(), State::Failed(..));
        let bg = if failed { theme::danger() } else { theme::accent() };
        let fg = theme::on(bg);
        Some(
            div()
                .id("status-update")
                .debug_selector(|| "status-update".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .mx(px(6.))
                .px(px(9.))
                .h(px(18.))
                .rounded(px(5.))
                .cursor_pointer()
                .whitespace_nowrap()
                .bg(bg)
                .text_color(fg)
                .font_weight(FontWeight::BOLD)
                .hover(move |s| s.bg(if failed { bg.opacity(0.85) } else { theme::accent_hover() }))
                .tooltip(ui::tooltip("A new version of OSKL Code: what's new, and Update"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.update_open = !ws.update_open;
                    cx.notify();
                }))
                .child(ui::small_icon("download", fg))
                .child(label)
                .into_any_element(),
        )
    }

    pub(super) fn render_update_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.update_open {
            self.update_card_at.set(Bounds::default());
            return None;
        }
        let (rel, state) = self.update_shown()?;
        let busy = matches!(state, State::Downloading(..) | State::Installing(_));
        let page = rel.page.clone();
        let notes = update::plain_notes(&rel.notes, 14);
        let button = |id: &'static str, label: &'static str, kind: ui::Btn| ui::button(id, label, None, kind).debug_selector(move || id.to_string());
        Some(
                div()
                    .id("update-card")
                    .debug_selector(|| "update-card".into())
                    .absolute()
                    .bottom(px(STATUS_H + 6.))
                    .right(px(8.))
                    .w(px(420.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(theme::bg_popup())
                    .border_1()
                    .border_color(theme::border_input())
                    .shadow_lg()
                    .occlude()
                    .text_size(px(12.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child({
                        let at = self.update_card_at.clone();
                        canvas(move |b, _, _| at.set(b), |_, _, _, _| {}).absolute().size_full()
                    })
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(13.)).text_color(theme::fg_bright()).child(format!("OSKL Code {} is out", rel.version)))
                    .child(div().text_color(theme::fg_muted()).child(format!("You have {}. Updating saves your windows and opens them again.", update::current())))
                    .child(
                        div()
                            .id("update-notes")
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .text_color(theme::fg())
                            .children(notes.into_iter().map(|l| div().child(l))),
                    )
                    .when_some(if let State::Failed(_, e) = &state { Some(e.clone()) } else { None }, |d, e| d.child(div().text_color(theme::danger()).child(e)))
                    .child(
                        div()
                            .flex()
                            // Letters are wider on Linux: the buttons go below rather than past the edge.
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("update-page")
                                    .debug_selector(|| "update-page".into())
                                    .text_color(theme::accent())
                                    .cursor_pointer()
                                    .hover(|s| s.underline())
                                    .child("Release notes")
                                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&page))),
                            )
                            .when(!busy, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .gap(px(6.))
                                        .ml_auto()
                                        .child(button("update-skip", "Skip This Version", ui::Btn::Ghost).on_click(cx.listener(|ws, _, _, cx| ws.skip_update(cx))))
                                        .child(button("update-later", "Later", ui::Btn::Secondary).on_click(cx.listener(|ws, _, _, cx| {
                                            ws.update_open = false;
                                            cx.notify();
                                        })))
                                        .child(button("update-now", "Update", ui::Btn::Primary).on_click(cx.listener(|ws, _, w, cx| ws.start_update(w, cx)))),
                                )
                            })
                            .when(busy, |d| d.child(div().ml_auto().text_color(theme::fg_muted()).child(if let State::Downloading(_, p) = state { format!("Downloading… {p}%") } else { "Installing…".into() }))),
                    )
            .into_any_element(),
        )
    }

    fn skip_update(&mut self, cx: &mut Context<Self>) {
        if let Some((rel, _)) = self.update_shown() {
            self.settings.skip_version = rel.version.clone();
            self.settings.save();
            self.update_open = false;
            self.flash(format!("Skipped {}: the next version will show", rel.version), false, cx);
            cx.refresh_windows();
        }
    }

    /// What an update would lose in this window: how many files aren't saved, and the terminals
    /// running something.
    fn in_the_way(&self, cx: &App) -> (usize, Vec<String>) {
        // (New files and API requests not saved yet come back as they are, so they aren't.)
        let kept = |t: &Tab| matches!(&t.kind, TabKind::Api(_)) || matches!(&t.kind, TabKind::Editor(e) if e.read(cx).untitled.is_some());
        let unsaved = (0..self.tabs.len()).filter(|ix| self.tab_dirty(*ix, cx) && !kept(&self.tabs[*ix])).count();
        let running = self.tabs.iter().filter_map(|t| if let TabKind::Terminal(t) = &t.kind { Some(t.read(cx)) } else { None }).filter(|t| t.busy()).map(|t| t.label()).collect();
        (unsaved, running)
    }

    /// Update: first nothing unsaved, and terminals that are running something asked about.
    fn start_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((rel, _)) = self.update_shown() else { return };
        // Every window's: the others are read, this one is at hand (reading it while it's being
        // updated isn't allowed).
        let me = cx.entity();
        let (mut unsaved, mut busy) = self.in_the_way(cx);
        let others: Vec<Entity<Workspace>> = ws_windows::WORKSPACES.with(|w| w.borrow().iter().filter_map(|w| w.upgrade()).filter(|w| *w != me).collect());
        for ws in others {
            let (n, running) = ws.read(cx).in_the_way(cx);
            unsaved += n;
            busy.extend(running);
        }
        if unsaved > 0 {
            return self.flash(format!("Save your files first: {unsaved} {} unsaved changes", if unsaved == 1 { "has" } else { "have" }), true, cx);
        }
        let Some(app) = update::running_app() else {
            return self.flash("This copy doesn't run from an app: download the update from its page".into(), true, cx);
        };
        if busy.is_empty() {
            return self.install_update(rel, app, window, cx);
        }
        let me = cx.entity().downgrade();
        self.pending_ask = Some(crate::dialog::Ask {
            title: "Terminals are still running something".into(),
            detail: format!("{}\n\nUpdating closes them; their folders open again, what runs in them doesn't.", busy.iter().map(|b| format!("• {b}")).collect::<Vec<_>>().join("\n")),
            buttons: vec!["Update Anyway".into()],
            danger: true,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |_, window, cx| {
                let (rel, app, me) = (rel.clone(), app.clone(), me.clone());
                // The window is still at the click that answered: once it's done.
                window.defer(cx, move |window, cx| {
                    me.update(cx, |ws, cx| ws.install_update(rel, app, window, cx)).ok();
                });
            }),
        });
        cx.notify();
    }

    /// Downloads, checks and puts the new version in place, then quits (saving every window) and
    /// opens it.
    fn install_update(&mut self, rel: Release, app: PathBuf, _: &mut Window, cx: &mut Context<Self>) {
        update::set_state(State::Downloading(rel.clone(), 0));
        cx.refresh_windows();
        let pct = Arc::new(AtomicU8::new(0));
        let (r, p) = (rel.clone(), pct.clone());
        let work = cx.background_executor().spawn(async move {
            let new = update::fetch(&r, |n| p.store(n, Ordering::Relaxed))?;
            update::replace(&app, &new)?;
            Ok::<PathBuf, String>(app)
        });
        self.update_task = Some(cx.spawn(async move |this, cx| {
            let mut work = std::pin::pin!(work);
            let done = loop {
                let tick = cx.background_executor().timer(Duration::from_millis(250));
                match futures::future::select(work.as_mut(), tick).await {
                    futures::future::Either::Left((done, _)) => break done,
                    futures::future::Either::Right(_) => {
                        let n = pct.load(Ordering::Relaxed);
                        let state = if n >= 100 { State::Installing(rel.clone()) } else { State::Downloading(rel.clone(), n) };
                        if update::state() != state {
                            update::set_state(state);
                            cx.update(|cx| cx.refresh_windows());
                        }
                    }
                }
            };
            this.update(cx, |ws, cx| match done {
                // Every window as it is now is what opens again. (After this: this one is being
                // changed, and is read too.)
                Ok(app) => cx.defer(move |cx| {
                    ws_session::save_every_window(cx);
                    update::reopen_after_quit(&app);
                    cx.quit();
                }),
                Err(e) => {
                    update::set_state(State::Failed(rel.clone(), e));
                    ws.update_open = true;
                    cx.refresh_windows();
                }
            })
            .ok();
        }));
    }
}

impl Workspace {
    /// Settings › Updates, always there: this version, whether to look for new ones by itself, and
    /// Check Now.
    pub(super) fn render_update_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.settings.updates;
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .flex_none()
            .pt(px(10.))
            .pb(px(12.))
            .border_t_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .mx(px(14.))
                    .child(
                        div()
                            .debug_selector(|| "settings-version".into())
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::fg_bright())
                            .child(format!("OSKL Code {}", update::current())),
                    )
                    .child(
                        ui::button("update-check", "Check Now", None, ui::Btn::Secondary)
                            .debug_selector(|| "update-check".into())
                            .on_click(cx.listener(|ws, _, _, cx| ws.check_for_updates(true, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .mx(px(14.))
                    .p(px(2.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(theme::border_input())
                    .child(div().flex_1().py(px(3.)).pl(px(6.)).text_color(theme::fg_dim()).child("Auto update"))
                    .children([("updates-on", "On", true), ("updates-off", "Off", false)].map(|(id, label, to)| {
                        div()
                            .id(id)
                            .debug_selector(move || id.to_string())
                            .px(px(12.))
                            .py(px(3.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .when(on == to, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                            .when(on != to, |d| d.text_color(theme::fg_dim()).hover(|s| s.bg(theme::hover())))
                            .on_click(cx.listener(move |ws, _, _, cx| ws.set_update_checks(to, cx)))
                            .child(label)
                    })),
            )
            .child(div().mx(px(14.)).text_size(px(10.)).text_color(theme::fg_muted()).child(if on { "Looks at launch and once a day, and asks before installing · :update" } else { "Only looks when you ask · :update" }))
    }
}
