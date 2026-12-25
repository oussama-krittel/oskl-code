//! Explorer: a lazily loaded file tree with git status colors, and the usual file operations
//! (new, rename, delete to Trash, cut/copy/paste, duplicate, reveal in Finder) from the
//! right-click menu or the keyboard.

use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::repo::Repo;
use crate::request::Request;
use crate::{theme, ui};
use gpui::prelude::*;
use gpui::*;
// Sizes follow the interface zoom.
use crate::ui::px;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

#[path = "docs_tree.rs"]
mod docs_tree;

actions!(
    file_tree,
    [
        Down, Up, ExtendDown, ExtendUp, SelectAll, SelectOne, Expand, Collapse, Open, Top, Bottom, NewFile, NewFolder, Rename, CollapseAll, Delete, CopyFile, CutFile, PasteFile,
        Duplicate, CopyPath, CopyRelativePath, RevealInFinder, OpenInDefaultApp,
    ]
);

pub fn bind_keys() {
    // Off while a name box is open, so typing a name doesn't trigger the one-letter keys.
    let c = Some("FileTree && !naming");
    crate::keybindings::collect([
        crate::keybindings::kb("{down}", Down, c),
        crate::keybindings::kb("down", Down, c),
        crate::keybindings::kb("{up}", Up, c),
        crate::keybindings::kb("up", Up, c),
        crate::keybindings::kb("shift-down", ExtendDown, c),
        crate::keybindings::kb("shift-up", ExtendUp, c),
        crate::keybindings::kb("cmd-a", SelectAll, c),
        crate::keybindings::kb("escape", SelectOne, c),
        crate::keybindings::kb("{right}", Expand, c),
        crate::keybindings::kb("right", Expand, c),
        crate::keybindings::kb("{left}", Collapse, c),
        crate::keybindings::kb("left", Collapse, c),
        crate::keybindings::kb("enter", Open, c),
        crate::keybindings::kb("o", Open, c),
        crate::keybindings::kb("space", Open, c),
        crate::keybindings::kb("g", Top, c),
        crate::keybindings::kb("shift-g", Bottom, c),
        crate::keybindings::kb("a", NewFile, c),
        crate::keybindings::kb("shift-a", NewFolder, c),
        crate::keybindings::kb("r", Rename, c),
        crate::keybindings::kb("f2", Rename, c),
        crate::keybindings::kb("shift-h", CollapseAll, c),
        crate::keybindings::kb("cmd-backspace", Delete, c),
        crate::keybindings::kb("delete", Delete, c),
        crate::keybindings::kb("cmd-c", CopyFile, c),
        crate::keybindings::kb("cmd-x", CutFile, c),
        crate::keybindings::kb("cmd-v", PasteFile, c),
        crate::keybindings::kb("cmd-d", Duplicate, c),
        crate::keybindings::kb("alt-cmd-c", CopyPath, c),
        crate::keybindings::kb("alt-cmd-shift-c", CopyRelativePath, c),
        crate::keybindings::kb("alt-cmd-r", RevealInFinder, c),
    ]);
}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
}

#[derive(Clone)]
struct Row {
    entry: Entry,
    depth: usize,
    expanded: bool,
    /// The name box of a file/folder being created.
    pending: bool,
}

#[derive(Clone, PartialEq)]
enum EditKind {
    NewFile,
    NewFolder,
    Rename(PathBuf),
}

/// The name box shown in the tree while creating or renaming.
struct Inline {
    kind: EditKind,
    dir: PathBuf,
    input: Entity<Editor>,
    _subs: Vec<Subscription>,
}

type MenuAct = fn(&mut FileTree, &mut Window, &mut Context<FileTree>);
type MenuItem = (&'static str, &'static str, bool, MenuAct);

pub struct FileTree {
    focus: FocusHandle,
    root: PathBuf,
    repo: Entity<Repo>,
    /// Folders added to the workspace: more roots under the project's.
    extra: Vec<PathBuf>,
    /// Every repository in the workspace (a file's git colors come from the innermost one).
    repos: Vec<Entity<Repo>>,
    _repo_subs: Vec<Subscription>,
    expanded: HashSet<PathBuf>,
    children: HashMap<PathBuf, Vec<Entry>>,
    rows: Vec<Row>,
    selected: Option<PathBuf>,
    /// Several picked (⌘-click, ⇧-click): all of them, `selected` among them. It counts only
    /// while `selected` is one of them, so whatever selects another entry ends it.
    marked: HashSet<PathBuf>,
    /// Where a ⇧-click's range starts.
    anchor: Option<PathBuf>,
    scroll: UniformListScrollHandle,
    editing: Option<Inline>,
    /// Files copied (false) or cut (true) for the next paste.
    clip: Option<(Vec<PathBuf>, bool)>,
    /// Right-click menu: where, and for which entry (the root for empty space).
    menu: Option<(Point<Pixels>, PathBuf)>,
    /// "Select for Compare": the file a second one is compared with.
    compare: Option<PathBuf>,
    /// The Docs tab: only the files its rules keep.
    docs: Option<docs_tree::Docs>,
    _observe: Subscription,
}

impl EventEmitter<Request> for FileTree {}

