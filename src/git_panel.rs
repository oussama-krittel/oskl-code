//! The Review list: a card for each project with something to review (what isn't committed,
//! or everything its branch changed since its base), its files, and the commit box in the card
//! it commits to; the projects with nothing to review at the end, a line each. History (the Git tab and its branches
//! tree) lives in `view` and `refs`.

use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::git::{self, Change, FileStatus, Rev};
use crate::graph::GraphRow;
use crate::repo::Repo;
use crate::request::{Back, DiffSpec, Request};
use crate::list_keys::{Bottom, Collapse, Delete, Down, Expand, ExtendDown, ExtendUp, Open, Preview, Refresh, SelectAll, Top, Up};
use crate::{theme, ui};
use gpui::prelude::*;
use gpui::*;
// Sizes follow the interface zoom.
use crate::ui::px;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

#[path = "git_refs.rs"]
pub mod refs;
#[path = "git_commands.rs"]
mod commands;
#[path = "git_view.rs"]
pub mod view;
#[path = "git_pr.rs"]
pub mod pr;
pub use commands::COMMANDS;

actions!(git_panel, [ToggleStage, MarkReviewed, Discard, OpenFile, FocusCommit, ToggleCheck, NextUnreviewed, SwitchScope]);

pub fn bind_keys() {
    view::bind_keys();
    // Not while typing a commit message: s, d, c… are letters there.
    let c = Some("GitPanel && !typing");
    crate::keybindings::collect([
        crate::keybindings::kb("v", MarkReviewed, c),
        crate::keybindings::kb("x", ToggleCheck, c),
        crate::keybindings::kb("s", ToggleStage, c),
        crate::keybindings::kb("d", Discard, c),
        crate::keybindings::kb("o", OpenFile, c),
        crate::keybindings::kb("c", FocusCommit, c),
        crate::keybindings::kb("n", NextUnreviewed, c),
        crate::keybindings::kb("[", SwitchScope, c),
        crate::keybindings::kb("]", SwitchScope, c),
    ]);
}

/// A file of the queue: in the repository at `root`, as staged or not (a partly staged file is
/// listed twice; reviewing it checks both). In the tree view it can also be a folder: `path` is
/// then the folder's key.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Item {
    root: PathBuf,
    staged: bool,
    path: String,
    folder: bool,
    /// A file of a card's Branch tab.
    branch: bool,
}

/// What a folder or a repository holds, by what can be done to it: stage or discard the
/// unstaged files (not the conflicted ones: those are marked resolved one by one), unstage the staged.
#[derive(Clone, Default, Debug, PartialEq)]
struct Paths {
    unstaged: Vec<String>,
    staged: Vec<String>,
}

impl Paths {
    fn add(&mut self, staged: bool, c: &Change) {
        if staged {
            self.staged.push(c.path.clone());
        } else if c.status != FileStatus::Conflicted {
            self.unstaged.push(c.path.clone());
        }
    }
}

/// A row of the Review list.
#[derive(Debug)]
enum QRow {
    /// A project's card: its header, the tabs of what can be reviewed in it, and which is open.
    /// `work` and `branch` count each tab's files; `left`, the open tab's not reviewed yet.
    Card { root: PathBuf, name: String, scope: Scope, folded: bool, paths: Paths, work: usize, branch: usize, left: usize },
    /// Over a card's files: its conflicts, then the rest.
    Caption { text: String, conflicts: bool },
    /// `label` is the folder name, or a compacted chain like "src / lib"; `key` is unique in the queue.
    Folder { root: PathBuf, key: String, label: String, depth: usize, open: bool, paths: Paths },
    /// `staged`: only staged (nothing left to stage); `dot`: some of it is staged; `branch`: a
    /// file of the Branch tab.
    File { root: PathBuf, staged: bool, dot: bool, branch: bool, change: Change, depth: usize },
    /// The open tab has no files.
    Empty { root: PathBuf, scope: Scope },
    /// The commit box, in the card it commits to.
    Commit,
    /// The projects with nothing to review, a line each, at the end.
    QuietHead(usize),
    Quiet { root: PathBuf, name: String },
}

/// What a card shows: what isn't committed yet, or everything its branch changed since its base.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Scope {
    #[default]
    Work,
    Branch,
}

/// A project's branch since its base, read in the background: the files it changed (committed
/// or not) and the lines of each; and the lines of what isn't committed.
#[derive(Clone, Default)]
struct Since {
    base: String,
    /// Where the branch left the base.
    mb: String,
    files: Vec<Change>,
    lines: HashMap<String, (usize, usize)>,
    work_lines: HashMap<String, (usize, usize)>,
}

/// The Branch tab's checks are kept apart from the same files' uncommitted changes.
const BRANCH_TICK: &str = "branch:";

/// The key a file's check is kept under.
fn tick_of(i: &Item) -> String {
    if i.branch { format!("{BRANCH_TICK}{}", i.path) } else { i.path.clone() }
}

/// What the Branch tab starts from when none was picked: the main branch, as the remote has
/// it when it can (a local main is often far behind).
fn default_base(branches: &[String]) -> String {
    let has = |b: &str| branches.iter().any(|x| x == b);
    let main = ["main", "master", "develop"].into_iter().find(|b| has(b) || has(&format!("origin/{b}"))).unwrap_or("main");
    let remote = format!("origin/{main}");
    if has(&remote) { remote } else { main.to_string() }
}

/// Lines added and removed by each file since `from` (the working tree as it is now).
fn lines_since(root: &Path, from: &str) -> HashMap<String, (usize, usize)> {
    let out = git::run(root, &["diff", "-M", "--numstat", from]).unwrap_or_default();
    out.lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            let (add, del, path) = (f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next()?);
            Some((crate::commit_view::renamed_to(path), (add, del)))
        })
        .collect()
}

/// A project's Branch tab and its line counts (blocking: run it off the main thread).
fn read_since(root: &Path, picked: Option<String>) -> Since {
    let base = picked.unwrap_or_else(|| default_base(&git::branches(root)));
    let work_lines = lines_since(root, "HEAD");
    match git::compare(root, &base, git::WORK) {
        Ok(c) => {
            let mb = c.details.parents.first().cloned().unwrap_or_default();
            Since { lines: lines_since(root, &mb), base, mb, files: c.details.files, work_lines }
        }
        Err(_) => Since { base, work_lines, ..Default::default() },
    }
}

/// Folder of the changes tree.
#[derive(Default)]
struct Node {
    dirs: std::collections::BTreeMap<String, Node>,
    files: Vec<(bool, Change)>,
}

impl Node {
    fn paths(&self, out: &mut Paths) {
        for d in self.dirs.values() {
            d.paths(out);
        }
        for (staged, c) in &self.files {
            out.add(*staged, c);
        }
    }
}

/// One repository's files as a tree like the explorer's: folders first (a chain of single
/// folders is one row, "src / lib"), then files; a folded folder hides what is inside it.
fn tree_rows(root: &Path, scope: &str, files: &[(bool, Change)], collapsed: &HashSet<String>) -> Vec<QRow> {
    let mut top = Node::default();
    for (staged, c) in files {
        let mut node = &mut top;
        for part in ui::file_dir(&c.path).split('/').filter(|p| !p.is_empty()) {
            node = node.dirs.entry(part.to_string()).or_default();
        }
        node.files.push((*staged, c.clone()));
    }
    fn emit(root: &Path, scope: &str, node: &Node, prefix: &str, depth: usize, collapsed: &HashSet<String>, rows: &mut Vec<QRow>) {
        for (name, child) in &node.dirs {
            let (mut label, mut full, mut child) = (name.clone(), if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") }, child);
            while child.files.is_empty() && child.dirs.len() == 1 {
                let (n, c) = child.dirs.iter().next().unwrap();
                label = format!("{label} / {n}");
                full = format!("{full}/{n}");
                child = c;
            }
            let key = format!("{}:{scope}{full}", root.display());
            let open = !collapsed.contains(&key);
            let mut paths = Paths::default();
            child.paths(&mut paths);
            rows.push(QRow::Folder { root: root.to_path_buf(), key, label, depth, open, paths });
            if open {
                emit(root, scope, child, &full, depth + 1, collapsed, rows);
            }
        }
        let mut files: Vec<&(bool, Change)> = node.files.iter().collect();
        files.sort_by(|a, b| (ui::file_name(&a.1.path), &a.1.path, a.0).cmp(&(ui::file_name(&b.1.path), &b.1.path, b.0)));
        for (staged, c) in files {
            rows.push(QRow::File { root: root.to_path_buf(), staged: *staged, dot: *staged, branch: false, change: c.clone(), depth });
        }
    }
    let mut rows = Vec::new();
    emit(root, scope, &top, "", 0, collapsed, &mut rows);
    rows
}

/// Which loaded commits the checkout contains (HEAD and its ancestors), plus HEAD's row.
fn in_checkout(commits: &[git::Commit], head: &str) -> (Vec<bool>, Option<usize>) {
    let index: HashMap<&str, usize> = commits.iter().enumerate().map(|(i, c)| (c.sha.as_str(), i)).collect();
    let mut seen = vec![false; commits.len()];
    let head_ix = index.get(head).copied();
    let mut stack: Vec<usize> = head_ix.into_iter().collect();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        stack.extend(commits[i].parents.iter().filter_map(|p| index.get(p.as_str()).copied()));
    }
    (seen, head_ix)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiscardWhat {
    All,
    TrackedOnly,
}

struct DiscardPrompt {
    message: String,
    detail: String,
    /// Buttons besides Cancel; the last one is the default.
    buttons: Vec<(String, DiscardWhat)>,
}

/// The confirmation VS Code shows for discarding, for tracked and/or untracked files.
fn discard_prompt(tracked: &[String], untracked: &[String]) -> Option<DiscardPrompt> {
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let name = |p: &String| format!("'{}'", ui::file_name(p));
    const LOST: &str = "This is IRREVERSIBLE!\nYour current working set will be FOREVER LOST if you proceed.";
    let discard_q = match tracked {
        [one] => format!("Are you sure you want to discard changes in {}?", name(one)),
        many => format!("Are you sure you want to discard ALL changes in {} files?", many.len()),
    };
    let delete_q = match untracked {
        [one] => format!("Are you sure you want to DELETE {}?", name(one)),
        many => format!("Are you sure you want to DELETE the {} untracked files?", many.len()),
    };
    let trash_note = if untracked.len() == 1 { "You can restore this file from the Trash." } else { "You can restore these files from the Trash." };
    match (tracked.len(), untracked.len()) {
        (0, 0) => None,
        (t, 0) => Some(DiscardPrompt {
            message: discard_q,
            detail: LOST.into(),
            buttons: vec![(if t == 1 { "Discard File".into() } else { format!("Discard {t} Files") }, DiscardWhat::All)],
        }),
        (0, u) => Some(DiscardPrompt {
            message: delete_q,
            detail: trash_note.into(),
            buttons: vec![(if u == 1 { "Move to Trash".into() } else { format!("Move {u} Files to Trash") }, DiscardWhat::All)],
        }),
        (t, u) => Some(DiscardPrompt {
            message: format!("Are you sure you want to DELETE the {u} untracked file{}? {trash_note}", plural(u)),
            detail: format!("{discard_q}\n\n{LOST}"),
            buttons: vec![
                (format!("Discard All {} Files", t + u), DiscardWhat::All),
                (format!("Discard {t} Tracked File{}", plural(t)), DiscardWhat::TrackedOnly),
            ],
        }),
    }
}

const LANE_W: f32 = 11.;
/// The tree view: how far each folder level steps in.
const TREE_INDENT: f32 = 12.;

/// A tree row's lines down from each folder it is in, under the folders' chevrons (rows sit
/// edge to edge, so they join into one line per folder).
fn indent_guides(depth: usize) -> impl Iterator<Item = Div> {
    (0..depth).map(|level| div().absolute().top_0().bottom_0().left(px(12. + level as f32 * TREE_INDENT + 7.)).w(px(1.)).bg(theme::indent_guide()))
}
/// Opacity of graph colors for commits the checkout doesn't contain.
const MUTED: f32 = 0.38;

/// A card's surface on the sidebar.
fn card_bg() -> Hsla {
    theme::bg_editor()
}

/// The file's modification time: what tells that a reviewed file has changed since.
fn mtime(root: &Path, path: &str) -> Option<SystemTime> {
    std::fs::metadata(root.join(path.strip_prefix(BRANCH_TICK).unwrap_or(path))).and_then(|m| m.modified()).ok()
}

/// How a modification time is kept on disk.
fn stamp_of(t: Option<SystemTime>) -> String {
    t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_nanos().to_string()).unwrap_or_default()
}

/// The changes by name, the folder only breaking ties.
fn by_name(list: &[Change]) -> Vec<&Change> {
    let mut files: Vec<&Change> = list.iter().collect();
    files.sort_by(|a, b| (ui::file_name(&a.path), &a.path).cmp(&(ui::file_name(&b.path), &b.path)));
    files
}

/// A `&'static str` for a name made at run time (the fold keys per repository; one leak per
/// distinct name, for the session).
pub(crate) fn intern(key: String) -> &'static str {
    static KEYS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, &'static str>>> = std::sync::OnceLock::new();
    let mut keys = KEYS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    *keys.entry(key).or_insert_with_key(|k| Box::leak(k.clone().into_boxed_str()))
}


/// The fold key of a repository's group in the queue.
fn repo_fold_key(name: &str) -> &'static str {
    intern(format!("review.repo.{name}"))
}

