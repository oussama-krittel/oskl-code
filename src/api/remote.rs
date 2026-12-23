//! Collections that come from a URL: an OpenAPI or Postman file served somewhere (a team's API
//! docs, a gateway). The URL is kept in the collection's bruno.json (`oskl.remote`); the headers
//! and cookies sent to fetch it go to the Keychain, as they're often tokens and the folder is
//! often in git. Refreshing fetches it again: the requests that came from it are updated (or
//! removed when it no longer has them), and the requests added here are kept.

use super::{Auth, Collection, Folder, Request, Row, store};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Remote {
    pub url: String,
    pub headers: Vec<Row>,
    /// As a Cookie header has them: `name=value; other=value`.
    pub cookies: String,
}

/// What a refresh changed.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} new, {} updated, {} removed", self.added, self.updated, self.removed)
    }
}

fn secret_key(c: &Collection) -> String {
    format!("remote/{}", c.id)
}

fn meta(c: &Collection) -> serde_json::Value {
    store::coll_dir(c).map(|d| store::bruno_json(&d)).and_then(|v| v.get("oskl").cloned()).unwrap_or_default()
}

/// When it was last fetched, and what that changed.
pub fn last_fetch(c: &Collection) -> Option<(u64, String)> {
    let m = meta(c);
    Some((m.get("fetched")?.as_u64()?, m.get("result").and_then(|r| r.as_str()).unwrap_or_default().to_string()))
}

/// The URL this collection comes from, and what's sent with it.
pub fn remote_of(c: &Collection) -> Option<Remote> {
    let url = meta(c).get("remote").and_then(|u| u.as_str()).filter(|u| !u.trim().is_empty())?.to_string();
    let (headers, cookies): (Vec<Row>, String) = serde_json::from_str(&super::secret(&secret_key(c))).unwrap_or_default();
    Some(Remote { url, headers, cookies })
}

fn write_meta(c: &Collection, edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) -> Result<(), String> {
    let dir = store::coll_dir(c).ok_or("this collection isn't saved yet")?;
    let mut json = store::bruno_json(&dir);
    if !json.is_object() {
        return Err(format!("{} has no bruno.json", dir.display()));
    }
    let mut m = json.get("oskl").and_then(|v| v.as_object().cloned()).unwrap_or_default();
    edit(&mut m);
    if m.is_empty() {
        json.as_object_mut().map(|o| o.remove("oskl"));
    } else {
        json["oskl"] = m.into();
    }
    store::write_if_changed(&dir.join("bruno.json"), &(serde_json::to_string_pretty(&json).map_err(|e| e.to_string())? + "\n")).map(|_| ())
}

/// Links the collection to a URL (an empty one unlinks it).
pub fn set_remote(c: &Collection, r: &Remote) -> Result<(), String> {
    let url = r.url.trim().to_string();
    write_meta(c, |m| {
        if url.is_empty() {
            m.remove("remote");
            m.remove("items");
        } else {
            m.insert("remote".into(), url.into());
        }
    })?;
    let rows: Vec<&Row> = r.headers.iter().filter(|h| !h.key.trim().is_empty()).collect();
    let kept = if rows.is_empty() && r.cookies.trim().is_empty() { String::new() } else { serde_json::to_string(&(rows, r.cookies.trim())).unwrap_or_default() };
    super::set_secret(&secret_key(c), &kept)
}

/// How far a refresh is, shared with the thread doing it.
#[derive(Default)]
pub struct Progress {
    stage: AtomicU8,
    got: AtomicU64,
    total: AtomicU64,
}

impl Progress {
    const CONNECTING: u8 = 0;
    const DOWNLOADING: u8 = 1;
    const READING: u8 = 2;
    const SAVING: u8 = 3;

    /// What it's doing, and how much of it is done (0 to 1) when that's known.
    pub fn now(&self) -> (String, Option<f32>) {
        let (got, total) = (self.got.load(Relaxed), self.total.load(Relaxed));
        match self.stage.load(Relaxed) {
            Self::CONNECTING => ("Connecting…".into(), None),
            Self::DOWNLOADING if total > 0 => (format!("Downloading… {} of {}", size(got), size(total)), Some(got as f32 / total as f32)),
            Self::DOWNLOADING => (format!("Downloading… {}", size(got)), None),
            Self::READING => ("Reading the requests…".into(), None),
            _ if total > 0 => (format!("Saving requests… {got} of {total}"), Some(got as f32 / total as f32)),
            _ => ("Saving requests…".into(), None),
        }
    }

