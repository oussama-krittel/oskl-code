//! Reviewing: comments on lines (at once or kept pending) and finishing a review.

use super::conversation::lines_label;
use super::*;

impl PrView {
    /// The review's pending comments, as left last time (in the repository's git folder).
    pub(super) fn read_pending(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let n = self.number;
        let task = cx.background_executor().spawn(async move {
            let file = root.join(git::run(&root, &["rev-parse", "--git-path", &format!("oskl/review-{n}.json")]).ok()?.trim());
            let pending: Vec<DraftComment> = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            Some((file, pending))
        });
        cx.spawn(async move |v, cx| {
            let Some((file, pending)) = task.await else { return };
            v.update(cx, |v, cx| {
                v.pending_file = Some(file);
                if v.pending.is_empty() {
                    v.pending = pending;
                }
                v.refresh_notes(cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn save_pending(&self) {
        let Some(file) = &self.pending_file else { return };
        if self.pending.is_empty() {
            let _ = std::fs::remove_file(file);
        } else if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(file, serde_json::to_string_pretty(&self.pending).unwrap_or_default());
        }
    }

    /// The + on a line: a box under it, or with Shift (a box open on that side) the lines
    /// from the first picked to this one.
    pub(super) fn comment_on(&mut self, path: &str, ev: &CommentOn, cx: &mut Context<Self>) {
        if ev.2
            && let Some(b) = &mut self.line_box
            && b.path == path
            && b.new_side == ev.0
            && b.reply_to.is_none()
        {
            let (a, z) = (b.anchor.min(ev.1), b.anchor.max(ev.1));
            if let Some(d) = &self.diff
                && !d.read(cx).same_hunk(ev.0, a, z)
            {
                return cx.emit(Request::Error("GitHub takes a comment on several lines only within one changed part of the diff".into()));
            }
            b.start = (a < z).then_some(a);
            b.line = z;
            self.focus_line = true;
            return self.refresh_notes(cx);
        }
        let first = ev.3.unwrap_or(ev.1);
        self.open_line_box(LineBox { path: path.to_string(), new_side: ev.0, line: ev.1, start: (first < ev.1).then_some(first), anchor: first, reply_to: None, pending: None }, cx);
    }

    pub fn open_line_box(&mut self, b: LineBox, cx: &mut Context<Self>) {
        if self.line_box.as_ref() != Some(&b) {
            self.line_input.update(cx, |e, cx| e.set_text("", cx));
        }
        self.line_box = Some(b);
        self.focus_line = true;
        self.refresh_notes(cx);
    }

    pub(super) fn close_line_box(&mut self, cx: &mut Context<Self>) {
        self.line_box = None;
        self.line_input.update(cx, |e, cx| e.set_text("", cx));
        self.refresh_notes(cx);
    }

    /// The open box's comment, kept for the review (Start a review / Add review comment).
    pub fn add_pending(&mut self, cx: &mut Context<Self>) {
        let body = self.line_input.read(cx).text();
        let Some(b) = self.line_box.clone() else { return };
        if body.trim().is_empty() {
            return cx.emit(Request::Error("Write the comment first".into()));
        }
        let draft = DraftComment { path: b.path, line: b.line, new_side: b.new_side, body, start_line: b.start };
        match b.pending.and_then(|i| self.pending.get_mut(i)) {
            Some(p) => *p = draft,
            None => self.pending.push(draft),
        }
        self.save_pending();
        self.close_line_box(cx);
    }

    /// Opens pending comment `ix` in the box under its line, to change it.
    pub(super) fn edit_pending(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(p) = self.pending.get(ix).cloned() else { return };
        self.open_line_box(LineBox { path: p.path, new_side: p.new_side, line: p.line, start: p.start_line, anchor: p.start_line.unwrap_or(p.line), reply_to: None, pending: Some(ix) }, cx);
        self.line_input.update(cx, |e, cx| e.set_text(&p.body, cx));
    }

    /// Puts the lines commented on in the box as a suggestion, to change there; the author
    /// takes it with one click on GitHub.
    pub(super) fn suggest(&mut self, cx: &mut Context<Self>) {
        let (Some(b), Some(d)) = (&self.line_box, &self.diff) else { return };
        let code = d.read(cx).new_lines(b.start.unwrap_or(b.line), b.line);
        // Longer than any run of ` in the code itself.
        let fence = "`".repeat(code.split(|c| c != '`').map(str::len).max().unwrap_or(0).max(2) + 1);
        let before = self.line_input.read(cx).text();
        let gap = if before.trim().is_empty() { "" } else { "\n\n" };
        let text = format!("{}{gap}{fence}suggestion\n{code}\n{fence}", before.trim_end());
        self.line_input.update(cx, |e, cx| e.set_text(&text, cx));
        self.focus_line = true;
        self.refresh_notes(cx);
    }

    pub(super) fn remove_pending(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.pending.len() {
            self.pending.remove(ix);
            self.save_pending();
            // The box names pending comments by their place.
            if self.line_box.as_ref().is_some_and(|b| b.pending.is_some()) {
                self.close_line_box(cx);
            }
        }
        self.refresh_notes(cx);
    }

    /// The open box's comment, sent at once (Add single comment, or Reply in a thread).
    pub fn single_comment(&mut self, cx: &mut Context<Self>) {
        let body = self.line_input.read(cx).text();
        let (Some(b), Some(Ok((d, _)))) = (self.line_box.clone(), &self.detail) else { return };
        if body.trim().is_empty() {
            return cx.emit(Request::Error("Write the comment first".into()));
        }
        let (n, commit) = (self.number, d.head_ref_oid.clone());
        let (commit, base) = match &self.files {
            Some(Ok(f)) => (f.head.clone(), Some(f.base.clone())),
            _ => (commit, None),
        };
        let label = if b.reply_to.is_some() { "Reply".to_string() } else { format!("Comment on {}", lines_label(b.start, b.line)) };
        if self.busy.is_none() {
            self.busy_target = Some("line".into());
        }
        self.act(
            &label,
            move |root| match b.reply_to {
                Some(to) => gh::reply(root, n, to, &body),
                None => {
                    let draft = DraftComment { path: b.path.clone(), line: b.line, new_side: b.new_side, body: body.clone(), start_line: b.start };
                    if let Some(base) = &base
                        && !gh::fits(&gh::hunks(root, base, &commit, &b.path), &draft)
                    {
                        anyhow::bail!("GitHub takes comments only on the diff's changed parts (a change and 3 lines around it)");
                    }
                    gh::line_comment(root, n, &commit, &b.path, b.start, b.line, b.new_side, &body)
                }
            },
            |v, cx| v.close_line_box(cx),
            cx,
        );
    }

    /// Finish your review: the pending comments and the summary, as a comment, an approval or
    /// changes requested.
    pub fn submit_review(&mut self, cx: &mut Context<Self>) {
        let (n, body, kind) = (self.number, self.input.read(cx).text(), self.review_kind);
        let Some(Ok((d, _))) = &self.detail else { return };
        // The diff the comments were written on (its commits here), else GitHub's head.
        let (base, commit) = match &self.files {
            Some(Ok(f)) => (Some(f.base.clone()), f.head.clone()),
            _ => (None, d.head_ref_oid.clone()),
        };
        let pending = self.pending.clone();
        if kind != "approve" && pending.is_empty() && body.trim().is_empty() {
            return cx.emit(Request::Error(if kind == "comment" { "Write the comment first".into() } else { "Say what should change first".into() }));
        }
        let label = match kind {
            "approve" => "Approve",
            "request-changes" => "Request changes",
            _ => "Review",
        };
        let sent = pending.len();
        if self.busy.is_none() {
            self.busy_target = Some("review".into());
        }
        self.act(
            label,
            move |root| {
                if pending.is_empty() {
                    gh::review(root, n, kind, &body)
                } else {
                    let event = match kind {
                        "approve" => "APPROVE",
                        "request-changes" => "REQUEST_CHANGES",
                        _ => "COMMENT",
                    };
                    match base {
                        Some(base) => gh::send_review(root, n, &base, &commit, event, &body, &pending).map(|moved| match moved {
                            0 => String::new(),
                            m => format!("{m} comment(s) on lines outside the diff's changed parts went into the review's text"),
                        }),
                        None => gh::submit_review(root, n, &commit, event, &body, &pending),
                    }
                }
            },
            move |v, cx| {
                v.pending.drain(..sent.min(v.pending.len()));
                v.save_pending();
                v.review_at = None;
                v.review_kind = "comment";
                v.input.update(cx, |e, cx| e.set_text("", cx));
                v.refresh_notes(cx);
            },
            cx,
        );
    }

    /// The conversation's box: a comment on the whole pull request.
    pub fn post_comment(&mut self, cx: &mut Context<Self>) {
        let (n, body) = (self.number, self.comment_input.read(cx).text());
        if body.trim().is_empty() {
            return cx.emit(Request::Error("Write the comment first".into()));
        }
        if self.busy.is_none() {
            self.busy_target = Some("comment".into());
        }
        self.act("Comment", move |root| gh::comment(root, n, &body), |v, cx| v.comment_input.update(cx, |e, cx| e.set_text("", cx)), cx);
    }

    /// Close pull request (with the box's comment, if any), or Reopen pull request.
    pub fn close_or_reopen(&mut self, cx: &mut Context<Self>) {
        let Some(Ok((d, _))) = &self.detail else { return };
        let open = d.state == "CLOSED";
        let (n, body) = (self.number, self.comment_input.read(cx).text());
        let label = if open { "Reopen" } else { "Close" };
        if self.busy.is_none() {
            self.busy_target = Some("close".into());
        }
        self.act(label, move |root| gh::set_open(root, n, open, &body), |v, cx| {
            v.comment_input.update(cx, |e, cx| e.set_text("", cx));
            cx.emit(PrEvent::Changed);
        }, cx);
    }
}
