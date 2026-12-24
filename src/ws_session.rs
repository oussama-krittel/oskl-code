//! What each tab is, as a session keeps it, and how it's opened again: after a restart, and after
//! an update to a newer version. A child of `workspace`.

use super::*;
use crate::session::{DiffState, ItemState, PaneState};

impl Workspace {
    /// A tab as it's saved. None: there's nothing to open again (a pull request's form not sent).
    pub(super) fn tab_state(&self, ix: usize, cx: &App) -> Option<ItemState> {
        Some(match &self.tabs[ix].kind {
            TabKind::Editor(e) => {
                let e = e.read(cx);
                let (row, col) = e.cursor_rc();
                match (e.path.clone(), e.untitled) {
                    (Some(path), _) => ItemState::File { path, row, col },
                    (None, Some(n)) => ItemState::Untitled { n, text: e.buf.text(), row, col },
                    (None, None) => return None,
                }
            }
            TabKind::Terminal(t) => ItemState::Terminal { cwd: t.read(cx).cwd.clone() },
            TabKind::Db(v) => {
                let (open, text) = v.read(cx).session_state(cx)?;
                ItemState::Db { open, text }
            }
            TabKind::Api(v) => {
                let (open, draft) = v.read(cx).session_state(cx)?;
                ItemState::Api { open, draft: draft.map(Box::new) }
            }
            TabKind::Note(v) => ItemState::Note { path: v.read(cx).path.clone() },
            TabKind::Docker(v) => v.saved(cx),
            TabKind::Git(v) => ItemState::Git { root: v.read(cx).repo.read(cx).root.clone() },
            TabKind::GitPart(v) => ItemState::GitPart { part: v.read(cx).solo?.label().into() },
            TabKind::Pr(v) => {
                let v = v.read(cx);
                ItemState::Pr { root: v.repo.read(cx).root.clone(), n: v.number }
            }
            TabKind::Commit(c) => {
                let c = c.read(cx);
                if c.create.is_some() {
                    return None;
                }
                ItemState::Commit { root: c.root.clone(), sha: c.sha.clone(), compare: c.compare.clone() }
            }
            TabKind::Diff(d) => {
                let d = d.read(cx);
                ItemState::Diff(DiffState::of(&d.root, &d.spec))
            }
            TabKind::DiffEdit(d) => {
                let d = d.read(cx);
                ItemState::Diff(DiffState::of(&d.root, &d.spec))
            }
            TabKind::Merge(m) => ItemState::Merge { path: m.read(cx).result.read(cx).path.clone()? },
            TabKind::Preview(v) => {
                let v = v.read(cx);
                match v.kind {
                    preview::Kind::Diagram => ItemState::Diagram { path: v.path.clone(), text: v.diagram.clone() },
                    _ => ItemState::Page { path: v.path.clone(), rev: v.rev.clone() },
                }
            }
        })
    }

    /// Opens a saved tab in the focused pane: its id, or None when what it showed is gone.
    pub(super) fn open_saved(&mut self, item: &ItemState, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        let had = self.next_id;
        match item {
            // (A database an older version had open as text isn't opened again.)
            ItemState::File { path, row, col } if path.is_file() && !crate::db::is_sqlite_file(path) => {
                self.open_file(path.clone(), None, false, window, cx);
                if let Some(ed) = self.active_editor() {
                    ed.update(cx, |ed, cx| ed.go_to(*row, *col, cx));
                }
            }
            ItemState::Untitled { n, text, row, col } => self.new_untitled(Some((*n, text.as_str(), *row, *col)), window, cx),
            ItemState::Terminal { cwd } => {
                let cwd = if cwd.is_dir() { cwd.clone() } else { self.root(cx) };
                self.open_terminal_in(cwd, None, window, cx);
            }
            ItemState::Db { open, text } => {
                self.open_db(open.clone(), false, window, cx);
                if let (Some(text), Some(TabKind::Db(v))) = (text, self.active.map(|a| &self.tabs[a].kind)) {
                    v.clone().update(cx, |v, cx| v.set_query(text, cx));
                }
            }
            ItemState::Api { open, draft } => {
                self.open_api(open.clone(), window, cx);
                if let (Some(draft), Some(TabKind::Api(v))) = (draft, self.active.map(|a| &self.tabs[a].kind)) {
                    v.clone().update(cx, |v, cx| v.restore_draft((**draft).clone(), cx));
                }
            }
            ItemState::Note { path } if path.is_file() => self.open_note(path.clone(), window, cx),
            ItemState::Container { name } => self.open_docker(crate::docker::Open::Container(name.clone()), window, cx),
            ItemState::Docker { what, name, file } => self.open_docker(ws_docker::DockerTab::of(what, name, file.as_ref()), window, cx),
            ItemState::Git { root } if root.is_dir() => self.open_git_tab(root.clone(), window, cx),
            ItemState::GitPart { part } => {
                use crate::git_panel::GitPart;
                let part = [GitPart::Changes, GitPart::Repository, GitPart::Graph].into_iter().find(|p| p.label() == part)?;
                self.open_git_part(part, None, window, cx);
            }
            ItemState::Pr { root, n } if root.is_dir() => self.open_pr_tab(root.clone(), *n, window, cx),
            ItemState::Commit { root, sha, compare } if root.is_dir() => match compare {
                Some((base, other)) => self.open_compare(root.clone(), base.clone(), other.clone(), window, cx),
                None => self.in_repo(root, |ws, cx| ws.open_commit(sha.clone(), window, cx), cx),
            },
            ItemState::Diff(d) if d.root.is_dir() => self.in_repo(&d.root, |ws, cx| ws.open_diff(d.spec(), false, window, cx), cx),
            // Resolved meanwhile: the file.
            ItemState::Merge { path } if path.is_file() => {
                if std::fs::read_to_string(path).is_ok_and(|t| t.lines().any(|l| l.starts_with("<<<<<<< "))) {
                    self.open_merge_editor(path.clone(), window, cx);
                } else {
                    self.open_file(path.clone(), None, false, window, cx);
                }
            }
            ItemState::Page { path, rev } if path.is_file() => {
                self.open_preview(path.clone(), None, false, false, window, cx);
                if let (Some(_), Some(TabKind::Preview(v))) = (rev, self.active.map(|a| &self.tabs[a].kind)) {
                    v.clone().update(cx, |v, _| v.rev = rev.clone());
                }
            }
            ItemState::Diagram { path, text } => self.open_diagram(path.clone(), text.clone(), window, cx),
            _ => return None,
        }
        let id = self.tabs[self.active?].id;
        // Nothing opened (it said why): the tab in front is another's.
        let here = self.pane(self.focused_pane).is_some_and(|p| p.items.contains(&id));
        if !here {
            return None;
        }
        if id >= had
            && let Some(ix) = self.tab_ix(id)
        {
            self.tabs[ix].preview = false;
        }
        Some(id)
    }

