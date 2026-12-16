//! The text editor view. Used for files, the commit message box and the
//! command line, so every text field behaves the same way.

use crate::buffer::{Buffer, RowChange, Sel, expand_tabs};
use crate::git::{self, BlameCommit};
use crate::highlight::{self, Lang, LineSpans};
use crate::complete::{self, Ctx, Flavor, Item, Kind};
use crate::{colors, emmet, secrets, theme, tools, tserror, ui, util};
use gpui::prelude::*;
use gpui::*;
use std::ops::Range;
use std::path::PathBuf;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

// The change peek: the card a click on a gutter change mark opens.
#[path = "peek.rs"]
mod peek;
// Markdown: ⌘B / ⌘I, tables, pictures, [[wikilinks]], focus mode.
#[path = "md_editor.rs"]
mod md_editor;
pub use md_editor::{MdBold, MdItalic, toggle_focus};

mod completion;
mod decor;
mod definition;
mod folds;
mod hover;
mod input;
mod mouse;
mod paint;
mod wrap;
#[cfg(test)]
mod tests;
use self::{decor::*, paint::*, wrap::*};
pub use self::decor::{DIFF_CONTEXT, diff_changes_only, diff_inline, diff_keep_mask, set_diff_changes_only, set_diff_inline};

actions!(
    editor,
    [
        MoveLeft, MoveRight, MoveUp, MoveDown,
        SelectLeft, SelectRight, SelectUp, SelectDown,
        MoveWordLeft, MoveWordRight, SelectWordLeft, SelectWordRight,
        MovePartLeft, MovePartRight, SelectPartLeft, SelectPartRight, DeletePartLeft,
        MoveLineStart, MoveLineEnd, SelectLineStart, SelectLineEnd,
        MoveDocStart, MoveDocEnd, SelectDocStart, SelectDocEnd,
        PageUp, PageDown, SelectPageUp, SelectPageDown,
        Backspace, Delete, DeleteWordLeft, DeleteWordRight, DeleteToLineStart, KillLine,
        Newline, NewlineAbove, Indent, Outdent,
        SelectAll, SelectLine, Copy, Cut, Paste, Undo, Redo,
        MoveLineUp, MoveLineDown, DuplicateLineDown, DuplicateLineUp, DeleteLine, ToggleComment,
        Escape, Submit, ShowCharacterPalette, ScrollLineUp, ScrollLineDown, SelectNextOccurrence,
        SelectAllOccurrences, GoToDefinition, Fold, Unfold, FoldAll, UnfoldAll, NextConflict, PrevConflict, ShowHover,
        AddCursorAbove, AddCursorBelow, SplitSelectionIntoLines, GrowSelection, ShrinkSelection,
    ]
);

