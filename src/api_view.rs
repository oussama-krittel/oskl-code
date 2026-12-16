//! API tabs: a request and its response (HTTP, WebSocket, Server-Sent Events, GraphQL), an
//! environment's variables, a folder's (or collection's) settings, the collection runner,
//! and the cookie jar.

use crate::api::{self, Auth, Body, Collection, Environment, Kind, Row, SetVar, Test, codegen, run, send, tests, ws};
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::request::Request as WsRequest;
use crate::theme;
use crate::ui::{self, Btn, px, switch};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, MouseButton, MouseDownEvent, Pixels, Point, ScrollHandle, SharedString, Subscription, Task, Window,
    actions, anchored, deferred, div, img,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

mod grpc;
mod pages;
mod request;
mod response;
mod runner;
mod saving;
mod sending;
mod tabs;
mod widgets;
use self::{runner::*, widgets::*};
pub use self::widgets::{method_tag, status_color};

actions!(api_view, [SendRequest, SaveRequest, CloseMenu]);

pub fn bind_keys() {
    crate::keybindings::collect([
        crate::keybindings::kb("cmd-enter", SendRequest, Some("ApiView")),
        crate::keybindings::kb("cmd-enter", SendRequest, Some("ApiView > Editor")),
        crate::keybindings::kb("cmd-s", SaveRequest, Some("ApiView")),
        crate::keybindings::kb("cmd-s", SaveRequest, Some("ApiView > Editor")),
        crate::keybindings::kb("escape", CloseMenu, Some("ApiView")),
    ]);
}

/// What an API tab shows.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ApiOpen {
    /// A saved request.
    Request { coll: String, id: String },
    /// A request not saved yet (new, from history, or imported), maybe meant for a folder.
    New { coll: Option<String>, folder: Option<String>, req: Option<Box<api::Request>> },
    /// A folder's (or, with the collection's id, the collection's) settings.
    Folder { coll: String, folder: String },
    /// A collection's settings, at the URL it's fetched from.
    Remote { coll: String },
    Env(String),
    Runner { coll: String, folder: String },
    Cookies,
    /// One send from history, as it was (read-only).
    Visit(String),
}

/// What API tabs ask of the workspace and the panel.
pub enum ApiRequest {
    Open(ApiOpen),
    /// Opened by a single click: the next preview replaces it until it's edited or kept.
    Preview(ApiOpen),
    /// Collections, environments or history changed: the panel reads them again.
    Changed,
    Close,
}

type Act = Rc<dyn Fn(&mut ApiView, &mut Window, &mut Context<ApiView>)>;

/// Saving a request that isn't in a collection: a name, and a place picked from a list
/// that can be searched (there may be many collections).
struct SaveDialog {
    name: Entity<Editor>,
    search: Entity<Editor>,
    /// The collection, and the folder in it (None: the collection itself).
    choice: Option<(String, Option<String>)>,
    list_open: bool,
    /// Naming a new collection (the box in the list), with its subscriptions.
    new_name: Option<(Entity<Editor>, Vec<Subscription>)>,
    _subs: Vec<Subscription>,
}

/// A place a request can be saved in: (collection, folder, "Collection / Folder", depth).
type Place = (String, Option<String>, String, usize);

