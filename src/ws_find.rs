//! The find bar (⌘F) over an editor, a diff or a Markdown page. A child of `workspace`.

use super::*;
use crate::findbar::ReadOnly;

impl Workspace {
    pub(super) fn find_in_file(&mut self, _: &FindInFile, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(false, window, cx);
    }

    pub(super) fn find_replace_in_file(&mut self, _: &FindReplaceInFile, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(true, window, cx);
    }

    pub(super) fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A comparison searches all its files at once, from its own box.
        if let Some(TabKind::Commit(c)) = self.active.map(|ix| &self.tabs[ix].kind)
            && c.read(cx).compare.is_some()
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
            FindOn::Diff(d) => self.find.update(cx, |f, cx| f.open_read_only(ReadOnly::Diff(d), window, cx)),
            FindOn::Page(p) => self.find.update(cx, |f, cx| f.open_read_only(ReadOnly::Page(p), window, cx)),
            FindOn::Terminal(t) => self.find.update(cx, |f, cx| f.open_read_only(ReadOnly::Terminal(t), window, cx)),
        }
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn find_target(&self, cx: &App) -> Option<usize> {
        let (pane, on) = self.find_on.as_ref()?;
        let active = self.pane(*pane)?.active.and_then(|t| self.tab_ix(t))?;
        let ok = match (&self.tabs[active].kind, on) {
            (TabKind::Diff(d), FindOn::Diff(w)) => d.entity_id() == w.entity_id(),
            (TabKind::Preview(p), FindOn::Page(w)) => p.entity_id() == w.entity_id(),
            (TabKind::Terminal(t), FindOn::Terminal(w)) => t.entity_id() == w.entity_id(),
            (TabKind::Editor(e), FindOn::Editor(w)) => e.entity_id() == w.entity_id(),
            (TabKind::Api(v), FindOn::Editor(w)) => v.read(cx).answer_editor().is_some_and(|e| e.entity_id() == w.entity_id()),
            (TabKind::DiffEdit(_), FindOn::Editor(w)) => self.diff_edit_right(active).is_some_and(|e| e.entity_id() == w.entity_id()),
            (TabKind::Merge(m), FindOn::Editor(w)) => self.merge_results.iter().any(|(v, e)| v == m && e.entity_id() == w.entity_id()),
            _ => false,
        };
        ok.then_some(*pane)
    }

    pub(super) fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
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
}
