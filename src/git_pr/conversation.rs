//! Conversation: the description, comments, reviews, threads and the box to comment.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

impl PrView {
    pub fn start_edit(&mut self, target: Editable, text: String, cx: &mut Context<Self>) {
        self.edit_input.update(cx, |e, cx| e.set_text(&text, cx));
        self.edit_preview.update(cx, |p, cx| {
            p.previewing = false;
            cx.notify();
        });
        self.editing = Some(target);
        self.refresh_notes(cx);
    }

    pub(super) fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        self.edit_input.update(cx, |e, cx| e.set_text("", cx));
        self.refresh_notes(cx);
    }

    /// Update comment: the edited text, on GitHub.
    pub fn save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.editing.clone() else { return };
        let (n, body) = (self.number, self.edit_input.read(cx).text());
        if body.trim().is_empty() && target != Editable::Body {
            return cx.emit(Request::Error("A comment can't be empty (delete it instead)".into()));
        }
        self.busy_target = Some("edit".into());
        self.act("Edit", move |root| gh::edit(root, n, &target, &body), |v, cx| v.cancel_edit(cx), cx);
    }

    pub(super) fn ask_delete(&mut self, target: Editable, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: "Delete this comment?".into(),
            detail: "On GitHub, for everyone. It can't be undone.".into(),
            buttons: vec!["Delete".into()],
            danger: true,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |_, _, cx| {
                let t = target.clone();
                me.update(cx, |v, cx| {
                    if v.busy.is_none() {
                        v.busy_target = Some(format!("delete:{t:?}"));
                    }
                    v.act("Delete", move |root| gh::delete(root, &t), |_, _| {}, cx)
                })
                .ok();
            }),
        }));
    }

    /// Resolves the thread (or opens it again).
    /// Shown so at once (a resolved thread folds, an unresolved one stays open); undone if
    /// GitHub refuses.
    pub(super) fn set_resolved(&mut self, thread: String, resolved: bool, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if resolved {
            self.open_threads.remove(&thread);
        }
        self.resolve_override.insert(thread.clone(), resolved);
        self.busy_target = Some(thread.clone());
        self.refresh_notes(cx);
        let id = thread.clone();
        self.act_full(
            if resolved { "Resolve" } else { "Unresolve" },
            move |root| gh::resolve(root, &thread, resolved),
            |_, _| {},
            move |v, cx| {
                v.resolve_override.remove(&id);
                v.refresh_notes(cx);
            },
            cx,
        );
    }

    pub(super) fn toggle_thread(&mut self, thread: String, cx: &mut Context<Self>) {
        if !self.open_threads.remove(&thread) {
            self.open_threads.insert(thread);
        }
        self.refresh_notes(cx);
    }

    /// Edit, and Delete, for what's yours.
    pub(super) fn tools(&self, target: Editable, text: String, delete: bool, cx: &mut Context<Self>) -> AnyElement {
        let key = match &target {
            Editable::Body => "body".to_string(),
            Editable::Comment(id) | Editable::Review(id) => id.clone(),
            Editable::Line(n) => n.to_string(),
        };
        let t2 = target.clone();
        div()
            .flex()
            .flex_none()
            .gap(px(2.))
            .child(text_link(format!("pr-edit-{key}"), "Edit", theme::fg_dim()).on_click(cx.listener(move |v, _, _, cx| v.start_edit(target.clone(), text.clone(), cx))))
            .when(delete, |d| {
                let deleting = self.sending(&format!("delete:{t2:?}"));
                d.child(text_link(format!("pr-delete-{key}"), if deleting { "Deleting…" } else { "Delete" }, theme::danger()).on_click(cx.listener(move |v, _, _, cx| v.ask_delete(t2.clone(), cx))))
            })
            .into_any_element()
    }

    /// The box editing a comment: Write and Preview, Cancel and Update comment.
    pub(super) fn edit_box(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .child(self.edit_preview.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().text_size(theme::text_sm()).text_color(theme::fg_muted()).children(self.busy.clone().map(|b| format!("{b}…"))))
                    .child(action_button("pr-edit-cancel", "Cancel", Btn::Ghost).on_click(cx.listener(|v, _, _, cx| v.cancel_edit(cx))))
                    .child(self.send_button("pr-edit-save", "Update comment", "Updating…", "edit", Btn::Secondary).on_click(cx.listener(|v, _, _, cx| v.save_edit(cx)))),
            )
            .into_any_element()
    }

    /// One comment on a line, in a thread: who, its text (or its edit box), Edit and Delete if yours.
    pub(super) fn line_comment_el(&self, l: &LineComment, md: Option<Rc<Markdown>>, cx: &mut Context<Self>) -> AnyElement {
        let root = self.repo.read(cx).root.clone();
        let target = Editable::Line(l.id);
        let editing = self.editing.as_ref() == Some(&target);
        let tools = (self.mine(&l.user.login) && !editing && l.id != 0).then(|| self.tools(target, l.body.clone(), true, cx));
        let when = crate::pr_panel::github_time(&l.created_at).map(crate::util::relative_time).unwrap_or_default();
        let range = l.start_line.filter(|s| Some(*s) < l.line).map(|s| lines_label(Some(s as usize), l.line.unwrap_or(0) as usize));
        let opener: crate::preview::Opener = Rc::new(|path, _, _, _| {
            let _ = std::process::Command::new("open").arg(path).spawn();
        });
        div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(theme::h_bar())
                    .px(px(12.))
                    .bg(theme::bg_card_head())
                    .child(div().text_color(theme::fg()).font_weight(FontWeight::MEDIUM).child(l.user.login.clone()))
                    .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(when))
                    .when(l.pending, |d| d.child(ui::pill("Pending", theme::warning()).debug_selector(|| "pr-comment-pending".into())))
                    .when_some(range, |d, r| d.child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("on {r}"))))
                    .child(div().flex_1())
                    .children(tools),
            )
            .child(div().p(px(12.)).text_size(theme::text_lg()).child(if editing { self.edit_box(cx) } else { md.map(|m| self.md_el(&root, &m, opener)).unwrap_or_else(|| div().into_any_element()) }))
            .children(if editing { None } else { self.suggestion_buttons(l, cx) })
            .into_any_element()
    }

    /// Resolve conversation / Unresolve conversation.
    pub(super) fn resolve_button(&self, t: &gh::Thread, cx: &mut Context<Self>) -> AnyElement {
        let (id, resolved) = (t.id.clone(), t.resolved);
        let sel = format!("pr-resolve-{}", t.root);
        let sending = self.sending(&t.id);
        ui::button(SharedString::from(sel.clone()), "", None, Btn::Ghost)
            .debug_selector(move || sel)
            .h(theme::row_h())
            .px(px(8.))
            .when(sending, |d| d.opacity(0.6))
            .child(match (sending, resolved) {
                // Already shown the other way: this says what's being sent.
                (true, true) => "Resolving…",
                (true, false) => "Unresolving…",
                (false, true) => "Unresolve conversation",
                (false, false) => "Resolve conversation",
            })
            .on_click(cx.listener(move |v, _, _, cx| v.set_resolved(id.clone(), !resolved, cx)))
            .into_any_element()
    }

    /// A resolved thread folded to one line: open it to read it.
    pub(super) fn folded_thread(&self, t: &gh::Thread, label: String, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = t.id.clone();
        let sel = format!("pr-thread-toggle-{}", t.root);
        div()
            .id(SharedString::from(sel.clone()))
            .debug_selector(move || sel)
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .h(theme::h_bar())
            .bg(theme::bg_card_head())
            .hover(|s| s.bg(theme::ghost_hover()))
            .on_click(cx.listener(move |v, _, _, cx| v.toggle_thread(id.clone(), cx)))
            .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(12.)))
            .child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg_dim()).child(label))
            .child(ui::pill("Resolved", crate::pr_panel::merged()))
            .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::accent_text()).child(if open { "Hide" } else { "Show resolved" }))
            .into_any_element()
    }

    /// Commits pushed one after another: "who added N commits, when", then a row each (a
    /// click shows what it changed).
    pub(super) fn commit_group(&self, commits: Vec<(String, String, String, String)>, cx: &mut Context<Self>) -> AnyElement {
        let who = commits.first().map(|c| c.3.clone()).unwrap_or_default();
        let when = commits.last().and_then(|c| crate::pr_panel::github_time(&c.0)).map(crate::util::relative_time).unwrap_or_default();
        let n = commits.len();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(theme::h_bar())
                    .child(timeline_dot(ui::small_icon("git", theme::fg_muted()).into_any_element()))
                    .child(div().flex_none().text_color(theme::fg()).child(who))
                    .child(div().flex_none().text_color(theme::fg_dim()).child(format!("added {n} {}", if n == 1 { "commit" } else { "commits" })))
                    .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(when)),
            )
            .children(commits.into_iter().map(|(_, sha, headline, _)| {
                let short = sha.get(..7).unwrap_or(&sha).to_string();
                let sel = format!("pr-timeline-commit-{short}");
                div()
                    .id(SharedString::from(sel.clone()))
                    .debug_selector(move || sel)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(24.))
                    .pr(px(8.))
                    .h(theme::row_h())
                    .rounded(theme::r_sm())
                    .hover(|s| s.bg(theme::ghost_hover()))
                    .tooltip(ui::tooltip("Show what this commit changed"))
                    .on_click(cx.listener(move |v, _, _, cx| v.pick_commit(Some(sha.clone()), cx)))
                    .child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg_dim()).child(headline))
                    .child(ui::link(SharedString::from(format!("pr-timeline-hash-{short}")), short).font_family(theme::mono_font()).text_size(theme::text_sm()))
            }))
            .into_any_element()
    }

    /// A thread of comments on lines, in the conversation: where, the code, the comments, and
    /// Resolve (a resolved one folded until opened).
    pub(super) fn conversation_thread(&self, root_ix: usize, lines: &[LineComment], cx: &mut Context<Self>) -> AnyElement {
        let first = self.first_line_md();
        let root = &lines[root_ix];
        let label = format!("{} {}", root.path, lines_label(root.start_line.map(|s| s as usize), root.line.or(root.original_line).unwrap_or(0) as usize));
        let thread = self.thread_of(root);
        let resolved = thread.as_ref().is_some_and(|t| t.resolved);
        let open = !resolved || thread.as_ref().is_some_and(|t| self.open_threads.contains(&t.id));
        let mut el = ui::card();
        el = match (&thread, resolved) {
            (Some(t), true) => el.child(self.folded_thread(t, label, open, cx)),
            _ => el.child(div().px(px(12.)).h(theme::h_bar()).flex().items_center().bg(theme::bg_card_head()).font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::fg_dim()).child(label)),
        };
        if open {
            el = el.children(hunk_excerpt(root));
            for (i, l) in lines.iter().enumerate().filter(|(i, l)| *i == root_ix || l.in_reply_to_id == Some(root.id)) {
                el = el.child(self.line_comment_el(l, self.md.get(first + i).cloned(), cx));
            }
            if let Some(t) = &thread {
                el = el.child(div().flex().px(px(12.)).py(px(8.)).child(self.resolve_button(t, cx)));
            }
        }
        el.into_any_element()
    }

    /// Markdown on the page, its text selectable: in reading order by where it is in `md`.
    pub(super) fn md_el(&self, root: &Path, md: &Rc<Markdown>, opener: crate::preview::Opener) -> AnyElement {
        let at = self.md.iter().position(|m| Rc::ptr_eq(m, md)).unwrap_or(self.md.len() + 1) as u64;
        div().debug_selector(move || format!("pr-md-{at}")).child(md.render_selectable(root, &self.images, opener, &self.sel, at * 1_000_000)).into_any_element()
    }

    /// Who did what, when: a card with its Markdown.
    /// `target`: what Edit changes (and the card shows its edit box while it's edited).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn card(&self, root: &Path, who: String, did: String, when: String, excerpt: Option<Div>, body: Option<Rc<Markdown>>, edit: Option<(Editable, String, bool)>, extra: Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        let verdict = if did.starts_with("approved") {
            Some(theme::success())
        } else if did.starts_with("requested changes") {
            Some(theme::warning())
        } else if did == "reviewed" {
            Some(theme::fg_dim())
        } else {
            None
        };
        let editing = edit.as_ref().is_some_and(|(t, _, _)| self.editing.as_ref() == Some(t));
        let tools = edit.filter(|_| !editing && self.mine(&who)).map(|(t, text, del)| self.tools(t, text, del, cx));
        let opener: crate::preview::Opener = Rc::new(|path, _, _, _| {
            let _ = std::process::Command::new("open").arg(path).spawn();
        });
        ui::card()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .px(px(12.))
                    .h(theme::h_bar())
                    .bg(theme::bg_card_head())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().text_color(theme::fg()).font_weight(FontWeight::MEDIUM).child(who))
                    .child(match verdict {
                        Some(c) => ui::pill(did, c).into_any_element(),
                        None => div().text_color(theme::fg_muted()).child(did).into_any_element(),
                    })
                    .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(when))
                    .child(div().flex_1())
                    .children(tools),
            )
            .children(excerpt)
            .when(editing, |d| d.child(self.edit_box(cx)))
            .when_some(body.filter(|_| !editing), |d, md| d.child(div().p(px(12.)).text_size(theme::text_lg()).child(self.md_el(root, &md, opener))))
            .when(!extra.is_empty(), |d| d.child(div().flex().flex_col().gap(px(12.)).p(px(12.)).children(extra)))
    }

    pub(super) fn render_conversation(&self, root: &Path, d: &PrDetail, lines: &[LineComment], window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let md = |ix: usize| self.md.get(ix).cloned();
        enum Item {
            Comment(usize),
            Review(usize),
            /// A thread of comments on lines that no review shows.
            Thread(usize),
            Commit(String, String, String),
            ForcePush(usize),
        }
        // Comments, reviews (with their threads), lone threads and commits, oldest first; a review
        // not yet sent ("~" sorts after any date) last.
        let mut items: Vec<(String, Item)> = d.comments.iter().enumerate().map(|(i, c)| (c.created_at.clone(), Item::Comment(i))).collect();
        let n_comments = d.comments.len();
        let review_ids: HashSet<u64> = d.reviews.iter().map(|r| r.database_id).filter(|id| *id != 0).collect();
        let roots_of = |id: u64| lines.iter().enumerate().filter(move |(_, l)| l.in_reply_to_id.is_none() && l.pull_request_review_id == Some(id)).map(|(i, _)| i).collect::<Vec<_>>();
        items.extend(d.reviews.iter().enumerate().filter(|(_, r)| !(r.state == "COMMENTED" && r.body.trim().is_empty() && (r.database_id == 0 || roots_of(r.database_id).is_empty()))).map(|(i, r)| (if r.submitted_at.is_empty() { "~".to_string() } else { r.submitted_at.clone() }, Item::Review(i))));
        items.extend(lines.iter().enumerate().filter(|(_, l)| l.in_reply_to_id.is_none() && !l.pull_request_review_id.is_some_and(|id| review_ids.contains(&id))).map(|(i, l)| (l.created_at.clone(), Item::Thread(i))));
        items.extend(d.commits.iter().map(|c| (c.committed_date.clone(), Item::Commit(c.oid.clone(), c.message_headline.clone(), c.authors.first().map(|a| a.login.clone()).unwrap_or_default()))));
        items.extend(d.force_pushes.iter().enumerate().map(|(i, f)| (f.at.clone(), Item::ForcePush(i))));
        items.sort_by(|a, b| a.0.cmp(&b.0));
        let ago = |when: &str| crate::pr_panel::github_time(when).map(crate::util::relative_time).unwrap_or_default();
        let description = md(0).filter(|_| !d.body.trim().is_empty()).or_else(|| Some(Rc::new(Markdown::parse_doc("*No description provided.*"))));
        let mut timeline: Vec<AnyElement> = Vec::new();
        // Commits one after another make one group: "who added N commits", like GitHub.
        let mut group: Vec<(String, String, String, String)> = Vec::new();
        let mut items = items.into_iter().peekable();
        while let Some((when, item)) = items.next() {
            if let Item::Commit(sha, headline, who) = item {
                group.push((when, sha, headline, who));
                if matches!(items.peek(), Some((_, Item::Commit(..)))) {
                    continue;
                }
                let commits = std::mem::take(&mut group);
                timeline.push(self.commit_group(commits, cx));
                continue;
            }
            timeline.push(match item {
                Item::Comment(i) => {
                    let c = &d.comments[i];
                    self.card(root, c.author.login.clone(), "commented".into(), ago(&when), None, md(1 + i), Some((Editable::Comment(c.id.clone()), c.body.clone(), true)), Vec::new(), cx).into_any_element()
                }
                Item::Review(i) => {
                    let r = &d.reviews[i];
                    let did = match r.state.as_str() {
                        "APPROVED" => "approved these changes",
                        "CHANGES_REQUESTED" => "requested changes",
                        "DISMISSED" => "had a review dismissed",
                        "PENDING" => "started a review, not sent yet",
                        _ => "reviewed",
                    };
                    let threads: Vec<AnyElement> = if r.database_id == 0 { Vec::new() } else { roots_of(r.database_id).into_iter().map(|ix| self.conversation_thread(ix, lines, cx)).collect() };
                    let body = md(1 + n_comments + i).filter(|_| !r.body.trim().is_empty());
                    let edit = (!r.body.trim().is_empty() && !r.id.is_empty()).then(|| (Editable::Review(r.id.clone()), r.body.clone(), false));
                    self.card(root, r.author.login.clone(), did.into(), ago(&when), None, body, edit, threads, cx).into_any_element()
                }
                Item::Thread(ix) => self.conversation_thread(ix, lines, cx),
                Item::Commit(..) => unreachable!(),
                Item::ForcePush(i) => {
                    let f = &d.force_pushes[i];
                    let sel = format!("pr-force-push-{i}");
                    let open = |id: String, text: String| {
                        let (before, after) = (f.before.clone(), f.after.clone());
                        let short = |s: &str| s.get(..7).unwrap_or(s).to_string();
                        ui::link(SharedString::from(id), short(&text)).font_family(theme::mono_font()).text_size(theme::text_sm()).tooltip(ui::tooltip("Show what this push changed")).on_click(cx.listener(move |v, _, _, cx| {
                            v.show_between(format!("what changed from {} to {}", short(&before), short(&after)), before.clone(), Some(after.clone()), cx)
                        }))
                    };
                    div()
                        .debug_selector(move || sel)
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(theme::h_bar())
                        .child(timeline_dot(ui::small_icon("arrow-up", theme::fg_muted()).into_any_element()))
                        .child(div().flex_none().text_color(theme::fg()).child(f.actor.clone()))
                        .child(div().flex_none().text_color(theme::fg_dim()).child(format!("force-pushed the {} branch from", d.head_ref_name)))
                        .child(open(format!("pr-force-before-{i}"), f.before.clone()))
                        .child(div().flex_none().text_color(theme::fg_dim()).child("to"))
                        .child(open(format!("pr-force-after-{i}"), f.after.clone()))
                        .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(ago(&f.at)))
                .into_any_element()
                }
            });
        }
        let busy = self.busy.clone();
        div()
            .id("pr-conversation")
            .debug_selector(|| "pr-conversation".into())
            .size_full()
            .overflow_y_scrollbar()
            // Centred, up to a readable width; a narrow pane uses all of it, and the sidebar
            // drops under the conversation when there's no room beside it.
            .flex()
            .flex_col()
            .items_center()
            .child(
                div().flex().flex_wrap().justify_center().items_start().w_full().max_w(px(1100.)).p(px(16.)).gap(px(16.))
                    .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .flex_1()
                    .min_w(px(480.))
                    .max_w(px(820.))
                    .child(self.card(root, d.author.login.clone(), "opened it".into(), String::new(), None, description, Some((Editable::Body, d.body.clone(), false)), Vec::new(), cx))
                    .children(timeline)
                    .child(self.render_merge_box(d, window, cx))
                    // Add a comment: written beside its preview.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .pt(px(8.))
                            .child(div().text_color(theme::fg_bright()).font_weight(FontWeight::SEMIBOLD).text_size(theme::text_lg()).child("Add a comment"))
                            .child(self.comment_preview.clone())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(self.render_replies(replies::Target::Comment, cx))
                                    .child(div().flex_1().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(busy.map(|b| format!("{b}…")).unwrap_or_else(|| "⌘Enter to send".into())))
                                    .when(!self.comment_input.read(cx).text().is_empty(), |d| d.child(action_button("pr-comment-cancel", "Cancel", Btn::Ghost).on_click(cx.listener(|v, _, _, cx| v.comment_input.update(cx, |e, cx| e.set_text("", cx))))))
                                    .when(d.state != "MERGED", |el| {
                                        let typed = !self.comment_input.read(cx).text().trim().is_empty();
                                        let (label, color) = match (d.state == "CLOSED", typed) {
                                            (true, false) => ("Reopen pull request", theme::success()),
                                            (true, true) => ("Reopen with comment", theme::success()),
                                            (false, false) => ("Close pull request", theme::danger()),
                                            (false, true) => ("Close with comment", theme::danger()),
                                        };
                                        el.child(
                                            self.send_button("pr-close", label, if d.state == "CLOSED" { "Reopening…" } else { "Closing…" }, "close", Btn::Secondary)
                                                .text_color(color)
                                                .tooltip(ui::tooltip("On GitHub (the comment in the box goes first)"))
                                                .on_click(cx.listener(|v, _, _, cx| v.close_or_reopen(cx))),
                                        )
                                    })
                                    .child(self.send_button("pr-comment-post", "Comment", "Commenting…", "comment", Btn::Secondary).on_click(cx.listener(|v, _, _, cx| v.post_comment(cx)))),
                            ),
                    ),
                    )
                    .child(self.render_sidebar(d, cx)),
            )
    }
}

