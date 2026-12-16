//! The Git tab (History mode's stage): a toolbar, the history as a table, and the picked
//! commit's details and diff below it. The branches tree is on its left, or (with
//! `set_tree_hidden`) in the sidebar, where the workspace draws `refs`.
//! "Local changes" at the top of the history stages, discards and commits, like the Review queue.

use super::refs::{Act, FormKind, InlineKind, RefsTree, Reveal, git_act};
use super::{graph_cell_h, in_checkout};
use crate::commit_view::CommitView;
use crate::diff_edit::DiffEditView;
use crate::diff_view::DiffView;
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::git::{self, Change, FileStatus, Rev};
use crate::request::DiffSpec;
use crate::repo::Repo;
use crate::request::Request;
use crate::ui::px;
use crate::{theme, ui, util};
use gpui::prelude::*;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui::*;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

actions!(git_view, [Up, Down, Open]);

pub fn bind_keys() {
    let c = Some("GitView");
    crate::keybindings::collect([
        crate::keybindings::kb("up", Up, c),
        crate::keybindings::kb("down", Down, c),
        crate::keybindings::kb("enter", Open, c),
    ]);
}

/// While the tab is open, remotes are fetched this often (quietly), so ahead/behind stay true.
const AUTO_FETCH: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Narrower than this, the table drops its author and date columns.
const WIDE: f32 = 640.;
/// A history row's height; the graph's lines run the whole of it.
const ROW_H: f32 = 30.;
/// The author and age columns of the history.
const AUTHOR_W: f32 = 120.;
const AGE_W: f32 = 36.;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Left,
    Bottom,
}

/// What dropping `dragged` on the label `target` asks: merge, or (⌥) rebase.
fn git_refs_drop_branch(v: &GitView, dragged: &str, target: &str, rebase: bool, cx: &App) -> Act {
    super::refs::drop_branch_act(&v.repo.read(cx).branch_label(), dragged, target, rebase)
}

/// A commit being dragged in the history, or a branch's label.
#[derive(Clone)]
struct DraggedCommit {
    sha: String,
    subject: String,
}

#[derive(Clone)]
struct DraggedBranch(String);

pub struct GitView {
    focus: FocusHandle,
    pub repo: Entity<Repo>,
    pub refs: Entity<RefsTree>,
    search: Entity<Editor>,
    selected: Option<usize>,
    /// "Local changes" is picked instead of a commit.
    pub local: bool,
    pub details: Option<Entity<CommitView>>,
    pub diff: Option<Entity<DiffView>>,
    /// An unstaged change's diff: editable, its hunks and lines staged from there.
    pub edit: Option<Entity<DiffEditView>>,
    /// The change shown: (staged, path).
    change: Option<(bool, String)>,
    pub commit_msg: Entity<Editor>,
    amend: bool,
    /// The user answered the warning about committing on the default branch.
    branch_ok: bool,
    /// A commit to select once the history (just widened to every branch) has it.
    pending: Option<String>,
    _auto_fetch: Task<()>,
    fetch_task: Option<Task<()>>,
    pub font_size: f32,
    left_w: f32,
    /// The details' share of the height under the toolbar.
    bottom: f32,
    drag: Option<Drag>,
    /// The branches tree is not drawn here: the sidebar shows `refs`.
    tree_hidden: bool,
    /// The branch filter's menu: where it hangs, and the local and remote branches to pick from.
    scope: Option<(Point<Pixels>, Vec<String>, Vec<String>)>,
    scroll: UniformListScrollHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    _subs: Vec<Subscription>,
    _detail_subs: Vec<Subscription>,
}

impl EventEmitter<Request> for GitView {}

