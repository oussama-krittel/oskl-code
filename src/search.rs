//! Project-wide search & replace, modelled on VS Code's Search view.

use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::repo::Repo;
use crate::request::Request;
use crate::{theme, ui};
use gpui::prelude::*;
use gpui::*;
// Sizes follow the interface zoom.
use crate::ui::px;
use regex::{Regex, RegexBuilder};
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

actions!(search, [ToggleCase, ToggleWord, ToggleRegex, DismissResult, ReplaceResult, FocusQuery]);
use crate::list_keys::{Collapse as CollapseFile, Delete, Down as ResultDown, Expand as ExpandFile, Open as OpenResult, Preview, Up as ResultUp};

pub fn bind_keys() {
    let p = Some("SearchPanel");
    crate::keybindings::collect([
        crate::keybindings::kb("alt-cmd-c", ToggleCase, p),
        crate::keybindings::kb("alt-cmd-w", ToggleWord, p),
        crate::keybindings::kb("alt-cmd-r", ToggleRegex, p),
    ]);
    let r = Some("SearchResults");
    crate::keybindings::collect([
        crate::keybindings::kb("o", OpenResult, r),
        crate::keybindings::kb("x", DismissResult, r),
        crate::keybindings::kb("backspace", DismissResult, r),
        crate::keybindings::kb("cmd-shift-1", ReplaceResult, r),
        crate::keybindings::kb("/", FocusQuery, r),
    ]);
}

/// A comment marker, then TODO, FIXME, HACK or XXX: the rest of the line is what's to do.
const TODOS: &str = r"(?://|#|/\*|<!--|--|;|%|^\s*\*)\s*(?:TODO|FIXME|HACK|XXX)\b.*";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

#[derive(Clone)]
struct Match {
    line: usize,
    /// Char columns of the match in the full line.
    cols: Range<usize>,
    /// Byte offset of the match in the file.
    offset: usize,
    preview: String,
    preview_hl: Range<usize>,
    dismissed: bool,
}

struct FileResult {
    /// As shown: relative to its folder (an added folder's name in front of it).
    path: String,
    abs: PathBuf,
    stamp: Option<(u64, SystemTime)>,
    matches: Vec<Match>,
    collapsed: bool,
    dismissed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    /// A folder of the tree view (an index in `dirs`).
    Dir(usize),
    File(usize),
    Match(usize, usize),
}

/// A folder in the tree view: its path, what's shown (single-child chains joined: `src/a/b`), its
/// matches.
struct TreeDir {
    path: String,
    label: String,
    count: usize,
}

/// Whether a replace / a dismissal of `scope` covers match `mi` of file `fi` (at `path`).
fn in_scope(scope: Option<Row>, dirs: &[TreeDir], fi: usize, mi: usize, path: &str) -> bool {
    match scope {
        None => true,
        Some(Row::Dir(d)) => dirs.get(d).is_some_and(|t| path.starts_with(&format!("{}/", t.path))),
        Some(Row::File(x)) => x == fi,
        Some(Row::Match(x, y)) => x == fi && y == mi,
    }
}

/// A planned replacement, applied by the workspace (open files are edited in their editor).
pub struct ReplacePlan {
    pub files: Vec<(PathBuf, String, usize)>,
    pub skipped: Vec<String>,
}

pub struct SearchPanel {
    focus: FocusHandle,
    results_focus: FocusHandle,
    repo: Entity<Repo>,
    /// The folders added to the workspace: searched too.
    folders: Vec<Entity<Repo>>,
    pub query: Entity<Editor>,
    replace: Entity<Editor>,
    include: Entity<Editor>,
    exclude: Entity<Editor>,
    opts: Options,
    show_replace: bool,
    results: Vec<FileResult>,
    rows: Vec<Row>,
    /// Each row's indent (the tree view's depth).
    depth: Vec<usize>,
    /// Results as a folder tree (else a list of files), and the folders folded in it.
    tree: bool,
    dirs: Vec<TreeDir>,
    folded: HashSet<String>,
    /// Files git ignores (build output, dist, coverage, dependencies) are left out: on by default.
    skip_ignored: bool,
    selected: Option<Row>,
    searching: bool,
    truncated: bool,
    error: Option<String>,
    last_search: Option<(String, Options, String, String)>,
    scroll: UniformListScrollHandle,
    task: Option<Task<()>>,
    pending_scope: Option<Option<Row>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Request> for SearchPanel {}

pub enum SearchEvent {
    Replace(ReplacePlan),
}

impl EventEmitter<SearchEvent> for SearchPanel {}

fn input(placeholder: &str, cx: &mut App) -> Entity<Editor> {
    cx.new(|cx| {
        let mut ed = Editor::new(EditorMode::SingleLine, cx);
        ed.placeholder = placeholder.to_string().into();
        ed
    })
}

impl SearchPanel {
    pub fn new(repo: Entity<Repo>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = input("Search", cx);
        let replace = input("Replace", cx);
        let include = input("e.g. *.ts, src/**/include", cx);
        let exclude = input("e.g. *.test.ts, dist", cx);
        let mut subs = Vec::new();
        for (ix, ed) in [&query, &replace, &include, &exclude].into_iter().enumerate() {
            subs.push(cx.subscribe_in(ed, window, move |panel, _, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Changed if ix == 1 => cx.notify(),
                EditorEvent::Changed => panel.schedule_search(cx),
                EditorEvent::Submit if ix == 1 => panel.replace_all(cx),
                EditorEvent::Submit => panel.run_search(cx),
                EditorEvent::Down => {
                    window.focus(&panel.results_focus, cx);
                    if panel.selected.is_none() {
                        panel.selected = panel.rows.first().copied();
                    }
                    cx.notify();
                }
                EditorEvent::Cancel => window.focus(&panel.results_focus, cx),
                _ => {}
            }));
        }
        // The include / exclude filters start folded (once per run; the fold is app-wide).
        static FILTERS_FOLDED: std::sync::Once = std::sync::Once::new();
        FILTERS_FOLDED.call_once(|| ui::toggle_fold("search.filters"));
        Self {
            focus: cx.focus_handle(),
            results_focus: cx.focus_handle(),
            repo,
            folders: Vec::new(),
            query,
            replace,
            include,
            exclude,
            opts: Options::default(),
            show_replace: true,
            results: Vec::new(),
            rows: Vec::new(),
            depth: Vec::new(),
            tree: false,
            dirs: Vec::new(),
            folded: HashSet::new(),
            skip_ignored: true,
            selected: None,
            searching: false,
            truncated: false,
            error: None,
            last_search: None,
            scroll: UniformListScrollHandle::new(),
            task: None,
            pending_scope: None,
            _subs: subs,
        }
    }