    fn set(&self, stage: u8, got: u64, total: u64) {
        self.stage.store(stage, Relaxed);
        self.got.store(got, Relaxed);
        self.total.store(total, Relaxed);
    }
}

fn size(n: u64) -> String {
    if n >= 1 << 20 { format!("{:.1} MB", n as f64 / (1 << 20) as f64) } else { format!("{} KB", n.div_ceil(1024)) }
}

/// Fetches the collection's file and brings its requests in, all of it off the main thread;
/// `p` says how far it is.
pub fn refresh(c: &mut Collection, r: &Remote, p: &Progress) -> Result<Outcome, String> {
    let text = fetch_with(r, p)?;
    apply_with(c, &text, &r.url, p)
}

/// Downloads the file (blocking: run it off the main thread).
fn fetch_with(r: &Remote, p: &Progress) -> Result<String, String> {
    use std::io::Read;
    // ureq is built with native-tls only: without saying so it picks rustls and panics on https.
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build();
    let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(std::time::Duration::from_secs(30))).build().into();
    let mut req = agent.get(r.url.trim());
    for h in r.headers.iter().filter(|h| h.on && !h.key.trim().is_empty()) {
        req = req.header(h.key.trim(), h.value.trim());
    }
    if !r.cookies.trim().is_empty() {
        req = req.header("Cookie", r.cookies.trim());
    }
    let mut resp = req.call().map_err(|e| match e {
        ureq::Error::StatusCode(code) => format!("{} answered {code}{}", r.url.trim(), if matches!(code, 401 | 403) { ": check the headers and cookies" } else { "" }),
        e => format!("{}: {e}", r.url.trim()),
    })?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0);
    p.set(Progress::DOWNLOADING, 0, total);
    let mut reader = resp.body_mut().as_reader().take(50 * 1024 * 1024);
    let (mut bytes, mut buf) = (Vec::new(), [0u8; 64 * 1024]);
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("{}: {e}", r.url.trim()))?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        p.got.store(bytes.len() as u64, Relaxed);
    }
    String::from_utf8(bytes).map_err(|_| format!("{} isn't text: is it the OpenAPI or Postman file?", r.url.trim()))
}