pub fn bind_keys() {
    let c = Some("Editor");
    crate::keybindings::collect([
        crate::keybindings::kb("left", MoveLeft, c),
        crate::keybindings::kb("right", MoveRight, c),
        crate::keybindings::kb("up", MoveUp, c),
        crate::keybindings::kb("down", MoveDown, c),
        crate::keybindings::kb("ctrl-b", MoveLeft, c),
        crate::keybindings::kb("ctrl-f", MoveRight, c),
        crate::keybindings::kb("ctrl-p", MoveUp, c),
        crate::keybindings::kb("ctrl-n", MoveDown, c),
        crate::keybindings::kb("shift-left", SelectLeft, c),
        crate::keybindings::kb("shift-right", SelectRight, c),
        crate::keybindings::kb("shift-up", SelectUp, c),
        crate::keybindings::kb("shift-down", SelectDown, c),
        crate::keybindings::kb("alt-left", MoveWordLeft, c),
        crate::keybindings::kb("alt-right", MoveWordRight, c),
        crate::keybindings::kb("alt-b", MoveWordLeft, c),
        crate::keybindings::kb("alt-f", MoveWordRight, c),
        crate::keybindings::kb("alt-shift-left", SelectWordLeft, c),
        crate::keybindings::kb("alt-shift-right", SelectWordRight, c),
        // The parts of a name (camelCase, snake_case); ⌃⌥ + a letter is an arrow, but not these arrow keys.
        crate::keybindings::kb("ctrl-alt-left", MovePartLeft, c),
        crate::keybindings::kb("ctrl-alt-right", MovePartRight, c),
        crate::keybindings::kb("ctrl-alt-shift-left", SelectPartLeft, c),
        crate::keybindings::kb("ctrl-alt-shift-right", SelectPartRight, c),
        crate::keybindings::kb("ctrl-alt-backspace", DeletePartLeft, c),
        crate::keybindings::kb("cmd-left", MoveLineStart, c),
        crate::keybindings::kb("cmd-right", MoveLineEnd, c),
        crate::keybindings::kb("home", MoveLineStart, c),
        crate::keybindings::kb("end", MoveLineEnd, c),
        crate::keybindings::kb("ctrl-a", MoveLineStart, c),
        crate::keybindings::kb("ctrl-e", MoveLineEnd, c),
        crate::keybindings::kb("cmd-shift-left", SelectLineStart, c),
        crate::keybindings::kb("cmd-shift-right", SelectLineEnd, c),
        crate::keybindings::kb("shift-home", SelectLineStart, c),
        crate::keybindings::kb("shift-end", SelectLineEnd, c),
        crate::keybindings::kb("cmd-up", MoveDocStart, c),
        crate::keybindings::kb("cmd-down", MoveDocEnd, c),
        crate::keybindings::kb("cmd-shift-up", SelectDocStart, c),
        crate::keybindings::kb("cmd-shift-down", SelectDocEnd, c),
        crate::keybindings::kb("pageup", PageUp, c),
        crate::keybindings::kb("pagedown", PageDown, c),
        crate::keybindings::kb("shift-pageup", SelectPageUp, c),
        crate::keybindings::kb("shift-pagedown", SelectPageDown, c),
        crate::keybindings::kb("backspace", Backspace, c),
        crate::keybindings::kb("shift-backspace", Backspace, c),
        crate::keybindings::kb("ctrl-h", Backspace, c),
        crate::keybindings::kb("delete", Delete, c),
        crate::keybindings::kb("ctrl-d", Delete, c),
        crate::keybindings::kb("alt-backspace", DeleteWordLeft, c),
        crate::keybindings::kb("ctrl-w", DeleteWordLeft, c),
        crate::keybindings::kb("alt-delete", DeleteWordRight, c),
        crate::keybindings::kb("cmd-backspace", DeleteToLineStart, c),
        crate::keybindings::kb("ctrl-u", DeleteToLineStart, c),
        crate::keybindings::kb("ctrl-k", KillLine, c),
        crate::keybindings::kb("enter", Newline, c),
        crate::keybindings::kb("shift-enter", Newline, c),
        crate::keybindings::kb("cmd-enter", Submit, c),
        crate::keybindings::kb("cmd-shift-enter", NewlineAbove, c),
        crate::keybindings::kb("tab", Indent, c),
        crate::keybindings::kb("shift-tab", Outdent, c),
        crate::keybindings::kb("cmd-]", Indent, c),
        crate::keybindings::kb("cmd-[", Outdent, c),
        crate::keybindings::kb("cmd-a", SelectAll, c),
        crate::keybindings::kb("cmd-l", SelectLine, c),
        crate::keybindings::kb("cmd-d", SelectNextOccurrence, c),
        crate::keybindings::kb("f12", GoToDefinition, c),
        crate::keybindings::kb("cmd-k cmd-i", ShowHover, c),
        crate::keybindings::kb("cmd-shift-l", SelectAllOccurrences, c),
        // ⌥⌘↑↓ move between splits and ⌥⇧I is "duplicate line up" (⌥⇧ + letters are arrows), so ⌃⇧.
        crate::keybindings::kb("ctrl-shift-up", AddCursorAbove, c),
        crate::keybindings::kb("ctrl-shift-down", AddCursorBelow, c),
        crate::keybindings::kb("ctrl-shift-i", SplitSelectionIntoLines, c),
        crate::keybindings::kb("ctrl-shift-cmd-right", GrowSelection, c),
        crate::keybindings::kb("ctrl-shift-cmd-left", ShrinkSelection, c),
        crate::keybindings::kb("alt-cmd-[", Fold, c),
        crate::keybindings::kb("alt-cmd-]", Unfold, c),
        crate::keybindings::kb("cmd-k cmd-0", FoldAll, c),
        crate::keybindings::kb("cmd-k cmd-j", UnfoldAll, c),
        crate::keybindings::kb("f7", NextConflict, c),
        crate::keybindings::kb("shift-f7", PrevConflict, c),
        crate::keybindings::kb("cmd-c", Copy, c),
        crate::keybindings::kb("cmd-x", Cut, c),
        crate::keybindings::kb("cmd-v", Paste, c),
        crate::keybindings::kb("cmd-z", Undo, c),
        crate::keybindings::kb("cmd-shift-z", Redo, c),
        crate::keybindings::kb("alt-up", MoveLineUp, c),
        crate::keybindings::kb("alt-down", MoveLineDown, c),
        crate::keybindings::kb("alt-shift-down", DuplicateLineDown, c),
        crate::keybindings::kb("alt-shift-up", DuplicateLineUp, c),
        crate::keybindings::kb("cmd-shift-k", DeleteLine, c),
        crate::keybindings::kb("cmd-/", ToggleComment, c),
        crate::keybindings::kb("escape", Escape, c),
        crate::keybindings::kb("ctrl-alt-up", ScrollLineUp, c),
        crate::keybindings::kb("ctrl-alt-down", ScrollLineDown, c),
        crate::keybindings::kb("ctrl-cmd-{up}", ScrollLineUp, c),
        crate::keybindings::kb("ctrl-cmd-{down}", ScrollLineDown, c),
        crate::keybindings::kb("ctrl-cmd-space", ShowCharacterPalette, c),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// A problem reported by a linter or the type checker (0-based rows, char columns).
#[derive(Clone, Debug)]
pub struct Diag {
    pub row: usize,
    pub col: usize,
    pub end_row: usize,
    pub end_col: usize,
    pub severity: Severity,
    pub message: String,
    pub source: String,
}

impl Severity {
    pub fn color(self) -> Hsla {
        match self {
            Severity::Error => theme::danger(),
            Severity::Warning => theme::warning(),
            Severity::Info => theme::fg_dim(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EditorMode {
    Full,
    SingleLine,
    MultiLine,
}

pub enum EditorEvent {
    Changed,
    Submit,
    Cancel,
    Up,
    Down,
    Tab,
    OpenCommit(String),
    Saved,
    /// "Compare" on a conflict: current vs incoming of this file.
    CompareConflict,
    /// "Resolve in Merge Editor".
    OpenMergeEditor,
    /// Go to definition landed in another file.
    OpenAt(crate::definition::Target),
    /// A short message for the window's toast.
    Notice(String),
    /// "Open diff" on the change peek: this file's changes in the editable diff.
    OpenDiff,
    /// "Compare with Clipboard" in the right-click menu: this file, or its selection, against the clipboard.
    CompareClipboard,
    /// "Open as Query" on SQL in the right-click menu: a query tab with this text.
    QuerySql(String),
    /// "Open in API Client" on a web address in the right-click menu.
    OpenInApi(String),
}

impl EventEmitter<EditorEvent> for Editor {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictAction {
    Current,
    Incoming,
    Both,
    Compare,
    MergeEditor,
}

/// How a buffer line is tinted in a diff.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineTint {
    None,
    Added,
    Removed,
}

/// One row on screen when the editor shows a diff.
#[derive(Clone, Copy, Debug)]
pub enum DRow {
    Line(usize),
    /// Empty row that keeps the two sides of a side-by-side diff aligned.
    Filler,
    /// A deleted line shown read-only (inline diff), index into `phantom`.
    Phantom(usize),
    /// Continuation of a soft-wrapped line: (buffer row, segment ≥ 1).
    Cont(usize, usize),
    /// Unchanged lines left out of a diff that shows only the changes: how many.
    Gap(usize),
}

thread_local! {
    /// Word wrap: on for every code editor when the user turns it on (⌥Z). Per UI thread
    /// (there's one in the app; tests each get their own).
    static WORD_WRAP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn word_wrap() -> bool {
    WORD_WRAP.with(|w| w.get())
}

pub fn set_word_wrap(on: bool) {
    WORD_WRAP.with(|w| w.set(on));
}

thread_local! {
    /// The minimap beside code files (Settings → Minimap). Per UI thread, like word wrap.
    static MINIMAP: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

pub fn minimap() -> bool {
    MINIMAP.with(|m| m.get())
}

pub fn set_minimap(on: bool) {
    MINIMAP.with(|m| m.set(on));
}

thread_local! {
    /// Sticky scroll (Settings → Sticky scroll): the declarations you're inside stay at the top.
    static STICKY: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

pub fn sticky_scroll() -> bool {
    STICKY.with(|m| m.get())
}

pub fn set_sticky_scroll(on: bool) {
    STICKY.with(|m| m.set(on));
}

/// Most lines sticky scroll pins.
const STICKY_MAX: usize = 3;

/// The minimap's width, the height of one line in it, and the width of one character.
const MINI_W: f32 = 96.;
const MINI_LINE_H: f32 = 2.;
const MINI_CHAR_W: f32 = 0.85;

/// Where each line is soft-wrapped, for the current text, width and folds.
pub struct WrapData {
    key: (u64, usize, Vec<(usize, usize)>),
    /// Char columns where each row's segments start (always begins with 0).
    starts: Vec<Vec<usize>>,
    /// Display columns continuation segments are indented by (the line's own indent).
    indent: Vec<usize>,
    decor: Arc<DiffDecor>,
}

#[derive(Debug, Default)]
pub struct DiffDecor {
    pub rows: Vec<DRow>,
    pub disp_of_line: Vec<usize>,
    pub tint: Vec<LineTint>,
    pub phantom: Vec<String>,
    /// Buffer rows where each change starts.
    pub hunks: Vec<usize>,
    /// Changed words per buffer row (char columns), for VS Code-style inline highlights.
    pub words: std::collections::HashMap<usize, Vec<Range<usize>>>,
    pub phantom_words: Vec<Vec<Range<usize>>>,
}

/// Decorations for both sides plus the inline layout, all from one diff.
pub struct DiffDecors {
    pub base: Arc<String>,
    pub left: Arc<DiffDecor>,
    pub right: Arc<DiffDecor>,
    pub inline: Arc<DiffDecor>,
    pub added: usize,
    pub removed: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiffRole {
    None,
    /// The editable (working tree) side of a diff; computes the diff itself.
    Right { inline: bool },
}

#[derive(Clone)]
enum DragMode {
    Char,
    /// ⌥⇧-drag box selection from (row, display column).
    Column(usize, usize),
    Word(Range<usize>),
    Line(usize),
}

struct ScrollbarGeom {
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    max_scroll: f32,
}

/// Where the minimap is: its area and the line its top shows.
#[derive(Clone, Copy)]
struct MinimapGeom {
    bounds: Bounds<Pixels>,
    first_row: usize,
}

struct Layout {
    bounds: Bounds<Pixels>,
    text_left: f32,
    gutter_left: f32,
    blame_w: f32,
    line_h: f32,
    char_w: f32,
    pad_top: f32,
    lines: Vec<(usize, ShapedLine, Vec<usize>)>,
    scrollbar: Option<ScrollbarGeom>,
    minimap: Option<MinimapGeom>,
    /// The lines sticky scroll pinned: where each is, and its row and column in the file.
    sticky: Vec<(Bounds<Pixels>, usize, usize)>,
}

pub struct HoverCard {
    /// The name it's for.
    range: Range<usize>,
    at: Point<Pixels>,
    keyboard: bool,
    info: crate::signature::Info,
}

/// What a project-wide definition search is for.
enum Then {
    Underline,
    Go,
    Hover(Range<usize>, bool),
}

pub struct Completion {
    pub ctx: Ctx,
    pub items: Vec<Item>,
    /// Indices into `items` that match what's typed, best first.
    pub shown: Vec<usize>,
    pub sel: usize,
}

pub struct Editor {
    focus: FocusHandle,
    pub buf: Buffer,
    pub mode: EditorMode,
    pub path: Option<PathBuf>,
    /// A new file not saved anywhere yet (⌘N): its number, "Untitled-2". Kept in the folder's
    /// session until it's saved or closed.
    pub untitled: Option<usize>,
    /// The file type picked in the mode line (an extension: "md", "rs"), over the one its name
    /// gives; a new file is plain text until one is picked.
    pub kind: Option<String>,
    pub root: Option<PathBuf>,
    pub placeholder: SharedString,
    pub read_only: bool,
    /// A password box: every character drawn as a dot, and nothing copied out.
    pub secret: bool,
    /// A message box: Enter sends (⇧Enter for a new line), long lines wrap.
    pub chat: bool,
    /// Long lines wrap at the box's width, which grows with them (a commit message).
    pub wrap: bool,
    /// A one-line field for code or a path, in the code font.
    pub code: bool,
    /// The file as last read or written here (a hash): what tells that something else wrote it since.
    disk: Option<u64>,
    /// A multi-line box as tall as its container (scrolling inside), not its lines (up to 10).
    pub fill_height: bool,
    /// A multi-line box grows with its lines up to this many, then scrolls inside.
    pub max_rows: usize,
    /// One line, but brackets and quotes close themselves as in code (a query box).
    pub pairs: bool,
    /// Enter always submits (a suggestion shown is taken with Tab instead).
    pub enter_submits: bool,
    /// Suggestions from outside (the chat's @files and /commands): given the line up to the
    /// cursor, the text the choice replaces and the choices.
    pub suggest: Option<Rc<dyn Fn(&str) -> Option<(String, Vec<complete::Item>)>>>,
    scroll_x: f32,
    scroll_y: f32,
    autoscroll: Option<bool>,
    /// Where a ⌘D run started (the first selection and the scroll), to come back to once
    /// every occurrence is selected.
    occurrence_origin: Option<(Range<usize>, f32)>,
    /// Grow selection (⌃⇧⌘→): the selections before each step, and what the last step left
    /// (with the text it was made in), so shrinking only undoes steps that are still true.
    grow: Vec<(Sel, Vec<Sel>)>,
    grow_after: (u64, Sel, Vec<Sel>),
    /// The suggestion list under the cursor (tags, attributes, words, import paths).
    pub completion: Option<Completion>,
    /// The name or import path under the mouse while ⌘ is held (underlined, ⌘-click follows it).
    link: Option<(Range<usize>, Hsla)>,
    /// Whether the last name hovered with ⌘ leads anywhere: (its range, buffer version, answer).
    link_memo: Option<(Range<usize>, u64, bool)>,
    cmd_held: bool,
    /// Project-wide lookups of names not found in the file, kept briefly so hover and click
    /// don't search twice.
    def_cache: std::collections::HashMap<String, (std::time::Instant, Option<crate::definition::Target>)>,
    def_pending: std::collections::HashSet<String>,
    layout: Option<Layout>,
    drag: Option<DragMode>,
    scroll_drag: Option<f32>,
    /// Dragging in the minimap: the view follows the pointer.
    minimap_drag: bool,
    layout_minimap: Option<MinimapGeom>,
    last_mouse: Point<Pixels>,
    autoscroll_task: Option<Task<()>>,
    marked: Option<Range<usize>>,
    blame: Option<Vec<Option<Arc<BlameCommit>>>>,
    pub blame_gutter: bool,
    blame_task: Option<Task<()>>,
    base_text: Option<Arc<String>>,
    marks: Vec<u8>,
    marks_task: Option<Task<()>>,
    /// The change card a click on a gutter mark opened.
    peek: Option<peek::Peek>,
    /// The right-click menu (code files only).
    menu: Option<ui::PopMenu<Editor>>,
    /// The file's functions and types for the buffer version they were read at.
    pub symbol_cache: crate::symbols::Cache,
    pub search: Option<String>,
    find_matches: Arc<Vec<Range<usize>>>,
    find_scope: Option<Range<usize>>,
    /// Folded regions: (first row, last hidden row); rows after the first are hidden.
    folds: Vec<(usize, usize)>,
    fold_decor: Option<Arc<DiffDecor>>,
    wrap_data: Option<Arc<WrapData>>,
    pub conflicts: Vec<crate::buffer::Conflict>,
    conflicts_ver: Option<u64>,
    /// Clickable conflict actions from the last layout: (bounds, conflict, action).
    conflict_hits: Vec<(Bounds<Pixels>, usize, ConflictAction)>,
    find_current: Option<usize>,
    pub user_email: Option<String>,
    /// A field's text size before the interface zoom; code follows ⌘+ / ⌘− instead (`text_px`).
    pub font_size: f32,
    char_w: Option<(f32, theme::Theme, f32)>,
    line_copy: Option<String>,
    center_on_next_layout: bool,
    layout_scrollbar: Option<ScrollbarGeom>,
    pub diff_role: DiffRole,
    lang: Option<Lang>,
    spans: Option<Arc<LineSpans>>,
    hl_task: Option<Task<()>>,
    pub diagnostics: Vec<Diag>,
    pub decor: Option<Arc<DiffDecor>>,
    pub decors: Option<Arc<DiffDecors>>,
    /// The diff shows only the changes and a few lines around them.
    pub changes_only: bool,
    /// The diff counts lines that differ only in spaces as the same (the text itself is untouched).
    pub ignore_spaces: bool,
    pub scroll_link: Option<Rc<Cell<(f32, u64)>>>,
    link_gen: u64,
    /// The problems card: the row it's for, where it hangs, and whether the keyboard opened it.
    hover_diag: Option<(usize, Point<Pixels>, bool)>,
    /// Where problems are drawn (underlines and end-of-line labels), for hovering.
    diag_hits: Vec<(Bounds<Pixels>, usize)>,
    /// The card for the name under the mouse (or the cursor, with ⌘K ⌘I): its declaration and docs.
    hover_info: Option<HoverCard>,
    /// The name the mouse rests on, before its card opens.
    hover_wait: Option<Range<usize>>,
    /// `.env` values to hide, per row, for this buffer version.
    env_masks: Option<(u64, Arc<Vec<Option<Range<usize>>>>)>,
    md: md_editor::State,
}

/// Lines per press for the scroll-view shortcuts.
const SCROLL_STEP: f32 = 3.;

const MARK_ADDED: u8 = 1;
const MARK_MODIFIED: u8 = 2;
const MARK_DELETED: u8 = 3;

fn hash_of(bytes: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

impl Editor {
    pub fn new(mode: EditorMode, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            buf: Buffer::new(""),
            mode,
            path: None,
            untitled: None,
            kind: None,
            root: None,
            placeholder: SharedString::default(),
            secret: false,
            chat: false,
            wrap: false,
            code: false,
            disk: None,
            fill_height: false,
            max_rows: 10,
            pairs: false,
            enter_submits: false,
            suggest: None,
            read_only: false,
            scroll_x: 0.,
            scroll_y: 0.,
            autoscroll: None,
            occurrence_origin: None,
            grow: Vec::new(),
            grow_after: (0, Sel::default(), Vec::new()),
            completion: None,
            link: None,
            link_memo: None,
            cmd_held: false,
            def_cache: Default::default(),
            def_pending: Default::default(),
            layout: None,
            drag: None,
            scroll_drag: None,
            minimap_drag: false,
            layout_minimap: None,
            last_mouse: Point::default(),
            autoscroll_task: None,
            marked: None,
            blame: None,
            blame_gutter: false,
            blame_task: None,
            base_text: None,
            marks: Vec::new(),
            marks_task: None,
            peek: None,
            menu: None,
            symbol_cache: Default::default(),
            search: None,
            find_matches: Arc::default(),
            find_scope: None,
            folds: Vec::new(),
            fold_decor: None,
            wrap_data: None,
            conflicts: Vec::new(),
            conflicts_ver: None,
            conflict_hits: Vec::new(),
            find_current: None,
            user_email: None,
            font_size: 12.,
            char_w: None,
            line_copy: None,
            center_on_next_layout: false,
            layout_scrollbar: None,
            diff_role: DiffRole::None,
            lang: None,
            spans: None,
            hl_task: None,
            diagnostics: Vec::new(),
            decor: None,
            decors: None,
            changes_only: false,
            ignore_spaces: false,
            scroll_link: None,
            link_gen: 0,
            hover_diag: None,
            diag_hits: Vec::new(),
            hover_info: None,
            hover_wait: None,
            env_masks: None,
            md: Default::default(),
        }
    }

    pub fn open(path: PathBuf, root: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut ed = Self::new(EditorMode::Full, cx);
        ed.load(path, root, cx);
        ed
    }

    pub fn load(&mut self, path: PathBuf, root: Option<PathBuf>, cx: &mut Context<Self>) {
        let bytes = std::fs::read(&path).unwrap_or_default();
        self.disk = Some(hash_of(&bytes));
        self.buf = self.buf.replaced(&String::from_utf8_lossy(&bytes));
        self.lang = highlight::detect(&path);
        self.path = Some(path);
        self.root = root;
        self.refresh_git(cx);
        self.schedule_highlight(Duration::ZERO, cx);
    }

    /// The file types the mode line offers: name, and the extension that stands for it.
    pub const KINDS: &'static [(&'static str, &'static str)] = &[
        ("Plain Text", "txt"), ("Markdown", "md"), ("Rust", "rs"), ("TypeScript", "ts"), ("TSX", "tsx"), ("JavaScript", "js"),
        ("JSON", "json"), ("YAML", "yaml"), ("TOML", "toml"), ("Python", "py"), ("Go", "go"), ("Java", "java"), ("HTML", "html"),
        ("CSS", "css"), ("Shell", "sh"), ("SQL", "sql"), ("Terraform", "tf"), ("CSV", "csv"), ("SVG", "svg"),
    ];

    /// This file's type as an extension: the one picked, else its name's, else "txt".
    pub fn type_ext(&self) -> String {
        self.kind.clone().or_else(|| self.path.as_ref().and_then(|p| p.extension()).map(|x| x.to_string_lossy().to_lowercase())).unwrap_or_else(|| "txt".into())
    }

    /// The type's name for the mode line ("Markdown"), or the extension when it has none.
    pub fn type_label(&self) -> String {
        let ext = self.type_ext();
        let ext = match ext.as_str() { "markdown" | "mdx" => "md", "yml" => "yaml", "jsx" | "mjs" | "cjs" => "js", "bash" | "zsh" => "sh", other => other }.to_string();
        Self::KINDS.iter().find(|(_, e)| *e == ext).map(|(n, _)| n.to_string()).unwrap_or(ext)
    }

    /// Treat the text as this type (highlighting, preview, the name a new file is saved under).
    pub fn set_kind(&mut self, ext: &str, cx: &mut Context<Self>) {
        let from_name = self.path.as_ref().and_then(|p| p.extension()).map(|x| x.to_string_lossy().to_lowercase());
        self.kind = (from_name.as_deref() != Some(ext)).then(|| ext.to_string());
        self.set_language(if ext == "txt" { "" } else { ext }, cx);
        cx.notify();
    }

    /// Where its rendered preview reads from: its file, or for a new file a name in `root`
    /// with its type ("Untitled-1.md"); the text itself comes from the editor.
    pub fn preview_path(&self, root: &std::path::Path) -> Option<PathBuf> {
        match (&self.path, self.untitled) {
            (Some(p), _) => Some(match &self.kind { Some(k) => p.with_extension(k), None => p.clone() }),
            (None, Some(n)) => Some(root.join(format!("Untitled-{n}.{}", self.type_ext()))),
            (None, None) => None,
        }
    }

    /// Highlights the text as this kind of file (by extension: "json", "js", "html"…; "" for none).
    pub fn set_language(&mut self, ext: &str, cx: &mut Context<Self>) {
        let lang = if ext.is_empty() { None } else { highlight::detect(std::path::Path::new(&format!("x.{ext}"))) };
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        self.spans = None;
        self.schedule_highlight(Duration::ZERO, cx);
        cx.notify();
    }

    /// Re-highlights the whole buffer in the background (tree-sitter is fast enough).
    fn schedule_highlight(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if self.lang.is_none() {
            self.lang = self.path.as_deref().and_then(highlight::detect);
        }
        let Some(lang) = self.lang else { return };
        let text = self.buf.text();
        let version = self.buf.version();
        self.hl_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let spans = cx.background_executor().spawn(async move { highlight::highlight(lang, &text) }).await;
            this.update(cx, |ed, cx| {
                if ed.buf.version() == version {
                    ed.spans = spans.map(Arc::new);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Matches highlighted by the find bar (char ranges), with the current one emphasized.
    pub fn set_find_matches(&mut self, matches: Arc<Vec<Range<usize>>>, current: Option<usize>, cx: &mut Context<Self>) {
        self.find_matches = matches;
        self.find_current = current;
        cx.notify();
    }

    /// The lines "find in selection" looks in, shaded while the find bar is open.
    pub fn set_find_scope(&mut self, scope: Option<Range<usize>>, cx: &mut Context<Self>) {
        if self.find_scope != scope {
            self.find_scope = scope;
            cx.notify();
        }
    }

    /// Replaces a range as one undo step (used by find & replace).
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        self.buf.replace(range, text, None, crate::buffer::EditKind::Other);
        self.after_edit(cx);
    }

    pub fn set_diagnostics(&mut self, diags: Vec<Diag>, cx: &mut Context<Self>) {
        self.diagnostics = diags;
        cx.notify();
    }

    /// How far the view is scrolled down, in pixels.
    #[cfg(test)]
    pub fn scroll_top(&self) -> f32 {
        self.scroll_y
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn text(&self) -> String {
        self.buf.text()
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buf = self.buf.replaced(text);
        self.buf.sel = Sel::at(self.buf.len());
        self.scroll_x = 0.;
        self.scroll_y = 0.;
        self.autoscroll = Some(false);
        if self.lang.is_some() {
            self.schedule_highlight(Duration::ZERO, cx);
        }
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    pub fn rel_path(&self) -> Option<String> {
        let (path, root) = (self.path.as_ref()?, self.root.as_ref()?);
        path.strip_prefix(root).ok().map(|p| p.to_string_lossy().to_string())
    }

    pub fn cursor_rc(&self) -> (usize, usize) {
        self.buf.pos_to_rc(self.buf.sel.head)
    }

    /// The width of a character, once drawn (monospace).
    #[cfg(test)]
    pub(crate) fn char_width(&self) -> Option<f32> {
        self.char_w.map(|(_, _, w)| w)
    }

    /// The size its text is drawn at: code at the code text size, a field of the interface at its
    /// own size times the interface zoom.
    pub(crate) fn text_px(&self) -> f32 {
        if self.mode == EditorMode::Full { crate::ui::code_size() } else { self.font_size * crate::ui::scale() }
    }

    pub fn line_height(&self) -> f32 {
        (self.text_px() * theme::code_line_height()).round()
    }

    pub fn go_to(&mut self, row: usize, col: usize, cx: &mut Context<Self>) {
        let pos = self.buf.rc_to_pos(row, col);
        self.buf.single_cursor();
        self.reveal_row(row.min(self.buf.line_count().saturating_sub(1)));
        self.buf.sel = Sel::at(pos);
        self.autoscroll = Some(false);
        self.center_on_next_layout = true;
        cx.notify();
    }

    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.buf.single_cursor();
        let (row, _) = self.buf.pos_to_rc(range.start.min(self.buf.len()));
        self.reveal_row(row);
        self.buf.sel = Sel { anchor: range.start, head: range.end };
        self.autoscroll = Some(false);
        self.center_on_next_layout = true;
        cx.notify();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        if self.changed_on_disk() {
            anyhow::bail!("it was changed by another program. Press ⌘S in its tab to choose which version to keep");
        }
        self.save_over(cx)
    }

    /// Something else wrote the file since it was read or saved here, and not what's typed here.
    /// A file deleted meanwhile is not: saving puts it back.
    pub fn changed_on_disk(&self) -> bool {
        let (Some(path), Some(seen)) = (&self.path, self.disk) else { return false };
        std::fs::read(path).is_ok_and(|now| hash_of(&now) != seen && now != self.buf.text_for_disk().as_bytes())
    }

    /// Writes the file whatever is in it now.
    pub fn save_over(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let Some(path) = self.path.clone() else { anyhow::bail!("no path") };
        let text = self.buf.text_for_disk();
        std::fs::write(&path, &text)?;
        self.disk = Some(hash_of(text.as_bytes()));
        self.buf.mark_saved();
        self.refresh_git(cx);
        cx.emit(EditorEvent::Saved);
        cx.notify();
        Ok(())
    }

    /// A new file just written to `path` (Save As): it's that file now, its text as typed,
    /// highlighted for its type, nothing left to save.
    pub fn load_keeping_text(&mut self, path: PathBuf, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.kind = None;
        self.lang = highlight::detect(&path);
        self.disk = Some(hash_of(self.buf.text_for_disk().as_bytes()));
        self.path = Some(path);
        self.root = root;
        self.buf.mark_saved();
        self.refresh_git(cx);
        self.schedule_highlight(Duration::ZERO, cx);
        cx.emit(EditorEvent::Saved);
        cx.notify();
    }

    /// Reloads from disk when the file changed outside and there are no unsaved edits.
    pub fn reload_if_clean(&mut self, cx: &mut Context<Self>) {
        if !self.buf.is_dirty() {
            self.reload(cx);
        }
    }

    /// The file as it is on disk (one step back with ⌘Z).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(path) = &self.path else { return };
        let Ok(bytes) = std::fs::read(path) else { return };
        self.disk = Some(hash_of(&bytes));
        let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
        if text != self.buf.text() {
            crate::util::trace_render(&format!("editor text reloaded {:?}", self.path));
            self.buf.set_text(&text, true);
            self.buf.mark_saved();
            self.after_edit(cx);
            self.refresh_git(cx);
        }
    }

    pub fn apply_format(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buf.set_text(text, true);
        self.after_edit(cx);
    }

    // ------------------------------------------------------------ git integration

    pub fn refresh_git(&mut self, cx: &mut Context<Self>) {
        self.refresh_base(cx);
        self.refresh_blame(cx);
    }

    pub fn refresh_base(&mut self, cx: &mut Context<Self>) {
        let (Some(root), Some(rel)) = (self.root.clone(), self.rel_path()) else { return };
        let task = cx.background_executor().spawn(async move { git::read_rev(&root, &git::Rev::Index, &rel) });
        self.marks_task = Some(cx.spawn(async move |this, cx| {
            let base = task.await;
            this.update(cx, |ed, cx| {
                // The same base (the index didn't change for this file): the marks stand.
                if ed.base_text.as_deref() == base.as_ref() {
                    return;
                }
                crate::util::trace_render(&format!("editor base replaced {:?}", ed.path));
                ed.base_text = base.map(Arc::new);
                ed.schedule_marks(Duration::ZERO, cx);
            })
            .ok();
        }));
    }

    pub fn refresh_blame(&mut self, cx: &mut Context<Self>) {
        if self.mode != EditorMode::Full {
            return;
        }
        let (Some(root), Some(rel)) = (self.root.clone(), self.rel_path()) else { return };
        let text = self.buf.text();
        let version = self.buf.version();
        let task = cx
            .background_executor()
            .spawn(async move { git::blame(&root, &rel, None, Some(&text)).ok() });
        self.blame_task = Some(cx.spawn(async move |this, cx| {
            let blame = task.await;
            this.update(cx, |ed, cx| {
                if ed.buf.version() == version {
                    ed.set_blame_lines(blame.map(|b| b.lines), cx);
                }
            })
            .ok();
        }));
    }

    fn schedule_marks(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if let DiffRole::Right { inline } = self.diff_role {
            let base = self.base_text.clone().unwrap_or_default();
            let decors = compute_decors_ws(base, &self.buf.text(), self.ignore_spaces);
            let decors = Arc::new(if self.changes_only { changes_only(decors, DIFF_CONTEXT) } else { decors });
            crate::util::trace_render(&format!("editor diff marks replaced {:?}", self.path));
            self.decor = Some(if inline { decors.inline.clone() } else { decors.right.clone() });
            self.decors = Some(decors);
            cx.notify();
            return;
        }
        let Some(base) = self.base_text.clone() else {
            self.marks.clear();
            return;
        };
        let current = self.buf.text();
        self.marks_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let marks = cx
                .background_executor()
                .spawn(async move { compute_marks(&base, &current) })
                .await;
            this.update(cx, |ed, cx| {
                ed.marks = marks;
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn set_blame_lines(&mut self, lines: Option<Vec<Option<Arc<BlameCommit>>>>, cx: &mut Context<Self>) {
        let shas = |l: &Option<Vec<Option<Arc<BlameCommit>>>>| l.as_ref().map(|v| v.iter().map(|c| c.as_ref().map(|c| c.sha.clone())).collect::<Vec<_>>());
        if shas(&self.blame) == shas(&lines) {
            return;
        }
        crate::util::trace_render(&format!("editor blame replaced {:?}", self.path));
        self.blame = lines;
        cx.notify();
    }

    /// Replaces the text of a read-only view without touching scroll position.
    pub fn set_view_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.buf.text() != text {
            self.buf = self.buf.replaced(text);
            self.schedule_highlight(Duration::ZERO, cx);
            cx.notify();
        }
    }

    pub fn set_changes_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.changes_only != on {
            self.changes_only = on;
            self.schedule_marks(Duration::ZERO, cx);
        }
    }

    pub fn set_ignore_spaces(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.ignore_spaces != on {
            self.ignore_spaces = on;
            self.schedule_marks(Duration::ZERO, cx);
        }
    }

    pub fn set_inline_diff(&mut self, inline: bool, cx: &mut Context<Self>) {
        if let DiffRole::Right { .. } = self.diff_role {
            self.diff_role = DiffRole::Right { inline };
            if let Some(d) = &self.decors {
                self.decor = Some(if inline { d.inline.clone() } else { d.right.clone() });
            }
            cx.notify();
        }
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .key_context(if self.lang == Some(Lang::Markdown) { "Editor markdown" } else { "Editor" })
            .track_focus(&self.focus)
            .cursor(if self.link.is_some() { CursorStyle::PointingHand } else { CursorStyle::IBeam })
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_action(cx.listener(Self::go_to_definition_action))
            .on_action(cx.listener(Self::show_hover))
            .on_action(cx.listener(Self::md_bold))
            .on_action(cx.listener(Self::md_italic))
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::move_word_left))
            .on_action(cx.listener(Self::move_word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::move_part_left))
            .on_action(cx.listener(Self::move_part_right))
            .on_action(cx.listener(Self::select_part_left))
            .on_action(cx.listener(Self::select_part_right))
            .on_action(cx.listener(Self::delete_part_left))
            .on_action(cx.listener(Self::move_line_start))
            .on_action(cx.listener(Self::move_line_end))
            .on_action(cx.listener(Self::select_line_start))
            .on_action(cx.listener(Self::select_line_end))
            .on_action(cx.listener(Self::move_doc_start))
            .on_action(cx.listener(Self::move_doc_end))
            .on_action(cx.listener(Self::select_doc_start))
            .on_action(cx.listener(Self::select_doc_end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::select_page_up))
            .on_action(cx.listener(Self::select_page_down))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::delete_to_line_start))
            .on_action(cx.listener(Self::kill_line))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::newline_above))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::select_line))
            .on_action(cx.listener(Self::select_next_occurrence))
            .on_action(cx.listener(Self::select_all_occurrences))
            .on_action(cx.listener(Self::add_cursor_above))
            .on_action(cx.listener(Self::add_cursor_below))
            .on_action(cx.listener(Self::split_selection_into_lines))
            .on_action(cx.listener(Self::grow_selection))
            .on_action(cx.listener(Self::shrink_selection))
            .on_action(cx.listener(Self::fold))
            .on_action(cx.listener(Self::unfold))
            .on_action(cx.listener(Self::fold_all))
            .on_action(cx.listener(Self::unfold_all))
            .on_action(cx.listener(Self::next_conflict))
            .on_action(cx.listener(Self::prev_conflict))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::move_line_up))
            .on_action(cx.listener(Self::move_line_down))
            .on_action(cx.listener(Self::duplicate_line_down))
            .on_action(cx.listener(Self::duplicate_line_up))
            .on_action(cx.listener(Self::delete_line))
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::scroll_line_up))
            .on_action(cx.listener(Self::scroll_line_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::context_menu))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll(cx.listener(Self::scroll_wheel))
            .child(EditorElement { editor: cx.entity() })
            .children(self.completion_popup(cx))
            .children(self.hover_popup(cx))
            .children(self.peek_popup(cx))
            .children(self.menu.as_ref().map(|m| ui::pop_menu(m, |e| &mut e.menu, window, cx)))
    }
}