    pub fn focus_query(&self, window: &mut Window, cx: &mut App) {
        let query = self.query.clone();
        query.update(cx, |q, cx| {
            q.buf.select_all();
            cx.notify();
        });
        window.focus(&query.read(cx).focus_target(cx), cx);
    }

    pub fn set_query(&mut self, text: &str, cx: &mut Context<Self>) {
        self.query.update(cx, |q, cx| q.set_text(text, cx));
    }

    /// ":todos": every TODO, FIXME, HACK and XXX comment of the project, with no filters.
    pub fn find_todos(&mut self, cx: &mut Context<Self>) {
        self.opts = Options { case: true, word: false, regex: true };
        for filter in [&self.include, &self.exclude] {
            filter.update(cx, |f, cx| f.set_text("", cx));
        }
        self.set_query(TODOS, cx);
        self.run_search(cx);
    }

    pub fn set_folders(&mut self, folders: Vec<Entity<Repo>>) {
        self.folders = folders;
    }

    /// "Find in Folder": the include filter names `dir` (an added folder by its name), and the filters show.
    pub fn find_in_folder(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let root = self.repo.read(cx).root.clone();
        let named = self.folders.iter().find_map(|f| {
            let r = f.read(cx).root.clone();
            dir.strip_prefix(&r).ok().map(|rel| Path::new(r.file_name().unwrap_or_default()).join(rel))
        });
        let spec = match dir.strip_prefix(&root) {
            Ok(rel) => rel.to_path_buf(),
            Err(_) => named.unwrap_or_default(),
        };
        if ui::is_folded("search.filters") {
            ui::toggle_fold("search.filters");
        }
        self.include.update(cx, |e, cx| e.set_text(&escape_glob(&spec.to_string_lossy()), cx));
        cx.notify();
    }

    pub fn matcher(query: &str, opts: Options) -> Result<Regex, String> {
        let mut pat = if opts.regex { query.to_string() } else { regex::escape(query) };
        if opts.word {
            pat = format!(r"\b(?:{pat})\b");
        }
        RegexBuilder::new(&pat).case_insensitive(!opts.case).build().map_err(|e| e.to_string())
    }

