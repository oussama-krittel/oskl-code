//! Reviewing a pull request in its own tab, as on GitHub: its conversation (Markdown, Mermaid
//! diagrams) with its commits, checks and whether it can merge, and a box to comment; its commits;
//! and Files changed, a tree beside the picked file's diff, where a + on a line comments on it
//! (at once, or kept pending until the review is finished: comment, approve or request changes).

use crate::commit_view::{FileRow, file_rows, folder_holding, step_row};
use crate::diff_view::{CommentOn, DiffView};
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::git::gh::{self, CheckState, Checks, DraftComment, Editable, LineComment, PrDetail};
use crate::md_preview::MdPreview;
use crate::git::{self, Change, FileStatus, Rev};
use crate::preview::Markdown;
use crate::repo::Repo;
use crate::request::{DiffSpec, Request};
use crate::ui::{Btn, px};
use crate::{theme, ui};
use gpui::prelude::*;
use gpui::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[path = "git_pr/conversation.rs"]
mod conversation;
#[path = "git_pr/merge.rs"]
mod merge;
#[path = "git_pr/review.rs"]
mod review;
#[path = "git_pr/files.rs"]
mod files;
#[path = "git_pr/replies.rs"]
mod replies;
#[path = "git_pr/sidebar.rs"]
mod sidebar;
#[path = "git_pr/suggest.rs"]
mod suggest;

actions!(pr_view, [CopyPrText, ReviewFile]);
use crate::list_keys::{Collapse, Down as NextFile, Expand, Open as OpenItem, Preview, Up as PrevFile};

/// ⌘C copies the text selected in the page (description, comments), when no box has the keyboard;
/// the letters walk the files (or the commits) and review them, when nothing is being typed.
pub fn bind_keys() {
    crate::keybindings::collect([
        crate::keybindings::kb("cmd-c", CopyPrText, Some("PrView")),
        crate::keybindings::kb("v", ReviewFile, Some("PrView && files && !inside")),
    ]);
}

pub enum PrEvent {
    /// Something changed on GitHub (a review, a merge): lists should refresh.
    Changed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Conversation,
    Commits,
    Files,
}

/// What a pull request (or one of its commits) changed: the two sides and the files, with the
/// tree the sidebar shows (folders first, single-folder chains in one row).
pub struct Files {
    base: String,
    head: String,
    pub list: Vec<Change>,
    pub rows: Vec<FileRow>,
}

impl Files {
    fn new(base: String, head: String, mut list: Vec<Change>, collapsed: &HashSet<String>) -> Self {
        list.sort_by(|a, b| a.path.cmp(&b.path));
        let rows = file_rows(&list, true, collapsed);
        Files { base, head, list, rows }
    }
}

/// The files between `base` and `head` (both here): renames found, nothing else read, so a
/// pull request of tens of thousands of files lists at once.
fn changed_files(root: &Path, base: &str, head: &str) -> anyhow::Result<Vec<Change>> {
    let out = git::run(root, &["diff", "-z", "-M", "--name-status", base, head])?;
    Ok(git::parse_name_status(&out))
}

/// Rows of the file tree (it draws only what's on screen, so 30 000 files scroll freely).
const INDENT: f32 = 12.;

/// The comment box open under a line of the diff.
#[derive(Clone, PartialEq)]
pub struct LineBox {
    pub path: String,
    pub new_side: bool,
    pub line: usize,
    /// On several lines: the first (Shift-click a second line's +).
    pub start: Option<usize>,
    /// The line clicked first: Shift-click picks from it to another.
    pub anchor: usize,
    /// Answering the thread this comment starts (sent at once).
    pub reply_to: Option<u64>,
    /// Changing this pending comment.
    pub pending: Option<usize>,
}

/// Part of the pull request's history shown in Files changed instead of the whole of it: what
/// changed between two commits (since my last review, or over a force push).
pub struct Between {
    pub label: String,
    from: String,
    to: String,
    files: Option<Result<Files, String>>,
}

