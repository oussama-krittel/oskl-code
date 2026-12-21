//! Side-by-side (or inline) diff with word-level highlights and blame on both sides.

use crate::git::{self, BlameCommit, Rev};
use crate::highlight::{self, LineSpans};
use crate::request::{Back, DiffSpec, Request};
use crate::{theme, ui, util};
use gpui::prelude::*;
use gpui::*;
use similar::{ChangeTag, DiffOp, TextDiff};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

actions!(diff_view, [NextRow, PrevRow, NextHunk, PrevHunk, ToggleBlame, ToggleInline, ToggleSpaces, OpenFile, CopyRow, SelectAllNew, Top, Bottom, PageDownRows, PageUpRows]);

pub fn bind_keys() {
    // Not while typing a comment on a line: n, p, b and v are letters there.
    let c = Some("DiffView && !typing");
    crate::keybindings::collect([
        crate::keybindings::kb("{down}", NextRow, c),
        crate::keybindings::kb("down", NextRow, c),
        crate::keybindings::kb("{up}", PrevRow, c),
        crate::keybindings::kb("up", PrevRow, c),
        crate::keybindings::kb("n", NextHunk, c),
        crate::keybindings::kb("alt-down", NextHunk, c),
        crate::keybindings::kb("f7", NextHunk, c),
        crate::keybindings::kb("p", PrevHunk, c),
        crate::keybindings::kb("shift-n", PrevHunk, c),
        crate::keybindings::kb("alt-up", PrevHunk, c),
        crate::keybindings::kb("shift-f7", PrevHunk, c),
        crate::keybindings::kb("b", ToggleBlame, c),
        crate::keybindings::kb("v", ToggleInline, c),
        crate::keybindings::kb("w", ToggleSpaces, c),
        crate::keybindings::kb("enter", OpenFile, c),
        crate::keybindings::kb("o", OpenFile, c),
        crate::keybindings::kb("cmd-c", CopyRow, c),
        crate::keybindings::kb("cmd-a", SelectAllNew, c),
        crate::keybindings::kb("g", Top, c),
        crate::keybindings::kb("shift-g", Bottom, c),
        crate::keybindings::kb("space", PageDownRows, c),
        crate::keybindings::kb("pagedown", PageDownRows, c),
        crate::keybindings::kb("pageup", PageUpRows, c),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Equal,
    Delete,
    Insert,
    Change,
    /// Unchanged lines left out (`Row::hidden` of them) when the diff shows only the changes.
    Gap,
}

#[derive(Clone)]
struct Row {
    kind: Kind,
    l: Option<usize>,
    r: Option<usize>,
    l_hl: Vec<Range<usize>>,
    r_hl: Vec<Range<usize>>,
    hidden: usize,
}

/// Diffs ignore spaces: the last choice, for the diffs opened next (not kept over a restart, so
/// a change is never hidden without someone having asked today).
static IGNORE_SPACES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn ignoring_spaces() -> bool {
    IGNORE_SPACES.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_ignoring_spaces(on: bool) {
    IGNORE_SPACES.store(on, std::sync::atomic::Ordering::Relaxed);
}

type BlameLines = Vec<Option<Arc<BlameCommit>>>;

struct Loaded {
    left: Vec<String>,
    right: Vec<String>,
    side: Vec<Row>,
    inline: Vec<Row>,
    /// The same rows with long unchanged runs folded into `Gap` rows.
    side_short: Vec<Row>,
    inline_short: Vec<Row>,
    /// Syntax colours per line of each side (char columns), when the language is known.
    left_syn: Option<LineSpans>,
    right_syn: Option<LineSpans>,
}

pub struct DiffView {
    focus: FocusHandle,
    pub root: PathBuf,
    pub spec: DiffSpec,
    data: Option<Arc<Loaded>>,
    error: Option<String>,
    left_blame: Option<Arc<BlameLines>>,
    right_blame: Option<Arc<BlameLines>>,
    pub show_blame: bool,
    inline: bool,
    changes_only: bool,
    /// Width of the old (left) side, 0..1; drag the divider to change it.
    split: f32,
    dragging_split: bool,
    body_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    selected: Option<usize>,
    /// The rows as drawn: each its own height, a line with comments under it being taller.
    list: ListState,
    /// What the list was last laid out for: (rows, inline, changes only).
    list_key: (usize, bool, bool),
    scroll_x: f32,
    user_email: Option<String>,
    /// The find bar's query, and its matches: (row, left side?, byte range in that line).
    find: Option<regex::Regex>,
    find_hits: Vec<(usize, bool, Range<usize>)>,
    find_current: Option<usize>,
    /// Text selected by dragging, on each side (old, new; inline uses the new one): ⌘C copies it.
    sel_old: crate::sel::Selection,
    sel_new: crate::sel::Selection,
    /// Code text size, as in the editors (the zoom changes it).
    pub font_size: f32,
    /// A + on each line's number, to comment on it (a pull request's review).
    pub commentable: bool,
    /// A pull request's file: its Mark reviewed check (Some(true): checked).
    pub review: Option<bool>,
    /// Comments on the new side only (a part of a pull request's changes).
    pub new_side_only: bool,
    /// Lines that differ only in spaces count as the same.
    ignore_spaces: bool,
    /// The file's history button (off in a pull request, where it has no place).
    pub history: bool,
    /// What shows under a row: (old line, new line), 1-based, as the row shows them.
    pub annotate: Option<Annotate>,
    /// Lines picked for a comment, tinted: (new side, first, last), 1-based.
    pub marked: Option<(bool, usize, usize)>,
    /// A press on a line's +, being dragged over more lines: (new side, the line pressed).
    comment_drag: Option<(bool, usize)>,
    /// Each row's part of the diff as GitHub cuts it (a change and 3 lines around it), 0 for
    /// none: only those lines take comments, and a comment on several stays in one part.
    hunks: std::rc::Rc<Vec<u32>>,
    /// The parts as git cuts them (what GitHub goes by), once read: they decide over `hunks`.
    pub git_hunks: Option<Vec<crate::git::gh::Hunk>>,
    /// The right-click menu, while open.
    menu: Option<ui::PopMenu<DiffView>>,
    _tasks: Vec<Task<()>>,
    /// A hash of what was read last (both sides): the same again redraws nothing.
    read: Option<u64>,
}

pub type Annotate = std::rc::Rc<dyn Fn(Option<usize>, Option<usize>, &mut Window, &mut App) -> Option<AnyElement>>;

/// The + on a line's number was clicked: (new side, 1-based line, with shift: to the lines
/// already picked, dragged from: the first of the lines picked).
pub struct CommentOn(pub bool, pub usize, pub bool, pub Option<usize>);

impl EventEmitter<Request> for DiffView {}
impl EventEmitter<CommentOn> for DiffView {}

impl DiffView {
    pub fn new(root: PathBuf, spec: DiffSpec, user_email: Option<String>, show_blame: bool, font_size: f32, cx: &mut Context<Self>) -> Self {
        // Files compared by hand (clipboard, two files) have no history.
        let history = !matches!(spec.left, Rev::File(_)) && !matches!(spec.right, Rev::File(_));
        let mut view = Self {
            focus: cx.focus_handle(),
            root,
            spec,
            data: None,
            error: None,
            left_blame: None,
            right_blame: None,
            show_blame,
            inline: crate::editor::diff_inline(),
            changes_only: crate::editor::diff_changes_only(),
            split: 0.5,
            dragging_split: false,
            body_bounds: Default::default(),
            selected: None,
            list: ListState::new(0, ListAlignment::Top, gpui::px(600.)),
            list_key: (0, false, false),
            scroll_x: 0.,
            user_email,
            find: None,
            find_hits: Vec::new(),
            find_current: None,
            sel_old: Default::default(),
            sel_new: Default::default(),
            font_size,
            commentable: false,
            review: None,
            new_side_only: false,
            ignore_spaces: ignoring_spaces(),
            history,
            annotate: None,
            marked: None,
            comment_drag: None,
            hunks: Default::default(),
            git_hunks: None,
            menu: None,
            _tasks: Vec::new(),
            read: None,
        };
        view.reload(cx);
        view
    }

    /// The list laid out again when the rows changed (loaded, folded, inline or side by side).
    fn sync_list(&mut self) {
        let Some(data) = self.data.clone() else { return };
        let key = (Arc::as_ptr(&data) as usize ^ self.rows_of(&data).len(), self.show_inline(), self.changes_only);
        if key != self.list_key {
            self.list_key = key;
            self.list.reset_with_uniform_height(self.rows_of(&data).len(), gpui::px(self.row_h()));
            self.hunks = std::rc::Rc::new(hunk_ids(self.rows_of(&data)));
        }
    }

    /// The part of the diff (as GitHub cuts it) that `line` of a side is in, if any.
    fn hunk_of(&self, new_side: bool, line: usize) -> Option<u32> {
        if let Some(h) = &self.git_hunks {
            return crate::git::gh::hunk_index(h, new_side, line).map(|i| i as u32 + 1);
        }
        let i = line.checked_sub(1)?;
        let ix = self.rows().iter().position(|r| if new_side { r.r == Some(i) } else { r.l == Some(i) && (r.r.is_none() || !self.show_inline()) })?;
        self.hunks.get(ix).copied().filter(|h| *h != 0)
    }

    /// Lines `a` to `b` of a side are in one part of the diff: GitHub takes a comment on them.
    pub fn same_hunk(&self, new_side: bool, a: usize, b: usize) -> bool {
        self.hunk_of(new_side, a).is_some_and(|h| self.hunk_of(new_side, b) == Some(h))
    }

    /// Measures the rows again: what shows under them changed (comments added or opened).
    pub fn remeasure(&mut self, cx: &mut Context<Self>) {
        self.list.remeasure();
        cx.notify();
    }

    fn row_h(&self) -> f32 {
        (self.font_size * 1.7).round()
    }

    pub fn title(&self) -> String {
        let name = ui::file_name(&self.spec.path);
        format!("{name} ({} ↔ {})", self.spec.left.label(), self.spec.right.label())
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let spec = self.spec.clone();
        let spaces = self.ignore_spaces;
        let load = cx.background_executor().spawn(async move {
            let left_path = spec.old_path.clone().unwrap_or(spec.path.clone());
            let left = git::read_rev(&root, &spec.left, &left_path);
            let right = git::read_rev(&root, &spec.right, &spec.path);
            let read = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (&left, &right, spaces).hash(&mut h);
                h.finish()
            };
            (read, match (left, right) {
                (Some(l), Some(r)) => Ok(prepare(&l, &r, &spec.path, spaces)),
                _ => Err("Binary file or missing revision — nothing to show.".to_string()),
            })
        });
        let task = cx.spawn(async move |this, cx| {
            let (read, result) = load.await;
            this.update(cx, |view, cx| {
                // The same as shown: nothing redraws, the place in it stays.
                if view.read == Some(read) {
                    return;
                }
                let again = view.read.is_some();
                view.read = Some(read);
                if again {
                    view.load_blame(cx);
                }
                match result {
                    Ok(data) => {
                        let top = view.list.logical_scroll_top();
                        view.data = Some(Arc::new(data));
                        if again {
                            view.sync_list();
                            view.list.scroll_to(top);
                        }
                        view.error = None;
                        view.collect_hits();
                        if view.selected.is_none()
                            && let Some(ix) = view.find_hits.first().map(|h| h.0).or_else(|| view.hunk_starts().first().copied())
                        {
                            view.find_current = (!view.find_hits.is_empty()).then_some(0);
                            view.selected = Some(ix);
                            view.sync_list();
                            view.list.scroll_to(ListOffset { item_ix: ix.saturating_sub(5), offset_in_item: gpui::px(0.) });
                        }
                    }
                    Err(e) => view.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        });
        self._tasks = vec![task];
        // Always read: the selected line shows who wrote it even with the blame column off.
        // (A reload reads it once it knows the file changed.)
        if self.read.is_none() {
            self.load_blame(cx);
        }
    }

    fn load_blame(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let spec = self.spec.clone();
        let task = cx.background_executor().spawn(async move {
            let left_path = spec.old_path.clone().unwrap_or(spec.path.clone());
            (blame_side(&root, &spec.left, &left_path), blame_side(&root, &spec.right, &spec.path))
        });
        self._tasks.push(cx.spawn(async move |this, cx| {
            let (l, r) = task.await;
            this.update(cx, |view, cx| {
                view.left_blame = l.map(Arc::new);
                view.right_blame = r.map(Arc::new);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The side shown rendered: the new one, or the old one when the file was deleted.
    pub fn shown_side(&self) -> (Rev, String) {
        self.spec.shown_side()
    }

    /// New or deleted files have only one side: show it full width instead of half empty.
    fn one_sided(&self) -> bool {
        self.spec.left == Rev::Empty || self.spec.right == Rev::Empty
    }

    fn show_inline(&self) -> bool {
        self.inline || self.one_sided()
    }

    fn rows(&self) -> &[Row] {
        match &self.data {
            Some(d) => self.rows_of(d),
            None => &[],
        }
    }

    fn rows_of<'a>(&self, d: &'a Loaded) -> &'a [Row] {
        match (self.show_inline(), self.changes_only) {
            (true, false) => &d.inline,
            (true, true) => &d.inline_short,
            (false, false) => &d.side,
            (false, true) => &d.side_short,
        }
    }

    /// How many lines each gap row stands for, in order (tests).
    #[cfg(test)]
    pub fn gap_rows(&self) -> Vec<usize> {
        self.rows().iter().filter(|r| r.kind == Kind::Gap).map(|r| r.hidden).collect()
    }

    /// Only the changes (and a few lines around each) instead of the whole file; every other
    /// diff follows, and the choice is saved.
    pub fn toggle_changes_only(&mut self, cx: &mut Context<Self>) {
        let on = !self.changes_only;
        self.set_changes_only(on, cx);
        cx.emit(Request::ChangesOnlyShown(on));
    }

    pub fn set_changes_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.changes_only == on {
            return;
        }
        let line = self.selected.and_then(|s| self.rows().get(s)).and_then(|r| r.r.or(r.l));
        self.changes_only = on;
        self.selected = None;
        self.collect_hits();
        if let Some(line) = line
            && let Some(ix) = self.rows().iter().position(|r| r.r == Some(line) || r.l == Some(line))
        {
            self.select(ix, cx);
        }
        cx.notify();
    }

    /// The find bar's query (None clears it). Returns how many matches and which is current
    /// (the first at or after the selected row, which gets selected).
    pub fn set_find(&mut self, re: Option<regex::Regex>, cx: &mut Context<Self>) -> (usize, Option<usize>) {
        self.find = re;
        self.collect_hits();
        let from = self.selected.unwrap_or(0);
        self.find_current = self.find_hits.iter().position(|h| h.0 >= from).or((!self.find_hits.is_empty()).then_some(0));
        if let Some(i) = self.find_current {
            self.select(self.find_hits[i].0, cx);
        }
        cx.notify();
        (self.find_hits.len(), self.find_current)
    }

    /// Next (or previous) match, wrapping around.
    pub fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) -> Option<usize> {
        let n = self.find_hits.len();
        if n == 0 {
            return None;
        }
        let next = match self.find_current {
            Some(c) if forward => (c + 1) % n,
            Some(c) => (c + n - 1) % n,
            None => 0,
        };
        self.find_current = Some(next);
        self.select(self.find_hits[next].0, cx);
        Some(next)
    }

    /// Matches of the query in the lines shown (both sides side by side; one side inline).
    fn collect_hits(&mut self) {
        let mut hits = Vec::new();
        if let (Some(re), Some(data)) = (&self.find, &self.data) {
            let inline = self.show_inline();
            'rows: for (ix, row) in self.rows().iter().enumerate() {
                let sides: &[bool] = if inline { if row.r.is_none() { &[true] } else { &[false] } } else { &[true, false] };
                for &left in sides {
                    let Some(i) = (if left { row.l } else { row.r }) else { continue };
                    let text = if left { &data.left[i] } else { &data.right[i] };
                    for m in re.find_iter(text).filter(|m| m.start() < m.end()).take(200) {
                        hits.push((ix, left, m.range()));
                        if hits.len() >= 20_000 {
                            break 'rows;
                        }
                    }
                }
            }
        }
        self.find_hits = hits;
        self.find_current = self.find_current.filter(|c| *c < self.find_hits.len());
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let n = self.rows().len();
        if n == 0 {
            return;
        }
        let ix = ix.min(n - 1);
        self.selected = Some(ix);
        self.sync_list();
        self.list.scroll_to_reveal_item(ix);
        cx.notify();
    }

    fn next_row(&mut self, _: &NextRow, _: &mut Window, cx: &mut Context<Self>) {
        let ix = self.selected.map(|s| s + 1).unwrap_or(0);
        self.select(ix, cx);
    }
    fn prev_row(&mut self, _: &PrevRow, _: &mut Window, cx: &mut Context<Self>) {
        let ix = self.selected.map(|s| s.saturating_sub(1)).unwrap_or(0);
        self.select(ix, cx);
    }
    fn page_down(&mut self, _: &PageDownRows, _: &mut Window, cx: &mut Context<Self>) {
        let ix = self.selected.unwrap_or(0) + 30;
        self.select(ix, cx);
    }
    fn page_up(&mut self, _: &PageUpRows, _: &mut Window, cx: &mut Context<Self>) {
        let ix = self.selected.unwrap_or(0).saturating_sub(30);
        self.select(ix, cx);
    }
    fn top(&mut self, _: &Top, _: &mut Window, cx: &mut Context<Self>) {
        self.select(0, cx);
    }
    fn bottom(&mut self, _: &Bottom, _: &mut Window, cx: &mut Context<Self>) {
        self.select(usize::MAX, cx);
    }

    fn hunk_starts(&self) -> Vec<usize> {
        let rows = self.rows();
        (0..rows.len())
            .filter(|&i| !matches!(rows[i].kind, Kind::Equal | Kind::Gap) && (i == 0 || matches!(rows[i - 1].kind, Kind::Equal | Kind::Gap)))
            .collect()
    }

    /// Which change the selected row is at (1-based; 0 before the first) and how many there are.
    pub fn hunk_position(&self) -> (usize, usize) {
        let starts = self.hunk_starts();
        (self.selected.map_or(0, |s| starts.partition_point(|&h| h <= s)), starts.len())
    }

    /// Selects a change and scrolls it up with a few lines of context above it.
    fn go_to_hunk(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.select(ix, cx);
        self.list.scroll_to(ListOffset { item_ix: ix.saturating_sub(5), offset_in_item: gpui::px(0.) });
    }

    /// The button or `w`: lines that differ only in spaces count as the same, or not.
    fn toggle_spaces(&mut self, _: &ToggleSpaces, _: &mut Window, cx: &mut Context<Self>) {
        self.ignore_spaces = !self.ignore_spaces;
        set_ignoring_spaces(self.ignore_spaces);
        self.selected = None;
        self.reload(cx);
        cx.notify();
    }

    fn next_hunk(&mut self, _: &NextHunk, _: &mut Window, cx: &mut Context<Self>) {
        let cur = self.selected.unwrap_or(0);
        let hunks = self.hunk_starts();
        if let Some(&h) = hunks.iter().find(|&&h| h > cur).or(hunks.first()) {
            self.go_to_hunk(h, cx);
        }
    }
    fn prev_hunk(&mut self, _: &PrevHunk, _: &mut Window, cx: &mut Context<Self>) {
        let cur = self.selected.unwrap_or(0);
        let hunks = self.hunk_starts();
        if let Some(&h) = hunks.iter().rev().find(|&&h| h < cur).or(hunks.last()) {
            self.go_to_hunk(h, cx);
        }
    }

    pub fn toggle_blame(&mut self, cx: &mut Context<Self>) {
        self.show_blame = !self.show_blame;
        cx.notify();
    }
    /// Who each line on one side is blamed on (tests).
    #[cfg(test)]
    pub fn blame_authors(&self, left: bool) -> Vec<String> {
        let b = if left { &self.left_blame } else { &self.right_blame };
        b.iter().flat_map(|b| b.iter()).map(|c| c.as_ref().map(|c| c.author.clone()).unwrap_or_default()).collect()
    }

    /// The button or `b`: also remembered, so the next diff opens the same way.
    fn on_toggle_blame(&mut self, _: &ToggleBlame, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_blame(cx);
        cx.emit(Request::BlameShown(self.show_blame));
    }
    /// The button or the key: every diff follows, and the choice is saved.
    fn toggle_inline(&mut self, _: &ToggleInline, _: &mut Window, cx: &mut Context<Self>) {
        let on = !self.inline;
        self.set_inline(on, cx);
        cx.emit(Request::InlineShown(on));
    }

    #[cfg(test)]
    pub fn is_inline(&self) -> bool {
        self.inline
    }

    pub fn set_inline(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.inline == on {
            return;
        }
        // Keep roughly the same position when switching layouts.
        let line = self.selected.and_then(|s| self.rows().get(s)).and_then(|r| r.r.or(r.l));
        self.inline = on;
        self.collect_hits();
        if let Some(line) = line
            && let Some(ix) = self.rows().iter().position(|r| r.r == Some(line) || r.l == Some(line))
        {
            self.select(ix, cx);
        }
        cx.notify();
    }

    /// A staged diff (HEAD ↔ Index): its changes can be taken back out of the index one by one.
    fn is_staged_diff(&self) -> bool {
        self.spec.left == Rev::Commit("HEAD".into()) && self.spec.right == Rev::Index
    }

    /// Unstages the change at the selected row.
    pub fn unstage_part(&mut self, cx: &mut Context<Self>) {
        let rows = self.rows();
        let Some(sel) = self.selected.filter(|s| *s < rows.len()) else { return };
        // A removed line has no index line: it sits before the next one that does.
        let line = rows[sel..].iter().find_map(|r| r.r).unwrap_or_else(|| self.data.as_ref().map_or(0, |d| d.right.len()));
        let path = self.spec.path.clone();
        let index = git::read_rev(&self.root, &Rev::Index, &path).unwrap_or_default();
        let head = git::read_rev(&self.root, &Rev::Commit("HEAD".into()), self.spec.old_path.as_deref().unwrap_or(&path)).unwrap_or_default();
        let staged = git::mix(&index, &head, line..line + 1, false, true);
        if staged == index {
            return cx.emit(Request::Error("No staged change here".into()));
        }
        match git::write_index(&self.root, &path, &staged) {
            Ok(()) => cx.emit(Request::Message("Unstaged this change".into())),
            Err(e) => cx.emit(Request::Error(format!("Unstage failed: {e}"))),
        }
        self.reload(cx);
    }

    fn open_file(&mut self, _: &OpenFile, _: &mut Window, cx: &mut Context<Self>) {
        let line = self.selected.and_then(|s| self.rows().get(s)).and_then(|r| r.r.or(r.l));
        self.emit_open(line, cx);
    }

    fn emit_open(&self, line: Option<usize>, cx: &mut Context<Self>) {
        if self.spec.right == Rev::Empty {
            return cx.emit(Request::Error("File was deleted".into()));
        }
        cx.emit(Request::OpenFile { path: self.root.join(&self.spec.path), line, preview: false });
    }

    /// ⌘C: the selected text (either side), else the selected row's line.
    fn copy_row(&mut self, _: &CopyRow, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = [&self.sel_new, &self.sel_old].into_iter().map(|s| s.text()).find(|t| !t.is_empty()) {
            return cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        let Some(data) = &self.data else { return };
        let Some(row) = self.selected.and_then(|s| self.rows().get(s)) else { return };
        let text = row.r.map(|i| data.right[i].clone()).or_else(|| row.l.map(|i| data.left[i].clone()));
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// The link to row `row` on GitHub: the new side's line, or the old one's when removed.
    fn web_link(&self, l: Option<usize>, r: Option<usize>) -> anyhow::Result<String> {
        let (rev, path, line) = match r {
            Some(r) => (&self.spec.right, &self.spec.path, r),
            None => (&self.spec.left, self.spec.old_path.as_ref().unwrap_or(&self.spec.path), l.unwrap_or(0)),
        };
        let rev = match rev {
            Rev::Commit(c) => Some(c.as_str()),
            _ => None,
        };
        git::gh::link(&self.root, git::gh::Spot::File { rev, path, line: Some(line + 1) })
    }

    /// In a commit's own diff, with lines picked on the new side: the commit and those lines'
    /// numbers in the file (a range, 0-based).
    fn split_pick(&self) -> Option<(String, Range<usize>)> {
        let (Some(Back::Commit(sha)), Rev::Commit(_) | Rev::Empty) = (&self.spec.back, &self.spec.left) else { return None };
        if self.spec.right != Rev::Commit(sha.clone()) || self.spec.old_path.is_some() {
            return None;
        }
        let picked = self.sel_new.lines()?;
        let rows = self.rows();
        let lines: Vec<usize> = rows.iter().enumerate().filter(|(i, _)| picked.contains(&(*i as u64))).filter_map(|(_, r)| r.r).collect();
        Some((sha.clone(), *lines.first()?..lines.last()? + 1))
    }

    /// Everything the right-click menu on row `ix` can do.
    fn open_menu(&mut self, ix: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else { return };
        let Some(row) = self.rows().get(ix).cloned() else { return };
        self.selected = Some(ix);
        let picked = [&self.sel_new, &self.sel_old].into_iter().map(|s| s.text()).find(|t| !t.is_empty());
        let line = row.r.map(|i| data.right[i].clone()).or_else(|| row.l.map(|i| data.left[i].clone())).unwrap_or_default();
        let (label, copy) = picked.map_or(("Copy Line", line), |t| ("Copy", t));
        let put = |text: String| move |_: &mut Self, _: &mut Window, cx: &mut Context<Self>| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        let mut items = vec![ui::pop_item(label, "⌘C", put(copy)), ui::pop_item("Select All", "⌘A", |v: &mut Self, w, cx| v.select_all_new(&SelectAllNew, w, cx)), None];
        // Lines picked in a commit's diff: split the commit by them.
        if let Some((sha, rows)) = self.split_pick() {
            for (label, remove) in [("Move These Lines to a New Commit", false), ("Remove These Lines from the Commit", true)] {
                let (sha, rows) = (sha.clone(), rows.clone());
                items.push(ui::pop_item(label, "", move |v: &mut Self, _, cx| {
                    cx.emit(Request::SplitCommit { root: v.root.clone(), sha: sha.clone(), path: v.spec.path.clone(), rows: rows.clone(), remove });
                }));
            }
            items.push(None);
        }
        let full = self.root.join(&self.spec.path);
        items.push(ui::pop_item("Copy Path", "", put(self.spec.path.clone())));
        if self.history {
            let (l, r) = (row.l, row.r);
            items.push(ui::pop_item("Copy GitHub Link", "", move |v: &mut Self, _, cx| match v.web_link(l, r) {
                Ok(url) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(url));
                    cx.emit(Request::Message("Copied the link".into()));
                }
                Err(e) => cx.emit(Request::Error(e.to_string())),
            }));
            items.push(ui::pop_item("Open on GitHub", "", move |v: &mut Self, _, cx| match v.web_link(l, r) {
                Ok(url) => cx.open_url(&url),
                Err(e) => cx.emit(Request::Error(e.to_string())),
            }));
        }
        if full.exists() {
            items.push(None);
            items.push(ui::pop_item("Open File Here", "Enter", |v: &mut Self, w, cx| v.open_file(&OpenFile, w, cx)));
            if self.history {
                items.push(ui::pop_item("File History", "", move |_: &mut Self, _, cx| cx.emit(Request::FileHistory(full.clone()))));
            }
        }
        self.menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }

    /// ⌘A: the whole new version (the old one for a deleted file).
    fn select_all_new(&mut self, _: &SelectAllNew, _: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = &self.data else { return };
        let lines = if data.right.is_empty() { &data.left } else { &data.right };
        self.sel_old.clear();
        self.sel_new.select_all(lines.join("\n"));
        cx.notify();
    }

    /// What ⌘C copies now (tests).
    #[cfg(test)]
    pub fn selection_text(&self) -> String {
        [&self.sel_new, &self.sel_old].into_iter().map(|s| s.text()).find(|t| !t.is_empty()).unwrap_or_default()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let added = self.data.as_ref().map(|d| d.side.iter().filter(|r| r.r.is_some() && r.kind != Kind::Equal).count()).unwrap_or(0);
        let removed = self.data.as_ref().map(|d| d.side.iter().filter(|r| r.l.is_some() && r.kind != Kind::Equal).count()).unwrap_or(0);
        let (at, changes) = self.hunk_position();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(32.))
            .px(px(12.))
            .gap(px(8.))
            .border_b_1()
            .border_color(theme::border())
            .when_some(self.spec.back.clone(), |d, back| {
                let (label, tip) = match &back {
                    Back::Commit(sha) => (format!("commit {}", &sha[..sha.len().min(7)]), "Back to the commit (⌃-)"),
                    Back::Compare(base, other) => (format!("{base} ← {other}"), "Back to the branch comparison (⌃-)"),
                };
                d.child(
                    div()
                        .id("back-to-commit")
                        .debug_selector(|| "back-to-commit".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(2.))
                        .px(px(6.))
                        .h(px(20.))
                        .rounded(px(4.))
                        .bg(theme::bg_input())
                        .text_color(theme::accent())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::hover()))
                        .tooltip(ui::tooltip(tip))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            cx.emit(match &back {
                                Back::Commit(sha) => Request::OpenCommit(sha.clone()),
                                Back::Compare(base, other) => Request::CompareIn { root: v.root.clone(), base: Some(base.clone()), other: other.clone() },
                            })
                        }))
                        .child(ui::small_icon("chevron-left", theme::accent()).size(px(12.)))
                        .child(label),
                )
            })
            // One line, whatever the width: a long path and the two versions' names shorten.
            .child(ui::file_icon(&self.spec.path).flex_none())
            .child(div().min_w(px(40.)).overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::MONO_FONT).text_color(theme::fg_bright()).child(self.spec.path.clone()))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme::fg_muted())
                    .child(format!("{} ↔ {}", self.spec.left.label(), self.spec.right.label())),
            )
            .child(div().flex_none().text_color(theme::git_added()).child(format!("+{added}")))
            .child(div().flex_none().text_color(theme::git_deleted()).child(format!("-{removed}")))
            .child(div().flex_1())
            .when(self.is_staged_diff(), |d| {
                d.child(ui::icon_button("unstage-hunk", "minus").debug_selector(|| "unstage-hunk".into()).tooltip(ui::tooltip("Unstage the selected change")).on_click(cx.listener(|v, _, _, cx| v.unstage_part(cx))))
            })
            .child(ui::icon_button("prev-hunk", "arrow-up").debug_selector(|| "prev-hunk".into()).tooltip(ui::tooltip("Previous change (P)")).on_click(cx.listener(|v, _, w, cx| v.prev_hunk(&PrevHunk, w, cx))))
            .child(ui::icon_button("next-hunk", "arrow-down").debug_selector(|| "next-hunk".into()).tooltip(ui::tooltip("Next change (N)")).on_click(cx.listener(|v, _, w, cx| v.next_hunk(&NextHunk, w, cx))))
            .when(changes > 0, |d| d.child(ui::count(format!("{at} / {changes}")).debug_selector(|| "diff-position".into()).min_w(px(30.)).text_center()))
            .child(
                ui::icon_button("toggle-changes-only", if self.changes_only { "unfold-changes" } else { "fold-changes" })
                    .debug_selector(|| "toggle-changes-only".into())
                    .tooltip(ui::tooltip(if self.changes_only { "Show the whole file" } else { "Show only the changes" }))
                    .when(self.changes_only, |b| b.bg(theme::selected()))
                    .on_click(cx.listener(|v, _, _, cx| v.toggle_changes_only(cx))),
            )
            .when(!self.one_sided(), |d| {
                d.child(
                    ui::icon_button("toggle-inline", if self.inline { "split" } else { "inline" })
                        .debug_selector(|| "toggle-inline".into())
                        .tooltip(ui::tooltip(if self.inline { "Show side by side" } else { "Show in one column" }))
                        .on_click(cx.listener(|v, _, w, cx| v.toggle_inline(&ToggleInline, w, cx))),
                )
            })
            .child(
                ui::icon_button("toggle-spaces", "space")
                    .debug_selector(|| "toggle-spaces".into())
                    .tooltip(ui::tooltip(if self.ignore_spaces { "Show changes in spaces too (W)" } else { "Ignore changes in spaces (W)" }))
                    .when(self.ignore_spaces, |b| b.bg(theme::selected()))
                    .on_click(cx.listener(|v, _, w, cx| v.toggle_spaces(&ToggleSpaces, w, cx))),
            )
            .child(
                ui::icon_button("toggle-blame", "blame")
                    .tooltip(ui::tooltip("Blame: who wrote each line, on both sides (B)"))
                    .when(self.show_blame, |b| b.bg(theme::selected()))
                    .on_click(cx.listener(|v, _, w, cx| v.on_toggle_blame(&ToggleBlame, w, cx))),
            )
            .when(crate::preview::has_preview(std::path::Path::new(&self.spec.path)), |d| {
                d.child(
                    ui::icon_button("diff-preview", "eye")
                        .debug_selector(|| "diff-preview".into())
                        .tooltip(ui::tooltip("Show it rendered, as it is on the new side (the old side when deleted)"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            let (rev, path) = v.shown_side();
                            cx.emit(Request::PreviewRev { rev, path });
                        })),
                )
            })
            .when(self.history, |d| d.child(ui::icon_button("file-history", "history").debug_selector(|| "file-history".into()).tooltip(ui::tooltip("This file's history")).on_click(cx.listener(|v, _, _, cx| cx.emit(Request::FileHistory(v.root.join(&v.spec.path)))))))
            .child(ui::icon_button("open-file", "open").debug_selector(|| "open-file".into()).tooltip(ui::tooltip("Open the file")).on_click(cx.listener(|v, _, w, cx| v.open_file(&OpenFile, w, cx))))
            .when_some(self.review, |d, done| {
                d.child(
                    ui::button("pr-mark-reviewed", if done { "Reviewed" } else { "Mark reviewed" }, done.then_some("check"), if done { ui::Btn::Ghost } else { ui::Btn::Secondary })
                        .debug_selector(|| "pr-mark-reviewed".into())
                        .tooltip(ui::tooltip(if done { "Take the check back" } else { "Check this file off" }))
                        .on_click(cx.listener(|v, _, _, cx| cx.emit(Request::MarkReviewed { root: v.root.clone(), path: v.spec.path.clone() }))),
                )
            })
    }

    /// The new side's lines `a` to `b` (1-based).
    pub fn new_lines(&self, a: usize, b: usize) -> String {
        let lines = self.data.as_ref().map(|d| d.right.as_slice()).unwrap_or(&[]);
        lines.get(a.saturating_sub(1)..b.min(lines.len())).unwrap_or(&[]).join("\n")
    }
}

