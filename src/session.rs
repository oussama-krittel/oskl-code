//! Remembers each project's layout (splits, open files, terminals) and which project
//! windows were open, so the app comes back the way you left it.

use crate::git::Rev;
use crate::request::{Back, DiffSpec};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum LayoutState {
    /// Index into `Session::panes`.
    Pane(usize),
    Split { vertical: bool, ratio: f32, a: Box<LayoutState>, b: Box<LayoutState> },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum ItemState {
    File { path: PathBuf, row: usize, col: usize },
    Terminal { cwd: PathBuf },
    /// A database tab, with its query text when it has one.
    Db { open: crate::db_view::Open, text: Option<String> },
    /// An API tab, with what's typed in it and not saved.
    Api { open: crate::api_view::ApiOpen, draft: Option<Box<crate::api::Request>> },
    Note { path: PathBuf },
    /// A container's log, by the container's name.
    Container { name: String },
    /// Another Docker tab: what it is of (`board`, `project`, `volume`), and its name.
    Docker {
        what: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<PathBuf>,
    },
    /// A new file never saved (⌘N): its number and text, kept until it's saved or closed.
    Untitled {
        n: usize,
        text: String,
        row: usize,
        col: usize,
    },
    /// The Git tab of a repository.
    Git { root: PathBuf },
    /// A section of Source Control in a tab of its own.
    GitPart { part: String },
    /// A pull request.
    Pr { root: PathBuf, n: u64 },
    /// A commit, or two branches compared.
    Commit { root: PathBuf, sha: String, compare: Option<(String, String)> },
    Diff(DiffState),
    /// A conflicted file in the merge editor.
    Merge { path: PathBuf },
    /// A file shown rendered (Markdown, a picture, a document), of a revision when it has one.
    Page { path: PathBuf, rev: Option<String> },
    /// A diagram of a Markdown page.
    Diagram { path: PathBuf, text: String },
    /// An agent chat, from before chats were taken out: still read so older saves load, and skipped.
    Agent {
        session: Option<String>,
        #[serde(default)]
        agent: String,
    },
    /// What this version doesn't know (saved by another one): it isn't opened, and the rest is.
    #[serde(untagged)]
    Other(serde_json::Value),
}

/// The two sides of a diff.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DiffState {
    pub root: PathBuf,
    pub path: String,
    pub old_path: Option<String>,
    pub left: Rev,
    pub right: Rev,
    /// The commit, or the two branches, it was opened from.
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub compare: Option<(String, String)>,
}

impl DiffState {
    pub fn of(root: &Path, s: &DiffSpec) -> Self {
        let (commit, compare) = match s.back.clone() {
            Some(Back::Commit(c)) => (Some(c), None),
            Some(Back::Compare(a, b)) => (None, Some((a, b))),
            None => (None, None),
        };
        DiffState { root: root.to_path_buf(), path: s.path.clone(), old_path: s.old_path.clone(), left: s.left.clone(), right: s.right.clone(), commit, compare }
    }

    pub fn spec(&self) -> DiffSpec {
        let back = self.commit.clone().map(Back::Commit).or_else(|| self.compare.clone().map(|(a, b)| Back::Compare(a, b)));
        DiffSpec { path: self.path.clone(), old_path: self.old_path.clone(), left: self.left.clone(), right: self.right.clone(), back }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct PaneState {
    pub items: Vec<ItemState>,
    /// Index into `items` of the one shown.
    pub active: Option<usize>,
    /// Index of the one only being looked at (the next one takes its place).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<usize>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Session {
    pub layout: LayoutState,
    pub panes: Vec<PaneState>,
    pub focused: usize,
    pub side: String,
    pub side_visible: bool,
    pub side_w: f32,
    /// Folders added to the workspace.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    /// Where the window was: which display, its size, maximized or full screen.
    #[serde(default)]
    pub window: Option<WindowPlace>,
    /// What each repository's graph shows, when not Auto.
    #[serde(default)]
    pub graph: Vec<GraphScope>,
    /// The first space is the fields above; these are the others, and which one was shown.
    #[serde(default)]
    pub spaces: Vec<SpaceSession>,
    #[serde(default)]
    pub space: usize,
    #[serde(default)]
    pub first_space_name: Option<String>,
    #[serde(default)]
    pub first_space_pin: Option<String>,
    /// The title bar's tint (0xRRGGBB), to tell this project's window apart.
    #[serde(default)]
    pub window_color: Option<u32>,
    /// Files closed lately, the last one last, with cursor row, column and scroll (⌘⇧T); at most 30.
    #[serde(default)]
    pub closed: Vec<(PathBuf, Option<(usize, usize, f32)>)>,
    /// The repositories picked in Source Control and Pull requests, in their order, and the
    /// one in front.
    #[serde(default)]
    pub picked: Vec<PathBuf>,
    #[serde(default)]
    pub front: Option<PathBuf>,
    /// What the Docs tab lists, when it's not only Markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs: Option<String>,
}

/// A space besides the first: its name and color, its splits and their items, its sidebar.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SpaceSession {
    pub name: String,
    pub color: usize,
    pub layout: LayoutState,
    pub panes: Vec<PaneState>,
    pub focused: usize,
    pub side: String,
    pub side_visible: bool,
    /// The view it's pinned to ("git", "terminal"…).
    #[serde(default)]
    pub pin: Option<String>,
}

/// The branches a repository's graph shows: all of them, or a pick (both off: Auto).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GraphScope {
    pub root: PathBuf,
    pub all: bool,
    pub only: Vec<String>,
}

