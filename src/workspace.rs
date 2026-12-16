//! The window: its state, the requests from its views, and how it is drawn (see `ws_chrome`).

use crate::commit_view::CommitView;
use crate::diff_edit::DiffEditView;
use crate::diff_view::DiffView;
use crate::keymap::{self, KeysPanel};
use crate::diagnostics::FileDiags;
use crate::editor::{Diag, Severity};
use crate::search::{SearchEvent, SearchPanel};
use crate::settings::Settings;
use crate::terminal::{TerminalEvent, TerminalView};
use std::cell::RefCell;
use std::collections::HashMap;
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::file_tree::{FileTree, OpenInDefaultApp};
use crate::git::{self, Rev};
use crate::git_panel::GitPanel;
use crate::preview::{self, PreviewView};
use crate::repo::{Repo, RepoEvent};
use crate::request::{DiffSpec, Request};
use crate::{theme, tools, ui, util};
use futures::StreamExt;
use gpui::prelude::*;
use gpui::*;
// Sizes follow the interface zoom.
use crate::ui::px;
use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

// Go to symbol, the problems panel and the change peek's diff: new code kept out of this file.
#[path = "code_nav.rs"]
mod code_nav;

// The project menu, window color, start screens, zen mode, the ⌘K hints.
#[path = "shell.rs"]
mod shell;
#[path = "ws_chrome.rs"]
mod ws_chrome;
use ws_chrome::{GAP, TOOLBAR_H};
#[path = "ws_live.rs"]
mod ws_live;
#[path = "ws_output.rs"]
mod ws_output;
#[path = "ws_ask.rs"]
mod ws_ask;
#[path = "ws_spaces.rs"]
mod ws_spaces;
#[path = "ws_session.rs"]
mod ws_session;
#[path = "ws_panes.rs"]
mod ws_panes;
#[path = "ws_open.rs"]
mod ws_open;
#[path = "ws_home.rs"]
mod ws_home;
#[path = "ws_palette.rs"]
mod ws_palette;
#[path = "ws_cmd.rs"]
mod ws_cmd;

#[path = "ws_find.rs"]
mod ws_find;
#[path = "ws_markdown.rs"]
mod ws_markdown;
#[path = "ws_settings.rs"]
mod ws_settings;
#[path = "ws_checks.rs"]
mod ws_checks;
#[path = "ws_compare.rs"]
mod ws_compare;
#[path = "ws_outline.rs"]
mod ws_outline;

actions!(
    workspace,
    [
        FindFile, CommandPalette, FindInFile, FindReplaceInFile, ToggleWordWrap, FindNext, FindPrev, ShowFiles, ShowGit, ToggleSidebar,
        ToggleOutput, FocusEditor, FocusSidebar, Save, NewUntitled, CloseTab, ReopenClosedTab, NextTab, PrevTab, FormatFile,
        ToggleBlame, ZoomIn, ZoomOut, Quit, GoToLine, RunShell, FocusCommit, ShowKeys, Lint,
        OutputDown, OutputUp, OutputPageDown, OutputPageUp, OutputTop, OutputBottom, OutputOpen, OutputLeave,
        OpenFolder, OpenFolderNewWindow, CloseFolder, NextWindow, SearchAll, ShowKeysPanel, ToggleSidebarSide,
        UiZoomIn, UiZoomOut, UiZoomReset, ShowSettings,
        SplitRight, SplitDown, ClosePane, ZoomPane, FocusLeft, FocusRight, FocusUp, FocusDown,
        NewTerminal, ToggleTerminal, PaneBuffers,
        GoBack, GoForward, TogglePreview, PreviewToSide,
        MoveItemLeft, MoveItemRight, MoveItemUp, MoveItemDown,
        Buffer1, Buffer2, Buffer3, Buffer4, Buffer5, Buffer6, Buffer7, Buffer8, Buffer9,
        Space1, Space2, Space3, Space4, Space5, Space6, Space7, Space8, Space9,
        ToSpace1, ToSpace2, ToSpace3, ToSpace4, ToSpace5, ToSpace6, ToSpace7, ToSpace8, ToSpace9,
        LastSpace, NextSpace, PrevSpace, NewSpace, CloseSpace, SpaceOverview, ToggleZen, ExitZen, GoToSymbol, FindUsages, RenameSymbol,
        ModeCode, ModeReview, ModeHistory, ModeData, ModeApi,
        ToggleFocusMode, ExportHtml, ExportPdf,
    ]
);

pub fn bind_keys() {
    crate::keybindings::collect([
        crate::keybindings::kb("cmd-p", FindFile, None),
        crate::keybindings::kb("cmd-;", CommandPalette, None),
        crate::keybindings::kb("cmd-shift-p", CommandPalette, None),
        crate::keybindings::kb("cmd-shift-o", GoToSymbol, None),
        crate::keybindings::kb("shift-f12", FindUsages, None),
        crate::keybindings::kb("f2", RenameSymbol, Some("Editor")),
        crate::keybindings::kb("cmd-f", FindInFile, None),
        crate::keybindings::kb("alt-cmd-f", FindReplaceInFile, None),
        crate::keybindings::kb("alt-z", ToggleWordWrap, None),
        crate::keybindings::kb("cmd-g", FindNext, None),
        crate::keybindings::kb("cmd-shift-g", FindPrev, None),
        crate::keybindings::kb("cmd-shift-e", ShowFiles, None),
        crate::keybindings::kb("ctrl-shift-g", ShowGit, None),
        crate::keybindings::kb("cmd-b", ToggleSidebar, None),
        crate::keybindings::kb("cmd-j", ToggleOutput, None),
        crate::keybindings::kb("ctrl-`", ToggleTerminal, None),
        crate::keybindings::kb("cmd-1", Buffer1, None),
        crate::keybindings::kb("cmd-2", Buffer2, None),
        crate::keybindings::kb("cmd-3", Buffer3, None),
        crate::keybindings::kb("cmd-4", Buffer4, None),
        crate::keybindings::kb("cmd-5", Buffer5, None),
        crate::keybindings::kb("cmd-6", Buffer6, None),
        crate::keybindings::kb("cmd-7", Buffer7, None),
        crate::keybindings::kb("cmd-8", Buffer8, None),
        crate::keybindings::kb("cmd-9", Buffer9, None),
        // Spaces: ⌃1–9 go to one, ⌃⌥1–9 move the tab there, ⌃0 the last one.
        crate::keybindings::kb("ctrl-1", Space1, None),
        crate::keybindings::kb("ctrl-2", Space2, None),
        crate::keybindings::kb("ctrl-3", Space3, None),
        crate::keybindings::kb("ctrl-4", Space4, None),
        crate::keybindings::kb("ctrl-5", Space5, None),
        crate::keybindings::kb("ctrl-6", Space6, None),
        crate::keybindings::kb("ctrl-7", Space7, None),
        crate::keybindings::kb("ctrl-8", Space8, None),
        crate::keybindings::kb("ctrl-9", Space9, None),
        crate::keybindings::kb("ctrl-alt-1", ToSpace1, None),
        crate::keybindings::kb("ctrl-alt-2", ToSpace2, None),
        crate::keybindings::kb("ctrl-alt-3", ToSpace3, None),
        crate::keybindings::kb("ctrl-alt-4", ToSpace4, None),
        crate::keybindings::kb("ctrl-alt-5", ToSpace5, None),
        crate::keybindings::kb("ctrl-alt-6", ToSpace6, None),
        crate::keybindings::kb("ctrl-alt-7", ToSpace7, None),
        crate::keybindings::kb("ctrl-alt-8", ToSpace8, None),
        crate::keybindings::kb("ctrl-alt-9", ToSpace9, None),
        crate::keybindings::kb("ctrl-0", LastSpace, None),
        crate::keybindings::kb("ctrl-cmd-down", NextSpace, None),
        crate::keybindings::kb("ctrl-cmd-up", PrevSpace, None),
        crate::keybindings::kb("cmd-k n", NewSpace, None),
        crate::keybindings::kb("cmd-k w", CloseSpace, None),
        crate::keybindings::kb("cmd-k o", SpaceOverview, None),
        // The same in one press.
        crate::keybindings::kb("ctrl-cmd-n", NewSpace, None),
        crate::keybindings::kb("ctrl-cmd-w", CloseSpace, None),
        crate::keybindings::kb("ctrl-cmd-o", SpaceOverview, None),
        crate::keybindings::kb("alt-cmd-o", OpenInDefaultApp, None),
        crate::keybindings::kb("cmd-k z", ToggleZen, None),
        crate::keybindings::kb("escape", ExitZen, Some("Workspace && zen")),
        crate::keybindings::kb("cmd-alt-enter", ZoomPane, None),
        crate::keybindings::kb("cmd-0", FocusSidebar, None),
        crate::keybindings::kb("cmd-alt-1", ModeCode, None),
        crate::keybindings::kb("cmd-alt-2", ModeReview, None),
        crate::keybindings::kb("cmd-alt-3", ModeHistory, None),
        crate::keybindings::kb("cmd-alt-4", ModeData, None),
        crate::keybindings::kb("cmd-alt-5", ModeApi, None),
        // Directions: arrows, or j ← · k ↓ · l ↑ · ; → (home row).
        crate::keybindings::kb("cmd-alt-{left}", FocusLeft, None),
        crate::keybindings::kb("cmd-alt-{down}", FocusDown, None),
        crate::keybindings::kb("cmd-alt-{up}", FocusUp, None),
        crate::keybindings::kb("cmd-alt-{right}", FocusRight, None),
        crate::keybindings::kb("cmd-alt-shift-left", MoveItemLeft, None),
        crate::keybindings::kb("cmd-alt-shift-right", MoveItemRight, None),
        crate::keybindings::kb("cmd-alt-shift-up", MoveItemUp, None),
        crate::keybindings::kb("cmd-alt-shift-down", MoveItemDown, None),
        crate::keybindings::kb("cmd-alt-shift-{left}", MoveItemLeft, None),
        crate::keybindings::kb("cmd-alt-shift-{down}", MoveItemDown, None),
        crate::keybindings::kb("cmd-alt-shift-{up}", MoveItemUp, None),
        crate::keybindings::kb("cmd-alt-shift-{right}", MoveItemRight, None),
        crate::keybindings::kb("ctrl-cmd-left", PrevTab, None),
        crate::keybindings::kb("ctrl-cmd-right", NextTab, None),
        crate::keybindings::kb("ctrl-cmd-{left}", PrevTab, None),
        crate::keybindings::kb("ctrl-cmd-{right}", NextTab, None),
        crate::keybindings::kb("cmd-alt-up", FocusUp, None),
        crate::keybindings::kb("cmd-alt-down", FocusDown, None),
        crate::keybindings::kb("cmd-\\", SplitRight, None),
        crate::keybindings::kb("cmd-shift-\\", SplitDown, None),
        crate::keybindings::kb("cmd-|", SplitDown, None),
        crate::keybindings::kb("cmd-shift-w", ClosePane, None),
        crate::keybindings::kb("cmd-t", NewTerminal, None),
        crate::keybindings::kb("cmd-e", PaneBuffers, None),
        crate::keybindings::kb("cmd-s", Save, None),
        crate::keybindings::kb("cmd-n", NewUntitled, None),
        crate::keybindings::kb("cmd-w", CloseTab, None),
        crate::keybindings::kb("cmd-shift-t", ReopenClosedTab, None),
        crate::keybindings::kb("ctrl-tab", NextTab, None),
        crate::keybindings::kb("ctrl-shift-tab", PrevTab, None),
        crate::keybindings::kb("cmd-shift-]", NextTab, None),
        crate::keybindings::kb("cmd-shift-[", PrevTab, None),
        crate::keybindings::kb("cmd-alt-right", FocusRight, None),
        crate::keybindings::kb("cmd-alt-left", FocusLeft, None),
        crate::keybindings::kb("shift-alt-f", FormatFile, None),
        // Window managers (AeroSpace) often take ⌥⇧F, so Format has a ⌃ key too.
        crate::keybindings::kb("ctrl-shift-f", FormatFile, None),
        crate::keybindings::kb("cmd-alt-b", ToggleBlame, None),
        crate::keybindings::kb("cmd-=", ZoomIn, None),
        crate::keybindings::kb("cmd--", ZoomOut, None),
        // ⌘⇧= / ⌘⇧− / ⌘⇧0 reach the app as ⌘+ / ⌘_ / ⌘): the interface, not the code text.
        crate::keybindings::kb("cmd-+", UiZoomIn, None),
        crate::keybindings::kb("cmd-_", UiZoomOut, None),
        crate::keybindings::kb("cmd-)", UiZoomReset, None),
        crate::keybindings::kb("cmd-,", ShowSettings, None),
        crate::keybindings::kb("cmd-q", Quit, None),
        crate::keybindings::kb("ctrl-g", GoToLine, None),
        crate::keybindings::kb("ctrl-shift-1", RunShell, None),
        crate::keybindings::kb("cmd-k cmd-s", ShowKeysPanel, None),
        crate::keybindings::kb("cmd-o", OpenFolder, None),
        crate::keybindings::kb("cmd-shift-v", TogglePreview, None),
        crate::keybindings::kb("cmd-k v", PreviewToSide, None),
        crate::keybindings::kb("ctrl-cmd-v", PreviewToSide, None),
        crate::keybindings::kb("cmd-k f", CloseFolder, None),
        crate::keybindings::kb("cmd-shift-n", OpenFolderNewWindow, None),
        crate::keybindings::kb("ctrl--", GoBack, None),
        crate::keybindings::kb("ctrl-shift--", GoForward, None),
        crate::keybindings::kb("cmd-`", NextWindow, None),
        crate::keybindings::kb("cmd-shift-f", SearchAll, None),
        crate::keybindings::kb("cmd-k cmd-b", ToggleSidebarSide, None),
    ]);
    let o = Some("Output");
    crate::keybindings::collect([
        crate::keybindings::kb("{down}", OutputDown, o),
        crate::keybindings::kb("down", OutputDown, o),
        crate::keybindings::kb("{up}", OutputUp, o),
        crate::keybindings::kb("up", OutputUp, o),
        crate::keybindings::kb("space", OutputPageDown, o),
        crate::keybindings::kb("pagedown", OutputPageDown, o),
        crate::keybindings::kb("pageup", OutputPageUp, o),
        crate::keybindings::kb("g", OutputTop, o),
        crate::keybindings::kb("home", OutputTop, o),
        crate::keybindings::kb("shift-g", OutputBottom, o),
        crate::keybindings::kb("end", OutputBottom, o),
        crate::keybindings::kb("enter", OutputOpen, o),
        crate::keybindings::kb("escape", OutputLeave, o),
    ]);
    // In the non-text panes, ":" opens the command line and "/" finds files, like a terminal UI.
    // Not while typing a name or a commit message.
    for ctx in ["FileTree && !typing", "GitPanel && !typing", "DiffView && !typing", "CommitView && !typing", "Output"] {
        crate::keybindings::collect([
            crate::keybindings::kb("shift-;", CommandPalette, Some(ctx)),
            crate::keybindings::kb(":", CommandPalette, Some(ctx)),
            crate::keybindings::kb("/", FindFile, Some(ctx)),
            crate::keybindings::kb("!", RunShell, Some(ctx)),
            crate::keybindings::kb("shift-1", RunShell, Some(ctx)),
        ]);
    }
}

