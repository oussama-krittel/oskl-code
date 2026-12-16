//! Language servers, started on demand: tsserver for TypeScript and JavaScript, rust-analyzer,
//! pyright and gopls, whichever is already installed (nothing is downloaded). A server starts
//! with the first file of its language and stops after a few idle minutes, so it only costs
//! memory while it's used; the status bar shows how much. Errors as you type, hover cards, go to
//! definition, usages and rename come from here. Without a server the editor's own lookups answer.

use crate::editor::{Diag, Editor, Severity};
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui::*;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// No typing or questions for this long: the server stops.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// No file of its language open for this long: the server stops.
const UNUSED: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Ts,
    Rust,
    Python,
    Go,
}

impl Kind {
    pub fn of(path: &Path) -> Option<Kind> {
        if crate::diagnostics::is_dependency(path) {
            return None;
        }
        match path.extension()?.to_str()? {
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(Kind::Ts),
            "rs" => Some(Kind::Rust),
            "py" | "pyi" => Some(Kind::Python),
            "go" => Some(Kind::Go),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Ts => "TS",
            Kind::Rust => "Rust",
            Kind::Python => "Python",
            Kind::Go => "Go",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Kind::Ts => "ts",
            Kind::Rust => "rust-analyzer",
            Kind::Python => "pyright",
            Kind::Go => "gopls",
        }
    }
}

fn language_id(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "jsx" => "javascriptreact",
        "rs" => "rust",
        "py" | "pyi" => "python",
        "go" => "go",
        _ => "javascript",
    }
}

type Key = (Kind, PathBuf);

/// The installed server for `kind`, and its arguments. tsserver may come with the project.
fn program(kind: Kind, root: &Path) -> Option<(PathBuf, Vec<&'static str>)> {
    let on_path = |name: &str| crate::tools::search_path().into_iter().map(|p| p.join(name)).find(|p| p.is_file());
    match kind {
        // Type acquisition would download @types packages: off.
        Kind::Ts => crate::tools::find_named("tsserver", root, root).map(|p| (p, vec!["--disableAutomaticTypingAcquisition"])),
        // rustup puts a rust-analyzer in ~/.cargo/bin even when the component isn't installed.
        Kind::Rust => on_path("rust-analyzer").filter(|p| crate::tools::command(p).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())).map(|p| (p, vec![])),
        Kind::Python => on_path("pyright-langserver").or_else(|| on_path("basedpyright-langserver")).map(|p| (p, vec!["--stdio"])).or_else(|| on_path("pylsp").map(|p| (p, vec![]))),
        Kind::Go => on_path("gopls").map(|p| (p, vec![])),
    }
}

// ---------------------------------------------------------------------------------- the process

type Reply = Result<Value, String>;
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Reply>>>>;

/// A running server: messages go out through a writer thread, replies come back through a
/// reader thread (requests are answered there; diagnostics and other news go to `events`).
struct Conn {
    child: Child,
    out: std::sync::mpsc::Sender<Vec<u8>>,
    pending: Pending,
    next: u64,
    /// tsserver speaks its own protocol, not LSP.
    ts: bool,
}

fn frame(msg: &Value, ts: bool) -> Vec<u8> {
    let body = msg.to_string();
    if ts { format!("{body}\n") } else { format!("Content-Length: {}\r\n\r\n{body}", body.len()) }.into_bytes()
}

/// One message: `Content-Length` headers, a blank line, then that many bytes of JSON (both
/// protocols answer this way).
fn read_message(r: &mut impl BufRead) -> Option<Value> {
    loop {
        let mut len = None;
        let mut line = String::new();
        loop {
            line.clear();
            if r.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let l = line.trim_end();
            if l.is_empty() {
                if len.is_some() {
                    break;
                }
                continue;
            }
            if let Some(n) = l.strip_prefix("Content-Length:") {
                len = n.trim().parse::<usize>().ok();
            }
        }
        let mut buf = vec![0; len?];
        r.read_exact(&mut buf).ok()?;
        if let Ok(v) = serde_json::from_slice(&buf) {
            return Some(v);
        }
    }
}

fn route(msg: Value, ts: bool, pending: &Pending, out: &std::sync::mpsc::Sender<Vec<u8>>, events: &mpsc::UnboundedSender<Value>) {
    let resolve = |id: Option<u64>, reply: Reply| {
        if let Some(tx) = id.and_then(|id| pending.lock().ok()?.remove(&id)) {
            tx.send(reply).ok();
        }
    };
    if ts {
        match msg["type"].as_str() {
            Some("response") => {
                let reply = if msg["success"].as_bool() == Some(true) { Ok(msg["body"].clone()) } else { Err(msg["message"].as_str().unwrap_or("The TypeScript server couldn't answer").to_string()) };
                resolve(msg["request_seq"].as_u64(), reply);
            }
            Some("event") => {
                events.unbounded_send(msg).ok();
            }
            _ => {}
        }
        return;
    }
    match (msg.get("id"), msg.get("method")) {
        // The server asks something (settings, progress…): answer so it doesn't wait.
        (Some(id), Some(method)) => {
            let result = if method == "workspace/configuration" { Value::Array(vec![Value::Null; msg["params"]["items"].as_array().map_or(0, Vec::len)]) } else { Value::Null };
            out.send(frame(&json!({"jsonrpc": "2.0", "id": id, "result": result}), false)).ok();
        }
        (Some(id), None) => {
            let reply = match msg.get("error") {
                Some(e) => Err(e["message"].as_str().unwrap_or("The language server couldn't answer").to_string()),
                None => Ok(msg["result"].clone()),
            };
            resolve(id.as_u64(), reply);
        }
        _ => {
            events.unbounded_send(msg).ok();
        }
    }
}