    fn schedule_search(&mut self, cx: &mut Context<Self>) {
        self.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            this.update(cx, |p, cx| p.run_search(cx)).ok();
        }));
    }

    pub fn run_search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text();
        let include = self.include.read(cx).text();
        let exclude = self.exclude.read(cx).text();
        let key = (query.clone(), self.opts, include.clone(), exclude.clone());
        if query.is_empty() {
            self.results.clear();
            self.rebuild_rows();
            self.error = None;
            self.last_search = None;
            return cx.notify();
        }
        let re = match Self::matcher(&query, self.opts) {
            Ok(re) => re,
            Err(e) => {
                self.error = Some(e);
                return cx.notify();
            }
        };
        let (inc, exc) = (globs(&include), globs(&exclude));
        let extra: Vec<(PathBuf, String, std::sync::Arc<Vec<String>>)> = self
            .folders
            .iter()
            .map(|f| {
                let r = f.read(cx);
                (r.root.clone(), r.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), r.files.clone())
            })
            .collect();
        let repo = self.repo.read(cx);
        let root = repo.root.clone();
        let files = repo.files.clone();
        let all = !self.skip_ignored;
        self.error = None;
        self.searching = true;
        self.last_search = Some(key);
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            // The filters read a path as the folder has it, and (added folders) with its name in front.
            let wanted = |rel: &String, name: Option<&str>| {
                let paths: Vec<String> = std::iter::once(rel.clone()).chain(name.map(|n| format!("{n}/{rel}"))).collect();
                (inc.is_empty() || inc.iter().any(|g| paths.iter().any(|p| g.is_match(p)))) && !exc.iter().any(|g| paths.iter().any(|p| g.is_match(p)))
            };
            // Ignored files too: every file under the folder (git's own folder aside).
            let files = if all { std::sync::Arc::new(every_file(&root, 300_000)) } else { files };
            let candidates: Vec<&String> = files.iter().filter(|f| wanted(f, None)).collect();
            let (mut results, mut truncated) = search_files(&root, &candidates, &re);
            for (dir, name, files) in extra {
                let files = if all { std::sync::Arc::new(every_file(&dir, 300_000)) } else { files };
                let candidates: Vec<&String> = files.iter().filter(|f| wanted(f, Some(&name))).collect();
                let (more, cut) = search_files(&dir, &candidates, &re);
                results.extend(more.into_iter().map(|r| FileResult { path: format!("{name}/{}", r.path), ..r }));
                truncated |= cut;
            }
            (results, truncated)
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let (results, truncated) = work.await;
            this.update(cx, |p, cx| {
                p.searching = false;
                p.truncated = truncated;
                p.results = results;
                p.selected = None;
                p.rebuild_rows();
                cx.notify();
            })
            .ok();
        }));
    }

    fn rebuild_rows(&mut self) {
        self.rows.clear();
        self.depth.clear();
        self.dirs.clear();
        if self.tree {
            self.build_tree();
        } else {
            for fi in 0..self.results.len() {
                self.push_file(fi, 0);
            }
        }
        if let Some(sel) = self.selected
            && !self.rows.contains(&sel)
        {
            self.selected = None;
        }
    }

    /// A file's row and, unfolded, its matches' rows.
    fn push_file(&mut self, fi: usize, depth: usize) {
        let f = &self.results[fi];
        if f.dismissed {
            return;
        }
        self.rows.push(Row::File(fi));
        self.depth.push(depth);
        if !f.collapsed {
            let shown: Vec<usize> = f.matches.iter().enumerate().filter(|(_, m)| !m.dismissed).map(|(mi, _)| mi).collect();
            for mi in shown {
                self.rows.push(Row::Match(fi, mi));
                self.depth.push(depth + 1);
            }
        }
    }

    /// The results as folders and files, like VS Code's "View as Tree": a folder with one
    /// folder in it and nothing else shows as one (`src/modules/auth`).
    fn build_tree(&mut self) {
        #[derive(Default)]
        struct Node {
            dirs: std::collections::BTreeMap<String, Node>,
            files: Vec<usize>,
            count: usize,
        }
        let mut top = Node::default();
        for (fi, f) in self.results.iter().enumerate() {
            let n = f.matches.iter().filter(|m| !m.dismissed).count();
            if f.dismissed || n == 0 {
                continue;
            }
            let mut node = &mut top;
            node.count += n;
            let parts: Vec<&str> = f.path.split('/').collect();
            for part in &parts[..parts.len() - 1] {
                node = node.dirs.entry(part.to_string()).or_default();
                node.count += n;
            }
            node.files.push(fi);
        }
        fn emit(p: &mut SearchPanel, node: &Node, prefix: &str, depth: usize) {
            for (name, child) in &node.dirs {
                let (mut label, mut path, mut child) = (name.clone(), if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") }, child);
                while child.files.is_empty() && child.dirs.len() == 1 {
                    let (n, c) = child.dirs.iter().next().unwrap();
                    label = format!("{label}/{n}");
                    path = format!("{path}/{n}");
                    child = c;
                }
                p.dirs.push(TreeDir { path: path.clone(), label, count: child.count });
                p.rows.push(Row::Dir(p.dirs.len() - 1));
                p.depth.push(depth);
                if !p.folded.contains(&path) {
                    emit(p, child, &path, depth + 1);
                }
            }
            for fi in &node.files {
                p.push_file(*fi, depth);
            }
        }
        emit(self, &top, "", 0);
    }

    /// The files found, once the search is done (tests).
    #[cfg(test)]
    pub fn result_paths(&self) -> Option<Vec<String>> {
        (!self.searching && self.last_search.is_some()).then(|| self.results.iter().map(|f| f.path.clone()).collect())
    }

    #[cfg(test)]
    pub fn set_skip_ignored(&mut self, on: bool, cx: &mut Context<Self>) {
        self.skip_ignored = on;
        self.run_search(cx);
    }

    /// The rows as shown: (indent, folder label or file path) (tests).
    #[cfg(test)]
    pub fn shown_rows(&self) -> Vec<(usize, String)> {
        self.rows
            .iter()
            .zip(&self.depth)
            .filter_map(|(r, d)| match r {
                Row::Dir(i) => Some((*d, format!("{}/", self.dirs[*i].label))),
                Row::File(fi) => Some((*d, self.results[*fi].path.clone())),
                Row::Match(..) => None,
            })
            .collect()
    }

    /// The list or the tree.
    pub(crate) fn set_tree(&mut self, tree: bool, cx: &mut Context<Self>) {
        self.tree = tree;
        self.selected = None;
        self.rebuild_rows();
        cx.notify();
    }

    fn counts(&self) -> (usize, usize) {
        let files = self.results.iter().filter(|f| !f.dismissed && f.matches.iter().any(|m| !m.dismissed)).count();
        let matches = self.results.iter().filter(|f| !f.dismissed).map(|f| f.matches.iter().filter(|m| !m.dismissed).count()).sum();
        (matches, files)
    }

    fn dismiss(&mut self, row: Row, cx: &mut Context<Self>) {
        let pos = self.rows.iter().position(|r| *r == row);
        match row {
            Row::Dir(d) => {
                let Some(prefix) = self.dirs.get(d).map(|t| format!("{}/", t.path)) else { return };
                for f in self.results.iter_mut().filter(|f| f.path.starts_with(&prefix)) {
                    f.dismissed = true;
                }
            }
            Row::File(fi) => self.results[fi].dismissed = true,
            Row::Match(fi, mi) => {
                self.results[fi].matches[mi].dismissed = true;
                if self.results[fi].matches.iter().all(|m| m.dismissed) {
                    self.results[fi].dismissed = true;
                }
            }
        }
        self.rebuild_rows();
        if let Some(p) = pos {
            self.selected = self.rows.get(p.min(self.rows.len().saturating_sub(1))).copied();
        }
        cx.notify();
    }

    fn open(&self, row: Row, cx: &mut Context<Self>) {
        match row {
            Row::Dir(_) => {}
            Row::File(fi) => {
                let f = &self.results[fi];
                let first = f.matches.iter().find(|m| !m.dismissed);
                cx.emit(Request::OpenAt { path: f.abs.clone(), line: first.map(|m| m.line).unwrap_or(0), cols: first.map(|m| m.cols.clone()).unwrap_or(0..0) });
            }
            Row::Match(fi, mi) => {
                let (f, m) = (&self.results[fi], &self.results[fi].matches[mi]);
                cx.emit(Request::OpenAt { path: f.abs.clone(), line: m.line, cols: m.cols.clone() });
            }
        }
    }

    /// Builds new contents for the given matches (only non-dismissed ones).
    fn plan(&self, only: Option<Row>, cx: &App) -> Result<ReplacePlan, String> {
        let Some((query, opts, _, _)) = self.last_search.clone() else { return Err("Run a search first".into()) };
        let re = Self::matcher(&query, opts)?;
        let replacement = self.replace.read(cx).text();
        let mut plan = ReplacePlan { files: Vec::new(), skipped: Vec::new() };
        for (fi, f) in self.results.iter().enumerate() {
            if f.dismissed {
                continue;
            }
            let keep: HashSet<usize> = f
                .matches
                .iter()
                .enumerate()
                .filter(|(mi, m)| !m.dismissed && in_scope(only, &self.dirs, fi, *mi, &f.path))
                .map(|(_, m)| m.offset)
                .collect();
            if keep.is_empty() {
                continue;
            }
            let path = f.abs.clone();
            if stamp(&path) != f.stamp {
                plan.skipped.push(f.path.clone());
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                plan.skipped.push(f.path.clone());
                continue;
            };
            let (out, count) = replace_kept(&content, &re, &keep, &replacement, opts.regex);
            if count > 0 {
                plan.files.push((path, out, count));
            }
        }
        Ok(plan)
    }

    fn do_replace(&mut self, only: Option<Row>, cx: &mut Context<Self>) {
        match self.plan(only, cx) {
            Ok(plan) if plan.files.is_empty() => cx.emit(Request::Error("Nothing to replace".into())),
            Ok(plan) => {
                self.pending_scope = Some(only);
                cx.emit(SearchEvent::Replace(plan))
            }
            Err(e) => cx.emit(Request::Error(e)),
        }
    }

    pub fn replace_all(&mut self, cx: &mut Context<Self>) {
        self.do_replace(None, cx);
    }

    /// Called by the workspace after a replacement was applied: replaced matches go away,
    /// dismissed ones stay hidden (and untouched).
    pub fn after_replace(&mut self, replaced: &[PathBuf], cx: &mut Context<Self>) {
        let scope = self.pending_scope.take().flatten();
        let dirs = std::mem::take(&mut self.dirs);
        for (fi, f) in self.results.iter_mut().enumerate() {
            if !replaced.contains(&f.abs) {
                continue;
            }
            let mut mi = 0;
            f.matches.retain(|m| {
                let covered = in_scope(scope, &dirs, fi, mi, &f.path);
                mi += 1;
                m.dismissed || !covered
            });
            // Offsets are stale now; another replace in this file needs a fresh search.
            f.stamp = None;
            if f.matches.iter().all(|m| m.dismissed) {
                f.dismissed = true;
            }
        }
        self.rebuild_rows();
        cx.notify();
    }

    fn move_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let cur = self.selected.and_then(|s| self.rows.iter().position(|r| *r == s));
        let next = match cur {
            Some(c) => (c as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize,
            None => 0,
        };
        self.selected = Some(self.rows[next]);
        self.scroll.scroll_to_item(next, ScrollStrategy::Top);
        cx.notify();
    }

    fn set_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        let fi = match self.selected {
            Some(Row::File(fi)) | Some(Row::Match(fi, _)) => fi,
            Some(Row::Dir(d)) => {
                if let Some(t) = self.dirs.get(d) {
                    let path = t.path.clone();
                    if collapsed { self.folded.insert(path.clone()) } else { self.folded.remove(&path) };
                    self.rebuild_rows();
                    self.selected = self.dirs.iter().position(|t| t.path == path).map(Row::Dir);
                }
                return cx.notify();
            }
            None => return,
        };
        self.results[fi].collapsed = collapsed;
        self.selected = Some(Row::File(fi));
        self.rebuild_rows();
        cx.notify();
    }

    fn toggle(&mut self, which: u8, cx: &mut Context<Self>) {
        match which {
            0 => self.opts.case = !self.opts.case,
            1 => self.opts.word = !self.opts.word,
            _ => self.opts.regex = !self.opts.regex,
        }
        self.run_search(cx);
    }

    // ------------------------------------------------------------ rendering

    fn toggle_button(&self, id: &'static str, label: &'static str, on: bool, which: u8, tip: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        crate::findbar::option_toggle(id, label, on, tip).on_click(cx.listener(move |p, _, _, cx| p.toggle(which, cx)))
    }

    fn input_box(&self, ed: &Entity<Editor>, window: &Window, cx: &App) -> Div {
        let focused = ed.read(cx).is_focused(window);
        ui::field(ed.clone(), focused).flex_1().pr(px(4.))
    }

    /// A folder of the tree: folded, or unfolded.
    fn toggle_dir(&mut self, d: usize) {
        if let Some(t) = self.dirs.get(d) {
            let path = t.path.clone();
            if !self.folded.remove(&path) {
                self.folded.insert(path.clone());
            }
            self.rebuild_rows();
            self.selected = self.dirs.iter().position(|t| t.path == path).map(Row::Dir);
        }
    }

    fn render_row(&self, ix: usize, focused: bool, replacement: &str, cx: &mut Context<Self>) -> AnyElement {
        let row = self.rows[ix];
        let indent = self.depth.get(ix).copied().unwrap_or(0) as f32 * 12.;
        let selected = self.selected == Some(row);
        let base = ui::row(("search-row", ix), selected, focused)
            // File and folder rows span the panel (their count sits at its edge); a match keeps its own width, so its text runs to the edge.
            .when(!matches!(row, Row::Match(..)), |d| d.w_full())
            .group("srow")
            .on_click(cx.listener(move |p, _, window, cx| {
                window.focus(&p.results_focus, cx);
                p.selected = Some(row);
                match row {
                    Row::Dir(d) => p.toggle_dir(d),
                    Row::File(fi) => {
                        p.results[fi].collapsed = !p.results[fi].collapsed;
                        p.rebuild_rows();
                    }
                    Row::Match(..) => p.open(row, cx),
                }
                cx.notify();
            }));
        let actions = div()
            .flex()
            .flex_none()
            .gap(px(2.))
            .invisible()
            .group_hover("srow", |s| s.visible())
            .when(self.show_replace, |d| {
                d.child(ui::icon_button(("srow-replace", ix), "check").on_click(cx.listener(move |p, _, _, cx| {
                    cx.stop_propagation();
                    p.do_replace(Some(row), cx);
                })))
            })
            .child(ui::icon_button(("srow-dismiss", ix), "close").on_click(cx.listener(move |p, _, _, cx| {
                cx.stop_propagation();
                p.dismiss(row, cx);
            })));
        match row {
            Row::Dir(d) => {
                let t = &self.dirs[d];
                let path = t.path.clone();
                base.pl(px(6. + indent))
                    .debug_selector(move || format!("search-dir-{path}"))
                    .child(ui::small_icon(if self.folded.contains(&t.path) { "chevron-right" } else { "chevron-down" }, theme::fg_muted()).size(px(10.)))
                    .child(ui::small_icon("folder", theme::fg_dim()))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(t.label.clone()))
                    .child(actions)
                    .child(ui::count(t.count.to_string()))
                    .into_any_element()
            }
            Row::File(fi) => {
                let f = &self.results[fi];
                let count = f.matches.iter().filter(|m| !m.dismissed).count();
                let tree = self.tree;
                base.pl(px(6. + indent))
                    .tooltip(ui::tooltip_text(f.path.clone()))
                    .child(ui::small_icon(if f.collapsed { "chevron-right" } else { "chevron-down" }, theme::fg_muted()).size(px(10.)))
                    .child(ui::file_icon(ui::file_name(&f.path)))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(div().text_color(theme::fg()).child(ui::file_name(&f.path).to_string()))
                            // In the tree its folder is above it.
                            .when(!tree, |d| d.child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(ui::file_dir(&f.path).to_string()))),
                    )
                    .child(actions)
                    .child(ui::count(count.to_string()))
                    .into_any_element()
            }
            Row::Match(fi, mi) => {
                let m = &self.results[fi].matches[mi];
                let hl = m.preview_hl.clone();
                let (before, matched, after) = (&m.preview[..hl.start], &m.preview[hl.clone()], &m.preview[hl.end..]);
                let show_replace = self.show_replace && !replacement.is_empty();
                let mut text = String::new();
                let mut highlights = Vec::new();
                text.push_str(before);
                let mstart = text.len();
                text.push_str(matched);
                if show_replace {
                    highlights.push((mstart..text.len(), HighlightStyle { background_color: Some(theme::diff_del_char()), strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: Some(theme::fg_dim()) }), ..Default::default() }));
                    let rs = text.len();
                    text.push_str(replacement);
                    highlights.push((rs..text.len(), HighlightStyle { background_color: Some(theme::diff_ins_char()), ..Default::default() }));
                } else {
                    highlights.push((mstart..text.len(), HighlightStyle { background_color: Some(theme::find_match()), color: Some(theme::fg()), ..Default::default() }));
                }
                text.push_str(after);
                base.pl(px(34. + indent - if self.tree { 12. } else { 0. }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(theme::mono_font())
                            .text_size(theme::text_md())
                            .text_color(theme::fg_dim())
                            .child(StyledText::new(text).with_highlights(highlights)),
                    )
                    .child(actions)
                    .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{}", m.line + 1)))
                    .into_any_element()
            }
        }
    }
}

