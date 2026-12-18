//! Commit details: hash, author, message and the files it changed.

use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::git::{self, CommitDetails, FileStatus, Rev};
use crate::request::{Back, DiffSpec, Request};
use crate::{theme, ui, util};
use gpui::prelude::*;
use gpui::*;
// Sizes follow the interface zoom.
use crate::ui::px;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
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

actions!(commit_view, [Next, Prev, OpenSelected, CopySha]);

pub fn bind_keys() {
    // Not while typing a pull request's title or description: o and y are letters there.
    let c = Some("CommitView && !typing");
    crate::keybindings::collect([
        crate::keybindings::kb("{down}", Next, c),
        crate::keybindings::kb("down", Next, c),
        crate::keybindings::kb("{up}", Prev, c),
        crate::keybindings::kb("up", Prev, c),
        crate::keybindings::kb("enter", OpenSelected, c),
        crate::keybindings::kb("o", OpenSelected, c),
        crate::keybindings::kb("y", CopySha, c),
        crate::keybindings::kb("cmd-c", CopySha, c),
    ]);
}

pub struct CommitView {
    focus: FocusHandle,
    root: PathBuf,
    pub sha: String,
    details: Option<CommitDetails>,
    error: Option<String>,
    selected: usize,
    scroll: ScrollHandle,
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
    /// Collapsed folders of the tree view.
    collapsed: HashSet<String>,
    /// Shown beside the history in the Git tab: a smaller title and less padding.
    pub compact: bool,
    /// Opening a pull request from the compared branch into the base.
    pub create: Option<PrForm>,
    _task: Task<()>,
}