impl Conn {
    fn spawn(kind: Kind, root: &Path) -> Option<(Conn, mpsc::UnboundedReceiver<Value>)> {
        let (prog, args) = program(kind, root)?;
        let mut cmd = crate::tools::command(&prog);
        cmd.args(args).current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // Its own process group, so stopping it stops its helpers too.
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().ok()?;
        let (mut stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
        let ts = kind == Kind::Ts;
        let (out, out_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for msg in out_rx {
                if stdin.write_all(&msg).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let pending: Pending = Default::default();
        let (events, events_rx) = mpsc::unbounded();
        let (p, o) = (pending.clone(), out.clone());
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            while let Some(msg) = read_message(&mut r) {
                route(msg, ts, &p, &o, &events);
            }
            // Gone: whoever waits gets "no answer".
            if let Ok(mut p) = p.lock() {
                p.clear();
            }
            events.unbounded_send(json!({"method": "$exit"})).ok();
        });
        Some((Conn { child, out, pending, next: 0, ts }, events_rx))
    }

    fn notify(&self, method: &str, params: Value) {
        let msg = if self.ts { json!({"seq": 0, "type": "request", "command": method, "arguments": params}) } else { json!({"jsonrpc": "2.0", "method": method, "params": params}) };
        self.out.send(frame(&msg, self.ts)).ok();
    }

    fn request(&mut self, method: &str, params: Value) -> oneshot::Receiver<Reply> {
        self.next += 1;
        let id = self.next;
        let (tx, rx) = oneshot::channel();
        if let Ok(mut p) = self.pending.lock() {
            p.insert(id, tx);
        }
        let msg = if self.ts { json!({"seq": id, "type": "request", "command": method, "arguments": params}) } else { json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}) };
        self.out.send(frame(&msg, self.ts)).ok();
        rx
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let pgid = format!("-{}", self.child.id());
        std::process::Command::new("/bin/kill").args(["-TERM", &pgid]).stderr(Stdio::null()).status().ok();
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

fn init_params(root: &Path) -> Value {
    let uri = uri(root);
    json!({
        "processId": std::process::id(),
        "rootUri": uri,
        "workspaceFolders": [{"uri": uri, "name": root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()}],
        "capabilities": {
            "general": {"positionEncodings": ["utf-16"]},
            "textDocument": {
                "synchronization": {"didSave": true},
                "publishDiagnostics": {},
                "hover": {"contentFormat": ["markdown", "plaintext"]},
                "definition": {"linkSupport": true},
                "references": {},
                "rename": {},
            },
            "window": {"workDoneProgress": false},
        },
    })
}

// ---------------------------------------------------------------------------------- the hub

enum State {
    Starting,
    Ready(Conn),
}

struct Server {
    state: State,
    used: Instant,
    /// Memory of the server and its helpers, in MB.
    mb: Option<u64>,
    _events: Option<Task<()>>,
}

struct Doc {
    key: Key,
    editor: WeakEntity<Editor>,
    /// The buffer version the server has, once it has the file.
    sent: Option<u64>,
    n: i64,
}

/// Every window's servers and open files (one server per language and project folder).
#[derive(Default)]
pub struct Lsp {
    servers: HashMap<Key, Server>,
    docs: HashMap<PathBuf, Doc>,
    /// Problems by file and by kind of check (tsserver reports syntax and types apart).
    parts: HashMap<PathBuf, HashMap<&'static str, Vec<Diag>>>,
    /// Bumped when problems change, so windows only refresh then.
    pub diags_gen: u64,
    /// Not installed or wouldn't start: not tried again this session.
    missing: HashSet<Key>,
    dirty: HashSet<PathBuf>,
    flush: Option<Task<()>>,
    tick: Option<Task<()>>,
}

struct Hub(Entity<Lsp>);
impl Global for Hub {}

pub fn hub(cx: &mut App) -> Entity<Lsp> {
    if let Some(h) = cx.try_global::<Hub>() {
        return h.0.clone();
    }
    let e = cx.new(|_| Lsp::default());
    cx.set_global(Hub(e.clone()));
    e
}

fn key_of(ed: &Editor) -> Option<(PathBuf, Key)> {
    let path = ed.path.clone()?;
    let kind = Kind::of(&path)?;
    let root = ed.root.clone().or_else(|| path.parent().map(Path::to_path_buf))?;
    Some((path, (kind, root)))
}

impl Lsp {
    /// Starts the server for `key` unless it runs, is starting, or can't.
    fn ensure(&mut self, key: &Key, cx: &mut Context<Self>) {
        if let Some(s) = self.servers.get_mut(key) {
            s.used = Instant::now();
            return;
        }
        // UI tests stay off real servers (slow, and not the same on every machine);
        // `talks_to_a_real_tsserver` covers the protocol.
        if self.missing.contains(key) || cfg!(test) {
            return;
        }
        self.servers.insert(key.clone(), Server { state: State::Starting, used: Instant::now(), mb: None, _events: None });
        let key = key.clone();
        let (kind, root) = key.clone();
        let timeout = cx.background_executor().timer(Duration::from_secs(60));
        let start = cx.background_spawn(async move {
            let (mut conn, events) = Conn::spawn(kind, &root)?;
            if !conn.ts {
                let init = conn.request("initialize", init_params(&root));
                match futures::future::select(init, timeout).await {
                    futures::future::Either::Left((Ok(Ok(_)), _)) => conn.notify("initialized", json!({})),
                    _ => return None,
                }
            }
            Some((conn, events))
        });
        cx.spawn(async move |this, cx| {
            let started = start.await;
            this.update(cx, |lsp, cx| {
                let Some((conn, mut events)) = started else {
                    lsp.servers.remove(&key);
                    lsp.missing.insert(key);
                    return cx.notify();
                };
                let k = key.clone();
                let listen = cx.spawn(async move |this, cx| {
                    while let Some(msg) = events.next().await {
                        if this.update(cx, |lsp, cx| lsp.event(&k, msg, cx)).is_err() {
                            break;
                        }
                    }
                });
                let Some(s) = lsp.servers.get_mut(&key) else { return };
                s.state = State::Ready(conn);
                s._events = Some(listen);
                // Hand it every open file of its language.
                for (path, d) in lsp.docs.iter_mut().filter(|(_, d)| d.key == key) {
                    d.sent = None;
                    lsp.dirty.insert(path.clone());
                }
                lsp.flush_now(cx);
                lsp.start_tick(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        self.start_tick(cx);
        cx.notify();
    }

    fn conn(&mut self, key: &Key) -> Option<&mut Conn> {
        match &mut self.servers.get_mut(key)?.state {
            State::Ready(c) => Some(c),
            State::Starting => None,
        }
    }

    /// Sends `path`'s text to its server if it changed since last time.
    fn sync(&mut self, path: &Path, text: &str, version: u64) {
        let Some(d) = self.docs.get_mut(path) else { return };
        if d.sent == Some(version) {
            return;
        }
        let first = d.sent.is_none();
        d.sent = Some(version);
        d.n += 1;
        let (key, n) = (d.key.clone(), d.n);
        let Some(conn) = self.conn(&key) else {
            if let Some(d) = self.docs.get_mut(path) {
                d.sent = None;
            }
            return;
        };
        let file = path.to_string_lossy();
        if conn.ts {
            // Opening an open file again replaces its text.
            conn.notify("open", json!({"file": file, "fileContent": text, "projectRootPath": key.1}));
        } else if first {
            conn.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri(path), "languageId": language_id(path), "version": n, "text": text}}));
        } else {
            conn.notify("textDocument/didChange", json!({"textDocument": {"uri": uri(path), "version": n}, "contentChanges": [{"text": text}]}));
        }
    }

    fn flush_now(&mut self, cx: &mut Context<Self>) {
        let mut asked: HashSet<Key> = HashSet::new();
        for path in std::mem::take(&mut self.dirty) {
            let Some(ed) = self.docs.get(&path).and_then(|d| d.editor.upgrade()) else { continue };
            let (text, version) = { let e = ed.read(cx); (e.buf.text(), e.buf.version()) };
            self.sync(&path, &text, version);
            if let Some(d) = self.docs.get(&path) {
                asked.insert(d.key.clone());
            }
        }
        // tsserver checks only when asked: every open file, since one change can break another.
        for key in asked.into_iter().filter(|k| k.0 == Kind::Ts) {
            let files: Vec<String> = self.docs.iter().filter(|(_, d)| d.key == key && d.sent.is_some()).map(|(p, _)| p.to_string_lossy().to_string()).collect();
            if let Some(conn) = self.conn(&key) {
                conn.notify("geterr", json!({"files": files, "delay": 0}));
            }
        }
    }

    fn event(&mut self, key: &Key, msg: Value, cx: &mut Context<Self>) {
        let (method, params) = if key.0 == Kind::Ts { (msg["event"].as_str().unwrap_or(""), &msg["body"]) } else { (msg["method"].as_str().unwrap_or(""), &msg["params"]) };
        if msg["method"] == "$exit" {
            // It quit on its own (a crash, or it couldn't start): try again on the next edit.
            if matches!(self.servers.get(key).map(|s| &s.state), Some(State::Starting)) {
                self.missing.insert(key.clone());
            }
            self.servers.remove(key);
            return cx.notify();
        }
        let (path, part, list) = match method {
            "syntaxDiag" | "semanticDiag" => {
                let Some(file) = params["file"].as_str() else { return };
                let path = PathBuf::from(file);
                let lines = self.lines(&path, cx);
                let part = if method == "syntaxDiag" { "syntax" } else { "semantic" };
                (path, part, params["diagnostics"].as_array().map(|a| a.iter().filter_map(|d| ts_diag(d, &lines)).collect()).unwrap_or_default())
            }
            "textDocument/publishDiagnostics" => {
                let Some(path) = params["uri"].as_str().and_then(crate::url_to_path) else { return };
                let lines = self.lines(&path, cx);
                (path, "lsp", params["diagnostics"].as_array().map(|a| a.iter().filter_map(|d| lsp_diag(d, &lines, key.0)).collect()).unwrap_or_default())
            }
            _ => return,
        };
        self.parts.entry(path).or_default().insert(part, list);
        self.diags_gen += 1;
        cx.notify();
    }

    /// The text of `path` by lines: from its editor when open (it may not be saved), else from disk.
    fn lines(&self, path: &Path, cx: &App) -> Vec<String> {
        let text = match self.docs.get(path).and_then(|d| d.editor.upgrade()) {
            Some(e) => e.read(cx).buf.text(),
            None => std::fs::read_to_string(path).unwrap_or_default(),
        };
        text.split('\n').map(str::to_string).collect()
    }

    /// Every few seconds while a server runs: files closed, servers idle, memory used.
    fn start_tick(&mut self, cx: &mut Context<Self>) {
        if self.tick.is_some() {
            return;
        }
        self.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let Ok(pids) = this.update(cx, |lsp, cx| lsp.tidy(cx)) else { break };
                if pids.is_empty() {
                    this.update(cx, |lsp, _| lsp.tick = None).ok();
                    break;
                }
                let mem = cx.background_spawn(async move { memory(&pids) }).await;
                this.update(cx, |lsp, cx| {
                    let mut changed = false;
                    for (key, mb) in mem {
                        if let Some(s) = lsp.servers.get_mut(&key).filter(|s| s.mb != Some(mb)) {
                            s.mb = Some(mb);
                            changed = true;
                        }
                    }
                    if changed {
                        cx.notify();
                    }
                })
                .ok();
            }
        }));
    }

    /// Closes files whose editors are gone and stops servers nobody uses; returns the servers left.
    fn tidy(&mut self, cx: &mut Context<Self>) -> Vec<(Key, u32)> {
        let gone: Vec<PathBuf> = self.docs.iter().filter(|(_, d)| d.editor.upgrade().is_none()).map(|(p, _)| p.clone()).collect();
        for path in gone {
            let Some(d) = self.docs.remove(&path) else { continue };
            if d.sent.is_none() {
                continue;
            }
            if let Some(conn) = self.conn(&d.key) {
                if conn.ts {
                    conn.notify("close", json!({"file": path}));
                } else {
                    conn.notify("textDocument/didClose", json!({"textDocument": {"uri": uri(&path)}}));
                }
            }
            if d.key.0 == Kind::Ts && self.parts.remove(&path).is_some() {
                self.diags_gen += 1;
                cx.notify();
            }
        }
        let stale: Vec<Key> = self
            .servers
            .iter()
            .filter(|(key, s)| {
                let open = self.docs.values().any(|d| &d.key == *key);
                s.used.elapsed() > if open { IDLE } else { UNUSED }
            })
            .map(|(k, _)| k.clone())
            .collect();
        for key in stale {
            self.stop(&key, cx);
        }
        self.servers.iter().filter_map(|(k, s)| match &s.state { State::Ready(c) => Some((k.clone(), c.child.id())), State::Starting => None }).collect()
    }

    fn stop(&mut self, key: &Key, cx: &mut Context<Self>) {
        // Dropping the connection ends the process; the files go back to "not sent".
        self.servers.remove(key);
        for d in self.docs.values_mut().filter(|d| &d.key == key) {
            d.sent = None;
        }
        cx.notify();
    }

    /// The question for what's at `pos` in `ed`: the server (started if needed; None until it's
    /// ready) gets the file's latest text first.
    fn prepare(&mut self, ed: &Editor, pos: usize, cx: &mut Context<Self>) -> Option<(Key, Value)> {
        let (path, key) = key_of(ed)?;
        self.docs.entry(path.clone()).or_insert_with(|| Doc { key: key.clone(), editor: WeakEntity::new_invalid(), sent: None, n: 0 });
        self.ensure(&key, cx);
        self.conn(&key)?;
        self.sync(&path, &ed.buf.text(), ed.buf.version());
        let (row, col) = ed.buf.pos_to_rc(pos);
        let units = to_utf16(&ed.buf.line(row), col);
        let at = if key.0 == Kind::Ts {
            json!({"file": path, "line": row + 1, "offset": units + 1})
        } else {
            json!({"textDocument": {"uri": uri(&path)}, "position": {"line": row, "character": units}})
        };
        Some((key, at))
    }

    fn ask(&mut self, ed: &Editor, pos: usize, ts: &str, lsp: &str, extra: Value, cx: &mut Context<Self>) -> Option<(Kind, oneshot::Receiver<Reply>)> {
        let (key, mut params) = self.prepare(ed, pos, cx)?;
        if let (Some(p), Some(e)) = (params.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        let conn = self.conn(&key)?;
        let rx = conn.request(if conn.ts { ts } else { lsp }, params);
        Some((key.0, rx))
    }
}