/// Replaces only the matches whose byte offset is in `keep` (dismissed ones are left alone).
fn replace_kept(content: &str, re: &Regex, keep: &HashSet<usize>, replacement: &str, use_captures: bool) -> (String, usize) {
    let mut out = String::with_capacity(content.len());
    let (mut last, mut count, mut line_start) = (0, 0, 0);
    for line in content.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let body = body.strip_suffix('\r').unwrap_or(body);
        for caps in re.captures_iter(body) {
            let m = caps.get(0).unwrap();
            let offset = line_start + m.start();
            if !keep.contains(&offset) || m.start() == m.end() {
                continue;
            }
            out.push_str(&content[last..offset]);
            if use_captures {
                caps.expand(replacement, &mut out);
            } else {
                out.push_str(replacement);
            }
            last = line_start + m.end();
            count += 1;
        }
        line_start += line.len();
    }
    out.push_str(&content[last..]);
    (out, count)
}

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let md = std::fs::metadata(path).ok()?;
    Some((md.len(), md.modified().ok()?))
}

const MAX_MATCHES: usize = 20_000;

fn search_files(root: &Path, files: &[&String], re: &Regex) -> (Vec<FileResult>, bool) {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    let chunk = files.len().div_ceil(threads).max(1);
    let mut results: Vec<FileResult> = std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| s.spawn(move || part.iter().filter_map(|f| search_file(root, f, re)).collect::<Vec<_>>()))
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    results.sort_by(|a, b| a.path.cmp(&b.path));
    let mut total = 0;
    let mut truncated = false;
    results.retain(|r| {
        if total >= MAX_MATCHES {
            truncated = true;
            return false;
        }
        total += r.matches.len();
        true
    });
    (results, truncated)
}