    /// Does something with this repository in front, then puts back the one that was.
    fn in_repo(&mut self, root: &Path, f: impl FnOnce(&mut Self, &mut Context<Self>), cx: &mut Context<Self>) {
        let was = self.git.clone();
        if let Some(r) = self.repos.iter().find(|r| r.read(cx).root == root) {
            self.git = r.clone();
        }
        f(self, cx);
        self.git = was;
    }

    /// The tabs of a pane, as they're saved.
    pub(super) fn pane_state(&self, pane: &Pane, cx: &App) -> PaneState {
        let mut out = PaneState::default();
        for tid in &pane.items {
            let Some(ix) = self.tab_ix(*tid) else { continue };
            let Some(item) = self.tab_state(ix, cx) else { continue };
            if pane.active == Some(*tid) {
                out.active = Some(out.items.len());
            }
            if self.tabs[ix].preview {
                out.preview = Some(out.items.len());
            }
            out.items.push(item);
        }
        out
    }
}

/// Saves every window's tabs, spaces and splits, and which windows are open: before the app is
/// closed to be replaced by a newer one.
pub(super) fn save_every_window(cx: &mut App) {
    let all: Vec<Entity<Workspace>> = WORKSPACES.with(|w| w.borrow().iter().filter_map(|w| w.upgrade()).collect());
    for ws in all {
        ws.update(cx, |ws, cx| ws.save_session(cx));
    }
    crate::session::save_windows(&open_project_roots(cx));
}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use super::super::{Layout, Workspace, ws_pins::Pin};
    use crate::docker::{Open, board::Section};
    use crate::git::Rev;
    use crate::git_panel::GitPart;
    use crate::request::{Back, DiffSpec};
    use crate::session::{self, ItemState, Session};
    use gpui::{Entity, TestAppContext, VisualTestContext};

    fn saved(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Session {
        cx.run_until_parked();
        ws.read_with(cx, |ws, cx| ws.snapshot(cx))
    }

    fn kinds(s: &Session) -> Vec<String> {
        let all = s.panes.iter().chain(s.spaces.iter().flat_map(|s| s.panes.iter())).flat_map(|p| &p.items);
        all.map(|i| match serde_json::to_value(i).unwrap() {
            serde_json::Value::Object(o) => o.keys().next().cloned().unwrap_or_default(),
            _ => String::new(),
        })
        .collect()
    }

    /// A tab of every kind, in splits and spaces, one pinned: what an update saves is what opens.
    #[gpui::test]
    fn all_that_is_open_comes_back_after_an_update(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            let sh = |cmd: &str| {
                crate::tools::quick("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
            };
            sh("git init -q -b main && git config user.email sam@example.com && git config user.name 'Sam Lee' && git config commit.gpgsign false");
            sh("printf 'one\\ntwo\\nthree\\n' > a.txt && printf '# Books\\n' > README.md && git add . && git commit -qm one && git branch sale && printf 'one\\n2\\nthree\\n' > a.txt && git commit -qam two && printf 'one\\n2\\n3\\n' > a.txt");
            sh("printf '<<<<<<< HEAD\\na\\n=======\\nb\\n>>>>>>> sale\\n' > both.txt");
        });
        cx.run_until_parked();
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let sha = String::from_utf8(crate::tools::quick("git").args(["rev-parse", "HEAD"]).current_dir(&root).output().unwrap().stdout).unwrap().trim().to_string();
        let diff = |left: Rev, right: Rev, back: Option<Back>| DiffSpec { path: "a.txt".into(), old_path: None, left, right, back };
        ws.update_in(cx, |ws, w, cx| {
            ws.open_file(root.join("a.txt"), Some(3), false, w, cx);
            ws.new_untitled(Some((1, "not saved yet", 0, 3)), w, cx);
            ws.open_preview(root.join("README.md"), None, false, false, w, cx);
            ws.open_diagram(root.join("README.md"), "graph TD; a-->b".into(), w, cx);
            ws.split_pane(true);
            ws.open_git_tab(root.clone(), w, cx);
            ws.open_commit(sha.clone(), w, cx);
            ws.open_compare(root.clone(), "main".into(), "sale".into(), w, cx);
            ws.open_diff(diff(Rev::Index, Rev::Working, None), false, w, cx);
            ws.split_pane(false);
            ws.open_diff(diff(Rev::Commit(format!("{sha}^")), Rev::Commit(sha.clone()), Some(Back::Commit(sha.clone()))), false, w, cx);
            ws.open_pr_tab(root.clone(), 7, w, cx);
            ws.open_merge_editor(root.join("both.txt"), w, cx);
            // Another space, with its own; and one pinned to the Git tab's kind.
            ws.new_space(Some("Docker".into()), w, cx);
            ws.open_docker(Open::Board(Section::Volumes), w, cx);
            ws.open_docker(Open::Container("shop-db".into()), w, cx);
            ws.split_pane(true);
            ws.open_docker(Open::Volume("shop_data".into()), w, cx);
            ws.open_docker(Open::Project("shop".into()), w, cx);
            ws.new_space(Some("Changes".into()), w, cx);
            ws.open_git_part(GitPart::Changes, None, w, cx);
            let last = ws.spaces.len() - 1;
            ws.spaces[last].pin = Some(Pin::Git);
            ws.switch_space(0, w, cx);
        });
        let before = saved(&ws, cx);
        let k = kinds(&before);
        for kind in ["File", "Untitled", "Page", "Diagram", "Git", "Commit", "Diff", "Pr", "Merge", "Docker", "Container", "GitPart"] {
            assert!(k.iter().any(|x| x == kind), "{kind} is saved: {k:?}");
        }
        assert_eq!(k.iter().filter(|x| *x == "Commit").count(), 2, "and the branches compared");
        // As an update leaves: every window saved, whatever the last save was.
        cx.update(|_, cx| super::save_every_window(cx));
        assert_eq!(session::load(&root).as_ref(), Some(&before));

        let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
        let after = saved(&ws2, cx2);
        assert_eq!(kinds(&after), k);
        assert_eq!((&after.layout, &after.panes, after.focused), (&before.layout, &before.panes, before.focused));
        assert_eq!((&after.spaces, after.space, &after.first_space_name), (&before.spaces, before.space, &before.first_space_name));
        assert_eq!(after.spaces[1].pin.as_deref(), Some("git"));
        ws2.read_with(cx2, |ws, _| assert!(matches!(ws.layout, Layout::Split { .. }) && ws.panes.len() == 3 && ws.spaces.len() == 3));
    }

    /// Saved by a newer version, or cut short: what can be read opens.
    #[gpui::test]
    fn a_session_not_understood_whole_still_opens(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| {
            std::fs::write(dir.join("a.txt"), "one\n").unwrap();
            std::fs::write(dir.join("b.txt"), "two\n").unwrap();
        });
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        ws.update_in(cx, |ws, w, cx| {
            ws.open_file(root.join("a.txt"), None, false, w, cx);
            ws.open_file(root.join("b.txt"), None, false, w, cx);
            ws.save_session(cx);
        });
        let mut s = session::load(&root).unwrap();
        s.panes[0].items.insert(1, ItemState::Other(serde_json::json!({"Hologram": {"of": "a book", "depth": 3}})));
        s.panes[0].active = Some(2);
        session::save(&root, &s);
        assert_eq!(session::load(&root).unwrap(), s, "kept as it is");
        let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
        let after = saved(&ws2, cx2);
        assert_eq!((kinds(&after), after.panes[0].active), (vec!["File".to_string(), "File".into()], Some(1)));

        // The file is cut short: the last one that could be read is used.
        let file = session::session_path(&root).unwrap();
        std::fs::write(&file, "{\"layout\": {\"Pa").unwrap();
        assert_eq!(session::load(&root).unwrap(), s);
        std::fs::remove_file(file.with_extension("json.last")).unwrap();
        assert_eq!(session::load(&root), None);
    }
}