// ---------------------------------------------------------------------------------- for the workspace

/// A file editor opened or edited: its server starts if needed and gets the text shortly.
pub fn touch(editor: &Entity<Editor>, cx: &mut App) {
    let Some((path, key)) = key_of(editor.read(cx)) else { return };
    let weak = editor.downgrade();
    hub(cx).update(cx, |lsp, cx| {
        let d = lsp.docs.entry(path.clone()).or_insert_with(|| Doc { key: key.clone(), editor: weak.clone(), sent: None, n: 0 });
        d.editor = weak;
        lsp.dirty.insert(path);
        lsp.ensure(&key, cx);
        if lsp.flush.is_none() {
            lsp.flush = Some(cx.spawn(async move |this, cx| {
                // Typing sends the text a moment after the last key, not on every key.
                cx.background_executor().timer(Duration::from_millis(200)).await;
                this.update(cx, |lsp, cx| {
                    lsp.flush = None;
                    lsp.flush_now(cx);
                })
                .ok();
            }));
        }
    });
}

/// Saved: rust-analyzer runs `cargo check` then.
pub fn saved(path: &Path, cx: &mut App) {
    let Some(h) = cx.try_global::<Hub>().map(|h| h.0.clone()) else { return };
    h.update(cx, |lsp, _| {
        let Some(key) = lsp.docs.get(path).filter(|d| d.sent.is_some()).map(|d| d.key.clone()) else { return };
        if let Some(conn) = lsp.conn(&key).filter(|c| !c.ts) {
            conn.notify("textDocument/didSave", json!({"textDocument": {"uri": uri(path)}}));
        }
    });
}