/// The new pull request's form, above the files it would change.
pub struct PrForm {
    title: Entity<Editor>,
    body: Entity<Editor>,
    /// The description as it will read, beside it while it's typed.
    preview: Entity<crate::md_preview::MdPreview>,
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
        let load = cx.background_executor().spawn(async move { git::commit_details(&r, &s) });
        let task = cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |view, cx| {
                match result {
                    Ok(d) => view.details = Some(d),
                    Err(e) => view.error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        });
        Self::with(root, sha, None, task, cx)
    }

    fn with(root: PathBuf, sha: String, compare: Option<(String, String)>, task: Task<()>, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            root,
            sha,
            details: None,
            error: None,
            selected: 0,
            scroll: ScrollHandle::new(),
            compare,
            ahead_behind: None,
            branches: Vec::new(),
            pr_branches: Vec::new(),
            pushing: None,
            picker: None,
            collapsed: HashSet::new(),
            compact: false,
            create: None,
            _task: task,
        }
    }

    /// A pull request from `head` into `base`, to fill in and open.
    pub fn new_pr(root: PathBuf, base: String, head: String, cx: &mut Context<Self>) -> Self {
        let mut view = Self::with(root, String::new(), None, Task::ready(()), cx);
        let title = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.placeholder = "Title".into();
            e.ui_size = Some(13.);
            e
        });
        let body = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::MultiLine, cx);
            e.placeholder = "Description (Markdown)".into();
            e.ui_size = Some(12.);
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
        let subs = vec![cx.subscribe(&title, changed), cx.subscribe(&body, changed)];
        let preview = {
            let (body, root) = (body.clone(), view.root.clone());
            cx.new(|cx| crate::md_preview::MdPreview::new(body, root, 320., "pr-new-body", cx))
        };
        view.create = Some(PrForm { title, body, preview, draft: false, busy: false, error: None, existing: None, suggested: Default::default(), _subs: subs, _task: None });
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
        f.busy = true;
        f.error = None;
        let root = self.root.clone();
        let task = cx.background_executor().spawn(async move { git::gh::create(&root, &base, &head, &title, &body, draft, &[]) });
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
    fn render_pr_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.create.as_ref()?;
        let (_, head) = self.compare.clone().unwrap_or_default();
        if let Some(n) = f.existing {
            let root = self.root.clone();
            return Some(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(div().text_color(theme::fg_dim()).child(format!("{head} already has an open pull request, #{n}.")))
                    .child(
                        div()
                            .id("pr-new-existing")
                            .debug_selector(|| "pr-new-existing".into())
                            .flex()
                            .items_center()
                            .h(px(26.))
                            .px(px(12.))
                            .rounded(px(4.))
                            .bg(theme::accent())
                            .text_color(theme::on(theme::accent()))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::accent_hover()))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::OpenPr(root.clone(), n))))
                            .child(format!("Open #{n}")),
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
        let field = |child: Entity<Editor>, sel: &'static str| {
            div()
                .debug_selector(move || sel.into())
                .p(px(6.))
                .rounded(px(4.))
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_input())
                .child(child)
        };
        let draft = f.draft;
        let label = if f.busy { "Opening…" } else if draft { "Create draft pull request" } else { "Create pull request" };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .max_w(px(900.))
                // Clicks in the form stay in its boxes (the page would take the keyboard).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(field(f.title.clone(), "pr-new-title"))
                .child(f.preview.clone())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(10.))
                        .child(
                            div()
                                .id("pr-new-draft")
                                .debug_selector(|| "pr-new-draft".into())
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .cursor_pointer()
                                .text_color(theme::fg_dim())
                                .on_click(cx.listener(|v, _, _, cx| {
                                    if let Some(f) = &mut v.create {
                                        f.draft = !f.draft;
                                    }
                                    cx.notify();
                                }))
                                .child(div().size(px(14.)).flex().items_center().justify_center().rounded(px(3.)).border_1().border_color(theme::border_input()).when(draft, |d| d.bg(theme::accent()).text_color(theme::on(theme::accent())).child("✓")))
                                .child("Draft"),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .id("pr-new-create")
                                .debug_selector(|| "pr-new-create".into())
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .h(px(28.))
                                .px(px(14.))
                                .rounded(px(4.))
                                .bg(theme::accent())
                                .text_color(theme::on(theme::accent()))
                                .when(!ok, |d| d.opacity(0.5))
                                .when(ok, |d| d.cursor_pointer().hover(|s| s.bg(theme::accent_hover())))
                                .tooltip(ui::tooltip("Pushes the branch, then opens the pull request on GitHub (⌘Enter)"))
                                .on_click(cx.listener(|v, _, _, cx| v.submit_pr(cx)))
                                .child(ui::small_icon("pull-request", theme::on(theme::accent())))
                                .child(label),
                        ),
                )
                .children(blocked.filter(|_| !f.busy).map(|b| div().text_size(px(11.5)).text_color(theme::fg_muted()).child(b)))
                .children(f.error.clone().map(|e| div().debug_selector(|| "pr-new-error".into()).text_size(px(11.5)).text_color(theme::git_deleted()).child(e)))
                .into_any_element(),
        )
    }

    /// The form's title and description as typed.
    #[cfg(test)]
    pub fn form_text(&self, cx: &App) -> Option<(String, String)> {
        self.create.as_ref().map(|f| (f.title.read(cx).text(), f.body.read(cx).text()))
    }

    fn typing(&self, window: &Window, cx: &App) -> bool {
        self.create.as_ref().is_some_and(|f| [&f.title, &f.body].into_iter().any(|e| e.read(cx).focus_handle(cx).contains_focused(window, cx)))
    }

    /// What `other` changed since it split from `base` (like comparing branches on GitHub).
    pub fn new_compare(root: PathBuf, base: String, other: String, cx: &mut Context<Self>) -> Self {
        let mut view = Self::with(root, String::new(), None, Task::ready(()), cx);
        view.set_compare(base, other, cx);
        view
    }

    /// Compares another pair of branches in this page.
    pub fn set_compare(&mut self, base: String, other: String, cx: &mut Context<Self>) {
        self.sha = compare_key(&base, &other);
        self.compare = Some((base.clone(), other.clone()));
        self.picker = None;
        self.error = None;
        self.selected = 0;
        let r = self.root.clone();
        let pr = self.create.is_some();
        let load = cx.background_executor().spawn(async move {
            // A pull request: the base as origin has it, the branch as it is here.
            let (b, o) = if pr { git::gh::pr_refs(&r, &base, &other) } else { (base.clone(), other.clone()) };
            let result = if other.is_empty() { None } else { Some(git::compare(&r, &b, &o)) };
            (result, git::branches(&r), if pr { git::gh::pr_branches(&r) } else { Vec::new() })
        });
        self._task = cx.spawn(async move |this, cx| {
            let (result, branches, pr_branches) = load.await;
            this.update(cx, |view, cx| {
                view.branches = branches;
                view.pr_branches = pr_branches;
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

    pub fn title(&self) -> String {
        if let (Some(_), Some((_, b))) = (&self.create, &self.compare) {
            return if b.is_empty() { "New pull request".into() } else { format!("New pull request: {b}") };
        }
        if let Some((a, b)) = &self.compare {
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

    fn open(&self, ix: usize, preview: bool, cx: &mut Context<Self>) {
        let Some(d) = &self.details else { return };
        let Some(file) = d.files.get(ix) else { return };
        let left = match (d.parents.first(), file.status) {
            (_, FileStatus::Added) | (None, _) => Rev::Empty,
            (Some(p), _) => Rev::Commit(p.clone()),
        };
        let right = if file.status == FileStatus::Deleted { Rev::Empty } else { Rev::Commit(d.sha.clone()) };
        cx.emit(Request::OpenDiff {
            spec: DiffSpec {
                path: file.path.clone(),
                old_path: file.orig_path.clone(),
                left,
                right,
                back: Some(match &self.compare {
                    Some((base, other)) => Back::Compare(base.clone(), other.clone()),
                    None => Back::Commit(d.sha.clone()),
                }),
            },
            preview,
        });
    }

    fn rows(&self) -> Vec<FileRow> {
        self.details.as_ref().map(|d| file_rows(&d.files, AS_TREE.load(Ordering::Relaxed), &self.collapsed)).unwrap_or_default()
    }

    /// Moves through the files in the order they're shown (folded ones skipped).
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let shown: Vec<usize> = self.rows().into_iter().filter_map(|r| if let FileRow::File { ix, .. } = r { Some(ix) } else { None }).collect();
        if shown.is_empty() {
            return;
        }
        let at = shown.iter().position(|ix| *ix == self.selected).unwrap_or(0) as isize;
        self.selected = shown[(at + by).clamp(0, shown.len() as isize - 1) as usize];
        cx.notify();
    }

    fn next(&mut self, _: &Next, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, cx);
    }
    fn prev(&mut self, _: &Prev, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    fn open_selected(&mut self, _: &OpenSelected, _: &mut Window, cx: &mut Context<Self>) {
        self.open(self.selected, true, cx);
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
            let text = match (ahead, behind) {
                (0, 0) => format!("{other} and {base} point at the same history"),
                (a, 0) => format!("{other} is {} ahead of {base}", commits(a)),
                (0, b) => format!("{other} is {} behind {base}", commits(b)),
                (a, b) => format!("{other} is {} ahead and {} behind {base}", commits(a), commits(b)),
            };
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().text_color(theme::git_added()).child(format!("↑{ahead}")))
                .child(div().text_color(theme::git_deleted()).child(format!("↓{behind}")))
                .child(div().text_color(theme::fg_dim()).child(text))
        });
        let (b1, b2) = (base.clone(), other.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(div().text_color(theme::fg_muted()).child("base"))
                    .child(self.branch_chip(true, &base, cx))
                    .child(div().text_color(theme::fg_muted()).child("←"))
                    .child(div().text_color(theme::fg_muted()).child("compare"))
                    .child(self.branch_chip(false, &other, cx))
                    .child(
                        div()
                            .id("compare-swap")
                            .debug_selector(|| "compare-swap".into())
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .px(px(8.))
                            .h(px(24.))
                            .rounded(px(4.))
                            .text_color(theme::accent())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .tooltip(ui::tooltip("Swap base and compare"))
                            .on_click(cx.listener(move |v, _, _, cx| v.set_compare(b2.clone(), b1.clone(), cx)))
                            .child("⇄ Swap"),
                    ),
            )
            .children(counts)
            .children(self.render_unpushed(cx))
    }

    fn branch_chip(&self, base_side: bool, name: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.picker == Some(base_side);
        let id = if base_side { "compare-base" } else { "compare-other" };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .h(px(24.))
                    .rounded(px(4.))
                    .bg(theme::bg_input())
                    .border_1()
                    .border_color(if open { theme::focus_border() } else { theme::border_input() })
                    .font_family(theme::MONO_FONT)
                    .text_color(theme::fg_bright())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.picker = if open { None } else { Some(base_side) };
                        cx.notify();
                    }))
                    .child(ui::small_icon("git", theme::fg_dim()))
                    .child(if name.is_empty() { "choose a branch".to_string() } else { name.to_string() })
                    .child(ui::small_icon("chevron-down", theme::fg_dim())),
            )
            .when(open, |d| d.child(deferred(anchored().snap_to_window().child(self.render_picker(base_side, cx))).with_priority(2)))
    }

    fn render_picker(&self, base_side: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (base, other) = self.compare.clone().unwrap_or_default();
        let current = if base_side { &base } else { &other };
        div()
            .id("compare-picker")
            .occlude()
            .mt(px(4.))
            .min_w(px(220.))
            .max_h(px(360.))
            .py(px(4.))
            .bg(theme::bg_popup())
            .border_1()
            .border_color(theme::border_input())
            .rounded(px(6.))
            .shadow_lg()
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.picker = None;
                cx.notify();
            }))
            .when(self.create.is_some(), |d| {
                // A pull request goes between branches on origin: the base is one, the branch
                // compared one (or one only here, pushed on Create); never both the same.
                let skip = if base_side { other.clone() } else { base.clone() };
                d.children(self.pr_branches.iter().filter(|b| b.name != skip && (b.on_remote || !base_side)).enumerate().map(|(ix, b)| {
                    let active = &b.name == current;
                    let pick = b.name.clone();
                    let (base, other) = (base.clone(), other.clone());
                    let note = if !b.on_remote {
                        Some("not on GitHub yet".to_string())
                    } else if b.unpushed > 0 {
                        Some(format!("{} {} behind", b.unpushed, if b.unpushed == 1 { "commit" } else { "commits" }))
                    } else {
                        None
                    };
                    let name = b.name.clone();
                    div()
                        .id(("pr-branch", ix))
                        .debug_selector(move || format!("compare-branch-{name}"))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .py(px(4.))
                        .px(px(8.))
                        .mx(px(4.))
                        .rounded(px(3.))
                        .cursor_pointer()
                        .when(active, |d| d.bg(theme::selected()))
                        .hover(|s| s.bg(theme::selected_focused()))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if base_side {
                                v.set_compare(pick.clone(), other.clone(), cx);
                            } else {
                                v.set_compare(base.clone(), pick.clone(), cx);
                            }
                        }))
                        .child(div().w(px(10.)).text_color(theme::frame_focused()).child(if active { "●" } else { "" }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(div().font_family(theme::MONO_FONT).child(b.name.clone()))
                                .children(note.map(|n| div().text_size(px(10.5)).text_color(theme::git_modified()).child(n))),
                        )
                }))
            })
            .when(self.create.is_none(), |d| d.children(self.branches.iter().enumerate().map(|(ix, b)| {
                let active = b == current;
                let pick = b.clone();
                let (base, other) = (base.clone(), other.clone());
                div()
                    .id(("compare-branch", ix))
                    .debug_selector({
                        let b = b.clone();
                        move || format!("compare-branch-{b}")
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(24.))
                    .px(px(8.))
                    .mx(px(4.))
                    .rounded(px(3.))
                    .font_family(theme::MONO_FONT)
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme::selected()))
                    .hover(|s| s.bg(theme::selected_focused()))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if base_side {
                            v.set_compare(pick.clone(), other.clone(), cx);
                        } else {
                            v.set_compare(base.clone(), pick.clone(), cx);
                        }
                    }))
                    .child(div().w(px(10.)).text_color(theme::frame_focused()).child(if active { "●" } else { "" }))
                    .child(b.clone())
            })))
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
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(theme::git_modified().opacity(0.5))
                    .bg(theme::git_modified().opacity(0.08))
                    .child(ui::small_icon("arrow-up", theme::git_modified()))
                    .child(div().flex_1().text_color(theme::fg()).child(text))
                    .child(
                        div()
                            .id(SharedString::from(sel.clone()))
                            .debug_selector(move || sel)
                            .flex_none()
                            .px(px(10.))
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(theme::border_input())
                            .when(pushing, |d| d.opacity(0.6))
                            .when(!pushing, |d| d.cursor_pointer().hover(|s| s.bg(theme::hover())).on_click(cx.listener(move |v, _, _, cx| v.push_branch(name.clone(), cx))))
                            .child(if pushing { "Pushing…" } else { "Push" }),
                    )
                    .into_any_element()
            })
            .collect();
        (!rows.is_empty()).then(|| div().flex().flex_col().gap(px(6.)).children(rows).into_any_element())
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