/// "line 4", or "lines 3 to 7".
pub(super) fn lines_label(start: Option<usize>, line: usize) -> String {
    match start.filter(|s| *s < line) {
        Some(s) => format!("lines {s} to {line}"),
        None => format!("line {line}"),
    }
}

/// The lines a comment is about, from the end of its diff hunk (as GitHub shows them over it).
pub(super) fn hunk_excerpt(l: &LineComment) -> Option<Div> {
    let n = match (l.start_line, l.line.or(l.original_line)) {
        (Some(s), Some(e)) if s < e => (e - s + 1) as usize,
        _ => 4,
    };
    // Each line with its old and new numbers, counted from the hunk's header.
    let (mut old, mut new) = (0usize, 0usize);
    let mut lines: Vec<(Option<usize>, Option<usize>, &str)> = Vec::new();
    for t in l.diff_hunk.lines() {
        if let Some(h) = t.strip_prefix("@@ ") {
            let mut it = h.split_whitespace();
            let start = |s: Option<&str>, p: char| s.and_then(|s| s.strip_prefix(p)).and_then(|s| s.split(',').next()).and_then(|s| s.parse::<usize>().ok()).unwrap_or(1);
            old = start(it.next(), '-');
            new = start(it.next(), '+');
            continue;
        }
        match t.chars().next() {
            Some('+') => {
                lines.push((None, Some(new), t));
                new += 1;
            }
            Some('-') => {
                lines.push((Some(old), None, t));
                old += 1;
            }
            _ => {
                lines.push((Some(old), Some(new), t));
                old += 1;
                new += 1;
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    let shown = &lines[lines.len().saturating_sub(n.min(40))..];
    let num = |n: Option<usize>| div().flex_none().w(px(40.)).pr(px(8.)).flex().justify_end().text_color(theme::line_number()).child(n.map(|n| n.to_string()).unwrap_or_default());
    Some(
        div()
            .flex()
            .flex_col()
            .py(px(4.))
            .bg(theme::bg_side())
            .border_b_1()
            .border_color(theme::border())
            .font_family(theme::mono_font())
            .text_size(theme::text_md())
            .children(shown.iter().map(|(o, nw, t)| {
                let (bg, sign) = match t.chars().next() {
                    Some('+') => (Some(theme::diff_ins_line()), "+"),
                    Some('-') => (Some(theme::diff_del_line()), "-"),
                    _ => (None, " "),
                };
                let text = t.get(1..).unwrap_or("").replace('\t', "    ");
                div()
                    .flex()
                    .h(theme::row_h())
                    .items_center()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_color(theme::fg())
                    .when_some(bg, |d, c| d.bg(c))
                    .child(num(*o))
                    .child(num(*nw))
                    .child(div().flex_none().w(px(18.)).text_color(theme::fg_muted()).child(sign))
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().child(text))
            })),
    )
}

/// A timeline event's mark: its icon, in a column of its own.
pub(super) fn timeline_dot(icon: AnyElement) -> Div {
    div().flex_none().w(px(14.)).flex().items_center().justify_center().child(icon)
}

/// A small text button (Edit, Delete).
pub(super) fn text_link(id: String, label: &'static str, color: Hsla) -> Stateful<Div> {
    ui::button(SharedString::from(id.clone()), label, None, Btn::Ghost).debug_selector(move || id).h(theme::row_h()).px(px(8.)).text_color(color)
}

/// One check: where it stands, its name, and (a click) its run on GitHub.
/// A click on a failed check shows what failed (`log`); the other checks open their page.
pub(super) fn check_row(i: usize, c: &gh::Check, log: Option<Rc<dyn Fn(&mut Window, &mut App)>>) -> impl IntoElement {
    let state = c.state();
    let (word, color) = match state {
        CheckState::Failing => ("Failing", theme::danger()),
        CheckState::Running => ("In progress", theme::warning()),
        CheckState::Queued => ("Queued", theme::warning()),
        CheckState::Passed => ("Successful", theme::success()),
        CheckState::Skipped => ("Skipped", theme::fg_muted()),
    };
    let icon: AnyElement = match state {
        CheckState::Running => crate::pr_panel::spinner(("pr-check-spin", i), 14.).into_any_element(),
        CheckState::Failing => div().text_color(color).font_weight(FontWeight::SEMIBOLD).child("✗").into_any_element(),
        CheckState::Passed => div().text_color(color).font_weight(FontWeight::SEMIBOLD).child("✓").into_any_element(),
        CheckState::Queued => div().text_color(color).child("●").into_any_element(),
        CheckState::Skipped => div().text_color(color).child("⊘").into_any_element(),
    };
    let name = c.name();
    let url = c.url().map(String::from);
    let sel = format!("pr-check-{name}");
    let detail = if c.description.is_empty() { word.to_string() } else { format!("{word} · {}", c.description) };
    div()
        .id(("pr-check", i))
        .debug_selector(move || sel)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .h(theme::row_h())
        .rounded(theme::r_sm())
        .when(url.is_some() || log.is_some(), |d| d.hover(|s| s.bg(theme::ghost_hover())))
        .when(log.is_none(), |d| d.when_some(url.clone(), |d, u| d.tooltip(ui::tooltip_text(format!("Open in the browser: {u}"))).on_click(move |_, _, _| open_url(&u))))
        .when_some(log.clone(), |d, f| d.tooltip(ui::tooltip("Show what failed in the Output panel")).on_click(move |_, window, cx| f(window, cx)))
        .child(div().flex_none().w(px(14.)).flex().justify_center().child(icon))
        .child(div().flex_none().max_w(relative(0.55)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(name))
        .child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(detail))
        .when(url.is_some() && log.is_none(), |d| d.child(div().flex_none().text_size(theme::text_sm()).text_color(theme::accent_text()).child("Details ↗")))
        .when(log.is_some(), |d| d.child(div().flex_none().text_size(theme::text_sm()).text_color(theme::accent_text()).child("Log")))
        // The row shows the log; the page is a link of its own.
        .when_some(url.clone().filter(|_| log.is_some()), |d, u| {
            d.child(ui::link(("pr-check-page", i), "Details ↗").text_size(theme::text_sm()).on_click(move |_, _, cx| {
                cx.stop_propagation();
                open_url(&u);
            }))
        })
}
