//! Database tabs: the connect form, a table's (collection's, key's, queue's) Data View and
//! Query, and query tabs. Results show in a grid that draws only the rows on screen.

pub use crate::util::url_encode as enc;
use crate::db::{self, Conn, Grid, Kind, Page, PageSpec, Scope, TextStyle, Tree, compass, compass::Seg, engine};
use std::collections::HashMap;
use std::collections::{BTreeSet, HashSet};
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::request::Request;
use crate::theme;
use crate::ui::{self, px, switch};
use gpui::prelude::*;
use gpui::{
    App, ClickEvent, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, MouseButton, ScrollHandle, SharedString, Subscription, Task,
    ListAlignment, ListState, Window, actions, deferred, div, list,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

mod activity_ui;
mod assist;
mod cell;
mod compare_tab;
mod compass_ui;
mod data_ui;
mod design_ui;
mod diagram_ui;
mod docs;
mod form;
mod grid;
pub mod history;
mod import_ui;
pub use import_ui::ask as ask_import;
mod overview;
mod params;
mod redis_ui;
pub use redis_ui::RedisTool;
mod sql_ui;
use crate::sel;
use sql_ui::{CellEdit, Pending};
use compass_ui::{AGG, Compass};
pub use compass_ui::CTab;

actions!(db_view, [RunQuery, RunAll, ExplainQuery, CopyCell, RefreshData, RowUp, RowDown, CloseDetail, SelectAllRows]);

pub fn bind_keys() {
    crate::keybindings::collect([
        crate::keybindings::kb("cmd-enter", RunQuery, Some("DbView")),
        crate::keybindings::kb("cmd-enter", RunQuery, Some("DbView > Editor")),
        crate::keybindings::kb("cmd-shift-enter", RunAll, Some("DbView")),
        crate::keybindings::kb("cmd-shift-enter", RunAll, Some("DbView > Editor")),
        crate::keybindings::kb("cmd-alt-e", ExplainQuery, Some("DbView")),
        crate::keybindings::kb("cmd-alt-e", ExplainQuery, Some("DbView > Editor")),
        crate::keybindings::kb("cmd-c", CopyCell, Some("DbView")),
        crate::keybindings::kb("cmd-a", SelectAllRows, Some("DbView")),
        crate::keybindings::kb("cmd-r", RefreshData, Some("DbView")),
        crate::keybindings::kb("up", RowUp, Some("DbView")),
        crate::keybindings::kb("down", RowDown, Some("DbView")),
        crate::keybindings::kb("escape", CloseDetail, Some("DbView")),
    ]);
}

/// What a database tab shows.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Open {
    /// The connect form for a new connection.
    New,
    /// The form for a saved one.
    Edit(String),
    /// A table, collection, key or queue: its data, and a query tab.
    Data { conn: String, path: Vec<String> },
    /// A query on a connection or one of its databases.
    Query { conn: String, path: Vec<String> },
    /// A MongoDB database: its collections with their sizes.
    Database { conn: String, db: String },
    /// What a server's sessions are running (PostgreSQL, MySQL, SQL Server).
    Activity { conn: String },
    /// A table being made in a schema (its path).
    NewTable { conn: String, path: Vec<String> },
    /// A schema's tables as a diagram (the schema's path).
    Diagram { conn: String, path: Vec<String> },
    /// A table's rows (or, `structure`, a schema's tables) compared with another's; `path` is the table or schema.
    Compare { conn: String, path: Vec<String>, structure: bool },
    /// A Redis tool (delete keys, biggest keys, Pub/Sub, Monitor) on a database number.
    Redis { conn: String, db: String, tool: RedisTool },
}

/// What a database tab asks of the workspace and the panel.
pub enum DbRequest {
    Open(Open),
    /// Opened by a single click: a preview tab, replaced by the next one (a double click, or an
    /// unsaved change in it, keeps it), like files in the explorer.
    Preview(Open),
    /// Saved connections changed (expand this one in the panel, if any).
    Changed { expand: Option<String> },
    /// This connection was connected (from the panel): its tabs load.
    Connected(String),
    /// This connection's tree under `path` is read again (a table was made there).
    Refresh { conn: String, path: Vec<String> },
    /// Close this tab.
    Close,
}

/// Rows per page in the Data View.
const PAGE_SIZES: [usize; 4] = [25, 50, 100, 500];

pub struct DbView {
    focus: FocusHandle,
    pub open: Open,
    body: Body,
    _subs: Vec<Subscription>,
    /// Text dragged over in the documents and tables (⌘C copies it).
    sel: sel::Selection,
    editing: Option<Editing>,
    /// Table: the cell the next edit box opens over.
    edit_anchor: Option<usize>,
    /// Table: the opened row before the last click (a double-click puts it back).
    open_before: Option<Option<usize>>,
    /// A column's edge being dragged: (grid, column, where the drag started, its width then).
    col_drag: Option<(Option<usize>, usize, gpui::Pixels, f32)>,
    /// The console's divider being dragged: (where the drag started, the console's height then).
    console_drag: Option<(gpui::Pixels, f32)>,
    /// A right-click menu on a cell, or a button's list (columns, rows per page, export, recent queries, a value's type).
    menu: Option<ui::PopMenu<DbView>>,
    /// The viewer under an open row (made when first needed).
    cell_view: Option<cell::CellView>,
}

enum Body {
    Form(Box<Form>),
    Data(Box<Data>),
    Overview(Box<overview::Overview>),
    Activity(Box<activity_ui::Activity>),
    NewTable(Box<design_ui::NewTable>),
    Diagram(Box<diagram_ui::DiagramTab>),
    Compare(Box<compare_tab::Compare>),
    Redis(Box<redis_ui::RedisTab>),
    Missing(String),
}

struct Form {
    conn: Conn,
    saved: bool,
    name: Entity<Editor>,
    group: Entity<Editor>,
    host: Entity<Editor>,
    port: Entity<Editor>,
    user: Entity<Editor>,
    password: Entity<Editor>,
    database: Entity<Editor>,
    url: Entity<Editor>,
    ssh_host: Entity<Editor>,
    ssh_port: Entity<Editor>,
    ssh_user: Entity<Editor>,
    ssh_key: Entity<Editor>,
    ca_file: Entity<Editor>,
    /// The project a Workspace connection belongs to (none: no folder open).
    project: Option<PathBuf>,
    status: Option<Result<String, String>>,
    busy: bool,
    task: Option<Task<()>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Inner {
    DataView,
    /// SQL: the table's columns, keys and indexes.
    Structure,
    Query,
}

struct Data {
    conn: Conn,
    path: Vec<String>,
    /// Has a Data View (a table…); else it's a query tab only.
    has_data: bool,
    inner: Inner,
    /// The query console under a table: its editor shows (else only its header).
    console_open: bool,
    console_h: f32,
    // Data View
    spec: PageSpec,
    /// What was last read (put back when unsaved changes are kept instead of reading again).
    loaded_spec: PageSpec,
    page: Option<Result<Page, String>>,
    grid: Option<GridView>,
    loading: bool,
    search: Entity<Editor>,
    menu: Option<Menu>,
    search_task: Option<Task<()>>,
    // Query
    query: Entity<Editor>,
    /// What the query box started with (a preview tab is kept once it says something else).
    starter: String,
    results: Vec<GridView>,
    result_ix: usize,
    /// Explain's answer, shown in place of the results.
    plan: Option<db::plan::Plan>,
    query_error: Option<String>,
    running: Option<Instant>,
    took: Option<std::time::Duration>,
    task: Option<Task<()>>,
    query_task: Option<Task<()>>,
    tick: Option<Task<()>>,
    exporting: bool,
    /// How MongoDB documents show.
    doc_mode: DocMode,
    /// A MongoDB collection: Compass's tabs (query bar, aggregations, schema, indexes, validation).
    compass: Option<Box<Compass>>,
    /// What the query editors suggest from.
    names: assist::Shared,
    /// `:name` parameters being asked for, and the values given (kept for the next run).
    params: Option<params::ParamForm>,
    param_values: Vec<(String, String)>,
    focus_params: bool,
    /// A CSV or JSON file read to be added to the table, being mapped.
    import: Option<import_ui::Import>,
    // SQL tables
    /// The WHERE box (a raw condition).
    where_box: Entity<Editor>,
    structure: Option<Result<Arc<db::sql::Structure>, String>>,
    /// Structure edits not saved yet.
    design: design_ui::Design,
    /// Row changes not saved yet (the grid shows the new values).
    pending: Pending,
    cell_edit: Option<CellEdit>,
    /// The SQL of the changes shown under their bar.
    show_sql: bool,
    saving: bool,
    save_error: Option<String>,
}

/// Puts a grid's columns in the order of `old` (those it has), the others after them.
fn keep_column_order(old: &[String], g: &mut Grid) {
    let mut order: Vec<usize> = old.iter().filter_map(|c| g.columns.iter().position(|x| x == c)).collect();
    let rest: Vec<usize> = (0..g.columns.len()).filter(|i| !order.contains(i)).collect();
    order.extend(rest);
    if order.iter().enumerate().all(|(a, b)| a == *b) {
        return;
    }
    g.columns = order.iter().map(|i| g.columns[*i].clone()).collect();
    for row in &mut g.rows {
        *row = order.iter().map(|i| row.get(*i).cloned().flatten()).collect();
    }
}

/// The first statement of a query that changes or deletes data (dropping, deleting, emptying,
/// updating many…), to ask before running it.
pub(crate) fn destructive(kind: Kind, text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let words: &[&str] = match kind {
        Kind::MongoDb => &["dropdatabase(", ".drop(", "dropindex", "dropindexes", "deletemany(", "deleteone(", ".remove(", "updatemany(", "replaceone(", "renamecollection", "\"$out\"", "$out:", "'$out'", "\"$merge\"", "$merge:", "'$merge'", "findoneanddelete", "findandmodify"],
        Kind::Postgres | Kind::SqlServer | Kind::MySql | Kind::Sqlite => &["drop ", "truncate ", "delete ", "update ", "alter ", "merge ", "replace "],
        Kind::Redis => &["flushall", "flushdb", "del ", "unlink ", "rename "],
        Kind::RabbitMq => &["delete ", "/purge", "/contents"],
    };
    let sql = kind.is_sql();
    for (line, low) in text.lines().zip(lower.lines()) {
        let l = low.trim_start();
        // SQL: a statement starting with it (not a column named update_at…); others: anywhere.
        let hit = if sql { words.iter().any(|w| l.starts_with(w) || l.contains(&format!("; {w}")) || l.contains(&format!(";{w}"))) } else { words.iter().any(|w| l.contains(w)) };
        if hit && !l.starts_with("--") && !l.starts_with("//") {
            let shown: String = line.trim().chars().take(120).collect();
            return Some(shown);
        }
    }
    None
}

/// "This changes data: run it?" — `go` runs it when answered yes.
pub(crate) fn confirm_destructive(what: &str, on: &str, weak: gpui::WeakEntity<DbView>, go: fn(&mut DbView, &mut Context<DbView>), cx: &mut Context<DbView>) {
    cx.emit(Request::Ask(crate::dialog::Ask {
        title: "Run a query that changes data?".into(),
        detail: format!("On {on}:\n{what}\n\nIt changes or deletes data, and can't be undone here."),
        buttons: vec!["Run".into()],
        danger: true,
        cancel_default: true,
        cancel_label: None,
        output: None,
        on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
            if let Some(v) = weak.upgrade() {
                v.update(cx, |v, cx| go(v, cx));
            }
        }),
    }));
}