/// The tab key of a comparison (the same pair opens the same tab).
pub fn compare_key(base: &str, other: &str) -> String {
    format!("{base}...{other}")
}

fn pr_heading() -> Div {
    div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child("Open a pull request")
}

fn meta_row(label: &str, value: impl IntoElement) -> Div {
    div()
        .flex()
        .gap(px(12.))
        .child(div().w(px(72.)).flex_none().text_color(theme::fg_muted()).child(label.to_string()))
        .child(value)
}

impl Focusable for CommitView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CommitView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let root = div()
            .key_context(if self.typing(window, cx) { "CommitView typing" } else { "CommitView" })
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::prev))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::copy_sha))
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, w, cx| w.focus(&v.focus, cx)))
            .size_full()
            .bg(theme::bg_editor());

        let Some(d) = self.details.as_ref().filter(|_| self.error.is_none()) else {
            let msg = self.error.clone().unwrap_or_else(|| "Loading…".into());
            return root.child(
                div()
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .when(self.create.is_some(), |el| el.child(pr_heading()))
                    .when(self.compare.is_some(), |el| el.child(self.render_compare_bar(cx).into_any_element()))
                    .children(self.render_pr_form(cx))
                    .child(div().text_color(theme::fg_muted()).child(msg)),
            );
        };

        let sha = d.sha.clone();
        let refs = div().flex().gap(px(6.)).children(ui::ref_labels(&d.refs).into_iter().map(|(r, cloud, _)| ui::ref_chip(r, cloud, 18.)));

        let parents = div().flex().gap(px(8.)).children(d.parents.iter().map(|p| {
            let p2 = p.clone();
            div()
                .id(SharedString::from(format!("parent-{p}")))
                .font_family(theme::MONO_FONT)
                .text_color(theme::accent())
                .cursor_pointer()
                .hover(|s| s.underline())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::OpenCommit(p2.clone()))))
                .child(p[..7].to_string())
        }));

        let compare_bar = self.compare.is_some().then(|| self.render_compare_bar(cx).into_any_element());
        let form = self.render_pr_form(cx);
        let heading = self.create.is_some().then(pr_heading);
        let tree = AS_TREE.load(Ordering::Relaxed);
        let compact = self.compact;
        const INDENT: f32 = 12.;
        let files = self.rows().into_iter().enumerate().map(|(row_ix, row)| match row {
            FileRow::Folder { key, label, depth, open } => {
                let name = label.rsplit(" / ").next().unwrap_or(&label).to_string();
                div()
                    .id(("commit-folder", row_ix))
                    .debug_selector({
                        let key = key.clone();
                        move || format!("commit-folder-{key}")
                    })
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(24.))
                    .pl(px(8. + depth as f32 * INDENT))
                    .pr(px(8.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.collapsed.remove(&key) {
                            view.collapsed.insert(key.clone());
                        }
                        cx.notify();
                    }))
                    .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg()))
                    .child(ui::folder_icon(&name, open))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(label))
            }
            FileRow::File { ix, depth } => {
                let f = &d.files[ix];
                let name = ui::file_name(&f.path).to_string();
                let dir = ui::file_dir(&f.path).to_string();
                let selected = ix == self.selected;
                div()
                    .id(("commit-file", ix))
                    .debug_selector({
                        let name = name.clone();
                        move || format!("commit-file-{name}")
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(24.))
                    // In the tree, files line up under their folder's name (past its chevron).
                    .pl(px(8. + if tree { depth as f32 * INDENT + 18. } else { 0. }))
                    .pr(px(8.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(if focused { theme::selected_focused() } else { theme::selected() }))
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(move |view, ev: &ClickEvent, _, cx| {
                        view.selected = ix;
                        view.open(ix, ev.click_count() < 2, cx);
                        cx.notify();
                    }))
                    .when(!tree, |d| d.child(div().flex_none().w(px(14.)).text_center().text_size(px(11.)).font_family(theme::MONO_FONT).font_weight(FontWeight::SEMIBOLD).text_color(ui::status_color(f.status)).child(f.status.letter())))
                    .when(tree, |d| d.child(ui::file_icon(&name)))
                    .child(div().text_color(ui::status_color(f.status)).child(name))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(theme::fg_muted())
                            .text_size(px(11.))
                            .child(match (&f.orig_path, tree) {
                                (Some(old), _) => format!("{old} → {dir}"),
                                (None, true) => String::new(),
                                (None, false) => dir,
                            }),
                    )
                    .when(tree, |d| d.child(div().w(px(16.)).text_color(ui::status_color(f.status)).child(f.status.letter())))
            }
        });

        root.child(
            div()
                .id("commit-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .p(px(if compact { 14. } else { 24. }))
                .flex()
                .flex_col()
                .gap(px(if compact { 8. } else { 14. }))
                .when(self.compare.is_none(), |el| el.child(div().text_size(px(if compact { 15. } else { 20. })).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(d.subject().to_string())).child(refs))
                .when_some(self.compare.clone(), |el, (a, b)| {
                    let split = d.parents.first().map(|p| p[..p.len().min(7)].to_string()).unwrap_or_default();
                    el.children(heading).children(compare_bar).children(form).child(
                        div()
                            .text_color(theme::fg_muted())
                            .text_size(px(11.5))
                            .child(format!("Files below: what {b} changed since it split from {a} (at {split}).")),
                    )
                })
                .when(self.compare.is_none(), |el| el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(meta_row(
                            "Commit",
                            div()
                                .id("sha")
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .font_family(theme::MONO_FONT)
                                .cursor_pointer()
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(sha.clone()));
                                    cx.emit(Request::Message("Commit hash copied".into()));
                                }))
                                .child(d.sha.clone())
                                .child(ui::small_icon("copy", theme::fg_muted())),
                        ))
                        .child(meta_row("Author", div().child(format!("{} <{}>", d.author, d.email))))
                        .child(meta_row("Date", div().child(format!("{}  ({})", d.date, util::relative_time(d.time)))))
                        .when(d.committer != d.author, |el| el.child(meta_row("Committer", div().child(d.committer.clone()))))
                        .when(d.signature != 'N', |el| {
                            let (text, good) = match d.signature {
                                'G' => ("Signed, verified", true),
                                'U' => ("Signed, by a key you haven't marked as trusted", true),
                                'B' => ("Bad signature", false),
                                'X' | 'Y' => ("Signed, but the signature or key has expired", false),
                                'R' => ("Signed with a revoked key", false),
                                _ => ("Signed (can't check it here: is gpg or ssh signing set up?)", false),
                            };
                            el.child(meta_row("Signature", div().id("commit-signature").debug_selector(|| "commit-signature".into()).text_color(if good { theme::git_added() } else { theme::git_modified() }).child(text)))
                        })
                        .when(!d.parents.is_empty(), |el| el.child(meta_row("Parents", parents))),
                ))
                .when(!d.body().is_empty(), |el| {
                    el.child(
                        div()
                            .p(px(12.))
                            .rounded(px(4.))
                            .bg(theme::bg_side())
                            .font_family(theme::MONO_FONT)
                            .text_size(px(11.5))
                            .children(d.body().lines().map(|l| div().min_h(px(18.)).child(l.to_string()))),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pt(px(6.))
                        .border_t_1()
                        .border_color(theme::border())
                        .child(div().font_weight(FontWeight::BOLD).child(format!("{} file{} changed", d.files.len(), if d.files.len() == 1 { "" } else { "s" })))
                        .child(div().text_color(theme::fg_muted()).text_size(px(11.)).child({
                            let d: Vec<char> = crate::keybindings::direction_letters().chars().collect();
                            let (down, up) = (d.get(1).copied().unwrap_or('k'), d.get(2).copied().unwrap_or('i'));
                            format!("{down}/{up} or ↓/↑ to move · enter for diff · y copies hash")
                        }))
                        .child(div().flex_1())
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
                .child(div().flex().flex_col().children(files)),
        )
    }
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

/// The row the keyboard is on: the folder `at`, else file `file`. None: folded away, or neither.
pub(crate) fn row_of(rows: &[FileRow], at: Option<&str>, file: Option<usize>) -> Option<usize> {
    let folder = at.and_then(|k| rows.iter().position(|r| matches!(r, FileRow::Folder { key, .. } if key == k)));
    folder.or_else(|| rows.iter().position(|r| matches!(r, FileRow::File { ix, .. } if Some(*ix) == file)))
}

#[cfg(test)]
mod tests {
    use super::{FileRow, file_rows};
    use crate::git::{Change, FileStatus};
    use std::collections::HashSet;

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
