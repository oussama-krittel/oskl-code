//! ⌥⌘1–7: Code, Review (the changes), History (the Git tab), Data, API, Notes and Docker, each coming back to the
//! tab it had in front. Also the link to what's in front on GitHub. A child of `workspace`.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum View {
    Code,
    Review,
    History,
    Data,
    Api,
    Notes,
    Docker,
}

/// The view gone to last, and the tab (by id) each one had in front when it was left.
#[derive(Default)]
pub(super) struct Views {
    tabs: [Option<usize>; 7],
}

impl Workspace {
    /// The view shown: the sidebar's, or History while the Git tab is in front of its changes.
    fn view(&self) -> Option<View> {
        let git_tab = self.active.is_some_and(|ix| matches!(self.tabs[ix].kind, TabKind::Git(_)));
        match self.side {
            Side::Git if git_tab => Some(View::History),
            Side::Git => Some(View::Review),
            Side::Files | Side::Search | Side::Outline | Side::Usages => Some(View::Code),
            Side::Databases => Some(View::Data),
            Side::Api => Some(View::Api),
            Side::Notes | Side::Docs => Some(View::Notes),
            Side::Docker => Some(View::Docker),
            Side::Prs | Side::Settings | Side::Keys | Side::Sync => None,
        }
    }

    pub(super) fn go_to_view(&mut self, to: View, window: &mut Window, cx: &mut Context<Self>) {
        let side = match to {
            View::Code => self.code_side(),
            View::Review | View::History => Side::Git,
            View::Data => Side::Databases,
            View::Api => Side::Api,
            View::Notes => self.notes_side(),
            View::Docker => Side::Docker,
        };
        // A pinned space stays on its view (and says so).
        if self.pin().is_some() {
            self.side = side;
            self.side_visible = true;
            self.hold_pin(cx);
            return cx.notify();
        }
        let from = self.view();
        if let Some(v) = from {
            self.views.tabs[v as usize] = self.active.map(|ix| self.tabs[ix].id);
        }
        self.shell.zen = false;
        self.side = side;
        self.side_visible = true;
        if from != Some(to) {
            // Its own tab: the one it had in front here, else the last of its kind opened.
            let here = |id: usize| self.panes.iter().any(|p| p.items.contains(&id));
            let own = |k: &TabKind| match to {
                View::Data => matches!(k, TabKind::Db(_)),
                View::Api => matches!(k, TabKind::Api(_)),
                View::Notes => matches!(k, TabKind::Note(_)),
                View::Docker => matches!(k, TabKind::Docker(_)),
                _ => false,
            };
            let had = self.views.tabs[to as usize].filter(|id| here(*id));
            let id = had.or_else(|| self.tabs.iter().rev().find(|t| own(&t.kind) && here(t.id)).map(|t| t.id));
            match id.and_then(|id| self.tab_ix(id)) {
                _ if to == View::History => self.open_git_tab(self.git_root(cx), window, cx),
                Some(ix) => self.activate(ix, window, cx),
                None if to == View::Docker => self.open_docker(crate::docker::Open::Board(Default::default()), window, cx),
                None => {}
            }
        }
        if to != View::History {
            self.focus_sidebar(window, cx);
        }
        cx.notify();
    }

    /// What's in front, on GitHub: a commit, or a file at the cursor's line.
    pub(super) fn web_link(&self, cx: &App) -> anyhow::Result<String> {
        use crate::git::gh::{Spot, link};
        if let Some(TabKind::Commit(c)) = self.active.map(|a| &self.tabs[a].kind)
            && let c = c.read(cx)
            && c.compare.is_none()
        {
            return link(&c.root, Spot::Commit(&c.sha));
        }
        let Some(ed) = self.active_editor() else { anyhow::bail!("Open a file or a commit first") };
        let ed = ed.read(cx);
        let Some(path) = ed.path.clone() else { anyhow::bail!("This file isn't saved yet") };
        let root = self.repos.iter().map(|r| r.read(cx).root.clone()).filter(|r| path.starts_with(r)).max_by_key(|r| r.components().count());
        let Some(root) = root else { anyhow::bail!("This file isn't in a git repository") };
        let rel = crate::system::slashed(path.strip_prefix(&root)?);
        link(&root, Spot::File { rev: None, path: &rel, line: Some(ed.cursor_rc().0 + 1) })
    }
}
