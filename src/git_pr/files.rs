//! Commits and Files changed: the commit list, the file tree with its check boxes, the diff with its line comments.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::conversation::lines_label;
use super::*;

impl PrView {
    pub(super) fn render_commits(&self, d: &PrDetail, cx: &mut Context<Self>) -> impl IntoElement {
        let picked = self.commit.clone();
        div()
            .id("pr-commits")
            .debug_selector(|| "pr-commits".into())
            .size_full()
            .overflow_y_scrollbar()
            .p(px(8.))
            .when(d.commits.is_empty(), |el| el.child(ui::empty_state("git", "No commits", "GitHub lists none for this pull request. Reload to read it again.")))
            .children(d.commits.iter().enumerate().map(|(i, c)| {
                let sha = c.oid.clone();
                let on = picked.as_deref() == Some(&sha) || (picked.is_none() && i == self.commit_cursor);
                let short = sha.get(..7).unwrap_or(&sha).to_string();
                let who = c.authors.first().map(|a| a.login.clone()).unwrap_or_default();
                let when = crate::pr_panel::github_time(&c.committed_date).map(crate::util::relative_time).unwrap_or_default();
                ui::row(SharedString::from(format!("pr-commit-{short}")), on, false)
                    .debug_selector({
                        let short = short.clone();
                        move || format!("pr-commit-{short}")
                    })
                    .h(theme::row_h() + px(6.))
                    .gap(px(8.))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.commit_cursor = i;
                        let sha = sha.clone();
                        let again = v.commit.as_deref() == Some(&sha);
                        v.pick_commit((!again).then_some(sha), cx);
                    }))
                    .child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(c.message_headline.clone()))
                    .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{who} · {when}")))
                    .child(ui::link(SharedString::from(format!("pr-commit-hash-{short}")), short).font_family(theme::mono_font()).text_size(theme::text_sm()))
            }))
    }

    /// The files whose path holds `q` (any case), by index; kept until the text or files change.
    pub(super) fn matching(&mut self, q: &str) -> Option<Rc<Vec<usize>>> {
        let Some(Ok(f)) = self.shown_files() else { return None };
        let key = (q.to_string(), f.list.as_ptr() as usize, f.list.len());
        if let Some((t, ptr, len, m)) = &self.matches
            && (t, ptr, len) == (&key.0, &key.1, &key.2)
        {
            return Some(m.clone());
        }
        let q = q.to_lowercase();
        let m: Rc<Vec<usize>> = Rc::new(f.list.iter().enumerate().filter(|(_, c)| c.path.to_lowercase().contains(&q)).map(|(i, _)| i).collect());
        self.matches = Some((key.0, key.1, key.2, m.clone()));
        Some(m)
    }

    /// Files changed, beside the diff: a tree (folders first) or, filtered, the matching files.
    pub(super) fn render_tree(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let q = self.filter.read(cx).text();
        let filter_focused = self.filter.focus_handle(cx).contains_focused(window, cx);
        let matched = if q.trim().is_empty() { None } else { self.matching(q.trim()) };
        let scope = if self.in_commit() { self.commit_label() } else { None };
        let since = self.last_reviewed().filter(|_| !self.in_commit() && self.between.is_none());
        let between = self.between.as_ref().filter(|_| !self.in_commit()).map(|b| b.label.clone());
        let (me, folded) = (cx.entity().downgrade(), ui::is_folded("pr.files"));
        let (count, body): (usize, Option<AnyElement>) = match self.shown_files() {
            None => (0, Some(div().px(px(12.)).py(px(8.)).text_color(theme::fg_muted()).child("Bringing its commits here…").into_any_element())),
            Some(Err(e)) => (0, Some(div().px(px(12.)).py(px(8.)).text_color(theme::danger()).child(e.clone()).into_any_element())),
            Some(Ok(f)) => (matched.as_ref().map_or(f.rows.len(), |m| m.len()), None),
        };
        let files_n = match self.shown_files() {
            Some(Ok(f)) => f.list.len(),
            _ => 0,
        };
        let body = body.unwrap_or_else(|| {
            let matched = matched.clone();
            crate::ui::scrolled(uniform_list(
                "pr-tree",
                count,
                cx.processor(move |v: &mut Self, range: std::ops::Range<usize>, window, cx| {
                    let Some(Ok(f)) = v.shown_files() else { return Vec::new() };
                    let (current, at_folder, focused) = (v.file.clone(), v.at_folder.clone().filter(|_| matched.is_none()), v.focus.is_focused(window));
                    // Check boxes are for the whole pull request, not for one commit.
                    let checks = v.ticking();
                    range
                        .map(|i| {
                            let row = match &matched {
                                Some(m) => FileRow::File { ix: m[i], depth: 0 },
                                None => f.rows[i].clone(),
                            };
                            match row {
                                FileRow::Folder { key, label, depth, open } => {
                                    let k = key.clone();
                                    ui::row(SharedString::from(format!("pr-dir-{key}")), at_folder.as_ref() == Some(&key), focused)
                                        .debug_selector(move || format!("pr-dir-{key}"))
                                        .gap(px(4.))
                                        .pl(px(8. + depth as f32 * INDENT))
                                        .whitespace_nowrap()
                                        .w_full()
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            v.at_folder = Some(k.clone());
                                            v.toggle_folder(&k, cx)
                                        }))
                                        .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(12.)))
                                        .child(ui::folder_icon(&label, open).size(px(14.)).flex_none())
                                        .child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(theme::fg()).child(label))
                                        .into_any_element()
                                }
                                FileRow::File { ix, depth } => {
                                    let c = &f.list[ix];
                                    let on = at_folder.is_none() && current.as_deref() == Some(c.path.as_str());
                                    let notes = v.comments_on(&c.path);
                                    let color = ui::status_color(c.status);
                                    let sel = format!("pr-file-{}", c.path);
                                    let flat = matched.is_some();
                                    let dim = c.status == FileStatus::Deleted || (checks && v.reviewed.contains(&c.path));
                                    let deleted = c.status == FileStatus::Deleted;
                                    let (reviewed, path) = (v.reviewed.contains(&c.path), c.path.clone());
                                    ui::row(SharedString::from(sel.clone()), on, focused)
                                        .debug_selector(move || sel)
                                        .w_full()
                                        .pl(px(8. + depth as f32 * INDENT + if flat || checks { 0. } else { 16. }))
                                        .whitespace_nowrap()
                                        .tooltip(ui::tooltip_text(c.path.clone()))
                                        .on_click(cx.listener(move |v, _, _, cx| v.open_ix(ix, cx)))
                                        .when(checks, |d| {
                                            d.child(
                                                div()
                                                    .id(SharedString::from(format!("pr-check-{path}")))
                                                    .debug_selector({
                                                        let path = path.clone();
                                                        move || format!("pr-reviewed-{path}")
                                                    })
                                                    .child(ui::reviewed_mark(reviewed))
                                                    .on_click(cx.listener(move |v, _, _, cx| {
                                                        cx.stop_propagation();
                                                        v.toggle_reviewed(&path, cx);
                                                    })),
                                            )
                                        })
                                        .child(ui::file_icon(ui::file_name(&c.path)).size(px(14.)).flex_none())
                                        .child(div().flex_none().max_w(relative(0.75)).overflow_hidden().text_ellipsis().text_color(if dim { theme::fg_muted() } else { theme::fg() }).when(deleted, |d| d.line_through()).child(ui::file_name(&c.path).to_string()))
                                        .when(flat, |d| d.child(div().min_w_0().overflow_hidden().text_ellipsis().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(ui::file_dir(&c.path).to_string())))
                                        .child(div().flex_1())
                                        .when(notes > 0, |d| d.child(div().flex_none().text_size(theme::text_xs()).text_color(theme::fg_muted()).child(format!("💬{notes}"))))
                                        .child(div().flex_none().w(px(12.)).text_center().text_size(theme::text_sm()).font_family(theme::mono_font()).font_weight(FontWeight::SEMIBOLD).text_color(color).child(c.status.letter()))
                                        .into_any_element()
                                }
                            }
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.tree_scroll)
            .flex_1(), &self.tree_scroll)
            .into_any_element()
        });
        div()
            .id("pr-tree-panel")
            .debug_selector(|| "pr-tree-panel".into())
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.tree_w))
            .h_full()
            .bg(theme::bg_editor())
            .child(
                ui::fold_caption(
                    "pr.files",
                    match &scope {
                        Some(c) => format!("{files_n} files in {c}"),
                        None => format!("{files_n} files changed"),
                    },
                    move |_, cx| {
                        me.update(cx, |_, cx| cx.notify()).ok();
                    },
                )
                .when(!self.in_commit() && self.between.is_none() && files_n > 0, |d| d.child(ui::count(format!("{} of {files_n} reviewed", self.review_progress().0)).debug_selector(|| "pr-progress".into()))),
            )
            .when(!folded, |d| {
                d.when_some(since, |d, sha| {
                    d.child(
                        action_button("pr-since", "Since your last review", Btn::Secondary)
                            .mx(px(8.))
                            .mb(px(6.))
                            .tooltip(ui::tooltip("Show only what changed after you last reviewed it"))
                            .on_click(cx.listener(move |v, _, _, cx| v.show_between("since your last review".into(), sha.clone(), None, cx))),
                    )
                })
                .when_some(between, |d, label| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .mx(px(8.))
                            .mb(px(6.))
                            .pl(px(8.))
                            .rounded(theme::r_md())
                            .bg(theme::accent_soft())
                            .debug_selector(|| "pr-between".into())
                            .child(div().flex_1().min_w_0().text_color(theme::fg()).child(format!("Only {label}")))
                            .child(action_button("pr-show-all-files", "Show all", Btn::Ghost).on_click(cx.listener(|v, _, _, cx| v.show_all_files(cx)))),
                    )
                })
                .child(ui::field(self.filter.clone(), filter_focused).id("pr-files-filter").debug_selector(|| "pr-files-filter".into()).flex_none().mx(px(8.)).mb(px(6.)))
                    .child(ui::hairline())
                    .child(div().flex().flex_col().flex_1().min_h_0().pt(px(4.)).child(body))
            })
            .into_any_element()
    }

    /// The files can be checked off: the pull request's newest version, not one commit nor one
    /// pushed over.
    pub(super) fn ticking(&self) -> bool {
        !self.in_commit() && self.between.as_ref().is_none_or(|b| matches!(&self.files, Some(Ok(f)) if f.head == b.to))
    }

    /// Under a line of the diff: its comments (sent, then pending) and the box, if open there.
    pub(super) fn line_thread(&mut self, path: &str, old: Option<usize>, new: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on = |new_side: bool, line: usize| if new_side { new == Some(line) } else { old == Some(line) };
        let sent: Vec<(usize, LineComment)> = match &self.detail {
            Some(Ok((_, lines))) => lines.iter().enumerate().filter(|(_, l)| l.path == path && l.line.is_some_and(|n| on(l.side.as_deref() != Some("LEFT"), n as usize))).map(|(i, l)| (i, l.clone())).collect(),
            _ => Vec::new(),
        };
        let pending: Vec<(usize, DraftComment)> = self.pending.iter().enumerate().filter(|(_, p)| p.path == path && on(p.new_side, p.line)).map(|(i, p)| (i, p.clone())).collect();
        let open = self.line_box.clone().filter(|b| b.path == path && on(b.new_side, b.line));
        if sent.is_empty() && pending.is_empty() && open.is_none() {
            return None;
        }
        let thread = sent.first().and_then(|(_, l)| self.thread_of(l));
        let folded = thread.as_ref().is_some_and(|t| t.resolved && !self.open_threads.contains(&t.id));
        if open.is_some() && self.focus_line {
            self.focus_line = false;
            window.focus(&self.line_input.focus_handle(cx), cx);
        }
        let root = self.repo.read(cx).root.clone();
        let first = self.first_line_md();
        let opener: crate::preview::Opener = Rc::new(|path, _, _, _| {
            let _ = std::process::Command::new("open").arg(path).spawn();
        });
        let comment = |who: String, badge: Option<&'static str>, lines: Option<String>, md: Option<Rc<Markdown>>, del: Option<AnyElement>| {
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
                        .child(div().text_color(theme::fg()).font_weight(FontWeight::MEDIUM).child(who))
                        .when_some(badge, |d, b| d.child(ui::pill(b, theme::warning())))
                        .when_some(lines, |d, l| d.child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("on {l}"))))
                        .child(div().flex_1())
                        .children(del),
                )
                .when_some(md, |d, md| d.child(div().p(px(12.)).text_size(theme::text_lg()).child(self.md_el(&root, &md, opener.clone()))))
        };
        // The thread a reply goes to: its first comment.
        let reply_to = sent.first().map(|(_, l)| l.in_reply_to_id.unwrap_or(l.id)).filter(|id| *id != 0);
        let anchor = open.clone().or_else(|| {
            let (_, l) = sent.first()?;
            let new_side = l.side.as_deref() != Some("LEFT");
            Some(LineBox { path: path.to_string(), new_side, line: l.line? as usize, start: None, anchor: l.line? as usize, reply_to, pending: None })
        });
        let mut card = ui::card()
            .id(SharedString::from(format!("pr-thread-{path}-{}", old.or(new).unwrap_or(0))))
            .debug_selector({
                let s = format!("pr-thread-{path}-{}", new.or(old).unwrap_or(0));
                move || s
            })
            .font_family(theme::UI_FONT)
            .text_size(theme::text_md())
            .my(px(6.))
            .ml(px(60.))
            .mr(px(16.))
            .max_w(px(820.))
            // Clicks in it stay in it (the row would take them).
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if let Some(t) = thread.as_ref().filter(|t| t.resolved) {
            let n = sent.len();
            card = card.child(self.folded_thread(t, format!("{n} {}", if n == 1 { "comment" } else { "comments" }), !folded, cx));
        }
        if !folded {
            for (i, l) in &sent {
                card = card.child(self.line_comment_el(l, self.md.get(first + i).cloned(), cx));
            }
        }
        for (i, p) in &pending {
            let ix = *i;
            let del = ui::button(("pr-pending-del", ix), "Delete", None, Btn::Ghost)
                .debug_selector(move || format!("pr-pending-del-{ix}"))
                .h(theme::row_h())
                .px(px(8.))
                .text_color(theme::fg_muted())
                .tooltip(ui::tooltip("Delete this pending comment"))
                .on_click(cx.listener(move |v, _, _, cx| v.remove_pending(ix, cx)));
            let edit = ui::button(("pr-pending-edit", ix), "Edit", None, Btn::Ghost)
                .debug_selector(move || format!("pr-pending-edit-{ix}"))
                .h(theme::row_h())
                .px(px(8.))
                .text_color(theme::fg_muted())
                .tooltip(ui::tooltip("Change this pending comment"))
                .on_click(cx.listener(move |v, _, _, cx| v.edit_pending(ix, cx)));
            let del = div().flex().child(edit).child(del).into_any_element();
            let range = p.start_line.filter(|s| *s < p.line).map(|s| lines_label(Some(s), p.line));
            card = card.child(comment("You".into(), Some("Pending"), range, Some(Rc::new(Markdown::parse_doc(&p.body))), Some(del)));
        }
        match open {
            Some(b) => {
                let reply = b.reply_to.is_some();
                let editing = b.pending.is_some();
                let review_label = match editing {
                    true => "Save",
                    _ if self.pending.is_empty() => "Start a review",
                    _ => "Add review comment",
                };
                let suggest = b.new_side && !reply;
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .p(px(8.))
                        .child(div().id("pr-line-input").debug_selector(|| "pr-line-input".into()).h(px(90.)).px(px(8.)).py(px(4.)).rounded(theme::r_md()).bg(theme::bg_input()).border_1().border_color(theme::border_input()).overflow_hidden().child(self.line_input.clone()))
                        .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(match &self.busy {
                            Some(b) => format!("{b}…"),
                            None => format!("Comment on {} ({}) · drag the + over more lines, or Shift-click another +, for several", lines_label(b.start, b.line), if b.new_side { "new" } else { "old" }),
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .justify_end()
                                .items_center()
                                .gap(px(6.))
                                .child(self.render_replies(replies::Target::Line, cx))
                                .when(suggest, |d| {
                                    d.child(action_button("pr-line-suggest", "Suggest a change", Btn::Ghost).h(theme::row_h()).px(px(8.)).tooltip(ui::tooltip("Put these lines in the comment, to change them there")).on_click(cx.listener(|v, _, _, cx| v.suggest(cx))))
                                })
                                .child(div().flex_1())
                                .child(action_button("pr-line-cancel", "Cancel", Btn::Ghost).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| v.close_line_box(cx))))
                                .when(reply, |d| d.child(self.send_button("pr-line-reply", "Reply", "Replying…", "line", Btn::Secondary).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| v.single_comment(cx)))))
                                .when(!reply && !editing, |d| {
                                    d.child(self.send_button("pr-line-single", "Add single comment", "Commenting…", "line", Btn::Secondary).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| v.single_comment(cx))))
                                })
                                .when(!reply, |d| d.child(action_button("pr-line-review", review_label, Btn::Primary).h(theme::row_h()).px(px(8.)).tooltip(ui::tooltip("Kept for the review, sent with it (⌘Enter)")).on_click(cx.listener(|v, _, _, cx| v.add_pending(cx))))),
                        ),
                );
            }
            None if folded => {}
            None => {
                // Reply…: answer the thread (or, with no thread, comment on the line again).
                let anchor = anchor.clone();
                let resolve = thread.as_ref().map(|t| self.resolve_button(t, cx));
                card = card.child(
                    div().flex().items_center().gap(px(8.)).pr(px(8.)).child(
                        ui::field(div().text_color(theme::fg_muted()).child(if reply_to.is_some() { "Reply…" } else { "Comment on this line again…" }), false)
                            .id("pr-thread-reply")
                            .flex_1()
                            .debug_selector(|| "pr-thread-reply".into())
                            .m(px(8.))
                            .cursor_text()
                            .on_click(cx.listener(move |v, _, _, cx| {
                                if let Some(b) = anchor.clone() {
                                    v.open_line_box(b, cx);
                                }
                            })),
                    ).children(resolve),
                );
            }
        }
        Some(card.into_any_element())
    }

    /// Finish your review: the pending comments, a summary, and Comment, Approve or Request changes.
    pub(super) fn render_review_box(&self, at: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let kind = self.review_kind;
        // GitHub refuses an approval or changes requested from the pull request's author.
        let own = matches!((&self.detail, &self.viewer), (Some(Ok((d, _))), Some(me)) if &d.author.login == me);
        let option = |id: &'static str, value: &'static str, title: &'static str, sub: &'static str, cx: &mut Context<Self>| {
            let on = kind == value;
            let barred = own && value != "comment";
            let sub = if barred { "Pull request authors can't approve their own pull request or request changes on it." } else { sub };
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .items_start()
                .gap(px(8.))
                .py(px(2.))
                .when(barred, |d| d.opacity(0.5))
                .when(!barred, |d| {
                    d.on_click(cx.listener(move |v, _, _, cx| {
                        v.review_kind = value;
                        cx.notify();
                    }))
                })
                .child(div().mt(px(2.)).flex_none().size(px(14.)).rounded(px(7.)).border_1().border_color(if on { theme::accent() } else { theme::border_input() }).flex().items_center().justify_center().when(on, |d| d.child(div().size(px(8.)).rounded(px(4.)).bg(theme::accent()))))
                .child(div().flex().flex_col().child(div().text_color(theme::fg()).child(title)).child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(sub)))
        };
        let pending: Vec<AnyElement> = self
            .pending
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let path = p.path.clone();
                div()
                    .id(("pr-pending", i))
                    .debug_selector(move || format!("pr-pending-{i}"))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(6.))
                    .h(theme::row_h())
                    .rounded(theme::r_sm())
                    .hover(|s| s.bg(theme::ghost_hover()))
                    .tooltip(ui::tooltip("Show its file"))
                    .on_click(cx.listener(move |v, _, _, cx| v.open_path(&path, cx)))
                    .child(div().flex_none().font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::accent_text()).child(match p.start_line.filter(|s| *s < p.line) {
                        Some(s) => format!("{}:{s}-{}", p.path, p.line),
                        None => format!("{}:{}", p.path, p.line),
                    }))
                    .child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg_dim()).child(p.body.lines().next().unwrap_or("").to_string()))
                    .child(
                        div()
                            .id(("pr-pending-remove", i))
                            .debug_selector(move || format!("pr-pending-remove-{i}"))
                            .flex_none()
                            .px(px(4.))
                            .text_color(theme::fg_muted())
                            .hover(|s| s.text_color(theme::danger()))
                            .tooltip(ui::tooltip("Remove this pending comment"))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                v.remove_pending(i, cx);
                            }))
                            .child("×"),
                    )
                    .into_any_element()
            })
            .collect();
        let n = pending.len();
        let card = ui::menu()
            .id("pr-review-box")
            .debug_selector(|| "pr-review-box".into())
            .occlude()
            .w(px(500.))
            .gap(px(8.))
            .p(px(12.))
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.review_at = None;
                cx.notify();
            }))
            .child(div().text_color(theme::fg_bright()).font_weight(FontWeight::SEMIBOLD).text_size(theme::text_lg()).child("Finish your review"))
            .when(n > 0, |d| {
                d.child(div().text_color(theme::fg_dim()).child(format!("{n} pending {} on the code, sent with the review:", if n == 1 { "comment" } else { "comments" })))
                    .child(div().id("pr-pending-list").flex().flex_col().max_h(px(150.)).overflow_y_scrollbar().children(pending))
            })
            .when(n == 0, |d| d.child(div().text_color(theme::fg_muted()).text_size(theme::text_sm()).child("No pending comments. Click + on a line in Files changed to add some.")))
            .child(div().id("pr-input").debug_selector(|| "pr-input".into()).h(px(100.)).px(px(8.)).py(px(4.)).rounded(theme::r_md()).bg(theme::bg_input()).border_1().border_color(theme::border_input()).overflow_hidden().child(self.input.clone()))
            .child(option("pr-kind-comment", "comment", "Comment", "Submit general feedback without explicit approval.", cx))
            .child(option("pr-kind-approve", "approve", "Approve", "Give your approval to merge these changes.", cx))
            .child(option("pr-kind-request-changes", "request-changes", "Request changes", "Submit feedback that must be addressed before merging.", cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(self.render_replies(replies::Target::Review, cx))
                    .when_some(self.busy.clone(), |d, b| d.child(div().text_color(theme::fg_muted()).child(format!("{b}…"))))
                    .child(div().flex_1())
                    .child(self.send_button("pr-submit-review", "Submit review", "Submitting…", "review", Btn::Primary).on_click(cx.listener(|v, _, _, cx| v.submit_review(cx)))),
            );
        deferred(anchored().anchor(Anchor::TopRight).position(at).snap_to_window().child(card)).with_priority(2).into_any_element()
    }

    /// Files changed: the tree, its edge (drag to resize), the picked file's diff.
    pub(super) fn render_files(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let diff: AnyElement = match (&self.diff, self.shown_files()) {
            (Some(diff), _) => diff.clone().into_any_element(),
            (None, Some(Err(e))) => ui::empty_state("warning", "Couldn't list the files", e.clone()).child(action_button("pr-files-retry", "Retry", Btn::Secondary).on_click(cx.listener(|v, _, _, cx| v.reload(cx)))).into_any_element(),
            (None, None) => ui::empty_state("refresh", "Bringing its commits here…", "The files show beside, once they're here.").into_any_element(),
            (None, Some(Ok(f))) if f.list.is_empty() => ui::empty_state("files", "No files changed", "").into_any_element(),
            (None, Some(Ok(_))) => ui::empty_state("files", "Pick a file", "Its diff shows here (↓ and ↑ step through the files, V marks one reviewed). Hover a line and click + to comment on it.").into_any_element(),
        };
        let cell = self.files_bounds.clone();
        div()
            .id("pr-files")
            .size_full()
            .relative()
            .flex()
            .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().size_full())
            .child(self.render_tree(window, cx))
            .child(
                ui::splitter("pr-tree-edge", true, self.dragging_tree)
                    .debug_selector(|| "pr-tree-edge".into())
                    .on_mouse_down(MouseButton::Left, cx.listener(|v, _, _, cx| {
                        v.dragging_tree = true;
                        cx.stop_propagation();
                    })),
            )
            .child(div().flex().flex_col().flex_1().min_w_0().h_full().child(div().flex_1().min_h_0().child(diff)))
            .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
                if !v.dragging_tree {
                    return;
                }
                if !ev.dragging() {
                    v.dragging_tree = false;
                    return;
                }
                let b = v.files_bounds.get();
                let w = f32::from(ev.position.x - b.left());
                v.tree_w = w.clamp(160., (f32::from(b.size.width) - 240.).max(160.));
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| v.dragging_tree = false))
            .into_any_element()
    }
}