fn blame_side(root: &std::path::Path, rev: &Rev, path: &str) -> Option<BlameLines> {
    let blame = match rev {
        Rev::Empty | Rev::Stage(_) | Rev::File(_) => return None,
        Rev::Commit(sha) => git::blame(root, path, Some(sha), None),
        Rev::Working => git::blame(root, path, None, None),
        Rev::Index => {
            let text = git::read_rev(root, &Rev::Index, path)?;
            git::blame(root, path, None, Some(&text))
        }
    };
    blame.ok().map(|b| b.lines)
}

/// The diff of two versions, with `.env` values hidden (the diff itself is computed on the real
/// text) and syntax colours for both sides.
fn prepare(left: &str, right: &str, path: &str, ignore_spaces: bool) -> Loaded {
    let mut d = compute(left, right, ignore_spaces);
    let path = std::path::Path::new(path);
    if crate::secrets::is_env_path(path) {
        for line in d.left.iter_mut().chain(d.right.iter_mut()) {
            *line = crate::secrets::mask_line(line);
        }
    }
    if let Some(lang) = highlight::detect(path) {
        d.left_syn = highlight::highlight(lang, &d.left.join("\n"));
        d.right_syn = highlight::highlight(lang, &d.right.join("\n"));
    }
    d
}

/// `s` with every space and tab taken out but its line breaks kept: the same lines, for `git diff -w`.
pub fn without_spaces(s: &str) -> String {
    s.chars().filter(|c| *c == '\n' || !c.is_whitespace()).collect()
}