impl GitView {
    pub fn new(repo: Entity<Repo>, font_size: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let refs = cx.new(|cx| {
            let mut t = RefsTree::new(repo.clone(), cx);
            t.load_prs(cx);
            t
        });
        let search = cx.new(|cx| {
            let mut ed = Editor::new(EditorMode::SingleLine, cx);
            ed.placeholder = "Search: message, author or hash; text: regex: path:".into();
            ed
        });
        let coauthors = Rc::new(std::cell::RefCell::new(git::more::CoAuthors::new(repo.read(cx).root.clone(), repo.read(cx).user_email.clone())));
        let commit_msg = cx.new(|cx| {
            let mut ed = Editor::new(EditorMode::MultiLine, cx);
            ed.placeholder = "Message (⌘Enter to commit)".into();
            ed.wrap = true;
            ed.suggest = Some(git::more::CoAuthors::hook(&coauthors));
            ed
        });
        let subs = vec![
            cx.observe_in(&repo, window, |v, _, window, cx| {
                if let Some(sha) = v.pending.clone()
                    && let Some(ix) = v.repo.read(cx).commits.iter().position(|c| c.sha == sha)
                {
                    v.pending = None;
                    v.select(ix, cx);
                }
                // A search set from outside (the `find` command) shows in the box, unless it is being typed in.
                let q = v.repo.read(cx).graph_search.clone().unwrap_or_default();
                if q != v.search.read(cx).text().trim() && !v.search.read(cx).is_focused(window) {
                    v.search.update(cx, |e, cx| e.set_text(&q, cx));
                }
                cx.notify();
            }),
            cx.subscribe_in(&refs, window, |v, _, Reveal(rev), window, cx| v.reveal(rev, window, cx)),
            cx.subscribe_in(&commit_msg, window, |v, _, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Submit => v.commit(false, window, cx),
                EditorEvent::Changed => cx.notify(),
                _ => {}
            }),
            cx.subscribe_in(&search, window, |v, input, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Changed | EditorEvent::Submit => {
                    let q = input.read(cx).text().trim().to_string();
                    // The `find` command sets the search too: nothing to do when it is already so.
                    if v.repo.read(cx).graph_search.clone().unwrap_or_default() == q {
                        return;
                    }
                    v.selected = None;
                    v.repo.update(cx, |r, cx| {
                        r.graph_search = (!q.is_empty()).then_some(q);
                        r.refresh_log(cx);
                    });
                }
                EditorEvent::Cancel => {
                    input.update(cx, |e, cx| e.set_text("", cx));
                    window.focus(&v.focus, cx);
                }
                _ => {}
            }),
        ];
        Self {
            focus: cx.focus_handle(),
            repo,
            refs,
            search,
            selected: None,
            local: false,
            details: None,
            diff: None,
            edit: None,
            change: None,
            commit_msg,
            amend: false,
            branch_ok: false,
            pending: None,
            _auto_fetch: cx.spawn(async move |v, cx| loop {
                cx.background_executor().timer(AUTO_FETCH).await;
                if v.update(cx, |v, cx| v.fetch_quietly(cx)).is_err() {
                    break;
                }
            }),
            fetch_task: None,
            font_size,
            left_w: 240.,
            bottom: 0.42,
            drag: None,
            tree_hidden: false,
            scope: None,
            scroll: UniformListScrollHandle::new(),
            bounds: Default::default(),
            _subs: subs,
            _detail_subs: Vec::new(),
        }
    }

    /// The commit picked in the table (tests).
    #[cfg(test)]
    pub fn selected_commit(&self) -> Option<usize> {
        self.selected
    }

    pub fn title(&self, cx: &App) -> String {
        format!("Git: {}", self.repo.read(cx).name())
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    /// Picks a commit: its details below, no file open yet.
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(sha) = self.repo.read(cx).commits.get(ix).map(|c| c.sha.clone()) else { return };
        self.selected = Some(ix);
        self.local = false;
        self.edit = None;
        self.change = None;
        let root = self.repo.read(cx).root.clone();
        let details = cx.new(|cx| {
            let mut v = CommitView::new(root, sha, cx);
            v.compact = true;
            v
        });
        // The commit's files open their diff beside it, not in another tab.
        self._detail_subs = vec![cx.subscribe(&details, |v, _, req: &Request, cx| match req {
            Request::OpenDiff { spec, .. } => {
                let (root, email) = (v.repo.read(cx).root.clone(), v.repo.read(cx).user_email.clone());
                let mut spec = spec.clone();
                spec.back = None;
                let font = v.font_size;
                v.diff = Some(cx.new(|cx| DiffView::new(root, spec, email, false, font, cx)));
                cx.notify();
            }
            Request::OpenCommit(sha) => cx.emit(Request::OpenCommit(sha.clone())),
            Request::OpenFile { path, line, preview } => cx.emit(Request::OpenFile { path: path.clone(), line: *line, preview: *preview }),
            Request::FileHistory(p) => cx.emit(Request::FileHistory(p.clone())),
            Request::OpenDefault(p) => cx.emit(Request::OpenDefault(p.clone())),
            Request::Message(m) => cx.emit(Request::Message(m.clone())),
            Request::Error(e) => cx.emit(Request::Error(e.clone())),
            _ => {}
        })];
        self.details = Some(details);
        // In a file's history the commit's change to that file opens beside the details.
        self.diff = self.history_spec(ix, cx).map(|spec| {
            let (root, email, font) = (self.repo.read(cx).root.clone(), self.repo.read(cx).user_email.clone(), self.font_size);
            cx.new(|cx| DiffView::new(root, spec, email, false, font, cx))
        });
        self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        cx.notify();
    }

    /// In a file's history: that file's change in the commit at `ix` (under the name it had then).
    fn history_spec(&self, ix: usize, cx: &App) -> Option<DiffSpec> {
        let repo = self.repo.read(cx);
        let ((file, names), c) = (repo.graph_file.as_ref()?, repo.commits.get(ix)?);
        let path = names.get(&c.sha).cloned().unwrap_or(file.clone());
        let older = repo.commits.get(ix + 1).and_then(|o| names.get(&o.sha)).filter(|o| **o != path).cloned();
        // The oldest commit listed is where the file was added.
        let left = match c.parents.first() {
            Some(p) if ix + 1 < repo.commits.len() => Rev::Commit(p.clone()),
            _ => Rev::Empty,
        };
        Some(DiffSpec { path, old_path: older, left, right: Rev::Commit(c.sha.clone()), back: None })
    }

    /// Fetches every remote without a word (no output, no message), then refreshes.
    pub fn fetch_quietly(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        if repo.busy.is_some() || repo.refs.remotes.is_empty() || self.fetch_task.is_some() {
            return;
        }
        let root = repo.root.clone();
        let fetch = cx.background_executor().spawn(async move { git::run(&root, &["fetch", "--all", "--prune", "--quiet"]) });
        self.fetch_task = Some(cx.spawn(async move |v, cx| {
            let _ = fetch.await;
            v.update(cx, |v, cx| {
                v.fetch_task = None;
                v.refs.update(cx, |t, cx| t.load_prs(cx));
                v.repo.update(cx, |r, cx| {
                    r.refresh_status(cx);
                    r.refresh_log(cx);
                });
            })
            .ok();
        }));
    }

    /// The branches tree is not drawn in the tab (the sidebar shows `refs`), or is.
    pub fn set_tree_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.tree_hidden != hidden {
            self.tree_hidden = hidden;
            cx.notify();
        }
    }

    /// Lists only the commits that touched this path (relative to the repository), as
    /// `git log -- path`; None lists everything again.
    pub fn set_path_filter(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        self.selected = None;
        self.details = None;
        self.diff = None;
        self.repo.update(cx, |r, cx| {
            r.graph_file = path.map(|p| (p, Default::default()));
            r.refresh_log(cx);
        });
        cx.notify();
    }

    /// Selects a commit, or the commit a branch, tag or stash points at, and scrolls to it. A
    /// commit the table doesn't list yet (another branch) widens the history to every branch first.
    pub fn reveal(&mut self, rev: &str, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo.read(cx).root.clone();
        let Ok(sha) = git::run(&root, &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")]).map(|s| s.trim().to_string()) else { return };
        window.focus(&self.focus, cx);
        let repo = self.repo.read(cx);
        if let Some(ix) = repo.commits.iter().position(|c| c.sha == sha) {
            return self.select(ix, cx);
        }
        if repo.graph_search.is_some() || repo.graph_file.is_some() {
            return cx.emit(Request::Message("Not in the commits listed: clear the search to see it".into()));
        }
        // Not in the branches shown: show them all, then select it.
        self.pending = Some(sha);
        self.repo.update(cx, |r, cx| {
            r.graph_all = true;
            r.graph_only.clear();
            r.refresh_log(cx);
        });
    }

    /// Right-click on a changed file.
    fn change_menu(&self, staged: bool, conflicted: bool, c: &Change, cx: &App) -> Vec<super::refs::MenuItem> {
        super::refs::change_menu(&self.repo.read(cx).root, staged, conflicted, c)
    }

    fn open_commit_menu(&mut self, ix: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let repo = self.repo.read(cx);
        let Some(commit) = repo.commits.get(ix).cloned() else { return };
        let head = repo.status.head_oid.clone().unwrap_or_default();
        let in_checkout = in_checkout(&repo.commits, &head).0.get(ix).copied().unwrap_or(false);
        let items = self.refs.read(cx).commit_menu(&commit, in_checkout, cx);
        self.refs.update(cx, |t, cx| t.open_menu(items, at, cx));
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.repo.read(cx).commits.len();
        if n == 0 {
            return;
        }
        let ix = match self.selected {
            Some(i) => (i as isize + delta).clamp(0, n as isize - 1) as usize,
            None => 0,
        };
        self.select(ix, cx);
    }

    fn open_selected(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(sha) = self.selected.and_then(|i| self.repo.read(cx).commits.get(i)).map(|c| c.sha.clone()) {
            cx.emit(Request::OpenCommit(sha));
        }
    }

    /// Picks "Local changes": what's staged and not, and the commit box.
    pub fn select_local(&mut self, cx: &mut Context<Self>) {
        self.local = true;
        self.selected = None;
        self.details = None;
        self.diff = None;
        self.edit = None;
        self.change = None;
        self._detail_subs.clear();
        cx.notify();
    }

    /// A change's diff beside the lists: editable when it isn't staged yet.
    pub fn open_change(&mut self, staged: bool, c: &Change, window: &mut Window, cx: &mut Context<Self>) {
        let (root, email) = (self.repo.read(cx).root.clone(), self.repo.read(cx).user_email.clone());
        self.change = Some((staged, c.path.clone()));
        self.diff = None;
        self.edit = None;
        if matches!(c.status, FileStatus::Untracked | FileStatus::Conflicted) {
            // Nothing to compare with yet (or markers to resolve): the file itself.
            cx.emit(Request::OpenFile { path: root.join(&c.path), line: None, preview: true });
            return cx.notify();
        }
        let left = if staged && c.status != FileStatus::Added { Rev::Commit("HEAD".into()) } else if staged { Rev::Empty } else { Rev::Index };
        let right = match (staged, c.status) {
            (_, FileStatus::Deleted) => Rev::Empty,
            (true, _) => Rev::Index,
            (false, _) => Rev::Working,
        };
        let spec = DiffSpec { path: c.path.clone(), old_path: c.orig_path.clone(), left, right: right.clone(), back: None };
        if right == Rev::Working {
            let edit = cx.new(|cx| DiffEditView::new(root, spec, email, false, window, cx));
            self._detail_subs = vec![cx.subscribe_in(&edit, window, |_, _, req: &Request, _, cx| match req {
                Request::Message(m) => cx.emit(Request::Message(m.clone())),
                Request::Error(e) => cx.emit(Request::Error(e.clone())),
                Request::OpenFile { path, line, preview } => cx.emit(Request::OpenFile { path: path.clone(), line: *line, preview: *preview }),
                Request::FileHistory(p) => cx.emit(Request::FileHistory(p.clone())),
                _ => {}
            })];
            self.edit = Some(edit);
        } else {
            let font = self.font_size;
            self.diff = Some(cx.new(|cx| DiffView::new(root, spec, email, false, font, cx)));
        }
        cx.notify();
    }

    fn stage(&mut self, paths: Vec<String>, staged: bool, cx: &mut Context<Self>) {
        let initial = self.repo.read(cx).status.is_initial();
        self.repo.update(cx, |r, cx| {
            r.run_op(if staged { "Unstage" } else { "Stage" }, cx, move |root| {
                if staged { git::unstage(root, &paths, initial) } else { git::stage(root, &paths) }.map(|_| String::new())
            })
        });
    }

    /// Asks, then puts tracked files back as committed or staged; new files go to the Trash.
    fn discard(&mut self, c: &Change, cx: &mut Context<Self>) {
        let (path, untracked) = (c.path.clone(), c.status == FileStatus::Untracked);
        let repo = self.repo.downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: if untracked { format!("Move {} to the Trash?", ui::file_name(&path)) } else { format!("Discard the changes in {}?", ui::file_name(&path)) },
            detail: if untracked { "You can get it back from the Trash.".into() } else { "They can't be brought back.".into() },
            buttons: vec![if untracked { "Move to Trash".into() } else { "Discard".into() }],
            danger: true,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |_, _, cx| {
                let p = path.clone();
                repo.update(cx, |r, cx| {
                    r.run_op("Discard", cx, move |root| {
                        if untracked {
                            trash::delete(root.join(&p)).map_err(|e| anyhow::anyhow!("couldn't move {p} to the Trash: {e}"))?;
                            Ok(String::new())
                        } else {
                            git::discard(root, &[p]).map(|_| String::new())
                        }
                    })
                })
                .ok();
            }),
        }));
    }

    /// Commits what's staged (asks first when it looks like it holds secrets).
    pub fn commit(&mut self, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let msg = git::more::tidy_trailers(self.commit_msg.read(cx).text().trim());
        let (amend, root) = (self.amend, self.repo.read(cx).root.clone());
        if msg.is_empty() && !amend {
            return cx.emit(Request::Error("Write a commit message first".into()));
        }
        if self.repo.read(cx).status.staged.is_empty() && !amend {
            return cx.emit(Request::Error("Nothing staged: stage changes first".into()));
        }
        if !amend && !std::mem::take(&mut self.branch_ok) && let Some(branch) = git::more::default_branch_checked_out(&root) {
            let me = cx.entity().downgrade();
            return cx.emit(Request::Ask(crate::dialog::Ask {
                title: format!("Commit straight to {branch}?"),
                detail: format!("{branch} is the repository's main branch. A new branch keeps it clean for a pull request: your staged changes and message come along."),
                buttons: vec!["Create Branch…".into(), "Commit Anyway".into()],
                danger: false,
                cancel_default: false,
                cancel_label: None,
                output: None,
                on_answer: Rc::new(move |ix, window, cx| {
                    me.update(cx, |v, cx| {
                        if ix == 0 {
                            v.run(Act::Form(FormKind::NewBranch { start: "HEAD".into() }), window, cx);
                        } else {
                            v.branch_ok = true;
                            v.commit(confirmed, window, cx);
                        }
                    })
                    .ok();
                }),
            }));
        }
        let findings = if confirmed { Vec::new() } else { crate::secrets::scan_staged(&root) };
        if !findings.is_empty() {
            let me = cx.entity().downgrade();
            let lines: Vec<String> = findings.iter().take(6).map(|f| format!("• {}", f.describe())).collect();
            return cx.emit(Request::Ask(crate::dialog::Ask {
                title: "This commit may include secrets".into(),
                detail: lines.join("\n"),
                buttons: vec!["Commit Anyway".into()],
                danger: true,
                cancel_default: true,
                cancel_label: None,
                output: None,
                on_answer: Rc::new(move |_, window, cx| {
                    me.update(cx, |v, cx| v.commit(true, window, cx)).ok();
                }),
            }));
        }
        self.repo.update(cx, |r, cx| {
            r.run_op("Commit", cx, move |root| git::commit(root, &msg, amend, false))
        });
        self.commit_msg.update(cx, |e, cx| e.set_text("", cx));
        self.amend = false;
        self.edit = None;
        self.diff = None;
        self.change = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn render_local_row(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.repo.read(cx).status.clone();
        let (u, s, c) = (st.unstaged.len(), st.staged.len(), st.conflicts.len());
        let mut parts = Vec::new();
        if c > 0 {
            parts.push(format!("{c} conflict{}", if c == 1 { "" } else { "s" }));
        }
        if s > 0 {
            parts.push(format!("{s} staged"));
        }
        if u > 0 {
            parts.push(format!("{u} not staged"));
        }
        div()
            .id("git-local")
            .debug_selector(|| "git-local".into())
            .flex()
            .flex_none()
            .w_full()
            .items_center()
            .gap(px(8.))
            .h(px(ROW_H))
            .px(px(12.))
            .bg(if !self.local { theme::bg_editor() } else if focused { theme::selected_focused() } else { theme::selected() })
            .when(!self.local, |d| d.hover(|s| s.bg(theme::ghost_hover())))
            .border_b_1()
            .border_color(theme::border())
            .overflow_hidden()
            .whitespace_nowrap()
            .on_click(cx.listener(|v, _, _, cx| v.select_local(cx)))
            .child(div().flex_none().size(px(8.)).rounded(theme::r_sm()).border_2().border_color(theme::git_modified()))
            .child(div().flex_none().text_color(theme::fg_bright()).font_weight(FontWeight::MEDIUM).child("Local changes"))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(theme::fg_muted()).child(parts.join(", ")))
    }

    /// Merge / rebase / cherry-pick stopped: what's going on, how many conflicts are left, and
    /// the ways out. Continue waits until none are.
    fn render_banner(&self, op: &git::OpState, conflicts: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str, primary: bool| {
            ui::button(id, label, None, if primary { ui::Btn::Primary } else { ui::Btn::Secondary }).debug_selector(move || id.to_string()).h(theme::row_h()).px(px(8.))
        };
        let (kind, msg) = (op.kind, op.message.clone());
        let color = theme::git_conflict();
        div()
            .id("git-op-banner")
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(6.))
            .bg(theme::soft(color))
            .border_b_1()
            .border_color(theme::border())
            .child(ui::small_icon("warning", color))
            .child(div().id("git-op-detail").debug_selector(|| "git-op-detail".into()).flex_1().min_w(px(120.)).text_color(theme::fg_muted()).child(div().flex().flex_wrap().gap(px(6.)).child(div().text_color(theme::fg_bright()).font_weight(FontWeight::SEMIBOLD).child(op.label.clone())).child(if conflicts > 0 {
                format!("{conflicts} conflicted file{}: open {} from Local changes", if conflicts == 1 { "" } else { "s" }, if conflicts == 1 { "it" } else { "them" })
            } else {
                "No conflicts left".to_string()
            })))
            .child(
                button("git-op-continue", op.kind.continue_label(), true)
                    .when(conflicts > 0, |d| d.opacity(0.5).cursor_default().tooltip(ui::tooltip("Resolve the conflicts first")))
                    .when(conflicts == 0, |d| {
                        d.on_click(cx.listener(move |v, _, _, cx| {
                            let msg = msg.clone();
                            v.repo.update(cx, |r, cx| r.run_op("Continue", cx, move |root| git::continue_op(root, kind, &msg)));
                        }))
                    }),
            )
            .when(kind.can_skip(), |d| {
                d.child(button("git-op-skip", "Skip this commit", false).on_click(cx.listener(move |v, _, _, cx| v.repo.update(cx, |r, cx| r.run_op("Skip", cx, move |root| git::skip_op(root, kind))))))
            })
            .child(button("git-op-abort", "Abort", false).on_click(cx.listener(move |v, _, _, cx| v.repo.update(cx, |r, cx| r.run_op("Abort", cx, move |root| git::abort_op(root, kind))))))
    }

    fn render_changes(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.repo.read(cx).status.clone();
        let current = self.change.clone();
        let staged_n = st.staged.len();
        let clean = st.conflicts.is_empty() && st.unstaged.is_empty() && st.staged.is_empty();
        let section = |id: &'static str, title: &str, list: &[Change], staged: bool, cx: &mut Context<Self>| {
            let paths: Vec<String> = list.iter().map(|c| c.path.clone()).collect();
            let (all_label, all_icon) = if staged { ("Unstage all", "minus") } else { ("Stage all", "plus") };
            div()
                .flex()
                .flex_col()
                .flex_none()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(theme::row_h())
                        .px(px(8.))
                        .gap(px(6.))
                        .text_size(theme::text_sm())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::fg_dim())
                        .child(div().flex_1().flex().items_center().gap(px(6.)).child(title.to_string()).child(ui::count(list.len().to_string())))
                        .when(!list.is_empty() && id != "conflicts", |d| {
                            d.child(
                                ui::icon_button(SharedString::from(format!("{id}-all")), all_icon)
                                    .debug_selector(move || format!("{id}-all"))
                                    .tooltip(ui::tooltip(all_label))
                                    .on_click(cx.listener(move |v, _, _, cx| v.stage(paths.clone(), staged, cx))),
                            )
                        }),
                )
                .children(list.iter().map(|c| {
                    let on = current.as_ref().is_some_and(|(s, p)| *s == staged && *p == c.path);
                    let (c1, c2, c3, c4) = (c.clone(), c.clone(), c.clone(), c.clone());
                    let conflicted = id == "conflicts";
                    let sel = format!("{id}-{}", c.path);
                    ui::row(SharedString::from(sel.clone()), on, false)
                        .debug_selector(move || sel)
                        .group("change-row")
                        .relative()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .on_click(cx.listener(move |v, _, w, cx| {
                            if conflicted {
                                let path = v.repo.read(cx).root.join(&c1.path);
                                cx.emit(Request::OpenMergeEditor(path));
                            } else {
                                v.open_change(staged, &c1, w, cx);
                            }
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                            let items = v.change_menu(staged, conflicted, &c4, cx);
                            v.refs.update(cx, |t, cx| t.open_menu(items, ev.position, cx));
                        }))
                        .child(ui::change_cells(c.status, &c.path, None))
                        .child(
                            ui::hover_actions("change-row", on, theme::bg_editor())
                                .when(!staged && id != "conflicts", |d| {
                                    d.child(ui::icon_button(SharedString::from(format!("discard-{}", c.path)), "discard").tooltip(ui::tooltip("Discard")).on_click(cx.listener(move |v, _, _, cx| {
                                        cx.stop_propagation();
                                        v.discard(&c2, cx);
                                    })))
                                })
                                .child(ui::icon_button(SharedString::from(format!("toggle-{id}-{}", c.path)), if staged { "minus" } else { "plus" }).tooltip(ui::tooltip(if staged { "Unstage" } else { "Stage" })).on_click(cx.listener(move |v, _, _, cx| {
                                    cx.stop_propagation();
                                    v.stage(vec![c3.path.clone()], staged, cx);
                                }))),
                        )
                }))
        };
        div()
            .id("git-changes")
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .id("git-change-lists")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .when(clean, |d| d.child(ui::empty_state("check", "Nothing to commit", "The working tree is clean.").id("git-tab-clean").debug_selector(|| "git-tab-clean".into())))
                    .when(!clean, |d| {
                        d.when(!st.conflicts.is_empty(), |d| d.child(section("conflicts", "Conflicts", &st.conflicts, false, cx)))
                            .child(section("unstaged", "Not staged", &st.unstaged, false, cx))
                            .child(section("staged", "Staged", &st.staged, true, cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(6.))
                    .p(px(8.))
                    .border_t_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .id("git-commit-msg")
                            .debug_selector(|| "git-commit-msg".into())
                            .h(px(64.))
                            .p(px(8.))
                            .rounded(theme::r_md())
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(if self.commit_msg.read(cx).focus_target(cx).contains_focused(window, cx) { theme::focus_border() } else { theme::border_input() })
                            .text_size(theme::text_md())
                            .overflow_hidden()
                            .child(self.commit_msg.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("git-amend")
                                    .debug_selector(|| "git-amend".into())
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.amend = !v.amend;
                                        if v.amend && v.commit_msg.read(cx).text().trim().is_empty() {
                                            // Amending starts from the last commit's message.
                                            let root = v.repo.read(cx).root.clone();
                                            let last = git::run(&root, &["log", "-1", "--format=%B"]).unwrap_or_default();
                                            v.commit_msg.update(cx, |e, cx| {
                                                e.set_text(last.trim(), cx);
                                                e.go_to(0, 0, cx);
                                            });
                                        }
                                        cx.notify();
                                    }))
                                    .child(div().size(px(14.)).flex().items_center().justify_center().rounded(theme::r_sm()).border_1().border_color(theme::border_input()).when(self.amend, |d| d.bg(theme::accent()).text_color(theme::on(theme::accent())).child("✓")))
                                    .child("Amend the last commit"),
                            )
                            .child(div().flex_1())
                            .child({
                                // Git's advice: a subject of 50, at most 72, characters.
                                let n = self.commit_msg.read(cx).text().lines().next().unwrap_or("").chars().count();
                                div()
                                    .id("git-subject-len")
                                    .debug_selector(|| "git-subject-len".into())
                                    .flex_none()
                                    .text_size(theme::text_sm())
                                    .text_color(if n > 72 { theme::warning() } else { theme::fg_muted() })
                                    .tooltip(ui::tooltip("The subject's length: best under 50, at most 72"))
                                    .when(n > 0, |d| d.child(format!("{n}/72")))
                            })
                            .child(
                                ui::button("git-commit", if self.amend { "Amend".to_string() } else if staged_n > 0 { format!("Commit {staged_n}") } else { "Commit".to_string() }, Some("check"), ui::Btn::Primary)
                                    .debug_selector(|| "git-commit".into())
                                    .on_click(cx.listener(|v, _, w, cx| v.commit(false, w, cx))),
                            ),
                    ),
            )
    }

    fn run(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.refs.update(cx, |t, cx| t.run_act(act, window, cx));
    }

    fn render_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let repo = self.repo.read(cx);
        let st = repo.status.clone();
        let has_stash = !repo.refs.stashes.is_empty();
        let all = repo.graph_all;
        let graph_only_empty = repo.graph_only.is_empty();
        let busy = repo.busy.clone();
        let path_filter = repo.graph_file.as_ref().map(|f| f.0.clone());
        // Icon buttons (the tooltip says what they do); a count beside the arrows.
        let tool = |id: &'static str, icon: &'static str, count: Option<String>, tip: &'static str| {
            ui::button(id, "", Some(icon), ui::Btn::Ghost)
                .debug_selector(move || id.to_string())
                .h(theme::row_h())
                .px(px(6.))
                .tooltip(ui::tooltip(tip))
                .when_some(count, |d, n| d.child(ui::count(n)))
        };
        // Fetch, pull and push; stash and branch; then how the history is shown.
        let divider = || div().flex_none().w(px(1.)).h(px(16.)).mx(px(4.)).bg(theme::border());
        let head = ui::small_icon("check", theme::accent_text()).size(px(12.));
        ui::bar()
            .h_auto()
            .min_h(px(36.))
            .flex_wrap()
            .gap(px(2.))
            .py(px(4.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .mr(px(6.))
                    .max_w(px(300.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(div().flex().items_center().gap(px(6.)).pl(px(4.)).text_color(theme::fg_bright()).font_weight(FontWeight::SEMIBOLD).child(ui::repo_badge(&repo.name())).child(repo.name()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .min_w_0()
                            .h(theme::h_mini())
                            .pl(px(4.))
                            .pr(px(6.))
                            .rounded(theme::h_mini() / 2.)
                            .bg(theme::accent_soft())
                            .text_color(theme::accent_text())
                            .font_family(theme::mono_font())
                            .text_size(theme::text_sm())
                            .font_weight(FontWeight::MEDIUM)
                            .child(head)
                            .child(div().min_w_0().overflow_hidden().text_ellipsis().child(repo.branch_label())),
                    ),
            )
            .when_some(self.refs.read(cx).prs().into_iter().find(|p| Some(&p.head_ref_name) == st.branch.as_ref()), |d, p| {
                let n = p.number;
                let mark = match crate::git::gh::checks(&p.status_check_rollup) {
                    crate::git::gh::Checks::Passing => " ✓",
                    crate::git::gh::Checks::Failing => " ✗",
                    crate::git::gh::Checks::Pending => " •",
                    crate::git::gh::Checks::None => "",
                };
                d.child(divider()).child(
                    ui::button("git-pr-chip", format!("PR #{n}{mark}"), Some("git"), ui::Btn::Ghost)
                        .debug_selector(|| "git-pr-chip".into())
                        .h(theme::row_h())
                        .px(px(8.))
                        .tooltip(ui::tooltip("This branch's pull request: review it"))
                        .on_click(cx.listener(move |v, _, _, cx| cx.emit(Request::OpenPr(v.repo.read(cx).root.clone(), n)))),
                )
            })
            .child(divider())
            .child(tool("git-fetch", "fetch", None, "Fetch every remote and prune deleted branches").on_click(cx.listener(|v, _, w, cx| v.run(git_act(["fetch", "--all", "--prune"]), w, cx))))
            .child(tool("git-pull", "arrow-down", (st.behind > 0).then(|| format!("↓{}", st.behind)), "Pull the current branch").on_click(cx.listener(|v, _, w, cx| v.run(git_act(["pull"]), w, cx))))
            .child(tool("git-push", "arrow-up", (st.ahead > 0).then(|| format!("↑{}", st.ahead)), "Push the current branch").on_click(cx.listener(|v, _, w, cx| v.run(git_act(["push"]), w, cx))))
            .child(divider())
            .child(tool("git-stash", "paperclip", None, "Stash: put all changes aside, with a message").on_click(cx.listener(|v, _, w, cx| v.run(Act::Inline(InlineKind::StashSave), w, cx))))
            .when(has_stash, |d| d.child(tool("git-pop", "discard", None, "Pop: bring back the last stash").on_click(cx.listener(|v, _, w, cx| v.run(git_act(["stash", "pop"]), w, cx)))))
            .child(tool("git-branch", "plus", None, "A new branch here, checked out").on_click(cx.listener(|v, _, w, cx| v.run(Act::Inline(InlineKind::NewBranch), w, cx))))
            .child(divider())
            .child(
                ui::icon_toggle("git-all", "git", all)
                    .debug_selector(|| "git-all".into())
                    .tooltip(ui::tooltip("All branches: show every branch in the history (off: this branch, its upstream and the main one)"))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.repo.update(cx, |r, cx| {
                            r.graph_all = !r.graph_all;
                            r.graph_only.clear();
                            r.refresh_log(cx);
                        })
                    })),
            )
            .child(
                ui::icon_toggle("graph-scope", "filter", all || !graph_only_empty)
                    .debug_selector(|| "graph-scope".into())
                    .tooltip(ui::tooltip("Choose the branches shown in the history"))
                    .on_click(cx.listener(|v, ev: &ClickEvent, _, cx| {
                        v.scope = if v.scope.is_some() {
                            None
                        } else {
                            let (local, remote) = git::branches_split(&v.repo.read(cx).root);
                            Some((ev.position(), local, remote))
                        };
                        cx.notify();
                    })),
            )
            .child(tool("git-patch", "open", None, "Apply a .patch or .diff file").on_click(cx.listener(|v, ev: &ClickEvent, w, cx| {
                v.refs.update(cx, |t, cx| t.open_menu(Vec::new(), ev.position(), cx));
                v.run(Act::Form(FormKind::PatchApply), w, cx);
            })))
            // The commits of one path only: a pill that takes the filter off.
            .when_some(path_filter, |d, f| {
                d.child(
                    div()
                        .id("git-path-filter")
                        .debug_selector(|| "git-path-filter".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(2.))
                        .ml(px(6.))
                        .h(theme::h_mini())
                        .max_w(px(260.))
                        .pl(px(8.))
                        .pr(px(2.))
                        .rounded(theme::h_mini() / 2.)
                        .bg(theme::ghost_fill())
                        .text_size(theme::text_sm())
                        .text_color(theme::fg())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(div().min_w_0().overflow_hidden().text_ellipsis().child(format!("History of {f}")))
                        .child(
                            div()
                                .id("history-close")
                                .debug_selector(|| "history-close".into())
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .size(theme::h_mini())
                                .rounded(theme::h_mini() / 2.)
                                .hover(|s| s.bg(theme::ghost_hover()))
                                .tooltip(ui::tooltip("Back to the whole history"))
                                .on_click(cx.listener(|v, _, _, cx| v.set_path_filter(None, cx)))
                                .child(ui::small_icon("close", theme::fg_dim()).size(px(12.))),
                        ),
                )
            })
            // The search box and refresh are one item: they wrap together, or not at all.
            .child(
                div().flex().flex_1().min_w(px(150.)).max_w(px(350.)).ml_auto().items_center().gap(px(2.)).child(
                ui::field(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(ui::small_icon("search", theme::fg_muted()))
                        // The prefix typed picks what the search looks at: say so.
                        .when_some(git::search_mode(&self.search.read(cx).text()).0, |d, (_, what)| {
                            d.child(div().flex_none().px(px(6.)).rounded(theme::r_sm()).bg(theme::ghost_hover()).text_size(theme::text_sm()).text_color(theme::accent_text()).child(what))
                        })
                        .child(div().id("git-search").debug_selector(|| "git-search".into()).flex_1().min_w_0().overflow_hidden().child(self.search.clone())),
                    self.search.read(cx).focus_target(cx).contains_focused(window, cx),
                )
                .flex_1(),
                )
                .child(ui::icon_button("git-refresh", "refresh").debug_selector(|| "git-refresh".into()).tooltip(ui::tooltip("Refresh")).on_click(cx.listener(|v, _, _, cx| v.repo.update(cx, |r, cx| r.refresh_all(cx))))),
            )
            .when_some(busy, |d, b| d.child(div().flex_none().ml(px(6.)).text_color(theme::fg_muted()).text_size(theme::text_sm()).max_w(px(200.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(b)))
    }

    fn render_row(&self, ix: usize, wide: bool, head: &str, reach: &(Vec<bool>, Option<usize>), focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let repo = self.repo.read(cx);
        let (Some(c), Some(row)) = (repo.commits.get(ix).cloned(), repo.graph.get(ix).cloned()) else { return div().into_any_element() };
        let is_head = c.sha == head;
        let contained = reach.0.get(ix).copied().unwrap_or(true) || reach.1.is_none();
        let above_head = reach.1.is_some_and(|h| ix < h);
        let selected = self.selected == Some(ix);
        let bg = if !selected { theme::bg_editor() } else if focused { theme::selected_focused() } else { theme::selected() };
        let badges = ui::ref_labels(&c.refs).into_iter().map(|(r, cloud, ri)| {
            let (r2, r3) = (r.clone(), r.clone());
            let local = r.kind == git::RefKind::Local;
            let target = r.name.clone();
            let chip_selector = format!("git-ref-{ix}-{ri}");
            ui::ref_chip(r, cloud, 18.)
                .id(SharedString::from(chip_selector.clone()))
                .debug_selector(move || chip_selector)
                .on_mouse_down(MouseButton::Right, cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let items = v.refs.read(cx).ref_menu(&r2, cx);
                    v.refs.update(cx, |t, cx| t.open_menu(items, ev.position, cx));
                }))
                // A branch label is dragged onto another to merge into it (⌥: rebase onto it); a commit
                // dropped on one is cherry-picked there.
                .when(local, |d| {
                    let (t1, t2) = (target.clone(), target.clone());
                    d.on_drag(DraggedBranch(r3.name.clone()), |b: &DraggedBranch, _, _, cx| cx.new(|_| ui::DragChip(b.0.clone())))
                        .drag_over::<DraggedBranch>(|s, _, _, _| s.bg(theme::accent().opacity(0.35)))
                        .drag_over::<DraggedCommit>(|s, _, _, _| s.bg(theme::accent().opacity(0.35)))
                        .on_drop(cx.listener(move |v, d: &DraggedBranch, w, cx| {
                            if d.0 != t1 {
                                let act = git_refs_drop_branch(v, &d.0, &t1, w.modifiers().alt, cx);
                                v.run(act, w, cx);
                            }
                        }))
                        .on_drop(cx.listener(move |v, d: &DraggedCommit, w, cx| {
                            let current = v.repo.read(cx).branch_label();
                            v.run(super::refs::drop_commit_act(&current, &d.sha, &d.subject, &t2), w, cx);
                        }))
                })
        });
        let short = c.short().to_string();
        let sel = format!("git-row-{short}");
        let card = CommitCard { subject: c.subject.clone().into(), body: c.body.clone().into(), author: c.author.clone().into(), when: util::relative_time(c.time).into(), short: short.clone().into() };
        div()
            .id(("git-row", ix))
            .debug_selector(move || sel)
            // The whole message (subject and body) when the pointer rests on the row.
            .tooltip(move |_, cx| cx.new(|_| card.clone()).into())
            .w_full()
            .flex()
            .items_center()
            .h(px(ROW_H))
            .px(px(12.))
            .gap(px(8.))
            .bg(bg)
            .when(!selected, |d| d.hover(|s| s.bg(theme::ghost_hover())))
            .overflow_hidden()
            .whitespace_nowrap()
            .on_click(cx.listener(move |v, ev: &ClickEvent, w, cx| {
                window_focus(v, w, cx);
                if ev.click_count() >= 2 {
                    if let Some(sha) = v.repo.read(cx).commits.get(ix).map(|c| c.sha.clone()) {
                        cx.emit(Request::OpenCommit(sha));
                    }
                } else {
                    v.select(ix, cx);
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                v.select(ix, cx);
                v.open_commit_menu(ix, ev.position, cx);
            }))
            // Dropped on an older commit: squashed into it (⌥: fixed up), through the rebase dialog.
            .on_drag(DraggedCommit { sha: c.sha.clone(), subject: c.subject.clone() }, |d: &DraggedCommit, _, _, cx| cx.new(|_| ui::DragChip(format!("{} {}", &d.sha[..d.sha.len().min(7)], d.subject))))
            .drag_over::<DraggedCommit>(|s, _, _, _| s.bg(theme::accent().opacity(0.2)))
            .on_drop(cx.listener({
                let target = c.sha.clone();
                move |v, d: &DraggedCommit, w, cx| {
                    let fixup = w.modifiers().alt;
                    v.refs.update(cx, |t, cx| t.squash_into(&d.sha, &target, fixup, cx));
                }
            }))
            .child(graph_cell_h(&row, is_head, c.parents.len() > 1, contained, above_head, bg, ROW_H))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_color(if is_head { theme::fg_bright() } else if contained { theme::fg() } else { theme::fg_muted() })
                    .when(is_head, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(c.subject.clone()),
            )
            .child(div().flex().flex_none().gap(px(4.)).children(badges))
            .when(wide, |d| {
                d.child(div().id(("git-author", ix)).debug_selector(move || format!("git-author-{ix}")).flex_none().w(px(AUTHOR_W)).overflow_hidden().text_ellipsis().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(c.author.clone()))
                    .child(div().flex_none().w(px(AGE_W)).text_right().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(util::short_time(c.time)))
            })
            .into_any_element()
    }

    fn render_table(&self, wide: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let repo = self.repo.read(cx);
        let count = repo.commits.len();
        let head = repo.status.head_oid.clone().unwrap_or_default();
        let reach = Rc::new(in_checkout(&repo.commits, &head));
        let has_local = repo.status.change_count() > 0 && repo.graph_file.is_none() && repo.graph_search.is_none();
        let focused = self.focus.is_focused(window);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(has_local, |d| d.child(self.render_local_row(focused, cx)))
            .child(if count == 0 && !has_local { self.render_no_commits(cx).into_any_element() } else {
                crate::ui::scrolled(uniform_list(
                    "git-table",
                    count,
                    cx.processor(move |v, range: Range<usize>, _, cx| {
                        let (repo, end) = (v.repo.downgrade(), range.end);
                        cx.defer(move |cx| {
                            repo.update(cx, |r, cx| r.want_more(end, cx)).ok();
                        });
                        range.map(|ix| v.render_row(ix, wide, &head, &reach, focused, cx)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .flex_1(), &self.scroll)
                .into_any_element()
            })
    }

    /// The branch filter: Auto, All, or any pick of local and remote branches.
    fn render_scope(&self, local: &[String], remote: &[String], cx: &mut Context<Self>) -> impl IntoElement {
        let repo = self.repo.read(cx);
        let (all, only) = (repo.graph_all, repo.graph_only.clone());
        let auto = !all && only.is_empty();
        let option = |id: &'static str, label: &str, on: bool| {
            ui::menu_item(id, true)
                .gap(px(6.))
                .child(div().w(px(14.)).flex_none().when(on, |d| d.child(ui::small_icon("check", theme::fg()))))
                .child(label.to_string())
        };
        ui::menu()
            .id("graph-scope-popup")
            .occlude()
            .w(px(270.))
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.scope = None;
                cx.notify();
            }))
            .child(div().px(px(12.)).py(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child("Show in the history"))
            .child(option("scope-auto", "Auto: current, upstream, default", auto).on_click(cx.listener(|v, _, _, cx| {
                v.repo.update(cx, |r, cx| {
                    r.graph_all = false;
                    r.graph_only.clear();
                    r.refresh_log(cx);
                });
                cx.notify();
            })))
            .child(option("scope-all", "All branches", all && only.is_empty()).on_click(cx.listener(|v, _, _, cx| {
                v.repo.update(cx, |r, cx| {
                    r.graph_all = true;
                    r.graph_only.clear();
                    r.refresh_log(cx);
                });
                cx.notify();
            })))
            .child(self.render_scope_list("scope-local", "Local", local, false, &only, cx))
            .child(self.render_scope_list("scope-remote", "Remote", remote, true, &only, cx))
    }

    /// One part of the filter (local or remote branches): a title and its own scrolling list.
    fn render_scope_list(&self, id: &'static str, title: &str, names: &[String], remote: bool, only: &[String], cx: &mut Context<Self>) -> impl IntoElement {
        let (icon, color) = if remote { ("cloud", theme::ref_remote()) } else { ("git", theme::ref_local()) };
        div()
            .flex()
            .flex_col()
            .child(ui::menu_separator())
            .child(div().flex().gap(px(6.)).px(px(12.)).py(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(title.to_string()).child(ui::count(names.len().to_string())))
            .child(
                div().id(id).max_h(px(150.)).overflow_y_scrollbar().id(id).children(names.iter().enumerate().map(|(ix, b)| {
                    let on = only.contains(b);
                    let name = b.clone();
                    let selector = format!("{id}-{b}");
                    ui::menu_item((id, ix), true)
                        .debug_selector(move || selector)
                        .gap(px(6.))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let name = name.clone();
                            v.repo.update(cx, |r, cx| {
                                if let Some(i) = r.graph_only.iter().position(|x| *x == name) {
                                    r.graph_only.remove(i);
                                } else {
                                    r.graph_only.push(name);
                                }
                                r.refresh_log(cx);
                            });
                            cx.notify();
                        }))
                        .child(ui::check(on))
                        .child(ui::small_icon(icon, color).size(px(12.)))
                        .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(b.clone()))
                })),
            )
    }

    /// The history when no commit is listed: still reading, nothing matches, or none made yet.
    fn render_no_commits(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let repo = self.repo.read(cx);
        let state = if repo.log_loading() {
            ui::empty_state("refresh", "Loading the history", "Reading the commits.")
        } else if let Some(q) = &repo.graph_search {
            ui::empty_state("search", format!("No commit matches \"{q}\""), "The search looks at messages, authors and the start of hashes, on every branch. Start with text: for added or removed text, regex: for a pattern in the diff, path: for a file.")
        } else if let Some((f, _)) = &repo.graph_file {
            ui::empty_state("commit", format!("No commit changed {f}"), "It may be new, or untracked.")
        } else {
            ui::empty_state("commit", "No commits yet", "Stage some changes and commit them to start the history.")
        };
        let searching = repo.graph_search.is_some();
        div().id("git-no-commits").debug_selector(|| "git-no-commits".into()).flex().flex_col().flex_1().items_center().justify_center().child(state.flex_none()).when(searching, |d| {
            d.child(
                ui::button("git-clear-search", "Show everything", None, ui::Btn::Secondary)
                    .debug_selector(|| "git-clear-search".into())
                    .on_click(cx.listener(|v, _, _, cx| v.search.update(cx, |e, cx| e.set_text("", cx)))),
            )
        })
    }

    fn render_details(&self, wide: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = || ui::empty_state("commit", "Pick a commit", "Click one above to see what it changed. Up and down move through the history, enter opens it.").id("git-nothing-picked").debug_selector(|| "git-nothing-picked".into());
        let side = |el: AnyElement| div().flex_1().min_w_0().min_h_0().overflow_hidden().child(el);
        let change_diff: Option<AnyElement> = self.edit.clone().map(|e| e.into_any_element()).or_else(|| self.diff.clone().filter(|_| self.local).map(|d| d.into_any_element()));
        if self.local {
            return div()
                .id("git-details")
                .flex()
                .when(!wide, |d| d.flex_col())
                .flex_1()
                .min_h_0()
                .child(div().flex_none().when(wide, |d| d.w(relative(0.36))).when(!wide, |d| d.h(relative(0.5))).min_w_0().min_h_0().overflow_hidden().child(self.render_changes(window, cx)))
                .child(div().flex_none().when(wide, |d| d.w(gpui::px(1.))).when(!wide, |d| d.h(gpui::px(1.))).bg(theme::border()))
                .child(match change_diff {
                    Some(d) => side(d),
                    None => side(ui::empty_state("file", "Pick a file", "Click one on the left to see its changes.").into_any_element()),
                })
                .into_any_element();
        }
        div()
            .id("git-details")
            .flex()
            .when(!wide, |d| d.flex_col())
            .flex_1()
            .min_h_0()
            .child(match &self.details {
                // With a diff open, the diff gets the room (the details are a list of files).
                Some(d) if self.diff.is_some() && wide => side(d.clone().into_any_element()).flex_none().w(relative(0.38)),
                Some(d) => side(d.clone().into_any_element()),
                None => side(empty().into_any_element()),
            })
            .when_some(self.diff.clone(), |d, diff| d.child(div().flex_none().when(wide, |d| d.w(gpui::px(1.))).when(!wide, |d| d.h(gpui::px(1.))).bg(theme::border())).child(side(diff.into_any_element())))
            .into_any_element()
    }
}