pub struct GitPanel {
    focus: FocusHandle,
    /// The repository commits go to: the one of the file picked (or clicked) last.
    repo: Entity<Repo>,
    pub commit_input: Entity<Editor>,
    selected: Option<Item>,
    amend: bool,
    panel_bounds: Rc<Cell<Bounds<Pixels>>>,
    changes_scroll: ScrollHandle,
    commit_task: Option<Task<()>>,
    /// A commit is running: the button says so and takes no clicks.
    committing: bool,
    /// The main button pushes instead of committing (picked under its arrow).
    push_mode: bool,
    /// The main button commits, then pushes (picked under its arrow).
    push_after: bool,
    /// The commit being made is pushed once it's there.
    pub push_next: bool,
    /// The next commit skips the hooks (`--no-verify`); picked under the commit button's arrow.
    skip_hooks: bool,
    /// The user answered the warning about committing on the default branch.
    branch_ok: bool,
    /// People who wrote commits here, for `@` in the message.
    coauthors: Rc<RefCell<git::more::CoAuthors>>,
    /// The "…" menu of the header, while open.
    menu: Option<ui::PopMenu<GitPanel>>,
    /// The menu under the commit button's arrow.
    commit_pop: Option<ui::PopMenu<GitPanel>>,
    /// Last operation seen, to prefill the message once when one starts.
    last_op: Option<git::OpState>,
    /// Files looked at, with the modification time they had: a file changed since is unchecked
    /// again. Kept on disk (`ticks`).
    reviewed: HashMap<(PathBuf, String), Option<SystemTime>>,
    /// The repositories whose checks from before were read.
    ticks_of: HashSet<PathBuf>,
    /// Files picked with ⌘-click, ⇧-click, ⌘A or x (as in Finder), for the bar of bulk actions.
    checked: HashSet<Item>,
    /// Each repository's files with unstaged changes (or conflicts) when last seen, to notice
    /// the ones that stop having any (staged, discarded): their diffs close.
    seen_unstaged: HashMap<PathBuf, HashSet<String>>,
    /// The queue as last seen, and as it was before files last left it (to find the next one).
    last_items: Vec<Item>,
    order_before: Vec<Item>,
    /// Files under folders (a tree) instead of one list by name.
    as_tree: bool,
    /// Folded folders of the tree view (their keys), kept for the session.
    collapsed: HashSet<String>,
    /// Every repository in the workspace.
    repos: Vec<Entity<Repo>>,
    /// Unsent commit messages of the repositories not picked.
    drafts: HashMap<PathBuf, String>,
    repo_sub: Subscription,
    _repos_subs: Vec<Subscription>,
    _subs: Vec<Subscription>,
    /// Branches, tags, stashes…: not drawn here, but it hosts the menus, dialogs and rebase card
    /// of the `:` commands.
    pub refs: Entity<refs::RefsTree>,
    /// Put `commit.template` in the empty commit box (at the start and after each commit).
    want_template: bool,
    /// Each card's open tab.
    scope: HashMap<PathBuf, Scope>,
    /// Each project's Branch tab, and the lines its files changed.
    since: HashMap<PathBuf, Since>,
    /// The base picked for a card's Branch tab (else its main branch).
    bases: HashMap<PathBuf, String>,
    since_tasks: HashMap<PathBuf, Task<()>>,
    /// Filters the files, folders and projects listed.
    filter: Entity<Editor>,
    hide_reviewed: bool,
}

impl EventEmitter<Request> for GitPanel {}