/// Changes whenever the servers' problems do.
pub fn diags_gen(cx: &App) -> u64 {
    cx.try_global::<Hub>().map_or(0, |h| h.0.read(cx).diags_gen)
}

/// The servers' problems, by file (a file the server checked has an entry, even when empty).
pub fn diags(cx: &App) -> HashMap<PathBuf, Vec<Diag>> {
    let Some(h) = cx.try_global::<Hub>() else { return HashMap::new() };
    h.0.read(cx).parts.iter().map(|(p, parts)| (p.canonicalize().unwrap_or(p.clone()), parts.values().flatten().cloned().collect())).collect()
}

/// What the status bar shows: each server, and its memory once known (None while starting).
pub fn status(cx: &App) -> Vec<(Kind, Option<u64>)> {
    let Some(h) = cx.try_global::<Hub>() else { return Vec::new() };
    let mut out: Vec<(Kind, Option<u64>)> = h.0.read(cx).servers.iter().map(|((k, _), s)| (*k, if matches!(s.state, State::Starting) { None } else { Some(s.mb.unwrap_or(0)) })).collect();
    out.sort_by_key(|(k, _)| k.label());
    out
}

/// Why usages or rename can't be asked for `path` right now.
pub fn unavailable(path: Option<&Path>, cx: &App) -> String {
    let Some(kind) = path.and_then(Kind::of) else { return "Usages and rename work in TypeScript, JavaScript, Rust, Python and Go files".into() };
    if status(cx).iter().any(|(k, mb)| *k == kind && mb.is_none()) {
        return format!("The {} language server is starting: try again in a moment", kind.label());
    }
    let install = match kind {
        Kind::Ts => "TypeScript (npm i -D typescript)",
        Kind::Rust => "rust-analyzer (rustup component add rust-analyzer)",
        Kind::Python => "pyright (npm i -g pyright)",
        Kind::Go => "gopls (go install golang.org/x/tools/gopls@latest)",
    };
    format!("No {} language server found: install {install}", kind.label())
}

