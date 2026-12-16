//! Saving and restoring a project's windows, spaces, splits and files. A child of `workspace`.

use super::*;

impl Workspace {
    /// A space's splits and their files and terminals, as saved.
    pub(super) fn layout_snapshot(&self, layout: &Layout, panes: &[Pane], focused: usize, cx: &App) -> (crate::session::LayoutState, Vec<crate::session::PaneState>, usize) {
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
                                (None, Some(n)) => Some(ItemState::Untitled { n, text: e.buf.text(), row, col, kind: e.kind.clone().unwrap_or_default() }),
                                (None, None) => None,
                            }
                        }
                        TabKind::Terminal(t) => Some(ItemState::Terminal { cwd: t.read(cx).cwd.clone() }),
                        // A page beside its text comes back as a page of its own.
                        TabKind::Preview(v) if v.read(cx).rev.is_none() && v.read(cx).kind != preview::Kind::Diagram => Some(ItemState::Page { path: v.read(cx).path.clone(), y: v.read(cx).page_y() }),
                        TabKind::Pr(v) => Some(ItemState::Pr { root: v.read(cx).repo.read(cx).root.clone(), n: v.read(cx).number }),
                        TabKind::Db(v) => v.read(cx).session_state(cx).map(|(open, text)| ItemState::Db { open, text }),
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
    pub(super) fn space_parts(&self, i: usize) -> (&Layout, &[Pane], usize, Side, bool) {
        match self.spaces.get(i).and_then(|s| s.saved.as_ref()) {
            Some(st) if i != self.space => (&st.layout, st.panes.as_slice(), st.focused_pane, st.side, st.side_visible),
            _ => (&self.layout, self.panes.as_slice(), self.focused_pane, self.side, self.side_visible),
        }
    }

    pub(super) fn snapshot(&self, cx: &App) -> crate::session::Session {
        use crate::session::Session;
        let (l0, p0, f0, s0, v0) = self.space_parts(0);
        let (layout, panes, focused) = self.layout_snapshot(l0, p0, f0, cx);
        let spaces = (1..self.spaces.len())
            .map(|i| {
                let (l, p, f, side, vis) = self.space_parts(i);
                let (layout, panes, focused) = self.layout_snapshot(l, p, f, cx);
                crate::session::SpaceSession { name: self.spaces[i].name.clone(), color: self.spaces[i].color, layout, panes, focused, side: side_name(side).into(), side_visible: vis }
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
            window_color: self.shell.color,
            review_base: self.shell.review_base.clone(),
            closed: self.closed_tabs.clone(),
            side_w: self.side_w,
            folders: self.folders.iter().map(|f| f.read(cx).root.clone()).chain(self.held_folders.iter().cloned()).collect(),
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
        self.restore_session_with(true, window, cx);
    }

    /// `folders`: add the folders saved with it too; off, they're held for next time.
    pub fn restore_session_with(&mut self, folders: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_project {
            return;
        }
        let Some(saved) = crate::session::load(&self.root(cx)) else { return };
        self.shell.color = saved.window_color;
        self.shell.review_base = saved.review_base.clone();
        self.graph_scopes = saved.graph.clone();
        self.closed_tabs = saved.closed.iter().rev().take(30).rev().cloned().collect();
        self.apply_graph_scopes(cx);
        if folders {
            for dir in saved.folders.iter().filter(|d| d.is_dir()) {
                self.add_folder(dir.clone(), window, cx);
            }
        } else {
            self.held_folders = saved.folders.clone();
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
        // The other spaces, each rebuilt the same way, then the one that was shown.
        for sp in saved.spaces.iter().take(MAX_SPACES - 1) {
            let i = self.new_space(Some(sp.name.clone()), window, cx);
            self.spaces[i].color = sp.color;
            if !sp.panes.is_empty() {
                self.restore_layout(&sp.layout, &sp.panes, sp.focused, window, cx);
            }
            self.side = side_of(&sp.side);
            self.side_visible = sp.side_visible;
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
    pub(super) fn restore_layout(&mut self, layout: &crate::session::LayoutState, panes: &[crate::session::PaneState], focused: usize, window: &mut Window, cx: &mut Context<Self>) {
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
                    ItemState::File { path, row, col } if path.is_file() => {
                        self.open_text(path.clone(), None, false, window, cx);
                        if let Some(ed) = self.active_editor() {
                            let (row, col) = (*row, *col);
                            ed.update(cx, |ed, cx| ed.go_to(row, col, cx));
                        }
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    // A chat from before the agent was taken out: nothing to open.
                    ItemState::Agent { .. } => opened.push(None),
                    ItemState::Untitled { n, text, row, col, kind } => {
                        self.new_untitled(Some((*n, text.as_str(), *row, *col)), window, cx);
                        if let Some(ed) = self.active_editor().filter(|_| !kind.is_empty()) {
                            ed.update(cx, |ed, cx| ed.set_kind(kind, cx));
                        }
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Terminal { cwd } => {
                        let cwd = if cwd.is_dir() { cwd.clone() } else { self.root(cx) };
                        self.open_terminal_in(cwd, None, window, cx);
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Page { path, y } if path.is_file() => {
                        self.open_preview(path.clone(), None, false, false, window, cx);
                        if let Some(TabKind::Preview(v)) = self.active.map(|a| &self.tabs[a].kind) {
                            v.clone().update(cx, |v, _| v.restore_y(*y));
                        }
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Pr { root, n } if root.is_dir() => {
                        self.open_pr_tab(root.clone(), *n, false, window, cx);
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Db { open, text } => {
                        self.open_db(open.clone(), false, window, cx);
                        if let (Some(text), Some(TabKind::Db(v))) = (text, self.active.map(|a| &self.tabs[a].kind)) {
                            v.clone().update(cx, |v, cx| v.set_query(text, cx));
                        }
                        opened.push(self.active.map(|a| self.tabs[a].id));
                    }
                    ItemState::Api { open, draft } => {
                        self.open_api(open.clone(), false, window, cx);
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
}