impl GitPanel {
    pub fn new(repo: Entity<Repo>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let coauthors = Rc::new(RefCell::new(git::more::CoAuthors::new(repo.read(cx).root.clone(), repo.read(cx).user_email.clone())));
        let hook = git::more::CoAuthors::hook(&coauthors);
        let commit_input = cx.new(|cx| {
            let mut ed = Editor::new(EditorMode::MultiLine, cx);
            ed.placeholder = "Commit message (⌘↵)".into();
            ed.wrap = true;
            ed.suggest = Some(hook);
            ed
        });
        let repo_sub = Self::observe_repo(&repo, cx);
        let filter = cx.new(|cx| {
            let mut ed = Editor::new(EditorMode::SingleLine, cx);
            ed.placeholder = "Filter files, folders, projects".into();
            ed
        });
        let refs = cx.new(|cx| {
            let mut t = refs::RefsTree::new(repo.clone(), cx);
            t.show_tree = false;
            t
        });
        let subs = vec![
            cx.subscribe(&refs, |p, _, refs::Reveal(rev), cx| {
                let root = p.repo.read(cx).root.clone();
                cx.emit(Request::ShowInHistory { root, rev: rev.clone() });
            }),
            cx.subscribe_in(&filter, window, |panel, _, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Changed => cx.notify(),
                EditorEvent::Cancel | EditorEvent::Submit => window.focus(&panel.focus, cx),
                _ => {}
            }),
            cx.subscribe_in(&commit_input, window, |panel, _, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Submit => panel.press(window, cx),
                EditorEvent::Cancel => window.focus(&panel.focus_target(cx), cx),
                _ => {}
            }),
        ];
        Self {
            focus: cx.focus_handle(),
            repos: vec![repo.clone()],
            repo,
            commit_input,
            selected: None,
            amend: false,
            panel_bounds: Rc::new(Cell::new(Bounds::default())),
            changes_scroll: ScrollHandle::new(),
            commit_task: None,
            committing: false,
            push_mode: false,
            push_after: false,
            push_next: false,
            skip_hooks: false,
            branch_ok: false,
            coauthors,
            menu: None,
            commit_pop: None,
            last_op: None,
            reviewed: HashMap::new(),
            ticks_of: HashSet::new(),
            checked: HashSet::new(),
            seen_unstaged: HashMap::new(),
            last_items: Vec::new(),
            order_before: Vec::new(),
            as_tree: false,
            collapsed: HashSet::new(),
            drafts: Default::default(),
            repo_sub,
            _repos_subs: Vec::new(),
            _subs: subs,
            refs,
            want_template: true,
            scope: HashMap::new(),
            since: HashMap::new(),
            bases: HashMap::new(),
            since_tasks: HashMap::new(),
            filter,
            hide_reviewed: false,
        }
    }

    fn observe_repo(repo: &Entity<Repo>, cx: &mut Context<Self>) -> Subscription {
        cx.observe(repo, |panel, repo, cx| {
            let op = repo.read(cx).status.op.clone();
            if op.as_ref().map(|o| (o.kind, &o.message)) != panel.last_op.as_ref().map(|o| (o.kind, &o.message)) {
                // A merge/rebase step started: put git's prepared message in the box.
                let msg = op.as_ref().map(|o| o.message.clone()).unwrap_or_default();
                let current = panel.commit_input.read(cx).text();
                let was_prefilled = panel.last_op.as_ref().is_some_and(|o| o.message == current);
                if current.trim().is_empty() || was_prefilled {
                    panel.commit_input.update(cx, |ed, cx| ed.set_text(&msg, cx));
                }
                panel.last_op = op;
            }
            if panel.want_template
                && let Some(t) = repo.read(cx).template.clone().filter(|t| !t.is_empty())
                && repo.read(cx).status.op.is_none()
            {
                panel.want_template = false;
                if panel.commit_input.read(cx).text().trim().is_empty() {
                    panel.commit_input.update(cx, |ed, cx| ed.set_text(&t, cx));
                }
            }
            let (root, now) = {
                let r = repo.read(cx);
                (r.root.clone(), r.status.unstaged.iter().chain(&r.status.conflicts).map(|c| c.path.clone()).collect::<HashSet<String>>())
            };
            let gone: Vec<String> = panel.seen_unstaged.get(&root).map(|before| before.difference(&now).cloned().collect()).unwrap_or_default();
            panel.seen_unstaged.insert(root.clone(), now);
            let items = panel.items(cx);
            let before = std::mem::replace(&mut panel.last_items, items);
            let listed: HashSet<&Item> = panel.last_items.iter().collect();
            let still: HashSet<Item> = panel.checked.iter().filter(|i| listed.contains(i)).cloned().collect();
            panel.checked = still;
            if !gone.is_empty() {
                panel.order_before = before;
                cx.emit(Request::ChangesGone { root, paths: gone });
            }
            cx.notify();
        })
    }

    /// The workspace's repositories changed (found, added, removed) or another one was picked.
    pub fn set_repos(&mut self, repos: Vec<Entity<Repo>>, active: Entity<Repo>, cx: &mut Context<Self>) {
        self._repos_subs = repos
            .iter()
            .map(|r| {
                cx.observe(r, |p, r, cx| {
                    p.load_since(r.read(cx).root.clone(), cx);
                    cx.notify()
                })
            })
            .collect();
        for r in &repos {
            let root = r.read(cx).root.clone();
            self.read_ticks(&root);
            if !self.since.contains_key(&root) {
                self.load_since(root, cx);
            }
        }
        self.repos = repos;
        self.activate(active, cx);
        cx.notify();
    }

    /// Reads the project's Branch tab again; once it has been read, after a pause, so a burst
    /// of changes (a checkout, a build) is read once.
    fn load_since(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let wait = self.since.contains_key(&root);
        let picked = self.bases.get(&root).cloned();
        let (r, key) = (root.clone(), root.clone());
        let task = cx.spawn(async move |p, cx| {
            if wait {
                cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
            }
            let since = cx.background_executor().spawn(async move { read_since(&r, picked) }).await;
            p.update(cx, |p, cx| {
                p.since.insert(root, since);
                cx.notify();
            })
            .ok();
        });
        self.since_tasks.insert(key, task);
    }

    /// Commits go to this repository from now on (its own unsent message comes with it).
    fn activate(&mut self, active: Entity<Repo>, cx: &mut Context<Self>) {
        if active == self.repo {
            return;
        }
        let old = self.repo.read(cx).root.clone();
        let draft = self.commit_input.read(cx).text();
        self.drafts.insert(old, draft);
        let draft = self.drafts.remove(&active.read(cx).root).unwrap_or_default();
        self.commit_input.update(cx, |ed, cx| ed.set_text(&draft, cx));
        self.repo_sub = Self::observe_repo(&active, cx);
        *self.coauthors.borrow_mut() = git::more::CoAuthors::new(active.read(cx).root.clone(), active.read(cx).user_email.clone());
        self.repo = active.clone();
        self.last_op = None;
        self.amend = false;
        self.refs.update(cx, |t, cx| t.set_repo(active, cx));
        cx.notify();
        // Show its state (branch in the message box, prepared merge message) right away.
        self.repo.update(cx, |_, cx| cx.notify());
    }

    /// Works in the repository at `root`: the panel and, through the workspace, everything
    /// that opens a diff or a file of it.
    fn use_repo(&mut self, root: &Path, cx: &mut Context<Self>) {
        if self.repo.read(cx).root == root {
            return;
        }
        if let Some(r) = self.repos.iter().find(|r| r.read(cx).root == root).cloned() {
            self.activate(r, cx);
            cx.emit(Request::SelectRepo(root.to_path_buf()));
        }
    }

    /// The workspace works in this repository from now on, so what's asked next is about it.
    fn for_repo(&mut self, root: &Path, cx: &mut Context<Self>) {
        if let Some(r) = self.repos.iter().find(|r| r.read(cx).root == root).cloned() {
            self.activate(r, cx);
            cx.emit(Request::SelectRepo(root.to_path_buf()));
        }
    }

    /// A repository row's menu: the ways to review it, its history, and syncing it.
    fn repo_row_menu(&self, root: &Path) -> Vec<Option<ui::PopItem<Self>>> {
        let root = root.to_path_buf();
        vec![
            ui::pop_item("My changes on this branch", "", |_: &mut Self, _, cx| cx.emit(Request::ReviewWork { pick_base: false })).map(|i| i.sel("repo-menu-work")),
            ui::pop_item("My changes since another branch…", "", |_: &mut Self, _, cx| cx.emit(Request::ReviewWork { pick_base: true })).map(|i| i.sel("repo-menu-other-base")),
            ui::pop_item("Compare two branches…", "", |_: &mut Self, _, cx| cx.emit(Request::CommandLine("compare ".into()))).map(|i| i.sel("repo-menu-compare")),
            ui::pop_item("History", "", move |_: &mut Self, _, cx| cx.emit(Request::OpenGitTab(root.clone()))).map(|i| i.sel("repo-menu-history")),
            None,
            ui::pop_item("Switch branch…", "", |_: &mut Self, _, cx| cx.emit(Request::CommandLine("checkout ".into()))),
            ui::pop_item("Pull", "", |p: &mut Self, w, cx| p.run_menu(0, w, cx)),
            ui::pop_item("Push", "", |p: &mut Self, w, cx| p.run_menu(1, w, cx)),
            ui::pop_item("Fetch", "", |p: &mut Self, w, cx| p.run_menu(2, w, cx)),
        ]
    }

    #[cfg(test)]
    pub fn repo_name(&self, cx: &App) -> String {
        self.repo.read(cx).name()
    }

    #[cfg(test)]
    pub fn changes_scroll_max(&self) -> f32 {
        self.changes_scroll.max_offset().y / gpui::px(1.)
    }

    #[cfg(test)]
    pub fn set_filter(&mut self, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |ed, cx| ed.set_text(text, cx));
        cx.notify();
    }

    /// The file picked in the queue (tests).
    #[cfg(test)]
    pub fn selected_path(&self) -> Option<String> {
        self.selected.as_ref().map(|i| i.path.clone())
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn focus_commit_input(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.commit_input.read(cx).focus_target(cx), cx);
    }

    // ------------------------------------------------------------ review

    /// The checks of a repository as left last time (read once).
    fn read_ticks(&mut self, root: &Path) {
        if !self.ticks_of.insert(root.to_path_buf()) {
            return;
        }
        for (path, stamp) in crate::ticks::load(root, "work") {
            if stamp == stamp_of(mtime(root, &path)) {
                let time = mtime(root, &path);
                self.reviewed.entry((root.to_path_buf(), path)).or_insert(time);
            }
        }
    }

    fn keep_ticks(&mut self, root: &Path) {
        self.read_ticks(root);
        let ticks = self.reviewed.iter().filter(|((r, p), t)| r == root && **t == mtime(root, p)).map(|((_, p), t)| (p.clone(), stamp_of(*t))).collect();
        crate::ticks::save(root, "work", ticks);
    }

    /// Whether the file was reviewed and has not changed since.
    fn is_reviewed(&self, root: &Path, path: &str) -> bool {
        self.reviewed.get(&(root.to_path_buf(), path.to_string())).is_some_and(|t| *t == mtime(root, path))
    }

    /// (reviewed, listed): every file of the queue once, however many rows it has.
    pub fn review_progress(&self, cx: &App) -> (usize, usize) {
        let files: HashSet<(PathBuf, String)> = self.items(cx).into_iter().map(|i| (i.root.clone(), tick_of(&i))).collect();
        (files.iter().filter(|(r, p)| self.is_reviewed(r, p)).count(), files.len())
    }

    /// Checks the file, then shows the next one not yet reviewed (the rest of the queue first,
    /// then from its start).
    pub fn mark_reviewed(&mut self, root: &Path, path: &str, cx: &mut Context<Self>) {
        // From the Branch tab's diff, the check is the Branch tab's.
        let branch = self.selected.as_ref().is_some_and(|s| s.branch && s.root == root && s.path == path);
        let key = if branch { format!("{BRANCH_TICK}{path}") } else { path.to_string() };
        self.reviewed.insert((root.to_path_buf(), key.clone()), mtime(root, &key));
        self.keep_ticks(root);
        let items = self.items(cx);
        let at = items.iter().position(|i| i.root == root && tick_of(i) == key).map_or(0, |p| p + 1);
        let next = items[at..].iter().chain(&items[..at]).find(|i| !self.is_reviewed(&i.root, &tick_of(i))).cloned();
        match next {
            Some(item) => self.open_item(item, true, cx),
            None => {
                let (_, total) = self.review_progress(cx);
                cx.emit(Request::Message(format!("All {total} file{} reviewed", if total == 1 { "" } else { "s" })));
            }
        }
        cx.notify();
    }

    /// Opens the first file still to review (Review mode was just entered). False when none is.
    pub fn open_first_unreviewed(&mut self, cx: &mut Context<Self>) -> bool {
        let first = self.items(cx).into_iter().find(|i| !self.is_reviewed(&i.root, &tick_of(i)));
        let found = first.is_some();
        if let Some(item) = first {
            self.open_item(item, true, cx);
        }
        found
    }

    /// A file stopped having changes to stage (it was staged or discarded): opens the next one
    /// still to stage, after it in the queue as it was (else the nearest before it).
    pub fn open_next_after(&mut self, root: &Path, path: &str, cx: &mut Context<Self>) {
        let now = self.items(cx);
        let pending = |i: &&Item| !i.staged && now.contains(i);
        let order = &self.order_before;
        let next = match order.iter().position(|i| i.root == root && i.path == path && !i.staged) {
            Some(at) => order[at + 1..].iter().chain(order[..at].iter().rev()).find(pending).cloned(),
            None => now.iter().find(|i| !i.staged).cloned(),
        };
        if let Some(item) = next {
            self.open_item(item, true, cx);
        }
    }

    /// A click on a file, as in Finder: alone it selects and opens it; ⌘ adds it to the
    /// selection or takes it out; ⇧ selects everything from the last file picked to it.
    fn click_item(&mut self, item: Item, ev: &ClickEvent, cx: &mut Context<Self>) {
        let m = ev.modifiers();
        if m.platform && !item.folder {
            // The file already picked counts as the first of the selection.
            if self.checked.is_empty()
                && let Some(cur) = self.selected.clone().filter(|c| !c.folder && *c != item)
            {
                self.checked.insert(cur);
            }
            self.select(item.clone(), cx);
            return self.toggle_check(item, cx);
        }
        if m.shift && !item.folder && let Some(anchor) = self.selected.clone() {
            let nav: Vec<Item> = self.nav(cx).into_iter().map(|(i, _)| i).collect();
            if let (Some(a), Some(b)) = (nav.iter().position(|i| *i == anchor), nav.iter().position(|i| *i == item)) {
                self.checked = nav[a.min(b)..=a.max(b)].iter().filter(|i| !i.folder).cloned().collect();
                return cx.notify();
            }
        }
        self.checked.clear();
        self.open_item(item, ev.click_count() < 2, cx);
    }

    /// ⌘A: every file listed.
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.checked = self.nav(cx).into_iter().map(|(i, _)| i).filter(|i| !i.folder).collect();
        cx.notify();
    }

    fn toggle_check(&mut self, item: Item, cx: &mut Context<Self>) {
        if !self.checked.remove(&item) {
            self.checked.insert(item);
        }
        cx.notify();
    }

    fn on_toggle_check(&mut self, _: &ToggleCheck, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.selected.clone().filter(|i| !i.folder) {
            self.toggle_check(item, cx);
        }
    }

    /// The checked files by repository: (root, unstaged paths, staged paths).
    fn checked_by_repo(&self) -> Vec<(PathBuf, Vec<String>, Vec<String>)> {
        let mut out: Vec<(PathBuf, Vec<String>, Vec<String>)> = Vec::new();
        let mut items: Vec<&Item> = self.checked.iter().collect();
        items.sort_by(|a, b| (&a.root, &a.path).cmp(&(&b.root, &b.path)));
        for i in items.into_iter().filter(|i| !i.branch) {
            if out.last().is_none_or(|(r, _, _)| *r != i.root) {
                out.push((i.root.clone(), Vec::new(), Vec::new()));
            }
            let (_, unstaged, staged) = out.last_mut().unwrap();
            if i.staged { staged.push(i.path.clone()) } else { unstaged.push(i.path.clone()) }
        }
        out
    }

    fn bulk(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        let groups = self.checked_by_repo();
        match what {
            "stage" => groups.into_iter().filter(|g| !g.1.is_empty()).for_each(|(root, unstaged, _)| {
                self.use_repo(&root, cx);
                self.stage(unstaged, cx);
            }),
            "unstage" => groups.into_iter().filter(|g| !g.2.is_empty()).for_each(|(root, _, staged)| {
                self.use_repo(&root, cx);
                self.unstage(staged, cx);
            }),
            // One repository at a time (the button only shows then): it asks first.
            "discard" => {
                if let [(root, unstaged, _)] = groups.as_slice() {
                    self.use_repo(root, cx);
                    self.ask_discard(unstaged.clone(), window, cx);
                }
            }
            "stash" => {
                for (root, unstaged, staged) in groups {
                    let Some(repo) = self.repos.iter().find(|r| r.read(cx).root == root).cloned() else { continue };
                    let mut paths: Vec<String> = unstaged.into_iter().chain(staged).collect();
                    paths.dedup();
                    let n = paths.len();
                    let mut args: Vec<String> = ["stash", "push", "--include-untracked", "-m"].iter().map(|s| s.to_string()).collect();
                    args.push(format!("{n} selected file{}", if n == 1 { "" } else { "s" }));
                    args.push("--".into());
                    args.extend(paths);
                    repo.update(cx, |r, cx| r.run_git(args, cx));
                }
            }
            "reviewed" => {
                for i in self.checked.clone() {
                    let key = tick_of(&i);
                    let time = mtime(&i.root, &key);
                    self.reviewed.insert((i.root.clone(), key), time);
                }
                for root in self.checked.iter().map(|i| i.root.clone()).collect::<HashSet<_>>() {
                    self.keep_ticks(&root);
                }
            }
            _ => {}
        }
        self.checked.clear();
        cx.notify();
    }

    /// While files are checked: how many, and what can be done to all of them at once.
    fn render_bulk_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let groups = self.checked_by_repo();
        let n = self.checked.len();
        let any_unstaged = groups.iter().any(|g| !g.1.is_empty());
        let any_staged = groups.iter().any(|g| !g.2.is_empty());
        let one_repo = groups.len() == 1;
        let btn = |id: &'static str, label: &'static str, icon: &'static str, tip: &'static str| {
            ui::button(id, label, Some(icon), ui::Btn::Ghost).debug_selector(move || id.to_string()).tooltip(ui::tooltip(tip))
        };
        div()
            .id("bulk-bar")
            .debug_selector(|| "bulk-bar".into())
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .mx(px(8.))
            .mb(px(6.))
            .px(px(6.))
            .py(px(4.))
            .rounded(theme::r_lg())
            .bg(theme::accent_soft())
            .border_1()
            .border_color(theme::accent().opacity(0.35))
            .child(div().flex_none().px(px(4.)).text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(format!("{n} selected")))
            .child(div().flex_1())
            .when(any_unstaged, |d| d.child(btn("bulk-stage", "Stage", "plus", "Stage the selected files").on_click(cx.listener(|p, _, w, cx| p.bulk("stage", w, cx)))))
            .when(any_staged, |d| d.child(btn("bulk-unstage", "Unstage", "minus", "Unstage the selected files").on_click(cx.listener(|p, _, w, cx| p.bulk("unstage", w, cx)))))
            .child(btn("bulk-stash", "Stash", "collection", "Put the selected files' changes in a stash (git stash push -- files)").on_click(cx.listener(|p, _, w, cx| p.bulk("stash", w, cx))))
            .child(btn("bulk-reviewed", "Reviewed", "check", "Mark the selected files reviewed").on_click(cx.listener(|p, _, w, cx| p.bulk("reviewed", w, cx))))
            .when(any_unstaged && one_repo, |d| d.child(btn("bulk-discard", "Discard", "discard", "Discard the selected files' changes (asks first)").on_click(cx.listener(|p, _, w, cx| p.bulk("discard", w, cx)))))
            .child(ui::icon_button("bulk-clear", "close").debug_selector(|| "bulk-clear".into()).tooltip(ui::tooltip("Clear the selection")).on_click(cx.listener(|p, _, _, cx| {
                p.checked.clear();
                cx.notify();
            })))
            .into_any_element()
    }

    fn toggle_reviewed(&mut self, root: &Path, path: &str, cx: &mut Context<Self>) {
        let key = (root.to_path_buf(), path.to_string());
        if self.is_reviewed(root, path) {
            self.reviewed.remove(&key);
        } else {
            self.reviewed.insert(key, mtime(root, path));
        }
        self.keep_ticks(root);
        cx.notify();
    }

    /// Space: check the selected file and go to the next; on a checked one, uncheck it.
    fn mark_selected(&mut self, _: &MarkReviewed, _: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.selected.clone().filter(|s| !s.folder) else { return };
        let (root, path, key) = (sel.root.clone(), sel.path.clone(), tick_of(&sel));
        if self.is_reviewed(&root, &key) {
            self.toggle_reviewed(&root, &key, cx);
        } else {
            self.mark_reviewed(&root, &path, cx);
        }
    }

    // ------------------------------------------------------------ git actions

    /// The main button, or ⌘Enter in the message: what's picked under the button's arrow.
    fn press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let op = self.repo.read(cx).status.op.is_some();
        let st = &self.repo.read(cx).status;
        // Nothing changed, but commits are waiting: Commit & Push pushes them.
        let only_push = self.push_mode || (self.push_after && st.staged.is_empty() && st.unstaged.is_empty());
        if only_push && !op {
            // Once: the button goes back to committing.
            self.push_mode = false;
            return self.repo.update(cx, |r, cx| r.run_git(vec!["push".into()], cx));
        }
        self.push_next = self.push_after && !op;
        self.commit(None, false, self.amend, window, cx);
    }

    pub fn commit(&mut self, message: Option<String>, all: bool, amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_with(message, all, amend, false, window, cx);
    }

    /// `confirmed`: the user already chose to commit what the secrets check found.
    fn commit_with(&mut self, message: Option<String>, all: bool, amend: bool, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.committing {
            return;
        }
        let message = git::more::tidy_trailers(message.unwrap_or_else(|| self.commit_input.read(cx).text()).trim());
        let repo = self.repo.read(cx);
        if let Some(op) = repo.status.op.clone() {
            return self.continue_op(op, message, window, cx);
        }
        if message.is_empty() && !amend {
            self.focus_commit_input(window, cx);
            return cx.emit(Request::Error("Write a commit message first".into()));
        }
        if repo.status.staged.is_empty() && !all && !amend && !confirmed {
            if repo.status.unstaged.is_empty() {
                return cx.emit(Request::Error("Nothing to commit".into()));
            }
            // Smart commit: let the user confirm "stage everything" on the command line.
            let push = if self.push_next { "--push " } else { "" };
            return cx.emit(Request::CommandLine(format!("commit -a {push}{message}")));
        }
        let root = repo.root.clone();
        if !amend && !std::mem::take(&mut self.branch_ok) && let Some(branch) = git::more::default_branch_checked_out(&root) {
            return self.ask_default_branch(branch, message, all, window, cx);
        }
        let retry = message.clone();
        let no_verify = self.skip_hooks;
        let task = cx.background_executor().spawn(async move {
            if all {
                git::run(&root, &["add", "-A"])?;
            }
            // Env files or key-shaped strings in what's about to be committed: ask first.
            if !confirmed {
                let findings = crate::secrets::scan_staged(&root);
                if !findings.is_empty() {
                    return Ok((Err(findings), None));
                }
            }
            let (done, undo) = git::undo::track(
                &root,
                Some(git::undo::Kind::Commit),
                || git::commit(&root, &message, amend, no_verify),
                |r| r.is_ok(),
            );
            done.map(|out| (Ok(out), undo))
        });
        self.committing = true;
        cx.notify();
        self.commit_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |panel, _, cx| {
                panel.committing = false;
                cx.notify();
                match result {
                    Ok((Err(findings), _)) => panel.ask_secrets(findings, retry, amend, cx),
                    Ok((Ok(out), undo)) => {
                        panel.commit_input.update(cx, |ed, cx| ed.set_text("", cx));
                        panel.amend = false;
                        panel.skip_hooks = false;
                        panel.want_template = true;
                        let summary = out.lines().next().unwrap_or("Committed").to_string();
                        if !panel.repo.update(cx, |r, cx| r.remember(undo, cx)) {
                            cx.emit(Request::Message(summary));
                        }
                        if std::mem::take(&mut panel.push_next) {
                            return panel.repo.update(cx, |r, cx| r.run_git(vec!["push".into()], cx));
                        }
                    }
                    Err(e) => match e.downcast::<git::CommitFailed>() {
                        Ok(failed) => cx.emit(Request::CommitFailed(failed)),
                        Err(e) => cx.emit(Request::Error(format!("Commit failed: {e}"))),
                    },
                }
                panel.repo.update(cx, |repo, cx| {
                    repo.refresh_status(cx);
                    repo.refresh_log(cx);
                });
            })
            .ok();
        }));
    }

    /// Committing straight to main: make a branch for it first, or go ahead.
    fn ask_default_branch(&mut self, branch: String, message: String, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        let (panel, amend) = (cx.entity().downgrade(), self.amend);
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: format!("Commit straight to {branch}?"),
            detail: format!("{branch} is the repository's main branch. A new branch keeps it clean for a pull request: your staged changes and message come along."),
            buttons: vec!["Create Branch…".into(), "Commit Anyway".into()],
            danger: false,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |ix, window, cx| {
                let message = message.clone();
                panel
                    .update(cx, |p, cx| {
                        if ix == 0 {
                            p.refs.update(cx, |t, cx| t.run_act(refs::Act::Form(refs::FormKind::NewBranch { start: "HEAD".into() }), window, cx));
                        } else {
                            p.branch_ok = true;
                            p.commit_with(Some(message), all, amend, false, window, cx);
                        }
                    })
                    .ok();
            }),
        }));
    }

    /// What the secrets check found, in the themed dialog: Cancel by default, or commit anyway.
    fn ask_secrets(&mut self, findings: Vec<crate::secrets::Finding>, message: String, amend: bool, cx: &mut Context<Self>) {
        let panel = cx.entity().downgrade();
        let mut lines: Vec<String> = findings.iter().take(6).map(|f| format!("• {}", f.describe())).collect();
        if findings.len() > 6 {
            lines.push(format!("…and {} more", findings.len() - 6));
        }
        lines.push(String::new());
        lines.push("Unstage them first, or commit anyway if they're meant to be shared.".into());
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: "This commit may include secrets".into(),
            detail: lines.join("\n"),
            buttons: vec!["Commit Anyway".into()],
            danger: true,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |_, window, cx| {
                let message = message.clone();
                panel.update(cx, |p, cx| p.commit_with(Some(message), false, amend, true, window, cx)).ok();
            }),
        }));
    }

    /// Commit Merge / Continue Rebase / Continue Cherry-pick, without an editor popping up.
    fn continue_op(&mut self, op: git::OpState, message: String, window: &mut Window, cx: &mut Context<Self>) {
        let st = self.repo.read(cx).status.clone();
        if !st.conflicts.is_empty() {
            let n = st.conflicts.len();
            return cx.emit(Request::Error(format!("Resolve {n} conflicted file{} first (Merge changes)", if n == 1 { "" } else { "s" })));
        }
        if op.kind == git::OpKind::Merge && message.is_empty() {
            self.focus_commit_input(window, cx);
            return cx.emit(Request::Error("Write a commit message first".into()));
        }
        if !st.unstaged.iter().all(|c| c.status == FileStatus::Untracked) && op.kind != git::OpKind::Merge {
            // Rebase/cherry-pick need resolved files staged; stage the tracked changes like VS Code.
            let paths: Vec<String> = st.unstaged.iter().filter(|c| c.status != FileStatus::Untracked).map(|c| c.path.clone()).collect();
            let root = self.repo.read(cx).root.clone();
            git::stage(&root, &paths).ok();
        }
        let kind = op.kind;
        self.commit_input.update(cx, |ed, cx| ed.set_text("", cx));
        self.last_op = None;
        self.repo.update(cx, |r, cx| r.run_op(kind.continue_label(), cx, move |root| git::continue_op(root, kind, &message)));
    }

    fn abort_op(&mut self, cx: &mut Context<Self>) {
        let Some(op) = self.repo.read(cx).status.op.clone() else { return };
        self.commit_input.update(cx, |ed, cx| ed.set_text("", cx));
        self.repo.update(cx, |r, cx| r.run_op("Abort", cx, move |root| git::abort_op(root, op.kind)));
    }

    fn skip_op(&mut self, cx: &mut Context<Self>) {
        let Some(op) = self.repo.read(cx).status.op.clone() else { return };
        self.repo.update(cx, |r, cx| r.run_op("Skip", cx, move |root| git::skip_op(root, op.kind)));
    }

    fn render_op_banner(&self, op: &git::OpState, conflicts: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str| ui::button(id, label, None, ui::Btn::Secondary).h(theme::row_h()).px(px(8.));
        let detail = if conflicts > 0 {
            format!("{conflicts} conflicted file{} left: open {} to resolve, save to mark resolved", if conflicts == 1 { "" } else { "s" }, if conflicts == 1 { "it" } else { "them" })
        } else {
            format!("No conflicts left: {}", op.kind.continue_label())
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(8.))
            .rounded(theme::r_md())
            .bg(theme::soft(theme::warning()))
            .child(div().flex().items_center().gap(px(6.)).child(ui::small_icon("warning", theme::warning())).child(div().text_color(theme::fg_bright()).child(op.label.clone())))
            .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(detail))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .text_size(theme::text_sm())
                    .child(button("op-abort", "Abort").on_click(cx.listener(|p, _, _, cx| p.abort_op(cx))))
                    .when(op.kind.can_skip(), |d| d.child(button("op-skip", "Skip this commit").on_click(cx.listener(|p, _, _, cx| p.skip_op(cx))))),
            )
    }

    pub fn stage(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.repo.update(cx, |repo, cx| repo.run_op("Stage", cx, move |root| git::stage(root, &paths).map(|_| String::new())));
    }

    pub fn unstage(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let initial = self.repo.read(cx).status.is_initial();
        self.repo.update(cx, |repo, cx| repo.run_op("Unstage", cx, move |root| git::unstage(root, &paths, initial).map(|_| String::new())));
    }

    /// Asks like VS Code before discarding: tracked changes are lost for good, untracked
    /// files go to the Trash. With both, you can discard everything or only the tracked ones.
    pub(crate) fn ask_discard(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let st = self.repo.read(cx).status.clone();
        let is_untracked = |p: &String| st.unstaged.iter().any(|c| &c.path == p && c.status == FileStatus::Untracked);
        let (untracked, tracked): (Vec<String>, Vec<String>) = paths.into_iter().partition(is_untracked);
        let Some(ask) = discard_prompt(&tracked, &untracked) else { return };
        let _ = window;
        let panel = cx.entity().downgrade();
        let choices = ask.buttons.clone();
        cx.emit(Request::Ask(crate::dialog::Ask {
            cancel_default: false,
            cancel_label: None,
            output: None,
            title: ask.message,
            detail: ask.detail,
            buttons: ask.buttons.into_iter().map(|(label, _)| label).collect(),
            danger: true,
            on_answer: std::rc::Rc::new(move |ix, _, cx| {
                let Some((_, what)) = choices.get(ix).cloned() else { return };
                let (tracked, untracked) = (tracked.clone(), if what == DiscardWhat::TrackedOnly { Vec::new() } else { untracked.clone() });
                panel.update(cx, |panel, cx| panel.run_discard(tracked, untracked, cx)).ok();
            }),
        }));
    }

    fn run_discard(&mut self, tracked: Vec<String>, untracked: Vec<String>, cx: &mut Context<Self>) {
        let n = tracked.len() + untracked.len();
        self.repo.update(cx, |repo, cx| {
            repo.run_op("Discard", cx, move |root| {
                if !tracked.is_empty() {
                    git::discard(root, &tracked)?;
                }
                for p in &untracked {
                    trash::delete(root.join(p)).map_err(|e| anyhow::anyhow!("couldn't move {p} to the Trash: {e}"))?;
                }
                Ok(format!("Discarded {n} file{}", if n == 1 { "" } else { "s" }))
            })
        });
    }

    /// Opens a change's diff (the file itself for an untracked or conflicted one). The change
    /// belongs to the repository in use, which the caller made sure of.
    fn open_change(&self, staged: bool, change: &Change, preview: bool, cx: &mut Context<Self>) {
        let root = self.repo.read(cx).root.clone();
        if change.status == FileStatus::Conflicted {
            let path = root.join(&change.path);
            return cx.emit(if preview { Request::ShowFile(path) } else { Request::OpenFile { path, line: None, preview } });
        }
        let (left, right) = if staged {
            let left = if change.status == FileStatus::Added { Rev::Empty } else { Rev::Commit("HEAD".into()) };
            let right = if change.status == FileStatus::Deleted { Rev::Empty } else { Rev::Index };
            (left, right)
        } else {
            let right = if change.status == FileStatus::Deleted { Rev::Empty } else { Rev::Working };
            (Rev::Index, right)
        };
        cx.emit(Request::OpenDiff {
            spec: DiffSpec { path: change.path.clone(), old_path: change.orig_path.clone(), left, right, back: None },
            preview,
        });
    }

    /// A file of the Branch tab: everything its branch changed since the base, as it is now.
    fn open_branch_change(&self, root: &Path, change: &Change, preview: bool, cx: &mut Context<Self>) {
        let Some(s) = self.since.get(root) else { return };
        let left = if change.status == FileStatus::Added { Rev::Empty } else { Rev::Commit(s.mb.clone()) };
        let right = if change.status == FileStatus::Deleted { Rev::Empty } else { Rev::Working };
        let back = Some(Back::Compare(s.base.clone(), git::WORK.into()));
        cx.emit(Request::OpenDiff { spec: DiffSpec { path: change.path.clone(), old_path: change.orig_path.clone(), left, right, back }, preview });
    }

    /// Opens a card's tab: what isn't committed, or everything its branch changed.
    fn set_scope(&mut self, root: &Path, scope: Scope, cx: &mut Context<Self>) {
        self.use_repo(root, cx);
        self.scope.insert(root.to_path_buf(), scope);
        if let Some(name) = self.repos.iter().find(|r| r.read(cx).root == root).map(|r| r.read(cx).name())
            && ui::is_folded(repo_fold_key(&name))
        {
            ui::toggle_fold(repo_fold_key(&name));
        }
        if self.selected.as_ref().is_some_and(|s| s.root == root) {
            self.selected = None;
        }
        cx.notify();
    }

    /// [ or ]: the other tab of the card in use.
    fn switch_scope(&mut self, _: &SwitchScope, _: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo.read(cx).root.clone();
        let next = if self.scope_of(&root) == Scope::Work { Scope::Branch } else { Scope::Work };
        self.set_scope(&root, next, cx);
    }

    /// N: the next file not reviewed yet, after the one picked, in any card.
    fn next_unreviewed(&mut self, _: &NextUnreviewed, _: &mut Window, cx: &mut Context<Self>) {
        let items = self.items(cx);
        let at = self.selected.as_ref().and_then(|s| items.iter().position(|i| i == s)).map_or(0, |p| p + 1);
        match items[at..].iter().chain(&items[..at]).find(|i| !self.is_reviewed(&i.root, &tick_of(i))).cloned() {
            Some(item) => self.open_item(item, true, cx),
            None => cx.emit(Request::Message("Everything is reviewed".into())),
        }
    }

    /// The branches a card's Branch tab can start from.
    fn base_menu(&mut self, root: &Path, at: Point<Pixels>, cx: &mut Context<Self>) {
        let now = self.since.get(root).map(|s| s.base.clone()).unwrap_or_default();
        let items = git::branches(root)
            .into_iter()
            .map(|b| {
                let (r, pick) = (root.to_path_buf(), b.clone());
                ui::pop_item(b.clone(), "", move |p: &mut Self, _, cx| {
                    p.bases.insert(r.clone(), pick.clone());
                    p.since.remove(&r);
                    p.load_since(r.clone(), cx);
                })
                .map(|i| i.checked(b == now))
            })
            .collect();
        self.menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }

    // ------------------------------------------------------------ list model

    /// The queue: each repository with changes, then its files (conflicts, not staged, staged), or
    /// with the tree view its folders and files.
    fn queue(&self, cx: &App) -> Vec<QRow> {
        self.queue_with(&self.collapsed, true, cx)
    }

    fn scope_of(&self, root: &Path) -> Scope {
        self.scope.get(root).copied().unwrap_or_default()
    }

    /// `shown`: what is on screen (folded cards closed, the filter and "Hide reviewed"
    /// applied); off, every file of each card's open tab (progress, "next", bulk actions).
    fn queue_with(&self, collapsed: &HashSet<String>, shown: bool, cx: &App) -> Vec<QRow> {
        let q = if shown { self.filter.read(cx).text().trim().to_lowercase() } else { String::new() };
        let active = self.repo.read(cx).root.clone();
        let (mut rows, mut quiet) = (Vec::new(), Vec::new());
        for repo in &self.repos {
            let repo = repo.read(cx);
            let (root, st, name) = (repo.root.clone(), &repo.status, repo.name());
            // Each path once: conflicts first, then by name; one partly staged is its unstaged part, with a dot.
            let conflicted: HashSet<&str> = st.conflicts.iter().map(|c| c.path.as_str()).collect();
            let unstaged: HashSet<&str> = st.unstaged.iter().map(|c| c.path.as_str()).collect();
            let staged: HashSet<&str> = st.staged.iter().map(|c| c.path.as_str()).collect();
            let mut work: Vec<(bool, bool, Change)> = by_name(&st.conflicts).into_iter().map(|c| (false, false, c.clone())).collect();
            let rest: Vec<Change> = st.unstaged.iter().chain(st.staged.iter().filter(|c| !unstaged.contains(c.path.as_str()))).filter(|c| !conflicted.contains(c.path.as_str())).cloned().collect();
            work.extend(by_name(&rest).into_iter().map(|c| (!unstaged.contains(c.path.as_str()), staged.contains(c.path.as_str()), c.clone())));
            let branch: Vec<(bool, bool, Change)> = self.since.get(&root).map(|s| by_name(&s.files).into_iter().map(|c| (false, false, c.clone())).collect()).unwrap_or_default();
            if work.is_empty() && branch.is_empty() {
                if q.is_empty() || name.to_lowercase().contains(&q) {
                    quiet.push(QRow::Quiet { root, name });
                }
                continue;
            }
            let scope = self.scope_of(&root);
            let is_branch = scope == Scope::Branch;
            let tick = |p: &str| if is_branch { format!("{BRANCH_TICK}{p}") } else { p.to_string() };
            let mut files = if is_branch { branch.clone() } else { work.clone() };
            let left = files.iter().filter(|f| !self.is_reviewed(&root, &tick(&f.2.path))).count();
            if !q.is_empty() && !name.to_lowercase().contains(&q) {
                files.retain(|f| f.2.path.to_lowercase().contains(&q));
                if files.is_empty() {
                    continue;
                }
            }
            if shown && self.hide_reviewed {
                let sel = self.selected.as_ref();
                files.retain(|f| !self.is_reviewed(&root, &tick(&f.2.path)) || sel.is_some_and(|s| s.root == root && s.path == f.2.path));
            }
            let mut paths = Paths::default();
            st.conflicts.iter().chain(&st.unstaged).for_each(|c| paths.add(false, c));
            st.staged.iter().for_each(|c| paths.add(true, c));
            let folded = shown && ui::is_folded(repo_fold_key(&name));
            rows.push(QRow::Card { root: root.clone(), name: name.clone(), scope, folded, paths, work: work.len(), branch: branch.len(), left });
            if folded {
                continue;
            }
            if files.is_empty() {
                rows.push(QRow::Empty { root: root.clone(), scope });
            }
            let list = |fs: &[(bool, bool, Change)], key: &str, rows: &mut Vec<QRow>| {
                if self.as_tree {
                    let plain: Vec<(bool, Change)> = fs.iter().map(|(s, _, c)| (*s, c.clone())).collect();
                    let dots: HashSet<&str> = fs.iter().filter(|f| f.1).map(|f| f.2.path.as_str()).collect();
                    for mut r in tree_rows(&root, key, &plain, collapsed) {
                        match &mut r {
                            QRow::File { dot, branch, change, .. } => (*dot, *branch) = (dots.contains(change.path.as_str()), is_branch),
                            // Nothing in a branch's folder can be staged or discarded from here.
                            QRow::Folder { paths, .. } if is_branch => *paths = Paths::default(),
                            _ => {}
                        }
                        rows.push(r);
                    }
                } else {
                    rows.extend(fs.iter().map(|(s, d, c)| QRow::File { root: root.clone(), staged: *s, dot: *d, branch: is_branch, change: c.clone(), depth: 0 }));
                }
            };
            let conflicts = if is_branch { 0 } else { files.iter().take_while(|f| f.2.status == FileStatus::Conflicted).count() };
            if conflicts > 0 {
                rows.push(QRow::Caption { text: format!("Conflicts · {conflicts}"), conflicts: true });
                list(&files[..conflicts], "conflicts:", &mut rows);
                if files.len() > conflicts {
                    rows.push(QRow::Caption { text: "Changes".into(), conflicts: false });
                }
            }
            list(&files[conflicts..], if is_branch { "branch:" } else { "work:" }, &mut rows);
            if shown && root == active && !is_branch && !work.is_empty() {
                rows.push(QRow::Commit);
            }
        }
        if shown && !quiet.is_empty() {
            rows.push(QRow::QuietHead(quiet.len()));
            rows.extend(quiet);
        }
        rows
    }

    /// Every file of the queue, folded folders opened, in the order shown.
    fn items(&self, cx: &App) -> Vec<Item> {
        self.queue_with(&HashSet::new(), false, cx)
            .into_iter()
            .filter_map(|r| match r {
                QRow::File { root, staged, branch, change, .. } => Some(Item { root, staged, path: change.path, folder: false, branch }),
                _ => None,
            })
            .collect()
    }

    /// What keyboard navigation can land on, in order: the folders and files shown.
    fn nav(&self, cx: &App) -> Vec<(Item, usize)> {
        self.queue(cx)
            .into_iter()
            .filter_map(|r| match r {
                QRow::File { root, staged, branch, change, depth, .. } => Some((Item { root, staged, path: change.path, folder: false, branch }, depth)),
                QRow::Folder { root, key, depth, .. } => Some((Item { root, staged: false, path: key, folder: true, branch: false }, depth)),
                _ => None,
            })
            .collect()
    }

    fn change_for(&self, item: &Item, cx: &App) -> Option<Change> {
        if item.branch {
            return self.since.get(&item.root)?.files.iter().find(|c| c.path == item.path).cloned();
        }
        let repo = self.repos.iter().find(|r| r.read(cx).root == item.root)?;
        let st = &repo.read(cx).status;
        let list = if item.staged { &st.staged } else { &st.unstaged };
        list.iter().chain(st.conflicts.iter()).find(|c| c.path == item.path).cloned()
    }

    /// The paths under the folder with this key, and whether it is open.
    fn folder(&self, key: &str, cx: &App) -> Option<(PathBuf, Paths)> {
        self.queue(cx).into_iter().find_map(|r| match r {
            QRow::Folder { root, key: k, paths, .. } if k == key => Some((root, paths)),
            _ => None,
        })
    }

    fn toggle_folder(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_string());
        }
        cx.notify();
    }

    /// Stages what is unstaged in the folder, or (nothing left to stage) unstages it.
    fn stage_folder(&mut self, root: &Path, paths: Paths, cx: &mut Context<Self>) {
        self.use_repo(root, cx);
        if paths.unstaged.is_empty() { self.unstage(paths.staged, cx) } else { self.stage(paths.unstaged, cx) }
    }

    fn set_tree(&mut self, tree: bool, cx: &mut Context<Self>) {
        self.as_tree = tree;
        // A folder has no row in the list.
        if self.selected.as_ref().is_some_and(|s| s.folder && !tree) {
            self.selected = None;
        }
        cx.notify();
    }

    fn move_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        let nav = self.nav(cx);
        if nav.is_empty() {
            return;
        }
        let cur = self.selected.as_ref().and_then(|s| nav.iter().position(|(i, _)| i == s));
        let next = match cur {
            Some(c) => (c as isize + delta).clamp(0, nav.len() as isize - 1) as usize,
            None => 0,
        };
        self.select(nav[next].0.clone(), cx);
    }

    /// ⇧↓ / ⇧↑: the selection grows by the next file (the bulk bar shows from two).
    fn extend_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(cur) = self.selected.clone().filter(|i| !i.folder) {
            self.checked.insert(cur);
        }
        self.move_sel(delta, cx);
        if let Some(cur) = self.selected.clone().filter(|i| !i.folder) {
            self.checked.insert(cur);
        }
        cx.notify();
    }

    /// Picks a file or folder: commits go to its repository.
    fn select(&mut self, item: Item, cx: &mut Context<Self>) {
        self.use_repo(&item.root, cx);
        // The queue's children are its rows: the repository and folder rows count too.
        let at = self.queue(cx).iter().position(|r| match r {
            QRow::File { root, staged, branch, change, .. } => !item.folder && *root == item.root && *staged == item.staged && *branch == item.branch && change.path == item.path,
            QRow::Folder { root, key, .. } => item.folder && *root == item.root && *key == item.path,
            _ => false,
        });
        if let Some(ix) = at {
            self.changes_scroll.scroll_to_item(ix);
        }
        self.selected = Some(item);
        cx.notify();
    }

    /// Picks a file and shows its diff (a folder just opens or folds).
    fn open_item(&mut self, item: Item, preview: bool, cx: &mut Context<Self>) {
        self.select(item.clone(), cx);
        if item.folder {
            return self.toggle_folder(&item.path, cx);
        }
        if let Some(change) = self.change_for(&item, cx) {
            if item.branch { self.open_branch_change(&item.root, &change, preview, cx) } else { self.open_change(item.staged, &change, preview, cx) }
        }
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.checked.clear();
        self.move_sel(1, cx)
    }
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.checked.clear();
        self.move_sel(-1, cx)
    }
    fn top(&mut self, _: &Top, _: &mut Window, cx: &mut Context<Self>) { self.move_sel(isize::MIN / 2, cx) }
    fn bottom(&mut self, _: &Bottom, _: &mut Window, cx: &mut Context<Self>) { self.move_sel(isize::MAX / 2, cx) }

    fn open(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.selected.clone() {
            self.open_item(item, false, cx);
        }
    }

    /// On a folder: open it. (Files have nothing to open here.)
    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Item { folder: true, path, .. }) = self.selected.clone()
            && self.collapsed.contains(&path)
        {
            self.toggle_folder(&path, cx);
        }
    }

    /// On an open folder: fold it. On a file, or a folded folder: go up to the folder it is in.
    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.selected.clone() else { return };
        if sel.folder && !self.collapsed.contains(&sel.path) {
            return self.toggle_folder(&sel.path, cx);
        }
        let nav = self.nav(cx);
        let Some(at) = nav.iter().position(|(i, _)| *i == sel) else { return };
        // Rows inside a folder are one level deeper than it.
        let Some(up) = nav[at].1.checked_sub(1) else { return };
        if let Some((parent, _)) = nav[..at].iter().rev().find(|(i, d)| i.folder && i.root == sel.root && *d == up) {
            self.select(parent.clone(), cx);
        }
    }

    fn toggle_stage(&mut self, _: &ToggleStage, _: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.selected.clone().filter(|s| !s.branch) else { return };
        if sel.folder {
            if let Some((root, paths)) = self.folder(&sel.path, cx) {
                self.stage_folder(&root, paths, cx);
            }
        } else {
            // Keep the cursor on the next row, like lazygit.
            self.move_sel(1, cx);
            if sel.staged { self.unstage(vec![sel.path], cx) } else { self.stage(vec![sel.path], cx) }
        }
    }

    fn discard(&mut self, _: &Discard, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.selected.clone().filter(|s| !s.branch) else { return };
        if sel.folder {
            if let Some((root, paths)) = self.folder(&sel.path, cx) {
                self.use_repo(&root, cx);
                self.ask_discard(paths.unstaged, window, cx);
            }
        } else if !sel.staged {
            self.ask_discard(vec![sel.path], window, cx);
        }
    }

    fn open_file(&mut self, _: &OpenFile, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Item { root, path, folder: false, .. }) = self.selected.clone() {
            cx.emit(Request::OpenFile { path: root.join(path), line: None, preview: false });
        }
    }

    fn on_focus_commit(&mut self, _: &FocusCommit, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_commit_input(window, cx);
    }

    /// Every repository of the queue reads its changes again; the one in use, its history too.
    fn refresh(&mut self, _: &Refresh, _: &mut Window, cx: &mut Context<Self>) {
        for r in self.repos.clone() {
            if r == self.repo { r.update(cx, |r, cx| r.refresh_all(cx)) } else { r.update(cx, |r, cx| r.refresh_status(cx)) }
        }
    }

    fn run_menu(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let st = self.repo.read(cx).status.clone();
        let git = |p: &mut Self, args: &[&str], cx: &mut Context<Self>| {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            p.repo.update(cx, |r, cx| r.run_git(args, cx));
        };
        match ix {
            0 => git(self, &["pull"], cx),
            1 => git(self, &["push"], cx),
            2 => git(self, &["fetch", "--all", "--prune"], cx),
            3 => git(self, &["pull", "--rebase"], cx),
            4 => {
                let paths = st.unstaged.iter().map(|c| c.path.clone()).collect();
                self.stage(paths, cx)
            }
            5 => {
                let paths = st.staged.iter().map(|c| c.path.clone()).collect();
                self.unstage(paths, cx)
            }
            6 => {
                let all: Vec<String> = st.unstaged.iter().map(|c| c.path.clone()).collect();
                self.ask_discard(all, window, cx)
            }
            7 => {
                self.amend = !self.amend;
                self.focus_commit_input(window, cx);
            }
            8 => cx.emit(Request::CommandLine("commit --amend ".into())),
            9 => git(self, &["reset", "--soft", "HEAD~1"], cx),
            10 => git(self, &["stash", "push", "--include-untracked"], cx),
            11 => git(self, &["stash", "pop"], cx),
            12 => cx.emit(Request::CommandLine("checkout ".into())),
            13 => cx.emit(Request::CommandLine("branch ".into())),
            14 => cx.emit(Request::CommandLine("git ".into())),
            15 => cx.emit(Request::CommandLine("stash-save ".into())),
            16 => cx.emit(Request::CommandLine("patch-apply ".into())),
            17 => cx.emit(Request::CommandLine("find ".into())),
            18 => {
                let root = self.repo.read(cx).root.clone();
                cx.emit(Request::OpenGitTab(root));
            }
            _ => self.repo.update(cx, |r, cx| r.refresh_all(cx)),
        }
        cx.notify();
    }

    /// A text box of the panel has the keyboard: letters type instead of acting on the list.
    fn typing(&self, window: &Window, cx: &App) -> bool {
        self.commit_input.read(cx).focus_handle(cx).contains_focused(window, cx) || self.filter.read(cx).focus_handle(cx).contains_focused(window, cx) || self.refs.read(cx).typing(window, cx)
    }

    /// Under the commit button's arrow: what the button does — commit, commit and push,
    /// commit amending the last one, or push the current branch (setting its upstream when it has none, like the terminal).
    fn commit_menu(&self) -> Vec<Option<ui::PopItem<Self>>> {
        let modes = [("commit-menu-commit", "Commit"), ("commit-menu-both", "Commit & Push"), ("commit-menu-amend", "Commit (Amend)"), ("commit-menu-push", "Push")];
        let current = if self.push_mode { 3 } else if self.amend { 2 } else { self.push_after as usize };
        let mut out = Vec::new();
        for (ix, (id, label)) in modes.into_iter().enumerate() {
            if ix == 3 {
                out.push(None);
            }
            // Picks what the main button does; nothing runs until it's clicked.
            out.push(ui::pop_item(label, "", move |p: &mut Self, _, _| {
                p.push_mode = ix == 3;
                p.amend = ix == 2;
                p.push_after = ix == 1;
            }).map(|i| i.checked(ix == current).sel(id)));
        }
        out.push(None);
        out.push(ui::pop_item("Skip hooks (this commit)", "", |p: &mut Self, _, _| p.skip_hooks = !p.skip_hooks).map(|i| i.checked(self.skip_hooks).sel("commit-menu-skip-hooks")));
        out
    }

    fn header_menu(&self) -> Vec<Option<ui::PopItem<Self>>> {
        let items: [(&str, &str); 20] = [
            ("Pull", ":pull"),
            ("Push", ":push"),
            ("Fetch (all, prune)", ":fetch"),
            ("Pull (rebase)", ""),
            ("Stage all changes", ""),
            ("Unstage all", ""),
            ("Discard all changes…", ""),
            (if self.amend { "Amend mode: on" } else { "Amend mode: off" }, ""),
            ("Amend last commit with message…", ""),
            ("Undo last commit (keep changes)", ""),
            ("Stash all (incl. untracked)", ":stash"),
            ("Pop stash", ""),
            ("Checkout branch…", ":checkout"),
            ("Create branch…", ":branch"),
            ("Run git command…", ":git"),
            ("Stash with a message…", ":stash-save"),
            ("Apply a patch file…", ":patch-apply"),
            ("Search the history…", ":find"),
            ("Open the Git tab (history)", ""),
            ("Refresh", "r"),
        ];
        let mut out = Vec::new();
        for (ix, (label, hint)) in items.into_iter().enumerate() {
            if matches!(ix, 4 | 7 | 10 | 12 | 14 | 15 | 17) {
                out.push(None);
            }
            out.push(ui::pop_item(label.to_string(), hint, move |p: &mut Self, w, cx| p.run_menu(ix, w, cx)));
        }
        out
    }

    // ------------------------------------------------------------ rendering

    /// A card's header: the project (folder, branch, how far from its remote, what's left to
    /// review), then its tabs, and a line on what the open one is. A click makes it the project
    /// in use; the chevron folds it; hovered, it reviews, stages, unstages or discards.
    #[allow(clippy::too_many_arguments)]
    fn render_card(&self, ix: usize, root: &Path, name: &str, scope: Scope, folded: bool, paths: &Paths, counts: (usize, usize, usize), cx: &mut Context<Self>) -> AnyElement {
        let (work, branch_n, left) = counts;
        let active = self.repo.read(cx).root == root;
        let Some(repo) = self.repos.iter().find(|r| r.read(cx).root == root) else { return div().into_any_element() };
        let (branch, ahead, behind) = {
            let r = repo.read(cx);
            (r.branch_label(), r.status.ahead, r.status.behind)
        };
        let base = self.since.get(root).map(|s| s.base.clone()).unwrap_or_else(|| "…".into());
        let place = root.parent().map(crate::file_tree::short_dir).unwrap_or_default();
        let sync = [(ahead, "↑"), (behind, "↓")].iter().filter(|(n, _)| *n > 0).map(|(n, a)| format!("{a}{n}")).collect::<Vec<_>>().join(" ");
        let fold_key = repo_fold_key(name);
        let sel = |what: &str| {
            let s = format!("{what}-{name}");
            move || s.clone()
        };
        let root = root.to_path_buf();
        let (r1, r2, r3, r4, r5, r6) = (root.clone(), root.clone(), root.clone(), root.clone(), root.clone(), root.clone());
        let (discard, stage, unstage) = (paths.unstaged.clone(), paths.unstaged.clone(), paths.staged.clone());
        let buttons = ui::hover_actions("repo", false, card_bg())
            .top(px(4.))
            .bottom(gpui::auto())
            .h(theme::row_h())
            .child(ui::icon_button(("repo-review", ix), "split").debug_selector(sel("queue-review")).tooltip(ui::tooltip("Review my changes on this branch in a tab")).on_click(cx.listener(move |p, _, _, cx| {
                cx.stop_propagation();
                p.for_repo(&r1, cx);
                cx.emit(Request::ReviewWork { pick_base: false });
            })))
            .when(!discard.is_empty(), |d| {
                let r = root.clone();
                d.child(ui::icon_button(("discard-all", ix), "discard").debug_selector(sel("discard-all")).tooltip(ui::tooltip("Discard all changes (asks first)")).on_click(cx.listener(move |p, _, window, cx| {
                    cx.stop_propagation();
                    p.use_repo(&r, cx);
                    p.ask_discard(discard.clone(), window, cx);
                })))
            })
            .when(!unstage.is_empty(), |d| {
                let r = root.clone();
                d.child(ui::icon_button(("unstage-all", ix), "minus").debug_selector(sel("unstage-all")).tooltip(ui::tooltip("Unstage all")).on_click(cx.listener(move |p, _, _, cx| {
                    cx.stop_propagation();
                    p.use_repo(&r, cx);
                    p.unstage(unstage.clone(), cx);
                })))
            })
            .when(!stage.is_empty(), |d| {
                let r = root.clone();
                d.child(ui::icon_button(("stage-all", ix), "plus").debug_selector(sel("stage-all")).tooltip(ui::tooltip("Stage all")).on_click(cx.listener(move |p, _, _, cx| {
                    cx.stop_propagation();
                    p.use_repo(&r, cx);
                    p.stage(stage.clone(), cx);
                })))
            })
            .child(ui::icon_button(("repo-more", ix), "ellipsis").debug_selector(sel("queue-more")).tooltip(ui::tooltip("Review, compare branches, history, sync")).on_click(cx.listener(move |p, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                p.for_repo(&r2, cx);
                p.menu = Some(ui::PopMenu::new(ev.position(), p.repo_row_menu(&r2)));
                cx.notify();
            })));
        let head = div()
            .id(("card", ix))
            .debug_selector(sel("repo-row"))
            .group("repo")
            .relative()
            .flex()
            .items_start()
            .gap(px(6.))
            .px(px(6.))
            .pt(px(7.))
            .pb(px(if folded { 7. } else { 4. }))
            .cursor_pointer()
            .on_click(cx.listener(move |p, _, _, cx| p.use_repo(&r3, cx)))
            .child(
                div()
                    .id(("repo-fold", ix))
                    .debug_selector(sel("repo-fold"))
                    .flex_none()
                    .mt(px(4.))
                    .child(ui::small_icon(if folded { "chevron-right" } else { "chevron-down" }, theme::fg_muted()).size(px(10.)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        ui::toggle_fold(fold_key);
                        cx.notify();
                    })),
            )
            .child(ui::repo_badge(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(6.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(if active { theme::fg_bright() } else { theme::fg() }).child(name.to_string()))
                            .child(div().min_w_0().overflow_hidden().text_ellipsis().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(place)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .text_size(theme::text_sm())
                            .child(
                                div()
                                    .id(("card-branch", ix))
                                    .debug_selector(sel("card-branch"))
                                    .flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(4.))
                                    .px(px(4.))
                                    .ml(px(-4.))
                                    .rounded(theme::r_sm())
                                    .font_family(theme::mono_font())
                                    .text_color(theme::fg_dim())
                                    .hover(|s| s.bg(theme::ghost_hover()).text_color(theme::fg()))
                                    .tooltip(ui::tooltip("Switch branch"))
                                    .child(ui::small_icon("git", theme::fg_muted()).size(px(11.)))
                                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(branch.clone()))
                                    .on_click(cx.listener(move |p, _, _, cx| {
                                        cx.stop_propagation();
                                        p.for_repo(&r4, cx);
                                        cx.emit(Request::CommandLine("checkout ".into()));
                                    })),
                            )
                            .when(!sync.is_empty(), |d| d.child(div().flex_none().text_color(theme::fg_dim()).child(sync))),
                    ),
            )
            .child(
                div()
                    .id(("card-left", ix))
                    .flex_none()
                    .mt(px(1.))
                    .text_size(theme::text_sm())
                    .font_weight(FontWeight::MEDIUM)
                    .tooltip(ui::tooltip("Left to review in this tab"))
                    .when(left > 0, |d| d.text_color(theme::accent_text()).child(left.to_string()))
                    .when(left == 0, |d| d.child(ui::small_icon("check", theme::success()).size(px(12.)))),
            )
            .child(buttons);
        if folded {
            return head.into_any_element();
        }
        let tab = |id: &'static str, label: String, n: Option<usize>, on: bool| {
            div()
                .id((id, ix))
                .debug_selector({
                    let s = format!("scope-{id}-{name}");
                    move || s.clone()
                })
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .h(px(22.))
                .px(px(8.))
                .rounded(theme::r_md())
                .text_size(theme::text_sm())
                .cursor_pointer()
                .when(on, |d| d.bg(theme::accent_soft()).text_color(theme::fg_bright()).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.text_color(theme::fg_dim()).hover(|s| s.bg(theme::ghost_hover())))
                .child(label)
                .children(n.map(|n| div().text_color(theme::fg_muted()).child(n.to_string())))
        };
        let tabs = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .px(px(6.))
            .child(tab("work", "Uncommitted".into(), Some(work), scope == Scope::Work).on_click(cx.listener(move |p, _, _, cx| p.set_scope(&r5, Scope::Work, cx))))
            .child(tab("branch", format!("Branch ← {base}"), Some(branch_n), scope == Scope::Branch).on_click(cx.listener(move |p, _, _, cx| p.set_scope(&r6, Scope::Branch, cx))))
            .child({
                let r = root.clone();
                tab("compare", "+ Compare".into(), None, false).tooltip(ui::tooltip("Compare two branches of this project")).on_click(cx.listener(move |p, _, _, cx| {
                    p.for_repo(&r, cx);
                    cx.emit(Request::CommandLine("compare ".into()));
                }))
            });
        let link = |id: &'static str, text: String| {
            div().id((id, ix)).debug_selector({
                let s = format!("{id}-{name}");
                move || s.clone()
            }).text_color(theme::accent_text()).cursor_pointer().hover(|s| s.underline()).child(text)
        };
        let info = div().flex().flex_wrap().items_center().gap(px(4.)).px(px(10.)).pt(px(4.)).pb(px(2.)).text_size(theme::text_sm()).text_color(theme::fg_muted());
        let info = match scope {
            Scope::Work => info.child(format!("Not committed yet, on {branch}")),
            Scope::Branch => {
                let (r, r2, b) = (root.clone(), root.clone(), base.clone());
                info.child(format!("Everything {branch} changed since"))
                    .child(link("card-base", format!("{base} ▾")).on_click(cx.listener(move |p, ev: &ClickEvent, _, cx| p.base_menu(&r, ev.position(), cx))))
                    .child("·")
                    .child(link("card-tab", "open in a tab".into()).on_click(cx.listener(move |p, _, _, cx| {
                        p.for_repo(&r2, cx);
                        cx.emit(Request::Compare { base: Some(b.clone()), other: git::WORK.into() });
                    })))
            }
        };
        div().flex().flex_col().child(head).child(tabs).child(info).into_any_element()
    }

    /// The open tab has no files: says so, and where there may be some.
    fn render_empty(&self, ix: usize, root: &Path, scope: Scope, cx: &mut Context<Self>) -> AnyElement {
        let row = div().flex().flex_wrap().gap(px(4.)).px(px(10.)).py(px(6.)).text_size(theme::text_sm()).text_color(theme::fg_muted());
        match scope {
            Scope::Work => {
                let r = root.to_path_buf();
                row.child("Nothing uncommitted. Try")
                    .child(div().id(("empty-branch", ix)).text_color(theme::accent_text()).cursor_pointer().hover(|s| s.underline()).child("Branch").on_click(cx.listener(move |p, _, _, cx| p.set_scope(&r, Scope::Branch, cx))))
                    .child("to see what this branch changed.")
                    .into_any_element()
            }
            Scope::Branch => row.child("This branch has changed nothing since its base.").into_any_element(),
        }
    }

    /// The projects with nothing to review: a line each; hovered, compare two of its branches,
    /// review it in a tab, or its menu.
    fn render_quiet(&self, ix: usize, root: &Path, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let active = self.repo.read(cx).root == root;
        let branch = self.repos.iter().find(|r| r.read(cx).root == root).map(|r| r.read(cx).branch_label()).unwrap_or_default();
        let sel = |what: &str| {
            let s = format!("{what}-{name}");
            move || s.clone()
        };
        let (r1, r2, r3, r4) = (root.to_path_buf(), root.to_path_buf(), root.to_path_buf(), root.to_path_buf());
        let actions = ui::hover_actions("quiet", false, if active { theme::selected() } else { theme::bg_side() })
            .child(ui::button(("project-compare", ix), "Compare branches", None, ui::Btn::Ghost).debug_selector(sel("project-compare")).on_click(cx.listener(move |p, _, _, cx| {
                cx.stop_propagation();
                p.for_repo(&r1, cx);
                cx.emit(Request::CommandLine("compare ".into()));
            })))
            .child(ui::icon_button(("project-review", ix), "split").debug_selector(sel("project-review")).tooltip(ui::tooltip("Review my changes on this branch in a tab")).on_click(cx.listener(move |p, _, _, cx| {
                cx.stop_propagation();
                p.for_repo(&r2, cx);
                cx.emit(Request::ReviewWork { pick_base: false });
            })))
            .child(ui::icon_button(("project-more", ix), "ellipsis").debug_selector(sel("project-more")).tooltip(ui::tooltip("Switch branch, history, sync")).on_click(cx.listener(move |p, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                p.for_repo(&r3, cx);
                p.menu = Some(ui::PopMenu::new(ev.position(), p.repo_row_menu(&r3)));
                cx.notify();
            })));
        ui::row(("quiet", ix), active, false)
            .debug_selector(sel("project-row"))
            .group("quiet")
            .relative()
            .tooltip(ui::tooltip_text(format!("{}\nClick to work in it: commits, branches and reviews go to it", root.display())))
            .on_click(cx.listener(move |p, _, _, cx| p.for_repo(&r4, cx)))
            .child(ui::repo_badge(name))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(if active { theme::fg_bright() } else { theme::fg() }).child(name.to_string()))
            .child(div().flex_none().max_w(relative(0.45)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(theme::text_sm()).font_family(theme::mono_font()).text_color(theme::fg_muted()).child(branch))
            .child(actions)
            .into_any_element()
    }

    /// A folder of the tree view: folds on a click; hovered, it stages, unstages or discards
    /// everything inside it (discarding asks first).
    fn render_folder_row(&self, ix: usize, root: &Path, key: &str, label: &str, depth: usize, open: bool, paths: &Paths, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let item = Item { root: root.to_path_buf(), staged: false, path: key.to_string(), folder: true, branch: false };
        let selected = self.selected.as_ref() == Some(&item);
        let name = label.rsplit(" / ").next().unwrap_or(label).to_string();
        let (row_sel, discard_sel, stage_sel, unstage_sel) = (format!("folder-row-{name}"), format!("folder-discard-{name}"), format!("folder-stage-{name}"), format!("folder-unstage-{name}"));
        let (r1, r2, r3) = (root.to_path_buf(), root.to_path_buf(), root.to_path_buf());
        let (discard, stage, unstage) = (paths.unstaged.clone(), paths.unstaged.clone(), paths.staged.clone());
        let buttons = ui::hover_actions("folder", selected, card_bg())
            .when(!discard.is_empty(), |d| {
                d.child(ui::icon_button(("folder-discard", ix), "discard").debug_selector(move || discard_sel).tooltip(ui::tooltip("Discard changes in this folder")).on_click(cx.listener(move |panel, _, window, cx| {
                    cx.stop_propagation();
                    panel.use_repo(&r1, cx);
                    panel.ask_discard(discard.clone(), window, cx);
                })))
            })
            .when(!stage.is_empty(), |d| {
                d.child(ui::icon_button(("folder-stage", ix), "plus").debug_selector(move || stage_sel).tooltip(ui::tooltip("Stage this folder")).on_click(cx.listener(move |panel, _, _, cx| {
                    cx.stop_propagation();
                    panel.use_repo(&r2, cx);
                    panel.stage(stage.clone(), cx);
                })))
            })
            .when(!unstage.is_empty(), |d| {
                d.child(ui::icon_button(("folder-unstage", ix), "minus").debug_selector(move || unstage_sel).tooltip(ui::tooltip("Unstage this folder")).on_click(cx.listener(move |panel, _, _, cx| {
                    cx.stop_propagation();
                    panel.use_repo(&r3, cx);
                    panel.unstage(unstage.clone(), cx);
                })))
            });
        ui::row(("folder", ix), selected, focused)
            .debug_selector(move || row_sel)
            .group("folder")
            .relative()
            .pl(px(12. + depth as f32 * TREE_INDENT))
            .on_click(cx.listener(move |panel, _, window, cx| {
                window.focus(&panel.focus, cx);
                panel.open_item(item.clone(), true, cx);
            }))
            .children(indent_guides(depth))
            .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_dim()))
            .child(ui::folder_icon(&name, open))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(theme::fg()).child(label.to_string()))
            .child(buttons)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_file_row(&self, ix: usize, root: &Path, staged: bool, dot: bool, branch: bool, change: &Change, depth: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let name = ui::file_name(&change.path).to_string();
        let dir = ui::file_dir(&change.path).to_string();
        let item = Item { root: root.to_path_buf(), staged, path: change.path.clone(), folder: false, branch };
        let key = tick_of(&item);
        let selected = self.selected.as_ref() == Some(&item);
        let reviewed = self.is_reviewed(root, &key);
        let color = ui::status_color(change.status);
        let checked = self.checked.contains(&item);
        let sel = |what: &str| {
            let s = format!("{what}-{}", change.path);
            move || s.clone()
        };
        let conflicted = change.status == FileStatus::Conflicted;
        let lines = self.since.get(root).and_then(|s| if branch { s.lines.get(&change.path) } else { s.work_lines.get(&change.path) }).copied();
        let (i1, i2) = (item.clone(), item.clone());
        let r = root.to_path_buf();
        let path = change.path.clone();
        let button = |id: &'static str, icon: &'static str, tip: &'static str| ui::icon_button((id, ix), icon).tooltip(ui::tooltip(tip));
        let buttons = ui::hover_actions("file", false, card_bg())
            .when(!branch && !staged && !conflicted, |d| {
                let (r, p) = (r.clone(), path.clone());
                d.child(button("stage", "plus", "Stage (S)").on_click(cx.listener(move |panel, _, _, cx| {
                    cx.stop_propagation();
                    panel.use_repo(&r, cx);
                    panel.stage(vec![p.clone()], cx);
                })))
            })
            .when(!branch && dot, |d| {
                let (r, p) = (r.clone(), path.clone());
                d.child(button("unstage", "minus", "Unstage").on_click(cx.listener(move |panel, _, _, cx| {
                    cx.stop_propagation();
                    panel.use_repo(&r, cx);
                    panel.unstage(vec![p.clone()], cx);
                })))
            })
            .when(!branch && !staged && !conflicted, |d| {
                let (r, p) = (r.clone(), path.clone());
                d.child(button("discard", "discard", "Discard changes (asks first)").on_click(cx.listener(move |panel, _, window, cx| {
                    cx.stop_propagation();
                    panel.use_repo(&r, cx);
                    panel.ask_discard(vec![p.clone()], window, cx);
                })))
            })
            .child(button("open", "open", "Open the file").on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(Request::OpenFile { path: i2.root.join(&i2.path), line: None, preview: false });
            })));
        let (menu_root, menu_change) = (root.to_path_buf(), change.clone());
        let (tr, tk) = (root.to_path_buf(), key.clone());
        ui::row(("file", ix), selected || checked, focused)
            .debug_selector(sel("change-row"))
            .when(!branch, |d| {
                d.on_mouse_down(MouseButton::Right, cx.listener(move |panel, ev: &MouseDownEvent, _, cx| {
                    panel.use_repo(&menu_root, cx);
                    let items = refs::change_menu(&menu_root, staged, conflicted, &menu_change);
                    panel.refs.update(cx, |t, cx| t.open_menu(items, ev.position, cx));
                }))
            })
            .group("file")
            .relative()
            .gap(px(5.))
            .pr(px(4.))
            .pl(px(6. + depth as f32 * TREE_INDENT))
            .on_click(cx.listener(move |panel, ev: &ClickEvent, window, cx| {
                window.focus(&panel.focus, cx);
                panel.click_item(i1.clone(), ev, cx);
            }))
            .when(self.as_tree, |d| d.children(indent_guides(depth)))
            .child(
                div()
                    .id(("tick", ix))
                    .when(reviewed, |d| d.debug_selector(sel("reviewed")))
                    .flex_none()
                    .tooltip(ui::tooltip(if reviewed { "Reviewed (V unchecks)" } else { "Mark reviewed (V)" }))
                    .child(ui::reviewed_mark(reviewed))
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        cx.stop_propagation();
                        panel.toggle_reviewed(&tr, &tk, cx);
                    })),
            )
            .child(div().flex_none().w(px(12.)).text_center().text_size(theme::text_sm()).font_family(theme::mono_font()).font_weight(FontWeight::SEMIBOLD).text_color(color).child(change.status.letter()))
            .child(
                // The name comes first; its folder gets what room is left, and the tooltip has both.
                div()
                    .id(("file-name", ix))
                    .tooltip(ui::tooltip_text(change.path.clone()))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_baseline()
                    .gap(px(6.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .debug_selector(sel("change-name"))
                            .flex_none()
                            .max_w_full()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(if change.status == FileStatus::Deleted || reviewed { theme::fg_muted() } else if conflicted { color } else { theme::fg() })
                            .when(change.status == FileStatus::Deleted, |d| d.line_through())
                            .child(name),
                    )
                    .when(!self.as_tree, |d| d.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(dir))),
            )
            .when(dot, |d| d.child(div().id(("staged", ix)).debug_selector(sel("staged-dot")).flex_none().size(px(6.)).rounded_full().bg(theme::git_added()).tooltip(ui::tooltip(if staged { "Staged" } else { "Partly staged" }))))
            .when_some(lines, |d, (add, del)| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(4.))
                        .text_size(theme::text_sm())
                        .font_family(theme::mono_font())
                        .when(add > 0, |d| d.child(div().text_color(theme::git_added()).child(format!("+{add}"))))
                        .when(del > 0, |d| d.child(div().text_color(theme::git_deleted()).child(format!("−{del}")))),
                )
            })
            .child(buttons)
            .into_any_element()
    }

    /// The commit box, pinned at the foot: the message, then the button for the repository in use.
    /// `inline`: in its project's card, under the files it commits.
    fn render_foot(&self, inline: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bisect = self.refs.update(cx, |t, cx| t.render_bisect_banner(cx));
        let repo = self.repo.read(cx);
        let (name, branch) = (repo.name(), repo.branch_label());
        let busy = repo.busy.clone();
        let input_focused = self.commit_input.read(cx).is_focused(window);
        let op = repo.status.op.clone();
        let conflicts = repo.status.conflicts.len();
        let st = &repo.status;
        // Which repository, only when there are several to mix up.
        let several = self.repos.len() > 1;
        let to = if several { format!(" to {name}") } else { String::new() };
        let commit_label = match &op {
            Some(op) => op.kind.continue_label().to_string(),
            None if self.push_mode => "Push".to_string(),
            None if self.amend => format!("Amend{to}"),
            None if self.push_after => format!("Commit & Push{to}"),
            None => format!("Commit{to}"),
        };
        // Running: what it's doing, and neither half takes clicks.
        let running = if self.committing || busy.as_deref() == Some("Commit") {
            Some("Committing…".to_string())
        } else if busy.as_deref().is_some_and(|b| b.starts_with("git push")) {
            Some("Pushing…".to_string())
        } else {
            busy.clone()
        };
        let idle = running.is_none();
        // Nothing to commit: the button looks off (a click still says why).
        let can = idle && (op.is_some() || self.push_mode || (self.push_after && st.ahead > 0) || self.amend || !(st.staged.is_empty() && st.unstaged.is_empty()));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .p(px(if inline { 6. } else { 8. }))
            .when(!inline, |d| d.border_t_1().border_color(theme::border()))
            .when_some(bisect, |d, b| d.child(b))
            .when_some(op.as_ref(), |d, op| d.child(self.render_op_banner(op, conflicts, cx)))
            .child(
                div()
                    .id("commit-card")
                    .flex()
                    .flex_col()
                    .p(px(8.))
                    .gap(px(8.))
                    .rounded(theme::r_lg())
                    .bg(theme::ghost_fill())
                    .border_1()
                    .border_color(if input_focused { theme::focus_border() } else { gpui::transparent_black() })
                    // The room under a short message is part of the box: a click there types in it.
                    .on_click(cx.listener(|p, _, window, cx| p.focus_commit_input(window, cx)))
                    .child(
                        div().min_h(px(54.)).child(
                            div()
                                .debug_selector(|| "commit-box".into())
                                .flex()
                                .items_start()
                                .text_size(theme::text_md())
                                .child(div().flex_1().min_w_0().debug_selector(|| "commit-text".into()).child(self.commit_input.clone())),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.))
                            // The repository's name needs the whole row.
                            .when(several, |d| d.flex_col().items_stretch())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .when(op.is_none(), |d| {
                                d.child(
                                    div()
                                        .id("commit-amend")
                                        .debug_selector(|| "commit-amend".into())
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(theme::text_md())
                                        .text_color(theme::fg_dim())
                                        .tooltip(ui::tooltip("Change the last commit instead of adding one"))
                                        .child(ui::check(self.amend))
                                        .child("Amend")
                                        .on_click(cx.listener(|p, _, window, cx| {
                                            cx.stop_propagation();
                                            p.amend = !p.amend;
                                            (p.push_mode, p.push_after) = (false, false);
                                            p.focus_commit_input(window, cx);
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .when(several, |d| d.flex_none())
                                    .min_w_0()
                                    .h(theme::h_ctl())
                                    .rounded(theme::r_md())
                                    .bg(theme::accent())
                                    .text_color(theme::on(theme::accent()))
                                    .text_size(theme::text_md())
                                    .font_weight(FontWeight::MEDIUM)
                                    .when(!can, |d| d.opacity(0.5))
                                    .child(
                                        div()
                                            .id("commit-button")
                                            .flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.))
                                            .px(px(8.))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .rounded_tl(theme::r_md())
                                            .rounded_bl(theme::r_md())
                                            .debug_selector(|| "commit-button".into())
                                            .when(idle, |d| {
                                                d.hover(|s| s.bg(theme::accent_hover())).on_click(cx.listener(|panel, _, window, cx| {
                                                    panel.press(window, cx);
                                                }))
                                            })
                                            .when(!idle, |d| d.child(crate::pr_panel::spinner("commit-spinner", 12.)))
                                            .when(idle, |d| d.child(ui::small_icon(if self.push_mode { "arrow-up" } else { "check" }, theme::on(theme::accent()))))
                                            .child(div().min_w_0().overflow_hidden().text_ellipsis().child(running.clone().unwrap_or(commit_label))),
                                    )
                                    .child(div().w(gpui::px(1.)).my(px(4.)).bg(theme::on(theme::accent()).opacity(0.25)))
                                    .child(
                                        div()
                                            .id("commit-menu")
                                            .flex()
                                            .flex_none()
                                            .items_center()
                                            .justify_center()
                                            .w(theme::h_ctl())
                                            .rounded_tr(theme::r_md())
                                            .rounded_br(theme::r_md())
                                            .debug_selector(|| "commit-menu".into())
                                            .when(idle, |d| {
                                                d.hover(|s| s.bg(theme::accent_hover())).on_click(cx.listener(|panel, _, _, cx| {
                                                    panel.commit_pop = if panel.commit_pop.is_some() { None } else { Some(ui::PopMenu::above(panel.commit_menu(), true)) };
                                                    cx.notify();
                                                }))
                                            })
                                            .child(ui::small_icon("chevron-down", theme::on(theme::accent())).size(px(12.))),
                                    )
                                    .relative()
                                    .children(self.commit_pop.as_ref().map(|m| ui::pop_menu(m, |p| &mut p.commit_pop, window, cx))),
                            ),
                    ),
            )
            .when(branch.is_empty(), |d| d.child(div().text_color(theme::fg_muted()).child("Not a git repository")))
    }
}

impl Focusable for GitPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let bounds_cell = self.panel_bounds.clone();
        let rows = self.queue(cx);
        let filter_on = self.filter.read(cx).is_focused(window);
        let filtering = !self.filter.read(cx).text().trim().is_empty();
        let hide = self.hide_reviewed;
        let tree = self.as_tree;
        let top = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .pt(px(6.))
            .pb(px(4.))
            .child(
                ui::field(div().flex().flex_1().min_w_0().items_center().gap(px(6.)).child(ui::small_icon("search", theme::fg_muted())).child(div().flex_1().min_w_0().child(self.filter.clone())), filter_on)
                    .flex_1()
                    .debug_selector(|| "review-filter".into()),
            )
            .child(
                div()
                    .id("review-hide")
                    .debug_selector(|| "review-hide".into())
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(theme::h_ctl())
                    .px(px(8.))
                    .rounded(theme::r_md())
                    .text_size(theme::text_sm())
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(hide, |d| d.bg(theme::accent_soft()).text_color(theme::fg_bright()))
                    .when(!hide, |d| d.text_color(theme::fg_dim()).hover(|s| s.bg(theme::ghost_hover())))
                    .tooltip(ui::tooltip("Leave out the files already reviewed"))
                    .child("Hide reviewed")
                    .on_click(cx.listener(|p, _, _, cx| {
                        p.hide_reviewed = !p.hide_reviewed;
                        cx.notify();
                    })),
            )
            .child(
                ui::icon_button("changes-view", if tree { "list-flat" } else { "list-tree" })
                    .debug_selector(|| "changes-view".into())
                    .tooltip(ui::tooltip(if tree { "View as list" } else { "View as tree" }))
                    .on_click(cx.listener(move |p, _, _, cx| p.set_tree(!tree, cx))),
            )
            .child(ui::icon_button("hdr-refresh", "refresh").tooltip(ui::tooltip("Refresh (r)")).on_click(cx.listener(|p, _, w, cx| p.refresh(&Refresh, w, cx))))
            .child(ui::icon_button("scm-menu", "ellipsis").on_click(cx.listener(|p, ev: &ClickEvent, _, cx| {
                p.menu = Some(ui::PopMenu::new(ev.position(), p.header_menu()));
                cx.notify();
            })));
        let any_card = rows.iter().any(|r| matches!(r, QRow::Card { .. }));
        let inline_commit = rows.iter().any(|r| matches!(r, QRow::Commit));
        let repo_n = self.repos.len();
        let active = self.repo.read(cx).root.clone();
        // Each row of a card draws its part of the card: the top, the sides, the bottom.
        let mut card_active = false;
        let mut list = Vec::with_capacity(rows.len());
        for (ix, row) in rows.iter().enumerate() {
            let el = match row {
                QRow::Card { root, name, scope, folded, paths, work, branch, left } => {
                    card_active = *root == active;
                    self.render_card(ix, root, name, *scope, *folded, paths, (*work, *branch, *left), cx)
                }
                QRow::Caption { text, conflicts } => div()
                    .px(px(10.))
                    .pt(px(6.))
                    .pb(px(2.))
                    .text_size(theme::text_xs())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if *conflicts { theme::danger() } else { theme::fg_muted() })
                    .child(text.clone())
                    .into_any_element(),
                QRow::Folder { root, key, label, depth, open, paths } => self.render_folder_row(ix, root, key, label, *depth, *open, paths, focused, cx),
                QRow::File { root, staged, dot, branch, change, depth } => self.render_file_row(ix, root, *staged, *dot, *branch, change, *depth, focused, cx),
                QRow::Empty { root, scope } => self.render_empty(ix, root, *scope, cx),
                QRow::Commit => self.render_foot(true, window, cx).into_any_element(),
                QRow::QuietHead(n) => div()
                    .debug_selector(|| "quiet-head".into())
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .pt(px(if any_card { 14. } else { 2. }))
                    .pb(px(2.))
                    .text_size(theme::text_xs())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::fg_muted())
                    .child(div().flex_1().child("No changes"))
                    .child(n.to_string())
                    .into_any_element(),
                QRow::Quiet { root, name } => self.render_quiet(ix, root, name, cx),
            };
            let in_card = !matches!(row, QRow::QuietHead(_) | QRow::Quiet { .. });
            if !in_card {
                list.push(el);
                continue;
            }
            let first = matches!(row, QRow::Card { .. });
            let last = rows.get(ix + 1).is_none_or(|n| matches!(n, QRow::Card { .. } | QRow::QuietHead(_)));
            let edge = if card_active { theme::accent().opacity(0.45) } else { theme::border() };
            list.push(
                div()
                    .flex_none()
                    .px(px(if first { 0. } else { 3. }))
                    .bg(card_bg())
                    .border_l_1()
                    .border_r_1()
                    .border_color(edge)
                    .when(first, |d| d.mt(px(if ix == 0 { 0. } else { 8. })).border_t_1().rounded_t(theme::r_lg()))
                    .when(last, |d| d.border_b_1().rounded_b(theme::r_lg()).pb(px(4.)))
                    .child(el)
                    .into_any_element(),
            );
        }
        let keys = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(px(10.))
            .px(px(10.))
            .py(px(4.))
            .border_t_1()
            .border_color(theme::border())
            .text_size(theme::text_xs())
            .text_color(theme::fg_muted())
            .children(["↑↓ move", "N next", "V reviewed", "S stage", "[ ] tab", "C commit"]);
        div()
            .key_context(if self.typing(window, cx) { "GitPanel ListPanel typing" } else { "GitPanel ListPanel" })
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::top))
            .on_action(cx.listener(Self::bottom))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::toggle_stage))
            .on_action(cx.listener(Self::mark_selected))
            .on_action(cx.listener(Self::on_toggle_check))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::discard))
            .on_action(cx.listener(|p, _: &Delete, w, cx| p.discard(&Discard, w, cx)))
            .on_action(cx.listener(|p, _: &Preview, _, cx| {
                if let Some(item) = p.selected.clone() {
                    p.open_item(item, true, cx);
                }
            }))
            .on_action(cx.listener(|p, _: &ExtendDown, _, cx| p.extend_sel(1, cx)))
            .on_action(cx.listener(|p, _: &ExtendUp, _, cx| p.extend_sel(-1, cx)))
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::on_focus_commit))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::next_unreviewed))
            .on_action(cx.listener(Self::switch_scope))
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(canvas(move |bounds, _, _| bounds_cell.set(bounds), |_, _, _, _| {}).absolute().size_full())
            .children(self.menu.as_ref().map(|m| ui::pop_menu(m, |p| &mut p.menu, window, cx)))
            .child(top)
            .child(
                div()
                    .id("changes-scroll")
                    .flex()
                    .flex_col()
                    // Fill the space it's given and scroll inside it (otherwise it just grows).
                    .flex_1()
                    .min_h_0()
                    .px(px(6.))
                    .pb(px(6.))
                    .overflow_y_scroll()
                    .track_scroll(&self.changes_scroll)
                    .child(crate::ui::scrollbar(&self.changes_scroll))
                    .when(!any_card && repo_n > 0, |d| {
                        d.child(if filtering {
                            ui::empty_state("search", "Nothing matches", "No file, folder or project has that in its name.").id("review-no-match")
                        } else {
                            ui::empty_state("check", "Nothing to review", "The working trees are clean. Changes you make show up here.").id("git-clean").debug_selector(|| "git-clean".into())
                        })
                    })
                    .children(list),
            )
            .when(!self.checked.is_empty(), |d| d.child(self.render_bulk_bar(cx)))
            .when(!inline_commit, |d| d.child(self.render_foot(false, window, cx)))
            .child(keys)
            // Hosts the menus, dialogs and rebase card of the `:` commands (draws nothing itself).
            .child(div().flex_none().child(self.refs.clone()))
    }
}

