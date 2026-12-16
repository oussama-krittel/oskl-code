//! What ⌘P finds besides files: modes, commands with their shortcuts, branches, database
//! tables and queries, API requests and environments, themes, recent folders. A child of `workspace`.

use super::ws_chrome::Mode;
use super::*;

/// What choosing a palette row does, when it isn't opening a file.
pub(super) enum Go {
    Mode(Mode),
    Action(Box<dyn Action>),
    /// A line of the command line; the ones that take more open it there to be finished.
    Line(String, bool),
    Page(PathBuf),
    Pr(PathBuf, u64),
    Folder(PathBuf),
    Db(crate::db_view::Open),
    /// A query written before, in a query tab.
    Query(crate::db_view::history::Entry),
    Api(crate::api_view::ApiOpen),
    /// Start (true) or stop a collection's mock server.
    Mock(String, bool),
    /// Write a collection's docs as Markdown (false) or HTML (true).
    Docs(String, bool),
    Env(Option<String>),
    Theme(theme::Theme),
}

/// Command-line commands the shortcuts already list under clearer names.
const SAME: &[&str] = &["w", "q", "wq", "qa", "e", "!", "files", "scm", "output", "keys", "buffers", "zoom", "max", "close", "vsplit", "split", "term", "format", "blame", "zen", "open", "window", "wrap", "search"];

fn row(group: &'static str, icon: &'static str, label: impl Into<String>, detail: impl Into<String>, go: Go) -> CmdItem {
    CmdItem { label: label.into(), detail: detail.into(), group, icon, exec: true, go: Some(std::rc::Rc::new(go)), ..Default::default() }
}

impl Workspace {
    fn mode_rows(&self) -> Vec<CmdItem> {
        Mode::ALL.iter().map(|m| CmdItem { keys: m.keys(), ..row("Go to", m.icon(), m.label(), m.about(), Go::Mode(*m)) }).collect()
    }

    /// Every command with a shortcut, then the command line's.
    fn command_rows(&self) -> Vec<CmdItem> {
        let mut out: Vec<CmdItem> = crate::keybindings::entries()
            .into_iter()
            .filter(|e| e.ctx.is_none())
            .filter(|e| !["::Buffer", "::Space", "::ToSpace", "::Mode", "::FindFile", "::CommandPalette"].iter().any(|n| e.id.contains(n)) || e.id.ends_with("SpaceOverview"))
            .map(|e| {
                let name = e.id.rsplit("::").next().unwrap_or("").to_string();
                CmdItem { keys: crate::keybindings::shortcut_label(&name).unwrap_or_default(), ..row("Commands", "keyboard", e.desc.clone(), "", Go::Action(e.action())) }
            })
            .collect();
        out.extend(COMMANDS.iter().chain(crate::git_panel::COMMANDS).filter(|c| !SAME.contains(&c.0)).map(|(name, help, arg)| {
            let label = help.split([':', '(', ';']).next().unwrap_or(help).trim();
            row("Commands", if crate::git_panel::COMMANDS.iter().any(|g| g.0 == *name) { "git" } else { "keyboard" }, label, format!(":{name}"), Go::Line(name.to_string(), *arg))
        }));
        out
    }

