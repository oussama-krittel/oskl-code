//! Opening things in the stage: files, previews, diffs, commits, terminals, tables, requests, chats. A child of `workspace`.

use super::*;

impl Workspace {
    /// ⌘T: a terminal in the focused pane.
    pub(super) fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_terminal_view(None, window, cx);
    }

    pub(super) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn open_terminal_view(&mut self, command: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root(cx);
        self.open_terminal_in(root, command, window, cx);
    }

    pub(super) fn open_terminal_in(&mut self, root: PathBuf, command: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Opens a file the way it's best read: Markdown as a page (unless its text is open already,
    /// or a line of it is asked for), the rest as text or as what it is.
    pub fn open_file(&mut self, path: PathBuf, line: Option<usize>, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        let as_text = || self.tabs.iter().any(|t| matches!(&t.kind, TabKind::Editor(e) if e.read(cx).path.as_ref() == Some(&path)));
        if self.settings.markdown_pages && line.is_none() && preview::is_markdown(&path) && path.is_file() && !as_text() {
            self.recent.retain(|p| p != &path);
            self.recent.insert(0, path.clone());
            self.recent.truncate(30);
            return self.open_preview(path, None, false, preview, window, cx);
        }
        self.open_text(path, line, preview, window, cx);
    }

    /// Opens a file's text.
    pub fn open_text(&mut self, path: PathBuf, line: Option<usize>, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        if path.is_dir() {
            return self.flash(format!("{} is a folder", path.display()), true, cx);
        }
        // A SQLite file isn't text: its connection opens in the Databases panel.
        if crate::db::is_sqlite_file(&path) {
            return match crate::db::connection_for_sqlite_file(&path, self.db_roots(cx).into_iter().next()) {
                Ok(id) => self.handle_request(&Request::Db(crate::db_view::DbRequest::Changed { expand: Some(id) }), window, cx),
                Err(e) => self.flash(format!("Could not save the connection: {e}"), true, cx),
            };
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
            self.activate(ix, window, cx);
        } else {
            if !path.exists() {
                return self.flash(format!("No such file: {}", path.display()), true, cx);
            }
            let (editor, sub) = self.new_editor(&path, window, cx);
            self.add_tab(TabKind::Editor(editor.clone()), sub, preview, window, cx);
            self.after_new_editor(&path, editor, cx);
        }
        if let (Some(line), Some(ed)) = (line, self.active_editor()) {
            ed.update(cx, |ed, cx| ed.go_to(line.saturating_sub(1), 0, cx));
        }
    }

    /// An editor on `path` and its subscription, ready to be a tab.
    fn new_editor(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> (Entity<Editor>, Subscription) {
        let owner = self.repo_for(path, cx);
        let root = owner.read(cx).root.clone();
        let (blame, email) = (self.blame_default, owner.read(cx).user_email.clone());
        let editor = cx.new(|cx| {
            let mut ed = Editor::open(path.to_path_buf(), Some(root), cx);
            ed.blame_gutter = blame;
            ed.user_email = email;
            ed
        });
        let sub = self.editor_events(&editor, window, cx);
        (editor, sub)
    }

    fn after_new_editor(&mut self, path: &Path, editor: Entity<Editor>, cx: &mut Context<Self>) {
        crate::lsp::touch(&editor, cx);
        self.push_diagnostics(cx);
        self.check_file(path.to_path_buf(), cx);
        self.check_data_file(editor, Duration::ZERO, cx);
    }

    /// What a file editor's events do in the workspace (saved, conflicts, go to definition…).
    pub(super) fn editor_events(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe_in(editor, window, |ws, editor, ev: &EditorEvent, window, cx| match ev {

                EditorEvent::Changed => {
                    if let Some(tab) = ws.tabs.iter_mut().find(|t| matches!(&t.kind, TabKind::Editor(e) if e == editor)) {
                        tab.preview = false;
                    }
                    ws.schedule_autosave(editor.clone(), cx);
                    ws.check_data_file(editor.clone(), Duration::from_millis(250), cx);
                    crate::lsp::touch(editor, cx);
                    cx.notify();
                }
                EditorEvent::OpenCommit(sha) => ws.open_commit(sha.clone(), window, cx),
                EditorEvent::Saved => {
                    if let Some(p) = editor.read(cx).path.clone() {
                        crate::lsp::saved(&p, cx);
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
                EditorEvent::Notice(msg) => ws.flash(msg.clone(), false, cx),
                EditorEvent::OpenDiff => ws.open_changes_of(editor, window, cx),
                EditorEvent::CompareClipboard => ws.compare_clipboard_of(editor, window, cx),
                EditorEvent::QuerySql(sql) => ws.query_sql(sql.clone(), window, cx),
                EditorEvent::OpenInApi(url) => {
                    let req = crate::api::Request { url: url.clone(), name: url.clone(), ..Default::default() };
                    ws.open_api(crate::api_view::ApiOpen::New { coll: None, folder: None, req: Some(Box::new(req)) }, false, window, cx);
                }
                EditorEvent::Cancel if ws.shell.zen => ws.set_zen(false, window, cx),
                _ => {}
        })
    }

    /// ⌘N: a new file, not saved anywhere yet ("Untitled-N"). It stays with this folder (in its
    /// session, through quitting) until it's saved somewhere or closed.
    pub(super) fn new_untitled(&mut self, saved: Option<(usize, &str, usize, usize)>, window: &mut Window, cx: &mut Context<Self>) {
        let n = saved.map(|(n, ..)| n).unwrap_or_else(|| {
            1 + self.tabs.iter().filter_map(|t| match &t.kind {
                TabKind::Editor(e) => e.read(cx).untitled,
                _ => None,
            }).max().unwrap_or(0)
        });
        let editor = cx.new(|cx| {
            let mut ed = Editor::new(crate::editor::EditorMode::Full, cx);
            ed.untitled = Some(n);
            if let Some((_, text, row, col)) = saved {
                ed.set_text(text, cx);
                ed.go_to(row, col, cx);
            }
            ed
        });
        let sub = self.editor_events(&editor, window, cx);
        self.add_tab(TabKind::Editor(editor), sub, false, window, cx);
        cx.notify();
    }

    /// ⌘S on a new file: asks where to save it, then it's that file (its type read from its name).
    /// `then` runs once it's written (closing it, after "Save" when closing).
    pub(super) fn save_untitled_as(&mut self, editor: Entity<Editor>, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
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

    /// ⇧⌘V: the rendered Markdown / SVG in this pane, or back to its text from a preview.
    pub(super) fn toggle_preview(&mut self, _: &TogglePreview, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        match &self.tabs[ix].kind {
            TabKind::Editor(e) => {
                let e = e.clone();
                let root = self.root(cx);
                let Some(path) = e.read(cx).preview_path(&root).filter(|p| preview::has_preview(p)) else {
                    return self.flash("Preview is for Markdown and SVG files".into(), false, cx);
                };
                self.open_preview(path, Some(e), false, false, window, cx);
            }
            TabKind::Preview(v) => {
                let (src, path) = (v.read(cx).source.clone(), v.read(cx).path.clone());
                // The text opens where the page was being read.
                let line = (v.read(cx).kind == preview::Kind::Markdown).then(|| v.read(cx).top_line());
                let open = |t: &Tab| matches!(&t.kind, TabKind::Editor(e) if src.as_ref() == Some(e) || e.read(cx).path.as_ref() == Some(&path));
                match self.tabs.iter().position(open) {
                    Some(i) => {
                        self.activate(i, window, cx);
                        if let (Some(line), Some(ed)) = (line, self.active_editor()) {
                            ed.update(cx, |ed, cx| ed.go_to(line, 0, cx));
                        }
                    }
                    // Opened as a preview (or its editor closed since): this tab becomes the file's text.
                    None if preview::has_preview(&path) && path.is_file() => {
                        let (editor, sub) = self.new_editor(&path, window, cx);
                        let tab = &mut self.tabs[ix];
                        (tab.kind, tab._sub, tab.preview) = (TabKind::Editor(editor.clone()), sub, false);
                        self.activate(ix, window, cx);
                        self.after_new_editor(&path, editor.clone(), cx);
                        if let Some(line) = line {
                            editor.update(cx, |ed, cx| ed.go_to(line, 0, cx));
                        }
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }

    /// ⌃⌘V (or ⌘K V): the preview in the split to the right (made if there's none); typing stays here.
    pub(super) fn preview_to_side(&mut self, _: &PreviewToSide, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let TabKind::Editor(e) = &self.tabs[ix].kind else { return };
        let e = e.clone();
        let root = self.root(cx);
        let Some(path) = e.read(cx).preview_path(&root).filter(|p| preview::has_preview(p)) else {
            return self.flash("Preview is for Markdown and SVG files".into(), false, cx);
        };
        self.open_preview(path, Some(e), true, false, window, cx);
    }

    /// Opens a preview here, or (`side`) in the split to the right with the keyboard left where
    /// it was. A preview of the same file and source already open is shown instead.
    /// A file (repo-relative) rendered as it is in a revision, its tab named with the revision.
    pub(super) fn open_rev_preview(&mut self, rev: Rev, path: String, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.git_root(cx);
        let Some(file) = git::rev_file(&root, &rev, &path) else {
            return self.flash(format!("{path} isn't in {}", rev.label()), true, cx);
        };
        let label = (rev != Rev::Working).then(|| rev.label());
        self.open_preview(file.clone(), None, false, preview, window, cx);
        if let Some(TabKind::Preview(v)) = self.tabs.iter().map(|t| &t.kind).find(|k| matches!(k, TabKind::Preview(v) if v.read(cx).path == file && v.read(cx).source.is_none() && v.read(cx).kind != preview::Kind::Diagram)) {
            v.update(cx, |v, cx| {
                v.rev = label;
                cx.notify();
            });
        }
    }

    /// Working-tree diffs (index ↔ working tree) of files that no longer differ there are
    /// empty: they close, and if one was in front, the next file still to stage opens.
    pub(super) fn close_emptied_diffs(&mut self, root: PathBuf, paths: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let emptied = |spec: &DiffSpec, at: &Path| at == root && spec.left == Rev::Index && matches!(spec.right, Rev::Working | Rev::Empty) && paths.contains(&spec.path);
        let gone: Vec<usize> = (0..self.tabs.len())
            .filter(|&ix| match &self.tabs[ix].kind {
                TabKind::DiffEdit(v) => emptied(&v.read(cx).spec, &v.read(cx).root),
                TabKind::Diff(v) => emptied(&v.read(cx).spec, &v.read(cx).root),
                _ => false,
            })
            .collect();
        let Some(front) = self.active.filter(|a| gone.contains(a)) else {
            // Not in front: close them quietly (an edited one stays, it still has something to save).
            for &ix in gone.iter().rev() {
                if !self.tab_dirty(ix, cx) {
                    self.close_tab(ix, true, window, cx);
                }
            }
            return;
        };
        let path = match &self.tabs[front].kind {
            TabKind::DiffEdit(v) => v.read(cx).spec.path.clone(),
            TabKind::Diff(v) => v.read(cx).spec.path.clone(),
            _ => return,
        };
        for &ix in gone.iter().rev() {
            if !self.tab_dirty(ix, cx) {
                self.close_tab(ix, true, window, cx);
            }
        }
        self.git_panel.update(cx, |p, cx| p.open_next_after(&root, &path, cx));
    }

    pub(super) fn open_preview(&mut self, path: PathBuf, source: Option<Entity<Editor>>, side: bool, preview_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.focused_pane;
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Preview(v) if v.read(cx).path == path && v.read(cx).source == source && v.read(cx).kind != preview::Kind::Diagram)) {
            let tid = self.tabs[ix].id;
            // Shown again from its text: where the cursor is.
            if let (Some(ed), TabKind::Preview(v)) = (&source, &self.tabs[ix].kind) {
                let row = ed.read(cx).cursor_rc().0;
                v.clone().update(cx, |v, cx| v.show_line(row, cx));
            }
            // Asked for beside but it's open here (shown in place before): move it beside.
            if side && self.pane_of_tab(tid) == Some(from) {
                match self.neighbor(1, 0) {
                    Some(p) => self.move_tab(tid, p, DropZone::Center, window, cx),
                    None => self.move_tab(tid, from, DropZone::Right, window, cx),
                }
                self.set_focused_pane(from);
                self.sync_active();
                self.focus_active(window, cx);
                return cx.notify();
            }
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

    /// A Mermaid diagram of the page `path` in a tab of its own (the one it already has, if any).
    pub(super) fn open_diagram(&mut self, path: PathBuf, src: String, window: &mut Window, cx: &mut Context<Self>) {
        let open = |t: &Tab| matches!(&t.kind, TabKind::Preview(v) if v.read(cx).kind == preview::Kind::Diagram && v.read(cx).path == path && v.read(cx).diagram == src);
        if let Some(ix) = self.tabs.iter().position(open) {
            return self.activate(ix, window, cx);
        }
        let view = cx.new(|cx| PreviewView::diagram(path, src, window, cx));
        let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
        self.add_tab(TabKind::Preview(view), sub, false, window, cx);
    }

    /// The folders whose Workspace connections show, the first being where new ones are saved.
    pub(super) fn db_roots(&self, cx: &App) -> Vec<PathBuf> {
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
    pub(super) fn api_roots(&self, cx: &App) -> Vec<PathBuf> {
        self.db_roots(cx)
    }

    /// Opens an API tab (or shows the one already showing the same thing).
    pub(super) fn open_api(&mut self, open: crate::api_view::ApiOpen, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Api(v) if v.read(cx).shows(&open))) {
            if !preview {
                self.tabs[ix].preview = false;
            }
            return self.activate(ix, window, cx);
        }
        // A preview with unsaved edits is kept, not replaced.
        if preview && let Some(pane) = self.pane(self.focused_pane) {
            let keep: Vec<usize> = pane.items.iter().filter_map(|t| self.tab_ix(*t)).filter(|ix| self.tabs[*ix].preview && matches!(&self.tabs[*ix].kind, TabKind::Api(v) if v.read(cx).is_dirty())).collect();
            for ix in keep {
                self.tabs[ix].preview = false;
            }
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
        self.add_tab(TabKind::Api(view), sub, preview, window, cx);
        cx.notify();
    }

    /// SQL picked in code: a query tab with it, on the connection queried last (else the first).
    pub(super) fn query_sql(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        let conns: Vec<String> = self.db_panel.read(cx).conns().iter().map(|c| c.id.clone()).collect();
        let conn = crate::db_view::history::read().into_iter().map(|e| e.conn).find(|c| conns.contains(c)).or_else(|| conns.first().cloned());
        let Some(conn) = conn else {
            return self.flash("Add a database connection first (Data, then +)".into(), true, cx);
        };
        self.open_db(crate::db_view::Open::Query { conn, path: Vec::new() }, false, window, cx);
        if let Some(TabKind::Db(v)) = self.active.map(|a| &self.tabs[a].kind) {
            v.clone().update(cx, |v, cx| v.set_query(&sql, cx));
        }
    }

    /// Opens a database tab (or shows the one already showing the same thing).
    pub(super) fn open_db(&mut self, open: crate::db_view::Open, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn open_definition(&mut self, t: crate::definition::Target, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn open_diff(&mut self, spec: DiffSpec, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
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
            let blame = self.blame_default;
            let view = cx.new(|cx| DiffEditView::new(root, spec, email, blame, window, cx));
            let right = view.read(cx).right.clone();
            self.diff_rights.push((view.clone(), right.clone()));
            let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
            let sub2 = cx.subscribe_in(&right, window, |ws, editor, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Changed => {
                    if let Some(tab) = ws.tabs.iter_mut().find(|t| matches!(&t.kind, TabKind::DiffEdit(d) if &d.read(cx).right == editor)) {
                        tab.preview = false;
                    }
                    ws.schedule_autosave(editor.clone(), cx);
                    ws.check_data_file(editor.clone(), Duration::from_millis(250), cx);
                    crate::lsp::touch(editor, cx);
                    cx.notify();
                }
                EditorEvent::OpenCommit(sha) => ws.open_commit(sha.clone(), window, cx),
                EditorEvent::Saved => {
                    if let Some(p) = editor.read(cx).path.clone() {
                        crate::lsp::saved(&p, cx);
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
                EditorEvent::Notice(msg) => ws.flash(msg.clone(), false, cx),
                EditorEvent::Cancel if ws.shell.zen => ws.set_zen(false, window, cx),
                _ => {}
            });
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

    pub(super) fn open_commit(&mut self, sha: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Commit(c) if c.read(cx).sha == sha)) {
            return self.activate(ix, window, cx);
        }
        let root = self.git_root(cx);
        let (font, email) = (self.font_size, self.git.read(cx).user_email.clone());
        let view = cx.new(|cx| {
            let mut v = CommitView::new(root, sha, cx);
            v.font_size = font;
            v.email = email;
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
    pub(super) fn open_git_tab(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn open_pr_tab(&mut self, root: PathBuf, n: u64, preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Pr(v) if v.read(cx).number == n && v.read(cx).repo.read(cx).root == root)) {
            if !preview {
                self.tabs[ix].preview = false;
            }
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
        self.add_tab(TabKind::Pr(view), sub, preview, window, cx);
    }

    /// "Resolve in Merge Editor" for a conflicted file.
    pub(super) fn open_merge_editor(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo_for(&path, cx).read(cx).root.clone();
        let Ok(rel) = path.strip_prefix(&root).map(|r| r.to_string_lossy().to_string()) else { return };
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Merge(m) if m.read(cx).rel == rel)) {
            return self.activate(ix, window, cx);
        }
        // Save the plain editor first so the merge editor starts from what's on disk.
        if let Some(ed) = self.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Editor(e) if e.read(cx).path.as_ref() == Some(&path) => Some(e.clone()),
            _ => None,
        }) && ed.read(cx).buf.is_dirty()
        {
            if let Err(e) = ed.update(cx, |e, cx| e.save(cx)) {
                return self.flash(format!("Save it first: {e}"), true, cx);
            }
        }
        let view = cx.new(|cx| crate::merge_view::MergeView::new(path, rel, root, cx));
        let result = view.read(cx).result.clone();
        self.merge_results.push((view.clone(), result));
        let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
        self.add_tab(TabKind::Merge(view), sub, false, window, cx);
    }

    /// Compare on a conflict: current (ours) vs incoming (theirs) for the whole file.
    pub(super) fn compare_conflict(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.repo_for(&path, cx);
        self.git = owner.clone();
        let root = owner.read(cx).root.clone();
        let Ok(rel) = path.strip_prefix(&root).map(|r| r.to_string_lossy().to_string()) else { return };
        let spec = DiffSpec { path: rel, old_path: None, left: Rev::Stage(2), right: Rev::Stage(3), back: None };
        self.open_diff(spec, false, window, cx);
    }

    /// Stages a file whose conflicts are gone (VS Code marks it resolved on save).
    pub(super) fn stage_resolved(&mut self, rel: String, cx: &mut Context<Self>) {
        let msg = format!("Marked {} as resolved", ui::file_name(&rel));
        self.git.update(cx, |r, cx| r.run_op("Mark resolved", cx, move |root| git::stage(root, &[rel]).map(|_| msg)));
    }

    /// The branch the changes being worked on are reviewed against: the one picked last, else the
    /// default one (as GitHub has it, when that's the branch checked out).
    pub(super) fn review_base(&self, cx: &App) -> String {
        if let Some(b) = &self.shell.review_base {
            return b.clone();
        }
        let current = self.git.read(cx).status.branch.clone().unwrap_or_default();
        let has = |b: &str| self.branches.iter().any(|x| x == b);
        let main = ["main", "master", "develop"].into_iter().find(|b| has(b)).unwrap_or("main");
        let remote = format!("origin/{main}");
        if current == main && has(&remote) { remote } else { main.to_string() }
    }

    /// Everything changed here since it split from `review_base`, committed or not, to review.
    pub(super) fn review_against(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The branches of the repository in use (it may have just changed).
        self.branches = crate::git::branches(&self.git_root(cx));
        let base = self.review_base(cx);
        self.open_compare(base, crate::git::WORK.into(), window, cx);
    }

    /// What's in front, on GitHub: a commit, or a file at the cursor's line.
    pub(super) fn web_link(&self, cx: &App) -> anyhow::Result<String> {
        use crate::git::gh::{Spot, link};
        if let Some(TabKind::Commit(c)) = self.active.map(|a| &self.tabs[a].kind)
            && let c = c.read(cx)
            && c.compare.is_none()
            && c.create.is_none()
        {
            return link(&c.root, Spot::Commit(&c.sha));
        }
        let Some(ed) = self.active_editor() else { anyhow::bail!("Open a file or a commit first") };
        let ed = ed.read(cx);
        let Some(path) = ed.path.clone() else { anyhow::bail!("This file isn't saved yet") };
        let root = self.repos.iter().map(|r| r.read(cx).root.clone()).filter(|r| path.starts_with(r)).max_by_key(|r| r.components().count());
        let Some(root) = root else { anyhow::bail!("This file isn't in a git repository") };
        let rel = path.strip_prefix(&root)?.to_string_lossy().to_string();
        link(&root, Spot::File { rev: None, path: &rel, line: Some(ed.cursor_rc().0 + 1) })
    }

    pub(super) fn pick_review_base(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.compare_from = Some(crate::git::WORK.into());
        self.open_cmd(CmdMode::CompareTo, "", window, cx);
    }

    pub(super) fn open_compare(&mut self, base: String, other: String, window: &mut Window, cx: &mut Context<Self>) {
        let key = crate::commit_view::compare_key(&base, &other);
        let root = self.git_root(cx);
        // The same branches in another repository are another review.
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Commit(c) if c.read(cx).sha == key && c.read(cx).create.is_none() && c.read(cx).root == root)) {
            return self.activate(ix, window, cx);
        }
        let (font, email) = (self.font_size, self.repo.read(cx).user_email.clone());
        let view = cx.new(|cx| {
            let mut v = CommitView::new_compare(root, base, other, cx);
            v.font_size = font;
            v.email = email;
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
        self.add_tab(TabKind::Commit(view), sub, false, window, cx);
    }

    /// The form for a pull request from the current branch into the default one (its tab if
    /// open); once opened, the pull request's review takes its place.
    pub(super) fn open_new_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Commit(c) if c.read(cx).create.is_some())) {
            return self.activate(ix, window, cx);
        }
        let root = self.git_root(cx);
        // From the branch checked out, into the default one; on the default branch (or none),
        // the form opens with the branch to propose still to choose.
        let base = git::gh::default_branch(&root);
        let head = self.git.read(cx).status.branch.clone().filter(|h| *h != base).unwrap_or_default();
        let (font, email) = (self.font_size, self.repo.read(cx).user_email.clone());
        let view = cx.new(|cx| {
            let mut v = CommitView::new_pr(root.clone(), base, head, cx);
            v.font_size = font;
            v.email = email;
            v
        });
        let sub = Subscription::join(
            cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx)),
            cx.subscribe_in(&view, window, move |ws, view, ev: &crate::commit_view::PrCreated, window, cx| {
                if let Some(ix) = ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Commit(c) if c == view)) {
                    ws.close_tab(ix, true, window, cx);
                }
                ws.flash(format!("Opened pull request #{}", ev.0), false, cx);
                ws.pr_panel.update(cx, |p, cx| p.reload(cx));
                ws.git_panel.update(cx, |p, cx| p.refs.update(cx, |r, cx| r.load_prs(cx)));
                ws.open_pr_tab(root.clone(), ev.0, false, window, cx);
            }),
        );
        self.add_tab(TabKind::Commit(view), sub, false, window, cx);
    }
}