/// One row's lanes and dot for rows `h` tall (the lines run the whole height, so rows touch):
/// the Git tab's history table.
pub(crate) fn graph_cell_h(row: &GraphRow, is_head: bool, is_merge: bool, contained: bool, above_head: bool, bg: Hsla, h: f32) -> impl IntoElement {
    let colors = theme::lane_colors();
    let row2 = row.clone();
    canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let x = |lane: usize| bounds.left() + px(6. + lane as f32 * LANE_W);
                let top = bounds.top();
                let mid = bounds.top() + px(h / 2.);
                let bottom = bounds.bottom();
                let mut stroke = |a: Point<Pixels>, b: Point<Pixels>, ctrl: Option<Point<Pixels>>, color: Hsla| {
                    let mut pb = PathBuilder::stroke(px(1.6));
                    pb.move_to(a);
                    match ctrl {
                        Some(c) => pb.curve_to(b, c),
                        None => pb.line_to(b),
                    }
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, color);
                    }
                };
                let line_color = |i: usize| {
                    let c = colors[i % colors.len()];
                    if above_head { c.opacity(MUTED) } else { c }
                };
                for s in &row2.top {
                    let (a, b) = (point(x(s.from), top), point(x(s.to), mid));
                    stroke(a, b, (s.from != s.to).then(|| point(x(s.from), mid)), line_color(s.color));
                }
                for s in &row2.bottom {
                    let (a, b) = (point(x(s.from), mid), point(x(s.to), bottom));
                    // Below HEAD's dot the line is the checkout's own history again.
                    let c = if is_head { colors[s.color % colors.len()] } else { line_color(s.color) };
                    stroke(a, b, (s.from != s.to).then(|| point(x(s.to), mid)), c);
                }
                let full = colors[row2.color % colors.len()];
                let color = if contained { full } else { full.opacity(MUTED) };
                let c = point(x(row2.lane), mid);
                let circle = |r: f32, color: Hsla| fill(Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(r * 2.), px(r * 2.))), color).corner_radii(px(r));
                if is_head {
                    // Current commit: a glowing ring around a solid dot with a bright core.
                    window.paint_quad(circle(9., full.opacity(0.16)));
                    window.paint_quad(circle(7., full.opacity(0.35)));
                    window.paint_quad(circle(5.5, full));
                    window.paint_quad(circle(2.2, theme::c(0xffffff)));
                } else if is_merge {
                    window.paint_quad(circle(5., color));
                    window.paint_quad(circle(3.2, bg));
                    window.paint_quad(circle(1.8, color));
                } else {
                    window.paint_quad(circle(4., color));
                }
            },
        )
    .w(px(row.width.max(1) as f32 * LANE_W + 8.))
    .h(px(h))
    .flex_none()
}

