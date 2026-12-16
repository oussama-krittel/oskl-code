//! The Databases sidebar: saved connections (in their groups) and, as they're expanded,
//! what's in them — loaded when opened, a level at a time.

use crate::db::{self, Conn, Node, engine};
use crate::db_view::{DbRequest, Open};
use crate::request::Request;
use crate::list_keys;
use crate::theme;
use crate::ui::{self, px};
use gpui::prelude::*;
use gpui::{App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, MouseButton, ScrollStrategy, SharedString, Task, UniformListScrollHandle, Window, div, transparent_black, uniform_list};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

mod tools;

enum Loaded {
    Loading,
    Ready(Vec<Node>),
    Failed(String),
}

#[derive(Clone)]
enum RowKind {
    /// "This workspace" / "All workspaces": told apart when some connections belong to a workspace.
    Scope(&'static str, usize),
    Group(String),
    Conn(usize),
    Node(usize, Node),
    Info(String, bool),
}

#[derive(Clone)]
struct Row {
    depth: usize,
    kind: RowKind,
    key: String,
}

pub struct DbPanel {
    focus: FocusHandle,
    conns: Vec<Conn>,
    roots: Vec<PathBuf>,
    /// Expanded: connections and nodes, by key; closed groups by name.
    open: HashSet<String>,
    closed_groups: HashSet<String>,
    loaded: HashMap<String, Loaded>,
    rows: Vec<Row>,
    selected: Option<String>,
    scroll: UniformListScrollHandle,
    tasks: HashMap<String, Task<()>>,
    /// Connections being connected (until their first listing comes back).
    connecting: HashSet<String>,
    /// Connections this window connected: they stay connected (tabs closed or not) until
    /// Disconnect, or until the window closes.
    mine: HashSet<String>,
    /// Tables seen in earlier runs and this one, by connection (see `db::known`).
    known: HashMap<String, Vec<Vec<String>>>,
    query: String,
    /// Just connected: its tree opens by itself as far as there is one way to go.
    unfolding: HashSet<String>,
    /// Shows only the tables (collections, keys…) with this in their names.
    filter: gpui::Entity<crate::editor::Editor>,
    /// A right-click menu.
    menu: Option<ui::PopMenu<DbPanel>>,
    /// Backups and restores under way (their titles).
    jobs: Vec<String>,
}

impl Drop for DbPanel {
    /// The project's window closed: what it connected is disconnected.
    fn drop(&mut self) {
        for id in &self.mine {
            engine::forget(id);
        }
    }
}

/// A node's key: its connection and path.
fn key(conn: &str, path: &[String]) -> String {
    let mut k = conn.to_string();
    for p in path {
        k.push('\u{1f}');
        k.push_str(p);
    }
    k
}

impl EventEmitter<Request> for DbPanel {}

impl DbPanel {
    pub fn new(roots: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            let mut e = crate::editor::Editor::new(crate::editor::EditorMode::SingleLine, cx);
            e.placeholder = "Filter tables".into();
            e
        });
        cx.subscribe(&filter, |p: &mut DbPanel, _, ev: &crate::editor::EditorEvent, cx| {
            if matches!(ev, crate::editor::EditorEvent::Changed) {
                p.rebuild_filtered(cx);
                cx.notify();
            }
        })
        .detach();
        let mut p = DbPanel {
            filter,
            query: String::new(),
            unfolding: HashSet::new(),
            focus: cx.focus_handle(),
            conns: Vec::new(),
            roots,
            open: HashSet::new(),
            closed_groups: HashSet::new(),
            loaded: HashMap::new(),
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            tasks: HashMap::new(),
            connecting: HashSet::new(),
            mine: HashSet::new(),
            known: db::known::all().into_iter().collect(),
            menu: None,
            jobs: Vec::new(),
        };
        p.reload(cx);
        p
    }

    pub fn conns(&self) -> &[Conn] {
        &self.conns
    }

    pub fn title_of(&self, conn_id: &str) -> String {
        self.conns.iter().find(|c| c.id == conn_id).map(|c| c.title()).unwrap_or_default()
    }

    /// The tables (collections, keys…) listed so far: connection, path and name.
    pub fn tables(&self) -> Vec<(String, Vec<String>, String)> {
        // What earlier runs saw is offered too, until this run has seen it.
        let remembered = self.conns.iter().flat_map(|c| self.known.get(&c.id).into_iter().flatten().map(move |p| (c.id.clone(), p.clone(), p.last().cloned().unwrap_or_default())));
        let mut out: Vec<(String, Vec<String>, String)> = self
            .loaded
            .iter()
            .filter_map(|(k, l)| match l {
                Loaded::Ready(nodes) => Some((k.split('\u{1f}').next()?.to_string(), nodes)),
                _ => None,
            })
            .flat_map(|(conn, nodes)| nodes.iter().filter(|n| n.kind.is_leaf()).map(move |n| (conn.clone(), n.path.clone(), n.label.clone())))
            .chain(remembered)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Its row, unfolded (connecting first if it isn't connected).
    pub fn show_conn(&mut self, conn_id: &str, cx: &mut Context<Self>) {
        if !engine::connected(conn_id) {
            return self.connect(conn_id, cx);
        }
        self.open.insert(key(conn_id, &[]));
        self.selected = Some(key(conn_id, &[]));
        self.rebuild();
        cx.notify();
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    /// The workspace's folders (which workspace connections show).
    pub fn set_roots(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        if roots != self.roots {
            self.roots = roots;
            self.reload(cx);
        }
    }

    /// Re-reads the saved connections (one was added, changed or deleted); `expand` opens one.
    pub fn reload_and_expand(&mut self, expand: Option<String>, cx: &mut Context<Self>) {
        let before: HashMap<String, Conn> = self.conns.iter().map(|c| (c.id.clone(), c.clone())).collect();
        self.reload(cx);
        // A changed connection's tree is loaded again (its server may be another one now).
        let changed: Vec<String> = self.conns.iter().filter(|c| before.get(&c.id).is_some_and(|b| b != *c)).map(|c| c.id.clone()).collect();
        for id in changed {
            self.forget_tree(&id);
        }
        if let Some(id) = expand {
            self.connect(&id, cx);
        }
        self.rebuild();
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let roots = self.roots.clone();
        let mut conns: Vec<Conn> = db::load().into_iter().filter(|c| c.visible_in(&roots)).collect();
        conns.sort_by_key(|c| (c.project.is_none(), c.group.to_lowercase(), c.title().to_lowercase()));
        self.conns = conns;
        self.rebuild();
        cx.notify();
    }

    fn forget_tree(&mut self, id: &str) {
        let prefix = key(id, &[]);
        self.loaded.retain(|k, _| k != &prefix && !k.starts_with(&format!("{prefix}\u{1f}")));
    }

    fn rebuild_filtered(&mut self, cx: &App) {
        self.query = self.filter.read(cx).text().trim().to_lowercase();
        self.rebuild();
    }

    /// The visible rows: groups, connections, and what's expanded under them.
    fn rebuild(&mut self) {
        let mut rows = Vec::new();
        let mut last_group: Vec<String> = Vec::new();
        // Headers only when workspace and global connections are both (or only workspace ones are) there.
        let scoped = self.conns.iter().any(|c| c.project.is_some());
        let mut scope: Option<bool> = None;
        for (ci, c) in self.conns.iter().enumerate() {
            let ws = c.project.is_some();
            if scoped && scope != Some(ws) {
                scope = Some(ws);
                last_group.clear();
                let n = self.conns.iter().filter(|o| o.project.is_some() == ws).count();
                rows.push(Row { depth: 0, kind: RowKind::Scope(if ws { "This workspace" } else { "All workspaces" }, n), key: format!("scope:{ws}") });
            }
            let base = usize::from(scoped);
            let group: Vec<String> = if c.group.is_empty() { Vec::new() } else { c.group.split('/').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() };
            // Folder rows for the parts of the group not shown yet.
            let common = group.iter().zip(&last_group).take_while(|(a, b)| a == b).count();
            let mut hidden = false;
            for depth in 0..group.len() {
                let name = group[..=depth].join("/");
                if depth >= common && !hidden {
                    rows.push(Row { depth: base + depth, kind: RowKind::Group(name.clone()), key: format!("group:{ws}:{name}") });
                }
                if self.closed_groups.contains(&name) {
                    hidden = true;
                }
            }
            last_group = group.clone();
            if hidden {
                continue;
            }
            let depth = base + group.len();
            let k = key(&c.id, &[]);
            rows.push(Row { depth, kind: RowKind::Conn(ci), key: k.clone() });
            // While connecting, the row itself says so.
            if self.open.contains(&k) && !self.connecting.contains(&c.id) {
                self.push_children(&mut rows, ci, &[], depth + 1);
            }
        }
        self.rows = rows;
    }

    fn push_children(&self, rows: &mut Vec<Row>, ci: usize, path: &[String], depth: usize) {
        let c = &self.conns[ci];
        let k = key(&c.id, path);
        match self.loaded.get(&k) {
            None | Some(Loaded::Loading) => rows.push(Row { depth, kind: RowKind::Info("Loading…".into(), false), key: format!("{k}\u{1e}info") }),
            Some(Loaded::Failed(e)) => rows.push(Row { depth, kind: RowKind::Info(e.clone(), true), key: format!("{k}\u{1e}info") }),
            Some(Loaded::Ready(nodes)) if nodes.is_empty() => rows.push(Row { depth, kind: RowKind::Info("Nothing here".into(), false), key: format!("{k}\u{1e}info") }),
            Some(Loaded::Ready(nodes)) => {
                for n in nodes {
                    if n.kind.is_leaf() && !self.query.is_empty() && !n.label.to_lowercase().contains(&self.query) {
                        continue;
                    }
                    let nk = key(&c.id, &n.path);
                    rows.push(Row { depth, kind: RowKind::Node(ci, n.clone()), key: nk.clone() });
                    if !n.kind.is_leaf() && self.open.contains(&nk) {
                        self.push_children(rows, ci, &n.path, depth + 1);
                    }
                }
            }
        }
    }

    fn load(&mut self, conn_id: &str, path: Vec<String>, cx: &mut Context<Self>) {
        let Some(conn) = self.conns.iter().find(|c| c.id == conn_id).cloned() else { return };
        let k = key(conn_id, &path);
        self.loaded.insert(k.clone(), Loaded::Loading);
        let (parent, conn_id) = (path.clone(), conn.id.clone());
        let tables_kind = conn.kind.is_sql() || conn.kind == db::Kind::MongoDb;
        let work = engine::run(engine::children(conn, path));
        let kk = k.clone();
        self.tasks.insert(
            k,
            cx.spawn(async move |this, cx| {
                let r = work.await;
                this.update(cx, |p, cx| {
                    p.tasks.remove(&kk);
                    let root = !kk.contains('\u{1f}');
                    if root {
                        p.connecting.remove(&kk);
                    }
                    match r {
                        Ok(n) => {
                            if tables_kind {
                                let leaves: Vec<Vec<String>> = n.iter().filter(|x| x.kind.is_leaf()).map(|x| x.path.clone()).collect();
                                let known = p.known.entry(conn_id.clone()).or_default();
                                let before = known.len();
                                known.retain(|x| !(x.len() == parent.len() + 1 && x.starts_with(&parent)));
                                if !leaves.is_empty() || known.len() != before {
                                    known.extend(leaves.iter().cloned());
                                    let (id, at) = (conn_id.clone(), parent.clone());
                                    std::thread::spawn(move || db::known::remember(&id, &at, leaves));
                                }
                            }
                            let next = p.next_to_unfold(&kk, &n);
                            p.loaded.insert(kk.clone(), Loaded::Ready(n));
                            if let Some((conn, path)) = next {
                                p.open.insert(key(&conn, &path));
                                p.load(&conn, path, cx);
                            }
                            if root {
                                // Connected: tabs waiting for it load now.
                                cx.emit(Request::Db(DbRequest::Connected(kk.clone())));
                            }
                        }
                        // The connection itself failed: closed again, and said in a popup.
                        Err(e) if root => {
                            p.disconnect(&kk, cx);
                            p.connect_failed(&kk, e, cx);
                        }
                        Err(e) => {
                            p.loaded.insert(kk.clone(), Loaded::Failed(e));
                        }
                    }
                    p.rebuild();
                    cx.notify();
                })
                .ok();
            }),
        );
        self.rebuild();
        cx.notify();
    }

    /// After a fresh connection: the one level to open next (its own database, its usual schema).
    fn next_to_unfold(&mut self, kk: &str, nodes: &[Node]) -> Option<(String, Vec<String>)> {
        let conn = kk.split('\u{1f}').next()?.to_string();
        if !self.unfolding.contains(&conn) {
            return None;
        }
        let own = self.conns.iter().find(|c| c.id == conn).map(|c| c.database.clone()).unwrap_or_default();
        let next = nodes
            .iter()
            .filter(|n| !n.kind.is_leaf())
            .find(|n| (!own.is_empty() && n.path.last() == Some(&own)) || matches!(n.label.as_str(), "public" | "dbo"))
            .or_else(|| if let [only] = nodes { Some(only) } else { None })
            .filter(|n| !n.kind.is_leaf());
        match next {
            Some(n) => Some((conn, n.path.clone())),
            None => {
                self.unfolding.remove(&conn);
                None
            }
        }
    }

    /// Connects (opens it and lists what's in it); a failure says so in a popup.
    pub fn connect(&mut self, conn_id: &str, cx: &mut Context<Self>) {
        engine::open(conn_id);
        self.mine.insert(conn_id.to_string());
        self.connecting.insert(conn_id.to_string());
        self.unfolding.insert(conn_id.to_string());
        self.forget_tree(conn_id);
        let k = key(conn_id, &[]);
        self.open.insert(k.clone());
        self.selected = Some(k);
        self.load(conn_id, Vec::new(), cx);
    }

    fn connect_failed(&mut self, conn_id: &str, error: String, cx: &mut Context<Self>) {
        let name = self.conns.iter().find(|c| c.id == conn_id).map(|c| c.title()).unwrap_or_default();
        let id = conn_id.to_string();
        let weak = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: format!("Couldn't connect to {name}"),
            detail: error,
            // The main button first: Retry; then fixing what's wrong.
            buttons: vec!["Retry".into(), "Edit connection".into()],
            danger: false,
            cancel_default: false,
            cancel_label: Some("Close"),
            output: None,
            on_answer: std::rc::Rc::new(move |choice, _, cx: &mut App| {
                if let Some(p) = weak.upgrade() {
                    let id = id.clone();
                    p.update(cx, |p, cx| match choice {
                        0 => p.connect(&id, cx),
                        _ => cx.emit(Request::Db(DbRequest::Open(Open::Edit(id)))),
                    });
                }
            }),
        }));
    }

    fn toggle(&mut self, conn_id: &str, path: Vec<String>, cx: &mut Context<Self>) {
        // A connection not connected: connecting is what opening it does.
        if path.is_empty() && !engine::connected(conn_id) {
            return self.connect(conn_id, cx);
        }
        let k = key(conn_id, &path);
        if !self.open.remove(&k) {
            self.open.insert(k.clone());
            if !matches!(self.loaded.get(&k), Some(Loaded::Ready(_) | Loaded::Loading)) {
                self.load(conn_id, path, cx);
            }
        }
        self.rebuild();
        cx.notify();
    }

    /// Reads what's under `path` again (a table was made there).
    pub fn refresh_node(&mut self, conn_id: &str, path: Vec<String>, cx: &mut Context<Self>) {
        self.refresh(conn_id, path, cx);
    }

    fn refresh(&mut self, conn_id: &str, path: Vec<String>, cx: &mut Context<Self>) {
        if !engine::connected(conn_id) {
            return self.connect(conn_id, cx);
        }
        let k = key(conn_id, &path);
        // Everything under it is loaded again when opened.
        self.loaded.retain(|kk, _| kk != &k && !kk.starts_with(&format!("{k}\u{1f}")));
        self.open.insert(k);
        self.load(conn_id, path, cx);
    }

    /// Stops connecting: the answer, when it comes, is dropped.
    fn cancel_connect(&mut self, conn_id: &str, cx: &mut Context<Self>) {
        self.tasks.remove(&key(conn_id, &[]));
        self.disconnect(conn_id, cx);
    }

    pub fn disconnect(&mut self, conn_id: &str, cx: &mut Context<Self>) {
        self.connecting.remove(conn_id);
        self.mine.remove(conn_id);
        engine::forget(conn_id);
        let k = key(conn_id, &[]);
        self.open.retain(|o| o != &k && !o.starts_with(&format!("{k}\u{1f}")));
        self.forget_tree(conn_id);
        self.rebuild();
        cx.notify();
    }

    fn delete(&mut self, ci: usize, cx: &mut Context<Self>) {
        let c = self.conns[ci].clone();
        let id = c.id.clone();
        let weak = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: format!("Delete the connection “{}”?", c.title()),
            detail: "Its saved settings and password are removed. The database itself isn't touched.".into(),
            buttons: vec!["Delete".into()],
            danger: true,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
                db::delete(&id).ok();
                if let Some(p) = weak.upgrade() {
                    let id = id.clone();
                    p.update(cx, |p, cx| {
                        p.disconnect(&id, cx);
                        p.reload(cx);
                        cx.emit(Request::Db(DbRequest::Changed { expand: None }));
                    });
                }
            }),
        }));
    }

    fn selected_ix(&self) -> Option<usize> {
        self.rows.iter().position(|r| Some(&r.key) == self.selected.as_ref())
    }

    /// What Enter or a click does to the row `key`: open it (or fold it); `keep` makes a tab permanent.
    fn activate(&mut self, key: &str, keep: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.iter().find(|r| r.key == key).cloned() else { return };
        self.selected = Some(row.key.clone());
        match row.kind {
            RowKind::Scope(..) | RowKind::Info(..) => {}
            RowKind::Group(g) => {
                if !self.closed_groups.remove(&g) {
                    self.closed_groups.insert(g);
                }
                self.rebuild();
            }
            RowKind::Conn(ci) => {
                let id = self.conns[ci].id.clone();
                self.toggle(&id, Vec::new(), cx);
            }
            RowKind::Node(ci, n) => {
                let c = &self.conns[ci];
                let id = c.id.clone();
                let open = self.open.contains(&row.key);
                let mongo_db = c.kind == db::Kind::MongoDb && matches!(n.kind, db::NodeKind::Database) && n.path.len() == 1;
                let req = if keep { DbRequest::Open } else { DbRequest::Preview };
                if n.kind.is_leaf() {
                    cx.emit(Request::Db(req(Open::Data { conn: id, path: n.path })));
                } else if keep && mongo_db {
                    // The second click of two keeps the database's page (it stays unfolded).
                    cx.emit(Request::Db(DbRequest::Open(Open::Database { conn: id, db: n.path[0].clone() })));
                } else {
                    self.toggle(&id, n.path.clone(), cx);
                    // A MongoDB database also opens its page of collections, like Compass
                    // (when it's opened, not when it's folded away).
                    if mongo_db && !open {
                        cx.emit(Request::Db(DbRequest::Preview(Open::Database { conn: id, db: n.path[0].clone() })));
                    }
                }
            }
        }
        cx.notify();
    }

    /// A shared list key (`list_keys`), by the name of its default key.
    fn list_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let cur = self.selected_ix();
        let go = |ix: usize, p: &mut Self, cx: &mut Context<Self>| {
            p.selected = Some(p.rows[ix].key.clone());
            p.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        };
        match key {
            "down" => go(cur.map_or(0, |i| (i + 1).min(self.rows.len() - 1)), self, cx),
            "up" => go(cur.map_or(0, |i| i.saturating_sub(1)), self, cx),
            "top" => go(0, self, cx),
            "bottom" => go(self.rows.len() - 1, self, cx),
            "enter" | "space" => {
                let Some(ix) = cur else { return };
                let row_key = self.rows[ix].key.clone();
                self.activate(&row_key, key == "enter", cx);
            }
            "right" | "left" => {
                let Some(ix) = cur else { return };
                let open = match &self.rows[ix].kind {
                    RowKind::Group(g) => !self.closed_groups.contains(g),
                    RowKind::Conn(_) | RowKind::Node(..) => self.open.contains(&self.rows[ix].key),
                    _ => return,
                };
                let leaf = matches!(&self.rows[ix].kind, RowKind::Node(_, n) if n.kind.is_leaf());
                if !leaf && open == (key == "left") {
                    let row_key = self.rows[ix].key.clone();
                    self.activate(&row_key, false, cx);
                }
            }
            "r" => {
                let Some(ix) = cur else { return };
                match self.rows[ix].kind.clone() {
                    RowKind::Conn(ci) => {
                        let id = self.conns[ci].id.clone();
                        self.refresh(&id, Vec::new(), cx);
                    }
                    RowKind::Node(ci, n) if !n.kind.is_leaf() => {
                        let id = self.conns[ci].id.clone();
                        self.refresh(&id, n.path, cx);
                    }
                    _ => return,
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_row(&self, ix: usize, focused: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let row = self.rows[ix].clone();
        let selected = self.selected.as_deref() == Some(row.key.as_str());
        let base = ui::row(("db-row", ix), selected, focused).group("db-row").relative().w_full().pl(px(8. + row.depth as f32 * 12.));
        let chevron = |open: bool| ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(12.));
        let hover_button = |id: String, icon: &'static str, tip: &'static str| {
            let sel = id.clone();
            ui::icon_button(SharedString::from(id), icon).debug_selector(move || sel.clone()).tooltip(ui::tooltip(tip))
        };
        // Buttons over the row's end while it's hovered or selected: they take no room otherwise.
        let actions = || ui::hover_actions("db-row", selected, if !selected { theme::hover() } else if focused { theme::selected_focused() } else { theme::selected() });
        let name = |text: String, color: gpui::Hsla| div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(color).child(text);
        match row.kind {
            RowKind::Group(g) => {
                let open = !self.closed_groups.contains(&g);
                let label = g.rsplit('/').next().unwrap_or(&g).to_string();
                let label2 = label.clone();
                base.debug_selector(move || format!("db-group-{label}"))
                    .on_click(cx.listener(move |p, _, _, cx| {
                        if !p.closed_groups.remove(&g) {
                            p.closed_groups.insert(g.clone());
                        }
                        p.rebuild();
                        cx.notify();
                    }))
                    .child(chevron(open))
                    .child(ui::folder_icon("", open))
                    .child(name(label2, theme::fg()))
                    .into_any_element()
            }
            RowKind::Scope(title, n) => div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(theme::row_h())
                .pl(px(8.))
                .pr(px(8.))
                .text_size(theme::text_sm())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::fg_muted())
                .child(div().flex_1().min_w_0().child(title))
                .child(ui::count(n.to_string()))
                .into_any_element(),
            RowKind::Conn(ci) => {
                let c = &self.conns[ci];
                let id = c.id.clone();
                let open = self.open.contains(&row.key);
                let connecting = self.connecting.contains(&c.id);
                // Connected for real once its first listing came back.
                let live = engine::connected(&c.id) && !connecting;
                let (i1, i2, i3, i4, i5) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
                let title = c.title();
                let sel_name = format!("db-conn-{title}");
                let rk = row.key.clone();
                base.debug_selector(move || sel_name)
                    .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &gpui::MouseDownEvent, _, cx| p.conn_menu(ci, ev.position, cx)))
                    .on_click(cx.listener(move |p, _, w, cx| {
                        p.selected = Some(rk.clone());
                        w.focus(&p.focus, cx);
                        p.toggle(&i1, Vec::new(), cx);
                    }))
                    .child(chevron(open))
                    .child(crate::db_view::kind_badge(c.kind))
                    .child(name(title, theme::fg()).font_weight(FontWeight::SEMIBOLD))
                    .when(live, |d| d.child(div().flex_none().size(px(6.)).rounded_full().bg(theme::success())))
                    .child(ui::count(c.kind.label()))
                    // Connecting: says so, with Cancel (shown without hovering); nothing else yet.
                    .when(connecting, |d| {
                        let id = id.clone();
                        d.child(ui::count("Connecting…")).child(
                            ui::icon_button(SharedString::from(format!("db-cancel-{ci}")), "close")
                                .debug_selector(move || format!("db-cancel-{ci}"))
                                .tooltip(ui::tooltip("Cancel"))
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    cx.stop_propagation();
                                    p.cancel_connect(&id, cx);
                                })),
                        )
                    })
                    // Not connected: Connect, Edit and Remove; the rest once it's connected.
                    .when(!live && !connecting, |d| {
                        let id = id.clone();
                        d.child(
                            ui::button(SharedString::from(format!("db-connect-{ci}")), "Connect", None, ui::Btn::Secondary)
                                .debug_selector(move || format!("db-connect-{ci}"))
                                .h(theme::h_mini())
                                .px(px(6.))
                                .text_size(theme::text_sm())
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    cx.stop_propagation();
                                    p.connect(&id, cx);
                                })),
                        )
                        // In the row's flow, after Connect (laid over the row's end they would cover it).
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(1.))
                                .when(!selected, |d| d.invisible().group_hover("db-row", |s| s.visible()))
                                .child(hover_button(format!("db-edit-{ci}"), "settings", "Edit connection").on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(Request::Db(DbRequest::Open(Open::Edit(i4.clone()))));
                                })))
                                .child(hover_button(format!("db-delete-{ci}"), "trash", "Remove connection").on_click(cx.listener(move |p, _, _, cx| {
                                    cx.stop_propagation();
                                    p.delete(ci, cx);
                                }))),
                        )
                    })
                    .when(live, |d| {
                        d.child(
                            actions()
                                .child(hover_button(format!("db-query-{ci}"), "terminal", "New query").on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(Request::Db(DbRequest::Open(Open::Query { conn: i2.clone(), path: Vec::new() })));
                                })))
                                .child(hover_button(format!("db-refresh-{ci}"), "refresh", "Refresh").on_click(cx.listener(move |p, _, _, cx| {
                                    cx.stop_propagation();
                                    p.refresh(&i3, Vec::new(), cx);
                                })))
                                .child(hover_button(format!("db-edit-{ci}"), "settings", "Edit connection").on_click(cx.listener({
                                    let id = id.clone();
                                    move |_, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.emit(Request::Db(DbRequest::Open(Open::Edit(id.clone()))));
                                    }
                                })))
                                .child(hover_button(format!("db-disconnect-{ci}"), "close", "Disconnect").on_click(cx.listener(move |p, _, _, cx| {
                                    cx.stop_propagation();
                                    p.disconnect(&i5, cx);
                                })))
                                .child(hover_button(format!("db-delete-{ci}"), "trash", "Remove connection").on_click(cx.listener(move |p, _, _, cx| {
                                    cx.stop_propagation();
                                    p.delete(ci, cx);
                                }))),
                        )
                    })
                    .into_any_element()
            }
            RowKind::Node(ci, n) => {
                let c = &self.conns[ci];
                let (id, path) = (c.id.clone(), n.path.clone());
                let leaf = n.kind.is_leaf();
                let open = self.open.contains(&row.key);
                let rk = row.key.clone();
                let label = n.label.clone();
                let (id2, path2) = (id.clone(), path.clone());
                let (id3, path3) = (id.clone(), path.clone());
                let queryable = matches!(n.kind, db::NodeKind::Database) || leaf;
                let menu_node = n.clone();
                base.debug_selector(move || format!("db-node-{label}"))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &gpui::MouseDownEvent, _, cx| p.node_menu(ci, menu_node.clone(), ev.position, cx)))
                    .on_click(cx.listener(move |p, ev: &gpui::ClickEvent, w, cx| {
                        w.focus(&p.focus, cx);
                        // One click shows it in a preview tab (the next click replaces it); two keep it.
                        p.activate(&rk, ev.click_count() >= 2, cx);
                    }))
                    .child(if leaf { ui::small_icon("dot", transparent_black()).size(px(12.)) } else { chevron(open) })
                    .child(ui::small_icon(n.kind.icon(), theme::fg_dim()))
                    .child(name(n.label.clone(), theme::fg()))
                    .when(!n.detail.is_empty(), |d| d.child(ui::count(n.detail.clone())))
                    .child(
                        actions()
                            .when(queryable, |d| {
                                d.child(hover_button(format!("db-node-query-{ix}"), "terminal", "New query").on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(Request::Db(DbRequest::Open(Open::Query { conn: id2.clone(), path: path2.clone() })));
                                })))
                            })
                            .when(!leaf, |d| {
                                d.child(hover_button(format!("db-node-refresh-{ix}"), "refresh", "Refresh").on_click(cx.listener(move |p, _, _, cx| {
                                    cx.stop_propagation();
                                    p.refresh(&id3, path3.clone(), cx);
                                })))
                            }),
                    )
                    .into_any_element()
            }
            RowKind::Info(text, error) => base
                .cursor_default()
                .child(ui::small_icon(if error { "error" } else { "dot" }, if error { theme::danger() } else { transparent_black() }).size(px(12.)))
                .child(div().flex_1().min_w_0().text_color(if error { theme::fg_dim() } else { theme::fg_muted() }).overflow_hidden().text_ellipsis().whitespace_nowrap().child(text))
                .into_any_element(),
        }
    }
}