/// A window's place on screen, to open it there again (like VS Code).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct WindowPlace {
    /// The display's UUID (stable across restarts and replugging), if known.
    pub display: Option<String>,
    /// "windowed", "maximized" or "fullscreen".
    pub state: String,
    /// Position on that display and size; for maximized/full screen, the size to go back to.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl WindowPlace {
    pub fn new(bounds: gpui::WindowBounds, display: Option<String>) -> Self {
        let (state, b) = match bounds {
            gpui::WindowBounds::Windowed(b) => ("windowed", b),
            gpui::WindowBounds::Maximized(b) => ("maximized", b),
            gpui::WindowBounds::Fullscreen(b) => ("fullscreen", b),
        };
        Self { display, state: state.into(), x: b.origin.x / gpui::px(1.), y: b.origin.y / gpui::px(1.), w: b.size.width / gpui::px(1.), h: b.size.height / gpui::px(1.) }
    }

    pub fn bounds(&self) -> gpui::WindowBounds {
        let b = gpui::Bounds::new(gpui::point(gpui::px(self.x), gpui::px(self.y)), gpui::size(gpui::px(self.w), gpui::px(self.h)));
        match self.state.as_str() {
            "maximized" => gpui::WindowBounds::Maximized(b),
            "fullscreen" => gpui::WindowBounds::Fullscreen(b),
            _ => gpui::WindowBounds::Windowed(b),
        }
    }
}

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/oskl"))
}

/// One file per project, named after its path.
pub(crate) fn session_path(root: &Path) -> Option<PathBuf> {
    let name: String = root
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    config_dir().map(|d| d.join("sessions").join(format!("{}.json", name.trim_matches('_'))))
}

/// A project's session. When the file can't be read (cut short by a crash, or not understood by
/// this version), the one that could be the last time.
pub fn load(root: &Path) -> Option<Session> {
    let path = session_path(root)?;
    let read = |p: &Path| serde_json::from_str::<Session>(&std::fs::read_to_string(p).ok()?).ok();
    let kept = path.with_extension("json.last");
    if let Some(s) = read(&path) {
        std::fs::copy(&path, &kept).ok();
        return Some(s);
    }
    read(&kept)
}

pub fn save(root: &Path, session: &Session) {
    let Some(path) = session_path(root) else { return };
    if let Ok(text) = serde_json::to_string_pretty(session) {
        write_whole(&path, &text);
    }
}

/// All of a file or nothing: the app may be closed in the middle of it.
fn write_whole(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    let part = path.with_extension(format!("part{}", std::process::id()));
    if std::fs::write(&part, text).is_err() || std::fs::rename(&part, path).is_err() {
        std::fs::remove_file(&part).ok();
    }
}

/// Project windows that were open when the app last quit.
pub fn load_windows() -> Vec<PathBuf> {
    config_dir()
        .and_then(|d| std::fs::read_to_string(d.join("windows.json")).ok())
        .and_then(|t| serde_json::from_str::<Vec<PathBuf>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.is_dir())
        .collect()
}

pub fn save_windows(roots: &[PathBuf]) {
    let Some(dir) = config_dir() else { return };
    if let Ok(text) = serde_json::to_string_pretty(roots) {
        write_whole(&dir.join("windows.json"), &text);
    }
}

#[cfg(test)]
mod tests {
    use super::{ItemState, LayoutState, PaneState, Session};

    #[test]
    fn round_trips_through_json() {
        let s = Session {
            layout: LayoutState::Split { vertical: true, ratio: 0.4, a: Box::new(LayoutState::Pane(0)), b: Box::new(LayoutState::Pane(1)) },
            panes: vec![
                PaneState { items: vec![ItemState::File { path: "/p/a.ts".into(), row: 3, col: 1 }], active: Some(0), preview: None },
                PaneState { items: vec![ItemState::Terminal { cwd: "/p".into() }], active: Some(0), preview: None },
            ],
            focused: 1,
            side: "git".into(),
            side_visible: true,
            side_w: 300.,
            folders: vec![],
            window: Some(super::WindowPlace { display: Some("ABC".into()), state: "fullscreen".into(), x: 10., y: 20., w: 1200., h: 800. }),
            graph: vec![super::GraphScope { root: "/p".into(), all: false, only: vec!["main".into(), "origin/java".into()] }],
            spaces: vec![super::SpaceSession { name: "DB".into(), color: 2, layout: LayoutState::Pane(0), panes: vec![PaneState::default()], focused: 0, side: "databases".into(), side_visible: true, pin: Some("git".into()) }],
            space: 1,
            first_space_name: Some("Code".into()),
            first_space_pin: None,
            window_color: Some(0x3f8f8a),
            closed: vec![("/p/gone.ts".into(), Some((4, 2, 80.))), ("/p/plan.md".into(), None)],
            picked: vec!["/p/api".into(), "/p/web".into()],
            front: Some("/p/web".into()),
            docs: Some("md docx".into()),
        };
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Session>(&text).unwrap(), s);
    }

    #[test]
    fn window_place_keeps_state_and_size() {
        use gpui::{Bounds, WindowBounds, point, px, size};
        let b = Bounds::new(point(px(40.), px(60.)), size(px(1200.), px(800.)));
        for wb in [WindowBounds::Windowed(b), WindowBounds::Maximized(b), WindowBounds::Fullscreen(b)] {
            assert_eq!(super::WindowPlace::new(wb, None).bounds(), wb);
        }
        // Sessions saved before windows were remembered still load.
        let old = r#"{"layout":{"Pane":0},"panes":[],"focused":0,"side":"files","side_visible":true,"side_w":250.0}"#;
        assert_eq!(serde_json::from_str::<Session>(old).unwrap().window, None);
    }
}
