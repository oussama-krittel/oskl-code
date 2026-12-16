//! Checks: saving, formatting, linting, type checking and the problems they find. A child of `workspace`.

use super::*;

impl Workspace {
    /// After saving: a conflicted file with no markers left gets staged.
    pub(super) fn after_save(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path.clone() else { return };
        let owner = self.repo_for(&path, cx);
        let root = owner.read(cx).root.clone();
        let Ok(rel) = path.strip_prefix(&root).map(|r| r.to_string_lossy().to_string()) else { return };
        let conflicted = owner.read(cx).status.conflicts.iter().any(|c| c.path == rel);
        if conflicted && editor.update(cx, |e, _| {
            e.refresh_conflicts();
            e.conflicts.is_empty()
        }) {
            let msg = format!("Marked {} as resolved", ui::file_name(&rel));
            owner.update(cx, |r, cx| r.run_op("Mark resolved", cx, move |root| git::stage(root, &[rel]).map(|_| msg)));
        }
    }

    pub(super) fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ed) = self.active_editor().filter(|e| e.read(cx).untitled.is_some()) {
            return self.save_untitled_as(ed, None, window, cx);
        }
        let format = self.settings.format_on_save;
        self.save_active(format, cx);
    }

    /// ⌘S: format with the project's formatter (when there is one), then save.
    /// Autosave never formats, so text doesn't jump around while typing.
    pub(super) fn save_active(&mut self, format: bool, cx: &mut Context<Self>) {
        let Some(ed) = self.active_editor() else { return };
        let path = ed.read(cx).path.clone();
        let (Some(path), true) = (path.filter(|p| tools::formats_on_save(p)), format) else { return self.finish_save(ed, cx) };
        let root = self.root(cx);
        let text = ed.read(cx).text();
        let version = ed.read(cx).buf.version();
        let input = text.clone();
        let task = cx.background_executor().spawn(async move { tools::format(&root, &path, &input) });
        self.format_save_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |ws, cx| {
                // Only apply if nothing was typed meanwhile; formatting is one undo step.
                if let Ok((formatted, _)) = result
                    && formatted != text
                    && ed.read(cx).buf.version() == version
                {
                    ed.update(cx, |e, cx| e.apply_format(&formatted, cx));
                }
                ws.finish_save(ed, cx);
            })
            .ok();
        }));
    }

    pub(super) fn finish_save(&mut self, ed: Entity<Editor>, cx: &mut Context<Self>) {
        if ed.read(cx).changed_on_disk() {
            return self.ask_overwrite(ed, None, cx);
        }
        match ed.update(cx, |ed, cx| ed.save(cx)) {
            Ok(()) => {
                let name = ed.read(cx).path.as_ref().map(|p| self.rel(p, cx)).unwrap_or_default();
                self.flash(format!("Saved {name}"), false, cx);
                if let Some(p) = ed.read(cx).path.clone() {
                    self.repo_for(&p, cx).update(cx, |r, cx| r.refresh_status(cx));
                }
            }
            Err(e) => self.flash(format!("Save failed: {e}"), true, cx),
        }
    }

    /// Another program wrote the file since it was read here: whose version stays. `then` runs
    /// once it's settled (closing the tab, after "Save" when closing).
    pub(super) fn ask_overwrite(&mut self, ed: Entity<Editor>, then: Option<Then>, cx: &mut Context<Self>) {
        let name = ed.read(cx).path.as_ref().map(|p| self.rel(p, cx)).unwrap_or_default();
        let me = cx.entity().downgrade();
        let then = Rc::new(RefCell::new(then));
        let ask = crate::dialog::Ask {
            title: format!("{name} was changed by another program"),
            detail: "Keep Mine replaces it with your text here. Use Theirs loads what is in the file now; ⌘Z then brings your text back.".into(),
            buttons: vec!["Use Theirs".into(), "Keep Mine".into()],
            danger: false,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |answer, window, cx| {
                let (ed, me, then) = (ed.clone(), me.clone(), then.clone());
                window.defer(cx, move |window, cx| {
                    me.update(cx, |ws, cx| {
                        if answer == 0 {
                            ed.update(cx, |e, cx| e.reload(cx));
                        } else if let Err(e) = ed.update(cx, |e, cx| e.save_over(cx)) {
                            return ws.flash(format!("Save failed: {e}"), true, cx);
                        } else {
                            ws.flash(format!("Saved {}", ed.read(cx).path.as_ref().map(|p| ws.rel(p, cx)).unwrap_or_default()), false, cx);
                        }
                        if let Some(then) = then.borrow_mut().take() {
                            then(ws, window, cx);
                        }
                    })
                    .ok();
                });
            }),
        };
        // Asked from places without the window (a save after formatting).
        self.pending_ask = Some(ask);
        cx.notify();
    }

    pub(super) fn format_file(&mut self, _: &FormatFile, _: &mut Window, cx: &mut Context<Self>) {
        // In a query tab: the SQL in its editor.
        if let Some(TabKind::Db(v)) = self.active.and_then(|a| self.tabs.get(a)).map(|t| &t.kind) {
            return match v.clone().update(cx, |v, cx| v.format_sql(cx)) {
                Ok(()) => self.flash("Formatted the SQL".into(), false, cx),
                Err(e) => self.flash(e, true, cx),
            };
        }
        let Some(ed) = self.active_editor() else { return self.flash("Open a file to format it".into(), true, cx) };
        let (Some(path), text) = (ed.read(cx).path.clone(), ed.read(cx).text()) else { return };
        let root = self.root(cx);
        let task = cx.background_executor().spawn(async move { tools::format(&root, &path, &text) });
        self.flash("Formatting…".into(), false, cx);
        self.tool_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |ws, cx| match result {
                Ok((formatted, tool)) => {
                    ed.update(cx, |ed, cx| ed.apply_format(&formatted, cx));
                    ws.flash(format!("Formatted with {tool}"), false, cx);
                }
                Err(e) => {
                    let first = e.lines().next().unwrap_or("").to_string();
                    ws.show_output("format".into(), &e, true, cx);
                    ws.flash(first, true, cx);
                }
            })
            .ok();
        }));
    }

    pub(super) fn lint(&mut self, whole_project: bool, cx: &mut Context<Self>) {
        let root = self.root(cx);
        let target = if whole_project { None } else { self.active_editor().and_then(|e| e.read(cx).path.clone()) };
        if let Some(ed) = self.active_editor()
            && ed.read(cx).buf.is_dirty()
        {
            ed.update(cx, |e, cx| e.save(cx)).ok();
        }
        self.flash("Linting…".into(), false, cx);
        let task = cx.background_executor().spawn(async move { tools::lint(&root, target.as_deref()) });
        self.tool_task = Some(cx.spawn(async move |this, cx| {
            let out = task.await;
            this.update(cx, |ws, cx| {
                let text = format!("{}{}", out.stdout, out.stderr);
                let problems = text.lines().filter(|l| util::parse_location(l).is_some() || l.trim_start().split(':').next().is_some_and(|n| n.parse::<usize>().is_ok())).count();
                ws.show_output(out.tool.clone(), &text, !out.ok, cx);
                ws.flash(if out.ok && problems == 0 { format!("{}: no problems", out.tool) } else { format!("{}: {problems} problem lines", out.tool) }, !out.ok, cx);
            })
            .ok();
        }));
    }

    /// Auto save: one second after the last edit, like VS Code's "afterDelay".
    pub(super) fn schedule_autosave(&mut self, editor: Entity<Editor>, cx: &mut Context<Self>) {
        if !self.settings.autosave || !editor.read(cx).buf.is_dirty() || editor.read(cx).path.is_none() {
            return;
        }
        let id = editor.entity_id();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1000)).await;
            this.update(cx, |ws, cx| {
                ws.autosave_tasks.remove(&id);
                if !ws.settings.autosave || !editor.read(cx).buf.is_dirty() {
                    return;
                }
                match editor.update(cx, |e, cx| e.save(cx)) {
                    Ok(()) => {
                        if let Some(p) = editor.read(cx).path.clone() {
                            ws.repo_for(&p, cx).update(cx, |r, cx| r.refresh_status(cx));
                        }
                    }
                    Err(e) => ws.flash(format!("Not auto saved: {e}"), true, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.autosave_tasks.insert(id, task);
    }

    /// Lints a saved/opened file, and type-checks its TypeScript project.
    pub(super) fn check_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if std::env::var_os("OSKL_DEBUG").is_some() {
            eprintln!("[oskl] check_file {} (checks on: {})", path.display(), self.settings.checks);
        }
        if !self.settings.checks || crate::diagnostics::is_dependency(&path) {
            return;
        }
        let root = self.root(cx);
        let (r, p) = (root.clone(), path.clone());
        let task = cx.background_executor().spawn(async move { crate::diagnostics::lint_file(&r, &p) });
        let key = path.clone();
        self.lint_tasks.insert(
            key.clone(),
            cx.spawn(async move |this, cx| {
                let result = task.await;
                if std::env::var_os("OSKL_DEBUG").is_some() {
                    eprintln!("[oskl] lint {}: {:?}", key.display(), result.as_ref().map(|r| r.as_ref().map(|(t, d)| (t.clone(), d.len()))));
                }
                this.update(cx, |ws, cx| {
                    ws.lint_tasks.remove(&key);
                    match result {
                        Some(Ok((_, diags))) => {
                            let key = key.canonicalize().unwrap_or(key.clone());
                            ws.lint_diags.insert(key, diags);
                            ws.push_diagnostics(cx);
                        }
                        Some(Err(e)) => ws.flash(e, true, cx),
                        None => {}
                    }
                })
                .ok();
            }),
        );
        if crate::diagnostics::is_typescript(&path) {
            self.typecheck(path, cx);
        }
    }

    /// JSON / YAML: checked as you type (built in, no tools needed).
    pub(super) fn check_data_file(&mut self, editor: Entity<Editor>, delay: Duration, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path.clone() else { return };
        let Some(kind) = crate::datafiles::kind(&path) else { return };
        let id = editor.entity_id();
        let text = editor.read(cx).text();
        let task = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let diags = cx.background_executor().spawn(async move { crate::datafiles::check(kind, &text) }).await;
            this.update(cx, |ws, cx| {
                ws.data_tasks.remove(&id);
                let key = path.canonicalize().unwrap_or(path.clone());
                ws.data_diags.insert(key, diags);
                ws.push_diagnostics(cx);
            })
            .ok();
        });
        self.data_tasks.insert(id, task);
    }

    pub(super) fn typecheck(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.tsc_running {
            // One check at a time; run once more afterwards with the latest file.
            self.tsc_again = Some(path);
            return;
        }
        self.tsc_running = true;
        cx.notify();
        let root = self.root(cx);
        let task = cx.background_executor().spawn(async move { crate::diagnostics::typecheck(&root, &path) });
        self.tsc_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            if std::env::var_os("OSKL_DEBUG").is_some() {
                eprintln!("[oskl] tsc: {:?}", result.as_ref().map(|r| r.as_ref().map(|m| m.iter().map(|(p, d)| (p.display().to_string(), d.len())).collect::<Vec<_>>())));
            }
            this.update(cx, |ws, cx| {
                ws.tsc_running = false;
                match result {
                    Some(Ok(mut map)) => {
                        map.retain(|p, _| !crate::diagnostics::is_dependency(p));
                        ws.ts_diags = map;
                        ws.push_diagnostics(cx);
                    }
                    Some(Err(e)) => ws.flash(e, true, cx),
                    None => {}
                }
                if let Some(next) = ws.tsc_again.take() {
                    ws.typecheck(next, cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn diags_for(&self, path: &Path) -> Vec<Diag> {
        let key = path.canonicalize().unwrap_or(path.to_path_buf());
        let mut out: Vec<Diag> = self.lint_diags.get(&key).into_iter().chain(self.tsc_diags(&key)).chain(self.data_diags.get(&key)).chain(self.lsp_diags.get(&key)).flatten().cloned().collect();
        out.sort_by_key(|d| (d.row, d.col, d.severity));
        out
    }

    pub(super) fn push_diagnostics(&mut self, cx: &mut Context<Self>) {
        let editors: Vec<Entity<Editor>> = self
            .tabs
            .iter()
            .filter_map(|t| match &t.kind {
                TabKind::Editor(e) => Some(e.clone()),
                TabKind::DiffEdit(d) => Some(d.read(cx).right.clone()),
                _ => None,
            })
            .collect();
        for e in editors {
            let Some(path) = e.read(cx).path.clone() else { continue };
            let diags = self.diags_for(&path);
            e.update(cx, |e, cx| e.set_diagnostics(diags, cx));
        }
        cx.notify();
    }

    /// tsc's problems for a file, unless the TypeScript server checks it as you type (newer).
    fn tsc_diags(&self, key: &Path) -> Option<&Vec<Diag>> {
        self.ts_diags.get(key).filter(|_| !self.lsp_diags.contains_key(key))
    }

    /// Every file's problems from every check, tsc's left out where the server has newer ones.
    pub(super) fn all_diags(&self) -> impl Iterator<Item = (&PathBuf, &Vec<Diag>)> {
        let tsc = self.ts_diags.iter().filter(|(p, _)| !self.lsp_diags.contains_key(*p));
        self.lint_diags.iter().chain(tsc).chain(self.data_diags.iter()).chain(self.lsp_diags.iter())
    }

    pub(super) fn problem_counts(&self) -> (usize, usize) {
        let all = self.all_diags().flat_map(|(_, d)| d);
        all.fold((0, 0), |(e, w), d| match d.severity {
            Severity::Error => (e + 1, w),
            _ => (e, w + 1),
        })
    }
}