/// Stops every server of `kind` now (they start again with the next edit or question).
pub fn stop(kind: Kind, cx: &mut App) {
    let Some(h) = cx.try_global::<Hub>().map(|h| h.0.clone()) else { return };
    h.update(cx, |lsp, cx| {
        let keys: Vec<Key> = lsp.servers.keys().filter(|k| k.0 == kind).cloned().collect();
        for key in keys {
            lsp.stop(&key, cx);
        }
    });
}

// ---------------------------------------------------------------------------------- for the editor

/// One place a name is used.
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub path: PathBuf,
    pub row: usize,
    pub col: usize,
    pub text: String,
}

/// One replacement, in rows and char columns.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub start: (usize, usize),
    pub end: (usize, usize),
    pub text: String,
}

/// The card for what's at `pos`, from the server. None: no server for this file (yet).
pub fn hover(ed: &Editor, pos: usize, cx: &mut App) -> Option<Task<Option<crate::signature::Info>>> {
    let (kind, rx) = hub(cx).update(cx, |lsp, cx| lsp.ask(ed, pos, "quickinfo", "textDocument/hover", json!({}), cx))?;
    let path = ed.path.clone()?;
    let (row, col) = ed.buf.pos_to_rc(pos);
    Some(cx.spawn(async move |_| hover_info(&rx.await.ok()?.ok()?, kind, path, row, col)))
}

/// Where what's at `pos` is defined. The task gives None when the server found nothing.
pub fn definition(ed: &Editor, pos: usize, cx: &mut App) -> Option<Task<Option<crate::definition::Target>>> {
    let (kind, rx) = hub(cx).update(cx, |lsp, cx| lsp.ask(ed, pos, "definition", "textDocument/definition", json!({}), cx))?;
    Some(cx.spawn(async move |cx| {
        let v = rx.await.ok()?.ok()?;
        let (path, row, units) = first_location(&v, kind)?;
        let line = cx.update(|cx| hub(cx).read(cx).lines(&path, cx).into_iter().nth(row)).unwrap_or_default();
        Some(crate::definition::Target { col: from_utf16(&line, units), path, row })
    }))
}

/// Every use of what's at `pos`, the declaration included.
pub fn usages(ed: &Editor, pos: usize, cx: &mut App) -> Option<Task<Result<Vec<Usage>, String>>> {
    let extra = if Kind::of(ed.path.as_deref()?)? == Kind::Ts { json!({}) } else { json!({"context": {"includeDeclaration": true}}) };
    let (kind, rx) = hub(cx).update(cx, |lsp, cx| lsp.ask(ed, pos, "references", "textDocument/references", extra, cx))?;
    Some(cx.spawn(async move |cx| {
        let v = rx.await.map_err(|_| "The language server stopped".to_string())??;
        let found: Vec<(PathBuf, usize, usize)> = if kind == Kind::Ts {
            v["refs"].as_array().into_iter().flatten().filter_map(|r| Some((PathBuf::from(r["file"].as_str()?), ts_pos(&r["start"])?))).map(|(p, (r, c))| (p, r, c)).collect()
        } else {
            v.as_array().into_iter().flatten().filter_map(|l| location(l)).collect()
        };
        cx.update(|cx| {
            let lsp = hub(cx);
            let mut files: HashMap<PathBuf, Vec<String>> = HashMap::new();
            let mut out: Vec<Usage> = found
                .into_iter()
                .map(|(path, row, units)| {
                    let lines = files.entry(path.clone()).or_insert_with(|| lsp.read(cx).lines(&path, cx));
                    let line = lines.get(row).cloned().unwrap_or_default();
                    Usage { col: from_utf16(&line, units), text: line.trim().to_string(), path, row }
                })
                .collect();
            out.sort_by(|a, b| (&a.path, a.row, a.col).cmp(&(&b.path, b.row, b.col)));
            out.dedup();
            Ok(out)
        })
    }))
}