/// What a read-only connection refuses, where the server can't (SQL Server, MongoDB, Redis,
/// RabbitMQ; PostgreSQL, MySQL and SQLite refuse writes themselves): the first thing in the text that writes.
pub(crate) fn writes(kind: Kind, text: &str) -> Option<String> {
    if let Some(what) = destructive(kind, text) {
        return Some(what);
    }
    let lower = text.to_lowercase();
    let hit = |l: &str| match kind {
        Kind::SqlServer => db::sql::statements(kind, l).iter().any(|r| !matches!(l[r.clone()].split(|c: char| !c.is_alphanumeric()).next().unwrap_or(""), "select" | "with" | "use" | "set" | "declare" | "print" | "explain" | "show")),
        Kind::MongoDb => ["insert", "update", "bulkwrite", "createcollection", "createindex", ".save(", "findoneandupdate", "findoneandreplace", "rename", "drop", "delete"].iter().any(|w| l.contains(w)),
        Kind::Redis => l.lines().any(|x| ["set", "setex", "setnx", "mset", "append", "incr", "decr", "incrby", "decrby", "expire", "pexpire", "persist", "move", "copy", "getdel", "setrange", "hset", "hmset", "hsetnx", "hincrby", "hdel", "lpush", "rpush", "lpop", "rpop", "lset", "lrem", "ltrim", "sadd", "srem", "spop", "zadd", "zrem", "xadd", "xdel", "publish", "eval", "evalsha", "script", "config", "shutdown", "restore", "function"].contains(&x.split_whitespace().next().unwrap_or(""))),
        Kind::RabbitMq => l.lines().any(|x| x.starts_with("put ") || (x.starts_with("post ") && !x.contains("/get"))),
        _ => false,
    };
    if hit(&lower) { Some(text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(120).collect()) } else { None }
}

/// Whether a table's first column is an id, kept in view when it scrolls sideways.
fn pinned_first(columns: &[String]) -> bool {
    columns.first().is_some_and(|c| c == "_id" || c.eq_ignore_ascii_case("id"))
}

/// Remembers the fields (columns) of results, for suggestions; MongoDB's nested ones as `a.b`.
fn learn_fields(names: &assist::Shared, g: &Grid) {
    let mut n = names.borrow_mut();
    let mut add = |f: String| {
        if n.fields.len() < 2000 && !n.fields.contains(&f) {
            n.fields.push(f);
        }
    };
    for c in &g.columns {
        add(c.clone());
    }
    fn walk(t: &Tree, prefix: &str, depth: usize, add: &mut dyn FnMut(String)) {
        if let Tree::Object(fields) = t {
            for (k, v) in fields {
                let p = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                if depth > 0 {
                    add(p.clone());
                }
                if depth < 2 {
                    walk(v, &p, depth + 1, add);
                }
            }
        }
    }
    for t in g.trees.iter().flatten().take(50) {
        walk(t, "", 0, &mut add);
    }
}

/// The query editors' coloring: MongoDB's shell is JavaScript; SQL its own.
fn query_lang(kind: Kind) -> &'static str {
    match kind {
        Kind::MongoDb => "js",
        Kind::Postgres | Kind::MySql | Kind::Sqlite => "sql",
        Kind::SqlServer => "tsql",
        Kind::Redis | Kind::RabbitMq => "",
    }
}

fn suggestions(kind: Kind, names: &assist::Shared) -> Option<assist::Suggest> {
    match kind {
        Kind::MongoDb => Some(assist::mongo(names.clone())),
        Kind::Postgres | Kind::SqlServer | Kind::MySql | Kind::Sqlite => Some(assist::sql(names.clone())),
        Kind::Redis | Kind::RabbitMq => None,
    }
}

/// MongoDB documents as cards of fields (like Compass's List), as JSON, or as a table.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DocMode {
    List,
    Json,
    Table,
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    History,
}

/// A grid on screen: the rows, column widths, scroll, the selected cell, the open row and
/// the unfolded parts of its documents.
struct GridView {
    grid: Arc<Grid>,
    /// The widths the columns started with (a double-click on a header's edge puts one back).
    auto_widths: Vec<f32>,
    widths: Vec<f32>,
    types: Vec<String>,
    /// Columns of numbers: right-aligned, in the code font.
    numeric: Vec<bool>,
    list: ListState,
    hscroll: ScrollHandle,
    sel: Option<(usize, usize)>,
    /// SQL: the rows picked with ⌘-click, ⇧-click or ⌘A (⌘C and "Copy rows as" take these).
    rows: BTreeSet<usize>,
    /// Where a ⇧-click's range starts: the last row clicked.
    anchor: Option<usize>,
    open: Option<usize>,
    /// "<row>/<field>/…" of nested values shown open.
    unfolded: HashSet<String>,
    /// Documents being edited in place, by row.
    edits: HashMap<usize, DocEdit>,
    /// Documents being edited as JSON text, by row.
    json_edits: HashMap<usize, JsonEdit>,
}

/// A document's changes, not saved yet (Update saves them, Cancel drops them).
struct DocEdit {
    original: Tree,
    working: Tree,
    ops: Vec<compass::Op>,
    /// Fields changed or added, highlighted.
    changed: HashSet<Vec<Seg>>,
    /// Fields removed but still shown (in red, with an undo) until Update or Cancel.
    removed: Vec<Vec<Seg>>,
    saving: bool,
    error: Option<String>,
}

impl DocEdit {
    /// Anything to save: a change, or a field removed.
    fn modified(&self) -> bool {
        self.working != self.original || !self.removed.is_empty()
    }

    /// The changes as sent: the edits, then the removals (an array's last items first, so the
    /// places of the others hold; nothing inside a field that's removed anyway).
    fn all_ops(&self) -> Vec<compass::Op> {
        let mut gone: Vec<Vec<Seg>> = self.removed.iter().filter(|p| !self.removed.iter().any(|q| q.len() < p.len() && p.starts_with(q))).cloned().collect();
        gone.sort_by(|a, b| {
            for (x, y) in a.iter().zip(b) {
                let o = match (x, y) {
                    (Seg::Idx(i), Seg::Idx(j)) => i.cmp(j),
                    (Seg::Key(k), Seg::Key(l)) => k.cmp(l),
                    (Seg::Key(_), Seg::Idx(_)) => std::cmp::Ordering::Less,
                    (Seg::Idx(_), Seg::Key(_)) => std::cmp::Ordering::Greater,
                };
                if o != std::cmp::Ordering::Equal {
                    return o.reverse();
                }
            }
            b.len().cmp(&a.len())
        });
        self.ops.iter().cloned().chain(gone.into_iter().map(compass::Op::Remove)).collect()
    }

