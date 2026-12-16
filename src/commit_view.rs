//! Commit details: hash, author, message and the files it changed.

use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::git::{self, CommitDetails, FileStatus, Rev};
use crate::request::{Back, DiffSpec, Request};
use crate::{theme, ui, util};
use gpui::prelude::*;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui::*;
// Sizes follow the interface zoom.
use crate::ui::px;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Files shown as a folder tree instead of a flat list (remembered for every commit page).
static AS_TREE: AtomicBool = AtomicBool::new(false);

/// A row of the files: a folder (tree view only) or a file by its index in `details.files`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FileRow {
    /// `label` is the folder, or a chain of single folders like "src / lib".
    Folder { key: String, label: String, depth: usize, open: bool },
    File { ix: usize, depth: usize },
}

/// The files in display order: as they are (list), or folders first then files, like the
/// explorer (tree). Folders whose key is in `collapsed` hide what's inside.
pub(crate) fn file_rows(files: &[git::Change], tree: bool, collapsed: &HashSet<String>) -> Vec<FileRow> {
    if !tree {
        return (0..files.len()).map(|ix| FileRow::File { ix, depth: 0 }).collect();
    }
    #[derive(Default)]
    struct Node {
        dirs: BTreeMap<String, Node>,
        files: Vec<usize>,
    }
    let mut root = Node::default();
    for (ix, f) in files.iter().enumerate() {
        let mut node = &mut root;
        for part in ui::file_dir(&f.path).split('/').filter(|p| !p.is_empty()) {
            node = node.dirs.entry(part.to_string()).or_default();
        }
        node.files.push(ix);
    }
    fn emit(node: &Node, prefix: &str, depth: usize, files: &[git::Change], collapsed: &HashSet<String>, rows: &mut Vec<FileRow>) {
        for (name, child) in &node.dirs {
            let (mut label, mut key, mut child) = (name.clone(), if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") }, child);
            while child.files.is_empty() && child.dirs.len() == 1 {
                let (n, c) = child.dirs.iter().next().unwrap();
                label = format!("{label} / {n}");
                key = format!("{key}/{n}");
                child = c;
            }
            let open = !collapsed.contains(&key);
            rows.push(FileRow::Folder { key: key.clone(), label, depth, open });
            if open {
                emit(child, &key, depth + 1, files, collapsed, rows);
            }
        }
        let mut ixs = node.files.clone();
        ixs.sort_by(|a, b| ui::file_name(&files[*a].path).cmp(ui::file_name(&files[*b].path)));
        rows.extend(ixs.into_iter().map(|ix| FileRow::File { ix, depth }));
    }
    let mut rows = Vec::new();
    emit(&root, "", 0, files, collapsed, &mut rows);
    rows
}

/// The row the keyboard is on: the folder `at`, else file `file`. None: folded away, or neither.
pub(crate) fn row_of(rows: &[FileRow], at: Option<&str>, file: Option<usize>) -> Option<usize> {
    let folder = at.and_then(|k| rows.iter().position(|r| matches!(r, FileRow::Folder { key, .. } if key == k)));
    folder.or_else(|| rows.iter().position(|r| matches!(r, FileRow::File { ix, .. } if Some(*ix) == file)))
}

/// The innermost folder shown that holds `path` (a file's path, or a folder's key).
pub(crate) fn folder_holding(rows: &[FileRow], path: &str) -> Option<usize> {
    rows.iter().rposition(|r| matches!(r, FileRow::Folder { key, .. } if path.strip_prefix(key.as_str()).is_some_and(|p| p.starts_with('/'))))
}

/// The row `by` rows from the keyboard's, folders included. From a file folded away: its folder.
pub(crate) fn step_row(rows: &[FileRow], files: &[git::Change], at: Option<&str>, file: Option<usize>, by: isize) -> Option<usize> {
    let last = rows.len().checked_sub(1)?;
    if let Some(i) = row_of(rows, at, file) {
        return Some(i.saturating_add_signed(by).min(last));
    }
    let holding = file.and_then(|ix| folder_holding(rows, &files.get(ix)?.path));
    Some(holding.unwrap_or(if by > 0 { 0 } else { last }))
}

actions!(commit_view, [CopySha, ToggleReviewed]);
use crate::list_keys::{Collapse, Down as Next, Expand, Open as OpenSelected, Preview, Up as Prev};

pub fn bind_keys() {
    // Not while typing a pull request's title or description: o and y are letters there.
    let c = Some("CommitView && !typing");
    crate::keybindings::collect([
        crate::keybindings::kb("o", OpenSelected, c),
        crate::keybindings::kb("y", CopySha, c),
        crate::keybindings::kb("v", ToggleReviewed, c),
        crate::keybindings::kb("cmd-c", CopySha, c),
    ]);
}

pub struct CommitView {
    focus: FocusHandle,
    pub root: PathBuf,
    pub sha: String,
    details: Option<CommitDetails>,
    /// Lines added and removed by the commit (its first parent's diff), once counted, and per file.
    stat: Option<(usize, usize)>,
    file_stats: std::collections::HashMap<String, (usize, usize)>,
    error: Option<String>,
    selected: usize,
    /// The folder the keyboard is on (tree view); the diff stays the selected file's.
    at_folder: Option<String>,
    scroll: ScrollHandle,
    /// Comparing: the files' list.
    list_scroll: UniformListScrollHandle,
    /// The right-click menu on a file or folder.
    menu: Option<ui::PopMenu<CommitView>>,
    /// The open branch picker's search box, and its highlighted row.
    picker_input: Entity<Editor>,
    picker_at: usize,
    picker_scroll: ScrollHandle,
    /// Comparing: the search over file names and changed lines, the changed lines by path
    /// (lower case, read at the first search), and the files found with how many lines match.
    search: Entity<Editor>,
    changed_lines: Option<HashMap<String, String>>,
    found: Option<HashMap<usize, usize>>,
    _search_task: Option<Task<()>>,
    /// Take the keyboard back from a search box at the next draw.
    refocus: bool,
    _input_subs: Vec<Subscription>,
    /// Comparing two branches (base, other) instead of showing one commit.
    pub compare: Option<(String, String)>,
    /// When comparing: commits `other` has that `base` lacks, and the other way round.
    ahead_behind: Option<(usize, usize)>,
    /// Branches to pick from when comparing.
    branches: Vec<String>,
    /// For a new pull request: origin's branches (and ones only here), with what isn't pushed.
    pr_branches: Vec<git::gh::PrBranch>,
    /// A branch being pushed from the form.
    pushing: Option<String>,
    /// The open branch picker: true for the base side.
    picker: Option<bool>,
    /// Comparing: the compared branch's commits (newest first), the ones picked to review
    /// (None: all, the full diff; WORK stands for the uncommitted changes), and their menu.
    commits: Vec<git::RangeCommit>,
    picked: Option<HashSet<String>>,
    commits_open: bool,
    _picked_task: Option<Task<()>>,
    /// Collapsed folders of the tree view.
    collapsed: HashSet<String>,
    /// Shown beside the history in the Git tab: a smaller title and less padding.
    pub compact: bool,
    /// Opening a pull request from the compared branch into the base.
    pub create: Option<PrForm>,
    /// Comparing: the picked file's diff, beside the files, and the files checked off.
    pub diff: Option<Entity<crate::diff_view::DiffView>>,
    pub(crate) reviewed: HashSet<String>,
    _ticks: Option<Task<()>>,
    _work: Option<Task<()>>,
    /// The files' column (drag its edge), and the split's place for the drag.
    tree_w: f32,
    dragging_tree: bool,
    split_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The code size and the user's address, for the diff.
    pub font_size: f32,
    pub email: Option<String>,
    _diff_sub: Option<Subscription>,
    _task: Task<()>,
}

/// The new pull request's form, above the files it would change.
pub struct PrForm {
    title: Entity<Editor>,
    body: Entity<Editor>,
    /// The description as it will read, beside it while it's typed.
    preview: Entity<crate::md_preview::MdPreview>,
    /// GitHub logins to ask for a review, separated by commas.
    reviewers: Entity<Editor>,
    draft: bool,
    busy: bool,
    error: Option<String>,
    /// The branch's open pull request, if it has one (then there's nothing to open).
    existing: Option<u64>,
    /// The text last suggested (kept up as the branches change, until it's edited).
    suggested: (String, String),
    _subs: Vec<Subscription>,
    _task: Option<Task<()>>,
}

/// After a pull request was opened from the form: its number.
pub struct PrCreated(pub u64);
impl EventEmitter<PrCreated> for CommitView {}

impl EventEmitter<Request> for CommitView {}

impl CommitView {
    pub fn new(root: PathBuf, sha: String, cx: &mut Context<Self>) -> Self {
        let (r, s) = (root.clone(), sha.clone());
        let load = cx.background_executor().spawn(async move {
            let d = git::commit_details(&r, &s)?;
            let per_file = file_lines_changed(&r, &d).unwrap_or_default();
            let kept = crate::ticks::kept(&r, &format!("commit-{}", d.sha), &d.sha);
            Ok::<_, anyhow::Error>((d, per_file, kept))
        });
        let task = cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |view, cx| {
                match result {
                    Ok((d, per_file, kept)) => {
                        view.details = Some(d);
                        view.stat = Some(per_file.values().fold((0, 0), |(a, r), (x, y)| (a + x, r + y)));
                        view.file_stats = per_file;
                        view.reviewed = kept;
                        view.show_first(cx);
                    }
                    Err(e) => view.error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        });
        Self::with(root, sha, None, task, cx)
    }

    fn with(root: PathBuf, sha: String, compare: Option<(String, String)>, task: Task<()>, cx: &mut Context<Self>) -> Self {
        let input = |placeholder: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut e = Editor::new(EditorMode::SingleLine, cx);
                e.placeholder = placeholder.into();
                e
            })
        };
        let picker_input = input("Find a branch, tag or commit", cx);
        let search = input("Search files and changes", cx);
        let input_subs = vec![
            cx.subscribe(&picker_input, |v, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Changed => v.picker_step(None, cx),
                EditorEvent::Up => v.picker_step(Some(-1), cx),
                EditorEvent::Down => v.picker_step(Some(1), cx),
                EditorEvent::Submit => {
                    if let Some(pick) = v.picker_rows(cx).get(v.picker_at).map(|r| r.0.clone()) {
                        v.pick_branch(pick, cx);
                    }
                }
                EditorEvent::Cancel => v.close_picker(cx),
                _ => {}
            }),
            cx.subscribe(&search, |v, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Changed => v.run_search(cx),
                EditorEvent::Submit => v.next_match(cx),
                EditorEvent::Up => v.step(-1, cx),
                EditorEvent::Down => v.step(1, cx),
                EditorEvent::Cancel => {
                    v.search.update(cx, |e, cx| e.set_text("", cx));
                    v.run_search(cx);
                    v.refocus = true;
                }
                _ => {}
            }),
        ];
        Self {
            list_scroll: UniformListScrollHandle::new(),
            menu: None,
            picker_input,
            picker_at: 0,
            picker_scroll: ScrollHandle::new(),
            search,
            changed_lines: None,
            found: None,
            _search_task: None,
            refocus: false,
            _input_subs: input_subs,
            focus: cx.focus_handle(),
            root,
            sha,
            details: None,
            stat: None,
            file_stats: Default::default(),
            error: None,
            selected: 0,
            at_folder: None,
            scroll: ScrollHandle::new(),
            compare,
            ahead_behind: None,
            branches: Vec::new(),
            pr_branches: Vec::new(),
            pushing: None,
            picker: None,
            commits: Vec::new(),
            picked: None,
            commits_open: false,
            _picked_task: None,
            collapsed: HashSet::new(),
            compact: false,
            create: None,
            diff: None,
            reviewed: HashSet::new(),
            _ticks: None,
            _work: None,
            tree_w: 300.,
            dragging_tree: false,
            split_bounds: Default::default(),
            font_size: 12.,
            email: None,
            _diff_sub: None,
            _task: task,
        }
    }

    /// A pull request from `head` into `base`, to fill in and open.
    pub fn new_pr(root: PathBuf, base: String, head: String, cx: &mut Context<Self>) -> Self {
        let mut view = Self::with(root, String::new(), None, Task::ready(()), cx);
        let title = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.placeholder = "Title".into();
            e.font_size = 13.;
            e
        });
        let body = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::MultiLine, cx);
            e.placeholder = "Description (Markdown)".into();
            e.wrap = true;
            e
        });
        let changed = |v: &mut Self, _: Entity<Editor>, ev: &EditorEvent, cx: &mut Context<Self>| {
            if matches!(ev, EditorEvent::Changed) {
                cx.notify();
            }
            // ⌘Enter in either box opens it.
            if matches!(ev, EditorEvent::Submit) {
                v.submit_pr(cx);
            }
        };
        let reviewers = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.placeholder = "Reviewers: GitHub logins, separated by commas".into();
            e
        });
        let subs = vec![cx.subscribe(&title, changed), cx.subscribe(&body, changed), cx.subscribe(&reviewers, changed)];
        let preview = {
            let (body, root) = (body.clone(), view.root.clone());
            cx.new(|cx| crate::md_preview::MdPreview::new(body, root, 320., "pr-new-body", cx))
        };
        view.create = Some(PrForm { title, body, preview, reviewers, draft: false, busy: false, error: None, existing: None, suggested: Default::default(), _subs: subs, _task: None });
        let (r, h) = (view.root.clone(), head.clone());
        let check = cx.background_executor().spawn(async move { if h.is_empty() { None } else { git::gh::open_from(&r, &h) } });
        cx.spawn(async move |this, cx| {
            let n = check.await;
            this.update(cx, |v, cx| {
                if let Some(f) = &mut v.create {
                    f.existing = n;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        view.set_compare(base, head, cx);
        view
    }

    /// Fills the title and description from the branch, unless they were edited.
    fn suggest_pr_text(&mut self, cx: &mut Context<Self>) {
        let (Some(form), Some((base, head))) = (&self.create, self.compare.clone()) else { return };
        let root = self.root.clone();
        let task = cx.background_executor().spawn(async move { git::gh::suggested_text(&root, &base, &head) });
        let _ = form;
        cx.spawn(async move |this, cx| {
            let text = task.await;
            this.update(cx, |v, cx| {
                let Some(f) = &mut v.create else { return };
                let (title, body) = (f.title.read(cx).text(), f.body.read(cx).text());
                if title.is_empty() || title == f.suggested.0 {
                    f.title.update(cx, |e, cx| e.set_text(&text.0, cx));
                }
                if body.is_empty() || body == f.suggested.1 {
                    f.body.update(cx, |e, cx| e.set_text(&text.1, cx));
                }
                f.suggested = text;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn can_create(&self, cx: &App) -> bool {
        let Some(f) = &self.create else { return false };
        !f.busy && f.existing.is_none() && self.ahead_behind.is_some_and(|(a, _)| a > 0) && !f.title.read(cx).text().trim().is_empty()
    }

    fn submit_pr(&mut self, cx: &mut Context<Self>) {
        if !self.can_create(cx) {
            return;
        }
        let (Some(f), Some((base, head))) = (&mut self.create, self.compare.clone()) else { return };
        let (title, body, draft) = (f.title.read(cx).text().trim().to_string(), f.body.read(cx).text(), f.draft);
        let reviewers: Vec<String> = f.reviewers.read(cx).text().split([',', ' ']).map(|r| r.trim().trim_start_matches('@').to_string()).filter(|r| !r.is_empty()).collect();
        f.busy = true;
        f.error = None;
        let root = self.root.clone();
        let task = cx.background_executor().spawn(async move { git::gh::create(&root, &base, &head, &title, &body, draft, &reviewers) });
        f._task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |v, cx| {
                if let Some(f) = &mut v.create {
                    f.busy = false;
                    match result {
                        Ok(n) => cx.emit(PrCreated(n)),
                        Err(e) => f.error = Some(e.to_string().lines().next().unwrap_or("").to_string()),
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The title, description, draft switch and the button, with what's in the way.
    fn render_pr_form(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.create.as_ref()?;
        let (_, head) = self.compare.clone().unwrap_or_default();
        if let Some(n) = f.existing {
            let root = self.root.clone();
            return Some(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(12.))
                    .text_size(theme::text_md())
                    .child(div().text_color(theme::fg_dim()).child(format!("{head} already has an open pull request, #{n}.")))
                    .child(
                        ui::button("pr-new-existing", format!("Open #{n}"), None, ui::Btn::Primary)
                            .debug_selector(|| "pr-new-existing".into())
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::OpenPr(root.clone(), n)))),
                    )
                    .into_any_element(),
            );
        }
        let ahead = self.ahead_behind.map(|(a, _)| a);
        let ok = self.can_create(cx);
        let blocked = match ahead {
            _ if head.is_empty() => Some("Choose the branch to propose (compare).".to_string()),
            Some(0) => Some(format!("{head} has no commits that the base lacks: nothing to open a pull request for.")),
            _ if f.title.read(cx).text().trim().is_empty() => Some("Give it a title.".to_string()),
            _ => None,
        };
        let title_focused = f.title.read(cx).focus_handle(cx).is_focused(window);
        let field = |child: Entity<Editor>, sel: &'static str| ui::field(child, title_focused).debug_selector(move || sel.into());
        let draft = f.draft;
        let label = if f.busy { "Opening…" } else if draft { "Create draft pull request" } else { "Create pull request" };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .text_size(theme::text_md())
                .max_w(px(900.))
                // Clicks in the form stay in its boxes (the page would take the keyboard).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(ui::label("Title"))
                .child(field(f.title.clone(), "pr-new-title"))
                .child(ui::label("Description"))
                .child(f.preview.clone())
                .child(ui::label("Reviewers"))
                .child(field(f.reviewers.clone(), "pr-new-reviewers"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(12.))
                        .child(
                            div()
                                .id("pr-new-draft")
                                .debug_selector(|| "pr-new-draft".into())
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_color(theme::fg_dim())
                                .on_click(cx.listener(|v, _, _, cx| {
                                    if let Some(f) = &mut v.create {
                                        f.draft = !f.draft;
                                    }
                                    cx.notify();
                                }))
                                .child(ui::check(draft))
                                .child("Draft"),
                        )
                        .child(div().flex_1().min_w_0().text_size(theme::text_sm()).text_color(theme::fg_muted()).children(blocked.filter(|_| !f.busy)))
                        .child(
                            ui::button("pr-new-create", label, Some("pull-request"), ui::Btn::Primary)
                                .debug_selector(|| "pr-new-create".into())
                                .when(!ok, |d| d.opacity(0.5))
                                .tooltip(ui::tooltip("Pushes the branch, then opens the pull request on GitHub (⌘Enter)"))
                                .on_click(cx.listener(|v, _, _, cx| v.submit_pr(cx))),
                        ),
                )
                .children(f.error.clone().map(|e| div().debug_selector(|| "pr-new-error".into()).text_size(theme::text_sm()).text_color(theme::danger()).child(e)))
                .into_any_element(),
        )
    }

    /// The form's title and description as typed.
    #[cfg(test)]
    pub fn form_text(&self, cx: &App) -> Option<(String, String)> {
        self.create.as_ref().map(|f| (f.title.read(cx).text(), f.body.read(cx).text()))
    }

    fn typing(&self, window: &Window, cx: &App) -> bool {
        let form = self.create.iter().flat_map(|f| [&f.title, &f.body, &f.reviewers]);
        form.chain([&self.picker_input, &self.search]).any(|e| e.read(cx).focus_handle(cx).contains_focused(window, cx))
    }

    /// What `other` changed since it split from `base` (like comparing branches on GitHub).
    pub fn new_compare(root: PathBuf, base: String, other: String, cx: &mut Context<Self>) -> Self {
        let mut view = Self::with(root, String::new(), None, Task::ready(()), cx);
        view.set_compare(base, other, cx);
        view
    }

    /// Files changed on disk: comparing what's being worked on, it's read again (the file shown
    /// and the place in the list stay).
    pub fn work_changed(&mut self, cx: &mut Context<Self>) {
        let Some((base, other)) = self.compare.clone().filter(|c| c.1 == git::WORK) else { return };
        let root = self.root.clone();
        let picking = self.picked.is_some();
        let load = async move {
            let c = git::compare(&root, &base, &other).ok()?;
            // New commits show in the commits menu.
            let commits = c.details.parents.first().and_then(|mb| git::commits_between(&root, mb, "HEAD").ok()).unwrap_or_default();
            if picking {
                return Some((c, Default::default(), Default::default(), commits));
            }
            let per_file = file_lines_changed(&root, &c.details).unwrap_or_default();
            let kept = crate::ticks::kept(&root, &format!("{base}..{other}"), &other);
            Some((c, per_file, kept, commits))
        };
        self._work = Some(cx.spawn(async move |this, cx| {
            // A burst of changes (a checkout, a build) is read once it's over.
            cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
            let Some((c, per_file, kept, commits)) = cx.background_executor().spawn(load).await else { return };
            this.update(cx, |v, cx| {
                let known: HashSet<String> = v.pick_keys().into_iter().collect();
                v.commits = commits;
                v.ahead_behind = Some((c.ahead, c.behind));
                if let Some(p) = v.picked.clone() {
                    // Commits made since are picked too when the newest one was; gone ones drop out.
                    let keys = v.pick_keys();
                    let fresh: Vec<String> = v.commits.iter().map(|c| c.sha.clone()).take_while(|k| !known.contains(k)).collect();
                    let mut p: HashSet<String> = p.into_iter().filter(|k| keys.contains(k)).collect();
                    if v.commits.get(fresh.len()).is_some_and(|c| p.contains(&c.sha)) {
                        p.extend(fresh);
                    }
                    // (Empty stays empty: All changes was unticked.)
                    if p.len() < keys.len() {
                        v.picked = Some(p);
                        return v.load_picked(cx);
                    }
                    let (base, other) = v.compare.clone().unwrap_or_default();
                    return v.set_compare(base, other, cx);
                }
                let shown = v.details.as_ref().and_then(|d| d.files.get(v.selected)).map(|f| (f.path.clone(), f.status));
                v.ahead_behind = Some((c.ahead, c.behind));
                v.stat = Some(per_file.values().fold((0, 0), |(a, r), (x, y)| (a + x, r + y)));
                v.file_stats = per_file;
                v.reviewed = kept;
                v.changed_lines = None;
                v.details = Some(c.details);
                let at = shown.as_ref().and_then(|s| v.details.as_ref()?.files.iter().position(|f| f.path == s.0));
                match (at, &v.diff) {
                    (Some(ix), Some(d)) if v.details.as_ref().is_some_and(|d| Some(d.files[ix].status) == shown.as_ref().map(|s| s.1)) => {
                        v.selected = ix;
                        let done = v.reviewed.contains(&d.read(cx).spec.path);
                        d.clone().update(cx, |d, cx| {
                            d.review = Some(done);
                            d.reload(cx);
                        });
                    }
                    (Some(ix), _) => {
                        v.selected = ix;
                        v.show(ix, cx);
                    }
                    (None, _) => {
                        v.selected = 0;
                        v.diff = None;
                        v.show_first(cx);
                    }
                }
                if v.found.is_some() {
                    v.run_search(cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Compares another pair of branches in this page.
    pub fn set_compare(&mut self, base: String, other: String, cx: &mut Context<Self>) {
        self.sha = compare_key(&base, &other);
        self.compare = Some((base.clone(), other.clone()));
        self.picker = None;
        self.picked = None;
        self._picked_task = None;
        self.error = None;
        self.selected = 0;
        self.reviewed.clear();
        self.diff = None;
        self.stat = None;
        self.file_stats.clear();
        self.changed_lines = None;
        self.found = None;
        let r = self.root.clone();
        let pr = self.create.is_some();
        let load = cx.background_executor().spawn(async move {
            // A pull request: the base as origin has it, the branch as it is here.
            let (b, o) = if pr { git::gh::pr_refs(&r, &base, &other) } else { (base.clone(), other.clone()) };
            let result = if other.is_empty() { None } else { Some(git::compare(&r, &b, &o)) };
            let per_file = result.as_ref().and_then(|c| c.as_ref().ok()).and_then(|c| file_lines_changed(&r, &c.details)).unwrap_or_default();
            let kept = if result.is_some() { crate::ticks::kept(&r, &format!("{base}..{other}"), &other) } else { Default::default() };
            let tip = if other == git::WORK { "HEAD".to_string() } else { o.clone() };
            let commits = result.as_ref().and_then(|c| c.as_ref().ok()).and_then(|c| c.details.parents.first()).and_then(|mb| git::commits_between(&r, mb, &tip).ok()).unwrap_or_default();
            (result, per_file, kept, git::branches(&r), if pr { git::gh::pr_branches(&r) } else { Vec::new() }, commits)
        });
        self._task = cx.spawn(async move |this, cx| {
            let (result, per_file, kept, branches, pr_branches, commits) = load.await;
            this.update(cx, |view, cx| {
                view.commits = commits;
                view.branches = branches;
                view.pr_branches = pr_branches;
                view.reviewed = kept;
                let Some(result) = result else {
                    // Nothing picked to compare yet.
                    view.details = None;
                    view.ahead_behind = None;
                    return cx.notify();
                };
                view.suggest_pr_text(cx);
                match result {
                    Ok(c) => {
                        view.details = Some(c.details);
                        view.ahead_behind = Some((c.ahead, c.behind));
                        view.stat = Some(per_file.values().fold((0, 0), |(a, r), (x, y)| (a + x, r + y)));
                        view.file_stats = per_file;
                        view.show_first(cx);
                        view.run_search(cx);
                    }
                    Err(e) => {
                        view.details = None;
                        view.error = Some(e.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// What can be picked, in the menu's order: the uncommitted changes (comparing what's being
    /// worked on), then the commits newest first.
    fn pick_keys(&self) -> Vec<String> {
        let work = self.compare.as_ref().is_some_and(|c| c.1 == git::WORK);
        work.then(|| git::WORK.to_string()).into_iter().chain(self.commits.iter().map(|c| c.sha.clone())).collect()
    }

    /// Ticks or unticks a commit (or WORK); what's picked stays one run of commits in a row.
    fn toggle_pick(&mut self, key: &str, cx: &mut Context<Self>) {
        let keys = self.pick_keys();
        let Some(x) = keys.iter().position(|k| k == key) else { return };
        // Nothing picked (All changes unticked): this one starts the run.
        if self.picked.as_ref().is_some_and(|p| p.is_empty()) {
            let all = keys.len() == 1;
            return self.set_picked((!all).then(|| [key.to_string()].into()), cx);
        }
        let run = self.picked.as_ref().and_then(|p| {
            let at: Vec<usize> = keys.iter().enumerate().filter(|(_, k)| p.contains(*k)).map(|(i, _)| i).collect();
            Some((*at.first()?, *at.last()?))
        });
        let next = git::pick_run(run, keys.len(), x);
        self.set_picked(next.map(|(lo, hi)| keys[lo..=hi].iter().cloned().collect()), cx);
    }

    fn set_picked(&mut self, picked: Option<HashSet<String>>, cx: &mut Context<Self>) {
        let Some((base, other)) = self.compare.clone() else { return };
        if picked.is_none() {
            if self.picked.is_some() {
                self.set_compare(base, other, cx);
            }
            return;
        }
        self.picked = picked;
        self.load_picked(cx);
    }

    /// The diff of only the picked commits (the file shown stays when it's still there).
    fn load_picked(&mut self, cx: &mut Context<Self>) {
        let Some(picked) = self.picked.clone() else { return };
        let root = self.root.clone();
        let all: Vec<String> = self.commits.iter().map(|c| c.sha.clone()).collect();
        let load = cx.background_executor().spawn(async move {
            let d = git::compare_picked(&root, &all, &picked, picked.contains(git::WORK))?;
            let per_file = file_lines_changed(&root, &d).unwrap_or_default();
            Ok::<_, anyhow::Error>((d, per_file))
        });
        self._picked_task = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |v, cx| {
                let shown = v.details.as_ref().and_then(|d| d.files.get(v.selected)).map(|f| f.path.clone());
                v.changed_lines = None;
                match result {
                    Ok((d, per_file)) => {
                        v.error = None;
                        v.stat = Some(per_file.values().fold((0, 0), |(a, r), (x, y)| (a + x, r + y)));
                        v.file_stats = per_file;
                        let at = shown.and_then(|p| d.files.iter().position(|f| f.path == p));
                        v.details = Some(d);
                        v.diff = None;
                        match at {
                            Some(ix) => {
                                v.selected = ix;
                                v.show(ix, cx);
                            }
                            None => {
                                v.selected = 0;
                                v.show_first(cx);
                            }
                        }
                        if v.found.is_some() {
                            v.run_search(cx);
                        }
                    }
                    Err(e) => {
                        v.details = None;
                        v.diff = None;
                        v.error = Some(e.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The commits chip: all of them (the full diff), or the ones picked.
    fn commits_chip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.commits.is_empty() || self.create.is_some() {
            return None;
        }
        let n = self.commits.len();
        let work = self.compare.as_ref().is_some_and(|c| c.1 == git::WORK);
        let plural = |k: usize| if k == 1 { "commit" } else { "commits" };
        let label = match &self.picked {
            None if work => format!("All {n} {} + uncommitted", plural(n)),
            None => format!("All {n} {}", plural(n)),
            Some(set) => {
                let k = set.iter().filter(|s| *s != git::WORK).count();
                match (k, set.contains(git::WORK)) {
                    (0, false) => "No commits picked".to_string(),
                    (0, true) => "Uncommitted changes only".to_string(),
                    (k, true) => format!("{k} of {n} {} + uncommitted", plural(n)),
                    (k, false) => format!("{k} of {n} {}", plural(n)),
                }
            }
        };
        let open = self.commits_open;
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    ui::button("compare-commits", label, Some("commit"), ui::Btn::Secondary)
                        .debug_selector(|| "compare-commits".into())
                        .h(theme::row_h())
                        .px(px(8.))
                        .when(open || self.picked.is_some(), |d| d.bg(theme::accent_soft()))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, _, cx| {
                            cx.stop_propagation();
                            v.commits_open = !open;
                            cx.notify();
                        }))
                        .child(ui::small_icon("chevron-down", theme::fg_dim())),
                )
                .when(open, |d| d.child(div().child(deferred(anchored().snap_to_window().child(self.render_commits_menu(work, cx))).with_priority(2)))),
        )
    }

    fn render_commits_menu(&self, work: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let picked = self.picked.clone();
        let on = |key: &str| picked.as_ref().is_none_or(|p| p.contains(key));
        let row = |id: SharedString, key: String, ticked: bool, title: String, sub: Option<String>, cx: &mut Context<Self>| {
            let sel = id.to_string();
            ui::menu_item(id, true)
                .debug_selector(move || sel)
                .flex_none()
                .h_auto()
                .py(px(5.))
                .items_start()
                .on_click(cx.listener(move |v, _, _, cx| v.toggle_pick(&key, cx)))
                .child(div().pt(px(2.)).child(ui::check(ticked)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(title))
                        .children(sub.map(|s| div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(s))),
                )
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if work {
            rows.push(row("pick-work".into(), git::WORK.into(), on(git::WORK), "Uncommitted changes".into(), Some("Not committed yet".into()), cx).into_any_element());
        }
        for c in &self.commits {
            let sub = format!("{} · {} · {}", c.author, util::relative_time(c.time), &c.sha[..c.sha.len().min(7)]);
            rows.push(row(format!("pick-{}", &c.sha[..c.sha.len().min(12)]).into(), c.sha.clone(), on(&c.sha), c.subject.clone(), Some(sub), cx).into_any_element());
        }
        let all = self.picked.is_none();
        ui::menu()
            .id("compare-commits-menu")
            .debug_selector(|| "compare-commits-menu".into())
            .occlude()
            .mt(px(4.))
            .w(px(420.))
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.commits_open = false;
                cx.notify();
            }))
            .child(
                ui::menu_item("pick-all", true)
                    .debug_selector(|| "pick-all".into())
                    .flex_none()
                    // Unticked, it unticks every commit: then tick the ones to review.
                    .on_click(cx.listener(move |v, _, _, cx| v.set_picked((all).then(HashSet::new), cx)))
                    .child(ui::check(all))
                    .child(div().flex_1().text_color(theme::fg()).child("All changes"))
                    .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("the full diff")),
            )
            .child(div().h(px(1.)).my(px(4.)).bg(theme::border()))
            .child(div().id("compare-commits-list").flex().flex_col().max_h(px(380.)).overflow_y_scroll().children(rows))
            .child(div().px(px(10.)).pt(px(6.)).pb(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child("Commits in a row: ticking one fills the gap to it."))
    }

    /// The files beside the diff of the one picked: branches compared, and a commit in a tab.
    fn split(&self) -> bool {
        self.compare.is_some() || !self.compact
    }

    /// The first file, in the order they're shown, beside the list.
    fn show_first(&mut self, cx: &mut Context<Self>) {
        if self.split()
            && let Some(FileRow::File { ix, .. }) = self.rows().into_iter().find(|r| matches!(r, FileRow::File { .. }))
        {
            self.selected = ix;
            self.show(ix, cx);
        }
    }

    pub fn title(&self) -> String {
        if let (Some(_), Some((_, b))) = (&self.create, &self.compare) {
            return if b.is_empty() { "New pull request".into() } else { format!("New pull request: {b}") };
        }
        if let Some((a, b)) = &self.compare {
            if b == git::WORK {
                return format!("My changes since {a}");
            }
            return format!("{a} ↔ {b}");
        }
        match &self.details {
            Some(d) => format!("{} {}", &d.sha[..7], d.subject()),
            None => self.sha[..self.sha.len().min(7)].to_string(),
        }
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    /// File `ix`'s diff: against the commit's parent (or, comparing, the split point).
    fn spec(&self, ix: usize) -> Option<DiffSpec> {
        let d = self.details.as_ref()?;
        let file = d.files.get(ix)?;
        let left = match (d.parents.first(), file.status) {
            (_, FileStatus::Added) | (None, _) => Rev::Empty,
            (Some(p), _) => Rev::Commit(p.clone()),
        };
        let right = match file.status {
            FileStatus::Deleted => Rev::Empty,
            _ if d.sha == git::WORK => Rev::Working,
            _ => Rev::Commit(d.sha.clone()),
        };
        Some(DiffSpec {
            path: file.path.clone(),
            old_path: file.orig_path.clone(),
            left,
            right,
            back: Some(match &self.compare {
                Some((base, other)) => Back::Compare(base.clone(), other.clone()),
                None => Back::Commit(d.sha.clone()),
            }),
        })
    }

    /// In a tab of its own.
    fn open(&self, ix: usize, preview: bool, cx: &mut Context<Self>) {
        if let Some(spec) = self.spec(ix) {
            cx.emit(Request::OpenDiff { spec, preview });
        }
    }

    /// Comparing: file `ix`'s diff beside the files. Its header's Mark reviewed checks it off
    /// here; its other buttons (open the file, blame…) go to the workspace.
    fn show(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(mut spec) = self.spec(ix) else { return };
        spec.back = None;
        self.at_folder = None;
        let done = self.reviewed.contains(&spec.path);
        let (root, email, font) = (self.root.clone(), self.email.clone(), self.font_size);
        let diff = cx.new(|cx| {
            let mut d = crate::diff_view::DiffView::new(root, spec, email, false, font, cx);
            d.review = Some(done);
            d
        });
        if let Some(re) = self.search_regex(cx) {
            diff.update(cx, |d, cx| d.set_find(Some(re), cx));
        }
        self._diff_sub = Some(cx.subscribe(&diff, |v, _, ev: &Request, cx| match ev {
            Request::MarkReviewed { path, .. } => {
                let path = path.clone();
                if v.reviewed.contains(&path) { v.set_reviewed(&path, false, cx) } else { v.review_and_next(&path, cx) }
            }
            Request::OpenFile { path, line, preview } => cx.emit(Request::OpenFile { path: path.clone(), line: *line, preview: *preview }),
            Request::OpenAt { path, line, cols } => cx.emit(Request::OpenAt { path: path.clone(), line: *line, cols: cols.clone() }),
            Request::PreviewRev { rev, path } => cx.emit(Request::PreviewRev { rev: rev.clone(), path: path.clone() }),
            Request::FileHistory(p) => cx.emit(Request::FileHistory(p.clone())),
            Request::OpenDefault(p) => cx.emit(Request::OpenDefault(p.clone())),
            Request::OpenCommit(sha) => cx.emit(Request::OpenCommit(sha.clone())),
            Request::BlameShown(on) => cx.emit(Request::BlameShown(*on)),
            Request::ChangesOnlyShown(on) => cx.emit(Request::ChangesOnlyShown(*on)),
            Request::InlineShown(on) => cx.emit(Request::InlineShown(*on)),
            Request::Message(m) => cx.emit(Request::Message(m.clone())),
            Request::Error(m) => cx.emit(Request::Error(m.clone())),
            _ => {}
        }));
        self.diff = Some(diff);
        cx.notify();
    }

    fn set_reviewed(&mut self, path: &str, done: bool, cx: &mut Context<Self>) {
        if done {
            self.reviewed.insert(path.to_string());
        } else {
            self.reviewed.remove(path);
        }
        let (scope, rev) = match &self.compare {
            Some((base, other)) => (format!("{base}..{other}"), other.clone()),
            None => (format!("commit-{}", self.sha), self.sha.clone()),
        };
        let (root, ticks) = (self.root.clone(), self.reviewed.clone());
        self._ticks = Some(cx.background_executor().spawn(async move { crate::ticks::keep(&root, &scope, &rev, &ticks) }));
        if let Some(d) = self.diff.clone().filter(|d| d.read(cx).spec.path == path) {
            d.update(cx, |d, cx| {
                d.review = Some(done);
                cx.notify();
            });
        }
        cx.notify();
    }

    /// Checks `path` off and shows the next file not checked yet (in the order shown).
    fn review_and_next(&mut self, path: &str, cx: &mut Context<Self>) {
        self.set_reviewed(path, true, cx);
        let Some(d) = &self.details else { return };
        let order: Vec<usize> = self.rows().into_iter().filter_map(|r| if let FileRow::File { ix, .. } = r { Some(ix) } else { None }).collect();
        let at = order.iter().position(|&i| d.files[i].path == path).map_or(0, |p| p + 1);
        match order[at..].iter().chain(&order[..at]).copied().find(|&i| !self.reviewed.contains(&d.files[i].path)) {
            Some(ix) => {
                self.selected = ix;
                self.show(ix, cx);
                self.keep_in_view();
            }
            None => cx.emit(Request::Message(format!("All {} files reviewed", d.files.len()))),
        }
    }

    fn toggle_reviewed(&mut self, _: &ToggleReviewed, _: &mut Window, cx: &mut Context<Self>) {
        if !self.split() || self.on_folder().is_some() {
            return;
        }
        let Some(path) = self.details.as_ref().and_then(|d| d.files.get(self.selected)).map(|f| f.path.clone()) else { return };
        if self.reviewed.contains(&path) { self.set_reviewed(&path, false, cx) } else { self.review_and_next(&path, cx) }
    }

    fn rows(&self) -> Vec<FileRow> {
        let Some(d) = &self.details else { return Vec::new() };
        let tree = AS_TREE.load(Ordering::Relaxed);
        match &self.found {
            // Searching: the files found, in their folders, folded or not.
            Some(found) => found_rows(file_rows(&d.files, tree, &HashSet::new()), |ix| found.contains_key(&ix)),
            None => file_rows(&d.files, tree, &self.collapsed),
        }
    }

    /// The folder the keyboard is on, and whether it's open.
    pub(crate) fn on_folder(&self) -> Option<(String, bool)> {
        let at = self.at_folder.as_ref()?;
        self.rows().into_iter().find_map(|r| match r {
            FileRow::Folder { key, open, .. } if key == *at => Some((key, open)),
            _ => None,
        })
    }

    fn toggle_folder(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_string());
        }
        cx.notify();
    }

    /// Scrolls the comparison's list to the selected file (or the folder the keyboard is on).
    fn keep_in_view(&self) {
        if let Some(row) = row_of(&self.rows(), self.at_folder.as_deref(), Some(self.selected)) {
            self.list_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |e, cx| {
            window.focus(&e.focus_handle(cx), cx);
            e.buf.select_all();
            cx.notify();
        });
    }

    /// What the search box asks for, as the diff's find wants it (any case).
    fn search_regex(&self, cx: &App) -> Option<regex::Regex> {
        let q = self.search.read(cx).text();
        let q = q.trim();
        (!q.is_empty()).then(|| regex::RegexBuilder::new(&regex::escape(q)).case_insensitive(true).build().ok()).flatten()
    }

    /// Finds the files whose path or changed lines hold the search box's text, and marks it in
    /// the diff shown (the first file found, when the one shown isn't among them).
    fn run_search(&mut self, cx: &mut Context<Self>) {
        let re = self.search_regex(cx);
        if self.details.is_none() {
            return;
        }
        let q = self.search.read(cx).text().trim().to_lowercase();
        if q.is_empty() {
            self.found = None;
        } else {
            self.at_folder = None;
            if self.changed_lines.is_none() && self._search_task.is_none() {
                self.load_changed_lines(cx);
            }
            let Some(d) = &self.details else { return };
            let lines = self.changed_lines.as_ref();
            self.found = Some(
                d.files
                    .iter()
                    .enumerate()
                    .filter_map(|(ix, f)| {
                        let hits = lines.and_then(|l| l.get(&f.path)).map_or(0, |t| t.lines().filter(|l| l.contains(&q)).count());
                        (hits > 0 || f.path.to_lowercase().contains(&q)).then_some((ix, hits))
                    })
                    .collect(),
            );
        }
        if let Some(found) = &self.found
            && !found.contains_key(&self.selected)
            && let Some(FileRow::File { ix, .. }) = self.rows().into_iter().find(|r| matches!(r, FileRow::File { .. }))
        {
            self.selected = ix;
            self.show(ix, cx);
        } else if let Some(diff) = &self.diff {
            diff.update(cx, |d, cx| d.set_find(re, cx));
        }
        self.keep_in_view();
        cx.notify();
    }

    /// Reads every changed line once, off the main thread, then searches again.
    fn load_changed_lines(&mut self, cx: &mut Context<Self>) {
        let Some((from, to)) = self.details.as_ref().and_then(|d| Some((d.parents.first()?.clone(), d.sha.clone()))) else { return };
        let (root, sha) = (self.root.clone(), self.sha.clone());
        let load = cx.background_executor().spawn(async move {
            git::run(&root, ["-c", "core.quotePath=false", "diff", "-U0", "-M", "--no-color", "--no-ext-diff", &from].into_iter().chain((to != git::WORK).then_some(to.as_str())).collect::<Vec<_>>().as_slice()).map(|p| changed_lines(&p)).unwrap_or_default()
        });
        self._search_task = Some(cx.spawn(async move |this, cx| {
            let lines = load.await;
            this.update(cx, |v, cx| {
                v._search_task = None;
                // Another pair was picked meanwhile: its own lines are read by this search.
                if v.sha == sha {
                    v.changed_lines = Some(lines);
                }
                v.run_search(cx);
            })
            .ok();
        }));
    }

    /// Enter in the search box: the next match in the diff, then the next file found.
    fn next_match(&mut self, cx: &mut Context<Self>) {
        let at = self.diff.as_ref().and_then(|d| d.update(cx, |d, cx| d.find_step(true, cx)));
        if at.is_some_and(|i| i > 0) {
            return;
        }
        let shown: Vec<usize> = self.rows().into_iter().filter_map(|r| if let FileRow::File { ix, .. } = r { Some(ix) } else { None }).collect();
        let Some(pos) = shown.iter().position(|ix| *ix == self.selected) else { return };
        if shown.len() > 1 {
            self.selected = shown[(pos + 1) % shown.len()];
            self.show(self.selected, cx);
            self.keep_in_view();
        }
    }

    /// Every folder of the tree, and the files inside `key`.
    fn folder_keys(&self) -> HashSet<String> {
        let rows = self.details.as_ref().map(|d| file_rows(&d.files, true, &HashSet::new())).unwrap_or_default();
        rows.into_iter().filter_map(|r| if let FileRow::Folder { key, .. } = r { Some(key) } else { None }).collect()
    }

    /// The right-click menu of a file, or of a folder (by its key).
    fn open_menu(&mut self, row: FileRow, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(d) = &self.details else { return };
        let comparing = self.split();
        let put = |text: String| move |_: &mut Self, _: &mut Window, cx: &mut Context<Self>| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        let mut items = Vec::new();
        let paths: Vec<String> = match &row {
            FileRow::Folder { key, .. } => d.files.iter().filter(|f| f.path.starts_with(&format!("{key}/"))).map(|f| f.path.clone()).collect(),
            FileRow::File { ix, .. } => vec![d.files[*ix].path.clone()],
        };
        let rel = match &row {
            FileRow::Folder { key, .. } => key.clone(),
            FileRow::File { .. } => paths[0].clone(),
        };
        let full = self.root.join(&rel);
        match row {
            FileRow::File { ix, .. } => {
                (self.selected, self.at_folder) = (ix, None);
                items.push(ui::pop_item("Open Diff in a Tab", "Enter", move |v: &mut Self, _, cx| v.open(ix, false, cx)));
                if full.exists() {
                    let path = full.clone();
                    items.push(ui::pop_item("Open File", "", move |_: &mut Self, _, cx| cx.emit(Request::OpenFile { path: path.clone(), line: None, preview: false })));
                }
                let path = full.clone();
                items.push(ui::pop_item("File History", "", move |_: &mut Self, _, cx| cx.emit(Request::FileHistory(path.clone()))));
            }
            FileRow::Folder { key, open, .. } => {
                items.push(ui::pop_item(if open { "Collapse" } else { "Expand" }, "", move |v: &mut Self, _, cx| v.toggle_folder(&key, cx)));
            }
        }
        items.push(None);
        items.push(ui::pop_item("Copy Path", "", put(full.to_string_lossy().to_string())));
        items.push(ui::pop_item("Copy Relative Path", "", put(rel)));
        if full.exists() {
            let path = full.clone();
            if full.is_file() {
                items.push(ui::pop_item("Open in Default App", "", move |_: &mut Self, _, cx| cx.emit(Request::OpenDefault(path.clone()))));
            }
            items.push(ui::pop_item("Reveal in Finder", "", move |_: &mut Self, _, cx| cx.reveal_path(&full)));
        }
        if comparing {
            let done = paths.iter().all(|p| self.reviewed.contains(p));
            items.push(None);
            items.push(ui::pop_item(if done { "Mark as Not Reviewed" } else { "Mark as Reviewed" }, "", move |v: &mut Self, _, cx| {
                for p in &paths {
                    v.set_reviewed(p, !done, cx);
                }
            }));
        }
        if AS_TREE.load(Ordering::Relaxed) {
            items.push(None);
            items.push(ui::pop_item("Collapse All", "", |v: &mut Self, _, _| v.collapsed = v.folder_keys()));
            items.push(ui::pop_item("Expand All", "", |v: &mut Self, _, _| v.collapsed.clear()));
        }
        self.menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }

    /// Moves through the folders and files in the order they're shown. A folder only takes the
    /// keyboard: the diff changes at the next file. Searching, only the files found.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let mut rows = self.rows();
        if self.found.is_some() {
            rows.retain(|r| matches!(r, FileRow::File { .. }));
        }
        let Some(to) = self.details.as_ref().and_then(|d| step_row(&rows, &d.files, self.at_folder.as_deref(), Some(self.selected), by)) else { return };
        match rows.swap_remove(to) {
            FileRow::Folder { key, .. } => self.at_folder = Some(key),
            FileRow::File { ix, .. } => {
                // Back on the file already shown: its diff stays as it is (its place, its find).
                let again = self.selected == ix && self.diff.is_some();
                (self.selected, self.at_folder) = (ix, None);
                if self.split() && !again {
                    self.show(ix, cx);
                }
            }
        }
        if self.split() {
            self.keep_in_view();
        }
        cx.notify();
    }

    /// → on a closed folder: open it.
    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((key, false)) = self.on_folder() {
            self.toggle_folder(&key, cx);
        }
    }

    /// ← on an open folder: close it. On a file or a closed folder: go up to the folder it is in.
    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        let path = match self.on_folder() {
            Some((key, true)) => return self.toggle_folder(&key, cx),
            Some((key, false)) => key,
            None => match self.details.as_ref().and_then(|d| d.files.get(self.selected)) {
                Some(f) => f.path.clone(),
                None => return,
            },
        };
        let mut rows = self.rows();
        if let Some(FileRow::Folder { key, .. }) = folder_holding(&rows, &path).map(|i| rows.swap_remove(i)) {
            self.at_folder = Some(key);
            self.keep_in_view();
            cx.notify();
        }
    }

    fn next(&mut self, _: &Next, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, cx);
    }
    fn prev(&mut self, _: &Prev, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    fn open_selected(&mut self, _: &OpenSelected, _: &mut Window, cx: &mut Context<Self>) {
        match self.on_folder() {
            Some((key, _)) => self.toggle_folder(&key, cx),
            None => self.open(self.selected, true, cx),
        }
    }
    fn copy_sha(&mut self, _: &CopySha, _: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.sha.clone()));
        cx.emit(Request::Message(format!("Copied {}", self.sha)));
    }
}

impl CommitView {
    /// `base ← compared` pickers, a swap button, and how far apart the branches are.
    fn render_compare_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (base, other) = self.compare.clone().unwrap_or_default();
        let counts = self.ahead_behind.map(|(ahead, behind)| {
            let commits = |n: usize| if n == 1 { "1 commit".to_string() } else { format!("{n} commits") };
            let other = if other == git::WORK { "Your branch".to_string() } else { other.clone() };
            let text = match (ahead, behind) {
                (0, 0) => format!("{other} and {base} point at the same history"),
                (a, 0) => format!("{other} is {} ahead of {base}", commits(a)),
                (0, b) => format!("{other} is {} behind {base}", commits(b)),
                (a, b) => format!("{other} is {} ahead and {} behind {base}", commits(a), commits(b)),
            };
            let split = self.details.as_ref().and_then(|d| d.parents.first()).map(|p| p[..p.len().min(7)].to_string()).unwrap_or_default();
            let text = format!("{text}.\nThe files are what {other} changed since it split from {base}, at {split}.");
            div()
                .id("compare-stat")
                .debug_selector(|| "compare-stat".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .text_size(theme::text_sm())
                .tooltip(ui::tooltip_text(text))
                .child(div().text_color(theme::success()).child(format!("↑{ahead}")))
                .child(div().text_color(theme::danger()).child(format!("↓{behind}")))
                .when_some(self.details.as_ref().map(|d| d.files.len()).zip(self.stat), |d, (files, (add, del))| {
                    d.child(div().w(px(1.)).h(px(12.)).mx(px(4.)).bg(theme::border()))
                        .child(div().text_color(theme::fg_dim()).child(format!("{files} file{} changed", if files == 1 { "" } else { "s" })))
                        .child(div().text_color(theme::success()).font_weight(FontWeight::SEMIBOLD).child(format!("+{add}")))
                        .child(div().text_color(theme::danger()).font_weight(FontWeight::SEMIBOLD).child(format!("−{del}")))
                })
        });
        let (b1, b2) = (base.clone(), other.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                ui::bar()
                    .h_auto()
                    .min_h(theme::h_bar())
                    .py(px(4.))
                    .flex_wrap()
                    .gap(px(8.))
                    .border_0()
                    .px(px(0.))
                    .text_color(theme::fg_muted())
                    .child("base")
                    .child(self.branch_chip(true, &base, cx))
                    .child("←")
                    .child("compare")
                    .child(self.branch_chip(false, &other, cx))
                    .children(self.commits_chip(cx))
                    .when(other != git::WORK, |el| el.child(
                        ui::button("compare-swap", "⇄ Swap", None, ui::Btn::Secondary)
                            .debug_selector(|| "compare-swap".into())
                            .h(theme::row_h())
                            .px(px(8.))
                            .tooltip(ui::tooltip("Swap base and compare"))
                            .on_click(cx.listener(move |v, _, _, cx| v.set_compare(b2.clone(), b1.clone(), cx))),
                    ))
                    .child(div().flex_1())
                    .children(counts),
            )
            .children(self.render_unpushed(cx))
    }

    fn branch_chip(&self, base_side: bool, name: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.picker == Some(base_side);
        let id = if base_side { "compare-base" } else { "compare-other" };
        div()
            .flex()
            .flex_col()
            .child(
                ui::button(id, if name.is_empty() { "choose a branch".to_string() } else { name.to_string() }, Some("git"), ui::Btn::Secondary)
                    .debug_selector(move || id.into())
                    .h(theme::row_h())
                    .px(px(8.))
                    .font_family(theme::mono_font())
                    .when(open, |d| d.bg(theme::accent_soft()))
                    // On the press: the open menu closes itself on it, so a click would open it again.
                    .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, w, cx| {
                        cx.stop_propagation();
                        if open {
                            return v.close_picker(cx);
                        }
                        v.picker = Some(base_side);
                        v.picker_input.update(cx, |e, cx| {
                            e.set_text("", cx);
                            w.focus(&e.focus_handle(cx), cx);
                        });
                        v.picker_step(None, cx);
                    }))
                    .child(ui::small_icon("chevron-down", theme::fg_dim())),
            )
            // (Its own box, so it hangs under the button: an anchored child would sit on top of it.)
            .when(open, |d| d.child(div().child(deferred(anchored().snap_to_window().child(self.render_picker(base_side, cx))).with_priority(2))))
    }

    /// The branches the open picker offers (with a note), the search's best matches first. Any
    /// other revision can be typed: a tag, a commit, HEAD~3.
    fn picker_rows(&self, cx: &App) -> Vec<(String, Option<String>)> {
        let Some(base_side) = self.picker else { return Vec::new() };
        let query = self.picker_input.read(cx).text().trim().to_string();
        let all: Vec<(String, Option<String>)> = if self.create.is_some() {
            // A pull request goes between branches on origin: the base is one, the branch
            // compared one (or one only here, pushed on Create); never both the same.
            let (base, other) = self.compare.clone().unwrap_or_default();
            let skip = if base_side { other } else { base };
            self.pr_branches
                .iter()
                .filter(|b| b.name != skip && (b.on_remote || !base_side))
                .map(|b| {
                    let note = if !b.on_remote {
                        Some("not on GitHub yet".to_string())
                    } else {
                        (b.unpushed > 0).then(|| format!("{} {} behind", b.unpushed, if b.unpushed == 1 { "commit" } else { "commits" }))
                    };
                    (b.name.clone(), note)
                })
                .collect()
        } else {
            (!base_side).then(|| (git::WORK.to_string(), Some("this branch, and what isn't committed yet".to_string()))).into_iter().chain(self.branches.iter().map(|b| (b.clone(), None))).collect()
        };
        if query.is_empty() {
            return all;
        }
        // The whole text in the name first (the shorter name before the longer), then letters in order.
        let q = query.to_lowercase();
        let mut rows: Vec<(bool, i64, (String, Option<String>))> = all
            .into_iter()
            .filter_map(|r| {
                let holds = r.0.to_lowercase().contains(&q);
                util::fuzzy(&query, &r.0).map(|(score, _)| (!holds, if holds { r.0.len() as i64 } else { -score }, r))
            })
            .collect();
        rows.sort_by_key(|r| (r.0, r.1));
        let mut rows: Vec<_> = rows.into_iter().map(|r| r.2).collect();
        if self.create.is_none() && !rows.iter().any(|r| r.0 == query) {
            rows.push((query, Some("any tag, commit or revision".into())));
        }
        rows
    }

    /// Moves the picker's highlight, or (None) puts it back on the first row.
    fn picker_step(&mut self, by: Option<isize>, cx: &mut Context<Self>) {
        let n = self.picker_rows(cx).len().min(PICKER_MAX);
        self.picker_at = match by {
            Some(by) if n > 0 => (self.picker_at as isize + by).rem_euclid(n as isize) as usize,
            _ => 0,
        };
        self.picker_scroll.scroll_to_item(self.picker_at);
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = None;
        self.refocus = true;
        cx.notify();
    }

    fn pick_branch(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(base_side) = self.picker else { return };
        let (base, other) = self.compare.clone().unwrap_or_default();
        self.close_picker(cx);
        if base_side { self.set_compare(name, other, cx) } else { self.set_compare(base, name, cx) }
    }

    fn render_picker(&self, base_side: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (base, other) = self.compare.clone().unwrap_or_default();
        let current = if base_side { base } else { other };
        let rows = self.picker_rows(cx);
        let more = rows.len().saturating_sub(PICKER_MAX);
        let none = rows.is_empty();
        ui::menu()
            .id("compare-picker")
            .debug_selector(|| "compare-picker".into())
            .occlude()
            .mt(px(4.))
            .w(px(360.))
            .on_mouse_down_out(cx.listener(|v, _, _, cx| v.close_picker(cx)))
            .child(div().p(px(4.)).pb(px(6.)).child(ui::field(self.picker_input.clone(), true)))
            .child(
                div()
                    .id("compare-picker-list")
                    .flex()
                    .flex_col()
                    .max_h(px(340.))
                    .overflow_y_scroll()
                    .track_scroll(&self.picker_scroll).child(crate::ui::scrollbar(&self.picker_scroll))
                    .children(rows.into_iter().take(PICKER_MAX).enumerate().map(|(ix, (name, note))| {
                        let sel = format!("compare-branch-{name}");
                        let (active, pick) = (name == current, name.clone());
                        ui::menu_item(("compare-branch", ix), true)
                            .debug_selector(move || sel)
                            .flex_none()
                            .when(ix == self.picker_at, |d| d.bg(theme::selected()))
                            .on_click(cx.listener(move |v, _, _, cx| v.pick_branch(pick.clone(), cx)))
                            .child(div().w(px(12.)).flex_none().text_color(theme::accent_text()).child(if active { "●" } else { "" }))
                            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::mono_font()).child(name))
                            .children(note.map(|n| div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(n)))
                    })),
            )
            .when(none, |d| d.child(div().px(px(12.)).py(px(8.)).text_color(theme::fg_muted()).child("No branch matches")))
            .when(more > 0, |d| d.child(div().px(px(12.)).py(px(6.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{more} more: type to narrow the list"))))
    }

    /// A file or folder of the list, by its place in it.
    fn render_row(&self, row_ix: usize, row: FileRow, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = &self.details else { return div().into_any_element() };
        let tree = AS_TREE.load(Ordering::Relaxed);
        let menu_row = row.clone();
        const INDENT: f32 = 12.;
        match row {
            FileRow::Folder { key, label, depth, open } => {
                let name = label.rsplit(" / ").next().unwrap_or(&label).to_string();
                ui::row(("commit-folder", row_ix), self.at_folder.as_ref() == Some(&key), focused)
                    .w_full()
                    .debug_selector({
                        let key = key.clone();
                        move || format!("commit-folder-{key}")
                    })
                    .text_size(theme::text_md())
                    .pl(px(8. + depth as f32 * INDENT))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |view, ev: &MouseDownEvent, _, cx| view.open_menu(menu_row.clone(), ev.position, cx)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.at_folder = Some(key.clone());
                        view.toggle_folder(&key, cx);
                    }))
                    .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_dim()).size(px(12.)))
                    .child(ui::folder_icon(&name, open))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(label))
                    .into_any_element()
            }
            FileRow::File { ix, depth } => {
                let f = &d.files[ix];
                let name = ui::file_name(&f.path).to_string();
                let dir = ui::file_dir(&f.path).to_string();
                let selected = ix == self.selected && !(tree && self.at_folder.is_some());
                let comparing = self.split();
                let (reviewed, path) = (self.reviewed.contains(&f.path), f.path.clone());
                ui::row(("commit-file", ix), selected, focused)
                    .w_full()
                    .debug_selector({
                        let name = name.clone();
                        move || format!("commit-file-{name}")
                    })
                    .text_size(theme::text_md())
                    // In the tree, files line up under their folder's name (past its chevron).
                    .pl(px(8. + if tree { depth as f32 * INDENT + 18. } else { 0. }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |view, ev: &MouseDownEvent, _, cx| view.open_menu(menu_row.clone(), ev.position, cx)))
                    .on_click(cx.listener(move |view, ev: &ClickEvent, _, cx| {
                        (view.selected, view.at_folder) = (ix, None);
                        // Comparing: beside the files; a double click (or Enter) opens it in a tab.
                        if view.split() && ev.click_count() < 2 {
                            view.show(ix, cx);
                        } else {
                            view.open(ix, ev.click_count() < 2, cx);
                        }
                        cx.notify();
                    }))
                    .when(comparing, |row| {
                        row.child(
                            div()
                                .id(("compare-check", ix))
                                .debug_selector({
                                    let path = path.clone();
                                    move || format!("compare-reviewed-{path}")
                                })
                                .flex_none()
                                .tooltip(ui::tooltip("Reviewed (V)"))
                                .child(ui::reviewed_mark(reviewed))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    let done = view.reviewed.contains(&path);
                                    view.set_reviewed(&path, !done, cx);
                                })),
                        )
                    })
                    // Status letter, file icon, name, then where it is (or where it came from).
                    .child(div().flex_none().w(px(14.)).text_center().text_size(theme::text_sm()).font_family(theme::mono_font()).font_weight(FontWeight::SEMIBOLD).text_color(ui::status_color(f.status)).child(f.status.letter()))
                    .child(ui::file_icon(&name))
                    .child(div().flex_shrink_0().max_w(relative(0.8)).overflow_hidden().text_ellipsis().whitespace_nowrap().when(f.status == FileStatus::Deleted, |d| d.text_color(theme::fg_muted()).line_through()).child(name))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(theme::fg_muted())
                            .text_size(theme::text_sm())
                            .child(match (&f.orig_path, tree) {
                                (Some(old), _) => format!("{old} → {dir}"),
                                (None, true) => String::new(),
                                (None, false) => dir,
                            }),
                    )
                    .when_some(self.found.as_ref().and_then(|f| f.get(&ix)).filter(|n| **n > 0), |row, n| row.child(ui::count(n.to_string())))
                    .when_some(self.file_stats.get(&f.path).copied(), |row, (add, del)| {
                        row.child(
                            div()
                                .flex_none()
                                .flex()
                                .gap(px(4.))
                                .text_size(theme::text_xs())
                                .font_family(theme::mono_font())
                                .when(add > 0, |d| d.child(div().text_color(theme::success()).child(format!("+{add}"))))
                                .when(del > 0, |d| d.child(div().text_color(theme::danger()).child(format!("−{del}")))),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    /// Pushes `branch` from the form (origin is behind it, or doesn't have it), then reads the
    /// branches again.
    fn push_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        if self.pushing.is_some() {
            return;
        }
        self.pushing = Some(branch.clone());
        let root = self.root.clone();
        let b = branch.clone();
        let task = cx.background_executor().spawn(async move { git::gh::push(&root, &b) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |v, cx| {
                v.pushing = None;
                match result {
                    Ok(_) => cx.emit(Request::Message(format!("Pushed {branch}"))),
                    Err(e) => cx.emit(Request::Error(format!("Push failed: {}", e.to_string().lines().next().unwrap_or("")))),
                }
                if let Some((base, other)) = v.compare.clone() {
                    v.set_compare(base, other, cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Under the pickers: a picked branch origin is behind (or doesn't have), with Push.
    fn render_unpushed(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.create.as_ref()?;
        let (base, other) = self.compare.clone().unwrap_or_default();
        let rows: Vec<AnyElement> = [&base, &other]
            .into_iter()
            .filter_map(|n| self.pr_branches.iter().find(|b| &b.name == n && b.local && (!b.on_remote || b.unpushed > 0)))
            .map(|b| {
                let text = if b.on_remote {
                    format!("origin/{0} is {1} {2} behind your local {0}.", b.name, b.unpushed, if b.unpushed == 1 { "commit" } else { "commits" })
                } else {
                    format!("{} isn't on GitHub yet.", b.name)
                };
                let pushing = self.pushing.as_deref() == Some(b.name.as_str());
                let name = b.name.clone();
                let sel = format!("compare-push-{}", b.name);
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(theme::r_md())
                    .bg(theme::soft(theme::warning()))
                    .text_size(theme::text_md())
                    .child(ui::small_icon("arrow-up", theme::warning()))
                    .child(div().flex_1().text_color(theme::fg()).child(text))
                    .child(
                        ui::button(SharedString::from(sel.clone()), if pushing { "Pushing…" } else { "Push" }, None, ui::Btn::Secondary)
                            .debug_selector(move || sel)
                            .h(theme::row_h())
                            .px(px(8.))
                            .when(pushing, |d| d.opacity(0.5))
                            .when(!pushing, |d| d.on_click(cx.listener(move |v, _, _, cx| v.push_branch(name.clone(), cx)))),
                    )
                    .into_any_element()
            })
            .collect();
        (!rows.is_empty()).then(|| div().flex().flex_col().gap(px(8.)).children(rows).into_any_element())
    }

    #[cfg(test)]
    pub fn pr_branch(&self, name: &str) -> Option<git::gh::PrBranch> {
        self.pr_branches.iter().find(|b| b.name == name).cloned()
    }

    #[cfg(test)]
    pub fn ahead_behind(&self) -> Option<(usize, usize)> {
        self.ahead_behind
    }
}

/// How many branches the picker draws at once.
const PICKER_MAX: usize = 100;

/// The files of `rows` that `keep` wants, with the folders they're in.
fn found_rows(rows: Vec<FileRow>, keep: impl Fn(usize) -> bool) -> Vec<FileRow> {
    let mut out: Vec<FileRow> = Vec::new();
    let mut below = 0;
    // From the end: a folder stays when the kept row after it is deeper.
    for row in rows.into_iter().rev() {
        let (depth, kept) = match &row {
            FileRow::File { ix, depth } => (*depth, keep(*ix)),
            FileRow::Folder { depth, .. } => (*depth, !out.is_empty() && below > *depth),
        };
        if kept {
            below = depth;
            out.push(row);
        }
    }
    out.reverse();
    out
}

/// The lines a patch adds and removes, in lower case, by the file's new path (its old one when
/// it's deleted).
fn changed_lines(patch: &str) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    let (mut path, mut in_hunk) = (String::new(), false);
    for l in patch.lines() {
        if l.starts_with("diff --git ") {
            (path, in_hunk) = (String::new(), false);
        } else if l.starts_with("@@") {
            in_hunk = true;
        } else if !in_hunk {
            // A path with a space ends in a tab.
            for (head, side) in [("--- ", "a/"), ("+++ ", "b/")] {
                if let Some(p) = l.strip_prefix(head).and_then(|p| p.strip_prefix(side)) {
                    path = p.trim_end_matches('\t').to_string();
                }
            }
        } else if let Some(t) = l.strip_prefix(['+', '-']) {
            let text = out.entry(path.clone()).or_default();
            text.push_str(&t.to_lowercase());
            text.push('\n');
        }
    }
    out
}

/// The tab key of a comparison (the same pair opens the same tab).
/// Lines added and removed against the first parent, as `git diff-tree --numstat` counts them
/// (binary files count none); None when git can't say.
/// Lines added and removed per file (by its path after any rename); binary files have none.
fn file_lines_changed(root: &std::path::Path, d: &CommitDetails) -> Option<std::collections::HashMap<String, (usize, usize)>> {
    let from = d.parents.first().map_or("--root", String::as_str);
    let args: &[&str] = if d.sha == git::WORK { &["diff", "-M", "--numstat", from] } else { &["diff-tree", "-r", "-M", "--numstat", "--no-commit-id", from, &d.sha] };
    let out = git::run(root, args).ok()?;
    Some(
        out.lines()
            .filter_map(|l| {
                let mut f = l.splitn(3, '\t');
                let (add, del, path) = (f.next()?.parse::<usize>().ok()?, f.next()?.parse::<usize>().ok()?, f.next()?);
                Some((renamed_to(path), (add, del)))
            })
            .collect(),
    )
}

/// The new path of a numstat rename: `a => b`, or `src/{a => b}/c.ts`.
pub(crate) fn renamed_to(path: &str) -> String {
    match (path.find('{'), path.find(" => "), path.find('}')) {
        (Some(open), Some(arrow), Some(close)) if open < arrow && arrow < close => format!("{}{}{}", &path[..open], &path[arrow + 4..close], &path[close + 1..]).replace("//", "/"),
        (_, Some(arrow), _) => path[arrow + 4..].to_string(),
        _ => path.to_string(),
    }
}

pub fn compare_key(base: &str, other: &str) -> String {
    format!("{base}...{other}")
}

fn pr_heading() -> Div {
    div().text_size(theme::text_xl()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child("Open a pull request")
}

fn meta_row(label: &str, value: impl IntoElement) -> Div {
    div()
        .flex()
        .gap(px(12.))
        .child(div().w(px(72.)).flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(label.to_string()))
        .child(div().min_w_0().text_size(theme::text_md()).text_color(theme::fg()).child(value))
}

impl Focusable for CommitView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What a commit's signature came to (git's %G?), and whether it's good.
fn signature_text(s: char) -> (&'static str, bool) {
    match s {
        'G' => ("Signed, verified", true),
        'U' => ("Signed, by a key you haven't marked as trusted", true),
        'B' => ("Bad signature", false),
        'X' | 'Y' => ("Signed, but the signature or key has expired", false),
        'R' => ("Signed with a revoked key", false),
        _ => ("Signed (can't check it here: is gpg or ssh signing set up?)", false),
    }
}

impl CommitView {
    /// A commit's subject, who, when, hash and message, above its files and changes.
    fn commit_head(&self, d: &git::CommitDetails, byline: Stateful<Div>, refs: Div, parents: Div, cx: &mut Context<Self>) -> Div {
        let sha = d.sha.clone();
        let chip = div()
            .id("sha")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .font_family(theme::mono_font())
            .text_color(theme::fg_dim())
            .tooltip(ui::tooltip("Copy the commit's hash (Y)"))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(sha.clone()));
                cx.emit(Request::Message("Commit hash copied".into()));
            }))
            .child(d.sha[..d.sha.len().min(10)].to_string())
            .child(ui::small_icon("copy", theme::fg_muted()).size(px(12.)));
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .py(px(6.))
            .child(div().text_size(theme::text_xl()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(d.subject().to_string()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(byline)
                    .child(chip)
                    .child(ui::icon_button("commit-link", "link").debug_selector(|| "commit-link".into()).tooltip(ui::tooltip("Copy the link to it on GitHub")).on_click(cx.listener(|v, _, _, cx| match git::gh::link(&v.root, git::gh::Spot::Commit(&v.sha)) {
                        Ok(url) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(url));
                            cx.emit(Request::Message("Copied the link".into()));
                        }
                        Err(e) => cx.emit(Request::Error(e.to_string())),
                    })))
                    .when(!d.parents.is_empty(), |el| el.child(div().flex().items_center().gap(px(4.)).text_color(theme::fg_muted()).child(if d.parents.len() == 1 { "parent" } else { "parents" }).child(parents)))
                    .when(d.committer != d.author, |el| el.child(div().text_color(theme::fg_muted()).child(format!("committed by {}", d.committer))))
                    .when(d.signature != 'N', |el| {
                        let (text, good) = signature_text(d.signature);
                        el.child(div().id("commit-signature").debug_selector(|| "commit-signature".into()).text_size(theme::text_sm()).text_color(if good { theme::success() } else { theme::warning() }).child(text))
                    })
                    .child(refs),
            )
            .when(!d.body().is_empty(), |el| {
                el.child(
                    div()
                        .id("commit-body")
                        .max_h(px(120.))
                        .overflow_y_scrollbar()
                        .text_size(theme::text_md())
                        .text_color(theme::fg())
                        .children(d.body().lines().map(|l| div().min_h(px(18.)).child(l.to_string()))),
                )
            })
    }
}

impl Render for CommitView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus) {
            window.focus(&self.focus, cx);
        }
        let focused = self.focus.is_focused(window);
        let root = div()
            .key_context(if self.typing(window, cx) { "CommitView ListPanel typing" } else { "CommitView ListPanel" })
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::prev))
            .on_action(cx.listener(Self::open_selected))
            // Not from inside the diff: its ← and → aren't the list's.
            .when(focused, |d| d.on_action(cx.listener(Self::expand)).on_action(cx.listener(Self::collapse)))
            .on_action(cx.listener(|v, _: &Preview, w, cx| v.open_selected(&OpenSelected, w, cx)))
            .on_action(cx.listener(Self::copy_sha))
            .on_action(cx.listener(Self::toggle_reviewed))
            // (track_focus takes the keyboard on a press, unless something inside took it: the
            // diff's ⌘C and keys are its own.)
            .size_full()
            .bg(theme::bg_editor())
            .when_some(self.menu.as_ref(), |d, m| d.child(ui::pop_menu(m, |v: &mut Self| &mut v.menu, window, cx)));

        let Some(d) = self.details.as_ref().filter(|_| self.error.is_none()) else {
            let msg = self.error.clone().unwrap_or_else(|| "Loading…".into());
            return root.child(
                div()
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .text_size(theme::text_md())
                    .when(self.create.is_some(), |el| el.child(pr_heading()))
                    .when(self.compare.is_some(), |el| el.child(self.render_compare_bar(cx).into_any_element()))
                    .children(self.render_pr_form(window, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_color(theme::fg_muted())
                            .child(ui::small_icon(if self.error.is_some() { "warning" } else { "refresh" }, theme::fg_muted()))
                            .child(msg),
                    ),
            );
        };

        let sha = d.sha.clone();
        let refs = div().flex().gap(px(8.)).children(ui::ref_labels(&d.refs).into_iter().map(|(r, cloud, _)| ui::ref_chip(r, cloud, 18.)));

        let parents = div().flex().gap(px(8.)).children(d.parents.iter().map(|p| {
            let p2 = p.clone();
            ui::link(SharedString::from(format!("parent-{p}")), p[..7].to_string())
                .font_family(theme::mono_font())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::OpenCommit(p2.clone()))))
        }));

        // Who and when, quiet under the subject; the address and exact date show on hover.
        let byline = div()
            .id("commit-byline")
            .text_size(theme::text_md())
            .text_color(theme::fg_dim())
            .tooltip(ui::tooltip_text(format!("{} <{}>\n{}", d.author, d.email, d.date)))
            .child(format!("{}, {}", d.author, util::relative_time(d.time)));
        let changed = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(format!("{} file{}", d.files.len(), if d.files.len() == 1 { "" } else { "s" }))
            .when_some(self.stat, |el, (add, del)| {
                el.child(div().text_size(theme::text_sm()).text_color(theme::success()).child(format!("+{add}"))).child(div().text_size(theme::text_sm()).text_color(theme::danger()).child(format!("−{del}")))
            });
        let compare_bar = self.compare.is_some().then(|| self.render_compare_bar(cx).into_any_element());
        let form = self.render_pr_form(window, cx);
        let heading = self.create.is_some().then(pr_heading);
        let tree = AS_TREE.load(Ordering::Relaxed);
        let compact = self.compact;
        if self.split() {
            let rows = self.rows();
            let n = d.files.len();
            let done = d.files.iter().filter(|f| self.reviewed.contains(&f.path)).count();
            let header = div()
                .flex_none()
                .px(px(16.))
                .py(px(6.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(heading)
                .children(compare_bar)
                .children(form)
                .when(self.compare.is_none(), |el| el.child(self.commit_head(d, byline, refs, parents, cx)));
            let list_head = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(theme::h_bar())
                .px(px(10.))
                .border_b_1()
                .border_color(theme::border())
                .child(div().text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_dim()).child(format!("{n} file{}", if n == 1 { "" } else { "s" })))
                .when(self.compare.is_none(), |el| el.when_some(self.stat, |el, (add, del)| el.child(div().text_size(theme::text_sm()).text_color(theme::success()).child(format!("+{add}"))).child(div().text_size(theme::text_sm()).text_color(theme::danger()).child(format!("−{del}")))))
                .child(ui::count(format!("{done} of {n} reviewed")).debug_selector(|| "compare-progress".into()))
                .child(div().flex_1())
                .when(tree, |d| {
                    let all = self.folder_keys();
                    let folded = !all.is_empty() && all.iter().all(|k| self.collapsed.contains(k));
                    d.child(
                        ui::icon_button("compare-fold-all", if folded { "chevron-right" } else { "chevron-down" })
                            .debug_selector(|| "compare-fold-all".into())
                            .tooltip(ui::tooltip(if folded { "Expand all folders" } else { "Collapse all folders" }))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.collapsed = if folded { HashSet::new() } else { v.folder_keys() };
                                cx.notify();
                            })),
                    )
                })
                .child(
                    ui::icon_button("files-as-tree", if tree { "list-flat" } else { "list-tree" })
                        .debug_selector(|| "files-as-tree".into())
                        .tooltip(ui::tooltip(if tree { "View as list" } else { "View as tree" }))
                        .on_click(cx.listener(|_, _, _, cx| {
                            AS_TREE.fetch_xor(true, Ordering::Relaxed);
                            cx.notify();
                        })),
                );
            let left = div()
                .id("compare-files")
                .debug_selector(|| "compare-files".into())
                .flex()
                .flex_col()
                .flex_none()
                .w(px(self.tree_w))
                .h_full()
                .child(list_head)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_col()
                        .gap(px(4.))
                        .px(px(8.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .child(ui::field(self.search.clone(), self.search.read(cx).focus_handle(cx).is_focused(window)).debug_selector(|| "compare-search".into()).gap(px(6.)))
                        .children(self.found.as_ref().map(|f| {
                            let lines: usize = f.values().sum();
                            let text = match f.len() {
                                0 if self._search_task.is_some() => "Searching…".to_string(),
                                0 => "Nothing changed here matches".to_string(),
                                n => format!("{n} file{}, {lines} changed line{}", if n == 1 { "" } else { "s" }, if lines == 1 { "" } else { "s" }),
                            };
                            div().debug_selector(|| "compare-found".into()).px(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(text)
                        })),
                )
                .child(
                    crate::ui::scrolled(uniform_list(
                        "compare-file-list",
                        rows.len(),
                        cx.processor(move |v, range: std::ops::Range<usize>, window, cx| {
                            let focused = v.focus.is_focused(window);
                            let rows = v.rows();
                            range.filter_map(|ix| Some(v.render_row(ix, rows.get(ix)?.clone(), focused, cx))).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.list_scroll)
                    .flex_1()
                    .min_h_0()
                    .px(px(4.))
                    .py(px(4.)), &self.list_scroll),
                );
            let edge = ui::splitter("compare-edge", true, self.dragging_tree)
                .on_mouse_down(MouseButton::Left, cx.listener(|v, _, _, cx| {
                    v.dragging_tree = true;
                    cx.stop_propagation();
                }));
            let diff: AnyElement = match &self.diff {
                Some(dv) => dv.clone().into_any_element(),
                None => ui::empty_state("files", "Pick a file", "Its diff shows here. ↓ and ↑ step through the files, V checks one off, Enter opens it in a tab.").into_any_element(),
            };
            let cell = self.split_bounds.clone();
            return root.flex().flex_col().child(header).child(
                div()
                    .id("compare-split")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .flex()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(left)
                    .child(edge)
                    .child(div().flex_1().min_w_0().h_full().child(diff))
                    .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
                        if !v.dragging_tree {
                            return;
                        }
                        if !ev.dragging() {
                            v.dragging_tree = false;
                            return;
                        }
                        let b = v.split_bounds.get();
                        let w = f32::from(ev.position.x - b.left()) / crate::ui::scale();
                        v.tree_w = w.clamp(180., (f32::from(b.size.width) / crate::ui::scale() - 300.).max(180.));
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| v.dragging_tree = false)),
            );
        }

        root.child(
            div()
                .id("commit-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll).child(crate::ui::scrollbar(&self.scroll))
                .p(px(if compact { 12. } else { 24. }))
                .flex()
                .flex_col()
                .gap(px(if compact { 8. } else { 16. }))
                .when(self.compare.is_none(), |el| el.child(div().text_size(theme::text_xl()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(d.subject().to_string())).child(byline).child(refs))
                .when(self.compare.is_none(), |el| el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(meta_row(
                            "Commit",
                            div()
                                .id("sha")
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .font_family(theme::mono_font())
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(sha.clone()));
                                    cx.emit(Request::Message("Commit hash copied".into()));
                                }))
                                .child(d.sha.clone())
                                .child(ui::small_icon("copy", theme::fg_muted())),
                        ))
                        .when(!d.parents.is_empty(), |el| el.child(meta_row(if d.parents.len() == 1 { "Parent" } else { "Parents" }, parents)))
                        .child(meta_row("Changed", changed))
                        .when(d.committer != d.author, |el| el.child(meta_row("Committer", div().child(d.committer.clone()))))
                        .when(d.signature != 'N', |el| {
                            let (text, good) = signature_text(d.signature);
                            el.child(meta_row("Signature", div().id("commit-signature").debug_selector(|| "commit-signature".into()).text_color(if good { theme::success() } else { theme::warning() }).child(text)))
                        })
                ))
                .when(!d.body().is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(theme::text_lg())
                            .text_color(theme::fg())
                            .children(d.body().lines().map(|l| div().min_h(px(18.)).child(l.to_string()))),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(theme::border())
                        .child(div().text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_dim()).child("Changed files"))
                        .child(ui::count(d.files.len().to_string()))
                        .child(div().text_color(theme::fg_muted()).text_size(theme::text_sm()).child({
                            let d: Vec<char> = crate::keybindings::direction_letters().chars().collect();
                            let (down, up) = (d.get(1).copied().unwrap_or('k'), d.get(2).copied().unwrap_or('i'));
                            format!("{down}/{up} or ↓/↑ to move · enter for diff · y copies hash")
                        }))
                        .child(div().flex_1())
                        .child(
                            ui::button("commit-open-page", "Review", None, ui::Btn::Ghost)
                                .debug_selector(|| "commit-open-page".into())
                                .h(theme::row_h())
                                .tooltip(ui::tooltip("Open the commit in a tab: its files on the left, their changes on the right (Enter on the commit)"))
                                .on_click(cx.listener(|v, _, _, cx| cx.emit(Request::OpenCommit(v.sha.clone())))),
                        )
                        .child(
                            ui::icon_button("files-as-tree", if tree { "list-flat" } else { "list-tree" })
                                .debug_selector(|| "files-as-tree".into())
                                .tooltip(ui::tooltip(if tree { "View as list" } else { "View as tree" }))
                                .on_click(cx.listener(|_, _, _, cx| {
                                    AS_TREE.fetch_xor(true, Ordering::Relaxed);
                                    cx.notify();
                                })),
                        ),
                )
                .child(div().flex().flex_col().children(self.rows().into_iter().enumerate().map(|(ix, row)| self.render_row(ix, row, focused, cx)).collect::<Vec<_>>())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{FileRow, file_rows};
    use crate::git::{Change, FileStatus};
    use std::collections::HashSet;

    #[test]
    fn renamed_files_are_counted_under_their_new_path() {
        assert_eq!(super::renamed_to("src/{old => new}/a.ts"), "src/new/a.ts");
        assert_eq!(super::renamed_to("src/{ => lib}/a.ts"), "src/lib/a.ts");
        assert_eq!(super::renamed_to("a.txt => b.txt"), "b.txt");
        assert_eq!(super::renamed_to("plain/path.rs"), "plain/path.rs");
    }

    #[test]
    fn changed_lines_by_file() {
        let patch = "diff --git a/my file.txt b/my file.txt\n--- a/my file.txt\t\n+++ b/my file.txt\t\n@@ -1 +1 @@\n-Old\n+++ not a header\n\
            diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-Bye\n";
        let lines = super::changed_lines(patch);
        assert_eq!(lines["my file.txt"], "old\n++ not a header\n");
        assert_eq!(lines["gone.rs"], "bye\n");
    }

    #[test]
    fn a_search_keeps_the_folders_of_what_it_found() {
        let files: Vec<Change> =
            ["a/b/x.ts", "a/c/y.ts", "d/z.ts", "top.ts"].iter().map(|p| Change { path: p.to_string(), orig_path: None, status: FileStatus::Modified }).collect();
        let rows = super::found_rows(file_rows(&files, true, &HashSet::new()), |ix| ix == 1 || ix == 3);
        let names: Vec<String> = rows.into_iter().map(|r| match r { FileRow::Folder { key, .. } => key, FileRow::File { ix, .. } => files[ix].path.clone() }).collect();
        assert_eq!(names, ["a", "a/c", "a/c/y.ts", "top.ts"]);
    }

    #[test]
    fn files_as_a_tree_folders_first_and_foldable() {
        let files: Vec<Change> = [".env.example", ".github/workflows/eas-build.yml", ".github/workflows/release.yml", "src/app/a.ts", "src/b.ts", "README.md"]
            .iter()
            .map(|p| Change { path: p.to_string(), orig_path: None, status: FileStatus::Modified })
            .collect();
        let label = |rows: Vec<FileRow>| -> Vec<String> {
            rows.into_iter()
                .map(|r| match r {
                    FileRow::Folder { label, depth, .. } => format!("{}{label}/", "  ".repeat(depth)),
                    FileRow::File { ix, depth } => format!("{}{}", "  ".repeat(depth), crate::ui::file_name(&files[ix].path)),
                })
                .collect()
        };
        assert_eq!(label(file_rows(&files, false, &HashSet::new())).len(), 6, "list: as they are");
        assert_eq!(
            label(file_rows(&files, true, &HashSet::new())),
            [".github / workflows/", "  eas-build.yml", "  release.yml", "src/", "  app/", "    a.ts", "  b.ts", ".env.example", "README.md"]
        );
        let folded = HashSet::from(["src".to_string()]);
        assert_eq!(label(file_rows(&files, true, &folded)), [".github / workflows/", "  eas-build.yml", "  release.yml", "src/", ".env.example", "README.md"]);
    }
}