/// The replacements that rename what's at `pos` to `name` everywhere, by file.
pub fn rename(ed: &Editor, pos: usize, name: &str, cx: &mut App) -> Option<Task<Result<Vec<(PathBuf, Vec<Edit>)>, String>>> {
    let extra = if Kind::of(ed.path.as_deref()?)? == Kind::Ts { json!({"findInStrings": false, "findInComments": false}) } else { json!({"newName": name}) };
    let (kind, rx) = hub(cx).update(cx, |lsp, cx| lsp.ask(ed, pos, "rename", "textDocument/rename", extra, cx))?;
    let name = name.to_string();
    Some(cx.spawn(async move |cx| {
        let v = rx.await.map_err(|_| "The language server stopped".to_string())??;
        // Raw: (file, start row, start utf-16 col, end row, end utf-16 col, new text).
        let mut raw: Vec<(PathBuf, usize, usize, usize, usize, String)> = Vec::new();
        if kind == Kind::Ts {
            if v["info"]["canRename"].as_bool() == Some(false) {
                return Err(v["info"]["localizedErrorMessage"].as_str().unwrap_or("This can't be renamed").to_string());
            }
            for f in v["locs"].as_array().into_iter().flatten() {
                let Some(file) = f["file"].as_str() else { continue };
                for l in f["locs"].as_array().into_iter().flatten() {
                    let (Some(s), Some(e)) = (ts_pos(&l["start"]), ts_pos(&l["end"])) else { continue };
                    // Shorthand properties keep their key: `{ a }` → `{ a: b }`.
                    let text = format!("{}{name}{}", l["prefixText"].as_str().unwrap_or(""), l["suffixText"].as_str().unwrap_or(""));
                    raw.push((PathBuf::from(file), s.0, s.1, e.0, e.1, text));
                }
            }
        } else {
            let mut add = |uri: &str, edits: &Value| {
                let Some(path) = crate::url_to_path(uri) else { return };
                for e in edits.as_array().into_iter().flatten() {
                    let r = &e["range"];
                    let (Some(s), Some(en)) = (lsp_pos(&r["start"]), lsp_pos(&r["end"])) else { continue };
                    raw.push((path.clone(), s.0, s.1, en.0, en.1, e["newText"].as_str().unwrap_or("").to_string()));
                }
            };
            if let Some(changes) = v["changes"].as_object() {
                for (uri, edits) in changes {
                    add(uri, edits);
                }
            }
            for dc in v["documentChanges"].as_array().into_iter().flatten() {
                if let Some(uri) = dc["textDocument"]["uri"].as_str() {
                    add(uri, &dc["edits"]);
                }
            }
        }
        if raw.is_empty() {
            return Err("Nothing to rename here".into());
        }
        cx.update(|cx| {
            let lsp = hub(cx);
            let mut by_file: Vec<(PathBuf, Vec<Edit>)> = Vec::new();
            for (path, sr, sc, er, ec, text) in raw {
                if by_file.last().is_none_or(|(p, _)| p != &path) {
                    by_file.push((path.clone(), Vec::new()));
                }
                let lines = lsp.read(cx).lines(&path, cx);
                let at = |r: usize, u: usize| (r, from_utf16(lines.get(r).map_or("", String::as_str), u));
                if let Some((_, edits)) = by_file.iter_mut().find(|(p, _)| p == &path) {
                    edits.push(Edit { start: at(sr, sc), end: at(er, ec), text });
                }
            }
            by_file.retain(|(_, e)| !e.is_empty());
            Ok(by_file)
        })
    }))
}

/// `text` with `edits` made (they don't overlap; any order).
pub fn apply_edits(text: &str, edits: &[Edit]) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut starts = Vec::with_capacity(lines.len());
    let mut n = 0;
    for l in &lines {
        starts.push(n);
        n += l.chars().count() + 1;
    }
    let at = |(r, c): (usize, usize)| starts.get(r).map_or(n.saturating_sub(1), |s| s + c.min(lines[r].chars().count()));
    let mut chars: Vec<char> = text.chars().collect();
    let mut sorted: Vec<&Edit> = edits.iter().collect();
    sorted.sort_by_key(|e| std::cmp::Reverse(at(e.start)));
    for e in sorted {
        let (a, b) = (at(e.start), at(e.end).max(at(e.start)));
        chars.splice(a.min(chars.len())..b.min(chars.len()), e.text.chars());
    }
    chars.into_iter().collect()
}

// ---------------------------------------------------------------------------------- conversions

pub fn uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Columns: the servers count UTF-16 units, the editor counts chars.
fn to_utf16(line: &str, col: usize) -> usize {
    line.chars().take(col).map(char::len_utf16).sum()
}

fn from_utf16(line: &str, units: usize) -> usize {
    let mut u = 0;
    for (i, c) in line.chars().enumerate() {
        if u >= units {
            return i;
        }
        u += c.len_utf16();
    }
    line.chars().count()
}

/// tsserver's 1-based (line, offset) as 0-based (row, utf-16 col).
fn ts_pos(v: &Value) -> Option<(usize, usize)> {
    Some(((v["line"].as_u64()? as usize).saturating_sub(1), (v["offset"].as_u64()? as usize).saturating_sub(1)))
}

fn lsp_pos(v: &Value) -> Option<(usize, usize)> {
    Some((v["line"].as_u64()? as usize, v["character"].as_u64()? as usize))
}

/// An LSP Location or LocationLink: (file, row, utf-16 col).
fn location(v: &Value) -> Option<(PathBuf, usize, usize)> {
    let uri = v["uri"].as_str().or(v["targetUri"].as_str())?;
    let range = if v["targetSelectionRange"].is_object() { &v["targetSelectionRange"] } else { &v["range"] };
    let (r, c) = lsp_pos(&range["start"])?;
    Some((crate::url_to_path(uri)?, r, c))
}

fn first_location(v: &Value, kind: Kind) -> Option<(PathBuf, usize, usize)> {
    if kind == Kind::Ts {
        let d = v.as_array()?.first()?;
        let (r, c) = ts_pos(&d["start"])?;
        return Some((PathBuf::from(d["file"].as_str()?), r, c));
    }
    match v {
        Value::Array(a) => location(a.first()?),
        _ => location(v),
    }
}