    /// Branches, tables, requests, environments, themes, folders: what the project and its tools have.
    fn thing_rows(&self, cx: &App) -> Vec<CmdItem> {
        use crate::api_view::ApiOpen;
        use crate::db_view::Open;
        let mut out = Vec::new();
        let current = self.git.read(cx).branch_label();
        out.extend(self.branches.iter().filter(|b| **b != current).map(|b| row("Branches", "target", b.clone(), "switch to it", Go::Line(format!("checkout {b}"), false))));
        let db = self.db_panel.read(cx);
        for (conn, path, label) in db.tables() {
            out.push(row("Databases", "table", label, db.title_of(&conn), Go::Db(Open::Data { conn, path })));
        }
        for c in db.conns() {
            out.push(row("Databases", "database", format!("Query {}", c.title()), c.kind.label(), Go::Db(Open::Query { conn: c.id.clone(), path: Vec::new() })));
        }
        for e in crate::db_view::history::read() {
            if let Some(c) = db.conns().iter().find(|c| c.id == e.conn) {
                let label: String = e.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect();
                out.push(row("Queries", "history", label, format!("{}{}", if e.saved { "saved, " } else { "" }, c.title()), Go::Query(e)));
            }
        }
        out.extend(self.pr_panel.read(cx).known().into_iter().map(|(root, n, title, who)| row("Pull requests", "pull-request", format!("#{n} {title}"), who, Go::Pr(root, n))));
        out.push(row("Databases", "plus", "New database connection", "", Go::Db(Open::New)));
        if self.markdown_page(cx).is_some() {
            out.push(row("Commands", "file", "Export as HTML…", "this Markdown page, one file", Go::Action(Box::new(ExportHtml))));
            out.push(row("Commands", "file", "Export as PDF…", "this Markdown page", Go::Action(Box::new(ExportPdf))));
        }
        let api = self.api_panel.read(cx);
        for (coll, name, item) in api.requests() {
            out.push(row("Requests", "api", item.name.clone(), format!("{} in {name}", item.method), Go::Api(ApiOpen::Request { coll, id: item.id })));
        }
        out.push(row("Requests", "plus", "New API request", "", Go::Api(ApiOpen::New { coll: None, folder: None, req: None })));
        for (id, name, mock) in api.collection_list() {
            out.push(row("Requests", "globe", if mock { format!("Stop mock server: {name}") } else { format!("Start mock server: {name}") }, "serves its saved examples", Go::Mock(id.clone(), !mock)));
            out.push(row("Requests", "file", format!("Export docs as Markdown: {name}"), "", Go::Docs(id.clone(), false)));
            out.push(row("Requests", "file", format!("Export docs as HTML: {name}"), "", Go::Docs(id, true)));
        }
        for e in api.envs().iter().filter(|e| !e.global) {
            out.push(row("Requests", "globe", format!("Use the {} environment", e.name), "", Go::Env(Some(e.id.clone()))));
        }
        out.extend(theme::Theme::all().into_iter().map(|t| row("Themes", "settings", t.label(), "", Go::Theme(t))));
        out.extend(self.settings.recent_folders.iter().filter(|f| **f != self.root(cx)).map(|f| {
            let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            row("Folders", "folder", name, f.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(), Go::Folder(f.clone()))
        }));
        out
    }

    /// The theme picker's rows, grouped as in Settings.
    pub(super) fn theme_items(&self, query: &str) -> Vec<CmdItem> {
        let before = self.theme_back.unwrap_or(theme::current());
        let groups = ws_settings::theme_groups().into_iter().flat_map(|(group, themes)| themes.into_iter().map(move |t| (group, t)));
        groups
            .filter_map(|(group, t)| {
                let (_, positions) = util::fuzzy(query, t.label())?;
                Some(CmdItem { positions, ..row(group, "", t.label(), if t == before { "in use" } else { "" }, Go::Theme(t)) })
            })
            .collect()
    }

    /// Shows the theme selected in the picker on the whole window; nothing is saved.
    pub(super) fn preview_theme(&mut self, cx: &mut Context<Self>) {
        if self.cmd_mode == Some(CmdMode::Themes)
            && let Some(Go::Theme(t)) = self.cmd_items.get(self.cmd_sel).and_then(|i| i.go.as_deref())
            && *t != theme::current()
        {
            theme::set(*t);
            theme::sync_kit(cx);
            cx.refresh_windows();
        }
    }

