//! Comparing branches (or a branch with "my changes", the files as they are now): the pickers, how
//! far up the commits to look, and the changed files beside the diff of the one picked. A child of
//! `commit_view`.

use super::*;
use crate::diff_edit::DiffEditView;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

/// What only a comparison has.
pub struct Side {
    /// The picked file's diff, beside the files, and the files checked off.
    pub diff: Option<Entity<crate::diff_view::DiffView>>,
    pub reviewed: HashSet<String>,
    /// A commit's page turned into its files beside the diff.
    beside: bool,
    _stats: Option<Task<()>>,
    /// Or, comparing my changes with the uncommitted ones taken in, its diff to edit; and the
    /// ones left with edits not saved yet, back when their file is picked again.
    pub edit: Option<Entity<DiffEditView>>,
    unsaved: Vec<(Entity<DiffEditView>, Vec<Subscription>)>,
    edit_subs: Vec<Subscription>,
    /// It was typed in: it stays even once nothing in it differs any more.
    typed: bool,
    /// Lines added and removed, together and per file.
    stat: Option<(usize, usize)>,
    file_stats: HashMap<String, (usize, usize)>,
    list_scroll: UniformListScrollHandle,
    /// The open branch picker's search box, and its highlighted row.
    picker_input: Entity<Editor>,
    picker_at: usize,
    picker_scroll: ScrollHandle,
    /// The search over file names and changed lines, the changed lines by path (lower case, read
    /// at the first search), and the files found with how many lines match.
    search: Entity<Editor>,
    changed_lines: Option<HashMap<String, String>>,
    pub(super) found: Option<HashMap<usize, usize>>,
    _search_task: Option<Task<()>>,
    /// Take the keyboard back from a search box at the next draw.
    pub(super) refocus: bool,
    /// The compared branch's commits, newest first, and the newest one taken in: it and all
    /// below it are compared (None: everything; empty: nothing).
    commits: Vec<git::RangeCommit>,
    upto: Option<String>,
    commits_open: bool,
    /// The files' column (drag its edge), and the split's place for the drag.
    tree_w: f32,
    dragging_tree: bool,
    split_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The code size and the user's address, for the diff.
    pub font_size: f32,
    pub email: Option<String>,
    _diff_sub: Option<Subscription>,
    _ticks: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Side {
    pub(super) fn new(cx: &mut Context<CommitView>) -> Self {
        let input = |placeholder: &'static str, cx: &mut Context<CommitView>| {
            cx.new(|cx| {
                let mut e = Editor::new(EditorMode::SingleLine, cx);
                e.placeholder = placeholder.into();
                e.ui_size = Some(12.);
                e
            })
        };
        let picker_input = input("Find a branch, tag or commit", cx);
        let search = input("Search files and changes", cx);
        let subs = vec![
            cx.subscribe(&picker_input, |v, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Changed => v.picker_step(None, cx),
                EditorEvent::Up => v.picker_step(Some(-1), cx),
                EditorEvent::Down => v.picker_step(Some(1), cx),
                EditorEvent::Submit => {
                    if let Some(pick) = v.picker_rows(cx).get(v.side.picker_at).map(|r| r.0.clone()) {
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
                    v.side.search.update(cx, |e, cx| e.set_text("", cx));
                    v.run_search(cx);
                    v.side.refocus = true;
                }
                _ => {}
            }),
        ];
        Self {
            diff: None,
            reviewed: HashSet::new(),
            beside: false,
            _stats: None,
            edit: None,
            unsaved: Vec::new(),
            edit_subs: Vec::new(),
            typed: false,
            stat: None,
            file_stats: HashMap::new(),
            list_scroll: UniformListScrollHandle::new(),
            picker_input,
            picker_at: 0,
            picker_scroll: ScrollHandle::new(),
            search,
            changed_lines: None,
            found: None,
            _search_task: None,
            refocus: false,
            commits: Vec::new(),
            upto: None,
            commits_open: false,
            tree_w: 300.,
            dragging_tree: false,
            split_bounds: Default::default(),
            font_size: 12.,
            email: None,
            _diff_sub: None,
            _ticks: None,
            _subs: subs,
        }
    }

    pub(super) fn inputs(&self) -> [&Entity<Editor>; 2] {
        [&self.picker_input, &self.search]
    }
}

/// What a comparison is read into.
struct Read {
    /// How far apart the two are, and their files (only up to the picked commit); None: nothing
    /// picked to compare yet.
    result: Option<anyhow::Result<(git::Comparison, CommitDetails)>>,
    per_file: HashMap<String, (usize, usize)>,
    kept: HashSet<String>,
    commits: Vec<git::RangeCommit>,
    branches: Vec<String>,
    pr_branches: Vec<git::gh::PrBranch>,
}

static BASES: std::sync::Mutex<Option<HashMap<PathBuf, String>>> = std::sync::Mutex::new(None);

/// The branch picked last to compare a repository's work with, until the app quits.
fn remember_base(root: &Path, base: &str) {
    BASES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(root.to_path_buf(), base.to_string());
}

/// What my changes are compared with: the branch picked last here, else the default branch, as it
/// is on the remote when it's there.
pub fn base_for_work(root: &Path) -> String {
    let exists = |b: &str| git::run(root, &["rev-parse", "--verify", "-q", &format!("{b}^{{commit}}")]).is_ok();
    if let Some(b) = BASES.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(root)).filter(|b| exists(b)) {
        return b.clone();
    }
    let main = git::gh::default_branch(root);
    [format!("origin/{main}"), main].into_iter().find(|b| exists(b)).unwrap_or_else(|| "HEAD".into())
}