#[cfg(test)]
mod tree_tests {
    #[test]
    fn discard_prompt_wording() {
        use super::{DiscardWhat, discard_prompt};
        let t = vec!["docs/sprint-new-features3.md".to_string()];
        let u = vec!["a.txt".to_string(), "b.txt".to_string()];
        let both = discard_prompt(&t, &u).unwrap();
        assert_eq!(both.message, "Are you sure you want to DELETE the 2 untracked files? You can restore these files from the Trash.");
        assert!(both.detail.starts_with("Are you sure you want to discard changes in 'sprint-new-features3.md'?"));
        assert_eq!(both.buttons, vec![("Discard All 3 Files".into(), DiscardWhat::All), ("Discard 1 Tracked File".into(), DiscardWhat::TrackedOnly)]);
        let only_u = discard_prompt(&[], &u[..1]).unwrap();
        assert_eq!(only_u.message, "Are you sure you want to DELETE 'a.txt'?");
        assert_eq!(only_u.buttons[0].0, "Move to Trash");
        let only_t = discard_prompt(&t, &[]).unwrap();
        assert_eq!(only_t.buttons[0].0, "Discard File");
        assert!(discard_prompt(&[], &[]).is_none());
    }

    #[test]
    fn checkout_contains_head_and_ancestors_only() {
        let c = |sha: &str, parents: &[&str]| crate::git::Commit {
            sha: sha.into(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author: String::new(),
            time: 0,
            refs: Vec::new(),
            subject: String::new(),
            body: String::new(),
        };
        // newer (not checked out) → head → merge of side into base
        let commits = vec![c("new", &["head"]), c("other", &["base"]), c("head", &["base", "side"]), c("side", &["base"]), c("base", &[])];
        let (seen, head) = super::in_checkout(&commits, "head");
        assert_eq!(head, Some(2));
        assert_eq!(seen, vec![false, false, true, true, true]);
    }

    #[test]
    fn the_tree_compacts_single_folders_folds_and_knows_what_a_folder_holds() {
        use super::{Paths, QRow, tree_rows};
        use crate::git::{Change, FileStatus};
        use std::path::Path;
        let change = |p: &str| Change { path: p.into(), orig_path: None, status: FileStatus::Modified };
        let files = vec![(false, change("src/lib/auth/a.ts")), (false, change("src/lib/auth/b.ts")), (true, change("src/main.ts")), (false, change("README.md"))];
        let root = Path::new("/r");
        let outline = |rows: &[QRow]| {
            rows.iter()
                .map(|r| match r {
                    QRow::Folder { label, depth, open, .. } => format!("{}{label}{}", " ".repeat(*depth), if *open { "" } else { " (folded)" }),
                    QRow::File { change, depth, staged, .. } => format!("{}{}{}", " ".repeat(*depth), crate::ui::file_name(&change.path), if *staged { " (staged)" } else { "" }),
                    _ => unreachable!(),
                })
                .collect::<Vec<_>>()
        };
        let rows = tree_rows(root, "", &files, &Default::default());
        assert_eq!(outline(&rows), ["src", " lib / auth", "  a.ts", "  b.ts", " main.ts (staged)", "README.md"]);
        let QRow::Folder { paths, key, .. } = &rows[0] else { panic!() };
        assert_eq!(*paths, Paths { unstaged: vec!["src/lib/auth/a.ts".into(), "src/lib/auth/b.ts".into()], staged: vec!["src/main.ts".into()] });
        assert_eq!(key, "/r:src");

        // A folded folder hides what is inside it; the chain's key is its deepest folder.
        let folded = ["/r:src/lib/auth".to_string()].into_iter().collect();
        assert_eq!(outline(&tree_rows(root, "", &files, &folded)), ["src", " lib / auth (folded)", " main.ts (staged)", "README.md"]);
    }

    #[test]
    fn the_queue_lists_files_by_name() {
        use crate::git::{Change, FileStatus};
        let change = |p: &str| Change { path: p.into(), orig_path: None, status: FileStatus::Modified };
        let list = [change("src/lib/b.ts"), change("README.md"), change("a/a.ts")];
        let names: Vec<&str> = super::by_name(&list).iter().map(|c| crate::ui::file_name(&c.path)).collect();
        assert_eq!(names, vec!["README.md", "a.ts", "b.ts"]);
    }
}