fn compute(left: &str, right: &str, ignore_spaces: bool) -> Loaded {
    let left_lines: Vec<String> = left.split('\n').map(String::from).collect();
    let right_lines: Vec<String> = right.split('\n').map(String::from).collect();
    // Ignoring spaces: the same lines, each with its spaces taken out.
    let bare = |s: &str| if ignore_spaces { without_spaces(s) } else { s.to_string() };
    let (l, r) = (bare(left), bare(right));
    let diff = TextDiff::configure().timeout(Duration::from_secs(2)).diff_lines(&*l, &*r);
    let mut side = Vec::new();
    let mut inline = Vec::new();
    let row = |kind, l, r| Row { kind, l, r, l_hl: Vec::new(), r_hl: Vec::new(), hidden: 0 };
    for op in diff.ops() {
        match *op {
            DiffOp::Equal { old_index, new_index, len } => {
                for i in 0..len {
                    side.push(row(Kind::Equal, Some(old_index + i), Some(new_index + i)));
                    inline.push(row(Kind::Equal, Some(old_index + i), Some(new_index + i)));
                }
            }
            DiffOp::Delete { old_index, old_len, .. } => {
                for i in 0..old_len {
                    side.push(row(Kind::Delete, Some(old_index + i), None));
                    inline.push(row(Kind::Delete, Some(old_index + i), None));
                }
            }
            DiffOp::Insert { new_index, new_len, .. } => {
                for i in 0..new_len {
                    side.push(row(Kind::Insert, None, Some(new_index + i)));
                    inline.push(row(Kind::Insert, None, Some(new_index + i)));
                }
            }
            DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                let n = old_len.max(new_len);
                let mut dels = Vec::new();
                let mut ins = Vec::new();
                for i in 0..n {
                    let l = (i < old_len).then_some(old_index + i);
                    let r = (i < new_len).then_some(new_index + i);
                    let (l_hl, r_hl) = match (l, r) {
                        (Some(l), Some(r)) => word_highlights(&left_lines[l], &right_lines[r]),
                        _ => (Vec::new(), Vec::new()),
                    };
                    side.push(Row { kind: Kind::Change, l, r, l_hl: l_hl.clone(), r_hl: r_hl.clone(), hidden: 0 });
                    if let Some(l) = l {
                        dels.push(Row { kind: Kind::Delete, l: Some(l), r: None, l_hl, r_hl: Vec::new(), hidden: 0 });
                    }
                    if let Some(r) = r {
                        ins.push(Row { kind: Kind::Insert, l: None, r: Some(r), l_hl: Vec::new(), r_hl, hidden: 0 });
                    }
                }
                inline.extend(dels);
                inline.extend(ins);
            }
        }
    }
    let (side_short, inline_short) = (short(&side), short(&inline));
    Loaded { left: left_lines, right: right_lines, side, inline, side_short, inline_short, left_syn: None, right_syn: None }
}