impl CommitView {
    /// The files beside the diff of the one picked.
    pub(super) fn split(&self) -> bool {
        self.compare.is_some() && self.create.is_none() || self.side.beside
    }

    /// A commit's file: the page turns into its files beside the diff.
    pub(super) fn show_beside(&mut self, ix: usize, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.side.beside, true) && self.side.file_stats.is_empty()
            && let Some(d) = self.details.clone()
        {
            let root = self.root.clone();
            let read = cx.background_executor().spawn(async move { file_lines_changed(&root, &d) });
            self.side._stats = Some(cx.spawn(async move |this, cx| {
                let stats = read.await.unwrap_or_default();
                this.update(cx, |v, cx| {
                    v.side.file_stats = stats;
                    cx.notify();
                })
                .ok();
            }));
        }
        self.selected = ix;
        self.show(ix, cx);
        self.keep_in_view();
    }

    /// Over a commit's files and diff: which commit, and the way back to its details.
    fn render_commit_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (sha, subject, who) = self.details.as_ref().map(|d| (d.sha[..d.sha.len().min(7)].to_string(), d.subject().to_string(), d.author.clone())).unwrap_or_default();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .child(
                ui::button("commit-details", "Commit details", Some("chevron-left"), ui::Btn::Ghost)
                    .debug_selector(|| "commit-details".into())
                    .tooltip(ui::tooltip("The whole message, the author and the date"))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.side.beside = false;
                        v.clear_shown(cx);
                        v.side.search.update(cx, |e, cx| e.set_text("", cx));
                        v.side.found = None;
                        v.side.refocus = true;
                        cx.notify();
                    })),
            )
            .child(div().flex_none().font_family(theme::MONO_FONT).text_size(theme::text_sm()).text_color(theme::accent()).child(sha))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(subject))
            .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(who))
    }

    /// The files' paths (tests).
    #[cfg(test)]
    pub fn file_paths(&self) -> Vec<String> {
        self.details.iter().flat_map(|d| d.files.iter().map(|f| f.path.clone())).collect()
    }

    /// Where the keyboard is (a folder ends with /), and the file the diff shows (tests).
    #[cfg(test)]
    pub fn place(&self, cx: &App) -> (String, String) {
        let shown = self.side.edit.as_ref().map(|d| d.read(cx).spec.path.clone()).or_else(|| self.side.diff.as_ref().map(|d| d.read(cx).spec.path.clone())).unwrap_or_default();
        let at = self.at_folder.as_ref().map(|k| format!("{k}/")).unwrap_or_else(|| self.file_paths().get(self.selected).cloned().unwrap_or_default());
        (at, shown)
    }

    #[cfg(test)]
    pub fn close_menus(&mut self, cx: &mut Context<Self>) {
        self.side.commits_open = false;
        cx.notify();
    }

    /// Compares another pair of branches in this page.
    pub fn set_compare(&mut self, base: String, other: String, cx: &mut Context<Self>) {
        self.sha = compare_key(&base, &other);
        self.compare = Some((base, other));
        self.picker = None;
        self.error = None;
        self.selected = 0;
        self.side.upto = None;
        self.side.reviewed.clear();
        self.clear_shown(cx);
        self.side.stat = None;
        self.side.file_stats.clear();
        self.side.changed_lines = None;
        self.side.found = None;
        self.load(false, cx);
    }

    /// Files or commits changed on disk: comparing my changes, they're read again (the file shown
    /// and the place in it stay).
    pub fn work_changed(&mut self, cx: &mut Context<Self>) {
        if self.split() && self.compare.as_ref().is_some_and(|c| c.1 == git::WORK) && self.side.upto.as_deref() != Some("") {
            self.load(true, cx);
        }
    }

    /// The side compared: the branch, or the newest commit taken in.
    fn tip(&self) -> Option<String> {
        self.side.upto.clone().or_else(|| self.compare.as_ref().map(|c| c.1.clone()))
    }

    /// Reads the comparison. `again`: the same one, after a moment (a burst of changes on disk is
    /// read once it's over), and the file shown stays.
    fn load(&mut self, again: bool, cx: &mut Context<Self>) {
        let Some((base, other)) = self.compare.clone() else { return };
        let (root, pr, upto) = (self.root.clone(), self.create.is_some(), self.side.upto.clone());
        let read = async move {
            // A pull request: the base as origin has it, the branch as it is here.
            let (b, o) = if pr { git::gh::pr_refs(&root, &base, &other) } else { (base.clone(), other.clone()) };
            let result = (!other.is_empty()).then(|| {
                let whole = git::compare(&root, &b, &o)?;
                let shown = match &upto {
                    Some(sha) => git::compare(&root, &b, sha)?.details,
                    None => whole.details.clone(),
                };
                Ok((whole, shown))
            });
            let ok = result.as_ref().and_then(|r: &anyhow::Result<_>| r.as_ref().ok());
            let per_file = ok.and_then(|(_, d)| file_lines_changed(&root, d)).unwrap_or_default();
            let kept = if ok.is_some() && !pr { crate::ticks::kept(&root, &format!("{base}..{other}"), upto.as_ref().unwrap_or(&other)) } else { Default::default() };
            let end = if other == git::WORK { "HEAD" } else { &o };
            let commits = ok.and_then(|(w, _)| w.details.parents.first()).and_then(|mb| git::commits_between(&root, mb, end).ok()).unwrap_or_default();
            Read { per_file, kept, commits, branches: git::branches(&root), pr_branches: if pr { git::gh::pr_branches(&root) } else { Vec::new() }, result }
        };
        let read = cx.background_executor().spawn(read);
        self._task = cx.spawn(async move |this, cx| {
            let read = if again && !cfg!(test) {
                cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                read.await
            } else {
                read.await
            };
            this.update(cx, |v, cx| v.loaded(read, cx)).ok();
        });
        cx.notify();
    }

    fn loaded(&mut self, read: Read, cx: &mut Context<Self>) {
        self.branches = read.branches;
        self.pr_branches = read.pr_branches;
        self.side.commits = read.commits;
        // The commit it went up to is gone (amended, rebased): all of them again.
        if self.side.upto.as_ref().is_some_and(|k| !k.is_empty() && !self.side.commits.iter().any(|c| c.sha == *k)) {
            self.side.upto = None;
            return self.load(false, cx);
        }
        let Some(result) = read.result else {
            // Nothing picked to compare yet.
            self.details = None;
            self.ahead_behind = None;
            return cx.notify();
        };
        self.suggest_pr_text(cx);
        match result {
            Ok((whole, details)) => {
                let shown = self.details.as_ref().and_then(|d| d.files.get(self.selected)).map(|f| f.path.clone());
                self.error = None;
                self.ahead_behind = Some((whole.ahead, whole.behind));
                self.side.reviewed = read.kept;
                self.side.stat = Some(read.per_file.values().fold((0, 0), |(a, r), (x, y)| (a + x, r + y)));
                self.side.file_stats = read.per_file;
                self.side.changed_lines = None;
                let at = shown.and_then(|p| details.files.iter().position(|f| f.path == p));
                self.details = Some(details);
                if self.split() {
                    // The file being typed in is back as it was at the base: it's off the list,
                    // and stays open until another is picked.
                    if at.is_none() && self.side.typed && self.tip().as_deref() == Some(git::WORK) {
                        self.selected = usize::MAX;
                        if let Some(d) = &self.side.edit {
                            d.update(cx, |d, cx| d.refresh(cx));
                        }
                        self.run_search(cx);
                        return cx.notify();
                    }
                    match at.filter(|_| self.side.diff.is_some() || self.side.edit.is_some()) {
                        Some(ix) => {
                            self.selected = ix;
                            self.show_again(ix, cx);
                        }
                        None => {
                            self.clear_shown(cx);
                            self.selected = 0;
                            self.show_first(cx);
                        }
                    }
                    self.run_search(cx);
                }
            }
            Err(e) => {
                self.details = None;
                self.clear_shown(cx);
                self.error = Some(e.to_string());
            }
        }
        cx.notify();
    }

    /// File `ix`'s diff, kept as it is (its place, its folds) when it's between the same versions.
    fn show_again(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let (Some(spec), Some(edit)) = (self.spec(ix), self.side.edit.clone())
            && edit.read(cx).spec.path == spec.path
            && self.editable(&spec)
        {
            let done = self.side.reviewed.contains(&spec.path);
            return edit.update(cx, |d, cx| {
                d.review = Some(done);
                d.set_spec(DiffSpec { back: None, ..spec }, cx);
            });
        }
        let (Some(spec), Some(diff)) = (self.spec(ix), self.side.diff.clone()) else { return self.show(ix, cx) };
        let same = {
            let s = &diff.read(cx).spec;
            s.path == spec.path && s.left == spec.left && s.right == spec.right
        };
        if !same {
            return self.show(ix, cx);
        }
        let done = self.side.reviewed.contains(&spec.path);
        diff.update(cx, |d, cx| {
            d.review = Some(done);
            d.reload(cx);
        });
    }

    /// What can be ticked, in the menu's order: the uncommitted changes (comparing my changes),
    /// then the commits, newest first.
    fn pick_keys(&self) -> Vec<String> {
        let work = self.compare.as_ref().is_some_and(|c| c.1 == git::WORK);
        work.then(|| git::WORK.to_string()).into_iter().chain(self.side.commits.iter().map(|c| c.sha.clone())).collect()
    }

    /// The first ticked row: it and every one below it are taken in.
    fn first_in(&self) -> usize {
        let keys = self.pick_keys();
        match &self.side.upto {
            None => 0,
            Some(k) => keys.iter().position(|x| x == k).unwrap_or(keys.len()),
        }
    }

    /// Ticking a commit takes it and all below it (older); unticking one leaves it and all above
    /// it (newer) out.
    fn toggle_pick(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(x) = self.pick_keys().iter().position(|k| k == key) else { return };
        let from = if x >= self.first_in() { x + 1 } else { x };
        self.take_from(from, cx);
    }

    fn take_from(&mut self, from: usize, cx: &mut Context<Self>) {
        self.side.upto = match from {
            0 => None,
            f => Some(self.pick_keys().get(f).cloned().unwrap_or_default()),
        };
        if self.side.upto.as_deref() == Some("") {
            self._task = Task::ready(());
            self.details = None;
            self.clear_shown(cx);
            self.side.stat = None;
            self.error = Some("No commits picked: tick one to see what it and the ones before it changed.".into());
            return cx.notify();
        }
        self.load(false, cx);
    }

    fn render_commits_menu(&self, work: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let from = self.first_in();
        let row = |ix: usize, id: SharedString, key: String, title: String, sub: String, cx: &mut Context<Self>| {
            let sel = id.to_string();
            ui::menu_item(id, true)
                .debug_selector(move || sel)
                .flex_none()
                .h_auto()
                .py(px(5.))
                .items_start()
                .on_click(cx.listener(move |v, _, _, cx| v.toggle_pick(&key, cx)))
                .child(div().pt(px(2.)).child(ui::check(ix >= from)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(title))
                        .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(sub)),
                )
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if work {
            rows.push(row(0, "pick-work".into(), git::WORK.into(), "Uncommitted changes".into(), "Not committed yet".into(), cx).into_any_element());
        }
        for (i, c) in self.side.commits.iter().enumerate() {
            let short = &c.sha[..c.sha.len().min(7)];
            let sub = format!("{} · {} · {short}", c.author, util::relative_time(c.time));
            rows.push(row(i + work as usize, format!("pick-{short}").into(), c.sha.clone(), c.subject.clone(), sub, cx).into_any_element());
        }
        let (all, n) = (from == 0, rows.len());
        ui::menu()
            .id("compare-commits-menu")
            .debug_selector(|| "compare-commits-menu".into())
            .occlude()
            .mt(px(4.))
            .w(px(420.))
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.side.commits_open = false;
                cx.notify();
            }))
            .child(
                ui::menu_item("pick-all", true)
                    .debug_selector(|| "pick-all".into())
                    .flex_none()
                    .on_click(cx.listener(move |v, _, _, cx| v.take_from(if all { n } else { 0 }, cx)))
                    .child(ui::check(all))
                    .child(div().flex_1().text_color(theme::fg()).child("All changes"))
                    .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("the full diff")),
            )
            .child(ui::menu_separator())
            .child(div().id("compare-commits-list").flex().flex_col().max_h(px(380.)).overflow_y_scroll().children(rows))
            .child(div().px(px(10.)).pt(px(6.)).pb(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child("Ticking a commit takes all below it too; unticking leaves out all above it."))
    }

    pub(super) fn toggle_reviewed(&mut self, _: &ToggleReviewed, _: &mut Window, cx: &mut Context<Self>) {
        if self.compare.is_none() || !self.split() || self.at_folder.is_some() {
            return;
        }
        let Some(path) = self.details.as_ref().and_then(|d| d.files.get(self.selected)).map(|f| f.path.clone()) else { return };
        if self.side.reviewed.contains(&path) { self.set_reviewed(&path, false, cx) } else { self.review_and_next(&path, cx) }
    }

    /// A file or folder of the list, by its place in it.
    fn render_side_row(&self, row_ix: usize, row: FileRow, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = &self.details else { return div().into_any_element() };
        let tree = AS_TREE.load(Ordering::Relaxed);
        const INDENT: f32 = 12.;
        match row {
            FileRow::Folder { key, label, depth, open } => {
                let name = label.rsplit(" / ").next().unwrap_or(&label).to_string();
                let sel = format!("commit-folder-{key}");
                ui::row(("commit-folder", row_ix), self.at_folder.as_ref() == Some(&key), focused)
                    .w_full()
                    .debug_selector(move || sel)
                    .cursor_pointer()
                    .pl(px(8. + depth as f32 * INDENT))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.toggle_folder(&key, cx);
                    }))
                    .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_dim()).size(px(12.)))
                    .child(ui::folder_icon(&name, open))
                    .child(ui::ellipsis().child(label))
                    .into_any_element()
            }
            FileRow::File { ix, depth } => {
                let f = &d.files[ix];
                let (name, dir, path) = (ui::file_name(&f.path).to_string(), ui::file_dir(&f.path).to_string(), f.path.clone());
                let (sel, check_sel) = (format!("commit-file-{name}"), format!("compare-reviewed-{path}"));
                let deleted = f.status == FileStatus::Deleted;
                ui::row(("commit-file", ix), ix == self.selected, focused && self.at_folder.is_none())
                    .w_full()
                    .debug_selector(move || sel)
                    .cursor_pointer()
                    // In the tree, files line up under their folder's name (past its chevron).
                    .pl(px(8. + if tree { depth as f32 * INDENT + 18. } else { 0. }))
                    .tooltip(ui::tooltip_text(f.path.clone()))
                    .on_click(cx.listener(move |v, ev: &ClickEvent, _, cx| {
                        // (The second click of a double one finds it shown.)
                        if v.selected == ix && (ev.click_count() >= 2 || v.at_folder.is_some()) {
                            v.at_folder = None;
                            return cx.notify();
                        }
                        v.selected = ix;
                        v.show(ix, cx);
                    }))
                    .when(self.compare.is_some(), |row| {
                        row.child(
                        div()
                            .id(("compare-check", ix))
                            .debug_selector(move || check_sel)
                            .flex_none()
                            .tooltip(ui::tooltip("Reviewed (V)"))
                            .child(ui::reviewed_mark(self.side.reviewed.contains(&f.path)))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                cx.stop_propagation();
                                let done = v.side.reviewed.contains(&path);
                                v.set_reviewed(&path, !done, cx);
                            })),
                        )
                    })
                    .child(div().flex_none().w(px(14.)).text_center().text_size(theme::text_sm()).font_family(theme::MONO_FONT).font_weight(FontWeight::SEMIBOLD).text_color(ui::status_color(f.status)).child(f.status.letter()))
                    .child(ui::file_icon(&name))
                    .child(div().flex_shrink_0().max_w(relative(0.8)).overflow_hidden().text_ellipsis().whitespace_nowrap().when(deleted, |d| d.text_color(theme::fg_muted()).line_through()).child(name))
                    .child(ui::ellipsis().text_color(theme::fg_muted()).text_size(theme::text_sm()).child(match (&f.orig_path, tree) {
                        (Some(old), _) => format!("{old} → {dir}"),
                        (None, true) => String::new(),
                        (None, false) => dir,
                    }))
                    .when_some(self.side.found.as_ref().and_then(|f| f.get(&ix)).filter(|n| **n > 0), |row, n| row.child(ui::count(n.to_string())))
                    .when_some(self.side.file_stats.get(&f.path).copied(), |row, (add, del)| {
                        row.child(
                            div()
                                .flex_none()
                                .flex()
                                .gap(px(4.))
                                .text_size(theme::text_xs())
                                .font_family(theme::MONO_FONT)
                                .when(add > 0, |d| d.child(div().text_color(theme::success()).child(format!("+{add}"))))
                                .when(del > 0, |d| d.child(div().text_color(theme::danger()).child(format!("−{del}")))),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    /// The page: the pickers over the files, and the diff of the one picked beside them.
    pub(super) fn render_split(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.rows();
        let files = self.details.as_ref().map_or(&[][..], |d| &d.files);
        let (n, done) = (files.len(), files.iter().filter(|f| self.side.reviewed.contains(&f.path)).count());
        let tree = AS_TREE.load(Ordering::Relaxed);
        let list_head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(theme::h_bar())
            .px(px(10.))
            .child(div().text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_dim()).child(format!("{n} file{}", if n == 1 { "" } else { "s" })))
            .when(self.compare.is_some(), |d| d.child(ui::count(format!("{done} of {n} reviewed")).debug_selector(|| "compare-progress".into())))
            .child(div().flex_1())
            .child(
                ui::icon_button("files-as-tree", if tree { "list-flat" } else { "list-tree" })
                    .debug_selector(|| "files-as-tree".into())
                    .tooltip(ui::tooltip(if tree { "View as list" } else { "View as tree" }))
                    .on_click(cx.listener(|_, _, _, cx| {
                        AS_TREE.fetch_xor(true, Ordering::Relaxed);
                        cx.notify();
                    })),
            );
        let typing = self.side.search.read(cx).focus_handle(cx).contains_focused(window, cx);
        let found = self.side.found.as_ref().map(|f| {
            let lines: usize = f.values().sum();
            match f.len() {
                _ if self.side._search_task.is_some() => "Searching…".to_string(),
                0 => "Nothing changed here matches".to_string(),
                n => format!("{n} file{}, {lines} changed line{}", if n == 1 { "" } else { "s" }, if lines == 1 { "" } else { "s" }),
            }
        });
        let list = uniform_list(
            "compare-file-list",
            rows.len(),
            cx.processor(move |v, range: std::ops::Range<usize>, window, cx| {
                let (focused, rows) = (v.focus.is_focused(window), v.rows());
                range.filter_map(|ix| Some(v.render_side_row(ix, rows.get(ix)?.clone(), focused, cx))).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.side.list_scroll)
        .flex_1()
        .min_h_0()
        .p(px(4.));
        let left = div()
            .id("compare-files")
            .debug_selector(|| "compare-files".into())
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.side.tree_w))
            .h_full()
            .bg(theme::bg_side())
            .text_size(theme::ui_text())
            .child(list_head)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .gap(px(4.))
                    .px(px(8.))
                    .pb(px(4.))
                    .child(ui::field(self.side.search.clone(), typing).debug_selector(|| "compare-search".into()))
                    .children(found.map(|t| div().debug_selector(|| "compare-found".into()).px(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(t))),
            )
            .child(ui::scrolled(list, &self.side.list_scroll));
        let edge = ui::splitter("compare-edge", true, self.side.dragging_tree).on_mouse_down(MouseButton::Left, cx.listener(|v, _, _, cx| {
            v.side.dragging_tree = true;
            cx.stop_propagation();
        }));
        let diff: AnyElement = match (&self.side.edit, &self.side.diff) {
            (Some(e), _) => e.clone().into_any_element(),
            (_, Some(dv)) => dv.clone().into_any_element(),
            _ => ui::empty_state("check", "No changes", "Both sides have the same files.").into_any_element(),
        };
        let cell = self.side.split_bounds.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_none().px(px(12.)).py(px(4.)).child(if self.compare.is_some() { self.render_compare_bar(cx).into_any_element() } else { self.render_commit_bar(cx).into_any_element() }))
            .child(
                div()
                    .id("compare-split")
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(left)
                    .child(edge)
                    .child(div().flex_1().min_w_0().h_full().child(diff))
                    .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
                        if !v.side.dragging_tree {
                            return;
                        }
                        if !ev.dragging() {
                            v.side.dragging_tree = false;
                            return;
                        }
                        let b = v.side.split_bounds.get();
                        let w = f32::from(ev.position.x - b.left()) / ui::scale();
                        v.side.tree_w = w.clamp(180., (f32::from(b.size.width) / ui::scale() - 300.).max(180.));
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| v.side.dragging_tree = false)),
            )
            .into_any_element()
    }

    fn set_reviewed(&mut self, path: &str, done: bool, cx: &mut Context<Self>) {
        if done {
            self.side.reviewed.insert(path.to_string());
        } else {
            self.side.reviewed.remove(path);
        }
        let Some((base, other)) = self.compare.clone() else { return };
        let (scope, rev) = (format!("{base}..{other}"), self.tip().unwrap_or(other));
        let (root, ticks) = (self.root.clone(), self.side.reviewed.clone());
        self.side._ticks = Some(cx.background_executor().spawn(async move { crate::ticks::keep(&root, &scope, &rev, &ticks) }));
        if let Some(d) = self.side.diff.clone().filter(|d| d.read(cx).spec.path == path) {
            d.update(cx, |d, cx| {
                d.review = Some(done);
                cx.notify();
            });
        }
        if let Some(d) = self.side.edit.clone().filter(|d| d.read(cx).spec.path == path) {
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
        match order[at..].iter().chain(&order[..at]).copied().find(|&i| !self.side.reviewed.contains(&d.files[i].path)) {
            Some(ix) => {
                self.selected = ix;
                self.show(ix, cx);
                self.keep_in_view();
            }
            None => cx.emit(Request::Message(format!("All {} files reviewed", d.files.len()))),
        }
    }

    /// Scrolls the comparison's list to the selected file (or the folder the keyboard is on).
    pub(super) fn keep_in_view(&self) {
        if let Some(row) = row_of(&self.rows(), self.at_folder.as_deref(), Some(self.selected)) {
            self.side.list_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.search.update(cx, |e, cx| {
            window.focus(&e.focus_handle(cx), cx);
            e.buf.select_all();
            cx.notify();
        });
    }

    /// What the search box asks for, as the diff's find wants it (any case).
    fn search_regex(&self, cx: &App) -> Option<regex::Regex> {
        let q = self.side.search.read(cx).text();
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
        let q = self.side.search.read(cx).text().trim().to_lowercase();
        if q.is_empty() {
            self.side.found = None;
        } else {
            if self.side.changed_lines.is_none() && self.side._search_task.is_none() {
                self.load_changed_lines(cx);
            }
            let Some(d) = &self.details else { return };
            let lines = self.side.changed_lines.as_ref();
            self.side.found = Some(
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
        if let Some(found) = &self.side.found
            && !found.contains_key(&self.selected)
            && let Some(FileRow::File { ix, .. }) = self.rows().into_iter().find(|r| matches!(r, FileRow::File { .. }))
        {
            self.selected = ix;
            self.show(ix, cx);
        } else if let Some(diff) = &self.side.diff {
            diff.update(cx, |d, cx| d.set_find(re, cx));
        } else if let Some(edit) = &self.side.edit {
            edit.update(cx, |d, cx| d.set_find(re, cx));
        }
        self.keep_in_view();
        cx.notify();
    }

    /// Reads every changed line once, off the main thread, then searches again.
    fn load_changed_lines(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.details.clone() else { return };
        let Some(from) = d.parents.first().cloned() else { return };
        let (root, sha) = (self.root.clone(), d.sha.clone());
        let load = cx.background_executor().spawn(async move {
            let mut args = vec!["-c", "core.quotePath=false", "diff", "-U0", "-M", "--no-color", "--no-ext-diff", from.as_str()];
            args.extend((d.sha != git::WORK).then_some(d.sha.as_str()));
            let mut lines = git::run(&root, &args).map(|p| changed_lines(&p)).unwrap_or_default();
            lines.extend(new_files(&root, &d).into_iter().map(|(p, t)| (p, t.to_lowercase())));
            lines
        });
        self.side._search_task = Some(cx.spawn(async move |this, cx| {
            let lines = load.await;
            this.update(cx, |v, cx| {
                v.side._search_task = None;
                // Another pair was picked meanwhile: its own lines are read by this search.
                if v.details.as_ref().is_some_and(|d| d.sha == sha) {
                    v.side.changed_lines = Some(lines);
                }
                v.run_search(cx);
            })
            .ok();
        }));
    }

    /// Enter in the search box: the next match in the diff, then the next file found.
    fn next_match(&mut self, cx: &mut Context<Self>) {
        let at = self.side.diff.as_ref().and_then(|d| d.update(cx, |d, cx| d.find_step(true, cx))).or_else(|| self.side.edit.as_ref().and_then(|d| d.update(cx, |d, cx| d.find_next(cx))));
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

    /// Comparing: file `ix`'s diff beside the files. Its header's Mark reviewed checks it off
    /// here; its other buttons (open the file, blame…) go to the workspace.
    pub(super) fn show(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(mut spec) = self.spec(ix) else { return };
        spec.back = None;
        let done = self.side.reviewed.contains(&spec.path);
        self.at_folder = None;
        self.clear_shown(cx);
        if self.editable(&spec) {
            return self.show_edit(spec, done, cx);
        }
        let (root, email, font) = (self.root.clone(), self.side.email.clone(), self.side.font_size);
        let diff = cx.new(|cx| {
            let mut d = crate::diff_view::DiffView::new(root, spec, email, false, font, cx);
            d.review = self.compare.is_some().then_some(done);
            d
        });
        if let Some(re) = self.search_regex(cx) {
            diff.update(cx, |d, cx| d.set_find(Some(re), cx));
        }
        self.side._diff_sub = Some(cx.subscribe(&diff, |v, _, ev: &Request, cx| v.pass_on(ev, cx)));
        self.side.diff = Some(diff);
        cx.notify();
    }

    /// What the shown diff's header asks: its Mark reviewed is for here, the rest for the workspace.
    fn pass_on(&mut self, ev: &Request, cx: &mut Context<Self>) {
        match ev {
            Request::MarkReviewed { path, .. } => {
                let path = path.clone();
                if self.side.reviewed.contains(&path) { self.set_reviewed(&path, false, cx) } else { self.review_and_next(&path, cx) }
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
        }
    }

    /// The file as it is on disk is the new side (the uncommitted changes are taken in): it can be
    /// edited here, as from the changes list. Not one that isn't text.
    fn editable(&self, spec: &DiffSpec) -> bool {
        let path = self.root.join(&spec.path);
        spec.right == Rev::Working && path.is_file() && !crate::preview::opens_as_preview(&path) && git::is_text(&path)
    }

    /// The file's diff to edit: the one left with unsaved edits, or a new one.
    fn show_edit(&mut self, spec: DiffSpec, done: bool, cx: &mut Context<Self>) {
        let find = self.search_regex(cx);
        if let Some(i) = self.side.unsaved.iter().position(|(d, _)| d.read(cx).spec.path == spec.path) {
            let (edit, subs) = self.side.unsaved.remove(i);
            edit.update(cx, |d, cx| {
                d.review = Some(done);
                d.set_spec(spec, cx);
                d.set_find(find, cx);
            });
            cx.emit(EditShown { editor: Some(edit.read(cx).right.clone()), again: true });
            (self.side.edit, self.side.edit_subs, self.side.typed) = (Some(edit), subs, true);
            return cx.notify();
        }
        let (root, email, font) = (self.root.clone(), self.side.email.clone(), self.side.font_size);
        let edit = cx.new(|cx| {
            let mut d = DiffEditView::new(root, spec, email, false, font, cx);
            (d.review, d.jump) = (Some(done), true);
            d.set_find(find, cx);
            d
        });
        let right = edit.read(cx).right.clone();
        self.side.edit_subs = vec![
            cx.subscribe(&edit, |v, _, ev: &Request, cx| v.pass_on(ev, cx)),
            cx.subscribe(&right, |v, right, ev: &EditorEvent, cx| {
                if matches!(ev, EditorEvent::Changed | EditorEvent::Saved) {
                    v.side.typed |= right.read(cx).buf.is_dirty() && v.side.edit.as_ref().is_some_and(|d| d.read(cx).right == right);
                    cx.notify();
                }
            }),
        ];
        self.side.edit = Some(edit);
        cx.emit(EditShown { editor: Some(right), again: false });
        cx.notify();
    }

    /// Takes the shown diff away; one with unsaved edits is kept aside.
    fn clear_shown(&mut self, cx: &mut Context<Self>) {
        self.side.diff = None;
        self.side.typed = false;
        self.side.unsaved.retain(|(d, _)| d.read(cx).is_dirty(cx));
        let subs = std::mem::take(&mut self.side.edit_subs);
        if let Some(edit) = self.side.edit.take() {
            cx.emit(EditShown { editor: None, again: false });
            if edit.read(cx).is_dirty(cx) {
                self.side.unsaved.push((edit, subs));
            }
        }
    }

    /// The editors of the files shown to edit: the one in front, and those with unsaved edits.
    pub fn editors(&self, cx: &App) -> Vec<Entity<Editor>> {
        self.side.edit.iter().chain(self.side.unsaved.iter().map(|(d, _)| d)).map(|d| d.read(cx).right.clone()).collect()
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.editors(cx).iter().any(|e| e.read(cx).buf.is_dirty())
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

    /// `base ← compared` pickers, a swap button, and how far apart the branches are.
    pub(super) fn render_compare_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                .when_some(self.details.as_ref().map(|d| d.files.len()).zip(self.side.stat), |d, (files, (add, del))| {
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
                    .font_family(theme::MONO_FONT)
                    .when(open, |d| d.bg(theme::accent_soft()))
                    // On the press: the open menu closes itself on it, so a click would open it again.
                    .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, w, cx| {
                        cx.stop_propagation();
                        if open {
                            return v.close_picker(cx);
                        }
                        v.picker = Some(base_side);
                        v.side.picker_input.update(cx, |e, cx| {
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
        let query = self.side.picker_input.read(cx).text().trim().to_string();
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
        self.side.picker_at = match by {
            Some(by) if n > 0 => (self.side.picker_at as isize + by).rem_euclid(n as isize) as usize,
            _ => 0,
        };
        self.side.picker_scroll.scroll_to_item(self.side.picker_at);
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = None;
        self.side.refocus = true;
        cx.notify();
    }

    fn pick_branch(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(base_side) = self.picker else { return };
        let (base, other) = self.compare.clone().unwrap_or_default();
        self.close_picker(cx);
        if base_side && other == git::WORK {
            remember_base(&self.root, &name);
        }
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
            .child(div().p(px(4.)).pb(px(6.)).child(ui::field(self.side.picker_input.clone(), true)))
            .child(
                div()
                    .id("compare-picker-list")
                    .flex()
                    .flex_col()
                    .max_h(px(340.))
                    .overflow_y_scroll()
                    .track_scroll(&self.side.picker_scroll).child(crate::ui::scrollbar(&self.side.picker_scroll))
                    .children(rows.into_iter().take(PICKER_MAX).enumerate().map(|(ix, (name, note))| {
                        let sel = format!("compare-branch-{name}");
                        let (active, pick) = (name == current, name.clone());
                        ui::menu_item(("compare-branch", ix), true)
                            .debug_selector(move || sel)
                            .flex_none()
                            .when(ix == self.side.picker_at, |d| d.bg(theme::selected()))
                            .on_click(cx.listener(move |v, _, _, cx| v.pick_branch(pick.clone(), cx)))
                            .child(div().w(px(12.)).flex_none().text_color(theme::accent_text()).child(if active { "●" } else { "" }))
                            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::MONO_FONT).child(name))
                            .children(note.map(|n| div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(n)))
                    })),
            )
            .when(none, |d| d.child(div().px(px(12.)).py(px(8.)).text_color(theme::fg_muted()).child("No branch matches")))
            .when(more > 0, |d| d.child(div().px(px(12.)).py(px(6.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{more} more: type to narrow the list"))))
    }

    /// The commits chip: all of them (the full diff), or the ones picked.
    fn commits_chip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.pick_keys().is_empty() || self.create.is_some() {
            return None;
        }
        let n = self.side.commits.len();
        let work = self.compare.as_ref().is_some_and(|c| c.1 == git::WORK);
        let plural = |k: usize| if k == 1 { "commit" } else { "commits" };
        let from = self.first_in();
        let (rows, out) = (self.pick_keys().len(), from.saturating_sub(work as usize));
        let label = match from {
            0 if work => format!("All {n} {} + uncommitted", plural(n)),
            0 => format!("All {n} {}", plural(n)),
            f if f >= rows => "No commits picked".to_string(),
            _ if out == 0 => format!("All {n} {}", plural(n)),
            _ => format!("{} of {n} {}", n - out, plural(n)),
        };
        let open = self.side.commits_open;
        let some = from > 0;
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    ui::button("compare-commits", label, Some("commit"), ui::Btn::Secondary)
                        .debug_selector(|| "compare-commits".into())
                        .h(theme::row_h())
                        .px(px(8.))
                        .when(open || some, |d| d.bg(theme::accent_soft()))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, _, cx| {
                            cx.stop_propagation();
                            v.side.commits_open = !open;
                            cx.notify();
                        }))
                        .child(ui::small_icon("chevron-down", theme::fg_dim())),
                )
                .when(open, |d| d.child(div().child(deferred(anchored().snap_to_window().child(self.render_commits_menu(work, cx))).with_priority(2)))),
        )
    }
}

/// How many branches the picker draws at once.
const PICKER_MAX: usize = 100;

/// The files of `rows` that `keep` wants, with the folders they're in.
pub(super) fn found_rows(rows: Vec<FileRow>, keep: impl Fn(usize) -> bool) -> Vec<FileRow> {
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

/// Lines added and removed per file (by its path after any rename); binary files have none.
fn file_lines_changed(root: &Path, d: &CommitDetails) -> Option<HashMap<String, (usize, usize)>> {
    let from = d.parents.first()?;
    let work = d.sha == git::WORK;
    let args: &[&str] = if work { &["diff", "-M", "--numstat", from] } else { &["diff", "-M", "--numstat", from, &d.sha] };
    let out = git::run(root, args).ok()?;
    let mut all: HashMap<String, (usize, usize)> = out
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            let (add, del, path) = (f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next()?);
            Some((renamed_to(path), (add, del)))
        })
        .collect();
    // Files git doesn't know yet: all of their lines are new.
    for (path, text) in new_files(root, d) {
        all.entry(path).or_insert((text.lines().count(), 0));
    }
    Some(all)
}

/// The files not added to git yet, with their text (comparing my changes).
fn new_files(root: &Path, d: &CommitDetails) -> Vec<(String, String)> {
    if d.sha != git::WORK {
        return Vec::new();
    }
    let known: HashSet<String> = git::run(root, &["ls-files", "-z"]).unwrap_or_default().split('\0').map(String::from).collect();
    let small = |p: &Path| p.metadata().is_ok_and(|m| m.is_file() && m.len() < 2_000_000);
    d.files
        .iter()
        .filter(|f| f.status == FileStatus::Added && !known.contains(&f.path) && small(&root.join(&f.path)))
        .filter_map(|f| Some((f.path.clone(), std::fs::read_to_string(root.join(&f.path)).ok()?)))
        .collect()
}

/// The new path of a numstat rename: `a => b`, or `src/{a => b}/c.ts`.
pub(crate) fn renamed_to(path: &str) -> String {
    match (path.find('{'), path.find(" => "), path.find('}')) {
        (Some(open), Some(arrow), Some(close)) if open < arrow && arrow < close => format!("{}{}{}", &path[..open], &path[arrow + 4..close], &path[close + 1..]).replace("//", "/"),
        (_, Some(arrow), _) => path[arrow + 4..].to_string(),
        _ => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FileRow, file_rows};
    use crate::git::{Change, FileStatus};
    use std::collections::HashSet;

    #[test]
    fn renamed_files_are_counted_under_their_new_path() {
        assert_eq!(super::renamed_to("src/{old => new}/a.ts"), "src/new/a.ts");
        assert_eq!(super::renamed_to("src/{ => lib}/a.ts"), "src/lib/a.ts");
        assert_eq!(super::renamed_to("a.txt => b.txt"), "b.txt");
    }

    #[test]
    fn a_search_keeps_the_folders_of_what_it_found() {
        let files: Vec<Change> = ["a/b/x.ts", "a/c/y.ts", "d/z.ts", "top.ts"].iter().map(|p| Change { path: p.to_string(), orig_path: None, status: FileStatus::Modified }).collect();
        let rows = super::found_rows(file_rows(&files, true, &HashSet::new()), |ix| ix == 1 || ix == 3);
        let names: Vec<String> = rows.into_iter().map(|r| match r { FileRow::Folder { key, .. } => key, FileRow::File { ix, .. } => files[ix].path.clone() }).collect();
        assert_eq!(names, ["a", "a/c", "a/c/y.ts", "top.ts"]);
    }
}