/// How wide the sidebar's resize edge is to grab (real pixels, centered on its line).
const GRAB_W: f32 = 12.;
/// Width the window buttons take from the left edge.
const LIGHTS_W: f32 = 76.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Files,
    Search,
    /// The open file's symbols (or a page's headings), in the Files / Search switch.
    Outline,
    Git,
    /// Saved database connections.
    Databases,
    /// API requests: collections, history, environments.
    Api,
    /// The repository's pull requests (`gh`), reviewed in their own tab.
    Prs,
    /// Branches and commits: the Git tab in the stage, its branches tree here.
    History,
    /// Settings, and its Shortcuts tab (the shortcuts list).
    Settings,
    Keys,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CmdMode {
    Command,
    Search,
    Files,
    Buffers,
    /// The symbols (functions, types…) of the file in the active pane.
    Symbols,
    /// Picking the branch to compare `compare_from` to.
    CompareTo,
    /// The places the name at the cursor is used (`usages`).
    Usages,
    /// Typing the new name for the one at `rename_at`.
    Rename,
    /// Picking a theme: the whole window wears the one selected.
    Themes,
}

#[derive(Default)]
struct CmdItem {
    label: String,
    detail: String,
    value: String,
    positions: Vec<usize>,
    exec: bool,
    /// What it's listed under, its icon and its shortcut (the palette's rows).
    group: &'static str,
    icon: &'static str,
    keys: String,
    /// What choosing it does, when it isn't a file or a line to run.
    go: Option<std::rc::Rc<ws_palette::Go>>,
}

enum TabKind {
    Editor(Entity<Editor>),
    Diff(Entity<DiffView>),
    DiffEdit(Entity<DiffEditView>),
    Commit(Entity<CommitView>),
    Terminal(Entity<TerminalView>),
    Merge(Entity<crate::merge_view::MergeView>),
    Preview(Entity<PreviewView>),
    Db(Entity<crate::db_view::DbView>),
    Api(Entity<crate::api_view::ApiView>),
    Git(Entity<crate::git_panel::view::GitView>),
    /// A pull request's review.
    Pr(Entity<crate::git_panel::pr::PrView>),
}

/// What the find bar (⌘F) searches: a text editor, a read-only diff, a Markdown page or a terminal.
#[derive(Clone)]
enum FindOn {
    Editor(WeakEntity<Editor>),
    Diff(WeakEntity<DiffView>),
    Page(WeakEntity<PreviewView>),
    Terminal(WeakEntity<TerminalView>),
}

impl FindOn {
    fn id(&self) -> EntityId {
        match self {
            FindOn::Editor(e) => e.entity_id(),
            FindOn::Diff(d) => d.entity_id(),
            FindOn::Page(p) => p.entity_id(),
            FindOn::Terminal(t) => t.entity_id(),
        }
    }
}

/// Tiling layout of panes, like zellij / tmux / iTerm splits.
#[derive(Clone, Debug)]
enum Layout {
    Pane(usize),
    Split { vertical: bool, ratio: f32, a: Box<Layout>, b: Box<Layout> },
}

impl Layout {
    fn panes(&self, out: &mut Vec<usize>) {
        match self {
            Layout::Pane(id) => out.push(*id),
            Layout::Split { a, b, .. } => {
                a.panes(out);
                b.panes(out);
            }
        }
    }

    fn replace_pane(&mut self, id: usize, new: Layout) -> bool {
        match self {
            Layout::Pane(p) if *p == id => {
                *self = new;
                true
            }
            Layout::Pane(_) => false,
            Layout::Split { a, b, .. } => a.replace_pane(id, new.clone()) || b.replace_pane(id, new),
        }
    }


    /// Removes a pane; its sibling takes the parent's place.
    fn remove_pane(&mut self, id: usize) -> bool {
        let Layout::Split { a, b, .. } = self else { return false };
        if matches!(**a, Layout::Pane(p) if p == id) {
            *self = (**b).clone();
            return true;
        }
        if matches!(**b, Layout::Pane(p) if p == id) {
            *self = (**a).clone();
            return true;
        }
        a.remove_pane(id) || b.remove_pane(id)
    }

    /// How many times the area holding `id` has been halved (0 = whole area).
    fn depth(&self, id: usize) -> Option<usize> {
        match self {
            Layout::Pane(p) => (*p == id).then_some(0),
            Layout::Split { a, b, .. } => a.depth(id).or_else(|| b.depth(id)).map(|d| d + 1),
        }
    }

    fn max_depth(&self) -> usize {
        match self {
            Layout::Pane(_) => 0,
            Layout::Split { a, b, .. } => 1 + a.max_depth().max(b.max_depth()),
        }
    }

    fn at_path(&mut self, path: &str) -> Option<&mut Layout> {
        let mut node = self;
        for step in path.chars() {
            node = match node {
                Layout::Split { a, b, .. } => if step == 'a' { a } else { b },
                Layout::Pane(_) => return None,
            };
        }
        Some(node)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DropZone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

impl DropZone {
    /// Which part of a pane the cursor is over: the outer quarter on each side splits.
    fn at(bounds: Bounds<Pixels>, p: Point<Pixels>) -> Self {
        let x = (p.x - bounds.left()) / bounds.size.width;
        let y = (p.y - bounds.top()) / bounds.size.height;
        let edge = 0.25;
        let candidates = [(x, DropZone::Left), (1. - x, DropZone::Right), (y, DropZone::Top), (1. - y, DropZone::Bottom)];
        candidates
            .into_iter()
            .filter(|(d, _)| *d < edge)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, z)| z)
            .unwrap_or(DropZone::Center)
    }

    fn from_dir(dx: i32, dy: i32) -> Self {
        match (dx.signum(), dy.signum()) {
            (-1, _) => DropZone::Left,
            (1, _) => DropZone::Right,
            (_, -1) => DropZone::Top,
            _ => DropZone::Bottom,
        }
    }
}

/// Splits are limited by size, not count: an area can be halved until it is 1/8 of the
/// window (half → quarter → eighth), which also caps the layout at 8 splits.
const MAX_SPLIT_DEPTH: usize = 3;

/// A space: a main area of its own (its splits, their tabs, the sidebar section it shows).
/// The current one's state is in the workspace's own fields; the others keep theirs here.
struct SpaceSlot {
    name: String,
    /// Index into SPACE_COLORS.
    color: usize,
    saved: Option<SpaceState>,
}

struct SpaceState {
    panes: Vec<Pane>,
    layout: Layout,
    focused_pane: usize,
    prev_pane: usize,
    zoomed: bool,
    side: Side,
    side_visible: bool,
}

fn side_name(s: Side) -> &'static str {
    match s {
        Side::Files => "files",
        Side::Search => "search",
        Side::Outline => "outline",
        Side::Git => "git",
        Side::Databases => "databases",
        Side::Api => "api",
        Side::Prs => "prs",
        Side::History => "history",
        Side::Settings => "settings",
        Side::Keys => "keys",
    }
}

fn side_of(name: &str) -> Side {
    match name {
        "search" => Side::Search,
        "outline" => Side::Outline,
        "git" => Side::Git,
        "databases" => Side::Databases,
        "api" => Side::Api,
        "prs" => Side::Prs,
        "history" => Side::History,
        "keys" => Side::Keys,
        "settings" => Side::Settings,
        _ => Side::Files,
    }
}

/// Each space's color, in turn (the first is the theme's own).
/// One per ⌃1–9.
const MAX_SPACES: usize = 9;
const SPACE_COLORS: [u32; 7] = [0, 0x4c9ffe, 0x3fb950, 0xd29922, 0xa371f7, 0xf85149, 0x39c5cf];

fn space_color(i: usize) -> Hsla {
    match SPACE_COLORS[i % SPACE_COLORS.len()] {
        0 => theme::frame_focused(),
        c => theme::c(c),
    }
}

struct Pane {
    id: usize,
    /// Tab ids open in this pane (its "buffers").
    items: Vec<usize>,
    active: Option<usize>,
    /// What was shown before / after (⌃- and ⌃⇧-), newest last.
    back: Vec<Nav>,
    fwd: Vec<Nav>,
}

/// A place to go back to: a tab, and where its cursor was (editors only).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Nav {
    tab: usize,
    pos: Option<usize>,
}

struct Tab {
    id: usize,
    kind: TabKind,
    preview: bool,
    _sub: Subscription,
}

impl Tab {
    /// The file it shows, if it shows one.
    fn file(&self, cx: &App) -> Option<PathBuf> {
        match &self.kind {
            TabKind::Editor(e) => e.read(cx).path.clone(),
            TabKind::Preview(v) => Some(v.read(cx).path.clone()),
            TabKind::Diff(d) => Some(d.read(cx).root.join(&d.read(cx).spec.path)),
            TabKind::DiffEdit(d) => Some(d.read(cx).root.join(&d.read(cx).spec.path)),
            _ => None,
        }
    }
}

struct OutputLine {
    text: SharedString,
    loc: Option<(String, usize, usize)>,
    err: bool,
}

/// One command's output, kept in the panel's history while the window is open (never on disk).
struct OutputEntry {
    title: String,
    lines: Vec<OutputLine>,
    /// The command failed.
    err: bool,
    /// When it ran (unix seconds).
    time: i64,
    /// A push the remote rejected: Force Push (with lease) under the output, for this repo.
    force_push: Option<WeakEntity<Repo>>,
}

/// The output history's limits: entries, and lines across all of them (oldest go first).
const OUTPUT_KEEP: usize = 25;
const OUTPUT_KEEP_LINES: usize = 40_000;

