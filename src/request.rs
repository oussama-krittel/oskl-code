//! Requests that panels send up to the workspace.

use crate::git::Rev;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct DiffSpec {
    pub path: String,
    pub old_path: Option<String>,
    pub left: Rev,
    pub right: Rev,
    /// The page this diff was opened from (shown as a link back).
    pub back: Option<Back>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Back {
    Commit(String),
    /// A branch comparison: (base, compared).
    Compare(String, String),
}

impl DiffSpec {
    /// The old version and the file's path in it.
    pub fn old_side(&self) -> (Rev, String) {
        (self.left.clone(), self.old_path.clone().unwrap_or(self.path.clone()))
    }

    /// The side shown on its own (a picture, a rendered document): the new one, or the old one
    /// when the file was deleted.
    pub fn shown_side(&self) -> (Rev, String) {
        if self.right == Rev::Empty { (self.left.clone(), self.old_path.clone().unwrap_or(self.path.clone())) } else { (self.right.clone(), self.path.clone()) }
    }

    pub fn key(&self) -> String {
        format!("{}|{:?}|{:?}", self.path, self.left, self.right)
    }
}

pub enum Request {
    /// From the notes: their list or an open one.
    Note(crate::notes::NoteEvent),
    OpenFile { path: PathBuf, line: Option<usize>, preview: bool },
    /// Show a document of the Docs tab as its page: only looked at (one click), or kept.
    ShowDoc { path: PathBuf, looking: bool },
    /// Show a file in the explorer.
    ShowInExplorer(PathBuf),
    /// The Docs tab's rules changed: the project keeps them.
    DocRules(String),
    /// Show a file as a preview but leave the keyboard where it is (explorer single click).
    ShowFile(PathBuf),
    /// Show a Markdown or SVG file rendered, in place (a link followed from a rendered page),
    /// scrolled to a heading when the link names one (`plan.md#section`).
    ShowRendered(PathBuf, Option<String>),
    /// Open one Mermaid diagram (its text) of a Markdown page in a tab of its own.
    OpenDiagram(PathBuf, String),
    /// Open a file and select char columns `cols` on `line` (0-based).
    OpenAt { path: PathBuf, line: usize, cols: std::ops::Range<usize> },
    OpenDiff { spec: DiffSpec, preview: bool },
    OpenCommit(String),
    /// Blame was switched on or off in a diff: new diffs open the same way.
    BlameShown(bool),
    /// "Show only the changes" was switched in a diff: every diff, open or opened later, follows.
    ChangesOnlyShown(bool),
    /// A diff was switched between inline and side by side: every diff follows, and it's saved.
    InlineShown(bool),
    /// What `other` changed since it split from `base` (the current branch when None).
    Compare { base: Option<String>, other: String },
    /// Show a file (repo-relative) rendered as it is in a revision.
    PreviewRev { rev: Rev, path: String },
    /// Show this file's history in the Source Control graph.
    FileHistory(PathBuf),
    /// The Git tab of the repository at this root.
    OpenGitTab(PathBuf),
    /// Review pull request n of the repository at this root, in its own tab.
    OpenPr(PathBuf, u64),
    /// Open a pull request from the current branch: its form.
    NewPr,
    /// A conflicted file, in the merge editor.
    OpenMergeEditor(PathBuf),
    /// A conflicted file (repo-relative) was resolved in the merge editor: stage it.
    MarkResolved(String),
    /// Opens the command line pre-filled with this text.
    CommandLine(String),
    /// A file or folder was renamed/moved: open tabs follow it.
    Moved { from: PathBuf, to: PathBuf },
    /// Files or folders were moved to the Trash: their tabs close.
    Deleted(Vec<PathBuf>),
    /// Ask in the in-app dialog (themed, not the macOS alert).
    Ask(crate::dialog::Ask),
    /// A commit was refused (a hook found problems): what it printed, in a dialog.
    CommitFailed(crate::git::CommitFailed),
    /// A terminal in this folder.
    OpenTerminal(PathBuf),
    /// A file in the app macOS uses for it (an HTML page: the browser).
    OpenDefault(PathBuf),
    /// Split a commit by these lines (0-based, of the file as the commit left it): into two, or
    /// (`remove`) take them out of it, back to the working tree.
    SplitCommit { root: PathBuf, sha: String, path: String, rows: std::ops::Range<usize>, remove: bool },
    /// Compare in this repository: `other` (`git::WORK`: the files as they are now) with `base`
    /// (None: the branch picked last for it, else the default one).
    CompareIn { root: PathBuf, base: Option<String>, other: String },
    /// Compare branches: the branch checked out against the default one, both changeable in the view.
    CompareBranches,
    /// A command's output in the Output panel (a database backup: its tool's words).
    Output { title: String, text: String, err: bool },
    /// The explorer's "Compare with Selected": the file picked first, then this one.
    CompareFiles(PathBuf, PathBuf),
    /// Show this repository in the Source Control panel.
    SelectRepo(PathBuf),
    /// Add a repository to the ones picked (Source Control and Pull requests show them all),
    /// or take it away (never the last one).
    ToggleRepo(PathBuf),
    /// A pull request's file checked off (or the check taken back) in its diff.
    #[allow(dead_code)]
    MarkReviewed { root: PathBuf, path: String },
    /// A picked repository dragged in Changes: it goes just before `before`.
    MoveRepo { root: PathBuf, before: PathBuf },
    /// A section of Source Control (Changes, Repository, Graph) in a tab of its own.
    OpenGitPart(crate::git_panel::GitPart),
    /// One of the picked repositories to the front: the commit box, Repository and Graph show it.
    FocusRepo(PathBuf),
    /// Pick a folder to add to the workspace.
    AddFolder,
    /// An HTML file opened in the default browser, straight from disk.
    OpenInBrowser(PathBuf),
    /// Live Server for an HTML file (from the folder it's in) or a folder.
    GoLive(PathBuf),
    /// Take this added folder out of the workspace.
    RemoveFolder(PathBuf),
    /// A container, a Compose project, a volume or the dashboard, in a tab of its own.
    OpenDocker(crate::docker::Open),
    /// A file that is a copy of one elsewhere (in a container): only to read.
    OpenCopy(PathBuf),
    /// A terminal that runs this.
    RunInTerminal(String),
    /// A word in the status bar; an error when true.
    Say(String, bool),
    /// From the Databases panel and tabs.
    Db(crate::db_view::DbRequest),
    /// From the API panel and tabs.
    Api(crate::api_view::ApiRequest),
    Message(String),
    Error(String),
}