fn ts_diag(d: &Value, lines: &[String]) -> Option<Diag> {
    let severity = match d["category"].as_str()? {
        "error" => Severity::Error,
        "warning" => Severity::Warning,
        // Suggestions ("could be async"…) aren't problems.
        _ => return None,
    };
    let (sr, sc) = ts_pos(&d["start"])?;
    let (er, ec) = ts_pos(&d["end"]).unwrap_or((sr, sc));
    let line = |r: usize| lines.get(r).map_or("", String::as_str);
    let code = d["code"].as_u64().map(|c| format!(" [TS{c}]")).unwrap_or_default();
    Some(Diag { row: sr, col: from_utf16(line(sr), sc), end_row: er, end_col: from_utf16(line(er), ec), severity, message: format!("{}{code}", d["text"].as_str()?), source: Kind::Ts.source().into() })
}

fn lsp_diag(d: &Value, lines: &[String], kind: Kind) -> Option<Diag> {
    let severity = match d["severity"].as_u64().unwrap_or(1) {
        1 => Severity::Error,
        2 => Severity::Warning,
        3 => Severity::Info,
        // Hints (unused code faded…) aren't problems.
        _ => return None,
    };
    let (sr, sc) = lsp_pos(&d["range"]["start"])?;
    let (er, ec) = lsp_pos(&d["range"]["end"]).unwrap_or((sr, sc));
    let line = |r: usize| lines.get(r).map_or("", String::as_str);
    let code = match &d["code"] {
        Value::String(s) => format!(" [{s}]"),
        Value::Number(n) => format!(" [{n}]"),
        _ => String::new(),
    };
    let source = d["source"].as_str().map(|s| s.to_string()).unwrap_or_else(|| kind.source().to_string());
    Some(Diag { row: sr, col: from_utf16(line(sr), sc), end_row: er, end_col: from_utf16(line(er), ec), severity, message: format!("{}{code}", d["message"].as_str()?), source })
}

/// The hover card: the declaration (the first code block) and the docs under it.
fn hover_info(v: &Value, kind: Kind, path: PathBuf, row: usize, col: usize) -> Option<crate::signature::Info> {
    let mut doc = crate::signature::Doc::default();
    let sig;
    if kind == Kind::Ts {
        sig = v["displayString"].as_str()?.to_string();
        doc.text = v["documentation"].as_str().unwrap_or("").trim().to_string();
        for t in v["tags"].as_array().into_iter().flatten() {
            let name = t["name"].as_str().unwrap_or("").to_string();
            let text = match &t["text"] {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
                _ => String::new(),
            };
            match name.as_str() {
                "param" => {
                    let (p, rest) = text.split_once(char::is_whitespace).unwrap_or((&text, ""));
                    doc.params.push((p.to_string(), rest.trim_start_matches(['-', ' ']).to_string()));
                }
                "returns" | "return" => doc.returns = Some(text),
                _ => doc.tags.push((name, text)),
            }
        }
    } else {
        let md = markdown_of(&v["contents"]);
        let (code, rest) = split_code(&md);
        sig = code;
        doc.text = rest.lines().filter(|l| l.trim() != "---").collect::<Vec<_>>().join("\n").trim().to_string();
    }
    if sig.trim().is_empty() && doc.is_empty() {
        return None;
    }
    let syntax = crate::highlight::detect(&path).and_then(|l| crate::highlight::highlight(l, &sig));
    Some(crate::signature::Info { sig, syntax, doc, path, row, col })
}