/// Every file under `root` (git-ignored ones too; not git's own folders), for a search that
/// asks for them.
fn every_file(root: &Path, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            if entry.file_name() == ".git" {
                continue;
            }
            let Ok(t) = entry.file_type() else { continue };
            if t.is_dir() {
                stack.push(entry.path());
            } else if t.is_file()
                && let Ok(rel) = entry.path().strip_prefix(root)
            {
                out.push(rel.to_string_lossy().to_string());
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

fn search_file(root: &Path, rel: &str, re: &Regex) -> Option<FileResult> {
    let path = root.join(rel);
    let md = std::fs::metadata(&path).ok()?;
    if !md.is_file() || md.len() > 5_000_000 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return None;
    }
    let content = String::from_utf8(bytes).ok()?;
    // `.env` values stay hidden in results too.
    let env = crate::secrets::is_env_path(&path);
    let mut matches = Vec::new();
    let mut line_start = 0;
    for (line_no, line) in content.split_inclusive('\n').enumerate() {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let body = body.strip_suffix('\r').unwrap_or(body);
        for m in re.find_iter(body) {
            if m.start() == m.end() {
                continue;
            }
            let c0 = body[..m.start()].chars().count();
            let c1 = c0 + body[m.start()..m.end()].chars().count();
            // Preview: trim leading whitespace and keep some context around long lines.
            let mut pstart = body.len() - body.trim_start().len();
            if m.start() < pstart || m.start() - pstart > 40 {
                pstart = m.start().saturating_sub(30);
            }
            while !body.is_char_boundary(pstart) {
                pstart -= 1;
            }
            let mut pend = (m.end() + 120).min(body.len());
            while !body.is_char_boundary(pend) {
                pend += 1;
            }
            let prefix = if pstart > 0 && body[..pstart].trim().len() > 0 { "…" } else { "" };
            let shown = if env { std::borrow::Cow::Owned(crate::secrets::mask_line(body)) } else { std::borrow::Cow::Borrowed(body) };
            let preview = format!("{prefix}{}", &shown[pstart..pend]);
            let off = prefix.len();
            matches.push(Match {
                line: line_no,
                cols: c0..c1,
                offset: line_start + m.start(),
                preview_hl: off + m.start() - pstart..off + m.end() - pstart,
                preview,
                dismissed: false,
            });
            if matches.len() >= 5000 {
                break;
            }
        }
        line_start += line.len();
    }
    let stamp = md.modified().ok().map(|t| (md.len(), t));
    (!matches.is_empty()).then(|| FileResult { path: rel.to_string(), abs: path, stamp, matches, collapsed: false, dismissed: false })
}

/// `name` as a glob that matches only itself: a backslash before each character that means
/// something in one (`a[1]` → `a\[1\]`).
fn escape_glob(name: &str) -> String {
    name.chars().fold(String::new(), |mut out, c| {
        if "\\*?[]{},".contains(c) {
            out.push('\\');
        }
        out.push(c);
        out
    })
}

/// The comma-separated parts of a filter, leaving a comma after a backslash in its part.
fn split_globs(spec: &str) -> Vec<String> {
    let (mut parts, mut cur, mut chars) = (Vec::new(), String::new(), spec.chars());
    while let Some(c) = chars.next() {
        match c {
            ',' => parts.push(std::mem::take(&mut cur)),
            '\\' => {
                cur.push(c);
                cur.extend(chars.next());
            }
            c => cur.push(c),
        }
    }
    parts.push(cur);
    parts
}

/// Turns "*.ts, src/**/x, dist" into matchers. A pattern without "/" matches at any depth,
/// and a folder name also matches everything inside it. A backslash makes the next character plain.
fn globs(spec: &str) -> Vec<Regex> {
    split_globs(spec)
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .filter_map(|g| {
            let g = g.trim_start_matches("./").trim_end_matches('/');
            let mut re = String::new();
            let mut chars = g.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => re.push_str(&regex::escape(&chars.next().unwrap_or('\\').to_string())),
                    '*' if chars.peek() == Some(&'*') => {
                        chars.next();
                        if chars.peek() == Some(&'/') {
                            chars.next();
                            re.push_str("(?:.*/)?");
                        } else {
                            re.push_str(".*");
                        }
                    }
                    '*' => re.push_str("[^/]*"),
                    '?' => re.push_str("[^/]"),
                    '{' => re.push_str("(?:"),
                    '}' => re.push(')'),
                    ',' => re.push('|'),
                    c => re.push_str(&regex::escape(&c.to_string())),
                }
            }
            let anchor = if g.contains('/') { "^" } else { "(?:^|/)" };
            Regex::new(&format!("{anchor}{re}(?:/|$)")).ok()
        })
        .collect()
}

