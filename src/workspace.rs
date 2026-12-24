//! The window: activity bar, sidebar, tabs, output panel and the command line.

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
// Markdown pages: focus mode, export as HTML or PDF, pictures dropped on a page.
#[path = "ws_markdown.rs"]
mod ws_markdown;
// How Markdown files show: text, rendered in place, or beside (Settings, and a switch per file).
#[path = "ws_md_modes.rs"]
mod ws_md_modes;
// The Outline in the sidebar.
#[path = "ws_outline.rs"]
mod ws_outline;
#[path = "ws_usages.rs"]
mod ws_usages;
// Compare with the clipboard, and two files from the explorer.
#[path = "ws_compare.rs"]
mod ws_compare;
// Pinned spaces: one view, or terminals, with the bars gone.
#[path = "ws_pins.rs"]
mod ws_pins;
// A new version: its label in the status bar, its card, and installing it.
#[path = "ws_update.rs"]
mod ws_update;
// Settings and notes the same on every device: the Sync tab of Settings, and when it runs.
#[path = "ws_docker.rs"]
mod ws_docker;
#[path = "ws_sync.rs"]
pub mod ws_sync;
#[path = "ws_views.rs"]
mod ws_views;

// Notes in the workspace.
#[path = "ws_notes.rs"]
mod ws_notes;
#[cfg(test)]
pub use ws_notes::tests as notes_tests;

// The first launch.
#[path = "welcome.rs"]
pub mod welcome;

// Full screen for a preview.
#[path = "present.rs"]
mod present;

// The window's shell: title bar, breadcrumb, start screens, zen mode, the ⌘K hints.
#[path = "shell.rs"]
pub(crate) mod shell;

actions!(
    workspace,
    [
        FindFile, CommandPalette, FindInFile, FindReplaceInFile, ToggleWordWrap, FindNext, FindPrev, ShowFiles, ShowGit, ToggleSidebar,
        ToggleOutput, FocusEditor, FocusSidebar, Save, CloseTab, NextTab, PrevTab, FormatFile,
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
        LastSpace, NextSpace, PrevSpace, NewSpace, CloseSpace, SpaceOverview, TogglePin, ToggleZen, ExitZen, ShowWelcome, Present, EndPresent, GoToSymbol,
        ToggleFocusMode, ExportHtml, ExportPdf, NewUntitled, ReopenClosedTab,
        ViewCode, ViewReview, ViewHistory, ViewData, ViewApi, ViewNotes, ViewDocker,
    ]
);

pub fn bind_keys() {
    crate::keybindings::collect([
        crate::keybindings::kb("cmd-p", FindFile, None),
        crate::keybindings::kb("cmd-;", CommandPalette, None),
        crate::keybindings::kb("cmd-shift-p", CommandPalette, None),
        crate::keybindings::kb("cmd-shift-o", GoToSymbol, None),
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
        crate::keybindings::kb("alt-cmd-1", ViewCode, None),
        crate::keybindings::kb("alt-cmd-2", ViewReview, None),
        crate::keybindings::kb("alt-cmd-3", ViewHistory, None),
        crate::keybindings::kb("alt-cmd-4", ViewData, None),
        crate::keybindings::kb("alt-cmd-5", ViewApi, None),
        crate::keybindings::kb("alt-cmd-6", ViewNotes, None),
        crate::keybindings::kb("alt-cmd-7", ViewDocker, None),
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
        crate::keybindings::kb("ctrl-cmd-p", TogglePin, None),
        crate::keybindings::kb("cmd-k z", ToggleZen, None),
        crate::keybindings::kb("escape", ExitZen, Some("Workspace && zen")),
        crate::keybindings::kb("cmd-enter", Present, Some("Preview")),
        crate::keybindings::kb("escape", EndPresent, Some("Workspace && present")),
        crate::keybindings::kb("cmd-alt-enter", ZoomPane, None),
        crate::keybindings::kb("cmd-0", FocusSidebar, None),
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
        crate::keybindings::kb("cmd-w", CloseTab, None),
        crate::keybindings::kb("ctrl-tab", NextTab, None),
        crate::keybindings::kb("ctrl-shift-tab", PrevTab, None),
        crate::keybindings::kb("cmd-shift-]", NextTab, None),
        crate::keybindings::kb("cmd-shift-[", PrevTab, None),
        crate::keybindings::kb("cmd-alt-right", FocusRight, None),
        crate::keybindings::kb("cmd-alt-left", FocusLeft, None),
        crate::keybindings::kb("shift-alt-f", FormatFile, None),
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
        crate::keybindings::kb("alt-cmd-o", OpenInDefaultApp, None),
        crate::keybindings::kb("cmd-n", NewUntitled, None),
        crate::keybindings::kb("cmd-shift-t", ReopenClosedTab, None),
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
    for ctx in ["FileTree && !naming", "GitPanel && !typing", "DiffView", "CommitView", "Output"] {
        crate::keybindings::collect([
            crate::keybindings::kb("shift-;", CommandPalette, Some(ctx)),
            crate::keybindings::kb(":", CommandPalette, Some(ctx)),
            crate::keybindings::kb("/", FindFile, Some(ctx)),
            crate::keybindings::kb("!", RunShell, Some(ctx)),
            crate::keybindings::kb("shift-1", RunShell, Some(ctx)),
        ]);
    }
}

const ACTIVITY_W: f32 = 40.;
const STATUS_H: f32 = 22.;
/// How wide the sidebar's resize edge is to grab (real pixels, centered on its line).
const GRAB_W: f32 = 12.;
/// Width the window buttons take from the left edge.
const LIGHTS_W: f32 = 76.;
/// Room between the window buttons and the frame's step around them (real pixels).
const NOTCH_GAP: f32 = 10.;
/// The step's curves.
const NOTCH_R: f32 = 7.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Files,
    Search,
    /// The open file's symbols, or a page's headings.
    Outline,
    /// Where the name last asked about is used.
    Usages,
    Git,
    /// Saved database connections.
    Databases,
    /// API requests: collections, history, environments.
    Api,
    /// Notes: the project's and the ones for everywhere.
    Notes,
    /// Containers, running or not.
    Docker,
    /// The repository's pull requests (`gh`), reviewed in their own tab.
    Prs,
    /// Settings, and its Shortcuts tab (the shortcuts list) and Sync tab.
    Settings,
    Keys,
    Sync,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CmdMode {
    Command,
    Search,
    Files,
    Buffers,
    /// The symbols (functions, types…) of the file in the active pane.
    Symbols,
    /// `:theme`: every theme, the one selected shown on the whole window until Enter or Esc.
    Themes,
}

struct CmdItem {
    label: String,
    detail: String,
    value: String,
    positions: Vec<usize>,
    exec: bool,
}

enum TabKind {
    Editor(Entity<Editor>),
    Diff(Entity<DiffView>),
    DiffEdit(Entity<DiffEditView>),
    Commit(Entity<CommitView>),
    /// A section of Source Control (Changes, Repository, Graph) in a tab of its own.
    GitPart(Entity<GitPanel>),
    Terminal(Entity<TerminalView>),
    Merge(Entity<crate::merge_view::MergeView>),
    Preview(Entity<PreviewView>),
    Db(Entity<crate::db_view::DbView>),
    Api(Entity<crate::api_view::ApiView>),
    Note(Entity<crate::notes::page::NotePage>),
    /// A container's log and details.
    Container(Entity<crate::docker::view::ContainerView>),
    Git(Entity<crate::git_panel::view::GitView>),
    /// A pull request's review.
    Pr(Entity<crate::git_panel::pr::PrView>),
}

/// What the find bar (⌘F) searches: a text editor, or a read-only diff.
/// What runs once a question about saving is settled.
type Then = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

#[derive(Clone)]
enum FindOn {
    Editor(WeakEntity<Editor>),
    Diff(WeakEntity<DiffView>),
    /// A rendered Markdown page.
    Page(WeakEntity<PreviewView>),
    Terminal(WeakEntity<crate::terminal::TerminalView>),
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

    /// Which sides of pane `id` lie on the edge of the whole area (top, right, bottom, left),
    /// splits laid out as drawn (`stack`: side-by-side splits stacked in a narrow window).
    fn outer_sides(&self, id: usize, stack: bool) -> Option<[bool; 4]> {
        fn walk(l: &Layout, id: usize, stack: bool, out: [bool; 4]) -> Option<[bool; 4]> {
            match l {
                Layout::Pane(p) => (*p == id).then_some(out),
                Layout::Split { vertical, a, b, .. } => {
                    let [t, r, bt, lf] = out;
                    let (oa, ob) = if *vertical && !stack { ([t, false, bt, lf], [t, r, bt, false]) } else { ([t, r, false, lf], [false, r, bt, lf]) };
                    walk(a, id, stack, oa).or_else(|| walk(b, id, stack, ob))
                }
            }
        }
        walk(self, id, stack, [true; 4])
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
    /// One view, or terminals, with the bars gone (`ws_pins`).
    pin: Option<ws_pins::Pin>,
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
        Side::Usages => "usages",
        Side::Git => "git",
        Side::Databases => "databases",
        Side::Api => "api",
        Side::Notes => "notes",
        Side::Docker => "docker",
        Side::Prs => "prs",
        Side::Settings => "settings",
        Side::Keys => "keys",
        Side::Sync => "sync",
    }
}

fn side_of(name: &str) -> Side {
    match name {
        "search" => Side::Search,
        "outline" => Side::Outline,
        "git" => Side::Git,
        "databases" => Side::Databases,
        "api" => Side::Api,
        "notes" => Side::Notes,
        "docker" => Side::Docker,
        "prs" => Side::Prs,
        "keys" => Side::Keys,
        "sync" => Side::Sync,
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
    ("golive", "Live Server: serve this HTML file's folder and reload on changes (golive stop | copy | open)", true),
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
    ("format", "Format the current file (⇧⌥F)", false),
    ("lint", "Lint the current file; lint . for the whole project", false),
    ("blame", "Toggle the blame gutter (⌥⌘B)", false),
    ("diff", "Diff the current file against the index", false),
    ("stage", "Stage a file (current file by default)", false),
    ("unstage", "Unstage a file (current file by default)", false),
    ("discard", "Discard working-tree changes to files", true),
    ("commit", "Commit: commit [-a] [--amend] <message>", true),
    ("checkout", "Switch branch: checkout <branch>", true),
    ("branch", "Create and switch to a branch: branch <name>", true),
    ("fetch", "git fetch --all --prune", false),
    ("pull", "git pull", false),
    ("push", "git push", false),
    ("compare", "Compare branches: compare <branch> (with the current one) or compare <base> <branch>", true),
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
    ("sidebar", "Sidebar side: sidebar left | right", true),
    ("autosave", "Auto save: autosave on | off (default on)", true),
    ("update", "Look for a new version of OSKL Code now", false),
    ("syncnow", "Sync settings and notes with your other devices now", false),
    ("updates", "Look for new versions at launch and daily: updates on | off (default on)", true),
    ("wrap", "Word wrap: wrap on | off (⌥Z)", true),
    ("minimap", "Minimap beside code files: minimap on | off", true),
    ("outline", "Show outline: this file's symbols, or a page's headings, in the sidebar", false),
    ("usages", "Find usages of the name at the cursor: where it's used and imported (⇧F12)", false),
    ("type", "The file's type for colors and saving: type md | rs | ts | py | json | sql…", true),
    ("theme", "Theme picker: ↑↓ shows each theme on the whole window, Enter keeps it, Esc goes back", false),
    ("link", "Copy the GitHub link: this file and line, or this commit", false),
    ("github", "Open on GitHub: this file and line, or this commit", false),
    ("compare-clipboard", "Compare with clipboard: this file, or its selection, against what you copied", false),
    ("todos", "Show TODOs: TODO, FIXME, HACK and XXX comments across the project, in Search", false),
    ("sticky", "Sticky scroll, the function or heading you're in pinned at the top: sticky on | off", true),
    ("formatonsave", "Format on save, ⌘S and auto save: formatonsave on | off (default on)", true),
    ("problems", "List lint and TypeScript problems (click to jump)", false),
    ("check", "Lint/type-check on save: check on | off | now", true),
    ("vsplit", "Split right (⌘\\), optionally opening a file: vsplit <path>", true),
    ("split", "Split down (⌘⇧\\), optionally opening a file: split <path>", true),
    ("term", "Terminal in this pane (⌘T); term <cmd> runs a command", true),
    ("close", "Close this pane (⌘⇧W)", false),
    ("pin", "Pin as a space, the bars gone: pin git | prs | data | api | terminal (⌃⌘P)", true),
    ("unpin", "Unpin this space: its bars come back (⌃⌘P)", false),
    ("space", "Spaces: space new [name] · rename <name> · close · move <n> · <n> (⌃1–9 go, ⌃⌥1–9 move, ⌃⌘O overview)", true),
    ("only", "Close all other panes", false),
    ("max", "Maximize / restore this pane (⌘⌥Enter)", false),
    ("window-color", "Tint this window's title bar: window-color <#rrggbb or a name: blue, teal, green, amber, clay, rose, violet, gray> · off", true),
    ("zen", "Zen mode: hide everything but the editor (⌘K Z); again, or Esc, brings it back", false),
    ("today", "Today's page of notes", false),
    ("note", "New note", false),
    ("notes", "Notes: the list", false),
    ("docker", "Docker: containers and their logs (⌥⌘7)", false),
    ("welcome", "Welcome: pick the theme and the layout, with a preview", false),
    ("fullscreen", "Full screen for this document, sheet, slides, PDF or picture (⌘Enter); Esc leaves", false),
    ("focus", "Focus mode: dims all but the paragraph you write in, its line kept in the middle", false),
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
    ("export-html", "Export the Markdown page in front as one HTML file (styles, pictures and diagrams inside)", false),
    ("export-pdf", "Export the Markdown page in front as a PDF (A4)", false),
    ("buffers", "Files open in this pane (⌘E)", false),
    ("git", "Run any git command: git <args>", true),
    ("!", "Run a shell command: !<command>", true),
    ("files", "Show the explorer (⇧⌘E)", false),
    ("scm", "Show source control (⌃⇧G)", false),
    ("output", "Toggle the output panel (⌘J)", false),
    ("zoom", "zoom in | out | reset", true),
    ("keys", "Show key bindings", false),
];

pub struct Workspace {
    focus: FocusHandle,
    /// Which of Files, Search and Outline was shown last: the sidebar item brings it back.
    code_tab: Cell<Side>,
    /// Files closed lately, the last one last, with where their view was (⌘⇧T); at most 30.
    closed_tabs: Vec<(PathBuf, Option<(usize, usize, f32)>)>,
    /// The Outline's list, and the item it last showed at the cursor.
    outline_scroll: UniformListScrollHandle,
    outline_at: Option<usize>,
    repo: Entity<Repo>,
    /// Folders added to the workspace next to the project (more roots in the explorer).
    folders: Vec<Entity<Repo>>,
    /// Every git repository in the workspace: the project's, the added folders', and the
    /// ones found inside them.
    repos: Vec<Entity<Repo>>,
    /// The repository Source Control shows (git commands, diffs and the status bar use it).
    git: Entity<Repo>,
    /// The repositories picked in Source Control and Pull requests (roots); `git` is one of them.
    picked: Vec<PathBuf>,
    /// Each repository section's actions in Changes (several picked) go to its repository.
    group_subs: Vec<Subscription>,
    repo_subs: Vec<Subscription>,
    tree: Entity<FileTree>,
    git_panel: Entity<GitPanel>,
    db_panel: Entity<crate::db_panel::DbPanel>,
    api_panel: Entity<crate::api_panel::ApiPanel>,
    notes_panel: Entity<crate::notes::panel::NotesPanel>,
    docker_panel: Entity<crate::docker::panel::DockerPanel>,
    pr_panel: Entity<crate::pr_panel::PrPanel>,
    search: Entity<SearchPanel>,
    usages: Entity<crate::usages_panel::UsagesPanel>,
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
    output_focus: FocusHandle,
    output_sel: usize,
    cmd: Entity<Editor>,
    cmd_mode: Option<CmdMode>,
    cmd_items: Vec<CmdItem>,
    cmd_sel: usize,
    cmd_nav: bool,
    /// The theme in use when `:theme` opened: Esc goes back to it.
    theme_back: Option<theme::Theme>,
    branches: Vec<String>,
    /// The branch being compared while the "compare to" picker is open.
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
    font_size: f32,
    blame_default: bool,
    window_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Saved graph filters of repositories not found yet (applied when they are).
    graph_scopes: Vec<crate::session::GraphScope>,
    /// This window's display, size and full-screen state, saved with the session.
    place: Option<crate::session::WindowPlace>,
    window_handle: AnyWindowHandle,
    native_bar_task: Option<Task<()>>,
    /// The card of a new version is open; the check or download under way.
    update_open: bool,
    /// Where the card is: a click there isn't one outside it.
    update_card_at: Rc<Cell<Bounds<Pixels>>>,
    update_task: Option<Task<()>>,
    /// Connecting to the repository settings are synced through.
    sync: ws_sync::Connecting,
    tool_task: Option<Task<()>>,
    format_save_task: Option<Task<()>>,
    watch_task: Option<Task<()>>,
    _watcher: Option<crate::watch::Watch>,
    /// Live Server, while it runs (one at a time); its menu in the status bar, if open.
    live: Option<crate::live_server::LiveServer>,
    live_menu: Option<Point<Pixels>>,
    _subs: Vec<Subscription>,
    diff_rights: Vec<(Entity<DiffEditView>, Entity<Editor>)>,
    /// The file shown to edit in each comparison tab.
    compare_rights: Vec<(Entity<CommitView>, WeakEntity<Editor>)>,
    /// Result editor of each merge editor tab.
    merge_results: Vec<(Entity<crate::merge_view::MergeView>, Entity<Editor>)>,
    autosave_tasks: std::collections::HashMap<EntityId, Task<()>>,
    /// Why files can't be formatted, as already said while auto saving (once each).
    format_told: HashSet<String>,
    lint_diags: FileDiags,
    ts_diags: FileDiags,
    data_diags: FileDiags,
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
    /// The spaces rail is open (hovered), and the overview of all spaces is shown.
    rail_open: bool,
    rail_panel_hover: bool,
    rail_pill_hover: Option<usize>,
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
    /// Right-click on a view: Pin as a space.
    shell: shell::Shell,
    /// A preview shown full screen, and nothing else.
    shown: Option<present::Shown>,
    welcome: Option<welcome::Welcome>,
    pane_bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    split_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    dragging_split: Option<String>,
    navigating: bool,
    /// Showing a tab without moving the keyboard to it (explorer single click).
    keep_focus: bool,
    /// The open confirmation dialog.
    ask: Option<AskState>,
    /// A question asked from where the window isn't at hand (a save after formatting): shown next frame.
    pending_ask: Option<crate::dialog::Ask>,
    session_saved: String,
    _session_tasks: Vec<Task<()>>,
    _quit_sub: Option<Subscription>,
    drop_hint: Option<(usize, DropZone)>,
    extra_subs: Vec<Subscription>,
    /// The view ⌥⌘1–6 went to last, and the tab each one had in front.
    views: ws_views::Views,
    /// Each pane's row of tabs: its scroll, and the tab last scrolled into view.
    /// The row of spaces' scroll, and the space it was last scrolled to.
    pill_row: std::cell::RefCell<(ScrollHandle, Option<(usize, usize)>)>,
    tab_rows: std::cell::RefCell<HashMap<usize, (ScrollHandle, Option<usize>)>>,
}

impl Workspace {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let repo = cx.new(|cx| Repo::new(root, cx));
        let tree = cx.new(|cx| FileTree::new(repo.clone(), cx));
        let git_panel = cx.new(|cx| GitPanel::new(repo.clone(), window, cx));
        let db_root = repo.read(cx).root.clone();
        let db_panel = cx.new(|cx| crate::db_panel::DbPanel::new(vec![db_root.clone()], cx));
        let notes_panel = cx.new(crate::notes::panel::NotesPanel::new);
        let docker_panel = cx.new(crate::docker::panel::DockerPanel::new);
        let api_panel = cx.new(|cx| crate::api_panel::ApiPanel::new(if root_is_project(&db_root) { vec![db_root] } else { Vec::new() }, cx));
        let pr_panel = cx.new(crate::pr_panel::PrPanel::new);
        let cmd = cx.new(|cx| Editor::new(EditorMode::SingleLine, cx));
        let search = cx.new(|cx| SearchPanel::new(repo.clone(), window, cx));
        let usages = cx.new(crate::usages_panel::UsagesPanel::new);
        let keys = cx.new(|cx| KeysPanel::new(window, cx));
        let find = cx.new(|cx| crate::findbar::FindBar::new(window, cx));
        cx.subscribe_in(&find, window, |ws, _, ev: &crate::findbar::FindEvent, window, cx| match ev {
            crate::findbar::FindEvent::Close => ws.close_find(window, cx),
            crate::findbar::FindEvent::Message(m) => ws.flash(m.clone(), false, cx),
        })
        .detach();
        let has_project = root_is_project(&repo.read(cx).root);
        let mut settings = Settings::load();
        // The menus' colors follow the theme just loaded.
        theme::sync_kit(cx);
        crate::editor::set_word_wrap(settings.word_wrap);
        crate::editor::set_minimap(settings.minimap);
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
            cx.subscribe_in(&usages, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&usages, window, |ws, _, ev: &crate::usages_panel::UsagesEvent, window, cx| ws.usages_again(ev, window, cx)),
            cx.subscribe_in(&tree, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&git_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&git_panel.read(cx).refs.clone(), window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&db_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&api_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&notes_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&docker_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&pr_panel, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&cmd, window, |ws, _, ev: &EditorEvent, window, cx| ws.on_cmd_event(ev, window, cx)),
        ];
        let project = repo.read(cx).root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        window.set_window_title(&if root_is_project(&repo.read(cx).root) { format!("{project} — OSKL Code") } else { "OSKL Code".into() });
        let mut ws = Self {
            focus: cx.focus_handle(),
            outline_scroll: UniformListScrollHandle::new(),
            closed_tabs: Vec::new(),
            code_tab: Cell::new(Side::Files),
            outline_at: None,
            git: repo.clone(),
            picked: Vec::new(),
            group_subs: Vec::new(),
            folders: Vec::new(),
            repos: Vec::new(),
            repo_subs: Vec::new(),
            repo,
            tree,
            git_panel,
            db_panel,
            api_panel,
            notes_panel,
            docker_panel,
            pr_panel,
            usages,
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
            output_focus: cx.focus_handle(),
            output_sel: 0,
            cmd,
            cmd_mode: None,
            cmd_items: Vec::new(),
            cmd_sel: 0,
            cmd_nav: false,
            theme_back: None,
            branches: Vec::new(),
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
            font_size: settings.font_size,
            blame_default: settings.blame_default,
            settings,
            window_bounds: Rc::new(Cell::new(Bounds::default())),
            graph_scopes: Vec::new(),
            place: Some(window_place(window, cx)),
            window_handle: window.window_handle(),
            native_bar_task: None,
            update_open: false,
            update_card_at: Default::default(),
            update_task: None,
            sync: ws_sync::Connecting::new(window, cx),
            tool_task: None,
            format_save_task: None,
            watch_task: None,
            _watcher: None,
            live: None,
            live_menu: None,
            _subs: subs,
            diff_rights: Vec::new(),
            compare_rights: Vec::new(),
            merge_results: Vec::new(),
            format_told: HashSet::new(),
            autosave_tasks: Default::default(),
            lint_diags: Default::default(),
            ts_diags: Default::default(),
            data_diags: Default::default(),
            data_tasks: Default::default(),
            lint_tasks: Default::default(),
            tsc_task: None,
            tsc_running: false,
            tsc_again: None,
            has_project,
            panes: vec![Pane { id: 0, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() }],
            layout: Layout::Pane(0),
            spaces: vec![SpaceSlot { name: "Main".into(), color: 0, saved: None, pin: None }],
            space: 0,
            last_space: 0,
            rail_open: false,
            rail_panel_hover: false,
            rail_pill_hover: None,
            overview: false,
            overview_focus: cx.focus_handle(),
            focused_pane: 0,
            prev_pane: 0,
            next_id: 1,
            zoomed: false,
            lights_pad: 0.,
            shell: Default::default(),
            shown: None,
            welcome: None,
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
            views: Default::default(),
            pill_row: Default::default(),
            tab_rows: Default::default(),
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
        ws.extra_subs.push(cx.observe_window_bounds(window, |ws, _, cx| {
            ws.clear_native_bar(cx);
            cx.notify();
        }));
        ws.extra_subs.push(cx.observe_window_activation(window, |ws, _, cx| ws.clear_native_bar(cx)));
        // What had the keyboard left the screen (a view that isn't shown in this space, a closed
        // box): the window takes it, so shortcuts go on working without a click.
        ws.extra_subs.push(cx.on_focus_lost(window, |ws, window, cx| window.focus(&ws.focus, cx)));
        ws.extra_subs.push(cx.observe_pending_input(window, |ws, window, cx| ws.chord_changed(window, cx)));
        register_workspace(cx.entity().downgrade());
        window.focus(&ws.tree.read(cx).focus_target(cx), cx);
        ws
    }

    fn root(&self, cx: &App) -> PathBuf {
        self.repo.read(cx).root.clone()
    }

    fn rel(&self, path: &Path, cx: &App) -> String {
        path.strip_prefix(self.root(cx)).map(crate::system::slashed).unwrap_or_else(|_| path.to_string_lossy().to_string())
    }

    fn git_root(&self, cx: &App) -> PathBuf {
        self.git.read(cx).root.clone()
    }

    /// The project and the folders added to it.
    fn roots(&self, cx: &App) -> Vec<PathBuf> {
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
            if f.read(cx).is_git && !has(&list, &root, cx) {
                list.push(f.clone());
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
        self.push_repos(window, cx);
        let extra: Vec<PathBuf> = self.folders.iter().map(|f| f.read(cx).root.clone()).collect();
        let repos = self.repos.clone();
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
                RepoEvent::Ask(a) => ws.open_ask(a.clone(), window, cx),
                RepoEvent::Undoable(m) => ws.offer_undo(repo.clone(), m.clone(), cx),
                RepoEvent::Error(e) => ws.flash(e.clone(), true, cx),
                RepoEvent::CommitFailed(f) => ws.commit_failed(f.clone(), window, cx),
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

    /// The repositories, picked ones and the one in front to the panels: Source Control (and its
    /// sections in tabs) with a section per picked repository in Changes when there are several.
    fn push_repos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The picked ones still there, and always the one in front (a project starts with one).
        let roots: Vec<PathBuf> = self.repos.iter().map(|r| r.read(cx).root.clone()).collect();
        self.picked.retain(|p| roots.contains(p));
        let front = self.git.read(cx).root.clone();
        if !self.picked.contains(&front) {
            self.picked.push(front);
        }
        let (repos, git, picked) = (self.repos.clone(), self.git.clone(), self.picked_repos(cx));
        let parts: Vec<Entity<GitPanel>> = self.tabs.iter().filter_map(|t| if let TabKind::GitPart(v) = &t.kind { Some(v.clone()) } else { None }).collect();
        let mut subs = Vec::new();
        for host in std::iter::once(self.git_panel.clone()).chain(parts) {
            // Each host its own sections (a view is drawn in one place), kept while picked.
            let old: Vec<Entity<GitPanel>> = host.read(cx).groups().to_vec();
            let groups: Vec<Entity<GitPanel>> = if picked.len() > 1 {
                picked
                    .iter()
                    .map(|r| {
                        let root = r.read(cx).root.clone();
                        old.iter().find(|g| g.read(cx).root(cx) == root).cloned().unwrap_or_else(|| {
                            let r = r.clone();
                            cx.new(|cx| {
                                let mut g = GitPanel::new(r, window, cx);
                                g.set_embedded(cx);
                                // A long list starts folded, to see them all.
                                g.set_group_open(picked.len() <= 3, cx);
                                g
                            })
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            for g in &groups {
                let root = g.read(cx).root(cx);
                // Its files' menus and dialogs.
                subs.push(cx.subscribe_in(&g.read(cx).refs.clone(), window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)));
                // Its actions are its repository's: it comes to the front (Repository, Graph and
                // diffs follow), its place in the list stays.
                subs.push(cx.subscribe_in(g, window, move |ws, _, req: &Request, window, cx| {
                    if !matches!(req, Request::ToggleRepo(_) | Request::MoveRepo { .. }) {
                        ws.set_front(&root, window, cx);
                    }
                    ws.handle_request(req, window, cx);
                }));
            }
            let (repos, git, picked) = (repos.clone(), git.clone(), picked.clone());
            host.update(cx, |p, cx| {
                p.set_repos(repos, git, cx);
                p.set_picked(picked, cx);
                p.set_groups(groups, cx);
            });
        }
        self.group_subs = subs;
        cx.notify();
    }

    /// A picked repository to the front without looking for repositories again.
    fn set_front(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.git.read(cx).root != root
            && let Some(r) = self.repos.iter().find(|r| r.read(cx).root == root).cloned()
        {
            self.git = r;
            self.push_repos(window, cx);
        }
    }

    /// The picked repositories, in the order picked (dragging a section in Changes reorders them).
    fn picked_repos(&self, cx: &App) -> Vec<Entity<Repo>> {
        let mut out: Vec<Entity<Repo>> = self.picked.iter().filter_map(|p| self.repos.iter().find(|r| r.read(cx).root == *p).cloned()).collect();
        if !out.contains(&self.git) {
            out.insert(0, self.git.clone());
        }
        out
    }

    /// The repository picker's checkbox: shown too, or not any more (never the last one; the
    /// one in front taken away, the first left comes to the front).
    fn toggle_repo(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.picked.iter().position(|p| p == root) {
            if self.picked.len() < 2 {
                return;
            }
            self.picked.remove(i);
            if self.git.read(cx).root == root {
                let next = self.picked_repos(cx).into_iter().map(|r| r.read(cx).root.clone()).find(|r| r != root);
                if let Some(next) = next {
                    return self.select_repo(&next, window, cx);
                }
            }
            self.push_repos(window, cx);
        } else {
            self.picked.push(root.to_path_buf());
            self.select_repo(root, window, cx);
        }
    }

    fn select_repo(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.repos.iter().find(|r| r.read(cx).root == root).cloned() {
            self.git = r;
            self.push_repos(window, cx);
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
        let dir = crate::system::canonical(&dir).unwrap_or(dir);
        if !dir.is_dir() || self.roots(cx).contains(&dir) {
            return;
        }
        if let Some(w) = self._watcher.as_mut() {
            w.add(&dir);
        }
        let folder = cx.new(|cx| Repo::at(dir.clone(), cx));
        self.folders.push(folder);
        self.refresh_repos(window, cx);
    }

    fn remove_folder(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.folders.iter().position(|f| f.read(cx).root == dir) else { return };
        self.folders.remove(ix);
        if let Some(w) = self._watcher.as_mut() {
            w.remove(dir);
        }
        self.refresh_repos(window, cx);
    }

    // ------------------------------------------------------------ live server

    /// ⌘N: a new file, not saved anywhere yet ("Untitled-N"). It stays with this folder (in its
    /// session, through quitting) until it's saved somewhere or closed.
    fn new_untitled(&mut self, saved: Option<(usize, &str, usize, usize)>, window: &mut Window, cx: &mut Context<Self>) {
        let n = saved.map(|(n, ..)| n).unwrap_or_else(|| {
            1 + self.tabs.iter().filter_map(|t| match &t.kind {
                TabKind::Editor(e) => e.read(cx).untitled,
                _ => None,
            }).max().unwrap_or(0)
        });
        let font_size = self.font_size;
        let editor = cx.new(|cx| {
            let mut ed = Editor::new(EditorMode::Full, cx);
            ed.font_size = font_size;
            ed.untitled = Some(n);
            if let Some((_, text, row, col)) = saved {
                ed.set_text(text, cx);
                ed.go_to(row, col, cx);
            }
            ed
        });
        let sub = cx.subscribe_in(&editor, window, |ws, editor, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Changed => {
                if let Some(tab) = ws.tabs.iter_mut().find(|t| matches!(&t.kind, TabKind::Editor(e) if e == editor)) {
                    tab.preview = false;
                }
                cx.notify();
            }
            EditorEvent::OpenAt(t) => ws.open_definition(t.clone(), window, cx),
            EditorEvent::FindUsages(pos) => ws.find_usages(editor, *pos, window, cx),
            EditorEvent::Notice(msg) => ws.flash(msg.clone(), false, cx),
            _ => {}
        });
        self.add_tab(TabKind::Editor(editor), sub, false, window, cx);
        cx.notify();
    }

    /// ⌘S on a new file: asks where to save it, then it's that file (its type read from its name).
    /// `then` runs once it's written (closing it, after "Save" when closing).
    fn save_untitled_as(&mut self, editor: Entity<Editor>, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
        let (n, ext) = (editor.read(cx).untitled.unwrap_or(1), editor.read(cx).type_ext());
        let ask = cx.prompt_for_new_path(&self.root(cx), Some(&format!("Untitled-{n}.{ext}")));
        cx.spawn_in(window, async move |ws, cx| {
            let Ok(Ok(Some(path))) = ask.await else { return };
            ws.update_in(cx, move |ws, window, cx| {
                let text = editor.read(cx).buf.text_for_disk();
                if let Err(e) = std::fs::write(&path, text) {
                    return ws.flash(format!("Save failed: {e}"), true, cx);
                }
                let root = ws.repo_for(&path, cx).read(cx).root.clone();
                editor.update(cx, |ed, cx| {
                    ed.untitled = None;
                    ed.load_keeping_text(path.clone(), Some(root), cx);
                });
                ws.flash(format!("Saved {}", ws.rel(&path, cx)), false, cx);
                ws.repo_for(&path, cx).update(cx, |r, cx| r.refresh_status(cx));
                ws.check_file(path, cx);
                if let Some(then) = then {
                    then(ws, window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// ⌥⌘O: the file in front in the app macOS uses for it.
    fn open_in_default_app(&mut self, _: &OpenInDefaultApp, _: &mut Window, cx: &mut Context<Self>) {
        let file = self.active.and_then(|a| self.tabs.get(a)).and_then(|t| match &t.kind {
            TabKind::Editor(e) => e.read(cx).path.clone(),
            TabKind::Preview(v) => Some(v.read(cx).path.clone()),
            TabKind::Diff(d) => Some(d.read(cx).root.join(&d.read(cx).spec.path)),
            _ => None,
        });
        match file {
            Some(p) => self.open_default(p, cx),
            None => self.flash("Open a file first".into(), true, cx),
        }
    }

    fn open_default(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // A web page's app is the browser.
        if !path.is_file() || crate::live_server::is_html(&path) {
            return self.open_in_browser(path, cx);
        }
        let opening = cx.background_executor().spawn({
            let path = path.clone();
            async move { crate::live_server::open_default(&path) }
        });
        cx.spawn(async move |ws, cx| {
            if let Err(e) = opening.await {
                ws.update(cx, |ws, cx| ws.flash(format!("Couldn't open {}: {e}", ui::file_name(&path.to_string_lossy())), true, cx)).ok();
            }
        })
        .detach();
    }

    /// An HTML file in the default browser, from disk (no server).
    fn open_in_browser(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !path.is_file() {
            return self.flash(format!("{} isn't a file", path.display()), true, cx);
        }
        match crate::live_server::open_external(&path.to_string_lossy()) {
            Ok(_) => self.flash(format!("Opened {} in the browser", ui::file_name(&path.to_string_lossy())), false, cx),
            Err(e) => self.flash(format!("Couldn't open the browser: {e}"), true, cx),
        }
    }

    /// Live Server for `target`: an HTML file (served from the workspace folder it's in, so
    /// links up out of its own folder still work; else from its folder) or a folder (its
    /// open HTML file, else index.html, else one to pick). One server at a time: another root
    /// moves it there.
    fn go_live(&mut self, target: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        use crate::live_server::{html_files, is_html};
        let roots = self.roots(cx);
        let (root, entry) = if target.is_file() {
            if !is_html(&target) {
                return self.flash("Live Server serves web pages: pick an HTML file or a folder".into(), true, cx);
            }
            let root = roots.iter().filter(|r| target.starts_with(r)).max_by_key(|r| r.components().count()).cloned().or_else(|| target.parent().map(Path::to_path_buf));
            let Some(root) = root else { return };
            (root, Some(target))
        } else if target.is_dir() {
            let active = self.active_editor().and_then(|e| e.read(cx).path.clone()).filter(|p| is_html(p) && p.starts_with(&target));
            let entry = active.or_else(|| Some(target.join("index.html")).filter(|p| p.is_file()));
            match entry {
                Some(e) => (target, Some(e)),
                None => {
                    let found = html_files(&target, 8);
                    match found.len() {
                        0 => return self.flash(format!("No HTML file in {}: Live Server needs a page to open (an index.html, or any .html)", target.display()), true, cx),
                        1 => (target, found.into_iter().next()),
                        _ => return self.pick_live_entry(target, found, window, cx),
                    }
                }
            }
        } else {
            return self.flash("Open a folder or pick an HTML file for Live Server".into(), true, cx);
        };
        let root = crate::system::canonical(&root).unwrap_or(root);
        // Running already on this root: just open the page.
        if let Some(live) = &self.live
            && live.root == root
        {
            let url = entry.as_deref().and_then(|e| live.url_of(e)).unwrap_or_else(|| live.entry_url());
            let _ = crate::live_server::open_external(&url);
            return self.flash(format!("Live Server: {url}"), false, cx);
        }
        let moved = self.live.take().is_some();
        match crate::live_server::LiveServer::start(root, entry.as_deref()) {
            Ok(live) => {
                let url = live.entry_url();
                let _ = crate::live_server::open_external(&url);
                let root = live.root.display().to_string();
                self.live = Some(live);
                self.flash(format!("{} {url} (serving {root})", if moved { "Live Server moved:" } else { "Live Server on" }), false, cx);
            }
            Err(e) => self.flash(format!("Live Server couldn't start: {e}"), true, cx),
        }
        cx.notify();
    }

    /// Several pages and none to go by: which one opens first.
    fn pick_live_entry(&mut self, root: PathBuf, found: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let names: Vec<String> = found.iter().map(|p| p.strip_prefix(&root).unwrap_or(p).to_string_lossy().into_owned()).collect();
        let files = found.clone();
        let ask = crate::dialog::Ask {
            title: "Which page should Live Server open?".into(),
            detail: format!("{} has no index.html.", root.display()),
            buttons: names,
            danger: false,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |ix, window, cx| {
                let Some(file) = files.get(ix).cloned() else { return };
                let (root, me) = (root.clone(), me.clone());
                // Deferred: the dialog's answer runs inside a workspace update.
                window.defer(cx, move |_, cx| {
                    me.update(cx, |ws, cx| ws.start_live_at(root, file, cx)).ok();
                });
            }),
        };
        self.open_ask(ask, window, cx);
    }

    fn start_live_at(&mut self, root: PathBuf, entry: PathBuf, cx: &mut Context<Self>) {
        self.live = None;
        match crate::live_server::LiveServer::start(root, Some(&entry)) {
            Ok(live) => {
                let url = live.entry_url();
                let _ = crate::live_server::open_external(&url);
                self.live = Some(live);
                self.flash(format!("Live Server on {url}"), false, cx);
            }
            Err(e) => self.flash(format!("Live Server couldn't start: {e}"), true, cx),
        }
    }

    fn stop_live(&mut self, cx: &mut Context<Self>) {
        self.live_menu = None;
        match self.live.take() {
            Some(live) => {
                let port = live.port;
                drop(live);
                self.flash(format!("Live Server stopped (port {port} free again)"), false, cx);
            }
            None => self.flash("Live Server isn't running".into(), true, cx),
        }
    }

    fn open_live(&mut self, cx: &mut Context<Self>) {
        self.live_menu = None;
        match &self.live {
            Some(live) => {
                let _ = crate::live_server::open_external(&live.entry_url());
                cx.notify();
            }
            None => self.flash("Live Server isn't running".into(), true, cx),
        }
    }

    fn copy_live_url(&mut self, cx: &mut Context<Self>) {
        self.live_menu = None;
        match self.live.as_ref().map(|l| l.entry_url()) {
            Some(url) => {
                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                self.flash(format!("Copied {url}"), false, cx);
            }
            None => self.flash("Live Server isn't running".into(), true, cx),
        }
    }

    /// The Live Server menu over the status bar: where it serves, and Open, Copy URL, Stop.
    fn render_live_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, live) = (self.live_menu?, self.live.as_ref()?);
        let row = |id: &'static str, label: &'static str| {
            div().id(id).debug_selector(move || id.into()).flex().items_center().h(px(26.)).px(px(10.)).mx(px(4.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::selected_focused())).child(label)
        };
        let info = |k: &'static str, v: String| div().flex().gap(px(8.)).px(px(12.)).child(div().w(px(44.)).flex_none().text_color(theme::fg_muted()).child(k)).child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(v));
        Some(
            deferred(
                anchored().anchor(Anchor::BottomRight).position(at).snap_to_window().child(
                    div()
                        .id("live-menu")
                        .debug_selector(|| "live-menu".into())
                        .occlude()
                        .w(px(340.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(theme::border_input())
                        .shadow_lg()
                        .text_size(px(12.))
                        .on_mouse_down_out(cx.listener(|ws, _, _, cx| {
                            ws.live_menu = None;
                            cx.notify();
                        }))
                        .child(div().px(px(12.)).pb(px(2.)).flex().items_center().gap(px(6.)).text_color(theme::fg_bright()).font_weight(FontWeight::SEMIBOLD).child(div().size(px(7.)).rounded(px(4.)).bg(theme::git_added())).child("Live Server"))
                        .child(info("URL", live.url()))
                        .child(info("Root", live.root.display().to_string()))
                        .child(info("Opens", live.entry.clone()))
                        .child(div().h(px(1.)).my(px(4.)).bg(theme::border()))
                        .child(row("live-open", "Open in Browser").on_click(cx.listener(|ws, _, _, cx| ws.open_live(cx))))
                        .child(row("live-copy", "Copy URL").on_click(cx.listener(|ws, _, _, cx| ws.copy_live_url(cx))))
                        .child(row("live-stop", "Stop Live Server").text_color(theme::git_deleted()).on_click(cx.listener(|ws, _, _, cx| ws.stop_live(cx)))),
                ),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    fn flash(&mut self, msg: String, err: bool, cx: &mut Context<Self>) {
        let msg = crate::keybindings::text(&msg).into_owned();
        self.message = Some((msg, err));
        self.message_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(if err { 8 } else { 4 })).await;
            this.update(cx, |ws, cx| {
                ws.message = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// A toast with Undo for the last git action (it stays a few seconds; `:undo-git` still works after).
    fn offer_undo(&mut self, repo: Entity<Repo>, msg: String, cx: &mut Context<Self>) {
        self.undo_toast = Some((repo, msg));
        self.undo_toast_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(7)).await;
            this.update(cx, |ws, cx| {
                ws.undo_toast = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Takes back the last git action of the repository the toast is about (else the current one).
    fn undo_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let repo = self.undo_toast.take().map(|t| t.0).unwrap_or_else(|| self.git.clone());
        self.undo_toast_task = None;
        cx.notify();
        let Some((label, ask_first)) = repo.read(cx).undo_state() else {
            return self.flash("Nothing to undo yet: commit, discard or stash something first".into(), false, cx);
        };
        if !ask_first {
            return repo.update(cx, |r, cx| r.undo_last(false, cx));
        }
        self.open_ask(
            crate::dialog::Ask {
                title: format!("Undo \"{label}\"?"),
                detail: "You have uncommitted changes, and undoing replaces the files. They go into a stash first, so nothing is lost.".into(),
                buttons: vec!["Stash and Undo".into()],
                danger: false,
                cancel_default: false,
                cancel_label: None,
                output: None,
                on_answer: std::rc::Rc::new(move |_, _, cx| {
                    repo.update(cx, |r, cx| r.undo_last(true, cx));
                }),
            },
            window,
            cx,
        );
    }

    fn render_undo_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, msg) = self.undo_toast.as_ref()?;
        // Over the Git tab's commit box it would cover Commit: a second commit would take back the first.
        let git_tab = self.panes.iter().filter_map(|p| p.active).filter_map(|id| self.tab_ix(id)).any(|ix| matches!(self.tabs[ix].kind, TabKind::Git(_)));
        Some(
            div()
                .absolute()
                .bottom(px(STATUS_H + if git_tab { 190. } else { 12. }))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .px(px(10.))
                .child(
                    div()
                        .id("undo-toast")
                        .debug_selector(|| "undo-toast".into())
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .max_w_full()
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(theme::border_input())
                        .shadow_lg()
                        .text_color(theme::fg_bright())
                        .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(msg.clone()))
                        .child(
                            div()
                                .id("undo-button")
                                .debug_selector(|| "undo-button".into())
                                .flex_none()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::accent())
                                .cursor_pointer()
                                .child("Undo")
                                .on_click(cx.listener(|ws, _, window, cx| ws.undo_git(window, cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The lines of the output shown.
    fn output(&self) -> &[OutputLine] {
        self.outputs.get(self.output_shown).map(|e| e.lines.as_slice()).unwrap_or(&[])
    }

    fn show_output(&mut self, title: String, text: &str, err: bool, cx: &mut Context<Self>) {
        let mut lines: Vec<OutputLine> = text
            .lines()
            .take(20_000)
            .map(|l| OutputLine { text: l.to_string().into(), loc: util::parse_location(l), err: false })
            .collect();
        // ESLint's default output lists the file once, then "line:col" rows under it.
        let mut current_file: Option<String> = None;
        for line in lines.iter_mut() {
            let t = line.text.to_string();
            if !t.starts_with(' ') && (t.starts_with(crate::system::SEPARATORS) || t.contains('.')) && !t.contains(' ') {
                current_file = Some(t.trim().to_string());
            } else if line.loc.is_none()
                && let Some(file) = &current_file
            {
                let mut parts = t.split_whitespace().next().unwrap_or("").split(':');
                if let (Some(Ok(r)), Some(Ok(c))) = (parts.next().map(str::parse::<usize>), parts.next().map(str::parse::<usize>)) {
                    line.loc = Some((file.clone(), r, c));
                }
            }
            line.err = err && line.loc.is_none() && !t.trim().is_empty();
        }
        if lines.is_empty() {
            lines.push(OutputLine { text: "(no output)".into(), loc: None, err: false });
        }
        // The same command with the same result again replaces it rather than piling up.
        let same = self.outputs.last().is_some_and(|e| e.title == title && e.lines.len() == lines.len() && e.lines.iter().zip(&lines).all(|(a, b)| a.text == b.text));
        if same {
            self.outputs.pop();
        }
        self.outputs.push(OutputEntry { title, lines, err, time: util::now(), force_push: None });
        while self.outputs.len() > OUTPUT_KEEP || (self.outputs.len() > 1 && self.outputs.iter().map(|e| e.lines.len()).sum::<usize>() > OUTPUT_KEEP_LINES) {
            self.outputs.remove(0);
        }
        self.output_shown = self.outputs.len() - 1;
        self.output_visible = true;
        self.shell.problems = false;
        self.output_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.output_sel = 0;
        cx.notify();
    }

    // ------------------------------------------------------------ requests

    fn handle_request(&mut self, req: &Request, window: &mut Window, cx: &mut Context<Self>) {
        match req {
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
            Request::Output { title, text, err } => self.show_output(title.clone(), text, *err, cx),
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
            Request::Api(crate::api_view::ApiRequest::Open(open) | crate::api_view::ApiRequest::Preview(open)) => self.open_api(open.clone(), window, cx),
            Request::Note(ev) => self.note_event(ev.clone(), window, cx),
            Request::OpenContainer(name) => self.open_container(name.clone(), window, cx),
            Request::RunInTerminal(line) => self.open_terminal_view(Some(line.clone()), window, cx),
            Request::Say(t, err) => self.flash(t.clone(), *err, cx),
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
            Request::Compare { base, other } => {
                let base = base.clone().unwrap_or_else(|| self.git.read(cx).branch_label());
                self.open_compare(self.git_root(cx), base, other.clone(), window, cx);
            }
            Request::OpenGitTab(root) => self.open_git_tab(root.clone(), window, cx),
            Request::OpenPr(root, n) => self.open_pr_tab(root.clone(), *n, window, cx),
            Request::NewPr => self.open_new_pr(window, cx),
            Request::CompareBranches => {
                // The branch checked out against the default one (as a pull request would be);
                // both have pickers in the view.
                let root = self.git_root(cx);
                let base = git::gh::default_branch(&root);
                let other = self.git.read(cx).status.branch.clone().unwrap_or_else(|| base.clone());
                self.open_compare(root, base, other, window, cx);
            }
            Request::SplitCommit { root, sha, path, rows, remove } => {
                if let Some(repo) = self.repos.iter().find(|r| r.read(cx).root == *root).cloned() {
                    let (sha, path, rows, remove) = (sha.clone(), path.clone(), rows.clone(), *remove);
                    repo.update(cx, |r, cx| r.run_op_as(Some(git::undo::Kind::Rebase), "Split commit", cx, move |root| git::more::split_commit(root, &sha, &path, rows, remove)));
                }
            }
            Request::CompareIn { root, base, other } => {
                let base = base.clone().unwrap_or_else(|| crate::commit_view::base_for_work(root));
                self.open_compare(root.clone(), base, other.clone(), window, cx);
            }
            Request::OpenMergeEditor(path) => self.open_merge_editor(path.clone(), window, cx),
            Request::FileHistory(path) => {
                let root = self.repo_for(path, cx).read(cx).root.clone();
                if self.git.read(cx).root != root {
                    self.select_repo(&root, window, cx);
                }
                let rel = path.strip_prefix(&root).ok().map(crate::system::slashed);
                self.git_panel.update(cx, |p, cx| p.show_history(rel, cx));
                self.side_visible = true;
                self.show_git(&ShowGit, window, cx);
            }
            Request::OpenFile { path, line, preview } => self.open_file(path.clone(), *line, *preview, window, cx),
            Request::ShowFile(path) => {
                self.keep_focus = true;
                self.open_file(path.clone(), None, true, window, cx);
                self.keep_focus = false;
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
            Request::PreviewRev { rev, path } => self.open_rev_preview(rev.clone(), path.clone(), false, window, cx),
            Request::OpenDiff { spec, preview } => {
                // A file of the commit whose page is in front (clicked under it in the graph):
                // beside the page's files.
                if let Some(crate::request::Back::Commit(sha)) = &spec.back
                    && let Some(TabKind::Commit(c)) = self.active.map(|ix| &self.tabs[ix].kind)
                    && c.read(cx).sha == *sha
                    && c.clone().update(cx, |c, cx| c.show_path(&spec.path, cx))
                {
                    return;
                }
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
                        if let Some(ws) = w.downcast::<Workspace>() {
                            ws.update(cx, |ws, _, cx| ws.set_diffs_inline(on, cx)).ok();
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
                        if let Some(ws) = w.downcast::<Workspace>() {
                            ws.update(cx, |ws, _, cx| ws.set_diffs_changes_only(on, cx)).ok();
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
            Request::OpenDefault(p) => self.open_default(p.clone(), cx),
            Request::CompareFiles(a, b) => self.compare_files(a.clone(), b.clone(), window, cx),
            // A name in the picker's menu: only that one.
            Request::SelectRepo(root) => {
                self.picked = vec![root.clone()];
                self.select_repo(root, window, cx);
            }
            Request::ToggleRepo(root) => self.toggle_repo(root, window, cx),
            // Only a pull request's diff sends it; its tab handles it.
            Request::MarkReviewed { .. } => {}
            Request::MoveRepo { root, before } => {
                if let Some(i) = self.picked.iter().position(|p| p == root) {
                    let moved = self.picked.remove(i);
                    let at = self.picked.iter().position(|p| p == before).unwrap_or(self.picked.len());
                    self.picked.insert(at, moved);
                    self.push_repos(window, cx);
                }
            }
            Request::OpenGitPart(part) => self.open_git_part(*part, None, window, cx),
            Request::FocusRepo(root) => {
                if !self.picked.contains(root) {
                    self.picked.push(root.clone());
                }
                self.select_repo(root, window, cx);
            }
            Request::AddFolder => self.add_folder_prompt(window, cx),
            Request::OpenInBrowser(p) => self.open_in_browser(p.clone(), cx),
            Request::GoLive(p) => self.go_live(p.clone(), window, cx),
            Request::RemoveFolder(dir) => self.remove_folder(dir, window, cx),
            Request::Message(m) => self.flash(m.clone(), false, cx),
            Request::Error(e) => self.flash(e.clone(), true, cx),
        }
    }

    /// A refused commit, as VS Code shows it: a dialog with what the hook (or git) printed,
    /// and Show in Output to keep it, where file:line references open the file.
    fn commit_failed(&mut self, failed: git::CommitFailed, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.entity().downgrade();
        let text = failed.output.clone();
        let (title, detail) = if failed.hook {
            ("A Git hook stopped the commit", "Nothing was committed. Fix what it found, stage the fixes and commit again.")
        } else {
            ("Commit failed", "Nothing was committed.")
        };
        self.open_ask(
            crate::dialog::Ask {
                title: title.into(),
                detail: detail.into(),
                buttons: vec!["Show in Output".into()],
                danger: false,
                cancel_default: true,
                cancel_label: Some("Close"),
                output: Some(if failed.output.is_empty() { "(git printed nothing)".into() } else { failed.output }),
                on_answer: Rc::new(move |_, window, cx| {
                    let text = text.clone();
                    // Deferred: the dialog's answer runs inside a workspace update.
                    let ws = ws.clone();
                    window.defer(cx, move |_, cx| {
                        ws.update(cx, |ws, cx| ws.show_output("git commit".into(), &text, true, cx)).ok();
                    });
                }),
            },
            window,
            cx,
        );
    }

    fn open_ask(&mut self, ask: crate::dialog::Ask, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        let restore = window.focused(cx);
        window.focus(&focus, cx);
        let sel = if ask.cancel_default { ask.buttons.len() } else { 0 };
        self.ask = Some(AskState { ask, sel, focus, restore });
        cx.notify();
    }

    /// Closes the dialog: `Some(i)` runs button i, `None` is Cancel. The keyboard goes back
    /// to where it was.
    pub(crate) fn answer_ask(&mut self, choice: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(st) = self.ask.take() else { return };
        match &st.restore {
            Some(f) => window.focus(f, cx),
            None => self.focus_active(window, cx),
        }
        cx.notify();
        if let Some(ix) = choice.filter(|ix| *ix < st.ask.buttons.len()) {
            (st.ask.on_answer)(ix, window, cx);
        }
    }

    /// Buttons left to right: Cancel, then the actions with the main one last.
    fn ask_order(n: usize) -> Vec<usize> {
        std::iter::once(n).chain((0..n).rev()).collect()
    }

    fn ask_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(st) = &mut self.ask else { return };
        let order = Self::ask_order(st.ask.buttons.len());
        let pos = order.iter().position(|i| *i == st.sel).unwrap_or(0) as isize;
        let next = (pos + by).rem_euclid(order.len() as isize) as usize;
        st.sel = order[next];
        cx.notify();
    }

    fn render_ask(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::dialog::{DialogCancel, DialogConfirm, DialogNext, DialogPrev};
        let st = self.ask.as_ref()?;
        let n = st.ask.buttons.len();
        let danger = theme::c(0xc74e39);
        let buttons = Self::ask_order(n).into_iter().map(|ix| {
            let main = ix == 0;
            let label = if ix == n { st.ask.cancel_label.unwrap_or("Cancel").to_string() } else { st.ask.buttons[ix].clone() };
            let selected = ix == st.sel;
            let selector = format!("dialog-button-{label}");
            div()
                .id(("dialog-button", ix))
                .debug_selector(move || selector)
                .flex()
                .items_center()
                .h(px(26.))
                .px(px(14.))
                .rounded(px(4.))
                .cursor_pointer()
                .text_size(px(12.))
                .border_1()
                .when(main, |d| {
                    let bg = if st.ask.danger { danger } else { theme::accent() };
                    d.bg(bg).border_color(bg).text_color(theme::on(bg)).hover(|s| s.opacity(0.9))
                })
                .when(!main, |d| d.border_color(theme::border_input()).text_color(theme::fg()).hover(|s| s.bg(theme::hover())))
                .when(selected, |d| d.border_color(theme::focus_border()))
                .on_click(cx.listener(move |ws, _, window, cx| ws.answer_ask(Some(ix).filter(|i| *i < n), window, cx)))
                .child(label)
        });
        let detail = st.ask.detail.lines().map(|l| if l.is_empty() { div().h(px(8.)) } else { div().min_w_0().child(crate::keybindings::shown(l.to_string())) });
        let icon_color = if st.ask.danger { danger } else { theme::c(0xe5c07b) };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(theme::ca(0x00000073))
                .flex()
                .justify_center()
                .items_center()
                .child(
                    div()
                        .id("dialog")
                        .debug_selector(|| "dialog-card".into())
                        .track_focus(&st.focus)
                        .key_context("Dialog")
                        .on_action(cx.listener(|ws, _: &DialogConfirm, window, cx| {
                            let sel = ws.ask.as_ref().map(|s| s.sel);
                            ws.answer_ask(sel, window, cx);
                        }))
                        .on_action(cx.listener(|ws, _: &DialogCancel, window, cx| ws.answer_ask(None, window, cx)))
                        .on_action(cx.listener(|ws, _: &DialogNext, _, cx| ws.ask_step(1, cx)))
                        .on_action(cx.listener(|ws, _: &DialogPrev, _, cx| ws.ask_step(-1, cx)))
                        .w(px(if st.ask.output.is_some() { 680. } else { 480. }))
                        .max_w(relative(0.9))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .p(px(18.))
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(theme::border_input())
                        .rounded(px(8.))
                        .shadow_lg()
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(10.))
                                .child(ui::small_icon("warning", icon_color).size(px(18.)).flex_none())
                                // min_w_0: a long title wraps inside the card instead of running out of it.
                                .child(div().debug_selector(|| "dialog-title".into()).flex_1().min_w_0().text_size(px(13.)).line_height(relative(1.4)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(st.ask.title.clone())),
                        )
                        .child(div().pl(px(28.)).min_w_0().flex().flex_col().text_size(px(12.)).line_height(relative(1.45)).text_color(theme::fg_dim()).children(detail))
                        .when_some(st.ask.output.clone(), |d, out| {
                            let text = out.clone();
                            d.child(
                                div()
                                    .relative()
                                    .ml(px(28.))
                                    .child(
                                div()
                                    .id("dialog-output")
                                    .debug_selector(|| "dialog-output".into())
                                    .max_h(px(320.))
                                    .pr(px(30.))
                                    .overflow_y_scroll()
                                    .p(px(8.))
                                    .rounded(px(4.))
                                    .bg(theme::bg_card())
                                    .border_1()
                                    .border_color(theme::border_input())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(11.5))
                                    .line_height(relative(1.45))
                                    .text_color(theme::fg())
                                    .children(out.lines().take(2000).map(|l| div().min_w_0().min_h(px(16.)).child(l.to_string())).collect::<Vec<_>>()),
                                    )
                                    // Copies all of it, and the dialog stays.
                                    .child(
                                        ui::icon_button("dialog-copy", "copy")
                                            .debug_selector(|| "dialog-copy".into())
                                            .tooltip(ui::tooltip("Copy the output"))
                                            .absolute()
                                            .top(px(4.))
                                            .right(px(4.))
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                                ws.flash("Copied".into(), false, cx);
                                            })),
                                    ),
                            )
                        })
                        .child(div().flex().flex_wrap().justify_end().gap(px(8.)).pt(px(4.)).children(buttons)),
                )
                .into_any_element(),
        )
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

    fn pane(&self, id: usize) -> Option<&Pane> {
        self.panes.iter().find(|p| p.id == id)
    }

    fn pane_mut(&mut self, id: usize) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| p.id == id)
    }

    fn tab_ix(&self, id: usize) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn pane_of_tab(&self, tab_id: usize) -> Option<usize> {
        self.panes.iter().find(|p| p.items.contains(&tab_id)).map(|p| p.id)
    }

    /// `active` mirrors the focused pane's visible item (index into `tabs`).
    fn sync_active(&mut self) {
        self.active = self.pane(self.focused_pane).and_then(|p| p.active).and_then(|id| self.tab_ix(id));
    }

    fn set_focused_pane(&mut self, id: usize) {
        if self.focused_pane != id {
            self.prev_pane = self.focused_pane;
            self.focused_pane = id;
        }
        self.sync_active();
    }

    fn add_tab(&mut self, kind: TabKind, sub: Subscription, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        if self.pane(self.focused_pane).is_none() {
            self.focused_pane = self.panes[0].id;
        }
        // A preview item in this pane is replaced instead of piling up.
        let old_preview = if preview {
            self.pane(self.focused_pane)
                .and_then(|p| p.items.iter().copied().find(|t| self.tab_ix(*t).is_some_and(|ix| self.tabs[ix].preview)))
        } else {
            None
        };
        let fp = self.focused_pane;
        let prev_nav = self.pane(fp).and_then(|p| p.active).map(|t| self.nav_of(t, cx));
        self.tabs.push(Tab { id, kind, preview, _sub: sub });
        if let Some(pane) = self.pane_mut(fp) {
            let pos = pane.active.and_then(|a| pane.items.iter().position(|x| *x == a)).map(|p| p + 1).unwrap_or(pane.items.len());
            pane.items.insert(pos, id);
            if let Some(prev) = prev_nav {
                pane.back.push(prev);
                pane.fwd.clear();
            }
            pane.active = Some(id);
        }
        if let Some(old) = old_preview {
            self.drop_tab(old);
        }
        self.sync_active();
        if let Some(ix) = self.active {
            self.activate(ix, window, cx);
        }
    }

    /// Removes a tab everywhere (no dirty check).
    fn drop_tab(&mut self, id: usize) {
        let stored = self.spaces.iter_mut().filter_map(|s| s.saved.as_mut()).flat_map(|st| st.panes.iter_mut());
        for pane in self.panes.iter_mut().chain(stored) {
            pane.back.retain(|n| n.tab != id);
            pane.fwd.retain(|n| n.tab != id);
            if let Some(pos) = pane.items.iter().position(|x| *x == id) {
                pane.items.remove(pos);
                if pane.active == Some(id) {
                    pane.active = pane.items.get(pos.min(pane.items.len().saturating_sub(1))).copied();
                }
            }
        }
        if let Some(ix) = self.tab_ix(id) {
            let removed = self.tabs.remove(ix);
            if let TabKind::DiffEdit(d) = &removed.kind {
                self.diff_rights.retain(|(v, _)| v != d);
            }
            if let TabKind::Commit(c) = &removed.kind {
                self.compare_rights.retain(|(v, _)| v != c);
            }
            if let TabKind::Merge(m) = &removed.kind {
                self.merge_results.retain(|(v, _)| v != m);
            }
        }
        self.sync_active();
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.tabs.get(ix).map(|t| t.id) else { return };
        match self.pane_of_tab(id) {
            Some(p) => {
                self.set_focused_pane(p);
                let navigating = self.navigating;
                let prev_nav = self.pane(p).and_then(|p| p.active).filter(|prev| *prev != id && !navigating).map(|t| self.nav_of(t, cx));
                if let Some(pane) = self.pane_mut(p) {
                    if let Some(prev) = prev_nav {
                        pane.back.push(prev);
                        pane.fwd.clear();
                    }
                    pane.active = Some(id);
                }
            }
            None => {
                // It's in another space: go there (a file is open in one place only); a pinned
                // space takes it instead of sending you away.
                if self.pin().is_some() && self.stored_space_of_tab(id).is_some() {
                    self.bring_tab(id);
                    return self.activate(ix, window, cx);
                }
                if let Some(sp) = self.stored_space_of_tab(id) {
                    self.switch_space(sp, window, cx);
                    return self.activate(ix, window, cx);
                }
                let fp = self.focused_pane;
                if let Some(pane) = self.pane_mut(fp) {
                    pane.items.push(id);
                    pane.active = Some(id);
                }
            }
        }
        self.sync_active();
        if !self.keep_focus {
            self.focus_active(window, cx);
        }
        if let TabKind::Editor(e) = &self.tabs[ix].kind
            && let Some(path) = e.read(cx).path.clone()
        {
            self.tree.update(cx, |t, cx| t.reveal(&path, cx));
        }
        cx.notify();
    }

    // ------------------------------------------------------------ spaces

    /// The space (not the current one) a tab is in.
    fn stored_space_of_tab(&self, tab: usize) -> Option<usize> {
        self.spaces.iter().position(|s| s.saved.as_ref().is_some_and(|st| st.panes.iter().any(|p| p.items.contains(&tab))))
    }

    fn take_space_state(&mut self) -> SpaceState {
        SpaceState {
            panes: std::mem::take(&mut self.panes),
            layout: std::mem::replace(&mut self.layout, Layout::Pane(0)),
            focused_pane: self.focused_pane,
            prev_pane: self.prev_pane,
            zoomed: self.zoomed,
            side: self.side,
            side_visible: self.side_visible,
        }
    }

    fn put_space_state(&mut self, st: SpaceState) {
        self.panes = st.panes;
        self.layout = st.layout;
        self.focused_pane = st.focused_pane;
        self.prev_pane = st.prev_pane;
        self.zoomed = st.zoomed;
        self.side = st.side;
        self.side_visible = st.side_visible;
    }

    /// Shows space `i`: its splits and tabs, and the sidebar section it had.
    fn switch_space(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.spaces.len() || i == self.space {
            return;
        }
        let cur = self.take_space_state();
        self.spaces[self.space].saved = Some(cur);
        let Some(next) = self.spaces[i].saved.take() else { return };
        self.put_space_state(next);
        self.last_space = self.space;
        self.space = i;
        self.drop_hint = None;
        self.find_on = None;
        self.overview = false;
        self.sync_active();
        self.focus_active(window, cx);
        if self.active.is_none() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// A new, empty space, shown (its sidebar as this one's).
    fn new_space(&mut self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> usize {
        if self.spaces.len() >= MAX_SPACES {
            self.flash(format!("{MAX_SPACES} spaces at most (⌃1–9)"), true, cx);
            return self.space;
        }
        let id = self.next_id;
        self.next_id += 1;
        let n = self.spaces.len();
        let st = SpaceState {
            panes: vec![Pane { id, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() }],
            layout: Layout::Pane(id),
            focused_pane: id,
            prev_pane: id,
            zoomed: false,
            side: self.side,
            side_visible: self.side_visible,
        };
        // The first color not in use (they repeat past seven).
        let color = (0..SPACE_COLORS.len()).find(|c| !self.spaces.iter().any(|s| s.color == *c)).unwrap_or(n % SPACE_COLORS.len());
        self.spaces.push(SpaceSlot { name: name.unwrap_or_else(|| format!("Space {}", n + 1)), color, saved: Some(st), pin: None });
        self.switch_space(n, window, cx);
        n
    }

    /// Moves the shown tab to space `i` (a new one past the last), and goes there.
    fn move_tab_to_space(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.active else { return self.flash("No tab to move".into(), true, cx) };
        let tid = self.tabs[a].id;
        if i == self.space {
            return;
        }
        if i >= self.spaces.len() && self.spaces.len() >= MAX_SPACES {
            return self.flash(format!("{MAX_SPACES} spaces at most (⌃1–9)"), true, cx);
        }
        let from = self.space;
        let target = if i >= self.spaces.len() { self.new_space(None, window, cx) } else { i };
        // Out of where it was (now stored, if a new space was just made and shown)…
        let stored = self.spaces.iter_mut().filter_map(|s| s.saved.as_mut()).flat_map(|st| st.panes.iter_mut());
        for pane in self.panes.iter_mut().chain(stored) {
            if let Some(pos) = pane.items.iter().position(|x| *x == tid) {
                pane.items.remove(pos);
                pane.back.retain(|n| n.tab != tid);
                pane.fwd.retain(|n| n.tab != tid);
                if pane.active == Some(tid) {
                    pane.active = pane.items.get(pos.min(pane.items.len().saturating_sub(1))).copied();
                }
            }
        }
        let _ = from;
        // …into the target's focused split.
        if target == self.space {
            let fp = self.focused_pane;
            if let Some(p) = self.pane_mut(fp) {
                p.items.push(tid);
                p.active = Some(tid);
            }
            self.sync_active();
            self.focus_active(window, cx);
        } else {
            if let Some(st) = self.spaces[target].saved.as_mut() {
                let fp = st.focused_pane;
                if let Some(p) = st.panes.iter_mut().find(|p| p.id == fp) {
                    p.items.push(tid);
                    p.active = Some(tid);
                }
            }
            self.switch_space(target, window, cx);
        }
        let name = self.spaces[self.space].name.clone();
        self.flash(format!("Moved to {name}"), false, cx);
        cx.notify();
    }

    /// Asks first, in the dialog: close space `i`? Its tabs aren't closed, they move.
    fn ask_close_space(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.spaces.len() < 2 {
            return self.flash("This is the only space".into(), true, cx);
        }
        let Some(name) = self.spaces.get(i).map(|s| s.name.clone()) else { return };
        let ws = cx.entity().downgrade();
        self.open_ask(
            crate::dialog::Ask {
                title: format!("Close the space “{name}”?"),
                detail: "Its tabs stay open: they move to another space.".into(),
                buttons: vec!["Close Space".into()],
                danger: false,
                cancel_default: false,
                cancel_label: None,
                output: None,
                on_answer: Rc::new(move |_, window, cx| {
                    let ws = ws.clone();
                    // Deferred: the dialog's answer runs inside a workspace update.
                    window.defer(cx, move |window, cx| {
                        ws.update(cx, |ws, cx| ws.close_space_at(i, window, cx)).ok();
                    });
                }),
            },
            window,
            cx,
        );
    }

    /// Closes space `i` (going back where you were if it wasn't the shown one); its tabs go to
    /// the space shown before it.
    fn close_space_at(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.spaces.len() {
            return;
        }
        let back = self.space;
        if i != back {
            self.switch_space(i, window, cx);
            self.last_space = back;
        }
        self.close_space(window, cx);
    }

    fn close_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.spaces.len() < 2 {
            return self.flash("This is the only space".into(), true, cx);
        }
        let closing = self.space;
        let to = if self.last_space != closing && self.last_space < self.spaces.len() { self.last_space } else if closing > 0 { closing - 1 } else { 1 };
        // Its tabs go to a space that isn't pinned, if there's one.
        let free = |i: &usize| *i != closing && self.spaces[*i].pin.is_none();
        let to = if free(&to) { to } else { (0..self.spaces.len()).find(free).unwrap_or(to) };
        let tabs: Vec<usize> = self.panes.iter().flat_map(|p| p.items.iter().copied()).collect();
        self.switch_space(to, window, cx);
        self.spaces.remove(closing);
        if self.space > closing {
            self.space -= 1;
        }
        self.last_space = self.space;
        let fp = self.focused_pane;
        if let Some(p) = self.pane_mut(fp) {
            for t in tabs {
                if !p.items.contains(&t) {
                    p.items.push(t);
                }
            }
        }
        self.sync_active();
        cx.notify();
    }

    fn rename_space(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if !name.is_empty() {
            self.spaces[self.space].name = name.to_string();
        }
        cx.notify();
    }

    fn cycle_space(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.spaces.len() as isize;
        if n < 2 {
            return;
        }
        let i = (self.space as isize + step).rem_euclid(n) as usize;
        self.switch_space(i, window, cx);
    }

    /// ⌃N: that space (making one if it's the next number).
    fn go_space(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i < self.spaces.len() {
            self.switch_space(i, window, cx);
        } else if i == self.spaces.len() {
            self.new_space(None, window, cx);
        }
    }

    /// What a space's split shows (its tab's title), for the rail and the overview.
    fn space_panes(&self, i: usize, cx: &App) -> (Vec<String>, usize) {
        let (panes, n_tabs): (Vec<&Pane>, usize) = if i == self.space {
            (self.panes.iter().collect(), self.panes.iter().map(|p| p.items.len()).sum())
        } else {
            let st = self.spaces[i].saved.as_ref();
            (st.map(|st| st.panes.iter().collect()).unwrap_or_default(), st.map(|st| st.panes.iter().map(|p| p.items.len()).sum()).unwrap_or(0))
        };
        let titles = panes.iter().map(|p| p.active.and_then(|t| self.tab_ix(t)).map(|ix| self.tab_title(&self.tabs[ix], cx).0).unwrap_or_default()).collect();
        (titles, n_tabs)
    }

    // ------------------------------------------------------------ session

    pub fn has_project(&self) -> bool {
        self.has_project
    }

    /// A space's splits and their files and terminals, as saved.
    fn layout_snapshot(&self, layout: &Layout, panes: &[Pane], focused: usize, cx: &App) -> (crate::session::LayoutState, Vec<crate::session::PaneState>, usize) {
        use crate::session::{ItemState, LayoutState, PaneState};
        let mut order = Vec::new();
        layout.panes(&mut order);
        let pane_states: Vec<PaneState> = order
            .iter()
            .map(|pid| {
                let Some(pane) = panes.iter().find(|p| p.id == *pid) else { return PaneState::default() };
                let mut items = Vec::new();
                let mut active = None;
                for tid in &pane.items {
                    let Some(ix) = self.tab_ix(*tid) else { continue };
                    let item = match &self.tabs[ix].kind {
                        TabKind::Editor(e) => {
                            let e = e.read(cx);
                            let (row, col) = e.cursor_rc();
                            match (e.path.clone(), e.untitled) {
                                (Some(path), _) => Some(ItemState::File { path, row, col }),
                                (None, Some(n)) => Some(ItemState::Untitled { n, text: e.buf.text(), row, col }),
                                (None, None) => None,
                            }
                        }
                        TabKind::Terminal(t) => Some(ItemState::Terminal { cwd: t.read(cx).cwd.clone() }),
                        TabKind::Db(v) => v.read(cx).session_state(cx).map(|(open, text)| ItemState::Db { open, text }),
                        TabKind::Note(v) => Some(ItemState::Note { path: v.read(cx).path.clone() }),
                        TabKind::Container(v) => Some(ItemState::Container { name: v.read(cx).name.clone() }),
                        TabKind::Api(v) => v.read(cx).session_state(cx).map(|(open, draft)| ItemState::Api { open, draft: draft.map(Box::new) }),
                        _ => None,
                    };
                    if let Some(item) = item {
                        if pane.active == Some(*tid) {
                            active = Some(items.len());
                        }
                        items.push(item);
                    }
                }
                PaneState { items, active }
            })
            .collect();
        fn convert(l: &Layout, order: &[usize]) -> LayoutState {
            match l {
                Layout::Pane(id) => LayoutState::Pane(order.iter().position(|p| p == id).unwrap_or(0)),
                Layout::Split { vertical, ratio, a, b } => LayoutState::Split { vertical: *vertical, ratio: *ratio, a: Box::new(convert(a, order)), b: Box::new(convert(b, order)) },
            }
        }
        (convert(layout, &order), pane_states, order.iter().position(|p| *p == focused).unwrap_or(0))
    }

    /// Space `i`'s state: the workspace's own fields for the shown one.
    fn space_parts(&self, i: usize) -> (&Layout, &[Pane], usize, Side, bool) {
        match self.spaces.get(i).and_then(|s| s.saved.as_ref()) {
            Some(st) if i != self.space => (&st.layout, st.panes.as_slice(), st.focused_pane, st.side, st.side_visible),
            _ => (&self.layout, self.panes.as_slice(), self.focused_pane, self.side, self.side_visible),
        }
    }

    fn snapshot(&self, cx: &App) -> crate::session::Session {
        use crate::session::Session;
        let (l0, p0, f0, s0, v0) = self.space_parts(0);
        let (layout, panes, focused) = self.layout_snapshot(l0, p0, f0, cx);
        let spaces = (1..self.spaces.len())
            .map(|i| {
                let (l, p, f, side, vis) = self.space_parts(i);
                let (layout, panes, focused) = self.layout_snapshot(l, p, f, cx);
                crate::session::SpaceSession { name: self.spaces[i].name.clone(), color: self.spaces[i].color, layout, panes, focused, side: side_name(side).into(), side_visible: vis, pin: self.spaces[i].pin.map(|p| p.id().into()) }
            })
            .collect();
        Session {
            layout,
            panes,
            focused,
            side: side_name(s0).into(),
            side_visible: v0,
            spaces,
            space: self.space,
            first_space_name: Some(self.spaces[0].name.clone()),
            first_space_pin: self.spaces[0].pin.map(|p| p.id().into()),
            window_color: self.shell.color,
            closed: self.closed_tabs.clone(),
            picked: self.picked.clone(),
            front: Some(self.git.read(cx).root.clone()),
            side_w: self.side_w,
            folders: self.folders.iter().map(|f| f.read(cx).root.clone()).collect(),
            window: self.place.clone(),
            graph: self
                .repos
                .iter()
                .chain(std::iter::once(&self.repo))
                .map(|r| r.read(cx))
                .filter(|r| r.graph_all || !r.graph_only.is_empty())
                .map(|r| crate::session::GraphScope { root: r.root.clone(), all: r.graph_all, only: r.graph_only.clone() })
                .chain(self.graph_scopes.iter().cloned())
                .fold(Vec::new(), |mut v: Vec<crate::session::GraphScope>, s| {
                    if !v.iter().any(|x| x.root == s.root) {
                        v.push(s);
                    }
                    v
                }),
        }
    }

    pub fn save_session(&mut self, cx: &mut Context<Self>) {
        if !self.has_project {
            return;
        }
        let snap = self.snapshot(cx);
        let text = serde_json::to_string(&snap).unwrap_or_default();
        if text != self.session_saved {
            crate::session::save(&self.root(cx), &snap);
            self.session_saved = text;
        }
    }

    /// Rebuilds the saved layout: splits, files (cursor positions) and terminals.
    pub fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_project {
            return;
        }
        let Some(saved) = crate::session::load(&self.root(cx)) else { return };
        self.shell.color = saved.window_color;
        self.closed_tabs = saved.closed.iter().rev().take(30).rev().cloned().collect();
        // The repositories picked, in their order, the one in front as before.
        if let Some(front) = saved.front.as_ref().and_then(|p| self.repos.iter().find(|r| r.read(cx).root == *p)).cloned() {
            self.git = front;
            self.picked = saved.picked.clone();
            self.push_repos(window, cx);
        }
        self.graph_scopes = saved.graph.clone();
        self.apply_graph_scopes(cx);
        for dir in saved.folders.iter().filter(|d| d.is_dir()) {
            self.add_folder(dir.clone(), window, cx);
        }
        if saved.panes.is_empty() {
            return;
        }
        self.restore_layout(&saved.layout, &saved.panes, saved.focused, window, cx);
        self.side = side_of(&saved.side);
        self.side_visible = saved.side_visible;
        if let Some(n) = saved.first_space_name.clone() {
            self.spaces[0].name = n;
        }
        self.spaces[0].pin = saved.first_space_pin.as_deref().and_then(ws_pins::Pin::from_id);
        // The other spaces, each rebuilt the same way, then the one that was shown.
        for sp in saved.spaces.iter().take(MAX_SPACES - 1) {
            let i = self.new_space(Some(sp.name.clone()), window, cx);
            self.spaces[i].color = sp.color;
            if !sp.panes.is_empty() {
                self.restore_layout(&sp.layout, &sp.panes, sp.focused, window, cx);
            }
            self.side = side_of(&sp.side);
            self.side_visible = sp.side_visible;
            self.spaces[i].pin = sp.pin.as_deref().and_then(ws_pins::Pin::from_id);
        }
        if self.spaces.len() > 1 {
            let target = saved.space.min(self.spaces.len() - 1);
            if target == self.space {
                self.last_space = 0;
            } else {
                self.switch_space(target, window, cx);
            }
        }
        self.side_w = saved.side_w;
        self.sync_active();
        self.focus_active(window, cx);
        self.session_saved = serde_json::to_string(&self.snapshot(cx)).unwrap_or_default();
        cx.notify();
    }


    /// Rebuilds a saved layout into the shown space (which has one empty pane): splits,
    /// files (cursor positions) and terminals.
    fn restore_layout(&mut self, layout: &crate::session::LayoutState, panes: &[crate::session::PaneState], focused: usize, window: &mut Window, cx: &mut Context<Self>) {
        use crate::session::{ItemState, LayoutState};
        // Fresh pane ids for every saved pane (the first reuses the existing one).
        let first = self.panes[0].id;
        let mut ids = vec![first];
        for _ in 1..panes.len() {
            let id = self.next_id;
            self.next_id += 1;
            self.panes.push(Pane { id, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() });
            ids.push(id);
        }
        fn convert(l: &LayoutState, ids: &[usize]) -> Layout {
            match l {
                LayoutState::Pane(i) => Layout::Pane(ids.get(*i).copied().unwrap_or(ids[0])),
                LayoutState::Split { vertical, ratio, a, b } => Layout::Split { vertical: *vertical, ratio: *ratio, a: Box::new(convert(a, ids)), b: Box::new(convert(b, ids)) },
            }
        }
        self.layout = convert(layout, &ids);
        let mut shown = Vec::new();
        for (pi, pane) in panes.iter().enumerate() {
            self.focused_pane = ids[pi];
            let mut opened = Vec::new();
            for item in &pane.items {
                match item {
                    // (A database an older version had open as text isn't opened again.)
                    ItemState::File { path, row, col } if path.is_file() && !crate::db::is_sqlite_file(path) => {
                        self.open_file(path.clone(), None, false, window, cx);
                        if let Some(ed) = self.active_editor() {
                            let (row, col) = (*row, *col);
                            ed.update(cx, |ed, cx| ed.go_to(row, col, cx));
                        }
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    // Chats were taken out: an older save's chat isn't opened.
                    ItemState::Agent { .. } => {}
                    ItemState::Untitled { n, text, row, col } => {
                        self.new_untitled(Some((*n, text.as_str(), *row, *col)), window, cx);
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Terminal { cwd } => {
                        let cwd = if cwd.is_dir() { cwd.clone() } else { self.root(cx) };
                        self.open_terminal_in(cwd, None, window, cx);
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Db { open, text } => {
                        self.open_db(open.clone(), false, window, cx);
                        if let (Some(text), Some(TabKind::Db(v))) = (text, self.active.map(|a| &self.tabs[a].kind)) {
                            v.clone().update(cx, |v, cx| v.set_query(text, cx));
                        }
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Container { name } => {
                        self.open_container(name.clone(), window, cx);
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Note { path } if path.is_file() => {
                        self.open_note(path.clone(), window, cx);
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Api { open, draft } => {
                        self.open_api(open.clone(), window, cx);
                        if let (Some(draft), Some(TabKind::Api(v))) = (draft, self.active.map(|a| &self.tabs[a].kind)) {
                            v.clone().update(cx, |v, cx| v.restore_draft((**draft).clone(), cx));
                        }
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    _ => opened.push(None),
                }
            }
            shown.push(pane.active.and_then(|a| opened.get(a).copied().flatten()));
        }
        // Show the item each split had in front, then focus the split you were in.
        for (pi, tid) in shown.into_iter().enumerate() {
            if let Some(tid) = tid
                && let Some(pane) = self.pane_mut(ids[pi])
            {
                pane.active = Some(tid);
                pane.back.clear();
            }
        }
        self.focused_pane = ids.get(focused).copied().unwrap_or(first);
    }

    // ------------------------------------------------------------ panes

    fn can_split(&self, pane: usize) -> bool {
        self.layout.depth(pane).is_some_and(|d| d < MAX_SPLIT_DEPTH)
    }

    fn split_limit_message(&mut self, cx: &mut Context<Self>) {
        self.flash("This split is already at the smallest size (1/8 of the window) — split a bigger one, or close/merge splits".into(), true, cx);
    }

    /// A new empty pane beside the focused one, focused; None at the split limit.
    fn split_pane(&mut self, vertical: bool) -> Option<usize> {
        if !self.can_split(self.focused_pane) {
            return None;
        }
        let new = self.next_id;
        self.next_id += 1;
        self.panes.push(Pane { id: new, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() });
        let fp = self.focused_pane;
        let node = Layout::Split { vertical, ratio: 0.5, a: Box::new(Layout::Pane(fp)), b: Box::new(Layout::Pane(new)) };
        if !self.layout.replace_pane(fp, node.clone()) {
            self.layout = node;
        }
        self.zoomed = false;
        self.set_focused_pane(new);
        Some(new)
    }

    fn split(&mut self, vertical: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.split_pane(vertical).is_none() {
            return self.split_limit_message(cx);
        }
        window.focus(&self.focus, cx);
        // A new pane asks what to show, like a fresh terminal split.
        self.open_cmd(CmdMode::Files, "", window, cx);
        self.flash("New pane — pick a file (Esc for an empty pane, ⌘T for a terminal)".into(), false, cx);
        cx.notify();
    }

    fn close_pane(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(items) = self.pane(id).map(|p| p.items.clone()) else { return };
        let dirty = items.iter().any(|t| self.tab_ix(*t).is_some_and(|ix| self.tab_dirty(ix, cx)));
        if dirty {
            return self.flash("This pane has unsaved files — save them first (:w) or close them with :q!".into(), true, cx);
        }
        for t in items {
            if let Some(TabKind::Db(v)) = self.tab_ix(t).map(|ix| &self.tabs[ix].kind) {
                v.read(cx).keep_query(cx);
            }
            self.drop_tab(t);
        }
        if self.panes.len() > 1 {
            self.layout.remove_pane(id);
            self.panes.retain(|p| p.id != id);
            let mut ids = Vec::new();
            self.layout.panes(&mut ids);
            let next = if ids.contains(&self.prev_pane) { self.prev_pane } else { ids[0] };
            self.focused_pane = next;
        }
        self.zoomed = false;
        self.sync_active();
        self.focus_active(window, cx);
        cx.notify();
    }

    fn tab_dirty(&self, ix: usize, cx: &App) -> bool {
        match &self.tabs[ix].kind {
            TabKind::Editor(e) if e.read(cx).untitled.is_some() => !e.read(cx).buf.text().is_empty(),
            TabKind::Editor(e) => e.read(cx).buf.is_dirty(),
            TabKind::DiffEdit(d) => d.read(cx).right.read(cx).buf.is_dirty(),
            TabKind::Commit(c) => c.read(cx).is_dirty(cx),
            TabKind::Merge(m) => m.read(cx).result.read(cx).buf.is_dirty(),
            TabKind::Api(v) => v.read(cx).is_dirty(),
            TabKind::Db(v) => v.read(cx).has_changes(),
            _ => false,
        }
    }

    /// The nearest pane in a direction from the focused one, among those lined up with it.
    fn neighbor(&self, dx: i32, dy: i32) -> Option<usize> {
        let bounds = self.pane_bounds.borrow().clone();
        let cur = bounds.get(&self.focused_pane)?;
        let c = cur.center();
        let mut best: Option<(f32, usize)> = None;
        for (id, b) in &bounds {
            if *id == self.focused_pane || self.pane(*id).is_none() {
                continue;
            }
            let o = b.center();
            let (ddx, ddy) = ((o.x - c.x) / gpui::px(1.), (o.y - c.y) / gpui::px(1.));
            let ok = (dx > 0 && ddx > 1.) || (dx < 0 && ddx < -1.) || (dy > 0 && ddy > 1.) || (dy < 0 && ddy < -1.);
            // Only splits that line up with this one (share some height for ←→, width for ↑↓):
            // a split that's only diagonal is reached by wrapping instead.
            let f = |p: Pixels| p / gpui::px(1.);
            let overlap = if dx != 0 {
                f(cur.bottom()).min(f(b.bottom())) - f(cur.top()).max(f(b.top()))
            } else {
                f(cur.right()).min(f(b.right())) - f(cur.left()).max(f(b.left()))
            };
            if !ok || overlap <= 8. {
                continue;
            }
            let along = if dx != 0 { ddx.abs() } else { ddy.abs() };
            let across = if dx != 0 { ddy.abs() } else { ddx.abs() };
            let score = along + across * 2.;
            if best.is_none_or(|(s, _)| score < s) {
                best = Some((score, *id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// The split directly on one side of the focused one: it starts at that edge and overlaps it
    /// across (so a split that's only diagonal, like bottom-left of a full-height right split, isn't).
    fn adjacent(&self, dx: i32, dy: i32) -> Option<usize> {
        let bounds = self.pane_bounds.borrow().clone();
        let cur = *bounds.get(&self.focused_pane)?;
        let f = |p: Pixels| p / gpui::px(1.);
        let mut best: Option<(f32, usize)> = None;
        for (id, b) in &bounds {
            if *id == self.focused_pane || self.pane(*id).is_none() {
                continue;
            }
            // Gap between the two edges (splits have a few pixels of padding/divider between them).
            let gap = match (dx, dy) {
                (1, _) => f(b.left()) - f(cur.right()),
                (-1, _) => f(cur.left()) - f(b.right()),
                (_, 1) => f(b.top()) - f(cur.bottom()),
                _ => f(cur.top()) - f(b.bottom()),
            };
            if !(-2. ..=12.).contains(&gap) {
                continue;
            }
            let overlap = if dx != 0 {
                f(cur.bottom()).min(f(b.bottom())) - f(cur.top()).max(f(b.top()))
            } else {
                f(cur.right()).min(f(b.right())) - f(cur.left()).max(f(b.left()))
            };
            if overlap <= 8. {
                continue;
            }
            if best.is_none_or(|(o, _)| overlap > o) {
                best = Some((overlap, *id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// Past an edge, like reading text: → goes to the leftmost split of the next row, ← to the
    /// rightmost of the row above, ↓ to the top of the next column, ↑ to the bottom of the one
    /// before; past the last row/column it starts over. Rows and columns are found by probing just
    /// past the focused split's edge, so splits of different sizes work the same way.
    fn wrap_target(&self, dx: i32, dy: i32) -> Option<usize> {
        let bounds = self.pane_bounds.borrow().clone();
        let cur = *bounds.get(&self.focused_pane)?;
        let f = |p: Pixels| p / gpui::px(1.);
        let panes: Vec<(usize, Bounds<Pixels>)> = bounds.into_iter().filter(|(id, _)| self.pane(*id).is_some()).collect();
        if panes.len() < 2 {
            return None;
        }
        let (min_top, max_bottom) = panes.iter().fold((f32::MAX, f32::MIN), |(a, b), (_, r)| (a.min(f(r.top())), b.max(f(r.bottom()))));
        let (min_left, max_right) = panes.iter().fold((f32::MAX, f32::MIN), |(a, b), (_, r)| (a.min(f(r.left())), b.max(f(r.right()))));
        // The nearest edge of another split past the focused one's edge (gaps between splits
        // are skipped this way).
        let next_edge = |edge: f32, of: fn(&Bounds<Pixels>) -> Pixels, forward: bool| -> Option<f32> {
            let es = panes.iter().map(|(_, r)| f(of(r)));
            if forward { es.filter(|e| *e >= edge - 2.).reduce(f32::min) } else { es.filter(|e| *e <= edge + 2.).reduce(f32::max) }
        };
        // The panes covering a horizontal line at y (or a vertical line at x).
        let at_y = |y: f32| panes.iter().filter(move |(_, r)| f(r.top()) <= y && y < f(r.bottom()));
        let at_x = |x: f32| panes.iter().filter(move |(_, r)| f(r.left()) <= x && x < f(r.right()));
        let pick = |dx: i32, dy: i32, probe: f32| -> Option<usize> {
            let key = |r: &Bounds<Pixels>| match (dx, dy) {
                (1, _) => f(r.left()),
                (-1, _) => -f(r.right()),
                (_, 1) => f(r.top()),
                _ => -f(r.bottom()),
            };
            let row = if dx != 0 { at_y(probe).collect::<Vec<_>>() } else { at_x(probe).collect() };
            row.into_iter().min_by(|a, b| key(&a.1).total_cmp(&key(&b.1))).map(|(id, _)| *id)
        };
        let (probe, restart) = match (dx, dy) {
            (1, _) => (next_edge(f(cur.bottom()), |r| r.top(), true).map(|e| e + 1.), min_top + 1.),
            (-1, _) => (next_edge(f(cur.top()), |r| r.bottom(), false).map(|e| e - 1.), max_bottom - 1.),
            (_, 1) => (next_edge(f(cur.right()), |r| r.left(), true).map(|e| e + 1.), min_left + 1.),
            _ => (next_edge(f(cur.left()), |r| r.right(), false).map(|e| e - 1.), max_right - 1.),
        };
        probe.and_then(|p| pick(dx, dy, p)).or_else(|| pick(dx, dy, restart)).filter(|id| *id != self.focused_pane)
    }

    /// Moves focus to the nearest pane in a direction (wraps around at the edges).
    fn focus_dir(&mut self, dx: i32, dy: i32, window: &mut Window, cx: &mut Context<Self>) {
        let best = self.neighbor(dx, dy).map(|id| ((), id));
        match best {
            Some(((), id)) => {
                self.set_focused_pane(id);
                self.focus_active(window, cx);
            }
            None => {
                // Nothing that way: wrap like reading text.
                if let Some(id) = self.wrap_target(dx, dy) {
                    self.set_focused_pane(id);
                    self.focus_active(window, cx);
                }
            }
        }
        cx.notify();
    }

    /// ⌘T: a terminal in the focused pane.
    fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_terminal_view(None, window, cx);
    }

    /// ⌘⌥⇧ + arrow: move the shown item to the pane that way, or split off a new pane there.
    fn move_item_dir(&mut self, dx: i32, dy: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tid) = self.pane(self.focused_pane).and_then(|p| p.active) else {
            return self.flash("Nothing to move in this pane".into(), true, cx);
        };
        match self.adjacent(dx, dy) {
            Some(target) => self.move_tab(tid, target, DropZone::Center, window, cx),
            None => self.move_tab(tid, self.focused_pane, DropZone::from_dir(dx, dy), window, cx),
        }
    }

    /// Moves an item into `target` (Center) or into a new split on one side of it.
    fn move_tab(&mut self, tid: usize, target: usize, zone: DropZone, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src) = self.pane_of_tab(tid) else { return };
        if self.pane(target).is_none() {
            return;
        }
        let src_len = self.pane(src).map(|p| p.items.len()).unwrap_or(0);
        let dest = if zone == DropZone::Center {
            if src == target {
                return;
            }
            target
        } else {
            if !self.can_split(target) {
                return self.split_limit_message(cx);
            }
            let _ = src_len;
            let new = self.next_id;
            self.next_id += 1;
            self.panes.push(Pane { id: new, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() });
            let vertical = matches!(zone, DropZone::Left | DropZone::Right);
            let before = matches!(zone, DropZone::Left | DropZone::Top);
            let (a, b) = if before { (Layout::Pane(new), Layout::Pane(target)) } else { (Layout::Pane(target), Layout::Pane(new)) };
            self.layout.replace_pane(target, Layout::Split { vertical, ratio: 0.5, a: Box::new(a), b: Box::new(b) });
            new
        };
        if let Some(p) = self.pane_mut(src)
            && let Some(pos) = p.items.iter().position(|x| *x == tid)
        {
            p.items.remove(pos);
            if p.active == Some(tid) {
                p.active = p.items.get(pos.min(p.items.len().saturating_sub(1))).copied();
            }
        }
        if let Some(p) = self.pane_mut(dest) {
            p.items.push(tid);
            p.active = Some(tid);
        }
        // The split it came from stays, even when empty (close it with ⌘⇧W).
        self.zoomed = false;
        self.drop_hint = None;
        self.set_focused_pane(dest);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// A file dropped from the explorer onto a pane.
    fn drop_file(&mut self, path: PathBuf, pane: usize, zone: DropZone, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_hint = None;
        let existing = self.tabs.iter().find(|t| matches!(&t.kind, TabKind::Editor(e) if e.read(cx).path.as_ref() == Some(&path))).map(|t| t.id);
        if let Some(tid) = existing {
            // Already open somewhere: move it there instead of opening it twice.
            if self.pane_of_tab(tid) == Some(pane) && zone == DropZone::Center {
                if let Some(ix) = self.tab_ix(tid) {
                    self.activate(ix, window, cx);
                }
                return;
            }
            return self.move_tab(tid, pane, zone, window, cx);
        }
        let dest = if zone == DropZone::Center {
            pane
        } else {
            if !self.can_split(pane) {
                return self.split_limit_message(cx);
            }
            let new = self.next_id;
            self.next_id += 1;
            self.panes.push(Pane { id: new, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() });
            let vertical = matches!(zone, DropZone::Left | DropZone::Right);
            let before = matches!(zone, DropZone::Left | DropZone::Top);
            let (a, b) = if before { (Layout::Pane(new), Layout::Pane(pane)) } else { (Layout::Pane(pane), Layout::Pane(new)) };
            self.layout.replace_pane(pane, Layout::Split { vertical, ratio: 0.5, a: Box::new(a), b: Box::new(b) });
            new
        };
        self.zoomed = false;
        self.set_focused_pane(dest);
        self.open_file(path, None, false, window, cx);
    }

    /// A section of Source Control in a tab (`at`: dropped on a split, maybe at its edge), the
    /// one already open moved there instead. It shows the repositories picked, as the sidebar.
    fn open_git_part(&mut self, part: crate::git_panel::GitPart, at: Option<(usize, DropZone)>, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_hint = None;
        let open = self.tabs.iter().find(|t| matches!(&t.kind, TabKind::GitPart(v) if v.read(cx).solo == Some(part))).map(|t| t.id);
        if let Some(tid) = open {
            return match at {
                Some((pane, zone)) if !(self.pane_of_tab(tid) == Some(pane) && zone == DropZone::Center) => self.move_tab(tid, pane, zone, window, cx),
                _ => {
                    if let Some(ix) = self.tab_ix(tid) {
                        self.activate(ix, window, cx);
                    }
                }
            };
        }
        if let Some((pane, zone)) = at {
            let dest = if zone == DropZone::Center {
                pane
            } else {
                if !self.can_split(pane) {
                    return self.split_limit_message(cx);
                }
                let new = self.next_id;
                self.next_id += 1;
                self.panes.push(Pane { id: new, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() });
                let vertical = matches!(zone, DropZone::Left | DropZone::Right);
                let before = matches!(zone, DropZone::Left | DropZone::Top);
                let (a, b) = if before { (Layout::Pane(new), Layout::Pane(pane)) } else { (Layout::Pane(pane), Layout::Pane(new)) };
                self.layout.replace_pane(pane, Layout::Split { vertical, ratio: 0.5, a: Box::new(a), b: Box::new(b) });
                new
            };
            self.zoomed = false;
            self.set_focused_pane(dest);
        }
        let (repos, git, picked) = (self.repos.clone(), self.git.clone(), self.picked_repos(cx));
        let view = cx.new(|cx| {
            let mut p = GitPanel::new(git.clone(), window, cx);
            p.set_repos(repos, git, cx);
            p.set_picked(picked, cx);
            p.set_solo(part, cx);
            p
        });
        let refs = view.read(cx).refs.clone();
        let sub = Subscription::join(
            cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&refs, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
        );
        self.add_tab(TabKind::GitPart(view), sub, false, window, cx);
        // Several picked: its own section per repository.
        self.push_repos(window, cx);
    }

    /// Files dropped from outside the app: the first opens as `drop_file` says (in the pane,
    /// or a new one beside it), the rest in the same place; folders join the workspace.
    fn drop_paths(&mut self, paths: Vec<PathBuf>, pane: usize, zone: DropZone, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_hint = None;
        let paths = self.drop_pictures_on_page(paths, pane, zone, cx);
        let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.is_dir());
        let mut target = (pane, zone);
        for f in files {
            self.drop_file(f, target.0, target.1, window, cx);
            target = (self.focused_pane, DropZone::Center);
        }
        for d in dirs {
            self.add_folder(d, window, cx);
        }
        cx.notify();
    }

    fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused_is_term = self.active.is_some_and(|a| matches!(self.tabs[a].kind, TabKind::Terminal(_)));
        if focused_is_term {
            let prev = self.prev_pane;
            if self.pane(prev).is_some() && prev != self.focused_pane {
                self.set_focused_pane(prev);
            }
            self.focus_active(window, cx);
            return cx.notify();
        }
        // Focus a terminal that's already on screen.
        let visible_term = self.panes.iter().find_map(|p| {
            let t = p.active?;
            let ix = self.tab_ix(t)?;
            matches!(self.tabs[ix].kind, TabKind::Terminal(_)).then_some(p.id)
        });
        if let Some(p) = visible_term {
            self.set_focused_pane(p);
            self.focus_active(window, cx);
            return cx.notify();
        }
        // Otherwise open one in a new pane along the bottom.
        let new = self.next_id;
        self.next_id += 1;
        self.panes.push(Pane { id: new, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() });
        if self.layout.max_depth() >= MAX_SPLIT_DEPTH {
            // Wrapping everything would make some splits smaller than allowed:
            // split the focused one instead, or just open the terminal in it.
            self.panes.retain(|p| p.id != new);
            if self.can_split(self.focused_pane) {
                let fp = self.focused_pane;
                self.panes.push(Pane { id: new, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() });
                self.layout.replace_pane(fp, Layout::Split { vertical: false, ratio: 0.6, a: Box::new(Layout::Pane(fp)), b: Box::new(Layout::Pane(new)) });
                self.set_focused_pane(new);
            }
            return self.open_terminal_view(None, window, cx);
        }
        let old = std::mem::replace(&mut self.layout, Layout::Pane(new));
        self.layout = Layout::Split { vertical: false, ratio: 0.68, a: Box::new(old), b: Box::new(Layout::Pane(new)) };
        self.zoomed = false;
        self.set_focused_pane(new);
        self.open_terminal_view(None, window, cx);
    }

    fn open_terminal_view(&mut self, command: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root(cx);
        self.open_terminal_in(root, command, window, cx);
    }

    fn open_terminal_in(&mut self, root: PathBuf, command: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let started = match crate::terminal::start(&root) {
            Ok(s) => s,
            Err(e) => return self.flash(format!("Could not start terminal: {e}"), true, cx),
        };
        let font = self.font_size;
        let view = cx.new(|cx| TerminalView::new(started, root, font, cx));
        if let Some(cmd) = command {
            view.read(cx).run(&cmd);
        }
        let sub = cx.subscribe_in(&view, window, |ws, view, ev: &TerminalEvent, window, cx| match ev {
            TerminalEvent::Exited => {
                if let Some(ix) = ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Terminal(v) if v == view)) {
                    let id = ws.tabs[ix].id;
                    let pane = ws.pane_of_tab(id);
                    ws.drop_tab(id);
                    // Like a shell exiting in zellij: its pane goes away when it's empty.
                    if let Some(p) = pane
                        && ws.pane(p).is_some_and(|p| p.items.is_empty())
                        && ws.panes.len() > 1
                    {
                        ws.close_pane(p, window, cx);
                    } else {
                        ws.focus_active(window, cx);
                    }
                    cx.notify();
                }
            }
            TerminalEvent::Title => cx.notify(),
        });
        self.extra_subs.push(cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)));
        self.add_tab(TabKind::Terminal(view), sub, false, window, cx);
    }

    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active.and_then(|a| self.tabs.get(a)) else {
            // Empty pane: keep keys working (⌘P, ⌘T, : …).
            return window.focus(&self.focus, cx);
        };
        match &tab.kind {
            TabKind::Editor(e) => window.focus(&e.read(cx).focus_target(cx), cx),
            TabKind::Diff(d) => window.focus(&d.read(cx).focus_target(cx), cx),
            TabKind::DiffEdit(d) => window.focus(&d.read(cx).focus_target(cx), cx),
            TabKind::Commit(c) => window.focus(&c.read(cx).focus_target(cx), cx),
            TabKind::Git(v) => window.focus(&v.read(cx).focus_target(cx), cx),
            TabKind::GitPart(v) => window.focus(&v.read(cx).focus_target(cx), cx),
            TabKind::Pr(v) => window.focus(&v.focus_handle(cx), cx),
            TabKind::Terminal(t) => window.focus(&t.read(cx).focus_target(cx), cx),
            TabKind::Merge(m) => window.focus(&m.read(cx).focus_target(cx), cx),
            TabKind::Preview(v) => window.focus(&v.read(cx).focus_target(cx), cx),
            TabKind::Db(v) => window.focus(&v.read(cx).focus_target(cx), cx),
            TabKind::Api(v) => window.focus(&v.read(cx).focus_target(cx), cx),
            TabKind::Note(v) => window.focus(&v.read(cx).focus_target(cx), cx),
            TabKind::Container(v) => window.focus(&v.read(cx).focus_target(cx), cx),
        }
    }

    fn active_editor(&self) -> Option<Entity<Editor>> {
        match &self.tabs.get(self.active?)?.kind {
            TabKind::Editor(e) => Some(e.clone()),
            TabKind::DiffEdit(_) | TabKind::Commit(_) => self.diff_edit_right(self.active?),
            TabKind::Merge(m) => self.merge_results.iter().find(|(v, _)| v == m).map(|(_, e)| e.clone()),
            _ => None,
        }
    }

    fn diff_edit_right(&self, ix: usize) -> Option<Entity<Editor>> {
        match &self.tabs.get(ix)?.kind {
            // The right side of an editable diff behaves exactly like a file editor.
            TabKind::DiffEdit(d) => self.diff_rights.iter().find(|(v, _)| v == d).map(|(_, e)| e.clone()),
            TabKind::Commit(c) => self.compare_rights.iter().find(|(v, _)| v == c).and_then(|(_, e)| e.upgrade()),
            _ => None,
        }
    }

    /// A SQLite file isn't text: its connection (made the first time) opens in the Data view. Only
    /// looked at (a single click, the arrows in the explorer), it says what it is and stays there.
    fn open_sqlite_file(&mut self, path: &Path, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = ui::file_name(&path.to_string_lossy()).to_string();
        if preview {
            return self.flash(format!("{name} is a database: a double click or Enter in the explorer opens it"), false, cx);
        }
        match crate::db::connection_for_sqlite_file(path, self.db_roots(cx).into_iter().next()) {
            Ok(id) => self.handle_request(&Request::Db(crate::db_view::DbRequest::Changed { expand: Some(id) }), window, cx),
            Err(e) => self.flash(format!("Couldn't save the connection to {name}: {e}"), true, cx),
        }
    }

    pub fn open_file(&mut self, path: PathBuf, line: Option<usize>, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        if path.is_dir() {
            return self.flash(format!("{} is a folder", path.display()), true, cx);
        }
        if crate::db::is_sqlite_file(&path) {
            return self.open_sqlite_file(&path, preview, window, cx);
        }
        let existing = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Editor(e) if e.read(cx).path.as_ref() == Some(&path)));
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path.clone());
        self.recent.truncate(30);
        if preview::opens_as_preview(&path) && path.is_file() {
            return self.open_preview(path, None, false, preview, window, cx);
        }
        if let Some(ix) = existing {
            if !preview {
                self.tabs[ix].preview = false;
            }
            // Asked for a line, its text; else a Markdown file shows the way it opens.
            if line.is_some() || !self.md_show_again(ix, window, cx) {
                self.activate(ix, window, cx);
            }
        } else {
            if !path.exists() {
                return self.flash(format!("No such file: {}", path.display()), true, cx);
            }
            let owner = self.repo_for(&path, cx);
            let root = owner.read(cx).root.clone();
            let (font_size, blame, email) = (self.font_size, self.blame_default, owner.read(cx).user_email.clone());
            let editor = cx.new(|cx| {
                let mut ed = Editor::open(path.clone(), Some(root), cx);
                ed.font_size = font_size;
                ed.blame_gutter = blame;
                ed.user_email = email;
                ed
            });
            let sub = cx.subscribe_in(&editor, window, |ws, editor, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Changed => {
                    if let Some(tab) = ws.tabs.iter_mut().find(|t| matches!(&t.kind, TabKind::Editor(e) if e == editor)) {
                        tab.preview = false;
                    }
                    ws.schedule_autosave(editor.clone(), cx);
                    ws.check_data_file(editor.clone(), Duration::from_millis(250), cx);
                    cx.notify();
                }
                EditorEvent::OpenCommit(sha) => ws.open_commit(sha.clone(), window, cx),
                EditorEvent::Saved => {
                    if let Some(p) = editor.read(cx).path.clone() {
                        ws.check_file(p, cx);
                    }
                    ws.after_save(editor, cx);
                }
                EditorEvent::CompareConflict => {
                    if let Some(p) = editor.read(cx).path.clone() {
                        ws.compare_conflict(p, window, cx);
                    }
                }
                EditorEvent::OpenMergeEditor => {
                    if let Some(p) = editor.read(cx).path.clone() {
                        ws.open_merge_editor(p, window, cx);
                    }
                }
                EditorEvent::OpenAt(t) => ws.open_definition(t.clone(), window, cx),
                EditorEvent::FindUsages(pos) => ws.find_usages(editor, *pos, window, cx),
                EditorEvent::Notice(msg) => ws.flash(msg.clone(), false, cx),
                EditorEvent::OpenDiff => ws.open_changes_of(editor, window, cx),
                EditorEvent::Cancel if ws.shell.zen => ws.set_zen(false, window, cx),
                _ => {}
            });
            self.add_tab(TabKind::Editor(editor.clone()), sub, preview, window, cx);
            self.push_diagnostics(cx);
            self.check_file(path.clone(), cx);
            self.check_data_file(editor.clone(), Duration::ZERO, cx);
            self.md_open_as(editor, window, cx);
        }
        if let (Some(line), Some(ed)) = (line, self.active_editor()) {
            ed.update(cx, |ed, cx| ed.go_to(line.saturating_sub(1), 0, cx));
        }
    }

    /// ⇧⌘V: the rendered Markdown / SVG in this pane, or back to its text from a preview.
    fn toggle_preview(&mut self, _: &TogglePreview, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        match &self.tabs[ix].kind {
            TabKind::Editor(e) => {
                let e = e.clone();
                let Some(path) = e.read(cx).path.clone().filter(|p| preview::has_preview(p)) else {
                    return self.flash("Preview is for Markdown and SVG files".into(), false, cx);
                };
                // Settings can make it beside the text (and close it again).
                if self.md_eye_beside(&e, window, cx) {
                    return;
                }
                self.open_preview(path, Some(e), false, false, window, cx);
            }
            TabKind::Preview(v) => {
                // The text opens where the page was being read.
                let line = (v.read(cx).kind == preview::Kind::Markdown).then(|| v.read(cx).top_line());
                if let Some(src) = v.read(cx).source.clone()
                    && let Some(i) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Editor(e) if *e == src))
                {
                    self.activate(i, window, cx);
                    if let Some(line) = line {
                        src.update(cx, |ed, cx| ed.go_to(line, 0, cx));
                    }
                }
            }
            _ => {}
        }
    }

    /// One Mermaid diagram of a page in a tab of its own (zoomed and moved like a picture).
    fn open_diagram(&mut self, path: PathBuf, src: String, window: &mut Window, cx: &mut Context<Self>) {
        let open = |t: &Tab| matches!(&t.kind, TabKind::Preview(v) if v.read(cx).kind == preview::Kind::Diagram && v.read(cx).path == path && v.read(cx).diagram == src);
        if let Some(ix) = self.tabs.iter().position(open) {
            return self.activate(ix, window, cx);
        }
        let view = cx.new(|cx| PreviewView::diagram(path, src, window, cx));
        let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
        self.add_tab(TabKind::Preview(view), sub, false, window, cx);
    }

    /// ⌃⌘V (or ⌘K V): the preview in the split to the right (made if there's none); typing stays here.
    fn preview_to_side(&mut self, _: &PreviewToSide, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let TabKind::Editor(e) = &self.tabs[ix].kind else { return };
        let e = e.clone();
        let Some(path) = e.read(cx).path.clone().filter(|p| preview::has_preview(p)) else {
            return self.flash("Preview is for Markdown and SVG files".into(), false, cx);
        };
        self.open_preview(path, Some(e), true, false, window, cx);
    }

    /// Opens a preview here, or (`side`) in the split to the right with the keyboard left where
    /// it was. A preview of the same file and source already open is shown instead.
    /// A file (repo-relative) rendered as it is in a revision, its tab named with the revision.
    fn open_rev_preview(&mut self, rev: Rev, path: String, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.git_root(cx);
        let Some(file) = git::rev_file(&root, &rev, &path) else {
            return self.flash(format!("{path} isn't in {}", rev.label()), true, cx);
        };
        let label = (rev != Rev::Working).then(|| rev.label());
        self.open_preview(file.clone(), None, false, preview, window, cx);
        if let Some(TabKind::Preview(v)) = self.tabs.iter().map(|t| &t.kind).find(|k| matches!(k, TabKind::Preview(v) if v.read(cx).path == file && v.read(cx).source.is_none())) {
            v.update(cx, |v, cx| {
                v.rev = label;
                cx.notify();
            });
        }
    }

    fn open_preview(&mut self, path: PathBuf, source: Option<Entity<Editor>>, side: bool, preview_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.focused_pane;
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Preview(v) if v.read(cx).path == path && v.read(cx).source == source)) {
            self.activate(ix, window, cx);
            if side {
                self.set_focused_pane(from);
                self.sync_active();
                self.focus_active(window, cx);
            }
            return;
        }
        if side {
            match self.neighbor(1, 0) {
                Some(p) => self.set_focused_pane(p),
                None if self.split_pane(true).is_some() => {}
                None => return self.split_limit_message(cx),
            }
        }
        let view = cx.new(|cx| PreviewView::new(path, source, window, cx));
        view.update(cx, |v, cx| v.set_font_size(self.font_size, cx));
        let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
        self.add_tab(TabKind::Preview(view), sub, preview_tab, window, cx);
        if side {
            self.set_focused_pane(from);
            self.sync_active();
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// The folders whose Workspace connections show, the first being where new ones are saved.
    fn db_roots(&self, cx: &App) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = vec![self.repo.read(cx).root.clone()];
        for f in &self.folders {
            let r = f.read(cx).root.clone();
            if !roots.contains(&r) {
                roots.push(r);
            }
        }
        roots.retain(|r| root_is_project(r));
        roots
    }

    /// The folders API collections and environments can be saved in.
    fn api_roots(&self, cx: &App) -> Vec<PathBuf> {
        self.db_roots(cx)
    }

    /// Opens an API tab (or shows the one already showing the same thing).
    fn open_api(&mut self, open: crate::api_view::ApiOpen, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Api(v) if v.read(cx).shows(&open))) {
            return self.activate(ix, window, cx);
        }
        let roots = self.api_roots(cx);
        let view = cx.new(|cx| crate::api_view::ApiView::new(open, roots, cx));
        let sub = cx.subscribe_in(&view, window, |ws, view, req: &Request, window, cx| {
            if matches!(req, Request::Api(crate::api_view::ApiRequest::Close)) {
                if let Some(ix) = ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Api(v) if v == view)) {
                    ws.close_tab(ix, true, window, cx);
                }
            } else {
                ws.handle_request(req, window, cx);
            }
        });
        self.add_tab(TabKind::Api(view), sub, false, window, cx);
        cx.notify();
    }

    /// Opens a database tab (or shows the one already showing the same thing).
    fn open_db(&mut self, open: crate::db_view::Open, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Db(v) if v.read(cx).shows(&open))) {
            if !preview {
                self.tabs[ix].preview = false;
            }
            return self.activate(ix, window, cx);
        }
        // The preview tab here is kept (not replaced) once it has changes or a query in it.
        if preview && let Some(pane) = self.pane(self.focused_pane) {
            let keep: Vec<usize> = pane.items.iter().filter_map(|t| self.tab_ix(*t)).filter(|ix| self.tabs[*ix].preview && matches!(&self.tabs[*ix].kind, TabKind::Db(v) if v.read(cx).wants_keeping(cx))).collect();
            for ix in keep {
                self.tabs[ix].preview = false;
            }
        }
        let project = self.db_roots(cx).into_iter().next();
        let view = cx.new(|cx| crate::db_view::DbView::new(open, project, window, cx));
        let sub = cx.subscribe_in(&view, window, |ws, view, req: &Request, window, cx| {
            if matches!(req, Request::Db(crate::db_view::DbRequest::Close)) {
                if let Some(ix) = ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Db(v) if v == view)) {
                    ws.close_tab(ix, true, window, cx);
                }
            } else {
                ws.handle_request(req, window, cx);
            }
        });
        self.add_tab(TabKind::Db(view), sub, preview, window, cx);
        cx.notify();
    }

    /// Go to definition in another file: open it and put the cursor on the name.
    fn open_definition(&mut self, t: crate::definition::Target, window: &mut Window, cx: &mut Context<Self>) {
        // Within the file: remember where the cursor was (a new tab is remembered by open_file).
        let fp = self.focused_pane;
        if let Some(cur) = self.pane(fp).and_then(|p| p.active)
            && let Some(ix) = self.tab_ix(cur)
            && matches!(&self.tabs[ix].kind, TabKind::Editor(e) if e.read(cx).path.as_ref() == Some(&t.path))
        {
            let nav = self.nav_of(cur, cx);
            if let Some(pane) = self.pane_mut(fp) {
                pane.back.push(nav);
                pane.fwd.clear();
            }
        }
        self.open_file(t.path, None, false, window, cx);
        if let Some(ed) = self.active_editor() {
            ed.update(cx, |ed, cx| ed.go_to(t.row, t.col, cx));
        }
    }

    /// The editable side of a diff is saved, checked and followed like a file's own editor.
    fn follow_diff_editor(right: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe_in(right, window, |ws, editor, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Changed => {
                if let Some(tab) = ws.tabs.iter_mut().find(|t| matches!(&t.kind, TabKind::DiffEdit(d) if &d.read(cx).right == editor)) {
                    tab.preview = false;
                }
                ws.schedule_autosave(editor.clone(), cx);
                ws.check_data_file(editor.clone(), Duration::from_millis(250), cx);
                cx.notify();
            }
            EditorEvent::OpenCommit(sha) => ws.open_commit(sha.clone(), window, cx),
            EditorEvent::Saved => {
                if let Some(p) = editor.read(cx).path.clone() {
                    ws.check_file(p, cx);
                }
                ws.after_save(editor, cx);
            }
            EditorEvent::CompareConflict => {
                if let Some(p) = editor.read(cx).path.clone() {
                    ws.compare_conflict(p, window, cx);
                }
            }
            EditorEvent::OpenMergeEditor => {
                if let Some(p) = editor.read(cx).path.clone() {
                    ws.open_merge_editor(p, window, cx);
                }
            }
            EditorEvent::OpenAt(t) => ws.open_definition(t.clone(), window, cx),
            EditorEvent::FindUsages(pos) => ws.find_usages(editor, *pos, window, cx),
            EditorEvent::Notice(msg) => ws.flash(msg.clone(), false, cx),
            EditorEvent::Cancel if ws.shell.zen => ws.set_zen(false, window, cx),
            _ => {}
        })
    }

    fn open_diff(&mut self, spec: DiffSpec, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Pictures, PDFs and documents have no lines to compare: show the file as it is on the
        // diff's new side (the old one when it was deleted).
        if preview::opens_as_preview(Path::new(&spec.path)) {
            let (rev, path) = spec.shown_side();
            return self.open_rev_preview(rev, path, preview, window, cx);
        }
        let key = spec.key();
        if spec.right == Rev::Working && self.git_root(cx).join(&spec.path).is_file() {
            if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::DiffEdit(d) if d.read(cx).spec.key() == key)) {
                if !preview {
                    self.tabs[ix].preview = false;
                }
                return self.activate(ix, window, cx);
            }
            let root = self.git_root(cx);
            let email = self.git.read(cx).user_email.clone();
            let (blame, font) = (self.blame_default, self.font_size);
            let view = cx.new(|cx| DiffEditView::new(root, spec, email, blame, font, cx));
            let right = view.read(cx).right.clone();
            self.diff_rights.push((view.clone(), right.clone()));
            let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
            let sub2 = Self::follow_diff_editor(&right, window, cx);
            self.extra_subs.push(sub2);
            self.push_diagnostics(cx);
            return self.add_tab(TabKind::DiffEdit(view), sub, preview, window, cx);
        }
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Diff(d) if d.read(cx).spec.key() == key)) {
            if !preview {
                self.tabs[ix].preview = false;
            }
            if let TabKind::Diff(d) = &self.tabs[ix].kind {
                d.update(cx, |d, cx| d.reload(cx));
            }
            return self.activate(ix, window, cx);
        }
        let root = self.git_root(cx);
        let email = self.git.read(cx).user_email.clone();
        let (blame, font) = (self.blame_default, self.font_size);
        let view = cx.new(|cx| DiffView::new(root, spec, email, blame, font, cx));
        let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
        self.add_tab(TabKind::Diff(view), sub, preview, window, cx);
    }

    fn open_commit(&mut self, sha: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Commit(c) if c.read(cx).sha == sha)) {
            return self.activate(ix, window, cx);
        }
        let root = self.git_root(cx);
        let (font, email) = (self.font_size, self.git.read(cx).user_email.clone());
        let view = cx.new(|cx| {
            let mut v = CommitView::new(root, sha, cx);
            (v.side.font_size, v.side.email) = (font, email);
            v
        });
        let sub = cx.subscribe_in(&view, window, |ws, view, req: &Request, window, cx| {
            // Opening a file from a commit keeps the commit page (it was a preview, which
            // the diff would otherwise replace) so you can go back to it.
            if let Request::OpenDiff { .. } = req
                && let Some(tab) = ws.tabs.iter_mut().find(|t| matches!(&t.kind, TabKind::Commit(c) if c == view))
            {
                tab.preview = false;
            }
            ws.handle_request(req, window, cx)
        });
        self.add_tab(TabKind::Commit(view), sub, true, window, cx);
    }

    /// The Git tab of the repository at `root` (its tab if open).
    fn open_git_tab(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Git(v) if v.read(cx).repo.read(cx).root == root)) {
            return self.activate(ix, window, cx);
        }
        let repo = self.repos.iter().find(|r| r.read(cx).root == root).cloned().unwrap_or(self.git.clone());
        let font = self.font_size;
        let view = cx.new(|cx| crate::git_panel::view::GitView::new(repo, font, window, cx));
        let refs = view.read(cx).refs.clone();
        let sub = Subscription::join(
            cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&refs, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
        );
        self.add_tab(TabKind::Git(view), sub, false, window, cx);
    }

    /// Pull request `n` of the repository at `root`, reviewed in its own tab (its tab if open).
    fn open_pr_tab(&mut self, root: PathBuf, n: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Pr(v) if v.read(cx).number == n && v.read(cx).repo.read(cx).root == root)) {
            return self.activate(ix, window, cx);
        }
        let repo = self.repos.iter().find(|r| r.read(cx).root == root).cloned().unwrap_or(self.git.clone());
        let font = self.font_size;
        let view = cx.new(|cx| {
            let mut v = crate::git_panel::pr::PrView::new(repo, n, cx);
            v.font_size = font;
            v
        });
        let sub = Subscription::join(
            cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            // A review, a merge: the list shows it.
            cx.subscribe(&view, |ws, _, _: &crate::git_panel::pr::PrEvent, cx| ws.pr_panel.update(cx, |p, cx| p.reload(cx))),
        );
        self.add_tab(TabKind::Pr(view), sub, false, window, cx);
    }

    /// "Resolve in Merge Editor" for a conflicted file.
    fn open_merge_editor(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo_for(&path, cx).read(cx).root.clone();
        let Ok(rel) = path.strip_prefix(&root).map(crate::system::slashed) else { return };
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Merge(m) if m.read(cx).rel == rel)) {
            return self.activate(ix, window, cx);
        }
        // Save the plain editor first so the merge editor starts from what's on disk.
        if let Some(ed) = self.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Editor(e) if e.read(cx).path.as_ref() == Some(&path) => Some(e.clone()),
            _ => None,
        }) && ed.read(cx).buf.is_dirty()
        {
            ed.update(cx, |e, cx| e.save(cx)).ok();
        }
        let font = self.font_size;
        let view = cx.new(|cx| crate::merge_view::MergeView::new(path, rel, root, font, cx));
        let result = view.read(cx).result.clone();
        self.merge_results.push((view.clone(), result));
        let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
        self.add_tab(TabKind::Merge(view), sub, false, window, cx);
    }

    /// Compare on a conflict: current (ours) vs incoming (theirs) for the whole file.
    fn compare_conflict(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.repo_for(&path, cx);
        self.git = owner.clone();
        let root = owner.read(cx).root.clone();
        let Ok(rel) = path.strip_prefix(&root).map(crate::system::slashed) else { return };
        let spec = DiffSpec { path: rel, old_path: None, left: Rev::Stage(2), right: Rev::Stage(3), back: None };
        self.open_diff(spec, false, window, cx);
    }

    /// Stages a file whose conflicts are gone (VS Code marks it resolved on save).
    fn stage_resolved(&mut self, rel: String, cx: &mut Context<Self>) {
        let msg = format!("Marked {} as resolved", ui::file_name(&rel));
        self.git.update(cx, |r, cx| r.run_op("Mark resolved", cx, move |root| git::stage(root, &[rel]).map(|_| msg)));
    }

    /// After saving: a conflicted file with no markers left gets staged.
    fn after_save(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path.clone() else { return };
        let owner = self.repo_for(&path, cx);
        let root = owner.read(cx).root.clone();
        let Ok(rel) = path.strip_prefix(&root).map(crate::system::slashed) else { return };
        let conflicted = owner.read(cx).status.conflicts.iter().any(|c| c.path == rel);
        if conflicted && editor.update(cx, |e, _| {
            e.refresh_conflicts();
            e.conflicts.is_empty()
        }) {
            let msg = format!("Marked {} as resolved", ui::file_name(&rel));
            owner.update(cx, |r, cx| r.run_op("Mark resolved", cx, move |root| git::stage(root, &[rel]).map(|_| msg)));
        }
    }

    fn open_compare(&mut self, root: PathBuf, base: String, other: String, window: &mut Window, cx: &mut Context<Self>) {
        let key = crate::commit_view::compare_key(&base, &other);
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Commit(c) if c.read(cx).sha == key && c.read(cx).root == root && c.read(cx).create.is_none())) {
            return self.activate(ix, window, cx);
        }
        let (font, email) = (self.font_size, self.repos.iter().find(|r| r.read(cx).root == root).and_then(|r| r.read(cx).user_email.clone()));
        let view = cx.new(|cx| {
            let mut v = CommitView::new_compare(root, base, other, cx);
            (v.side.font_size, v.side.email) = (font, email);
            v
        });
        let sub = cx.subscribe_in(&view, window, |ws, view, req: &Request, window, cx| {
            if let Request::OpenDiff { .. } = req
                && let Some(tab) = ws.tabs.iter_mut().find(|t| matches!(&t.kind, TabKind::Commit(c) if c == view))
            {
                tab.preview = false;
            }
            ws.handle_request(req, window, cx)
        });
        let edits = cx.subscribe_in(&view, window, |ws, view, ev: &crate::commit_view::EditShown, window, cx| {
            ws.compare_rights.retain(|(v, _)| v != view);
            let Some(editor) = &ev.editor else { return };
            ws.compare_rights.push((view.clone(), editor.downgrade()));
            if !ev.again {
                let sub = Self::follow_diff_editor(editor, window, cx);
                ws.extra_subs.push(sub);
                ws.push_diagnostics(cx);
            }
        });
        self.extra_subs.push(edits);
        self.add_tab(TabKind::Commit(view), sub, false, window, cx);
    }

    /// The form for a pull request from the current branch into the default one (its tab if
    /// open); once opened, the pull request's review takes its place.
    fn open_new_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Commit(c) if c.read(cx).create.is_some())) {
            return self.activate(ix, window, cx);
        }
        let root = self.git_root(cx);
        // From the branch checked out, into the default one; on the default branch (or none),
        // the form opens with the branch to propose still to choose.
        let base = git::gh::default_branch(&root);
        let head = self.git.read(cx).status.branch.clone().filter(|h| *h != base).unwrap_or_default();
        let view = cx.new(|cx| CommitView::new_pr(root.clone(), base, head, cx));
        let sub = Subscription::join(
            cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&view, window, move |ws, view, ev: &crate::commit_view::PrCreated, window, cx| {
                if let Some(ix) = ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Commit(c) if c == view)) {
                    ws.close_tab(ix, true, window, cx);
                }
                ws.flash(format!("Opened pull request #{}", ev.0), false, cx);
                ws.pr_panel.update(cx, |p, cx| p.reload(cx));
                ws.git_panel.update(cx, |p, cx| p.refs.update(cx, |r, cx| r.load_prs(cx)));
                ws.open_pr_tab(root.clone(), ev.0, window, cx);
            }),
        );
        self.add_tab(TabKind::Commit(view), sub, false, window, cx);
    }

    fn close_tab(&mut self, ix: usize, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        if self.tab_dirty(ix, cx) && !force {
            return self.ask_close_dirty(ix, window, cx);
        }
        let id = self.tabs[ix].id;
        let pane = self.pane_of_tab(id);
        // Kept for ⌘⇧T: the file and where it was being read.
        let closed = match &self.tabs[ix].kind {
            TabKind::Editor(e) => e.read(cx).path.clone().map(|p| (p, Some(e.read(cx).view_state()))),
            TabKind::Preview(v) => Some((v.read(cx).path.clone(), None)),
            _ => None,
        };
        if let Some((path, view)) = closed {
            self.closed_tabs.retain(|(p, _)| *p != path);
            self.closed_tabs.push((path, view));
            self.closed_tabs.drain(..self.closed_tabs.len().saturating_sub(30));
        }
        if let TabKind::Preview(v) = &self.tabs[ix].kind {
            v.clone().update(cx, |v, cx| v.release(window, cx));
        }
        if let TabKind::Db(v) = &self.tabs[ix].kind {
            v.read(cx).keep_query(cx);
        }
        // A database stays connected when its tabs close (Disconnect in the panel, or closing
        // the window, ends it).
        self.drop_tab(id);
        if let Some(p) = pane {
            if self.pane(p).is_some_and(|p| p.items.is_empty()) && self.panes.len() > 1 {
                return self.close_pane(p, window, cx);
            }
            self.set_focused_pane(p);
        }
        if self.active.is_some() {
            self.focus_active(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// ⌘⇧T: the file closed last, at its cursor and scroll; again for the one before.
    fn reopen_closed_tab(&mut self, _: &ReopenClosedTab, window: &mut Window, cx: &mut Context<Self>) {
        while let Some((path, view)) = self.closed_tabs.pop() {
            if !path.is_file() {
                continue;
            }
            self.open_file(path, None, false, window, cx);
            if let (Some(view), Some(ed)) = (view, self.active_editor()) {
                ed.update(cx, |ed, cx| ed.restore_view(view, cx));
            }
            return;
        }
        self.flash("No closed tab to reopen".into(), false, cx);
    }

    /// Closing a tab with unsaved changes: Save (a file deleted meanwhile is written back) or
    /// Don't Save, as in VS Code; Cancel keeps it.
    fn ask_close_dirty(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.tabs[ix].id;
        let editor = match &self.tabs[ix].kind {
            TabKind::Editor(e) => Some(e.clone()),
            _ => None,
        };
        let (name, _, _) = self.tab_title(&self.tabs[ix], cx);
        let gone = editor.as_ref().and_then(|e| e.read(cx).path.clone()).is_some_and(|p| !p.exists());
        let detail = match (gone, editor.is_some()) {
            (true, _) => "The file was deleted from disk. Save puts it back; Don't Save closes it and the changes are lost.".to_string(),
            (false, true) => "Your changes will be lost if you don't save them.".to_string(),
            (false, false) => "Its changes will be lost.".to_string(),
        };
        let buttons = if editor.is_some() { vec!["Save".into(), "Don't Save".into()] } else { vec!["Don't Save".into()] };
        let me = cx.entity().downgrade();
        let ask = crate::dialog::Ask {
            title: format!("Do you want to save the changes you made to {name}?"),
            detail,
            buttons,
            danger: false,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |answer, window, cx| {
                let (editor, me) = (editor.clone(), me.clone());
                // The dialog answers from inside the workspace: close once it's done.
                window.defer(cx, move |window, cx| {
                me.update(cx, |ws, cx| {
                    let Some(ix) = ws.tab_ix(id) else { return };
                    // A new file asks where to go, then closes.
                    if answer == 0 && let Some(ed) = editor.clone().filter(|e| e.read(cx).untitled.is_some()) {
                        let close: Then = Box::new(move |ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
                            if let Some(ix) = ws.tab_ix(id) {
                                ws.close_tab(ix, true, window, cx);
                            }
                        });
                        return ws.save_untitled_as(ed, Some(close), window, cx);
                    }
                    if let (0, Some(ed)) = (answer, editor) {
                        // A deleted file's folder may be gone too.
                        if let Some(dir) = ed.read(cx).path.as_ref().and_then(|p| p.parent()) {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        // Changed by another program meanwhile: which version stays, then close.
                        if ed.read(cx).changed_on_disk() {
                            let close: Then = Box::new(move |ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
                                if let Some(ix) = ws.tab_ix(id) {
                                    ws.close_tab(ix, true, window, cx);
                                }
                            });
                            return ws.ask_overwrite(ed, Some(close), cx);
                        }
                        if let Err(e) = ed.update(cx, |ed, cx| ed.save(cx)) {
                            return ws.flash(format!("Save failed: {e}"), true, cx);
                        }
                    }
                    ws.close_tab(ix, true, window, cx);
                })
                .ok();
                });
            }),
        };
        self.open_ask(ask, window, cx);
    }

    fn tab_title(&self, tab: &Tab, cx: &App) -> (String, String, bool) {
        match &tab.kind {
            TabKind::Editor(e) => {
                let e = e.read(cx);
                let name = match (&e.path, e.untitled) {
                    (Some(p), _) => p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    (None, Some(n)) => format!("Untitled-{n}"),
                    (None, None) => String::new(),
                };
                (name.clone(), name, e.buf.is_dirty())
            }
            TabKind::Diff(d) => {
                let d = d.read(cx);
                (d.title(), d.spec.path.clone(), false)
            }
            TabKind::DiffEdit(d) => {
                let d = d.read(cx);
                (d.title(), d.spec.path.clone(), d.right.read(cx).buf.is_dirty())
            }
            TabKind::Commit(c) => (c.read(cx).title(), String::new(), c.read(cx).is_dirty(cx)),
            TabKind::Git(v) => (v.read(cx).title(cx), String::new(), false),
            TabKind::GitPart(v) => {
                let v = v.read(cx);
                (format!("{}: {}", v.solo.map(|p| p.label()).unwrap_or("Source control"), v.repo_label(cx)), String::new(), false)
            }
            TabKind::Pr(v) => (format!("PR #{}", v.read(cx).number), String::new(), false),
            TabKind::Merge(m) => {
                let m = m.read(cx);
                (m.title(), m.rel.clone(), m.result.read(cx).buf.is_dirty())
            }
            TabKind::Terminal(t) => {
                let t = t.read(cx);
                (format!("$ {}", t.label()), String::new(), false)
            }
            TabKind::Preview(v) => {
                let v = v.read(cx);
                (v.title(), v.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), false)
            }
            // "db:<type>" names the type's icon for the tab.
            TabKind::Db(v) => (v.read(cx).title().0, v.read(cx).kind().map(|k| format!("db:{}", k.id())).unwrap_or_default(), false),
            TabKind::Note(v) => (v.read(cx).label(), "note:".into(), false),
            TabKind::Container(v) => (v.read(cx).name.clone(), "docker:".into(), false),
            // "api:<method>" draws the API icon in the method's color.
            TabKind::Api(v) => {
                let v = v.read(cx);
                let (title, _, dirty) = v.title(cx);
                (title, format!("api:{}", v.method().unwrap_or_default()), dirty)
            }
        }
    }

    // ------------------------------------------------------------ actions

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ed) = self.active_editor().filter(|e| e.read(cx).untitled.is_some()) {
            return self.save_untitled_as(ed, None, window, cx);
        }
        let format = self.settings.format_on_save;
        self.save_active(format, cx);
    }

    /// ⌘S: format with the project's formatter (when there is one), then save.
    fn save_active(&mut self, format: bool, cx: &mut Context<Self>) {
        let Some(ed) = self.active_editor() else { return };
        let path = ed.read(cx).path.clone();
        let (Some(path), true) = (path.filter(|p| tools::can_format(p)), format) else { return self.finish_save(ed, None, cx) };
        let root = self.root(cx);
        let text = ed.read(cx).text();
        let version = ed.read(cx).buf.version();
        let input = text.clone();
        let task = cx.background_executor().spawn(async move { tools::format(&root, &path, &input) });
        self.format_save_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |ws, cx| {
                // Only apply if nothing was typed meanwhile; formatting is one undo step.
                let mut why = None;
                match result {
                    Ok((formatted, _)) if formatted != text && ed.read(cx).buf.version() == version => ed.update(cx, |e, cx| e.apply_format(&formatted, cx)),
                    Ok(_) => {}
                    Err(e) => why = Some(e.lines().map(str::trim).filter(|l| !l.is_empty()).take(2).collect::<Vec<_>>().join(" ")),
                }
                ws.finish_save(ed, why, cx);
            })
            .ok();
        }));
    }

    /// `unformatted`: why the text is saved as typed, to say.
    fn finish_save(&mut self, ed: Entity<Editor>, unformatted: Option<String>, cx: &mut Context<Self>) {
        if ed.read(cx).changed_on_disk() {
            return self.ask_overwrite(ed, None, cx);
        }
        match ed.update(cx, |ed, cx| ed.save(cx)) {
            Ok(()) => {
                let name = ed.read(cx).path.as_ref().map(|p| self.rel(p, cx)).unwrap_or_default();
                match unformatted {
                    Some(why) => self.flash(format!("Saved {name}, not formatted. {why}"), true, cx),
                    None => self.flash(format!("Saved {name}"), false, cx),
                }
                if let Some(p) = ed.read(cx).path.clone() {
                    self.repo_for(&p, cx).update(cx, |r, cx| r.refresh_status(cx));
                }
            }
            Err(e) => self.flash(format!("Save failed: {e}"), true, cx),
        }
    }

    /// Another program wrote the file since it was read here: whose version stays. `then` runs
    /// once it's settled (closing the tab, after "Save" when closing).
    fn ask_overwrite(&mut self, ed: Entity<Editor>, then: Option<Then>, cx: &mut Context<Self>) {
        let name = ed.read(cx).path.as_ref().map(|p| self.rel(p, cx)).unwrap_or_default();
        let me = cx.entity().downgrade();
        let then = Rc::new(RefCell::new(then));
        let ask = crate::dialog::Ask {
            title: format!("{name} was changed by another program"),
            detail: "Keep Mine replaces it with your text here. Use Theirs loads what is in the file now; ⌘Z then brings your text back.".into(),
            buttons: vec!["Use Theirs".into(), "Keep Mine".into()],
            danger: false,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |answer, window, cx| {
                let (ed, me, then) = (ed.clone(), me.clone(), then.clone());
                window.defer(cx, move |window, cx| {
                    me.update(cx, |ws, cx| {
                        if answer == 0 {
                            ed.update(cx, |e, cx| e.reload(cx));
                        } else if let Err(e) = ed.update(cx, |e, cx| e.save_over(cx)) {
                            return ws.flash(format!("Save failed: {e}"), true, cx);
                        } else {
                            ws.flash(format!("Saved {}", ed.read(cx).path.as_ref().map(|p| ws.rel(p, cx)).unwrap_or_default()), false, cx);
                        }
                        if let Some(then) = then.borrow_mut().take() {
                            then(ws, window, cx);
                        }
                    })
                    .ok();
                });
            }),
        };
        self.pending_ask = Some(ask);
        cx.notify();
    }

    fn close_active(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.active {
            self.close_tab(a, false, window, cx);
        }
    }

    fn cycle_buffer(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.pane(self.focused_pane) else { return };
        if pane.items.is_empty() {
            return;
        }
        let n = pane.items.len() as isize;
        let cur = pane.active.and_then(|a| pane.items.iter().position(|x| *x == a)).unwrap_or(0) as isize;
        let next = pane.items[((cur + delta) % n + n) as usize % n as usize];
        if let Some(ix) = self.tab_ix(next) {
            self.activate(ix, window, cx);
        }
    }

    /// ⌃- / ⌃⇧-: back / forward through what this split showed.
    fn navigate(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let fp = self.focused_pane;
        let current = self.pane(fp).and_then(|p| p.active).map(|t| self.nav_of(t, cx));
        let Some(pane) = self.pane_mut(fp) else { return };
        let (from, to) = if back { (&mut pane.back, &mut pane.fwd) } else { (&mut pane.fwd, &mut pane.back) };
        let Some(target) = from.pop() else {
            return self.flash(if back { "Nothing to go back to".into() } else { "Nothing to go forward to".into() }, false, cx);
        };
        if let Some(cur) = current {
            to.push(cur);
        }
        let Some(ix) = self.tab_ix(target.tab) else { return };
        self.navigating = true;
        self.activate(ix, window, cx);
        self.navigating = false;
        if let (Some(pos), TabKind::Editor(e)) = (target.pos, &self.tabs[ix].kind) {
            e.update(cx, |e, cx| {
                let (row, col) = e.buf.pos_to_rc(pos.min(e.buf.len()));
                e.go_to(row, col, cx);
            });
        }
    }

    /// Where a tab is now, for the back/forward history.
    fn nav_of(&self, tab: usize, cx: &App) -> Nav {
        let pos = self.tab_ix(tab).and_then(|ix| match &self.tabs[ix].kind {
            TabKind::Editor(e) => Some(e.read(cx).buf.sel.head),
            _ => None,
        });
        Nav { tab, pos }
    }

    /// ⌘1…⌘9: show the Nth item of the focused pane (⌘9 = last, like browsers).
    fn show_buffer(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.pane(self.focused_pane) else { return };
        let Some(&tid) = (if n == usize::MAX { pane.items.last() } else { pane.items.get(n) }) else { return };
        if let Some(ix) = self.tab_ix(tid) {
            self.activate(ix, window, cx);
        }
    }

    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_buffer(1, window, cx);
    }

    fn prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_buffer(-1, window, cx);
    }

    fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hold_pin(cx) {
            return cx.notify();
        }
        self.side_visible = true;
        match self.side {
            Side::Files => window.focus(&self.tree.read(cx).focus_target(cx), cx),
            Side::Git => window.focus(&self.git_panel.read(cx).focus_target(cx), cx),
            Side::Databases => window.focus(&self.db_panel.read(cx).focus_target(cx), cx),
            Side::Api => window.focus(&self.api_panel.read(cx).focus_target(cx), cx),
            Side::Notes => window.focus(&self.notes_panel.read(cx).focus_target(cx), cx),
            Side::Docker => window.focus(&self.docker_panel.read(cx).focus_target(cx), cx),
            Side::Prs => window.focus(&self.pr_panel.read(cx).focus_target(cx), cx),
            Side::Outline => window.focus(&self.focus, cx),
            Side::Usages => window.focus(&self.usages.read(cx).focus.clone(), cx),
            Side::Search => {
                let query = self.search.read(cx).query.clone();
                query.update(cx, |q, cx| {
                    q.buf.select_all();
                    cx.notify();
                });
                window.focus(&query.read(cx).focus_target(cx), cx);
            }
            Side::Keys => window.focus(&self.keys.read(cx).focus_target(cx), cx),
            Side::Settings | Side::Sync => window.focus(&self.focus, cx),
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

    /// ⌘J: open the output panel and put keyboard focus in it; again to close it.
    fn toggle_output(&mut self, _: &ToggleOutput, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.shell.zen) && self.output_visible {
            return cx.notify();
        }
        self.output_visible = !self.output_visible;
        if self.output_visible {
            window.focus(&self.output_focus, cx);
        } else if self.output_focus.is_focused(window) {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// Shows another entry of the output history.
    fn show_output_entry(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.outputs.len() {
            self.output_shown = ix;
            self.output_sel = 0;
            self.output_scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    /// Takes one entry out of the history (None: all of them).
    fn remove_output(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        match ix {
            Some(ix) if ix < self.outputs.len() => {
                self.outputs.remove(ix);
                if self.output_shown > ix || self.output_shown >= self.outputs.len() {
                    self.output_shown = self.output_shown.saturating_sub(1);
                }
            }
            Some(_) => return,
            None => {
                self.outputs.clear();
                self.output_shown = 0;
            }
        }
        self.output_sel = 0;
        if self.outputs.is_empty() {
            self.output_history_open = false;
        }
        cx.notify();
    }

    fn output_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = if self.shell.problems { self.problem_rows().len() } else { self.output().len() };
        if n == 0 {
            return;
        }
        self.output_sel = (self.output_sel as isize + delta).clamp(0, n as isize - 1) as usize;
        self.output_scroll.scroll_to_item(self.output_sel, ScrollStrategy::Top);
        cx.notify();
    }

    fn output_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shell.problems {
            return self.open_problem(self.output_sel, window, cx);
        }
        let Some((file, row, _)) = self.output().get(self.output_sel).and_then(|l| l.loc.clone()) else { return };
        let root = self.root(cx);
        self.open_file(resolve(&root, &file), Some(row), false, window, cx);
    }

    fn on_focus_editor(&mut self, _: &FocusEditor, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_active(window, cx);
    }

    /// Once the window has settled (going in and out of full screen takes a moment).
    fn clear_native_bar(&mut self, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        self.native_bar_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(900)).await;
            #[cfg(target_os = "macos")]
            this.update(cx, |_, _| crate::native_bar::clear()).ok();
            #[cfg(not(target_os = "macos"))]
            let _ = this;
        }));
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

    fn set_diffs_changes_only(&mut self, on: bool, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            match &tab.kind {
                TabKind::Diff(d) => d.update(cx, |d, cx| d.set_changes_only(on, cx)),
                TabKind::DiffEdit(d) => d.update(cx, |d, cx| d.right.update(cx, |r, cx| r.set_changes_only(on, cx))),
                TabKind::Pr(p) => p.update(cx, |p, cx| p.diff_changes_only(on, cx)),
                TabKind::Commit(c) => {
                    if let Some(d) = c.read(cx).side.diff.clone() {
                        d.update(cx, |d, cx| d.set_changes_only(on, cx));
                    }
                    for e in c.read(cx).editors(cx) {
                        e.update(cx, |e, cx| e.set_changes_only(on, cx));
                    }
                }
                _ => {}
            }
        }
    }

    fn set_diffs_inline(&mut self, on: bool, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            match &tab.kind {
                TabKind::Diff(d) => d.update(cx, |d, cx| d.set_inline(on, cx)),
                TabKind::DiffEdit(d) => d.update(cx, |d, cx| d.set_inline(on, cx)),
                TabKind::Pr(p) => p.update(cx, |p, cx| p.diff_inline(on, cx)),
                TabKind::Commit(c) => {
                    if let Some(d) = c.read(cx).side.diff.clone() {
                        d.update(cx, |d, cx| d.set_inline(on, cx));
                    }
                    if let Some(d) = c.read(cx).side.edit.clone() {
                        d.update(cx, |d, cx| d.set_inline(on, cx));
                    }
                }
                _ => {}
            }
        }
    }

    fn toggle_blame(&mut self, _: &ToggleBlame, _: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active.and_then(|a| self.tabs.get(a)) else { return };
        match &tab.kind {
            TabKind::Editor(e) => {
                let on = e.update(cx, |e, cx| {
                    e.blame_gutter = !e.blame_gutter;
                    cx.notify();
                    e.blame_gutter
                });
                self.blame_default = on;
            }
            TabKind::Diff(d) => {
                let on = d.update(cx, |d, cx| {
                    d.toggle_blame(cx);
                    d.show_blame
                });
                self.blame_default = on;
            }
            TabKind::DiffEdit(d) => {
                let on = !d.read(cx).right.read(cx).blame_gutter;
                d.update(cx, |d, cx| d.set_blame(on, cx));
                self.blame_default = on;
            }
            TabKind::Commit(_) | TabKind::Terminal(_) | TabKind::Merge(_) | TabKind::Preview(_) | TabKind::Db(_) | TabKind::Api(_) | TabKind::Note(_) | TabKind::Container(_) | TabKind::Git(_) | TabKind::GitPart(_) | TabKind::Pr(_) => {}
        }
        self.settings.blame_default = self.blame_default;
        self.settings.save();
    }

    fn zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.font_size = if delta == 0. { 12. } else { (self.font_size + delta).clamp(8., 32.) };
        let size = self.font_size;
        for tab in &self.tabs {
            let eds: Vec<Entity<Editor>> = match &tab.kind {
                TabKind::Editor(e) => vec![e.clone()],
                TabKind::DiffEdit(d) => vec![d.read(cx).left.clone(), d.read(cx).right.clone()],
                TabKind::Diff(d) => {
                    d.update(cx, |d, cx| {
                        d.font_size = size;
                        cx.notify();
                    });
                    vec![]
                }
                TabKind::Commit(c) => {
                    let (diff, edit) = c.update(cx, |c, _| {
                        c.side.font_size = size;
                        (c.side.diff.clone(), c.side.edit.clone())
                    });
                    if let Some(d) = diff {
                        d.update(cx, |d, cx| {
                            d.font_size = size;
                            cx.notify();
                        });
                    }
                    edit.map(|e| vec![e.read(cx).left.clone(), e.read(cx).right.clone()]).unwrap_or_default()
                }
                TabKind::Pr(v) => {
                    let diff = v.update(cx, |v, _| {
                        v.font_size = size;
                        v.diff.clone()
                    });
                    if let Some(d) = diff {
                        d.update(cx, |d, cx| {
                            d.font_size = size;
                            cx.notify();
                        });
                    }
                    vec![]
                }
                // The Git page's diff beside its lists, staged (read-only) or not (editable).
                TabKind::Git(g) => {
                    let (diff, edit) = g.update(cx, |g, _| {
                        g.font_size = size;
                        (g.diff.clone(), g.edit.clone())
                    });
                    if let Some(d) = diff {
                        d.update(cx, |d, cx| {
                            d.font_size = size;
                            cx.notify();
                        });
                    }
                    edit.map(|e| vec![e.read(cx).left.clone(), e.read(cx).right.clone()]).unwrap_or_default()
                }
                TabKind::Container(v) => {
                    v.update(cx, |v, cx| v.set_font_size(size, cx));
                    vec![]
                }
                TabKind::Terminal(t) => {
                    t.update(cx, |t, cx| {
                        t.font_size = size;
                        cx.notify();
                    });
                    vec![]
                }
                // A rendered page's text follows the code text size.
                TabKind::Preview(v) => {
                    v.update(cx, |v, cx| v.set_font_size(size, cx));
                    vec![]
                }
                _ => vec![],
            };
            for e in eds {
                e.update(cx, |e, cx| {
                    e.font_size = size;
                    cx.notify();
                });
            }
        }
        self.settings.font_size = size;
        self.settings.save();
        self.flash(format!("Font size {size}"), false, cx);
    }

    fn format_file(&mut self, _: &FormatFile, _: &mut Window, cx: &mut Context<Self>) {
        // In a query tab: the SQL in its editor.
        if let Some(TabKind::Db(v)) = self.active.and_then(|a| self.tabs.get(a)).map(|t| &t.kind) {
            return match v.clone().update(cx, |v, cx| v.format_sql(cx)) {
                Ok(()) => self.flash("Formatted the SQL".into(), false, cx),
                Err(e) => self.flash(e, true, cx),
            };
        }
        let Some(ed) = self.active_editor() else { return self.flash("Open a file to format it".into(), true, cx) };
        let (Some(path), text) = (ed.read(cx).path.clone(), ed.read(cx).text()) else { return };
        let root = self.root(cx);
        let task = cx.background_executor().spawn(async move { tools::format(&root, &path, &text) });
        self.flash("Formatting…".into(), false, cx);
        self.tool_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |ws, cx| match result {
                Ok((formatted, tool)) => {
                    ed.update(cx, |ed, cx| ed.apply_format(&formatted, cx));
                    ws.flash(format!("Formatted with {tool}"), false, cx);
                }
                Err(e) => {
                    let first = e.lines().next().unwrap_or("").to_string();
                    ws.show_output("format".into(), &e, true, cx);
                    ws.flash(first, true, cx);
                }
            })
            .ok();
        }));
    }

    fn lint(&mut self, whole_project: bool, cx: &mut Context<Self>) {
        let root = self.root(cx);
        let target = if whole_project { None } else { self.active_editor().and_then(|e| e.read(cx).path.clone()) };
        if let Some(ed) = self.active_editor()
            && ed.read(cx).buf.is_dirty()
        {
            ed.update(cx, |e, cx| e.save(cx)).ok();
        }
        self.flash("Linting…".into(), false, cx);
        let task = cx.background_executor().spawn(async move { tools::lint(&root, target.as_deref()) });
        self.tool_task = Some(cx.spawn(async move |this, cx| {
            let out = task.await;
            this.update(cx, |ws, cx| {
                let text = format!("{}{}", out.stdout, out.stderr);
                let problems = text.lines().filter(|l| util::parse_location(l).is_some() || l.trim_start().split(':').next().is_some_and(|n| n.parse::<usize>().is_ok())).count();
                ws.show_output(out.tool.clone(), &text, !out.ok, cx);
                ws.flash(if out.ok && problems == 0 { format!("{}: no problems", out.tool) } else { format!("{}: {problems} problem lines", out.tool) }, !out.ok, cx);
            })
            .ok();
        }));
    }

    fn run_shell(&mut self, line: String, cx: &mut Context<Self>) {
        let root = self.root(cx);
        self.flash(format!("$ {line}"), false, cx);
        let task = cx.background_executor().spawn(async move { tools::shell(&root, &line) });
        self.tool_task = Some(cx.spawn(async move |this, cx| {
            let out = task.await;
            this.update(cx, |ws, cx| {
                let text = format!("{}{}", out.stdout, out.stderr);
                ws.show_output(format!("$ {}", out.tool), &text, !out.ok, cx);
                ws.flash(format!("$ {} — {}", out.tool, if out.ok { "ok" } else { "failed" }), !out.ok, cx);
                ws.refresh_all_status(cx);
            })
            .ok();
        }));
    }

    fn show_keys(&mut self, cx: &mut Context<Self>) {
        self.show_output("Key bindings (also in the ⌨ sidebar tab)".into(), &keymap::as_text(), false, cx);
    }

    /// Which of Files, Search and Outline the sidebar item opens: the one in use, else Files.
    fn code_side(&self) -> Side {
        if matches!(self.side, Side::Files | Side::Search | Side::Outline | Side::Usages) {
            self.code_tab.set(self.side);
        }
        self.code_tab.get()
    }

    /// Files | Search | Outline over the panel shown, in the same style as Settings' tabs.
    fn with_code_tabs(&self, panel: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let tab = |id: &'static str, label: &'static str, side: Side, ws: &Self, cx: &mut Context<Self>| {
            let on = ws.side == side;
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .px(px(10.))
                .py(px(4.))
                .cursor_pointer()
                .border_b_2()
                .border_color(if on { theme::accent() } else { gpui::transparent_black() })
                .text_color(if on { theme::fg_bright() } else { theme::fg_dim() })
                .hover(|s| s.text_color(theme::fg_bright()))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.side = side;
                    ws.focus_sidebar(window, cx);
                }))
                .child(label)
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(4.))
                    .px(px(8.))
                    .pt(px(6.))
                    .text_size(px(12.))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(tab("side-tab-files", "Files", Side::Files, self, cx))
                    .child(tab("side-tab-search", "Search", Side::Search, self, cx))
                    .child(tab("side-tab-outline", "Outline", Side::Outline, self, cx))
                    // Only once something was looked for.
                    .children(self.usages.read(cx).used().then(|| tab("side-tab-usages", "Usages", Side::Usages, self, cx))),
            )
            .child(div().flex_1().min_h_0().child(panel))
            .into_any_element()
    }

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

    fn show_keys_panel(&mut self, _: &ShowKeysPanel, window: &mut Window, cx: &mut Context<Self>) {
        self.side = Side::Keys;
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

    /// ⌘⇧+ / ⌘⇧− / ⌘⇧0: zoom the interface (panels, tabs, bars), leaving code text as it is.
    fn ui_zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        use crate::settings::{UI_ZOOM_MAX, UI_ZOOM_MIN, UI_ZOOM_STEP};
        let next = if delta == 0. { 1. } else { ((ui::scale() + delta * UI_ZOOM_STEP) * 10.).round() / 10. };
        ui::set_scale(next.clamp(UI_ZOOM_MIN, UI_ZOOM_MAX));
        self.settings.save();
        self.flash(format!("Interface {}%", (ui::scale() * 100.).round()), false, cx);
        cx.refresh_windows();
    }

    fn set_theme(&mut self, t: theme::Theme, cx: &mut Context<Self>) {
        theme::set(t);
        theme::sync_kit(cx);
        self.settings.save();
        cx.refresh_windows();
    }

    fn show_settings(&mut self, _: &ShowSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.side = Side::Settings;
        self.focus_sidebar(window, cx);
    }

    /// General · Shortcuts, at the top of both Settings tabs.
    fn render_settings_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |id: &'static str, label: &'static str, side: Side, ws: &Self, cx: &mut Context<Self>| {
            let on = ws.side == side;
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .px(px(10.))
                .py(px(4.))
                .cursor_pointer()
                .border_b_2()
                .border_color(if on { theme::accent() } else { gpui::transparent_black() })
                .text_color(if on { theme::fg_bright() } else { theme::fg_dim() })
                .hover(|s| s.text_color(theme::fg_bright()))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.side = side;
                    ws.focus_sidebar(window, cx);
                }))
                .child(label)
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(div().flex().items_center().h(px(35.)).px(px(15.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child("Settings"))
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .px(px(8.))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(tab("settings-tab-general", "General", Side::Settings, self, cx))
                    .child(tab("settings-tab-shortcuts", "Shortcuts", Side::Keys, self, cx))
                    .child(tab("settings-tab-sync", "Sync", Side::Sync, self, cx)),
            )
    }

    /// Settings' Layout: the views in an icon bar or in the title bar, and where the spaces go
    /// (the window's edge only with the views in the title bar, so the two aren't both there).
    fn render_layout_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::settings::SpacesAt;
        let top = self.settings.nav_top;
        let at = self.spaces_at();
        let choice = |id: &'static str, label: &'static str, on: bool, enabled: bool, tip: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_1()
                .py(px(3.))
                .text_center()
                .rounded(px(4.))
                .tooltip(ui::tooltip(tip))
                .when(on, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                .when(!on && enabled, |d| d.cursor_pointer().text_color(theme::fg_dim()).hover(|s| s.bg(theme::hover())))
                .when(!enabled, |d| d.text_color(theme::fg_muted()).opacity(0.45))
                .child(label)
        };
        let group = |label: &'static str| div().px(px(14.)).pt(px(6.)).pb(px(3.)).text_size(px(10.)).text_color(theme::fg_muted()).child(label);
        let row = || div().flex().gap(px(2.)).mx(px(14.)).p(px(2.)).rounded(px(5.)).border_1().border_color(theme::border_input());
        let spaces = |at_: SpacesAt, id: &'static str, label: &'static str, tip: &'static str, cx: &mut Context<Self>| {
            let enabled = at_ != SpacesAt::Outer || top;
            choice(id, label, at == at_, enabled, tip).when(enabled, |d| {
                d.on_click(cx.listener(move |ws, _, _, cx| {
                    ws.settings.spaces = at_;
                    ws.settings.save();
                    cx.notify();
                }))
            })
        };
        div()
            .flex()
            .flex_col()
            .child(group("Views"))
            .child(
                row()
                    .child(choice("nav-side", "Icon bar", !top, true, "Files, Git, Data… as icons on the window's edge").on_click(cx.listener(|ws, _, _, cx| ws.set_nav_top(false, cx))))
                    .child(choice("nav-top", "Title bar", top, true, "Files, Git, Data… as tabs in the title bar; the sidebar only shows what's in them").on_click(cx.listener(|ws, _, _, cx| ws.set_nav_top(true, cx)))),
            )
            .child(group("Spaces"))
            .child(
                row()
                    .child(spaces(SpacesAt::Inner, "spaces-inner", "Inner", "A strip beside the sidebar, on the editor's side", cx))
                    .child(spaces(SpacesAt::Outer, "spaces-outer", "Outer", if top { "A strip on the window's edge, beside the sidebar" } else { "On the window's edge: with the views in the title bar (the icon bar is there now)" }, cx))
                    .child(spaces(SpacesAt::Bottom, "spaces-bottom", "Bottom", "A row at the bottom of the sidebar", cx)),
            )
            .into_any_element()
    }

    /// The views in the title bar or in the icon bar. Spaces on the window's edge go beside the
    /// sidebar on the editor's side while the icon bar is there (`spaces_at`), and come back.
    fn set_nav_top(&mut self, top: bool, cx: &mut Context<Self>) {
        self.settings.nav_top = top;
        self.settings.save();
        cx.notify();
    }

    /// The Settings panel: theme, interface and code zoom, where the sidebar goes.
    fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let section = |title: &str| div().px(px(12.)).pt(px(14.)).pb(px(6.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_muted()).child(title.to_string());
        let current = theme::current();
        let theme_row = div()
            .id("theme-pick")
            .debug_selector(|| "theme-pick".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .mx(px(6.))
            .px(px(8.))
            .rounded(px(4.))
            .border_1()
            .border_color(theme::border_input())
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()))
            .tooltip(ui::tooltip("Every theme: ↑↓ shows each one on the whole window, Enter keeps it (:theme)"))
            .on_click(cx.listener(|ws, _, window, cx| ws.open_theme_picker(window, cx)))
            .child(crate::theme_preview::chip(current))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(theme::fg_bright()).child(current.label()))
            .child(ui::small_icon("chevron-down", theme::fg_muted()).size(px(12.)));
        // A label, then − value + (clicking the value resets it), then its shortcut.
        let stepper = |id: &'static str, label: &'static str, value: String, keys: &'static str, cx: &mut Context<Self>, f: fn(&mut Self, f32, &mut Context<Self>)| {
            let button = |sub: &'static str, icon: &'static str, delta: f32, cx: &mut Context<Self>| {
                let bid = format!("{id}-{sub}");
                div()
                    .id(SharedString::from(bid.clone()))
                    .debug_selector(move || bid)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(22.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme::border_input())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(move |ws, _, _, cx| f(ws, delta, cx)))
                    .child(ui::small_icon(icon, theme::fg()))
            };
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .px(px(14.))
                .py(px(5.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().text_color(theme::fg()).child(label))
                        .child(button("minus", "minus", -1., cx))
                        .child(
                            div()
                                .id(id)
                                .w(px(46.))
                                .text_center()
                                .cursor_pointer()
                                .text_color(theme::fg_bright())
                                .tooltip(ui::tooltip("Click to reset"))
                                .on_click(cx.listener(move |ws, _, _, cx| f(ws, 0., cx)))
                                .child(value),
                        )
                        .child(button("plus", "plus", 1., cx)),
                )
                .child(div().text_size(px(10.)).text_color(theme::fg_muted()).child(crate::keybindings::shown(keys)))
        };
        let right = self.settings.sidebar_right;
        let side_choice = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_1()
                .py(px(3.))
                .text_center()
                .rounded(px(4.))
                .cursor_pointer()
                .when(on, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                .when(!on, |d| d.text_color(theme::fg_dim()).hover(|s| s.bg(theme::hover())))
                .on_click(cx.listener(move |ws, _, w, cx| {
                    if ws.settings.sidebar_right != (id == "sidebar-right") {
                        ws.toggle_sidebar_side(&ToggleSidebarSide, w, cx);
                    }
                }))
                .child(label)
        };
        let all = div()
            .id("settings-panel")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(self.render_settings_tabs(cx))
            .child(section("Theme"))
            .child(theme_row)
            .child(section("Zoom"))
            .child(stepper("ui-zoom", "Interface", format!("{}%", (ui::scale() * 100.).round()), "Panels, tabs and bars · ⌘⇧+  ⌘⇧−  ⌘⇧0", cx, Self::ui_zoom))
            .child(stepper("code-zoom", "Code text", format!("{}", self.font_size), "Editors, diffs and terminals · ⌘+  ⌘−", cx, Self::zoom))
            .child(section("Layout"))
            .child(self.render_layout_settings(cx))
            .child(section("Sidebar"))
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .mx(px(14.))
                    .p(px(2.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(theme::border_input())
                    .child(side_choice("sidebar-left", "Left", !right, cx))
                    .child(side_choice("sidebar-right", "Right", right, cx)),
            )
            .child(div().px(px(14.)).pt(px(3.)).text_size(px(10.)).text_color(theme::fg_muted()).child(crate::keybindings::shown("⌘K ⌘B")))
            .child(section("Editor"))
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .mx(px(14.))
                    .p(px(2.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(theme::border_input())
                    .child(div().flex_1().py(px(3.)).pl(px(6.)).text_color(theme::fg_dim()).child("Sticky scroll"))
                    .children([("sticky-on", "On", true), ("sticky-off", "Off", false)].map(|(id, label, on)| {
                        let lit = crate::editor::sticky_scroll() == on;
                        div()
                            .id(id)
                            .debug_selector(move || id.to_string())
                            .px(px(12.))
                            .py(px(3.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .when(lit, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                            .when(!lit, |d| d.text_color(theme::fg_dim()).hover(|s| s.bg(theme::hover())))
                            .on_click(cx.listener(move |ws, _, _, cx| ws.set_sticky_scroll(on, cx)))
                            .child(label)
                    })),
            )
            .child(div().px(px(14.)).pt(px(3.)).text_size(px(10.)).text_color(theme::fg_muted()).child("The function, class or heading you're in stays at the top · :sticky"))
            .child(section("Markdown"))
            .child(self.render_md_settings(cx))
            .child(section("Shortcuts"))
            .child(
                div()
                    .id("open-shortcuts")
                    .mx(px(14.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme::border_input())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.side = Side::Keys;
                        ws.focus_sidebar(window, cx);
                    }))
                    .child(crate::keybindings::shown("Keyboard shortcuts…  (⌘K ⌘S)")),
            );
        // The version and its updates stay in view, whatever is scrolled above them.
        div().flex().flex_col().size_full().child(all).child(self.render_update_settings(cx))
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
                            crate::open_window(crate::system::canonical(&dir).unwrap_or(dir), cx);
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
            TabKind::Commit(c) => c.read(cx).is_dirty(cx),
            _ => false,
        });
        if dirty {
            return self.flash("Save or close unsaved files before switching folders".into(), true, cx);
        }
        let dir = crate::system::canonical(&dir).unwrap_or(dir);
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
                TabKind::Commit(c) => c.read(cx).editors(cx).into_iter().find(|e| e.read(cx).path.as_ref() == Some(path)),
                _ => None,
            });
            let result = match open {
                // Open files are edited in place (undoable with ⌘Z) and saved.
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

    /// Auto save: one second after the last edit, like VS Code's "afterDelay".
    fn schedule_autosave(&mut self, editor: Entity<Editor>, cx: &mut Context<Self>) {
        if !self.settings.autosave || !editor.read(cx).buf.is_dirty() {
            return;
        }
        let id = editor.entity_id();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1000)).await;
            this.update(cx, |ws, cx| {
                ws.autosave_tasks.remove(&id);
                if !ws.settings.autosave || !editor.read(cx).buf.is_dirty() {
                    return;
                }
                // Another program changed it: asks once which version stays, instead of writing over it.
                if editor.read(cx).changed_on_disk() {
                    if ws.ask.is_none() && ws.pending_ask.is_none() {
                        ws.ask_overwrite(editor.clone(), None, cx);
                    }
                    return;
                }
                ws.autosave_now(editor.clone(), cx);
            })
            .ok();
        });
        self.autosave_tasks.insert(id, task);
    }

    /// Writes an edited file by itself, formatted first when that's on. Text that can't be
    /// formatted now (half typed, no formatter) is saved as it is.
    fn autosave_now(&mut self, editor: Entity<Editor>, cx: &mut Context<Self>) {
        let e = editor.read(cx);
        // Not over a selection or several cursors, nor right after ⌘Z: it would do again what was
        // just undone.
        let busy = !e.buf.sel.is_empty() || !e.buf.extra.is_empty() || e.buf.can_redo();
        let path = e.path.clone().filter(|p| self.settings.format_on_save && !busy && tools::can_format(p));
        let Some(path) = path else { return self.autosave_write(&editor, cx) };
        let (root, text, version) = (self.root(cx), e.text(), e.buf.version());
        let id = editor.entity_id();
        let kind = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        let task = cx.background_executor().spawn(async move { tools::format(&root, &path, &text) });
        let task = cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |ws, cx| {
                // Typed in meanwhile: that edit has its own save coming.
                if editor.read(cx).buf.version() != version {
                    return;
                }
                match result {
                    Ok((formatted, _)) if editor.read(cx).buf.sel.is_empty() => {
                        editor.update(cx, |e, cx| e.apply_format_typing(&formatted, cx));
                    }
                    // A missing formatter is said once; a file half typed is no news.
                    Err(e) if !e.contains(" failed:\n") && !e.starts_with("Can't") && ws.format_told.insert(kind) => {
                        ws.flash(format!("Saved without formatting. {}", e.lines().next().unwrap_or("")), true, cx);
                    }
                    _ => {}
                }
                ws.autosave_write(&editor, cx);
            })
            .ok();
        });
        self.autosave_tasks.insert(id, task);
    }

    fn autosave_write(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        // (Formatting was an edit: the save it asked for is this one.)
        self.autosave_tasks.remove(&editor.entity_id());
        match editor.update(cx, |e, cx| e.save(cx)) {
            Ok(()) => {
                if let Some(p) = editor.read(cx).path.clone() {
                    self.repo_for(&p, cx).update(cx, |r, cx| r.refresh_status(cx));
                }
            }
            Err(e) => self.flash(format!("Auto save failed: {e}"), true, cx),
        }
        cx.notify();
    }

    /// Word wrap for every code editor (all windows).
    fn set_word_wrap(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.word_wrap = on;
        self.settings.save();
        crate::editor::set_word_wrap(on);
        self.flash(format!("Word wrap {}", if on { "on — long lines continue on the next row" } else { "off" }), false, cx);
        cx.refresh_windows();
    }

    /// The minimap beside code files (all windows).
    fn set_minimap(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.minimap = on;
        self.settings.save();
        crate::editor::set_minimap(on);
        self.flash(format!("Minimap {}", if on { "on" } else { "off" }), false, cx);
        cx.refresh_windows();
    }

    /// Sticky scroll in every code editor (all windows).
    fn set_sticky_scroll(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.sticky_scroll = on;
        self.settings.save();
        crate::editor::set_sticky_scroll(on);
        self.flash(format!("Sticky scroll {}", if on { "on" } else { "off" }), false, cx);
        cx.refresh_windows();
    }

    fn toggle_word_wrap(&mut self, _: &ToggleWordWrap, _: &mut Window, cx: &mut Context<Self>) {
        let on = !crate::editor::word_wrap();
        self.set_word_wrap(on, cx);
    }

    fn set_update_checks(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.updates = on;
        self.settings.save();
        self.flash(format!("Looking for new versions {}", if on { "on (at launch and daily)" } else { "off (:update looks now)" }), false, cx);
    }

    fn set_autosave(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.autosave = on;
        self.settings.save();
        if !on {
            self.autosave_tasks.clear();
        }
        self.flash(format!("Auto save {}", if on { "on" } else { "off" }), false, cx);
    }

    // ------------------------------------------------------------ diagnostics

    /// Lints a saved/opened file, and type-checks its TypeScript project.
    fn check_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if std::env::var_os("OSKL_DEBUG").is_some() {
            eprintln!("[oskl] check_file {} (checks on: {})", path.display(), self.settings.checks);
        }
        if !self.settings.checks || crate::diagnostics::is_dependency(&path) {
            return;
        }
        let root = self.root(cx);
        let (r, p) = (root.clone(), path.clone());
        let task = cx.background_executor().spawn(async move { crate::diagnostics::lint_file(&r, &p) });
        let key = path.clone();
        self.lint_tasks.insert(
            key.clone(),
            cx.spawn(async move |this, cx| {
                let result = task.await;
                if std::env::var_os("OSKL_DEBUG").is_some() {
                    eprintln!("[oskl] lint {}: {:?}", key.display(), result.as_ref().map(|r| r.as_ref().map(|(t, d)| (t.clone(), d.len()))));
                }
                this.update(cx, |ws, cx| {
                    ws.lint_tasks.remove(&key);
                    match result {
                        Some(Ok((_, diags))) => {
                            let key = crate::system::canonical(&key).unwrap_or(key.clone());
                            ws.lint_diags.insert(key, diags);
                            ws.push_diagnostics(cx);
                        }
                        Some(Err(e)) => ws.flash(e, true, cx),
                        None => {}
                    }
                })
                .ok();
            }),
        );
        if crate::diagnostics::is_typescript(&path) {
            self.typecheck(path, cx);
        }
    }

    /// JSON / YAML: checked as you type (built in, no tools needed).
    fn check_data_file(&mut self, editor: Entity<Editor>, delay: Duration, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path.clone() else { return };
        let Some(kind) = crate::datafiles::kind(&path) else { return };
        let id = editor.entity_id();
        let text = editor.read(cx).text();
        let task = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let diags = cx.background_executor().spawn(async move { crate::datafiles::check(kind, &text) }).await;
            this.update(cx, |ws, cx| {
                ws.data_tasks.remove(&id);
                let key = crate::system::canonical(&path).unwrap_or(path.clone());
                ws.data_diags.insert(key, diags);
                ws.push_diagnostics(cx);
            })
            .ok();
        });
        self.data_tasks.insert(id, task);
    }

    fn typecheck(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.tsc_running {
            // One check at a time; run once more afterwards with the latest file.
            self.tsc_again = Some(path);
            return;
        }
        self.tsc_running = true;
        cx.notify();
        let root = self.root(cx);
        let task = cx.background_executor().spawn(async move { crate::diagnostics::typecheck(&root, &path) });
        self.tsc_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            if std::env::var_os("OSKL_DEBUG").is_some() {
                eprintln!("[oskl] tsc: {:?}", result.as_ref().map(|r| r.as_ref().map(|m| m.iter().map(|(p, d)| (p.display().to_string(), d.len())).collect::<Vec<_>>())));
            }
            this.update(cx, |ws, cx| {
                ws.tsc_running = false;
                match result {
                    Some(Ok(mut map)) => {
                        map.retain(|p, _| !crate::diagnostics::is_dependency(p));
                        ws.ts_diags = map;
                        ws.push_diagnostics(cx);
                    }
                    Some(Err(e)) => ws.flash(e, true, cx),
                    None => {}
                }
                if let Some(next) = ws.tsc_again.take() {
                    ws.typecheck(next, cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn diags_for(&self, path: &Path) -> Vec<Diag> {
        let key = crate::system::canonical(&path).unwrap_or(path.to_path_buf());
        let mut out: Vec<Diag> = self.lint_diags.get(&key).into_iter().chain(self.ts_diags.get(&key)).chain(self.data_diags.get(&key)).flatten().cloned().collect();
        out.sort_by_key(|d| (d.row, d.col, d.severity));
        out
    }

    fn push_diagnostics(&mut self, cx: &mut Context<Self>) {
        let editors: Vec<Entity<Editor>> = self
            .tabs
            .iter()
            .flat_map(|t| match &t.kind {
                TabKind::Editor(e) => vec![e.clone()],
                TabKind::DiffEdit(d) => vec![d.read(cx).right.clone()],
                TabKind::Commit(c) => c.read(cx).editors(cx),
                _ => Vec::new(),
            })
            .collect();
        for e in editors {
            let Some(path) = e.read(cx).path.clone() else { continue };
            let diags = self.diags_for(&path);
            e.update(cx, |e, cx| e.set_diagnostics(diags, cx));
        }
        cx.notify();
    }

    fn problem_counts(&self) -> (usize, usize) {
        let all = self.lint_diags.values().chain(self.ts_diags.values()).chain(self.data_diags.values()).flatten();
        all.fold((0, 0), |(e, w), d| match d.severity {
            Severity::Error => (e + 1, w),
            _ => (e, w + 1),
        })
    }

    // ------------------------------------------------------------ command line

    fn command_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cmd(CmdMode::Command, "", window, cx);
    }

    fn go_to_line(&mut self, _: &GoToLine, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cmd(CmdMode::Command, "", window, cx);
        self.flash("Type a line number and press Enter".into(), false, cx);
    }

    fn on_run_shell(&mut self, _: &RunShell, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cmd(CmdMode::Command, "!", window, cx);
    }

    fn find_file(&mut self, _: &FindFile, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cmd(CmdMode::Files, "", window, cx);
    }

    fn find_in_file(&mut self, _: &FindInFile, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(false, window, cx);
    }

    fn find_replace_in_file(&mut self, _: &FindReplaceInFile, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(true, window, cx);
    }

    fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A comparison has its own search, over every file's changes.
        if let Some(TabKind::Commit(c)) = self.active.map(|ix| &self.tabs[ix].kind)
            && (c.read(cx).side.diff.is_some() || c.read(cx).side.edit.is_some())
        {
            return c.clone().update(cx, |c, cx| c.focus_search(window, cx));
        }
        let diff = self.active.and_then(|ix| match &self.tabs[ix].kind {
            TabKind::Diff(d) => Some(d.clone()),
            _ => None,
        });
        let page = self.active.and_then(|ix| match &self.tabs[ix].kind {
            TabKind::Preview(p) if p.read(cx).kind == preview::Kind::Markdown => Some(p.downgrade()),
            _ => None,
        });
        let term = self.active.and_then(|ix| match &self.tabs[ix].kind {
            TabKind::Terminal(t) => Some(t.downgrade()),
            TabKind::Container(v) => v.read(cx).log().map(|t| t.downgrade()),
            _ => None,
        });
        let answer = self.active.and_then(|ix| match &self.tabs[ix].kind {
            TabKind::Api(v) => v.read(cx).answer_editor(),
            _ => None,
        });
        let target = match (term, page, diff, answer.or_else(|| self.active_editor())) {
            (Some(t), ..) => FindOn::Terminal(t),
            (_, Some(p), ..) => FindOn::Page(p),
            (_, _, Some(d), _) => FindOn::Diff(d.downgrade()),
            (_, _, None, Some(ed)) => FindOn::Editor(ed.downgrade()),
            _ => return self.flash("Open a file to search in it".into(), true, cx),
        };
        if self.cmd_mode.is_some() {
            self.cancel_cmd(window, cx);
        }
        if self.find_on.as_ref().is_some_and(|(_, old)| old.id() != target.id()) {
            self.find.update(cx, |f, cx| f.close(cx));
        }
        self.find_on = Some((self.focused_pane, target.clone()));
        match target {
            FindOn::Editor(ed) => {
                if let Some(ed) = ed.upgrade() {
                    self.find.update(cx, |f, cx| f.open(ed, replace, window, cx));
                }
            }
            FindOn::Diff(d) => {
                if let Some(d) = d.upgrade() {
                    self.find.update(cx, |f, cx| f.open_diff(d, window, cx));
                }
            }
            FindOn::Page(p) => self.find.update(cx, |f, cx| f.open_read_only(crate::findbar::ReadOnly::Page(p), window, cx)),
            FindOn::Terminal(t) => self.find.update(cx, |f, cx| f.open_read_only(crate::findbar::ReadOnly::Terminal(t), window, cx)),
        }
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, on)) = self.find_on.take() else { return };
        self.find.update(cx, |f, cx| f.close(cx));
        match on {
            FindOn::Editor(ed) => {
                if let Some(ed) = ed.upgrade() {
                    window.focus(&ed.read(cx).focus_target(cx), cx);
                }
            }
            FindOn::Diff(d) => {
                if let Some(d) = d.upgrade() {
                    window.focus(&d.read(cx).focus_target(cx), cx);
                }
            }
            FindOn::Page(p) => {
                if let Some(p) = p.upgrade() {
                    window.focus(&p.read(cx).focus_target(cx), cx);
                }
            }
            FindOn::Terminal(t) => {
                if let Some(t) = t.upgrade() {
                    window.focus(&t.read(cx).focus_target(cx), cx);
                }
            }
        }
        cx.notify();
    }

    /// The pane the find bar is showing on, while what it searches is still that pane's
    /// visible item (a file, the editable side of a diff, a merge result, or a diff).
    fn find_target(&self, cx: &App) -> Option<usize> {
        let (pane, on) = self.find_on.as_ref()?;
        let active = self.pane(*pane)?.active.and_then(|t| self.tab_ix(t))?;
        let ok = match (&self.tabs[active].kind, on) {
            (TabKind::Diff(d), FindOn::Diff(w)) => d.entity_id() == w.entity_id(),
            (TabKind::Preview(p), FindOn::Page(w)) => p.entity_id() == w.entity_id(),
            (TabKind::Terminal(t), FindOn::Terminal(w)) => t.entity_id() == w.entity_id(),
            (TabKind::Container(v), FindOn::Terminal(w)) => v.read(cx).log().is_some_and(|t| t.entity_id() == w.entity_id()),
            (TabKind::Editor(e), FindOn::Editor(w)) => e.entity_id() == w.entity_id(),
            (TabKind::Api(v), FindOn::Editor(w)) => v.read(cx).answer_editor().is_some_and(|e| e.entity_id() == w.entity_id()),
            (TabKind::DiffEdit(_), FindOn::Editor(w)) => self.diff_edit_right(active).is_some_and(|e| e.entity_id() == w.entity_id()),
            (TabKind::Merge(m), FindOn::Editor(w)) => self.merge_results.iter().any(|(v, e)| v == m && e.entity_id() == w.entity_id()),
            _ => false,
        };
        ok.then_some(*pane)
    }

    fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.find_target(cx).is_some() && self.find.read(cx).has_query(cx) {
            return self.find.update(cx, |f, cx| f.step(forward, cx));
        }
        let Some(query) = self.last_search.clone() else { return };
        let Some(ed) = self.active_editor() else { return };
        ed.update(cx, |ed, cx| {
            let r = ed.buf.sel.range();
            let from = if forward { r.end } else { r.start };
            ed.search = Some(query.clone());
            if let Some(m) = ed.buf.find(&query, from, forward) {
                ed.select_range(m, cx);
            }
        });
    }

    fn open_cmd(&mut self, mode: CmdMode, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.cmd_mode.is_none() {
            self.return_focus = window.focused(cx);
        }
        self.cmd_mode = Some(mode);
        self.hist_ix = None;
        if matches!(mode, CmdMode::Command) {
            let root = self.git_root(cx);
            self.branches = git::branches(&root);
        }
        self.cmd.update(cx, |c, cx| {
            c.placeholder = match mode {
                CmdMode::Command => "command — try w, format, commit <msg>, checkout <branch>, !<shell>, 42 (go to line)".into(),
                CmdMode::Search => "search in file".into(),
                CmdMode::Files => "file name (append :line to jump), or start with : for a command".into(),
                CmdMode::Buffers => "files open in this pane".into(),
                CmdMode::Symbols => "symbol in this file (a function, class, type…)".into(),
                CmdMode::Themes => "theme".into(),
            };
            c.set_text(text, cx);
            window.focus(&c.focus_target(cx), cx);
        });
        self.update_items(cx);
        cx.notify();
    }

    fn close_cmd(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cmd_mode = None;
        self.cmd_items.clear();
        if let Some(f) = self.return_focus.take() {
            window.focus(&f, cx);
        } else {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    fn on_cmd_event(&mut self, ev: &EditorEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = self.cmd_mode else { return };
        match ev {
            EditorEvent::Changed => {
                // The title bar's "Go to file or command" box: a leading ":" makes it the command line.
                let typed = self.cmd.read(cx).text();
                if mode == CmdMode::Files && let Some(rest) = typed.strip_prefix(':') {
                    let rest = rest.to_string();
                    return self.open_cmd(CmdMode::Command, &rest, window, cx);
                }
                // An "@" first asks for a symbol of this file instead.
                if mode == CmdMode::Files && let Some(rest) = typed.strip_prefix('@') {
                    let rest = rest.to_string();
                    return self.open_cmd(CmdMode::Symbols, &rest, window, cx);
                }
                self.update_items(cx);
                if mode == CmdMode::Search {
                    self.incremental_search(cx);
                }
                cx.notify();
            }
            EditorEvent::Submit => self.submit_cmd(window, cx),
            EditorEvent::Cancel => self.cancel_cmd(window, cx),
            EditorEvent::Up | EditorEvent::Down => {
                let up = matches!(ev, EditorEvent::Up);
                if !self.cmd_items.is_empty() {
                    let n = self.cmd_items.len();
                    self.cmd_sel = if up { (self.cmd_sel + n - 1) % n } else { (self.cmd_sel + 1) % n };
                    self.cmd_nav = true;
                    if mode == CmdMode::Themes {
                        self.preview_theme(cx);
                    }
                } else if mode == CmdMode::Command && !self.history.is_empty() {
                    let ix = match (self.hist_ix, up) {
                        (None, true) => Some(self.history.len() - 1),
                        (None, false) => None,
                        (Some(i), true) => Some(i.saturating_sub(1)),
                        (Some(i), false) => (i + 1 < self.history.len()).then_some(i + 1),
                    };
                    self.hist_ix = ix;
                    let text = ix.map(|i| self.history[i].clone()).unwrap_or_default();
                    self.cmd.update(cx, |c, cx| c.set_text(&text, cx));
                    self.cmd_items.clear();
                }
                cx.notify();
            }
            EditorEvent::Tab => {
                if let Some(item) = self.cmd_items.get(self.cmd_sel) {
                    let mut value = item.value.clone();
                    if mode == CmdMode::Command && !item.exec && !value.ends_with('/') && !value.ends_with(' ') && !value.contains(' ') {
                        value.push(' ');
                    }
                    self.cmd.update(cx, |c, cx| c.set_text(&value, cx));
                }
            }
            EditorEvent::OpenCommit(_) | EditorEvent::Saved | EditorEvent::CompareConflict | EditorEvent::OpenMergeEditor | EditorEvent::OpenAt(_) | EditorEvent::FindUsages(_) | EditorEvent::Notice(_) | EditorEvent::OpenDiff => {}
        }
    }

    /// Esc anywhere (or a click outside) closes the command line / finder.
    fn cancel_cmd(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cmd_mode == Some(CmdMode::Themes) {
            self.end_theme_preview(cx);
        }
        if self.cmd_mode == Some(CmdMode::Search)
            && let (Some(ed), Some(origin)) = (self.active_editor(), self.search_origin)
        {
            ed.update(cx, |ed, cx| {
                ed.search = None;
                ed.select_range(origin..origin, cx);
            });
        }
        self.close_cmd(window, cx);
    }

    fn incremental_search(&mut self, cx: &mut Context<Self>) {
        let query = self.cmd.read(cx).text();
        let Some(ed) = self.active_editor() else { return };
        let origin = self.search_origin.unwrap_or(0);
        ed.update(cx, |ed, cx| {
            ed.search = (!query.is_empty()).then(|| query.clone());
            match ed.buf.find(&query, origin, true) {
                Some(m) => ed.select_range(m, cx),
                None => ed.select_range(origin..origin, cx),
            }
        });
    }

    fn update_items(&mut self, cx: &mut Context<Self>) {
        let text = self.cmd.read(cx).text();
        self.cmd_sel = 0;
        self.cmd_nav = false;
        self.cmd_items = match self.cmd_mode {
            Some(CmdMode::Files) => self.file_items(&text, cx),
            Some(CmdMode::Buffers) => self.buffer_items(&text, cx),
            Some(CmdMode::Symbols) => self.symbol_items(&text, cx),
            Some(CmdMode::Command) => self.command_items(&text, cx),
            Some(CmdMode::Themes) => self.theme_items(&text),
            _ => Vec::new(),
        };
        if self.cmd_mode == Some(CmdMode::Themes) {
            // Nothing typed: on the theme in use.
            if text.is_empty() {
                self.cmd_sel = self.cmd_items.iter().position(|i| !i.detail.is_empty()).unwrap_or(0);
            }
            self.preview_theme(cx);
        }
    }

    /// The theme picker's rows: every theme, the one in use marked.
    fn theme_items(&self, query: &str) -> Vec<CmdItem> {
        let before = self.theme_back.unwrap_or(theme::current());
        theme::Theme::all()
            .into_iter()
            .filter_map(|t| {
                let (_, positions) = util::fuzzy(query, t.label())?;
                Some(CmdItem { label: t.label().into(), detail: if t == before { "in use".into() } else { String::new() }, value: t.id().into(), positions, exec: false })
            })
            .collect()
    }

    /// Shows the theme selected in the picker on the whole window; nothing is saved yet.
    fn preview_theme(&mut self, cx: &mut Context<Self>) {
        if self.cmd_mode == Some(CmdMode::Themes)
            && let Some(item) = self.cmd_items.get(self.cmd_sel)
        {
            let t = theme::Theme::from_id(&item.value);
            if t != theme::current() {
                theme::set(t);
                theme::sync_kit(cx);
                cx.refresh_windows();
            }
        }
    }

    /// `:theme` and Settings' theme row: every theme, each shown on the whole window as it's selected.
    fn open_theme_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_back = Some(theme::current());
        self.open_cmd(CmdMode::Themes, "", window, cx);
    }

    /// Back to the theme from before the picker, if it's still only previewing.
    fn end_theme_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.theme_back.take() {
            theme::set(t);
            theme::sync_kit(cx);
            cx.refresh_windows();
        }
    }

    fn buffer_items(&self, query: &str, cx: &App) -> Vec<CmdItem> {
        let Some(pane) = self.pane(self.focused_pane) else { return Vec::new() };
        pane.items
            .iter()
            .filter_map(|id| {
                let ix = self.tab_ix(*id)?;
                let (title, path, dirty) = self.tab_title(&self.tabs[ix], cx);
                let (_, positions) = util::fuzzy(query, &title)?;
                let label = if dirty { format!("{title} ●") } else { title };
                Some(CmdItem { label, detail: path, value: id.to_string(), positions, exec: true })
            })
            .collect()
    }

    fn file_items(&self, query: &str, cx: &App) -> Vec<CmdItem> {
        let (query, _) = split_line_suffix(query);
        let root = self.root(cx);
        if query.is_empty() {
            return self
                .recent
                .iter()
                .filter(|p| self.active_editor().and_then(|e| e.read(cx).path.clone()).as_ref() != Some(*p))
                .take(15)
                .map(|p| {
                    let rel = self.rel(p, cx);
                    CmdItem { label: ui::file_name(&rel).to_string(), detail: ui::file_dir(&rel).to_string(), value: rel, positions: vec![], exec: true }
                })
                .collect();
        }
        let files = self.repo.read(cx).files.clone();
        let mut scored: Vec<(i64, String, Vec<usize>, String)> = files.iter().filter_map(|f| util::fuzzy(query, f).map(|(s, p)| (s, f.clone(), p, f.clone()))).collect();
        // Added folders: shown as "folder/path", opened by full path.
        for folder in &self.folders {
            let folder = folder.read(cx);
            let (name, froot) = (folder.name(), folder.root.clone());
            scored.extend(folder.files.iter().filter_map(|f| {
                let label = format!("{name}/{f}");
                util::fuzzy(query, &label).map(|(s, p)| (s, label, p, froot.join(f).to_string_lossy().to_string()))
            }));
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())));
        let _ = root;
        scored
            .into_iter()
            .take(60)
            .map(|(_, label, positions, value)| CmdItem { label, detail: String::new(), value, positions, exec: true })
            .collect()
    }

    fn command_items(&self, text: &str, cx: &App) -> Vec<CmdItem> {
        if text.is_empty() || text.starts_with('!') || text.chars().all(|c| c.is_ascii_digit()) {
            return Vec::new();
        }
        let Some((head, rest)) = text.split_once(' ') else {
            let mut items: Vec<(i64, CmdItem)> = COMMANDS
                .iter()
                .chain(crate::git_panel::COMMANDS)
                .filter_map(|(name, detail, takes_arg)| {
                    let (score, positions) = util::fuzzy(text, name)?;
                    let bonus = if name.starts_with(text) { 100 } else { 0 };
                    Some((score + bonus, CmdItem { label: name.to_string(), detail: crate::keybindings::text(detail).into_owned(), value: name.to_string(), positions, exec: !takes_arg }))
                })
                .collect();
            items.sort_by(|a, b| b.0.cmp(&a.0));
            return items.into_iter().map(|(_, i)| i).take(12).collect();
        };
        let root = self.root(cx);
        match head {
            "e" | "open" | "edit" | "new" | "mkdir" | "cd" | "lint" | "window" | "add-folder" | "remove-folder" | "vsplit" | "vs" | "split" | "sp" => path_items(&root, head, "", rest),
            "mv" => {
                let (first, last) = rest.rsplit_once(' ').map(|(a, b)| (format!("{a} "), b)).unwrap_or((String::new(), rest));
                path_items(&root, head, &first, last)
            }
            "checkout" | "co" | "switch" | "merge" | "rebase" => {
                let mut v: Vec<(i64, CmdItem)> = self
                    .branches
                    .iter()
                    .filter_map(|b| {
                        let (s, positions) = util::fuzzy(rest, b)?;
                        Some((s, CmdItem { label: b.clone(), detail: String::new(), value: format!("{head} {b}"), positions, exec: true }))
                    })
                    .collect();
                v.sort_by(|a, b| b.0.cmp(&a.0));
                v.into_iter().map(|(_, i)| i).take(12).collect()
            }
            "stage" | "add" | "unstage" | "discard" => {
                let st = &self.git.read(cx).status;
                let list = if head == "unstage" { &st.staged } else { &st.unstaged };
                list.iter()
                    .filter_map(|c| {
                        let (_, positions) = util::fuzzy(rest, &c.path)?;
                        Some(CmdItem { label: c.path.clone(), detail: c.status.letter().into(), value: format!("{head} {}", c.path), positions, exec: true })
                    })
                    .take(12)
                    .collect()
            }
            "recent" => self
                .settings
                .recent_folders
                .iter()
                .filter_map(|f| {
                    let label = crate::system::slashed(f);
                    let (_, positions) = util::fuzzy(rest, &label)?;
                    Some(CmdItem { label: label.clone(), detail: String::new(), value: format!("recent {label}"), positions, exec: true })
                })
                .take(12)
                .collect(),
            "autosave" | "formatonsave" | "fos" => ["on", "off"]
                .iter()
                .map(|s| CmdItem { label: s.to_string(), detail: String::new(), value: format!("{head} {s}"), positions: vec![], exec: true })
                .collect(),
            "sidebar" => ["left", "right"]
                .iter()
                .map(|s| CmdItem { label: s.to_string(), detail: String::new(), value: format!("sidebar {s}"), positions: vec![], exec: true })
                .collect(),
            "graph" => ["all", "auto"]
                .iter()
                .map(|s| CmdItem { label: s.to_string(), detail: String::new(), value: format!("graph {s}"), positions: vec![], exec: true })
                .collect(),
            "zoom" => ["in", "out", "reset"]
                .iter()
                .map(|s| CmdItem { label: s.to_string(), detail: String::new(), value: format!("zoom {s}"), positions: vec![], exec: true })
                .collect(),
            h if crate::git_panel::COMMANDS.iter().any(|g| g.0 == h) => {
                let typed = rest.rsplit(' ').next().unwrap_or("");
                self.git_panel
                    .read(cx)
                    .command_items(h, rest, cx)
                    .into_iter()
                    .filter_map(|(label, value, exec)| Some(CmdItem { positions: util::fuzzy(typed, &label)?.1, label, detail: String::new(), value, exec }))
                    .take(12)
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn submit_cmd(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = self.cmd_mode else { return };
        let text = self.cmd.read(cx).text();
        match mode {
            CmdMode::Buffers => {
                let id = self.cmd_items.get(self.cmd_sel).and_then(|i| i.value.parse::<usize>().ok());
                self.close_cmd(window, cx);
                if let Some(ix) = id.and_then(|id| self.tab_ix(id)) {
                    self.activate(ix, window, cx);
                }
            }
            CmdMode::Symbols => self.go_to_symbol_item(window, cx),
            CmdMode::Themes => {
                let picked = self.cmd_items.get(self.cmd_sel).map(|i| theme::Theme::from_id(&i.value));
                self.theme_back = None;
                self.close_cmd(window, cx);
                if let Some(t) = picked {
                    self.set_theme(t, cx);
                    self.flash(format!("Theme: {}", t.label()), false, cx);
                }
            }
            CmdMode::Files => {
                let (_, line) = split_line_suffix(&text);
                let Some(item) = self.cmd_items.get(self.cmd_sel) else { return self.close_cmd(window, cx) };
                let path = self.root(cx).join(&item.value);
                self.close_cmd(window, cx);
                self.open_file(path, line, false, window, cx);
            }
            CmdMode::Search => {
                self.last_search = (!text.is_empty()).then_some(text);
                self.return_focus = None;
                self.close_cmd(window, cx);
            }
            CmdMode::Command => {
                let mut line = text.trim().to_string();
                if self.cmd_nav
                    && let Some(item) = self.cmd_items.get(self.cmd_sel)
                {
                    if !item.exec || item.value.ends_with('/') {
                        let mut v = item.value.clone();
                        if !v.ends_with('/') && !v.contains(' ') {
                            v.push(' ');
                        }
                        self.cmd.update(cx, |c, cx| c.set_text(&v, cx));
                        return;
                    }
                    line = item.value.clone();
                } else if !line.contains(' ')
                    && !line.starts_with('!')
                    && !COMMANDS.iter().chain(crate::git_panel::COMMANDS).any(|(n, _, _)| *n == line.trim_end_matches('!'))
                    && line.parse::<usize>().is_err()
                    && let Some(item) = self.cmd_items.first()
                {
                    // Typed a prefix like "fo": run the best match ("format").
                    if item.exec {
                        line = item.value.clone();
                    }
                }
                if line.is_empty() {
                    return self.close_cmd(window, cx);
                }
                self.history.retain(|h| h != &line);
                self.history.push(line.clone());
                self.close_cmd(window, cx);
                self.run_command(&line, window, cx);
            }
        }
    }

    fn run_command(&mut self, line: &str, window: &mut Window, cx: &mut Context<Self>) {
        let line = line.trim();
        if let Ok(n) = line.parse::<usize>() {
            if let Some(ed) = self.active_editor() {
                ed.update(cx, |ed, cx| ed.go_to(n.saturating_sub(1), 0, cx));
                window.focus(&ed.read(cx).focus_target(cx), cx);
            }
            return;
        }
        if let Some(shell) = line.strip_prefix('!') {
            return self.run_shell(shell.trim().to_string(), cx);
        }
        let (cmd, rest) = line.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((line, ""));
        let root = self.root(cx);
        let active_rel = self.active_editor().and_then(|e| e.read(cx).rel_path());
        let args_or_active = |rest: &str| -> Vec<String> {
            if rest.is_empty() { active_rel.clone().into_iter().collect() } else { rest.split_whitespace().map(String::from).collect() }
        };
        match cmd {
            "w" | "write" => self.save(&Save, window, cx),
            "wq" | "x" => {
                self.save_active(false, cx);
                self.close_active(&CloseTab, window, cx);
            }
            "q" => self.close_active(&CloseTab, window, cx),
            "q!" => {
                if let Some(a) = self.active {
                    self.close_tab(a, true, window, cx);
                }
            }
            "qa" | "quit" => self.quit(false, cx),
            "qa!" => self.quit(true, cx),
            "open" if rest.is_empty() => self.open_folder(&OpenFolder, window, cx),
            "open" | "cd" if resolve(&root, rest).is_dir() => self.switch_project(resolve(&root, rest), window, cx),
            "e" | "edit" | "open" => {
                let (path, line) = split_line_suffix(rest);
                self.open_file(resolve(&root, path), line, false, window, cx);
            }
            "new" | "touch" => {
                let path = resolve(&root, rest);
                if rest.is_empty() || rest.ends_with('/') {
                    return self.flash("Usage: new <path/to/file>".into(), true, cx);
                }
                if !path.exists() {
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent).ok();
                    }
                    if let Err(e) = std::fs::write(&path, "") {
                        return self.flash(format!("Could not create file: {e}"), true, cx);
                    }
                }
                self.open_file(path, None, false, window, cx);
            }
            "mkdir" => match std::fs::create_dir_all(resolve(&root, rest)) {
                Ok(()) => self.flash(format!("Created {rest}"), false, cx),
                Err(e) => self.flash(format!("mkdir failed: {e}"), true, cx),
            },
            "mv" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() != 2 {
                    return self.flash("Usage: mv <from> <to>".into(), true, cx);
                }
                let (from, to) = (resolve(&root, parts[0]), resolve(&root, parts[1]));
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).ok();
                }
                match std::fs::rename(&from, &to) {
                    Ok(()) => {
                        self.path_moved(&from, &to, cx);
                        self.flash(format!("Renamed to {}", parts[1]), false, cx);
                    }
                    Err(e) => self.flash(format!("mv failed: {e}"), true, cx),
                }
            }
            "rm" | "trash" => {
                let path = resolve(&root, rest);
                if rest.is_empty() || !path.exists() || path == root {
                    return self.flash("Usage: rm <path> (moves it to the Trash)".into(), true, cx);
                }
                match trash::delete(&path) {
                    Ok(()) => self.paths_deleted(&[path], window, cx),
                    Err(e) => self.flash(format!("rm failed: {e}"), true, cx),
                }
            }
            "cp" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() != 2 {
                    return self.flash("Usage: cp <from> <to>".into(), true, cx);
                }
                let (from, mut to) = (resolve(&root, parts[0]), resolve(&root, parts[1]));
                if to.is_dir() && let Some(name) = from.file_name() {
                    to = to.join(name);
                }
                let to = crate::file_tree::unique_path(&to);
                match crate::file_tree::copy_recursive(&from, &to) {
                    Ok(()) => self.flash(format!("Copied to {}", to.strip_prefix(&root).unwrap_or(&to).display()), false, cx),
                    Err(e) => self.flash(format!("cp failed: {e}"), true, cx),
                }
            }
            "cd" => self.flash(format!("Not a folder: {rest}"), true, cx),
            "preview" => self.preview_to_side(&PreviewToSide, window, cx),
            "add-folder" if rest.is_empty() => self.add_folder_prompt(window, cx),
            "add-folder" => self.add_folder(resolve(&root, rest), window, cx),
            "remove-folder" => {
                let dir = resolve(&root, rest);
                let dir = crate::system::canonical(&dir).unwrap_or(dir);
                self.remove_folder(&dir, window, cx);
            }
            "window" if rest.is_empty() => self.pick_folder(true, window, cx),
            "window" => crate::open_window(resolve(&root, rest), cx),
            "recent" => {
                if rest.is_empty() {
                    return self.open_cmd(CmdMode::Command, "recent ", window, cx);
                }
                let dir = PathBuf::from(rest);
                if dir.is_dir() { self.switch_project(dir, window, cx) } else { self.flash(format!("Not a folder: {rest}"), true, cx) }
            }
            "search" | "grep" | "rg" => {
                let q = rest.to_string();
                self.side = Side::Search;
                self.side_visible = true;
                self.search.update(cx, |s, cx| {
                    s.set_query(&q, cx);
                    s.run_search(cx);
                });
                self.focus_sidebar(window, cx);
            }
            "pin" => self.pin_command(rest, window, cx),
            "unpin" => self.unpin(window, cx),
            "space" | "spaces" => {
                let (sub, arg) = rest.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((rest, ""));
                match sub {
                    "" | "list" | "overview" => self.toggle_overview(window, cx),
                    "new" => {
                        self.new_space((!arg.is_empty()).then(|| arg.to_string()), window, cx);
                    }
                    "rename" | "name" => self.rename_space(arg, cx),
                    "close" => self.ask_close_space(self.space, window, cx),
                    "move" => match arg.parse::<usize>() {
                        Ok(n) if n >= 1 => self.move_tab_to_space(n - 1, window, cx),
                        _ => self.flash("space move <number>".into(), true, cx),
                    },
                    n => match n.parse::<usize>() {
                        Ok(n) if n >= 1 => self.go_space(n - 1, window, cx),
                        _ => match self.spaces.iter().position(|s| s.name.eq_ignore_ascii_case(rest)) {
                            Some(i) => self.switch_space(i, window, cx),
                            None => self.flash(format!("No space called {rest}"), true, cx),
                        },
                    },
                }
            }
            "vsplit" | "vs" | "split" | "sp" => {
                let vertical = cmd.starts_with('v');
                self.split(vertical, window, cx);
                if !rest.is_empty() {
                    self.close_cmd(window, cx);
                    let (path, line) = split_line_suffix(rest);
                    self.open_file(resolve(&root, path), line, false, window, cx);
                }
            }
            "term" | "terminal" => {
                let command = (!rest.is_empty()).then(|| rest.to_string());
                self.open_terminal_view(command, window, cx);
            }
            "close" => self.close_pane(self.focused_pane, window, cx),
            "only" => {
                let others: Vec<usize> = self.panes.iter().map(|p| p.id).filter(|p| *p != self.focused_pane).collect();
                for p in others {
                    self.close_pane(p, window, cx);
                }
            }
            "max" | "maximize" => {
                self.zoomed = !self.zoomed;
                cx.notify();
            }
            "buffers" | "ls" => self.open_cmd(CmdMode::Buffers, "", window, cx),
            "problems" | "errors" => self.show_problems(cx),
            "check" | "tsc" => match rest {
                "off" => {
                    self.settings.checks = false;
                    self.settings.save();
                    self.lint_diags.clear();
                    self.ts_diags.clear();
                    self.push_diagnostics(cx);
                    self.flash("Checks off".into(), false, cx);
                }
                _ => {
                    self.settings.checks = true;
                    self.settings.save();
                    if let Some(p) = self.active_editor().and_then(|e| e.read(cx).path.clone()) {
                        self.check_file(p, cx);
                    }
                    self.flash("Checking…".into(), false, cx);
                }
            },
            "wrap" => {
                let on = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !crate::editor::word_wrap(),
                };
                self.set_word_wrap(on, cx);
            }
            "golive" | "live" => match rest {
                "stop" => self.stop_live(cx),
                "copy" => self.copy_live_url(cx),
                "open" => self.open_live(cx),
                "" => match self.active_editor().and_then(|e| e.read(cx).path.clone()) {
                    Some(p) => self.go_live(p, window, cx),
                    None => {
                        let root = self.root(cx);
                        self.go_live(root, window, cx)
                    }
                },
                path => {
                    let p = PathBuf::from(path);
                    let p = if p.is_absolute() { p } else { self.root(cx).join(p) };
                    self.go_live(p, window, cx)
                }
            },
            "browser" => match self.active_editor().and_then(|e| e.read(cx).path.clone()) {
                Some(p) if crate::live_server::is_html(&p) => self.open_in_browser(p, cx),
                _ => self.flash("Open an HTML file first".into(), true, cx),
            },
            "minimap" => {
                let on = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !crate::editor::minimap(),
                };
                self.set_minimap(on, cx);
            }
            "outline" => self.show_outline(window, cx),
            "usages" => self.usages_at_cursor(window, cx),
            "compare-clipboard" => self.compare_clipboard(window, cx),
            "link" => match self.web_link(cx) {
                Ok(url) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                    self.flash(format!("Copied {url}"), false, cx);
                }
                Err(e) => self.flash(e.to_string(), true, cx),
            },
            "github" => match self.web_link(cx) {
                Ok(url) => cx.open_url(&url),
                Err(e) => self.flash(e.to_string(), true, cx),
            },
            "theme" | "themes" => self.open_theme_picker(window, cx),
            "type" => match (self.active_editor(), Editor::KINDS.iter().find(|(name, ext)| *ext == rest || name.eq_ignore_ascii_case(rest))) {
                (Some(ed), Some((name, ext))) => {
                    ed.update(cx, |e, cx| e.set_kind(ext, cx));
                    self.flash(format!("Treated as {name}"), false, cx);
                }
                (None, _) => self.flash("Open a file first".into(), true, cx),
                (_, None) => self.flash(format!("type: one of {}", Editor::KINDS.iter().map(|k| k.1).collect::<Vec<_>>().join(", ")), true, cx),
            },
            "todos" => {
                self.side = Side::Search;
                self.side_visible = true;
                self.search.update(cx, |s, cx| s.find_todos(cx));
                self.focus_sidebar(window, cx);
            }
            "sticky" => {
                let on = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !crate::editor::sticky_scroll(),
                };
                self.set_sticky_scroll(on, cx);
            }
            "formatonsave" | "fos" => {
                self.settings.format_on_save = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !self.settings.format_on_save,
                };
                self.settings.save();
                let on = self.settings.format_on_save;
                self.flash(format!("Format on save {}", if on { "on (⌘S and auto save)" } else { "off" }), false, cx);
            }
            "update" => self.check_for_updates(true, cx),
            "syncnow" => self.sync_by_hand(cx),
            "updates" => {
                let on = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !self.settings.updates,
                };
                self.set_update_checks(on, cx);
            }
            "autosave" => {
                let on = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !self.settings.autosave,
                };
                self.set_autosave(on, cx);
            }
            "sidebar" => {
                self.settings.sidebar_right = match rest {
                    "right" => true,
                    "left" => false,
                    _ => !self.settings.sidebar_right,
                };
                self.settings.save();
                cx.notify();
            }
            "format" | "fmt" => self.format_file(&FormatFile, window, cx),
            "lint" => self.lint(rest == "." || self.active_editor().is_none(), cx),
            "blame" => self.toggle_blame(&ToggleBlame, window, cx),
            "diff" => match active_rel {
                Some(rel) => self.open_diff(DiffSpec { path: rel, old_path: None, left: Rev::Index, right: Rev::Working, back: None }, false, window, cx),
                None => self.flash("Open a file to diff it".into(), true, cx),
            },
            "stage" | "add" => {
                let paths = args_or_active(rest);
                self.git_panel.update(cx, |p, cx| p.stage(paths, cx));
            }
            "unstage" | "reset" => {
                let paths = args_or_active(rest);
                self.git_panel.update(cx, |p, cx| p.unstage(paths, cx));
            }
            "discard" | "restore" => {
                let paths = args_or_active(rest);
                if paths.is_empty() {
                    return self.flash("Nothing to discard".into(), true, cx);
                }
                let n = paths.len();
                self.git.update(cx, |r, cx| {
                    r.run_op("Discard", cx, move |root| git::discard(root, &paths).map(|_| format!("Discarded changes in {n} file(s)")))
                });
            }
            "commit" | "ci" => {
                let mut all = false;
                let mut amend = false;
                let mut words: Vec<&str> = rest.split(' ').collect();
                while let Some(w) = words.first() {
                    match *w {
                        "-a" | "--all" => all = true,
                        "--amend" => amend = true,
                        "-am" | "-ma" => all = true,
                        "-m" => {}
                        _ => break,
                    }
                    words.remove(0);
                }
                let msg = words.join(" ").trim().trim_matches('"').to_string();
                if msg.is_empty() && !amend {
                    return self.on_focus_commit(&FocusCommit, window, cx);
                }
                self.git_panel.update(cx, |p, cx| p.commit(Some(msg), all, amend, window, cx));
            }
            "amend" => {
                let msg = rest.to_string();
                self.git_panel.update(cx, |p, cx| p.commit(Some(msg), false, true, window, cx));
            }
            "checkout" | "co" | "switch" => {
                if rest.is_empty() {
                    return self.flash("Usage: checkout <branch>".into(), true, cx);
                }
                let branch = rest.strip_prefix("origin/").filter(|_| rest.starts_with("origin/")).unwrap_or(rest).to_string();
                self.git.update(cx, |r, cx| r.run_git(vec!["switch".into(), branch], cx));
            }
            "branch-from" => {
                // branch-from <commit> <name>: create a branch at that commit and switch to it.
                let mut parts = rest.split_whitespace();
                match (parts.next(), parts.next()) {
                    (Some(rev), Some(name)) => {
                        let args = vec!["switch".into(), "-c".into(), name.to_string(), rev.to_string()];
                        self.git.update(cx, |r, cx| r.run_git(args, cx));
                    }
                    _ => self.flash("Type the new branch name after the commit, then Enter".into(), true, cx),
                }
            }
            "branch" => {
                if rest.is_empty() {
                    return self.git.update(cx, |r, cx| r.run_git(vec!["branch".into(), "-vv".into()], cx));
                }
                self.git.update(cx, |r, cx| r.run_git(vec!["switch".into(), "-c".into(), rest.to_string()], cx));
            }
            "fetch" => self.git.update(cx, |r, cx| r.run_git(vec!["fetch".into(), "--all".into(), "--prune".into()], cx)),
            "compare" => {
                // `compare <branch>` (against the current one) or `compare <base> <branch>`.
                let words: Vec<&str> = rest.split_whitespace().collect();
                let (base, other) = match words[..] {
                    [other] => (self.git.read(cx).branch_label(), other),
                    [base, other] => (base.to_string(), other),
                    _ => return self.flash("compare <branch> or compare <base> <branch>".into(), true, cx),
                };
                self.open_compare(self.git_root(cx), base, other.to_string(), window, cx);
            }
            "undo-git" => self.undo_git(window, cx),
            "abort" => match self.git.read(cx).status.op.clone() {
                Some(op) => self.git.update(cx, |r, cx| r.run_op("Abort", cx, move |root| git::abort_op(root, op.kind))),
                None => self.flash("Nothing in progress to abort".into(), true, cx),
            },
            "pull" | "push" | "stash" | "merge" | "rebase" => {
                let mut args = vec![cmd.to_string()];
                args.extend(rest.split_whitespace().map(String::from));
                self.git.update(cx, |r, cx| r.run_git(args, cx));
            }
            "git" => {
                let args = shell_words(rest);
                self.git.update(cx, |r, cx| r.run_git(args, cx));
            }
            "graph" | "log" => {
                self.side = Side::Git;
                self.side_visible = true;
                if rest == "all" || rest == "auto" {
                    let all = rest == "all";
                    self.git.update(cx, |r, cx| {
                        r.graph_all = all;
                        r.refresh_log(cx);
                    });
                }
                self.focus_sidebar(window, cx);
            }
            "files" | "explorer" => self.show_files(&ShowFiles, window, cx),
            "scm" | "sc" => self.show_git(&ShowGit, window, cx),
            "output" => self.toggle_output(&ToggleOutput, window, cx),
            "zen" => self.toggle_zen(window, cx),
            "today" => self.open_today(window, cx),
            "note" => self.new_note(window, cx),
            "notes" => self.go_to_view(ws_views::View::Notes, window, cx),
            "docker" => self.go_to_view(ws_views::View::Docker, window, cx),
            "welcome" => self.show_welcome(window, cx),
            "fullscreen" | "present" => self.toggle_present(window, cx),
            "focus" => self.toggle_focus_mode(&ToggleFocusMode, window, cx),
            "export-html" => self.export_html(&ExportHtml, window, cx),
            "export-pdf" => self.export_pdf(&ExportPdf, window, cx),
            "window-color" => self.set_window_color_from(rest, cx),
            "zoom" => match rest {
                "in" | "+" => self.zoom(1., cx),
                "out" | "-" => self.zoom(-1., cx),
                _ => self.zoom(0., cx),
            },
            c if crate::textcmd::parse(c).is_some() => match (self.active_editor(), crate::textcmd::parse(c)) {
                (Some(ed), Some(cmd)) => {
                    ed.update(cx, |ed, cx| ed.text_command(cmd, cx));
                    window.focus(&ed.read(cx).focus_target(cx), cx);
                }
                _ => self.flash("Open a file to change its text".into(), true, cx),
            },
            "keys" | "help" => {
                self.show_keys(cx);
                self.side = Side::Keys;
                self.side_visible = true;
                cx.notify();
            }
            c if crate::git_panel::COMMANDS.iter().any(|g| g.0 == c) => {
                let active = self.active_editor().and_then(|e| e.read(cx).path.clone());
                if self.git_panel.update(cx, |p, cx| p.run_command(c, rest, active, window, cx)) {
                    self.side_visible = true;
                    self.show_git(&ShowGit, window, cx);
                }
            }
            _ => self.flash(format!("Unknown command: {cmd} (try :keys)"), true, cx),
        }
    }

    fn quit(&mut self, force: bool, cx: &mut Context<Self>) {
        let dirty = self
            .tabs
            .iter()
            .filter(|t| match &t.kind {
                TabKind::Editor(e) => e.read(cx).buf.is_dirty(),
                TabKind::DiffEdit(d) => d.read(cx).right.read(cx).buf.is_dirty(),
            TabKind::Commit(c) => c.read(cx).is_dirty(cx),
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
        let root = self.root(cx);
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Vec<PathBuf>>();
        let watcher = crate::watch::Watch::new(Box::new(move |paths| {
            let _ = tx.unbounded_send(paths);
        }));
        let Some(mut watcher) = watcher else { return };
        if !watcher.add(&root) {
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
                    let rel_s = crate::system::slashed(rel);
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
                TabKind::Commit(c) => {
                    let root = c.read(cx).root.clone();
                    if touched.iter().chain(&meta_repos).any(|r| r.read(cx).root == root) {
                        c.update(cx, |c, cx| c.work_changed(cx));
                    }
                }
                TabKind::Terminal(_) | TabKind::Merge(_) | TabKind::Db(_) | TabKind::Api(_) | TabKind::Note(_) | TabKind::Container(_) | TabKind::Git(_) | TabKind::GitPart(_) | TabKind::Pr(_) => {}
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

    fn render_activity_bar(&self, _: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let changes: usize = self.repos.iter().map(|r| r.read(cx).status.change_count()).sum();
        let right = self.settings.sidebar_right;
        // A plain button in the activity bar (no selected state).
        let tool = |id: &'static str, icon: &'static str, tip: &'static str, size: f32| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(ACTIVITY_W))
                .h(px(size + 18.))
                .cursor_pointer()
                .tooltip(ui::tooltip(tip))
                .child(ui::icon(icon, theme::fg_muted()).size(px(size)))
        };
        let item = |id: &'static str, icon: &'static str, side: Side, tip: &'static str, ws: &Self, cx: &mut Context<Self>| {
            // The Shortcuts tab belongs to Settings.
            let active = ws.side_visible && (ws.side == side || (side == Side::Settings && matches!(ws.side, Side::Keys | Side::Sync)));
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .w(px(ACTIVITY_W))
                .h(px(40.))
                .cursor_pointer()
                .when(active && !right, |d| d.border_l_2().border_color(theme::fg_bright()))
                .when(active && right, |d| d.border_r_2().border_color(theme::fg_bright()))
                .tooltip(ui::tooltip(tip))
                .on_click(cx.listener(move |ws, _, window, cx| ws.select_side(side, window, cx)))
                .child(ui::icon(icon, if active { theme::fg_bright() } else { theme::fg_muted() }).size(px(19.)))
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(ACTIVITY_W))
            .h_full()
            .bg(theme::bg_side())
            // Beside the window buttons (sidebar hidden) its edge waits until under them: they
            // sit on one surface with the corner of the pane.
            .when(!right && self.lights_pad == 0., |d| d.border_r_1())
            .when(!right && self.lights_pad > 0., |d| d.relative().child(div().absolute().right_0().top(px(24.) + gpui::px(2. + NOTCH_R)).bottom_0().w(gpui::px(1.)).bg(theme::border())))
            .when(right, |d| d.border_l_1())
            .border_color(theme::border())
            .child(item("act-files", "files", self.code_side(), "Files, Search and Outline (⇧⌘E · ⇧⌘F)", self, cx))
            .child(item("act-git", "git", Side::Git, "Source Control (⌃⇧G)", self, cx).when(changes > 0, |d| {
                d.child(div().absolute().bottom(px(8.)).right(px(6.)).child(ui::badge(changes.to_string(), theme::accent()).text_size(px(10.)).h(px(16.)).min_w(px(16.))))
            }))
            .child(item("act-prs", "pull-request", Side::Prs, "Pull requests: list and review them (GitHub, with gh)", self, cx))
            .child(item("act-databases", "database", Side::Databases, "Databases", self, cx))
            .child(item("act-api", "api", Side::Api, "API: requests, collections, environments", self, cx))
            .child(item("act-docker", "docker", Side::Docker, "Docker: containers and their logs (⌥⌘7)", self, cx))
            .child(item("act-notes", "note", Side::Notes, "Notes: to-dos, pages and diagrams (⌥⌘6)", self, cx))
            .child(div().flex_1())
            .child(tool("tb-open", "folder", "Open Folder here (⌘O)", 16.).on_click(cx.listener(|ws, _, w, cx| ws.open_folder(&OpenFolder, w, cx))))
            .child(tool("tb-add-folder", "new-folder", "Add Folder to Workspace…", 16.).on_click(cx.listener(|ws, _, w, cx| ws.add_folder_prompt(w, cx))))
            .child(tool("tb-open-new", "plus", "Open another project in a new window (⌘⇧N) · ⌘` switches", 16.).on_click(cx.listener(|ws, _, w, cx| ws.pick_folder(true, w, cx))))
            .child(tool("tb-panel", "inline", "Toggle output panel (⌘J)", 16.).on_click(cx.listener(|ws, _, w, cx| ws.toggle_output(&ToggleOutput, w, cx))))
            .child(div().mx(px(10.)).my(px(2.)).h(px(1.)).bg(theme::border()))
            .child(item("act-settings", "settings", Side::Settings, "Settings: theme, zoom, sidebar, shortcuts (⌘,)", self, cx))
    }

    /// The title bar over the main area only (the views in it, the sidebar shown beside the
    /// editor): the sidebar goes up to the window's top.
    fn bar_over_main(&self) -> bool {
        self.settings.nav_top && self.pin().is_none() && self.side_visible && !self.shell.overlay && !self.shell.zen
    }

    /// The icon bar's width: none when the views are tabs in the title bar.
    fn activity_w(&self) -> f32 {
        if self.settings.nav_top || self.pin().is_some() { 0. } else { ACTIVITY_W }
    }

    /// Where the spaces are: on the window's edge only when the icon bar isn't there.
    fn spaces_at(&self) -> crate::settings::SpacesAt {
        match self.settings.spaces {
            crate::settings::SpacesAt::Outer if !self.settings.nav_top && self.pin().is_none() => crate::settings::SpacesAt::Inner,
            s => s,
        }
    }

    /// Spaces at the bottom of the sidebar: one pill each (its color and name), New and the
    /// overview.
    fn render_space_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        // The space shown is kept in view when they don't all fit.
        let scroll = {
            let mut row = self.pill_row.borrow_mut();
            let now = Some((self.space, self.spaces.len()));
            if row.1 != now {
                row.1 = now;
                row.0.scroll_to_item(self.space);
            }
            row.0.clone()
        };
        let pills = self.spaces.iter().enumerate().map(|(i, sp)| {
            let on = i == self.space;
            let color = space_color(sp.color);
            let key = if i < 9 { format!(" · ⌃{}", i + 1) } else { String::new() };
            div()
                .id(("space-pill", i))
                .debug_selector(move || format!("space-pill-{i}"))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(9.))
                .rounded(px(12.))
                .border_1()
                .cursor_pointer()
                .when(on, |d| d.bg(color.opacity(0.14)).border_color(color.opacity(0.7)).text_color(theme::fg_bright()))
                .when(!on, |d| d.border_color(theme::border()).text_color(theme::fg_dim()).hover(|s| s.bg(theme::hover())))
                .tooltip(ui::tooltip_text(format!("{}{key}\nDouble-click to rename{}", sp.name, if on && self.spaces.len() > 1 { " · ⌃⌘W closes it" } else { "" })))
                .on_click(cx.listener(move |ws, ev: &gpui::ClickEvent, w, cx| {
                    ws.switch_space(i, w, cx);
                    if ev.click_count() >= 2 {
                        ws.open_cmd(CmdMode::Command, "space rename ", w, cx);
                    }
                }))
                .child(div().flex_none().size(px(7.)).rounded_full().bg(color))
                .child(div().max_w(px(110.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(sp.name.clone()))
        });
        let button = |id: &'static str, icon: &'static str, tip: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .tooltip(ui::tooltip(tip))
                .child(ui::icon(icon, theme::fg_muted()).size(px(13.)))
        };
        div()
            .id("space-strip")
            .debug_selector(|| "space-strip".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(38.))
            .px(px(4.))
            .border_t_1()
            .border_color(theme::border())
            .text_size(px(12.))
            .child(div().id("space-pills").flex().flex_1().min_w_0().items_center().gap(px(5.)).overflow_x_scroll().track_scroll(&scroll).children(pills))
            .child(button("space-new", "plus", "New space (⌃⌘N)").on_click(cx.listener(|ws, _, w, cx| {
                ws.new_space(None, w, cx);
            })))
            .child(button("space-overview", "maximize", "Overview of all spaces (⌃⌘O)").on_click(cx.listener(|ws, _, w, cx| ws.toggle_overview(w, cx))))
            .into_any_element()
    }

    /// The pane drawn in the main area's top-left corner (the first child all the way down).
    fn top_left_pane(&self) -> usize {
        if self.zoomed || self.shell.zen {
            return self.focused_pane;
        }
        let mut node = &self.layout;
        loop {
            match node {
                Layout::Pane(id) => return *id,
                Layout::Split { a, .. } => node = a,
            }
        }
    }

    fn toggle_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overview = !self.overview;
        if self.overview {
            window.focus(&self.overview_focus, cx);
        } else {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// The spaces rail: a thin strip beside the main area, one mark per space. Clicked (never
    /// just hovered: the side panel's edge is right there, to be dragged), it opens into a column of pills (over the main area, taking no room from it), each with
    /// the space's color and its name written downwards.
    fn render_space_rail(&self, right: bool, outer: bool, top: f32, cx: &mut Context<Self>) -> AnyElement {
        let open = self.rail_open;
        let under_bar = top > 0. && self.side_visible;
        let marks = div().flex().flex_col().items_center().gap(px(5.)).pt(px(38.)).children(self.spaces.iter().enumerate().map(|(i, sp)| {
            let on = i == self.space;
            div()
                .id(("space-mark", i))
                .debug_selector(move || format!("space-mark-{i}"))
                .w(px(if on { 4. } else { 3. }))
                .h(px(on.then_some(26.).unwrap_or(18.)))
                .rounded(px(2.))
                .cursor_pointer()
                .bg(space_color(sp.color).opacity(if on { 1. } else { 0.4 }))
                .on_click(cx.listener(move |ws, _, w, cx| {
                    cx.stop_propagation();
                    ws.switch_space(i, w, cx);
                }))
        }));
        // The open button: a small box sticking out a little on the side panel's side (never
        // over the main area); open, it closes them.
        let toggle = {
            let icon = if open { "close" } else if right { "chevron-left" } else { "chevron-right" };
            deferred(
                div()
                    .id("space-toggle")
                    .debug_selector(|| "space-toggle".into())
                    .absolute()
                    .top(px(top + 8.))
                    .when(right == outer, |d| d.right(px(1.)))
                    .when(right != outer, |d| d.left(px(1.)))
                    .w(px(17.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(theme::bg_side())
                    .border_1()
                    .border_color(theme::border_input())
                    .shadow_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()).border_color(theme::focus_border()))
                    .tooltip(ui::tooltip(if open { "Close spaces" } else { "Spaces: show them all (⌃1–9 go to one, ⌃⌘O the overview)" }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|ws, _, _, cx| {
                        cx.stop_propagation();
                        ws.rail_open = !ws.rail_open;
                        cx.notify();
                    }))
                    .child(ui::icon(icon, theme::fg()).size(px(11.))),
            )
            .with_priority(4)
        };
        let panel = open.then(|| {
            let pills = self.spaces.iter().enumerate().map(|(i, sp)| {
                let on = i == self.space;
                let color = space_color(sp.color);
                let (titles, tabs) = self.space_panes(i, cx);
                let what = titles.iter().filter(|t| !t.is_empty()).take(4).cloned().collect::<Vec<_>>().join(" · ");
                let key = if i < 9 { format!("  ⌃{}", i + 1) } else { String::new() };
                let tip = format!(
                    "{}{key}\n{}\nDouble-click to rename · ⌃⌥{} moves the current tab here{}",
                    sp.name,
                    if what.is_empty() { format!("{} split{}, empty", titles.len(), if titles.len() == 1 { "" } else { "s" }) } else { format!("{what} ({tabs} tab{})", if tabs == 1 { "" } else { "s" }) },
                    i + 1,
                    if on && self.spaces.len() > 1 { " · ⌃⌘W closes it" } else { "" }
                );
                let name: String = if sp.name.chars().count() > 14 { sp.name.chars().take(13).chain(['…']).collect() } else { sp.name.clone() };
                let (tw, th) = crate::assets::vtext_size(&name);
                div()
                    .id(("space-row", i))
                    .debug_selector(move || format!("space-row-{i}"))
                    .flex_none()
                    .w(px(28.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(5.))
                    .pt(px(7.))
                    .pb(px(7.))
                    .rounded(px(8.))
                    .border_1()
                    .cursor_pointer()
                    .when(on, |d| d.bg(color.opacity(0.14)).border_color(color).shadow(vec![gpui::BoxShadow { inset: false, color: color.opacity(0.45), offset: gpui::point(px(0.), px(0.)), blur_radius: px(10.), spread_radius: px(0.) }]))
                    .when(!on, |d| d.bg(theme::bg_side()).border_color(theme::border()).hover(|s| s.bg(theme::hover()).border_color(color.opacity(0.6))))
                    .tooltip(ui::tooltip_text(tip))
                    .on_click(cx.listener(move |ws, ev: &gpui::ClickEvent, w, cx| {
                        ws.switch_space(i, w, cx);
                        if ev.click_count() >= 2 {
                            ws.open_cmd(CmdMode::Command, "space rename ", w, cx);
                        }
                    }))
                    .on_hover(cx.listener(move |ws, h: &bool, _, cx| {
                        if *h {
                            ws.rail_pill_hover = Some(i);
                        } else if ws.rail_pill_hover == Some(i) {
                            ws.rail_pill_hover = None;
                        }
                        cx.notify();
                    }))
                    // Hovered, the dot becomes its close button.
                    .child(if self.rail_pill_hover == Some(i) && self.spaces.len() > 1 {
                        div()
                            .id(("space-close", i))
                            .debug_selector(move || format!("space-close-{i}"))
                            .size(px(16.))
                            .my(px(-4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(|s| s.bg(theme::git_deleted().opacity(0.25)))
                            .tooltip(ui::tooltip("Close this space (its tabs move to another)"))
                            .child(ui::icon("close", theme::fg_bright()).size(px(10.)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |ws, _, w, cx| {
                                cx.stop_propagation();
                                ws.rail_pill_hover = None;
                                ws.ask_close_space(i, w, cx);
                            }))
                            .into_any_element()
                    } else {
                        div().size(px(7.)).rounded_full().bg(color).when(on, |d| d.shadow(vec![gpui::BoxShadow { inset: false, color: color.opacity(0.7), offset: gpui::point(px(0.), px(0.)), blur_radius: px(6.), spread_radius: px(0.) }])).into_any_element()
                    })
                    .child(svg().path(crate::assets::vtext_path(&name)).w(px(tw)).h(px(th)).flex_none().text_color(if on { theme::fg_bright() } else { theme::fg_dim() }))
                    .when(i < 9, |d| d.child(div().text_size(px(9.)).text_color(if on { color } else { theme::fg_muted() }).child(crate::keybindings::shown(format!("⌃{}", i + 1)))))
            });
            let keys = |k: &'static str| div().text_size(px(9.)).text_color(theme::fg_muted()).child(crate::keybindings::shown(k));
            deferred(
                div()
                    .id("space-panel")
                    .debug_selector(|| "space-panel".into())
                    .occlude()
                    .absolute()
                    .top_0()
                    .when(!right, |d| d.left_0())
                    .when(right, |d| d.right_0())
                    .w(px(50.))
                    .h_full()
                    .overflow_hidden()
                    // Below the button that closes it.
                    .pt(px(top + 32.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .bg(theme::bg_side())
                    .when(!right, |d| d.border_r_1())
                    .when(right, |d| d.border_l_1())
                    .border_color(theme::border())
                    .shadow_lg()
                    .on_hover(cx.listener(|ws, h: &bool, _, cx| {
                        ws.rail_panel_hover = *h;
                        cx.notify();
                    }))
                    // A click anywhere else closes it.
                    .on_mouse_down_out(cx.listener(|ws, _, _, cx| {
                        ws.rail_open = false;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id("space-overview")
                            .debug_selector(|| "space-overview".into())
                            .w_full()
                            .flex()
                            .justify_center()
                            .items_center()
                            .gap(px(2.))
                            .py(px(9.))
                            .text_size(px(9.5))
                            .text_color(theme::fg_dim())
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::fg_bright()))
                            .tooltip(ui::tooltip("Overview of all spaces (⌃⌘O)"))
                            .flex_col()
                            .child(div().flex().items_center().gap(px(2.)).child("Spaces").child(ui::icon("chevron-right", theme::fg_muted()).size(px(9.))))
                            .child(keys("⌃⌘O"))
                            .on_click(cx.listener(|ws, _, w, cx| {
                                ws.rail_open = false;
                                ws.toggle_overview(w, cx);
                            })),
                    )
                    .child(div().id("space-pills").flex_1().min_h_0().w_full().overflow_y_scroll().flex().flex_col().items_center().gap(px(7.)).pt(px(4.)).pb(px(8.)).children(pills))
                    .child(
                        div()
                            .id("space-new")
                            .debug_selector(|| "space-new".into())
                            .mt(px(10.))
                            .mb(px(4.))
                            .size(px(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(theme::border_input())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .tooltip(ui::tooltip("New space (⌃⌘N)"))
                            .child(ui::icon("plus", theme::fg()).size(px(13.)))
                            .on_click(cx.listener(|ws, _, w, cx| {
                                ws.new_space(None, w, cx);
                            })),
                    )
                    .child(div().mb(px(4.)).child(keys("⌃⌘N")))
                    .child(div().mb(px(10.)).text_size(px(9.)).text_color(theme::fg_muted()).child(crate::keybindings::shown("⌃⌘↑↓")))
                    // Slides out of the strip.
                    .with_animation("space-panel-open", gpui::Animation::new(Duration::from_millis(130)).with_easing(gpui::ease_out_quint()), |d, t| d.w(px(12. + 38. * t)).opacity(0.35 + 0.65 * t)),
            )
            .with_priority(3)
        });
        div()
            .id("space-rail")
            .debug_selector(|| "space-rail".into())
            .relative()
            .flex_none()
            .w(px(12.))
            .h_full()
            .pt(px(top))
            .flex()
            .flex_col()
            .items_center()
            .bg(theme::bg_side())
            // Beside the bar along the window's top, its edge stops under that bar.
            .when(!under_bar && !right, |d| d.border_r_1())
            .when(!under_bar && right, |d| d.border_l_1())
            .when(under_bar, |d| d.child(edge_under_bar(right)))
            .border_color(theme::border())
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()))
            .tooltip(ui::tooltip("Spaces: click to show them all (⌃1–9 go to one, ⌃⌘O the overview)"))
            .on_click(cx.listener(|ws, _, _, cx| {
                ws.rail_open = !ws.rail_open;
                cx.notify();
            }))
            .child(marks)
            // Beside the sidebar's top strip, in its color.
            .when(under_bar, |d| d.child(div().absolute().top_0().left_0().w_full().h(px(crate::workspace::shell::TITLE_H)).bg(self.chrome_bg()).border_b_1().border_color(self.chrome_border())))
            .child(toggle)
            .children(panel)
            .into_any_element()
    }

    /// A space's splits, drawn small (the overview).
    fn mini_layout(&self, node: &Layout, panes: &[Pane], color: Hsla, cx: &App) -> AnyElement {
        match node {
            Layout::Pane(id) => {
                let title = panes.iter().find(|p| p.id == *id).and_then(|p| p.active).and_then(|t| self.tab_ix(t)).map(|ix| self.tab_title(&self.tabs[ix], cx).0).unwrap_or_default();
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .m(px(2.))
                    .p(px(5.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(color.opacity(0.5))
                    .bg(theme::bg_editor())
                    .overflow_hidden()
                    .text_size(px(10.5))
                    .text_color(theme::fg_dim())
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(title))
                    .into_any_element()
            }
            Layout::Split { vertical, ratio, a, b } => div()
                .flex()
                .when(!*vertical, |d| d.flex_col())
                .size_full()
                .child(div().flex().min_w_0().min_h_0().when(*vertical, |d| d.w(relative(*ratio)).h_full()).when(!*vertical, |d| d.h(relative(*ratio)).w_full()).child(self.mini_layout(a, panes, color, cx)))
                .child(div().flex().flex_1().min_w_0().min_h_0().child(self.mini_layout(b, panes, color, cx)))
                .into_any_element(),
        }
    }

    /// Every space at a glance: click one (or press its number) to go there.
    fn render_overview(&self, cx: &mut Context<Self>) -> AnyElement {
        let cards = self.spaces.iter().enumerate().map(|(i, sp)| {
            let on = i == self.space;
            let color = space_color(sp.color);
            let (layout, panes): (&Layout, &[Pane]) = if on { (&self.layout, &self.panes) } else { sp.saved.as_ref().map(|st| (&st.layout, st.panes.as_slice())).unwrap_or((&self.layout, &self.panes)) };
            div()
                .id(("space-card", i))
                .debug_selector(move || format!("space-card-{i}"))
                .w(px(300.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(10.))
                .rounded(px(8.))
                .bg(theme::bg_popup())
                .border_2()
                .border_color(if on { color } else { theme::border_input() })
                .cursor_pointer()
                .hover(|s| s.border_color(color))
                .on_click(cx.listener(move |ws, _, w, cx| ws.switch_space(i, w, cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().size(px(9.)).rounded(px(5.)).bg(color))
                        .child(div().flex_1().text_color(theme::fg_bright()).font_weight(FontWeight::MEDIUM).child(sp.name.clone()))
                        .when(i < 9, |d| d.child(div().text_size(px(11.)).text_color(theme::fg_muted()).child(crate::keybindings::shown(format!("⌃{}", i + 1))))),
                )
                .child(div().h(px(170.)).flex().child(self.mini_layout(layout, panes, color, cx)))
        });
        let new_card = div()
            .id("space-card-new")
            .debug_selector(|| "space-card-new".into())
            .w(px(300.))
            .h(px(214.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .border_2()
            .border_dashed()
            .border_color(theme::border_input())
            .text_color(theme::fg_dim())
            .cursor_pointer()
            .hover(|s| s.border_color(theme::focus_border()).text_color(theme::fg_bright()))
            .on_click(cx.listener(|ws, _, w, cx| {
                ws.new_space(None, w, cx);
            }))
            .child("+  New space");
        div()
            .id("space-overview")
            .debug_selector(|| "space-overview".into())
            .track_focus(&self.overview_focus)
            .on_key_down(cx.listener(|ws, ev: &KeyDownEvent, w, cx| {
                let k = ev.keystroke.key.as_str();
                if k == "escape" {
                    ws.toggle_overview(w, cx);
                } else if let Ok(n) = k.parse::<usize>()
                    && (1..=9).contains(&n)
                {
                    ws.go_space(n - 1, w, cx);
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, w, cx| ws.toggle_overview(w, cx)))
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .bg(theme::ca(0x000000aa))
            .child(div().text_size(px(13.)).text_color(theme::fg_dim()).child("Spaces — click one, or press its number · Esc"))
            .child(div().max_w(px(960.)).flex().flex_wrap().justify_center().gap(px(14.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).children(cards).child(new_card))
            .into_any_element()
    }

    fn render_layout(&self, node: &Layout, path: String, focused_area: bool, cx: &mut Context<Self>) -> AnyElement {
        match node {
            Layout::Pane(id) => self.render_pane(*id, focused_area, cx),
            Layout::Split { vertical, ratio, a, b } => {
                // In a narrow window side-by-side splits stack.
                let vertical = *vertical && !self.shell.stack;
                let cell = self.split_bounds.clone();
                let key = path.clone();
                let first = div()
                    .flex()
                    .flex_none()
                    .min_w_0()
                    .min_h_0()
                    .when(vertical, |d| d.w(relative(*ratio)).h_full())
                    .when(!vertical, |d| d.h(relative(*ratio)).w_full())
                    .child(self.render_layout(a, format!("{path}a"), focused_area, cx));
                let divider = div()
                    .id(SharedString::from(format!("split-{path}")))
                    .flex_none()
                    .when(vertical, |d| d.w(px(4.)).h_full().cursor(CursorStyle::ResizeLeftRight))
                    .when(!vertical, |d| d.h(px(4.)).w_full().cursor(CursorStyle::ResizeUpDown))
                    .hover(|s| s.bg(theme::frame_focused().opacity(0.4)))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |ws, _, _, cx| {
                        ws.dragging_split = Some(key.clone());
                        cx.stop_propagation();
                    }));
                let key = path.clone();
                div()
                    .relative()
                    .flex()
                    .when(!vertical, |d| d.flex_col())
                    .size_full()
                    .child(canvas(move |b, _, _| { cell.borrow_mut().insert(key, b); }, |_, _, _, _| {}).absolute().size_full())
                    .child(first)
                    .child(divider)
                    .child(div().flex().flex_1().min_w_0().min_h_0().child(self.render_layout(b, format!("{path}b"), focused_area, cx)))
                    .into_any_element()
            }
        }
    }

    /// One pane: a rounded frame with its title in the top bar (zellij-style), and its current item.
    fn render_pane(&self, id: usize, focused_area: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(pane) = self.pane(id) else { return div().into_any_element() };
        let focused = focused_area && id == self.focused_pane;
        let active_ix = pane.active.and_then(|t| self.tab_ix(t));
        let count = pane.items.len();
        let is_editor = active_ix.is_some_and(|ix| matches!(self.tabs[ix].kind, TabKind::Editor(_) | TabKind::Merge(_)));
        // Focus shows as a line on the active tab, not as a colored border around the pane.
        let frame = theme::border();
        let cell = self.pane_bounds.clone();
        let content: AnyElement = match active_ix.map(|ix| &self.tabs[ix].kind) {
            Some(TabKind::Editor(e)) => e.clone().into_any_element(),
            Some(TabKind::Diff(d)) => d.clone().into_any_element(),
            Some(TabKind::DiffEdit(d)) => d.clone().into_any_element(),
            Some(TabKind::Commit(c)) => c.clone().into_any_element(),
            Some(TabKind::Terminal(t)) => t.clone().into_any_element(),
            Some(TabKind::Merge(m)) => m.clone().into_any_element(),
            Some(TabKind::Preview(v)) => v.clone().into_any_element(),
            Some(TabKind::Db(v)) => v.clone().into_any_element(),
            Some(TabKind::Api(v)) => v.clone().into_any_element(),
            Some(TabKind::Note(v)) => v.clone().into_any_element(),
            Some(TabKind::Container(v)) => v.clone().into_any_element(),
            Some(TabKind::Git(v)) => v.clone().into_any_element(),
            Some(TabKind::GitPart(v)) => v.clone().into_any_element(),
            Some(TabKind::Pr(v)) => v.clone().into_any_element(),
            // A pinned view has no menu of other places to go.
            None if self.pin().is_some() => self.render_pin_empty(),
            None if self.panes.len() == 1 => self.render_welcome(cx),
            None => self.render_start(id, cx),
        };
        let (can_back, can_fwd) = self.pane(id).map(|p| (!p.back.is_empty(), !p.fwd.is_empty())).unwrap_or_default();
        let glyph = |gid: &'static str, icon: &'static str, tip: &'static str| {
            div()
                .id(SharedString::from(format!("{gid}-{id}")))
                .debug_selector(move || gid.to_string())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(18.))
                .rounded(px(3.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .tooltip(ui::tooltip(tip))
                .child(ui::small_icon(icon, theme::fg_dim()).size(px(12.)))
        };
        // A narrow pane keeps its tabs and the buttons it can't do without (split, maximize, close).
        let pane_w = self.pane_bounds.borrow().get(&id).map(|b| b.size.width / gpui::px(1.) / ui::scale()).unwrap_or(f32::MAX);
        let (roomy, tight) = (pane_w >= 420., pane_w < 260.);
        let header = div()
            .id(SharedString::from(format!("pane-header-{id}")))
            .on_click(cx.listener(move |ws, ev: &ClickEvent, _, cx| {
                // Double-click a pane's title bar to maximize / restore it (unless it stands in for
                // the window's own).
                if ev.click_count() == 2 && !std::mem::take(&mut ws.shell.bar_doubled) {
                    ws.set_focused_pane(id);
                    ws.zoomed = !ws.zoomed;
                    cx.notify();
                }
            }))
            .flex()
            .flex_none()
            .items_center()
            .h(px(24.))
            .pl(gpui::px(8. * ui::scale() + if id == self.top_left_pane() && self.lights_pad > 0. { self.lights_pad + NOTCH_GAP + NOTCH_R * ui::scale() } else { 0. }))
            .pr(px(4.))
            .gap(px(6.))
            .text_size(px(12.))
            .bg(theme::bg_side())
            .border_b_1()
            .border_color(frame)
            .child(
                // tmux-style list of what's open in this pane: "1 app.ts  2 $ zsh" (⌘1…⌘9 or click).
                // It scrolls sideways (trackpad, or the wheel), and the selected tab is kept in view.
                {
                    let shown: Vec<usize> = pane.items.iter().copied().filter(|t| self.tab_ix(*t).is_some()).collect();
                    let (handle, last) = self.tab_rows.borrow_mut().entry(id).or_insert_with(|| (ScrollHandle::new(), None)).clone();
                    if pane.active != last {
                        if let Some(pos) = pane.active.and_then(|a| shown.iter().position(|t| *t == a)) {
                            handle.scroll_to_item(pos);
                        }
                        self.tab_rows.borrow_mut().insert(id, (handle.clone(), pane.active));
                    }
                    let wheel = handle.clone();
                    div()
                        .id(SharedString::from(format!("chips-{id}")))
                        .debug_selector(move || format!("tab-row-{id}"))
                        .flex()
                        .items_center()
                        .h_full()
                        .gap(px(2.))
                        .min_w_0()
                        .overflow_x_scroll()
                        .track_scroll(&handle)
                        .on_scroll(move |ev, window, cx| {
                            // An up/down wheel moves the row sideways (a sideways swipe already does).
                            let d = ev.delta.pixel_delta(window.line_height());
                            if d.y.abs() > d.x.abs() {
                                let max = wheel.max_offset().x;
                                let off = wheel.offset();
                                let x = (off.x + d.y).clamp(-max, gpui::px(0.));
                                if x != off.x {
                                    wheel.set_offset(point(x, off.y));
                                    cx.stop_propagation();
                                    window.refresh();
                                }
                            }
                        })
                }
                .children(pane.items.iter().enumerate().filter_map(|(i, tid)| {
                    let ix = self.tab_ix(*tid)?;
                    let (title, icon_name, dirty) = self.tab_title(&self.tabs[ix], cx);
                    let active = pane.active == Some(*tid);
                    let term = matches!(self.tabs[ix].kind, TabKind::Terminal(_));
                    // A database tab shows the color its connection is marked with.
                    let mark = match &self.tabs[ix].kind {
                        TabKind::Db(v) => v.read(cx).mark(),
                        _ => None,
                    };
                    let preview = self.tabs[ix].preview;
                    Some(
                        div()
                            .id(SharedString::from(format!("chip-{id}-{tid}")))
                            .when(active, |d| d.debug_selector(move || format!("chip-sel-{id}-{tid}")))
                            .flex()
                            .flex_none()
                            .items_center()
                            .relative()
                            .gap(px(4.))
                            .px(px(8.))
                            .h_full()
                            .cursor_pointer()
                            .when(active, |d| d.bg(theme::bg_editor()).text_color(if focused { theme::fg_bright() } else { theme::fg() }))
                            .when(!active, |d| d.text_color(theme::fg_muted()).hover(|s| s.bg(theme::hover()).text_color(theme::fg())))
                            .on_click(cx.listener({
                                let tid = *tid;
                                move |ws, _, w, cx| {
                                if let Some(ix) = ws.tab_ix(tid) {
                                    ws.activate(ix, w, cx);
                                }
                            }}))
                            .on_mouse_down(MouseButton::Middle, cx.listener({
                                let tid = *tid;
                                move |ws, _, w, cx| {
                                    if let Some(ix) = ws.tab_ix(tid) {
                                        ws.close_tab(ix, false, w, cx);
                                    }
                                }
                            }))
                            .child(div().text_color(if active && focused { theme::frame_focused() } else { theme::fg_muted() }).child(if i < 9 { format!("{}", i + 1) } else { "·".into() }))
                            .child(if term { ui::small_icon("terminal", theme::frame_focused()).size(px(12.)) } else if icon_name == "note:" {
                                ui::small_icon("note", theme::accent_text()).size(px(12.))
                            } else if icon_name == "docker:" {
                                ui::small_icon("docker", theme::accent_text()).size(px(13.))
                            } else if let Some(m) = icon_name.strip_prefix("api:") {
                                ui::icon("api", if m.is_empty() { theme::accent() } else { theme::c(crate::api::method_color(m)) }).size(px(13.))
                            } else { match icon_name.strip_prefix("db:") {
                                Some(kind) => ui::icon(&format!("db-{kind}"), theme::c(crate::db::Kind::ALL.into_iter().find(|k| k.id() == kind).map(|k| k.color()).unwrap_or(0x888888))).size(px(12.)),
                                None => ui::file_icon(&icon_name).size(px(12.)),
                            } })
                            .when_some(mark, |d, c| d.child(div().flex_none().size(px(7.)).rounded_full().bg(theme::c(c))))
                            .child(div().max_w(px(180.)).overflow_hidden().whitespace_nowrap().when(preview, |d| d.italic()).child(title.clone()))
                            .when(dirty, |d| d.child(div().text_color(theme::git_modified()).child("●")))
                            .child(
                                div()
                                    .id(SharedString::from(format!("chip-x-{id}-{tid}")))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(14.))
                                    .rounded(px(3.))
                                    .when(!active, |d| d.invisible().group_hover(SharedString::from(format!("chip-{id}-{tid}")), |s| s.visible()))
                                    .hover(|s| s.bg(theme::ca(0xffffff1f)))
                                    .tooltip(ui::tooltip("Close (⌘W · middle-click)"))
                                    .on_click(cx.listener({
                                        let tid = *tid;
                                        move |ws, _, w, cx| {
                                            cx.stop_propagation();
                                            if let Some(ix) = ws.tab_ix(tid) {
                                                ws.close_tab(ix, false, w, cx);
                                            }
                                        }
                                    }))
                                    .child(ui::small_icon("close", theme::fg_dim()).size(px(10.))),
                            )
                            .group(SharedString::from(format!("chip-{id}-{tid}")))
                            .cursor_grab()
                            .on_drag(ui::DraggedItem { tab_id: *tid, label: title }, |d: &ui::DraggedItem, _, _, cx| cx.new(|_| ui::DragChip(d.label.clone()))),
                    )
                })),
            )
            .child({
                // With no title bar (zen, a pinned space), the free part of the top panes' bars is it.
                let top = (self.shell.zen || self.pin().is_some()) && self.pane_bounds.borrow().get(&id).is_some_and(|b| b.top() < px(shell::TITLE_H / 2.));
                let free = div().flex_1().min_w(px(4.)).h_full();
                if top { self.moves_window(free, cx) } else { free }
            })
            .when(count > 1 && roomy, |d| {
                d.child(glyph("prev", "chevron-left", "Previous file in pane (⌃⇧Tab)").on_click(cx.listener(move |ws, _, w, cx| {
                    ws.set_focused_pane(id);
                    ws.cycle_buffer(-1, w, cx);
                })))
                .child(glyph("next", "chevron-right", "Next file in pane (⌃Tab)").on_click(cx.listener(move |ws, _, w, cx| {
                    ws.set_focused_pane(id);
                    ws.cycle_buffer(1, w, cx);
                })))
            })
            .when((can_back || can_fwd) && roomy, |d| {
                // Back / forward through where you've been in this split (⌃- / ⌃⇧-).
                d.child(
                    glyph("nav-back", "arrow-left", "Go back (⌃-)")
                        .when(!can_back, |g| g.opacity(0.35))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.set_focused_pane(id);
                            ws.navigate(true, window, cx);
                        })),
                )
                .child(
                    glyph("nav-fwd", "arrow-right", "Go forward (⌃⇧-)")
                        .when(!can_fwd, |g| g.opacity(0.35))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.set_focused_pane(id);
                            ws.navigate(false, window, cx);
                        })),
                )
            })
            .when(is_editor && roomy, |d| {
                // Word wrap toggle (same as ⌥Z / the status bar): lit while wrapping.
                let on = crate::editor::word_wrap();
                d.child(
                    glyph("wrap", "wrap", if on { "Word wrap is on — click to turn off (⌥Z)" } else { "Word wrap: continue long lines on the next row (⌥Z)" })
                        .when(on, |g| g.bg(theme::frame_focused().opacity(0.18)))
                        .on_click(cx.listener(|ws, _, _, cx| {
                            let on = !crate::editor::word_wrap();
                            ws.set_word_wrap(on, cx);
                        })),
                )
            })
            .when(active_ix.is_some_and(|ix| matches!(self.tabs[ix].kind, TabKind::Preview(_))), |d| {
                d.child(glyph("present", "present", "Full screen (⌘Enter)").on_click(cx.listener(move |ws, _, w, cx| {
                    ws.set_focused_pane(id);
                    ws.toggle_present(w, cx);
                })))
            })
            .child(glyph("split-r", "split", "Split right (⌘\\)").on_click(cx.listener(move |ws, _, w, cx| {
                ws.set_focused_pane(id);
                ws.split(true, w, cx);
            })))
            .when(!tight, |d| d.child(glyph("split-d", "inline", "Split down (⌘⇧\\)").on_click(cx.listener(move |ws, _, w, cx| {
                ws.set_focused_pane(id);
                ws.split(false, w, cx);
            }))))
            .when(self.pin() == Some(ws_pins::Pin::Terminal), |d| {
                d.child(self.unpin_button(cx).h(px(18.)))
            })
            .when(self.pin().is_none() && active_ix.is_some_and(|ix| matches!(self.tabs[ix].kind, TabKind::Terminal(_))), |d| {
                d.child(glyph("pin-term", "pin", "Pin this terminal as a space: the window to itself (⌃⌘P)").on_click(cx.listener(move |ws, _, w, cx| {
                    ws.set_focused_pane(id);
                    ws.pin_space(ws_pins::Pin::Terminal, w, cx);
                })))
            })
            .when(roomy, |d| d.child(glyph("term", "terminal", "Terminal here (⌘T)").on_click(cx.listener(move |ws, _, w, cx| {
                ws.set_focused_pane(id);
                ws.open_terminal_view(None, w, cx);
            }))))
            .when(self.panes.len() > 1, |d| {
                d.child(glyph("max", "maximize", "Maximize / restore (⌘⌥Enter · double-click title)").on_click(cx.listener(move |ws, _, _, cx| {
                    ws.set_focused_pane(id);
                    ws.zoomed = !ws.zoomed;
                    cx.notify();
                })))
            })
            .when(active_ix.is_some(), |d| {
                d.child(glyph("close-item", "close", "Close file (⌘W)").on_click(cx.listener(move |ws, _, w, cx| {
                    ws.set_focused_pane(id);
                    if let Some(a) = ws.active {
                        ws.close_tab(a, false, w, cx);
                    }
                })))
            })
            .when(active_ix.is_none() && self.panes.len() > 1, |d| {
                d.child(glyph("close-pane", "close", "Close pane (⌘⇧W)").on_click(cx.listener(move |ws, _, w, cx| ws.close_pane(id, w, cx))))
            });
        // The window buttons over this pane's corner (the sidebar is hidden): they sit on the
        // activity bar's color, which flows into the corner, and the frame's outline sweeps
        // around them in one smooth curve, like a tab meeting its bar.
        let notch = (id == self.top_left_pane() && self.lights_pad > 0.).then(|| (gpui::px(self.lights_pad + NOTCH_GAP), px(24.)));
        let outline = notch.map(|(w, h)| {
            let (side, line) = (theme::bg_side(), frame);
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let one = gpui::px(1.);
                    let pad = px(2.);
                    let (r, corner) = (px(NOTCH_R), px(6.));
                    // The frame, half a pixel in so its line is crisp.
                    let (x0, y0) = (b.left() + pad + one / 2., b.top() + pad + one / 2.);
                    let (x1, y1) = (b.right() - pad - one / 2., b.bottom() - pad - one / 2.);
                    let (nx, ny) = (x0 + w, y0 + h);
                    // The corner's surface, from the window's edge to the outline.
                    let mut fill = gpui::PathBuilder::fill();
                    fill.move_to(point(b.left(), b.top()));
                    fill.line_to(point(nx + r, b.top()));
                    fill.line_to(point(nx + r, y0));
                    fill.curve_to(point(nx, y0 + r), point(nx, y0));
                    fill.line_to(point(nx, ny - r));
                    fill.curve_to(point(nx - r, ny), point(nx, ny));
                    fill.line_to(point(x0 + r, ny));
                    fill.curve_to(point(x0, ny + r), point(x0, ny));
                    fill.line_to(point(b.left(), ny + r));
                    fill.close();
                    if let Ok(p) = fill.build() {
                        window.paint_path(p, side);
                    }
                    // The outline: three rounded corners, and the step around the buttons.
                    let mut edge = gpui::PathBuilder::stroke(one);
                    edge.move_to(point(x0, ny + r));
                    edge.curve_to(point(x0 + r, ny), point(x0, ny));
                    edge.line_to(point(nx - r, ny));
                    edge.curve_to(point(nx, ny - r), point(nx, ny));
                    edge.line_to(point(nx, y0 + r));
                    edge.curve_to(point(nx + r, y0), point(nx, y0));
                    edge.line_to(point(x1 - corner, y0));
                    edge.curve_to(point(x1, y0 + corner), point(x1, y0));
                    edge.line_to(point(x1, y1 - corner));
                    edge.curve_to(point(x1 - corner, y1), point(x1, y1));
                    edge.line_to(point(x0 + corner, y1));
                    edge.curve_to(point(x0, y1 - corner), point(x0, y1));
                    edge.line_to(point(x0, ny + r));
                    if let Ok(p) = edge.build() {
                        window.paint_path(p, line);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        });
        // Against the window's edges (the sidebar, title bar, status bar) the card has no gap,
        // outline or rounding: their own line is the edge. Between splits it keeps all three.
        // With the window buttons over it, the outline is drawn (over it) instead.
        let [ot, or, ob, ol] = if notch.is_some() { [false; 4] } else { self.layout.outer_sides(id, self.shell.stack).unwrap_or([false; 4]) };
        let gap = |outer: bool| if outer { px(0.) } else { px(2.) };
        let round = |a: bool, b: bool| if a || b { px(0.) } else { px(6.) };
        div()
            .relative()
            .size_full()
            .pt(gap(ot))
            .pr(gap(or))
            .pb(gap(ob))
            .pl(gap(ol))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .rounded_tl(round(ot, ol))
                    .rounded_tr(round(ot, or))
                    .rounded_br(round(ob, or))
                    .rounded_bl(round(ob, ol))
                    .when(notch.is_none(), |d| {
                        d.when(!ot, |d| d.border_t_1()).when(!or, |d| d.border_r_1()).when(!ob, |d| d.border_b_1()).when(!ol, |d| d.border_l_1())
                    })
                    .border_color(frame)
                    .bg(theme::bg_editor())
                    .overflow_hidden()
                    .capture_any_mouse_down(cx.listener(move |ws, _, _, cx| {
                        if ws.focused_pane != id {
                            ws.set_focused_pane(id);
                            cx.notify();
                        }
                    }))
                    .child(canvas(move |b, _, _| { cell.borrow_mut().insert(id, b); }, |_, _, _, _| {}).absolute().size_full())
                    .on_drag_move(cx.listener(move |ws, ev: &DragMoveEvent<ui::DraggedItem>, _, cx| ws.update_drop_hint(id, ev.bounds, ev.event.position, cx)))
                    .on_drag_move(cx.listener(move |ws, ev: &DragMoveEvent<ui::DraggedFile>, _, cx| ws.update_drop_hint(id, ev.bounds, ev.event.position, cx)))
                    .on_drop(cx.listener(move |ws, d: &ui::DraggedItem, w, cx| {
                        let zone = ws.drop_hint.filter(|(p, _)| *p == id).map(|(_, z)| z).unwrap_or(DropZone::Center);
                        ws.move_tab(d.tab_id, id, zone, w, cx);
                    }))
                    .on_drop(cx.listener(move |ws, d: &ui::DraggedFile, w, cx| {
                        let zone = ws.drop_hint.filter(|(p, _)| *p == id).map(|(_, z)| z).unwrap_or(DropZone::Center);
                        // (Folders have nothing to open in a split.)
                        let files: Vec<PathBuf> = d.paths.iter().filter(|p| p.is_file()).cloned().collect();
                        match &files[..] {
                            [] => ws.drop_hint = None,
                            [one] => ws.drop_file(one.clone(), id, zone, w, cx),
                            _ => ws.drop_paths(files, id, zone, w, cx),
                        }
                        cx.notify();
                    }))
                    // A Source Control section dragged from the sidebar.
                    .on_drag_move(cx.listener(move |ws, ev: &DragMoveEvent<ui::DraggedGitPart>, _, cx| ws.update_drop_hint(id, ev.bounds, ev.event.position, cx)))
                    .on_drop(cx.listener(move |ws, d: &ui::DraggedGitPart, w, cx| {
                        let zone = ws.drop_hint.filter(|(p, _)| *p == id).map(|(_, z)| z).unwrap_or(DropZone::Center);
                        ws.open_git_part(d.part, Some((id, zone)), w, cx);
                    }))
                    // From Finder (or anywhere): files open where they're dropped, inside the
                    // workspace or not; a folder is added to the workspace.
                    .on_drag_move(cx.listener(move |ws, ev: &DragMoveEvent<gpui::ExternalPaths>, _, cx| ws.update_drop_hint(id, ev.bounds, ev.event.position, cx)))
                    .on_drop(cx.listener(move |ws, d: &gpui::ExternalPaths, w, cx| {
                        let zone = ws.drop_hint.filter(|(p, _)| *p == id).map(|(_, z)| z).unwrap_or(DropZone::Center);
                        ws.drop_paths(d.paths().to_vec(), id, zone, w, cx);
                    }))
                    .child(header)
                    .children(self.render_breadcrumb(id, cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(content)
                            .when(self.find_target(cx).is_some_and(|p| p == id), |d| {
                                d.child(div().absolute().top(px(4.)).left(px(6.)).right(px(14.)).flex().justify_end().child(self.find.clone()))
                            }),
                    )
                    // The split with the keyboard has a line across its top in the theme's own
                    // color (one split or several, empty too); its tabs show the open one by
                    // brightness alone.
                    .when(id == self.focused_pane, |d| {
                        let color = theme::accent();
                        d.child(div().debug_selector(move || format!("pane-focus-line-{id}")).absolute().top_0().left_0().right_0().h(px(2.)).bg(color))
                    })
                    .when_some(self.drop_hint.filter(|(p, _)| *p == id && cx.has_active_drag()).map(|(_, z)| z), |d, zone| {
                        // Shows where the drop lands: the whole pane, or the half that becomes a new split.
                        let overlay = div().absolute().bg(theme::frame_focused().opacity(0.16)).border_2().border_color(theme::frame_focused()).rounded(px(4.));
                        let overlay = match zone {
                            DropZone::Center => overlay.inset_0(),
                            DropZone::Left => overlay.top_0().bottom_0().left_0().w(relative(0.5)),
                            DropZone::Right => overlay.top_0().bottom_0().right_0().w(relative(0.5)),
                            DropZone::Top => overlay.left_0().right_0().top_0().h(relative(0.5)),
                            DropZone::Bottom => overlay.left_0().right_0().bottom_0().h(relative(0.5)),
                        };
                        d.child(overlay)
                    }),
            )
            .children(outline)
            .into_any_element()
    }

    fn update_drop_hint(&mut self, id: usize, bounds: Bounds<Pixels>, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if !bounds.contains(&pos) {
            if self.drop_hint.is_some_and(|(p, _)| p == id) {
                self.drop_hint = None;
                cx.notify();
            }
            return;
        }
        let hint = Some((id, DropZone::at(bounds, pos)));
        if self.drop_hint != hint {
            self.drop_hint = hint;
            cx.notify();
        }
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let screen = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(9.))
            .bg(theme::bg_editor())
            .text_color(theme::fg_muted());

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
            .child(div().mb(px(22.)).text_size(px(12.)).text_color(theme::fg_dim()).child("OSKL Code"))
            .child(
                div()
                    .id("welcome-open")
                    .px(px(16.))
                    .py(px(7.))
                    .rounded(px(5.))
                    .bg(theme::c(0x5ee7c4))
                    .text_color(theme::on(theme::c(0x5ee7c4)))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .on_click(cx.listener(|ws, _, w, cx| ws.open_folder(&OpenFolder, w, cx)))
                    .child(crate::keybindings::shown("Open Folder…   ⌘O")),
            )
            .when(!recent.is_empty(), |d| d.child(div().mt(px(22.)).mb(px(4.)).text_size(px(11.)).text_color(theme::fg_muted()).child("Recent")))
            .children(recent.into_iter().enumerate().map(|(i, f)| {
                let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let parent = f.parent().map(|p| p.to_string_lossy().replacen(&home, "~", 1)).unwrap_or_default();
                div()
                    .id(("recent", i))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .w(px(360.))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(move |ws, _, w, cx| ws.switch_project(f.clone(), w, cx)))
                    .child(ui::folder_icon(&name, false))
                    .child(div().text_color(theme::fg_bright()).child(name))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(11.)).text_color(theme::fg_muted()).child(parent))
            }))
            .into_any_element()
    }

    fn render_output(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.output().len();
        let page = ((self.output_h - 40.) / 18.).max(1.) as isize;
        let title = self.outputs.get(self.output_shown).map(|e| e.title.clone()).unwrap_or_default();
        let (shown, total) = (self.output_shown, self.outputs.len());
        let problems = self.shell.problems;
        let (errors, warnings) = self.problem_counts();
        let tab = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(28.))
                .cursor_pointer()
                .border_b_1()
                .border_color(if on { theme::fg() } else { gpui::transparent_black() })
                .text_color(if on { theme::fg() } else { theme::fg_dim() })
                .hover(|s| s.text_color(theme::fg()))
                .child(label)
        };
        div()
            .key_context("Output")
            .track_focus(&self.output_focus)
            .on_action(cx.listener(|ws, _: &OutputDown, _, cx| ws.output_move(1, cx)))
            .on_action(cx.listener(|ws, _: &OutputUp, _, cx| ws.output_move(-1, cx)))
            .on_action(cx.listener(move |ws, _: &OutputPageDown, _, cx| ws.output_move(page, cx)))
            .on_action(cx.listener(move |ws, _: &OutputPageUp, _, cx| ws.output_move(-page, cx)))
            .on_action(cx.listener(|ws, _: &OutputTop, _, cx| ws.output_move(isize::MIN / 2, cx)))
            .on_action(cx.listener(|ws, _: &OutputBottom, _, cx| ws.output_move(isize::MAX / 2, cx)))
            .on_action(cx.listener(|ws, _: &OutputOpen, w, cx| ws.output_open(w, cx)))
            .on_action(cx.listener(|ws, _: &OutputLeave, w, cx| ws.focus_active(w, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, w, cx| w.focus(&ws.output_focus, cx)))
            .flex()
            .flex_col()
            .flex_none()
            .h(px(self.output_h))
            .relative()
            .bg(theme::bg_editor())
            .border_t_1()
            .border_color(theme::border())
            // Like the sidebar's edge: wide to grab, centered on the line, over what's above.
            .child(deferred(
                div()
                    .id("output-resize")
                    .debug_selector(|| "output-resize".into())
                    .group("output-resize")
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(gpui::px(-GRAB_W / 2.))
                    .h(gpui::px(GRAB_W))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_down(MouseButton::Left, cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                        ws.resizing_output = true;
                        let b = ws.window_bounds.get();
                        ws.resize_grab = (b.bottom() - ev.position.y) / gpui::px(1.) - (ws.output_h + STATUS_H) * ui::scale();
                        cx.stop_propagation();
                    }))
                    .child(div().h(gpui::px(2.)).w_full().group_hover("output-resize", |s| s.bg(theme::focus_border())).when(self.resizing_output, |d| d.bg(theme::focus_border()))),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .px(px(12.))
                    .gap(px(8.))
                    .text_size(px(10.5))
                    .child(tab("output-tab", "Output", !problems).on_click(cx.listener(|ws, _, _, cx| {
                        ws.shell.problems = false;
                        ws.output_sel = 0;
                        cx.notify();
                    })))
                    .child(
                        tab("problems-tab", "Problems", problems)
                            .when(errors + warnings > 0, |t| t.child(ui::badge((errors + warnings).to_string(), if errors > 0 { Severity::Error.color() } else { Severity::Warning.color() }).text_size(px(10.)).h(px(15.)).min_w(px(15.))))
                            .on_click(cx.listener(|ws, _, _, cx| ws.show_problems(cx))),
                    )
                    .child(div().flex_1().min_w_0().text_color(theme::fg_dim()).overflow_hidden().text_ellipsis().whitespace_nowrap().child(if problems { String::new() } else { title }))
                    // Earlier commands' output: older / newer, and the whole list.
                    .when(total > 1 && !problems, |d| {
                        d.child(
                            ui::icon_button("output-older", "chevron-left")
                                .tooltip(ui::tooltip("Older output"))
                                .when(shown == 0, |b| b.opacity(0.4))
                                .on_click(cx.listener(move |ws, _, _, cx| ws.show_output_entry(shown.saturating_sub(1), cx))),
                        )
                        .child(div().text_color(theme::fg_muted()).child(format!("{} / {total}", shown + 1)))
                        .child(
                            ui::icon_button("output-newer", "chevron-right")
                                .tooltip(ui::tooltip("Newer output"))
                                .when(shown + 1 >= total, |b| b.opacity(0.4))
                                .on_click(cx.listener(move |ws, _, _, cx| ws.show_output_entry(shown + 1, cx))),
                        )
                    })
                    .when(total > 0 && !problems, |d| {
                        d.child(
                            ui::icon_button("output-history", "list-flat")
                                .debug_selector(|| "output-history".into())
                                .tooltip(ui::tooltip("Output history: earlier commands in this window"))
                                .when(self.output_history_open, |b| b.bg(theme::selected()))
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.output_history_open = !ws.output_history_open;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(ui::icon_button("output-close", "close").on_click(cx.listener(|ws, _, _, cx| {
                        ws.output_visible = false;
                        cx.notify();
                    }))),
            )
            .when(self.output_history_open && total > 0 && !problems, |d| d.child(deferred(self.render_output_history(cx)).with_priority(2)))
            .child(if problems { self.render_problems(cx) } else if let Some(repo) = self.outputs.get(self.output_shown).and_then(|e| e.force_push.clone()) {
                self.render_rejected_push(repo, cx)
            } else {
                uniform_list(
                    "output",
                    count,
                    cx.processor(|ws, range: Range<usize>, _window, cx| {
                        range
                            .map(|ix| {
                                let Some(line) = ws.output().get(ix) else { return div().id(("out", ix)) };
                                let loc = line.loc.clone();
                                let selected = ix == ws.output_sel && ws.output_focus.is_focused(_window);
                                div()
                                    .id(("out", ix))
                                    .when(selected, |d| d.bg(theme::selected_focused()))
                                    .px(px(12.))
                                    .h(px(18.))
                                    .whitespace_nowrap()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(11.))
                                    .text_color(if line.err { theme::git_deleted() } else if loc.is_some() { theme::fg() } else { theme::fg_dim() })
                                    .when_some(loc, |d, (file, row, _col)| {
                                        d.cursor_pointer().hover(|s| s.underline()).on_click(cx.listener(move |ws, _, window, cx| {
                                            let root = ws.root(cx);
                                            ws.open_file(resolve(&root, &file), Some(row), false, window, cx);
                                        }))
                                    })
                                    .child(line.text.clone())
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.output_scroll)
                .flex_1()
                .into_any_element()
            })
    }

    /// A rejected push's output (short), with Force Push right under the text, where you're
    /// reading: it replaces the remote branch only if nobody pushed since you last fetched.
    fn render_rejected_push(&self, repo: WeakEntity<Repo>, cx: &mut Context<Self>) -> AnyElement {
        let busy = repo.upgrade().is_some_and(|r| r.read(cx).busy.is_some());
        let branch = repo.upgrade().map(|r| r.read(cx).branch_label()).unwrap_or_default();
        div()
            .id("output-rejected")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py(px(4.))
            .children(self.output().iter().map(|line| {
                div()
                    .px(px(12.))
                    .min_h(px(18.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.))
                    .text_color(if line.err { theme::git_deleted() } else { theme::fg_dim() })
                    .child(line.text.clone())
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .pt(px(10.))
                    .child(
                        div()
                            .id("force-push")
                            .debug_selector(|| "force-push".into())
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(24.))
                            .px(px(10.))
                            .rounded(px(4.))
                            .text_size(px(12.))
                            .bg(theme::c(0xc74e39))
                            .text_color(theme::on(theme::c(0xc74e39)))
                            .when(busy, |d| d.opacity(0.6).child(crate::pr_panel::spinner("force-push-spinner", 12.)).child("Pushing…"))
                            .when(!busy, |d| {
                                d.cursor_pointer().hover(|s| s.opacity(0.9)).child(ui::small_icon("arrow-up", theme::on(theme::c(0xc74e39)))).child("Force Push").on_click(cx.listener(move |ws, _, _, cx| {
                                    let Some(repo) = repo.upgrade() else { return };
                                    if let Some(e) = ws.outputs.get_mut(ws.output_shown) {
                                        e.force_push = None;
                                    }
                                    repo.update(cx, |r, cx| r.run_git(vec!["push".into(), "--force-with-lease".into()], cx));
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(div().text_size(px(11.)).text_color(theme::fg_muted()).child(format!("Replaces {branch} on the remote with yours (--force-with-lease: only if nobody pushed since your last fetch)"))),
            )
            .into_any_element()
    }

    /// The output history: newest first, each with when it ran and a ×; Clear all at the bottom.
    fn render_output_history(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.outputs.iter().enumerate().rev().map(|(ix, e)| {
            let on = ix == self.output_shown;
            let row_sel = format!("output-entry-{ix}");
            let x_sel = format!("output-remove-{ix}");
            div()
                .id(("output-entry", ix))
                .debug_selector(move || row_sel)
                .group("output-entry")
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(24.))
                .px(px(10.))
                .mx(px(4.))
                .rounded(px(3.))
                .cursor_pointer()
                .when(on, |d| d.bg(theme::selected_focused()))
                .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.output_history_open = false;
                    ws.show_output_entry(ix, cx);
                }))
                .child(div().size(px(7.)).rounded(px(4.)).bg(if e.err { theme::git_deleted() } else { theme::git_added() }))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(if on { theme::fg_bright() } else { theme::fg() }).child(e.title.clone()))
                .child(div().flex_none().text_color(theme::fg_muted()).child(util::relative_time(e.time)))
                .child(
                    ui::icon_button(("output-remove", ix), "close")
                        .debug_selector(move || x_sel)
                        .tooltip(ui::tooltip("Remove from the history"))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            cx.stop_propagation();
                            ws.remove_output(Some(ix), cx);
                        })),
                )
        });
        div()
            .id("output-history-list")
            .occlude()
            .absolute()
            .top(px(30.))
            .right(px(8.))
            .w(px(380.))
            .max_w(relative(0.94))
            .max_h(px((self.output_h - 36.).max(120.)))
            .py(px(4.))
            .flex()
            .flex_col()
            .bg(theme::bg_popup())
            .border_1()
            .border_color(theme::border_input())
            .rounded(px(6.))
            .shadow_lg()
            .text_size(px(11.))
            .on_mouse_down_out(cx.listener(|ws, _, _, cx| {
                ws.output_history_open = false;
                cx.notify();
            }))
            .child(div().px(px(14.)).py(px(4.)).text_size(px(10.)).text_color(theme::fg_muted()).child("Output history · this window"))
            .child(div().id("output-history-rows").flex_1().min_h_0().overflow_y_scroll().children(rows))
            .child(
                div()
                    .id("output-clear-all")
                    .debug_selector(|| "output-clear-all".into())
                    .mt(px(4.))
                    .mx(px(4.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(3.))
                    .border_t_1()
                    .border_color(theme::border())
                    .cursor_pointer()
                    .text_color(theme::git_deleted())
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(|ws, _, _, cx| ws.remove_output(None, cx)))
                    .child("Clear all"),
            )
    }

    fn render_status(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let repo = self.git.read(cx);
        let base = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(STATUS_H))
            .bg(self.chrome_bg())
            .border_t_1()
            .border_color(self.chrome_border())
            .text_size(px(11.));

        if let Some(mode) = self.cmd_mode {
            let prefix = match mode {
                CmdMode::Command => ":",
                CmdMode::Search => "/",
                CmdMode::Files => "›",
                CmdMode::Buffers => "≡",
                CmdMode::Symbols => "@",
                CmdMode::Themes => "◐",
            };
            let hint = match mode {
                CmdMode::Command => "Tab complete · ↑↓ history · Esc cancel",
                CmdMode::Search => "Enter keep · ⌘G next · Esc cancel",
                CmdMode::Files => "↑↓ select · Enter open here · Esc cancel",
                CmdMode::Buffers => "↑↓ select · Enter show · Esc cancel",
                CmdMode::Symbols => "↑↓ select · Enter go there · Esc cancel",
                CmdMode::Themes => "↑↓ shows each · Enter keeps · Esc goes back",
            };
            return base
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .h(px(STATUS_H + 4.))
                .bg(theme::bg_editor())
                .border_color(theme::focus_border())
                .child(div().w(px(24.)).flex().justify_center().font_family(theme::MONO_FONT).text_color(theme::accent()).child(prefix))
                .child(div().flex_1().min_w(px(180.)).font_family(theme::MONO_FONT).child(self.cmd.clone()))
                .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().px(px(10.)).text_color(theme::fg_muted()).child(crate::keybindings::shown(hint)));
        }

        let branch = repo.branch_label();
        let st = &repo.status;
        let sync = match (st.behind, st.ahead) {
            (0, 0) if st.upstream.is_some() => String::new(),
            (b, a) if st.upstream.is_some() => format!("{b}↓ {a}↑"),
            _ => String::new(),
        };
        // Blame applies to editors and to both sides of any diff.
        let blame_on = match self.active.and_then(|a| self.tabs.get(a)).map(|t| &t.kind) {
            Some(TabKind::Diff(d)) => Some(d.read(cx).show_blame),
            Some(TabKind::DiffEdit(d)) => Some(d.read(cx).right.read(cx).blame_gutter),
            Some(TabKind::Editor(e)) => Some(e.read(cx).blame_gutter),
            _ => None,
        };
        let editor_info = self.active_editor().map(|e| {
            let e = e.read(cx);
            let (row, col) = e.cursor_rc();
            let sel = e.buf.sel.range().len();
            let indent = if e.buf.indent.starts_with('\t') { "Tabs".to_string() } else { format!("Spaces: {}", e.buf.indent.len()) };
            let lang = e.path.as_ref().and_then(|p| p.extension()).map(|x| x.to_string_lossy().to_uppercase()).unwrap_or("Plain Text".into());
            (
                if sel > 0 { format!("Ln {}, Col {} ({sel} selected)", row + 1, col + 1) } else { format!("Ln {}, Col {}", row + 1, col + 1) },
                indent,
                if e.buf.crlf { "CRLF" } else { "LF" },
                lang,
            )
        });
        let item = |id: &'static str| div().id(id).debug_selector(move || id.to_string()).flex().flex_none().whitespace_nowrap().items_center().gap(px(4.)).px(px(8.)).h_full().cursor_pointer().hover(|s| s.bg(theme::hover()));
        // Nothing in the bar is squeezed: as the window narrows, the less needed items leave it.
        let room = window.viewport_size().width / gpui::px(1.) / ui::scale();
        let (show_hints, show_toggles, show_format) = (room >= 1380., room >= 1040., room >= 780.);
        let hint = |key: &str, label: &str| {
            div()
                .flex()
                .flex_none()
                .whitespace_nowrap()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .child(div().px(px(4.)).rounded(px(3.)).bg(theme::badge()).text_color(theme::fg_bright()).child(crate::keybindings::shown(key.to_string())))
                .child(div().text_color(theme::fg_muted()).child(label.to_string()))
        };
        let pane_count = self.panes.len();
        // When the window runs out of room the left side is cut at its end, never the right.
        let left = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .overflow_hidden()
            .child(div().flex().flex_none().items_center().gap(px(5.)).px(px(8.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(div().size(px(8.)).rounded(px(2.)).bg(theme::accent())).when(self.zoomed, |d| d.child("Max")))
        .child(
            item("status-branch")
                .when(!branch.is_empty(), |d| d.child(ui::small_icon("git", theme::fg())).child(div().max_w(px(180.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(branch.clone())))
                .on_click(cx.listener(|ws, _, window, cx| ws.open_cmd(CmdMode::Command, "checkout ", window, cx))),
        )
        .when(!sync.is_empty(), |d| {
            d.child(
                item("status-sync")
                    .child(ui::small_icon("sync", theme::fg()))
                    .child(sync)
                    .on_click(cx.listener(|ws, _, _, cx| ws.git.update(cx, |r, cx| r.run_git(vec!["pull".into()], cx)))),
            )
        })
        .when_some(repo.busy.clone(), |d, busy| d.child(div().flex_none().max_w(px(200.)).overflow_hidden().text_ellipsis().whitespace_nowrap().px(px(8.)).text_color(theme::fg_dim()).child(format!("⟳ {busy}"))))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px(px(8.))
                .overflow_hidden()
                .whitespace_nowrap()
                .when_some(self.message.clone(), |d, (msg, err)| d.text_color(if err { theme::git_deleted() } else { theme::fg() }).child(msg)),
        )
        .when(self.message.is_none() && show_hints, |d| {
            // Hints show the shortcuts as currently configured (they're editable).
            let k = |name: &str, fallback: &str| crate::keybindings::shortcut_label(name).unwrap_or_else(|| fallback.to_string());
            let dirs = crate::keybindings::direction_letters();
            d.child(hint(&k("FindFile", "⌘P"), "file"))
                .child(hint(&k("SplitRight", "⌘\\"), "split"))
                .child(hint(&k("NewTerminal", "⌘T"), "term"))
                .child(hint(&k("CommandPalette", "⌘;"), "cmd"))
                .when(pane_count > 1, |d| d.child(hint(&format!("⌘⌥ {dirs}"), "move")))
        })
        ;
        // Web pages: Open in Browser and Go Live, while an HTML file is in front; the server's
        // address (its menu) while it runs.
        let html = self.active_editor().and_then(|e| e.read(cx).path.clone()).filter(|p| crate::live_server::is_html(p));
        let live_port = self.live.as_ref().map(|l| l.port);
        let right = div().flex().flex_none().h_full().items_center()
        .when_some(html.clone(), |d, p| {
            d.child(
                item("status-open-browser")
                    .tooltip(ui::tooltip("Open this page in the default browser, from disk (:browser)"))
                    .child(ui::small_icon("globe", theme::fg()))
                    .when(show_toggles, |d| d.child("Open in Browser"))
                    .on_click(cx.listener(move |ws, _, _, cx| ws.open_in_browser(p.clone(), cx))),
            )
        })
        .when_some(html.filter(|_| live_port.is_none()), |d, p| {
            d.child(
                item("status-go-live")
                    .tooltip(ui::tooltip("Live Server: serve this page and reload the browser when a file changes (:golive)"))
                    .child(ui::small_icon("play", theme::fg()))
                    .child("Go Live")
                    .on_click(cx.listener(move |ws, _, window, cx| ws.go_live(p.clone(), window, cx))),
            )
        })
        .when_some(live_port, |d, port| {
            d.child(
                item("status-live")
                    .tooltip(ui::tooltip("Live Server is running: open, copy its address or stop it"))
                    .child(div().size(px(7.)).rounded(px(4.)).bg(theme::git_added()))
                    .child(format!("Live :{port}"))
                    .on_click(cx.listener(|ws, ev: &ClickEvent, _, cx| {
                        ws.live_menu = if ws.live_menu.is_some() { None } else { Some(point(ev.position().x + gpui::px(60.), ev.position().y - gpui::px(14.))) };
                        cx.notify();
                    })),
            )
            // Stop in one click, right beside it.
            .child(
                div()
                    .id("status-live-stop")
                    .debug_selector(|| "status-live-stop".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .h_full()
                    .pr(px(6.))
                    .cursor_pointer()
                    .tooltip(ui::tooltip("Stop Live Server"))
                    .on_click(cx.listener(|ws, _, _, cx| ws.stop_live(cx)))
                    .child(ui::small_icon("close", theme::fg_muted())),
            )
        })
        .child({
            let (e, w) = self.problem_counts();
            item("status-problems")
                .tooltip(ui::tooltip("Problems (:problems) — lint on save, TypeScript check on save"))
                .child(ui::small_icon("error", if e > 0 { Severity::Error.color() } else { theme::fg_muted() }))
                .child(e.to_string())
                .child(ui::small_icon("warning", if w > 0 { Severity::Warning.color() } else { theme::fg_muted() }))
                .child(w.to_string())
                .when(self.tsc_running, |d| d.child(div().text_color(theme::fg_muted()).child("tsc…")))
                .on_click(cx.listener(|ws, _, _, cx| ws.toggle_problems(cx)))
        })
        .when_some(editor_info, |d, (pos, indent, eol, lang)| {
            d.child(item("status-pos").child(pos).on_click(cx.listener(|ws, _, w, cx| ws.go_to_line(&GoToLine, w, cx))))
                .when(show_format, |d| d.child(item("status-indent").child(indent)).child(item("status-enc").child("UTF-8")).child(item("status-eol").child(eol)))
                .child(item("status-lang").child(lang))
        })
        .when_some(blame_on.filter(|_| show_format), |d, on| {
            d.child(
                item("status-blame")
                    .tooltip(ui::tooltip("Blame: who wrote each line, on both sides of a diff (⌥⌘B)"))
                    .when(on, |b| b.bg(theme::selected()))
                    .child(ui::small_icon("blame", theme::fg()))
                    .child("Blame")
                    .on_click(cx.listener(|ws, _, w, cx| ws.toggle_blame(&ToggleBlame, w, cx))),
            )
        })
        .when(show_toggles, |d| d.child({
            let on = self.settings.format_on_save;
            item("status-format")
                .tooltip(ui::tooltip("Format on save, ⌘S and auto save, with your project's formatter (click to toggle, :formatonsave on|off)"))
                .child(ui::small_icon(if on { "check" } else { "close" }, if on { theme::git_added() } else { theme::fg_muted() }))
                .child("Format")
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.settings.format_on_save = !ws.settings.format_on_save;
                    ws.settings.save();
                    let on = ws.settings.format_on_save;
                    ws.flash(format!("Format on save {}", if on { "on" } else { "off" }), false, cx);
                }))
        })
        .child({
            let on = crate::editor::word_wrap();
            item("status-wrap")
                .tooltip(ui::tooltip("Word wrap: long lines continue on the next row (⌥Z, :wrap on|off)"))
                .child(ui::small_icon(if on { "check" } else { "close" }, if on { theme::git_added() } else { theme::fg_muted() }))
                .child("Wrap")
                .on_click(cx.listener(|ws, _, _, cx| {
                    let on = !crate::editor::word_wrap();
                    ws.set_word_wrap(on, cx);
                }))
        })
        .child({
            let on = crate::editor::minimap();
            item("status-minimap")
                .tooltip(ui::tooltip("Minimap beside code files: the part on screen is shaded, click or drag to scroll (:minimap on|off)"))
                .child(ui::small_icon(if on { "check" } else { "close" }, if on { theme::git_added() } else { theme::fg_muted() }))
                .child("Minimap")
                .on_click(cx.listener(|ws, _, _, cx| {
                    let on = !crate::editor::minimap();
                    ws.set_minimap(on, cx);
                }))
        })
        .child({
            let on = self.settings.autosave;
            item("status-autosave")
                .tooltip(ui::tooltip("Auto save after 1s (click to toggle, :autosave on|off)"))
                .child(ui::small_icon(if on { "check" } else { "close" }, if on { theme::git_added() } else { theme::fg_muted() }))
                .child("Auto Save")
                .on_click(cx.listener(|ws, _, _, cx| {
                    let on = !ws.settings.autosave;
                    ws.set_autosave(on, cx);
                }))
        }))
        .children(self.render_sync_item(cx))
        .children(self.render_update_item(cx))
        .child(
            item("status-keys")
                .child(ui::small_icon("terminal", theme::fg()))
                .on_click(cx.listener(|ws, _, w, cx| ws.open_cmd(CmdMode::Command, "", w, cx))),
        );
        base.child(left).child(right)
    }

    fn render_cmd_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.cmd_mode.is_none() || self.cmd_items.is_empty() {
            return None;
        }
        let max = 12;
        let start = self.cmd_sel.saturating_sub(max - 1);
        let rows = self.cmd_items.iter().enumerate().skip(start).take(max).map(|(ix, item)| {
            let selected = ix == self.cmd_sel;
            let highlights: Vec<(Range<usize>, HighlightStyle)> = item
                .positions
                .iter()
                .filter(|p| **p < item.label.len())
                .map(|&p| {
                    let end = p + item.label[p..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                    (p..end, HighlightStyle { color: Some(theme::c(0x2aaaff)), font_weight: Some(FontWeight::BOLD), ..Default::default() })
                })
                .collect();
            let is_file = self.cmd_mode == Some(CmdMode::Files);
            let theme_row = (self.cmd_mode == Some(CmdMode::Themes)).then(|| theme::Theme::from_id(&item.value));
            div()
                .id(("cmd-item", ix))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(24.))
                .px(px(10.))
                .rounded(px(3.))
                .cursor_pointer()
                .when(selected, |d| d.bg(theme::selected_focused()))
                .hover(|s| s.bg(theme::hover()))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.cmd_sel = ix;
                    ws.cmd_nav = true;
                    ws.submit_cmd(window, cx);
                }))
                .when(is_file, |d| d.child(ui::file_icon(&item.label)))
                // A theme shows when it's clicked or reached with ↑↓, not as the mouse passes.
                .when_some(theme_row, |d, t| d.child(crate::theme_preview::chip(t)))
                .child(div().flex_none().text_color(theme::fg_bright()).child(StyledText::new(item.label.clone()).with_highlights(highlights)))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(11.)).text_color(theme::fg_muted()).child(item.detail.clone()))
        });
        Some(
            div()
                .absolute()
                .bottom(px(STATUS_H + 4.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("cmd-popup")
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w(px(640.))
                        .max_w(relative(0.96))
                        .p(px(4.))
                        .mb(px(4.))
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(theme::border_input())
                        .rounded(px(6.))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .children(rows),
                )
                .into_any_element(),
        )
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
    let (dir_part, name_prefix) = match arg.rsplit_once(crate::system::SEPARATORS) {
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

/// The line at a side strip's edge (its left one, or the right), from under the window's top bar
/// down: the bar goes over it in one piece.
fn edge_under_bar(left: bool) -> Div {
    div().absolute().top(px(shell::TITLE_H)).bottom_0().w(gpui::px(1.)).when(left, |d| d.left_0()).when(!left, |d| d.right_0()).bg(theme::border())
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.draw(window, cx);
        #[cfg(not(target_os = "macos"))]
        let page = crate::window_frame::around(page, window);
        page
    }
}

impl Workspace {
    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.ask.is_none() && let Some(ask) = self.pending_ask.take() {
            self.open_ask(ask, window, cx);
        }
        // Diagrams are drawn as sharp as this display needs.
        preview::set_display_scale(window.scale_factor());
        let bounds_cell = self.window_bounds.clone();
        self.measure_shell(window);
        if let Some(shown) = self.render_present(window, cx) {
            return shown;
        }
        if let Some(page) = self.render_welcome_page(window, cx) {
            return page;
        }
        self.settle_pin(window, cx);
        let sidebar: AnyElement = match self.side {
            Side::Files => self.with_code_tabs(self.tree.clone().into_any_element(), cx),
            Side::Git => self.git_panel.clone().into_any_element(),
            Side::Databases => {
                let roots = self.db_roots(cx);
                self.db_panel.update(cx, |p, cx| p.set_roots(roots, cx));
                self.db_panel.clone().into_any_element()
            }
            Side::Api => {
                let roots = self.api_roots(cx);
                self.api_panel.update(cx, |p, cx| p.set_roots(roots, cx));
                self.api_panel.clone().into_any_element()
            }
            Side::Docker => self.docker_panel.clone().into_any_element(),
            Side::Notes => {
                self.sync_notes(cx);
                self.notes_panel.clone().into_any_element()
            }
            Side::Search => self.with_code_tabs(self.search.clone().into_any_element(), cx),
            Side::Outline => {
                let outline = self.render_outline(cx);
                self.with_code_tabs(outline, cx)
            }
            Side::Usages => self.with_code_tabs(self.usages.clone().into_any_element(), cx),
            Side::Prs => {
                let root = self.git.read(cx).root.clone();
                let pr = self.active.and_then(|i| match &self.tabs.get(i)?.kind {
                    TabKind::Pr(v) => Some(v.clone()),
                    _ => None,
                });
                let (repos, git, picked) = (self.repos.clone(), self.git.clone(), self.picked_repos(cx));
                let roots: Vec<PathBuf> = picked.iter().map(|r| r.read(cx).root.clone()).collect();
                self.pr_panel.update(cx, |p, cx| {
                    p.set_repos(repos, git, picked, cx);
                    p.set_roots(roots, root, cx);
                    p.set_pr(pr, cx);
                });
                self.pr_panel.clone().into_any_element()
            }
            Side::Sync => self.render_sync(cx).into_any_element(),
            Side::Keys => div().flex().flex_col().size_full().child(self.render_settings_tabs(cx)).child(div().flex_1().min_h_0().child(self.keys.clone())).into_any_element(),
            Side::Settings => self.render_settings(cx).into_any_element(),
        };
        let right = self.settings.sidebar_right;
        // The window buttons sit over the top-left corner: whatever is there makes room for them.
        let lights = shell::lights(window);
        // The window buttons sit in the title bar; in zen mode, with it gone, they float over the editor.
        let pin = self.pin();
        self.lights_pad = if lights && (self.shell.zen || (pin.is_some() && !self.pin_strip())) { LIGHTS_W } else { 0. };
        let overlay = self.shell.overlay && self.side_visible;
        let activity_w = self.activity_w();
        let spaces_at = self.spaces_at();
        // Spaces at the bottom of the sidebar: there when it's shown beside the editor, else
        // the strip beside it.
        let strip = spaces_at == crate::settings::SpacesAt::Bottom && self.side_visible && !overlay;
        let side_block = self.side_visible.then(|| {
            // A wide grab area centered on the thin line, drawn over the editor beside it
            // (deferred), so the edge is easy to catch and always gets the mouse first.
            let handle = div()
                .id("side-resize")
                .debug_selector(|| "side-resize".into())
                .group("side-resize")
                .absolute()
                .top_0()
                .bottom_0()
                .w(gpui::px(GRAB_W))
                .when(!right, |d| d.right(gpui::px(-GRAB_W / 2.)))
                .when(right, |d| d.left(gpui::px(-GRAB_W / 2.)))
                .flex()
                .justify_center()
                .cursor(CursorStyle::ResizeLeftRight)
                .on_mouse_down(MouseButton::Left, cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                    ws.resizing_side = true;
                    ws.resize_grab = ws.side_edge_distance(ev.position) - (ws.side_w + ws.activity_w()) * ui::scale();
                    cx.stop_propagation();
                }))
                .child(div().w(gpui::px(2.)).h_full().group_hover("side-resize", |s| s.bg(theme::focus_border())).when(self.resizing_side, |d| d.bg(theme::focus_border())));
            let panel = div()
                .flex_none()
                // Its width is kept, but in a small window it leaves the editors their room.
                .w(px(if overlay {
                    self.side_w.min(320.).min(window.viewport_size().width / gpui::px(1.) / ui::scale() - self.activity_w() - 16.)
                } else {
                    self.side_w.min((window.viewport_size().width / gpui::px(1.) / ui::scale() - self.activity_w() - 260.).max(170.))
                }))
                .h_full()
                .min_w_0()
                .overflow_hidden()
                .px(px(5.))
                .when(!right && !self.bar_over_main(), |d| d.border_r_1())
                .when(!right && self.bar_over_main(), |d| d.relative().child(edge_under_bar(false)))
                .when(right, |d| d.border_l_1())
                .border_color(theme::border())
                .text_size(px(11.))
                .bg(theme::bg_side())
                .debug_selector(|| "side-panel".into());
            // The bar over the main area only: the sidebar goes up to the window's top, the window
            // buttons and the sidebar's button on its first strip.
            let lights = (self.bar_over_main() && !right).then(|| {
                let name = if self.has_project { self.root(cx).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() } else { "No folder".into() };
                self.moves_window(div(), cx)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .h(px(crate::workspace::shell::TITLE_H))
                    // In the project's color, like the title bar beside it: out to the panel's edges.
                    .mx(px(-5.))
                    .pr(px(5.))
                    .bg(self.chrome_bg())
                    .border_b_1()
                    .border_color(self.chrome_border())
                    // Beside the window buttons: the project, which opens the project switcher.
                    .pl(if shell::lights(window) { gpui::px(LIGHTS_W) } else { px(9.) })
                    .child(
                        div()
                            .id("title-project")
                            .debug_selector(|| "title-project".into())
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(5.))
                            .h(px(24.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::fg_bright())
                            .hover(|s| s.bg(theme::hover()))
                            .tooltip(ui::tooltip("Projects and windows"))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(name))
                            .child(ui::small_icon("chevron-down", theme::fg_muted()).size(px(10.)))
                            .on_click(cx.listener(|ws, _, w, cx| {
                                ws.shell.project_menu = !ws.shell.project_menu;
                                if !ws.shell.project_menu && ws.cancel_color_input(cx) {
                                    ws.focus_active(w, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .children(self.pin_button(cx))
                    .child(
                        div()
                            .id("title-sidebar")
                            .debug_selector(|| "title-sidebar".into())
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .tooltip(ui::tooltip("Show or hide the sidebar (⌘B)"))
                            .on_mouse_down(MouseButton::Left, shell::own_double_click)
                            .on_click(cx.listener(|ws, _, w, cx| ws.toggle_sidebar(&ToggleSidebar, w, cx)))
                            .child(ui::small_icon("sidebar", theme::accent())),
                    )
            });
            let lights = if self.pin_strip() { self.render_pin_strip(window, cx) } else { lights };
            let panel = if strip || lights.is_some() {
                panel
                    .flex()
                    .flex_col()
                    .children(lights)
                    .child(div().flex().flex_col().flex_1().min_h_0().child(sidebar))
                    .when(strip, |d| d.child(self.render_space_strip(cx)))
            } else {
                panel.child(sidebar)
            };
            if overlay {
                // A narrow window: the sidebar lies over the editor, and a click outside closes it.
                deferred(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .occlude()
                        .flex()
                        .when(!right, |d| d.left(px(activity_w)).right_0())
                        .when(right, |d| d.right(px(activity_w)).left_0().justify_end())
                        .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| {
                            ws.side_visible = false;
                            ws.focus_active(window, cx);
                            cx.notify();
                        }))
                        .child(div().h_full().shadow_lg().occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(panel)),
                )
                .into_any_element()
            } else {
                div().relative().flex().h_full().child(panel).child(deferred(handle)).into_any_element()
            }
        });
        let framed = pin == Some(ws_pins::Pin::Terminal) && !self.shell.zen;
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            // Pinned terminals sit in a thin frame in the sidebar's colour.
            .child(div().flex().flex_1().min_h_0().p(px(if framed { 5. } else { 2. })).when(framed, |d| d.bg(theme::bg_side())).child(if self.zoomed || self.shell.zen {
                self.render_pane(self.focused_pane, true, cx)
            } else {
                let layout = self.layout.clone();
                self.render_layout(&layout, String::new(), true, cx)
            }))
            .when(self.output_visible && !self.shell.zen, |d| d.child(self.render_output(cx)))
            .into_any_element();
        let activity = (!self.settings.nav_top && pin.is_none()).then(|| self.render_activity_bar(window, cx).into_any_element());
        // The views in the title bar, beside the sidebar: the bar is over the main area only.
        let over_main = self.bar_over_main();
        let main = if over_main {
            div().flex().flex_col().flex_1().min_w_0().h_full().children(self.render_title_bar(window, cx)).child(main).into_any_element()
        } else {
            main
        };
        let outer = spaces_at == crate::settings::SpacesAt::Outer;
        // It starts under the title bar's height, whether that bar is above it or only beside it
        // (the sidebar shown, a pinned space): the spaces stay in one place from space to space.
        let bar_above = !over_main && pin.is_none() && !self.shell.zen;
        let rail_top = if bar_above { 0. } else { crate::workspace::shell::TITLE_H };
        // Pinned terminals have no sidebar to hold the row of spaces: it's along the bottom.
        let row = pin == Some(ws_pins::Pin::Terminal) && spaces_at == crate::settings::SpacesAt::Bottom && !self.shell.zen;
        let rail = (!strip && !row).then(|| self.render_space_rail(right, outer, rail_top, cx));
        let (inner_rail, outer_rail) = if outer { (None, rail) } else { (rail, None) };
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
                // A key the program in a terminal took (zellij's ⌥h…) is its, not an arrow.
                if crate::terminal::took(&ev.keystroke) {
                    return;
                }
                if let Some(arrow) = crate::keybindings::translate_arrow(&ev.keystroke) {
                    cx.stop_propagation();
                    window.defer(cx, move |window, cx| {
                        window.dispatch_keystroke(arrow, cx);
                    });
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, ev: &MouseDownEvent, window, cx| {
                // Clicks inside the popup / command bar stop propagation; anything else dismisses it.
                // Leave focus wherever the click put it.
                let _ = window;
                if !ws.update_card_at.get().contains(&ev.position) && std::mem::take(&mut ws.update_open) {
                    cx.notify();
                }
                if std::mem::take(&mut ws.shell.project_menu) {
                    ws.cancel_color_input(cx);
                    cx.notify();
                }
                if ws.cmd_mode.take().is_some() {
                    ws.cmd_items.clear();
                    ws.return_focus = None;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|ws, _: &crate::update::CheckForUpdates, _, cx| ws.check_for_updates(true, cx)))
            .on_action(cx.listener(Self::find_file))
            .on_action(cx.listener(Self::go_to_symbol))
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
            .on_action(cx.listener(Self::toggle_focus_mode))
            .on_action(cx.listener(Self::toggle_pin))
            .on_action(cx.listener(|ws, _: &ViewCode, w, cx| ws.go_to_view(ws_views::View::Code, w, cx)))
            .on_action(cx.listener(|ws, _: &ViewReview, w, cx| ws.go_to_view(ws_views::View::Review, w, cx)))
            .on_action(cx.listener(|ws, _: &ViewHistory, w, cx| ws.go_to_view(ws_views::View::History, w, cx)))
            .on_action(cx.listener(|ws, _: &ViewData, w, cx| ws.go_to_view(ws_views::View::Data, w, cx)))
            .on_action(cx.listener(|ws, _: &ViewApi, w, cx| ws.go_to_view(ws_views::View::Api, w, cx)))
            .on_action(cx.listener(|ws, _: &ViewNotes, w, cx| ws.go_to_view(ws_views::View::Notes, w, cx)))
            .on_action(cx.listener(|ws, _: &ViewDocker, w, cx| ws.go_to_view(ws_views::View::Docker, w, cx)))
            .on_action(cx.listener(Self::open_in_default_app))
            .on_action(cx.listener(Self::reopen_closed_tab))
            .on_action(cx.listener(|ws, _: &NewUntitled, window, cx| ws.new_untitled(None, window, cx)))
            .on_action(cx.listener(Self::export_html))
            .on_action(cx.listener(Self::export_pdf))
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
            .on_action(cx.listener(|ws, _: &Present, w, cx| ws.toggle_present(w, cx)))
            .on_action(cx.listener(|ws, _: &ShowWelcome, w, cx| ws.show_welcome(w, cx)))
            .on_action(cx.listener(Self::exit_zen))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_output))
            .on_action(cx.listener(Self::on_focus_editor))
            .on_action(cx.listener(Self::on_focus_sidebar))
            .on_action(cx.listener(Self::on_focus_commit))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::close_active))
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
                    ws.side_w = (w / ui::scale() - ws.activity_w()).clamp(170., 900.);
                }
                if ws.resizing_output {
                    ws.output_h = (((b.bottom() - ev.position.y) / gpui::px(1.) - ws.resize_grab) / ui::scale() - STATUS_H).clamp(80., (b.size.height / gpui::px(1.)) / ui::scale() * 0.8);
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
            .bg(theme::bg_editor())
            .text_color(theme::fg())
            .font_family(theme::UI_FONT)
            .text_size(theme::ui_text())
            .child(canvas(move |b, _, _| bounds_cell.set(b), |_, _, _, _| {}).absolute().size_full())
            .when(!over_main, |d| d.children(self.render_title_bar(window, cx)))
            .child(if self.shell.zen {
                div().flex().flex_1().min_h_0().child(main)
            } else if right {
                div().relative().flex().flex_1().min_h_0().child(main).children(inner_rail).children(side_block).children(outer_rail).children(activity)
            } else {
                div().relative().flex().flex_1().min_h_0().children(activity).children(outer_rail).children(side_block).children(inner_rail).child(main)
            })
            .when(row, |d| d.child(div().flex_none().bg(theme::bg_side()).child(self.render_space_strip(cx))))
            // The command line lives in the status bar, so it stays while one is open.
            .children(((!self.shell.zen && pin.is_none_or(|p| p.has_status())) || self.cmd_mode.is_some()).then(|| self.render_status(window, cx)))
            .children(self.render_live_menu(cx))
            .children(self.render_cmd_popup(cx))
            .children(self.render_chord_hints(window))
            .children(self.render_project_menu(window, cx))
            .children(self.render_update_card(cx))
            .children(self.render_zen_note())
            .children(self.render_pin_over(cx))
            .children(overview)
            .children(self.render_undo_toast(cx))
            .children(self.render_ask(cx))
            .into_any_element()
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
    crate::system::canonical(&dir).unwrap_or(dir)
}

fn root_is_project(root: &Path) -> bool {
    root != no_project_dir()
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod git_tests;

#[cfg(test)]
#[path = "ws_md_tests.rs"]
mod md_tests;

#[cfg(test)]
#[path = "ws_preview_tests.rs"]
mod preview_tests;

#[cfg(test)]
#[path = "ws_editor_tests.rs"]
mod editor_tests;

#[cfg(test)]
mod ui_tests {
    use super::{CmdMode, TabKind, Workspace};
    use gpui::{TestAppContext, VisualTestContext};

    fn setup(cx: &mut TestAppContext) -> (gpui::Entity<Workspace>, &mut VisualTestContext) {
        setup_with(cx, |_| {})
    }

    /// Like `setup`, letting the test fill the project folder before the window opens.
    pub(super) fn setup_with(cx: &mut TestAppContext, prepare: impl FnOnce(&std::path::Path)) -> (gpui::Entity<Workspace>, &mut VisualTestContext) {
        let home = std::env::temp_dir().join(format!("oskl-ui-test-{}", std::process::id()));
        // Each test gets its own project so saved sessions don't clash between parallel tests.
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let project = home.join(format!("project-{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&project).unwrap();
        // Keep the test away from the real settings and shortcuts.
        unsafe { std::env::set_var("HOME", &home) };
        // Real folders: the file watcher and git wake tasks from their own threads.
        cx.executor().allow_parking();
        cx.update(|cx| {
            // As the app starts: the kit's widgets and text selection.
            crate::keybindings::init_kit(cx);
            crate::editor::bind_keys();
            crate::list_keys::bind_keys();
            crate::workspace::bind_keys();
            crate::file_tree::bind_keys();
            crate::git_panel::bind_keys();
            crate::db_view::bind_keys();
            crate::preview::bind_keys();
            crate::notes::page::bind_keys();
            crate::git_panel::pr::bind_keys();
            crate::api_view::bind_keys();
            crate::diff_view::bind_keys();
            crate::commit_view::bind_keys();
            crate::search::bind_keys();
            crate::findbar::bind_keys();
            crate::diff_edit::bind_keys();
            crate::dialog::bind_keys();
            crate::keybindings::apply(cx);
        });
        prepare(&project);
        cx.add_window_view(|window, cx| Workspace::new(project, window, cx))
    }

    /// `main` and `feature` both changed line 1 of a.txt, and `git merge feature` stopped on it.
    pub(super) fn merge_in_conflict(dir: &std::path::Path) {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).env("GIT_EDITOR", "true").output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("printf 'base\\nkeep\\n' > a.txt && git add . && git commit -qm base");
        sh("git switch -qc feature && printf 'theirs\\nkeep\\n' > a.txt && git commit -qam feat");
        sh("git switch -q main && printf 'ours\\nkeep\\n' > a.txt && git commit -qam mine");
        sh("git merge feature");
    }

    pub(super) fn git_out(dir: &std::path::Path, args: &[&str]) -> String {
        String::from_utf8_lossy(&std::process::Command::new("git").args(args).current_dir(dir).output().unwrap().stdout).trim().to_string()
    }

    #[test]
    fn panes_know_which_sides_meet_the_window() {
        use super::Layout;
        let l = Layout::Split { vertical: true, ratio: 0.5, a: Box::new(Layout::Pane(1)), b: Box::new(Layout::Split { vertical: false, ratio: 0.5, a: Box::new(Layout::Pane(2)), b: Box::new(Layout::Pane(3)) }) };
        // top, right, bottom, left
        assert_eq!(l.outer_sides(1, false), Some([true, false, true, true]));
        assert_eq!(l.outer_sides(2, false), Some([true, true, false, false]));
        assert_eq!(l.outer_sides(3, false), Some([false, true, true, false]));
        // Stacked in a narrow window, side by side becomes one above the other.
        assert_eq!(l.outer_sides(1, true), Some([true, true, false, true]));
        assert_eq!(Layout::Pane(4).outer_sides(4, false), Some([true; 4]));
        assert_eq!(l.outer_sides(9, false), None);
    }

    #[gpui::test]
    fn pictures_and_documents_in_commits_open_as_previews(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            // Binary bytes (a NUL early on), as pictures and PDFs have.
            sh("printf '\\211PNG\\r\\n\\032\\n\\000\\000one' > pic.png && printf 'a,b\\n1,2\\n' > t.csv && git add . && git commit -qm add");
            sh("git rm -q pic.png && printf 'a,b\\n1,3\\n' > t.csv && git commit -qam change");
        });
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let (first, second) = (git_out(&root, &["rev-parse", "HEAD~1"]), git_out(&root, &["rev-parse", "HEAD"]));
        let active = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.panes[ws.focused_pane].active.and_then(|t| ws.tab_ix(t)).map(|ix| match &ws.tabs[ix].kind {
            TabKind::Preview(v) => format!("preview {} {}", v.read(cx).title(), std::fs::read(&v.read(cx).path).map(|b| b.len()).unwrap_or(0)),
            TabKind::Diff(d) => format!("diff {}", d.read(cx).spec.path),
            _ => "other".into(),
        }));
        use crate::{git::Rev, request::DiffSpec};
        let spec = |path: &str, left: Rev, right: Rev| DiffSpec { path: path.into(), old_path: None, left, right, back: None };
        let size = git_out(&root, &["cat-file", "-s", &format!("{first}:pic.png")]);
        // Added in the first commit: the picture as it is there, named with the commit.
        ws.update_in(cx, |ws, window, cx| ws.open_diff(spec("pic.png", Rev::Empty, Rev::Commit(first.clone())), true, window, cx));
        cx.run_until_parked();
        assert_eq!(active(cx).unwrap(), format!("preview pic.png ({}) {size}", &first[..7]));
        // Deleted in the second: its old side.
        ws.update_in(cx, |ws, window, cx| ws.open_diff(spec("pic.png", Rev::Commit(first.clone()), Rev::Empty), true, window, cx));
        cx.run_until_parked();
        assert_eq!(active(cx).unwrap(), format!("preview pic.png ({}) {size}", &first[..7]));
        // Text that renders (CSV, Markdown, SVG) keeps its line diff, and can be shown rendered.
        ws.update_in(cx, |ws, window, cx| ws.open_diff(spec("t.csv", Rev::Commit(first.clone()), Rev::Commit(second.clone())), true, window, cx));
        cx.run_until_parked();
        assert_eq!(active(cx).unwrap(), "diff t.csv");
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let b = cx.debug_bounds("diff-preview").expect("a preview button");
        cx.simulate_click(b.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(active(cx).unwrap(), format!("preview Table t.csv ({}) 8", &second[..7]));
    }

    #[gpui::test]
    fn conflict_accept_both_save_stages_then_commit_merge(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, merge_in_conflict);
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let op = ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.op.clone()).expect("merge detected");
        assert_eq!(op.label, "Merging feature");
        let msg = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).commit_input.read(cx).text());
        assert!(msg.starts_with("Merge branch 'feature'"), "message prefilled: {msg}");
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        ed.update(cx, |e, cx| {
            e.refresh_conflicts();
            assert_eq!(e.conflicts.len(), 1);
            e.resolve_conflict(0, crate::editor::ConflictAction::Both, cx);
        });
        assert_eq!(ed.read_with(cx, |e, _| e.text()), "ours\ntheirs\nkeep\n");
        crate::keybindings::press(cx, "cmd-s");
        cx.run_until_parked();
        assert!(ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.conflicts.is_empty()), "saved without markers → staged");
        ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.commit(None, false, false, window, cx)));
        cx.run_until_parked();
        assert!(ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.op.is_none()), "merge finished");
        assert_eq!(git_out(&root, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "merge commit");
    }

    #[gpui::test]
    fn long_changes_list_scrolls(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && mkdir -p src/a && for i in $(seq 1 120); do echo $i > src/a/f$i.txt; done");
        });
        ws.update(cx, |ws, cx| {
            ws.side = super::Side::Git;
            ws.side_visible = true;
            cx.notify();
        });
        cx.run_until_parked();
        let max = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).changes_scroll_max());
        assert!(max > 100., "the changes list overflows and can scroll (max offset {max})");
    }

    #[gpui::test]
    fn discard_asks_and_can_keep_untracked_files(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh("echo one > notes.md && git add . && git commit -qm base && echo changed > notes.md && echo new > a.txt && echo new > b.txt");
        });
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let all: Vec<String> = ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.unstaged.iter().map(|c| c.path.clone()).collect());
        assert_eq!(all.len(), 3);
        ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.ask_discard(all, window, cx)));
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asks first, in the app's own dialog");
        let at = cx.debug_bounds("dialog-button-Discard 1 Tracked File").expect("button on screen").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(root.join("notes.md")).unwrap(), "one\n", "tracked change discarded");
        assert!(root.join("a.txt").exists() && root.join("b.txt").exists(), "untracked files kept");
    }

    #[gpui::test]
    fn merge_editor_checkboxes_and_accept(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, merge_in_conflict);
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        ws.update_in(cx, |ws, window, cx| ws.open_merge_editor(root.join("a.txt"), window, cx));
        cx.run_until_parked();
        let view = ws.read_with(cx, |ws, _| ws.merge_results.first().map(|(v, _)| v.clone())).expect("merge tab");
        view.update(cx, |v, cx| {
            v.toggle(0, true, cx);
            v.toggle(0, false, cx);
        });
        let result = view.read_with(cx, |v, _| v.result.clone());
        assert_eq!(result.read_with(cx, |e, _| e.text()), "theirs\nours\nkeep\n", "incoming ticked first goes first");
        view.update(cx, |v, cx| v.accept(cx));
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "theirs\nours\nkeep\n");
        assert!(ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.conflicts.is_empty()), "accepted → staged");
        assert!(ws.read_with(cx, |ws, _| ws.merge_results.is_empty()), "merge tab closed");
    }

    fn cursor(ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
        ws.read_with(cx, |ws, cx| ws.cmd.read(cx).buf.sel.head)
    }

    #[gpui::test]
    fn letter_arrows_move_the_cursor_in_inputs(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        ws.update_in(cx, |ws, window, cx| ws.open_cmd(CmdMode::Command, "abcd", window, cx));
        cx.run_until_parked();
        assert_eq!(cursor(&ws, cx), 4);
        crate::keybindings::press(cx, "left");
        assert_eq!(cursor(&ws, cx), 3, "plain arrow");
        crate::keybindings::press(cx, "ctrl-alt-j");
        assert_eq!(cursor(&ws, cx), 2, "⌃⌥J should act as ←");
        crate::keybindings::press(cx, "ctrl-alt-l ctrl-alt-l");
        assert_eq!(cursor(&ws, cx), 4, "⌃⌥L should act as →");
    }

    #[gpui::test]
    fn letter_arrows_in_finder_and_search(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        // File finder (⌘P)
        ws.update_in(cx, |ws, window, cx| ws.open_cmd(CmdMode::Files, "abcd", window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "ctrl-alt-j");
        assert_eq!(cursor(&ws, cx), 3, "finder: ⌃⌥J should act as ←");
        crate::keybindings::press(cx, "escape");
        // Project search box (⇧⌘F)
        crate::keybindings::press(cx, "cmd-shift-f");
        cx.run_until_parked();
        let query = ws.read_with(cx, |ws, cx| ws.search.read(cx).query.clone());
        query.update(cx, |q, cx| q.set_text("abcd", cx));
        cx.run_until_parked();
        let pos = |cx: &mut VisualTestContext| query.read_with(cx, |q, _| q.buf.sel.head);
        assert_eq!(pos(cx), 4);
        crate::keybindings::press(cx, "left");
        assert_eq!(pos(cx), 3, "search: plain arrow");
        crate::keybindings::press(cx, "ctrl-alt-j");
        assert_eq!(pos(cx), 2, "search: ⌃⌥J should act as ←");
        crate::keybindings::press(cx, "ctrl-alt-l");
        assert_eq!(pos(cx), 3, "search: ⌃⌥L should act as →");
    }

    #[gpui::test]
    fn search_skips_what_git_ignores_and_shows_a_tree(cx: &mut TestAppContext) {
        // A folder of two projects (each its own repository) and a note beside them.
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            for p in ["api", "web"] {
                sh(&format!("mkdir -p {p}/src {p}/dist {p}/coverage && cd {p} && git init -q && printf 'dist/\\ncoverage/\\n' > .gitignore && echo 'login()' > src/auth.ts && echo 'login()' > dist/auth.js && echo 'login' > coverage/index.html"));
            }
            sh("echo 'login' > notes.md");
        });
        let search = ws.read_with(cx, |ws, _| ws.search.clone());
        wait_for(cx, "the project's files", |cx| ws.read_with(cx, |ws, cx| ws.repo.read(cx).files.len() >= 3));
        let found = |cx: &mut VisualTestContext| {
            // Typing waits a moment before searching.
            cx.executor().advance_clock(std::time::Duration::from_millis(300));
            wait_for(cx, "the results", |cx| search.read_with(cx, |s, _| s.result_paths()).is_some());
            search.read_with(cx, |s, _| s.result_paths()).unwrap()
        };
        search.update(cx, |s, cx| {
            s.set_query("login", cx);
            s.run_search(cx);
        });
        assert_eq!(found(cx), ["api/src/auth.ts", "notes.md", "web/src/auth.ts"], "build output and coverage are left out");
        search.update(cx, |s, cx| s.set_skip_ignored(false, cx));
        assert_eq!(found(cx).len(), 7, "switched off: every file");
        search.update(cx, |s, cx| s.set_skip_ignored(true, cx));
        assert_eq!(found(cx).len(), 3);
        // As a tree: folders, single-folder chains joined, files under them.
        search.update(cx, |s, cx| s.set_tree(true, cx));
        let rows = search.read_with(cx, |s, _| s.shown_rows());
        assert_eq!(rows, [(0, "api/src/".to_string()), (1, "api/src/auth.ts".into()), (0, "web/src/".into()), (1, "web/src/auth.ts".into()), (0, "notes.md".into())]);
    }

    #[gpui::test]
    fn find_bar_moves_between_matches_and_replaces(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("find.txt");
        std::fs::write(&file, "foo one\nbar foo\nfoo end\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        let sel = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.buf.sel.range());
        crate::keybindings::press(cx, "cmd-f");
        cx.run_until_parked();
        cx.simulate_input("foo");
        cx.run_until_parked();
        assert_eq!(sel(cx), 0..3, "typing jumps to the first match");
        crate::keybindings::press(cx, "down");
        assert_eq!(sel(cx), 12..15, "↓ goes to the next match");
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "ctrl-alt-k" } else { "alt-k" });
        cx.run_until_parked();
        assert_eq!(sel(cx), 16..19, "⌃⌥K (mapped ↓) goes to the next match");
        crate::keybindings::press(cx, "down");
        assert_eq!(sel(cx), 0..3, "wraps around");
        crate::keybindings::press(cx, "up");
        assert_eq!(sel(cx), 16..19, "↑ goes back, wrapping");
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "ctrl-alt-i" } else { "alt-i" });
        cx.run_until_parked();
        assert_eq!(sel(cx), 12..15, "⌃⌥I (mapped ↑) goes back");
        crate::keybindings::press(cx, "enter");
        assert_eq!(sel(cx), 16..19, "Enter goes to the next match");
        // Replace all, as one undo step.
        crate::keybindings::press(cx, "alt-cmd-f");
        cx.run_until_parked();
        cx.simulate_input("baz");
        crate::keybindings::press(cx, "alt-enter");
        cx.run_until_parked();
        assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "baz one\nbar baz\nbaz end\n");
        crate::keybindings::press(cx, "escape");
        assert!(ws.read_with(cx, |ws, _| ws.find_on.is_none()), "Esc closes the bar");
        crate::keybindings::press(cx, "cmd-z");
        assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "foo one\nbar foo\nfoo end\n", "one undo restores all");
    }

    #[gpui::test]
    fn cmd_d_adds_cursors_and_typing_edits_all(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("multi.txt");
        std::fs::write(&file, "let a = a + a;\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(4));
        crate::keybindings::press(cx, "cmd-d cmd-d cmd-d");
        assert_eq!(ed.read_with(cx, |e, _| e.buf.extra.len()), 2, "⌘D ×3 → three cursors");
        cx.simulate_input("bc");
        assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "let bc = bc + bc;\n");
        crate::keybindings::press(cx, "cmd-z");
        assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "let a = a + a;\n");
        crate::keybindings::press(cx, "cmd-d escape");
        assert!(ed.read_with(cx, |e, _| e.buf.extra.is_empty()), "Esc goes back to one cursor");
    }

    #[gpui::test]
    fn cmd_d_wraps_to_the_top_then_stops(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("wrap.txt");
        std::fs::write(&file, "foo\nfoo\nfoo\nfoo\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(9));
        let sels = |cx: &mut gpui::VisualTestContext| ed.read_with(cx, |e, _| (e.buf.sel.range(), e.buf.extra.len()));
        crate::keybindings::press(cx, "cmd-d cmd-d");
        assert_eq!(sels(cx), (12..15, 1), "goes down to the last one");
        crate::keybindings::press(cx, "cmd-d");
        assert_eq!(sels(cx), (0..3, 2), "then wraps to the first");
        crate::keybindings::press(cx, "cmd-d");
        assert_eq!(sels(cx), (4..7, 3), "all four picked, view stays on the last one added");
        crate::keybindings::press(cx, "cmd-d");
        assert_eq!(sels(cx), (8..11, 3), "the next ⌘D goes back to the one the run started on");
        crate::keybindings::press(cx, "cmd-d");
        assert_eq!(sels(cx), (8..11, 3), "and stays there");
    }

    #[gpui::test]
    fn jsx_tags_close_and_suggestions_complete(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::create_dir_all(root.join("components")).unwrap();
        std::fs::write(root.join("components/Card.tsx"), "").unwrap();
        let file = root.join("app.tsx");
        std::fs::write(&file, "import { View } from \"react-native\";\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        let text = |cx: &mut gpui::VisualTestContext| ed.read_with(cx, |e, _| e.buf.text());
        let first = |cx: &mut gpui::VisualTestContext| ed.read_with(cx, |e, _| e.completion.as_ref().map(|c| c.items[c.shown[c.sel]].label.clone()));
        ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(e.buf.len()));

        cx.simulate_input("<Vi");
        assert_eq!(first(cx).as_deref(), Some("View"), "components from the file and React Native");
        crate::keybindings::press(cx, "tab");
        cx.simulate_input(" sty");
        assert_eq!(first(cx).as_deref(), Some("style"));
        crate::keybindings::press(cx, "enter");
        assert!(text(cx).ends_with("<View style={}"), "props that take code get braces: {:?}", text(cx));
        cx.simulate_input("s}>");
        assert!(text(cx).ends_with("<View style={s}></View>"), "> closes the tag: {:?}", text(cx));
        crate::keybindings::press(cx, "enter");
        assert!(text(cx).ends_with("<View style={s}>\n  \n</View>"), "Enter opens the pair: {:?}", text(cx));
        cx.simulate_input("<Text>hi</");
        assert!(text(cx).ends_with("<Text>hi</Text>\n</View>"), "</ steps over the tag > added: {:?}", text(cx));
        cx.simulate_input("<Text>");
        crate::keybindings::press(cx, "right right right right right right right");
        cx.simulate_input("x</");
        assert!(text(cx).ends_with("<Text>hi</Text><Text></Text>x</View>\n</View>"), "</ finishes the innermost open tag: {:?}", text(cx));
        crate::keybindings::press(cx, "escape");

        ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(0));
        cx.simulate_input("import Card from './co");
        assert_eq!(first(cx).as_deref(), Some("components"));
        crate::keybindings::press(cx, "enter");
        assert_eq!(first(cx).as_deref(), Some("Card"), "a folder opens straight into its files");
        crate::keybindings::press(cx, "enter");
        assert!(text(cx).starts_with("import Card from './components/Cardimport"), "{:?}", text(cx));
    }

    #[gpui::test]
    fn go_to_definition_follows_imports_and_searches(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::create_dir_all(root.join("ui")).unwrap();
        std::fs::write(root.join("ui/Button.tsx"), "// button\n\nexport function Button() {\n  return null;\n}\n").unwrap();
        std::fs::write(root.join("money.ts"), "export const formatMoney = (n: number) => n;\n").unwrap();
        let file = root.join("app.tsx");
        std::fs::write(&file, "import { Button } from './ui/Button';\nfunction local() {}\nlocal();\n<Button />;\nformatMoney(1);\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        let at = |cx: &mut gpui::VisualTestContext| {
            let e = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
            e.read_with(cx, |e, _| (e.path.as_ref().unwrap().file_name().unwrap().to_string_lossy().to_string(), e.buf.pos_to_rc(e.buf.sel.head)))
        };
        let put = |cx: &mut gpui::VisualTestContext, row: usize, col: usize| ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(e.buf.rc_to_pos(row, col)));

        put(cx, 2, 2);
        crate::keybindings::press(cx, "f12");
        assert_eq!(at(cx), ("app.tsx".into(), (1, 9)), "same file");
        put(cx, 3, 3);
        crate::keybindings::press(cx, "f12");
        cx.run_until_parked();
        assert_eq!(at(cx), ("Button.tsx".into(), (2, 16)), "imported component");
        crate::keybindings::press(cx, "ctrl--");
        assert_eq!(at(cx), ("app.tsx".into(), (3, 3)), "back to where the jump started");
        crate::keybindings::press(cx, "ctrl--");
        assert_eq!(at(cx), ("app.tsx".into(), (2, 2)), "back past a jump within the file");
        crate::keybindings::press(cx, "ctrl-shift--");
        assert_eq!(at(cx), ("app.tsx".into(), (3, 3)));
        crate::keybindings::press(cx, "ctrl-shift--");
        assert_eq!(at(cx), ("Button.tsx".into(), (2, 16)), "forward again");

        ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
        put(cx, 4, 3);
        crate::keybindings::press(cx, "f12");
        cx.run_until_parked();
        assert_eq!(at(cx), ("money.ts".into(), (0, 13)), "not imported: found in the project");

        ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
        put(cx, 0, 27);
        crate::keybindings::press(cx, "f12");
        cx.run_until_parked();
        assert_eq!(at(cx), ("Button.tsx".into(), (0, 0)), "import path opens the file");
    }

    #[gpui::test]
    fn cmd_hover_underlines_only_what_leads_somewhere(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("money.ts"), "export const formatMoney = (n: number) => n;\n").unwrap();
        let file = root.join("app.ts");
        let src = "import { formatMoney } from './money';\n// formatMoney here\nconst label = 'formatMoney';\nfunction show(value: number) {\n  return formatMoney(value) + missing;\n}\n";
        std::fs::write(&file, src).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        let link = |cx: &mut gpui::VisualTestContext, needle: &str, nth: usize| {
            let byte = src.match_indices(needle).nth(nth).unwrap().0;
            let pos = src[..byte].chars().count() + 1;
            // TypeScript (or, without it, the guesser) answers in the background first.
            ed.update(cx, |e, cx| e.link_for_pos(pos, cx));
            cx.run_until_parked();
            let r = ed.update(cx, |e, cx| e.link_for_pos(pos, cx));
            cx.run_until_parked();
            r.map(|(r, c)| (src.chars().skip(r.start).take(r.end - r.start).collect::<String>(), c))
        };
        assert_eq!(link(cx, "./money", 0).map(|l| l.0).as_deref(), Some("./money"), "an import path that exists");
        assert_eq!(link(cx, "formatMoney", 0).map(|l| l.0).as_deref(), Some("formatMoney"));
        assert!(link(cx, "formatMoney", 1).is_none(), "not in a comment");
        assert!(link(cx, "formatMoney", 2).is_none(), "not in a string");
        assert!(link(cx, "function", 0).is_none(), "not a keyword");
        assert!(link(cx, "show", 0).is_some(), "a declaration leads to itself");
        let (_, color) = link(cx, "formatMoney", 3).expect("a call of an import");
        assert_eq!(color, crate::highlight::color(ed.read_with(cx, |e, _| e.capture_at(4, 9)).unwrap()), "underline in the text's own colour");
        assert!(link(cx, "missing", 0).is_none(), "nothing to go to");
        assert!(link(cx, "missing", 0).is_none(), "still nothing after the background search");
    }

    #[gpui::test]
    fn tags_follow_renames_and_tab_expands_abbreviations(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let file = root.join("screen.tsx");
        std::fs::write(&file, "import { View, Text } from 'react-native';\nconst A = () => (\n  <View style={s.a}>\n    <View />\n    <Text>hi</Text>\n  </View>\n);\nconst B = () => (\n  \n);\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        let line = |cx: &mut VisualTestContext, r: usize| ed.read_with(cx, |e, _| e.buf.line(r));

        // Renaming the outer View renames its closing tag, not the self-closing one inside.
        ed.update(cx, |e, cx| e.go_to(2, 7, cx));
        cx.simulate_input("Box");
        assert_eq!(line(cx, 2), "  <ViewBox style={s.a}>");
        assert_eq!(line(cx, 5), "  </ViewBox>", "the closing tag follows");
        assert_eq!(line(cx, 3), "    <View />", "other tags stay");
        crate::keybindings::press(cx, "backspace backspace backspace");
        assert_eq!(line(cx, 5), "  </View>", "deleting follows too");

        // From a closing tag back to its opening tag; one undo puts both back.
        ed.update(cx, |e, cx| e.go_to(4, 18, cx));
        cx.simulate_input("Line");
        assert_eq!(line(cx, 4), "    <TextLine>hi</TextLine>");
        crate::keybindings::press(cx, "cmd-z");
        assert_eq!(line(cx, 4), "    <Text>hi</Text>", "undo restores both");

        // Tab after an abbreviation writes the markup (React Native: Views and styles).
        ed.update(cx, |e, cx| e.go_to(8, 2, cx));
        cx.simulate_input("View.card>Text*2");
        crate::keybindings::press(cx, "tab");
        let text = ed.read_with(cx, |e, _| e.buf.text());
        assert!(text.contains("const B = () => (\n  <View style={styles.card}>\n    <Text></Text>\n    <Text></Text>\n  </View>\n);"), "{text}");
        assert_eq!(ed.read_with(cx, |e, _| e.cursor_rc()), (9, 10), "the cursor waits in the first Text");

        // Code stays code: after `=` Tab indents instead.
        let end = ed.read_with(cx, |e, _| e.buf.line_count() - 1);
        ed.update(cx, |e, cx| e.go_to(end, 0, cx));
        cx.simulate_input("const y = a.b");
        crate::keybindings::press(cx, "escape tab");
        assert!(ed.read_with(cx, |e, _| e.buf.text()).contains("const y = a.b"), "not expanded");

        // Deleting the rest of the line inside a tag name doesn't rename the partner.
        ed.update(cx, |e, cx| e.go_to(2, 5, cx));
        crate::keybindings::press(cx, "ctrl-k");
        assert_eq!(line(cx, 2), "  <Vi");
        assert_eq!(line(cx, 5), "  </View>", "an unfinished tag doesn't drag its partner along");
    }

    #[gpui::test]
    fn changes_tree_single_click_keeps_the_keyboard_like_the_explorer(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh("echo a > a.txt && echo b > b.txt && git add . && git commit -qm one && echo A >> a.txt && echo B >> b.txt");
        });
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        let panel_focused = |cx: &mut VisualTestContext| ws.update_in(cx, |ws, window, cx| gpui::Focusable::focus_handle(&ws.git_panel, cx).is_focused(window));
        let click = |cx: &mut VisualTestContext, sel: &'static str, count: usize| {
            cx.run_until_parked();
            let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
            for n in 1..=count {
                cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n, first_mouse: false });
                cx.simulate_event(gpui::MouseUpEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n });
            }
            cx.run_until_parked();
        };
        let shown = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active.and_then(|ix| match &ws.tabs[ix].kind {
            TabKind::DiffEdit(d) => Some(d.read(cx).spec.path.clone()),
            _ => None,
        }));
        click(cx, "change-row-a.txt", 1);
        assert_eq!(shown(cx).as_deref(), Some("a.txt"));
        assert!(panel_focused(cx), "one click shows the diff, the keyboard stays in the panel");
        click(cx, "change-row-b.txt", 1);
        assert_eq!(shown(cx).as_deref(), Some("b.txt"));
        assert!(panel_focused(cx), "switching files keeps it there too");
        click(cx, "change-row-b.txt", 2);
        assert!(!panel_focused(cx), "double-click goes into the diff");
    }

    #[gpui::test]
    fn a_long_commit_message_stays_inside_its_hover_card(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            let long = "word ".repeat(40);
            sh(&format!("echo a > a.txt && git add . && git commit -qm 'A subject long enough to need more than one line in the card, {long}' -m 'And a body: {long}'"));
        });
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let row: &'static str = Box::leak(format!("commit-row-{}", git_out(&root, &["rev-parse", "--short", "HEAD"])).into_boxed_str());
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let at = cx.debug_bounds(row).expect("the commit's row").center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        cx.executor().advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let card = cx.debug_bounds("commit-card").expect("the hover card");
        for part in ["commit-card-subject", "commit-card-body"] {
            let b = cx.debug_bounds(part).expect(part);
            assert!(b.right() <= card.right() && b.bottom() <= card.bottom(), "{part} {b:?} inside {card:?}");
        }
        assert!(cx.debug_bounds("commit-card-body").unwrap().size.height > gpui::px(30.), "the body wraps onto lines of its own");
    }

    #[gpui::test]
    fn graph_commits_expand_to_their_files_and_open_on_double_click(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh("echo a > a.txt && git add . && git commit -qm one && mkdir src && echo b > src/b.rs && echo A >> a.txt && git add . && git commit -qm two -m 'why: the details'");
        });
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let head = git_out(&root, &["rev-parse", "--short", "HEAD"]);
        let (subject, body) = ws.read_with(cx, |ws, cx| ws.repo.read(cx).commits.first().map(|c| (c.subject.clone(), c.body.clone()))).unwrap();
        assert_eq!((subject.as_str(), body.as_str()), ("two", "why: the details"), "the whole message is there for the hover card");
        let row: &'static str = Box::leak(format!("commit-row-{head}").into_boxed_str());
        let click = |cx: &mut VisualTestContext, sel: &str, count: usize| {
            cx.run_until_parked();
            // Debug selectors are looked up by &'static str.
            let sel: &'static str = Box::leak(sel.to_string().into_boxed_str());
            let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
            for n in 1..=count {
                cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n, first_mouse: false });
                cx.simulate_event(gpui::MouseUpEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n });
            }
            cx.run_until_parked();
        };
        let commit_tab = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.tabs.iter().any(|t| matches!(t.kind, TabKind::Commit(_))));
        let diff_shown = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active.and_then(|ix| match &ws.tabs[ix].kind {
            TabKind::Diff(d) => Some(d.read(cx).spec.path.clone()),
            _ => None,
        }));

        assert!(cx.debug_bounds("commit-file-src/b.rs").is_none(), "closed at first");
        click(cx, row, 1);
        assert!(cx.debug_bounds("commit-file-src/b.rs").is_some(), "one click lists the files it changed");
        assert!(cx.debug_bounds("commit-file-a.txt").is_some());
        assert!(!commit_tab(cx), "and doesn't open the commit page");

        click(cx, "commit-file-src/b.rs", 1);
        assert_eq!(diff_shown(cx).as_deref(), Some("src/b.rs"), "a file shows that commit's diff");

        // Its text is selectable and copies, on one side: a line (three clicks), a word, a drag.
        click(cx, "commit-file-a.txt", 1);
        assert_eq!(diff_shown(cx).as_deref(), Some("a.txt"));
        let diff = ws.read_with(cx, |ws, _| ws.active.and_then(|ix| match &ws.tabs[ix].kind {
            TabKind::Diff(d) => Some(d.clone()),
            _ => None,
        })).unwrap();
        let text_at = |cx: &mut VisualTestContext, sel: &str| {
            let sel: &'static str = Box::leak(sel.to_string().into_boxed_str());
            let b = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen"));
            b.origin + gpui::point(gpui::px(3.), b.size.height / 2.)
        };
        let at = text_at(cx, "diff-text-1-new");
        for n in 1..=3 {
            cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n, first_mouse: false });
            cx.simulate_event(gpui::MouseUpEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n });
        }
        cx.run_until_parked();
        assert_eq!(diff.read_with(cx, |d, _| d.selection_text()), "A", "the new line");
        assert_eq!(diff_shown(cx).as_deref(), Some("a.txt"), "twice on text selects; it doesn't open the file");
        crate::keybindings::press(cx, "cmd-c");
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("A"));
        let (from, to) = (text_at(cx, "diff-text-0-new"), text_at(cx, "diff-text-1-new") + gpui::point(gpui::px(200.), gpui::px(0.)));
        cx.simulate_mouse_down(from - gpui::point(gpui::px(2.), gpui::px(0.)), gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-c");
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("a\nA"), "a drag over both lines, the new side only");
        crate::keybindings::press(cx, "cmd-a cmd-c");
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("a\nA\n"), "⌘A: the whole new version, as in the file");

        // Rows that go away keep their old debug bounds, so ask the panel what's open.
        let open = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).expanded_count());
        click(cx, row, 1);
        assert_eq!(open(cx), 0, "another click folds it");
        click(cx, row, 2);
        assert!(commit_tab(cx), "a double-click opens the commit page");
        assert_eq!(open(cx), 0, "without unfolding it");
    }

    #[gpui::test]
    fn commit_diffs_blame_both_sides_and_remember_it(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config commit.gpgsign false");
            sh("printf 'keep\\nold\\n' > a.txt && git add . && git -c user.name=Ann -c user.email=ann@x commit -qm one");
            sh("printf 'keep\\nnew\\n' > a.txt && git -c user.name=Bob -c user.email=bob@x commit -qam two");
        });
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let (parent, head) = (git_out(&root, &["rev-parse", "HEAD~1"]), git_out(&root, &["rev-parse", "HEAD"]));
        let spec = |left: &str, right: &str| crate::request::DiffSpec {
            path: "a.txt".into(),
            old_path: None,
            left: crate::git::Rev::Commit(left.into()),
            right: crate::git::Rev::Commit(right.into()),
            back: None,
        };
        ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::OpenDiff { spec: spec(&parent, &head), preview: false }, window, cx));
        cx.run_until_parked();
        let diff = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.active.and_then(|ix| match &ws.tabs[ix].kind {
            TabKind::Diff(d) => Some(d.clone()),
            _ => None,
        })).expect("a diff tab");
        let d = diff(cx);
        assert!(!d.read_with(cx, |d, _| d.show_blame), "off by default");
        assert_eq!(d.read_with(cx, |d, _| d.blame_authors(false)), ["Ann", "Bob"], "read anyway, for the selected line's note");
        crate::keybindings::press(cx, "b");
        cx.run_until_parked();
        assert!(d.read_with(cx, |d, _| d.show_blame));
        assert_eq!(d.read_with(cx, |d, _| d.blame_authors(true)), ["Ann", "Ann"], "old side: the removed line is Ann's");
        assert_eq!(d.read_with(cx, |d, _| d.blame_authors(false)), ["Ann", "Bob"], "new side: the unchanged line stays Ann's, the new one is Bob's");

        // The status bar's Blame works on diffs too: switch it off, then a selected line still says who wrote it.
        let at = cx.debug_bounds("status-blame").expect("Blame in the status bar for a diff").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(!d.read_with(cx, |d, _| d.show_blame), "the status bar switched it off");
        d.update_in(cx, |d, window, cx| window.focus(&d.focus_target(cx), cx));
        crate::keybindings::press(cx, "down down");
        cx.run_until_parked();
        assert!(cx.debug_bounds("blame-note-new").is_some() && cx.debug_bounds("blame-note-old").is_some(), "the selected line shows its author on both sides");
        crate::keybindings::press(cx, "b");
        cx.run_until_parked();

        // The next diff opens with blame on too.
        ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::OpenDiff { spec: spec(&head, &parent), preview: false }, window, cx));
        cx.run_until_parked();
        assert!(diff(cx).read_with(cx, |d, _| d.show_blame), "remembered");
    }

    #[gpui::test]
    fn section_headers_fold_from_their_title_and_open_from_anywhere(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            std::process::Command::new("sh").arg("-c").arg("git init -q -b main").current_dir(dir).output().unwrap();
        });
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        let open = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).sections_open());
        for (section, which) in [("graph", 1), ("changes", 0)] {
            let header: &'static str = Box::leak(format!("section-{section}").into_boxed_str());
            let title: &'static str = Box::leak(format!("section-{section}-title").into_boxed_str());
            let is_open = |cx: &mut VisualTestContext| { let o = open(cx); if which == 0 { o.0 } else { o.1 } };
            let t = cx.debug_bounds(title).expect("title");
            // Beside the title (the item count, a missed button): stays open.
            cx.simulate_click(gpui::point(t.right() + gpui::px(30.), t.center().y), gpui::Modifiers::none());
            cx.run_until_parked();
            assert!(is_open(cx), "{section}: a click beside the title doesn't fold it");
            cx.simulate_click(t.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            assert!(!is_open(cx), "{section}: the title folds it");
            let h = cx.debug_bounds(header).expect("header");
            cx.simulate_click(gpui::point(t.right() + gpui::px(30.), h.center().y), gpui::Modifiers::none());
            cx.run_until_parked();
            assert!(is_open(cx), "{section}: folded, anywhere on it opens it");
        }
    }

    #[gpui::test]
    fn interface_zoom_themes_and_the_settings_panel(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, false, window, cx));
        cx.run_until_parked();
        let code = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.font_size);
        let before = code(cx);
        let tree_row = |cx: &mut VisualTestContext| cx.debug_bounds("settings-tab-general").map(|b| b.size.height);

        // ⌘⇧+ (it arrives as ⌘+) zooms the interface only; ⌘= still zooms the code.
        crate::keybindings::press(cx, "cmd-+ cmd-+");
        assert!((crate::ui::scale() - 1.2).abs() < 1e-4, "{}", crate::ui::scale());
        assert_eq!(code(cx), before, "code text keeps its size");
        crate::keybindings::press(cx, "cmd-)");
        assert_eq!(crate::ui::scale(), 1.);
        crate::keybindings::press(cx, "cmd-=");
        assert_eq!(code(cx), before + 1.);
        assert_eq!(crate::ui::scale(), 1., "and ⌘= leaves the interface alone");

        // ⌘, opens Settings; its buttons do the same, and the interface really grows.
        crate::keybindings::press(cx, "cmd-,");
        cx.run_until_parked();
        let small = tree_row(cx).expect("Settings is shown");
        let click = |cx: &mut VisualTestContext, sel: &'static str| {
            let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        click(cx, "ui-zoom-plus");
        assert!((crate::ui::scale() - 1.1).abs() < 1e-4);
        let big = tree_row(cx).unwrap();
        assert!(big > small, "the tabs got bigger: {small:?} → {big:?}");
        click(cx, "ui-zoom-minus");
        assert_eq!(crate::ui::scale(), 1.);

        // One row for the theme; it opens the picker, which shows each theme as it's selected.
        click(cx, "theme-pick");
        cx.simulate_input("Light");
        cx.run_until_parked();
        assert_eq!(crate::theme::current(), crate::theme::Theme::Light, "shown while picking");
        assert_eq!(crate::theme::bg_editor(), crate::theme::c(0xffffff));
        crate::keybindings::press(cx, "escape");
        cx.run_until_parked();
        assert_eq!(crate::theme::current(), crate::theme::Theme::Default, "Esc goes back");
        click(cx, "theme-pick");
        cx.simulate_input("Light");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert_eq!(crate::theme::current(), crate::theme::Theme::Light, "Enter keeps it");
        crate::theme::set(crate::theme::Theme::Default);
        assert_eq!(crate::theme::bg_editor(), crate::theme::c(0x111318), "Default is the original look");

        click(cx, "sidebar-right");
        assert!(ws.read_with(cx, |ws, _| ws.settings.sidebar_right));
        click(cx, "sidebar-left");
        assert!(!ws.read_with(cx, |ws, _| ws.settings.sidebar_right));

        click(cx, "settings-tab-shortcuts");
        assert!(ws.read_with(cx, |ws, _| ws.side == super::Side::Keys), "the shortcuts list is a tab of Settings");

        // Saved for next time.
        let saved = std::fs::read_to_string(crate::settings::path().unwrap()).unwrap();
        assert!(saved.contains("theme = default") && saved.contains("ui_zoom = 1.00"), "{saved}");
    }

    #[gpui::test]
    fn the_sidebar_resizes_by_dragging_its_edge(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, false, window, cx));
        cx.run_until_parked();
        let width = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.side_w);
        let edge = cx.debug_bounds("side-resize").expect("the edge");
        let before = width(cx);
        let drag = |cx: &mut VisualTestContext, from: gpui::Point<gpui::Pixels>, by: f32| {
            let to = gpui::point(from.x + gpui::px(by), from.y);
            cx.simulate_event(gpui::MouseDownEvent { position: from, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1, first_mouse: false });
            for i in 1..=4 {
                let p = gpui::point(from.x + gpui::px(by * i as f32 / 4.), from.y);
                cx.simulate_event(gpui::MouseMoveEvent { position: p, modifiers: gpui::Modifiers::none(), pressed_button: Some(gpui::MouseButton::Left) });
            }
            cx.simulate_event(gpui::MouseUpEvent { position: to, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1 });
            cx.run_until_parked();
        };
        // Over the editor, which handles its own mouse moves.
        drag(cx, edge.center(), 100.);
        assert!((width(cx) - (before + 100.)).abs() < 2., "dragged 100px: {before} → {}", width(cx));
        // A few pixels off the line still grabs it.
        let b = width(cx);
        let edge = cx.debug_bounds("side-resize").expect("the edge, where it is now");
        drag(cx, gpui::point(edge.center().x + gpui::px(4.), edge.center().y), -60.);
        assert!((width(cx) - (b - 60.)).abs() < 2., "grabbed beside the line: {b} → {}", width(cx));

        // On the right, at 120% interface zoom: dragging left widens it, by the zoomed amount.
        crate::ui::set_scale(1.2);
        ws.update(cx, |ws, cx| {
            ws.settings.sidebar_right = true;
            cx.notify();
        });
        cx.run_until_parked();
        let b = width(cx);
        let edge = cx.debug_bounds("side-resize").expect("the edge on the right");
        drag(cx, edge.center(), -120.);
        assert!((width(cx) - (b + 100.)).abs() < 2., "120px at 120% is 100: {b} → {}", width(cx));
        crate::ui::set_scale(1.);

        // The output panel's top edge: grabbed a little above its line, dragged up 80px.
        crate::keybindings::press(cx, "cmd-j");
        cx.run_until_parked();
        let height = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.output_h);
        let h = height(cx);
        let top = cx.debug_bounds("output-resize").expect("the output panel's edge");
        let from = gpui::point(top.center().x, top.center().y - gpui::px(4.));
        cx.simulate_event(gpui::MouseDownEvent { position: from, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1, first_mouse: false });
        cx.simulate_event(gpui::MouseMoveEvent { position: gpui::point(from.x, from.y - gpui::px(80.)), modifiers: gpui::Modifiers::none(), pressed_button: Some(gpui::MouseButton::Left) });
        cx.simulate_event(gpui::MouseUpEvent { position: gpui::point(from.x, from.y - gpui::px(80.)), modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1 });
        cx.run_until_parked();
        assert!((height(cx) - (h + 80.)).abs() < 2., "output {h} → {}", height(cx));
    }

    #[gpui::test]
    fn output_keeps_a_history_you_can_browse_and_clear(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let run = |cx: &mut VisualTestContext, title: &str, text: &str, err: bool| {
            ws.update(cx, |ws, cx| ws.show_output(title.into(), text, err, cx));
            cx.run_until_parked();
        };
        let titles = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.outputs.iter().map(|e| e.title.clone()).collect::<Vec<_>>());
        let shown = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| (ws.outputs[ws.output_shown].title.clone(), ws.output()[0].text.to_string()));
        run(cx, "$ npm test", "1 failing", true);
        run(cx, "eslint", "clean", false);
        run(cx, "$ git push", "rejected", true);
        assert_eq!(titles(cx), ["$ npm test", "eslint", "$ git push"]);
        assert_eq!(shown(cx).0, "$ git push", "the newest is shown");
        run(cx, "$ git push", "rejected", true);
        assert_eq!(titles(cx).len(), 3, "the same result again doesn't pile up");

        let click = |cx: &mut VisualTestContext, sel: &'static str| {
            let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        // The list: pick an old one, it's shown again.
        click(cx, "output-history");
        click(cx, "output-entry-0");
        assert_eq!(shown(cx), ("$ npm test".to_string(), "1 failing".to_string()), "an old command's result");
        // Remove one from the list, then clear them all.
        click(cx, "output-history");
        click(cx, "output-remove-1");
        assert_eq!(titles(cx), ["$ npm test", "$ git push"]);
        assert_eq!(shown(cx).0, "$ npm test", "still showing the one picked");
        click(cx, "output-clear-all");
        assert!(titles(cx).is_empty());

        // It keeps the last 25.
        for i in 0..30 {
            run(cx, &format!("run {i}"), &format!("out {i}"), false);
        }
        let t = titles(cx);
        assert_eq!((t.len(), t[0].as_str(), t[24].as_str()), (25, "run 5", "run 29"));
    }

    #[gpui::test]
    fn minimap_shows_beside_code_scrolls_on_click_and_turns_off(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh("for i in $(seq 1 400); do echo \"let value_$i = $i;\"; done > long.rs && git add . && git commit -qm one && echo changed >> long.rs");
        });
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("long.rs"), None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        let view = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.minimap_view());
        let (mini, top) = view(cx).expect("a minimap beside the code");
        assert_eq!(top, 0);

        // A click near its bottom brings that part of the file into view.
        let at = gpui::point(mini.center().x, mini.top() + gpui::px(300. * 2.));
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        let (_, top) = view(cx).unwrap();
        assert!(top > 200, "line 300 is on screen now (first line shown: {top})");
        // Dragging up follows the pointer.
        cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1, first_mouse: false });
        let up = gpui::point(at.x, mini.top() + gpui::px(10.));
        cx.simulate_event(gpui::MouseMoveEvent { position: up, modifiers: gpui::Modifiers::none(), pressed_button: Some(gpui::MouseButton::Left) });
        cx.simulate_event(gpui::MouseUpEvent { position: up, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1 });
        cx.run_until_parked();
        assert_eq!(view(cx).unwrap().1, 0, "dragged back to the top");

        // Off from the status bar, saved; the code gets the room back.
        let at = cx.debug_bounds("status-minimap").expect("Minimap in the status bar").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(view(cx).is_none(), "no minimap when it's off");
        let saved = std::fs::read_to_string(crate::settings::path().unwrap()).unwrap();
        assert!(saved.contains("minimap = off"), "{saved}");
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(view(cx).is_some(), "and back on");

        // Not in diffs.
        let spec = crate::request::DiffSpec { path: "long.rs".into(), old_path: None, left: crate::git::Rev::Index, right: crate::git::Rev::Working, back: None };
        ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::OpenDiff { spec, preview: false }, window, cx));
        cx.run_until_parked();
        let right = ws.read_with(cx, |ws, cx| ws.active.and_then(|ix| match &ws.tabs[ix].kind {
            TabKind::DiffEdit(d) => Some(d.read(cx).right.clone()),
            _ => None,
        })).expect("a diff");
        assert!(right.read_with(cx, |e, _| e.minimap_view()).is_none(), "diffs have no minimap");
    }

    #[gpui::test]
    fn change_rows_keep_their_layout_when_hovered(cx: &mut TestAppContext) {
        let long = "sprint-new-features-and-mobile-screens-sync-with-backend-2026.md";
        let (ws, cx) = setup_with(cx, |dir| {
            std::process::Command::new("sh").arg("-c").arg(format!("git init -q -b main && echo x > {long} && echo y > b.md")).current_dir(dir).output().unwrap();
        });
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        let name: &'static str = Box::leak(format!("change-name-{long}").into_boxed_str());
        let row: &'static str = Box::leak(format!("change-row-{long}").into_boxed_str());
        let (before, other) = (cx.debug_bounds(name).expect("the file's name"), cx.debug_bounds("change-name-b.md").expect("the other file's name"));
        assert_eq!(before.left(), other.left(), "the names start in one column");
        let at = cx.debug_bounds(row).expect("its row").center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds(name).unwrap(), before, "the buttons appear on top: the name doesn't move or shrink");
    }

    #[gpui::test]
    fn folders_in_the_changes_tree_can_be_discarded(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh("mkdir -p src && echo a > src/a.ts && echo b > src/b.ts && echo c > c.ts && git add . && git commit -qm one");
            sh("echo A >> src/a.ts && echo B >> src/b.ts && echo C >> c.ts");
        });
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        // The list is the default: the tree is one click on the Changes header away.
        assert!(cx.debug_bounds("folder-row-src").is_none(), "a flat list has no folders");
        let header = cx.debug_bounds("changes-section-0").expect("the Changes header").center();
        cx.simulate_mouse_move(header, None, gpui::Modifiers::none());
        cx.run_until_parked();
        let toggle = cx.debug_bounds("changes-view").expect("the list/tree switch").center();
        cx.simulate_click(toggle, gpui::Modifiers::none());
        cx.run_until_parked();
        let row = cx.debug_bounds("folder-row-src").expect("src folder in the tree").center();
        cx.simulate_mouse_move(row, None, gpui::Modifiers::none());
        cx.run_until_parked();
        let at = cx.debug_bounds("folder-discard-src").expect("discard button on the hovered folder").center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        let title = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| a.ask.title.clone())).expect("asks first");
        assert!(title.contains("2 files"), "{title}");
        let at = cx.debug_bounds("dialog-button-Discard 2 Files").expect("button").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(root.join("src/a.ts")).unwrap(), "a\n");
        assert_eq!(std::fs::read_to_string(root.join("src/b.ts")).unwrap(), "b\n");
        assert_eq!(std::fs::read_to_string(root.join("c.ts")).unwrap(), "c\nC\n", "outside the folder: untouched");
    }

    #[gpui::test]
    fn explorer_menu_fits_what_was_clicked(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/index.ts"), "").unwrap();
        let labels = |cx: &mut VisualTestContext, p: std::path::PathBuf| ws.read_with(cx, |ws, cx| ws.tree.read(cx).menu_labels(&p));
        let file = labels(cx, root.join("src/index.ts"));
        assert!(!file.contains(&"Open in Integrated Terminal"), "files: {file:?}");
        assert!(!file.contains(&"Add Folder to Workspace…"), "files: {file:?}");
        assert!(file.contains(&"Rename…") && file.contains(&"Delete"));
        let folder = labels(cx, root.join("src"));
        assert!(folder.contains(&"Open in Integrated Terminal"), "folders: {folder:?}");
        assert!(!folder.contains(&"Add Folder to Workspace…"));
        let top = labels(cx, root.clone());
        assert!(top.contains(&"Add Folder to Workspace…") && top.contains(&"Open in Integrated Terminal"), "root: {top:?}");
    }

    #[gpui::test]
    fn a_tab_with_changes_closes_after_asking_even_when_its_file_was_deleted(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("gone.txt"), "x\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("gone.txt"), None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        ed.update_in(cx, |e, window, cx| window.focus(&e.focus_target(cx), cx));
        cx.simulate_input("edited ");
        std::fs::remove_file(root.join("gone.txt")).unwrap();
        ws.update_in(cx, |ws, _, cx| ws.on_fs_change([root.join("gone.txt")].into_iter().collect(), cx));
        // Closing asks; Don't Save closes it.
        ws.update_in(cx, |ws, window, cx| ws.close_active(&super::CloseTab, window, cx));
        cx.run_until_parked();
        let click = |cx: &mut VisualTestContext, sel: &str| {
            cx.run_until_parked();
            let at = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} is on screen")).center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 1, "asked first");
        click(cx, "dialog-button-Don't Save");
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 0, "Don't Save closed it");
        assert!(!root.join("gone.txt").exists());
        // Save writes it back, then closes.
        std::fs::write(root.join("gone.txt"), "x\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("gone.txt"), None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        ed.update_in(cx, |e, window, cx| window.focus(&e.focus_target(cx), cx));
        cx.simulate_input("kept ");
        std::fs::remove_file(root.join("gone.txt")).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.close_active(&super::CloseTab, window, cx));
        click(cx, "dialog-button-Save");
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 0);
        assert_eq!(std::fs::read_to_string(root.join("gone.txt")).unwrap(), "kept x\n");
    }

    #[gpui::test]
    fn the_split_with_the_keyboard_has_a_line_across_its_top(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        // One split: it has the line too, the same as with several.
        cx.run_until_parked();
        let first = ws.read_with(cx, |ws, _| ws.focused_pane);
        assert!(cx.debug_bounds(Box::leak(format!("pane-focus-line-{first}").into_boxed_str())).is_some());
        crate::keybindings::press(cx, "cmd-\\");
        cx.run_until_parked();
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let second = ws.read_with(cx, |ws, _| ws.focused_pane);
        assert_ne!(first, second);
        let sel = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        assert!(cx.debug_bounds(sel(format!("pane-focus-line-{second}"))).is_some(), "the new split has the line");
        assert!(cx.debug_bounds(sel(format!("pane-focus-line-{first}"))).is_none(), "the other hasn't");
        // The empty split's page: what to do, not the recent projects (that's the no-project screen).
        assert!(cx.debug_bounds(sel(format!("start-screen-{second}"))).is_some());
        assert!(cx.debug_bounds("start-recent").is_none());
        // A click in the other one gives it the keyboard, and the line.
        let other = cx.debug_bounds(sel(format!("start-screen-{first}"))).unwrap().center();
        cx.simulate_click(other, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| ws.focused_pane), first);
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        assert!(cx.debug_bounds(sel(format!("pane-focus-line-{first}"))).is_some());
    }

    #[gpui::test]
    fn live_server_serves_the_workspace_and_lives_in_the_status_bar(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::create_dir_all(root.join("pages")).unwrap();
        std::fs::create_dir_all(root.join("css")).unwrap();
        std::fs::write(root.join("pages/dashboard.html"), "<link rel=stylesheet href=../css/style.css><body>Hi</body>").unwrap();
        std::fs::write(root.join("css/style.css"), "body{}").unwrap();
        let labels = |cx: &mut VisualTestContext, p: std::path::PathBuf| ws.read_with(cx, |ws, cx| ws.tree.read(cx).menu_labels(&p));
        let page = labels(cx, root.join("pages/dashboard.html"));
        assert!(page.contains(&"Open in Browser") && page.contains(&"Open with Live Server") && page.contains(&"Rename…"), "{page:?}");
        assert!(labels(cx, root.join("pages")).contains(&"Start Live Server from Folder"));
        assert!(!labels(cx, root.join("css/style.css")).contains(&"Open with Live Server"));

        // An HTML file in front: Open in Browser and Go Live in the status bar.
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("pages/dashboard.html"), None, false, window, cx));
        cx.run_until_parked();
        let click = |cx: &mut VisualTestContext, sel: &'static str| {
            cx.run_until_parked();
            let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} is on screen")).center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        crate::live_server::OPENED.with(|o| o.borrow_mut().clear());
        click(cx, "status-open-browser");
        assert!(crate::live_server::OPENED.with(|o| o.borrow().last().is_some_and(|p| p.ends_with("pages/dashboard.html"))));
        click(cx, "status-go-live");
        // Served from the workspace folder: ../css/style.css still loads.
        let (port, served, entry) = ws.read_with(cx, |ws, _| ws.live.as_ref().map(|l| (l.port, l.root.clone(), l.entry.clone()))).expect("running");
        assert_eq!(served, crate::system::canonical(&root).unwrap());
        assert_eq!(entry, "/pages/dashboard.html");
        assert!(crate::live_server::OPENED.with(|o| o.borrow().last().cloned()) == Some(format!("http://127.0.0.1:{port}/pages/dashboard.html")));
        let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        use std::io::{Read, Write};
        write!(c, "GET /css/style.css HTTP/1.1\r\n\r\n").unwrap();
        let mut got = String::new();
        c.read_to_string(&mut got).unwrap();
        assert!(got.starts_with("HTTP/1.1 200") && got.ends_with("body{}"), "{got}");
        assert!(cx.debug_bounds("status-go-live").is_none(), "running: the bar shows its address instead");
        click(cx, "status-live");
        click(cx, "live-stop");
        assert!(ws.read_with(cx, |ws, _| ws.live.is_none()));
        // Or the × beside it.
        click(cx, "status-go-live");
        assert!(ws.read_with(cx, |ws, _| ws.live.is_some()));
        click(cx, "status-live-stop");
        assert!(ws.read_with(cx, |ws, _| ws.live.is_none()));
        // Its thread lets go of the port a moment later.
        let free = (0..40).any(|_| std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() || { std::thread::sleep(std::time::Duration::from_millis(25)); false });
        assert!(free || port != crate::live_server::DEFAULT_PORT, "stopped");
    }

    #[gpui::test]
    fn long_dialog_titles_wrap_inside_the_card(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let ask = crate::dialog::Ask {
            title: "Are you sure you want to DELETE the 6 untracked files? You can restore these files from the Trash.".into(),
            detail: "Are you sure you want to discard ALL changes in 28 files?\n\nThis is IRREVERSIBLE!".into(),
            buttons: vec!["Discard All 34 Files".into(), "Discard 28 Tracked Files".into()],
            danger: true,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: std::rc::Rc::new(|_, _, _| {}),
        };
        ws.update_in(cx, |ws, window, cx| ws.open_ask(ask, window, cx));
        cx.run_until_parked();
        let card = cx.debug_bounds("dialog-card").expect("dialog shown");
        let title = cx.debug_bounds("dialog-title").expect("title shown");
        assert!(title.right() <= card.right(), "title stays inside: {title:?} vs {card:?}");
        assert!(title.size.height > gpui::px(24.), "and wraps onto more lines");
        let view = cx.update(|window, _| window.viewport_size());
        let (dx, dy) = ((card.center().x - view.width / 2.).abs(), (card.center().y - view.height / 2.).abs());
        assert!(dx < gpui::px(1.) && dy < gpui::px(1.), "centred in the window: {card:?} in {view:?}");
    }

    #[gpui::test]
    fn find_works_in_diffs(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh("printf 'alpha\\nbeta\\ngamma\\n' > a.txt && git add . && git commit -qm one");
            sh("printf 'alpha\\nbeta two\\ngamma\\nbeta three\\n' > a.txt && git add a.txt");
        });
        cx.run_until_parked();
        let count = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.find.read(cx).match_count());
        // Read-only diff (staged: HEAD ↔ index).
        let spec = crate::request::DiffSpec { path: "a.txt".into(), old_path: None, left: crate::git::Rev::Commit("HEAD".into()), right: crate::git::Rev::Index, back: None };
        ws.update_in(cx, |ws, window, cx| ws.open_diff(spec, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-f");
        cx.simulate_input("beta");
        cx.run_until_parked();
        assert_eq!(count(cx), (3, Some(0)), "both sides searched: old beta, new beta two, beta three");
        assert!(ws.read_with(cx, |ws, cx| ws.find_target(cx).is_some()), "the bar shows on the diff");
        crate::keybindings::press(cx, "enter");
        assert_eq!(count(cx).1, Some(1), "Enter goes to the next match");
        crate::keybindings::press(cx, "escape");
        assert!(ws.read_with(cx, |ws, _| ws.find_on.is_none()));

        // Editable diff (working tree): the bar shows on its editor side.
        std::fs::write(ws.read_with(cx, |ws, cx| ws.root(cx)).join("a.txt"), "alpha\nbeta two\ngamma\nbeta three\nbeta four\n").unwrap();
        let spec = crate::request::DiffSpec { path: "a.txt".into(), old_path: None, left: crate::git::Rev::Index, right: crate::git::Rev::Working, back: None };
        ws.update_in(cx, |ws, window, cx| ws.open_diff(spec, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-f");
        cx.simulate_input("four");
        cx.run_until_parked();
        assert!(ws.read_with(cx, |ws, cx| ws.find_target(cx).is_some()), "the bar shows on the editable diff too");
        assert_eq!(count(cx).0, 1);
    }

    #[gpui::test]
    fn every_letter_types_in_the_commit_message(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            std::process::Command::new("sh").arg("-c").arg("git init -q -b main && echo a > a.txt").current_dir(dir).output().unwrap();
        });
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        // A file selected in the list: its keys (s stages, d discards…) must not fire while typing.
        let click = |cx: &mut VisualTestContext, sel: &'static str| {
            cx.run_until_parked();
            let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        click(cx, "change-row-a.txt");
        ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.focus_commit_input(window, cx)));
        cx.run_until_parked();
        let letters = "abcdefghijklmnopqrstuvwxyz";
        for k in letters.chars() {
            crate::keybindings::press(cx, &k.to_string());
        }
        crate::keybindings::press(cx, "space shift-g");
        cx.simulate_input(": /!");
        cx.run_until_parked();
        let msg = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).commit_input.read(cx).text());
        assert_eq!(msg, format!("{letters} G: /!"), "no shortcut fired, : / ! included");
        let staged = ws.read_with(cx, |ws, cx| ws.git.read(cx).status.staged.len());
        assert_eq!(staged, 0, "typing staged nothing");

        // The explorer's rename box: letters were already safe; : / ! are too now.
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Files, window, cx));
        let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("a.txt");
        ws.update(cx, |ws, cx| ws.tree.update(cx, |t, _| t.select(file)));
        cx.run_until_parked();
        crate::keybindings::press(cx, "r cmd-a");
        cx.simulate_input("x: /!sdo");
        cx.run_until_parked();
        let name = ws.read_with(cx, |ws, cx| ws.tree.read(cx).naming_text(cx));
        assert_eq!(name.as_deref(), Some("x: /!sdo"));
    }

    #[gpui::test]
    fn the_new_file_name_shows_while_typing(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        ws.update(cx, |ws, cx| {
            ws.tree.update(cx, |t, cx| {
                t.invalidate(&std::collections::HashSet::from([root.clone()]), cx);
                t.select(root.clone())
            })
        });
        ws.update_in(cx, |ws, window, cx| window.focus(&ws.tree.read(cx).focus_target(cx), cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "a");
        cx.simulate_input("home");
        cx.run_until_parked();
        let input = ws.read_with(cx, |ws, cx| ws.tree.read(cx).naming_input()).expect("the name box");
        let (width, scrolled) = input.read_with(cx, |e, _| e.drawn_width());
        // An empty box used to get no width, so typing scrolled the name out of sight.
        assert!(width > 100., "the box spans the row: {width}");
        assert_eq!(scrolled, 0., "the name stays in view");
    }

    #[gpui::test]
    fn compare_any_two_branches(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh("echo a > a.txt && git add . && git commit -qm one && git branch dev");
            sh("git switch -qc feature && echo b > b.txt && git add . && git commit -qm two && echo c > c.txt && git add . && git commit -qm three");
            sh("git switch -q main && echo m > m.txt && git add . && git commit -qm main-only");
        });
        cx.run_until_parked();
        let click = |cx: &mut VisualTestContext, sel: &str| {
            cx.run_until_parked();
            let at = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} is on screen")).center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        let page = |cx: &mut VisualTestContext| {
            ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
                TabKind::Commit(c) => Some((c.read(cx).sha.clone(), c.read(cx).ahead_behind())),
                _ => None,
            })
        };
        ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::Compare { base: None, other: "feature".into() }, window, cx));
        cx.run_until_parked();
        assert_eq!(page(cx), Some(("main...feature".into(), Some((2, 1)))), "feature is 2 ahead, 1 behind main");

        // Either side can be any branch.
        click(cx, "compare-base");
        click(cx, "compare-branch-dev");
        assert_eq!(page(cx), Some(("dev...feature".into(), Some((2, 0)))));
        click(cx, "compare-swap");
        assert_eq!(page(cx), Some(("feature...dev".into(), Some((0, 2)))), "swapped: dev is 2 behind feature");
        click(cx, "compare-swap");

        // A file shows its diff beside the files, and Enter opens nothing more.
        click(cx, "commit-file-c.txt");
        assert!(page(cx).is_some() && cx.debug_bounds("open-file").is_some(), "beside the files");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert_eq!(page(cx).map(|p| p.0), Some("dev...feature".into()), "still the comparison");
        let tabs = ws.read_with(cx, |ws, _| ws.tabs.iter().filter(|t| matches!(t.kind, TabKind::Commit(_))).count());
        assert_eq!(tabs, 1, "no second compare tab");

        // The list/tree switch is there (and switches back).
        click(cx, "files-as-tree");
        click(cx, "files-as-tree");
        click(cx, "commit-file-c.txt");
        assert!(page(cx).is_some(), "files still open in either view");

    }

    #[gpui::test]
    fn ignored_env_files_are_found_by_go_to_file(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && printf '.env*\\n!.env.example\\n' > .gitignore && touch .env .env.example app.ts && mkdir -p api && touch api/.env.production");
        });
        cx.run_until_parked();
        let found = ws.read_with(cx, |ws, cx| ws.file_items(".env", cx).into_iter().map(|i| i.value).collect::<Vec<_>>());
        for f in [".env", ".env.example", "api/.env.production"] {
            assert!(found.contains(&f.to_string()), "{f} missing from {found:?}");
        }
    }

    #[gpui::test]
    fn colours_get_swatches_and_env_values_stay_hidden(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("theme.ts"), "export const c = { bg: '#1e90ff', shadow: 'rgba(0,0,0,0.5)' };\nconst tag = '#notacolor';\n").unwrap();
        std::fs::write(root.join(".env"), "API_URL=https://example.com\nSECRET_KEY=abc123xyz\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("theme.ts"), None, false, window, cx));
        cx.run_until_parked();
        let theme_ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        let shown = |cx: &mut VisualTestContext, ed: &gpui::Entity<crate::editor::Editor>, r: usize| ed.read_with(cx, |e, _| e.shown_row(r).unwrap_or_default());
        assert_eq!(shown(cx, &theme_ed, 0), "export const c = { bg:   '#1e90ff', shadow:   'rgba(0,0,0,0.5)' };", "room for a swatch before each colour");
        assert_eq!(shown(cx, &theme_ed, 1), "const tag = '#notacolor';");

        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join(".env"), None, false, window, cx));
        cx.run_until_parked();
        let env = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        assert_eq!(shown(cx, &env, 0), "API_URL=https://example.com", "the cursor's line shows its value");
        assert_eq!(shown(cx, &env, 1), "SECRET_KEY=•••••••••");
        env.update(cx, |e, cx| e.go_to(1, 0, cx));
        cx.run_until_parked();
        assert_eq!(shown(cx, &env, 1), "SECRET_KEY=abc123xyz");
        assert_eq!(shown(cx, &env, 0), "API_URL=•••••••••••••••••••");
        assert_eq!(env.read_with(cx, |e, _| e.buf.text()), "API_URL=https://example.com\nSECRET_KEY=abc123xyz\n", "only the drawing changes");
    }

    #[gpui::test]
    fn commits_with_secrets_ask_first(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh("echo hi > a.txt && git add . && git commit -qm first");
            sh("printf \"const key = 'sk_live_51HxQabcdefghijklmnop';\\n\" > pay.ts && printf 'TOKEN=abc\\n' > .env.local && git add -A");
        });
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let commit = |cx: &mut VisualTestContext| ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.commit(Some("add payments".into()), false, false, window, cx)));
        commit(cx);
        cx.run_until_parked();
        let (title, detail, sel, n) = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| (a.ask.title.clone(), a.ask.detail.clone(), a.sel, a.ask.buttons.len()))).expect("asks before committing");
        assert_eq!(title, "This commit may include secrets");
        assert!(detail.contains(".env.local") && detail.contains("pay.ts:1") && detail.contains("Stripe"), "{detail}");
        assert!(!detail.contains("abcdefghijklmnop"), "the key itself isn't shown: {detail}");
        assert_eq!(sel, n, "Enter means Cancel here");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert_eq!(git_out(&root, &["rev-list", "--count", "HEAD"]), "1", "cancelled: nothing committed");

        commit(cx);
        cx.run_until_parked();
        let at = cx.debug_bounds("dialog-button-Commit Anyway").expect("button on screen").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(git_out(&root, &["rev-list", "--count", "HEAD"]), "2", "Commit Anyway commits");
    }

    #[gpui::test]
    fn markdown_tables_wrap_inside_their_cells(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let md = "| Service | Status | What was added |\n|---|---|---|\n\
| `acme-admin` | Updated | Stored KYC fields shown on the customer page, with the review history and who approved each change |\n\
| `acme-app`, `acme-banking`, `acme-custody`, `acme-infra`, `acme-ledger` | ✅ No change | — |\n\
| Tue 17 Nov | Done | Withdrawal fee and spread settings |\n";
        std::fs::write(root.join("README.md"), md).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("README.md"), None, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-shift-v");
        cx.run_until_parked();
        let b = |cx: &mut VisualTestContext, s: String| cx.debug_bounds(Box::leak(s.into_boxed_str())).unwrap_or_else(|| panic!("table cell on screen"));
        for r in 0..4 {
            for c in 0..3 {
                let cell = b(cx, format!("md-cell-1-{r}-{c}"));
                let text = b(cx, format!("md-cell-text-1-{r}-{c}"));
                assert!(text.right() <= cell.right() + gpui::px(0.5), "row {r} col {c}: text stays in its cell ({text:?} in {cell:?})");
                // Every row's columns line up.
                let first = b(cx, format!("md-cell-1-0-{c}"));
                assert!((cell.left() - first.left()).abs() < gpui::px(0.5), "row {r} col {c} lines up with the header");
            }
        }
        let row_h = |cx: &mut VisualTestContext, r: usize| b(cx, format!("md-cell-text-1-{r}-0")).size.height;
        assert!(row_h(cx, 2) > row_h(cx, 3) * 1.5, "the long list of names wraps onto more lines");
        let width = |cx: &mut VisualTestContext, c: usize| b(cx, format!("md-cell-1-0-{c}")).size.width;
        assert!(width(cx, 1) < width(cx, 2), "a short column takes less room than a long one");

        // Wide enough that the page stops at its readable width: the table still fills it.
        for w in [1100., 1600., 2400.] {
            cx.simulate_resize(gpui::size(gpui::px(w), gpui::px(900.)));
            cx.run_until_parked();
            let table: f32 = (0..3).map(|c| width(cx, c) / gpui::px(1.)).sum();
            let page = cx.debug_bounds("preview-page").unwrap().size.width / gpui::px(1.) - 80.;
            assert!(table > page - 6., "at {w}px the table spans the page ({table} of {page}px), not its narrowest");
            let last = b(cx, "md-cell-1-3-0".into());
            let page = cx.debug_bounds("preview-markdown").unwrap();
            assert!(last.bottom() < page.bottom(), "at {w}px every row is shown, none cut off");
        }
    }

    #[gpui::test]
    fn markdown_tables_keep_their_width_beside_an_editor_at_any_width(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let md = "CHECKPOINT, (tracking starts here)\n\n# Sync Report\n\n**Pulled:** 2026-11-02 15:36:52 UTC (updated from the 09:30 pull) · all twelve `shop-*` repositories fast-forwarded to `origin` (nothing ahead).\n\n\
| Repository | Branch | Before → After | New commits |\n|---|---|---|---|\n\
| shop-retail | dev | d9a1f4d → f02532f | 1 (+ 1 merge) |\n| shop-shared | dev | 3f71b28 → fdbf457 | 1 (+ 1 merge) |\n\
| shop-banking | dev | a8e334d → 08d0e26 | 3 (+ 1 merge) |\n| shop-ledger | dev | 348c44f → 08c9f74 | 2 (+ 1 merge) |\n\n\
No change in `admin`, `app`, `custody`, `infra`, `trading`, and none in `pricing` on either `main` or `dev`.\n\nStill not merged:\n\n\
| Repository | Branch | What |\n|---|---|---|\n\
| shop-tracker | ETA-Completion | Target dates for the remaining scope (updated today, still a branch) |\n\
| shop-infra | chore/US-DEP-FIAT-001-dev-banking-zand-uat | Dev banking on the sandbox, webhook IP allowlist |\n\
| shop-ledger | feature/history-fee-rows | Fee recorded per trade and withdrawal, including zero fees (updated today, 1947634) |\n\n---\n\n## 1. Balances (`shop-retail`)\n\n* **Read from the ledger.** The web routes the balances request to the ledger.\n";
        std::fs::write(root.join("report.md"), md).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("report.md"), None, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-k v");
        cx.run_until_parked();
        let b = |cx: &mut VisualTestContext, s: String| cx.debug_bounds(Box::leak(s.into_boxed_str()));
        let mut w = 1300.;
        while w <= 2300. {
            cx.simulate_resize(gpui::size(gpui::px(w), gpui::px(1000.)));
            cx.run_until_parked();
            let page = b(cx, "preview-page".into()).expect("the preview").size.width / gpui::px(1.) - 80.;
            for (table, cols, rows) in [(1, 4, 5), (2, 3, 4)] {
                let width: f32 = (0..cols).map(|c| b(cx, format!("md-cell-{table}-0-{c}")).unwrap_or_else(|| panic!("table {table}")).size.width / gpui::px(1.)).sum();
                // As wide as the page, or as its own text needs when that is less.
            let needs = if table == 1 { 520. } else { page };
            assert!(width > page.min(needs) - 6. || width >= cols as f32 * 90. && page < cols as f32 * 90., "window {w}: table {table} is {width}px on a {page}px page");
                let last = b(cx, format!("md-cell-{table}-{}-0", rows - 1)).unwrap();
                let text = b(cx, format!("md-cell-text-{table}-{}-0", rows - 1)).unwrap();
                assert!(text.bottom() <= last.bottom() + gpui::px(0.5), "window {w}: table {table}'s last row isn't cut off");
            }
            w += 37.;
        }
    }

    #[gpui::test]
    fn markdown_preview_draws_mermaid_diagrams(cx: &mut TestAppContext) {
        use crate::theme;
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("flow.md"), "```mermaid\nflowchart LR\n  A[Order] --> B{Paid?}\n  B -->|yes| C[Ship]\n```\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("flow.md"), None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        crate::keybindings::press(cx, "cmd-k v");
        cx.run_until_parked();
        let shown = cx.debug_bounds("md-mermaid-1").expect("the diagram is drawn");
        assert!(shown.size.width > gpui::px(100.) && shown.size.height > gpui::px(20.), "{shown:?}");
        let files = || std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("oskl-mermaid-{}-", std::process::id()))).count();
        let before = files();

        // Broken while typing: the error and the source show, and the old picture is freed.
        ed.update(cx, |e, cx| e.set_text("```mermaid\nflowchart LR\n  A[Order] -->\n```\n", cx));
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        if cx.debug_bounds("md-mermaid-error-1").is_some() {
            assert!(files() < before, "the replaced diagram's file is gone");
        }
        // Fixed again: drawn again.
        ed.update(cx, |e, cx| e.set_text("```mermaid\nsequenceDiagram\n  Shop->>Bank: Pay\n```\n", cx));
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        assert!(cx.debug_bounds("md-mermaid-1").is_some(), "a sequence diagram now");

        // Another theme while the preview is open: the diagram is drawn again in its colors.
        let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Preview(v) => Some(v.clone()),
            _ => None,
        })).expect("the preview");
        // Once its own picture has loaded, the one before is let go at the next redraw.
        for _ in 0..100 {
            if preview.read_with(cx, |v, _| v.diagrams_shown()).len() == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
            preview.update_in(cx, |v, window, cx| v.refresh(window, cx));
            cx.update(|window, _| window.refresh());
        }
        let old = preview.read_with(cx, |v, _| v.diagrams_shown());
        let old_bg = theme::bg_editor();
        let other = if theme::current() == theme::Theme::Light { theme::Theme::Default } else { theme::Theme::Light };
        ws.update(cx, |ws, cx| ws.set_theme(other, cx));
        cx.update(|window, cx| {
            window.refresh();
            let _ = cx;
        });
        preview.update_in(cx, |v, window, cx| v.refresh(window, cx));
        assert_eq!(preview.read_with(cx, |v, _| (v.diagrams_waiting(), v.diagrams_shown())), (0, old.clone()), "while the new one is drawn, the old one shows");
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
        }
        cx.run_until_parked();
        let new = preview.read_with(cx, |v, _| v.diagrams_shown());
        assert!(theme::bg_editor() != old_bg);
        assert_eq!(old.len(), 1);
        assert_ne!(new[0], old[0], "a new picture, in the new theme's colors");
        // Until it has loaded, the old one stays to cover for it (nothing moves meanwhile).
        assert!(new.len() == 1 || new[1] == old[0], "{new:?}");
        assert_eq!(preview.read_with(cx, |v, _| v.diagrams_waiting()), 0, "never the placeholder once a picture was shown");
        let bg = theme::bg_editor().to_rgb();
        let hex = format!("#{:02x}{:02x}{:02x}", (bg.r * 255.).round() as u8, (bg.g * 255.).round() as u8, (bg.b * 255.).round() as u8);
        assert!(std::fs::read_to_string(&new[0]).unwrap().contains(&hex), "on the new background {hex}");
    }

    #[gpui::test]
    fn csv_files_preview_as_a_table_that_follows_edits(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("people.csv"), "name,city,note\nAda,London,\"likes, commas\"\nGrace,NYC,\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("people.csv"), None, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-k v");
        let preview = || ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Preview(v) => Some(v.clone()),
            _ => None,
        }));
        let preview = { cx.run_until_parked(); preview() }.expect("a table preview opens beside it");
        wait_for(cx, "the table", |cx| preview.read_with(cx, |v, cx| v.table_state(cx)).is_some());
        assert_eq!(preview.read_with(cx, |v, cx| v.table_state(cx)).map(|t| (t.0, t.1)), Some((3, 3)), "a header and two rows, three columns");
        // Typing in the file: the table follows.
        let ed = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Editor(e) => Some(e.clone()),
            _ => None,
        })).unwrap();
        ed.update(cx, |e, cx| e.replace_range(0..0, "a,b,c,d\n", cx));
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        wait_for(cx, "the table to follow", |cx| preview.read_with(cx, |v, cx| v.table_state(cx)).is_some_and(|t| t.0 == 4 && t.1 == 4));
        let area = cx.debug_bounds("table").expect("the table on screen");
        ws.update_in(cx, |ws, window, cx| ws.pinch(crate::pinch::Pinch { magnify: 0.5, at: area.center() }, window, cx));
        cx.run_until_parked();
        assert_eq!(preview.read_with(cx, |v, cx| v.table_state(cx)).unwrap().2, 1.5, "pinch zooms it");
    }

    #[gpui::test]
    fn pdfs_open_as_their_pages(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let page = |n: usize| format!("{} 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj\n", n);
        let pdf = format!("%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>endobj\n{}{}trailer<</Root 1 0 R>>\n%%EOF\n", page(3), page(4));
        std::fs::write(root.join("two.pdf"), pdf).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("two.pdf"), None, false, window, cx));
        cx.run_until_parked();
        let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Preview(v) => Some(v.clone()),
            _ => None,
        })).expect("a PDF opens as a preview, not text");
        assert_eq!(preview.read_with(cx, |v, cx| v.pdf_pages(cx)), Some(2));
    }

    #[gpui::test]
    fn database_items_open_in_one_preview_tab_until_kept(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        // A saved connection (nothing listens there: the tabs show their error, as offline).
        let mut conn = crate::db::Conn::new(crate::db::Kind::MongoDb);
        conn.port = 1;
        crate::db::save(&conn, None).unwrap();
        let id = conn.id.clone();
        let data = |c: &str| crate::db_view::Open::Data { conn: id.clone(), path: vec!["db".into(), c.into()] };
        let db_tabs = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.tabs.iter().filter(|t| matches!(t.kind, TabKind::Db(_))).map(|t| t.preview).collect::<Vec<_>>());
        ws.update_in(cx, |ws, window, cx| ws.open_db(data("a"), true, window, cx));
        ws.update_in(cx, |ws, window, cx| ws.open_db(data("b"), true, window, cx));
        cx.run_until_parked();
        assert_eq!(db_tabs(cx), [true], "one click each: the preview tab is replaced");
        ws.update_in(cx, |ws, window, cx| ws.open_db(data("b"), false, window, cx));
        assert_eq!(db_tabs(cx), [false], "a double click keeps it");
        ws.update_in(cx, |ws, window, cx| ws.open_db(data("c"), true, window, cx));
        ws.update_in(cx, |ws, window, cx| ws.open_db(data("d"), true, window, cx));
        cx.run_until_parked();
        assert_eq!(db_tabs(cx), [false, true], "the kept one stays; one preview beside it");
    }

    #[gpui::test]
    fn previews_copy_what_is_selected(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let preview = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.tabs.iter().rev().find_map(|t| match &t.kind {
            TabKind::Preview(v) => Some(v.clone()),
            _ => None,
        }));
        let copied = |cx: &mut VisualTestContext| {
            crate::keybindings::press(cx, "cmd-c");
            cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default()
        };
        let drag = |cx: &mut VisualTestContext, from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>| {
            cx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
            cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
            cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        };

        // Markdown: a drag over a paragraph; ⌘A the page (a table's cells by tabs, code by lines).
        std::fs::write(root.join("note.md"), "# Title\n\nFirst para with **bold** and [a link](https://example.com).\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\nlet x = 1;\nlet y = 2;\n```\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("note.md"), None, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-k v");
        wait_for(cx, "the page", |cx| cx.debug_bounds("md-para-0").is_some());
        let para = cx.debug_bounds("md-para-0").unwrap();
        drag(cx, para.origin + gpui::point(gpui::px(1.), gpui::px(4.)), gpui::point(para.right() - gpui::px(1.), para.top() + gpui::px(4.)));
        assert_eq!(copied(cx), "First para with bold and a link.", "a drag over the paragraph");
        crate::keybindings::press(cx, "cmd-a");
        assert_eq!(copied(cx), "Title\nFirst para with bold and a link.\na\tb\n1\t2\nlet x = 1;\nlet y = 2;", "⌘A: the whole page");
        // A click starts afresh: nothing selected.
        cx.simulate_click(para.center(), gpui::Modifiers::none());
        assert!(preview(cx).unwrap().read_with(cx, |v, cx| v.selected_text(cx)).is_empty());

        // CSV: a range of cells, by tabs and lines.
        std::fs::write(root.join("people.csv"), "name,city\nAda,London\nGrace,NYC\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("people.csv"), None, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-k v");
        wait_for(cx, "the table", |cx| preview(cx).is_some_and(|p| p.read_with(cx, |v, _| v.table()).is_some()) && cx.debug_bounds("table").is_some());
        let table = preview(cx).unwrap().read_with(cx, |v, _| v.table()).unwrap();
        let c = cx.debug_bounds("table").unwrap().center();
        cx.simulate_click(c, gpui::Modifiers::none());
        table.update(cx, |t, cx| {
            t.sel = Some((1, 0));
            t.sel_end = Some((2, 1));
            cx.notify();
        });
        assert_eq!(copied(cx), "Ada\tLondon\nGrace\tNYC");
        crate::keybindings::press(cx, "cmd-a");
        assert_eq!(copied(cx), "name\tcity\nAda\tLondon\nGrace\tNYC");

        // PDF: a drag along the first line of text, then a double click on a word.
        let content = "BT /F1 20 Tf 20 150 Td (Hello brave world) Tj 0 -40 Td (Second line here) Tj ET";
        let objs = [
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>".to_string(),
            format!("<</Length {}>>stream\n{content}\nendstream", content.len()),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string(),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj{o}endobj\n", i + 1));
        }
        let xref = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1));
        for o in offsets {
            pdf.push_str(&format!("{o:010} 00000 n \n"));
        }
        pdf.push_str(&format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1));
        std::fs::write(root.join("text.pdf"), pdf).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("text.pdf"), None, false, window, cx));
        wait_for(cx, "the page", |cx| cx.debug_bounds("pdf-page-0").is_some());
        let page = cx.debug_bounds("pdf-page-0").unwrap();
        let at = |u: f32, v: f32| page.origin + gpui::point(page.size.width * u, page.size.height * v);
        drag(cx, at(0.02, 0.22), at(0.98, 0.22));
        assert_eq!(copied(cx).trim(), "Hello brave world", "a drag along the line");
        cx.simulate_event(gpui::MouseDownEvent { position: at(0.26, 0.22), button: gpui::MouseButton::Left, click_count: 2, ..Default::default() });
        cx.simulate_event(gpui::MouseUpEvent { position: at(0.26, 0.22), button: gpui::MouseButton::Left, click_count: 2, ..Default::default() });
        assert_eq!(copied(cx), "brave", "a double click: the word");

        // Word: ⌘A copies the document (pages scrolled away too).
        crate::office::tests::zip(&root.join("memo.docx"), &[(
            "word/document.xml",
            r#"<w:document><w:body><w:p><w:r><w:t>Dear team</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>Name</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Qty</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>Thanks</w:t></w:r></w:p></w:body></w:document>"#,
        )]);
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("memo.docx"), None, false, window, cx));
        wait_for(cx, "the document", |cx| cx.debug_bounds("pages").is_some());
        let c = cx.debug_bounds("pages").unwrap().center();
        cx.simulate_click(c, gpui::Modifiers::none());
        crate::keybindings::press(cx, "cmd-a");
        assert_eq!(copied(cx), "Dear team\nName\tQty\nThanks");
    }

    #[gpui::test]
    fn spreadsheet_cells_select_and_columns_resize(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        crate::office::tests::zip(&root.join("book.xlsx"), &[
            ("xl/workbook.xml", r#"<workbook><sheets><sheet name="S" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>short</t></is></c><c r="B1" t="inlineStr"><is><t>a long piece of text that does not fit in its cell at all</t></is></c></row></sheetData></worksheet>"#),
        ]);
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("book.xlsx"), None, false, window, cx));
        let preview = || ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Preview(v) => Some(v.clone()),
            _ => None,
        }));
        let preview = { cx.run_until_parked(); preview() }.expect("opens");
        wait_for(cx, "the sheet", |cx| preview.read_with(cx, |v, _| v.table()).is_some());
        let table = preview.read_with(cx, |v, _| v.table()).unwrap();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        // Dragging B's right edge 100 points makes it 100 points wider.
        let before = table.read_with(cx, |t, _| t.width(1));
        let edge = cx.debug_bounds("tbl-resize-1").expect("B's edge").center();
        cx.simulate_mouse_down(edge, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(edge + gpui::point(gpui::px(50.), gpui::px(0.)), Some(gpui::MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_move(edge + gpui::point(gpui::px(100.), gpui::px(0.)), Some(gpui::MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_up(edge + gpui::point(gpui::px(100.), gpui::px(0.)), gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.run_until_parked();
        let after = table.read_with(cx, |t, _| t.width(1));
        assert!((after - before - 100.).abs() < 1., "{before} → {after}");
        // A click selects the cell; arrows move it.
        let below = edge + gpui::point(gpui::px(-20.), gpui::px(24.));
        cx.simulate_click(below, gpui::Modifiers::none());
        assert_eq!(table.read_with(cx, |t, _| t.sel), Some((0, 1)));
        assert_eq!(table.read_with(cx, |t, _| t.cell_text(0, 1)), "a long piece of text that does not fit in its cell at all");
        crate::keybindings::press(cx, "down right");
        assert_eq!(table.read_with(cx, |t, _| t.sel), Some((1, 2)));
    }

    #[gpui::test]
    fn pictures_fit_the_pane_and_pinch_to_zoom(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        // A 40×10 PNG.
        let hex = "89504e470d0a1a0a0000000d49484452000000280000000a080200000049f88b070000001a49444154789c635068681810c4306af1a8c5a3168f5a4c2e02002703c210a404bfbc0000000049454e44ae426082";
        let png: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        std::fs::write(root.join("wide.png"), png).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("wide.png"), None, false, window, cx));
        cx.run_until_parked();
        let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Preview(v) => Some(v.clone()),
            _ => None,
        })).expect("a picture opens in a preview");
        let area = cx.debug_bounds("preview-image").expect("the picture's pane");
        let zoom = |cx: &mut VisualTestContext| preview.read_with(cx, |v, _| v.page_zoom());
        let pinch = |cx: &mut VisualTestContext, magnify: f32| {
            ws.update_in(cx, |ws, window, cx| ws.pinch(crate::pinch::Pinch { magnify, at: area.center() }, window, cx));
            cx.run_until_parked();
        };
        pinch(cx, -0.5);
        assert_eq!(zoom(cx), 1., "fitted is as small as it gets");
        for _ in 0..20 {
            pinch(cx, 0.035);
        }
        assert!((1.9..2.1).contains(&zoom(cx)), "zoomed to {}", zoom(cx));
        assert!(cx.debug_bounds("image-zoom").is_some(), "the zoom is shown");
        click_on(cx, "image-zoom");
        assert_eq!(zoom(cx), 1., "a click fits it again");
    }

    #[gpui::test]
    fn pinching_the_preview_magnifies_it_without_rewrapping(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let mut md = String::from("# Title\n\n");
        md.push_str(&"A long paragraph that wraps over several lines in the preview, so we can see it keeps its line breaks. ".repeat(6));
        md.push_str("\n\n");
        for i in 0..30 {
            md.push_str(&format!("Paragraph {i} with some words to read.\n\n"));
        }
        md.push_str("```mermaid\nflowchart LR\n  A[Order] --> B{Paid?}\n  B -->|yes| C[Ship]\n```\n");
        std::fs::write(root.join("doc.md"), md).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("doc.md"), None, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-k v");
        cx.run_until_parked();
        let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Preview(v) => Some(v.clone()),
            _ => None,
        })).expect("the preview");
        let zoom = |cx: &mut VisualTestContext| preview.read_with(cx, |v, _| v.page_zoom());
        let pinch = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, magnify: f32| {
            ws.update_in(cx, |ws, window, cx| ws.pinch(crate::pinch::Pinch { magnify, at }, window, cx));
            cx.run_until_parked();
        };
        let page = cx.debug_bounds("preview-markdown").expect("the page");
        let para = cx.debug_bounds("md-para-0").expect("the long paragraph");
        let diagram = cx.debug_bounds("md-mermaid-1").expect("the diagram");

        // Over the editor beside it: nothing. Pinching in at 100%: nothing (it's the least).
        pinch(cx, gpui::point(page.left() - gpui::px(100.), page.center().y), 0.5);
        pinch(cx, page.center(), -0.3);
        assert_eq!(zoom(cx), 1., "100% is as small as it gets");

        // Out, in small steps like a real pinch, over the long paragraph.
        let at = para.center();
        for _ in 0..20 {
            pinch(cx, at, 0.035);
        }
        let z = zoom(cx);
        assert!((1.9..2.1).contains(&z), "zoomed to {z}");
        // Pure magnification: the paragraph is just bigger, with the same lines (same height ratio).
        let big = cx.debug_bounds("md-para-0").unwrap();
        let (wr, hr) = (big.size.width / para.size.width, big.size.height / para.size.height);
        assert!((wr - z).abs() < 0.03 && (hr - z).abs() < 0.03, "{z}x: width {wr:.3}x, height {hr:.3}x (lines kept)");
        let dbig = cx.debug_bounds("md-mermaid-1").unwrap();
        assert!((dbig.size.width / diagram.size.width - z).abs() < 0.05, "the diagram too");
        // The spot under the fingers is still under them.
        let rel_before = (at.y - para.top()) / para.size.height;
        let rel_now = (at.y - big.top()) / big.size.height;
        assert!((rel_before - rel_now).abs() < 0.05, "{rel_before:.2} → {rel_now:.2}");
        // Scrolls both ways, as far as the zoomed page goes.
        let (_, max) = preview.read_with(cx, |v, _| v.page_scroll());
        assert!(max.x > gpui::px(100.) && max.y > gpui::px(100.), "{max:?}");

        // Pinching back stops at 100%, the page exactly as it was.
        for _ in 0..40 {
            pinch(cx, at, -0.05);
        }
        assert_eq!(zoom(cx), 1.);
        let back = cx.debug_bounds("md-para-0").unwrap();
        assert!((back.size.width - para.size.width).abs() < gpui::px(1.) && (back.size.height - para.size.height).abs() < gpui::px(1.), "{para:?} → {back:?}");
        let (off, _) = preview.read_with(cx, |v, _| v.page_scroll());
        assert_eq!(off.x, gpui::px(0.), "no sideways scroll left over");

        // The label resets it in one click.
        for _ in 0..10 {
            pinch(cx, at, 0.05);
        }
        let label = cx.debug_bounds("preview-zoom").expect("shows how much").center();
        cx.simulate_click(label, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(zoom(cx), 1.);
    }

    #[gpui::test]
    fn zoomed_diagrams_never_disappear(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        // A big diagram (small text once fitted to the page) and a small one.
        let mut big = String::from("```mermaid\nflowchart TD\n");
        for i in 0..40 {
            big.push_str(&format!("  N{i}[Step number {i} of the long flow] --> N{}[Step number {} of the long flow]\n", i + 1, i + 1));
        }
        big.push_str("```\n\n```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n");
        std::fs::write(root.join("d.md"), big).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("d.md"), None, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-shift-v");
        let settle = |cx: &mut VisualTestContext| {
            for _ in 0..4 {
                cx.run_until_parked();
                cx.update(|window, _| window.refresh());
                cx.run_until_parked();
            }
        };
        settle(cx);
        let page = cx.debug_bounds("preview-markdown").expect("the page");
        let at = gpui::point(page.center().x, page.top() + gpui::px(200.));
        // Something is drawn for each diagram near the screen: never blank, never failed.
        let check = |cx: &mut VisualTestContext, when: &str| {
            for id in [1, 2] {
                let blank: &'static str = Box::leak(format!("md-mermaid-blank-{id}").into_boxed_str());
                let failed: &'static str = Box::leak(format!("md-mermaid-failed-{id}").into_boxed_str());
                let shown: &'static str = Box::leak(format!("md-mermaid-{id}").into_boxed_str());
                if cx.debug_bounds(shown).is_some() {
                    assert!(cx.debug_bounds(failed).is_none(), "{when}: diagram {id} failed to draw");
                }
                let _ = blank;
            }
        };
        let blank_now = |cx: &mut VisualTestContext| cx.debug_bounds("md-mermaid-blank-1").is_some();
        assert!(!blank_now(cx), "drawn once loaded");
        // Pinch out to 4x and back, pausing now and then (when a sharper picture is drawn).
        let mut z = 1.;
        for step in 0..60 {
            let magnify = if step < 30 { 0.05 } else { -0.05 };
            ws.update_in(cx, |ws, window, cx| ws.pinch(crate::pinch::Pinch { magnify, at }, window, cx));
            z = (z * (1. + magnify)).clamp(1., 4.);
            // Mid-pinch: only stretched, so the picture on screen stays.
            cx.run_until_parked();
            assert!(!blank_now(cx), "pinching at {z:.2}x: blank");
            if step % 7 == 6 {
                // A pause: a sharper picture is drawn; the old one shows until it's ready.
                cx.executor().advance_clock(std::time::Duration::from_millis(250));
                cx.run_until_parked();
                assert!(!blank_now(cx), "paused at {z:.2}x: blank while the sharper picture loads");
                settle(cx);
                assert!(!blank_now(cx), "paused at {z:.2}x: blank after it loaded");
            }
            check(cx, &format!("{z:.2}x"));
        }
    }

    #[gpui::test]
    fn only_diagrams_near_the_screen_are_drawn(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let mut md = String::new();
        for i in 0..12 {
            md.push_str(&format!("## Part {i}\n\n"));
            md.push_str(&"Some words to read before the diagram.\n\n".repeat(12));
            md.push_str(&format!("```mermaid\nflowchart TD\n  A{i}[Start] --> B{i}[Step]\n  B{i} --> C{i}[End]\n```\n\n"));
        }
        std::fs::write(root.join("long.md"), md).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("long.md"), None, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-shift-v");
        let settle = |cx: &mut VisualTestContext| {
            for _ in 0..3 {
                cx.run_until_parked();
                cx.update(|window, _| window.refresh());
                cx.run_until_parked();
            }
        };
        settle(cx);
        let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Preview(v) => Some(v.clone()),
            _ => None,
        })).expect("the preview");
        let decoded = |cx: &mut VisualTestContext| preview.read_with(cx, |v, _| v.pictures_decoded());
        let top = decoded(cx);
        assert!((1..12).contains(&top), "the ones near the top are drawn, not all 12 ({top})");
        // A couple of screens down and back: nothing near the top was freed on the way, so
        // nothing has to be drawn again (it would be blank meanwhile).
        let screen = cx.debug_bounds("preview-markdown").expect("the page").size.height / gpui::px(1.);
        preview.update(cx, |v, cx| v.scroll_page_to(screen * 2., cx));
        settle(cx);
        let down = decoded(cx);
        assert!(down >= top, "the top ones are kept a while ({down} after {top})");
        preview.update(cx, |v, cx| v.scroll_page_to(0., cx));
        settle(cx);
        assert_eq!(decoded(cx), down, "back at the top: the same pictures, none freed or redrawn");
        // Scrolled to the end: those are drawn, the top ones freed.
        let max = preview.read_with(cx, |v, _| v.page_scroll().1.y / gpui::px(1.));
        preview.update(cx, |v, cx| v.scroll_page_to(max, cx));
        settle(cx);
        let end = decoded(cx);
        assert!((1..12).contains(&end), "only those near the end now ({end})");
        // Read with the keyboard: the arrows a line at a time, Page Down a screen, Home the top.
        preview.update(cx, |v, cx| v.scroll_page_to(0., cx));
        settle(cx);
        let page = cx.debug_bounds("preview-markdown").unwrap().center();
        cx.simulate_click(page, gpui::Modifiers::none());
        let y = |cx: &mut VisualTestContext| -(preview.read_with(cx, |v, _| v.page_scroll().0.y) / gpui::px(1.));
        crate::keybindings::press(cx, "down down");
        settle(cx);
        assert_eq!(y(cx), 80., "two lines down");
        crate::keybindings::press(cx, "up");
        settle(cx);
        assert_eq!(y(cx), 40.);
        crate::keybindings::press(cx, "pagedown");
        settle(cx);
        assert!(y(cx) > 200., "a screen down: {}", y(cx));
        crate::keybindings::press(cx, "end");
        settle(cx);
        assert_eq!(y(cx), max, "the end");
        crate::keybindings::press(cx, "home");
        settle(cx);
        assert_eq!(y(cx), 0.);
    }

    #[gpui::test]
    fn previews_follow_markdown_and_show_pictures(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("README.md"), "# Hello\n\nSome **bold** text.\n").unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(64u32.to_be_bytes());
        png.extend(32u32.to_be_bytes());
        std::fs::write(root.join("icon.png"), &png).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("README.md"), None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        let previews = |cx: &mut VisualTestContext| {
            ws.read_with(cx, |ws, cx| ws.tabs.iter().filter_map(|t| match &t.kind {
                TabKind::Preview(v) => Some((v.read(cx).title(), v.read(cx).block_count())),
                _ => None,
            }).collect::<Vec<_>>())
        };
        crate::keybindings::press(cx, "cmd-k v");
        cx.run_until_parked();
        assert_eq!(previews(cx), vec![("Preview README.md".to_string(), 2)]);
        assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2, "beside, in a new split");
        assert!(ws.read_with(cx, |ws, _| ws.active_editor()) == Some(ed.clone()), "typing stays in the editor");
        assert!(cx.debug_bounds("preview-markdown").is_some(), "drawn");

        ed.update(cx, |e, cx| e.go_to(2, 19, cx));
        cx.simulate_input("\n\n## More");
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        assert_eq!(previews(cx)[0].1, 3, "follows the editor as you type");

        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("icon.png"), None, false, window, cx));
        cx.run_until_parked();
        assert!(previews(cx).iter().any(|(t, _)| t == "icon.png"), "pictures open as pictures: {:?}", previews(cx));
        assert!(cx.debug_bounds("preview-image").is_some());
    }

    #[gpui::test]
    fn hovering_a_function_shows_its_signature_and_docs(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::create_dir_all(root.join("lib")).unwrap();
        std::fs::write(root.join("lib/money.ts"), "/**\n * Formats cents as money.\n * @param cents - the amount\n */\nexport function formatMoney(cents: number, currency = 'EUR'): string {\n  return '';\n}\n").unwrap();
        std::fs::write(root.join("util.ts"), "export const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));\n").unwrap();
        let src = "import { formatMoney } from './lib/money';\n\n// Shows a label.\nfunction show(v: number) {\n  return formatMoney(v) + clamp(v, 0, 1) + nothing;\n}\nshow(1);\n";
        let file = root.join("app.ts");
        std::fs::write(&file, src).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        let card = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.hover_card());
        let pos = |needle: &str, nth: usize| {
            let byte = src.match_indices(needle).nth(nth).unwrap().0;
            src[..byte].chars().count() + 1
        };
        let key = |cx: &mut VisualTestContext, at: usize| {
            ed.update(cx, |e, cx| {
                let (r, c) = e.buf.pos_to_rc(at);
                e.go_to(r, c, cx)
            });
            crate::keybindings::press(cx, "cmd-k cmd-i");
            cx.run_until_parked();
        };

        // ⌘K ⌘I on a call of an imported function: its declaration and docs from the other file.
        key(cx, pos("formatMoney", 1));
        assert_eq!(card(cx), Some(("function formatMoney(cents: number, currency = 'EUR'): string".into(), "Formats cents as money.".into())));
        assert!(cx.debug_bounds("hover-card").is_some());
        crate::keybindings::press(cx, "right");
        assert_eq!(card(cx), None, "moving the cursor closes it");

        // Not imported: found across the project in the background.
        key(cx, pos("clamp", 0));
        assert_eq!(card(cx).map(|c| c.0).as_deref(), Some("const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n))"));
        crate::keybindings::press(cx, "escape");
        assert_eq!(card(cx), None, "Esc closes it");
        key(cx, pos("nothing", 0));
        assert_eq!(card(cx), None, "nothing to show for an unknown name");

        // The mouse resting on a name opens it; moving off closes it.
        let rest = |cx: &mut VisualTestContext, p: gpui::Point<gpui::Pixels>| {
            cx.simulate_mouse_move(p, None, gpui::Modifiers::none());
            cx.executor().advance_clock(std::time::Duration::from_millis(400));
            cx.run_until_parked();
        };
        let show = ed.read_with(cx, |e, _| e.point_of(pos("show", 1))).expect("on screen");
        rest(cx, show);
        assert_eq!(card(cx), Some(("function show(v: number)".into(), "Shows a label.".into())), "a function in this file");
        rest(cx, gpui::point(show.x, show.y + gpui::px(300.)));
        assert_eq!(card(cx), None, "off the name closes it");
        let keyword = ed.read_with(cx, |e, _| e.point_of(pos("function", 0))).unwrap();
        rest(cx, keyword);
        assert_eq!(card(cx), None, "keywords have no card");

        // The place under the docs goes to the declaration.
        key(cx, pos("formatMoney", 1));
        let place = cx.debug_bounds("hover-card-place").expect("where it's declared");
        cx.simulate_click(place.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        let at = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap().read_with(cx, |e, _| (e.path.clone(), e.cursor_rc()));
        assert_eq!(at, (Some(root.join("lib/money.ts")), (4, 16)));
    }

    #[gpui::test]
    fn typescript_problems_open_a_readable_card(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("a.tsx"), "const b = <Button title=\"x\" />;\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.tsx"), None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        let diag = crate::editor::Diag {
            row: 0,
            col: 11,
            end_row: 0,
            end_col: 17,
            severity: crate::editor::Severity::Error,
            message: "Type '{ title: string; }' is not assignable to type 'IntrinsicAttributes & ButtonProps'. [TS2322]\n  Property 'onPress' is missing in type '{ title: string; }' but required in type 'ButtonProps'.".into(),
            source: "ts".into(),
        };
        ed.update(cx, |e, cx| e.set_diagnostics(vec![diag], cx));
        cx.run_until_parked();
        // The mouse on the underline opens the card; moving away closes it. (This gpui keeps
        // old debug bounds between frames, so "closed" is checked on the editor.)
        let open = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.problem_card_open());
        let spot = ed.read_with(cx, |e, _| e.problem_spots()).first().copied().expect("problem drawn");
        cx.simulate_mouse_move(spot.center(), None, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(open(cx) && cx.debug_bounds("problem-card").is_some(), "hover opens the card");
        cx.simulate_mouse_move(gpui::point(spot.left() + gpui::px(4.), spot.top() + gpui::px(200.)), None, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(!open(cx), "and moving away closes it");
        // ⌘K ⌘I opens it from the keyboard; Esc closes it.
        ed.update(cx, |e, cx| e.go_to(0, 12, cx));
        crate::keybindings::press(cx, "cmd-k cmd-i");
        cx.run_until_parked();
        assert!(open(cx));
        crate::keybindings::press(cx, "escape");
        cx.run_until_parked();
        assert!(!open(cx));
    }

    #[gpui::test]
    fn explorer_creates_renames_copies_moves_and_asks_before_deleting(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("a.ts"), "a").unwrap();
        std::fs::write(root.join("b.ts"), "b").unwrap();
        let tree = ws.read_with(cx, |ws, _| ws.tree.clone());
        tree.update(cx, |t, cx| {
            t.invalidate(&std::collections::HashSet::from([root.clone()]), cx);
            t.reveal(&root.join("a.ts"), cx);
        });
        let rows = tree.read_with(cx, |t, _| t.row_names());
        let project = root.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(rows.first(), Some(&(0, project)), "the project folder is its own row");
        assert!(rows.contains(&(1, "src".to_string())), "files sit under it");
        ws.update_in(cx, |ws, window, cx| window.focus(&ws.tree.read(cx).focus_target(cx), cx));
        let select = |cx: &mut gpui::VisualTestContext, p: std::path::PathBuf| tree.update(cx, |t, _| t.select(p));

        // New file at the root (root row selected), typed into the name box.
        select(cx, root.clone());
        crate::keybindings::press(cx, "a");
        cx.simulate_input("new.ts");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert!(root.join("new.ts").is_file(), "created");
        assert_eq!(ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone())), Some(root.join("new.ts")), "and opened");

        // Rename: the name box selects the name without the extension.
        ws.update_in(cx, |ws, window, cx| window.focus(&ws.tree.read(cx).focus_target(cx), cx));
        select(cx, root.join("new.ts"));
        crate::keybindings::press(cx, "f2");
        cx.simulate_input("renamed");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert!(root.join("renamed.ts").is_file() && !root.join("new.ts").exists());
        assert_eq!(ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone())), Some(root.join("renamed.ts")), "the open tab follows");

        // Copy a.ts into src, then again (gets a Finder-style name).
        select(cx, root.join("a.ts"));
        crate::keybindings::press(cx, "cmd-c");
        select(cx, root.join("src"));
        crate::keybindings::press(cx, "cmd-v");
        select(cx, root.join("src"));
        crate::keybindings::press(cx, "cmd-v");
        assert_eq!(std::fs::read_to_string(root.join("src/a.ts")).unwrap(), "a");
        assert!(root.join("src/a copy.ts").is_file() && root.join("a.ts").is_file());

        // Cut renamed.ts into src: moved, and its tab follows.
        select(cx, root.join("renamed.ts"));
        crate::keybindings::press(cx, "cmd-x");
        select(cx, root.join("src"));
        crate::keybindings::press(cx, "cmd-v");
        cx.run_until_parked();
        assert!(root.join("src/renamed.ts").is_file() && !root.join("renamed.ts").exists());
        assert_eq!(ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone())), Some(root.join("src/renamed.ts")));

        // Delete asks first; Cancel leaves the file alone.
        ws.update_in(cx, |ws, window, cx| window.focus(&ws.tree.read(cx).focus_target(cx), cx));
        select(cx, root.join("b.ts"));
        crate::keybindings::press(cx, "cmd-backspace");
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asks before moving to the Trash");
        crate::keybindings::press(cx, "escape");
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_none()), "Esc cancels");
        cx.run_until_parked();
        assert!(root.join("b.ts").is_file());
    }

    #[gpui::test]
    fn several_repos_can_be_picked_at_once_in_source_control_and_pull_requests(cx: &mut TestAppContext) {
        let init = |dir: &std::path::Path, file: &str| {
            std::fs::create_dir_all(dir).unwrap();
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh(&format!("echo one > {file} && git add . && git commit -qm first"));
            sh(&format!("echo two > {file}"));
        };
        let (ws, cx) = setup_with(cx, |root| {
            init(&root.join("api"), "server.ts");
            init(&root.join("web"), "page.tsx");
            init(&root.join("docs"), "guide.md");
        });
        cx.run_until_parked();
        let click = |cx: &mut VisualTestContext, sel: &str| {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            let at = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} is on screen")).center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        let picked = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.picked_repos(cx).iter().map(|r| r.read(cx).name()).collect::<Vec<_>>());
        let front = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.git.read(cx).name());
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        assert_eq!(picked(cx), vec!["api"], "a project starts with one");

        // One at a time until "Select several": then checkboxes, and the menu stays open.
        click(cx, "repo-picker");
        assert!(cx.debug_bounds("repo-check-web").is_none(), "no checkboxes yet");
        click(cx, "repo-several");
        click(cx, "repo-item-web");
        assert!(cx.debug_bounds("repo-menu").is_some(), "still open");
        click(cx, "repo-check-docs");
        assert_eq!(picked(cx), vec!["api", "web", "docs"], "in the order picked");
        assert_eq!(front(cx), "docs", "the one added last is in front");
        ws.update(cx, |ws, cx| ws.git_panel.update(cx, |p, cx| { p.repo_menu = false; cx.notify(); }));

        // Several: a list with ×, and in Changes each its own section with its commit box.
        let groups = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).groups().iter().map(|g| g.read(cx).root(cx).file_name().unwrap().to_string_lossy().to_string()).collect::<Vec<_>>());
        assert_eq!(groups(cx), vec!["api", "web", "docs"]);
        for name in ["api", "web", "docs"] {
            assert!(cx.debug_bounds(Box::leak(format!("repo-picked-{name}").into_boxed_str())).is_some(), "{name} listed");
            assert!(cx.debug_bounds(Box::leak(format!("changes-group-{name}").into_boxed_str())).is_some(), "{name}'s section");
        }
        let boxes = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).groups().iter().map(|g| g.read(cx).commit_input.entity_id()).collect::<std::collections::HashSet<_>>().len());
        assert_eq!(boxes, 3, "a commit box each");
        // Each has a menu of its own, named; the shared one is gone. All fold and open at once.
        assert!(cx.debug_bounds("scm-menu").is_none(), "which one would it act on?");
        click(cx, "group-menu-web");
        assert!(cx.debug_bounds("menu-Pull").is_some() && cx.debug_bounds("menu-Stage all changes").is_some());
        crate::keybindings::press(cx, "escape");
        cx.run_until_parked();
        let height = |cx: &mut VisualTestContext| cx.debug_bounds("changes-group-docs").unwrap().top() - cx.debug_bounds("changes-group-api").unwrap().top();
        let before = height(cx);
        click(cx, "changes-fold-all");
        assert!(height(cx) < before, "folded");
        click(cx, "changes-fold-all");
        assert_eq!(height(cx), before, "open again");
        // Repository and Graph show one of them, picked in their header; the sections stay put.
        click(cx, "graph-pick");
        click(cx, "graph-pick-item-api");
        assert_eq!(front(cx), "api");
        assert_eq!(groups(cx), vec!["api", "web", "docs"]);
        // A section's header folds it; dragged before another, it moves there.
        let docs = ws.read_with(cx, |ws, cx| ws.repos.iter().find(|r| r.read(cx).name() == "docs").unwrap().read(cx).root.clone());
        let api = ws.read_with(cx, |ws, cx| ws.repos.iter().find(|r| r.read(cx).name() == "api").unwrap().read(cx).root.clone());
        ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::MoveRepo { root: docs, before: api }, window, cx));
        cx.run_until_parked();
        assert_eq!(groups(cx), vec!["docs", "api", "web"]);
        // Kept with the session: the same ones, in the same order, the same one in front.
        ws.update(cx, |ws, cx| ws.save_session(cx));
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        cx2.run_until_parked();
        ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
        cx2.run_until_parked();
        let again = ws2.read_with(cx2, |ws, cx| (ws.picked_repos(cx).iter().map(|r| r.read(cx).name()).collect::<Vec<_>>(), ws.git.read(cx).name()));
        assert_eq!(again, (vec!["docs".to_string(), "api".into(), "web".into()], "api".to_string()));

        // Pull requests list the same ones, and its × is Source Control's too.
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Prs, window, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("pr-repo-picked-docs").is_some());
        click(cx, "pr-repo-unpick-docs");
        assert_eq!(picked(cx), vec!["api", "web"]);
        // Taking away the one in front brings another; never the last one.
        click(cx, "pr-repo-unpick-api");
        assert_eq!((picked(cx), front(cx)), (vec!["web".to_string()], "web".to_string()));
        // A name in the menu (not selecting several): only that one.
        click(cx, "pr-repo-picker");
        click(cx, "pr-repo-item-docs");
        assert_eq!((picked(cx), front(cx)), (vec!["docs".to_string()], "docs".to_string()));
        // One repository: the plain panel, no card, and the shared menu.
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("changes-group-docs").is_none() && cx.debug_bounds("changes-fold-all").is_none());
        assert!(cx.debug_bounds("scm-menu").is_some() && cx.debug_bounds("commit-button").is_some());
    }

    #[gpui::test]
    fn several_repos_pick_one_in_source_control_and_folders_join_the_workspace(cx: &mut TestAppContext) {
        let init = |dir: &std::path::Path, file: &str| {
            std::fs::create_dir_all(dir).unwrap();
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh(&format!("echo one > {file} && git add . && git commit -qm first"));
            sh(&format!("echo two > {file}"));
        };
        // A plain folder holding two projects, each its own repository.
        let (ws, cx) = setup_with(cx, |root| {
            init(&root.join("api"), "server.ts");
            init(&root.join("apps/web"), "page.tsx");
        });
        cx.run_until_parked();
        let names = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.repos.iter().map(|r| r.read(cx).name()).collect::<Vec<_>>());
        let shown = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.git.read(cx).name());
        assert_eq!(names(cx), vec!["api", "web"], "both found, nested ones too");
        assert_eq!(shown(cx), "api");
        let changed = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.git.read(cx).status.unstaged.iter().map(|c| c.path.clone()).collect::<Vec<_>>());
        assert_eq!(changed(cx), vec!["server.ts"]);

        // The picker on top of Source Control switches what's shown.
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();
        let click = |cx: &mut VisualTestContext, sel: &str| {
            cx.run_until_parked();
            let at = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} is on screen")).center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        click(cx, "repo-picker");
        click(cx, "repo-item-web");
        assert_eq!(shown(cx), "web");
        assert_eq!(changed(cx), vec!["page.tsx"], "the panel shows web's changes");
        let panel_repo = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).repo_name(cx));
        assert_eq!(panel_repo, "web");

        // The Pull requests sidebar has the same picker, for the same repository: a pick there
        // is Source Control's too.
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Prs, window, cx));
        cx.run_until_parked();
        click(cx, "pr-repo-picker");
        click(cx, "pr-repo-item-api");
        assert_eq!(shown(cx), "api");
        assert_eq!(ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).repo_name(cx)), "api");
        click(cx, "pr-repo-picker");
        click(cx, "pr-repo-item-web");
        assert_eq!(shown(cx), "web");
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
        cx.run_until_parked();

        // Add a folder from elsewhere: a second root in the explorer, its repo in the picker.
        let other = std::env::temp_dir().join(format!("oskl-added-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&other);
        init(&other, "lib.rs");
        ws.update_in(cx, |ws, window, cx| ws.add_folder(other.clone(), window, cx));
        cx.run_until_parked();
        let other = crate::system::canonical(&other).unwrap();
        assert_eq!(names(cx).len(), 3);
        assert_eq!(shown(cx), "web", "adding keeps the picked repo");
        let roots = ws.read_with(cx, |ws, cx| ws.tree.read(cx).row_names().into_iter().filter(|(d, _)| *d == 0).map(|(_, n)| n).collect::<Vec<_>>());
        assert_eq!(roots.len(), 2, "two roots in the explorer: {roots:?}");
        assert!(ws.read_with(cx, |ws, cx| ws.snapshot(cx).folders == vec![other.clone()]), "remembered in the session");
        ws.update_in(cx, |ws, window, cx| ws.remove_folder(&other, window, cx));
        cx.run_until_parked();
        assert_eq!(names(cx), vec!["api", "web"]);
        std::fs::remove_dir_all(&other).ok();
    }

    #[gpui::test]
    fn explorer_picks_several_with_cmd_and_shift(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::create_dir_all(root.join("lib/in")).unwrap();
        for f in ["m1.ts", "m2.ts", "m3.ts", "m4.ts", "lib/x.ts"] {
            std::fs::write(root.join(f), f).unwrap();
        }
        ws.update_in(cx, |ws, _, cx| {
            ws.side = super::Side::Files;
            ws.side_visible = true;
            ws.tree.update(cx, |t, cx| t.invalidate(&std::collections::HashSet::from([root.clone()]), cx));
            cx.notify();
        });
        let click = |cx: &mut gpui::VisualTestContext, sel: &'static str, keys: gpui::Modifiers, button: gpui::MouseButton| {
            cx.run_until_parked();
            let position = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} is on screen")).center();
            cx.simulate_event(gpui::MouseDownEvent { position, modifiers: keys, button, click_count: 1, first_mouse: false });
            cx.simulate_event(gpui::MouseUpEvent { position, modifiers: keys, button, click_count: 1 });
            cx.run_until_parked();
        };
        let left = gpui::MouseButton::Left;
        let (none, cmd, shift) = (gpui::Modifiers::none(), crate::keybindings::held(), gpui::Modifiers::shift());
        let picks = |cx: &mut gpui::VisualTestContext| ws.read_with(cx, |ws, cx| ws.tree.read(cx).picks().iter().map(|p| crate::system::slashed(p.strip_prefix(&root).unwrap())).collect::<Vec<_>>());
        let active = |cx: &mut gpui::VisualTestContext| ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone()));

        // A range, either way from where it started; picking opens nothing.
        click(cx, "tree-row-m2.ts", none, left);
        click(cx, "tree-row-m4.ts", shift, left);
        assert_eq!(picks(cx), ["m2.ts", "m3.ts", "m4.ts"]);
        click(cx, "tree-row-m1.ts", shift, left);
        assert_eq!(picks(cx), ["m1.ts", "m2.ts"], "the range turns around the first click");
        assert_eq!(active(cx), Some(root.join("m2.ts")));
        // ⌘ adds and takes out; ⇧ then goes from there; both keep the rest.
        click(cx, "tree-row-m4.ts", cmd, left);
        click(cx, "tree-row-m1.ts", cmd, left);
        assert_eq!(picks(cx), ["m2.ts", "m4.ts"]);
        // The keyboard: ⇧↑ grows it.
        click(cx, "tree-row-m2.ts", none, left);
        assert_eq!(picks(cx), ["m2.ts"], "a plain click picks one");
        crate::keybindings::press(cx, "shift-down shift-down shift-up");
        assert_eq!(picks(cx), ["m2.ts", "m3.ts"]);
        crate::keybindings::press(cx, "down");
        assert_eq!(picks(cx), ["m4.ts"]);
        // The project's folder is never one of several.
        click(cx, "tree-row-m1.ts", none, left);
        crate::keybindings::press(cx, "g");
        click(cx, "tree-row-m2.ts", cmd, left);
        assert_eq!(picks(cx), ["m2.ts"]);

        // Right-click on one of them: a menu for all, and they stay picked; elsewhere, one.
        click(cx, "tree-row-m4.ts", cmd, left);
        click(cx, "tree-row-m2.ts", none, gpui::MouseButton::Right);
        let labels = ws.read_with(cx, |ws, cx| ws.tree.read(cx).menu_labels(&root.join("m2.ts")));
        assert!(labels.contains(&"Compare Selected") && labels.contains(&"Delete") && !labels.contains(&"Rename…"), "{labels:?}");
        assert_eq!(picks(cx), ["m2.ts", "m4.ts"]);

        // Copy and paste into a folder: both, picked there; then cut moves both back.
        click(cx, "menu-Copy", none, left);
        click(cx, "tree-row-lib", none, left);
        crate::keybindings::press(cx, "cmd-v");
        assert!(root.join("lib/m2.ts").is_file() && root.join("lib/m4.ts").is_file() && root.join("m2.ts").is_file());
        assert_eq!(picks(cx), ["lib/m2.ts", "lib/m4.ts"]);
        crate::keybindings::press(cx, "cmd-d");
        assert_eq!(picks(cx), ["lib/m2 copy.ts", "lib/m4 copy.ts"]);
        crate::keybindings::press(cx, "cmd-x");
        click(cx, "tree-row-m1.ts", none, left);
        crate::keybindings::press(cx, "cmd-v");
        assert!(root.join("m2 copy.ts").is_file() && !root.join("lib/m2 copy.ts").exists());
        assert_eq!(picks(cx), ["m2 copy.ts", "m4 copy.ts"]);

        // Enter opens them all.
        let open = |cx: &mut gpui::VisualTestContext| ws.read_with(cx, |ws, _| ws.tabs.len());
        let before = open(cx);
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert_eq!(open(cx), before + 2);

        // ⌘A takes everything shown, Esc goes back to one.
        click(cx, "tree-row-m1.ts", none, left);
        crate::keybindings::press(cx, "cmd-a");
        assert!(picks(cx).len() > 8 && picks(cx).contains(&"lib/x.ts".to_string()));
        crate::keybindings::press(cx, "escape");
        assert_eq!(picks(cx).len(), 1);

        // Dragged onto a folder: both move there once confirmed.
        click(cx, "tree-row-m2 copy.ts", none, left);
        click(cx, "tree-row-m4 copy.ts", cmd, left);
        let (from, to) = (cx.debug_bounds("tree-row-m2 copy.ts").unwrap().center(), cx.debug_bounds("tree-row-in").unwrap().center());
        cx.simulate_mouse_down(from, left, none);
        cx.simulate_mouse_move(from + gpui::point(gpui::px(8.), gpui::px(0.)), left, none);
        cx.simulate_mouse_move(to, left, none);
        cx.simulate_mouse_up(to, left, none);
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| a.ask.title.clone())).as_deref(), Some("Move these 2 items into 'in'?"));
        assert!(root.join("m2 copy.ts").is_file(), "not before the answer");
        click(cx, "dialog-button-Move", none, left);
        assert!(root.join("lib/in/m2 copy.ts").is_file() && root.join("lib/in/m4 copy.ts").is_file() && !root.join("m2 copy.ts").exists());
        assert_eq!(picks(cx), ["lib/in/m2 copy.ts", "lib/in/m4 copy.ts"]);

        // Delete asks once, naming them; what follows them is selected after.
        click(cx, "tree-row-lib", none, left);
        click(cx, "tree-row-m2.ts", cmd, left);
        click(cx, "tree-row-m3.ts", cmd, left);
        crate::keybindings::press(cx, "cmd-backspace");
        let (title, detail) = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| (a.ask.title.clone(), a.ask.detail.clone())).expect("it asks"));
        assert_eq!(title, "Are you sure you want to delete these 3 items?");
        assert!(detail.starts_with("lib/\nm2.ts\nm3.ts\n"), "{detail}");
        ws.update(cx, |ws, cx| {
            let gone = ["lib", "m2.ts", "m3.ts"].map(|f| root.join(f)).to_vec();
            ws.tree.update(cx, |t, cx| t.remove(gone, |p| if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }.map_err(|e| e.to_string()), cx));
        });
        assert_eq!(picks(cx), ["m4.ts"]);
        assert!(!root.join("lib").exists() && root.join("m1.ts").is_file());
    }

    #[gpui::test]
    fn explorer_keeps_the_keyboard_after_real_clicks(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("a.ts"), "const a = 1;\n").unwrap();
        std::fs::write(root.join("b.ts"), "b\n").unwrap();
        ws.update_in(cx, |ws, window, cx| {
            ws.side = super::Side::Files;
            ws.side_visible = true;
            ws.tree.update(cx, |t, cx| t.invalidate(&std::collections::HashSet::from([root.clone()]), cx));
            cx.notify();
            let _ = window;
        });
        cx.run_until_parked();
        let click = |cx: &mut gpui::VisualTestContext, sel: &'static str, count: usize| {
            cx.run_until_parked();
            let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} is on screen")).center();
            for n in 1..=count {
                cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n, first_mouse: false });
                cx.simulate_event(gpui::MouseUpEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n });
            }
            cx.run_until_parked();
        };
        let tree_focused = |cx: &mut gpui::VisualTestContext| ws.update_in(cx, |ws, window, cx| gpui::Focusable::focus_handle(&ws.tree, cx).is_focused(window));
        let active = |cx: &mut gpui::VisualTestContext| ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone()));

        // One click: the file shows, the keyboard stays in the explorer.
        click(cx, "tree-row-a.ts", 1);
        assert_eq!(active(cx), Some(root.join("a.ts")), "previewed");
        assert!(tree_focused(cx), "single click keeps the keyboard in the explorer");
        crate::keybindings::press(cx, "cmd-c");
        click(cx, "tree-row-src", 1);
        crate::keybindings::press(cx, "cmd-v");
        assert!(root.join("src/a.ts").is_file(), "⌘C ⌘V copied the file, not text");
        assert_eq!(std::fs::read_to_string(root.join("a.ts")).unwrap(), "const a = 1;\n");

        // The + button: the name box gets the typing.
        click(cx, "tree-row-a.ts", 1);
        click(cx, "tree-new-file", 1);
        cx.simulate_input("fresh.ts");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert!(root.join("fresh.ts").is_file(), "typed into the name box");
        click(cx, "tree-new-folder", 1);
        cx.simulate_input("lib");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert!(root.join("lib").is_dir());

        // Delete from a clicked row asks, and never touches the open file's text.
        click(cx, "tree-row-b.ts", 1);
        crate::keybindings::press(cx, "cmd-backspace");
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "⌘⌫ asks to move b.ts to the Trash");
        let at = cx.debug_bounds("dialog-button-Cancel").expect("Cancel on screen").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(tree_focused(cx), "the keyboard goes back to the explorer");

        // Double click: the cursor goes into the file.
        click(cx, "tree-row-b.ts", 2);
        assert_eq!(active(cx), Some(root.join("b.ts")));
        assert!(!tree_focused(cx));
        assert!(ws.update_in(cx, |ws, window, cx| gpui::Focusable::focus_handle(&ws.active_editor().unwrap(), cx).is_focused(window)), "double click puts the cursor in the file");
    }

    #[gpui::test]
    fn folding_skips_hidden_lines_and_brackets_autoclose(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("fold.rs");
        std::fs::write(&file, "fn a() {\n    one();\n    two();\n}\nfn b() {}\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        let row = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.cursor_rc().0);
        ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(0));
        crate::keybindings::press(cx, "alt-cmd-[");
        assert!(ed.read_with(cx, |e, _| e.is_folded(0)));
        crate::keybindings::press(cx, "down");
        assert_eq!(row(cx), 3, "↓ jumps over the folded body");
        crate::keybindings::press(cx, "up");
        assert_eq!(row(cx), 0);
        crate::keybindings::press(cx, "alt-cmd-]");
        assert!(!ed.read_with(cx, |e, _| e.is_folded(0)));
        crate::keybindings::press(cx, "down cmd-right");
        cx.simulate_input("(");
        assert!(ed.read_with(cx, |e, _| e.buf.line(1)).ends_with("one();()"), "( auto-closes");
    }

    #[gpui::test]
    fn word_wrap_moves_by_screen_rows_and_toggles(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("long.txt");
        let long = (0..400).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" ");
        std::fs::write(&file, format!("{long}\nnext\n")).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        let rc = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.cursor_rc());
        ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(0));
        crate::keybindings::press(cx, "down");
        assert_eq!(rc(cx).0, 1, "no wrap: ↓ goes to the next line");
        crate::keybindings::press(cx, "up alt-z");
        cx.run_until_parked();
        assert!(crate::editor::word_wrap());
        let segs = ed.read_with(cx, |e, _| e.seg_starts(0).len());
        assert!(segs > 2, "the long line wraps into several rows ({segs})");
        crate::keybindings::press(cx, "down");
        let (row, col) = rc(cx);
        assert_eq!(row, 0, "wrapped: ↓ stays in the same line, one screen row down");
        assert!(col > 0);
        crate::keybindings::press(cx, "alt-z");
        cx.run_until_parked();
        assert!(!crate::editor::word_wrap());
        assert_eq!(ed.read_with(cx, |e, _| e.seg_starts(0).len()), 1);
    }

    #[gpui::test]
    fn ctrl_cmd_letters_scroll_without_moving_cursor(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("long.txt");
        std::fs::write(&file, (0..300).map(|i| format!("line {i}\n")).collect::<String>()).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
        cx.run_until_parked();
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
        let head = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.buf.sel.head);
        let start = head(cx);
        let top = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.scroll_top());
        // (Ctrl+↑ ↓ outside macOS; the letters there are Alt's.)
        let mac = cfg!(target_os = "macos");
        let (up, down) = if mac { ("ctrl-cmd-i", "ctrl-cmd-k") } else { ("ctrl-alt-up", "ctrl-alt-down") };
        for _ in 0..3 {
            crate::keybindings::press(cx, down);
        }
        assert!(top(cx) > 0., "⌃⌘K scrolls the view down");
        let scrolled = top(cx);
        crate::keybindings::press(cx, up);
        assert!(top(cx) < scrolled, "⌃⌘I scrolls back up");
        assert_eq!(head(cx), start, "⌃⌘K/I leave the cursor where it is");
        cx.simulate_keystrokes(if mac { "ctrl-alt-k" } else { "alt-k" });
        assert_ne!(head(cx), start, "⌃⌥K is ↓ and moves the cursor");
    }

    #[gpui::test]
    fn cmd_backslash_splits(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let panes = |ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.panes.len());
        assert_eq!(panes(&ws, cx), 1);
        crate::keybindings::press(cx, "cmd-\\ escape");
        assert_eq!(panes(&ws, cx), 2, "⌘\\ splits right");
        crate::keybindings::press(cx, "cmd-shift-\\ escape");
        assert_eq!(panes(&ws, cx), 3, "⌘⇧\\ splits down");
    }

    #[gpui::test]
    fn focus_wraps_like_reading_past_the_edges(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        // A 2×2 grid: left | right, each cut top / bottom.
        crate::keybindings::press(cx, "cmd-\\ escape");
        let tr = ws.read_with(cx, |ws, _| ws.focused_pane);
        let tl = ws.read_with(cx, |ws, _| ws.panes.iter().map(|p| p.id).find(|id| *id != tr).unwrap());
        ws.update_in(cx, |ws, window, cx| {
            ws.set_focused_pane(tl);
            ws.split(false, window, cx);
        });
        let bl = ws.read_with(cx, |ws, _| ws.focused_pane);
        ws.update_in(cx, |ws, window, cx| {
            ws.set_focused_pane(tr);
            ws.split(false, window, cx);
        });
        let br = ws.read_with(cx, |ws, _| ws.focused_pane);
        cx.run_until_parked();
        let go = |cx: &mut gpui::VisualTestContext, from: usize, keys: &str| {
            ws.update(cx, |ws, _| ws.set_focused_pane(from));
            cx.run_until_parked();
            crate::keybindings::press(cx, keys);
            ws.read_with(cx, |ws, _| ws.focused_pane)
        };
        assert_eq!(go(cx, tr, "cmd-alt-right"), bl, "→ at the right edge: next row, leftmost");
        assert_eq!(go(cx, br, "cmd-alt-right"), tl, "→ past the last row: back to the first");
        assert_eq!(go(cx, bl, "cmd-alt-left"), tr, "← at the left edge: row above, rightmost");
        assert_eq!(go(cx, tl, "cmd-alt-left"), br, "← past the first row: the last one");
        assert_eq!(go(cx, bl, "cmd-alt-down"), tr, "↓ at the bottom: next column, top");
        assert_eq!(go(cx, br, "cmd-alt-down"), tl, "↓ past the last column: the first");
        assert_eq!(go(cx, tr, "cmd-alt-up"), bl, "↑ at the top: column before, bottom");
        assert_eq!(go(cx, tl, "cmd-alt-up"), br);
        assert_eq!(go(cx, tl, "cmd-alt-right"), tr, "inside the grid nothing changes");
        assert_eq!(go(cx, tl, "cmd-alt-down"), bl);

        // Uneven: the right column cut once more (three rows on the right, two on the left).
        ws.update_in(cx, |ws, window, cx| {
            ws.set_focused_pane(br);
            ws.split(false, window, cx);
        });
        let br2 = ws.read_with(cx, |ws, _| ws.focused_pane);
        cx.run_until_parked();
        assert_eq!(go(cx, tr, "cmd-alt-right"), bl, "the split under the right edge's bottom is the next row");
        assert_eq!(go(cx, br2, "cmd-alt-right"), tl);
        assert_eq!(go(cx, bl, "cmd-alt-down"), tr);
    }

    #[gpui::test]
    fn moving_a_file_only_goes_to_a_split_really_on_that_side(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        // Left split cut in two (top / bottom), right split full height — like the screenshot.
        crate::keybindings::press(cx, "cmd-\\ escape");
        let right = ws.read_with(cx, |ws, _| ws.focused_pane);
        let left = ws.read_with(cx, |ws, _| ws.panes.iter().map(|p| p.id).find(|id| *id != right).unwrap());
        ws.update_in(cx, |ws, window, cx| {
            ws.set_focused_pane(left);
            ws.split(false, window, cx);
            ws.set_focused_pane(right);
            ws.open_file(root.join("a.txt"), None, false, window, cx);
        });
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-alt-shift-down");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| {
            assert_eq!(ws.panes.len(), 4, "nothing below the right split: it splits down");
            let holder = ws.panes.iter().find(|p| !p.items.is_empty()).unwrap().id;
            assert!(holder != left && holder != right, "file went to the new split, not bottom-left");
        });
        // Now there's a split right below: moving up goes back into it, no new split.
        crate::keybindings::press(cx, "cmd-alt-shift-up");
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| {
            assert_eq!(ws.panes.len(), 4);
            assert_eq!(ws.pane(right).unwrap().items.len(), 1, "back in the right split");
        });
    }

    #[gpui::test]
    fn the_graphs_branch_choice_is_remembered_per_project(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
            sh("echo a > a.txt && git add . && git commit -qm one && git branch java && git branch auth");
        });
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        // Pick two branches, as the filter does.
        ws.update(cx, |ws, cx| ws.repo.update(cx, |r, cx| {
            r.graph_only = vec!["main".into(), "java".into()];
            r.refresh_log(cx);
        }));
        ws.update(cx, |ws, cx| ws.save_session(cx));

        // Closed and opened again: the same pick.
        let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
        cx2.run_until_parked();
        let scope = ws2.read_with(cx2, |ws, cx| (ws.repo.read(cx).graph_all, ws.repo.read(cx).graph_only.clone()));
        assert_eq!(scope, (false, vec!["main".to_string(), "java".to_string()]));

        // "All branches" too; back to Auto saves nothing.
        ws2.update(cx2, |ws, cx| ws.repo.update(cx, |r, _| {
            r.graph_all = true;
            r.graph_only.clear();
        }));
        ws2.update(cx2, |ws, cx| ws.save_session(cx));
        let saved = crate::session::load(&root).unwrap().graph;
        assert_eq!((saved.len(), saved[0].all), (1, true));
        ws2.update(cx2, |ws, cx| ws.repo.update(cx, |r, _| r.graph_all = false));
        ws2.update(cx2, |ws, cx| ws.save_session(cx));
        assert!(crate::session::load(&root).unwrap().graph.is_empty(), "Auto is the default");
    }

    #[gpui::test]
    fn session_restores_splits_and_files(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(root.join("b.txt"), "bee\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), Some(3), false, window, cx));
        crate::keybindings::press(cx, "cmd-\\ escape");
        ws.update_in(cx, |ws, window, cx| {
            ws.open_file(root.join("b.txt"), None, false, window, cx);
            ws.save_session(cx);
        });
        // A brand-new window for the same project comes back the same.
        let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
        cx2.run_until_parked();
        ws2.read_with(cx2, |ws, cx| {
            assert_eq!(ws.panes.len(), 2, "both splits restored");
            let files: Vec<String> = ws
                .tabs
                .iter()
                .filter_map(|t| match &t.kind {
                    super::TabKind::Editor(e) => e.read(cx).path.as_ref().map(|p| p.file_name().unwrap().to_string_lossy().to_string()),
                    _ => None,
                })
                .collect();
            assert_eq!(files.len(), 2);
            assert!(files.contains(&"a.txt".into()) && files.contains(&"b.txt".into()));
            let a = ws.tabs.iter().find_map(|t| match &t.kind {
                super::TabKind::Editor(e) if e.read(cx).path.as_ref().is_some_and(|p| p.ends_with("a.txt")) => Some(e.read(cx).cursor_rc()),
                _ => None,
            });
            assert_eq!(a, Some((2, 0)), "cursor line restored");
        });
    }

    #[gpui::test]
    fn the_selected_tab_is_always_in_view(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        for i in 0..24 {
            let p = root.join(format!("a-rather-long-file-name-number-{i:02}.txt"));
            std::fs::write(&p, "x").unwrap();
            ws.update_in(cx, |ws, window, cx| ws.open_file(p, None, false, window, cx));
        }
        cx.run_until_parked();
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        let inside = |cx: &mut VisualTestContext| {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            let row = cx.debug_bounds(Box::leak(format!("tab-row-{pane}").into_boxed_str())).expect("the tab row");
            let tid = ws.read_with(cx, |ws, _| ws.pane(pane).unwrap().active.unwrap());
            let chip = cx.debug_bounds(Box::leak(format!("chip-sel-{pane}-{tid}").into_boxed_str())).expect("the selected tab");
            (row, chip)
        };
        let (row, chip) = inside(cx);
        assert!(chip.right() <= row.right() + gpui::px(1.) && chip.left() >= row.left() - gpui::px(1.), "the last opened is in view: {chip:?} in {row:?}");
        // The first: scrolled back to it.
        crate::keybindings::press(cx, "cmd-1");
        let (row, chip) = inside(cx);
        assert!(chip.left() >= row.left() - gpui::px(1.) && chip.right() <= row.right() + gpui::px(1.), "the first is in view: {chip:?} in {row:?}");
        // The wheel moves the row sideways.
        let before = chip.left();
        cx.simulate_event(gpui::ScrollEvent { position: row.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-200.))), ..Default::default() });
        let (_, chip) = inside(cx);
        assert!(chip.left() < before, "scrolled: {before:?} → {:?}", chip.left());
    }

    /// The open database tab.
    /// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
    #[gpui::test]
    fn a_mongodb_document_is_edited_in_place(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (ws, cx) = setup(cx);
        let id = live_mongo_docs("edit_docs", 1, cx);
        let conn = crate::db::load().into_iter().find(|c| c.id == id).unwrap();
        let read_back = |conn: &crate::db::Conn| {
            let q = crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, "db.edit_docs.findOne({})".into()));
            futures::executor::block_on(q).unwrap()[0].trees.clone().unwrap()[0].text(crate::db::TextStyle::Shell)
        };
        ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "edit_docs".into()] }, false, window, cx));
        let tab = db_tab(&ws, cx).expect("a data tab");
        wait_for(cx, "the document", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
        let dbl = |cx: &mut VisualTestContext, sel: &str| {
            let at = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel}")).center();
            cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
            for n in [1, 2] {
                cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
                cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
            }
            cx.run_until_parked();
        };
        let type_in = |cx: &mut VisualTestContext, text: &str| {
            let ed = tab.read_with(cx, |t, _| t.editor_in_card()).expect("typing in the card");
            ed.update(cx, |e, cx| e.set_text(text, cx));
            crate::keybindings::press(cx, "enter");
            cx.run_until_parked();
        };
        // Lines: _id 1, n 2, name 3, tags 4, addr 5, note 6.
        // A double-click alone (or a value put back as it was) isn't a change: not "modified", Update waits.
        dbl(cx, "db-value-0-3");
        assert!(!tab.read_with(cx, |t, _| t.card_modified(0)), "just selected");
        type_in(cx, "Other");
        assert!(tab.read_with(cx, |t, _| t.card_modified(0)));
        dbl(cx, "db-value-0-3");
        type_in(cx, "person 0");
        assert!(!tab.read_with(cx, |t, _| t.card_modified(0)), "put back as it was");
        let before = read_back(&conn);
        if cx.debug_bounds("db-doc-update-0").is_some() {
            click_on(cx, "db-doc-update-0");
        }
        assert_eq!(read_back(&conn), before, "nothing to save");
        dbl(cx, "db-value-0-3");
        type_in(cx, "Ann");
        assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "Document modified, with Cancel and Update");
        // A field added after n: its name, then its value.
        let line = cx.debug_bounds("db-value-0-2").unwrap();
        cx.simulate_mouse_move(line.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-add-0-2");
        type_in(cx, "extra");
        type_in(cx, "42");
        // The note removed.
        let line = cx.debug_bounds("db-value-0-7").unwrap();
        cx.simulate_mouse_move(line.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-remove-0-7");
        // Still shown, in red, with its undo: until Update or Cancel.
        assert!(cx.debug_bounds("db-removed-0-7").is_some(), "the removed field stays, marked");
        click_on(cx, "db-undo-0-7");
        assert!(cx.debug_bounds("db-removed-0-7").is_none(), "undo: it stays");
        let line = cx.debug_bounds("db-value-0-7").unwrap();
        cx.simulate_mouse_move(line.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-remove-0-7");
        click_on(cx, "db-doc-update-0");
        wait_for(cx, "saved", |cx| cx.debug_bounds("db-doc-bar-0").is_none());
        let saved = read_back(&conn);
        assert!(saved.contains("n: 0,\n  extra: 42,\n  name: 'Ann'"), "{saved}");
        assert!(!saved.contains("note:"), "{saved}");

        // Cancel drops the changes.
        wait_for(cx, "the saved document shown", |cx| cx.debug_bounds("db-value-0-3").is_some());
        dbl(cx, "db-value-0-4");
        type_in(cx, "Bob");
        click_on(cx, "db-doc-cancel-0");
        assert!(cx.debug_bounds("db-doc-bar-0").is_none());
        assert_eq!(read_back(&conn), saved, "nothing saved");

        // An object opened stays open while a field in it is edited, and after the save.
        click_on(cx, "db-value-0-6");
        assert!(cx.debug_bounds("db-value-0-7").is_some(), "addr opened: city");
        dbl(cx, "db-value-0-7");
        assert!(cx.debug_bounds("db-value-0-8").is_some(), "still open while typing");
        type_in(cx, "Bergen");
        click_on(cx, "db-doc-update-0");
        wait_for(cx, "saved", |cx| cx.debug_bounds("db-doc-bar-0").is_none());
        assert!(read_back(&conn).contains("city: 'Bergen'"), "{}", read_back(&conn));
        wait_for(cx, "shown again", |cx| cx.debug_bounds("db-value-0-3").is_some());
        assert!(cx.debug_bounds("db-value-0-7").is_some(), "addr still open after saving");

        // Not a value of its type (an ObjectId here): the bar says why, nothing is saved.
        let before = read_back(&conn);
        dbl(cx, "db-value-0-4");
        tab.update(cx, |t, _| t.choose_type("ObjectId"));
        let ed = tab.read_with(cx, |t, _| t.editor_in_card()).unwrap();
        ed.update(cx, |e, cx| e.set_text("not-an-id", cx));
        click_on(cx, "db-doc-update-0");
        assert!(tab.read_with(cx, |t, _| t.card_error(0)).is_some_and(|e| e.contains("ObjectId")), "{:?}", tab.read_with(cx, |t, _| t.card_error(0)));
        assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "shown in the bar");
        assert!(tab.read_with(cx, |t, _| t.editor_in_card()).is_some(), "the box stays to fix it");
        crate::keybindings::press(cx, "enter");
        assert!(tab.read_with(cx, |t, _| t.card_error(0)).is_some(), "Enter says so too");
        assert_eq!(read_back(&conn), before, "nothing saved");
        click_on(cx, "db-doc-cancel-0");

        // JSON and a table's opened row are to look at: a double-click selects, it doesn't edit.
        click_on(cx, "db-mode-json");
        wait_for(cx, "json", |cx| cx.debug_bounds("db-value-0-4").is_some());
        dbl(cx, "db-value-0-4");
        assert!(tab.read_with(cx, |t, _| t.editor_in_card()).is_none(), "no edit box in JSON");
        assert!(cx.debug_bounds("db-doc-bar-0").is_none());
        click_on(cx, "db-mode-table");
        let head = cx.debug_bounds("db-col-4").unwrap(); // tags: an array
        let at = gpui::point(head.left() + gpui::px(20.), head.bottom() + gpui::px(13.));
        for n in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
            cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        }
        cx.run_until_parked();
        assert!(cx.debug_bounds("db-cell-editor").is_none(), "an array cell isn't typed into");
        assert!(cx.debug_bounds("db-fields").is_some(), "the row opened to look at");
        dbl(cx, "db-value-0-4");
        assert!(tab.read_with(cx, |t, _| t.editor_in_card()).is_none(), "the opened row isn't edited");
        click_on(cx, "db-mode-list");

        // Changed on the server meanwhile: Update says so and saves nothing.
        dbl(cx, "db-value-0-4");
        type_in(cx, "Cy");
        futures::executor::block_on(crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, "db.edit_docs.updateOne({}, {$set: {n: 99}})".into()))).unwrap();
        click_on(cx, "db-doc-update-0");
        wait_for(cx, "the refusal", |cx| tab.read_with(cx, |t, _| t.card_error(0)).is_some());
        assert!(tab.read_with(cx, |t, _| t.card_error(0)).unwrap().contains("changed since"));
        assert!(read_back(&conn).contains("name: 'Ann'"), "not overwritten");
    }

    /// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
    #[gpui::test]
    fn mongodb_tables_handle_clicks_scrolls_and_selection(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (ws, cx) = setup(cx);
        let id = live_mongo_docs("table_ux", 40, cx);
        let conn = crate::db::load().into_iter().find(|c| c.id == id).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id.clone(), path: vec!["oskl_test".into(), "table_ux".into()] }, false, window, cx));
        let tab = db_tab(&ws, cx).expect("a data tab");
        wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
        let dbl = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>| {
            for n in [1, 2] {
                cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
                cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
            }
            cx.run_until_parked();
        };

        // Switching the view keeps the documents in view.
        tab.update(cx, |t, _| t.scroll_docs_to(10));
        cx.run_until_parked();
        click_on(cx, "db-mode-json");
        assert_eq!(tab.read_with(cx, |t, _| t.docs_scroll_top()), 10, "still at the 11th document");
        tab.update(cx, |t, _| t.scroll_docs_to(0));

        // Table: a double-click edits the cell without opening the row.
        click_on(cx, "db-mode-table");
        let name_col = cx.debug_bounds("db-col-2").unwrap();
        let cell = gpui::point(name_col.left() + gpui::px(20.), name_col.bottom() + gpui::px(13.));
        dbl(cx, cell);
        assert!(cx.debug_bounds("db-cell-editor").is_some(), "typing in the cell");
        assert!(cx.debug_bounds("db-fields").is_none(), "the row didn't open");
        // + adds a field: its name asked for (said so), then its value; the bar names it.
        click_on(cx, "db-cell-add");
        assert!(cx.debug_bounds("db-cell-label").is_some(), "New field name");
        let ed = tab.read_with(cx, |t, _| t.editor_in_card()).unwrap();
        ed.update(cx, |e, cx| e.set_text("extra", cx));
        crate::keybindings::press(cx, "enter");
        let ed = tab.read_with(cx, |t, _| t.editor_in_card()).unwrap();
        ed.update(cx, |e, cx| e.set_text("1", cx));
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, _| t.added_fields(0)), ["extra"]);
        click_on(cx, "db-doc-cancel-0");

        // ⌘A, ⌘C: every row of the page, tab-separated, with the column names.
        let grid = cx.debug_bounds("db-grid").unwrap();
        cx.simulate_click(gpui::point(grid.right() - gpui::px(5.), grid.bottom() - gpui::px(5.)), gpui::Modifiers::none());
        tab.update_in(cx, |t, window, cx| window.focus(&gpui::Focusable::focus_handle(t, cx), cx));
        crate::keybindings::press(cx, "cmd-a cmd-c");
        let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        assert_eq!(copied.lines().count(), 26, "the header and 25 rows");
        assert!(copied.starts_with("_id\tn\tname"), "{}", &copied[..60.min(copied.len())]);

        // A column's edge dragged: wider; double-clicked: as it was.
        let w0 = tab.read_with(cx, |t, _| t.col_width(1));
        let edge = cx.debug_bounds("db-col-resize-1").unwrap().center();
        cx.simulate_mouse_down(edge, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(gpui::point(edge.x + gpui::px(60.), edge.y), Some(gpui::MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_up(gpui::point(edge.x + gpui::px(60.), edge.y), gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!((tab.read_with(cx, |t, _| t.col_width(1)) - (w0 + 60.)).abs() < 1., "dragged wider");
        let edge = cx.debug_bounds("db-col-resize-1").unwrap().center();
        dbl(cx, edge);
        assert!((tab.read_with(cx, |t, _| t.col_width(1)) - w0).abs() < 1., "back as it was");

        // Scrolled sideways: the numbers and _id stay on the left.
        assert!(cx.debug_bounds("db-pinned-0").is_none());
        cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(700.)));
        tab.update(cx, |t, _| t.set_table_scroll_x(200.));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        // Narrow: the view switch wraps under, never off the edge.
        let (switch, area) = (cx.debug_bounds("db-mode-table").unwrap(), cx.debug_bounds("db-grid").unwrap());
        assert!(switch.right() <= area.right() + gpui::px(1.), "in view: {switch:?} in {area:?}");
        for b in ["db-find", "db-options", "db-export"] {
            let r = cx.debug_bounds(b).unwrap();
            assert!(r.right() <= area.right() + gpui::px(1.), "{b} in view: {r:?} in {area:?}");
        }
        let pinned = cx.debug_bounds("db-pinned-0").expect("pinned when scrolled");
        let grid = cx.debug_bounds("db-grid").unwrap();
        assert!((pinned.left() - grid.left()).abs() < gpui::px(2.), "at the left edge");
        cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
        tab.update(cx, |t, _| t.set_table_scroll_x(0.));
        cx.run_until_parked();

        // The query bar: Enter finds, even with suggestions shown.
        let (filter, shell) = tab.read_with(cx, |t, _| t.editors());
        tab.update_in(cx, |_, window, cx| window.focus(&filter.read(cx).focus_target(cx), cx));
        filter.update(cx, |e, cx| e.set_text("", cx));
        cx.simulate_input("{ na");
        assert!(!filter.read_with(cx, |e, _| e.completion_labels()).is_empty());
        crate::keybindings::press(cx, "enter");
        assert_eq!(filter.read_with(cx, |e, _| e.text()), "{ na}", "not completed");
        assert!(tab.read_with(cx, |t, _| t.bar_error()).is_some(), "Find ran (and said what's wrong)");
        filter.update(cx, |e, cx| e.set_text("", cx));

        // Stop: a slow query stopped.
        click_on(cx, "db-tab-query");
        // (One document, half a second: the server finishes it alone after Stop, briefly.)
        shell.update(cx, |e, cx| e.set_text("db.table_ux.find({$where: 'sleep(500) || true'}).limit(1)", cx));
        tab.update(cx, |t, cx| t.run_shell_for_test(cx));
        assert!(tab.read_with(cx, |t, _| t.query_status()).0, "running");
        click_on(cx, "db-run");
        assert_eq!(tab.read_with(cx, |t, _| t.query_status()), (false, Some("Stopped".into())));
        // A collection made in the Shell: suggested after db. right away.
        futures::executor::block_on(crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, "db.fresh_one.drop()".into()))).ok();
        shell.update(cx, |e, cx| e.set_text("db.createCollection('fresh_one')", cx));
        tab.update(cx, |t, cx| t.run_shell_for_test(cx));
        wait_for(cx, "made", |cx| !tab.read_with(cx, |t, _| t.query_status()).0);
        for _ in 0..40 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        shell.update(cx, |e, cx| e.set_text("", cx));
        tab.update_in(cx, |_, window, cx| window.focus(&shell.read(cx).focus_target(cx), cx));
        cx.simulate_input("db.fresh");
        assert!(shell.read_with(cx, |e, _| e.completion_labels()).contains(&"fresh_one".to_string()), "{:?}", shell.read_with(cx, |e, _| e.completion_labels()));
        futures::executor::block_on(crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, "db.fresh_one.drop()".into()))).ok();

        // The side panel: folding a database away doesn't open its page again.
        ws.update_in(cx, |ws, window, cx| {
            ws.db_panel.update(cx, |p, cx| p.reload_and_expand(None, cx));
            ws.select_side(super::Side::Databases, window, cx)
        });
        cx.run_until_parked();
        click_on(cx, "db-conn-Mongo");
        wait_for(cx, "the databases", |cx| cx.debug_bounds("db-node-oskl_test").is_some());
        click_on(cx, "db-node-oskl_test");
        let open_db_tabs = |ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.tabs.iter().filter(|t| matches!(&t.kind, TabKind::Db(v) if v.read(cx).title().0 == "oskl_test")).count());
        assert_eq!(open_db_tabs(&ws, cx), 1, "opened, its page shown");
        let ix = ws.read_with(cx, |ws, _| ws.active.unwrap());
        ws.update_in(cx, |ws, window, cx| ws.close_tab(ix, true, window, cx));
        click_on(cx, "db-node-oskl_test");
        assert_eq!(open_db_tabs(&ws, cx), 0, "folded away: no page opened");
    }

    /// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
    #[gpui::test]
    fn mongodb_edits_keep_data_safe(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        use mongodb::bson::{Binary, Regex, Timestamp, doc, spec::BinarySubtype};
        let (ws, cx) = setup(cx);
        let id = live_mongo_docs("safe_docs", 0, cx);
        let conn = crate::db::load().into_iter().find(|c| c.id == id).unwrap();
        let long = "x".repeat(150_000);
        let (c2, l2) = (conn.clone(), long.clone());
        futures::executor::block_on(crate::db::engine::run(crate::db::engine::mongo(c2, move |cl| async move {
            let coll = cl.database("oskl_test").collection::<mongodb::bson::Document>("safe_docs");
            coll.insert_one(doc! { "_id": 1, "fee": 3.0f64, "ts": Timestamp { time: 5, increment: 1 }, "bin": Binary { subtype: BinarySubtype::Generic, bytes: b"hi".to_vec() }, "re": Regex { pattern: "^a".into(), options: "i".into() }, "long": l2, "name": "one" }).await?;
            coll.insert_one(doc! { "_id": { "a": 1, "b": "x" }, "name": "two" }).await?;
            Ok(())
        })))
        .unwrap();
        let shell = |conn: &crate::db::Conn, q: &str| futures::executor::block_on(crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, q.into()))).unwrap();
        let count = |conn: &crate::db::Conn, filter: &str| shell(conn, &format!("db.safe_docs.countDocuments({filter})"))[0].rows[0][0].clone().unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "safe_docs".into()] }, false, window, cx));
        let tab = db_tab(&ws, cx).expect("a data tab");
        wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 2));

        // Edited as JSON: the document as it is (types, the whole long string); saved, nothing else changes.
        click_on(cx, "db-mode-json");
        let card = cx.debug_bounds("db-card-0").unwrap();
        cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-doc-edit-0");
        wait_for(cx, "the JSON", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_some());
        let (json, _) = tab.read_with(cx, |t, _| t.json_editor(0)).unwrap();
        let text = json.read_with(cx, |e, _| e.text());
        assert!(text.contains("\"fee\": 3.0") && text.contains("$timestamp") && text.contains(&long), "exact: {}", &text[..300.min(text.len())]);
        json.update(cx, |e, cx| e.set_text(&text.replace("\"one\"", "\"uno\""), cx));
        cx.run_until_parked();
        click_on(cx, "db-json-update-0");
        wait_for(cx, "saved", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_none());
        assert_eq!(count(&conn, "{name: 'uno', fee: {$type: 'double'}, ts: {$type: 'timestamp'}, bin: {$type: 'binData'}, re: {$type: 'regex'}}"), "1", "types kept");
        let (c3, l3) = (conn.clone(), long.clone());
        let kept = futures::executor::block_on(crate::db::engine::run(crate::db::engine::mongo(c3, move |cl| async move {
            Ok(cl.database("oskl_test").collection::<mongodb::bson::Document>("safe_docs").find_one(doc! { "_id": 1 }).await?.unwrap().get_str("long")? == l3)
        })))
        .unwrap();
        assert!(kept, "the long string saved whole");

        // Opened as JSON and left untouched: switching view isn't a change.
        let card = cx.debug_bounds("db-card-0").unwrap();
        cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-doc-edit-0");
        wait_for(cx, "the JSON", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_some());
        click_on(cx, "db-mode-list");
        assert!(!tab.read_with(cx, |t, _| t.card_modified(0)), "nothing changed");

        // An _id that's an object: edited like any other.
        let row = (0..2).find(|r| tab.read_with(cx, |t, _| t.doc_text(*r, crate::db::TextStyle::Shell)).is_some_and(|t| t.contains("two"))).unwrap();
        let sel: &'static str = Box::leak(format!("db-value-{row}-2").into_boxed_str());
        let at = cx.debug_bounds(sel).unwrap().center();
        for n in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
            cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        }
        cx.run_until_parked();
        let ed = tab.read_with(cx, |t, _| t.editor_in_card()).expect("editing a document with an object _id");
        ed.update(cx, |e, cx| e.set_text("deux", cx));
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();

        // Unsaved, then a sort asked for: asked first; kept, nothing is read again.
        click_on(cx, "db-mode-table");
        click_on(cx, "db-col-0");
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asked before losing the change");
        click_on(cx, "dialog-button-Keep editing");
        assert!(tab.read_with(cx, |t, _| t.card_modified(row)), "the change is still there");
        assert!(tab.read_with(cx, |t, _| t.data_summary()).is_some());
        let upd: &'static str = Box::leak(format!("db-doc-update-{row}").into_boxed_str());
        click_on(cx, upd);
        wait_for(cx, "saved", |cx| !tab.read_with(cx, |t, _| t.card_modified(row)));
        assert_eq!(count(&conn, "{_id: {a: 1, b: 'x'}, name: 'deux'}"), "1");

        // A header sort shows in the bar's Sort.
        click_on(cx, "db-col-0");
        wait_for(cx, "sorted", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
        assert_eq!(tab.read_with(cx, |t, cx| t.bar_sort(cx)), "{ _id: 1 }");

        // Delete: the document clicked, even if the rows are read again meanwhile.
        click_on(cx, "db-mode-json");
        let card = cx.debug_bounds("db-card-0").unwrap();
        let first = tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Shell)).unwrap();
        cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-doc-delete-0");
        tab.update(cx, |t, cx| t.sort_for_test("_id", true, cx));
        wait_for(cx, "re-sorted", |cx| tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Shell)).is_some_and(|t| t != first));
        click_on(cx, "dialog-button-Delete");
        wait_for(cx, "deleted", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 1));
        let left = tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Shell)).unwrap();
        assert_ne!(left, first, "the one clicked was deleted");

        // The Shell asks before deleting.
        click_on(cx, "db-tab-query");
        let (_, shell_ed) = tab.read_with(cx, |t, _| t.editors());
        shell_ed.update(cx, |e, cx| e.set_text("db.safe_docs.deleteMany({})", cx));
        tab.update(cx, |t, cx| t.run_shell_for_test(cx));
        cx.run_until_parked();
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asked first");
        click_on(cx, "dialog-button-Cancel");
        assert_eq!(count(&conn, "{}"), "1", "nothing deleted");
    }

    /// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
    #[gpui::test]
    fn mongodb_table_cells_and_json_cards_are_edited(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (ws, cx) = setup(cx);
        let id = live_mongo_docs("edit_more", 1, cx);
        let conn = crate::db::load().into_iter().find(|c| c.id == id).unwrap();
        let shell = |conn: &crate::db::Conn, q: &str| {
            let q = crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, q.into()));
            futures::executor::block_on(q).unwrap()
        };
        let first = |conn: &crate::db::Conn| shell(conn, "db.edit_more.findOne({})")[0].trees.clone().unwrap()[0].text(crate::db::TextStyle::Shell);
        ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "edit_more".into()] }, false, window, cx));
        let tab = db_tab(&ws, cx).expect("a data tab");
        wait_for(cx, "the document", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());

        // Table: a cell double-clicked, given a number of type Int32.
        click_on(cx, "db-mode-table");
        let head = cx.debug_bounds("db-col-2").unwrap();
        let at = gpui::point(head.left() + gpui::px(20.), head.bottom() + gpui::px(13.));
        for n in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
            cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        }
        cx.run_until_parked();
        assert!(cx.debug_bounds("db-cell-editor").is_some(), "an edit box over the cell");
        click_on(cx, "db-type-button");
        assert!(cx.debug_bounds("db-type-LegacyPythonUUID").is_some() || cx.debug_bounds("db-type-Array").is_some(), "the types listed");
        click_on(cx, "db-type-Int32");
        let ed = tab.read_with(cx, |t, _| t.editor_in_card()).unwrap();
        ed.update(cx, |e, cx| e.set_text("77", cx));
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        click_on(cx, "db-doc-update-0");
        wait_for(cx, "saved", |cx| cx.debug_bounds("db-doc-bar-0").is_none());
        assert!(first(&conn).contains("name: 77,"), "{}", first(&conn));

        // JSON: the pencil makes the card text; not a document yet: said, not saved.
        click_on(cx, "db-mode-json");
        wait_for(cx, "the card", |cx| cx.debug_bounds("db-card-0").is_some());
        let card = cx.debug_bounds("db-card-0").unwrap();
        cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-doc-edit-0");
        wait_for(cx, "the JSON", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_some());
        let (json, _) = tab.read_with(cx, |t, _| t.json_editor(0)).expect("the JSON editor");
        let text = json.read_with(cx, |e, _| e.text());
        assert!(text.contains("\"$oid\""), "{text}");
        json.update(cx, |e, cx| e.set_text("{\"name\": ", cx));
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.json_editor(0)).unwrap().1.is_some(), "invalid, said why");
        click_on(cx, "db-json-update-0");
        assert!(first(&conn).contains("name: 77"), "nothing saved while invalid");
        json.update(cx, |e, cx| e.set_text(&text.replace("\"name\": 77", "\"name\": \"Zed\""), cx));
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.json_editor(0)).unwrap().1.is_none());
        click_on(cx, "db-json-update-0");
        wait_for(cx, "saved", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_none());
        assert!(first(&conn).contains("name: 'Zed'"), "{}", first(&conn));

        // Typed as JSON, then the view switched: the change stays, in every view, until saved.
        wait_for(cx, "the card", |cx| cx.debug_bounds("db-card-0").is_some());
        let card = cx.debug_bounds("db-card-0").unwrap();
        cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-doc-edit-0");
        wait_for(cx, "the JSON", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_some());
        let (json, _) = tab.read_with(cx, |t, _| t.json_editor(0)).unwrap();
        let text = json.read_with(cx, |e, _| e.text());
        json.update(cx, |e, cx| e.set_text(&text.replace("\"Zed\"", "\"Kept\""), cx));
        cx.run_until_parked();
        click_on(cx, "db-mode-list");
        assert!(tab.read_with(cx, |t, _| t.json_editor(0)).is_none(), "now a change of the document");
        assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "Cancel and Update in List");
        click_on(cx, "db-mode-table");
        assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "and in Table");
        click_on(cx, "db-doc-update-0");
        wait_for(cx, "saved", |cx| cx.debug_bounds("db-doc-bar-0").is_none());
        assert!(first(&conn).contains("name: 'Kept'"), "{}", first(&conn));

        // A key being typed: Cancel and Update show at once.
        click_on(cx, "db-mode-list");
        wait_for(cx, "the card", |cx| cx.debug_bounds("db-key-0-3").is_some());
        let key = cx.debug_bounds("db-key-0-3").unwrap().center();
        for n in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent { position: key, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
            cx.simulate_event(gpui::MouseUpEvent { position: key, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        }
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, _| t.editor_in_card()).unwrap().read_with(cx, |e, _| e.text()), "name", "the whole name, as it is");
        assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "the bar while typing");
        click_on(cx, "db-doc-cancel-0");

        // Table: sorting keeps the columns in view; the wheel up and down doesn't move them.
        click_on(cx, "db-mode-table");
        cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(700.)));
        cx.run_until_parked();
        tab.update(cx, |t, _| t.set_table_scroll_x(60.));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let x = tab.read_with(cx, |t, _| t.table_scroll_x());
        assert!(x > 0., "the table scrolls sideways in a narrow window");
        // A second document whose fields come in another order: sorting changes the columns' order.
        shell(&conn, "db.edit_more.insertOne({zzz: 1, n: -5, name: 'first'})");
        tab.update(cx, |t, cx| t.reload(cx));
        wait_for(cx, "two", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 2));
        tab.update(cx, |t, _| t.set_table_scroll_x(60.));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let x = tab.read_with(cx, |t, _| t.table_scroll_x());
        click_on(cx, "db-col-1");
        wait_for(cx, "sorted", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
        assert_eq!(tab.read_with(cx, |t, _| t.table_scroll_x()), x, "still where it was");
        let (cols, _, _) = tab.read_with(cx, |t, _| t.data_summary()).unwrap();
        assert_eq!(&cols[..3], ["_id", "n", "name"], "the columns kept their order: {cols:?}");
        let grid = cx.debug_bounds("db-grid").unwrap();
        cx.simulate_event(gpui::ScrollEvent { position: grid.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-120.))), ..Default::default() });
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, _| t.table_scroll_x()), x, "not sideways");
        shell(&conn, "db.edit_more.deleteOne({zzz: 1})");
        tab.update(cx, |t, cx| t.reload(cx));
        wait_for(cx, "one again", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 1));
        // A row opened while scrolled sideways: its fields are where the table is in view, not off to the left.
        tab.update(cx, |t, _| t.set_table_scroll_x(80.));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let grid = cx.debug_bounds("db-grid").unwrap();
        let col = (1..8).find_map(|i| cx.debug_bounds(Box::leak(format!("db-col-{i}").into_boxed_str())).filter(|b| b.left() > grid.left() + gpui::px(50.))).unwrap();
        let first_row = gpui::point(col.left() + gpui::px(10.), col.bottom() + gpui::px(13.));
        cx.simulate_click(first_row, gpui::Modifiers::none());
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let fields = cx.debug_bounds("db-fields").expect("the row opened");
        assert!((fields.left() - grid.left()).abs() < gpui::px(2.), "fields at the visible left edge: {fields:?} in {grid:?}");
        click_on(cx, "db-fields-close-0");
        assert!(cx.debug_bounds("db-fields").is_none(), "Collapse closed it");
        cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
        cx.run_until_parked();
        click_on(cx, "db-mode-json");

        // Clone, then delete (asked first).
        wait_for(cx, "the card again", |cx| cx.debug_bounds("db-card-0").is_some());
        let card = cx.debug_bounds("db-card-0").unwrap();
        cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-doc-clone-0");
        wait_for(cx, "two documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 2));
        let card = cx.debug_bounds("db-card-0").unwrap();
        cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-doc-delete-0");
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asked first");
        click_on(cx, "dialog-button-Delete");
        wait_for(cx, "one left", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 1));
    }

    /// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
    #[gpui::test]
    fn document_text_is_selected_by_dragging_and_copied(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (ws, cx) = setup(cx);
        let id = live_mongo_docs("select_docs", 3, cx);
        ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "select_docs".into()] }, false, window, cx));
        let tab = db_tab(&ws, cx).expect("a data tab");
        wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
        for (mode, want) in [("db-mode-table", ""), ("db-mode-list", "name: 'person 0'"), ("db-mode-json", "\"name\": \"person 0\"")] {
            click_on(cx, mode);
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
            let (from, to) = if mode == "db-mode-table" {
                let a = cx.debug_bounds("db-col-0").unwrap();
                (gpui::point(a.left() + gpui::px(12.), a.bottom() + gpui::px(13.)), gpui::point(a.left() + gpui::px(400.), a.bottom() + gpui::px(13.)))
            } else {
                let card = cx.debug_bounds("db-card-0").unwrap();
                (gpui::point(card.left() + gpui::px(32.), card.top() + gpui::px(20.)), gpui::point(card.left() + gpui::px(300.), card.top() + gpui::px(20. + 21. * 3.)))
            };
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            cx.simulate_mouse_move(from, None, gpui::Modifiers::none());
            cx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
            cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
            cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
            cx.run_until_parked();
            tab.update_in(cx, |t, window, cx| window.focus(&gpui::Focusable::focus_handle(t, cx), cx));
            crate::keybindings::press(cx, "cmd-c");
            let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
            assert_ne!(copied, "before", "{mode}: dragging selected something");
            assert!(copied.lines().count() > 1 || mode == "db-mode-table", "{mode}: over several lines: {copied:?}");
            assert!(want.is_empty() || copied.contains(want), "{mode}: {copied:?}");
        }
    }

    /// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
    #[gpui::test]
    fn a_mongodb_collection_has_compass_tabs(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        use crate::db_view::CTab;
        let (ws, cx) = setup(cx);
        let id = live_mongo_docs("compass_ui", 40, cx);
        ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "compass_ui".into()] }, false, window, cx));
        let tab = db_tab(&ws, cx).expect("a data tab");
        wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
        for t in ["db-tab-data", "db-tab-aggregations", "db-tab-schema", "db-tab-indexes", "db-tab-validation", "db-tab-query", "db-filter", "db-find", "db-explain", "db-reset", "db-options", "db-history-button", "db-range"] {
            assert!(cx.debug_bounds(t).is_some(), "{t} on screen");
        }
        assert!(cx.debug_bounds("db-range").is_some());

        // Find with a filter and the options: skip and limit.
        tab.update(cx, |t, cx| t.type_in_bar("filter", "{n: {$gte: 10}}", cx));
        click_on(cx, "db-find");
        wait_for(cx, "the filtered documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.2 == Some(30)));
        click_on(cx, "db-options");
        assert!(cx.debug_bounds("db-options-panel").is_some(), "Project, Sort, Collation, Index Hint, Max Time, Skip, Limit");
        tab.update(cx, |t, cx| {
            t.type_in_bar("sort", "{n: -1}", cx);
            t.type_in_bar("skip", "1", cx);
            t.type_in_bar("limit", "3", cx);
            t.type_in_bar("project", "{n: 1, _id: 0}", cx);
        });
        click_on(cx, "db-find");
        wait_for(cx, "skip and limit", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.2 == Some(3)));
        let (cols, rows, _) = tab.read_with(cx, |t, _| t.data_summary()).unwrap();
        assert_eq!((cols, rows), (vec!["n".to_string()], 3), "projected");
        // A typo says where, and runs nothing.
        tab.update(cx, |t, cx| t.type_in_bar("filter", "{n: }", cx));
        click_on(cx, "db-find");
        assert!(tab.read_with(cx, |t, _| t.compass_state().0).is_some_and(|e| e.starts_with("Filter")), "the error names the field");
        assert!(cx.debug_bounds("db-bar-error").is_some());
        // Explain.
        tab.update(cx, |t, cx| t.type_in_bar("filter", "{n: 5}", cx));
        click_on(cx, "db-explain");
        wait_for(cx, "the plan", |cx| tab.read_with(cx, |t, _| t.compass_state().4.is_some()));
        assert!(cx.debug_bounds("db-explain-panel").is_some() && cx.debug_bounds("db-explain-verdict").is_some());
        click_on(cx, "db-explain-close");
        // History: the queries found.
        click_on(cx, "db-history-button");
        assert!(cx.debug_bounds("db-recent-0").is_some(), "recent queries");
        click_on(cx, "db-recent-0");
        // Reset: every document again.
        click_on(cx, "db-reset");
        wait_for(cx, "all of them", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.2 == Some(40)));

        // The bar colors, closes brackets and suggests field names (Enter takes one).
        let (filter, shell) = tab.read_with(cx, |t, _| t.editors());
        filter.update(cx, |e, cx| e.set_text("", cx));
        tab.update_in(cx, |_, window, cx| window.focus(&filter.read(cx).focus_target(cx), cx));
        cx.simulate_input("{");
        assert_eq!(filter.read_with(cx, |e, _| e.text()), "{}", "closed");
        cx.simulate_input(" na");
        assert_eq!(filter.read_with(cx, |e, _| e.completion_labels()).first().map(String::as_str), Some("name"));
        crate::keybindings::press(cx, "tab");
        assert_eq!(filter.read_with(cx, |e, _| e.text()), "{ name}", "Tab takes the suggestion");
        filter.update(cx, |e, cx| e.set_text("", cx));
        // The shell suggests the database's collections after db.
        click_on(cx, "db-tab-query");
        shell.update(cx, |e, cx| e.set_text("", cx));
        tab.update_in(cx, |_, window, cx| window.focus(&shell.read(cx).focus_target(cx), cx));
        cx.simulate_input("db.compass_u");
        assert_eq!(shell.read_with(cx, |e, _| e.completion_labels()).first().map(String::as_str), Some("compass_ui"));
        crate::keybindings::press(cx, "enter");
        cx.simulate_input(".fin");
        crate::keybindings::press(cx, "enter");
        assert_eq!(shell.read_with(cx, |e, _| e.text()), "db.compass_ui.find({})");
        click_on(cx, "db-tab-data");

        // Aggregations.
        click_on(cx, "db-tab-aggregations");
        assert_eq!(tab.read_with(cx, |t, _| t.compass_tab()), Some(CTab::Aggregations));
        tab.update(cx, |t, cx| t.type_in_bar("pipeline", "[{$group: {_id: null, total: {$sum: '$n'}}}]", cx));
        click_on(cx, "db-agg-run");
        wait_for(cx, "the pipeline's result", |cx| tab.read_with(cx, |t, _| t.compass_state().3) == Some(1));

        // Schema.
        click_on(cx, "db-tab-schema");
        wait_for(cx, "the schema", |cx| tab.read_with(cx, |t, _| t.compass_state().2.is_some()));
        assert_eq!(tab.read_with(cx, |t, _| t.compass_state().2), Some(Ok(8)), "_id addr addr.city addr.zip n name note tags");
        assert!(cx.debug_bounds("db-schema-field-0").is_some());

        // Indexes: create one, drop it.
        click_on(cx, "db-tab-indexes");
        wait_for(cx, "the indexes", |cx| tab.read_with(cx, |t, _| t.compass_state().1.is_some()));
        click_on(cx, "db-index-new");
        tab.update(cx, |t, cx| t.type_in_bar("indexKeys", "{name: 1}", cx));
        click_on(cx, "db-index-create");
        wait_for(cx, "the new index", |cx| tab.read_with(cx, |t, _| t.compass_state().1).is_some_and(|r| r.is_ok_and(|l| l.contains(&"name_1".to_string()))));
        let row = cx.debug_bounds("db-index-1").unwrap();
        cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
        click_on(cx, "db-index-drop-1");
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asks before dropping");
        click_on(cx, "dialog-button-Drop Index");
        wait_for(cx, "the index gone", |cx| tab.read_with(cx, |t, _| t.compass_state().1).is_some_and(|r| r.is_ok_and(|l| l == ["_id_"])));

        // Validation.
        click_on(cx, "db-tab-validation");
        click_on(cx, "db-val-warn");
        click_on(cx, "db-val-update");
        wait_for(cx, "the rules saved", |cx| cx.debug_bounds("db-val-status").is_some() && tab.read_with(cx, |t, _| t.compass_tab()) == Some(CTab::Validation));
    }

    /// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
    #[gpui::test]
    fn a_mongodb_database_lists_its_collections(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (ws, cx) = setup(cx);
        let id = live_mongo_docs("overview_big", 30, cx);
        live_mongo_docs("overview_small", 2, cx);
        ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Database { conn: id.clone(), db: "oskl_test".into() }, false, window, cx));
        let tab = db_tab(&ws, cx).expect("a database tab");
        assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "oskl_test");
        wait_for(cx, "the collections", |cx| tab.read_with(cx, |t, _| t.overview_names()).is_some());
        let names = tab.read_with(cx, |t, _| t.overview_names()).unwrap().unwrap();
        assert!(names.contains(&"overview_big".to_string()) && names.contains(&"overview_small".to_string()), "{names:?}");
        // A narrow window: names stay on one line (rows keep their height), the table scrolls sideways.
        cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(700.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("db-overview-x").is_some());
        // The buttons go under the name rather than over it.
        let (title, buttons) = (cx.debug_bounds("db-overview-title").unwrap(), cx.debug_bounds("db-overview-buttons").unwrap());
        assert!(!title.intersects(&buttons), "{title:?} {buttons:?}");
        let h = cx.debug_bounds("db-coll-0").unwrap().size.height;
        assert!(h < gpui::px(42.), "one line: {h:?}");
        cx.simulate_resize(gpui::size(gpui::px(1800.), gpui::px(900.)));
        cx.run_until_parked();
        wait_for(cx, "the sizes", |cx| tab.read_with(cx, |t, _| t.overview_sized(&["overview_big", "overview_small"])));
        // Sorted by documents, most first.
        click_on(cx, "db-sort-docs");
        let names = tab.read_with(cx, |t, _| t.overview_names()).unwrap().unwrap();
        let (big, small) = (names.iter().position(|n| n == "overview_big").unwrap(), names.iter().position(|n| n == "overview_small").unwrap());
        assert!(big < small, "{names:?}");
        // Create one.
        click_on(cx, "db-coll-new");
        tab.update(cx, |t, cx| t.type_collection_name("overview_new", cx));
        click_on(cx, "db-coll-create");
        wait_for(cx, "the new collection", |cx| tab.read_with(cx, |t, _| t.overview_names()).is_some_and(|r| r.is_ok_and(|l| l.contains(&"overview_new".to_string()))));
        // Drop it (asked first).
        let row = tab.read_with(cx, |t, _| t.overview_names()).unwrap().unwrap().iter().position(|n| n == "overview_new").unwrap();
        let sel: &'static str = Box::leak(format!("db-coll-{row}").into_boxed_str());
        let drop: &'static str = Box::leak(format!("db-coll-drop-{row}").into_boxed_str());
        let at = cx.debug_bounds(sel).unwrap().center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        click_on(cx, drop);
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asks first");
        click_on(cx, "dialog-button-Drop Collection");
        wait_for(cx, "it gone", |cx| tab.read_with(cx, |t, _| t.overview_names()).is_some_and(|r| r.is_ok_and(|l| !l.contains(&"overview_new".to_string()))));
        // A collection clicked opens it.
        let row = tab.read_with(cx, |t, _| t.overview_names()).unwrap().unwrap().iter().position(|n| n == "overview_small").unwrap();
        let sel: &'static str = Box::leak(format!("db-coll-{row}").into_boxed_str());
        click_on(cx, sel);
        let data = db_tab(&ws, cx).expect("the collection's tab");
        assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "MongoDB: overview_small");
        wait_for(cx, "its documents", |cx| data.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 2));
    }

    /// The test MongoDB, connected: a collection of `n` documents in oskl_test. Its connection id.
    fn live_mongo_docs(coll: &str, n: usize, _cx: &mut VisualTestContext) -> String {
        let mut c = crate::db::Conn::new(crate::db::Kind::MongoDb);
        c.name = "Mongo".into();
        c.port = 57017;
        c.user = "root".into();
        crate::db::save(&c, Some("mongopw")).unwrap();
        crate::db::engine::open(&c.id);
        let docs: Vec<String> = (0..n).map(|i| format!("{{n: {i}, name: 'person {i}', tags: ['a', 'b'], addr: {{city: 'Oslo', zip: '{:04}'}}, note: 'a fairly long note that runs on past the edge of the card for document {i}'}}", i * 7)).collect();
        let seed = crate::db::engine::run(crate::db::engine::query(
            c.clone(),
            crate::db::Scope { database: Some("oskl_test".into()), collection: None },
            if n == 0 { format!("db.{coll}.drop()") } else { format!("db.{coll}.drop()\ndb.{coll}.insertMany([{}])", docs.join(", ")) },
        ));
        futures::executor::block_on(seed).unwrap();
        c.id
    }

    fn db_tab(ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) -> Option<gpui::Entity<crate::db_view::DbView>> {
        ws.read_with(cx, |ws, _| ws.active.and_then(|a| match &ws.tabs[a].kind {
            TabKind::Db(v) => Some(v.clone()),
            _ => None,
        }))
    }

    fn click_on(cx: &mut VisualTestContext, sel: &'static str) {
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    }

    /// Waits (for real: the database thread is real) until `done`.
    fn wait_for(cx: &mut VisualTestContext, what: &str, done: impl Fn(&mut VisualTestContext) -> bool) {
        for _ in 0..400 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("timed out waiting for {what}");
    }

    #[gpui::test]
    fn database_connections_are_made_saved_and_deleted(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Databases, window, cx));
        cx.run_until_parked();
        click_on(cx, "db-empty-new");
        let form = db_tab(&ws, cx).expect("the connect form opens as a tab");
        assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "Connect");
        assert_eq!(form.read_with(cx, |f, cx| (f.form_text("port", cx), f.form_text("user", cx))), ("5432".into(), "postgres".into()));
        click_on(cx, "db-type-redis");
        assert_eq!(
            form.read_with(cx, |f, cx| (f.form_text("port", cx), f.form_text("user", cx), f.form_text("database", cx))),
            ("6379".into(), String::new(), "0".into()),
            "defaults follow the type"
        );
        form.update(cx, |f, cx| {
            f.fill("name", "Cache", cx);
            f.fill("password", "pw", cx);
            f.fill("port", "notaport", cx);
        });
        click_on(cx, "db-save");
        assert!(form.read_with(cx, |f, _| f.form_status()).is_some_and(|s| s.is_err()), "a bad port is said, not saved");
        assert!(crate::db::load().is_empty());
        form.update(cx, |f, cx| f.fill("port", "6390", cx));
        click_on(cx, "db-scope-workspace");
        click_on(cx, "db-save");
        let saved = crate::db::load();
        assert_eq!(saved.len(), 1);
        let c = &saved[0];
        assert_eq!((c.name.as_str(), c.kind, c.port, c.project.as_deref()), ("Cache", crate::db::Kind::Redis, 6390, Some(root.as_path())));
        assert_eq!(crate::db::secret(&c.id), "pw", "the password goes to the Keychain");
        assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "Edit: Cache");
        assert!(cx.debug_bounds("db-conn-Cache").is_some(), "shown in the panel");
        click_on(cx, "db-connect");
        assert!(db_tab(&ws, cx).is_none(), "Connect closes the form");
        // Nothing runs on that port: the popup says so.
        wait_for(cx, "the failure popup", |cx| ws.read_with(cx, |ws, _| ws.ask.is_some()));
        click_on(cx, "dialog-button-Close");
        // Deleting asks first.
        let row = cx.debug_bounds("db-conn-Cache").unwrap();
        cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
        cx.run_until_parked();
        click_on(cx, "db-delete-0");
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()));
        click_on(cx, "dialog-button-Delete");
        assert!(crate::db::load().is_empty(), "deleted");
        assert_eq!(crate::db::secret(&c.id), "", "with its password");
    }

    fn api_tab(ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) -> Option<gpui::Entity<crate::api_view::ApiView>> {
        ws.read_with(cx, |ws, _| ws.active.and_then(|a| match &ws.tabs[a].kind {
            TabKind::Api(v) => Some(v.clone()),
            _ => None,
        }))
    }

    #[gpui::test]
    fn api_requests_are_sent_saved_and_use_environments(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let port = crate::api::send::tests::server();
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
        cx.run_until_parked();
        click_on(cx, "api-empty-new");
        let tab = api_tab(&ws, cx).expect("a request tab opens");
        // The URL and the Params table follow each other.
        tab.update(cx, |t, cx| t.set_url(&format!("http://127.0.0.1:{port}/echo/:id?a=1&b=two"), cx));
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, cx| t.params(cx)), (vec![("a".into(), "1".into()), ("b".into(), "two".into())], vec!["id".to_string()]));
        tab.update(cx, |t, cx| t.set_param(1, "three", cx));
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, cx| t.url_text(cx)), format!("http://127.0.0.1:{port}/echo/:id?a=1&b=three"));
        tab.update(cx, |t, cx| {
            t.set_url(&format!("http://127.0.0.1:{port}/echo?a=1"), cx);
            t.add_test("status", "equal", "200", cx);
            t.set_name("Echo", cx);
        });
        cx.run_until_parked();
        click_on(cx, "api-send");
        wait_for(cx, "the response", |cx| tab.read_with(cx, |t, cx| t.response(cx).is_some() || t.error().is_some()));
        let (status, body, passed) = tab.read_with(cx, |t, cx| t.response(cx)).unwrap_or_else(|| panic!("{:?}", tab.read_with(cx, |t, _| t.error())));
        assert_eq!((status, passed), (200, 1));
        assert!(body.contains("\"path\": \"/echo?a=1\""), "JSON shown indented: {body}");
        assert_eq!(crate::api::history().len(), 1, "kept in history");
        // Saving with no collection yet makes one.
        click_on(cx, "api-save");
        let colls = crate::api::collections(&[]);
        let saved: Vec<_> = ws.read_with(cx, |ws, cx| crate::api::collections(&ws.api_roots(cx)));
        assert!(colls.is_empty(), "a workspace collection, not a global one");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].root.requests[0].name, "Echo");
        click_on(cx, "api-coll-My Requests");
        assert!(cx.debug_bounds("api-req-Echo").is_some(), "shown in the panel");
        // An environment's variable fills {{base}}.
        let env = crate::api::Environment { id: crate::api::new_id(), name: "Local".into(), vars: vec![crate::api::Row::new("base", &format!("http://127.0.0.1:{port}"))], ..Default::default() };
        crate::api::save_environment(&env).unwrap();
        let project = ws.read_with(cx, |ws, cx| ws.api_roots(cx).first().cloned());
        crate::api::set_active_env(project.as_deref(), Some(&env.id));
        tab.update(cx, |t, cx| t.set_url("{{base}}/echo?from=env", cx));
        cx.run_until_parked();
        click_on(cx, "api-send");
        wait_for(cx, "the second response", |cx| tab.read_with(cx, |t, cx| t.response(cx).is_some_and(|r| r.1.contains("from=env"))));
        // Its own history: the clock lists its sends; one opens as it was, read-only.
        cx.run_until_parked();
        click_on(cx, "api-history");
        assert!(cx.debug_bounds("menu-item-1").is_some() && cx.debug_bounds("menu-item-2").is_none(), "this request's two sends");
        click_on(cx, "menu-item-0");
        cx.run_until_parked();
        let visit = api_tab(&ws, cx).expect("the send opens");
        assert_ne!(visit.entity_id(), tab.entity_id(), "in a tab of its own");
        let (title, _, dirty) = visit.read_with(cx, |t, cx| t.title(cx));
        assert!(title.starts_with("Echo · Today ") && !dirty, "{title}");
        assert!(visit.read_with(cx, |t, cx| t.response(cx)).is_some_and(|r| r.0 == 200 && r.1.contains("from=env")), "the answer as it came");
        let used = visit.read_with(cx, |t, _| t.visit_vars());
        assert_eq!(used, [("base".to_string(), format!("http://127.0.0.1:{port}"), "Local".to_string())], "the variables it used");
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        assert!(cx.debug_bounds("api-visit-open").is_some(), "it opens the saved request");
    }

    #[gpui::test]
    fn the_request_and_response_sides_resize_by_dragging(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
        cx.run_until_parked();
        click_on(cx, "api-empty-new");
        let tab = api_tab(&ws, cx).expect("a request tab");
        assert_eq!(tab.read_with(cx, |t, _| t.split()), 0.5, "halves to start");
        let d = cx.debug_bounds("api-split").expect("a divider");
        let to = d.center() + gpui::point(gpui::px(-150.), gpui::px(0.));
        cx.simulate_event(gpui::MouseDownEvent { button: gpui::MouseButton::Left, position: d.center(), modifiers: gpui::Modifiers::none(), click_count: 1, first_mouse: false });
        cx.simulate_event(gpui::MouseMoveEvent { position: to, pressed_button: Some(gpui::MouseButton::Left), modifiers: gpui::Modifiers::none() });
        cx.simulate_event(gpui::MouseUpEvent { button: gpui::MouseButton::Left, position: to, modifiers: gpui::Modifiers::none(), click_count: 1 });
        cx.run_until_parked();
        let f = tab.read_with(cx, |t, _| t.split());
        assert!(f < 0.45 && f > 0.15, "dragged left: a bigger response ({f})");
        // A new request tab starts where the last drag left it.
        click_on(cx, "api-new");
        let tab2 = api_tab(&ws, cx).unwrap();
        assert!(tab2.entity_id() != tab.entity_id() && (tab2.read_with(cx, |t, _| t.split()) - f).abs() < 0.001);
    }

    #[gpui::test]
    fn saving_a_new_request_asks_where_in_a_searchable_list(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let roots = ws.read_with(cx, |ws, cx| ws.api_roots(cx));
        // Plenty of collections; one has an "Orders" folder.
        let mut target = None;
        for i in 0..30 {
            let mut c = crate::api::Collection::new(&format!("Service {i:02}"), roots.first().cloned());
            if i == 17 {
                let f = crate::api::Folder { name: "Orders".into(), auth: crate::api::Auth::Inherit, ..Default::default() };
                target = Some((c.id.clone(), f.id.clone()));
                c.root.folders.push(f);
            }
            crate::api::save_collection(&c).unwrap();
        }
        let (cid, fid) = target.unwrap();
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
        cx.run_until_parked();
        click_on(cx, "api-new");
        let tab = api_tab(&ws, cx).unwrap();
        click_on(cx, "api-save");
        let dialog = cx.debug_bounds("api-save-dialog").expect("a dialog asks where");
        let side = cx.debug_bounds("api-new").unwrap();
        let send = cx.debug_bounds("api-send").unwrap();
        assert!(dialog.left() > side.right() && dialog.top() > send.top(), "centered over the tab, not the side panel or its corner");
        click_on(cx, "api-save-in");
        tab.update(cx, |t, cx| t.save_dialog_search("service 17 / ord", cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("api-save-place-1").is_none(), "the search leaves one match");
        click_on(cx, "api-save-place-0");
        click_on(cx, "api-save-ok");
        cx.run_until_parked();
        assert!(!tab.read_with(cx, |t, _| t.save_dialog_open()), "closed");
        assert!(!tab.read_with(cx, |t, _| t.is_dirty()), "saved: no unsaved dot");
        assert_eq!(tab.read_with(cx, |t, _| t.saved_in()), Some((Some(cid), Some(fid))), "saved in that folder");
    }

    #[gpui::test]
    fn new_collections_are_named_in_the_tree_and_renamed_there(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let roots = ws.read_with(cx, |ws, cx| ws.api_roots(cx));
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
        cx.run_until_parked();
        click_on(cx, "api-new-coll");
        // The name box has the cursor: typing names it, Enter keeps it.
        cx.simulate_input("Payments");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        let names = |roots: &[std::path::PathBuf]| crate::api::collections(roots).iter().map(|c| c.name().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&roots), ["Payments"]);
        // Esc on a new one makes nothing.
        click_on(cx, "api-new-coll");
        cx.simulate_input("Nope");
        crate::keybindings::press(cx, "escape");
        cx.run_until_parked();
        assert_eq!(names(&roots), ["Payments"]);
        // Rename, from the collection's menu.
        let row = cx.debug_bounds("api-coll-Payments").expect("shown");
        cx.simulate_event(gpui::MouseDownEvent { button: gpui::MouseButton::Right, position: row.center(), modifiers: gpui::Modifiers::none(), click_count: 1, first_mouse: false });
        cx.simulate_event(gpui::MouseUpEvent { button: gpui::MouseButton::Right, position: row.center(), modifiers: gpui::Modifiers::none(), click_count: 1 });
        cx.run_until_parked();
        assert!(cx.debug_bounds("menu-Rename").is_some(), "Rename in the menu");
        click_on(cx, "menu-Rename");
        cx.simulate_input("Billing");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert_eq!(names(&roots), ["Billing"], "typing replaces the selected old name");
    }

    #[gpui::test]
    fn files_dropped_from_finder_open_where_dropped(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        // A file outside the workspace.
        let outside = std::env::temp_dir().join(format!("oskl-drop-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("notes.txt"), "hello").unwrap();
        std::fs::write(outside.join("todo.txt"), "later").unwrap();
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        ws.update_in(cx, |ws, window, cx| ws.drop_paths(vec![outside.join("notes.txt")], pane, super::DropZone::Center, window, cx));
        cx.run_until_parked();
        let open = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.tabs.iter().filter_map(|t| match &t.kind {
            TabKind::Editor(e) => e.read(cx).path.clone(),
            _ => None,
        }).collect::<Vec<_>>());
        assert_eq!(open(cx), [outside.join("notes.txt")], "opened, though it's not in the workspace");
        // Dropped on a pane's right half: a new pane beside it.
        ws.update_in(cx, |ws, window, cx| ws.drop_paths(vec![outside.join("todo.txt")], pane, super::DropZone::Right, window, cx));
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2, "split");
        assert_ne!(ws.read_with(cx, |ws, _| ws.focused_pane), pane, "in the new pane");
        std::fs::remove_dir_all(outside).ok();
    }

    #[gpui::test]
    fn a_new_collection_made_while_saving_is_named_there(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let roots = ws.read_with(cx, |ws, cx| ws.api_roots(cx));
        crate::api::save_collection(&crate::api::Collection::new("Existing", roots.first().cloned())).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
        cx.run_until_parked();
        click_on(cx, "api-new");
        let tab = api_tab(&ws, cx).unwrap();
        click_on(cx, "api-save");
        click_on(cx, "api-save-in");
        click_on(cx, "api-save-new-coll");
        // The cursor is in the name box: typing names it, Enter makes it.
        cx.simulate_input("Payments");
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        click_on(cx, "api-save-ok");
        let colls = crate::api::collections(&roots);
        let made = colls.iter().find(|c| c.name() == "Payments").expect("made with the typed name");
        assert_eq!(tab.read_with(cx, |t, _| t.saved_in()), Some((Some(made.id.clone()), None)), "and the request is saved in it");
    }

    #[gpui::test]
    fn spaces_keep_their_own_splits_and_tabs(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        for f in ["a.rs", "b.rs", "c.rs"] {
            std::fs::write(root.join(f), "x").unwrap();
        }
        let open = |cx: &mut VisualTestContext, f: &str| ws.update_in(cx, |ws, w, cx| ws.open_file(root.join(f), None, false, w, cx));
        let shown = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active.and_then(|a| match &ws.tabs[a].kind {
            TabKind::Editor(e) => e.read(cx).path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()),
            _ => None,
        }));
        open(cx, "a.rs");
        // A second space: empty, split in two, its own files.
        crate::keybindings::press(cx, "cmd-k n");
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| (ws.spaces.len(), ws.space, ws.active)), (2, 1, None), "a new, empty space");
        open(cx, "b.rs");
        crate::keybindings::press(cx, "cmd-\\");
        open(cx, "c.rs");
        assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2);
        // ⌃1 back: one pane, a.rs.
        crate::keybindings::press(cx, "ctrl-1");
        assert_eq!(ws.read_with(cx, |ws, _| (ws.space, ws.panes.len())), (0, 1));
        assert_eq!(shown(cx).as_deref(), Some("a.rs"));
        // A file open in another space: opening it goes there (one tab per file).
        open(cx, "b.rs");
        assert_eq!(ws.read_with(cx, |ws, _| ws.space), 1);
        assert_eq!(shown(cx).as_deref(), Some("b.rs"));
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 3, "not opened twice");
        // ⌃0: the last space.
        crate::keybindings::press(cx, "ctrl-0");
        assert_eq!(ws.read_with(cx, |ws, _| ws.space), 0);
        // Saved and restored: both spaces, their splits and files.
        let snap = ws.read_with(cx, |ws, cx| ws.snapshot(cx));
        assert_eq!(snap.spaces.len(), 1);
        assert_eq!(snap.spaces[0].panes.len(), 2);
        ws.update(cx, |ws, cx| ws.save_session(cx));
        // ⌃⌥2: a.rs moves to space 2, and we follow it.
        crate::keybindings::press(cx, "ctrl-alt-2");
        assert_eq!(ws.read_with(cx, |ws, _| ws.space), 1);
        assert_eq!(shown(cx).as_deref(), Some("a.rs"));
        // Closing space 2: its tabs go to space 1.
        crate::keybindings::press(cx, "ctrl-cmd-w");
        assert_eq!(ws.read_with(cx, |ws, _| ws.spaces.len()), 2, "asks first");
        let title = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| a.ask.title.clone()));
        assert!(title.is_some_and(|t| t.starts_with("Close the space")));
        crate::keybindings::press(cx, "enter");
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| (ws.spaces.len(), ws.space)), (1, 0));
        let in_main: usize = ws.read_with(cx, |ws, _| ws.panes.iter().map(|p| p.items.len()).sum());
        assert_eq!(in_main, 3, "nothing lost");
        // The session saved with two spaces comes back as two spaces, the same splits and files.
        let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
        cx2.run_until_parked();
        assert_eq!(ws2.read_with(cx2, |ws, _| (ws.spaces.len(), ws.space)), (2, 0));
        ws2.update_in(cx2, |ws, w, cx| ws.switch_space(1, w, cx));
        assert_eq!(ws2.read_with(cx2, |ws, _| ws.panes.len()), 2, "space 2's split");
    }

    #[gpui::test]
    fn spaces_stop_at_nine(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        for _ in 0..12 {
            crate::keybindings::press(cx, "cmd-k n");
        }
        cx.run_until_parked();
        let colors = ws.read_with(cx, |ws, _| ws.spaces.iter().map(|s| s.color).collect::<Vec<_>>());
        assert_eq!(colors.len(), super::MAX_SPACES, "one per ⌃1–9");
        assert!(colors.iter().all(|c| *c < super::SPACE_COLORS.len()));
        crate::keybindings::press(cx, "ctrl-cmd-up");
        assert_eq!(ws.read_with(cx, |ws, _| ws.space), 7, "⌃⌘↑: the one before");
        crate::keybindings::press(cx, "ctrl-cmd-down");
        assert_eq!(ws.read_with(cx, |ws, _| ws.space), 8, "⌃⌘↓: the one after");
    }

    #[gpui::test]
    fn the_spaces_rail_opens_on_click_and_switches(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        crate::keybindings::press(cx, "cmd-k n");
        crate::keybindings::press(cx, "cmd-k n");
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| (ws.spaces.len(), ws.space)), (3, 2));
        let rail = cx.debug_bounds("space-rail").expect("the rail");
        assert!(rail.size.width < gpui::px(16.), "thin: {:?}", rail.size.width);
        assert!(cx.debug_bounds("space-panel").is_none(), "closed");
        // Resting on it (on the way to the side panel's edge) opens nothing.
        cx.simulate_mouse_move(rail.center(), None, gpui::Modifiers::none());
        cx.simulate_mouse_move(rail.center() + gpui::point(gpui::px(0.), gpui::px(12.)), None, gpui::Modifiers::none());
        cx.executor().advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
        assert!(!ws.read_with(cx, |ws, _| ws.rail_open), "hovering: still shut");
        // A click opens it.
        // Its button, sticking out on the side panel's side, not over the main area.
        let toggle = cx.debug_bounds("space-toggle").expect("the open button");
        assert!(toggle.left() < rail.left() && toggle.right() <= rail.right(), "{toggle:?} over the side panel, beside {rail:?}");
        cx.simulate_click(toggle.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(ws.read_with(cx, |ws, _| ws.rail_open), "clicked: open");
        // Open, the button closes it.
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let toggle = cx.debug_bounds("space-toggle").expect("now a close button");
        cx.simulate_click(toggle.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(!ws.read_with(cx, |ws, _| ws.rail_open), "closed by its button");
        // Clicking the strip itself opens it too.
        cx.simulate_click(rail.center() + gpui::point(gpui::px(0.), gpui::px(80.)), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(ws.read_with(cx, |ws, _| ws.rail_open));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let row = cx.debug_bounds("space-row-0").expect("a row per space");
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        assert_eq!(ws.read_with(cx, |ws, _| ws.space), 0, "a click goes there");
        // Hovering a pill shows its close button; it closes that space, not the shown one.
        let pill = cx.debug_bounds("space-row-2").expect("the third pill");
        cx.simulate_mouse_move(pill.center(), None, gpui::Modifiers::none());
        cx.run_until_parked();
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let x = cx.debug_bounds("space-close-2").expect("its close button");
        cx.simulate_click(x.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| ws.spaces.len()), 3, "asks first");
        let yes = cx.debug_bounds("dialog-button-Close Space").expect("the dialog's button").center();
        cx.simulate_click(yes, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| (ws.spaces.len(), ws.space)), (2, 0), "closed; still in the first");
        // A click anywhere else closes it.
        let far = rail.center() + gpui::point(gpui::px(700.), gpui::px(0.));
        cx.simulate_click(far, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(!ws.read_with(cx, |ws, _| ws.rail_open));
        // With the side panel hidden it sits clear of the window's buttons.
        crate::keybindings::press(cx, "cmd-b");
        cx.run_until_parked();
        assert!(!ws.read_with(cx, |ws, _| ws.side_visible));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let mark = cx.debug_bounds("space-mark-0").expect("a mark");
        assert!(mark.origin.y >= gpui::px(super::shell::TITLE_H), "below the window buttons: {:?}", mark.origin);
        crate::keybindings::press(cx, "cmd-b");
        // The overview: a card per space and one to make a new one.
        crate::keybindings::press(cx, "cmd-k o");
        cx.run_until_parked();
        assert!(cx.debug_bounds("space-card-1").is_some() && cx.debug_bounds("space-card-new").is_some());
        crate::keybindings::press(cx, "2");
        assert_eq!(ws.read_with(cx, |ws, _| (ws.space, ws.overview)), (1, false), "its number goes there");
    }

    #[gpui::test]
    fn closing_the_folder_leaves_an_empty_window(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        std::fs::write(root.join("a.txt"), "x").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, false, window, cx));
        cx.run_until_parked();
        crate::keybindings::press(cx, "cmd-k f");
        cx.run_until_parked();
        let now = cx.update(|window, cx| window.root::<Workspace>().flatten().map(|w| w.read(cx).root(cx)));
        assert_eq!(now, Some(super::no_project_dir()), "the window shows no folder");
    }

    #[gpui::test]
    fn a_query_and_an_unsent_request_come_back(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        ws.update_in(cx, |ws, window, cx| ws.open_api(crate::api_view::ApiOpen::New { coll: None, folder: None, req: None }, window, cx));
        cx.run_until_parked();
        ws.update(cx, |ws, cx| {
            let Some(super::TabKind::Api(v)) = ws.active.map(|a| &ws.tabs[a].kind) else { panic!("a request tab") };
            v.clone().update(cx, |v, cx| v.set_url("http://localhost:1/kept", cx));
            ws.save_session(cx);
        });
        let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
        cx2.run_until_parked();
        ws2.read_with(cx2, |ws, cx| {
            assert!(ws.tabs.iter().any(|t| matches!(&t.kind, super::TabKind::Api(v) if v.read(cx).url_text(cx) == "http://localhost:1/kept")), "the request, as typed");
        });
    }

    #[gpui::test]
    fn a_failed_connection_says_so_in_a_popup(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let mut c = crate::db::Conn::new(crate::db::Kind::Redis);
        c.name = "Nowhere".into();
        c.port = 1; // nothing listens there
        crate::db::save(&c, Some("x")).unwrap();
        ws.update_in(cx, |ws, window, cx| {
            ws.db_panel.update(cx, |p, cx| p.reload_and_expand(None, cx));
            ws.select_side(super::Side::Databases, window, cx)
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("db-connect-0").is_some(), "not connected: Connect shows");
        let row = cx.debug_bounds("db-conn-Nowhere").expect("its row").center();
        cx.simulate_mouse_move(row, None, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("db-edit-0").is_some() && cx.debug_bounds("db-delete-0").is_some(), "with Edit and Remove, on hover");
        assert!(cx.debug_bounds("db-query-0").is_none(), "queries only once it's connected");
        click_on(cx, "db-connect-0");
        wait_for(cx, "the popup", |cx| ws.read_with(cx, |ws, _| ws.ask.is_some()));
        assert!(cx.debug_bounds("dialog-button-Retry").is_some() && cx.debug_bounds("dialog-button-Close").is_some(), "Retry and Close");
        assert!(!crate::db::engine::connected(&c.id), "left disconnected");
        // Edit connection: its form, to fix what's wrong.
        click_on(cx, "dialog-button-Edit connection");
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_none()));
        let form = db_tab(&ws, cx).expect("the connection's form");
        assert_eq!(form.read_with(cx, |f, cx| f.form_text("name", cx)), "Nowhere");
    }

    #[gpui::test]
    fn connecting_shows_cancel_and_nothing_else(cx: &mut TestAppContext) {
        let (ws, cx) = setup(cx);
        let mut c = crate::db::Conn::new(crate::db::Kind::Redis);
        c.name = "Far".into();
        c.host = "10.255.255.1".into(); // never answers
        crate::db::save(&c, Some("x")).unwrap();
        ws.update_in(cx, |ws, window, cx| {
            ws.db_panel.update(cx, |p, cx| p.reload_and_expand(None, cx));
            ws.select_side(super::Side::Databases, window, cx)
        });
        cx.run_until_parked();
        click_on(cx, "db-connect-0");
        let row = cx.debug_bounds("db-conn-Far").unwrap();
        cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("db-cancel-0").is_some(), "Cancel, without hovering");
        assert!(cx.debug_bounds("db-query-0").is_none() && cx.debug_bounds("db-disconnect-0").is_none(), "no connected buttons while connecting");
        click_on(cx, "db-cancel-0");
        assert!(!crate::db::engine::connected(&c.id), "cancelled: not connected");
        assert!(cx.debug_bounds("db-connect-0").is_some(), "Connect again");
        assert!(ws.read_with(cx, |ws, _| ws.ask.is_none()), "no failure popup for a cancel");
    }

    /// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
    #[gpui::test]
    fn a_mongodb_document_shows_as_json(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (ws, cx) = setup(cx);
        let mut c = crate::db::Conn::new(crate::db::Kind::MongoDb);
        c.name = "Mongo".into();
        c.port = 57017;
        c.user = "root".into();
        crate::db::save(&c, Some("mongopw")).unwrap();
        let id = c.id.clone();
        crate::db::engine::open(&c.id);
        // Its own documents, in its own database.
        let seed = crate::db::engine::run(crate::db::engine::query(
            c.clone(),
            crate::db::Scope { database: Some("oskl_test".into()), collection: None },
            "db.ui_users.drop()\ndb.ui_users.insertMany([{name: 'Ann', age: 34, tags: ['a'], addr: {city: 'Oslo'}}, {name: 'Bob', age: 25}])".into(),
        ));
        futures::executor::block_on(seed).unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "ui_users".into()] }, false, window, cx));
        let tab = db_tab(&ws, cx).expect("a data tab");
        wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
        // Like Compass: cards of fields at first; JSON and Table a click away.
        assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).2, Some(crate::db_view::DocMode::List));
        assert!(cx.debug_bounds("db-card-0").is_some(), "documents as cards");
        click_on(cx, "db-mode-json");
        assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).2, Some(crate::db_view::DocMode::Json));
        let json = tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Json)).expect("a document");
        assert!(json.starts_with("{\n  \"_id\": {\"$oid\": \""), "{json}");
        let shell = tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Shell)).unwrap();
        assert!(shell.starts_with("{\n  _id: ObjectId('"), "{shell}");
        click_on(cx, "db-mode-table");
        assert!(cx.debug_bounds("db-col-0").is_some(), "a table, with its columns");
    }

    /// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
    #[gpui::test]
    fn mongodb_documents_scroll_with_the_pointer_on_their_values(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (ws, cx) = setup(cx);
        let id = live_mongo_docs("scroll_docs", 40, cx);
        ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "scroll_docs".into()] }, false, window, cx));
        let tab = db_tab(&ws, cx).expect("a data tab");
        wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
        for mode in ["db-mode-json", "db-mode-list"] {
            click_on(cx, mode);
            tab.update(cx, |t, _| t.scroll_docs_to_top());
            cx.update(|w, _| w.refresh());
            cx.run_until_parked();
            // The wheel over a value (not between the cards) scrolls the documents.
            let card = cx.debug_bounds("db-card-0").expect("the first card");
            let at = gpui::point(card.left() + gpui::px(120.), card.top() + gpui::px(40.));
            for _ in 0..5 {
                cx.simulate_event(gpui::ScrollEvent { position: at, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-200.))), ..Default::default() });
                cx.run_until_parked();
            }
            assert!(tab.read_with(cx, |t, _| t.docs_scroll_top()) > 0, "{mode}: scrolled down");
        }
    }

    /// With the test PostgreSQL server running (OSKL_DB_LIVE=1, port 55432).
    #[gpui::test]
    fn a_postgres_table_is_browsed_searched_and_queried(cx: &mut TestAppContext) {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (ws, cx) = setup(cx);
        let mut c = crate::db::Conn::new(crate::db::Kind::Postgres);
        c.name = "Local".into();
        c.port = 55432;
        crate::db::save(&c, Some("testpw")).unwrap();
        ws.update_in(cx, |ws, window, cx| {
            ws.db_panel.update(cx, |p, cx| p.reload_and_expand(None, cx));
            ws.select_side(super::Side::Databases, window, cx)
        });
        cx.run_until_parked();
        click_on(cx, "db-conn-Local");
        wait_for(cx, "the databases", |cx| cx.debug_bounds("db-node-crm").is_some());
        click_on(cx, "db-node-crm");
        wait_for(cx, "the schemas", |cx| cx.debug_bounds("db-node-public").is_some());
        click_on(cx, "db-node-public");
        wait_for(cx, "the tables", |cx| cx.debug_bounds("db-node-fruit_order").is_some());
        click_on(cx, "db-node-fruit_order");
        let tab = db_tab(&ws, cx).expect("a data tab");
        assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "PostgreSQL: fruit_order");
        wait_for(cx, "the rows", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
        let (cols, rows, total) = tab.read_with(cx, |t, _| t.data_summary()).unwrap();
        assert_eq!((cols[0].as_str(), rows, total), ("name", 11, Some(11)));
        assert!(cx.debug_bounds("db-grid").is_some());
        tab.update(cx, |t, cx| t.search_for("an", cx));
        wait_for(cx, "the search", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 3));
        // A row clicked: its fields, one under another, beside the grid; ↓ the next; Esc closes.
        let cell = cx.debug_bounds("db-grid").unwrap();
        cx.simulate_click(gpui::point(cell.left() + gpui::px(80.), cell.top() + gpui::px(28. + 13.)), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)), (true, Some(0), None));
        assert!(cx.debug_bounds("db-fields").is_some(), "the fields are listed");
        crate::keybindings::press(cx, "down");
        assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).1, Some(1));
        crate::keybindings::press(cx, "escape");
        assert!(!tab.read_with(cx, |t, cx| t.detail_state(cx)).0, "closed");
        click_on(cx, "db-col-1");
        click_on(cx, "db-tab-query");
        crate::keybindings::press(cx, "cmd-enter");
        wait_for(cx, "the query", |cx| tab.read_with(cx, |t, _| t.query_result()).is_some());
        assert_eq!(tab.read_with(cx, |t, _| t.query_result()), Some(Ok((vec!["name".into(), "qty".into(), "note".into(), "at".into()], 11))));
        // A long result: moving between rows with ↓ keeps the open section in place on screen.
        tab.update(cx, |t, cx| t.set_query("SELECT * FROM sales.big LIMIT 300", cx));
        crate::keybindings::press(cx, "cmd-enter");
        wait_for(cx, "the long result", |cx| tab.read_with(cx, |t, _| t.query_result()) == Some(Ok((vec!["id".into(), "h".into()], 300))));
        let grid = cx.debug_bounds("db-grid").unwrap();
        cx.simulate_click(gpui::point(grid.left() + gpui::px(80.), grid.top() + gpui::px(28. + 26. * 5. + 13.)), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).1, Some(5));
        let at = cx.debug_bounds("db-fields").unwrap().top();
        for _ in 0..3 {
            crate::keybindings::press(cx, "down");
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
        assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).1, Some(8));
        let moved = (cx.debug_bounds("db-fields").unwrap().top() - at).abs();
        assert!(moved < gpui::px(2.), "the open section stays in place ({moved:?}); the rows move through it");
        // Clicking it again shows the same tab.
        click_on(cx, "db-node-fruit_order");
        assert_eq!(db_tab(&ws, cx), Some(tab));
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.iter().filter(|t| matches!(t.kind, TabKind::Db(_))).count()), 1);
        // Its last tab closed: still connected (only Disconnect, or closing the window, ends it).
        assert!(crate::db::engine::connected(&c.id));
        crate::keybindings::press(cx, "cmd-w");
        cx.run_until_parked();
        assert!(crate::db::engine::connected(&c.id), "closing the last tab keeps it connected");
        assert!(cx.debug_bounds("db-connect-0").is_none(), "Connect isn't shown");
    }
}

thread_local! {
    static WORKSPACES: std::cell::RefCell<Vec<WeakEntity<Workspace>>> = const { std::cell::RefCell::new(Vec::new()) };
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