    /// Back to the theme from before the picker, if it's still only previewing.
    pub(super) fn end_theme_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.theme_back.take() {
            theme::set(t);
            theme::sync_kit(cx);
            cx.refresh_windows();
        }
    }

    /// Keeps the selected theme's row in view (the list's children: each group's name, then its rows).
    pub(super) fn show_theme_row(&self) {
        let names = self.cmd_items.iter().take(self.cmd_sel + 1).map(|i| i.group).collect::<Vec<_>>();
        let groups = names.chunk_by(|a, b| a == b).count();
        self.theme_list.scroll_to_item(if self.cmd_sel == 0 { 0 } else { self.cmd_sel + groups });
    }

    /// ⌘P with nothing typed: where to go, what was open, and what there is to read.
    pub(super) fn palette_start(&self, recent: Vec<CmdItem>, cx: &App) -> Vec<CmdItem> {
        let mut out = recent;
        for r in &mut out {
            r.group = "Recent files";
        }
        out.truncate(5);
        out.extend(self.mode_rows());
        out.extend(self.documents(cx).into_iter().take(4).map(|rel| {
            let path = self.root(cx).join(&rel);
            row("Documents, newest first", "file", ui::file_name(&rel).to_string(), ui::file_dir(&rel).to_string(), Go::Page(path))
        }));
        out
    }

    /// Files and everything else that matches, in groups, the best group first. `>` asks for
    /// commands only.
    pub(super) fn palette_find(&self, query: &str, files: Vec<(i64, CmdItem)>, cx: &App) -> Vec<CmdItem> {
        let only = query.strip_prefix('>');
        let q = only.unwrap_or(query).trim();
        let mut groups: Vec<(&'static str, Vec<(i64, CmdItem)>)> = Vec::new();
        let mut add = |score: i64, item: CmdItem| match groups.iter_mut().find(|g| g.0 == item.group) {
            Some(g) => g.1.push((score, item)),
            None => groups.push((item.group, vec![(score, item)])),
        };
        if only.is_none() {
            for (s, mut f) in files {
                f.group = "Files";
                add(s, f);
            }
        }
        let others = self.command_rows().into_iter().chain(if only.is_none() { self.mode_rows() } else { Vec::new() }).chain(if only.is_none() { self.thing_rows(cx) } else { Vec::new() });
        for mut item in others {
            // The words may come in any order ("tab close"); the line's own name counts too.
            let lower = item.label.to_lowercase();
            let hits = q.split_whitespace().all(|w| lower.split(|c: char| !c.is_alphanumeric()).any(|p| p.starts_with(&w.to_lowercase())) || item.detail.to_lowercase().contains(&w.to_lowercase()));
            if !hits {
                continue;
            }
            let (score, positions) = util::fuzzy(q, &item.label).unwrap_or((0, Vec::new()));
            item.positions = positions;
            let start = if lower.starts_with(&q.to_lowercase()) { 40 } else { 0 };
            add(score + start, item);
        }
        for g in &mut groups {
            g.1.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
            g.1.truncate(match g.0 {
                "Files" => 30,
                "Commands" if only.is_some() => 200,
                _ => 8,
            });
        }
        groups.sort_by_key(|g| std::cmp::Reverse(g.1.first().map_or(0, |x| x.0)));
        // A number alone: that pull request, whether it's in the list or not.
        if let Ok(n) = q.trim_start_matches('#').parse::<u64>()
            && only.is_none()
            && self.git.read(cx).is_git
        {
            let go = Go::Pr(self.git_root(cx), n);
            let it = row("Pull requests", "pull-request", format!("Open pull request #{n}"), "", go);
            for g in groups.iter_mut().filter(|g| g.0 == "Pull requests") {
                g.1.retain(|(_, i)| !i.label.starts_with(&format!("#{n} ")));
            }
            // A file named by a number, or a line to go to, stays first.
            let at = groups.iter().position(|g| g.0 == "Files").map_or(0, |i| i + 1);
            groups.insert(at, ("Pull requests", vec![(0, it)]));
        }
        groups.into_iter().flat_map(|g| g.1.into_iter().map(|x| x.1)).collect()
    }

    pub(super) fn palette_go(&mut self, go: &Go, window: &mut Window, cx: &mut Context<Self>) {
        match go {
            Go::Mode(m) => self.set_mode(*m, window, cx),
            Go::Action(a) => window.dispatch_action(a.boxed_clone(), cx),
            Go::Line(line, false) => self.run_command(line, window, cx),
            Go::Line(line, true) => self.open_cmd(CmdMode::Command, &format!("{line} "), window, cx),
            Go::Page(p) => self.open_preview(p.clone(), None, false, false, window, cx),
            Go::Pr(root, n) => self.handle_request(&Request::OpenPr(root.clone(), *n), window, cx),
            Go::Folder(p) => self.switch_project(p.clone(), window, cx),
            Go::Db(open) => self.open_db(open.clone(), false, window, cx),
            Go::Query(e) => {
                self.open_db(crate::db_view::Open::Query { conn: e.conn.clone(), path: e.path.clone() }, false, window, cx);
                if let Some(TabKind::Db(v)) = self.active.map(|a| &self.tabs[a].kind) {
                    v.clone().update(cx, |v, cx| v.set_query(&e.text, cx));
                }
            }
            Go::Api(open) => self.open_api(open.clone(), false, window, cx),
            Go::Mock(id, true) => self.api_panel.update(cx, |p, cx| p.start_mock(id, cx)),
            Go::Mock(id, false) => self.api_panel.update(cx, |p, cx| p.stop_mock(id, cx)),
            Go::Docs(id, html) => self.api_panel.update(cx, |p, cx| {
                let root = p.collection_root(id);
                p.export_docs(id, &root, *html, cx)
            }),
            Go::Env(id) => self.api_panel.update(cx, |p, cx| p.set_env(id.as_deref(), cx)),
            Go::Theme(t) => self.set_theme(*t, cx),
        }
    }

    /// The project's Markdown files, the ones changed last first (repo-relative).
    pub(super) fn documents(&self, cx: &App) -> Vec<String> {
        let root = self.root(cx);
        let files = self.repo.read(cx).files.clone();
        let mut cache = self.shell.documents.borrow_mut();
        let key = (root.clone(), std::sync::Arc::as_ptr(&files) as *const () as usize);
        if cache.0 != key {
            let mut docs: Vec<(std::time::SystemTime, String)> = files
                .iter()
                .filter(|f| preview::is_markdown(Path::new(f)))
                .take(2000)
                .filter_map(|f| Some((std::fs::metadata(root.join(f)).and_then(|m| m.modified()).ok()?, f.clone())))
                .collect();
            docs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            *cache = (key, docs.into_iter().take(50).map(|d| d.1).collect());
        }
        cache.1.clone()
    }
}
