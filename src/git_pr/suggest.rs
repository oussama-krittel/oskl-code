//! Suggestions in review comments (a ```suggestion block): applied to the file on the pull
//! request's branch here and committed, one at a time or several together.

use super::*;

/// A suggestion to apply: lines `start..=end` (1-based) of `path` become `new`.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub new: Vec<String>,
    /// What those lines held when the comment was written (the diff hunk's last lines): the
    /// file here must still say so.
    pub expect: Vec<String>,
    pub who: String,
    pub comment: u64,
}

/// The lines of the first ```suggestion block in a comment (none at all for an empty one).
pub fn suggestion_of(body: &str) -> Option<Vec<String>> {
    let mut lines = body.lines();
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        let ticks = t.chars().take_while(|c| *c == '`').count();
        if ticks < 3 || !t[ticks..].trim().starts_with("suggestion") {
            continue;
        }
        let mut out = Vec::new();
        for l in lines.by_ref() {
            let l = l.trim_end_matches('\r');
            if l.trim().len() >= ticks && l.trim().chars().all(|c| c == '`') {
                return Some(out);
            }
            out.push(l.to_string());
        }
        // Never closed: not a suggestion.
        return None;
    }
    None
}

/// The last `n` lines of a diff hunk as they are in the new file (its removed lines left out).
fn new_side_tail(hunk: &str, n: usize) -> Vec<String> {
    let new: Vec<String> = hunk.lines().filter(|l| !l.starts_with("@@") && !l.starts_with('-') && !l.starts_with('\\')).map(|l| l.get(1..).unwrap_or("").trim_end_matches('\r').to_string()).collect();
    if new.len() < n { Vec::new() } else { new[new.len() - n..].to_vec() }
}

/// What applying the suggestion in `l` would change; None when it can't be applied (outdated,
/// on the old side, no suggestion in it).
pub fn change_of(l: &LineComment) -> Option<Change> {
    let new = suggestion_of(&l.body)?;
    if l.id == 0 || l.path.is_empty() || l.side.as_deref() == Some("LEFT") {
        return None;
    }
    // No `line` once the code it was about is gone from the pull request.
    let end = l.line? as usize;
    let start = l.start_line.map(|s| s as usize).filter(|s| *s < end).unwrap_or(end);
    Some(Change { path: l.path.clone(), start, end, new, expect: new_side_tail(&l.diff_hunk, end - start + 1), who: l.user.login.clone(), comment: l.id })
}

/// `text` with the changes made. They go bottom first, so the numbers of the others hold; a
/// change whose lines aren't what the comment saw, or that overlaps another, is refused (and then
/// nothing is changed).
pub fn apply_to_text(text: &str, changes: &[&Change]) -> Result<String, String> {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(String::from).collect();
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut order: Vec<&&Change> = changes.iter().collect();
    order.sort_by_key(|c| std::cmp::Reverse(c.start));
    for pair in order.windows(2) {
        if pair[1].end >= pair[0].start {
            return Err(format!("Two suggestions change the same lines of {}", pair[0].path));
        }
    }
    for c in order {
        if c.start == 0 || c.start > c.end || c.end > lines.len() {
            return Err(format!("{} has no lines {} to {} any more", c.path, c.start, c.end));
        }
        let have: Vec<&str> = lines[c.start - 1..c.end].iter().map(|l| l.trim_end_matches(['\n', '\r'])).collect();
        if !c.expect.is_empty() && have != c.expect {
            return Err(format!("Lines {} to {} of {} aren't what @{} commented on (the file changed since), so the suggestion isn't applied", c.start, c.end, c.path, c.who));
        }
        let last_ended = lines[c.end - 1].ends_with('\n');
        let mut new: Vec<String> = c.new.iter().map(|l| format!("{l}{eol}")).collect();
        // A file's last line may have no newline: it stays so.
        if !last_ended && let Some(l) = new.last_mut() {
            l.truncate(l.len() - eol.len());
        }
        lines.splice(c.start - 1..c.end, new);
    }
    Ok(lines.concat())
}