    /// An edit moved things: removals waiting keep pointing at the same fields (a rename, an
    /// array item put before them).
    fn follow(&mut self, op: &compass::Op) {
        for p in &mut self.removed {
            match op {
                compass::Op::Rename(at, new) if p.len() >= at.len() && p.starts_with(at) => p[at.len() - 1] = Seg::Key(new.clone()),
                compass::Op::Insert(parent, at, None, _) if p.len() > parent.len() && p.starts_with(parent) => {
                    if let Seg::Idx(i) = &mut p[parent.len()]
                        && *i >= *at
                    {
                        *i += 1;
                    }
                }
                _ => {}
            }
        }
    }
}

/// The key or value being typed into, in a document's card.
struct Editing {
    which: Option<usize>,
    row: usize,
    path: Vec<Seg>,
    key: bool,
    /// A field just added: its value is asked for next.
    fresh: bool,
    editor: Entity<Editor>,
    _sub: Subscription,
    /// The value's type (Compass's list); picked from the menu when `ty_chosen`.
    ty: &'static str,
    ty_chosen: bool,
    /// Table: the cell it's typed over.
    anchor_col: Option<usize>,
}

/// A document typed whole, as JSON, in its card.
struct JsonEdit {
    editor: Entity<Editor>,
    /// The text it started with (unchanged: nothing to keep when the view is switched).
    initial: String,
    /// Why the text isn't a document (Update waits until it is).
    invalid: Option<String>,
    error: Option<String>,
    saving: bool,
    _sub: Subscription,
}

impl GridView {
    fn new(grid: Grid) -> GridView {
        // Wide enough for the longest of the first rows' values (capped), at ~7px a character.
        let widths: Vec<f32> = (0..grid.columns.len())
            .map(|c| {
                let longest = grid.rows.iter().take(200).map(|r| r.get(c).and_then(|v| v.as_ref()).map(|v| v.chars().count()).unwrap_or(4)).max().unwrap_or(0);
                let chars = longest.max(grid.columns[c].chars().count() + 2).min(48);
                (chars as f32 * 7.9 + 26.).clamp(64., 420.)
            })
            .collect();
        let types = column_types(&grid);
        // The header shows the name and (MongoDB) its type: room for both.
        let widths: Vec<f32> = widths.into_iter().enumerate().map(|(c, w): (usize, f32)| {
            let head = grid.columns[c].chars().count() + types.get(c).map(|t| t.len() + 1).unwrap_or(0) + 3;
            w.max((head as f32 * 7.6 + 26.).min(420.))
        }).collect();
        let numeric = (0..grid.columns.len())
            .map(|c| match types.get(c).filter(|_| grid.trees.is_some()) {
                Some(t) => matches!(t.as_str(), "Int32" | "Int64" | "Double" | "Decimal128"),
                None => {
                    let mut vals = grid.rows.iter().take(200).filter_map(|r| r.get(c)?.as_deref()).peekable();
                    vals.peek().is_some() && vals.all(|v| v.starts_with(|ch: char| ch.is_ascii_digit() || ch == '-' || ch == '.') && v.parse::<f64>().is_ok())
                }
            })
            .collect();
        let list = ListState::new(grid.rows.len(), ListAlignment::Top, gpui::px(600.));
        GridView { grid: Arc::new(grid), auto_widths: widths.clone(), widths, types, numeric, list, hscroll: ScrollHandle::new(), sel: None, rows: BTreeSet::new(), anchor: None, open: None, unfolded: HashSet::new(), edits: HashMap::new(), json_edits: HashMap::new() }
    }

    fn selected_text(&self) -> Option<(String, Option<String>)> {
        let (r, c) = self.sel?;
        Some((self.grid.columns.get(c)?.clone(), self.grid.rows.get(r)?.get(c)?.clone()))
    }
}

fn input(placeholder: &str, text: &str, cx: &mut App) -> Entity<Editor> {
    cx.new(|cx| {
        let mut ed = Editor::new(EditorMode::SingleLine, cx);
        ed.placeholder = placeholder.to_string().into();
        ed.set_text(text, cx);
        ed
    })
}

impl EventEmitter<Request> for DbView {}

impl DbView {
    pub fn new(open: Open, project: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        let find = |id: &str| db::load().into_iter().find(|c| c.id == id);
        let body = match &open {
            Open::New => Body::Form(Box::new(Form::new(Conn::new(Kind::Postgres), false, project, &mut subs, window, cx))),
            Open::Edit(id) => match find(id) {
                Some(c) => Body::Form(Box::new(Form::new(c, true, project, &mut subs, window, cx))),
                None => Body::Missing("This connection was deleted.".into()),
            },
            Open::Database { conn, db } => match find(conn) {
                Some(c) => Body::Overview(Box::new(overview::Overview::new(c, db.clone()))),
                None => Body::Missing("This connection was deleted.".into()),
            },
            Open::Activity { conn } => match find(conn) {
                Some(c) => Body::Activity(Box::new(activity_ui::Activity::new(c))),
                None => Body::Missing("This connection was deleted.".into()),
            },
            Open::Redis { conn, db, tool } => match find(conn) {
                Some(c) => Body::Redis(Box::new(redis_ui::RedisTab::new(c, db.clone(), tool.clone(), cx))),
                None => Body::Missing("This connection was deleted.".into()),
            },
            Open::Compare { conn, path, structure } => match find(conn) {
                Some(c) => Body::Compare(Box::new(compare_tab::Compare::new(c, path.clone(), *structure, cx))),
                None => Body::Missing("This connection was deleted.".into()),
            },
            Open::Diagram { conn, path } => match find(conn) {
                Some(c) => Body::Diagram(Box::new(diagram_ui::DiagramTab::new(c, path.clone()))),
                None => Body::Missing("This connection was deleted.".into()),
            },
            Open::NewTable { conn, path } => match find(conn) {
                Some(c) if c.read_only => Body::Missing(format!("{} is read-only: a table can't be made on it.", c.title())),
                Some(c) => Body::NewTable(Box::new(design_ui::NewTable::new(c, path.clone(), cx))),
                None => Body::Missing("This connection was deleted.".into()),
            },
            Open::Data { conn, path } | Open::Query { conn, path } => match find(conn) {
                Some(c) => {
                    let has_data = matches!(open, Open::Data { .. });
                    let starter = db::starter_query(c.kind, path);
                    let search = input("Contains", "", cx);
                    let filter = sql_ui::take_filter(&open).unwrap_or_default();
                    let where_box = input("WHERE, e.g. id > 10 AND name IS NOT NULL", &filter, cx);
                    subs.push(cx.subscribe_in(&where_box, window, |v: &mut DbView, _, ev: &EditorEvent, _, cx| {
                        if matches!(ev, EditorEvent::Submit) {
                            v.apply_where(cx);
                        }
                    }));
                    // Names the suggestions use: collections or tables, fields or columns.
                    let names: assist::Shared = Default::default();
                    let lang = query_lang(c.kind);
                    let suggest = suggestions(c.kind, &names);
                    let query = cx.new(|cx| {
                        let mut ed = Editor::new(EditorMode::Full, cx);
                        ed.set_text(&starter, cx);
                        ed.set_language(lang, cx);
                        ed.suggest = suggest.clone();
                        ed
                    });
                    subs.push(cx.subscribe_in(&search, window, |v: &mut DbView, _, ev: &EditorEvent, _, cx| match ev {
                        EditorEvent::Submit => v.search_now(cx),
                        EditorEvent::Changed => v.search_soon(cx),
                        _ => {}
                    }));
                    let compass = (has_data && c.kind == Kind::MongoDb && path.len() == 2).then(|| Box::new(Compass::new(&names, &mut subs, window, cx)));
                    let data = Data {
                        conn: c,
                        path: path.clone(),
                        has_data,
                        inner: if has_data { Inner::DataView } else { Inner::Query },
                        console_open: !has_data,
                        console_h: 200.,
                        spec: PageSpec { limit: PAGE_SIZES[0], mongo: compass.as_ref().map(|_| Default::default()), filter, ..Default::default() },
                        loaded_spec: PageSpec::default(),
                        page: None,
                        grid: None,
                        loading: false,
                        search,
                        menu: None,
                        search_task: None,
                        query,
                        starter: starter.clone(),
                        results: Vec::new(),
                        result_ix: 0,
                        plan: None,
                        query_error: None,
                        running: None,
                        took: None,
                        task: None,
                        query_task: None,
                        tick: None,
                        exporting: false,
                        doc_mode: DocMode::List,
                        compass,
                        names,
                        params: None,
                        param_values: Vec::new(),
                        focus_params: false,
                        import: None,
                        where_box,
                        structure: None,
                        design: Default::default(),
                        pending: Pending::default(),
                        cell_edit: None,
                        show_sql: false,
                        saving: false,
                        save_error: None,
                    };
                    Body::Data(Box::new(data))
                }
                None => Body::Missing("This connection was deleted.".into()),
            },
        };
        let mut v = DbView { focus: cx.focus_handle(), open, body, _subs: subs, sel: sel::Selection::default(), editing: None, edit_anchor: None, open_before: None, col_drag: None, console_drag: None, menu: None, cell_view: None };
        v.load(cx);
        v.learn_names(cx);
        v.load_overview(cx);
        // The Indexes tab shows how many there are, like Compass.
        if matches!(&v.body, Body::Data(d) if d.compass.is_some()) {
            v.load_indexes(cx);
        }
        v.load_secret(cx);
        if matches!(v.body, Body::Activity(_)) {
            v.start_activity(cx);
        }
        if matches!(v.body, Body::Diagram(_)) {
            v.load_diagram(cx);
        }
        if matches!(v.body, Body::Compare(_)) {
            v.load_compare_options(cx);
        }
        v.start_redis_tool(cx);
        v
    }

