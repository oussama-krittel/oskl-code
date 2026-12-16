//! Panes (splits) and their tabs: adding, moving, closing, focusing, and drawing them. A child of `workspace`.

use super::*;

/// The height of a split's row of tabs.
const TABS_H: f32 = 34.;

impl Workspace {
    pub(super) fn pane(&self, id: usize) -> Option<&Pane> {
        self.panes.iter().find(|p| p.id == id)
    }

    pub(super) fn pane_mut(&mut self, id: usize) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| p.id == id)
    }

    pub(super) fn tab_ix(&self, id: usize) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub(super) fn pane_of_tab(&self, tab_id: usize) -> Option<usize> {
        self.panes.iter().find(|p| p.items.contains(&tab_id)).map(|p| p.id)
    }

    /// `active` mirrors the focused pane's visible item (index into `tabs`).
    pub(super) fn sync_active(&mut self) {
        self.active = self.pane(self.focused_pane).and_then(|p| p.active).and_then(|id| self.tab_ix(id));
    }

    pub(super) fn set_focused_pane(&mut self, id: usize) {
        if self.focused_pane != id {
            self.prev_pane = self.focused_pane;
            self.focused_pane = id;
        }
        self.sync_active();
    }

    pub(super) fn add_tab(&mut self, kind: TabKind, sub: Subscription, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        if self.pane(self.focused_pane).is_none() {
            self.focused_pane = self.panes[0].id;
        }
        // A preview item in this pane is replaced instead of piling up (one of its own mode).
        let mode = Self::tab_mode(&kind);
        self.leave_settings_for(mode);
        let old_preview = if preview {
            self.pane(self.focused_pane)
                .and_then(|p| p.items.iter().copied().find(|t| self.tab_ix(*t).is_some_and(|ix| self.tabs[ix].preview && Self::tab_mode(&self.tabs[ix].kind) == mode)))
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
    pub(super) fn drop_tab(&mut self, id: usize) {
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
            if let TabKind::Merge(m) = &removed.kind {
                self.merge_results.retain(|(v, _)| v != m);
            }
        }
        self.sync_active();
    }

    pub(super) fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.tabs.get(ix).map(|t| t.id) else { return };
        self.leave_settings_for(Self::tab_mode(&self.tabs[ix].kind));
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
                // It's in another space: go there (a file is open in one place only).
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
        self.follow_tab(ix);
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

    pub(super) fn can_split(&self, pane: usize) -> bool {
        self.layout.depth(pane).is_some_and(|d| d < MAX_SPLIT_DEPTH)
    }

    pub(super) fn split_limit_message(&mut self, cx: &mut Context<Self>) {
        self.flash("This split is already at the smallest size (1/8 of the window) — split a bigger one, or close/merge splits".into(), true, cx);
    }

    /// A new empty pane beside the focused one, focused; None at the split limit.
    pub(super) fn split_pane(&mut self, vertical: bool) -> Option<usize> {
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

    pub(super) fn split(&mut self, vertical: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.split_pane(vertical).is_none() {
            return self.split_limit_message(cx);
        }
        window.focus(&self.focus, cx);
        // A new pane asks what to show, like a fresh terminal split.
        self.open_cmd(CmdMode::Files, "", window, cx);
        self.flash("New pane — pick a file (Esc for an empty pane, ⌘T for a terminal)".into(), false, cx);
        cx.notify();
    }

    pub(super) fn close_pane(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn tab_dirty(&self, ix: usize, cx: &App) -> bool {
        match &self.tabs[ix].kind {
            TabKind::Editor(e) if e.read(cx).untitled.is_some() => !e.read(cx).buf.text().is_empty(),
            TabKind::Editor(e) => e.read(cx).buf.is_dirty(),
            TabKind::DiffEdit(d) => d.read(cx).right.read(cx).buf.is_dirty(),
            TabKind::Merge(m) => m.read(cx).result.read(cx).buf.is_dirty(),
            TabKind::Api(v) => v.read(cx).is_dirty(),
            TabKind::Db(v) => v.read(cx).has_changes(),
            _ => false,
        }
    }

    /// The nearest pane in a direction from the focused one, among those lined up with it.
    pub(super) fn neighbor(&self, dx: i32, dy: i32) -> Option<usize> {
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
    pub(super) fn adjacent(&self, dx: i32, dy: i32) -> Option<usize> {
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
    pub(super) fn wrap_target(&self, dx: i32, dy: i32) -> Option<usize> {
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
    pub(super) fn focus_dir(&mut self, dx: i32, dy: i32, window: &mut Window, cx: &mut Context<Self>) {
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

    /// ⌘⌥⇧ + arrow: move the shown item to the pane that way, or split off a new pane there.
    pub(super) fn move_item_dir(&mut self, dx: i32, dy: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tid) = self.pane(self.focused_pane).and_then(|p| p.active) else {
            return self.flash("Nothing to move in this pane".into(), true, cx);
        };
        match self.adjacent(dx, dy) {
            Some(target) => self.move_tab(tid, target, DropZone::Center, window, cx),
            None => self.move_tab(tid, self.focused_pane, DropZone::from_dir(dx, dy), window, cx),
        }
    }

    /// Moves an item into `target` (Center) or into a new split on one side of it.
    pub(super) fn move_tab(&mut self, tid: usize, target: usize, zone: DropZone, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn drop_file(&mut self, path: PathBuf, pane: usize, zone: DropZone, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Files dropped from outside the app: the first opens as `drop_file` says (in the pane,
    /// or a new one beside it), the rest in the same place; folders join the workspace.
    pub(super) fn drop_paths(&mut self, paths: Vec<PathBuf>, pane: usize, zone: DropZone, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_hint = None;
        // Pictures dropped on a Markdown page go into its text.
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

    pub(super) fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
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
            TabKind::Pr(v) => window.focus(&v.focus_handle(cx), cx),
            TabKind::Terminal(t) => window.focus(&t.read(cx).focus_target(cx), cx),
            TabKind::Merge(m) => window.focus(&m.read(cx).focus_target(cx), cx),
            TabKind::Preview(v) => window.focus(&v.read(cx).focus_target(cx), cx),
            TabKind::Db(v) => window.focus(&v.read(cx).focus_target(cx), cx),
            TabKind::Api(v) => window.focus(&v.read(cx).focus_target(cx), cx),
        }
    }

    pub(super) fn active_editor(&self) -> Option<Entity<Editor>> {
        match &self.tabs.get(self.active?)?.kind {
            TabKind::Editor(e) => Some(e.clone()),
            TabKind::DiffEdit(_) => self.diff_edit_right(self.active?),
            TabKind::Merge(m) => self.merge_results.iter().find(|(v, _)| v == m).map(|(_, e)| e.clone()),
            _ => None,
        }
    }

    pub(super) fn diff_edit_right(&self, ix: usize) -> Option<Entity<Editor>> {
        match &self.tabs.get(ix)?.kind {
            // The right side of an editable diff behaves exactly like a file editor.
            TabKind::DiffEdit(d) => self.diff_rights.iter().find(|(v, _)| v == d).map(|(_, e)| e.clone()),
            _ => None,
        }
    }

    pub(super) fn close_tab(&mut self, ix: usize, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        if self.tab_dirty(ix, cx) && !force {
            return self.ask_close_dirty(ix, window, cx);
        }
        let id = self.tabs[ix].id;
        let pane = self.pane_of_tab(id);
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

    /// Closing a tab with unsaved changes: Save (a file deleted meanwhile is written back) or
    /// Don't Save, as in VS Code; Cancel keeps it.
    pub(super) fn ask_close_dirty(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.tabs[ix].id;
        let editor = match &self.tabs[ix].kind {
            TabKind::Editor(e) => Some(e.clone()),
            TabKind::DiffEdit(d) => Some(d.read(cx).right.clone()),
            _ => None,
        };
        let api = match &self.tabs[ix].kind {
            TabKind::Api(v) => Some(v.clone()),
            _ => None,
        };
        let name = self.tab_name(&self.tabs[ix], cx);
        let gone = editor.as_ref().and_then(|e| e.read(cx).path.clone()).is_some_and(|p| !p.exists());
        let detail = match (gone, editor.is_some()) {
            (true, _) => "The file was deleted from disk. Save puts it back; Don't Save closes it and the changes are lost.".to_string(),
            (false, true) => "Your changes will be lost if you don't save them.".to_string(),
            (false, false) => "Its changes will be lost.".to_string(),
        };
        let buttons = if editor.is_some() || api.is_some() { vec!["Save".into(), "Don't Save".into()] } else { vec!["Don't Save".into()] };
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
                let (editor, api, me) = (editor.clone(), api.clone(), me.clone());
                // The dialog answers from inside the workspace: close once it's done.
                window.defer(cx, move |window, cx| {
                me.update(cx, |ws, cx| {
                    let Some(ix) = ws.tab_ix(id) else { return };
                    if answer == 0 && let Some(ed) = editor.clone().filter(|e| e.read(cx).untitled.is_some()) {
                        let close: Then = Box::new(move |ws, window, cx| {
                            if let Some(ix) = ws.tab_ix(id) {
                                ws.close_tab(ix, true, window, cx);
                            }
                        });
                        return ws.save_untitled_as(ed, Some(close), window, cx);
                    }
                    if let (0, Some(api)) = (answer, api) {
                        // It stays open when it asks where to save, or couldn't.
                        api.update(cx, |v, cx| v.save_request(window, cx));
                        if api.read(cx).is_dirty() {
                            return ws.activate(ix, window, cx);
                        }
                    }
                    if let (0, Some(ed)) = (answer, editor) {
                        // A deleted file's folder may be gone too.
                        if let Some(dir) = ed.read(cx).path.as_ref().and_then(|p| p.parent()) {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        if ed.read(cx).changed_on_disk() {
                            let close: Then = Box::new(move |ws, window, cx| {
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

    /// The project folder a tab is in: its file's repository, or the one a diff or review is of.
    pub(super) fn tab_root(&self, tab: &Tab, cx: &App) -> Option<PathBuf> {
        let in_repo = |p: &Path| self.repo_for(p, cx).read(cx).root.clone();
        Some(match &tab.kind {
            TabKind::Editor(e) => in_repo(e.read(cx).path.as_ref()?),
            TabKind::Preview(v) => in_repo(&v.read(cx).path),
            TabKind::Commit(c) => c.read(cx).root.clone(),
            TabKind::Diff(d) => d.read(cx).root.clone(),
            TabKind::DiffEdit(d) => d.read(cx).root.clone(),
            TabKind::Pr(v) => v.read(cx).repo.read(cx).root.clone(),
            TabKind::Git(v) => v.read(cx).repo.read(cx).root.clone(),
            _ => return None,
        })
    }

    /// The project a tab is in, by name, where it could be taken for another's: when the window
    /// has several repositories, a review tab (titled the same in each) always, a file only when
    /// another open tab has its name.
    pub(super) fn tab_repo(&self, tab: &Tab, cx: &App) -> Option<String> {
        if matches!(tab.kind, TabKind::Git(_)) || self.repos.iter().chain(&self.folders).map(|r| r.read(cx).root.clone()).collect::<std::collections::HashSet<_>>().len() < 2 {
            return None;
        }
        let root = self.tab_root(tab, cx)?;
        let review = matches!(tab.kind, TabKind::Commit(_) | TabKind::Diff(_) | TabKind::DiffEdit(_) | TabKind::Pr(_));
        let title = self.tab_title(tab, cx).0;
        let clash = || self.tabs.iter().any(|o| o.id != tab.id && self.tab_title(o, cx).0 == title && self.tab_root(o, cx).is_some_and(|r| r != root));
        (review || clash()).then(|| root.file_name().map(|n| n.to_string_lossy().to_string())).flatten()
    }

    /// The tab's title with its project in front where it's needed (lists of tabs, dialogs).
    pub(super) fn tab_name(&self, tab: &Tab, cx: &App) -> String {
        let title = self.tab_title(tab, cx).0;
        match self.tab_repo(tab, cx) {
            Some(repo) => format!("{repo} · {title}"),
            None => title,
        }
    }

    pub(super) fn tab_title(&self, tab: &Tab, cx: &App) -> (String, String, bool) {
        match &tab.kind {
            TabKind::Editor(e) => {
                let e = e.read(cx);
                if let Some(n) = e.untitled {
                    let name = format!("Untitled-{n}");
                    return (name.clone(), name, !e.buf.text().is_empty());
                }
                let name = e.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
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
            TabKind::Commit(c) => (c.read(cx).title(), String::new(), false),
            TabKind::Git(v) => (v.read(cx).title(cx), String::new(), false),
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
            // "api:<method>" draws the API icon in the method's color.
            TabKind::Api(v) => {
                let v = v.read(cx);
                let (title, _, dirty) = v.title(cx);
                (title, format!("api:{}", v.method().unwrap_or_default()), dirty)
            }
        }
    }

    /// ⌘⇧T: the file closed last, at its cursor and scroll; again for the one before.
    pub(super) fn reopen_closed_tab(&mut self, _: &ReopenClosedTab, window: &mut Window, cx: &mut Context<Self>) {
        while let Some((path, view)) = self.closed_tabs.pop() {
            if !path.is_file() {
                continue;
            }
            match view {
                Some(view) => {
                    self.open_text(path, None, false, window, cx);
                    if let Some(ed) = self.active_editor() {
                        ed.update(cx, |ed, cx| ed.restore_view(view, cx));
                    }
                }
                None => self.open_file(path, None, false, window, cx),
            }
            return;
        }
        self.flash("No closed tab to reopen".into(), false, cx);
    }

    pub(super) fn close_active(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.active {
            self.close_tab(a, false, window, cx);
        }
    }

    pub(super) fn cycle_buffer(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn navigate(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn nav_of(&self, tab: usize, cx: &App) -> Nav {
        let pos = self.tab_ix(tab).and_then(|ix| match &self.tabs[ix].kind {
            TabKind::Editor(e) => Some(e.read(cx).buf.sel.head),
            _ => None,
        });
        Nav { tab, pos }
    }

    /// ⌘1…⌘9: show the Nth item of the focused pane (⌘9 = last, like browsers).
    pub(super) fn show_buffer(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.pane(self.focused_pane) else { return };
        let Some(&tid) = (if n == usize::MAX { pane.items.last() } else { pane.items.get(n) }) else { return };
        if let Some(ix) = self.tab_ix(tid) {
            self.activate(ix, window, cx);
        }
    }

    pub(super) fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_buffer(1, window, cx);
    }

    pub(super) fn prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_buffer(-1, window, cx);
    }


    pub(super) fn render_layout(&self, node: &Layout, path: String, focused_area: bool, cx: &mut Context<Self>) -> AnyElement {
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
                let divider = ui::splitter(SharedString::from(format!("split-{path}")), vertical, self.dragging_split.as_deref() == Some(path.as_str()))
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

    /// A tab's right-click menu: Close, then its file's menu as in the explorer.
    fn open_tab_menu(&mut self, tid: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(ix) = self.tab_ix(tid) else { return };
        let mut items = vec![ui::pop_item("Close", "", move |ws: &mut Self, w, cx| {
            if let Some(ix) = ws.tab_ix(tid) {
                ws.close_tab(ix, false, w, cx);
            }
        })];
        if let Some(path) = self.tabs[ix].file(cx) {
            items.push(None);
            for item in self.tree.read(cx).menu_elsewhere(&path) {
                let path = path.clone();
                items.push(item.and_then(|(label, keys, act)| {
                    ui::pop_item(label, keys, move |ws: &mut Self, w, cx| {
                        // Their name is typed in the explorer.
                        if matches!(label, "New File…" | "New Folder…" | "Rename…") {
                            ws.show_files(&ShowFiles, w, cx);
                        }
                        ws.tree.update(cx, |t, cx| t.run_menu(path.clone(), act, w, cx));
                    })
                }));
            }
        }
        self.kind_menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }

    /// The row of tabs on top of a split: everything open in it, in ⌘1…⌘9 order. It scrolls
    /// sideways (a swipe, or the wheel) and keeps the one showing in view.
    fn render_tabs(&self, id: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pane = self.pane(id)?;
        let shown: Vec<usize> = pane.items.iter().copied().filter(|t| self.tab_ix(*t).is_some()).collect();
        if shown.is_empty() {
            return None;
        }
        let focused = id == self.focused_pane;
        let (handle, last) = self.shell.tab_rows.borrow_mut().entry(id).or_default().clone();
        if pane.active != last {
            if let Some(pos) = pane.active.and_then(|a| shown.iter().position(|t| *t == a)) {
                handle.scroll_to_item(pos);
            }
            self.shell.tab_rows.borrow_mut().insert(id, (handle.clone(), pane.active));
        }
        let wheel = handle.clone();
        let tabs = shown.into_iter().enumerate().filter_map(|(i, tid)| {
            let tab = &self.tabs[self.tab_ix(tid)?];
            let (title, icon_name, dirty) = self.tab_title(tab, cx);
            let repo = self.tab_repo(tab, cx);
            let active = pane.active == Some(tid);
            let path = match &tab.kind {
                TabKind::Editor(e) => e.read(cx).path.as_ref().map(|p| p.to_string_lossy().to_string()),
                _ => None,
            };
            let group = SharedString::from(format!("chip-{id}-{tid}"));
            let close = div()
                .id(SharedString::from(format!("chip-x-{id}-{tid}")))
                .debug_selector(move || format!("chip-x-{id}-{tid}"))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(16.))
                .rounded(theme::r_sm())
                .hover(|s| s.bg(theme::ghost_fill()))
                .tooltip(ui::tooltip("Close (⌘W · middle-click)"))
                .on_click(cx.listener(move |ws, _, w, cx| {
                    cx.stop_propagation();
                    if let Some(ix) = ws.tab_ix(tid) {
                        ws.close_tab(ix, false, w, cx);
                    }
                }))
                .child(ui::small_icon("close", theme::fg_dim()).size(px(10.)));
            // An unsaved one shows its dot where the close button is, until the pointer is there.
            let close = if dirty {
                div()
                    .relative()
                    .flex_none()
                    .size(px(16.))
                    .child(div().absolute().inset_0().flex().items_center().justify_center().group_hover(group.clone(), |s| s.opacity(0.)).child(div().size(px(7.)).rounded_full().bg(theme::warning())))
                    .child(close.absolute().inset_0().opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
                    .into_any_element()
            } else {
                close.when(!active, |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))).into_any_element()
            };
            Some(
                div()
                    .id(group.clone())
                    .debug_selector(move || if active { format!("chip-sel-{id}-{tid}") } else { format!("chip-{id}-{tid}") })
                    .group(group)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(26.))
                    .pl(px(8.))
                    .pr(px(5.))
                    .rounded(theme::r_md())
                    .text_size(theme::text_md())
                    .when(active, |d| d.bg(theme::ghost_fill()).text_color(if focused { theme::fg_bright() } else { theme::fg() }))
                    .when(!active, |d| d.text_color(theme::fg_dim()).hover(|s| s.bg(theme::ghost_hover()).text_color(theme::fg())))
                    .when(i < 9, |d| d.child(div().flex_none().text_size(theme::text_xs()).text_color(theme::fg_muted()).child(format!("{}", i + 1))))
                    .child(super::ws_chrome::tab_icon(&icon_name, matches!(tab.kind, TabKind::Terminal(_))))
                    // A database tab shows the color its connection is marked with.
                    .when_some(match &tab.kind { TabKind::Db(v) => v.read(cx).mark(), _ => None }, |d, c| d.child(div().flex_none().size(px(7.)).rounded_full().bg(theme::c(c))))
                    .when_some(repo, |d, r| d.child(div().flex_none().max_w(px(140.)).overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::MEDIUM).text_color(theme::accent_text()).child(r)))
                    .child(div().max_w(px(200.)).overflow_hidden().text_ellipsis().whitespace_nowrap().when(tab.preview, |d| d.italic()).child(title.clone()))
                    .child(close)
                    .when_some(path, |d, p| d.tooltip(ui::tooltip_text(p)))
                    .on_click(cx.listener(move |ws, _, w, cx| {
                        if let Some(ix) = ws.tab_ix(tid) {
                            ws.set_focused_pane(id);
                            ws.activate(ix, w, cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |ws, _, w, cx| {
                        if let Some(ix) = ws.tab_ix(tid) {
                            ws.close_tab(ix, false, w, cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        ws.open_tab_menu(tid, ev.position, cx);
                    }))
                    .on_drag(ui::DraggedItem { tab_id: tid, label: title }, |d: &ui::DraggedItem, _, _, cx| cx.new(|_| ui::DragChip(d.label.clone()))),
            )
        });
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(TABS_H))
                .px(px(6.))
                .border_b_1()
                .border_color(theme::border())
                .child(
                    div()
                        .id(SharedString::from(format!("chips-{id}")))
                        .debug_selector(move || format!("tab-row-{id}"))
                        .flex()
                        .flex_1()
                        .items_center()
                        .gap(px(2.))
                        .min_w_0()
                        .overflow_x_scroll()
                        .track_scroll(&handle)
                        .on_scroll(move |ev, window, cx| {
                            // An up/down wheel moves the row sideways (a sideways swipe already does).
                            let d = ev.delta.pixel_delta(window.line_height());
                            if d.y.abs() > d.x.abs() {
                                let off = wheel.offset();
                                let x = (off.x + d.y).clamp(-wheel.max_offset().x, gpui::px(0.));
                                if x != off.x {
                                    wheel.set_offset(point(x, off.y));
                                    cx.stop_propagation();
                                    window.refresh();
                                }
                            }
                        })
                        .children(tabs),
                )
                .into_any_element(),
        )
    }

    /// One pane: what it shows, and its mode line under it.
    pub(super) fn render_pane(&self, id: usize, focused_area: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(pane) = self.pane(id) else { return div().into_any_element() };
        let active_ix = pane.active.and_then(|t| self.tab_ix(t));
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
            Some(TabKind::Git(v)) => v.clone().into_any_element(),
            Some(TabKind::Pr(v)) => v.clone().into_any_element(),
            None if self.panes.len() == 1 => self.render_welcome(cx),
            None => self.render_start(id, cx),
        };
        let front = focused_area && id == self.focused_pane;
        self.card()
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
                ws.drop_file(d.path.clone(), id, zone, w, cx);
            }))
            // From Finder (or anywhere): files open where they're dropped, inside the
            // workspace or not; a folder is added to the workspace.
            .on_drag_move(cx.listener(move |ws, ev: &DragMoveEvent<gpui::ExternalPaths>, _, cx| ws.update_drop_hint(id, ev.bounds, ev.event.position, cx)))
            .on_drop(cx.listener(move |ws, d: &gpui::ExternalPaths, w, cx| {
                let zone = ws.drop_hint.filter(|(p, _)| *p == id).map(|(_, z)| z).unwrap_or(DropZone::Center);
                ws.drop_paths(d.paths().to_vec(), id, zone, w, cx);
            }))
            .children(self.render_tabs(id, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(content)
                    .when(self.find_target(cx).is_some_and(|p| p == id), |d| {
                        d.child(div().absolute().top(px(6.)).left(px(6.)).right(px(14.)).flex().justify_end().child(self.find.clone()))
                    }),
            )
            .child(self.render_modeline(id, cx))
            .when(id == self.focused_pane, |d| d.child(div().debug_selector(move || format!("pane-focus-line-{id}")).absolute().top_0().left_0().right_0().h(gpui::px(2.))
                // The split with the keyboard, among several: a line across its top.
                .when(front && self.panes.len() > 1, |d| d.bg(theme::accent()))))
            .when_some(self.drop_hint.filter(|(p, _)| *p == id && cx.has_active_drag()).map(|(_, z)| z), |d, zone| {
                // Shows where the drop lands: the whole pane, or the half that becomes a new split.
                let overlay = div().absolute().bg(theme::accent_soft()).border_2().border_color(theme::accent()).rounded(theme::r_lg());
                let overlay = match zone {
                    DropZone::Center => overlay.inset_0(),
                    DropZone::Left => overlay.top_0().bottom_0().left_0().w(relative(0.5)),
                    DropZone::Right => overlay.top_0().bottom_0().right_0().w(relative(0.5)),
                    DropZone::Top => overlay.left_0().right_0().top_0().h(relative(0.5)),
                    DropZone::Bottom => overlay.left_0().right_0().bottom_0().h(relative(0.5)),
                };
                d.child(overlay)
            })
            .into_any_element()
    }

    pub(super) fn update_drop_hint(&mut self, id: usize, bounds: Bounds<Pixels>, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if !bounds.contains(&pos) {
            if self.drop_hint.is_some_and(|(p, _)| p == id) {
                self.drop_hint = None;
                cx.notify();
            }
            return;
        }
        // On the tabs: into this split, not a new one above it.
        let on_tabs = pos.y - bounds.top() < px(TABS_H) && self.pane(id).is_some_and(|p| !p.items.is_empty());
        let hint = Some((id, if on_tabs { DropZone::Center } else { DropZone::at(bounds, pos) }));
        if self.drop_hint != hint {
            self.drop_hint = hint;
            cx.notify();
        }
    }
}