fn markdown_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(markdown_of).collect::<Vec<_>>().join("\n\n"),
        Value::Object(o) => match (o.get("language").and_then(Value::as_str), o.get("value").and_then(Value::as_str)) {
            (Some(lang), Some(value)) => format!("```{lang}\n{value}\n```"),
            (None, Some(value)) => value.to_string(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// The first fenced code block, and the rest of the text.
fn split_code(md: &str) -> (String, String) {
    let Some(open) = md.find("```") else { return (String::new(), md.to_string()) };
    let body_start = md[open..].find('\n').map_or(md.len(), |i| open + i + 1);
    let Some(close) = md[body_start..].find("```") else { return (String::new(), md.to_string()) };
    let code = md[body_start..body_start + close].trim_end().to_string();
    let rest = format!("{}{}", &md[..open], &md[body_start + close + 3..]);
    (code, rest)
}

/// Resident memory (MB) of each server and every process under it, from one `ps`.
fn memory(servers: &[(Key, u32)]) -> Vec<(Key, u64)> {
    let Ok(out) = std::process::Command::new("/bin/ps").args(["-A", "-o", "pid=,ppid=,rss="]).output() else { return Vec::new() };
    let rows: Vec<(u32, u32, u64)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace().map(|n| n.parse::<u64>().ok());
            Some((it.next()?? as u32, it.next()?? as u32, it.next()??))
        })
        .collect();
    servers
        .iter()
        .map(|(key, pid)| {
            let mut tree = vec![*pid];
            let mut kb = 0;
            while let Some(p) = tree.pop() {
                for (child, parent, rss) in &rows {
                    if *child == p {
                        kb += rss;
                    }
                    if *parent == p {
                        tree.push(*child);
                    }
                }
            }
            (key.clone(), kb / 1024)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's own `test` attribute would come with it.
    use super::{Conn, Edit, Kind, Severity, Value, apply_edits, frame, from_utf16, hover_info, json, lsp_diag, read_message, to_utf16, ts_diag, uri};
    use futures::StreamExt;
    use std::path::Path;

    #[test]
    fn columns_count_chars_not_utf16_units() {
        let line = "let 😀 = é + x";
        // The emoji is two UTF-16 units but one char.
        assert_eq!(to_utf16(line, 6), 7);
        assert_eq!(from_utf16(line, 7), 6);
        assert_eq!(from_utf16(line, 99), line.chars().count());
    }

    #[test]
    fn uris_round_trip() {
        assert_eq!(uri(Path::new("/tmp/my project/ä.ts")), "file:///tmp/my%20project/%C3%A4.ts");
        // Reading one back needs the file to exist.
        let dir = std::env::temp_dir().join(format!("oskl lsp ä {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a b.ts");
        std::fs::write(&p, "").unwrap();
        assert_eq!(crate::url_to_path(&uri(&p)), Some(p.clone()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn edits_apply_from_the_end() {
        let text = "let a = 1;\nfoo(a, a);\n";
        let e = |r, c, er, ec, t: &str| Edit { start: (r, c), end: (er, ec), text: t.into() };
        let out = apply_edits(text, &[e(0, 4, 0, 5, "count"), e(1, 4, 1, 5, "count"), e(1, 7, 1, 8, "count")]);
        assert_eq!(out, "let count = 1;\nfoo(count, count);\n");
    }

    #[test]
    fn messages_are_framed_and_read_back() {
        let msg = json!({"jsonrpc": "2.0", "id": 1, "result": {"a": "é"}});
        let mut bytes = frame(&msg, false);
        // tsserver's own replies: the length counts a newline after the JSON.
        let body = json!({"type": "event", "event": "semanticDiag"}).to_string();
        bytes.extend(format!("Content-Length: {}\r\n\r\n{body}\n", body.len() + 1).into_bytes());
        let mut r = std::io::Cursor::new(bytes);
        assert_eq!(read_message(&mut r), Some(msg));
        assert_eq!(read_message(&mut r).map(|v| v["event"].clone()), Some(json!("semanticDiag")));
        assert_eq!(read_message(&mut r), None);
    }

    /// Against the real tsserver, when one is installed: hover, errors, usages and rename.
    #[test]
    fn talks_to_a_real_tsserver() {
        let dir = std::env::temp_dir().join(format!("oskl-tsserver-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.ts");
        let text = "export function add(a: number, b: number) { return a + b }\nconst s: string = add(1, 2);\n";
        std::fs::write(&file, text).unwrap();
        let Some((mut conn, mut events)) = Conn::spawn(Kind::Ts, &dir) else {
            eprintln!("no tsserver installed: skipped");
            return;
        };
        let f = file.to_string_lossy().to_string();
        conn.notify("open", json!({"file": f, "fileContent": text, "projectRootPath": dir}));
        let ask = |conn: &mut Conn, cmd: &str, args: Value| futures::executor::block_on(conn.request(cmd, args)).unwrap().unwrap();
        let info = hover_info(&ask(&mut conn, "quickinfo", json!({"file": f, "line": 1, "offset": 17})), Kind::Ts, file.clone(), 0, 16).unwrap();
        assert_eq!(info.sig, "function add(a: number, b: number): number");
        let refs = ask(&mut conn, "references", json!({"file": f, "line": 2, "offset": 19}));
        assert_eq!(refs["refs"].as_array().map(Vec::len), Some(2), "{refs}");
        let ren = ask(&mut conn, "rename", json!({"file": f, "line": 1, "offset": 17, "findInStrings": false, "findInComments": false}));
        assert_eq!(ren["locs"][0]["locs"].as_array().map(Vec::len), Some(2), "{ren}");
        conn.notify("geterr", json!({"files": [f], "delay": 0}));
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let diags = loop {
            let ev = futures::executor::block_on(events.next()).expect("tsserver quit");
            if ev["event"] == "semanticDiag" {
                break ev["body"]["diagnostics"].as_array().unwrap().iter().filter_map(|d| ts_diag(d, &lines)).collect::<Vec<_>>();
            }
        };
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!((diags[0].row, diags[0].col), (1, 6));
        assert!(diags[0].message.ends_with("[TS2322]"), "{}", diags[0].message);
        drop(conn);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn hover_cards_from_both_protocols() {
        let ts = json!({"displayString": "function add(a: number, b: number): number", "documentation": "Adds.", "tags": [{"name": "param", "text": "a - the first"}]});
        let i = hover_info(&ts, Kind::Ts, "a.ts".into(), 0, 0).unwrap();
        assert_eq!(i.sig, "function add(a: number, b: number): number");
        assert_eq!(i.doc.text, "Adds.");
        assert_eq!(i.doc.params, vec![("a".to_string(), "the first".to_string())]);
        let ra = json!({"contents": {"kind": "markdown", "value": "```rust\npub fn add(a: i32) -> i32\n```\n\n---\n\nAdds one."}});
        let i = hover_info(&ra, Kind::Rust, "a.rs".into(), 0, 0).unwrap();
        assert_eq!(i.sig, "pub fn add(a: i32) -> i32");
        assert_eq!(i.doc.text, "Adds one.");
    }

    #[test]
    fn problems_from_both_protocols() {
        let lines = vec!["const x: string = 1;".to_string()];
        let d = ts_diag(&json!({"start": {"line": 1, "offset": 7}, "end": {"line": 1, "offset": 8}, "text": "Type 'number' is not assignable to type 'string'.", "code": 2322, "category": "error"}), &lines).unwrap();
        assert_eq!((d.row, d.col, d.end_col, d.severity), (0, 6, 7, Severity::Error));
        assert_eq!(d.message, "Type 'number' is not assignable to type 'string'. [TS2322]");
        assert!(ts_diag(&json!({"start": {"line": 1, "offset": 1}, "text": "x", "category": "suggestion"}), &lines).is_none());
        let d = lsp_diag(&json!({"range": {"start": {"line": 0, "character": 6}, "end": {"line": 0, "character": 7}}, "severity": 2, "message": "unused", "code": "E1"}), &lines, Kind::Rust).unwrap();
        assert_eq!((d.severity, d.message.as_str(), d.source.as_str()), (Severity::Warning, "unused [E1]", "rust-analyzer"));
    }
}