impl Focusable for SearchPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SearchPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let results_focused = self.results_focus.is_focused(window);
        let (matches, files) = self.counts();
        let replacement = self.replace.read(cx).text();
        let summary = if let Some(e) = &self.error {
            e.clone()
        } else if self.searching {
            "Searching…".into()
        } else if matches > 0 {
            format!("{matches} result{} in {files} file{}{}", if matches == 1 { "" } else { "s" }, if files == 1 { "" } else { "s" }, if self.truncated { " (truncated)" } else { "" })
        } else {
            String::new()
        };
        let rows_count = self.rows.len();
        let show_filters = !ui::is_folded("search.filters");
        let show_results = !ui::is_folded("search.results");
        let can_reset = self.opts != Options::default() || !self.include.read(cx).text().is_empty() || !self.exclude.read(cx).text().is_empty();

        div()
            .key_context("SearchPanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(|p, _: &ToggleCase, _, cx| p.toggle(0, cx)))
            .on_action(cx.listener(|p, _: &ToggleWord, _, cx| p.toggle(1, cx)))
            .on_action(cx.listener(|p, _: &ToggleRegex, _, cx| p.toggle(2, cx)))
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .pl(px(4.))
                    .pr(px(8.))
                    .pt(px(8.))
                    .gap(px(2.))
                    .child(
                        div()
                            .id("toggle-replace")
                            .flex()
                            .justify_center()
                            .w(px(16.))
                            .pt(px(6.))
                            .rounded(theme::r_sm())
                            .hover(|s| s.bg(theme::ghost_hover()))
                            .on_click(cx.listener(|p, _, _, cx| {
                                p.show_replace = !p.show_replace;
                                cx.notify();
                            }))
                            .child(ui::small_icon(if self.show_replace { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(10.))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                self.input_box(&self.query, window, cx)
                                    .child(self.toggle_button("opt-case", "Aa", self.opts.case, 0, "Match Case (⌥⌘C)", cx))
                                    .child(self.toggle_button("opt-word", "ab", self.opts.word, 1, "Match Whole Word (⌥⌘W)", cx))
                                    .child(self.toggle_button("opt-regex", ".*", self.opts.regex, 2, "Use Regular Expression (⌥⌘R)", cx)),
                            )
                            .when(self.show_replace, |d| {
                                d.child(
                                    div().flex().gap(px(2.)).child(self.input_box(&self.replace, window, cx)).child(
                                        ui::icon_button("replace-all", "check")
                                            .tooltip(ui::tooltip("Replace All (Enter in replace box)"))
                                            .on_click(cx.listener(|p, _, _, cx| p.replace_all(cx))),
                                    ),
                                )
                            })
                    ),
            )
            .child({
                let panel = cx.entity().downgrade();
                let filters_on = !self.include.read(cx).text().is_empty() || !self.exclude.read(cx).text().is_empty();
                ui::fold_caption("search.filters", "Files to include / exclude", {
                    let panel = panel.clone();
                    move |_, cx| {
                        panel.update(cx, |_, cx| cx.notify()).ok();
                    }
                })
                .when(!show_filters && filters_on, |d| d.child(ui::pill("on", theme::accent_text())))
            })
            .when(show_filters, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(4.))
                        .px(px(8.))
                        .pb(px(4.))
                        .child(ui::label("Files to include"))
                        .child(div().flex().child(self.input_box(&self.include, window, cx)))
                        .child(ui::label("Files to exclude"))
                        .child(div().flex().child(self.input_box(&self.exclude, window, cx)))
                        .child(
                            // On by default: build output, dist, coverage, dependencies… stay out.
                            div()
                                .id("search-skip-ignored")
                                .debug_selector(|| "search-skip-ignored".into())
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .pt(px(2.))
                                .text_size(theme::text_sm())
                                .text_color(theme::fg_dim())
                                .hover(|s| s.text_color(theme::fg()))
                                .tooltip(ui::tooltip("Leave out what git ignores (build output, dist, coverage, dependencies). Off: search every file."))
                                .on_click(cx.listener(|p, _, _, cx| {
                                    p.skip_ignored = !p.skip_ignored;
                                    p.run_search(cx);
                                }))
                                .child(ui::small_icon(if self.skip_ignored { "check" } else { "close" }, if self.skip_ignored { theme::success() } else { theme::fg_muted() }))
                                .child("Skip git-ignored files"),
                        ),
                )
            })
            .child(
                ui::fold_caption("search.results", "Results", {
                    let panel = cx.entity().downgrade();
                    move |_, cx| {
                        panel.update(cx, |_, cx| cx.notify()).ok();
                    }
                })
                .group("search-caption")
                .child(div().flex_1())
                // A button's click stops there, so it does not also fold the section.
                .child(
                    div()
                        .flex()
                        .child(ui::icon_button("search-tree", if self.tree { "list-flat" } else { "list-tree" }).tooltip(ui::tooltip(if self.tree { "View as List" } else { "View as Tree" })).on_click(cx.listener(|p, _, _, cx| {
                            cx.stop_propagation();
                            let tree = !p.tree;
                            p.set_tree(tree, cx);
                        })))
                        .child(ui::icon_button("search-refresh", "refresh").tooltip(ui::tooltip("Search again")).on_click(cx.listener(|p, _, _, cx| {
                            cx.stop_propagation();
                            p.run_search(cx)
                        })))
                        .child(ui::icon_button("search-clear", "close").tooltip(ui::tooltip("Clear Search")).on_click(cx.listener(|p, _, _, cx| {
                            cx.stop_propagation();
                            p.query.update(cx, |q, cx| q.set_text("", cx));
                            p.run_search(cx);
                        })))
                        .child(ui::icon_button("search-collapse", "minus").tooltip(ui::tooltip("Collapse All")).on_click(cx.listener(|p, _, _, cx| {
                            cx.stop_propagation();
                            let collapse = p.results.iter().any(|f| !f.collapsed) || (p.tree && p.folded.is_empty() && !p.dirs.is_empty());
                            for f in &mut p.results {
                                f.collapsed = collapse;
                            }
                            // The tree folds to its top folders.
                            if p.tree {
                                p.folded = if collapse { p.dirs.iter().map(|t| t.path.clone()).collect() } else { HashSet::new() };
                            }
                            p.rebuild_rows();
                            cx.notify();
                        }))),
                ),
            )
            .when(show_results, |d| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(8.))
                        .pb(px(4.))
                        .text_size(theme::text_sm())
                        .text_color(if self.error.is_some() { theme::danger() } else { theme::fg_muted() })
                        .child(summary),
                )
            })
            .when(show_results, |d| d.child(
                div()
                    .key_context("SearchResults ListPanel")
                    .track_focus(&self.results_focus)
                    .on_action(cx.listener(|p, _: &ResultDown, _, cx| p.move_sel(1, cx)))
                    .on_action(cx.listener(|p, _: &ResultUp, _, cx| p.move_sel(-1, cx)))
                    .on_action(cx.listener(|p, _: &OpenResult, _, cx| {
                        match p.selected {
                            Some(Row::Dir(d)) => {
                                p.toggle_dir(d);
                                cx.notify();
                            }
                            Some(Row::File(fi)) => {
                                p.results[fi].collapsed = !p.results[fi].collapsed;
                                p.rebuild_rows();
                                cx.notify();
                            }
                            Some(r) => p.open(r, cx),
                            None => {}
                        }
                    }))
                    .on_action(cx.listener(|p, _: &DismissResult, _, cx| {
                        if let Some(r) = p.selected {
                            p.dismiss(r, cx);
                        }
                    }))
                    .on_action(cx.listener(|p, _: &ReplaceResult, _, cx| {
                        if let Some(r) = p.selected {
                            p.do_replace(Some(r), cx);
                        }
                    }))
                    .on_action(cx.listener(|_, _: &Delete, w, cx| w.dispatch_action(Box::new(DismissResult), cx)))
                    .on_action(cx.listener(|_, _: &Preview, w, cx| w.dispatch_action(Box::new(OpenResult), cx)))
                    .on_action(cx.listener(|p, _: &CollapseFile, _, cx| p.set_collapsed(true, cx)))
                    .on_action(cx.listener(|p, _: &ExpandFile, _, cx| p.set_collapsed(false, cx)))
                    .on_action(cx.listener(|p, _: &FocusQuery, window, cx| p.focus_query(window, cx)))
                    .flex_1()
                    .min_h_0()
                    .child(if rows_count == 0 && !self.searching && self.error.is_none() {
                        // Nothing to list: say what to do next.
                        let (title, hint) = match &self.last_search {
                            Some((q, ..)) => (format!("No results for “{q}”"), "Check the include and exclude filters, or turn off match case."),
                            None => ("Search every file".to_string(), "Type above. Results update as you type."),
                        };
                        div()
                            .id("search-empty")
                            .debug_selector(|| "search-empty".into())
                            .size_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(8.))
                            .px(px(16.))
                            .text_center()
                            .text_size(theme::text_md())
                            .text_color(theme::fg_muted())
                            .child(div().text_size(theme::text_lg()).font_weight(FontWeight::MEDIUM).text_color(theme::fg_bright()).child(title))
                            .child(hint)
                            .when(self.last_search.is_some() && can_reset, |d| {
                                d.child(ui::button("search-reset", "Reset options and filters", None, ui::Btn::Secondary).on_click(cx.listener(|p, _, _, cx| {
                                    p.opts = Options::default();
                                    p.include.update(cx, |e, cx| e.set_text("", cx));
                                    p.exclude.update(cx, |e, cx| e.set_text("", cx));
                                    p.run_search(cx);
                                })))
                            })
                            .into_any_element()
                    } else {
                        crate::ui::scrolled(uniform_list(
                            "search-results",
                            rows_count,
                            cx.processor(move |p, range: Range<usize>, _window, cx| {
                                range.map(|ix| p.render_row(ix, results_focused, &replacement, cx)).collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(), &self.scroll)
                        .into_any_element()
                    }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Options, SearchPanel, escape_glob, globs, replace_kept};
    use std::collections::HashSet;

    #[test]
    fn globs_match_like_vscode() {
        let g = globs("*.ts, dist, src/**/ui");
        assert!(g[0].is_match("src/a/b.ts"));
        assert!(!g[0].is_match("src/a/b.tsx"));
        assert!(g[1].is_match("dist/x.js"));
        assert!(g[1].is_match("pkg/dist/x.js"));
        assert!(g[2].is_match("src/components/ui/a.tsx"));
        assert!(!g[2].is_match("lib/ui/a.tsx"));
    }

    #[test]
    fn a_folder_name_with_glob_characters_matches_only_itself() {
        for name in ["a[1]", "src/{x,y}/b?", "a*b", "back\\slash"] {
            let esc = escape_glob(name);
            let g = globs(&esc);
            assert_eq!(g.len(), 1, "{esc}");
            assert!(g[0].is_match(&format!("{name}/f.txt")), "{esc}");
            assert!(g[0].is_match(&format!("pkg/{name}/f.txt")) || name.contains('/'), "{esc}");
        }
        assert!(!globs(&escape_glob("a*b"))[0].is_match("aXXb/f.txt"));
        assert!(!globs(&escape_glob("b?"))[0].is_match("bx/f.txt"));
        // Two filters, one with a comma in its name.
        let g = globs(&format!("{}, dist", escape_glob("a,b")));
        assert_eq!(g.len(), 2);
        assert!(g[0].is_match("a,b/f") && !g[0].is_match("a/f"));
    }

    #[test]
    fn word_and_case_options() {
        let re = SearchPanel::matcher("sum", Options { case: false, word: true, regex: false }).unwrap();
        assert!(re.is_match("let SUM = 1"));
        assert!(!re.is_match("summary"));
        let re = SearchPanel::matcher("Sum", Options { case: true, word: false, regex: false }).unwrap();
        assert!(!re.is_match("sum"));
    }

    #[test]
    fn replace_skips_dismissed_matches() {
        let content = "foo bar\nfoo foo\n";
        let re = SearchPanel::matcher("foo", Options::default()).unwrap();
        // Keep the 1st and 3rd match (offsets 0 and 12); the 2nd (8) was dismissed.
        let keep: HashSet<usize> = [0, 12].into_iter().collect();
        let (out, n) = replace_kept(content, &re, &keep, "X", false);
        assert_eq!(out, "X bar\nfoo X\n");
        assert_eq!(n, 2);
        let re = SearchPanel::matcher(r"(\w+) bar", Options { regex: true, ..Default::default() }).unwrap();
        let (out, _) = replace_kept(content, &re, &[0].into_iter().collect(), "$1-baz", true);
        assert_eq!(out, "foo-baz\nfoo foo\n");
    }
}