/// `rows` with each long run of unchanged lines folded into one `Gap` row.
fn short(rows: &[Row]) -> Vec<Row> {
    let keep = crate::editor::diff_keep_mask(rows.len(), |i| rows[i].kind != Kind::Equal, crate::editor::DIFF_CONTEXT);
    let mut out = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        if keep[i] {
            out.push(rows[i].clone());
            i += 1;
            continue;
        }
        let start = i;
        while i < rows.len() && !keep[i] {
            i += 1;
        }
        out.push(Row { kind: Kind::Gap, l: None, r: None, l_hl: Vec::new(), r_hl: Vec::new(), hidden: i - start });
    }
    out
}

/// Byte ranges that differ between two versions of a line.
fn word_highlights(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if old.len() + new.len() > 2000 {
        return (Vec::new(), Vec::new());
    }
    let diff = TextDiff::configure().diff_words(old, new);
    let (mut l, mut r) = (Vec::new(), Vec::new());
    let (mut lo, mut ro) = (0usize, 0usize);
    for change in diff.iter_all_changes() {
        let len = change.value().len();
        match change.tag() {
            ChangeTag::Equal => {
                lo += len;
                ro += len;
            }
            ChangeTag::Delete => {
                push_range(&mut l, lo..lo + len);
                lo += len;
            }
            ChangeTag::Insert => {
                push_range(&mut r, ro..ro + len);
                ro += len;
            }
        }
    }
    (l, r)
}

