//! The merge box: checks, whether it can merge, and the ways to merge.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::conversation::check_row;
use super::*;

impl PrView {
    /// The merge button: its confirm form, with the commit message GitHub would suggest.
    pub fn start_merge(&mut self, cx: &mut Context<Self>) {
        let Some(Ok((d, _))) = &self.detail else { return };
        let (subject, body) = match self.merge_how {
            "squash" => (
                format!("{} (#{})", d.title, d.number),
                d.commits
                    .iter()
                    .map(|c| if c.message_body.trim().is_empty() { format!("* {}", c.message_headline) } else { format!("* {}\n\n{}", c.message_headline, c.message_body.trim()) })
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            ),
            _ => (format!("Merge pull request #{} from {}/{}", d.number, d.head_repository_owner.login, d.head_ref_name), d.title.clone()),
        };
        self.merge_subject.update(cx, |e, cx| e.set_text(&subject, cx));
        self.merge_body.update(cx, |e, cx| e.set_text(&body, cx));
        self.merging = true;
        self.merge_menu = false;
        cx.notify();
    }

    pub fn confirm_merge(&mut self, cx: &mut Context<Self>) {
        let (n, how) = (self.number, self.merge_how);
        let (subject, body) = (self.merge_subject.read(cx).text(), self.merge_body.read(cx).text());
        if how != "rebase" && subject.trim().is_empty() {
            return cx.emit(Request::Error("Give the commit a message first".into()));
        }
        if self.busy.is_none() {
            self.busy_target = Some("merge".into());
        }
        self.act(
            "Merge",
            move |root| gh::merge(root, n, how, subject.trim(), &body),
            |v, cx| {
                v.merging = false;
                v.load(cx);
            },
            cx,
        );
    }

    /// Merges by itself once the checks pass, the chosen way.
    pub fn enable_auto_merge(&mut self, cx: &mut Context<Self>) {
        let (n, how) = (self.number, self.merge_how);
        self.merge_menu = false;
        self.busy_target = Some("auto".into());
        self.act("Auto-merge", move |root| gh::merge_auto(root, n, how), |_, _| {}, cx);
    }

    pub fn cancel_auto_merge(&mut self, cx: &mut Context<Self>) {
        let n = self.number;
        self.merge_menu = false;
        self.busy_target = Some("auto".into());
        self.act("Cancel auto-merge", move |root| gh::cancel_auto(root, n), |_, _| {}, cx);
    }

    /// Runs the failed jobs again (each workflow run that has one, once).
    pub fn rerun_failed(&mut self, cx: &mut Context<Self>) {
        let Some(Ok((d, _))) = &self.detail else { return };
        let mut runs: Vec<u64> = d.status_check_rollup.iter().filter(|c| c.state() == CheckState::Failing).filter_map(|c| c.run_ids().map(|r| r.0)).collect();
        runs.sort();
        runs.dedup();
        self.busy_target = Some("rerun".into());
        self.act(
            "Re-run failed jobs",
            move |root| {
                for run in &runs {
                    gh::rerun_failed(root, *run)?;
                }
                Ok(String::new())
            },
            |_, _| {},
            cx,
        );
    }