const COMMANDS: &[(&str, &str, bool)] = &[
    ("golive", "Live Server: serve this HTML file's folder and reload on changes (golive stop | copy | open | scripts on | scripts off)", true),
    ("browser", "Open this HTML file in the default browser", false),
    ("w", "Save the current file", false),
    ("q", "Close the current tab (q! discards changes)", false),
    ("wq", "Save and close", false),
    ("qa", "Quit OSKL Code (qa! discards changes)", false),
    ("e", "Open a file: e <path>[:line]", true),
    ("new", "Create a file: new <path>", true),
    ("mkdir", "Create a folder: mkdir <path>", true),
    ("mv", "Rename/move: mv <from> <to>", true),
    ("cd", "Open a folder in a new window: cd <dir>", true),
    ("format", "Format the current file, or the SQL in a query tab (⇧⌥F or ⌃⇧F)", false),
    ("lint", "Lint the current file; lint . for the whole project", false),
    ("blame", "Toggle the blame gutter (⌥⌘B)", false),
    ("diff", "Diff the current file against the index", false),
    ("stage", "Stage a file (current file by default)", false),
    ("unstage", "Unstage a file (current file by default)", false),
    ("discard", "Discard working-tree changes to files", true),
    ("commit", "Commit: commit [-a] [--amend] [--push] <message>", true),
    ("checkout", "Switch branch: checkout <branch>", true),
    ("branch", "Create and switch to a branch: branch <name>", true),
    ("fetch", "git fetch --all --prune", false),
    ("pull", "git pull", false),
    ("push", "git push", false),
    ("compare", "Compare branches: compare <branch> (with the current one) or compare <base> <branch>", true),
    ("review", "Review my changes since a branch, committed or not: review [branch]", false),
    ("link", "Copy GitHub link: this file and line, or this commit", false),
    ("github", "Open on GitHub: this file and line, or this commit", false),
    ("abort", "Abort the merge / rebase / cherry-pick in progress", false),
    ("undo-git", "Undo the last git action: commit, amend, reset, merge, rebase, stash, branch delete, discard, fix up", false),
    ("stash", "git stash (stash pop to restore)", false),
    ("graph", "Graph scope: graph all | graph auto", true),
    ("open", "Open a folder in this window: open <dir> (⌘O for a picker)", true),
    ("window", "Open a project in a new window: window [dir] (⌘⇧N)", true),
    ("add-folder", "Add a folder to the workspace: add-folder [dir] (a picker without one)", true),
    ("preview", "Preview this Markdown / SVG file beside it (⌃⌘V; ⇧⌘V in place)", false),
    ("remove-folder", "Take an added folder out of the workspace: remove-folder <dir>", true),
    ("recent", "Open a recent folder", true),
    ("search", "Search in all files: search <text> (⇧⌘F)", true),
    ("theme", "Theme selector (↑↓ shows each one on the whole window)", false),
    ("sidebar", "Sidebar side: sidebar left | right", true),
    ("autosave", "Auto save: autosave on | off (default on)", true),
    ("wrap", "Word wrap: wrap on | off (⌥Z)", true),
    ("minimap", "Minimap beside code files: minimap on | off", true),
    ("outline", "Show outline: this file's symbols, or a page's headings, in the sidebar", false),
    ("todos", "Show TODOs: TODO, FIXME, HACK and XXX comments across the project, in Search", false),
    ("compare-clipboard", "Compare with clipboard: this file, or its selection, against what you copied", false),
    ("sticky", "Sticky scroll, the function or heading you're in pinned at the top: sticky on | off", true),
    ("formatonsave", "Format on ⌘S: formatonsave on | off (default on)", true),
    ("problems", "List lint and TypeScript problems (click to jump)", false),
    ("check", "Lint/type-check on save: check on | off | now", true),
    ("vsplit", "Split right (⌘\\), optionally opening a file: vsplit <path>", true),
    ("split", "Split down (⌘⇧\\), optionally opening a file: split <path>", true),
    ("term", "Terminal in this pane (⌘T); term <cmd> runs a command", true),
    ("close", "Close this pane (⌘⇧W)", false),
    ("space", "Spaces: space new [name] · rename <name> · close · move <n> · <n> (⌃1–9 go, ⌃⌥1–9 move, ⌃⌘O overview)", true),
    ("only", "Close all other panes", false),
    ("max", "Maximize / restore this pane (⌘⌥Enter)", false),
    ("window-color", "Tint this window: window-color <#rrggbb or a name: blue, teal, green, amber, clay, rose, violet, gray> · off", true),
    ("zen", "Zen mode: hide everything but the editor (⌘K Z); again, or Esc, brings it back", false),
    ("focus", "Focus mode: dim all but the paragraph you write in and keep its line in the middle; again turns it off", false),
    ("buffers", "Files open in this pane (⌘E)", false),
    ("git", "Run any git command: git <args>", true),
    ("!", "Run a shell command: !<command>", true),
    ("files", "Show the explorer (⇧⌘E)", false),
    ("scm", "Show source control (⌃⇧G)", false),
    ("output", "Toggle the output panel (⌘J)", false),
    ("zoom", "zoom in | out | reset", true),
    ("keys", "Show key bindings", false),
    ("sort", "Sort lines (the selected ones, or the whole file)", false),
    ("uniq", "Remove duplicate lines, keeping the first (selected lines, or the whole file)", false),
    ("reverse", "Reverse lines (the selected ones, or the whole file)", false),
    ("join", "Join lines into one (the selected ones, or the whole file)", false),
    ("trim", "Trim trailing spaces (selected lines, or the whole file)", false),
    ("upper", "UPPER CASE (each selection, or the word under each cursor)", false),
    ("lower", "lower case (each selection, or the word under each cursor)", false),
    ("title", "Title Case (each selection, or the word under each cursor)", false),
    ("camel", "camelCase (each selection, or the word under each cursor)", false),
    ("snake", "snake_case (each selection, or the word under each cursor)", false),
    ("kebab", "kebab-case (each selection, or the word under each cursor)", false),
    ("pascal", "PascalCase (each selection, or the word under each cursor)", false),
];

/// What runs once a question about saving is settled.
type Then = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

pub struct Workspace {
    focus: FocusHandle,
    repo: Entity<Repo>,
    /// Folders added to the workspace next to the project (more roots in the explorer).
    folders: Vec<Entity<Repo>>,
    /// Folders saved with this project but left out this time (it was opened by name): kept in
    /// its session for the next time it opens on its own.
    held_folders: Vec<PathBuf>,
    /// Every git repository in the workspace: the project's, the added folders', and the
    /// ones found inside them.
    repos: Vec<Entity<Repo>>,
    /// The repository in use: Review, History, git commands and diffs use it.
    git: Entity<Repo>,
    repo_subs: Vec<Subscription>,
    tree: Entity<FileTree>,
    git_panel: Entity<GitPanel>,
    db_panel: Entity<crate::db_panel::DbPanel>,
    api_panel: Entity<crate::api_panel::ApiPanel>,
    pr_panel: Entity<crate::pr_panel::PrPanel>,
    search: Entity<SearchPanel>,
    keys: Entity<KeysPanel>,
    settings: Settings,
    tabs: Vec<Tab>,
    active: Option<usize>,
    side: Side,
    side_visible: bool,
    side_w: f32,
    resizing_side: bool,
    /// Where on the edge the drag started, from its line (real pixels): the edge keeps that offset.
    resize_grab: f32,
    /// Outputs of this window's commands, oldest first, and the one shown.
    outputs: Vec<OutputEntry>,
    output_shown: usize,
    output_history_open: bool,
    output_visible: bool,
    output_h: f32,
    resizing_output: bool,
    output_scroll: UniformListScrollHandle,
    /// The outline's list, and the item it last scrolled to (the one at the cursor).
    outline_scroll: UniformListScrollHandle,
    outline_at: Option<usize>,
    output_focus: FocusHandle,
    output_sel: usize,
    cmd: Entity<Editor>,
    cmd_mode: Option<CmdMode>,
    cmd_items: Vec<CmdItem>,
    cmd_sel: usize,
    cmd_nav: bool,
    branches: Vec<String>,
    /// The branch being compared while the "compare to" picker is open.
    compare_from: Option<String>,
    history: Vec<String>,
    hist_ix: Option<usize>,
    return_focus: Option<FocusHandle>,
    search_origin: Option<usize>,
    last_search: Option<String>,
    find: Entity<crate::findbar::FindBar>,
    /// Pane and editor the find bar is open on.
    find_on: Option<(usize, FindOn)>,
    message: Option<(String, bool)>,
    message_task: Option<Task<()>>,
    /// The toast offering Undo for the last git action: its repository and what happened.
    undo_toast: Option<(Entity<Repo>, String)>,
    undo_toast_task: Option<Task<()>>,
    recent: Vec<PathBuf>,
    /// Files closed in this window, the last one last, with where the cursor and scroll were (⌘⇧T).
    closed_tabs: Vec<(PathBuf, Option<(usize, usize, f32)>)>,
    font_size: f32,
    blame_default: bool,
    /// The Settings page in front, the sidebar to go back to, and the theme the pointer is on.
    settings_page: ws_settings::SettingsPage,
    settings_back: (Side, bool),
    theme_hover: Option<theme::Theme>,
    /// The theme to go back to when the theme picker closes without choosing one.
    theme_back: Option<theme::Theme>,
    theme_list: ScrollHandle,
    /// The theme list's keyboard (↑ ↓ switch themes) and its scroll.
    theme_focus: FocusHandle,
    theme_scroll: ScrollHandle,
    window_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Saved graph filters of repositories not found yet (applied when they are).
    graph_scopes: Vec<crate::session::GraphScope>,
    /// This window's display, size and full-screen state, saved with the session.
    place: Option<crate::session::WindowPlace>,
    window_handle: AnyWindowHandle,
    tool_task: Option<Task<()>>,
    format_save_task: Option<Task<()>>,
    watch_task: Option<Task<()>>,
    _watcher: Option<notify::RecommendedWatcher>,
    /// Live Server, while it runs (one at a time); its menu over the mode line, if open.
    live: Option<crate::live_server::LiveServer>,
    live_menu: Option<ui::PopMenu<Workspace>>,
    /// The file type menu (a card's mode line) or Review's actions, whichever is open.
    kind_menu: Option<ui::PopMenu<Workspace>>,
    _subs: Vec<Subscription>,
    diff_rights: Vec<(Entity<DiffEditView>, Entity<Editor>)>,
    /// Result editor of each merge editor tab.
    merge_results: Vec<(Entity<crate::merge_view::MergeView>, Entity<Editor>)>,
    autosave_tasks: std::collections::HashMap<EntityId, Task<()>>,
    lint_diags: FileDiags,
    ts_diags: FileDiags,
    data_diags: FileDiags,
    /// The language servers' problems, and which round of them that is.
    lsp_diags: FileDiags,
    lsp_gen: u64,
    usages: Vec<crate::lsp::Usage>,
    rename_at: Option<(Entity<Editor>, usize)>,
    data_tasks: HashMap<EntityId, Task<()>>,
    lint_tasks: HashMap<PathBuf, Task<()>>,
    tsc_task: Option<Task<()>>,
    tsc_running: bool,
    tsc_again: Option<PathBuf>,
    /// False when the app was opened without a folder (start screen with Open Folder / Recent).
    has_project: bool,
    /// Spaces (main areas of their own); `space` is the one shown, `last_space` the one before.
    spaces: Vec<SpaceSlot>,
    space: usize,
    last_space: usize,
    overview: bool,
    overview_focus: FocusHandle,
    panes: Vec<Pane>,
    layout: Layout,
    focused_pane: usize,
    prev_pane: usize,
    next_id: usize,
    zoomed: bool,
    /// Extra left padding for the top-left pane's header so the window buttons don't cover it.
    lights_pad: f32,
    shell: shell::Shell,
    pane_bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    split_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    dragging_split: Option<String>,
    navigating: bool,
    /// Showing a tab without moving the keyboard to it (explorer single click).
    keep_focus: bool,
    /// The open confirmation dialog.
    ask: Option<AskState>,
    /// One asked from where there's no window; opens with the next frame.
    pending_ask: Option<crate::dialog::Ask>,
    session_saved: String,
    _session_tasks: Vec<Task<()>>,
    _quit_sub: Option<Subscription>,
    drop_hint: Option<(usize, DropZone)>,
    extra_subs: Vec<Subscription>,
}

impl Workspace {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let repo = cx.new(|cx| Repo::new(root, cx));
        let tree = cx.new(|cx| FileTree::new(repo.clone(), cx));
        let git_panel = cx.new(|cx| GitPanel::new(repo.clone(), window, cx));
        let db_root = repo.read(cx).root.clone();
        let db_panel = cx.new(|cx| crate::db_panel::DbPanel::new(vec![db_root.clone()], cx));
        let api_panel = cx.new(|cx| crate::api_panel::ApiPanel::new(if root_is_project(&db_root) { vec![db_root] } else { Vec::new() }, cx));
        let pr_panel = cx.new(crate::pr_panel::PrPanel::new);
        let cmd = cx.new(|cx| Editor::new(EditorMode::SingleLine, cx));
        let search = cx.new(|cx| SearchPanel::new(repo.clone(), window, cx));
        let keys = cx.new(|cx| KeysPanel::new(window, cx));
        let find = cx.new(|cx| crate::findbar::FindBar::new(window, cx));
        cx.subscribe_in(&find, window, |ws, _, ev: &crate::findbar::FindEvent, window, cx| match ev {
            crate::findbar::FindEvent::Close => ws.close_find(window, cx),
            crate::findbar::FindEvent::Message(m) => ws.flash(m.clone(), false, cx),
        })
        .detach();
        let has_project = root_is_project(&repo.read(cx).root);
        let mut settings = Settings::load();
        crate::editor::set_word_wrap(settings.word_wrap);
        crate::editor::set_minimap(settings.minimap);
        crate::pr_inbox::set_notify(settings.pr_notify);
        crate::editor::set_sticky_scroll(settings.sticky_scroll);