impl FileTree {
    pub fn new(repo: Entity<Repo>, cx: &mut Context<Self>) -> Self {
        let root = repo.read(cx).root.clone();
        let observe = cx.observe(&repo, |_, _, cx| cx.notify());
        let mut tree = Self {
            focus: cx.focus_handle(),
            root: root.clone(),
            repos: vec![repo.clone()],
            repo,
            extra: Vec::new(),
            _repo_subs: Vec::new(),
            expanded: HashSet::from([root]),
            children: HashMap::new(),
            rows: Vec::new(),
            selected: None,
            marked: HashSet::new(),
            anchor: None,
            scroll: UniformListScrollHandle::new(),
            editing: None,
            clip: None,
            menu: None,
            compare: None,
            docs: None,
            _observe: observe,
        };
        tree.rebuild();
        tree
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    #[cfg(test)]
    pub(crate) fn select(&mut self, path: PathBuf) {
        self.selected = Some(path);
    }

    #[cfg(test)]
    pub(crate) fn naming_input(&self) -> Option<Entity<Editor>> {
        self.editing.as_ref().map(|e| e.input.clone())
    }

    #[cfg(test)]
    pub(crate) fn naming_text(&self, cx: &App) -> Option<String> {
        self.editing.as_ref().map(|e| e.input.read(cx).text())
    }

    #[cfg(test)]
    pub(crate) fn row_names(&self) -> Vec<(usize, String)> {
        self.rows.iter().map(|r| (r.depth, r.entry.name.clone())).collect()
    }

    fn load_dir(&mut self, dir: &Path) -> &Vec<Entry> {
        // (The documents are all known, from the project's list of files.)
        if self.docs.is_some() {
            return self.children.entry(dir.to_path_buf()).or_default();
        }
        if !self.children.contains_key(dir) {
            self.children.insert(dir.to_path_buf(), Self::entries(dir));
        }
        &self.children[dir]
    }

    /// What a folder has: folders first (whether each is one).
    pub fn listing(dir: &Path) -> Vec<(PathBuf, bool)> {
        Self::entries(dir).into_iter().map(|e| (e.path, e.is_dir)).collect()
    }

    fn entries(dir: &Path) -> Vec<Entry> {
        let mut entries: Vec<Entry> = std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().to_string();
                        if name == ".git" || name == ".DS_Store" {
                            return None;
                        }
                        let path = e.path();
                        let is_dir = path.is_dir();
                        Some(Entry { path, name, is_dir })
                    })
                    .collect()
            })
            .unwrap_or_default();
        sort(&mut entries);
        entries
    }

    /// The workspace's folders or repositories changed.
    pub fn set_workspace(&mut self, extra: Vec<PathBuf>, repos: Vec<Entity<Repo>>, cx: &mut Context<Self>) {
        for r in extra.iter().filter(|r| !self.extra.contains(r)) {
            self.expanded.insert(r.clone());
        }
        self._repo_subs = repos.iter().filter(|r| **r != self.repo).map(|r| cx.observe(r, |_, _, cx| cx.notify())).collect();
        self.repos = repos;
        self.extra = extra;
        self.rebuild();
        cx.notify();
    }

    /// The project folder, then the added ones.
    fn roots(&self) -> Vec<PathBuf> {
        std::iter::once(self.root.clone()).chain(self.extra.iter().cloned()).collect()
    }

    fn is_root(&self, p: &Path) -> bool {
        p == self.root || self.extra.iter().any(|r| r == p)
    }

    /// The root (project or added folder) a path is in.
    fn root_of(&self, p: &Path) -> PathBuf {
        self.roots().into_iter().filter(|r| p.starts_with(r)).max_by_key(|r| r.components().count()).unwrap_or_else(|| self.root.clone())
    }

    fn rebuild(&mut self) {
        let mut rows = Vec::new();
        for root in self.roots() {
            let expanded = self.expanded.contains(&root);
            let name = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| root.to_string_lossy().to_string());
            rows.push(Row { entry: Entry { path: root.clone(), name, is_dir: true }, depth: 0, expanded, pending: false });
            if expanded {
                self.push_children(&root, 1, &mut rows);
            }
        }
        self.rows = rows;
    }

    fn push_children(&mut self, dir: &Path, depth: usize, rows: &mut Vec<Row>) {
        if let Some(ed) = self.editing.as_ref().filter(|e| e.dir == dir && matches!(e.kind, EditKind::NewFile | EditKind::NewFolder)) {
            let is_dir = ed.kind == EditKind::NewFolder;
            rows.push(Row { entry: Entry { path: dir.join("\u{0}new"), name: String::new(), is_dir }, depth, expanded: false, pending: true });
        }
        let entries = self.load_dir(dir).clone();
        for entry in entries {
            let expanded = entry.is_dir && self.expanded.contains(&entry.path);
            let path = entry.path.clone();
            rows.push(Row { entry, depth, expanded, pending: false });
            if expanded {
                self.push_children(&path, depth + 1, rows);
            }
        }
    }

    /// Drops cached listings for these directories (after file system changes).
    pub fn invalidate(&mut self, dirs: &HashSet<PathBuf>, cx: &mut Context<Self>) {
        let mut changed = false;
        for d in dirs {
            changed |= self.children.remove(d).is_some();
        }
        if changed {
            self.rebuild();
            cx.notify();
        }
    }

    /// Re-reads these folders now (after our own changes, before the watcher catches up).
    fn refresh_dirs<'a>(&mut self, dirs: impl IntoIterator<Item = &'a Path>) {
        for d in dirs {
            // (The documents are listed again when the project's files are.)
            if self.docs.is_none() {
                self.children.remove(d);
            }
        }
        self.rebuild();
    }

    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) {
        let mut p = path.parent();
        while let Some(dir) = p {
            if !self.roots().iter().any(|r| dir.starts_with(r)) {
                break;
            }
            self.expanded.insert(dir.to_path_buf());
            p = dir.parent();
        }
        self.pick_only(path.to_path_buf());
        self.rebuild();
        if let Some(ix) = self.rows.iter().position(|r| r.entry.path == path) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn selected_ix(&self) -> Option<usize> {
        let sel = self.selected.as_ref()?;
        self.rows.iter().position(|r| &r.entry.path == sel)
    }

    /// Whether several are picked, not just the selected one.
    fn many(&self) -> bool {
        self.marked.len() > 1 && self.selected.as_ref().is_some_and(|s| self.marked.contains(s))
    }

    fn is_picked(&self, p: &Path) -> bool {
        self.selected.as_deref() == Some(p) || self.many() && self.marked.contains(p)
    }

    /// Everything picked that's on screen, in the tree's order.
    pub(crate) fn picks(&self) -> Vec<PathBuf> {
        if !self.many() {
            return self.selected.iter().cloned().collect();
        }
        self.rows.iter().filter(|r| !r.pending && self.marked.contains(&r.entry.path)).map(|r| r.entry.path.clone()).collect()
    }

    fn pick_only(&mut self, path: PathBuf) {
        self.marked.clear();
        self.anchor = Some(path.clone());
        self.selected = Some(path);
    }

    /// ⌘-click: adds one to what's picked, or takes it out. (The project's folders aren't files
    /// to act on: they're picked alone.)
    fn toggle_pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(path) = self.rows.get(ix).filter(|r| !r.pending).map(|r| r.entry.path.clone()) else { return };
        if self.is_root(&path) {
            self.pick_only(path);
            return cx.notify();
        }
        let mut picks = self.picks();
        picks.retain(|p| !self.is_root(p));
        if picks.contains(&path) {
            picks.retain(|p| *p != path);
            self.selected = picks.last().cloned();
            self.anchor = self.selected.clone();
        } else {
            picks.push(path.clone());
            self.selected = Some(path.clone());
            self.anchor = Some(path);
        }
        self.marked = picks.into_iter().collect();
        cx.notify();
    }

    /// ⇧-click, ⇧↑, ⇧↓: everything from where the selection started to `ix` (with ⌘ too, on top
    /// of what's picked).
    fn pick_to(&mut self, ix: usize, keep: bool, cx: &mut Context<Self>) {
        let Some(path) = self.rows.get(ix).filter(|r| !r.pending).map(|r| r.entry.path.clone()) else { return };
        let anchor = self.anchor.clone().filter(|a| self.is_picked(a)).or_else(|| self.selected.clone()).unwrap_or_else(|| path.clone());
        let from = self.rows.iter().position(|r| r.entry.path == anchor).unwrap_or(ix);
        let mut marked = if keep { self.picks().into_iter().collect() } else { HashSet::new() };
        marked.extend(self.rows[from.min(ix)..=from.max(ix)].iter().filter(|r| !r.pending).map(|r| r.entry.path.clone()));
        marked.retain(|p| !self.is_root(p) || *p == path);
        self.marked = marked;
        self.anchor = self.rows.get(from).map(|r| r.entry.path.clone());
        // (Started on the project's folder, which isn't part of it.)
        if self.anchor.as_ref().is_some_and(|a| self.is_root(a)) {
            self.anchor = Some(path.clone());
        }
        self.selected = Some(path);
        cx.notify();
    }

    /// ⌘A: everything on screen in the tree.
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let all: Vec<PathBuf> = self.rows.iter().filter(|r| !r.pending && !self.is_root(&r.entry.path)).map(|r| r.entry.path.clone()).collect();
        if !self.selected.as_ref().is_some_and(|s| all.contains(s)) {
            self.selected = all.first().cloned().or(self.selected.take());
        }
        self.marked = all.into_iter().collect();
        cx.notify();
    }

    /// Esc: back to one, when several are picked.
    fn select_one(&mut self, _: &SelectOne, _: &mut Window, cx: &mut Context<Self>) {
        if !self.many() {
            return cx.propagate();
        }
        self.marked.clear();
        cx.notify();
    }

    fn extend(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(at) = self.selected_ix() else { return };
        let ix = (at as isize + by).clamp(0, self.rows.len() as isize - 1) as usize;
        if self.rows[ix].depth > 0 {
            self.pick_to(ix, false, cx);
            self.scroll.scroll_to_item(ix, ScrollStrategy::Top);
        }
    }

    fn select_ix(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(path) = self.rows.get(ix).map(|r| r.entry.path.clone()) {
            self.pick_only(path);
            self.scroll.scroll_to_item(ix, ScrollStrategy::Top);
            cx.notify();
        }
    }

    fn activate(&mut self, ix: usize, preview: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix).cloned() else { return };
        if row.pending {
            return;
        }
        self.pick_only(row.entry.path.clone());
        if row.entry.is_dir {
            if !self.expanded.remove(&row.entry.path) {
                self.expanded.insert(row.entry.path.clone());
            }
            self.rebuild();
        } else if self.docs.is_some() {
            cx.emit(Request::ShowDoc { path: row.entry.path.clone(), looking: preview });
        } else if preview {
            // Single click: show it, but keep the keyboard here (⌘C, ⌘⌫… act on the file).
            cx.emit(Request::ShowFile(row.entry.path.clone()));
        } else {
            cx.emit(Request::OpenFile { path: row.entry.path.clone(), line: None, preview });
        }
        cx.notify();
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        let ix = self.selected_ix().map(|i| i + 1).unwrap_or(0);
        self.select_ix(ix.min(self.rows.len().saturating_sub(1)), cx);
    }
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        let ix = self.selected_ix().map(|i| i.saturating_sub(1)).unwrap_or(0);
        self.select_ix(ix, cx);
    }
    fn top(&mut self, _: &Top, _: &mut Window, cx: &mut Context<Self>) {
        self.select_ix(0, cx);
    }
    fn bottom(&mut self, _: &Bottom, _: &mut Window, cx: &mut Context<Self>) {
        self.select_ix(self.rows.len().saturating_sub(1), cx);
    }
    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_ix() else { return };
        let row = self.rows[ix].clone();
        if row.entry.is_dir && !row.expanded {
            self.activate(ix, true, cx);
        } else if row.entry.is_dir {
            self.select_ix(ix + 1, cx);
        } else {
            self.activate(ix, true, cx);
        }
    }
    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_ix() else { return };
        let row = self.rows[ix].clone();
        if row.entry.is_dir && row.expanded {
            self.activate(ix, true, cx);
        } else if let Some(parent) = row.entry.path.parent()
            && let Some(pix) = self.rows.iter().position(|r| r.entry.path == parent)
        {
            self.select_ix(pix, cx);
        }
    }
    fn open(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        if self.many() {
            for path in self.targets().into_iter().filter(|p| p.is_file()) {
                if self.docs.is_some() {
                    cx.emit(Request::ShowDoc { path, looking: false });
                    continue;
                }
                cx.emit(Request::OpenFile { path, line: None, preview: false });
            }
            return;
        }
        if let Some(ix) = self.selected_ix() {
            self.activate(ix, false, cx);
        }
    }
    fn collapse_all(&mut self, _: &CollapseAll, _: &mut Window, cx: &mut Context<Self>) {
        let roots = self.roots();
        self.expanded.retain(|p| roots.contains(p));
        self.rebuild();
        cx.notify();
    }

    /// The selected entry, if it's a real file or folder (not the project root).
    fn target(&self) -> Option<PathBuf> {
        self.selected.clone().filter(|p| !self.is_root(p) && self.roots().iter().any(|r| p.starts_with(r)) && p.exists())
    }

    /// What delete, cut, copy and duplicate act on: everything picked, without the project's own
    /// folders, nor what's inside a folder that's picked too.
    fn targets(&self) -> Vec<PathBuf> {
        if !self.many() {
            return self.target().into_iter().collect();
        }
        let picks: Vec<PathBuf> = self.picks().into_iter().filter(|p| !self.is_root(p) && p.exists()).collect();
        picks.iter().filter(|p| !picks.iter().any(|o| o != *p && p.starts_with(o))).cloned().collect()
    }

    /// "src/a.ts", or "3 items".
    fn named(&self, paths: &[PathBuf]) -> String {
        match paths {
            [one] => self.rel(one),
            _ => format!("{} items", paths.len()),
        }
    }

    /// Shows what was just made or moved, all of it picked.
    fn reveal_all(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(last) = paths.last().cloned() else { return };
        self.reveal(&last, cx);
        if paths.len() > 1 {
            self.marked = paths.into_iter().collect();
        }
    }

    /// Folder new files and pastes go into: the selected folder, or the selected file's folder.
    fn target_dir(&self) -> PathBuf {
        match self.selected.as_ref().filter(|p| p.exists()) {
            Some(p) if p.is_dir() => p.clone(),
            Some(p) => p.parent().map(Path::to_path_buf).unwrap_or(self.root.clone()),
            None => self.root.clone(),
        }
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(self.root_of(p)).map(crate::system::slashed).unwrap_or_else(|_| p.to_string_lossy().to_string())
    }

    // ------------------------------------------------------------ name box (new / rename)

    fn start_inline(&mut self, kind: EditKind, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let (dir, text) = match &kind {
            EditKind::Rename(p) => (p.parent().map(Path::to_path_buf).unwrap_or(self.root.clone()), p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
            _ => (self.target_dir(), String::new()),
        };
        let input = cx.new(|cx| {
            let mut ed = Editor::new(EditorMode::SingleLine, cx);
            ed.set_text(&text, cx);
            // Renaming selects the name without its extension, like Finder.
            let stem = match text.rfind('.') {
                Some(i) if i > 0 => i,
                _ => text.chars().count(),
            };
            ed.select_range(0..text[..stem].chars().count(), cx);
            ed
        });
        let subs = vec![
            cx.subscribe_in(&input, window, |tree, _, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Submit => tree.commit_inline(window, cx),
                EditorEvent::Cancel => tree.cancel_inline(window, cx),
                _ => {}
            }),
            // Clicking elsewhere keeps what was typed, like VS Code.
            cx.on_blur(&input.focus_handle(cx), window, |tree, window, cx| {
                if tree.editing.is_some() {
                    tree.commit_inline(window, cx);
                }
            }),
        ];
        if !matches!(kind, EditKind::Rename(_)) {
            self.expanded.insert(dir.clone());
        }
        self.editing = Some(Inline { kind, dir, input: input.clone(), _subs: subs });
        self.rebuild();
        let ix = self.rows.iter().position(|r| r.pending || self.editing.as_ref().is_some_and(|e| e.kind == EditKind::Rename(r.entry.path.clone())));
        if let Some(ix) = ix {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
        window.focus(&input.read(cx).focus_target(cx), cx);
        // And again once the box is on screen: focus given to something not yet drawn can be lost.
        let again = input.clone();
        cx.on_next_frame(window, move |tree, window, cx| {
            if tree.editing.as_ref().is_some_and(|e| e.input == again) {
                window.focus(&again.read(cx).focus_target(cx), cx);
            }
        });
        cx.notify();
    }

    fn cancel_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.rebuild();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn commit_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.editing.take() else { return };
        let mut name = ed.input.read(cx).text().trim().to_string();
        // A new document is a Markdown one unless it says.
        if self.docs.is_some() && ed.kind == EditKind::NewFile && !name.is_empty() && !name.rsplit('/').next().unwrap_or("").contains('.') {
            name.push_str(".md");
        }
        window.focus(&self.focus, cx);
        if name.is_empty() || name.contains('\0') {
            self.rebuild();
            return cx.notify();
        }
        let result = match &ed.kind {
            EditKind::NewFile => {
                let path = ed.dir.join(&name);
                if path.exists() {
                    Err(format!("{name} already exists"))
                } else {
                    let made = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, ""));
                    made.map(|_| {
                        cx.emit(Request::OpenFile { path: path.clone(), line: None, preview: false });
                        path
                    })
                    .map_err(|e| format!("Couldn't create {name}: {e}"))
                }
            }
            EditKind::NewFolder => {
                let path = ed.dir.join(&name);
                if path.exists() {
                    Err(format!("{name} already exists"))
                } else {
                    std::fs::create_dir_all(&path).map(|_| path).map_err(|e| format!("Couldn't create {name}: {e}"))
                }
            }
            EditKind::Rename(from) => {
                let to = ed.dir.join(&name);
                if &to == from {
                    Ok(to)
                } else if to.exists() && !same_file_other_case(from, &to) {
                    Err(format!("{name} already exists"))
                } else {
                    let made = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::rename(from, &to));
                    made.map(|_| {
                        cx.emit(Request::Moved { from: from.clone(), to: to.clone() });
                        to
                    })
                    .map_err(|e| format!("Couldn't rename: {e}"))
                }
            }
        };
        match result {
            Ok(path) => {
                let dirs: Vec<PathBuf> = [Some(ed.dir.clone()), path.parent().map(Path::to_path_buf)].into_iter().flatten().collect();
                self.refresh_dirs(dirs.iter().map(PathBuf::as_path));
                self.reveal(&path, cx);
            }
            Err(e) => {
                self.rebuild();
                cx.emit(Request::Error(e));
            }
        }
        cx.notify();
    }

    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.start_inline(EditKind::NewFile, window, cx);
    }
    fn new_folder(&mut self, _: &NewFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.start_inline(EditKind::NewFolder, window, cx);
    }
    fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.target() {
            self.start_inline(EditKind::Rename(p), window, cx);
        }
    }

    // ------------------------------------------------------------ delete, clipboard

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let paths = self.targets();
        let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let (what, detail) = match &paths[..] {
            [] => return,
            [p] if p.is_dir() => (format!("the folder '{}' and its contents", name(p)), String::new()),
            [p] => (format!("'{}'", name(p)), String::new()),
            all => {
                let mut list: Vec<String> = all.iter().take(10).map(|p| if p.is_dir() { format!("{}/", name(p)) } else { name(p) }).collect();
                if all.len() > 10 {
                    list.push(format!("and {} more", all.len() - 10));
                }
                (format!("these {} items", all.len()), format!("{}\n\n", list.join("\n")))
            }
        };
        let _ = window;
        let tree = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            cancel_default: false,
            cancel_label: None,
            output: None,
            title: format!("Are you sure you want to delete {what}?"),
            detail: format!("{detail}You can restore {} from the Trash.", if paths.len() > 1 { "them" } else { "it" }),
            buttons: vec!["Move to Trash".into()],
            danger: true,
            on_answer: std::rc::Rc::new(move |_, _, cx| {
                let paths = paths.clone();
                tree.update(cx, |tree, cx| tree.trash(paths, cx)).ok();
            }),
        }));
    }

    fn trash(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.remove(paths, |p| trash::delete(p).map_err(|e| e.to_string()), cx);
    }

    pub(crate) fn remove(&mut self, paths: Vec<PathBuf>, delete: impl Fn(&Path) -> Result<(), String>, cx: &mut Context<Self>) {
        // The next row (or the one before) stays selected.
        let gone = |p: &Path| paths.iter().any(|d| p.starts_with(d));
        let ixs: Vec<usize> = self.rows.iter().enumerate().filter(|(_, r)| paths.contains(&r.entry.path)).map(|(i, _)| i).collect();
        let next = ixs.last().zip(ixs.first()).and_then(|(&last, &first)| {
            let depth = self.rows[last].depth;
            let after = (last + 1..self.rows.len()).find(|&i| self.rows[i].depth <= depth).filter(|&i| self.rows[i].depth == depth);
            after.or_else(|| (0..first).rev().find(|&i| !gone(&self.rows[i].entry.path))).map(|i| self.rows[i].entry.path.clone())
        });
        let mut deleted = Vec::new();
        for path in &paths {
            match delete(path) {
                Ok(()) => deleted.push(path.clone()),
                Err(e) => cx.emit(Request::Error(format!("Couldn't move {} to Trash: {e}", self.rel(path)))),
            }
        }
        if !deleted.is_empty() {
            self.refresh_dirs(deleted.iter().filter_map(|p| p.parent()));
            self.clip = self.clip.take().map(|(ps, cut)| (ps.into_iter().filter(|p| !deleted.contains(p)).collect::<Vec<_>>(), cut)).filter(|(ps, _)| !ps.is_empty());
            if deleted.len() == paths.len() {
                self.marked.clear();
                self.selected = next;
            }
            cx.emit(Request::Deleted(deleted));
        }
        cx.notify();
    }

    fn copy_file(&mut self, _: &CopyFile, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let paths = self.targets();
        if !paths.is_empty() {
            cx.emit(Request::Message(format!("Copied {} — ⌘V in a folder to paste", self.named(&paths))));
            self.clip = Some((paths, false));
            cx.notify();
        }
    }

    fn cut_file(&mut self, _: &CutFile, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let paths = self.targets();
        if !paths.is_empty() {
            cx.emit(Request::Message(format!("Cut {} — ⌘V in a folder to move {} there", self.named(&paths), if paths.len() > 1 { "them" } else { "it" })));
            self.clip = Some((paths, true));
            cx.notify();
        }
    }

    fn paste_file(&mut self, _: &PasteFile, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let Some((paths, cut)) = self.clip.clone() else { return };
        if cut {
            self.clip = None;
        }
        self.put(paths, self.target_dir(), cut, cx);
    }

    /// Dropped on a folder of the tree (or on a file, for the folder it's in): moved there once
    /// confirmed, or copied with ⌥.
    fn drop_on(&mut self, paths: &[PathBuf], on: &Path, copy: bool, cx: &mut Context<Self>) {
        let dir = if on.is_dir() { on.to_path_buf() } else { on.parent().map_or_else(|| self.root.clone(), Path::to_path_buf) };
        if copy {
            return self.put(paths.to_vec(), dir, false, cx);
        }
        let paths: Vec<PathBuf> = paths.iter().filter(|p| p.parent() != Some(dir.as_path()) && **p != dir).cloned().collect();
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let what = match &paths[..] {
            [] => return,
            [one] => format!("'{}'", name(one)),
            all => format!("these {} items", all.len()),
        };
        let list = if paths.len() > 1 { paths.iter().take(10).map(|p| name(p)).chain((paths.len() > 10).then(|| format!("and {} more", paths.len() - 10))).collect::<Vec<_>>().join("\n") } else { String::new() };
        let tree = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            cancel_default: false,
            cancel_label: None,
            output: None,
            title: format!("Move {what} into '{}'?", name(&dir)),
            detail: list,
            buttons: vec!["Move".into()],
            danger: false,
            on_answer: std::rc::Rc::new(move |_, _, cx| {
                let (paths, dir) = (paths.clone(), dir.clone());
                tree.update(cx, |tree, cx| tree.put(paths, dir, true, cx)).ok();
            }),
        }));
    }

    /// Copies or moves files and folders into `dir`, and shows them there.
    fn put(&mut self, paths: Vec<PathBuf>, dir: PathBuf, cut: bool, cx: &mut Context<Self>) {
        let mut pasted = Vec::new();
        let mut touched: Vec<PathBuf> = vec![dir.clone()];
        for from in paths.into_iter().filter(|p| p.exists()) {
            let Some(name) = from.file_name() else { continue };
            if cut {
                if dir.starts_with(&from) {
                    cx.emit(Request::Error("Can't move a folder into itself".into()));
                    continue;
                }
                if from.parent() == Some(dir.as_path()) {
                    pasted.push(from);
                    continue;
                }
                let to = unique_path(&dir.join(name));
                match std::fs::rename(&from, &to) {
                    Ok(()) => {
                        touched.extend(from.parent().map(Path::to_path_buf));
                        cx.emit(Request::Moved { from, to: to.clone() });
                        pasted.push(to);
                    }
                    Err(e) => cx.emit(Request::Error(format!("Couldn't move: {e}"))),
                }
            } else {
                if dir.starts_with(&from) && from.is_dir() {
                    cx.emit(Request::Error("Can't copy a folder into itself".into()));
                    continue;
                }
                let to = unique_path(&dir.join(name));
                match copy_recursive(&from, &to) {
                    Ok(()) => pasted.push(to),
                    Err(e) => cx.emit(Request::Error(format!("Couldn't copy: {e}"))),
                }
            }
        }
        self.expanded.insert(dir);
        self.refresh_dirs(touched.iter().map(PathBuf::as_path));
        self.reveal_all(pasted, cx);
        cx.notify();
    }

    fn duplicate(&mut self, _: &Duplicate, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let mut made = Vec::new();
        for from in self.targets() {
            let to = unique_path(&from);
            match copy_recursive(&from, &to) {
                Ok(()) => made.push(to),
                Err(e) => cx.emit(Request::Error(format!("Couldn't duplicate {}: {e}", self.rel(&from)))),
            }
        }
        let dirs: Vec<PathBuf> = made.iter().filter_map(|p| p.parent().map(Path::to_path_buf)).collect();
        self.refresh_dirs(dirs.iter().map(PathBuf::as_path));
        self.reveal_all(made, cx);
    }

    fn picks_or_root(&self) -> Vec<PathBuf> {
        Some(self.picks()).filter(|p| !p.is_empty()).unwrap_or_else(|| vec![self.root.clone()])
    }

    fn copy_path(&mut self, _: &CopyPath, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let paths = self.picks_or_root();
        cx.write_to_clipboard(ClipboardItem::new_string(paths.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join("\n")));
        cx.emit(Request::Message(if paths.len() > 1 { format!("Copied {} paths", paths.len()) } else { "Copied path".into() }));
    }

    fn copy_relative_path(&mut self, _: &CopyRelativePath, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let paths = self.picks_or_root();
        let rel = |p: &PathBuf| if self.is_root(p) { ".".to_string() } else { self.rel(p) };
        cx.write_to_clipboard(ClipboardItem::new_string(paths.iter().map(rel).collect::<Vec<_>>().join("\n")));
        cx.emit(Request::Message(if paths.len() > 1 { format!("Copied {} relative paths", paths.len()) } else { "Copied relative path".into() }));
    }

    /// The selected file in the app macOS uses for it, like a double-click in Finder.
    fn open_in_default_app(&mut self, _: &OpenInDefaultApp, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.menu.take().map(|(_, p)| p).or_else(|| self.selected.clone());
        if let Some(p) = target {
            cx.emit(Request::OpenDefault(p));
        }
        cx.notify();
    }

    fn reveal_in_finder(&mut self, _: &RevealInFinder, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let mut paths = self.picks_or_root();
        paths.retain(|p| p.exists());
        if paths.is_empty() {
            paths.push(self.root.clone());
        }
        if let Err(e) = crate::system::reveal(&paths) {
            cx.emit(Request::Error(format!("Couldn't open Finder: {e}")));
        }
        cx.notify();
    }

    fn open_in_terminal(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        cx.emit(Request::OpenTerminal(self.target_dir()));
        cx.notify();
    }

    // ------------------------------------------------------------ rendering

    fn open_menu(&mut self, path: PathBuf, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.commit_inline(window, cx);
        }
        window.focus(&self.focus, cx);
        // On one of several picked, the menu is for all of them.
        if !(self.many() && self.marked.contains(&path)) {
            self.pick_only(path.clone());
        } else {
            self.selected = Some(path.clone());
        }
        self.menu = Some((at, path));
        cx.notify();
    }

    /// The right-click menu for `path`: (label, keys, enabled, action), None for a separator.
    fn menu_items(&self, path: &Path) -> Vec<Option<MenuItem>> {
        if self.many() && self.marked.contains(path) {
            return self.menu_for_many();
        }
        let is_root = self.is_root(path);
        let added = self.extra.iter().any(|r| r == path);
        let can_paste = self.clip.is_some();
        let mut items: Vec<Option<MenuItem>> = vec![
            Some(("New File…", "A", true, |t, w, cx| t.new_file(&NewFile, w, cx))),
            Some(("New Folder…", "⇧A", true, |t, w, cx| t.new_folder(&NewFolder, w, cx))),
            None,
            Some(("Reveal in Finder", "⌥⌘R", true, |t, w, cx| t.reveal_in_finder(&RevealInFinder, w, cx))),
        ];
        if self.docs.is_some() {
            items.insert(0, Some(("Show in Explorer", "", true, |t, _, cx| {
                if let Some((_, p)) = t.menu.take() {
                    cx.emit(Request::ShowInExplorer(p));
                }
                cx.notify();
            })));
        }
        if !path.is_dir() {
            items.push(Some(("Open in Default App", "⌥⌘O", true, |t, w, cx| t.open_in_default_app(&OpenInDefaultApp, w, cx))));
        }
        // Web pages: straight in the browser, or served with Live Server (reloading on changes).
        if crate::live_server::is_html(path) {
            items.push(Some(("Open in Browser", "", true, |t, _, cx| {
                if let Some((_, p)) = t.menu.take() {
                    cx.emit(Request::OpenInBrowser(p));
                }
                cx.notify();
            })));
            items.push(Some(("Open with Live Server", "", true, |t, _, cx| {
                if let Some((_, p)) = t.menu.take() {
                    cx.emit(Request::GoLive(p));
                }
                cx.notify();
            })));
        } else if path.is_dir() {
            items.push(Some(("Start Live Server from Folder", "", true, |t, _, cx| {
                if let Some((_, p)) = t.menu.take() {
                    cx.emit(Request::GoLive(p));
                }
                cx.notify();
            })));
        }
        // A terminal opens in a folder, so only folders offer it.
        if path.is_dir() {
            items.push(Some(("Open in Integrated Terminal", "", true, |t, _, cx| t.open_in_terminal(cx))));
        } else {
            items.push(Some(("File History", "", true, |t, _, cx| {
                t.menu = None;
                if let Some(p) = t.selected.clone() {
                    cx.emit(Request::FileHistory(p));
                }
                cx.notify();
            })));
            items.push(Some(("Select for Compare", "", true, |t, _, cx| {
                t.compare = t.menu.take().map(|(_, p)| p);
                cx.notify();
            })));
            if self.compare.as_ref().is_some_and(|c| c != &path && c.is_file()) {
                items.push(Some(("Compare with Selected", "", true, |t, _, cx| {
                    if let (Some(a), Some((_, b))) = (t.compare.clone(), t.menu.take()) {
                        cx.emit(Request::CompareFiles(a, b));
                    }
                    cx.notify();
                })));
            }
        }
        items.push(None);
        if !is_root {
            items.push(Some(("Cut", "⌘X", true, |t, w, cx| t.cut_file(&CutFile, w, cx))));
            items.push(Some(("Copy", "⌘C", true, |t, w, cx| t.copy_file(&CopyFile, w, cx))));
        }
        items.push(Some(("Paste", "⌘V", can_paste, |t, w, cx| t.paste_file(&PasteFile, w, cx))));
        if !is_root {
            items.push(Some(("Duplicate", "⌘D", true, |t, w, cx| t.duplicate(&Duplicate, w, cx))));
        }
        items.push(None);
        items.push(Some(("Copy Path", "⌥⌘C", true, |t, w, cx| t.copy_path(&CopyPath, w, cx))));
        items.push(Some(("Copy Relative Path", "⌥⇧⌘C", true, |t, w, cx| t.copy_relative_path(&CopyRelativePath, w, cx))));
        if !is_root {
            items.push(None);
            items.push(Some(("Rename…", "F2", true, |t, w, cx| t.rename(&Rename, w, cx))));
            items.push(Some(("Delete", "⌘⌫", true, |t, w, cx| t.delete(&Delete, w, cx))));
        }
        // Workspace folders are managed from the roots (or the empty space below the files).
        if is_root {
            items.push(None);
            items.push(Some(("Add Folder to Workspace…", "", true, |t, _, cx| {
                t.menu = None;
                cx.emit(Request::AddFolder);
                cx.notify();
            })));
        }
        if added {
            items.push(Some(("Remove Folder from Workspace", "", true, |t, _, cx| {
                if let Some((_, p)) = t.menu.take() {
                    cx.emit(Request::RemoveFolder(p));
                }
                cx.notify();
            })));
        }
        items
    }

    fn menu_for_many(&self) -> Vec<Option<MenuItem>> {
        let picks = self.picks();
        let mut items: Vec<Option<MenuItem>> = Vec::new();
        if picks.iter().any(|p| p.is_file()) {
            items.push(Some(("Open", "Enter", true, |t, w, cx| {
                t.menu = None;
                t.open(&Open, w, cx);
                cx.notify();
            })));
        }
        items.push(Some(("Reveal in Finder", "⌥⌘R", true, |t, w, cx| t.reveal_in_finder(&RevealInFinder, w, cx))));
        if picks.len() == 2 && picks.iter().all(|p| p.is_file()) {
            items.push(Some(("Compare Selected", "", true, |t, _, cx| {
                t.menu = None;
                if let [a, b] = &t.picks()[..] {
                    cx.emit(Request::CompareFiles(a.clone(), b.clone()));
                }
                cx.notify();
            })));
        }
        items.extend([
            None,
            Some(("Cut", "⌘X", true, (|t, w, cx| t.cut_file(&CutFile, w, cx)) as MenuAct)),
            Some(("Copy", "⌘C", true, |t, w, cx| t.copy_file(&CopyFile, w, cx))),
            Some(("Duplicate", "⌘D", true, |t, w, cx| t.duplicate(&Duplicate, w, cx))),
            None,
            Some(("Copy Paths", "⌥⌘C", true, |t, w, cx| t.copy_path(&CopyPath, w, cx))),
            Some(("Copy Relative Paths", "⌥⇧⌘C", true, |t, w, cx| t.copy_relative_path(&CopyRelativePath, w, cx))),
            None,
            Some(("Delete", "⌘⌫", true, |t, w, cx| t.delete(&Delete, w, cx))),
        ]);
        items
    }

    #[cfg(test)]
    pub(crate) fn menu_labels(&self, path: &Path) -> Vec<&'static str> {
        self.menu_items(path).into_iter().flatten().map(|i| i.0).collect()
    }

    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, path) = self.menu.clone()?;
        let items = self.menu_items(&path);
        let list = div()
            .id("tree-menu")
            .occlude()
            .w(px(240.))
            .py(px(4.))
            .bg(theme::bg_popup())
            .border_1()
            .border_color(theme::border_input())
            .rounded(px(6.))
            .shadow_lg()
            .text_size(px(12.))
            .on_mouse_down_out(cx.listener(|t, _, _, cx| {
                t.menu = None;
                cx.notify();
            }))
            .children(items.into_iter().enumerate().map(|(ix, item)| match item {
                None => div().my(px(4.)).h(px(1.)).bg(theme::border()).into_any_element(),
                Some((label, keys, enabled, act)) => div()
                    .id(("tree-menu-item", ix))
                    .debug_selector(move || format!("menu-{label}"))
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .px(px(10.))
                    .mx(px(4.))
                    .rounded(px(3.))
                    .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(theme::selected_focused())).on_click(cx.listener(move |t, _, w, cx| act(t, w, cx))))
                    .when(!enabled, |d| d.text_color(theme::fg_muted()))
                    .child(div().flex_1().child(crate::keybindings::shown(label)))
                    .child(div().text_color(theme::fg_muted()).child(crate::keybindings::shown(keys)))
                    .into_any_element(),
            }));
        Some(deferred(anchored().position(at).snap_to_window().child(list)).with_priority(1).into_any_element())
    }

    fn render_row(&self, ix: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let row = &self.rows[ix];
        let is_root = row.depth == 0;
        let owner = self
            .repos
            .iter()
            .filter(|r| row.entry.path.starts_with(&r.read(cx).root))
            .max_by_key(|r| r.read(cx).root.components().count())
            .unwrap_or(&self.repo);
        let repo = owner.read(cx);
        let rel = row.entry.path.strip_prefix(&repo.root).map(crate::system::slashed).unwrap_or_default();
        let ignored = !is_root && !rel.is_empty() && repo.is_ignored(&rel);
        let status = if row.entry.is_dir || row.pending { None } else { repo.status_of(&rel) };
        let dirty_dir = row.entry.is_dir && !is_root && !rel.is_empty() && repo.dir_is_dirty(&rel);
        let name_color = match (status, ignored) {
            (Some(s), _) => ui::status_color(s),
            (None, true) => theme::git_ignored(),
            _ if dirty_dir => theme::git_modified(),
            _ => theme::fg(),
        };
        let cut = self.clip.as_ref().is_some_and(|(ps, cut)| *cut && ps.contains(&row.entry.path));
        let selected = !row.pending && self.is_picked(&row.entry.path);
        let lead = self.selected.as_ref() == Some(&row.entry.path);
        let input = self.editing.as_ref().filter(|e| row.pending || e.kind == EditKind::Rename(row.entry.path.clone())).map(|e| e.input.clone());
        let path = row.entry.path.clone();
        let selector = format!("tree-row-{}", row.entry.name);
        div()
            .id(("tree-row", ix))
            .debug_selector(move || selector)
            .flex()
            .items_center()
            // The full width, not just the content's: an empty name box has none.
            .w_full()
            .h(theme::row_h())
            .pl(px(if is_root { 4. } else { 8. + (row.depth - 1) as f32 * 12. }))
            .pr(px(10.))
            .gap(px(4.))
            .cursor_pointer()
            .when(cut, |d| d.opacity(0.5))
            .when(selected, |d| {
                d.bg(if focused { theme::selected_focused() } else { theme::selected() })
                    .when(focused && lead, |d| d.border_1().border_color(theme::focus_border()))
            })
            .when(!selected, |d| d.hover(|s| s.bg(theme::hover())))
            // Not the empty space under the rows (which selects the root until the click lands).
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |tree, ev: &ClickEvent, window, cx| {
                tree.menu = None;
                window.focus(&tree.focus, cx);
                let keys = ev.modifiers();
                if keys.shift {
                    tree.pick_to(ix, crate::keybindings::cmd(&keys), cx);
                } else if crate::keybindings::cmd(&keys) {
                    tree.toggle_pick(ix, cx);
                } else {
                    tree.activate(ix, ev.click_count() < 2, cx);
                }
            }))
            .when(!row.pending, |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |tree, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        tree.open_menu(path.clone(), ev.position, window, cx);
                    }),
                )
            })
            .when(!row.pending && !is_root, |d| {
                // One of several picked takes the others along.
                let paths = if selected && self.many() { self.targets() } else { vec![row.entry.path.clone()] };
                let label = if paths.len() > 1 { format!("{} items", paths.len()) } else { row.entry.name.clone() };
                d.on_drag(ui::DraggedFile { paths, label }, |f: &ui::DraggedFile, _, _, cx| cx.new(|_| ui::DragChip(f.label.clone())))
            })
            .when(!row.pending, |d| {
                let on = row.entry.path.clone();
                d.drag_over::<ui::DraggedFile>(|s, _, _, _| s.bg(theme::selected_focused())).on_drop(cx.listener(move |t, d: &ui::DraggedFile, w, cx| {
                    cx.stop_propagation();
                    t.drop_on(&d.paths, &on, w.modifiers().alt, cx);
                }))
            })
            .child(if row.entry.is_dir && !row.pending {
                ui::small_icon(if row.expanded { "chevron-down" } else { "chevron-right" }, theme::fg())
            } else {
                ui::small_icon("dot", transparent_black())
            })
            .when(!is_root, |d| {
                d.child(if row.entry.is_dir {
                    ui::folder_icon(&row.entry.name, row.expanded)
                } else if row.pending {
                    ui::small_icon("file", theme::fg_dim())
                } else {
                    ui::file_icon(&row.entry.name)
                })
            })
            .child(match input {
                Some(input) => div().flex_1().min_w_0().h(px(20.)).border_1().border_color(theme::focus_border()).child(input).into_any_element(),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(name_color)
                    .when(is_root, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(row.entry.name.clone())
                    .into_any_element(),
            })
            .when_some(status, |d, s| d.child(div().text_size(px(11.)).text_color(ui::status_color(s)).child(s.letter())))
            .when(dirty_dir && status.is_none(), |d| d.child(ui::small_icon("dot", theme::git_modified()).size(px(8.))))
            .into_any_element()
    }
}