    /// A saved connection's password (or connection string) into the form, read in the
    /// background: the Keychain may ask first, and the window shouldn't freeze meanwhile.
    fn load_secret(&mut self, cx: &mut Context<Self>) {
        let Body::Form(f) = &mut self.body else { return };
        if !f.saved {
            return;
        }
        let read = engine::run(engine::secret(f.conn.id.clone()));
        f.task = Some(cx.spawn(async move |this, cx| {
            let secret = read.await.unwrap_or_default();
            this.update(cx, |v, cx| {
                if let Some(f) = v.form_mut() {
                    let target = if f.conn.use_url { f.url.clone() } else { f.password.clone() };
                    if target.read(cx).text().is_empty() {
                        target.update(cx, |e, cx| e.set_text(&secret, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn focus_target(&self, cx: &App) -> FocusHandle {
        match &self.body {
            Body::Form(f) => f.name.read(cx).focus_target(cx),
            Body::Data(d) if d.inner == Inner::Query && (d.console_open || d.compass.is_some()) => d.query.read(cx).focus_target(cx),
            Body::Data(d) if d.compass.as_ref().and_then(|c| c.focus_target(cx)).is_some() => d.compass.as_ref().and_then(|c| c.focus_target(cx)).unwrap(),
            _ => self.focus.clone(),
        }
    }

    /// The tab's title: what it shows, and (for the tooltip) where.
    pub fn title(&self) -> (String, String) {
        match &self.body {
            Body::Form(f) if f.saved => (format!("Edit: {}", f.conn.title()), String::new()),
            Body::Form(_) => ("Connect".into(), String::new()),
            Body::Data(d) => {
                let what = d.path.last().cloned().unwrap_or_else(|| d.conn.title());
                // The connection's own name when it has one, else its type.
                let who = if d.conn.name.trim().is_empty() { d.conn.kind.label().to_string() } else { d.conn.title() };
                if d.has_data { (format!("{who}: {what}"), d.path.join(" / ")) } else { (format!("Query: {what}"), d.conn.title()) }
            }
            Body::Overview(o) => (o.db.clone(), o.conn.title()),
            Body::Activity(a) => ("Server activity".into(), a.conn.title()),
            Body::NewTable(n) => ("New table".into(), n.conn.title()),
            Body::Diagram(t) => (format!("Diagram: {}", t.schema.last().cloned().unwrap_or_default()), t.conn.title()),
            Body::Compare(c) => (format!("Compare: {}", c.left.last().cloned().unwrap_or_default()), c.conn.title()),
            Body::Redis(r) => (r.tool_title().to_string(), r.conn.title()),
            Body::Missing(_) => ("Database".into(), String::new()),
        }
    }


    /// The color its connection is marked with (the tab shows it).
    pub fn mark(&self) -> Option<u32> {
        match &self.body {
            Body::Data(d) => d.conn.mark(),
            Body::Overview(o) => o.conn.mark(),
            Body::Activity(a) => a.conn.mark(),
            Body::NewTable(n) => n.conn.mark(),
            Body::Diagram(t) => t.conn.mark(),
            Body::Compare(c) => c.conn.mark(),
            Body::Redis(r) => r.conn.mark(),
            _ => None,
        }
    }

    /// Its type (the form's follows the type chosen).
    pub fn kind(&self) -> Option<Kind> {
        match &self.body {
            Body::Form(f) => Some(f.conn.kind),
            Body::Data(d) => Some(d.conn.kind),
            Body::Overview(o) => Some(o.conn.kind),
            Body::Activity(a) => Some(a.conn.kind),
            Body::NewTable(n) => Some(n.conn.kind),
            Body::Diagram(t) => Some(t.conn.kind),
            Body::Compare(c) => Some(c.conn.kind),
            Body::Redis(r) => Some(r.conn.kind),
            Body::Missing(_) => None,
        }
    }

    /// The connection it uses (data and query tabs).
    pub fn conn_id(&self) -> Option<String> {
        match &self.body {
            Body::Data(d) => Some(d.conn.id.clone()),
            Body::Overview(o) => Some(o.conn.id.clone()),
            Body::Activity(a) => Some(a.conn.id.clone()),
            Body::NewTable(n) => Some(n.conn.id.clone()),
            Body::Diagram(t) => Some(t.conn.id.clone()),
            Body::Compare(c) => Some(c.conn.id.clone()),
            Body::Redis(r) => Some(r.conn.id.clone()),
            _ => None,
        }
    }

    /// Its connection was connected: loads what it shows.
    pub fn reconnected(&mut self, cx: &mut Context<Self>) {
        let waiting = matches!(&self.body, Body::Data(d) if d.page.as_ref().is_none_or(|p| p.is_err()));
        if waiting {
            self.load(cx);
        }
        if matches!(&self.body, Body::Overview(o) if o.list.as_ref().is_none_or(|l| l.is_err())) {
            self.load_overview(cx);
        }
        if matches!(&self.body, Body::Activity(_)) {
            self.load_activity(cx);
        }
        if matches!(&self.body, Body::Diagram(_)) {
            self.load_diagram(cx);
        }
        if matches!(&self.body, Body::Compare(c) if c.needs_options()) {
            self.load_compare_options(cx);
        }
        self.redis_reconnected(cx);
    }

    /// Whether this tab shows `open` (to switch to it instead of opening another).
    pub fn shows(&self, open: &Open) -> bool {
        matches!(open, Open::Edit(_) | Open::Data { .. } | Open::Database { .. } | Open::Activity { .. } | Open::Diagram { .. }) && &self.open == open && !sql_ui::has_filter(open)
    }

    /// A saved connection changed: data tabs use its new settings.
    pub fn conn_changed(&mut self, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body {
            match db::load().into_iter().find(|c| c.id == d.conn.id) {
                Some(c) => d.conn = c,
                None => self.body = Body::Missing("This connection was deleted.".into()),
            }
            cx.notify();
        }
    }

    // ------------------------------------------------------------ data view

    /// Documents changed in place and not saved yet (or being typed into).
    /// Worth keeping when a preview would replace it: unsaved changes, or a query typed.
    pub fn wants_keeping(&self, cx: &App) -> bool {
        self.has_unsaved(cx) || matches!(&self.body, Body::Data(d) if d.query.read(cx).text().trim() != d.starter.trim())
    }

    /// What to open again after a restart, and the query typed in it.
    pub fn session_state(&self, cx: &App) -> Option<(Open, Option<String>)> {
        match &self.body {
            Body::Data(d) => {
                let text = d.query.read(cx).text();
                Some((self.open.clone(), (text.trim() != d.starter.trim()).then_some(text)))
            }
            Body::Overview(_) | Body::Activity(_) | Body::Diagram(_) => Some((self.open.clone(), None)),
            _ => None,
        }
    }

    /// Puts a query in the box.
    pub fn set_query(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Body::Data(d) = &self.body {
            let q = d.query.clone();
            q.update(cx, |e, cx| e.set_text(text, cx));
        }
    }

    /// Its tab closes: a query typed and not run is kept in the history.
    pub fn keep_query(&self, cx: &App) {
        if let Body::Data(d) = &self.body {
            let text = d.query.read(cx).text();
            if text.trim() != d.starter.trim() {
                history::remember(&d.conn.id, &d.path, &text);
            }
        }
    }

    fn has_unsaved(&self, cx: &App) -> bool {
        let Body::Data(d) = &self.body else { return false };
        if !d.pending.is_empty() || !d.design.edits.is_empty() {
            return true;
        }
        let Some(g) = &d.grid else { return false };
        self.editing.as_ref().is_some_and(|e| e.which.is_none())
            || g.edits.values().any(|e| e.modified())
            || g.json_edits.values().any(|j| j.editor.read(cx).text() != j.initial)
    }

    /// Reads the rows (again). Unsaved changes in them are asked about first: kept, nothing is
    /// read and the view stays as it was (its sort, page, query); or discarded.
    fn load(&mut self, cx: &mut Context<Self>) {
        if !self.has_unsaved(cx) {
            return self.load_now(cx);
        }
        let Body::Data(d) = &mut self.body else { return };
        let wanted = std::mem::replace(&mut d.spec, d.loaded_spec.clone());
        let weak = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: "Discard unsaved changes?".into(),
            detail: "The rows are read again: changes not saved are lost.".into(),
            buttons: vec!["Discard changes".into()],
            danger: true,
            cancel_default: true,
            cancel_label: Some("Keep editing"),
            output: None,
            on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
                let wanted = wanted.clone();
                if let Some(v) = weak.upgrade() {
                    v.update(cx, |v, cx| {
                        v.editing = None;
                        if let Body::Data(d) = &mut v.body {
                            d.spec = wanted;
                            d.pending = Pending::default();
                            d.design = Default::default();
                            d.cell_edit = None;
                            if let Some(g) = &mut d.grid {
                                g.edits.clear();
                                g.json_edits.clear();
                            }
                        }
                        v.load_now(cx);
                    });
                }
            }),
        }));
        cx.notify();
    }

    fn load_now(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        if !d.has_data {
            return;
        }
        d.loaded_spec = d.spec.clone();
        d.loading = true;
        d.save_error = None;
        let work = engine::run(engine::page(d.conn.clone(), d.path.clone(), d.spec.clone()));
        d.task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Body::Data(d) = &mut v.body {
                    d.loading = false;
                    let keep_cols = d.grid.as_ref().map(|g| g.grid.columns.clone());
                    d.grid = r.as_ref().ok().map(|p| {
                        let mut grid = p.grid.clone();
                        // Columns stay in the order shown (sorting puts other documents first,
                        // whose fields may come in another order); new ones go at the end.
                        if let Some(old) = &keep_cols {
                            keep_column_order(old, &mut grid);
                        }
                        let mut g = GridView::new(grid);
                        // Columns seen before keep their widths (also as dragged), so nothing jumps.
                        if let Some(old) = &d.grid {
                            for (i, c) in g.grid.columns.iter().enumerate() {
                                if let Some(j) = old.grid.columns.iter().position(|x| x == c) {
                                    g.widths[i] = old.widths[j];
                                }
                            }
                        }
                        // Sorting, paging, a save or refresh keeps the place: the columns in view (sorted
                        // documents can list their fields in another order, so whatever they are), and
                        // what was opened in the documents.
                        if let Some(old) = &d.grid {
                            g.hscroll = old.hscroll.clone();
                            g.unfolded = old.unfolded.clone();
                        }
                        g
                    });
                    if let Ok(p) = &r {
                        learn_fields(&d.names, &p.grid);
                        d.pending = Pending::of(p.grid.rows.len());
                        d.cell_edit = None;
                    }
                    v.sel.reset();
                    // The rows were read again: an edit box open in one of them goes.
                    if v.editing.as_ref().is_some_and(|e| e.which.is_none()) {
                        v.editing = None;
                    }
                    d.page = Some(r);
                }
                v.load_structure(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The collections (or tables and views) the suggestions offer, read once in the background.
    fn learn_names(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &self.body else { return };
        if suggestions(d.conn.kind, &d.names).is_none() {
            return;
        }
        let (conn, names) = (d.conn.clone(), d.names.clone());
        // Where its tables are: the tab's database (MongoDB), or the database it's on.
        let start: Vec<String> = d.path.iter().take(1).cloned().collect();
        let work = engine::run(async move {
            let mut found = Vec::new();
            let mut queue = vec![(start, 0)];
            let mut calls = 0;
            while let Some((path, depth)) = queue.pop() {
                calls += 1;
                if calls > 30 {
                    break;
                }
                let parent = path.clone();
                let Ok(nodes) = engine::children(conn.clone(), path).await else { continue };
                // ⌘P offers these next time, without anyone expanding the tree.
                let leaves: Vec<Vec<String>> = nodes.iter().filter(|n| n.kind.is_leaf()).map(|n| n.path.clone()).collect();
                if !leaves.is_empty() {
                    db::known::remember(&conn.id, &parent, leaves);
                }
                for n in nodes {
                    match n.kind {
                        db::NodeKind::Table | db::NodeKind::View | db::NodeKind::Collection => found.push(n.label),
                        db::NodeKind::Database | db::NodeKind::Schema | db::NodeKind::Folder if depth < 3 && !matches!(n.label.as_str(), "admin" | "config" | "local" | "information_schema" | "pg_catalog") => queue.push((n.path, depth + 1)),
                        _ => {}
                    }
                }
            }
            Ok::<_, anyhow::Error>(found)
        });
        cx.spawn(async move |_, _| {
            // As they are now (one dropped is gone, one created there).
            if let Ok(mut found) = work.await {
                found.dedup();
                names.borrow_mut().tables = found;
            }
        })
        .detach();
    }

    fn search_now(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        let text = d.search.read(cx).text();
        if text.trim() == d.spec.search.trim() {
            return;
        }
        d.spec.search = text;
        d.spec.offset = 0;
        d.search_task = None;
        self.load(cx);
    }

    /// Searches once typing pauses.
    fn search_soon(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        d.search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(450)).await;
            this.update(cx, |v, cx| v.search_now(cx)).ok();
        }));
    }

    fn set_page(&mut self, offset: usize, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body {
            d.spec.offset = offset;
            self.load(cx);
        }
    }

    fn sort_by(&mut self, col: String, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body {
            // Ascending, descending, unsorted.
            d.spec.sort = match d.spec.sort.take() {
                Some((c, false)) if c == col => Some((c, true)),
                Some((c, true)) if c == col => None,
                _ => Some((col, false)),
            };
            d.spec.offset = 0;
            // MongoDB: the query bar's Sort says it too (one sort, shown where it's set).
            if let Some(c) = d.compass.as_deref() {
                let text = match &d.spec.sort {
                    Some((col, desc)) => format!("{{ {}: {} }}", Tree::key(col, TextStyle::Shell), if *desc { -1 } else { 1 }),
                    None => String::new(),
                };
                c.set_sort_text(&text, cx);
                if let Some(q) = &mut d.spec.mongo {
                    q.sort = text;
                }
            }
            self.load(cx);
        }
    }

    fn refresh_data(&mut self, _: &RefreshData, _: &mut Window, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body {
            d.structure = None;
        }
        self.learn_names(cx);
        self.load(cx);
    }

    /// RabbitMQ: shows up to 10 messages of the queue, which stay in it.
    fn peek_messages(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        let [_, vhost, name] = d.path.as_slice() else { return };
        let q = format!(
            "POST /api/queues/{}/{}/get\n{{\"count\": 10, \"ackmode\": \"ack_requeue_true\", \"encoding\": \"auto\", \"truncate\": 50000}}",
            crate::db_view::enc(vhost),
            crate::db_view::enc(name)
        );
        d.query.update(cx, |e, cx| e.set_text(&q, cx));
        d.inner = Inner::Query;
        d.console_open = true;
        self.run_query(&RunQuery, &mut None, cx);
    }

    // ------------------------------------------------------------ query

    /// ⌘↵: runs what's on show (a MongoDB collection's find or pipeline, else the query).
    fn run(&mut self, _: &RunQuery, _: &mut Window, cx: &mut Context<Self>) {
        // A cell being typed into keeps ⌘↵ to itself.
        if let Body::Data(d) = &self.body && d.cell_edit.is_some() {
            return self.finish_cell_edit(true, cx);
        }
        if let Body::Data(d) = &self.body
            && d.inner == Inner::DataView
            && let Some(c) = &d.compass
        {
            match c.tab {
                CTab::Documents => return self.find(cx),
                CTab::Aggregations => return self.run_pipeline(cx),
                _ => return,
            }
        }
        self.run_query(&RunQuery, &mut None, cx);
    }

    fn run_query(&mut self, _: &RunQuery, _: &mut Option<()>, cx: &mut Context<Self>) {
        self.run_query_checked(false, false, cx);
    }

    /// ⇧⌘↵: everything in the editor.
    fn run_all(&mut self, _: &RunAll, _: &mut Window, cx: &mut Context<Self>) {
        self.run_query_checked(false, true, cx);
    }

    /// ⌥⌘E: the plan of the selection or the statement at the cursor, without running it.
    fn explain_action(&mut self, _: &ExplainQuery, _: &mut Window, cx: &mut Context<Self>) {
        self.explain_query(false, cx);
    }

    /// Explain (`analyze`: runs the query too and measures each step).
    fn explain_query(&mut self, analyze: bool, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        if d.running.is_some() {
            return;
        }
        d.inner = Inner::Query;
        let sql = db::plan::wrap(d.conn.kind, &query_text(d, false, cx), analyze);
        match sql {
            Ok(sql) => self.run_or_ask(sql, Some(analyze), cx),
            Err(e) => {
                d.query_error = Some(e);
                d.plan = None;
                cx.notify();
            }
        }
    }

    /// ⇧⌥F (and the `format` command) in a query tab: the selection, else the whole query, laid out.
    pub fn format_sql(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let Body::Data(d) = &self.body else { return Err("Open a file to format it".into()) };
        if !d.conn.kind.is_sql() || !(d.console_open || d.inner == Inner::Query) {
            return Err("Format works on SQL in the query editor".into());
        }
        let (kind, query) = (d.conn.kind, d.query.clone());
        let (whole, range) = (query.read(cx).text(), query.read(cx).buf.sel.range());
        // The selection is in characters.
        let at = |n: usize| whole.char_indices().nth(n).map_or(whole.len(), |(i, _)| i);
        let (from, to) = if range.is_empty() { (0, whole.len()) } else { (at(range.start), at(range.end)) };
        let formatted = db::format::format_sql(kind, &whole[from..to]);
        query.update(cx, |q, cx| q.apply_format(&format!("{}{formatted}{}", &whole[..from], &whole[to..]), cx));
        cx.notify();
        Ok(())
    }

    /// Asks first when the query changes or deletes data (unless `confirmed`). SQL runs the
    /// selection, else the statement under the cursor; `all` runs everything.
    fn run_query_checked(&mut self, confirmed: bool, all: bool, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        if d.running.is_some() {
            return;
        }
        d.inner = Inner::Query;
        let text = query_text(d, all, cx);
        if d.conn.read_only && let Some(what) = writes(d.conn.kind, &text) {
            d.query_error = Some(format!("{} is read-only: this changes data.\n{what}", d.conn.title()));
            return cx.notify();
        }
        if !confirmed && let Some(what) = destructive(d.conn.kind, &text) {
            let weak = cx.entity().downgrade();
            let go: fn(&mut DbView, &mut Context<DbView>) = if all { |v, cx| v.run_query_checked(true, true, cx) } else { |v, cx| v.run_query_checked(true, false, cx) };
            return confirm_destructive(&what, &d.conn.title(), weak, go, cx);
        }
        history::remember(&d.conn.id, &d.path, &text);
        self.run_or_ask(text, None, cx);
    }

    /// Sends `text` to the server and shows what comes back: rows, or (`explain`: whether it
    /// analyzes) a plan.
    fn run_text(&mut self, text: String, explain: Option<bool>, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        // Tables or collections made, dropped or renamed: the suggestions learn them again after.
        let lower = text.to_lowercase();
        let reshapes = explain.is_none() && ["create ", "drop", "rename", "alter ", "createcollection"].iter().any(|w| lower.contains(w));
        let scope = scope_of(d.conn.kind, &d.path);
        let work = engine::run(engine::query(d.conn.clone(), scope, text));
        d.running = Some(Instant::now());
        d.query_error = None;
        d.plan = None;
        // The elapsed time ticks while it runs.
        d.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                let going = this.update(cx, |v, cx| {
                    cx.notify();
                    matches!(&v.body, Body::Data(d) if d.running.is_some())
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        }));
        d.query_task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Body::Data(d) = &mut v.body {
                    d.took = d.running.take().map(|t| t.elapsed());
                    match r {
                        Ok(grids) if explain.is_some() => match db::plan::parse(d.conn.kind, &grids, explain == Some(true)) {
                            Ok(plan) => {
                                d.results.clear();
                                d.plan = Some(plan);
                            }
                            Err(e) => d.query_error = Some(e),
                        },
                        Ok(grids) => {
                            for g in &grids {
                                learn_fields(&d.names, g);
                            }
                            d.results = grids.into_iter().map(GridView::new).collect();
                            // The last result with rows is the interesting one.
                            d.result_ix = d.results.iter().rposition(|g| !g.grid.columns.is_empty()).unwrap_or(d.results.len().saturating_sub(1));
                        }
                        Err(e) => d.query_error = Some(e),
                    }
                }
                if reshapes {
                    v.learn_names(cx);
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The grid on show: (which, its open row).
    fn shown_grid(&self) -> Option<(Option<usize>, Option<usize>)> {
        let Body::Data(d) = &self.body else { return None };
        match d.inner {
            Inner::DataView => d.grid.as_ref().map(|g| (None, g.open)),
            Inner::Query => d.results.get(d.result_ix).map(|g| (Some(d.result_ix), g.open)),
            Inner::Structure => None,
        }
    }

    fn row_up(&mut self, _: &RowUp, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((which, Some(r))) = self.shown_grid() {
            self.open_row(which, r.saturating_sub(1), cx);
        }
    }

    fn row_down(&mut self, _: &RowDown, _: &mut Window, cx: &mut Context<Self>) {
        match self.shown_grid() {
            Some((which, Some(r))) => self.open_row(which, r + 1, cx),
            Some((which, None)) => self.open_row(which, 0, cx),
            None => {}
        }
    }

    /// Esc: closes the menu, else the open row.
    fn close_detail(&mut self, _: &CloseDetail, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            return cx.notify();
        }
        if matches!(&self.body, Body::Data(d) if d.cell_edit.is_some()) {
            return self.finish_cell_edit(false, cx);
        }
        let Body::Data(d) = &mut self.body else { return };
        if d.menu.take().is_some() {
            return cx.notify();
        }
        if let Some(c) = d.compass.as_deref_mut()
            && c.explain.is_some()
        {
            c.explain = None;
            return cx.notify();
        }
        if let Some((which, _)) = self.shown_grid()
            && let Some(gv) = self.grid_of_mut(which)
            && !gv.rows.is_empty()
        {
            gv.rows.clear();
            return cx.notify();
        }
        if let Some((which, Some(r))) = self.shown_grid()
            && let Some(gv) = self.grid_of_mut(which)
        {
            gv.open = None;
            gv.list.splice(r..r + 1, 1);
            cx.notify();
        }
    }

    /// MongoDB: List, JSON or Table (every grid's rows are measured again).
    fn set_doc_mode(&mut self, mode: DocMode, cx: &mut Context<Self>) {
        // A key or value being typed is kept; a document typed as JSON becomes its change, so
        // every view shows it (with Cancel and Update) until it's saved or dropped.
        if self.editing.is_some() && !self.commit_edit_quietly(cx) {
            return; // fix what's typed first (the bar says why)
        }
        let mut carried: Vec<(Option<usize>, usize, mongodb::bson::Document)> = Vec::new();
        if let Body::Data(d) = &self.body
            && let Some(g) = &d.grid
        {
            for (r, j) in &g.json_edits {
                let text = j.editor.read(cx).text();
                if text != j.initial
                    && let Ok(doc) = compass::parse_document(&text)
                {
                    carried.push((None, *r, doc));
                }
            }
        }
        // Opened and not typed in: just closed.
        if let Body::Data(d) = &mut self.body
            && let Some(g) = &mut d.grid
        {
            let untouched: Vec<usize> = g.json_edits.iter().filter(|(_, j)| j.editor.read(cx).text() == j.initial).map(|(r, _)| *r).collect();
            for r in untouched {
                g.json_edits.remove(&r);
            }
        }
        for (which, r, doc) in carried {
            if let Some(g) = self.grid_of_mut(which) {
                g.json_edits.remove(&r);
            }
            self.edit_op(which, r, compass::Op::Replace(doc), None, cx);
        }
        let Body::Data(d) = &mut self.body else { return };
        d.doc_mode = mode;
        self.sel.reset();
        let agg = d.compass.as_deref_mut().and_then(|c| c.agg.as_mut());
        for gv in d.grid.iter_mut().chain(d.results.iter_mut()).chain(agg) {
            // The same document stays at the top (the rows are measured again for the new view).
            let top = gv.list.logical_scroll_top().item_ix;
            gv.list.reset(gv.grid.rows.len());
            gv.list.scroll_to(gpui::ListOffset { item_ix: top, offset_in_item: px(0.) });
        }
        cx.notify();
    }

    /// Refresh, or Stop while reading (the rows shown stay).
    fn stop_or_load(&mut self, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body
            && d.loading
        {
            d.task = None; // dropping it stops the work
            d.loading = false;
            d.spec = d.grid.as_ref().map(|_| d.loaded_spec.clone()).unwrap_or_else(|| d.spec.clone());
            return cx.notify();
        }
        if let Body::Data(d) = &mut self.body {
            d.structure = None;
        }
        self.learn_names(cx);
        self.load(cx);
    }

    /// Run, or Stop while running.
    fn stop_or_run(&mut self, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body
            && d.running.is_some()
        {
            d.query_task = None;
            d.tick = None;
            d.took = d.running.take().map(|t| t.elapsed());
            d.query_error = Some("Stopped".into());
            return cx.notify();
        }
        self.run_query(&RunQuery, &mut None, cx);
    }

    /// ⌘A: every row shown (the page), as ⌘C copies it: tab-separated in a table, documents as text.
    /// SQL tables pick the rows (they show picked); the rest select the text.
    fn select_all_rows(&mut self, _: &SelectAllRows, _: &mut Window, cx: &mut Context<Self>) {
        let Some((which, _)) = self.shown_grid() else { return };
        if self.rows_pickable() {
            if let Some(gv) = self.grid_of_mut(which) {
                gv.rows = (0..gv.grid.rows.len()).collect();
                gv.sel = None;
            }
            self.sel.reset();
            return cx.notify();
        }
        let Some(gv) = self.grid_of(which) else { return };
        let g = &gv.grid;
        let text = match (self.doc_mode(gv), &g.trees) {
            (DocMode::Table, _) | (_, None) => std::iter::once(g.columns.join("\t")).chain(g.rows.iter().map(|r| r.iter().map(|c| c.clone().unwrap_or_default()).collect::<Vec<_>>().join("\t"))).collect::<Vec<_>>().join("\n"),
            (mode, Some(trees)) => trees.iter().map(|t| t.text(if mode == DocMode::Json { TextStyle::Json } else { TextStyle::Shell })).collect::<Vec<_>>().join("\n"),
        };
        self.sel.select_all(text);
        cx.notify();
    }

    /// Whether rows of the grid on show can be picked (SQL tables and results).
    fn rows_pickable(&self) -> bool {
        matches!(&self.body, Body::Data(d) if d.conn.kind.is_sql() && d.compass.is_none())
    }

    /// The rows picked in the grid, copied as `how` (INSERTs name the table when the grid is one).
    fn copy_rows_as(&mut self, which: Option<usize>, how: db::copy::CopyAs, cx: &mut Context<Self>) {
        let Body::Data(d) = &self.body else { return };
        let Some(gv) = (match which {
            None => d.grid.as_ref(),
            Some(i) => d.results.get(i),
        }) else {
            return;
        };
        let rows: Vec<usize> = gv.rows.iter().copied().collect();
        let table = if which.is_none() { db::sql::table_ref(d.conn.kind, &d.path) } else { None };
        let text = db::copy::rows_as(d.conn.kind, table.as_deref().unwrap_or("table_name"), &gv.grid, &rows, how);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// ⌘C: the text dragged over, else the rows picked (as TSV), else the selected cell.
    fn copy_cell(&mut self, _: &CopyCell, _: &mut Window, cx: &mut Context<Self>) {
        let dragged = self.sel.text();
        if !dragged.is_empty() {
            return cx.write_to_clipboard(ClipboardItem::new_string(dragged));
        }
        if let Some((which, _)) = self.shown_grid()
            && self.grid_of(which).is_some_and(|g| !g.rows.is_empty())
        {
            return self.copy_rows_as(which, db::copy::CopyAs::Tsv, cx);
        }
        let Body::Data(d) = &self.body else { return };
        let gv = if d.inner == Inner::Query { d.results.get(d.result_ix) } else { d.grid.as_ref() };
        if let Some((_, v)) = gv.and_then(|g| g.selected_text()) {
            cx.write_to_clipboard(ClipboardItem::new_string(v.unwrap_or_else(|| "NULL".into())));
        }
    }
}


/// What a run sends: everything (`all`), the selection, or for SQL the statement at the cursor.
fn query_text(d: &Data, all: bool, cx: &App) -> String {
    let ed = d.query.read(cx);
    let sel = ed.buf.sel.range();
    let whole = ed.text();
    if all {
        whole
    } else if !sel.is_empty() {
        ed.buf.slice(sel)
    } else if d.conn.kind.is_sql() {
        let at = whole.char_indices().nth(ed.buf.sel.head).map_or(whole.len(), |(i, _)| i);
        db::sql::statement_at(d.conn.kind, &whole, at).map(|r| whole[r].to_string()).unwrap_or_default()
    } else {
        whole
    }
}

/// Where a tab's queries run: its database (and MongoDB collection).
fn scope_of(kind: Kind, path: &[String]) -> Scope {
    match kind {
        Kind::Postgres | Kind::SqlServer | Kind::MySql | Kind::Redis => Scope { database: path.first().cloned(), collection: None },
        Kind::Sqlite => Scope::default(),
        Kind::MongoDb => Scope { database: path.first().cloned(), collection: path.get(1).cloned() },
        Kind::RabbitMq => Scope::default(),
    }
}

#[cfg(test)]
impl DbView {
    fn field(&self, name: &str) -> Option<Entity<Editor>> {
        let Body::Form(f) = &self.body else { return None };
        Some(match name {
            "name" => f.name.clone(),
            "group" => f.group.clone(),
            "host" => f.host.clone(),
            "port" => f.port.clone(),
            "user" => f.user.clone(),
            "password" => f.password.clone(),
            "database" => f.database.clone(),
            "url" => f.url.clone(),
            _ => return None,
        })
    }

    pub fn form_text(&self, name: &str, cx: &App) -> String {
        self.field(name).map(|e| e.read(cx).text()).unwrap_or_default()
    }

    pub fn fill(&mut self, name: &str, text: &str, cx: &mut Context<Self>) {
        if let Some(e) = self.field(name) {
            e.update(cx, |e, cx| e.set_text(text, cx));
        }
    }

    pub fn form_status(&self) -> Option<Result<String, String>> {
        match &self.body {
            Body::Form(f) => f.status.clone(),
            _ => None,
        }
    }

    /// The Data View's rows shown and total.
    pub fn data_summary(&self) -> Option<(Vec<String>, usize, Option<u64>)> {
        let Body::Data(d) = &self.body else { return None };
        let g = d.grid.as_ref()?;
        let total = match &d.page {
            Some(Ok(p)) => p.total,
            _ => None,
        };
        Some((g.grid.columns.clone(), g.grid.rows.len(), total))
    }

    pub fn query_result(&self) -> Option<Result<(Vec<String>, usize), String>> {
        let Body::Data(d) = &self.body else { return None };
        if let Some(e) = &d.query_error {
            return Some(Err(e.clone()));
        }
        let g = d.results.get(d.result_ix)?;
        Some(Ok((g.grid.columns.clone(), g.grid.rows.len())))
    }

    /// The open row, and how documents show.
    pub fn detail_state(&self, _cx: &App) -> (bool, Option<usize>, Option<DocMode>) {
        let Body::Data(d) = &self.body else { return (false, None, None) };
        let gv = if d.inner == Inner::Query { d.results.get(d.result_ix) } else { d.grid.as_ref() };
        let open = gv.and_then(|g| g.open);
        (open.is_some(), open, gv.filter(|g| g.grid.trees.is_some()).map(|_| d.doc_mode))
    }

    /// A shown document's text (MongoDB), as copied from its card.
    pub fn doc_text(&self, row: usize, style: TextStyle) -> Option<String> {
        let Body::Data(d) = &self.body else { return None };
        d.grid.as_ref()?.grid.trees.as_ref()?.get(row).map(|t| t.text(style))
    }

    /// The first document on screen in the Data View.
    #[cfg(test)]
    pub fn docs_scroll_top(&self) -> usize {
        match &self.body {
            Body::Data(d) => d.grid.as_ref().map(|g| g.list.logical_scroll_top().item_ix).unwrap_or(0),
            _ => 0,
        }
    }

    #[cfg(test)]
    pub fn scroll_docs_to_top(&mut self) {
        if let Body::Data(d) = &mut self.body
            && let Some(g) = &d.grid
        {
            g.list.scroll_to(gpui::ListOffset::default());
        }
    }


    pub fn search_for(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Body::Data(d) = &self.body {
            let s = d.search.clone();
            s.update(cx, |e, cx| e.set_text(text, cx));
        }
        self.search_now(cx);
    }
}

// ---------------------------------------------------------------- the connect form



// ---------------------------------------------------------------- drawing

fn button(id: impl Into<SharedString>, label: &str, icon: Option<&str>, primary: bool) -> gpui::Stateful<gpui::Div> {
    let id: SharedString = id.into();
    let sel = id.to_string();
    ui::button(id, label.to_string(), icon, if primary { ui::Btn::Primary } else { ui::Btn::Secondary }).debug_selector(move || sel.clone())
}

/// Under a field, a line of help.
fn indented(el: impl IntoElement) -> gpui::Div {
    div().child(el)
}

fn field_box(e: &Entity<Editor>, w: f32, focused: bool) -> gpui::Div {
    ui::field(e.clone(), focused).w(px(w)).min_w(px(90.)).max_w_full()
}

/// Whether an input has the keyboard.
fn has_focus(e: &Entity<Editor>, window: &Window, cx: &App) -> bool {
    e.read(cx).focus_target(cx).contains_focused(window, cx)
}


fn label(text: &str) -> gpui::Div {
    ui::label(text.to_string())
}

/// A type's icon, in its color.
pub fn kind_badge(kind: Kind) -> gpui::Svg {
    ui::icon(&format!("db-{}", kind.id()), theme::c(kind.color()))
}


/// A value in a table cell, the way MongoDB Compass shows it.
fn table_text(t: &Tree) -> String {
    match t {
        Tree::Str(s) => format!("\"{}\"", s.replace(['\n', '\r', '\t'], " ")),
        other => other.short(TextStyle::Shell),
    }
}

/// A value's color, by its type (the theme's syntax colors).
fn tree_color(t: &Tree) -> gpui::Hsla {
    use crate::theme::Syntax;
    match t {
        Tree::Str(_) => theme::syntax(Syntax::String),
        Tree::Num(_) | Tree::Typed("Double" | "Long" | "Decimal128", _) => theme::syntax(Syntax::Number),
        Tree::Typed("Date" | "Timestamp", _) => theme::syntax(Syntax::Type),
        Tree::Typed(_, _) => theme::syntax(Syntax::Function),
        Tree::Bool(_) | Tree::Null => theme::syntax(Syntax::Keyword),
        Tree::Array(_) | Tree::Object(_) => theme::fg_dim(),
    }
}

/// A long value on one line: it scrolls sideways in its own box instead of wrapping.
fn one_line(id: impl Into<gpui::ElementId>, child: gpui::Div) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .overflow_x_scroll()
        .whitespace_nowrap()
        // A sideways swipe stays in the value; an up/down one goes on to the list around it.
        .on_scroll(|ev, window, cx| {
            let d = ev.delta.pixel_delta(window.line_height());
            if d.x.abs() > d.y.abs() {
                cx.stop_propagation();
            }
        })
        .child(child)
}

fn copy_button(id: impl Into<gpui::ElementId>, text: String) -> gpui::Stateful<gpui::Div> {
    ui::icon_button(id, "copy").tooltip(ui::tooltip("Copy")).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())))
}