fn places(roots: &[PathBuf]) -> Vec<Place> {
    fn walk(c: &Collection, f: &api::Folder, path: &str, depth: usize, out: &mut Vec<Place>) {
        for sub in &f.folders {
            let p = format!("{path} / {}", sub.name);
            out.push((c.id.clone(), Some(sub.id.clone()), p.clone(), depth));
            walk(c, sub, &p, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    for c in api::collections(roots) {
        out.push((c.id.clone(), None, c.name().to_string(), 0));
        walk(&c, &c.root, c.name(), 1, &mut out);
    }
    out
}

/// Changing a variable's value from its chip: the box, and where the value is kept now.
struct VarEdit {
    name: String,
    at: Point<Pixels>,
    input: Entity<Editor>,
    /// Where it is set now ("Dev", "global", "collection"…); None: nowhere.
    scope: Option<String>,
    _sub: Subscription,
}

/// What the `{{variables}}` of a request are, for marking, hovering and suggesting.
struct VarCtx {
    vars: api::vars::Vars,
    secret: HashSet<String>,
}

pub struct ApiView {
    focus: FocusHandle,
    pub open: ApiOpen,
    roots: Vec<PathBuf>,
    body: Body_,
    menu: Option<ui::PopMenu<ApiView>>,
    /// Where the last button that opens a menu was pressed.
    menu_at: Option<Point<Pixels>>,
    /// "Save request": its name and where it goes, for a request not in a collection yet.
    save_dialog: Option<SaveDialog>,
    /// The names `{{` suggests, kept up to date as the tab is drawn (the suggestions read them).
    var_names: Rc<RefCell<Vec<(String, String)>>>,
    var_suggest: Rc<dyn Fn(&str) -> Option<(String, Vec<crate::complete::Item>)>>,
    var_edit: Option<VarEdit>,
    status: Option<Result<String, String>>,
    /// The status shown now, to clear it a few seconds after it changes.
    status_shown: Option<Result<String, String>>,
    /// The file the tab shows and how it was when read (see `rewatch`).
    watch: Option<(PathBuf, Option<(std::time::SystemTime, u64)>)>,
    _subs: Vec<Subscription>,
}

fn file_stamp(p: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

#[allow(clippy::large_enum_variant)]
enum Body_ {
    Req(Box<ReqTab>),
    Env(Box<EnvTab>),
    Folder(Box<FolderTab>),
    Runner(Box<RunnerTab>),
    Cookies,
    Missing(String),
}

// ---------------------------------------------------------------- key/value tables

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum KvId {
    Params,
    Path,
    Headers,
    Form,
    Multipart,
    Vars,
    FolderHeaders,
    FolderVars,
    /// Sent to fetch a remote collection's file.
    RemoteHeaders,
    /// A request's own variables.
    ReqVars,
}

struct KvRow {
    on: bool,
    /// Multipart: a file. Variables: a secret.
    flag: bool,
    key: Entity<Editor>,
    value: Entity<Editor>,
    desc: Entity<Editor>,
    _subs: Vec<Subscription>,
}

struct Kv {
    id: KvId,
    rows: Vec<KvRow>,
    /// The Description column: shown once a row has one, or when asked for.
    desc: bool,
}

impl Kv {
    fn rows(&self, cx: &App) -> Vec<Row> {
        self.rows
            .iter()
            .map(|r| Row { on: r.on, flag: r.flag, key: r.key.read(cx).text(), value: r.value.read(cx).text(), desc: r.desc.read(cx).text() })
            .filter(|r| !r.key.is_empty() || !r.value.is_empty())
            .collect()
    }

    fn is_blank(r: &KvRow, cx: &App) -> bool {
        r.key.read(cx).text().is_empty() && r.value.read(cx).text().is_empty() && r.desc.read(cx).text().is_empty()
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

/// A read-only text box that wraps (headers, cookies, an example's body).
fn text_view(cx: &mut App) -> Entity<Editor> {
    cx.new(|cx| {
        let mut e = Editor::new(EditorMode::Full, cx);
        e.read_only = true;
        e.wrap = true;
        e
    })
}

fn code_editor(text: &str, lang: &str, cx: &mut App) -> Entity<Editor> {
    cx.new(|cx| {
        let mut ed = Editor::new(EditorMode::Full, cx);
        ed.set_language(lang, cx);
        ed.set_text(text, cx);
        ed
    })
}

fn kv_row(id: KvId, r: &Row, cx: &mut Context<ApiView>) -> KvRow {
    let (kp, vp) = match id {
        KvId::Vars | KvId::FolderVars | KvId::ReqVars => ("Variable", "Value"),
        KvId::Headers | KvId::FolderHeaders | KvId::RemoteHeaders => ("Header", "Value"),
        KvId::Multipart => ("Field", "Value or file"),
        _ => ("Key", "Value"),
    };
    let key = input(kp, &r.key, cx);
    let value = input(vp, &r.value, cx);
    let desc = input("Description", &r.desc, cx);
    if id == KvId::Vars && r.flag {
        value.update(cx, |e, _| e.secret = true);
    }
    let subs = [&key, &value, &desc].iter().map(|e| cx.subscribe(*e, move |v: &mut ApiView, _, ev: &EditorEvent, cx| {
        if matches!(ev, EditorEvent::Changed) {
            v.kv_changed(id, cx);
        }
    })).collect();
    KvRow { on: r.on, flag: r.flag, key, value, desc, _subs: subs }
}

fn make_kv(id: KvId, rows: &[Row], cx: &mut Context<ApiView>) -> Kv {
    let mut kv = Kv { id, rows: rows.iter().map(|r| kv_row(id, r, cx)).collect(), desc: rows.iter().any(|r| !r.desc.is_empty()) };
    kv.rows.push(kv_row(id, &Row::default(), cx));
    kv
}

// ---------------------------------------------------------------- auth

const AUTH_FIELDS: [&str; 19] = [
    "user", "pass", "token", "prefix", "key", "value", "access_key", "secret_key", "session_token", "region", "service", "auth_url", "token_url", "client_id", "client_secret", "scope", "audience", "username", "password",
];
const SECRET_FIELDS: [&str; 5] = ["pass", "secret_key", "client_secret", "password", "session_token"];

struct AuthEd {
    kind: &'static str,
    /// The collection's own auth has nothing above it to inherit.
    allow_inherit: bool,
    query: bool,
    pkce: bool,
    basic: bool,
    grant: String,
    redirect: Entity<Editor>,
    f: HashMap<&'static str, Entity<Editor>>,
    token: Option<Result<String, String>>,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl AuthEd {
    /// Read-only (history).
    fn freeze(&self, cx: &mut Context<ApiView>) {
        for e in self.f.values().chain([&self.redirect]) {
            e.update(cx, |e, _| e.read_only = true);
        }
    }

    fn new(auth: &Auth, allow_inherit: bool, cx: &mut Context<ApiView>) -> AuthEd {
        let mut vals: HashMap<&'static str, String> = HashMap::new();
        let (mut query, mut pkce, mut basic, mut grant, mut redirect) = (false, true, false, "client_credentials".to_string(), "http://127.0.0.1:53682/callback".to_string());
        match auth {
            Auth::Basic { user, pass } | Auth::Digest { user, pass } => {
                vals.insert("user", user.clone());
                vals.insert("pass", pass.clone());
            }
            Auth::Bearer { token, prefix } => {
                vals.insert("token", token.clone());
                vals.insert("prefix", prefix.clone());
            }
            Auth::Apikey { key, value, query: q } => {
                vals.insert("key", key.clone());
                vals.insert("value", value.clone());
                query = *q;
            }
            Auth::Aws { access_key, secret_key, session_token, region, service } => {
                for (k, v) in [("access_key", access_key), ("secret_key", secret_key), ("session_token", session_token), ("region", region), ("service", service)] {
                    vals.insert(k, v.clone());
                }
            }
            Auth::Oauth2(o) => {
                for (k, v) in [("auth_url", &o.auth_url), ("token_url", &o.token_url), ("client_id", &o.client_id), ("client_secret", &o.client_secret), ("scope", &o.scope), ("audience", &o.audience), ("username", &o.username), ("password", &o.password), ("prefix", &o.prefix)] {
                    vals.insert(k, v.clone());
                }
                pkce = o.pkce;
                basic = o.basic_client_auth;
                grant = if o.grant.is_empty() { "client_credentials".into() } else { o.grant.clone() };
                if !o.redirect_uri.is_empty() {
                    redirect = o.redirect_uri.clone();
                }
            }
            _ => {}
        }
        let mut f = HashMap::new();
        let mut subs = Vec::new();
        for name in AUTH_FIELDS {
            let placeholder = match name {
                "prefix" => "Bearer",
                "key" => "X-API-Key",
                "region" => "us-east-1",
                "service" => "execute-api",
                "token" => "Token, or {{variable}}",
                _ => "",
            };
            let e = input(placeholder, vals.get(name).map(String::as_str).unwrap_or(""), cx);
            if SECRET_FIELDS.contains(&name) {
                e.update(cx, |e, _| e.secret = true);
            }
            subs.push(cx.subscribe(&e, |v: &mut ApiView, _, ev: &EditorEvent, cx| {
                if matches!(ev, EditorEvent::Changed) {
                    v.touch(cx);
                }
            }));
            f.insert(name, e);
        }
        let redirect = input("", &redirect, cx);
        subs.push(cx.subscribe(&redirect, |v: &mut ApiView, _, ev: &EditorEvent, cx| {
            if matches!(ev, EditorEvent::Changed) {
                v.touch(cx);
            }
        }));
        let kind = Auth::KINDS.iter().copied().find(|k| *k == auth.kind()).unwrap_or("None");
        let kind = if !allow_inherit && kind == "Inherit" { "None" } else { kind };
        AuthEd { kind, allow_inherit, query, pkce, basic, grant, redirect, f, token: None, task: None, _subs: subs }
    }

    fn get(&self, k: &str, cx: &App) -> String {
        self.f.get(k).map(|e| e.read(cx).text()).unwrap_or_default()
    }

    fn gather(&self, cx: &App) -> Auth {
        let g = |k: &str| self.get(k, cx);
        match self.kind {
            "None" => Auth::None,
            "Basic" => Auth::Basic { user: g("user"), pass: g("pass") },
            "Digest" => Auth::Digest { user: g("user"), pass: g("pass") },
            "Bearer" => Auth::Bearer { token: g("token"), prefix: if g("prefix").is_empty() { "Bearer".into() } else { g("prefix") } },
            "API Key" => Auth::Apikey { key: g("key"), value: g("value"), query: self.query },
            "AWS Signature" => Auth::Aws { access_key: g("access_key"), secret_key: g("secret_key"), session_token: g("session_token"), region: g("region"), service: g("service") },
            "OAuth 2.0" => Auth::Oauth2(api::OAuth2 {
                grant: self.grant.clone(),
                auth_url: g("auth_url"),
                token_url: g("token_url"),
                client_id: g("client_id"),
                client_secret: g("client_secret"),
                scope: g("scope"),
                audience: g("audience"),
                username: g("username"),
                password: g("password"),
                redirect_uri: self.redirect.read(cx).text(),
                pkce: self.pkce,
                basic_client_auth: self.basic,
                prefix: if g("prefix").is_empty() { "Bearer".into() } else { g("prefix") },
            }),
            _ => Auth::Inherit,
        }
    }
}

// ---------------------------------------------------------------- the request tab

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Section {
    Params,
    Headers,
    Auth,
    Body,
    Tests,
    Vars,
    Scripts,
    Settings,
    Code,
    Docs,
    /// History: the variables a send used.
    Used,
    /// A collection's URL it's fetched from.
    Remote,
    /// Responses kept with the request.
    Examples,
    /// gRPC: the schema, the method, TLS.
    Grpc,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RespSection {
    Body,
    Headers,
    Cookies,
    Tests,
    Timeline,
    Console,
    /// Against the send before, or an example.
    Compare,
}

struct TestRow {
    on: bool,
    what: String,
    op: String,
    path: Entity<Editor>,
    value: Entity<Editor>,
    _subs: Vec<Subscription>,
}

struct VarRow {
    on: bool,
    from: String,
    scope: String,
    var: Entity<Editor>,
    path: Entity<Editor>,
    _subs: Vec<Subscription>,
}

/// A response on screen. Its temporary files go when it does.
struct Resp {
    r: send::Response,
    tests: Vec<tests::Outcome>,
    logs: Vec<String>,
    missing: Vec<String>,
    image: Option<PathBuf>,
    pretty: bool,
    /// The body is JSON (a filter can narrow it, a value can be made a variable).
    json: bool,
}

impl Drop for Resp {
    fn drop(&mut self) {
        if let Some(f) = self.r.body_file.take() {
            std::fs::remove_file(f).ok();
        }
        if let Some(f) = self.image.take() {
            std::fs::remove_file(f).ok();
        }
    }
}

struct Live {
    commands: tokio::sync::mpsc::UnboundedSender<ws::Command>,
    connected: bool,
    status: Option<u16>,
    events: Vec<ws::Event>,
    _task: Task<()>,
}

/// The most live messages kept on screen.
const MAX_EVENTS: usize = 1000;

impl ReqTab {
    /// The response below the request: chosen, or because the tab is too narrow for both
    /// side by side.
    fn is_stacked(&self) -> bool {
        let w = self.split_area.get().size.width;
        self.stacked || (w > px(0.) && w < px(780.))
    }
}

struct ReqTab {
    coll: Option<String>,
    /// Where it goes when saved (a folder of `coll`).
    folder: Option<String>,
    /// Non-text parts (kinds, switches, settings that aren't typed).
    req: api::Request,
    /// From history: the send it shows (read-only).
    hist: Option<Box<(api::Visit, api::VisitDetail)>>,
    saved: bool,
    dirty: bool,
    name: Entity<Editor>,
    url: Entity<Editor>,
    params: Kv,
    path: Kv,
    headers: Kv,
    /// Its own variables, used instead of the folders', collection's and environments'.
    req_vars: Kv,
    body_text: Entity<Editor>,
    gql_vars: Entity<Editor>,
    form: Kv,
    multipart: Kv,
    binary: Entity<Editor>,
    auth: AuthEd,
    tests: Vec<TestRow>,
    vars: Vec<VarRow>,
    pre: Entity<Editor>,
    post: Entity<Editor>,
    docs: Entity<Editor>,
    s_timeout: Entity<Editor>,
    s_max: Entity<Editor>,
    s_proxy: Entity<Editor>,
    s_noproxy: Entity<Editor>,
    s_cert: Entity<Editor>,
    s_cert_pass: Entity<Editor>,
    s_ca: Entity<Editor>,
    section: Section,
    code_lang: usize,
    code: Entity<Editor>,
    resp: Option<Resp>,
    resp_body: Entity<Editor>,
    /// The headers and cookies as text, so they can be selected and copied.
    resp_headers: Entity<Editor>,
    resp_cookies: Entity<Editor>,
    /// A JSONPath that narrows the body to what it matches, and what it found (a count, or why not).
    resp_filter: Entity<Editor>,
    filter_note: Option<Result<usize, String>>,
    resp_section: RespSection,
    /// Compare: against which example (None: the send before).
    compare_with: Option<usize>,
    /// The comparison on show: what it is against, and the lines.
    compare: Option<Result<(String, Vec<(api::compare::Mark, String)>), String>>,
    /// Examples: the one whose body is shown.
    example_open: Option<usize>,
    example_body: Entity<Editor>,
    error: Option<String>,
    sending: Option<(Instant, tokio::task::AbortHandle, Task<()>)>,
    live: Option<Live>,
    ws_msg: Entity<Editor>,
    /// gRPC: the `.proto` file, its import folders (comma-separated), and the services read from them (or by reflection).
    grpc_proto: Entity<Editor>,
    grpc_imports: Entity<Editor>,
    grpc_schema: Option<Result<(prost_reflect::DescriptorPool, Vec<api::grpc::Method>), String>>,
    grpc_task: Option<Task<()>>,
    schema: Option<Result<Entity<Editor>, String>>,
    schema_task: Option<Task<()>>,
    stacked: bool,
    live_scroll: ScrollHandle,
    /// The request side's share of the width (or height, stacked); the divider drags it.
    split: f32,
    /// Dragging the divider: where it started, the share then.
    split_drag: Option<(Point<Pixels>, f32)>,
    /// Where the two sides are (for turning a drag into a share).
    split_area: std::rc::Rc<std::cell::Cell<gpui::Bounds<Pixels>>>,
}

/// The last share the divider was dragged to: new request tabs start with it.
static LAST_SPLIT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn last_split() -> f32 {
    match f32::from_bits(LAST_SPLIT.load(std::sync::atomic::Ordering::Relaxed)) {
        f if f > 0.1 && f < 0.9 => f,
        _ => 0.5,
    }
}

fn body_lang(b: &Body) -> &'static str {
    match b {
        Body::Json { .. } => "json",
        Body::Xml { .. } | Body::Html { .. } => "html",
        _ => "",
    }
}

// ---------------------------------------------------------------- other tabs

struct EnvTab {
    env: Environment,
    name: Entity<Editor>,
    vars: Kv,
    dotenv: Entity<Editor>,
    dirty: bool,
}

struct FolderTab {
    coll: Collection,
    folder: String,
    name: Entity<Editor>,
    auth: AuthEd,
    headers: Kv,
    vars: Kv,
    pre: Entity<Editor>,
    post: Entity<Editor>,
    pre_requests: Vec<String>,
    dirty: bool,
    section: Section,
    /// The collection's: the URL it comes from, and what's sent with it.
    remote_url: Entity<Editor>,
    remote_headers: Kv,
    remote_cookies: Entity<Editor>,
    /// Fetching now: what it's doing and how much is done; or how the last fetch went.
    fetching: Option<(String, Option<f32>)>,
    remote_note: Option<Result<String, String>>,
}

impl FolderTab {
    fn remote(&self, cx: &App) -> api::remote::Remote {
        api::remote::Remote { url: self.remote_url.read(cx).text().trim().to_string(), headers: self.remote_headers.rows(cx), cookies: self.remote_cookies.read(cx).text() }
    }
}

struct RunRow {
    name: String,
    method: String,
    status: Option<u16>,
    ms: u64,
    passed: usize,
    failed: Vec<String>,
    error: Option<String>,
    /// A failed send is kept in history: its id, to see what went out and came back.
    visit: Option<String>,
}

struct RunnerTab {
    coll: Collection,
    folder: String,
    iterations: Entity<Editor>,
    delay: Entity<Editor>,
    data: Entity<Editor>,
    rows: Vec<RunRow>,
    running: Option<Task<()>>,
    started: Option<Instant>,
    took: Option<u64>,
    skip: std::collections::HashSet<String>,
    /// Stop at the first request that fails.
    stop_on_failure: bool,
}

impl EventEmitter<WsRequest> for ApiView {}

fn find_coll(roots: &[PathBuf], id: &str) -> Option<Collection> {
    api::collections(roots).into_iter().find(|c| c.id == id)
}

impl ApiView {
    pub fn new(open: ApiOpen, roots: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let var_names: Rc<RefCell<Vec<(String, String)>>> = Default::default();
        let names = var_names.clone();
        // After `{{`: the names that start with what's typed (or hold it).
        let var_suggest: Rc<dyn Fn(&str) -> Option<(String, Vec<crate::complete::Item>)>> = Rc::new(move |before: &str| {
            let typed = before.rsplit_once("{{").map(|(_, t)| t).filter(|t| !t.contains('}'))?;
            let q = typed.trim().to_lowercase();
            let mut items: Vec<crate::complete::Item> = names.borrow().iter().filter(|(n, _)| n.to_lowercase().starts_with(&q)).map(|(n, _)| crate::complete::Item { label: n.clone(), kind: crate::complete::Kind::Word, suffix: "}}", back: 0 }).collect();
            items.extend(names.borrow().iter().filter(|(n, _)| !n.to_lowercase().starts_with(&q) && n.to_lowercase().contains(&q)).map(|(n, _)| crate::complete::Item { label: n.clone(), kind: crate::complete::Kind::Word, suffix: "}}", back: 0 }));
            items.truncate(30);
            Some((typed.to_string(), items))
        });
        let mut v = ApiView { focus: cx.focus_handle(), open: open.clone(), roots: roots.clone(), body: Body_::Missing(String::new()), menu: None, menu_at: None, save_dialog: None, var_names, var_suggest, var_edit: None, status: None, status_shown: None, watch: None, _subs: Vec::new() };
        v.body = v.build(open, cx);
        v.rewatch();
        v.watch_disk(cx);
        v
    }

    /// The answer's text, when that is what the tab shows (⌘F searches it).
    pub fn answer_editor(&self) -> Option<Entity<Editor>> {
        match &self.body {
            Body_::Req(t) if t.resp_section == RespSection::Body && t.resp.as_ref().is_some_and(|r| r.image.is_none()) => Some(t.resp_body.clone()),
            _ => None,
        }
    }

    /// What the tab shows, read from disk.
    fn build(&mut self, open: ApiOpen, cx: &mut Context<Self>) -> Body_ {
        let roots = self.roots.clone();
        match open {
            ApiOpen::Request { coll, id } => match find_coll(&roots, &coll).and_then(|c| api::load_request(&c, &id).map(|r| (c, r))) {
                Some((c, r)) => {
                    let folder = c.root.chain_to(&id).last().map(|f| f.id.clone());
                    Body_::Req(Box::new(self.req_tab(Some(c.id.clone()), folder, r, true, cx)))
                }
                None => Body_::Missing("This request was deleted.".into()),
            },
            ApiOpen::New { coll, folder, req } => {
                let r = req.map(|r| *r).unwrap_or_default();
                Body_::Req(Box::new(self.req_tab(coll, folder, r, false, cx)))
            }
            ApiOpen::Folder { coll, folder } => match find_coll(&roots, &coll) {
                Some(c) if c.root.find(&folder).is_some() => Body_::Folder(Box::new(self.folder_tab(c, folder, cx))),
                _ => Body_::Missing("This folder was deleted.".into()),
            },
            ApiOpen::Remote { coll } => match find_coll(&roots, &coll) {
                Some(c) => {
                    let root = c.root.id.clone();
                    let mut t = self.folder_tab(c, root, cx);
                    t.section = Section::Remote;
                    Body_::Folder(Box::new(t))
                }
                None => Body_::Missing("This collection was deleted.".into()),
            },
            ApiOpen::Env(id) => match api::environments(&roots).into_iter().find(|e| e.id == id) {
                Some(e) => Body_::Env(Box::new(self.env_tab(e, cx))),
                None => Body_::Missing("This environment was deleted.".into()),
            },
            ApiOpen::Runner { coll, folder } => match find_coll(&roots, &coll) {
                Some(c) => Body_::Runner(Box::new(RunnerTab {
                    coll: c,
                    folder,
                    iterations: input("1", "1", cx),
                    delay: input("0", "0", cx),
                    data: input("A CSV or JSON file: one run per row (optional)", "", cx),
                    rows: Vec::new(),
                    running: None,
                    started: None,
                    took: None,
                    skip: Default::default(),
                    stop_on_failure: false,
                })),
                None => Body_::Missing("This collection was deleted.".into()),
            },
            ApiOpen::Cookies => Body_::Cookies,
            ApiOpen::Visit(id) => match api::history().into_iter().find(|h| h.id == id) {
                Some(visit) => Body_::Req(Box::new(self.visit_tab(visit, cx))),
                None => Body_::Missing("This send isn't in history any more.".into()),
            },
        }
    }

    /// The file this tab's request, folder or environment is kept in, and how it was when the
    /// tab read it: a change made outside (a git pull, the code editor) shows up here.
    fn rewatch(&mut self) {
        let id = match &self.open {
            ApiOpen::Request { id, .. } => Some(id.clone()),
            ApiOpen::Folder { folder, .. } => Some(folder.clone()),
            ApiOpen::Remote { coll } => Some(coll.clone()),
            ApiOpen::Env(id) => Some(id.clone()),
            _ => None,
        };
        self.watch = id.and_then(|id| api::file_of(&id)).map(|p| {
            let stamp = file_stamp(&p);
            (p, stamp)
        });
    }

    fn watch_disk(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                if this.update(cx, |v, cx| v.check_disk(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The tab read again when its file changed on disk and nothing typed here would be lost
    /// (with unsaved changes the tab keeps them, and saving writes over the file).
    fn check_disk(&mut self, cx: &mut Context<Self>) {
        let Some((path, stamp)) = self.watch.clone() else { return };
        if file_stamp(&path) == stamp {
            return;
        }
        let dirty = match &self.body {
            Body_::Req(t) => t.dirty,
            Body_::Env(t) => t.dirty,
            Body_::Folder(t) => t.dirty,
            _ => true,
        };
        if dirty {
            return;
        }
        self.body = self.build(self.open.clone(), cx);
        self.rewatch();
        cx.emit(WsRequest::Api(ApiRequest::Changed));
        cx.notify();
    }


    pub fn focus_target(&self, cx: &App) -> FocusHandle {
        match &self.body {
            Body_::Req(t) => t.url.read(cx).focus_target(cx),
            Body_::Env(t) => t.name.read(cx).focus_target(cx),
            Body_::Folder(t) => t.name.read(cx).focus_target(cx),
            _ => self.focus.clone(),
        }
    }

    /// The tab's title, its tooltip, and whether it has unsaved changes.
    pub fn title(&self, cx: &App) -> (String, String, bool) {
        match &self.body {
            Body_::Req(t) => {
                let name = t.name.read(cx).text();
                let name = if name.trim().is_empty() { "Request".to_string() } else { name };
                if let Some(h) = &t.hist {
                    return (format!("{name} · {}", local_stamp(h.0.at)), h.1.sent_url.clone(), false);
                }
                (name, t.url.read(cx).text(), t.dirty || !t.saved)
            }
            Body_::Env(t) => (format!("Env: {}", t.env.name), String::new(), t.dirty),
            Body_::Folder(t) => (format!("{}: settings", t.coll.root.find(&t.folder).map(|f| f.name.clone()).unwrap_or_default()), String::new(), t.dirty),
            Body_::Runner(t) => (format!("Run: {}", t.coll.root.find(&t.folder).map(|f| f.name.clone()).unwrap_or_default()), String::new(), false),
            Body_::Cookies => ("Cookies".into(), String::new(), false),
            Body_::Missing(_) => ("API".into(), String::new(), false),
        }
    }

    /// The method badge's text for the tab (requests).
    pub fn method(&self) -> Option<String> {
        match &self.body {
            Body_::Req(t) => Some(match t.req.kind {
                Kind::Http => t.req.method.clone(),
                Kind::Websocket => "WS".into(),
                Kind::Sse => "SSE".into(),
                Kind::Grpc => "gRPC".into(),
            }),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn split(&self) -> f32 {
        match &self.body {
            Body_::Req(t) => t.split,
            _ => 0.,
        }
    }

    #[cfg(test)]
    pub fn visit_vars(&self) -> Vec<(String, String, String)> {
        match &self.body {
            Body_::Req(t) => t.hist.as_ref().map(|h| h.1.vars.clone()).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    pub fn shows(&self, open: &ApiOpen) -> bool {
        !matches!(open, ApiOpen::New { .. }) && &self.open == open
    }

    /// Unsaved changes (closing asks first).
    pub fn is_dirty(&self) -> bool {
        match &self.body {
            Body_::Req(t) => t.dirty && t.hist.is_none(),
            Body_::Env(t) => t.dirty,
            Body_::Folder(t) => t.dirty,
            _ => false,
        }
    }

    /// What to open again after a restart, and what's typed and not saved.
    pub fn session_state(&self, cx: &App) -> Option<(ApiOpen, Option<api::Request>)> {
        match &self.body {
            Body_::Missing(_) => None,
            Body_::Req(t) if t.hist.is_some() => Some((self.open.clone(), None)),
            Body_::Req(t) => {
                let req = Self::gather(t, cx);
                let open = if t.saved { self.open.clone() } else { ApiOpen::New { coll: t.coll.clone(), folder: t.folder.clone(), req: None } };
                Some((open, (t.dirty || !t.saved).then_some(req)))
            }
            _ => Some((self.open.clone(), None)),
        }
    }

    /// Puts back what was typed and not saved.
    pub fn restore_draft(&mut self, req: api::Request, cx: &mut Context<Self>) {
        let Body_::Req(t) = &self.body else {
            // Its file is gone: the draft stays, as a request not saved yet.
            if matches!(&self.body, Body_::Missing(_)) {
                self.open = ApiOpen::New { coll: None, folder: None, req: None };
                self.body = self.build(ApiOpen::New { coll: None, folder: None, req: Some(Box::new(req)) }, cx);
                self.rewatch();
                self.touch(cx);
            }
            return;
        };
        let (coll, folder, saved, was) = (t.coll.clone(), t.folder.clone(), t.saved, t.req.clone());
        let same = serde_json::to_string(&was).ok() == serde_json::to_string(&req).ok();
        let mut t = self.req_tab(coll, folder, req, saved, cx);
        t.dirty = if saved { !same } else { !t.url.read(cx).text().is_empty() };
        self.body = Body_::Req(Box::new(t));
        cx.notify();
    }

    fn project(&self) -> Option<PathBuf> {
        self.roots.first().cloned()
    }

    fn touch(&mut self, cx: &mut Context<Self>) {
        match &mut self.body {
            Body_::Req(t) => t.dirty = true,
            Body_::Env(t) => t.dirty = true,
            Body_::Folder(t) => t.dirty = true,
            _ => {}
        }
        cx.notify();
    }

    fn kv_mut(&mut self, id: KvId) -> Option<&mut Kv> {
        match (&mut self.body, id) {
            (Body_::Req(t), KvId::Params) => Some(&mut t.params),
            (Body_::Req(t), KvId::Path) => Some(&mut t.path),
            (Body_::Req(t), KvId::Headers) => Some(&mut t.headers),
            (Body_::Req(t), KvId::ReqVars) => Some(&mut t.req_vars),
            (Body_::Req(t), KvId::Form) => Some(&mut t.form),
            (Body_::Req(t), KvId::Multipart) => Some(&mut t.multipart),
            (Body_::Env(t), KvId::Vars) => Some(&mut t.vars),
            (Body_::Folder(t), KvId::FolderHeaders) => Some(&mut t.headers),
            (Body_::Folder(t), KvId::FolderVars) => Some(&mut t.vars),
            (Body_::Folder(t), KvId::RemoteHeaders) => Some(&mut t.remote_headers),
            _ => None,
        }
    }

    /// A table changed: there's always an empty row last, and Params rewrite the URL.
    fn kv_changed(&mut self, id: KvId, cx: &mut Context<Self>) {
        let needs_row = self.kv_mut(id).is_some_and(|kv| id != KvId::Path && kv.rows.last().is_none_or(|r| !Kv::is_blank(r, cx)));
        if needs_row {
            let row = kv_row(id, &Row::default(), cx);
            if let Some(kv) = self.kv_mut(id) {
                kv.rows.push(row);
            }
        }
        if id == KvId::Params {
            self.params_changed(cx);
        }
        self.touch(cx);
    }

    fn params_changed(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        let url = t.url.read(cx).text();
        let rows = t.params.rows(cx);
        let on: Vec<(String, String)> = rows.iter().filter(|r| r.on && !r.key.is_empty()).map(|r| (r.key.clone(), r.value.clone())).collect();
        let now: Vec<(String, String)> = send::query_rows(&url).into_iter().map(|r| (r.key, r.value)).collect();
        if on != now {
            let new = send::with_query(&url, &rows);
            t.url.update(cx, |e, cx| e.set_text(&new, cx));
        }
    }

    /// The URL changed: Params and path parameters follow it (and a pasted cURL fills it all in).
    fn url_changed(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        let url = t.url.read(cx).text();
        if url.trim_start().starts_with("curl ") {
            if let Ok(mut r) = api::import::curl(&url) {
                r.id = t.req.id.clone();
                let keep_name = t.name.read(cx).text();
                if !keep_name.is_empty() && keep_name != "New Request" {
                    r.name = keep_name;
                }
                let (coll, folder, saved) = (t.coll.clone(), t.folder.clone(), t.saved);
                let mut nt = self.req_tab(coll, folder, r, saved, cx);
                nt.dirty = true;
                self.body = Body_::Req(Box::new(nt));
                self.status = Some(Ok("Filled in from the cURL command.".into()));
                cx.notify();
            }
            return;
        }
        t.dirty = true;
        // Query → Params (the disabled rows stay as they are).
        let parsed = send::query_rows(&url);
        let enabled: Vec<usize> = t.params.rows.iter().enumerate().filter(|(_, r)| r.on && !Kv::is_blank(r, cx)).map(|(i, _)| i).collect();
        let current: Vec<(String, String)> = enabled.iter().map(|i| (t.params.rows[*i].key.read(cx).text(), t.params.rows[*i].value.read(cx).text())).collect();
        let wanted: Vec<(String, String)> = parsed.iter().map(|r| (r.key.clone(), r.value.clone())).collect();
        if current != wanted {
            for (n, (k, v)) in wanted.iter().enumerate() {
                match enabled.get(n) {
                    Some(ix) => {
                        let r = &t.params.rows[*ix];
                        if r.key.read(cx).text() != *k {
                            r.key.update(cx, |e, cx| e.set_text(k, cx));
                        }
                        if r.value.read(cx).text() != *v {
                            r.value.update(cx, |e, cx| e.set_text(v, cx));
                        }
                    }
                    None => {
                        let row = kv_row(KvId::Params, &Row::new(k, v), cx);
                        let at = t.params.rows.len().saturating_sub(1);
                        t.params.rows.insert(at, row);
                    }
                }
            }
            for ix in enabled.iter().skip(wanted.len()).rev() {
                t.params.rows.remove(*ix);
            }
        }
        // Path parameters: one row per :name / {name}.
        let names = send::path_param_names(&url);
        let have: Vec<String> = t.path.rows.iter().map(|r| r.key.read(cx).text()).collect();
        if names != have {
            let mut old: HashMap<String, KvRow> = t.path.rows.drain(..).map(|r| (r.key.read(cx).text(), r)).collect();
            for n in names {
                let row = old.remove(&n).unwrap_or_else(|| kv_row(KvId::Path, &Row::new(&n, ""), cx));
                t.path.rows.push(row);
            }
        }
        cx.notify();
    }

    /// The request as typed (what's saved, and what's sent).
    fn gather(t: &ReqTab, cx: &App) -> api::Request {
        let mut r = t.req.clone();
        r.name = t.name.read(cx).text();
        r.url = t.url.read(cx).text().trim().to_string();
        r.params = t.params.rows(cx);
        r.path_params = t.path.rows(cx);
        r.headers = t.headers.rows(cx);
        r.bru.pre_vars = t.req_vars.rows(cx);
        let text = t.body_text.read(cx).text();
        r.body = match &t.req.body {
            Body::None => Body::None,
            Body::Json { .. } => Body::Json { text },
            Body::Xml { .. } => Body::Xml { text },
            Body::Text { .. } => Body::Text { text },
            Body::Html { .. } => Body::Html { text },
            Body::Form { .. } => Body::Form { rows: t.form.rows(cx) },
            Body::Multipart { .. } => Body::Multipart { rows: t.multipart.rows(cx) },
            Body::Binary { .. } => Body::Binary { path: t.binary.read(cx).text() },
            Body::Graphql { .. } => Body::Graphql { query: text, variables: t.gql_vars.read(cx).text() },
        };
        r.auth = t.auth.gather(cx);
        r.tests = t.tests.iter().map(|x| Test { on: x.on, what: x.what.clone(), op: x.op.clone(), path: x.path.read(cx).text(), value: x.value.read(cx).text() }).collect();
        r.set_vars = t.vars.iter().map(|x| SetVar { on: x.on, var: x.var.read(cx).text(), from: x.from.clone(), path: x.path.read(cx).text(), scope: x.scope.clone() }).filter(|s| !s.var.is_empty()).collect();
        r.pre_script = t.pre.read(cx).text();
        r.post_script = t.post.read(cx).text();
        r.docs = t.docs.read(cx).text();
        r.grpc.proto = t.grpc_proto.read(cx).text().trim().to_string();
        r.grpc.imports = t.grpc_imports.read(cx).text().split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        r.settings.timeout_ms = t.s_timeout.read(cx).text().trim().parse().unwrap_or(30_000);
        r.settings.max_redirects = t.s_max.read(cx).text().trim().parse().unwrap_or(10);
        r.settings.proxy = t.s_proxy.read(cx).text().trim().to_string();
        r.settings.no_proxy = t.s_noproxy.read(cx).text().trim().to_string();
        r.settings.client_cert = t.s_cert.read(cx).text().trim().to_string();
        r.settings.client_cert_pass = t.s_cert_pass.read(cx).text();
        r.settings.ca_cert = t.s_ca.read(cx).text().trim().to_string();
        r
    }

    fn envs(&self) -> (Vec<Environment>, Option<Environment>, Option<Environment>) {
        let all = api::environments(&self.roots);
        let active_id = api::active_env(self.project().as_deref());
        let active = active_id.and_then(|id| all.iter().find(|e| e.id == id && !e.global).cloned());
        let global = all.iter().find(|e| e.global).cloned();
        (all, active, global)
    }

    fn send_action(&mut self, _: &SendRequest, _: &mut Window, cx: &mut Context<Self>) {
        match &self.body {
            Body_::Runner(_) => self.run_collection(cx),
            _ => self.send(cx),
        }
    }

    fn close_menu(&mut self, _: &CloseMenu, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() || self.save_dialog.take().is_some() || self.var_edit.take().is_some() {
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    fn open_menu(&mut self, at: Point<Pixels>, items: Vec<(String, Act)>, cx: &mut Context<Self>) {
        let items = items.into_iter().map(|(label, act)| ui::pop_item(label, "", move |v: &mut Self, w, cx| act(v, w, cx))).collect();
        self.menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }
}

#[cfg(test)]
impl ApiView {
    pub fn set_url(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Body_::Req(t) = &self.body {
            t.url.update(cx, |e, cx| e.set_text(text, cx));
        }
    }

    pub fn url_text(&self, cx: &App) -> String {
        match &self.body {
            Body_::Req(t) => t.url.read(cx).text(),
            _ => String::new(),
        }
    }

    /// The Params table's rows (key, value), and the path parameters' names.
    pub fn params(&self, cx: &App) -> (Vec<(String, String)>, Vec<String>) {
        match &self.body {
            Body_::Req(t) => (t.params.rows(cx).into_iter().map(|r| (r.key, r.value)).collect(), t.path.rows.iter().map(|r| r.key.read(cx).text()).collect()),
            _ => Default::default(),
        }
    }

    pub fn set_param(&mut self, row: usize, value: &str, cx: &mut Context<Self>) {
        if let Body_::Req(t) = &self.body
            && let Some(r) = t.params.rows.get(row)
        {
            r.value.update(cx, |e, cx| e.set_text(value, cx));
        }
    }

    /// The response's status and the body as shown.
    pub fn response(&self, cx: &App) -> Option<(u16, String, usize)> {
        match &self.body {
            Body_::Req(t) => t.resp.as_ref().map(|r| (r.r.status, t.resp_body.read(cx).text(), r.tests.iter().filter(|x| x.pass).count())),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<String> {
        match &self.body {
            Body_::Req(t) => t.error.clone(),
            _ => None,
        }
    }

    pub fn add_test(&mut self, what: &str, op: &str, value: &str, cx: &mut Context<Self>) {
        let row = self.test_row(&Test { on: true, what: what.into(), path: String::new(), op: op.into(), value: value.into() }, cx);
        if let Body_::Req(t) = &mut self.body {
            t.tests.push(row);
        }
    }

    pub fn save_dialog_open(&self) -> bool {
        self.save_dialog.is_some()
    }

    pub fn save_dialog_search(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(d) = &self.save_dialog {
            d.search.update(cx, |e, cx| e.set_text(text, cx));
        }
    }

    pub fn saved_in(&self) -> Option<(Option<String>, Option<String>)> {
        match &self.body {
            Body_::Req(t) if t.saved => Some((t.coll.clone(), t.folder.clone())),
            _ => None,
        }
    }

    pub fn set_name(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Body_::Req(t) = &self.body {
            t.name.update(cx, |e, cx| e.set_text(name, cx));
        }
    }
}

#[derive(Clone, Copy)]
enum AuthOwner {
    Req,
    Folder,
}

impl ApiView {
    fn auth_mut(&mut self, o: AuthOwner) -> Option<&mut AuthEd> {
        match (&mut self.body, o) {
            (Body_::Req(t), AuthOwner::Req) => Some(&mut t.auth),
            (Body_::Folder(t), AuthOwner::Folder) => Some(&mut t.auth),
            _ => None,
        }
    }

}

impl Focusable for ApiView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ApiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.body {
            Body_::Req(t) => self.render_request(t, window, cx),
            Body_::Env(t) => self.render_env(t, cx),
            Body_::Folder(t) => self.render_folder(t, cx),
            Body_::Runner(t) => self.render_runner(t, cx),
            Body_::Cookies => self.render_cookies(cx),
            Body_::Missing(m) => div().size_full().flex().items_center().justify_center().text_color(theme::fg_dim()).child(m.clone()).into_any_element(),
        };
        let menu = self.menu.as_ref().map(|m| ui::pop_menu(m, |v| &mut v.menu, window, cx));
        let save = self.save_dialog.as_ref().map(|d| self.render_save_dialog(d, cx));
        let var_edit = self.var_edit.as_ref().map(|ve| self.render_var_edit(ve, cx));
        if self.status != self.status_shown {
            self.status_shown = self.status.clone();
            if let Some(s) = self.status.clone() {
                let wait = if s.is_err() { 8 } else { 4 };
                cx.spawn(async move |v, cx| {
                    cx.background_executor().timer(std::time::Duration::from_secs(wait)).await;
                    v.update(cx, |v, cx| {
                        if v.status.as_ref() == Some(&s) {
                            v.status = None;
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
            }
        }
        // A floating note: it doesn't push the page down.
        let status = self.status.clone().map(|s| {
            let (text, color) = match s {
                Ok(t) => (t, theme::fg()),
                Err(t) => (t, theme::danger()),
            };
            div()
                .absolute()
                .bottom(px(16.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    ui::menu()
                        .id("api-status")
                        .debug_selector(|| "api-status".into())
                        .max_w(px(560.))
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(theme::text_md())
                        .text_color(color)
                        .cursor_pointer()
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.status = None;
                            cx.notify();
                        }))
                        .child(text),
                )
        });
        div()
            .key_context("ApiView")
            .relative()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::send_action))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::close_menu))
            .size_full()
            .bg(theme::bg_editor())
            .text_color(theme::fg())
            .text_size(theme::text_lg())
            .child(body)
            .children(save)
            .children(status)
            .children(var_edit)
            .children(menu)
    }
}

/// Fetches a remote collection and brings its requests in, all off the main thread (a large
/// file must not freeze the window): `tick` gets what it's doing about 8 times a second
/// (text, and how much is done when known), `done` the result.
pub(crate) fn run_refresh<V: 'static>(
    c: Collection,
    r: api::remote::Remote,
    roots: Vec<PathBuf>,
    cx: &mut Context<V>,
    tick: impl Fn(&mut V, (String, Option<f32>), &mut Context<V>) + 'static,
    done: impl FnOnce(&mut V, Result<(api::remote::Outcome, Collection), String>, &mut Context<V>) + 'static,
) {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    let progress = std::sync::Arc::new(api::remote::Progress::default());
    let finished = std::sync::Arc::new(AtomicBool::new(false));
    let (p, f) = (progress.clone(), finished.clone());
    let work = cx.background_executor().spawn(async move {
        let mut c = c;
        let out = api::remote::refresh(&mut c, &r, &p).map(|o| (o, c));
        // Read the collection back here too, so the list shows it without a pause.
        api::collections(&roots);
        f.store(true, Relaxed);
        out
    });
    let started = std::time::Instant::now();
    cx.spawn(async move |this, cx| {
        while !finished.load(Relaxed) {
            let (mut text, part) = progress.now();
            let secs = started.elapsed().as_secs();
            if secs > 0 {
                text = format!("{text} · {secs} s");
            }
            if this.update(cx, |v, cx| {
                tick(v, (text, part), cx);
                cx.notify();
            })
            .is_err()
            {
                return;
            }
            cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
        }
        let out = work.await;
        this.update(cx, |v, cx| {
            done(v, out, cx);
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// A thin bar of how much is done (`None`: not known yet, a short piece).
pub(crate) fn progress_bar(part: Option<f32>) -> gpui::Div {
    div()
        .h(px(3.))
        .w_full()
        .rounded_full()
        .bg(theme::ghost_fill())
        .child(div().h_full().rounded_full().bg(theme::accent()).w(gpui::relative(part.unwrap_or(0.08).clamp(0.02, 1.))))
}

/// "Today 14:03:22", "Nov 7 14:03:22" or "Nov 7 2025 14:03" in local time.
pub fn local_stamp(secs: u64) -> String {
    use chrono::Datelike;
    let tm = |s: u64| chrono::DateTime::from_timestamp(s as i64, 0).unwrap_or_default().with_timezone(&chrono::Local);
    let (a, now) = (tm(secs), tm(api::now_secs()));
    let f = if a.date_naive() == now.date_naive() {
        "Today %H:%M:%S"
    } else if a.year() == now.year() {
        "%b %-d %H:%M:%S"
    } else {
        "%b %-d %Y %H:%M"
    };
    a.format(f).to_string()
}