/// Makes the changes in the files of `root` and commits them as `message`: only on `branch`,
/// checked out, with nothing else changed. Nothing is written unless every file can be.
pub fn apply(root: &Path, branch: &str, changes: &[Change], message: &str) -> anyhow::Result<String> {
    let now = git::run(root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if now.trim() != branch {
        anyhow::bail!("{branch} isn't the branch checked out here (it's {})", now.trim());
    }
    if !git::run(root, &["status", "--porcelain", "--untracked-files=no"])?.trim().is_empty() {
        anyhow::bail!("You have uncommitted changes: commit or stash them first, then apply");
    }
    let mut paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();
    paths.sort();
    paths.dedup();
    let mut written = Vec::new();
    for path in &paths {
        let file = root.join(path);
        let text = std::fs::read_to_string(&file).map_err(|e| anyhow::anyhow!("Can't read {path}: {e}"))?;
        let mine: Vec<&Change> = changes.iter().filter(|c| c.path == *path).collect();
        written.push((file, apply_to_text(&text, &mine).map_err(|e| anyhow::anyhow!(e))?));
    }
    for (file, text) in &written {
        std::fs::write(file, text)?;
    }
    let mut add = vec!["add", "--"];
    add.extend(paths.iter().copied());
    git::run(root, &add)?;
    git::commit(root, message, false, false)
}

/// "Apply suggestion from @ann", or "Apply 3 suggestions".
pub fn commit_message(changes: &[Change]) -> String {
    match changes {
        [one] => format!("Apply suggestion from @{}", one.who),
        many => format!("Apply {} suggestions", many.len()),
    }
}

impl PrView {
    /// Applies the suggestions in comments `ids`. Only with the pull request's branch checked
    /// out here (else it offers to), then they're committed; Push is offered by the banner.
    pub fn apply_suggestions(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        let Some(Ok((d, lines))) = &self.detail else { return };
        let changes: Vec<Change> = lines.iter().filter(|l| ids.contains(&l.id)).filter_map(change_of).collect();
        if changes.is_empty() || changes.len() != ids.len() {
            return cx.emit(Request::Error("A suggestion here can't be applied: its lines are gone from the pull request".into()));
        }
        let threads: Vec<String> = lines.iter().filter(|l| ids.contains(&l.id)).filter_map(|l| self.thread_of(l)).filter(|t| !t.resolved).map(|t| t.id).collect();
        let (branch, n) = (d.head_ref_name.clone(), self.number);
        let root = self.repo.read(cx).root.clone();
        let here = git::run(&root, &["rev-parse", "--abbrev-ref", "HEAD"]).map(|s| s.trim().to_string()).unwrap_or_default();
        if here != branch {
            let me = cx.entity().downgrade();
            return cx.emit(Request::Ask(crate::dialog::Ask {
                title: format!("Check out {branch} first?"),
                detail: format!("Suggestions are applied to the files of the pull request's branch here, and {} is checked out now. Check it out, then apply again.", if here.is_empty() { "no branch".to_string() } else { here }),
                buttons: vec!["Check out".into()],
                danger: false,
                cancel_default: false,
                cancel_label: None,
                output: None,
                on_answer: Rc::new(move |_, _, cx| {
                    me.update(cx, |v, cx| v.act("Check out", move |root| gh::checkout(root, n), |v, cx| v.load(cx), cx)).ok();
                }),
            }));
        }
        let message = commit_message(&changes);
        let label = if changes.len() == 1 { "Apply suggestion" } else { "Apply suggestions" };
        let done = threads.clone();
        self.busy_target = Some("suggest".into());
        self.act(
            label,
            move |root| {
                let out = apply(root, &branch, &changes, &message)?;
                // Resolved too, when GitHub lets this account.
                for t in &threads {
                    let _ = gh::resolve(root, t, true);
                }
                Ok(out)
            },
            move |v, cx| {
                v.batch.retain(|b| !ids.contains(b));
                v.resolve_override.extend(done.into_iter().map(|t| (t, true)));
                // The branch here is ahead of GitHub's now: the Push banner shows.
                v.load(cx);
            },
            cx,
        );
    }

    /// Apply suggestion / Add to batch, under a comment with a suggestion in it.
    pub(super) fn suggestion_buttons(&self, l: &LineComment, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Ok((d, _))) = &self.detail else { return None };
        let resolved = self.thread_of(l).is_some_and(|t| t.resolved);
        if d.state != "OPEN" || resolved || change_of(l).is_none() {
            return None;
        }
        let (id, batched) = (l.id, self.batch.contains(&l.id));
        let applying = self.sending("suggest");
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .pb(px(8.))
                .child(
                    ui::button(("pr-apply", id as usize), if applying { "Applying…" } else { "Apply suggestion" }, None, Btn::Secondary)
                        .debug_selector(move || format!("pr-apply-{id}"))
                        .h(theme::row_h())
                        .px(px(8.))
                        .when(applying, |b| b.opacity(0.6).cursor_default())
                        .when(!applying, |b| b.on_click(cx.listener(move |v, _, _, cx| v.apply_suggestions(vec![id], cx)))),
                )
                .child(
                    ui::button(("pr-batch", id as usize), if batched { "Remove from batch" } else { "Add to batch" }, None, Btn::Ghost)
                        .debug_selector(move || format!("pr-batch-{id}"))
                        .h(theme::row_h())
                        .px(px(8.))
                        .tooltip(ui::tooltip("Collect suggestions, then apply them together in one commit"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            match v.batch.iter().position(|b| *b == id) {
                                Some(i) => {
                                    v.batch.remove(i);
                                }
                                None => v.batch.push(id),
                            }
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// The suggestions picked to apply together, with their button (above the page).
    pub(super) fn render_batch(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.batch.len();
        if n == 0 {
            return None;
        }
        let ids = self.batch.clone();
        Some(
            ui::bar()
                .id("pr-batch")
                .debug_selector(|| "pr-batch".into())
                .gap(px(8.))
                .px(px(12.))
                .bg(theme::soft(theme::accent()))
                .child(div().flex_1().text_color(theme::fg()).child(format!("{n} {} in the batch", if n == 1 { "suggestion" } else { "suggestions" })))
                .child(action_button("pr-batch-clear", "Clear", Btn::Ghost).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| {
                    v.batch.clear();
                    cx.notify();
                })))
                .child(
                    self.send_button("pr-batch-apply", if n == 1 { "Apply suggestion".to_string() } else { format!("Apply {n} suggestions") }, "Applying…", "suggest", Btn::Primary)
                        .h(theme::row_h())
                        .px(px(8.))
                        .on_click(cx.listener(move |v, _, _, cx| v.apply_suggestions(ids.clone(), cx))),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's own `test` attribute, which would shadow this one.
    use std::prelude::v1::test;

    fn change(start: usize, end: usize, new: &[&str], expect: &[&str]) -> Change {
        Change { path: "a.txt".into(), start, end, new: new.iter().map(|s| s.to_string()).collect(), expect: expect.iter().map(|s| s.to_string()).collect(), who: "bob".into(), comment: start as u64 }
    }

    #[test]
    fn a_suggestion_block_is_found_in_a_comment() {
        assert_eq!(suggestion_of("Use this:\n```suggestion\nlet a = 1;\n  b\n```\nthanks"), Some(vec!["let a = 1;".to_string(), "  b".to_string()]));
        assert_eq!(suggestion_of("Remove it\n```suggestion\n```"), Some(vec![]), "an empty block deletes the lines");
        assert_eq!(suggestion_of("````suggestion\n```\ninner\n```\n````\n"), Some(vec!["```".to_string(), "inner".to_string(), "```".to_string()]), "a longer fence holds shorter ones");
        assert_eq!(suggestion_of("```rust\nlet a;\n```"), None);
        assert_eq!(suggestion_of("```suggestion\nnever closed"), None);
    }

    #[test]
    fn suggestions_change_lines_from_the_bottom_and_refuse_what_moved() {
        let text = "one\ntwo\nthree\nfour\nfive\n";
        let a = change(2, 2, &["TWO", "TWO AND A HALF"], &["two"]);
        let b = change(4, 5, &["4+5"], &["four", "five"]);
        assert_eq!(apply_to_text(text, &[&a, &b]).unwrap(), "one\nTWO\nTWO AND A HALF\nthree\n4+5\n");
        // Taking lines away.
        assert_eq!(apply_to_text(text, &[&change(3, 3, &[], &["three"])]).unwrap(), "one\ntwo\nfour\nfive\n");
        // The file isn't what the comment saw: nothing happens.
        assert!(apply_to_text(text, &[&change(2, 2, &["x"], &["deux"])]).unwrap_err().contains("changed since"));
        // Overlapping, or past the end.
        assert!(apply_to_text(text, &[&change(2, 3, &["x"], &[]), &change(3, 4, &["y"], &[])]).unwrap_err().contains("same lines"));
        assert!(apply_to_text(text, &[&change(9, 9, &["x"], &[])]).is_err());
        // Line ends and a last line with none stay as they were.
        assert_eq!(apply_to_text("a\r\nb\r\n", &[&change(1, 1, &["x", "y"], &["a"])]).unwrap(), "x\r\ny\r\nb\r\n");
        assert_eq!(apply_to_text("a\nb", &[&change(2, 2, &["z"], &["b"])]).unwrap(), "a\nz");
    }

    #[test]
    fn what_a_comment_saw_comes_from_its_diff_hunk() {
        let l = LineComment {
            id: 5,
            path: "a.txt".into(),
            line: Some(12),
            start_line: Some(11),
            side: Some("RIGHT".into()),
            diff_hunk: "@@ -9,4 +9,5 @@ fn x\n ctx\n-gone\n+first\n+second\n".into(),
            body: "```suggestion\nbetter\n```".into(),
            user: gh::Author { login: "bob".into() },
            ..Default::default()
        };
        let c = change_of(&l).unwrap();
        assert_eq!((c.start, c.end, c.expect.as_slice()), (11, 12, ["first".to_string(), "second".to_string()].as_slice()));
        assert_eq!(commit_message(&[c.clone()]), "Apply suggestion from @bob");
        assert_eq!(commit_message(&[c.clone(), c]), "Apply 2 suggestions");
        // Outdated (no line any more), on the old side, or with no suggestion: nothing to apply.
        assert!(change_of(&LineComment { line: None, ..l.clone() }).is_none());
        assert!(change_of(&LineComment { side: Some("LEFT".into()), ..l.clone() }).is_none());
        assert!(change_of(&LineComment { body: "just words".into(), ..l }).is_none());
    }

    /// A repository with one commit on `login` and `a.txt` holding `one two three`.
    fn repo() -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("oskl-suggest-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |c: &str| assert!(std::process::Command::new("sh").current_dir(&dir).args(["-c", c]).env("GIT_CONFIG_GLOBAL", "/dev/null").status().unwrap().success(), "{c}");
        sh("git init -q -b login && git config user.email t@t && git config user.name t && printf 'one\\ntwo\\nthree\\n' > a.txt && git add . && git commit -qm base");
        dir
    }

    #[test]
    fn applying_commits_on_the_branch_only_when_it_is_checked_out_and_clean() {
        let dir = repo();
        let log = || git::run(&dir, &["log", "--format=%s"]).unwrap();
        let c = change(2, 2, &["TWO"], &["two"]);
        // Another branch is checked out.
        assert!(apply(&dir, "other", &[c.clone()], "msg").unwrap_err().to_string().contains("isn't the branch checked out"));
        // Uncommitted changes.
        std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        assert!(apply(&dir, "login", &[c.clone()], "msg").unwrap_err().to_string().contains("uncommitted"));
        git::run(&dir, &["checkout", "--", "a.txt"]).unwrap();
        // A file that changed under the comment: nothing is written.
        let moved = change(2, 2, &["TWO"], &["deux"]);
        assert!(apply(&dir, "login", &[moved], "msg").is_err());
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\ntwo\nthree\n");
        // Clean, on the branch: written and committed.
        apply(&dir, "login", &[c, change(3, 3, &["3"], &["three"])], "Apply 2 suggestions").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\nTWO\n3\n");
        assert_eq!(log().lines().next(), Some("Apply 2 suggestions"));
        assert!(git::run(&dir, &["status", "--porcelain"]).unwrap().trim().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}