impl Focusable for GitView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GitView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.repo.read(cx).status.clone();
        let op = st.op.clone().map(|o| (o, st.conflicts.len()));
        let bisect = self.refs.update(cx, |t, cx| t.render_bisect_banner(cx));
        let b = self.bounds.get();
        let width = if b.size.width > gpui::px(0.) { b.size.width / gpui::px(1.) } else { 1200. };
        let wide = width >= WIDE * ui::scale() + self.left_w;
        // A narrow tab hides the tree; it needs room for the history first.
        let show_tree = !self.tree_hidden && width >= 520. * ui::scale();
        let cell = self.bounds.clone();
        let handle = |id: &'static str, vertical: bool, which: Drag, cx: &mut Context<Self>| {
            ui::splitter(id, vertical, false)
                .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, _, cx| {
                    v.drag = Some(which);
                    cx.stop_propagation();
                }))
        };
        div()
            .id("git-view")
            .debug_selector(|| "git-view".into())
            .track_focus(&self.focus)
            .key_context("GitView")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(theme::bg_editor())
            .text_size(theme::text_md())
            .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().size_full())
            .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
                let Some(drag) = v.drag else { return };
                if !ev.dragging() {
                    v.drag = None;
                    return;
                }
                let b = v.bounds.get();
                match drag {
                    Drag::Left => v.left_w = ((ev.position.x - b.left()) / gpui::px(1.) / ui::scale()).clamp(140., 520.),
                    Drag::Bottom => v.bottom = (1. - (ev.position.y - b.top()) / b.size.height).clamp(0.15, 0.85),
                }
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| v.drag = None))
            .on_action(cx.listener(|v, _: &Up, _, cx| v.step(-1, cx)))
            .on_action(cx.listener(|v, _: &Down, _, cx| v.step(1, cx)))
            .on_action(cx.listener(Self::open_selected))
            .child(self.render_toolbar(window, cx))
            .when_some(self.scope.clone(), |d, (at, local, remote)| d.child(deferred(anchored().position(at).snap_to_window().child(self.render_scope(&local, &remote, cx))).with_priority(3)))
            .when_some(bisect, |d, b| d.child(div().flex().flex_col().flex_none().px(px(8.)).py(px(4.)).border_b_1().border_color(theme::border()).child(b)))
            .when_some(op, |d, (op, n)| d.child(self.render_banner(&op, n, cx)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .when(show_tree, |d| {
                        d.child(div().id("git-left").debug_selector(|| "git-left".into()).flex_none().w(px(self.left_w)).h_full().pt(px(4.)).child(self.refs.clone())).child(handle("git-left-split", true, Drag::Left, cx))
                    })
                    // Too narrow for the tree: it still hosts the menus and dialogs. Hidden, the sidebar draws it.
                    .when(!show_tree && !self.tree_hidden, |d| d.child(div().size_0().child(self.refs.clone())))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(div().flex().flex_col().flex_1().min_h_0().min_w_0().overflow_hidden().child(self.render_table(wide, window, cx)))
                            .child(handle("git-bottom-split", false, Drag::Bottom, cx))
                            .child(div().flex().flex_none().h(relative(self.bottom)).min_h_0().min_w_0().overflow_hidden().child(self.render_details(wide, window, cx))),
                    ),
            )
    }
}