/// Folders first, by name.
fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
}

/// `name copy.ext`, `name copy 2.ext`… for a path that's taken (Finder's naming).
pub fn unique_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let dir = p.parent().unwrap_or(Path::new("."));
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && !p.is_dir() => (name[..i].to_string(), name[i..].to_string()),
        _ => (name.clone(), String::new()),
    };
    let stem = stem.trim_end_matches(" copy").to_string();
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{stem} copy{ext}") } else { format!("{stem} copy {n}{ext}") }))
        .find(|c| !c.exists())
        .expect("a free name")
}

/// Copies a file, or a folder with everything in it.
pub fn copy_recursive(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_recursive(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// Renaming `a.ts` to `A.ts` on a case-insensitive disk: the "existing" file is the same one.
fn same_file_other_case(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

impl Focusable for FileTree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FileTree {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.read_docs(cx);
        let focused = self.focus.is_focused(window);
        let docs = self.docs.is_some();
        let head_button = |id: &'static str, icon: &'static str, tip: &'static str| ui::icon_button(id, icon).tooltip(ui::tooltip(tip));
        div()
            .key_context(if self.editing.is_some() || self.typing_rules(window, cx) { "FileTree naming" } else { "FileTree" })
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(|t, _: &ExtendDown, _, cx| t.extend(1, cx)))
            .on_action(cx.listener(|t, _: &ExtendUp, _, cx| t.extend(-1, cx)))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::select_one))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::top))
            .on_action(cx.listener(Self::bottom))
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::new_folder))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::collapse_all))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::copy_file))
            .on_action(cx.listener(Self::cut_file))
            .on_action(cx.listener(Self::paste_file))
            .on_action(cx.listener(Self::duplicate))
            .on_action(cx.listener(Self::copy_path))
            .on_action(cx.listener(Self::copy_relative_path))
            .on_action(cx.listener(Self::reveal_in_finder))
            .on_action(cx.listener(Self::open_in_default_app))
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(35.))
                    .pl(px(20.))
                    .pr(px(6.))
                    .gap(px(1.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::fg_bright())
                    .child(div().flex_1().font_weight(FontWeight::BOLD).child(if docs { "Docs" } else { "Explorer" }))
                    .children(self.docs_button(cx))
                    .child(head_button("tree-new-file", "new-file", "New File… (A)").debug_selector(|| "tree-new-file".into()).on_click(cx.listener(|t, _, w, cx| t.new_file(&NewFile, w, cx))))
                    // (A folder with no document in it isn't listed.)
                    .when(!docs, |d| d.child(head_button("tree-new-folder", "new-folder", "New Folder… (⇧A)").debug_selector(|| "tree-new-folder".into()).on_click(cx.listener(|t, _, w, cx| t.new_folder(&NewFolder, w, cx)))))
                    .child(head_button("tree-refresh", "refresh", "Refresh").on_click(cx.listener(|t, _, _, cx| {
                        if t.docs.is_some() {
                            return t.docs_again(cx);
                        }
                        t.children.clear();
                        t.rebuild();
                        cx.notify();
                    })))
                    .child(head_button("tree-collapse", "collapse-all", "Collapse Folders (⇧H)").on_click(cx.listener(|t, _, w, cx| t.collapse_all(&CollapseAll, w, cx)))),
            )
            .children(self.docs_filter(window, cx))
            .child(
                div()
                    .id("tree-body")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    // Empty space below the files: the project root (paste / new file there).
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|tree, _, window, cx| {
                            tree.menu = None;
                            tree.selected = Some(tree.root.clone());
                            window.focus(&tree.focus, cx);
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|tree, ev: &MouseDownEvent, window, cx| {
                            let root = tree.root.clone();
                            tree.open_menu(root, ev.position, window, cx);
                        }),
                    )
                    .on_drop(cx.listener(|t, d: &ui::DraggedFile, w, cx| {
                        let root = t.root.clone();
                        t.drop_on(&d.paths, &root, w.modifiers().alt, cx);
                    }))
                    .child(
                        uniform_list(
                            "file-tree",
                            self.rows.len(),
                            cx.processor(move |tree, range: Range<usize>, _window, cx| range.map(|ix| tree.render_row(ix, focused, cx)).collect::<Vec<_>>()),
                        )
                        .track_scroll(&self.scroll)
                        .flex_1(),
                    ),
            )
            .children(self.render_menu(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{copy_recursive, unique_path};

    #[test]
    fn copies_get_finder_names() {
        let d = std::env::temp_dir().join(format!("oskl-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("a.ts"), "x").unwrap();
        std::fs::write(d.join("src/b.ts"), "y").unwrap();
        assert_eq!(unique_path(&d.join("a.ts")), d.join("a copy.ts"));
        std::fs::write(d.join("a copy.ts"), "").unwrap();
        assert_eq!(unique_path(&d.join("a.ts")), d.join("a copy 2.ts"));
        assert_eq!(unique_path(&d.join("src")), d.join("src copy"));
        copy_recursive(&d.join("src"), &d.join("src copy")).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("src copy/b.ts")).unwrap(), "y");
        std::fs::remove_dir_all(&d).ok();
    }
}