fn push_range(v: &mut Vec<Range<usize>>, r: Range<usize>) {
    if let Some(last) = v.last_mut()
        && last.end == r.start
    {
        last.end = r.end;
        return;
    }
    v.push(r);
}

/// A line with its syntax colours (char columns) and background highlights (byte ranges);
/// tabs are drawn as four spaces.
pub(crate) fn styled_line(text: &str, syntax: &[(Range<usize>, u8)], highlights: &[(Range<usize>, Hsla)]) -> StyledText {
    let display = text.replace('\t', "    ");
    if syntax.is_empty() && highlights.is_empty() {
        return StyledText::new(display);
    }
    let mono = font(theme::MONO_FONT);
    let mut italic = mono.clone();
    italic.style = FontStyle::Italic;
    let mut runs: Vec<TextRun> = Vec::new();
    for (col, (b, ch)) in text.char_indices().enumerate() {
        let syn = syntax.iter().rev().find(|(r, _)| r.contains(&col)).map(|(_, h)| *h);
        let color = syn.map(highlight::color).unwrap_or_else(theme::fg);
        let f = if syn.is_some_and(highlight::is_comment) { &italic } else { &mono };
        let bg = highlights.iter().find(|(r, _)| r.contains(&b)).map(|(_, c)| *c);
        let len = if ch == '\t' { 4 } else { ch.len_utf8() };
        match runs.last_mut() {
            Some(last) if last.color == color && last.background_color == bg && last.font == *f => last.len += len,
            _ => runs.push(TextRun { len, font: f.clone(), color, background_color: bg, underline: None, strikethrough: None }),
        }
    }
    StyledText::new(display).with_runs(runs)
}