/// Clicking the table gives it the keyboard (↑ / ↓ then move from there).
/// The whole message of a commit, shown when the pointer rests on it in the history.
#[derive(Clone)]
struct CommitCard {
    subject: SharedString,
    body: SharedString,
    author: SharedString,
    when: SharedString,
    short: SharedString,
}

impl Render for CommitCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // A set width (from the longest line, up to 420): with only a maximum, the height is
        // measured for the text on one line and the wrapped lines run out below the card.
        let longest = self.subject.chars().count().max(self.body.lines().map(|l| l.chars().count()).max().unwrap_or(0)).max(self.author.chars().count() + self.when.chars().count() + 12);
        let width = (longest as f32 * 7. + 24.).clamp(200., 420.);
        ui::menu()
            .debug_selector(|| "commit-card".into())
            .flex_col()
            .gap(px(6.))
            .w(px(width))
            .px(px(10.))
            .py(px(8.))
            .text_size(theme::text_md())
            .text_color(theme::fg())
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .text_size(theme::text_sm())
                    .text_color(theme::fg_muted())
                    .child(div().text_color(theme::fg()).font_weight(FontWeight::SEMIBOLD).child(self.author.clone()))
                    .child(self.when.clone())
                    .child(div().font_family(theme::mono_font()).child(self.short.clone())),
            )
            .child(div().w_full().text_color(theme::fg_bright()).debug_selector(|| "commit-card-subject".into()).child(self.subject.clone()))
            .when(!self.body.is_empty(), |d| d.child(div().w_full().text_color(theme::fg_dim()).debug_selector(|| "commit-card-body".into()).child(self.body.clone())))
    }
}

fn window_focus(v: &GitView, window: &mut Window, cx: &mut Context<GitView>) {
    window.focus(&v.focus, cx);
}