pub struct PrView {
    focus: FocusHandle,
    pub repo: Entity<Repo>,
    pub number: u64,
    /// The diff's code size (the editors').
    pub font_size: f32,
    pub detail: Option<Result<(PrDetail, Vec<LineComment>), String>>,
    /// The whole pull request's files (its commits fetched here first).
    pub files: Option<Result<Files, String>>,
    /// A commit picked in Commits: the tree shows only what it changed.
    pub commit: Option<String>,
    commit_files: Option<Result<Files, String>>,
    pub between: Option<Between>,
    _between_load: Option<Task<()>>,
    /// Folders closed in the tree.
    collapsed: HashSet<String>,
    pub tab: Tab,
    pub file: Option<String>,
    /// The folder of the tree the keyboard is on; the diff stays `file`'s.
    at_folder: Option<String>,
    /// Files of the whole pull request checked off as reviewed (kept on disk: `ticks`).
    reviewed: HashSet<String>,
    _ticks: Option<Task<()>>,
    pub diff: Option<Entity<DiffView>>,
    /// The commit the open diff is from (None: the whole pull request).
    diff_commit: Option<String>,
    /// The review's summary (Finish your review).
    pub input: Entity<Editor>,
    /// Comments on lines kept for the review, until it's sent (kept on disk meanwhile).
    pub pending: Vec<DraftComment>,
    pending_file: Option<PathBuf>,
    pub line_box: Option<LineBox>,
    line_input: Entity<Editor>,
    focus_line: bool,
    /// Finish your review: comment, approve or request-changes.
    pub review_kind: &'static str,
    /// The conversation's box at the bottom, beside its preview.
    pub comment_input: Entity<Editor>,
    comment_preview: Entity<MdPreview>,
    /// The tree beside the diff: its width (drag its edge), its filter.
    tree_w: f32,
    dragging_tree: bool,
    files_bounds: Rc<Cell<Bounds<Pixels>>>,
    filter: Entity<Editor>,
    /// Files whose path holds the filter's text (by index), for (text, files shown, how many).
    matches: Option<(String, usize, usize, Rc<Vec<usize>>)>,
    tree_scroll: UniformListScrollHandle,
    /// The commit the keyboard is on in the Commits list.
    commit_cursor: usize,
    /// The description, then each comment and review, then each line comment, parsed once.
    md: Vec<Rc<Markdown>>,
    images: Entity<RetainAllImageCache>,
    busy: Option<String>,
    /// What the action being sent is for (a button shows "Resolving…" and waits).
    busy_target: Option<String>,
    /// Threads resolved or opened again here, shown so at once and kept until GitHub's own
    /// answer agrees (a read right after can still say the old thing).
    resolve_override: std::collections::HashMap<String, bool>,
    /// Reload clicked: the page is being read again.
    reloading: bool,
    /// Commits on its branch here that GitHub doesn't have yet.
    pub unpushed: usize,
    /// Text selected by dragging across the description and comments (⌘C copies it).
    pub sel: crate::sel::Selection,
    /// The review dropdown is open, hanging from here.
    pub review_at: Option<Point<Pixels>>,
    /// Who gh is signed in as: their comments can be edited and deleted.
    pub viewer: Option<String>,
    /// What's being edited, in `edit_input` (with Write and Preview).
    pub editing: Option<Editable>,
    edit_input: Entity<Editor>,
    edit_preview: Entity<MdPreview>,
    /// Resolved threads opened to read (by thread id).
    open_threads: HashSet<String>,
    /// How Merge merges (merge, squash or rebase), the ways the repository allows, the choice
    /// open, and the confirm form (its commit message) shown.
    pub merge_how: &'static str,
    merge_methods: Vec<&'static str>,
    merge_menu: bool,
    pub merging: bool,
    merge_subject: Entity<Editor>,
    merge_body: Entity<Editor>,
    /// Saved replies, the comment box whose menu is open (and whether `/` opened it), what
    /// follows the `/`, and the reply being changed.
    replies: Vec<replies::Reply>,
    reply_menu: Option<(replies::Target, bool)>,
    reply_filter: String,
    editing_reply: Option<usize>,
    /// A reply was just put in a box: its text isn't a `/` asking for one.
    skip_slash: bool,
    /// Suggestions picked to apply together (their comments' numbers).
    batch: Vec<u64>,
    /// The sidebar: who can be asked or assigned, the repository's labels (read when a picker
    /// first opens), the picker open, and its filter.
    people: Option<Vec<String>>,
    repo_labels: Option<Vec<gh::Label>>,
    picker: Option<gh::Field>,
    picker_filter: Entity<Editor>,
    _lists: Option<Task<()>>,
    /// A failed check's log is being read.
    reading_log: bool,
    _log: Option<Task<()>>,
    _load: Option<Task<()>>,
    _commit_load: Option<Task<()>>,
    _act: Option<Task<()>>,
    /// Reads it again while its checks run (or GitHub works out whether it merges).
    _poll: Option<Task<()>>,
    _diff_sub: Option<Subscription>,
    _diff_req_sub: Option<Subscription>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Request> for PrView {}
impl EventEmitter<PrEvent> for PrView {}

impl PrView {
    pub fn new(repo: Entity<Repo>, number: u64, cx: &mut Context<Self>) -> Self {
        let editor = |placeholder: &str, single: bool, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(move |cx| {
                let mut ed = Editor::new(if single { EditorMode::SingleLine } else { EditorMode::MultiLine }, cx);
                ed.ui_size = Some(12.);
                ed.placeholder = placeholder.into();
                ed.wrap = !single;
                ed
            })
        };
        let input = editor("Leave a comment (Markdown)", false, cx);
        let line_input = editor("Leave a comment (Markdown)", false, cx);
        let comment_input = editor("Add your comment here… (Markdown)", false, cx);
        let filter = editor("Filter files", true, cx);
        let edit_input = editor("Leave a comment (Markdown)", false, cx);
        let merge_subject = editor("Commit message", true, cx);
        let merge_body = editor("Extended description", false, cx);
        let picker_filter = editor("Filter or type a name", true, cx);
        merge_body.update(cx, |e, _| e.fill_height = true);
        let root = repo.read(cx).root.clone();
        let edit_preview = {
            let (c, r) = (edit_input.clone(), root.clone());
            cx.new(|cx| MdPreview::new(c, r, 160., "pr-edit-input", cx))
        };
        let comment_preview = {
            let (c, r) = (comment_input.clone(), root.clone());
            cx.new(|cx| MdPreview::new(c, r, 160., "pr-comment-input", cx))
        };
        let subs = vec![
            cx.subscribe(&picker_filter, |v, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Changed => cx.notify(),
                EditorEvent::Submit => v.pick_first(cx),
                EditorEvent::Cancel => {
                    v.picker = None;
                    cx.notify();
                }
                _ => {}
            }),
            cx.subscribe(&line_input, |v, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Submit => match &v.line_box {
                    // A comment joins the review (it starts one), an answer is sent at once.
                    Some(b) if b.reply_to.is_some() => v.single_comment(cx),
                    _ => v.add_pending(cx),
                },
                EditorEvent::Cancel => v.close_line_box(cx),
                EditorEvent::Changed => v.slash(replies::Target::Line, cx),
                _ => {}
            }),
            cx.subscribe(&comment_input, |v, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Submit => v.post_comment(cx),
                EditorEvent::Changed => v.slash(replies::Target::Comment, cx),
                _ => {}
            }),
            cx.subscribe(&input, |v, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Submit => v.submit_review(cx),
                EditorEvent::Cancel => {
                    v.review_at = None;
                    cx.notify();
                }
                EditorEvent::Changed => v.slash(replies::Target::Review, cx),
                _ => {}
            }),
            cx.subscribe(&filter, |v, _, ev: &EditorEvent, cx| {
                if matches!(ev, EditorEvent::Changed) {
                    v.tree_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            }),
        ];
        let images = RetainAllImageCache::new(cx);
        let mut v = Self {
            focus: cx.focus_handle(),
            repo,
            number,
            font_size: 13.,
            detail: None,
            files: None,
            commit: None,
            commit_files: None,
            between: None,
            _between_load: None,
            collapsed: HashSet::new(),
            at_folder: None,
            tab: Tab::Conversation,
            file: None,
            reviewed: HashSet::new(),
            _ticks: None,
            diff: None,
            diff_commit: None,
            input,
            pending: Vec::new(),
            pending_file: None,
            line_box: None,
            line_input,
            focus_line: false,
            review_kind: "comment",
            comment_input,
            comment_preview,
            tree_w: 280.,
            dragging_tree: false,
            files_bounds: Default::default(),
            filter,
            matches: None,
            tree_scroll: UniformListScrollHandle::new(),
            commit_cursor: 0,
            md: Vec::new(),
            images,
            busy: None,
            busy_target: None,
            resolve_override: Default::default(),
            reloading: false,
            unpushed: 0,
            sel: Default::default(),
            review_at: None,
            viewer: None,
            editing: None,
            edit_input,
            edit_preview,
            open_threads: HashSet::new(),
            merge_how: "merge",
            merge_methods: vec!["merge", "squash", "rebase"],
            merge_menu: false,
            merging: false,
            merge_subject,
            merge_body,
            replies: replies::read(),
            reply_menu: None,
            reply_filter: String::new(),
            editing_reply: None,
            skip_slash: false,
            batch: Vec::new(),
            people: None,
            repo_labels: None,
            picker: None,
            picker_filter,
            _lists: None,
            reading_log: false,
            _log: None,
            _load: None,
            _commit_load: None,
            _act: None,
            _poll: None,
            _diff_sub: None,
            _diff_req_sub: None,
            _subs: subs,
        };
        v.read_pending(root.clone(), cx);
        let who = cx.background_executor().spawn(async move { (gh::viewer(&root), gh::merge_methods(&root)) });
        cx.spawn(async move |v, cx| {
            let (who, methods) = who.await;
            v.update(cx, |v, cx| {
                v.viewer = who;
                if !methods.contains(&v.merge_how) {
                    v.merge_how = methods[0];
                }
                v.merge_methods = methods;
                v.refresh_notes(cx);
            })
            .ok();
        })
        .detach();
        v.load(cx);
        v
    }

    /// `login` is who gh is signed in as.
    fn mine(&self, login: &str) -> bool {
        self.viewer.as_deref() == Some(login)
    }

    /// The thread comment `l` is in.
    fn thread_of(&self, l: &LineComment) -> Option<gh::Thread> {
        let root = l.in_reply_to_id.unwrap_or(l.id);
        let mut t = match &self.detail {
            Some(Ok((d, _))) => d.threads.iter().find(|t| t.root == root).cloned(),
            _ => None,
        }?;
        if let Some(r) = self.resolve_override.get(&t.id) {
            t.resolved = *r;
        }
        Some(t)
    }

    /// The action for `target` is being sent (its button says so and waits).
    fn sending(&self, target: &str) -> bool {
        self.busy_target.as_deref() == Some(target)
    }

    /// A button that sends to GitHub: while it's sending, `busy` ("Commenting…"), dimmed.
    fn send_button(&self, id: &'static str, label: impl Into<SharedString>, busy: &'static str, target: &str, kind: Btn) -> Stateful<Div> {
        let on = self.sending(target);
        action_button(id, if on { SharedString::from(busy) } else { label.into() }, kind).when(on, |b| b.opacity(0.6).cursor_default())
    }

    /// Reads everything again (the Reload button): page, comments, checks and files.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.reloading = true;
        if self.between.is_some() {
            self.show_all_files(cx);
        }
        // Fresh from GitHub: what it says about each thread counts again.
        self.resolve_override.clear();
        self.load(cx);
        cx.notify();
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        let (root, n) = (self.repo.read(cx).root.clone(), self.number);
        let remote = self.remote(cx);
        // The page shows as soon as gh answers; the commits (for the files) come after, on their own.
        let view = cx.background_executor().spawn(async move { gh::view(&root, n).map_err(|e| e.to_string()) });
        let root = self.repo.read(cx).root.clone();
        self._load = Some(cx.spawn(async move |v, cx| {
            let detail = view.await;
            let base = detail.as_ref().ok().map(|(d, _)| d.base_ref_name.clone());
            let branch = detail.as_ref().ok().map(|(d, _)| d.head_ref_name.clone()).unwrap_or_default();
            // Merged or closed: the base as it was then (now it holds the pull request itself, so
            // the two would meet at its tip and show nothing changed).
            let then = detail.as_ref().ok().filter(|(d, _)| d.state != "OPEN").map(|(d, _)| (d.base_ref_oid.clone(), d.commits.first().map(|c| c.oid.clone()).unwrap_or_default()));
            let failed = detail.as_ref().err().cloned();
            v.update(cx, |v, cx| {
                v.got_detail(detail, cx);
                v.files = failed.map(Err);
            })
            .ok();
            let Some(base) = base else { return };
            let scope = format!("pr-{n}");
            let found = cx
                .background_executor()
                .spawn(async move {
                    let (base, head) = gh::fetch(&root, &remote, n, &base)?;
                    let head = git::run(&root, &["rev-parse", &head])?.trim().to_string();
                    let known = |r: &str| !r.is_empty() && git::run(&root, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]).is_ok();
                    let from = match &then {
                        Some((oid, _)) if known(oid) => oid.clone(),
                        _ => base,
                    };
                    let mut mb = git::run(&root, &["merge-base", &from, &head])?.trim().to_string();
                    // Still at its own tip (the base it was compared with isn't here): from
                    // before its first commit.
                    if let Some((_, first)) = &then
                        && mb == head
                        && known(first)
                        && let Ok(p) = git::run(&root, &["rev-parse", &format!("{first}^")])
                    {
                        mb = p.trim().to_string();
                    }
                    let list = changed_files(&root, &mb, &head)?;
                    // Its branch here, with commits the pull request doesn't have yet.
                    let local = format!("refs/heads/{branch}");
                    let unpushed = git::run(&root, &["rev-parse", "--verify", "--quiet", &local])
                        .ok()
                        .and_then(|_| git::run(&root, &["rev-list", "--count", &format!("{head}..{local}")]).ok())
                        .and_then(|s| s.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    let kept = crate::ticks::kept(&root, &scope, &head);
                    anyhow::Ok((mb, head, list, unpushed, kept))
                })
                .await
                .map_err(|e| format!("Couldn't bring its commits here: {e}"));
            v.update(cx, |v, cx| {
                v.unpushed = found.as_ref().map(|f| f.3).unwrap_or(0);
                v.files = Some(found.map(|(b, h, list, _, kept)| {
                    v.reviewed = kept;
                    Files::new(b, h, list, &v.collapsed)
                }));
                cx.notify();
            })
            .ok();
        }));
    }

    /// Reads the page again (comments, checks, whether it merges), not its files.
    pub fn refresh_detail(&mut self, cx: &mut Context<Self>) {
        let (root, n) = (self.repo.read(cx).root.clone(), self.number);
        let view = cx.background_executor().spawn(async move { gh::view(&root, n).map_err(|e| e.to_string()) });
        self._poll = Some(cx.spawn(async move |v, cx| {
            let detail = view.await;
            v.update(cx, |v, cx| {
                // A failed read keeps what was shown.
                if detail.is_ok() {
                    v.got_detail(detail, cx);
                }
            })
            .ok();
        }));
    }

    fn got_detail(&mut self, detail: Result<(PrDetail, Vec<LineComment>), String>, cx: &mut Context<Self>) {
        self.reloading = false;
        // GitHub now says what was done here: its own answer counts again.
        if let Ok((d, _)) = &detail {
            self.resolve_override.retain(|id, r| d.threads.iter().find(|t| &t.id == id).is_some_and(|t| t.resolved != *r));
        }
        self.detail = Some(detail);
        self.parse_md(cx);
        self.refresh_notes(cx);
        self.poll_while_working(cx);
        cx.notify();
    }

    /// Checks still running, or GitHub still working out whether it merges: read it again soon.
    fn poll_while_working(&mut self, cx: &mut Context<Self>) {
        let Some(Ok((d, _))) = &self.detail else { return };
        let checks_running = d.status_check_rollup.iter().any(|c| matches!(c.state(), CheckState::Running | CheckState::Queued));
        let undecided = d.mergeable == "UNKNOWN" || d.merge_state_status == "UNKNOWN";
        if d.state != "OPEN" || !(checks_running || undecided) {
            return;
        }
        self._poll = Some(cx.spawn(async move |v, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(10)).await;
            v.update(cx, |v, cx| v.refresh_detail(cx)).ok();
        }));
    }

    /// The description and comments as Markdown (again once a diagram or picture is ready).
    fn parse_md(&mut self, cx: &mut Context<Self>) {
        let Some(Ok((d, lines))) = &self.detail else { return };
        let mut texts = vec![d.body.clone()];
        texts.extend(d.comments.iter().map(|c| c.body.clone()));
        texts.extend(d.reviews.iter().map(|r| r.body.clone()));
        texts.extend(lines.iter().map(|l| l.body.clone()));
        self.md = texts.iter().map(|t| Rc::new(Markdown::parse_doc(t))).collect();
        Markdown::fetch_waiting(cx, |v: &mut Self, cx| {
            v.parse_md(cx);
            cx.notify();
        });
    }

    /// Where the line comments' Markdown starts in `md`.
    fn first_line_md(&self) -> usize {
        match &self.detail {
            Some(Ok((d, _))) => 1 + d.comments.len() + d.reviews.len(),
            _ => 0,
        }
    }

    /// The Commits list is what's shown (no commit open in it).
    fn listing_commits(&self) -> bool {
        self.tab == Tab::Commits && self.commit.is_none()
    }

    /// The key context: where the letters j, k, space and Enter work, and whether a box has the keyboard.
    fn key_context(&self, window: &Window, cx: &App) -> String {
        let mut c = String::from("PrView");
        let files = self.tab == Tab::Files || self.in_commit();
        if files {
            c.push_str(" files");
        }
        if files || self.listing_commits() {
            c.push_str(" list");
        }
        // A box (or the diff) holds the keyboard: the page itself doesn't. (Not "typing": that
        // word turns off the diff's own letters, which it decides for itself.)
        if self.focus.contains_focused(window, cx) && !self.focus.is_focused(window) {
            c.push_str(" inside");
        } else if files || self.listing_commits() {
            c.push_str(" ListPanel");
        }
        c
    }

    /// A commit open in Commits (its files and their diff, a back button to the list).
    fn in_commit(&self) -> bool {
        self.tab == Tab::Commits && self.commit.is_some()
    }

    /// The files the tree shows: the open commit's, else the whole pull request's.
    pub fn shown_files(&self) -> Option<&Result<Files, String>> {
        match &self.between {
            _ if self.in_commit() => self.commit_files.as_ref(),
            Some(b) => b.files.as_ref(),
            None => self.files.as_ref(),
        }
    }

    /// What the shown files are of, when not the whole pull request: a commit, or two.
    fn scope(&self) -> Option<String> {
        if self.in_commit() { self.commit.clone() } else { self.between.as_ref().map(|b| format!("{}..{}", b.from, b.to)) }
    }

    /// The commit my last review was written on, when commits came after it.
    pub fn last_reviewed(&self) -> Option<String> {
        let (Some(Ok((d, _))), Some(Ok(f))) = (&self.detail, &self.files) else { return None };
        let r = d.reviews.iter().filter(|r| self.mine(&r.author.login) && !r.commit.is_empty()).max_by(|a, b| a.submitted_at.cmp(&b.submitted_at))?;
        (r.commit != f.head).then(|| r.commit.clone())
    }

    /// Files changed shows what changed from commit `from` to `to` (None: the newest).
    pub fn show_between(&mut self, label: String, from: String, to: Option<String>, cx: &mut Context<Self>) {
        let Some(Ok(all)) = &self.files else { return cx.emit(Request::Error("Its commits aren't here yet".into())) };
        let (root, n_to) = (self.repo.read(cx).root.clone(), to.unwrap_or_else(|| all.head.clone()));
        let remote = self.remote(cx);
        // Only its own files: merging the base branch in brings many others along.
        let own: HashSet<String> = all.list.iter().flat_map(|c| [Some(c.path.clone()), c.orig_path.clone()]).flatten().collect();
        let pushed_over = n_to != all.head;
        let collapsed = self.collapsed.clone();
        let (a, b) = (from.clone(), n_to.clone());
        self.between = Some(Between { label, from, to: n_to, files: None });
        (self.diff, self.file, self.line_box, self.diff_commit, self.matches) = (None, None, None, None, None);
        self.set_tab(Tab::Files, cx);
        let task = cx.background_executor().spawn(async move {
            for sha in [&a, &b] {
                if !gh::have_commit(&root, &remote, sha) {
                    anyhow::bail!("GitHub no longer has commit {}", sha.get(..7).unwrap_or(sha));
                }
            }
            let (a, b) = (git::run(&root, &["rev-parse", &a])?.trim().to_string(), git::run(&root, &["rev-parse", &b])?.trim().to_string());
            let mut list = changed_files(&root, &a, &b)?;
            if !pushed_over {
                list.retain(|c| own.contains(&c.path));
            }
            anyhow::Ok(Files::new(a, b, list, &collapsed))
        });
        self._between_load = Some(cx.spawn(async move |v, cx| {
            let files = task.await.map_err(|e| format!("Couldn't compare them: {e}"));
            v.update(cx, |v, cx| {
                if let Some(b) = &mut v.between {
                    b.files = Some(files);
                    v.open_ix(0, cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Files changed shows the whole pull request again.
    pub fn show_all_files(&mut self, cx: &mut Context<Self>) {
        self.between = None;
        (self.diff, self.file, self.line_box, self.diff_commit, self.matches) = (None, None, None, None, None);
        cx.notify();
    }

    fn remote(&self, cx: &App) -> String {
        let refs = &self.repo.read(cx).refs;
        refs.remotes.iter().map(|r| r.0.clone()).find(|r| r == "origin").or(refs.remotes.first().map(|r| r.0.clone())).unwrap_or_else(|| "origin".into())
    }

    /// Shows `tab`; a diff open from elsewhere (a commit, or the whole pull request) closes.
    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        let scope = self.scope();
        if matches!(tab, Tab::Files | Tab::Commits) && self.diff.is_some() && self.diff_commit != scope {
            self.diff = None;
            self.file = None;
            self.line_box = None;
        }
        self.matches = None;
        cx.notify();
    }

    pub fn toggle_folder(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_string());
        }
        let collapsed = self.collapsed.clone();
        let between = self.between.as_mut().map(|b| &mut b.files);
        for f in [&mut self.files, &mut self.commit_files].into_iter().chain(between).flatten().flat_map(|f| f.as_mut().ok()) {
            f.rows = file_rows(&f.list, true, &collapsed);
        }
        cx.notify();
    }

    /// Opens commit `sha` in Commits: what it changed (None: back to the list).
    pub fn pick_commit(&mut self, sha: Option<String>, cx: &mut Context<Self>) {
        self.commit = sha.clone();
        self.commit_files = None;
        if self.diff_commit.is_some() {
            self.file = None;
            self.diff = None;
            self.diff_commit = None;
        }
        self.matches = None;
        let Some(sha) = sha else { return cx.notify() };
        self.set_tab(Tab::Commits, cx);
        let root = self.repo.read(cx).root.clone();
        let collapsed = self.collapsed.clone();
        let task = cx.background_executor().spawn(async move {
            let parent = git::run(&root, &["rev-parse", &format!("{sha}^")])?.trim().to_string();
            let list = changed_files(&root, &parent, &sha)?;
            anyhow::Ok(Files::new(parent, sha, list, &collapsed))
        });
        self._commit_load = Some(cx.spawn(async move |v, cx| {
            let files = task.await.map_err(|e| format!("Couldn't read this commit: {e}"));
            v.update(cx, |v, cx| {
                v.commit_files = Some(files);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Opens file `ix` of the shown files' diff, in Files changed. On the whole pull request
    /// (not one commit) its lines take comments.
    pub fn open_ix(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(Ok(f)) = self.shown_files() else { return };
        let Some(c) = f.list.get(ix).cloned() else { return };
        let (base, head) = (f.base.clone(), f.head.clone());
        let (base_for_hunks, head_for_hunks) = (base.clone(), head.clone());
        let (root, email) = (self.repo.read(cx).root.clone(), self.repo.read(cx).user_email.clone());
        let left = if c.status == FileStatus::Added { Rev::Empty } else { Rev::Commit(base) };
        let right = if c.status == FileStatus::Deleted { Rev::Empty } else { Rev::Commit(head) };
        let spec = DiffSpec { path: c.path.clone(), old_path: c.orig_path.clone(), left, right, back: None };
        // Between two commits: the lines of the newest one, as GitHub's own diff has them.
        let whole = match &self.files {
            Some(Ok(all)) if self.between.is_some() => (all.base.clone(), all.head.clone()),
            _ => (base_for_hunks.clone(), head_for_hunks.clone()),
        };
        let part = self.between.is_some();
        let commentable = !self.in_commit() && whole.1 == head_for_hunks;
        let (base_for_hunks, head_for_hunks) = whole;
        let (font, done) = (self.font_size, self.reviewed.contains(&c.path));
        self.diff_commit = self.scope();
        let (me, path) = (cx.entity().downgrade(), c.path.clone());
        let annotate: crate::diff_view::Annotate = Rc::new(move |old, new, window, cx| me.upgrade()?.update(cx, |v, cx| v.line_thread(&path, old.filter(|_| !part), new, window, cx)));
        let diff = cx.new(|cx| {
            let mut d = DiffView::new(root, spec, email, false, font, cx);
            d.commentable = commentable;
            d.new_side_only = part;
            d.review = commentable.then_some(done);
            d.history = false;
            d.annotate = commentable.then_some(annotate);
            d
        });
        let path = c.path.clone();
        self._diff_sub = Some(cx.subscribe(&diff, move |v, _, ev: &CommentOn, cx| v.comment_on(&path, ev, cx)));
        // The diff's own buttons (open the file, the layout switches…) go to the workspace.
        self._diff_req_sub = Some(cx.subscribe(&diff, |v, _, ev: &Request, cx| {
            let fwd = match ev {
                // Its header's Mark reviewed: this pull request's check, not the working tree's.
                Request::MarkReviewed { path, .. } => {
                    let path = path.clone();
                    return if v.reviewed.contains(&path) { v.toggle_reviewed(&path, cx) } else { v.mark_reviewed(&path, cx) };
                }
                Request::OpenFile { path, line, preview } => Request::OpenFile { path: path.clone(), line: *line, preview: *preview },
                Request::OpenAt { path, line, cols } => Request::OpenAt { path: path.clone(), line: *line, cols: cols.clone() },
                Request::PreviewRev { rev, path } => Request::PreviewRev { rev: rev.clone(), path: path.clone() },
                Request::OpenDefault(p) => Request::OpenDefault(p.clone()),
                Request::BlameShown(on) => Request::BlameShown(*on),
                Request::ChangesOnlyShown(on) => Request::ChangesOnlyShown(*on),
                Request::InlineShown(on) => Request::InlineShown(*on),
                Request::Message(m) => Request::Message(m.clone()),
                Request::Error(m) => Request::Error(m.clone()),
                _ => return,
            };
            cx.emit(fwd);
        }));
        if self.line_box.as_ref().is_some_and(|b| b.path != c.path) {
            self.line_box = None;
        }
        (self.file, self.at_folder) = (Some(c.path.clone()), None);
        // Where GitHub takes comments: the parts of the diff as git cuts them.
        if commentable {
            let (root, path, d) = (self.repo.read(cx).root.clone(), c.path.clone(), diff.downgrade());
            let task = cx.background_executor().spawn(async move { gh::hunks(&root, &base_for_hunks, &head_for_hunks, &path) });
            cx.spawn(async move |_, cx| {
                let h = task.await;
                d.update(cx, |d, cx| {
                    d.git_hunks = Some(h);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        self.diff = Some(diff);
        cx.notify();
    }

    /// Opens the file of a pending comment.
    fn open_path(&mut self, path: &str, cx: &mut Context<Self>) {
        self.between = None;
        self.set_tab(Tab::Files, cx);
        let ix = match self.shown_files() {
            Some(Ok(f)) => f.list.iter().position(|c| c.path == path),
            _ => None,
        };
        if let Some(ix) = ix {
            self.review_at = None;
            self.open_ix(ix, cx);
        }
    }

    /// Line comments on `path` (sent and pending).
    pub fn comments_on(&self, path: &str) -> usize {
        let sent = match &self.detail {
            Some(Ok((_, lines))) => lines.iter().filter(|l| l.path == path).count(),
            _ => 0,
        };
        sent + self.pending.iter().filter(|p| p.path == path).count()
    }

    /// How many of the pull request's files are checked off, and how many there are.
    pub fn review_progress(&self) -> (usize, usize) {
        match &self.files {
            Some(Ok(f)) => (f.list.iter().filter(|c| self.reviewed.contains(&c.path)).count(), f.list.len()),
            _ => (0, 0),
        }
    }

    fn keep_ticks(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(f)) = &self.files else { return };
        let (root, scope, head, ticks) = (self.repo.read(cx).root.clone(), format!("pr-{}", self.number), f.head.clone(), self.reviewed.clone());
        self._ticks = Some(cx.background_executor().spawn(async move { crate::ticks::keep(&root, &scope, &head, &ticks) }));
    }

    /// Checks `path` off, or takes the check back.
    pub fn toggle_reviewed(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.reviewed.remove(path) {
            self.reviewed.insert(path.to_string());
        }
        self.keep_ticks(cx);
        // The diff's header shows the check too.
        let done = self.reviewed.contains(path);
        if let Some(d) = self.diff.clone().filter(|d| d.read(cx).spec.path == path) {
            d.update(cx, |d, cx| {
                d.review = d.review.map(|_| done);
                cx.notify();
            });
        }
        cx.notify();
    }

    /// Checks `path` off and opens the next file (in the tree's order) not yet reviewed.
    pub fn mark_reviewed(&mut self, path: &str, cx: &mut Context<Self>) {
        self.reviewed.insert(path.to_string());
        self.keep_ticks(cx);
        let Some(Ok(f)) = self.shown_files() else { return };
        let order: Vec<usize> = f.rows.iter().filter_map(|r| if let FileRow::File { ix, .. } = r { Some(*ix) } else { None }).collect();
        let at = order.iter().position(|&i| f.list[i].path == path).map_or(0, |p| p + 1);
        let next = order[at..].iter().chain(&order[..at]).copied().find(|&i| !self.reviewed.contains(&f.list[i].path));
        match next {
            Some(ix) => self.open_ix(ix, cx),
            None => {
                cx.emit(Request::Message("Every file is reviewed".into()));
                cx.notify();
            }
        }
    }

    /// The rows of the tree as shown: the matching files (flat) while it's filtered.
    fn shown_rows(&mut self, cx: &App) -> Vec<FileRow> {
        let q = self.filter.read(cx).text();
        if !q.trim().is_empty() {
            return self.matching(q.trim()).map(|m| m.iter().map(|&ix| FileRow::File { ix, depth: 0 }).collect()).unwrap_or_default();
        }
        match self.shown_files() {
            Some(Ok(f)) => f.rows.clone(),
            _ => Vec::new(),
        }
    }

    /// The folder of the tree the keyboard is on, and whether it's open.
    fn on_folder(&mut self, cx: &App) -> Option<(String, bool)> {
        let at = self.at_folder.clone()?;
        self.shown_rows(cx).into_iter().find_map(|r| match r {
            FileRow::Folder { key, open, .. } if key == at => Some((key, open)),
            _ => None,
        })
    }

    /// ↓ / ↑: the next or previous folder or file, kept in view. A folder only takes the
    /// keyboard: the diff changes at the next file.
    fn step_file(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.shown_rows(cx);
        let Some(Ok(f)) = self.shown_files() else { return };
        let file = self.file.as_ref().and_then(|p| f.list.iter().position(|c| c.path == *p));
        let Some(to) = step_row(&rows, &f.list, self.at_folder.as_deref(), file, by) else { return };
        match &rows[to] {
            FileRow::Folder { key, .. } => self.at_folder = Some(key.clone()),
            // Back on the file already shown: its diff stays as it is.
            FileRow::File { ix, .. } if file == Some(*ix) && self.diff.is_some() => self.at_folder = None,
            FileRow::File { ix, .. } => self.open_ix(*ix, cx),
        }
        self.tree_scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// → on a closed folder: open it. ← on an open one: close it; on a file or a closed folder:
    /// go up to the folder it is in.
    fn fold_key(&mut self, open: bool, cx: &mut Context<Self>) {
        let path = match self.on_folder(cx) {
            Some((key, is_open)) if is_open != open => return self.toggle_folder(&key, cx),
            Some((key, _)) => Some(key),
            None => self.file.clone(),
        };
        let rows = self.shown_rows(cx);
        if let Some(i) = path.filter(|_| !open).and_then(|p| folder_holding(&rows, &p))
            && let FileRow::Folder { key, .. } = &rows[i]
        {
            self.at_folder = Some(key.clone());
            self.tree_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// j/k in the Commits list: the cursor moves; Enter opens that commit.
    fn step_commit(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = match &self.detail {
            Some(Ok((d, _))) => d.commits.len(),
            _ => 0,
        };
        self.commit_cursor = (self.commit_cursor as isize + by).clamp(0, n as isize - 1).max(0) as usize;
        cx.notify();
    }

    /// The layout switches, changed in another diff: this one follows.
    pub fn diff_changes_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(d) = &self.diff {
            d.update(cx, |d, cx| d.set_changes_only(on, cx));
        }
    }

    pub fn diff_inline(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(d) = &self.diff {
            d.update(cx, |d, cx| d.set_inline(on, cx));
        }
    }

    pub fn commit_label(&self) -> Option<String> {
        let sha = self.commit.as_ref()?;
        let Some(Ok((d, _))) = &self.detail else { return Some(sha[..7.min(sha.len())].to_string()) };
        d.commits.iter().find(|c| &c.oid == sha).map(|c| format!("{} {}", &c.oid[..7.min(c.oid.len())], c.message_headline))
    }

    /// The diff draws what's under its lines again.
    fn refresh_notes(&mut self, cx: &mut Context<Self>) {
        let marked = self.line_box.as_ref().filter(|b| Some(&b.path) == self.file.as_ref()).map(|b| (b.new_side, b.start.unwrap_or(b.line), b.line));
        if let Some(d) = &self.diff {
            d.update(cx, |d, cx| {
                d.marked = marked;
                d.remeasure(cx);
            });
        }
        cx.notify();
    }

    /// Runs a `gh` action in the background; once done, `ok`, the page read again and the lists told.
    fn act(&mut self, label: &str, op: impl FnOnce(&std::path::Path) -> anyhow::Result<String> + Send + 'static, ok: impl FnOnce(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        self.act_full(label, op, ok, |_, _| {}, cx);
    }

    /// `act`, and `failed` when GitHub refuses.
    fn act_full(
        &mut self,
        label: &str,
        op: impl FnOnce(&std::path::Path) -> anyhow::Result<String> + Send + 'static,
        ok: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        failed: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        // Already sending (⌘Enter pressed again, a second click): once is enough.
        if self.busy.is_some() {
            return;
        }
        let root = self.repo.read(cx).root.clone();
        self.busy = Some(label.to_string());
        let label = label.to_string();
        let task = cx.background_executor().spawn(async move { op(&root) });
        self._act = Some(cx.spawn(async move |v, cx| {
            let result = task.await;
            v.update(cx, |v, cx| {
                v.busy = None;
                v.busy_target = None;
                match result {
                    Ok(out) => {
                        let note = if out.contains("outside the diff") { format!(" ({out})") } else { String::new() };
                        cx.emit(Request::Message(format!("{label}: done{note}")));
                        ok(v, cx);
                        cx.emit(PrEvent::Changed);
                        v.refresh_detail(cx);
                    }
                    Err(e) => {
                        let e = e.to_string();
                        let hint = if e.contains("could not be resolved") { " — a comment is on a line outside the diff's changed parts: remove it from Finish your review and send again" } else { "" };
                        failed(v, cx);
                        cx.emit(Request::Error(format!("{label} failed: {e}{hint}")))
                    }
                }
                v.repo.update(cx, |r, cx| r.refresh_all(cx));
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// One 36-point bar: state, title, the branches, the size; Reload, Check out, GitHub.
    fn header(&self, d: &PrDetail, cx: &mut Context<Self>) -> impl IntoElement {
        let (state, color) = state_label(d);
        let button = |id: &'static str, icon: &'static str, tip: &'static str| ui::icon_button(id, icon).debug_selector(move || id.to_string()).tooltip(ui::tooltip(tip));
        let url = d.url.clone();
        let tip = format!("{} wants to merge {} into {}", d.author.login, d.head_ref_name, d.base_ref_name);
        let check = match gh::checks(&d.status_check_rollup) {
            Checks::Passing => Some(("✓", theme::success())),
            Checks::Failing => Some(("✗", theme::danger())),
            Checks::Pending => Some(("●", theme::warning())),
            Checks::None => None,
        };
        ui::bar()
            .id("pr-header")
            .h(crate::theme::h_header())
            .gap(px(8.))
            .px(px(12.))
            .bg(theme::bg_editor())
            .whitespace_nowrap()
            .tooltip(ui::tooltip_text(tip))
            .child(ui::pill(state, color))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(theme::fg_bright()).font_weight(FontWeight::SEMIBOLD).text_size(theme::text_lg()).child(format!("{} #{}", d.title, d.number)))
            .child(div().flex_none().font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{} → {}", d.head_ref_name, d.base_ref_name)))
            .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::success()).child(format!("+{}", d.additions)))
            .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::danger()).child(format!("−{}", d.deletions)))
            .when_some(check, |el, (c, color)| el.child(div().flex_none().text_size(theme::text_sm()).text_color(color).child(c)))
            .child(div().flex_1())
            .child(if self.reloading {
                div().id("pr-reloading").debug_selector(|| "pr-reloading".into()).size(theme::row_h()).flex().flex_none().items_center().justify_center().child(crate::pr_panel::spinner("pr-reload-spin", 14.)).into_any_element()
            } else {
                button("pr-reload", "refresh", "Read it again from GitHub: comments, checks, files").on_click(cx.listener(|v, _, _, cx| v.reload(cx))).into_any_element()
            })
            .child(button("pr-checkout", "arrow-down", "Check out this pull request's branch").on_click(cx.listener(|v, _, _, cx| {
                let n = v.number;
                v.act("Check out", move |root| gh::checkout(root, n), |_, _| {}, cx);
            })))
            .child(button("pr-browser", "globe", "Open on GitHub").on_click(cx.listener(move |_, _, _, _| open_url(&url))))
    }

    /// Its branch here is ahead of GitHub's: says so, with Push.
    fn render_unpushed(&self, d: &PrDetail, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.unpushed;
        if n == 0 || d.state != "OPEN" {
            return None;
        }
        let branch = d.head_ref_name.clone();
        let pushing = self.sending("push");
        Some(
            div()
                .id("pr-unpushed")
                .debug_selector(|| "pr-unpushed".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .border_b_1()
                .border_color(theme::border())
                .bg(theme::soft(theme::warning()))
                .child(ui::small_icon("arrow-up", theme::warning()))
                .child(div().flex_1().text_color(theme::fg()).child(format!("origin/{branch} is {n} {} behind your local {branch}: this pull request doesn't have {} yet.", if n == 1 { "commit" } else { "commits" }, if n == 1 { "it" } else { "them" })))
                .child(self.send_button("pr-push", "Push", "Pushing…", "push", Btn::Secondary).h(theme::row_h()).px(px(8.)).when(!pushing, |b| {
                    b.on_click(cx.listener(move |v, _, _, cx| {
                        let branch = branch.clone();
                        if v.busy.is_none() {
                            v.busy_target = Some("push".into());
                        }
                        v.act("Push", move |root| gh::push(root, &branch), |v, cx| v.reload(cx), cx);
                    }))
                }))
                .into_any_element(),
        )
    }
}

/// The pull request's state, as its badge says it.
fn state_label(d: &PrDetail) -> (&'static str, Hsla) {
    match (d.state.as_str(), d.is_draft) {
        ("MERGED", _) => ("Merged", crate::pr_panel::merged()),
        ("CLOSED", _) => ("Closed", theme::danger()),
        (_, true) => ("Draft", theme::fg_muted()),
        _ => ("Open", theme::success()),
    }
}

fn open_url(url: &str) {
    if !url.is_empty() {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
}

/// A button of the review: `Btn::Primary` for the one that finishes it.
fn action_button(id: &'static str, label: impl Into<SharedString>, kind: Btn) -> Stateful<Div> {
    ui::button(id, label, None, kind).debug_selector(move || id.to_string())
}

impl Focusable for PrView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PrView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sel.begin_frame();
        let base = div()
            .id("pr-view")
            .debug_selector(|| "pr-view".into())
            .key_context(self.key_context(window, cx).as_str())
            .track_focus(&self.focus)
            .on_action(cx.listener(|v, _: &NextFile, _, cx| if v.listing_commits() { v.step_commit(1, cx) } else { v.step_file(1, cx) }))
            .on_action(cx.listener(|v, _: &PrevFile, _, cx| if v.listing_commits() { v.step_commit(-1, cx) } else { v.step_file(-1, cx) }))
            .on_action(cx.listener(|v, _: &OpenItem, _, cx| {
                let sha = match &v.detail {
                    Some(Ok((d, _))) if v.listing_commits() => d.commits.get(v.commit_cursor).map(|c| c.oid.clone()),
                    _ => None,
                };
                if let Some(sha) = sha {
                    v.pick_commit(Some(sha), cx);
                } else if let Some((key, _)) = v.on_folder(cx).filter(|_| !v.listing_commits()) {
                    v.toggle_folder(&key, cx);
                }
            }))
            // Not from inside the diff: its ← and → aren't the tree's.
            .when(self.focus.is_focused(window) && !self.listing_commits(), |d| {
                d.on_action(cx.listener(|v, _: &Expand, _, cx| v.fold_key(true, cx))).on_action(cx.listener(|v, _: &Collapse, _, cx| v.fold_key(false, cx)))
            })
            .on_action(cx.listener(|_, _: &Preview, w, cx| w.dispatch_action(Box::new(OpenItem), cx)))
            .on_action(cx.listener(|v, _: &ReviewFile, _, cx| {
                if let Some(path) = v.file.clone().filter(|_| v.diff.is_some() && v.on_folder(cx).is_none()) {
                    v.mark_reviewed(&path, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &CopyPrText, _, cx| {
                let text = v.sel.text();
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    cx.emit(Request::Message("Copied".into()));
                }
            }))
            // A press starts afresh (a drag selects anew); the page takes the keyboard so ⌘C
            // reaches it (a box clicked takes it back right after).
            .capture_any_mouse_down(cx.listener(|v, _, window, cx| {
                if v.sel.has_selection() {
                    v.sel.clear();
                    cx.notify();
                }
                window.focus(&v.focus, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_editor())
            .text_size(theme::text_md());
        let (d, lines) = match &self.detail {
            None => {
                return base
                    .child(
                        div()
                            .debug_selector(|| "pr-tab-loading".into())
                            .size_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(16.))
                            .child(crate::pr_panel::fetching("pr-tab-loading", true))
                            .child(div().text_color(theme::fg_bright()).text_size(theme::text_xl()).font_weight(FontWeight::SEMIBOLD).child(format!("Loading pull request #{}", self.number)))
                            .child(div().text_color(theme::fg_muted()).child("Downloading its conversation, checks and commits from GitHub…")),
                    )
                    .into_any_element();
            }
            Some(Err(e)) => {
                let retry = action_button("pr-retry", "Retry", Btn::Secondary).on_click(cx.listener(|v, _, _, cx| v.reload(cx)));
                return base.child(ui::empty_state("warning", format!("Couldn't read pull request #{}", self.number), e.clone()).child(retry)).into_any_element();
            }
            Some(Ok((d, l))) => (d.clone(), l.clone()),
        };
        let n_files = match &self.files {
            Some(Ok(f)) => f.list.len().to_string(),
            Some(Err(_)) => "!".into(),
            None => "…".into(),
        };
        let tab = |id: &'static str, label: &'static str, n: String, which: Tab, on: bool, cx: &mut Context<Self>| {
            ui::tab(id, label, on).debug_selector(move || id.to_string()).child(ui::count(n)).on_click(cx.listener(move |v, _, _, cx| v.set_tab(which, cx)))
        };
        let root = self.repo.read(cx).root.clone();
        let body: AnyElement = match self.tab {
            Tab::Conversation => self.render_conversation(&root, &d, &lines, window, cx).into_any_element(),
            Tab::Commits if self.commit.is_some() => {
                let label = self.commit_label().unwrap_or_default();
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        ui::bar()
                            .gap(px(8.))
                            .child(
                                ui::button("pr-commit-back", "Commits", Some("chevron-left"), Btn::Ghost)
                                    .debug_selector(|| "pr-commit-back".into())
                                    .h(theme::row_h())
                                    .px(px(8.))
                                    .on_click(cx.listener(|v, _, _, cx| v.pick_commit(None, cx))),
                            )
                            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(label)),
                    )
                    .child(div().flex_1().min_h_0().child(self.render_files(window, cx)))
                    .into_any_element()
            }
            Tab::Commits => self.render_commits(&d, cx).into_any_element(),
            Tab::Files => self.render_files(window, cx),
        };
        let tc = self.tab;
        let n_pending = self.pending.len();
        base.child(self.header(&d, cx))
            .children(self.render_unpushed(&d, cx))
            .children(self.render_batch(cx))
            .child(
                ui::bar()
                    .child(tab("pr-tab-conversation", "Conversation", (d.comments.len() + d.reviews.len() + lines.len()).to_string(), Tab::Conversation, tc == Tab::Conversation, cx))
                    .child(tab("pr-tab-commits", "Commits", d.commits.len().to_string(), Tab::Commits, tc == Tab::Commits, cx))
                    .child(tab("pr-tab-files", "Files changed", n_files, Tab::Files, tc == Tab::Files, cx))
                    .child(div().flex_1())
                    .child(
                        ui::button("pr-review", if n_pending > 0 { format!("Finish your review ({n_pending})") } else { "Review changes".into() }, None, Btn::Primary)
                            .debug_selector(|| "pr-review".into())
                            .h(theme::row_h())
                            .px(px(8.))
                            .gap(px(4.))
                            .tooltip(ui::tooltip("Finish your review: send the pending comments, comment, approve or request changes"))
                            .on_click(cx.listener(|v, ev: &ClickEvent, window, cx| {
                                v.review_at = if v.review_at.is_some() { None } else { Some(point(ev.position().x.max(gpui::px(520.)), ev.position().y + gpui::px(14.))) };
                                if v.review_at.is_some() {
                                    window.focus(&v.input.focus_handle(cx), cx);
                                }
                                cx.notify();
                            }))
                            .child(ui::small_icon("chevron-down", theme::on(theme::accent()))),
                    ),
            )
            .child(div().flex_1().min_h_0().min_w_0().overflow_hidden().child(body))
            .when_some(self.review_at, |el, at| el.child(self.render_review_box(at, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Files;
    use crate::git::{Change, FileStatus};
    use std::collections::HashSet;

    #[test]
    fn a_thirty_thousand_file_pull_request_lists_at_once() {
        let list: Vec<Change> = (0..30_000).map(|i| Change { path: format!("src/m{}/d{}/file{i}.ts", i % 40, i % 300), orig_path: None, status: FileStatus::Modified }).collect();
        let t = std::time::Instant::now();
        let f = Files::new(String::new(), String::new(), list, &HashSet::new());
        let built = t.elapsed();
        assert_eq!(f.list.len(), 30_000);
        assert!(f.rows.len() > 30_000, "folders and files");
        // Folding a folder rebuilds the rows on the main thread: it must stay quick.
        let t = std::time::Instant::now();
        let rows = crate::commit_view::file_rows(&f.list, true, &HashSet::from(["src".to_string()]));
        let folded = t.elapsed();
        assert_eq!(rows.len(), 1, "everything under src is hidden");
        assert!(built.as_millis() < 1500 && folded.as_millis() < 500, "built in {built:?}, folded in {folded:?}");
        eprintln!("30k files: built {built:?}, folded {folded:?}");
    }
}