/// Each request of a tree, by where it is (its folders' names) and its name; the same place
/// and name twice gets "#2", "#3".
fn places(root: &Folder) -> Vec<(Vec<String>, String, String)> {
    fn walk(f: &Folder, path: &mut Vec<String>, seen: &mut HashMap<String, usize>, out: &mut Vec<(Vec<String>, String, String)>) {
        for r in &f.requests {
            let base = format!("{}\u{1f}{}", path.join("\u{1f}"), r.name);
            let n = seen.entry(base.clone()).and_modify(|n| *n += 1).or_insert(1);
            let key = if *n > 1 { format!("{base}#{n}") } else { base };
            out.push((path.clone(), key, r.id.clone()));
        }
        for s in &f.folders {
            path.push(s.name.clone());
            walk(s, path, seen, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    walk(root, &mut Vec::new(), &mut HashMap::new(), &mut out);
    out
}

/// The folder at this path of names, made where missing; its id.
fn folder_at(root: &mut Folder, path: &[String]) -> String {
    let mut f = root;
    for name in path {
        let ix = match f.folders.iter().position(|x| &x.name == name) {
            Some(i) => i,
            None => {
                f.folders.push(Folder { name: name.clone(), auth: Auth::Inherit, ..Default::default() });
                f.folders.len() - 1
            }
        };
        f = &mut f.folders[ix];
    }
    f.id.clone()
}

/// A request that came from the URL, fetched again (`new`): what the file says (method, URL,
/// body, its own parameters and headers) is taken from it; what was added or set here stays:
/// other headers and parameters, auth, scripts, tests, variables, settings and docs.
fn merge(mine: Request, new: Request) -> Request {
    fn rows(mine: Vec<Row>, new: Vec<Row>) -> Vec<Row> {
        let named: HashSet<String> = new.iter().map(|r| r.key.to_ascii_lowercase()).collect();
        let mut out = new;
        // A row the file also has keeps the value typed here, if one was.
        for r in &mut out {
            if let Some(m) = mine.iter().find(|m| m.key.eq_ignore_ascii_case(&r.key)) && !m.value.trim().is_empty() {
                r.value = m.value.clone();
                r.on = m.on;
            }
        }
        out.extend(mine.into_iter().filter(|m| !named.contains(&m.key.to_ascii_lowercase())));
        out
    }
    let auth = if matches!(new.auth, Auth::Inherit) || !matches!(mine.auth, Auth::Inherit) { mine.auth } else { new.auth };
    Request {
        id: mine.id,
        method: new.method,
        url: new.url,
        body: new.body,
        params: rows(mine.params, new.params),
        path_params: rows(mine.path_params, new.path_params),
        headers: rows(mine.headers, new.headers),
        auth,
        examples: if new.examples.is_empty() { mine.examples } else { new.examples },
        docs: if mine.docs.trim().is_empty() { new.docs } else { mine.docs },
        ..mine
    }
}

/// Where the requests are sent when the file doesn't say (no `servers`) or says only a path:
/// the server it was fetched from.
fn base_from(url: &str, said: &str) -> String {
    if said.starts_with("http://") || said.starts_with("https://") || said.starts_with("{{") {
        return said.to_string();
    }
    let origin = url.trim().split_once("://").map(|(scheme, rest)| format!("{scheme}://{}", rest.split(['/', '?', '#']).next().unwrap_or(""))).unwrap_or_default();
    format!("{origin}{}", if said.is_empty() || said.starts_with('/') { said.to_string() } else { format!("/{said}") }).trim_end_matches('/').to_string()
}

/// Brings in what was fetched (`text`): the requests that came from the URL before are
/// updated in place (same file, same id, so open tabs and history follow, and what was added
/// to them here kept: `merge`), new ones are added where the file puts them, and those it no
/// longer has are removed. Requests made here, even with the same name as one in the file, and
/// the collection's variables already set, are left as they are. A file with no requests at all
/// changes nothing: a server answering with an empty list shouldn't empty the collection.
fn apply_with(c: &mut Collection, text: &str, url: &str, p: &Progress) -> Result<Outcome, String> {
    p.set(Progress::READING, 0, 0);
    let mut imp = super::import::import_text(text, c.name()).map_err(|e| e.to_string())?;
    for v in imp.collection.root.vars.iter_mut().filter(|v| v.key == "baseUrl") {
        v.value = base_from(url, &v.value);
    }
    let mut reqs: HashMap<String, Request> = imp.requests.into_iter().map(|r| (r.id.clone(), r)).collect();
    let fetched: Vec<(Vec<String>, String, Request)> = places(&imp.collection.root).into_iter().filter_map(|(path, key, id)| Some((path, key, reqs.remove(&id)?))).collect();
    if fetched.is_empty() {
        return Err(format!("{} has no requests: nothing was changed", url.trim()));
    }
    // The requests that came from the URL last time, by place and name, with their ids: only
    // these are updated or removed. Ids that are gone (deleted here) are left out.
    let ids: HashSet<String> = places(&c.root).into_iter().map(|(_, _, id)| id).collect();
    let before: HashMap<String, String> = meta(c)
        .get("items")
        .and_then(|v| v.as_object())
        .map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).filter(|(_, id)| ids.contains(id)).collect())
        .unwrap_or_default();
    // Folders first, so each request has a place to be written.
    let folders: Vec<String> = fetched.iter().map(|(path, ..)| folder_at(&mut c.root, path)).collect();
    // New variables come in; one set here keeps its value (an empty one is filled).
    for v in &imp.collection.root.vars {
        match c.root.vars.iter_mut().find(|x| x.key == v.key) {
            Some(x) if x.value.trim().is_empty() => x.value = v.value.clone(),
            Some(_) => {}
            None => c.root.vars.push(v.clone()),
        }
    }
    // The file's auth (a bearer token, a key) until one is set here.
    if matches!(c.root.auth, Auth::None | Auth::Inherit) {
        c.root.auth = imp.collection.root.auth.clone();
    }
    // A token the auth needs has a place to be typed (a secret, kept in the Keychain).
    if let Auth::Bearer { token, .. } = &c.root.auth
        && let Some(name) = token.trim().strip_prefix("{{").and_then(|t| t.strip_suffix("}}"))
        && !c.root.vars.iter().any(|v| v.key == name)
    {
        c.root.vars.push(Row { flag: true, ..Row::new(name, "") });
    }
    store::save_collection(c)?;
    let mut out = Outcome::default();
    let mut items = serde_json::Map::new();
    let total = fetched.len() as u64;
    p.set(Progress::SAVING, 0, total);
    for ((_, key, req), folder) in fetched.into_iter().zip(folders) {
        p.got.store(items.len() as u64, Relaxed);
        let req = match before.get(&key).and_then(|id| super::load_request(c, id)) {
            Some(mine) => {
                out.updated += 1;
                merge(mine, req)
            }
            None => {
                out.added += 1;
                req
            }
        };
        store::save_request(c, &req, Some(&folder))?;
        items.insert(key, req.id.into());
    }
    for (key, id) in &before {
        if !items.contains_key(key) {
            store::delete_request(c, id)?;
            out.removed += 1;
        }
    }
    store::save_collection(c)?;
    let note = format!("{out}");
    write_meta(c, |m| {
        m.insert("items".into(), items.into());
        m.insert("fetched".into(), super::now_secs().into());
        m.insert("result".into(), note.into());
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetch(r: &Remote) -> Result<String, String> {
        fetch_with(r, &Progress::default())
    }

    pub fn apply(c: &mut Collection, text: &str, url: &str) -> Result<Outcome, String> {
        apply_with(c, text, url, &Progress::default())
    }

    use crate::api::{Collection, Request, Row, TEST_BASE, collections, load_request, new_id, new_collection, save_request};

    fn spec(paths: &[(&str, &str, &str)]) -> String {
        let mut p = serde_json::Map::new();
        for (path, method, summary) in paths {
            p.entry(path.to_string()).or_insert_with(|| serde_json::json!({}))[method] = serde_json::json!({ "summary": summary, "tags": ["Orders"] });
        }
        serde_json::json!({ "openapi": "3.0.0", "info": { "title": "Shop" }, "servers": [{ "url": "https://shop.test" }], "paths": p }).to_string()
    }

    /// Fetched again: what came from the URL follows it (same files), what was added here stays.
    #[test]
    fn a_refresh_updates_adds_and_removes_only_what_came_from_the_url() {
        let d = std::env::temp_dir().join(format!("oskl-remote-{}", new_id()));
        TEST_BASE.with(|b| *b.borrow_mut() = Some(d.join("global")));
        let proj = d.join("proj");
        let mut c = new_collection("Shop", None, Some(proj.clone())).unwrap();
        let r = Remote { url: "https://shop.test/openapi.json".into(), headers: vec![Row::new("Authorization", "Bearer t")], cookies: "s=1".into() };
        set_remote(&c, &r).unwrap();
        assert_eq!(remote_of(&c), Some(r));
        assert!(!std::fs::read_to_string(proj.join("bruno/Shop/bruno.json")).unwrap().contains("Bearer"), "the token stays out of the folder");

        let first = apply(&mut c, &spec(&[("/orders", "get", "List orders"), ("/orders", "post", "Create order"), ("/refunds", "get", "List refunds")]), "https://x.test/openapi.json").unwrap();
        assert_eq!(first, Outcome { added: 3, updated: 0, removed: 0 });
        let id_of = |c: &Collection, name: &str| places(&c.root).into_iter().find(|(_, k, _)| k.ends_with(name)).map(|(_, _, id)| id);
        let list = id_of(&c, "List orders").unwrap();
        // Added here, in the same folder.
        let mine = Request { name: "My check".into(), url: "https://shop.test/health".into(), ..Default::default() };
        let folder = c.root.folders[0].id.clone();
        save_request(&mut c, &mine, Some(&folder)).unwrap();

        let second = apply(&mut c, &spec(&[("/orders", "get", "List orders"), ("/orders/{id}", "get", "Get order")]), "https://x.test/openapi.json").unwrap();
        assert_eq!(second, Outcome { added: 1, updated: 1, removed: 2 });
        let c = collections(&[proj]).into_iter().next().unwrap();
        let names: Vec<String> = places(&c.root).into_iter().map(|(_, k, _)| k.rsplit('\u{1f}').next().unwrap().to_string()).collect();
        assert!(names.contains(&"My check".to_string()) && names.contains(&"Get order".to_string()), "{names:?}");
        assert!(!names.iter().any(|n| n == "Create order" || n == "List refunds"), "{names:?}");
        assert_eq!(id_of(&c, "List orders"), Some(list.clone()), "updated in place");
        assert!(load_request(&c, &list).is_some());
    }

    #[test]
    fn a_file_without_a_server_sends_to_where_it_came_from() {
        assert_eq!(base_from("https://api.dev.test/v2/docs.json?apikey=x", ""), "https://api.dev.test");
        assert_eq!(base_from("https://api.dev.test/v2/docs.json", "/v2"), "https://api.dev.test/v2");
        assert_eq!(base_from("https://api.dev.test/docs", "https://other.test/"), "https://other.test/");
    }

    /// The headers and cookies set for it go with the request for the file.
    #[test]
    fn fetching_sends_the_headers_and_cookies() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
            let ok = head.contains("authorization: bearer t") && head.contains("cookie: s=1");
            let body = if ok { "{\"openapi\":\"3.0.0\",\"paths\":{}}" } else { "missing" };
            let status = if ok { "200 OK" } else { "401 Unauthorized" };
            write!(s, "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let r = Remote { url: format!("http://127.0.0.1:{port}/openapi.json"), headers: vec![Row::new("Authorization", "Bearer t"), Row { on: false, ..Row::new("X-Off", "1") }], cookies: "s=1".into() };
        assert!(fetch(&r).unwrap().contains("openapi"));
        server.join().unwrap();
    }
}

#[cfg(test)]
mod refresh_keeps_what_was_made_here {
    use super::tests::apply;
    use super::*;
    use crate::api::{Request, Row, TEST_BASE, load_request, new_collection, new_id, save_request};

    fn spec(names: &[&str]) -> String {
        let mut p = serde_json::Map::new();
        for n in names {
            p.insert(format!("/{n}"), serde_json::json!({ "get": { "summary": n, "tags": ["Orders"] } }));
        }
        serde_json::json!({ "openapi": "3.0.0", "info": { "title": "Shop" }, "servers": [{ "url": "https://shop.test" }], "paths": p }).to_string()
    }

    fn start() -> Collection {
        let d = std::env::temp_dir().join(format!("oskl-remote-{}", new_id()));
        TEST_BASE.with(|b| *b.borrow_mut() = Some(d.join("global")));
        new_collection("Shop", None, Some(d.join("proj"))).unwrap()
    }

    fn id(c: &Collection, name: &str) -> Option<String> {
        places(&c.root).into_iter().find(|(_, k, _)| k.ends_with(name)).map(|(_, _, id)| id)
    }

    const URL: &str = "https://shop.test/openapi.json";

    /// Headers, auth and variables set on a fetched request should outlive a refresh.
    #[test]
    fn edits_survive_a_refresh() {
        let mut c = start();
        apply(&mut c, &spec(&["list"]), URL).unwrap();
        let rid = id(&c, "list").unwrap();
        let mut r = load_request(&c, &rid).unwrap();
        r.headers.push(Row::new("X-Mine", "1"));
        r.auth = Auth::Bearer { token: "{{mine}}".into(), prefix: "Bearer".into() };
        save_request(&mut c, &r, None).unwrap();
        apply(&mut c, &spec(&["list"]), URL).unwrap();
        let after = load_request(&c, &rid).unwrap();
        assert!(after.headers.iter().any(|h| h.key == "X-Mine"), "the header added here is gone");
        assert!(matches!(after.auth, Auth::Bearer { .. }), "the auth set here is gone: {:?}", after.auth);
    }

    /// A request made here must not be replaced by one with the same name from the URL.
    #[test]
    fn a_request_made_here_with_the_same_name_is_kept() {
        let mut c = start();
        apply(&mut c, &spec(&["list"]), URL).unwrap();
        let folder = c.root.folders[0].id.clone();
        let mine = Request { name: "health".into(), url: "https://mine.test/health".into(), ..Default::default() };
        save_request(&mut c, &mine, Some(&folder)).unwrap();
        apply(&mut c, &spec(&["list", "health"]), URL).unwrap();
        assert_eq!(load_request(&c, &mine.id).unwrap().url, "https://mine.test/health", "the request made here was overwritten");
    }

    /// A server answering with an empty file should not delete every request.
    #[test]
    fn an_empty_answer_keeps_the_requests() {
        let mut c = start();
        apply(&mut c, &spec(&["a", "b", "c"]), URL).unwrap();
        let out = apply(&mut c, &spec(&[]), URL);
        assert!(id(&c, "a").is_some(), "all requests were deleted: {out:?}");
    }
}