impl Focusable for DbPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DbPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let any_table = !self.query.is_empty() || self.loaded.values().any(|l| matches!(l, Loaded::Ready(n) if n.iter().any(|n| n.kind.is_leaf())));
        let head_button = |id: &'static str, icon: &'static str, tip: &'static str| ui::icon_button(id, icon).debug_selector(move || id.to_string()).tooltip(ui::tooltip(tip));
        let folded = ui::is_folded("data.connections");
        let focused = self.focus.contains_focused(window, cx);
        let weak = cx.entity().downgrade();
        div()
            .key_context(if self.focus.contains_focused(window, cx) && !self.focus.is_focused(window) { "DbPanel ListPanel typing" } else { "DbPanel ListPanel" })
            .track_focus(&self.focus)
            .on_action(cx.listener(|p, _: &list_keys::Down, _, cx| p.list_key("down", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Up, _, cx| p.list_key("up", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Top, _, cx| p.list_key("top", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Bottom, _, cx| p.list_key("bottom", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Open, _, cx| p.list_key("enter", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Preview, _, cx| p.list_key("space", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Expand, _, cx| p.list_key("right", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Collapse, _, cx| p.list_key("left", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Refresh, _, cx| p.list_key("r", cx)))
            .size_full()
            .flex()
            .flex_col()
            .child(
                ui::fold_caption("data.connections", "Connections", move |_, cx| {
                    weak.update(cx, |_, cx| cx.notify()).ok();
                })
                .child(ui::count(self.conns.len().to_string()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(1.))
                        .child(head_button("db-new", "plus", "New connection…").on_click(cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(Request::Db(DbRequest::Open(Open::New)))
                        })))
                        .child(head_button("db-refresh-all", "refresh", "Refresh").on_click(cx.listener(|p, _, _, cx| {
                            cx.stop_propagation();
                            p.loaded.clear();
                            let open: Vec<String> = p.open.iter().cloned().collect();
                            for k in open {
                                let mut parts = k.split('\u{1f}').map(str::to_string);
                                let id = parts.next().unwrap_or_default();
                                let path: Vec<String> = parts.collect();
                                p.load(&id, path, cx);
                            }
                            p.reload(cx);
                        })))
                        .child(head_button("db-collapse", "collapse-all", "Collapse all").on_click(cx.listener(|p, _, _, cx| {
                            cx.stop_propagation();
                            p.open.clear();
                            p.rebuild();
                            cx.notify();
                        }))),
                ),
            )
            .children(self.render_jobs())
            .when(!folded && any_table, |d| d.child(ui::field(self.filter.clone(), self.filter.read(cx).is_focused(window)).mx(px(8.)).mb(px(4.))))
            .when(!folded, |d| {
                d.child(if self.conns.is_empty() {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .px(px(16.))
                        .pt(px(8.))
                        .text_size(theme::text_md())
                        .text_color(theme::fg_dim())
                        .child("No connections yet.")
                        .child(
                            ui::button("db-empty-new", "New connection", None, ui::Btn::Primary)
                                .debug_selector(|| "db-empty-new".into())
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::New))))),
                        )
                        .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("PostgreSQL, MySQL, SQLite, SQL Server, MongoDB, Redis and RabbitMQ."))
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .text_size(theme::text_md())
                        .child(uniform_list("db-tree", self.rows.len(), cx.processor(move |p, range: Range<usize>, _, cx| range.map(|ix| p.render_row(ix, focused, cx)).collect::<Vec<_>>())).track_scroll(&self.scroll).flex_1()).child(crate::ui::scrollbar(&self.scroll))
                        .into_any_element()
                })
            })
            .children(self.menu.as_ref().map(|m| ui::pop_menu(m, |p| &mut p.menu, window, cx)))
    }
}
