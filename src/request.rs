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
    OpenFile { path: PathBuf, line: Option<usize>, preview: bool },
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
    /// Ask which branch to compare this one to, then compare.
    CompareTo(String),
    /// Show this file's history in the Source Control graph.
    FileHistory(PathBuf),
    /// The Git tab of the repository at this root.
    OpenGitTab(PathBuf),
    /// Review pull request n of the repository at this root, in its own tab.
    OpenPr(PathBuf, u64),
    /// A pull request opened by a single click: the next preview replaces it.
    PreviewPr(PathBuf, u64),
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
    /// Search in this folder only (the explorer's "Find in Folder").
    FindInFolder(PathBuf),
    /// The explorer's "Compare with Selected": the file picked first, then this one.
    CompareFiles(PathBuf, PathBuf),
    /// Review what the current repository's branch changed, committed or not: since the usual
    /// base, or a branch asked for first.
    ReviewWork { pick_base: bool },
    /// Show this repository in the Source Control panel.
    SelectRepo(PathBuf),
    /// Pick a folder to add to the workspace.
    AddFolder,
    /// Add this folder to the workspace.
    AddFolderAt(PathBuf),
    /// An HTML file opened in the default browser, straight from disk.
    OpenInBrowser(PathBuf),
    /// A file opened in the app macOS uses for it, as a double-click in Finder does.
    OpenDefault(PathBuf),
    /// Live Server for an HTML file (from the folder it's in) or a folder.
    GoLive(PathBuf),
    /// Take this added folder out of the workspace.
    RemoveFolder(PathBuf),
    /// From the Databases panel and tabs.
    Db(crate::db_view::DbRequest),
    /// From the API panel and tabs.
    Api(crate::api_view::ApiRequest),
    /// Review: this file (repo-relative, in the repository at `root`) has been looked at; mark
    /// it reviewed in the queue and show the next one.
    MarkReviewed { root: PathBuf, path: String },
    /// These files of the repository at `root` no longer differ from the index (staged,
    /// discarded or committed): their working-tree diffs have nothing left to show.
    ChangesGone { root: PathBuf, paths: Vec<String> },
    /// History: select this commit or ref in the history of the repository at `root`.
    ShowInHistory { root: PathBuf, rev: String },
    /// Split a commit by the lines picked in one of its files (0-based, of the new version):
    /// into two commits, the picked lines first, or taking them out into unstaged changes.
    SplitCommit { root: PathBuf, sha: String, path: String, rows: std::ops::Range<usize>, remove: bool },
    /// A command's output in the Output panel (a database backup: its tool's words).
    Output { title: String, text: String, err: bool },
    Message(String),
    Error(String),
}
