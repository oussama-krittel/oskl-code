//! Notes in the workspace: opening them in tabs, and keeping the list and open notes together.
//! A child of `workspace`.

use super::*;
use crate::notes::{self, NoteEvent, page::NotePage};

impl Workspace {
    /// The list shows this workspace's folders and the note in front.
    pub(super) fn sync_notes(&mut self, cx: &mut Context<Self>) {
        let roots = self.note_roots(cx);
        let front = match self.active.and_then(|ix| self.tabs.get(ix)).map(|t| &t.kind) {
            Some(TabKind::Note(v)) => Some(v.read(cx).path.clone()),
            _ => None,
        };
        self.notes_panel.update(cx, |p, cx| {
            p.set_projects(roots, cx);
            p.set_current(front, cx);
        });
    }

    /// A video in a note stops when the note's tab isn't the one shown.
    pub(super) fn quiet_notes(&mut self, cx: &mut Context<Self>) {
        for t in &self.tabs {
            if let TabKind::Note(v) = &t.kind
                && v.read(cx).is_playing()
                && !self.panes.iter().any(|p| p.active == Some(t.id))
            {
                v.clone().update(cx, |v, cx| v.stop_video(cx));
            }
        }
    }

    fn note_roots(&self, cx: &App) -> Vec<PathBuf> {
        if !self.has_project {
            return Vec::new();
        }
        self.api_roots(cx)
    }

    pub(super) fn open_note(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Note(v) if v.read(cx).path == path)) {
            return self.activate(ix, window, cx);
        }
        let home = notes::home_of(&path);
        let root = self.note_roots(cx).into_iter().find(|r| notes::of_project(r) == home).or_else(|| self.has_project.then(|| self.root(cx)));
        let view = cx.new(|cx| NotePage::new(path, root, window, cx));
        let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
        self.add_tab(TabKind::Note(view), sub, false, window, cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    pub(super) fn open_today(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_notes(window, cx);
        self.notes_panel.update(cx, |p, cx| p.open_today(cx));
    }

    pub(super) fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_notes(window, cx);
        self.notes_panel.update(cx, |p, cx| p.new_note(None, cx));
    }

    fn show_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_view(ws_views::View::Notes, window, cx);
        self.sync_notes(cx);
    }

    pub(super) fn note_event(&mut self, ev: NoteEvent, window: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<_> = self.tabs.iter().filter_map(|t| if let TabKind::Note(v) = &t.kind { Some((t.id, v.clone())) } else { None }).collect();
        match ev {
            NoteEvent::Open(p) => self.open_note(p, window, cx),
            NoteEvent::OpenFile(p) => self.open_file(p, None, false, window, cx),
            NoteEvent::Changed => self.notes_panel.update(cx, |p, cx| p.reload(cx)),
            NoteEvent::Say(t, err) => self.flash(t, err, cx),
            NoteEvent::Moved { from, to } => {
                for (_, v) in &open {
                    v.update(cx, |v, _| v.save_now());
                }
                // A day not written on yet has no file; a note just made always has.
                match if from.exists() { notes::rename(&from, &to) } else { Ok(()) } {
                    Ok(()) => {
                        for (_, v) in &open {
                            let at = v.read(cx).path.clone();
                            let new = at.strip_prefix(&from).map(|rest| if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) }).unwrap_or(at);
                            v.update(cx, |v, cx| v.moved(new, cx));
                        }
                    }
                    Err(e) => self.flash(format!("Couldn't rename it: {e}"), true, cx),
                }
                self.notes_panel.update(cx, |p, cx| p.reload(cx));
            }
            NoteEvent::Gone(p) => {
                for (id, v) in open {
                    if v.read(cx).path.starts_with(&p) {
                        // It isn't written again by closing.
                        v.update(cx, |v, _| v.forget());
                        if let Some(ix) = self.tab_ix(id) {
                            self.close_tab(ix, true, window, cx);
                        }
                    }
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
pub mod tests {
    use super::super::ui_tests::setup_with;
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};

    pub fn setup(cx: &mut TestAppContext) -> (Entity<Workspace>, PathBuf, &mut VisualTestContext) {
        std::fs::remove_dir_all(notes::base()).ok();
        let (ws, cx) = setup_with(cx, |_| {});
        let root = ws.read_with(cx, |ws, cx| ws.note_roots(cx)[0].clone());
        (ws, root, cx)
    }

    /// The note in front.
    pub fn note(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<NotePage> {
        ws.read_with(cx, |ws, _| match ws.active.map(|a| &ws.tabs[a].kind) {
            Some(TabKind::Note(v)) => v.clone(),
            _ => panic!("a note is in front"),
        })
    }

    pub fn open(ws: &Entity<Workspace>, cx: &mut VisualTestContext, p: &Path) {
        ws.update_in(cx, |ws, w, cx| {
            ws.show_notes(w, cx);
            ws.open_note(p.to_path_buf(), w, cx);
        });
        cx.run_until_parked();
    }

    impl Workspace {
        pub fn root_of(ws: &Entity<Workspace>, cx: &App) -> PathBuf {
            ws.read(cx).note_roots(cx)[0].clone()
        }

        pub fn show_note(&mut self, p: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
            self.show_notes(window, cx);
            self.open_note(p, window, cx);
        }

        pub fn front_file(&self, cx: &App) -> Option<PathBuf> {
            self.active_editor().and_then(|e| e.read(cx).path.clone())
        }
    }
}