    /// What failed in a check's run, in the Output panel (its files link to the code here).
    pub fn show_check_log(&mut self, check: gh::Check, cx: &mut Context<Self>) {
        if self.reading_log {
            return;
        }
        self.reading_log = true;
        cx.emit(Request::Message(format!("Reading the log of {}…", check.name())));
        let root = self.repo.read(cx).root.clone();
        let c = check.clone();
        let task = cx.background_executor().spawn(async move { gh::failed_log(&root, &c).map_err(|e| e.to_string()) });
        self._log = Some(cx.spawn(async move |v, cx| {
            let log = task.await;
            v.update(cx, |v, cx| {
                v.reading_log = false;
                match log {
                    Ok(text) if text.trim().is_empty() => cx.emit(Request::Output { title: format!("{} (failed log)", check.name()), text: "GitHub has no log of a failed step for this check: it may have been cancelled, or it's still running.\n".into(), err: false }),
                    Ok(text) => cx.emit(Request::Output { title: format!("{} (failed log)", check.name()), text, err: false }),
                    Err(e) => cx.emit(Request::Error(format!("Couldn't read the log: {e}"))),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// GitHub's merge: the chosen way as one button, the arrow beside it for the others; then
    /// its confirm form (the commit's message, or for a rebase only Confirm).
    pub(super) fn render_merge_action(&self, d: &PrDetail, can: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let label = |how: &str| match how {
            "squash" => "Squash and merge",
            "rebase" => "Rebase and merge",
            _ => "Merge pull request",
        };
        let n = d.commits.len();
        let commits = if n == 1 { "The 1 commit".to_string() } else { format!("The {n} commits") };
        if self.merging {
            let how = self.merge_how;
            let confirm = match how {
                "squash" => "Confirm squash and merge",
                "rebase" => "Confirm rebase and merge",
                _ => "Confirm merge",
            };
            let subject_focused = self.merge_subject.focus_handle(cx).contains_focused(window, cx);
            let field = |label: &'static str, sel: &'static str, child: AnyElement, h: Option<f32>| {
                let input = match h {
                    Some(h) => div().h(px(h)).p(px(8.)).rounded(theme::r_md()).bg(theme::bg_input()).border_1().border_color(theme::border_input()).overflow_hidden().child(child),
                    None => ui::field(child, subject_focused),
                };
                div().flex().flex_col().gap(px(4.)).child(ui::label(label)).child(input.debug_selector(move || sel.into()))
            };
            return div()
                .id("pr-merge-form")
                .debug_selector(|| "pr-merge-form".into())
                .flex()
                .flex_col()
                .gap(px(12.))
                .p(px(12.))
                .when(how == "rebase", |el| el.child(div().text_color(theme::fg_dim()).child(format!("This will rebase your changes and merge them into {}.", d.base_ref_name))))
                .when(how != "rebase", |el| {
                    el.child(field("Commit message", "pr-merge-subject", self.merge_subject.clone().into_any_element(), None))
                        .child(field("Extended description", "pr-merge-body", self.merge_body.clone().into_any_element(), Some(150.)))
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(self.send_button(
                            "pr-merge-confirm",
                            confirm,
                            match how {
                                "squash" => "Squashing and merging…",
                                "rebase" => "Rebasing and merging…",
                                _ => "Merging…",
                            },
                            "merge",
                            Btn::Primary,
                        ).on_click(cx.listener(|v, _, _, cx| v.confirm_merge(cx))))
                        .child(action_button("pr-merge-cancel", "Cancel", Btn::Ghost).on_click(cx.listener(|v, _, _, cx| {
                            v.merging = false;
                            cx.notify();
                        })))
                        .children(self.busy.clone().map(|b| div().text_color(theme::fg_muted()).child(format!("{b}…")))),
                )
                .into_any_element();
        }
        let how = self.merge_how;
        let kind = if can { Btn::Primary } else { Btn::Secondary };
        // Merge when the checks pass, or (while it's on) take that back.
        let auto = d.auto_merge_request.is_some();
        let auto_item = {
            let (title, sub) = if auto { ("Cancel auto-merge", "It won't merge by itself any more.".to_string()) } else { ("Merge when checks pass", format!("Merges by itself (with {}) once the required checks pass.", method_word(how))) };
            div()
                .id("pr-merge-auto")
                .debug_selector(|| "pr-merge-auto".into())
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(12.))
                .py(px(8.))
                .hover(|s| s.bg(theme::ghost_hover()))
                .on_click(cx.listener(move |v, _, _, cx| if auto { v.cancel_auto_merge(cx) } else { v.enable_auto_merge(cx) }))
                .child(div().text_color(theme::fg()).font_weight(FontWeight::MEDIUM).child(title))
                .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(sub))
        };
        let auto_note = d.auto_merge_request.as_ref().map(|a| {
            let by = if a.enabled_by.login.is_empty() { String::new() } else { format!(" by {}", a.enabled_by.login) };
            div()
                .id("pr-auto-note")
                .debug_selector(|| "pr-auto-note".into())
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(8.))
                .pb(px(8.))
                .child(div().text_color(theme::fg_dim()).child(format!("Auto-merge is on{by}: it will {} once the checks pass.", method_word(&a.merge_method.to_lowercase()))))
                .child(self.send_button("pr-auto-cancel", "Cancel auto-merge", "Cancelling…", "auto", Btn::Ghost).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| v.cancel_auto_merge(cx))))
        });
        let menu = self.merge_menu.then(|| {
            let options = self.merge_methods.iter().map(|&m| {
                let (title, sub) = match m {
                    "squash" => ("Squash and merge", format!("{commits} from this branch will be combined into one commit in the base branch.")),
                    "rebase" => ("Rebase and merge", format!("{commits} from this branch will be rebased and added to the base branch.")),
                    _ => ("Create a merge commit", "All commits from this branch will be added to the base branch via a merge commit.".to_string()),
                };
                let sel = format!("pr-merge-how-{m}");
                div()
                    .id(SharedString::from(sel.clone()))
                    .debug_selector(move || sel)
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .hover(|s| s.bg(theme::ghost_hover()))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.merge_how = m;
                        v.merge_menu = false;
                        cx.notify();
                    }))
                    .child(div().flex_none().w(px(14.)).text_color(theme::fg()).child(if m == how { "✓" } else { "" }))
                    .child(div().flex().flex_col().gap(px(2.)).child(div().text_color(theme::fg()).font_weight(FontWeight::MEDIUM).child(title)).child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(sub)))
            });
            deferred(
                anchored().snap_to_window().child(
                    ui::menu()
                        .id("pr-merge-menu")
                        .debug_selector(|| "pr-merge-menu".into())
                        .occlude()
                        .mt(px(4.))
                        .w(px(360.))
                        .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                            v.merge_menu = false;
                            cx.notify();
                        }))
                        .children(options)
                        .child(ui::menu_separator())
                        .child(auto_item),
                ),
            )
            .with_priority(2)
        });
        div()
            .flex()
            .flex_col()
            // As wide as its label, not the whole box.
            .items_start()
            .p(px(12.))
            .children(auto_note)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .rounded(theme::r_md())
                    .overflow_hidden()
                    .when(!can, |d| d.opacity(0.5))
                    .child(
                        ui::button("pr-merge", label(how), None, kind)
                            .debug_selector(|| "pr-merge".into())
                            .rounded_none()
                            .when(can, |d| d.on_click(cx.listener(|v, _, _, cx| v.start_merge(cx)))),
                    )
                    .child(div().w(px(1.)).h_full().bg(theme::bg_editor().opacity(0.4)))
                    .child(
                        ui::button("pr-merge-choose", "", Some("chevron-down"), kind)
                            .debug_selector(|| "pr-merge-choose".into())
                            .rounded_none()
                            .px(px(8.))
                            .tooltip(ui::tooltip("Choose how it merges"))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.merge_menu = !v.merge_menu;
                                cx.notify();
                            })),
                    ),
            )
            .children(menu)
            .into_any_element()
    }

    /// Like GitHub's box above the comment: reviews, each check (a click opens its log in the
    /// browser), whether it can merge, and Merge.
    pub(super) fn render_merge_box(&self, d: &PrDetail, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = |icon: AnyElement, title: String, sub: String, color: Hsla| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .p(px(12.))
                .border_b_1()
                .border_color(theme::border())
                .child(div().flex_none().size(px(24.)).rounded(px(12.)).flex().items_center().justify_center().bg(theme::soft(color)).text_color(color).child(icon))
                .child(div().flex().flex_col().min_w_0().child(div().text_color(theme::fg()).font_weight(FontWeight::MEDIUM).child(title)).when(!sub.is_empty(), |el| el.child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(sub))))
        };
        let text = |s: &'static str| div().font_weight(FontWeight::SEMIBOLD).child(s).into_any_element();
        let mut card = ui::card().id("pr-merge-box").debug_selector(|| "pr-merge-box".into());

        if d.state == "OPEN" {
            // Reviews.
            let (title, sub, color, icon) = match d.review_decision.as_deref() {
                Some("APPROVED") => ("Changes approved", "A reviewer approved these changes.", theme::success(), "✓"),
                Some("CHANGES_REQUESTED") => ("Changes requested", "A reviewer asked for changes before this merges.", theme::danger(), "✗"),
                Some("REVIEW_REQUIRED") => ("Review required", "At least one approving review is required to merge.", theme::warning(), "●"),
                _ => ("No reviews yet", "", theme::fg_muted(), "○"),
            };
            card = card.child(section(text(icon), title.into(), sub.into(), color));

            // Checks, each with where it stands and a link to its run.
            let list = &d.status_check_rollup;
            if !list.is_empty() {
                let count = |s: CheckState| list.iter().filter(|c| c.state() == s).count();
                let (failing, running, queued, passed, skipped) = (count(CheckState::Failing), count(CheckState::Running), count(CheckState::Queued), count(CheckState::Passed), count(CheckState::Skipped));
                let (title, color) = if failing > 0 {
                    ("Some checks were not successful", theme::danger())
                } else if running + queued > 0 {
                    ("Some checks haven't completed yet", theme::warning())
                } else {
                    ("All checks have passed", theme::success())
                };
                let sub = [(failing, "failing"), (running, "in progress"), (queued, "queued"), (passed, "successful"), (skipped, "skipped")]
                    .into_iter()
                    .filter(|(n, _)| *n > 0)
                    .map(|(n, what)| format!("{n} {what}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let icon = if failing > 0 {
                    text("✗")
                } else if running + queued > 0 {
                    crate::pr_panel::spinner("pr-checks-spin", 14.).into_any_element()
                } else {
                    text("✓")
                };
                card = card.child(section(icon, title.into(), format!("{sub} {}", if list.len() == 1 { "check" } else { "checks" }), color));
                let mut sorted: Vec<&gh::Check> = list.iter().collect();
                sorted.sort_by_key(|c| c.state());
                let me = cx.entity().downgrade();
                let rerun = (failing > 0 && sorted.iter().any(|c| c.state() == CheckState::Failing && c.run_ids().is_some())).then(|| {
                    div().flex().justify_end().pr(px(4.)).pb(px(2.)).child(
                        self.send_button("pr-rerun", "Re-run failed jobs", "Re-running…", "rerun", Btn::Ghost)
                            .h(theme::row_h())
                            .px(px(8.))
                            .tooltip(ui::tooltip("Run the jobs that failed again (once the run has finished)"))
                            .on_click(cx.listener(|v, _, _, cx| v.rerun_failed(cx))),
                    )
                });
                card = card.child(div().id("pr-checks").flex().flex_col().max_h(px(260.)).overflow_y_scrollbar().p(px(4.)).border_b_1().border_color(theme::border()).bg(theme::bg_card_head()).children(rerun).children(sorted.into_iter().enumerate().map(|(i, c)| {
                    // A failed run's row shows its log here; the others open their page.
                    let log: Option<Rc<dyn Fn(&mut Window, &mut App)>> = (c.state() == CheckState::Failing && c.run_ids().is_some()).then(|| {
                        let (me, c) = (me.clone(), c.clone());
                        Rc::new(move |_: &mut Window, cx: &mut App| {
                            me.update(cx, |v, cx| v.show_check_log(c.clone(), cx)).ok();
                        }) as Rc<dyn Fn(&mut Window, &mut App)>
                    });
                    check_row(i, c, log)
                })));
            }

            // Whether it merges.
            let (title, sub, color, icon) = if d.is_draft || d.merge_state_status == "DRAFT" {
                ("This pull request is still a work in progress", "Draft pull requests can't be merged.", theme::fg_muted(), "◌")
            } else if d.mergeable == "CONFLICTING" || d.merge_state_status == "DIRTY" {
                ("This branch has conflicts that must be resolved", "Resolve them on GitHub or here, then push.", theme::danger(), "!")
            } else if d.mergeable == "UNKNOWN" || d.merge_state_status == "UNKNOWN" {
                ("Checking for the ability to merge automatically…", "", theme::fg_muted(), "…")
            } else {
                match d.merge_state_status.as_str() {
                    "BLOCKED" => ("Merging is blocked", "The base branch's rules aren't met yet (reviews or checks).", theme::danger(), "✗"),
                    "BEHIND" => ("This branch is out-of-date with the base branch", "Bring in the latest changes from the base branch first.", theme::warning(), "!"),
                    "UNSTABLE" => ("Ready to merge, though not every check passed", "This branch has no conflicts with the base branch.", theme::warning(), "✓"),
                    _ => ("Ready to merge", "This branch has no conflicts with the base branch.", theme::success(), "✓"),
                }
            };
            let can = !(d.is_draft || d.mergeable == "CONFLICTING" || d.merge_state_status == "DIRTY");
            card = card.child(section(text(icon), title.into(), sub.into(), color).id("pr-merge-state").debug_selector(|| "pr-merge-state".into())).child(self.render_merge_action(d, can, window, cx));
        } else {
            let (title, sub, color) = if d.state == "MERGED" {
                ("Pull request successfully merged and closed", format!("{} is in {}.", d.head_ref_name, d.base_ref_name), crate::pr_panel::merged())
            } else {
                ("Closed with unmerged commits", format!("{} wasn't merged into {}.", d.head_ref_name, d.base_ref_name), theme::danger())
            };
            card = card.when(d.state == "MERGED", |c| c.bg(theme::soft(color))).child(section(ui::small_icon("pull-request", color).into_any_element(), title.into(), sub, color).id("pr-merge-state").debug_selector(|| "pr-merge-state".into()));
        }
        card
    }
}

/// How a merge method reads in a sentence ("squash and merge").
fn method_word(how: &str) -> &'static str {
    match how {
        "squash" => "squash and merge",
        "rebase" => "rebase and merge",
        _ => "merge",
    }
}
