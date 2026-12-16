//! The command line and palette: files, buffers, symbols, commands, and running them. A child of `workspace`.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

impl Workspace {
    pub(super) fn run_shell(&mut self, line: String, cx: &mut Context<Self>) {
        let root = self.root(cx);
        self.flash(format!("$ {line}"), false, cx);
        let task = cx.background_executor().spawn(async move { tools::shell(&root, &line) });
        self.tool_task = Some(cx.spawn(async move |this, cx| {
            let out = task.await;
            this.update(cx, |ws, cx| {
                let text = format!("{}{}", out.stdout, out.stderr);
                ws.show_output(format!("$ {}", out.tool), &text, !out.ok, cx);
                ws.flash(format!("$ {} — {}", out.tool, if out.ok { "ok" } else { "failed" }), !out.ok, cx);
                ws.refresh_all_status(cx);
            })
            .ok();
        }));
    }

    pub(super) fn command_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cmd(CmdMode::Command, "", window, cx);
    }

    pub(super) fn go_to_line(&mut self, _: &GoToLine, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cmd(CmdMode::Command, "", window, cx);
        self.flash("Type a line number and press Enter".into(), false, cx);
    }

    pub(super) fn on_run_shell(&mut self, _: &RunShell, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cmd(CmdMode::Command, "!", window, cx);
    }

    pub(super) fn find_file(&mut self, _: &FindFile, window: &mut Window, cx: &mut Context<Self>) {
        self.open_cmd(CmdMode::Files, "", window, cx);
    }

    pub(super) fn open_cmd(&mut self, mode: CmdMode, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.cmd_mode.is_none() {
            self.return_focus = window.focused(cx);
        }
        self.end_theme_preview(cx);
        self.cmd_mode = Some(mode);
        if mode == CmdMode::Themes {
            self.theme_back = Some(theme::current());
        }
        self.hist_ix = None;
        if matches!(mode, CmdMode::Command | CmdMode::CompareTo | CmdMode::Files) {
            let root = self.git_root(cx);
            self.branches = git::branches(&root);
        }
        self.cmd.update(cx, |c, cx| {
            c.placeholder = match mode {
                CmdMode::Command => "command — try w, format, commit <msg>, checkout <branch>, !<shell>, 42 (go to line)".into(),
                CmdMode::Search => "search in file".into(),
                CmdMode::Files => "Find a file, command, branch, table or request".into(),
                CmdMode::Buffers => "files open in this pane".into(),
                CmdMode::Symbols => "symbol in this file (a function, class, type…)".into(),
                CmdMode::CompareTo => format!("compare {} to which branch?", self.compare_from.clone().unwrap_or_default()).into(),
                CmdMode::Usages => format!("{} usages: type to filter", self.usages.len()).into(),
                CmdMode::Rename => "new name".into(),
                CmdMode::Themes => "theme".into(),
            };
            c.set_text(text, cx);
            window.focus(&c.focus_target(cx), cx);
        });
        self.update_items(cx);
        cx.notify();
    }

    pub(super) fn close_cmd(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cmd_mode = None;
        self.cmd_items.clear();
        self.end_theme_preview(cx);
        if let Some(f) = self.return_focus.take() {
            window.focus(&f, cx);
        } else {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    pub(super) fn on_cmd_event(&mut self, ev: &EditorEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = self.cmd_mode else { return };
        match ev {
            EditorEvent::Changed => {
                // The toolbar's "Go to file or command" box: a leading ":" makes it the command line.
                let typed = self.cmd.read(cx).text();
                if mode == CmdMode::Files && let Some(rest) = typed.strip_prefix(':') {
                    let rest = rest.to_string();
                    return self.open_cmd(CmdMode::Command, &rest, window, cx);
                }
                // An "@" first asks for a symbol of this file instead.
                if mode == CmdMode::Files && let Some(rest) = typed.strip_prefix('@') {
                    let rest = rest.to_string();
                    return self.open_cmd(CmdMode::Symbols, &rest, window, cx);
                }
                self.update_items(cx);
                if mode == CmdMode::Search {
                    self.incremental_search(cx);
                }
                cx.notify();
            }
            EditorEvent::Submit => self.submit_cmd(window, cx),
            EditorEvent::Cancel => self.cancel_cmd(window, cx),
            EditorEvent::Up | EditorEvent::Down => {
                let up = matches!(ev, EditorEvent::Up);
                if !self.cmd_items.is_empty() {
                    let n = self.cmd_items.len();
                    self.cmd_sel = if up { (self.cmd_sel + n - 1) % n } else { (self.cmd_sel + 1) % n };
                    self.cmd_nav = true;
                    if mode == CmdMode::Themes {
                        self.preview_theme(cx);
                        self.show_theme_row();
                    }
                } else if mode == CmdMode::Command && !self.history.is_empty() {
                    let ix = match (self.hist_ix, up) {
                        (None, true) => Some(self.history.len() - 1),
                        (None, false) => None,
                        (Some(i), true) => Some(i.saturating_sub(1)),
                        (Some(i), false) => (i + 1 < self.history.len()).then_some(i + 1),
                    };
                    self.hist_ix = ix;
                    let text = ix.map(|i| self.history[i].clone()).unwrap_or_default();
                    self.cmd.update(cx, |c, cx| c.set_text(&text, cx));
                    self.cmd_items.clear();
                }
                cx.notify();
            }
            EditorEvent::Tab => {
                if mode != CmdMode::Themes && let Some(item) = self.cmd_items.get(self.cmd_sel) {
                    let mut value = item.value.clone();
                    if mode == CmdMode::Command && !item.exec && !value.ends_with('/') && !value.ends_with(' ') && !value.contains(' ') {
                        value.push(' ');
                    }
                    self.cmd.update(cx, |c, cx| c.set_text(&value, cx));
                }
            }
            EditorEvent::OpenCommit(_) | EditorEvent::Saved | EditorEvent::CompareConflict | EditorEvent::OpenMergeEditor | EditorEvent::OpenAt(_) | EditorEvent::Notice(_) | EditorEvent::OpenDiff | EditorEvent::CompareClipboard | EditorEvent::QuerySql(_) | EditorEvent::OpenInApi(_) => {}
        }
    }

    /// Esc anywhere (or a click outside) closes the command line / finder.
    pub(super) fn cancel_cmd(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cmd_mode == Some(CmdMode::Search)
            && let (Some(ed), Some(origin)) = (self.active_editor(), self.search_origin)
        {
            ed.update(cx, |ed, cx| {
                ed.search = None;
                ed.select_range(origin..origin, cx);
            });
        }
        self.close_cmd(window, cx);
    }

    pub(super) fn incremental_search(&mut self, cx: &mut Context<Self>) {
        let query = self.cmd.read(cx).text();
        let Some(ed) = self.active_editor() else { return };
        let origin = self.search_origin.unwrap_or(0);
        ed.update(cx, |ed, cx| {
            ed.search = (!query.is_empty()).then(|| query.clone());
            match ed.buf.find(&query, origin, true) {
                Some(m) => ed.select_range(m, cx),
                None => ed.select_range(origin..origin, cx),
            }
        });
    }

    pub(super) fn update_items(&mut self, cx: &mut Context<Self>) {
        let text = self.cmd.read(cx).text();
        self.cmd_sel = 0;
        self.cmd_nav = false;
        self.cmd_items = match self.cmd_mode {
            Some(CmdMode::Files) => self.file_items(&text, cx),
            Some(CmdMode::Buffers) => self.buffer_items(&text, cx),
            Some(CmdMode::Symbols) => self.symbol_items(&text, cx),
            Some(CmdMode::Command) => self.command_items(&text, cx),
            Some(CmdMode::CompareTo) => self.compare_items(&text, cx),
            Some(CmdMode::Usages) => self.usage_items(&text, cx),
            Some(CmdMode::Themes) => self.theme_items(&text),
            _ => Vec::new(),
        };
        if self.cmd_mode == Some(CmdMode::Themes) {
            if text.is_empty() {
                // Nothing typed: on the theme in use.
                self.cmd_sel = self.cmd_items.iter().position(|i| !i.detail.is_empty()).unwrap_or(0);
            }
            self.preview_theme(cx);
            self.show_theme_row();
        }
    }

    /// Branches to compare `compare_from` to: the current one first, then the rest.
    pub(super) fn compare_items(&self, query: &str, cx: &App) -> Vec<CmdItem> {
        let current = self.git.read(cx).branch_label();
        let from = self.compare_from.clone().unwrap_or_default();
        let mut items: Vec<(bool, i64, CmdItem)> = self
            .branches
            .iter()
            .filter(|b| **b != from)
            .filter_map(|b| {
                let (score, positions) = util::fuzzy(query, b)?;
                let detail = if *b == current { "current branch".to_string() } else { String::new() };
                Some((*b != current, -score, CmdItem { label: b.clone(), detail, value: b.clone(), positions, exec: true, ..Default::default() }))
            })
            .collect();
        items.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        items.into_iter().map(|(_, _, i)| i).collect()
    }

    pub(super) fn buffer_items(&self, query: &str, cx: &App) -> Vec<CmdItem> {
        let Some(pane) = self.pane(self.focused_pane) else { return Vec::new() };
        pane.items
            .iter()
            .filter_map(|id| {
                let ix = self.tab_ix(*id)?;
                let (_, path, dirty) = self.tab_title(&self.tabs[ix], cx);
                let title = self.tab_name(&self.tabs[ix], cx);
                let (_, positions) = util::fuzzy(query, &title)?;
                let label = if dirty { format!("{title} ●") } else { title };
                Some(CmdItem { label, detail: path, value: id.to_string(), positions, exec: true, ..Default::default() })
            })
            .collect()
    }

    pub(super) fn file_items(&self, query: &str, cx: &App) -> Vec<CmdItem> {
        let (query, _) = split_line_suffix(query);
        if query.is_empty() {
            let recent = self
                .recent
                .iter()
                .filter(|p| self.active_editor().and_then(|e| e.read(cx).path.clone()).as_ref() != Some(*p))
                .take(15)
                .map(|p| {
                    let rel = self.rel(p, cx);
                    CmdItem { label: ui::file_name(&rel).to_string(), detail: ui::file_dir(&rel).to_string(), value: rel, positions: vec![], exec: true, ..Default::default() }
                })
                .collect();
            return self.palette_start(recent, cx);
        }
        let files = self.repo.read(cx).files.clone();
        let mut scored: Vec<(i64, String, Vec<usize>, String)> = files.iter().filter_map(|f| util::fuzzy(query, f).map(|(s, p)| (s, f.clone(), p, f.clone()))).collect();
        // Added folders: shown as "folder/path", opened by full path.
        for folder in &self.folders {
            let folder = folder.read(cx);
            let (name, froot) = (folder.name(), folder.root.clone());
            scored.extend(folder.files.iter().filter_map(|f| {
                let label = format!("{name}/{f}");
                util::fuzzy(query, &label).map(|(s, p)| (s, label, p, froot.join(f).to_string_lossy().to_string()))
            }));
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())));
        let files = scored.into_iter().take(60).map(|(s, label, positions, value)| (s, CmdItem { label, detail: String::new(), value, positions, exec: true, ..Default::default() })).collect();
        self.palette_find(query, files, cx)
    }

    pub(super) fn command_items(&self, text: &str, cx: &App) -> Vec<CmdItem> {
        if text.is_empty() || text.starts_with('!') || text.chars().all(|c| c.is_ascii_digit()) {
            return Vec::new();
        }
        let Some((head, rest)) = text.split_once(' ') else {
            let mut items: Vec<(i64, CmdItem)> = COMMANDS
                .iter()
                .chain(crate::git_panel::COMMANDS)
                .filter_map(|(name, detail, takes_arg)| {
                    let (score, positions) = util::fuzzy(text, name)?;
                    let bonus = if name.starts_with(text) { 100 } else { 0 };
                    Some((score + bonus, CmdItem { label: name.to_string(), detail: detail.to_string(), value: name.to_string(), positions, exec: !takes_arg, ..Default::default() }))
                })
                .collect();
            items.sort_by(|a, b| b.0.cmp(&a.0));
            return items.into_iter().map(|(_, i)| i).take(12).collect();
        };
        let root = self.root(cx);
        match head {
            "e" | "open" | "edit" | "new" | "mkdir" | "cd" | "lint" | "window" | "add-folder" | "remove-folder" | "vsplit" | "vs" | "split" | "sp" => path_items(&root, head, "", rest),
            "mv" => {
                let (first, last) = rest.rsplit_once(' ').map(|(a, b)| (format!("{a} "), b)).unwrap_or((String::new(), rest));
                path_items(&root, head, &first, last)
            }
            "checkout" | "co" | "switch" | "merge" | "rebase" => {
                let mut v: Vec<(i64, CmdItem)> = self
                    .branches
                    .iter()
                    .filter_map(|b| {
                        let (s, positions) = util::fuzzy(rest, b)?;
                        Some((s, CmdItem { label: b.clone(), detail: String::new(), value: format!("{head} {b}"), positions, exec: true, ..Default::default() }))
                    })
                    .collect();
                v.sort_by(|a, b| b.0.cmp(&a.0));
                v.into_iter().map(|(_, i)| i).take(12).collect()
            }
            "stage" | "add" | "unstage" | "discard" => {
                let st = &self.git.read(cx).status;
                let list = if head == "unstage" { &st.staged } else { &st.unstaged };
                list.iter()
                    .filter_map(|c| {
                        let (_, positions) = util::fuzzy(rest, &c.path)?;
                        Some(CmdItem { label: c.path.clone(), detail: c.status.letter().into(), value: format!("{head} {}", c.path), positions, exec: true, ..Default::default() })
                    })
                    .take(12)
                    .collect()
            }
            "recent" => self
                .settings
                .recent_folders
                .iter()
                .filter_map(|f| {
                    let label = f.to_string_lossy().to_string();
                    let (_, positions) = util::fuzzy(rest, &label)?;
                    Some(CmdItem { label: label.clone(), detail: String::new(), value: format!("recent {label}"), positions, exec: true, ..Default::default() })
                })
                .take(12)
                .collect(),
            "autosave" | "formatonsave" | "fos" => ["on", "off"]
                .iter()
                .map(|s| CmdItem { label: s.to_string(), detail: String::new(), value: format!("{head} {s}"), positions: vec![], exec: true, ..Default::default() })
                .collect(),
            "sidebar" => ["left", "right"]
                .iter()
                .map(|s| CmdItem { label: s.to_string(), detail: String::new(), value: format!("sidebar {s}"), positions: vec![], exec: true, ..Default::default() })
                .collect(),
            "graph" => ["all", "auto"]
                .iter()
                .map(|s| CmdItem { label: s.to_string(), detail: String::new(), value: format!("graph {s}"), positions: vec![], exec: true, ..Default::default() })
                .collect(),
            "zoom" => ["in", "out", "reset"]
                .iter()
                .map(|s| CmdItem { label: s.to_string(), detail: String::new(), value: format!("zoom {s}"), positions: vec![], exec: true, ..Default::default() })
                .collect(),
            h if crate::git_panel::COMMANDS.iter().any(|g| g.0 == h) => {
                let typed = rest.rsplit(' ').next().unwrap_or("");
                self.git_panel
                    .read(cx)
                    .command_items(h, rest, cx)
                    .into_iter()
                    .filter_map(|(label, value, exec)| Some(CmdItem { positions: util::fuzzy(typed, &label)?.1, label, detail: String::new(), value, exec, ..Default::default() }))
                    .take(12)
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn submit_cmd(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = self.cmd_mode else { return };
        let text = self.cmd.read(cx).text();
        match mode {
            CmdMode::Buffers => {
                let id = self.cmd_items.get(self.cmd_sel).and_then(|i| i.value.parse::<usize>().ok());
                self.close_cmd(window, cx);
                if let Some(ix) = id.and_then(|id| self.tab_ix(id)) {
                    self.activate(ix, window, cx);
                }
            }
            CmdMode::Symbols => self.go_to_symbol_item(window, cx),
            CmdMode::Usages => {
                let to = self.cmd_items.get(self.cmd_sel).and_then(|i| i.value.parse::<usize>().ok()).and_then(|i| self.usages.get(i).cloned());
                self.close_cmd(window, cx);
                if let Some(u) = to {
                    self.open_definition(crate::definition::Target { path: u.path, row: u.row, col: u.col }, window, cx);
                }
            }
            CmdMode::Rename => {
                self.close_cmd(window, cx);
                self.rename_to(text.trim().to_string(), window, cx);
            }
            CmdMode::Themes => {
                let go = self.cmd_items.get(self.cmd_sel).and_then(|i| i.go.clone());
                self.close_cmd(window, cx);
                if let Some(go) = go {
                    self.palette_go(&go, window, cx);
                }
            }
            CmdMode::CompareTo => {
                let base = self.cmd_items.get(self.cmd_sel).map(|i| i.value.clone());
                let other = self.compare_from.take();
                self.close_cmd(window, cx);
                if let (Some(base), Some(other)) = (base, other) {
                    if other == crate::git::WORK {
                        self.shell.review_base = Some(base.clone());
                    }
                    self.open_compare(base, other, window, cx);
                }
            }
            CmdMode::Files => {
                let (_, line) = split_line_suffix(&text);
                let Some(item) = self.cmd_items.get(self.cmd_sel) else { return self.close_cmd(window, cx) };
                if let Some(go) = item.go.clone() {
                    self.close_cmd(window, cx);
                    return self.palette_go(&go, window, cx);
                }
                let path = self.root(cx).join(&item.value);
                self.close_cmd(window, cx);
                self.open_file(path, line, false, window, cx);
            }
            CmdMode::Search => {
                self.last_search = (!text.is_empty()).then_some(text);
                self.return_focus = None;
                self.close_cmd(window, cx);
            }
            CmdMode::Command => {
                let mut line = text.trim().to_string();
                if self.cmd_nav
                    && let Some(item) = self.cmd_items.get(self.cmd_sel)
                {
                    if !item.exec || item.value.ends_with('/') {
                        let mut v = item.value.clone();
                        if !v.ends_with('/') && !v.contains(' ') {
                            v.push(' ');
                        }
                        self.cmd.update(cx, |c, cx| c.set_text(&v, cx));
                        return;
                    }
                    line = item.value.clone();
                } else if !line.contains(' ')
                    && !line.starts_with('!')
                    && !COMMANDS.iter().chain(crate::git_panel::COMMANDS).any(|(n, _, _)| *n == line.trim_end_matches('!'))
                    && line.parse::<usize>().is_err()
                    && let Some(item) = self.cmd_items.first()
                {
                    // Typed a prefix like "fo": run the best match ("format").
                    if item.exec {
                        line = item.value.clone();
                    }
                }
                if line.is_empty() {
                    return self.close_cmd(window, cx);
                }
                self.history.retain(|h| h != &line);
                self.history.push(line.clone());
                self.close_cmd(window, cx);
                self.run_command(&line, window, cx);
            }
        }
    }

    pub(super) fn run_command(&mut self, line: &str, window: &mut Window, cx: &mut Context<Self>) {
        let line = line.trim();
        if let Ok(n) = line.parse::<usize>() {
            if let Some(ed) = self.active_editor() {
                ed.update(cx, |ed, cx| ed.go_to(n.saturating_sub(1), 0, cx));
                window.focus(&ed.read(cx).focus_target(cx), cx);
            }
            return;
        }
        if let Some(shell) = line.strip_prefix('!') {
            return self.run_shell(shell.trim().to_string(), cx);
        }
        let (cmd, rest) = line.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((line, ""));
        let root = self.root(cx);
        let active_rel = self.active_editor().and_then(|e| e.read(cx).rel_path());
        let args_or_active = |rest: &str| -> Vec<String> {
            if rest.is_empty() { active_rel.clone().into_iter().collect() } else { rest.split_whitespace().map(String::from).collect() }
        };
        match cmd {
            "w" | "write" => self.save(&Save, window, cx),
            "wq" | "x" => {
                self.save_active(false, cx);
                if self.pending_ask.is_none() {
                    self.close_active(&CloseTab, window, cx);
                }
            }
            "q" => self.close_active(&CloseTab, window, cx),
            "q!" => {
                if let Some(a) = self.active {
                    self.close_tab(a, true, window, cx);
                }
            }
            "qa" | "quit" => self.quit(false, cx),
            "qa!" => self.quit(true, cx),
            "open" if rest.is_empty() => self.open_folder(&OpenFolder, window, cx),
            "open" | "cd" if resolve(&root, rest).is_dir() => self.switch_project(resolve(&root, rest), window, cx),
            "e" | "edit" | "open" => {
                let (path, line) = split_line_suffix(rest);
                self.open_file(resolve(&root, path), line, false, window, cx);
            }
            "new" | "touch" => {
                let path = resolve(&root, rest);
                if rest.is_empty() || rest.ends_with('/') {
                    return self.flash("Usage: new <path/to/file>".into(), true, cx);
                }
                if !path.exists() {
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent).ok();
                    }
                    if let Err(e) = std::fs::write(&path, "") {
                        return self.flash(format!("Could not create file: {e}"), true, cx);
                    }
                }
                self.open_text(path, None, false, window, cx);
            }
            "mkdir" => match std::fs::create_dir_all(resolve(&root, rest)) {
                Ok(()) => self.flash(format!("Created {rest}"), false, cx),
                Err(e) => self.flash(format!("mkdir failed: {e}"), true, cx),
            },
            "mv" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() != 2 {
                    return self.flash("Usage: mv <from> <to>".into(), true, cx);
                }
                let (from, to) = (resolve(&root, parts[0]), resolve(&root, parts[1]));
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).ok();
                }
                match std::fs::rename(&from, &to) {
                    Ok(()) => {
                        self.path_moved(&from, &to, cx);
                        self.flash(format!("Renamed to {}", parts[1]), false, cx);
                    }
                    Err(e) => self.flash(format!("mv failed: {e}"), true, cx),
                }
            }
            "rm" | "trash" => {
                let path = resolve(&root, rest);
                if rest.is_empty() || !path.exists() || path == root {
                    return self.flash("Usage: rm <path> (moves it to the Trash)".into(), true, cx);
                }
                match trash::delete(&path) {
                    Ok(()) => self.paths_deleted(&[path], window, cx),
                    Err(e) => self.flash(format!("rm failed: {e}"), true, cx),
                }
            }
            "cp" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() != 2 {
                    return self.flash("Usage: cp <from> <to>".into(), true, cx);
                }
                let (from, mut to) = (resolve(&root, parts[0]), resolve(&root, parts[1]));
                if to.is_dir() && let Some(name) = from.file_name() {
                    to = to.join(name);
                }
                let to = crate::file_tree::unique_path(&to);
                match crate::file_tree::copy_recursive(&from, &to) {
                    Ok(()) => self.flash(format!("Copied to {}", to.strip_prefix(&root).unwrap_or(&to).display()), false, cx),
                    Err(e) => self.flash(format!("cp failed: {e}"), true, cx),
                }
            }
            "cd" => self.flash(format!("Not a folder: {rest}"), true, cx),
            "preview" => self.preview_to_side(&PreviewToSide, window, cx),
            "add-folder" if rest.is_empty() => self.add_folder_prompt(window, cx),
            "add-folder" => self.add_folder(resolve(&root, rest), window, cx),
            "remove-folder" => {
                let dir = resolve(&root, rest);
                let dir = dir.canonicalize().unwrap_or(dir);
                self.remove_folder(&dir, window, cx);
            }
            "window" if rest.is_empty() => self.pick_folder(true, window, cx),
            "window" => crate::open_window(resolve(&root, rest), cx),
            "recent" => {
                if rest.is_empty() {
                    return self.open_cmd(CmdMode::Command, "recent ", window, cx);
                }
                let dir = PathBuf::from(rest);
                if dir.is_dir() { self.switch_project(dir, window, cx) } else { self.flash(format!("Not a folder: {rest}"), true, cx) }
            }
            "search" | "grep" | "rg" => {
                let q = rest.to_string();
                self.side = Side::Search;
                self.side_visible = true;
                self.search.update(cx, |s, cx| {
                    s.set_query(&q, cx);
                    s.run_search(cx);
                });
                self.focus_sidebar(window, cx);
            }
            "space" | "spaces" => {
                let (sub, arg) = rest.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((rest, ""));
                match sub {
                    "" | "list" | "overview" => self.toggle_overview(window, cx),
                    "new" => {
                        self.new_space((!arg.is_empty()).then(|| arg.to_string()), window, cx);
                    }
                    "rename" | "name" => self.rename_space(arg, cx),
                    "close" => self.ask_close_space(self.space, window, cx),
                    "move" => match arg.parse::<usize>() {
                        Ok(n) if n >= 1 => self.move_tab_to_space(n - 1, window, cx),
                        _ => self.flash("space move <number>".into(), true, cx),
                    },
                    n => match n.parse::<usize>() {
                        Ok(n) if n >= 1 => self.go_space(n - 1, window, cx),
                        _ => match self.spaces.iter().position(|s| s.name.eq_ignore_ascii_case(rest)) {
                            Some(i) => self.switch_space(i, window, cx),
                            None => self.flash(format!("No space called {rest}"), true, cx),
                        },
                    },
                }
            }
            "vsplit" | "vs" | "split" | "sp" => {
                let vertical = cmd.starts_with('v');
                self.split(vertical, window, cx);
                if !rest.is_empty() {
                    self.close_cmd(window, cx);
                    let (path, line) = split_line_suffix(rest);
                    self.open_file(resolve(&root, path), line, false, window, cx);
                }
            }
            "term" | "terminal" => {
                let command = (!rest.is_empty()).then(|| rest.to_string());
                self.open_terminal_view(command, window, cx);
            }
            "close" => self.close_pane(self.focused_pane, window, cx),
            "only" => {
                let others: Vec<usize> = self.panes.iter().map(|p| p.id).filter(|p| *p != self.focused_pane).collect();
                for p in others {
                    self.close_pane(p, window, cx);
                }
            }
            "max" | "maximize" => {
                self.zoomed = !self.zoomed;
                cx.notify();
            }
            "theme" => self.open_cmd(CmdMode::Themes, "", window, cx),
            "buffers" | "ls" => self.open_cmd(CmdMode::Buffers, "", window, cx),
            "problems" | "errors" => self.show_problems(cx),
            "check" | "tsc" => match rest {
                "off" => {
                    self.settings.checks = false;
                    self.settings.save();
                    self.lint_diags.clear();
                    self.ts_diags.clear();
                    self.push_diagnostics(cx);
                    self.flash("Checks off".into(), false, cx);
                }
                _ => {
                    self.settings.checks = true;
                    self.settings.save();
                    if let Some(p) = self.active_editor().and_then(|e| e.read(cx).path.clone()) {
                        self.check_file(p, cx);
                    }
                    self.flash("Checking…".into(), false, cx);
                }
            },
            "wrap" => {
                let on = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !crate::editor::word_wrap(),
                };
                self.set_word_wrap(on, cx);
            }
            "golive" | "live" => match rest {
                "stop" => self.stop_live(cx),
                "copy" => self.copy_live_url(cx),
                "open" => self.open_live(cx),
                "scripts on" => self.set_live_scripts(true, cx),
                "scripts off" => self.set_live_scripts(false, cx),
                "" => match self.active_editor().and_then(|e| e.read(cx).path.clone()) {
                    Some(p) => self.go_live(p, window, cx),
                    None => {
                        let root = self.root(cx);
                        self.go_live(root, window, cx)
                    }
                },
                path => {
                    let p = PathBuf::from(path);
                    let p = if p.is_absolute() { p } else { self.root(cx).join(p) };
                    self.go_live(p, window, cx)
                }
            },
            "browser" => match self.active_editor().and_then(|e| e.read(cx).path.clone()) {
                Some(p) if crate::live_server::is_html(&p) => self.open_in_browser(p, window, cx),
                _ => self.flash("Open an HTML file first".into(), true, cx),
            },
            "minimap" => {
                let on = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !crate::editor::minimap(),
                };
                self.set_minimap(on, cx);
            }
            "outline" => self.show_outline(window, cx),
            "todos" => {
                self.side = Side::Search;
                self.side_visible = true;
                self.search.update(cx, |s, cx| s.find_todos(cx));
                self.focus_sidebar(window, cx);
            }
            "compare-clipboard" => self.compare_clipboard(window, cx),
            "sticky" => {
                let on = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !crate::editor::sticky_scroll(),
                };
                self.set_sticky_scroll(on, cx);
            }
            "formatonsave" | "fos" => {
                self.settings.format_on_save = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !self.settings.format_on_save,
                };
                self.settings.save();
                let on = self.settings.format_on_save;
                self.flash(format!("Format on save {}", if on { "on (⌘S formats, autosave doesn't)" } else { "off" }), false, cx);
            }
            "autosave" => {
                let on = match rest {
                    "on" => true,
                    "off" => false,
                    _ => !self.settings.autosave,
                };
                self.set_autosave(on, cx);
            }
            "sidebar" => {
                self.settings.sidebar_right = match rest {
                    "right" => true,
                    "left" => false,
                    _ => !self.settings.sidebar_right,
                };
                self.settings.save();
                cx.notify();
            }
            "format" | "fmt" => self.format_file(&FormatFile, window, cx),
            "lint" => self.lint(rest == "." || self.active_editor().is_none(), cx),
            "blame" => self.toggle_blame(&ToggleBlame, window, cx),
            "diff" => match active_rel {
                Some(rel) => self.open_diff(DiffSpec { path: rel, old_path: None, left: Rev::Index, right: Rev::Working, back: None }, false, window, cx),
                None => self.flash("Open a file to diff it".into(), true, cx),
            },
            "stage" | "add" => {
                let paths = args_or_active(rest);
                self.git_panel.update(cx, |p, cx| p.stage(paths, cx));
            }
            "unstage" | "reset" => {
                let paths = args_or_active(rest);
                self.git_panel.update(cx, |p, cx| p.unstage(paths, cx));
            }
            "discard" | "restore" => {
                let paths = args_or_active(rest);
                if paths.is_empty() {
                    return self.flash("Nothing to discard".into(), true, cx);
                }
                let n = paths.len();
                self.git.update(cx, |r, cx| {
                    r.run_op("Discard", cx, move |root| git::discard(root, &paths).map(|_| format!("Discarded changes in {n} file(s)")))
                });
            }
            "commit" | "ci" => {
                let mut all = false;
                let mut amend = false;
                let mut push = false;
                let mut words: Vec<&str> = rest.split(' ').collect();
                while let Some(w) = words.first() {
                    match *w {
                        "-a" | "--all" => all = true,
                        "--amend" => amend = true,
                        "--push" => push = true,
                        "-am" | "-ma" => all = true,
                        "-m" => {}
                        _ => break,
                    }
                    words.remove(0);
                }
                let msg = words.join(" ").trim().trim_matches('"').to_string();
                if msg.is_empty() && !amend {
                    return self.on_focus_commit(&FocusCommit, window, cx);
                }
                self.git_panel.update(cx, |p, cx| {
                    p.push_next = push;
                    p.commit(Some(msg), all, amend, window, cx)
                });
            }
            "amend" => {
                let msg = rest.to_string();
                self.git_panel.update(cx, |p, cx| {
                    p.push_next = false;
                    p.commit(Some(msg), false, true, window, cx)
                });
            }
            "checkout" | "co" | "switch" => {
                if rest.is_empty() {
                    return self.flash("Usage: checkout <branch>".into(), true, cx);
                }
                let branch = rest.strip_prefix("origin/").filter(|_| rest.starts_with("origin/")).unwrap_or(rest).to_string();
                self.git.update(cx, |r, cx| r.run_git(vec!["switch".into(), branch], cx));
            }
            "branch-from" => {
                // branch-from <commit> <name>: create a branch at that commit and switch to it.
                let mut parts = rest.split_whitespace();
                match (parts.next(), parts.next()) {
                    (Some(rev), Some(name)) => {
                        let args = vec!["switch".into(), "-c".into(), name.to_string(), rev.to_string()];
                        self.git.update(cx, |r, cx| r.run_git(args, cx));
                    }
                    _ => self.flash("Type the new branch name after the commit, then Enter".into(), true, cx),
                }
            }
            "branch" => {
                if rest.is_empty() {
                    return self.git.update(cx, |r, cx| r.run_git(vec!["branch".into(), "-vv".into()], cx));
                }
                self.git.update(cx, |r, cx| r.run_git(vec!["switch".into(), "-c".into(), rest.to_string()], cx));
            }
            "fetch" => self.git.update(cx, |r, cx| r.run_git(vec!["fetch".into(), "--all".into(), "--prune".into()], cx)),
            "compare" => {
                // `compare <branch>` (against the current one) or `compare <base> <branch>`.
                let words: Vec<&str> = rest.split_whitespace().collect();
                let (base, other) = match words[..] {
                    [other] => (self.git.read(cx).branch_label(), other),
                    [base, other] => (base.to_string(), other),
                    _ => return self.flash("compare <branch> or compare <base> <branch>".into(), true, cx),
                };
                self.open_compare(base, other.to_string(), window, cx);
            }
            "review" => {
                if !rest.is_empty() {
                    self.shell.review_base = Some(rest.to_string());
                }
                self.review_against(window, cx);
            }
            "link" | "github" => match self.web_link(cx) {
                Ok(url) if cmd == "github" => cx.open_url(&url),
                Ok(url) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                    self.flash(format!("Copied {url}"), false, cx);
                }
                Err(e) => self.flash(e.to_string(), true, cx),
            },
            "undo-git" => self.undo_git(window, cx),
            "abort" => match self.git.read(cx).status.op.clone() {
                Some(op) => self.git.update(cx, |r, cx| r.run_op("Abort", cx, move |root| git::abort_op(root, op.kind))),
                None => self.flash("Nothing in progress to abort".into(), true, cx),
            },
            "pull" | "push" | "stash" | "merge" | "rebase" => {
                let mut args = vec![cmd.to_string()];
                args.extend(rest.split_whitespace().map(String::from));
                self.git.update(cx, |r, cx| r.run_git(args, cx));
            }
            "git" => {
                let args = shell_words(rest);
                self.git.update(cx, |r, cx| r.run_git(args, cx));
            }
            "graph" | "log" => {
                self.side = Side::Git;
                self.side_visible = true;
                if rest == "all" || rest == "auto" {
                    let all = rest == "all";
                    self.git.update(cx, |r, cx| {
                        r.graph_all = all;
                        r.refresh_log(cx);
                    });
                }
                self.focus_sidebar(window, cx);
            }
            "files" | "explorer" => self.show_files(&ShowFiles, window, cx),
            "scm" | "sc" => self.show_git(&ShowGit, window, cx),
            "output" => self.toggle_output(&ToggleOutput, window, cx),
            "zen" => self.toggle_zen(window, cx),
            "focus" => self.toggle_focus_mode(&ToggleFocusMode, window, cx),
            "window-color" => self.set_window_color_from(rest, cx),
            "zoom" => match rest {
                "in" | "+" => self.zoom(1., cx),
                "out" | "-" => self.zoom(-1., cx),
                _ => self.zoom(0., cx),
            },
            "keys" | "help" => {
                self.show_keys(cx);
                self.open_settings(Side::Keys, window, cx);
            }
            c if crate::textcmd::parse(c).is_some() => match (self.active_editor(), crate::textcmd::parse(c)) {
                (Some(ed), Some(cmd)) => {
                    ed.update(cx, |ed, cx| ed.text_command(cmd, cx));
                    window.focus(&ed.read(cx).focus_target(cx), cx);
                }
                _ => self.flash("Open a file to change its text".into(), true, cx),
            },
            c if crate::git_panel::COMMANDS.iter().any(|g| g.0 == c) => {
                let active = self.active_editor().and_then(|e| e.read(cx).path.clone());
                if self.git_panel.update(cx, |p, cx| p.run_command(c, rest, active, window, cx)) {
                    self.side_visible = true;
                    self.show_git(&ShowGit, window, cx);
                }
            }
            _ => self.flash(format!("Unknown command: {cmd} (try :keys)"), true, cx),
        }
    }

    pub(super) fn render_cmd_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.cmd_mode.is_none() || self.cmd_items.is_empty() {
            return None;
        }
        // Themes are all in the list, which scrolls: pointing at one mustn't move the others.
        let themes = self.cmd_mode == Some(CmdMode::Themes);
        let max = if themes { usize::MAX } else if self.cmd_mode == Some(CmdMode::Files) { 14 } else { 12 };
        let start = self.cmd_sel.saturating_sub(max - 1);
        let mut rows: Vec<AnyElement> = Vec::new();
        for (ix, item) in self.cmd_items.iter().enumerate().skip(start).take(max) {
            let selected = ix == self.cmd_sel;
            if !item.group.is_empty() && (ix == start || self.cmd_items[ix - 1].group != item.group) {
                rows.push(div().px(px(14.)).pt(px(if ix == start { 4. } else { 8. })).pb(px(2.)).text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_muted()).child(item.group).into_any_element());
            }
            let highlights: Vec<(Range<usize>, HighlightStyle)> = item
                .positions
                .iter()
                .filter(|p| **p < item.label.len())
                .map(|&p| {
                    let end = p + item.label[p..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                    (p..end, HighlightStyle { color: Some(theme::fg_bright()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })
                })
                .collect();
            let is_file = self.cmd_mode == Some(CmdMode::Files) && item.go.is_none();
            rows.push(
                ui::menu_item(("cmd-item", ix), true)
                    .debug_selector(move || format!("cmd-item-{ix}"))
                    .h(px(28.))
                    .when(selected, |d| d.bg(theme::selected_focused()))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.cmd_sel = ix;
                        ws.cmd_nav = true;
                        ws.submit_cmd(window, cx);
                    }))
                    .when(themes, |d| {
                        // Not `on_hover`: a pointer already resting where the list opens picks nothing.
                        d.flex_none().on_mouse_move(cx.listener(move |ws, _, _, cx| {
                            if ws.cmd_sel != ix {
                                ws.cmd_sel = ix;
                                ws.preview_theme(cx);
                                cx.notify();
                            }
                        }))
                    })
                    .when_some(item.go.as_deref().and_then(|g| if let ws_palette::Go::Theme(t) = g { Some(*t) } else { None }).filter(|_| themes), |d, t| d.child(crate::theme_preview::chip(t)))
                    .when(is_file, |d| d.child(ui::file_icon(&item.label)))
                    .when(!item.icon.is_empty(), |d| d.child(ui::icon(item.icon, theme::fg_dim())))
                    .child(div().flex_none().max_w(relative(0.75)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(StyledText::new(item.label.clone()).with_highlights(highlights)))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(item.detail.clone()))
                    .when(!item.keys.is_empty(), |d| d.child(ui::kbd(item.keys.clone())))
                    .into_any_element(),
            );
        }
        if themes {
            let list = div().id("cmd-popup").flex().flex_col().py(px(4.)).max_h(px(480.)).overflow_y_scroll().track_scroll(&self.theme_list).children(rows);
            return Some(div().relative().child(list).child(ui::scrollbar(&self.theme_list)).into_any_element());
        }
        Some(div().id("cmd-popup").flex().flex_col().py(px(4.)).max_h(px(480.)).overflow_y_scrollbar().children(rows).into_any_element())
    }
}