const NUM_W: f32 = 44.;

/// Which part of the diff each row is in, as GitHub cuts it: a change with up to 3 lines on
/// either side (parts that touch are one); 0 for rows in none.
fn hunk_ids(rows: &[Row]) -> Vec<u32> {
    let n = rows.len();
    let changed = |r: &Row| !matches!(r.kind, Kind::Equal | Kind::Gap);
    let mut near = vec![false; n];
    for order in [false, true] {
        let mut last: Option<usize> = None;
        for k in 0..n {
            let i = if order { n - 1 - k } else { k };
            if rows[i].kind == Kind::Gap {
                last = None;
                continue;
            }
            if changed(&rows[i]) {
                last = Some(k);
            }
            if last.is_some_and(|j| k - j <= 3) {
                near[i] = true;
            }
        }
    }
    let mut id = 0;
    near.iter()
        .enumerate()
        .map(|(i, &on)| {
            if !on {
                return 0;
            }
            if i == 0 || !near[i - 1] {
                id += 1;
            }
            id
        })
        .collect()
}
const BLAME_W: f32 = 190.;

impl DiffView {
    /// `top`: the first row on screen, which always names its commit (like the editor's gutter).
    fn render_side(&self, row: &Row, left: bool, data: &Loaded, row_ix: usize, top: bool, cx: &mut Context<Self>) -> Div {
        let selected = self.selected == Some(row_ix);
        let line = if left { row.l } else { row.r };
        let (bg, hl, sign) = match (row.kind, left, line.is_some()) {
            (Kind::Equal | Kind::Gap, _, _) => (None, theme::diff_del_char(), " "),
            (_, _, false) => (Some(theme::diff_filler()), theme::diff_del_char(), " "),
            (Kind::Delete, _, true) | (Kind::Change, true, true) => (Some(theme::diff_del_line()), theme::diff_del_char(), "-"),
            (Kind::Insert, _, true) | (Kind::Change, false, true) => (Some(theme::diff_ins_line()), theme::diff_ins_char(), "+"),
        };
        let text = line.map(|i| if left { data.left[i].as_str() } else { data.right[i].as_str() }).unwrap_or("");
        // Find bar matches on this line win over the changed-word highlights.
        let found: Vec<(Range<usize>, Hsla)> = self
            .find_hits
            .iter()
            .enumerate()
            .filter(|(_, h)| h.0 == row_ix && h.1 == left)
            .map(|(k, h)| (h.2.clone(), if Some(k) == self.find_current { theme::ca(0xff9d0077) } else { theme::find_match() }))
            .collect();
        let highlights: Vec<(Range<usize>, Hsla)> =
            if found.is_empty() { (if left { &row.l_hl } else { &row.r_hl }).iter().map(|r| (r.clone(), hl)).collect() } else { found };
        let syn = if left { &data.left_syn } else { &data.right_syn };
        let syntax = line.and_then(|i| syn.as_ref().and_then(|s| s.get(i))).map(Vec::as_slice).unwrap_or(&[]);
        let blame = if left { &self.left_blame } else { &self.right_blame };
        let commit = line.and_then(|i| blame.as_ref().and_then(|b| b.get(i)).and_then(|c| c.clone()));

        let mut side = div().flex().flex_1().min_w_0().h_full().overflow_hidden();
        if let Some(bg) = bg {
            side = side.bg(bg);
        }
        // Picked for a comment: tinted like GitHub's.
        let cell_new = !left || (self.show_inline() && row.r.is_some());
        if let Some(i) = line.filter(|_| self.comment_drag.is_some_and(|(s, _)| s == cell_new)) {
            side = side.on_mouse_move(cx.listener(move |view, ev: &MouseMoveEvent, _, cx| {
                if let Some((s, a)) = view.comment_drag
                    && ev.dragging()
                    && view.same_hunk(s, a, i + 1)
                {
                    let picked = Some((s, a.min(i + 1), a.max(i + 1)));
                    if view.marked != picked {
                        view.marked = picked;
                        cx.notify();
                    }
                }
            }));
        }
        if let (Some((new_side, a, b)), Some(i)) = (self.marked, line)
            && new_side == cell_new
            && (a..=b).contains(&(i + 1))
        {
            side = side.bg(theme::git_modified().opacity(0.22));
        }
        if self.show_blame {
            let starts = match (line, &commit) {
                (Some(i), Some(c)) => i == 0 || blame.as_ref().and_then(|b| b.get(i - 1)).and_then(|p| p.as_ref()).map(|p| p.sha != c.sha).unwrap_or(true),
                _ => false,
            };
            // How old the line is, as a bar on every line (brighter is newer).
            let age = commit.as_ref().map(|c| if c.is_uncommitted() { theme::accent() } else { theme::blame_age((util::now() - c.time) as f64 / 86400.) });
            let cell = div()
                .id(("blame", row_ix * 2 + left as usize))
                .flex_none()
                .w(px(BLAME_W))
                .h_full()
                .pr(px(6.))
                .overflow_hidden()
                .whitespace_nowrap()
                .bg(theme::bg_side())
                .text_color(theme::fg_dim())
                .text_size(px(11.))
                .when(starts && !top, |cell| cell.border_t_1().border_color(theme::border()))
                .child(div().flex_none().w(px(3.)).h_full().mr(px(5.)).when_some(age, |d, c| d.bg(c)))
                .flex()
                .when_some(commit.clone().filter(|_| starts || top), |cell, c| {
                    let sha = c.sha.clone();
                    let label = if c.is_uncommitted() {
                        "You · uncommitted".to_string()
                    } else {
                        let who = if self.user_email.as_deref() == Some(c.email.as_str()) { "You".to_string() } else { c.author.clone() };
                        format!("{} {} · {}", util::short_time(c.time), who, c.summary)
                    };
                    cell.cursor_pointer()
                        .hover(|s| s.text_color(theme::fg_bright()))
                        .child(div().min_w_0().overflow_hidden().text_ellipsis().child(label))
                        .when(!c.is_uncommitted(), |cell| {
                            cell.on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::OpenCommit(sha.clone()))))
                        })
                });
            side = side.child(cell);
        }
        let in_hunk = match (&self.git_hunks, line) {
            (Some(h), Some(i)) => crate::git::gh::hunk_index(h, cell_new, i + 1).is_some(),
            _ => self.hunks.get(row_ix).is_some_and(|h| *h != 0),
        };
        let plus = line.filter(|_| self.commentable && in_hunk && (cell_new || !self.new_side_only)).map(|i| {
            let new_side = !left || (self.show_inline() && row.r.is_some());
            div()
                .id(("diff-comment", row_ix * 2 + left as usize))
                .debug_selector(move || format!("diff-comment-{}-{}", if new_side { "new" } else { "old" }, i + 1))
                .absolute()
                .left(px(2.))
                .top(px(1.))
                .size(px(self.row_h() - 2.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .bg(theme::accent())
                .text_color(theme::on(theme::accent()))
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .opacity(0.)
                .group_hover("diff-row", |s| s.opacity(1.))
                .tooltip(ui::tooltip("Comment on this line"))
                // Press, then drag over more lines to pick them all (Shift-click adds to a box open).
                .on_mouse_down(MouseButton::Left, cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.modifiers.shift {
                        return cx.emit(CommentOn(new_side, i + 1, true, None));
                    }
                    view.comment_drag = Some((new_side, i + 1));
                    view.marked = Some((new_side, i + 1, i + 1));
                    cx.notify();
                }))
                .child("+")
        });
        side.child(
            div()
                .relative()
                .flex_none()
                .w(px(NUM_W))
                .pr(px(8.))
                .flex()
                .justify_end()
                .text_color(theme::line_number())
                .child(line.map(|i| (i + 1).to_string()).unwrap_or_default())
                .children(plus),
        )
        .child(div().flex_none().w(px(16.)).text_color(theme::fg_muted()).child(sign))
        .child(
            div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(
                div()
                    .debug_selector(move || format!("diff-text-{row_ix}-{}", if left { "old" } else { "new" }))
                    .flex()
                    .ml(px(-self.scroll_x))
                    .child({
                        // Selectable, on its own side (a drag doesn't mix old and new).
                        let styled = styled_line(text, syntax, &highlights);
                        let sel = if left && !self.show_inline() { &self.sel_old } else { &self.sel_new };
                        match line {
                            Some(_) => sel.styled_piece((row_ix as u64, 0), text.replace('\t', "    "), styled).into_any_element(),
                            None => styled.into_any_element(),
                        }
                    })
                    // The selected line says who wrote it, GitLens-style (the column does that when on).
                    .when_some(commit.filter(|_| selected && !self.show_blame), |d, c| {
                        let who = if self.user_email.as_deref() == Some(c.email.as_str()) || c.is_uncommitted() { "You".to_string() } else { c.author.clone() };
                        let note = if c.is_uncommitted() { format!("{who}, Uncommitted changes") } else { format!("{who}, {} • {}", util::relative_time(c.time), c.summary) };
                        let selector = format!("blame-note-{}", if left { "old" } else { "new" });
                        d.child(div().debug_selector(move || selector).flex_none().ml(px(32.)).text_color(theme::fg_muted()).child(note))
                    }),
            ),
        )
    }
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let typing = self.focus.contains_focused(window, cx) && !self.focus.is_focused(window);
        self.sel_old.begin_frame();
        self.sel_new.begin_frame();
        let body: AnyElement = if let Some(err) = &self.error {
            div().p(px(20.)).text_color(theme::fg_muted()).child(err.clone()).into_any_element()
        } else if let Some(data) = self.data.clone() {
            let count = self.rows_of(&data).len();
            if count == 0 || (count == 1 && data.side.iter().all(|r| r.kind == Kind::Equal) && data.left == data.right) {
                div().p(px(20.)).text_color(theme::fg_muted()).child("No changes.").into_any_element()
            } else {
                self.sync_list();
                let first = self.list.logical_scroll_top().item_ix;
                list(
                    self.list.clone(),
                    cx.processor(move |view, ix: usize, window, cx| {
                        let rows = view.rows_of(&data);
                        {
                            {
                                let top = ix == first;
                                let Some(row) = rows.get(ix).cloned() else { return div().into_any_element() };
                                let selected = view.selected == Some(ix);
                                let base = div()
                                    .id(("diff-row", ix))
                                    .group("diff-row")
                                    .flex()
                                    .h(px(view.row_h()))
                                    .w_full()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(view.font_size))
                                    .when(selected, |d| d.border_1().border_color(theme::focus_border()))
                                    .on_mouse_down(MouseButton::Right, cx.listener(move |view, ev: &MouseDownEvent, _, cx| view.open_menu(ix, ev.position, cx)))
                                    .on_click(cx.listener(move |view, ev: &ClickEvent, _, cx| {
                                        view.selected = Some(ix);
                                        // Twice on a word selects it; twice elsewhere on the row opens the file there.
                                        if ev.click_count() >= 2 && !view.sel_new.has_selection() && !view.sel_old.has_selection() {
                                            let line = view.rows().get(ix).and_then(|r| r.r.or(r.l));
                                            view.emit_open(line, cx);
                                        }
                                        cx.notify();
                                    }));
                                let note = match (&view.annotate, row.kind) {
                                    (Some(f), k) if k != Kind::Gap => f(row.l.map(|l| l + 1), row.r.map(|r| r + 1), window, cx),
                                    _ => None,
                                };
                                let line = if row.kind == Kind::Gap {
                                    let n = row.hidden;
                                    base.bg(theme::diff_filler()).items_center().px(px(10.)).text_color(theme::fg_muted()).child(format!("⋯ {n} unchanged {}", if n == 1 { "line" } else { "lines" }))
                                } else if view.show_inline() {
                                    let left = row.r.is_none();
                                    base.child(view.render_side(&row, left, &data, ix, top, cx))
                                } else {
                                    let split = view.split;
                                    base.child(div().flex().flex_none().w(relative(split)).h_full().child(view.render_side(&row, true, &data, ix, top, cx)))
                                        .child(
                                            // Drag to resize old vs new.
                                            div()
                                                .id(("diff-divider", ix))
                                                .flex()
                                                .flex_none()
                                                .justify_center()
                                                .w(px(5.))
                                                .h_full()
                                                .cursor(CursorStyle::ResizeLeftRight)
                                                .hover(|s| s.bg(theme::frame_focused().opacity(0.35)))
                                                .on_mouse_down(MouseButton::Left, cx.listener(|view, _, _, cx| {
                                                    view.dragging_split = true;
                                                    cx.stop_propagation();
                                                }))
                                                .child(div().w(px(1.)).h_full().bg(theme::border())),
                                        )
                                        .child(view.render_side(&row, false, &data, ix, top, cx))
                                };
                                match note {
                                    Some(note) => div().flex().flex_col().w_full().child(line).child(note).into_any_element(),
                                    None => line.into_any_element(),
                                }
                            }
                        }
                    }),
                )
                .flex_1()
                .into_any_element()
            }
        } else {
            div().p(px(20.)).text_color(theme::fg_muted()).child("Loading diff…").into_any_element()
        };

        div()
            .key_context(if typing { "DiffView typing" } else { "DiffView" })
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_editor())
            .on_action(cx.listener(Self::next_row))
            .on_action(cx.listener(Self::prev_row))
            .on_action(cx.listener(Self::next_hunk))
            .on_action(cx.listener(Self::prev_hunk))
            .on_action(cx.listener(Self::on_toggle_blame))
            .on_action(cx.listener(Self::toggle_inline))
            .on_action(cx.listener(Self::toggle_spaces))
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::copy_row))
            .on_action(cx.listener(Self::select_all_new))
            // A press starts afresh: the old selection goes (a drag on text makes a new one).
            .capture_any_mouse_down(cx.listener(|view, ev: &MouseDownEvent, _, cx| {
                // (The right-click menu acts on them.)
                if ev.button == MouseButton::Left && view.menu.is_none() && (view.sel_old.has_selection() || view.sel_new.has_selection()) {
                    view.sel_old.clear();
                    view.sel_new.clear();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(Self::top))
            .on_action(cx.listener(Self::bottom))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::page_up))
            .on_mouse_down(MouseButton::Left, cx.listener(|view, _, window, cx| window.focus(&view.focus, cx)))
            .on_mouse_move(cx.listener(|view, ev: &MouseMoveEvent, _, cx| {
                if !view.dragging_split {
                    return;
                }
                if !ev.dragging() {
                    view.dragging_split = false;
                    return;
                }
                let b = view.body_bounds.get();
                if b.size.width > px(0.) {
                    view.split = ((ev.position.x - b.left()) / b.size.width).clamp(0.12, 0.88);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|view, _, _, cx| {
                view.dragging_split = false;
                // The + let go: comment on the lines dragged over.
                if let Some((s, a)) = view.comment_drag.take() {
                    let (lo, hi) = match view.marked {
                        Some((ms, lo, hi)) if ms == s => (lo, hi),
                        _ => (a, a),
                    };
                    cx.emit(CommentOn(s, hi, false, Some(lo)));
                }
            }))
            .on_scroll(cx.listener(|view, ev: &ScrollEvent, _, cx| {
                let d = ev.delta.pixel_delta(px(view.row_h()));
                let dx = d.x / px(1.);
                if dx.abs() > 0.5 {
                    view.scroll_x = (view.scroll_x - dx).max(0.);
                    cx.notify();
                }
            }))
            .children(self.menu.as_ref().map(|m| ui::pop_menu(m, |v| &mut v.menu, window, cx)))
            .child(self.render_header(cx))
            .child({
                let cell = self.body_bounds.clone();
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(body)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::prepare;

    #[test]
    fn only_lines_near_a_change_take_comments_and_far_changes_are_apart() {
        let old: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 10\n", "ten\n").replace("line 25\n", "twenty-five\n");
        let d = prepare(&old, &new, "a.txt", false);
        let ids = super::hunk_ids(&d.side);
        let at = |line: usize| ids[d.side.iter().position(|r| r.r == Some(line - 1)).unwrap()];
        assert_eq!(at(1), 0, "far from any change");
        assert!(at(7) != 0 && at(10) == at(7) && at(13) == at(7), "3 lines either side");
        assert_eq!(at(14), 0);
        assert!(at(25) != 0 && at(25) != at(10), "another part");
    }

    #[test]
    fn both_sides_get_syntax_colours() {
        let d = prepare("fn a() {}\n", "fn a() {}\nlet x = \"hi\";\n", "src/main.rs", false);
        let (l, r) = (d.left_syn.expect("left coloured"), d.right_syn.expect("right coloured"));
        assert!(!l[0].is_empty() && !r[1].is_empty(), "keywords and strings get spans");
        assert!(prepare("a\n", "b\n", "notes.unknownext", false).right_syn.is_none());
        let env = prepare("KEY=old\n", "KEY=new\n", ".env", false);
        assert_eq!(env.right[0], "KEY=***", "env values stay hidden");
    }

    #[test]
    fn ignoring_spaces_leaves_only_the_other_changes() {
        let (old, new) = ("if a {\nb\n}\nlast\n", "if a {\n    b\n}\nend\n");
        let changed = |on| prepare(old, new, "a.txt", on).side.iter().filter(|r| r.kind != super::Kind::Equal).count();
        assert_eq!((changed(false), changed(true)), (2, 1));
        assert_eq!(prepare(old, new, "a.txt", true).right[1], "    b", "the real text shows");
    }
}