/// Each column's type: SQL's as the engine said; a collection's from its documents (Mixed when they differ, Null ones aside).
fn column_types(g: &Grid) -> Vec<String> {
    let Some(trees) = &g.trees else { return g.types.clone() };
    g.columns
        .iter()
        .map(|c| {
            let mut ty: Option<&str> = None;
            for t in trees {
                if let Tree::Object(f) = t
                    && let Some((_, v)) = f.iter().find(|(k, _)| k == c)
                    && !matches!(v, Tree::Null)
                {
                    match ty {
                        None => ty = Some(v.type_name()),
                        Some(prev) if prev != v.type_name() => return "Mixed".to_string(),
                        _ => {}
                    }
                }
            }
            ty.unwrap_or("Null").to_string()
        })
        .collect()
}

/// List · JSON · Table, for MongoDB documents.
fn mode_switch(current: DocMode, cx: &mut Context<DbView>) -> gpui::Div {
    let item = |id: &'static str, icon: &'static str, tip: &'static str, mode: DocMode, cx: &mut Context<DbView>| {
        ui::icon_toggle(id, icon, current == mode).debug_selector(move || id.to_string()).tooltip(ui::tooltip(tip)).on_click(cx.listener(move |v, _, _, cx| v.set_doc_mode(mode, cx)))
    };
    div()
        .flex()
        .flex_none()
        .gap(px(2.))
        .child(item("db-mode-list", "list-flat", "List", DocMode::List, cx))
        .child(item("db-mode-json", "braces", "JSON", DocMode::Json, cx))
        .child(item("db-mode-table", "table", "Table", DocMode::Table, cx))
}