        crate::editor::set_diff_changes_only(settings.diff_changes_only);
        crate::editor::set_diff_inline(settings.diff_inline);
        if has_project {
            settings.add_recent(repo.read(cx).root.clone());
            settings.save();
        }
        let subs = vec![
            cx.subscribe_in(&search, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&search, window, |ws, _, ev: &SearchEvent, window, cx| match ev {
                SearchEvent::Replace(plan) => ws.apply_replace(plan, window, cx),
            }),
            cx.subscribe_in(&tree, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&git_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&git_panel.read(cx).refs.clone(), window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&db_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&api_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&pr_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&cmd, window, |ws, _, ev: &EditorEvent, window, cx| ws.on_cmd_event(ev, window, cx)),
        ];
        let project = repo.read(cx).root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        window.set_window_title(&if root_is_project(&repo.read(cx).root) { format!("{project} — OSKL Code") } else { "OSKL Code".into() });
        let mut ws = Self {
            focus: cx.focus_handle(),
            git: repo.clone(),
            folders: Vec::new(),
            held_folders: Vec::new(),
            repos: Vec::new(),
            repo_subs: Vec::new(),
            repo,
            tree,
            git_panel,
            db_panel,
            api_panel,
            pr_panel,
            search,
            keys,
            tabs: Vec::new(),
            active: None,
            side: Side::Files,
            side_visible: has_project,
            side_w: 300.,
            resizing_side: false,
            resize_grab: 0.,
            outputs: Vec::new(),
            output_shown: 0,
            output_history_open: false,
            output_visible: false,
            output_h: 220.,
            resizing_output: false,
            output_scroll: UniformListScrollHandle::new(),
            outline_scroll: UniformListScrollHandle::new(),
            outline_at: None,
            output_focus: cx.focus_handle(),
            output_sel: 0,
            cmd,
            cmd_mode: None,
            cmd_items: Vec::new(),
            cmd_sel: 0,
            cmd_nav: false,
            branches: Vec::new(),
            compare_from: None,
            history: Vec::new(),
            hist_ix: None,
            return_focus: None,
            search_origin: None,
            last_search: None,
            find,
            find_on: None,
            message: None,
            message_task: None,
            undo_toast: None,
            undo_toast_task: None,
            recent: Vec::new(),
            closed_tabs: Vec::new(),
            font_size: {
                ui::set_code_size(settings.font_size);
                settings.font_size
            },
            blame_default: settings.blame_default,
            settings_page: ws_settings::SettingsPage::Appearance,
            settings_back: (Side::Files, true),
            theme_hover: None,
            theme_back: None,
            theme_list: ScrollHandle::new(),
            theme_focus: cx.focus_handle(),
            theme_scroll: ScrollHandle::new(),
            settings,
            window_bounds: Rc::new(Cell::new(Bounds::default())),
            graph_scopes: Vec::new(),
            place: Some(window_place(window, cx)),
            window_handle: window.window_handle(),
            tool_task: None,
            format_save_task: None,
            watch_task: None,
            _watcher: None,
            live: None,
            live_menu: None,
            kind_menu: None,
            _subs: subs,
            diff_rights: Vec::new(),
            merge_results: Vec::new(),
            autosave_tasks: Default::default(),
            lint_diags: Default::default(),
            ts_diags: Default::default(),
            data_diags: Default::default(),
            lsp_diags: Default::default(),
            lsp_gen: 0,
            usages: Vec::new(),
            rename_at: None,
            data_tasks: Default::default(),
            lint_tasks: Default::default(),
            tsc_task: None,
            tsc_running: false,
            tsc_again: None,
            has_project,
            panes: vec![Pane { id: 0, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() }],
            layout: Layout::Pane(0),
            spaces: vec![SpaceSlot { name: "Main".into(), color: 0, saved: None }],
            space: 0,
            last_space: 0,
                                    overview: false,
            overview_focus: cx.focus_handle(),
            focused_pane: 0,
            prev_pane: 0,
            next_id: 1,
            zoomed: false,
            lights_pad: 0.,
            shell: Default::default(),
            pane_bounds: Default::default(),
            split_bounds: Default::default(),
            dragging_split: None,
            navigating: false,
            keep_focus: false,
            ask: None,
            pending_ask: None,
            session_saved: String::new(),
            _session_tasks: Vec::new(),
            _quit_sub: None,
            drop_hint: None,
            extra_subs: Vec::new(),
                };
        ws.start_watcher(cx);
        ws.refresh_repos(window, cx);
        if ws.has_project {
            cx.add_recent_document(&ws.repo.read(cx).root.clone());
            // Save the layout every few seconds when it changed, and on quit.
            ws._session_tasks.push(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    if this.update(cx, |ws, cx| ws.save_session(cx)).is_err() {
                        break;
                    }
                }
            }));
            ws._quit_sub = Some(cx.on_app_quit(|ws, cx| {
                ws.save_session(cx);
                async {}
            }));
            // Moved, resized, sent to another display, full screen: remembered for next time.
            ws.extra_subs.push(cx.observe_window_bounds(window, |ws, window, cx| ws.place = Some(window_place(window, cx))));
        }
        // Full screen on or off: the window buttons come or go, and what's beside them makes room
        // (or takes it back) at once, not on the next click.
        ws.extra_subs.push(cx.observe_window_bounds(window, |_, _, cx| cx.notify()));
        ws.extra_subs.push(cx.observe_pending_input(window, |ws, window, cx| ws.chord_changed(window, cx)));
        // Language servers: new problems go to the editors; the status bar shows their memory.
        let lsp = crate::lsp::hub(cx);
        ws.extra_subs.push(cx.observe(&lsp, |ws, _, cx| {
            let generation = crate::lsp::diags_gen(cx);
            if generation != ws.lsp_gen {
                ws.lsp_gen = generation;
                ws.lsp_diags = crate::lsp::diags(cx);
                ws.push_diagnostics(cx);
            }
            cx.notify();
        }));
        register_workspace(cx.entity().downgrade());
        window.focus(&ws.tree.read(cx).focus_target(cx), cx);
        ws
    }

    fn root(&self, cx: &App) -> PathBuf {
        self.repo.read(cx).root.clone()
    }

    fn rel(&self, path: &Path, cx: &App) -> String {
        path.strip_prefix(self.root(cx)).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| path.to_string_lossy().to_string())
    }

    fn git_root(&self, cx: &App) -> PathBuf {
        self.git.read(cx).root.clone()
    }

    /// The project and the folders added to it.
    pub(crate) fn roots(&self, cx: &App) -> Vec<PathBuf> {
        std::iter::once(&self.repo).chain(&self.folders).map(|r| r.read(cx).root.clone()).collect()
    }

    /// The repository a file belongs to (the innermost one), else the folder it's in.
    fn repo_for(&self, path: &Path, cx: &App) -> Entity<Repo> {
        self.repos
            .iter()
            .chain(&self.folders)
            .filter(|r| path.starts_with(&r.read(cx).root))
            .max_by_key(|r| r.read(cx).root.components().count())
            .cloned()
            .unwrap_or_else(|| self.repo.clone())
    }

    /// Finds the git repositories of the project and the added folders (and those nested in
    /// them), keeps the one shown if it's still there, and tells the panels.
    /// Puts back the branches each repository's graph showed last time (once, when it's found).
    fn apply_graph_scopes(&mut self, cx: &mut Context<Self>) {
        let repos: Vec<Entity<Repo>> = self.repos.iter().chain(std::iter::once(&self.repo)).cloned().collect();
        let mut pending = std::mem::take(&mut self.graph_scopes);
        pending.retain(|s| {
            let Some(r) = repos.iter().find(|r| r.read(cx).root == s.root) else { return true };
            r.update(cx, |r, cx| {
                r.graph_all = s.all;
                r.graph_only = s.only.clone();
                r.refresh_log(cx);
            });
            false
        });
        self.graph_scopes = pending;
    }

    fn refresh_repos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folders: Vec<Entity<Repo>> = std::iter::once(self.repo.clone()).chain(self.folders.clone()).collect();
        let mut list: Vec<Entity<Repo>> = Vec::new();
        let has = |list: &Vec<Entity<Repo>>, root: &Path, cx: &App| list.iter().any(|r| r.read(cx).root == root);
        for f in &folders {
            let root = f.read(cx).root.clone();
            if f.read(cx).is_git {
                if !has(&list, &root, cx) {
                    list.push(f.clone());
                }
                // Repositories cloned inside one (scratch copies, dependencies) aren't the workspace's.
                continue;
            }
            for p in crate::repo::find_repos(&root, 3) {
                if has(&list, &p, cx) {
                    continue;
                }
                let known = self.repos.iter().chain(&self.folders).find(|r| r.read(cx).root == p).cloned();
                list.push(known.unwrap_or_else(|| cx.new(|cx| Repo::at(p, cx))));
            }
        }
        if !list.contains(&self.git) {
            self.git = list.first().cloned().unwrap_or_else(|| self.repo.clone());
        }
        self.repos = list.clone();
        self.apply_graph_scopes(cx);
        let mut watched = list.clone();
        if !watched.contains(&self.repo) {
            watched.push(self.repo.clone());
        }
        self.repo_subs = watched.iter().flat_map(|r| self.subscribe_repo(r, window, cx)).collect();
        self.repos = list;
        let (repos, git) = (self.repos.clone(), self.git.clone());
        self.git_panel.update(cx, |p, cx| p.set_repos(repos.clone(), git, cx));
        let extra: Vec<PathBuf> = self.folders.iter().map(|f| f.read(cx).root.clone()).collect();
        self.tree.update(cx, |t, cx| t.set_workspace(extra, repos, cx));
        cx.notify();
    }

    fn subscribe_repo(&self, repo: &Entity<Repo>, window: &mut Window, cx: &mut Context<Self>) -> [Subscription; 2] {
        [
            cx.subscribe_in(repo, window, |ws, repo, ev: &RepoEvent, window, cx| match ev {
                RepoEvent::PushRejected => {
                    // The remote has commits this branch doesn't: Force Push sits under the output.
                    if let Some(e) = ws.outputs.last_mut() {
                        e.force_push = Some(repo.downgrade());
                    }
                    ws.flash("Push rejected: the remote has commits you don't have".into(), true, cx);
                    cx.notify();
                }
                RepoEvent::Message(m) => ws.flash(m.clone(), false, cx),
                RepoEvent::Undoable(m) => ws.offer_undo(repo.clone(), m.clone(), cx),
                RepoEvent::Error(e) => ws.flash(e.clone(), true, cx),
                RepoEvent::CommitFailed(f) => ws.commit_failed(f.clone(), window, cx),
                RepoEvent::Ask(a) => ws.open_ask(a.clone(), window, cx),
                RepoEvent::Output { title, text, ok } => {
                    ws.show_output(title.clone(), text, !*ok, cx);
                    let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(if *ok { "done" } else { "failed" });
                    ws.flash(format!("{title}: {last}"), !*ok, cx);
                }
            }),
            cx.observe(repo, |ws, repo, cx| {
                for tab in &ws.tabs {
                    if let TabKind::Editor(e) = &tab.kind
                        && let Some(path) = e.read(cx).path.clone()
                        && ws.repo_for(&path, cx) == repo
                    {
                        let email = repo.read(cx).user_email.clone();
                        e.update(cx, |e, _| e.user_email = email);
                    }
                }
                cx.notify();
            }),
        ]
    }

    /// Re-reads git status everywhere (after commands that may touch any repository).
    fn refresh_all_status(&self, cx: &mut Context<Self>) {
        for r in self.repos.clone() {
            r.update(cx, |r, cx| r.refresh_status(cx));
        }
    }

    fn select_repo(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.repos.iter().find(|r| r.read(cx).root == root).cloned() {
            self.git = r;
            self.refresh_repos(window, cx);
        }
    }

    fn add_folder_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Add".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update_in(cx, |ws, window, cx| {
                    for p in paths {
                        ws.add_folder(p, window, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    /// Adds a folder to the workspace: another root in the explorer, its repositories in
    /// Source Control, its files in Go to File.
    pub fn add_folder(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let dir = dir.canonicalize().unwrap_or(dir);
        self.held_folders.retain(|d| *d != dir);
        if !dir.is_dir() || self.roots(cx).contains(&dir) {
            return;
        }
        if let Some(w) = self._watcher.as_mut() {
            use notify::Watcher;
            let _ = w.watch(&dir, notify::RecursiveMode::Recursive);
        }
        let folder = cx.new(|cx| Repo::at(dir.clone(), cx));
        self.folders.push(folder);
        self.search.update(cx, |s, _| s.set_folders(self.folders.clone()));
        self.refresh_repos(window, cx);
    }

    fn remove_folder(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.folders.iter().position(|f| f.read(cx).root == dir) else { return };
        self.folders.remove(ix);
        self.search.update(cx, |s, _| s.set_folders(self.folders.clone()));
        if let Some(w) = self._watcher.as_mut() {
            use notify::Watcher;
            let _ = w.unwatch(dir);
        }
        self.refresh_repos(window, cx);
    }

    // ------------------------------------------------------------ live server

    // ------------------------------------------------------------ requests

    fn handle_request(&mut self, req: &Request, window: &mut Window, cx: &mut Context<Self>) {
        match req {
            Request::MarkReviewed { root, path } => {
                let (root, path) = (root.clone(), path.clone());
                self.git_panel.update(cx, |p, cx| p.mark_reviewed(&root, &path, cx));
            }
            Request::CompareFiles(a, b) => self.compare_files(a.clone(), b.clone(), window, cx),
            Request::FindInFolder(dir) => {
                self.search.update(cx, |s, cx| s.find_in_folder(dir, cx));
                self.side = Side::Search;
                self.side_visible = true;
                self.focus_sidebar(window, cx);
            }
            Request::ChangesGone { root, paths } => self.close_emptied_diffs(root.clone(), paths, window, cx),
            Request::SplitCommit { root, sha, path, rows, remove } => {
                let repo = self.repos.iter().chain(std::iter::once(&self.repo)).find(|r| r.read(cx).root == *root).cloned();
                if let Some(repo) = repo {
                    let (sha, path, rows, remove) = (sha.clone(), path.clone(), rows.clone(), *remove);
                    repo.update(cx, |r, cx| r.run_op_as(Some(git::undo::Kind::Rebase), "Split commit", cx, move |root| git::more::split_commit(root, &sha, &path, rows, remove)));
                }
            }
            Request::ShowInHistory { root, rev } => {
                if self.git.read(cx).root != *root {
                    self.select_repo(&root.clone(), window, cx);
                }
                self.set_mode(ws_chrome::Mode::History, window, cx);
                if let Some(v) = self.history_view(cx) {
                    let rev = rev.clone();
                    v.update(cx, |v, cx| v.reveal(&rev, window, cx));
                }
            }
            Request::Db(crate::db_view::DbRequest::Open(open)) => self.open_db(open.clone(), false, window, cx),
            Request::Db(crate::db_view::DbRequest::Preview(open)) => self.open_db(open.clone(), true, window, cx),
            Request::Db(crate::db_view::DbRequest::Changed { expand }) => {
                let expand = expand.clone();
                self.db_panel.update(cx, |p, cx| p.reload_and_expand(expand.clone(), cx));
                for t in &self.tabs {
                    if let TabKind::Db(v) = &t.kind {
                        v.update(cx, |v, cx| v.conn_changed(cx));
                    }
                }
                if expand.is_some() {
                    self.side = Side::Databases;
                    self.side_visible = true;
                }
                cx.notify();
            }
            Request::Db(crate::db_view::DbRequest::Refresh { conn, path }) => {
                let (conn, path) = (conn.clone(), path.clone());
                self.db_panel.update(cx, |p, cx| p.refresh_node(&conn, path, cx));
            }
            Request::Db(crate::db_view::DbRequest::Connected(id)) => {
                for t in &self.tabs {
                    if let TabKind::Db(v) = &t.kind
                        && v.read(cx).conn_id().as_deref() == Some(id.as_str())
                    {
                        v.update(cx, |v, cx| v.reconnected(cx));
                    }
                }
            }
            // Only a tab sends this (handled where it's subscribed).
            Request::Db(crate::db_view::DbRequest::Close) => {}
            Request::Api(crate::api_view::ApiRequest::Open(open)) => self.open_api(open.clone(), false, window, cx),
            Request::Api(crate::api_view::ApiRequest::Preview(open)) => self.open_api(open.clone(), true, window, cx),
            Request::Api(crate::api_view::ApiRequest::Changed) => {
                self.api_panel.update(cx, |p, cx| p.reload(cx));
                cx.notify();
            }
            Request::Api(crate::api_view::ApiRequest::Close) => {}
            Request::MarkResolved(rel) => {
                let rel = rel.clone();
                if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Merge(m) if m.read(cx).rel == rel)) {
                    self.close_tab(ix, true, window, cx);
                }
                self.stage_resolved(rel, cx);
            }
            Request::CompareTo(branch) => {
                self.compare_from = Some(branch.clone());
                self.open_cmd(CmdMode::CompareTo, "", window, cx);
            }
            Request::Compare { base, other } => {
                let base = base.clone().unwrap_or_else(|| self.git.read(cx).branch_label());
                self.open_compare(base, other.clone(), window, cx);
            }
            Request::OpenGitTab(root) => self.open_git_tab(root.clone(), window, cx),
            Request::OpenPr(root, n) => self.open_pr_tab(root.clone(), *n, false, window, cx),
            Request::PreviewPr(root, n) => self.open_pr_tab(root.clone(), *n, true, window, cx),
            Request::NewPr => self.open_new_pr(window, cx),
            Request::OpenMergeEditor(path) => self.open_merge_editor(path.clone(), window, cx),
            Request::FileHistory(path) => {
                let root = self.repo_for(path, cx).read(cx).root.clone();
                if self.git.read(cx).root != root {
                    self.select_repo(&root, window, cx);
                }
                let rel = path.strip_prefix(&root).ok().map(|p| p.to_string_lossy().to_string());
                self.set_mode(ws_chrome::Mode::History, window, cx);
                if let Some(v) = self.history_view(cx) {
                    v.update(cx, |v, cx| v.set_path_filter(rel, cx));
                }
            }
            Request::OpenFile { path, line, preview } => self.open_file(path.clone(), *line, *preview, window, cx),
            Request::ShowFile(path) => {
                self.keep_focus = true;
                self.open_file(path.clone(), None, true, window, cx);
                self.keep_focus = false;
            }
            Request::OpenAt { path, line, cols } => {
                self.open_file(path.clone(), None, true, window, cx);
                if let Some(ed) = self.active_editor() {
                    let (line, cols) = (*line, cols.clone());
                    ed.update(cx, |ed, cx| {
                        let start = ed.buf.rc_to_pos(line, cols.start);
                        let end = ed.buf.rc_to_pos(line, cols.end);
                        ed.select_range(start..end, cx);
                    });
                }
            }
            Request::ShowRendered(path, anchor) => {
                self.open_preview(path.clone(), None, false, false, window, cx);
                let page = match self.active.and_then(|a| self.tabs.get(a)).map(|t| &t.kind) {
                    Some(TabKind::Preview(v)) => Some(v.clone()),
                    _ => None,
                };
                if let (Some(anchor), Some(v)) = (anchor, page) {
                    v.update(cx, |v, cx| v.jump_to(anchor, cx));
                }
            }
            Request::OpenDiagram(path, src) => self.open_diagram(path.clone(), src.clone(), window, cx),
            Request::PreviewRev { rev, path } => self.open_rev_preview(rev.clone(), path.clone(), false, window, cx),
            Request::OpenDiff { spec, preview } => {
                // A single click (preview) shows the diff but leaves the keyboard where it was,
                // like the explorer; Enter / double-click go into it.
                self.keep_focus = *preview;
                self.open_diff(spec.clone(), *preview, window, cx);
                self.keep_focus = false;
            }
            Request::OpenCommit(sha) => self.open_commit(sha.clone(), window, cx),
            Request::BlameShown(on) => {
                self.blame_default = *on;
                self.settings.blame_default = *on;
                self.settings.save();
            }
            Request::InlineShown(on) => {
                let on = *on;
                crate::editor::set_diff_inline(on);
                self.settings.diff_inline = on;
                self.settings.save();
                cx.defer(move |cx| {
                    for w in cx.windows() {
                        if let Some(ws) = of_window(w, cx) {
                            ws.update(cx, |ws, cx| ws.set_diffs_inline(on, cx));
                        }
                    }
                });
            }
            Request::ChangesOnlyShown(on) => {
                let on = *on;
                crate::editor::set_diff_changes_only(on);
                self.settings.diff_changes_only = on;
                self.settings.save();
                // Every open diff, in every window, follows (this one included).
                cx.defer(move |cx| {
                    for w in cx.windows() {
                        if let Some(ws) = of_window(w, cx) {
                            ws.update(cx, |ws, cx| ws.set_diffs_changes_only(on, cx));
                        }
                    }
                });
            }
            Request::CommandLine(text) => self.open_cmd(CmdMode::Command, text, window, cx),
            Request::Moved { from, to } => self.path_moved(from, to, cx),
            Request::Deleted(paths) => self.paths_deleted(paths, window, cx),
            Request::Ask(ask) => self.open_ask(ask.clone(), window, cx),
            Request::CommitFailed(f) => self.commit_failed(f.clone(), window, cx),
            Request::OpenTerminal(dir) => self.open_terminal_in(dir.clone(), None, window, cx),
            Request::SelectRepo(root) => self.select_repo(root, window, cx),
            Request::ReviewWork { pick_base: false } => self.review_against(window, cx),
            Request::ReviewWork { pick_base: true } => self.pick_review_base(window, cx),
            Request::AddFolder => self.add_folder_prompt(window, cx),
            Request::AddFolderAt(dir) => self.add_folder(dir.clone(), window, cx),
            Request::OpenDefault(p) => self.open_default(p.clone(), window, cx),
            Request::OpenInBrowser(p) => self.open_in_browser(p.clone(), window, cx),
            Request::GoLive(p) => self.go_live(p.clone(), window, cx),
            Request::RemoveFolder(dir) => self.remove_folder(dir, window, cx),
            Request::Output { title, text, err } => self.show_output(title.clone(), text, *err, cx),
            Request::Message(m) => self.flash(m.clone(), false, cx),
            Request::Error(e) => self.flash(e.clone(), true, cx),
        }
    }

    /// Open editors of a renamed/moved file (or anything inside a moved folder) follow it.
    fn path_moved(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let TabKind::Editor(e) = &tab.kind
                && let Some(rest) = e.read(cx).path.as_ref().and_then(|p| p.strip_prefix(from).ok()).map(Path::to_path_buf)
            {
                let new = if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) };
                e.update(cx, |e, cx| {
                    e.path = Some(new);
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    /// Tabs of trashed files (or files in trashed folders) close.
    fn paths_deleted(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        loop {
            let gone = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Editor(e) if e.read(cx).path.as_ref().is_some_and(|p| paths.iter().any(|d| p.starts_with(d)))));
            let Some(ix) = gone else { break };
            self.close_tab(ix, true, window, cx);
        }
        let names: Vec<String> = paths.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).collect();
        self.flash(format!("Moved {} to the Trash", names.join(", ")), false, cx);
    }

    // ------------------------------------------------------------ tabs

    // ------------------------------------------------------------ spaces

    // ------------------------------------------------------------ session

    pub fn has_project(&self) -> bool {
        self.has_project
    }

    // ------------------------------------------------------------ panes

    // ------------------------------------------------------------ actions

    fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side_visible = true;
        match self.side {
            Side::Files => window.focus(&self.tree.read(cx).focus_target(cx), cx),
            Side::Git => window.focus(&self.git_panel.read(cx).focus_target(cx), cx),
            Side::Databases => window.focus(&self.db_panel.read(cx).focus_target(cx), cx),
            Side::Api => window.focus(&self.api_panel.read(cx).focus_target(cx), cx),
            Side::Prs => window.focus(&self.pr_panel.read(cx).focus_target(cx), cx),
            Side::Search => {
                let query = self.search.read(cx).query.clone();
                query.update(cx, |q, cx| {
                    q.buf.select_all();
                    cx.notify();
                });
                window.focus(&query.read(cx).focus_target(cx), cx);
            }
            Side::Keys => window.focus(&self.keys.read(cx).focus_target(cx), cx),
            Side::Settings if self.settings_page == ws_settings::SettingsPage::Appearance => window.focus(&self.theme_focus, cx),
            Side::Outline | Side::Settings => window.focus(&self.focus, cx),
            // History's keys belong to the Git tab in the stage.
            Side::History => self.focus_active(window, cx),
        }
        cx.notify();
    }

    fn show_files(&mut self, _: &ShowFiles, window: &mut Window, cx: &mut Context<Self>) {
        self.side = Side::Files;
        self.focus_sidebar(window, cx);
    }

    fn show_git(&mut self, _: &ShowGit, window: &mut Window, cx: &mut Context<Self>) {
        self.side = Side::Git;
        self.focus_sidebar(window, cx);
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, window: &mut Window, cx: &mut Context<Self>) {
        // In zen mode it is the way back to the sidebar, not a second toggle.
        if std::mem::take(&mut self.shell.zen) && self.side_visible {
            return cx.notify();
        }
        self.side_visible = !self.side_visible;
        if !self.side_visible {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    fn on_focus_editor(&mut self, _: &FocusEditor, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_active(window, cx);
    }

    fn on_focus_sidebar(&mut self, _: &FocusSidebar, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_sidebar(window, cx);
    }

    fn on_focus_commit(&mut self, _: &FocusCommit, window: &mut Window, cx: &mut Context<Self>) {
        self.side = Side::Git;
        self.side_visible = true;
        self.git_panel.update(cx, |p, cx| p.focus_commit_input(window, cx));
        cx.notify();
    }

    #[cfg(test)]
    fn select_side(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.shell.zen) && self.side_visible && self.side == side {
            return cx.notify();
        }
        if self.side == side && self.side_visible {
            self.side_visible = false;
            self.focus_active(window, cx);
            return cx.notify();
        }
        self.side = side;
        self.focus_sidebar(window, cx);
    }

    fn search_all(&mut self, _: &SearchAll, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.active_editor().and_then(|e| {
            let e = e.read(cx);
            let t = e.buf.slice(e.buf.sel.range());
            (!t.is_empty() && !t.contains('\n')).then_some(t)
        });
        self.side = Side::Search;
        self.side_visible = true;
        if let Some(q) = selected {
            self.search.update(cx, |s, cx| s.set_query(&q, cx));
        }
        self.focus_sidebar(window, cx);
    }

    /// How far a point is from the window edge the sidebar sits on (real pixels).
    fn side_edge_distance(&self, p: Point<Pixels>) -> f32 {
        let b = self.window_bounds.get();
        if self.settings.sidebar_right { (b.right() - p.x) / gpui::px(1.) } else { (p.x - b.left()) / gpui::px(1.) }
    }

    /// A trackpad pinch: to the Markdown preview (shown in some split) under the fingers.
    pub fn pinch(&mut self, p: crate::pinch::Pinch, _: &mut Window, cx: &mut Context<Self>) {
        let shown: Vec<Entity<crate::preview::PreviewView>> = self
            .panes
            .iter()
            .filter_map(|pane| pane.active.and_then(|t| self.tabs.iter().find(|tab| tab.id == t)))
            .filter_map(|tab| match &tab.kind {
                TabKind::Preview(v) => Some(v.clone()),
                _ => None,
            })
            .collect();
        for v in shown {
            if v.update(cx, |v, cx| v.pinch(p, cx)) {
                break;
            }
        }
    }

    fn toggle_sidebar_side(&mut self, _: &ToggleSidebarSide, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.sidebar_right = !self.settings.sidebar_right;
        self.settings.save();
        cx.notify();
    }

    fn open_folder(&mut self, _: &OpenFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder(false, window, cx);
    }

    /// ⌘K F: closes the folder; the window stays, empty, ready to open another.
    fn close_folder(&mut self, _: &CloseFolder, window: &mut Window, cx: &mut Context<Self>) {
        if !root_is_project(&self.repo.read(cx).root) {
            return self.flash("No folder open".into(), false, cx);
        }
        self.switch_project(no_project_dir(), window, cx);
    }

    /// ⌘⇧N: another project, side by side in its own window.
    fn open_folder_new_window(&mut self, _: &OpenFolderNewWindow, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder(true, window, cx);
    }

    fn pick_folder(&mut self, new_window: bool, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = if new_window { "Open in New Window" } else { "Open" };
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some(prompt.into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update_in(cx, |ws, window, cx| {
                    for (i, dir) in paths.into_iter().enumerate() {
                        if new_window || i > 0 {
                            ws.settings.add_recent(dir.clone());
                            ws.settings.save();
                            crate::open_window(dir.canonicalize().unwrap_or(dir), cx);
                        } else {
                            ws.switch_project(dir, window, cx);
                        }
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    /// ⌘`: cycle through open project windows.
    fn next_window(&mut self, _: &NextWindow, window: &mut Window, cx: &mut Context<Self>) {
        let windows = cx.windows();
        if windows.len() < 2 {
            return self.flash("Only one project open — ⌘⇧N opens another in a new window".into(), false, cx);
        }
        let me = window.window_handle();
        let ix = windows.iter().position(|w| *w == me).unwrap_or(0);
        let next = windows[(ix + 1) % windows.len()];
        next.update(cx, |_, window, _| window.activate_window()).ok();
    }

    /// Replaces this window's project with another folder.
    fn switch_project(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let dirty = self.tabs.iter().any(|t| match &t.kind {
            TabKind::Editor(e) => e.read(cx).buf.is_dirty(),
            TabKind::DiffEdit(d) => d.read(cx).right.read(cx).buf.is_dirty(),
            _ => false,
        });
        if dirty {
            return self.flash("Save or close unsaved files before switching folders".into(), true, cx);
        }
        let dir = dir.canonicalize().unwrap_or(dir);
        window.defer(cx, move |window, cx| {
            window.replace_root(cx, |window, cx| Workspace::new(dir, window, cx));
        });
    }

    fn apply_replace(&mut self, plan: &crate::search::ReplacePlan, _: &mut Window, cx: &mut Context<Self>) {
        let mut replaced = Vec::new();
        let mut total = 0;
        let mut failed = Vec::new();
        for (path, content, count) in &plan.files {
            let open: Option<Entity<Editor>> = self.tabs.iter().find_map(|t| match &t.kind {
                TabKind::Editor(e) if e.read(cx).path.as_ref() == Some(path) => Some(e.clone()),
                TabKind::DiffEdit(d) if d.read(cx).right.read(cx).path.as_ref() == Some(path) => Some(d.read(cx).right.clone()),
                _ => None,
            });
            let result = match open {
                // Open files are edited in place (undoable with ⌘Z) and saved.
                Some(ed) if ed.read(cx).changed_on_disk() => Err(anyhow::anyhow!("changed by another program")),
                Some(ed) if !ed.read(cx).buf.is_dirty() => ed.update(cx, |ed, cx| {
                    ed.apply_format(content, cx);
                    ed.save(cx)
                }),
                Some(_) => Err(anyhow::anyhow!("has unsaved changes")),
                None => std::fs::write(path, content).map_err(Into::into),
            };
            match result {
                Ok(()) => {
                    replaced.push(path.clone());
                    total += count;
                }
                Err(e) => failed.push(format!("{}: {e}", self.rel(path, cx))),
            }
        }
        self.search.update(cx, |s, cx| s.after_replace(&replaced, cx));
        let mut msg = format!("Replaced {total} occurrence{} in {} file{}", if total == 1 { "" } else { "s" }, replaced.len(), if replaced.len() == 1 { "" } else { "s" });
        let skipped: Vec<String> = plan.skipped.iter().cloned().chain(failed).collect();
        if !skipped.is_empty() {
            msg.push_str(&format!(" — skipped {} (changed since search or unsaved): {}", skipped.len(), skipped.join(", ")));
        }
        self.flash(msg, !skipped.is_empty(), cx);
        self.refresh_all_status(cx);
    }

    // ------------------------------------------------------------ diagnostics

    // ------------------------------------------------------------ command line

    fn quit(&mut self, force: bool, cx: &mut Context<Self>) {
        let dirty = self
            .tabs
            .iter()
            .filter(|t| match &t.kind {
                TabKind::Editor(e) => e.read(cx).buf.is_dirty(),
                TabKind::DiffEdit(d) => d.read(cx).right.read(cx).buf.is_dirty(),
                _ => false,
            })
            .count();
        if dirty > 0 && !force {
            return self.flash(format!("{dirty} unsaved file(s) — :w them or :qa! to quit anyway"), true, cx);
        }
        cx.quit();
    }

    // ------------------------------------------------------------ file watching

    fn start_watcher(&mut self, cx: &mut Context<Self>) {
        use notify::{RecursiveMode, Watcher};
        let root = self.root(cx);
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Vec<PathBuf>>();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res
                && !matches!(ev.kind, notify::EventKind::Access(_))
            {
                let _ = tx.unbounded_send(ev.paths);
            }
        });
        let Ok(mut watcher) = watcher else { return };
        if watcher.watch(&root, RecursiveMode::Recursive).is_err() {
            return;
        }
        self._watcher = Some(watcher);
        self.watch_task = Some(cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                let mut paths: HashSet<PathBuf> = first.into_iter().collect();
                cx.background_executor().timer(Duration::from_millis(150)).await;
                while let Ok(more) = rx.try_recv() {
                    paths.extend(more);
                }
                if this.update(cx, |ws, cx| ws.on_fs_change(paths, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    fn on_fs_change(&mut self, paths: HashSet<PathBuf>, cx: &mut Context<Self>) {
        let roots = self.roots(cx);
        let repo_roots: Vec<(Entity<Repo>, PathBuf)> = self.repos.iter().map(|r| (r.clone(), r.read(cx).root.clone())).collect();
        let (mut git_meta, mut worktree) = (false, false);
        // Repositories whose .git changed (log too) / whose files changed (status only).
        let mut meta_repos: Vec<Entity<Repo>> = Vec::new();
        let mut touched: Vec<Entity<Repo>> = Vec::new();
        let mut dirs = HashSet::new();
        let mut changed_files = HashSet::new();
        'paths: for p in paths {
            for (r, root) in &repo_roots {
                if let Ok(rel) = p.strip_prefix(root)
                    && rel.starts_with(".git")
                {
                    let rel_s = rel.to_string_lossy();
                    if !(rel_s.ends_with(".lock") || rel_s.contains("/objects/") || rel_s.contains("/logs/")) {
                        git_meta = true;
                        if !meta_repos.contains(r) {
                            meta_repos.push(r.clone());
                        }
                    }
                    continue 'paths;
                }
            }
            let Some(rel) = roots.iter().find_map(|root| p.strip_prefix(root).ok()) else { continue };
            if rel.starts_with(".git") || rel.components().any(|c| c.as_os_str() == "node_modules" || c.as_os_str() == "target") {
                continue;
            }
            for (r, root) in &repo_roots {
                if p.starts_with(root) && !touched.contains(r) {
                    touched.push(r.clone());
                }
            }
            worktree = true;
            if let Some(parent) = p.parent() {
                dirs.insert(parent.to_path_buf());
            }
            changed_files.insert(p);
        }
        if !(git_meta || worktree) {
            return;
        }
        for tab in &self.tabs {
            match &tab.kind {
                TabKind::Editor(e) => {
                    let path = e.read(cx).path.clone();
                    if path.as_ref().is_some_and(|p| changed_files.contains(p)) {
                        e.update(cx, |e, cx| e.reload_if_clean(cx));
                    } else if git_meta {
                        e.update(cx, |e, cx| e.refresh_git(cx));
                    }
                }
                TabKind::Diff(d) => {
                    // Only its own file (or the index, for staged sides) makes it read again.
                    let live = {
                        let (s, root) = (&d.read(cx).spec, &d.read(cx).root);
                        let mine = changed_files.contains(&root.join(&s.path)) || s.old_path.as_ref().is_some_and(|o| changed_files.contains(&root.join(o)));
                        let index = matches!(s.left, Rev::Index) || matches!(s.right, Rev::Index);
                        (matches!(s.left, Rev::Index | Rev::Working) || matches!(s.right, Rev::Index | Rev::Working)) && (mine || (index && git_meta))
                    };
                    if live {
                        d.update(cx, |d, cx| d.reload(cx));
                    }
                }
                TabKind::DiffEdit(d) => {
                    let path = d.read(cx).root.join(&d.read(cx).spec.path);
                    if git_meta || changed_files.contains(&path) {
                        d.update(cx, |d, cx| d.refresh(cx));
                    }
                }
                TabKind::Preview(v) => {
                    // A picture changed on disk (previews of open files follow the editor instead).
                    let stale = v.read(cx).source.is_none() && changed_files.contains(&v.read(cx).path);
                    if stale {
                        v.update(cx, |v, cx| v.mark_stale(cx));
                    }
                }
                TabKind::Commit(c) => c.update(cx, |c, cx| c.work_changed(cx)),
                TabKind::Terminal(_) | TabKind::Merge(_) | TabKind::Db(_) | TabKind::Api(_) | TabKind::Git(_) | TabKind::Pr(_) => {}
            }
        }
        for r in &meta_repos {
            r.update(cx, |r, cx| {
                r.refresh_status(cx);
                r.refresh_log(cx);
            });
        }
        for r in touched.iter().filter(|r| !meta_repos.contains(r)) {
            r.update(cx, |r, cx| r.refresh_status(cx));
        }
        if worktree {
            // File lists (Go to File) of the project and added folders.
            for f in std::iter::once(self.repo.clone()).chain(self.folders.clone()) {
                f.update(cx, |r, cx| r.refresh_files(cx));
            }
            self.tree.update(cx, |t, cx| t.invalidate(&dirs, cx));
        }
    }

    // ------------------------------------------------------------ rendering



    fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let screen = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .bg(theme::bg_editor())
            .text_color(theme::fg_muted());

        if let Some(home) = self.render_home(cx) {
            return home;
        }
        if self.has_project {
            return self.render_start(self.focused_pane, cx);
        }

        // No project yet: the logo, Open Folder and Recent.
        static WORDMARK: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
        let wordmark = WORDMARK
            .get_or_init(|| Arc::new(gpui::Image::from_bytes(ImageFormat::Png, include_bytes!("../packaging/wordmark.png").to_vec())))
            .clone();
        let home = std::env::var("HOME").unwrap_or_default();
        let is_temp = |f: &Path| f.starts_with(std::env::temp_dir()) || f.starts_with("/private/tmp") || f.starts_with("/tmp") || f.starts_with("/private/var/folders");
        let recent: Vec<PathBuf> = self.settings.recent_folders.iter().filter(|f| f.is_dir() && !is_temp(f)).take(8).cloned().collect();
        screen
            .child(img(wordmark).w(px(250.)).h(px(190.)))
            .child(div().mb(px(24.)).text_size(theme::text_lg()).text_color(theme::fg_dim()).child("OSKL Code"))
            .child(
                div().flex().items_center().gap(px(8.)).child(
                    ui::button("welcome-open", "Open Folder…", None, ui::Btn::Primary).on_click(cx.listener(|ws, _, w, cx| ws.open_folder(&OpenFolder, w, cx))),
                ).child(ui::kbd("⌘O")),
            )
            .when(!recent.is_empty(), |d| d.child(div().mt(px(24.)).mb(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child("Recent")))
            .children(recent.into_iter().enumerate().map(|(i, f)| {
                let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let parent = f.parent().map(|p| p.to_string_lossy().replacen(&home, "~", 1)).unwrap_or_default();
                ui::row(("recent", i), false, false)
                    .gap(px(8.))
                    .w(px(360.))
                    .on_click(cx.listener(move |ws, _, w, cx| ws.switch_project(f.clone(), w, cx)))
                    .child(ui::folder_icon(&name, false))
                    .child(div().text_color(theme::fg_bright()).child(name))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(parent))
            }))
            .into_any_element()
    }


}

fn split_line_suffix(s: &str) -> (&str, Option<usize>) {
    match s.rsplit_once(':') {
        Some((p, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => (p, n.parse().ok()),
        _ => (s, None),
    }
}

fn resolve(root: &Path, p: &str) -> PathBuf {
    let p = p.trim();
    if let Some(home) = p.strip_prefix("~/") {
        return std::env::var("HOME").map(|h| PathBuf::from(h).join(home)).unwrap_or_else(|_| root.join(p));
    }
    let path = Path::new(p);
    if path.is_absolute() { path.to_path_buf() } else { root.join(path) }
}

fn path_items(root: &Path, head: &str, prefix_args: &str, arg: &str) -> Vec<CmdItem> {
    let (dir_part, name_prefix) = match arg.rsplit_once('/') {
        Some((d, n)) => (format!("{d}/"), n),
        None => (String::new(), arg),
    };
    let base = resolve(root, if dir_part.is_empty() { "." } else { &dir_part });
    let Ok(rd) = std::fs::read_dir(&base) else { return Vec::new() };
    let lower = name_prefix.to_lowercase();
    let mut entries: Vec<(bool, String)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if (name.starts_with('.') && !name_prefix.starts_with('.')) || name == ".git" {
                return None;
            }
            name.to_lowercase().starts_with(&lower).then(|| (e.path().is_dir(), name))
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    entries
        .into_iter()
        .take(40)
        .map(|(is_dir, name)| {
            let path = format!("{dir_part}{name}{}", if is_dir { "/" } else { "" });
            CmdItem {
                label: format!("{name}{}", if is_dir { "/" } else { "" }),
                detail: dir_part.clone(),
                value: format!("{head} {prefix_args}{path}"),
                positions: (0..name_prefix.len()).collect(),
                exec: !is_dir,
                ..Default::default()
            }
        })
        .collect()
}

/// Splits a command line into words, honoring simple quotes.
fn shell_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in s.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => quote = Some(ch),
            (None, ' ') => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::util::trace_render("workspace");
        preview::set_display_scale(window.scale_factor());
        if self.ask.is_none() && let Some(ask) = self.pending_ask.take() {
            self.open_ask(ask, window, cx);
        }
        let bounds_cell = self.window_bounds.clone();
        self.measure_shell(window);
        let right = self.settings.sidebar_right;
        // The traffic lights sit in the sidebar's top strip; in zen mode they float over the card.
        let lights = !window.is_fullscreen();
        self.lights_pad = if lights && self.shell.zen { LIGHTS_W } else { 0. };
        let overlay = self.shell.overlay && self.side_visible;
        let viewport_w = window.viewport_size().width / gpui::px(1.) / ui::scale();
        let side_block = (self.side_visible && !self.shell.zen).then(|| {
            // A wide grab area centered on the sidebar's edge, drawn over the stage beside it
            // (deferred), so the edge is easy to catch and always gets the mouse first.
            let handle = ui::gap_splitter("side-resize", true, self.resizing_side, GRAB_W)
                .debug_selector(|| "side-resize".into())
                .absolute()
                .top_0()
                .bottom_0()
                .when(!right, |d| d.right(gpui::px(-GRAB_W / 2.)))
                .when(right, |d| d.left(gpui::px(-GRAB_W / 2.)))
                .on_mouse_down(MouseButton::Left, cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                    ws.resizing_side = true;
                    ws.resize_grab = ws.side_edge_distance(ev.position) - ws.side_w * ui::scale();
                    cx.stop_propagation();
                }));
            let width = if overlay { self.side_w.min(320.).min(viewport_w - 16.) } else { self.side_w.min((viewport_w - 300.).max(200.)) };
            // Beside the stage it shows the window's surface; as a drawer over it, it is opaque.
            let panel = self
                .render_sidebar(window, cx)
                .w(px(width))
                .flex_none()
                .min_w_0()
                .overflow_hidden()
                .border_color(theme::border())
                .when(!overlay && !right, |d| d.border_r_1())
                .when(!overlay && right, |d| d.border_l_1())
                .when(overlay, |d| d.bg(self.chrome_bg()));
            if overlay {
                // A narrow window: the sidebar lies over the stage, and a click outside closes it.
                deferred(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        // Dimmed behind, so it reads as a drawer over the stage, not a part cut off.
                        .bg(theme::scrim())
                        .flex()
                        .when(right, |d| d.justify_end())
                        .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| {
                            ws.side_visible = false;
                            ws.focus_active(window, cx);
                            cx.notify();
                        }))
                        .child(div().h_full().shadow_lg().border_r_1().border_color(theme::border()).occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(panel)),
                )
                .into_any_element()
            } else {
                div().relative().flex().h_full().child(panel).child(deferred(handle)).into_any_element()
            }
        });
        let stage = if self.settings_shown() {
            self.render_settings_page(cx)
        } else if self.zoomed || self.shell.zen {
            self.render_pane(self.focused_pane, true, cx)
        } else {
            let layout = self.layout.clone();
            self.render_layout(&layout, String::new(), true, cx)
        };
        let zen = self.shell.zen;
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(theme::bg_editor())
            .when(!zen, |d| d.child(self.render_toolbar(window, cx)))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .when(zen && lights, |d| d.pt(px(TOOLBAR_H - 10.)))
                    .child(div().flex().flex_1().min_h_0().child(stage))
                    .when(self.output_visible && !zen, |d| d.child(div().flex_none().child(self.render_output(cx))))
                    .children(self.render_toast()),
            )
            .into_any_element();
        let overview = self.overview.then(|| self.render_overview(cx));
        div()
            .key_context({
                let mut c = KeyContext::new_with_defaults(gpui::OperatingSystem::Mac);
                c.add("Workspace");
                if self.shell.zen {
                    c.add("zen");
                }
                c
            })
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|ws, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && ws.cmd_mode.is_some() {
                    ws.cancel_cmd(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key == "escape" && ws.find_on.is_some() && !ev.keystroke.modifiers.modified() {
                    ws.close_find(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key == "escape" && std::mem::take(&mut ws.shell.project_menu) {
                    if ws.cancel_color_input(cx) {
                        ws.focus_active(window, cx);
                    }
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if std::env::var_os("OSKL_DEBUG").is_some() {
                    eprintln!("[oskl] key {}", ev.keystroke.unparse(gpui::OperatingSystem::Mac));
                }
                // Direction letters with ⌃⌥ / ⌥ / ⌃⌥⌘ act as real arrow keys everywhere
                // (editor, inputs, popups, terminal, lists). Not while recording a shortcut.
                if ws.keys.read(cx).is_recording() {
                    return;
                }
                if let Some(arrow) = crate::keybindings::translate_arrow(&ev.keystroke) {
                    cx.stop_propagation();
                    window.defer(cx, move |window, cx| {
                        window.dispatch_keystroke(arrow, cx);
                    });
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| {
                // Clicks inside the popup / command bar stop propagation; anything else dismisses it.
                // Leave focus wherever the click put it.
                let _ = window;
                if std::mem::take(&mut ws.shell.project_menu) {
                    ws.cancel_color_input(cx);
                    cx.notify();
                }
                if ws.cmd_mode.take().is_some() {
                    ws.end_theme_preview(cx);
                    ws.cmd_items.clear();
                    ws.return_focus = None;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(Self::find_file))
            .on_action(cx.listener(Self::go_to_symbol))
            .on_action(cx.listener(Self::find_usages))
            .on_action(cx.listener(Self::rename_symbol))
            .on_action(cx.listener(|ws, _: &ModeCode, w, cx| ws.set_mode(ws_chrome::Mode::Code, w, cx)))
            .on_action(cx.listener(|ws, _: &ModeReview, w, cx| ws.set_mode(ws_chrome::Mode::Review, w, cx)))
            .on_action(cx.listener(|ws, _: &ModeHistory, w, cx| ws.set_mode(ws_chrome::Mode::History, w, cx)))
            .on_action(cx.listener(|ws, _: &ModeData, w, cx| ws.set_mode(ws_chrome::Mode::Data, w, cx)))
            .on_action(cx.listener(|ws, _: &ModeApi, w, cx| ws.set_mode(ws_chrome::Mode::Api, w, cx)))
            .on_action(cx.listener(Self::command_palette))
            .on_action(cx.listener(Self::find_in_file))
            .on_action(cx.listener(Self::find_replace_in_file))
            .on_action(cx.listener(Self::toggle_word_wrap))
            .on_action(cx.listener(|ws, _: &FindNext, _, cx| ws.find_step(true, cx)))
            .on_action(cx.listener(|ws, _: &FindPrev, _, cx| ws.find_step(false, cx)))
            .on_action(cx.listener(Self::show_files))
            .on_action(cx.listener(Self::show_git))
            .on_action(cx.listener(Self::search_all))
            .on_action(cx.listener(Self::show_keys_panel))
            .on_action(cx.listener(Self::toggle_sidebar_side))
            .on_action(cx.listener(Self::open_folder))
            .on_action(cx.listener(Self::close_folder))
            .on_action(cx.listener(Self::toggle_preview))
            .on_action(cx.listener(Self::preview_to_side))
            .on_action(cx.listener(Self::open_folder_new_window))
            .on_action(cx.listener(Self::next_window))
            .on_action(cx.listener(|ws, _: &SplitRight, w, cx| ws.split(true, w, cx)))
            .on_action(cx.listener(|ws, _: &SplitDown, w, cx| ws.split(false, w, cx)))
            .on_action(cx.listener(|ws, _: &ClosePane, w, cx| ws.close_pane(ws.focused_pane, w, cx)))
            .on_action(cx.listener(|ws, _: &ZoomPane, _, cx| {
                ws.zoomed = !ws.zoomed;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &GoBack, w, cx| ws.navigate(true, w, cx)))
            .on_action(cx.listener(|ws, _: &GoForward, w, cx| ws.navigate(false, w, cx)))
            .on_action(cx.listener(|ws, _: &MoveItemLeft, w, cx| ws.move_item_dir(-1, 0, w, cx)))
            .on_action(cx.listener(|ws, _: &MoveItemRight, w, cx| ws.move_item_dir(1, 0, w, cx)))
            .on_action(cx.listener(|ws, _: &MoveItemUp, w, cx| ws.move_item_dir(0, -1, w, cx)))
            .on_action(cx.listener(|ws, _: &MoveItemDown, w, cx| ws.move_item_dir(0, 1, w, cx)))
            .on_action(cx.listener(|ws, _: &FocusLeft, w, cx| ws.focus_dir(-1, 0, w, cx)))
            .on_action(cx.listener(|ws, _: &FocusRight, w, cx| ws.focus_dir(1, 0, w, cx)))
            .on_action(cx.listener(|ws, _: &FocusUp, w, cx| ws.focus_dir(0, -1, w, cx)))
            .on_action(cx.listener(|ws, _: &FocusDown, w, cx| ws.focus_dir(0, 1, w, cx)))
            .on_action(cx.listener(|ws, _: &NewTerminal, w, cx| ws.new_terminal(w, cx)))
            .on_action(cx.listener(|ws, _: &ToggleTerminal, w, cx| ws.toggle_terminal(w, cx)))
            .on_action(cx.listener(|ws, _: &PaneBuffers, w, cx| ws.open_cmd(CmdMode::Buffers, "", w, cx)))
            .on_action(cx.listener(|ws, _: &Buffer1, w, cx| ws.show_buffer(0, w, cx)))
            .on_action(cx.listener(|ws, _: &Buffer2, w, cx| ws.show_buffer(1, w, cx)))
            .on_action(cx.listener(|ws, _: &Buffer3, w, cx| ws.show_buffer(2, w, cx)))
            .on_action(cx.listener(|ws, _: &Buffer4, w, cx| ws.show_buffer(3, w, cx)))
            .on_action(cx.listener(|ws, _: &Buffer5, w, cx| ws.show_buffer(4, w, cx)))
            .on_action(cx.listener(|ws, _: &Buffer6, w, cx| ws.show_buffer(5, w, cx)))
            .on_action(cx.listener(|ws, _: &Buffer7, w, cx| ws.show_buffer(6, w, cx)))
            .on_action(cx.listener(|ws, _: &Buffer8, w, cx| ws.show_buffer(7, w, cx)))
            .on_action(cx.listener(|ws, _: &Buffer9, w, cx| ws.show_buffer(usize::MAX, w, cx)))
            .on_action(cx.listener(|ws, _: &Space1, w, cx| ws.go_space(0, w, cx)))
            .on_action(cx.listener(|ws, _: &Space2, w, cx| ws.go_space(1, w, cx)))
            .on_action(cx.listener(|ws, _: &Space3, w, cx| ws.go_space(2, w, cx)))
            .on_action(cx.listener(|ws, _: &Space4, w, cx| ws.go_space(3, w, cx)))
            .on_action(cx.listener(|ws, _: &Space5, w, cx| ws.go_space(4, w, cx)))
            .on_action(cx.listener(|ws, _: &Space6, w, cx| ws.go_space(5, w, cx)))
            .on_action(cx.listener(|ws, _: &Space7, w, cx| ws.go_space(6, w, cx)))
            .on_action(cx.listener(|ws, _: &Space8, w, cx| ws.go_space(7, w, cx)))
            .on_action(cx.listener(|ws, _: &Space9, w, cx| ws.go_space(8, w, cx)))
            .on_action(cx.listener(|ws, _: &ToSpace1, w, cx| ws.move_tab_to_space(0, w, cx)))
            .on_action(cx.listener(|ws, _: &ToSpace2, w, cx| ws.move_tab_to_space(1, w, cx)))
            .on_action(cx.listener(|ws, _: &ToSpace3, w, cx| ws.move_tab_to_space(2, w, cx)))
            .on_action(cx.listener(|ws, _: &ToSpace4, w, cx| ws.move_tab_to_space(3, w, cx)))
            .on_action(cx.listener(|ws, _: &ToSpace5, w, cx| ws.move_tab_to_space(4, w, cx)))
            .on_action(cx.listener(|ws, _: &ToSpace6, w, cx| ws.move_tab_to_space(5, w, cx)))
            .on_action(cx.listener(|ws, _: &ToSpace7, w, cx| ws.move_tab_to_space(6, w, cx)))
            .on_action(cx.listener(|ws, _: &ToSpace8, w, cx| ws.move_tab_to_space(7, w, cx)))
            .on_action(cx.listener(|ws, _: &ToSpace9, w, cx| ws.move_tab_to_space(8, w, cx)))
            .on_action(cx.listener(|ws, _: &LastSpace, w, cx| ws.go_space(ws.last_space, w, cx)))
            .on_action(cx.listener(|ws, _: &NextSpace, w, cx| ws.cycle_space(1, w, cx)))
            .on_action(cx.listener(|ws, _: &PrevSpace, w, cx| ws.cycle_space(-1, w, cx)))
            .on_action(cx.listener(|ws, _: &NewSpace, w, cx| {
                ws.new_space(None, w, cx);
            }))
            .on_action(cx.listener(|ws, _: &CloseSpace, w, cx| ws.ask_close_space(ws.space, w, cx)))
            .on_action(cx.listener(|ws, _: &SpaceOverview, w, cx| ws.toggle_overview(w, cx)))
            .on_action(cx.listener(|ws, _: &ToggleZen, w, cx| ws.toggle_zen(w, cx)))
            .on_action(cx.listener(Self::toggle_focus_mode))
            .on_action(cx.listener(Self::open_in_default_app))
            .on_action(cx.listener(Self::export_html))
            .on_action(cx.listener(Self::export_pdf))
            .on_action(cx.listener(Self::exit_zen))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_output))
            .on_action(cx.listener(Self::on_focus_editor))
            .on_action(cx.listener(Self::on_focus_sidebar))
            .on_action(cx.listener(Self::on_focus_commit))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(|ws, _: &NewUntitled, window, cx| ws.new_untitled(None, window, cx)))
            .on_action(cx.listener(Self::close_active))
            .on_action(cx.listener(Self::reopen_closed_tab))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::prev_tab))
            .on_action(cx.listener(Self::format_file))
            .on_action(cx.listener(Self::toggle_blame))
            .on_action(cx.listener(Self::go_to_line))
            .on_action(cx.listener(Self::on_run_shell))
            .on_action(cx.listener(|ws, _: &UiZoomIn, _, cx| ws.ui_zoom(1., cx)))
            .on_action(cx.listener(|ws, _: &UiZoomOut, _, cx| ws.ui_zoom(-1., cx)))
            .on_action(cx.listener(|ws, _: &UiZoomReset, _, cx| ws.ui_zoom(0., cx)))
            .on_action(cx.listener(Self::show_settings))
            .on_action(cx.listener(|ws, _: &ZoomIn, _, cx| ws.zoom(1., cx)))
            .on_action(cx.listener(|ws, _: &ZoomOut, _, cx| ws.zoom(-1., cx)))
            .on_action(cx.listener(|ws, _: &ShowKeys, _, cx| ws.show_keys(cx)))
            .on_action(cx.listener(|ws, _: &Lint, _, cx| ws.lint(false, cx)))
            .on_action(cx.listener(|ws, _: &Quit, _, cx| ws.quit(false, cx)))
            .on_mouse_move(cx.listener(|ws, ev: &MouseMoveEvent, _, cx| {
                if let Some(path) = ws.dragging_split.clone() {
                    if !ev.dragging() {
                        ws.dragging_split = None;
                        return;
                    }
                    let Some(b) = ws.split_bounds.borrow().get(&path).copied() else { return };
                    let stacked = ws.shell.stack;
                    if let Some(Layout::Split { vertical, ratio, .. }) = ws.layout.at_path(&path) {
                        let vertical = &(*vertical && !stacked);
                        let r = if *vertical {
                            (ev.position.x - b.left()) / b.size.width
                        } else {
                            (ev.position.y - b.top()) / b.size.height
                        };
                        // Neither side goes under a usable size (or under a tenth, in a small window).
                        let total = if *vertical { b.size.width } else { b.size.height } / gpui::px(1.);
                        let least = (if *vertical { 200. } else { 110. } * ui::scale() / total.max(1.)).clamp(0.1, 0.5);
                        *ratio = r.clamp(least, 1. - least);
                        cx.notify();
                    }
                    return;
                }
                if !(ws.resizing_side || ws.resizing_output) {
                    return;
                }
                if !ev.dragging() {
                    ws.resizing_side = false;
                    ws.resizing_output = false;
                    return;
                }
                let b = ws.window_bounds.get();
                if ws.resizing_side {
                    let w = ws.side_edge_distance(ev.position) - ws.resize_grab;
                    // The mouse is in real pixels; the width is stored before the interface zoom.
                    ws.side_w = (w / ui::scale()).clamp(200., 900.);
                }
                if ws.resizing_output {
                    ws.output_h = (((b.bottom() - ev.position.y) / gpui::px(1.) - ws.resize_grab) / ui::scale()).clamp(80., (b.size.height / gpui::px(1.)) / ui::scale() * 0.8);
                }
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|ws, _, _, _| {
                ws.drop_hint = None;
                ws.dragging_split = None;
                ws.resizing_side = false;
                ws.resizing_output = false;
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(self.chrome_bg())
            .text_color(theme::fg())
            .font_family(theme::ui_font())
            .text_size(theme::ui_text())
            .child(canvas(move |b, _, _| bounds_cell.set(b), |_, _, _, _| {}).absolute().size_full())
            .child(if right {
                div().relative().flex().flex_1().min_h_0().child(main).children(side_block)
            } else {
                div().relative().flex().flex_1().min_h_0().children(side_block).child(main)
            })
            .children(self.live_menu.as_ref().map(|m| ui::pop_menu(m, |ws| &mut ws.live_menu, window, cx)))
            .children(self.kind_menu.as_ref().map(|m| ui::pop_menu(m, |ws| &mut ws.kind_menu, window, cx)))
            .children(self.render_palette(cx).map(|m| deferred(m).with_priority(6).into_any_element()))
            .children(self.render_chord_hints(window).map(|m| deferred(m).with_priority(6).into_any_element()))
            .children(self.render_project_menu(cx).map(|m| deferred(m).with_priority(5).into_any_element()))
            .children(self.render_zen_note())
            .children(overview.map(|m| deferred(m).with_priority(7).into_any_element()))
            .children(self.render_undo_toast(cx).map(|m| deferred(m).with_priority(6).into_any_element()))
            .children(self.render_ask(cx).map(|m| deferred(m).with_priority(8).into_any_element()))
    }
}

struct AskState {
    ask: crate::dialog::Ask,
    /// The highlighted button (`buttons.len()` is Cancel).
    sel: usize,
    focus: FocusHandle,
    restore: Option<FocusHandle>,
}

#[cfg(test)]
mod tests {
    use super::{DropZone, Layout};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn drop_zones_follow_the_cursor() {
        let b = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(200.)));
        assert_eq!(DropZone::at(b, point(px(200.), px(100.))), DropZone::Center);
        assert_eq!(DropZone::at(b, point(px(20.), px(100.))), DropZone::Left);
        assert_eq!(DropZone::at(b, point(px(390.), px(100.))), DropZone::Right);
        assert_eq!(DropZone::at(b, point(px(200.), px(10.))), DropZone::Top);
        assert_eq!(DropZone::at(b, point(px(200.), px(190.))), DropZone::Bottom);
    }

    #[test]
    fn split_depth_follows_halving() {
        use super::MAX_SPLIT_DEPTH;
        // half | (quarter / quarter): quarters are at depth 2, can be split once more.
        let l = Layout::Split {
            vertical: true,
            ratio: 0.5,
            a: Box::new(Layout::Pane(0)),
            b: Box::new(Layout::Split { vertical: false, ratio: 0.5, a: Box::new(Layout::Pane(1)), b: Box::new(Layout::Pane(2)) }),
        };
        assert_eq!(l.depth(0), Some(1));
        assert_eq!(l.depth(1), Some(2));
        assert!(l.depth(1).unwrap() < MAX_SPLIT_DEPTH);
        assert_eq!(l.max_depth(), 2);
    }

    #[test]
    fn layout_split_and_remove() {
        let mut l = Layout::Pane(0);
        l.replace_pane(0, Layout::Split { vertical: true, ratio: 0.5, a: Box::new(Layout::Pane(1)), b: Box::new(Layout::Pane(0)) });
        let mut ids = Vec::new();
        l.panes(&mut ids);
        assert_eq!(ids, vec![1, 0]);
        assert!(l.remove_pane(1));
        assert!(matches!(l, Layout::Pane(0)));
    }
}

/// An empty placeholder folder used when the app starts without a project.
pub fn no_project_dir() -> PathBuf {
    let dir = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join(".config/oskl/no-project");
    std::fs::create_dir_all(&dir).ok();
    dir.canonicalize().unwrap_or(dir)
}

fn root_is_project(root: &Path) -> bool {
    root != no_project_dir()
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod git_tests;

#[cfg(test)]
#[path = "ws_ui_tests.rs"]
mod ui_tests;

#[cfg(test)]
#[path = "ws_md_tests.rs"]
mod md_tests;

#[cfg(test)]
#[path = "ws_editor_tests.rs"]
mod editor_tests;

thread_local! {
    static WORKSPACES: std::cell::RefCell<Vec<WeakEntity<Workspace>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The workspace a window shows. Windows wrap it in gpui-kit's `Root` (its menus, dialogs and
/// tooltips need that); test windows hold it directly.
pub fn of_window(w: AnyWindowHandle, cx: &App) -> Option<Entity<Workspace>> {
    if let Some(root) = w.downcast::<gpui_kit::base::Root>() {
        return root.read(cx).ok()?.view().clone().downcast::<Workspace>().ok();
    }
    w.downcast::<Workspace>()?.entity(cx).ok()
}

/// Runs `f` on the workspace of window `w`, with that window.
pub fn update_in_window<R>(w: AnyWindowHandle, cx: &mut App, f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R) -> Option<R> {
    let ws = of_window(w, cx)?;
    w.update(cx, |_, window, cx| ws.update(cx, |ws, cx| f(ws, window, cx))).ok()
}

fn register_workspace(ws: WeakEntity<Workspace>) {
    WORKSPACES.with(|w| w.borrow_mut().push(ws));
}

/// Roots of the project windows currently open (for reopening them next launch).
/// The open project windows, back to front (reopening them in this order stacks them the same).
pub fn open_project_roots(cx: &App) -> Vec<PathBuf> {
    let stack = cx.window_stack().unwrap_or_default();
    let mut roots: Vec<(usize, PathBuf)> = WORKSPACES.with(|w| {
        w.borrow()
            .iter()
            .filter_map(|ws| ws.upgrade())
            .map(|ws| ws.read(cx))
            .filter(|ws| ws.has_project())
            .map(|ws| (stack.iter().position(|h| *h == ws.window_handle).unwrap_or(usize::MAX), ws.repo.read(cx).root.clone()))
            .collect()
    });
    // The stack is front to back; unknown windows go to the back.
    roots.sort_by_key(|(pos, _)| std::cmp::Reverse(*pos));
    roots.into_iter().map(|(_, r)| r).collect()
}

fn window_place(window: &Window, cx: &App) -> crate::session::WindowPlace {
    let display = window.display(cx).and_then(|d| d.uuid().ok()).map(|u| u.to_string());
    crate::session::WindowPlace::new(window.window_bounds(), display)
}