/// Previous / Next under a table.
fn pager_button(id: &'static str, label: &'static str, icon: &'static str) -> gpui::Stateful<gpui::Div> {
    ui::button(id, label, Some(icon), ui::Btn::Ghost).debug_selector(move || id.to_string()).h(theme::row_h()).px(px(8.))
}

fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Focusable for DbView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DbView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.focus_params(window, cx);
        self.take_import_request(cx);
        if let Body::Activity(a) = &mut self.body {
            a.seen_now();
        }
        self.fit_diagram();
        let body: gpui::AnyElement = match &self.body {
            Body::Form(f) => self.render_form(f, window, cx),
            Body::Overview(o) => self.render_overview(o, window, cx),
            Body::Activity(a) => self.render_activity(a, cx),
            Body::NewTable(_) => self.render_new_table(window, cx),
            Body::Diagram(_) => self.render_diagram(cx),
            Body::Compare(_) => self.render_compare(window, cx),
            Body::Redis(_) => self.render_redis(window, cx),
            Body::Missing(m) => ui::empty_state("database", "No connection", m.clone())
                .child(button("db-missing-new", "New connection", None, true).on_click(cx.listener(|_, _, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::New)))))).into_any_element(),
            Body::Data(d) => {
                let compass = d.compass.as_deref();
                let top = match (d.inner, compass) {
                    (Inner::Structure, _) => self.render_structure(d, window, cx),
                    (Inner::DataView, Some(c)) => self.render_compass_tab(d, c, window, cx),
                    (Inner::DataView, None) => self.render_data_view(d, window, cx),
                    (Inner::Query, Some(_)) => self.render_query(d, cx),
                    (Inner::Query, None) => self.render_results(d, cx),
                };
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .when(d.has_data, |el| el.child(self.data_header(d, window, cx)))
                    .child(div().flex_1().min_h_0().child(top))
                    .when(compass.is_none(), |el| el.child(self.render_console(d, cx)))
                    .into_any_element()
            }
        };
        div()
            .key_context("DbView")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::run))
            .on_action(cx.listener(Self::run_all))
            .on_action(cx.listener(Self::explain_action))
            .on_action(cx.listener(Self::copy_cell))
            .on_action(cx.listener(Self::select_all_rows))
            .on_action(cx.listener(Self::refresh_data))
            .on_action(cx.listener(Self::row_up))
            .on_action(cx.listener(Self::row_down))
            .on_action(cx.listener(Self::close_detail))
            // A column's edge dragged: its width follows the pointer.
            .on_mouse_move(cx.listener(|v, ev: &gpui::MouseMoveEvent, _, cx| {
                // The console's divider dragged: the console grows as the pointer goes up.
                if let Some((y0, h0)) = v.console_drag {
                    if !ev.dragging() {
                        v.console_drag = None;
                    } else if let Body::Data(d) = &mut v.body {
                        d.console_h = (h0 + (y0 - ev.position.y) / px(1.)).clamp(80., 900.);
                        cx.notify();
                    }
                    return;
                }
                let Some((which, col, x0, w0)) = v.col_drag else { return };
                if !ev.dragging() {
                    v.col_drag = None;
                    return;
                }
                if let Some(gv) = v.grid_of_mut(which) {
                    gv.widths[col] = (w0 + (ev.position.x - x0) / px(1.)).max(48.);
                }
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| (v.col_drag, v.console_drag) = (None, None)))
            // A press anywhere starts afresh: the old selection goes (a drag makes a new one).
            .capture_any_mouse_down(cx.listener(|v, _, _, cx| {
                if v.sel.has_selection() {
                    v.sel.clear();
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, _, cx| {
                if let Body::Data(d) = &mut v.body {
                    if d.menu.take().is_some() {
                        cx.notify();
                    }
                }
            }))
            .size_full()
            .bg(theme::bg_editor())
            .text_color(theme::fg())
            .child(body)
            .children(self.menu.as_ref().map(|m| ui::pop_menu(m, |v| &mut v.menu, window, cx)))
    }
}

#[cfg(test)]
mod ui_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn queries_that_change_data_are_spotted() {
        use crate::db::Kind;
        assert!(super::destructive(Kind::MongoDb, "db.users.find({})\ndb.users.deleteMany({})").unwrap().contains("deleteMany"));
        assert!(super::destructive(Kind::MongoDb, "db.dropDatabase()").is_some());
        assert!(super::destructive(Kind::MongoDb, "[{$match: {}}, {$out: 'copy'}]").is_some());
        assert!(super::destructive(Kind::MongoDb, "db.users.find({status: 'drop'})").is_none());
        assert!(super::destructive(Kind::Postgres, "SELECT updated_at FROM t;\nDELETE FROM t").is_some());
        assert!(super::destructive(Kind::Postgres, "select update_count from t").is_none(), "a column name isn't a statement");
        assert!(super::destructive(Kind::Postgres, "-- drop table t\nselect 1").is_none(), "comments don't count");
        assert!(super::destructive(Kind::Redis, "FLUSHDB").is_some());
    }

    #[test]
    fn read_only_connections_refuse_writes() {
        use crate::db::Kind;
        assert!(super::writes(Kind::SqlServer, "SELECT 1; UPDATE t SET a = 1").is_some());
        assert!(super::writes(Kind::SqlServer, "insert into t values (1)").is_some(), "SQL Server has no read-only switch: only reads pass");
        assert!(super::writes(Kind::SqlServer, "with x as (select 1) select * from x").is_none());
        assert!(super::writes(Kind::MongoDb, "db.users.insertOne({a: 1})").is_some());
        assert!(super::writes(Kind::MongoDb, "db.users.find({a: 1})").is_none());
        assert!(super::writes(Kind::Redis, "GET a\nSET a 1").is_some());
        assert!(super::writes(Kind::Redis, "GET a\nHGETALL h").is_none());
        assert!(super::writes(Kind::RabbitMq, "POST /api/queues/%2F/q/get\n{}").is_none());
        assert!(super::writes(Kind::Sqlite, "DELETE FROM t").is_some());
    }

    #[test]
    fn pending_edits_become_changes() {
        use crate::db::sql::Change;
        let grid = crate::db::Grid { columns: vec!["id".into(), "name".into()], rows: vec![vec![Some("1".into()), Some("Ann".into())], vec![Some("2".into()), Some("Bob".into())], vec![None, Some("New".into())]], ..Default::default() };
        let mut p = super::Pending::of(2);
        // Row 1 renamed (its old value kept), row 2 to delete, a new row with a name.
        p.edit_for_test((0, 1), Some("Ann".into()));
        p.delete_for_test(1);
        p.add_for_test(2, 1);
        let mut shown = grid.clone();
        shown.rows[0][1] = Some("Anne".into());
        let changes = p.changes(&shown, &["id".to_string()]);
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[0], Change::Update { key: vec![("id".into(), Some("1".into()))], set: vec![("name".into(), Some("Anne".into()))] });
        assert_eq!(changes[1], Change::Delete { key: vec![("id".into(), Some("2".into()))] });
        assert_eq!(changes[2], Change::Insert { values: vec![("name".into(), Some("New".into()))] });
    }

    #[test]
    fn columns_keep_their_order() {
        let mut g = crate::db::Grid { columns: vec!["_id".into(), "zzz".into(), "n".into()], rows: vec![vec![Some("1".into()), Some("z".into()), Some("5".into())]], ..Default::default() };
        super::keep_column_order(&["_id".into(), "n".into(), "name".into()], &mut g);
        assert_eq!(g.columns, ["_id", "n", "zzz"]);
        assert_eq!(g.rows[0], [Some("1".into()), Some("5".into()), Some("z".into())]);
    }

    #[test]
    fn number_columns_are_found() {
        let row = |a: &str, b: Option<&str>, c: &str| vec![Some(a.to_string()), b.map(str::to_string), Some(c.to_string())];
        let g = crate::db::Grid { columns: vec!["id".into(), "name".into(), "zip".into()], rows: vec![row("1", Some("a"), "12"), row("-2.5", None, "x")], ..Default::default() };
        assert_eq!(super::GridView::new(g).numeric, [true, false, false]);
    }

    #[test]
    fn counts_read_easily() {
        assert_eq!(super::group_digits(1234567), "1,234,567");
        assert_eq!(super::group_digits(999), "999");
    }
}

