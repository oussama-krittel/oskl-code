//! A mock server for a collection: its requests' saved examples (response → "Save as example")
//! served on a local port, so a front end can be built before the real API exists. Requests
//! match by method and path (`:id`, `{id}` and `{{var}}` parts match anything; a `{{baseUrl}}`
//! or `https://host` in front is ignored), and the example's status, headers and body come
//! back. Nothing matches: 404 with the routes there are. Plain std networking, one thread
//! taking connections; stopped (dropped), the thread goes.

use super::{Example, Kind, Request};
use anyhow::Result;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The first port tried; the next free one after it otherwise.
pub const DEFAULT_PORT: u16 = 4010;
/// Hits kept for the panel's log.
const LOG_MAX: usize = 100;

#[derive(Clone, Debug, PartialEq)]
enum Seg {
    Lit(String),
    Any,
}

#[derive(Clone, Debug)]
pub struct Route {
    pub method: String,
    /// "/users/:id", as the request says it.
    pub pattern: String,
    pub request: String,
    segs: Vec<Seg>,
    examples: Vec<Example>,
}

/// One request the server got: when (unix seconds), what, and how it was answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub at: u64,
    pub method: String,
    pub path: String,
    pub status: u16,
    /// The request whose example answered; empty: nothing matched.
    pub request: String,
}

pub struct MockServer {
    pub port: u16,
    pub routes: Vec<Route>,
    hits: Arc<Mutex<Vec<Hit>>>,
    total: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

/// The path a request's URL stands for: no scheme and host, no `{{baseUrl}}`, no query.
pub fn route_path(url: &str) -> String {
    let mut u = url.trim();
    if let Some((_, rest)) = u.split_once("://") {
        u = rest.find('/').map_or("", |i| &rest[i..]);
    } else if u.starts_with("{{")
        && let Some(end) = u.find("}}")
    {
        // `{{baseUrl}}/users`, or `{{host}}:3000/users`: up to the path.
        let rest = &u[end + 2..];
        u = if rest.starts_with('/') || rest.is_empty() { rest } else { rest.find('/').map_or("", |i| &rest[i..]) };
    } else if !u.starts_with('/') {
        let first = u.split('/').next().unwrap_or("");
        let is_host = first == "localhost" || first.contains('.') || first.rsplit_once(':').is_some_and(|(h, p)| !h.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
        if is_host {
            u = u.find('/').map_or("", |i| &u[i..]);
        }
    }
    let path = u.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    if path.starts_with('/') { path.to_string() } else { format!("/{path}") }
}

fn segments(path: &str) -> Vec<Seg> {
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(|s| if s.starts_with(':') || s.contains("{{") || (s.starts_with('{') && s.ends_with('}')) { Seg::Any } else { Seg::Lit(s.to_string()) })
        .collect()
}

/// The routes of requests that have saved examples.
pub fn routes(requests: &[Request]) -> Vec<Route> {
    requests
        .iter()
        .filter(|r| r.kind == Kind::Http && !r.examples.is_empty())
        .map(|r| {
            let pattern = route_path(&r.url);
            Route { method: r.method.to_uppercase(), segs: segments(&pattern), pattern, request: r.name.clone(), examples: r.examples.clone() }
        })
        .collect()
}

/// What goes back for `method target`: status, headers, body, and the request that answered.
/// `pick` (the `X-Mock-Example` header) names the example to use when a request has several.
pub fn answer<'a>(routes: &'a [Route], method: &str, target: &str, pick: Option<&str>) -> (Example, Option<&'a Route>) {
    let path = route_path(&super::send::decode(target.split(['?', '#']).next().unwrap_or("")));
    let have: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let best = routes
        .iter()
        .filter(|r| r.method.eq_ignore_ascii_case(method) && r.segs.len() == have.len() && r.segs.iter().zip(&have).all(|(s, h)| matches!(s, Seg::Any) || matches!(s, Seg::Lit(l) if l == h)))
        // The most literal route wins (`/users/me` over `/users/:id`).
        .max_by_key(|r| r.segs.iter().filter(|s| matches!(s, Seg::Lit(_))).count());
    match best {
        Some(r) => {
            let ex = pick.and_then(|p| r.examples.iter().find(|e| e.name.eq_ignore_ascii_case(p))).unwrap_or(&r.examples[0]);
            (ex.clone(), Some(r))
        }
        None => {
            let known: Vec<serde_json::Value> = routes.iter().map(|r| serde_json::json!({"method": r.method, "path": r.pattern})).collect();
            let body = serde_json::json!({"error": format!("No saved example for {} {path}", method.to_uppercase()), "routes": known});
            (Example { name: String::new(), status: 404, reason: "Not Found".into(), headers: vec![("content-type".into(), "application/json".into())], body: serde_json::to_string_pretty(&body).unwrap_or_default() }, None)
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

impl MockServer {
    /// Serves `requests`' examples on the first free port from [`DEFAULT_PORT`].
    pub fn start(requests: &[Request]) -> Result<Self> {
        let (listener, port) = crate::live_server::bind_from(DEFAULT_PORT)?;
        let routes = routes(requests);
        let hits: Arc<Mutex<Vec<Hit>>> = Default::default();
        let stop = Arc::new(AtomicBool::new(false));
        let total = Arc::new(AtomicUsize::new(0));
        let (r, h, s, n) = (Arc::new(routes.clone()), hits.clone(), stop.clone(), total.clone());
        std::thread::Builder::new().name("mock-server".into()).spawn(move || {
            for conn in listener.incoming() {
                if s.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let (r, h, n) = (r.clone(), h.clone(), n.clone());
                let _ = std::thread::Builder::new().name("mock-server-request".into()).spawn(move || {
                    let _ = handle(conn, &r, &h, &n);
                });
            }
        })?;
        Ok(Self { port, routes, hits, total, stop })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Requests answered since it started.
    pub fn total(&self) -> usize {
        self.total.load(Ordering::Relaxed)
    }

    /// The last requests, oldest first.
    pub fn hits(&self) -> Vec<Hit> {
        self.hits.lock().map(|h| h.clone()).unwrap_or_default()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // The thread waits in accept: one last connection lets it see it's stopped.
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(200));
    }
}

fn handle(mut conn: TcpStream, routes: &[Route], hits: &Mutex<Vec<Hit>>, total: &AtomicUsize) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(conn.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let (mut length, mut pick) = (0u64, None);
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? <= 2 {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => length = v.trim().parse().unwrap_or(0),
                "x-mock-example" => pick = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }
    // What was sent isn't looked at, but read, so the client isn't cut off mid-send.
    std::io::copy(&mut (&mut reader).take(length.min(8 << 20)), &mut std::io::sink())?;
    let mut parts = first.split_whitespace();
    let (method, target) = (parts.next().unwrap_or("GET").to_uppercase(), parts.next().unwrap_or("/"));
    let (ex, route) = answer(routes, &method, target, pick.as_deref());
    // A browser's preflight is answered for any path, so pages on another port can call this.
    let preflight = method == "OPTIONS" && route.is_none();
    let (status, body) = if preflight { (204, String::new()) } else { (if ex.status == 0 { 200 } else { ex.status }, ex.body.clone()) };
    let mut head = format!("HTTP/1.1 {status} {}\r\n", if ex.reason.is_empty() || preflight { reason(status) } else { &ex.reason });
    let has = |n: &str| ex.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(n));
    if !preflight {
        // The body is kept decoded and whole: what describes the original transfer goes.
        for (k, v) in ex.headers.iter().filter(|(k, _)| !["content-length", "transfer-encoding", "connection", "content-encoding", "keep-alive"].contains(&k.to_ascii_lowercase().as_str())) {
            if !k.contains(['\r', '\n']) && !v.contains(['\r', '\n']) {
                head.push_str(&format!("{k}: {v}\r\n"));
            }
        }
        if !has("content-type") {
            head.push_str(&format!("Content-Type: {}\r\n", if body.trim_start().starts_with(['{', '[']) { "application/json" } else { "text/plain; charset=utf-8" }));
        }
    } else {
        head.push_str("Access-Control-Allow-Methods: GET, POST, PUT, PATCH, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: *\r\n");
    }
    if !has("access-control-allow-origin") {
        head.push_str("Access-Control-Allow-Origin: *\r\n");
    }
    head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
    conn.write_all(head.as_bytes())?;
    if method != "HEAD" {
        conn.write_all(body.as_bytes())?;
    }
    conn.flush()?;
    total.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut h) = hits.lock() {
        h.push(Hit { at: super::now_secs(), method, path: target.to_string(), status, request: route.map(|r| r.request.clone()).unwrap_or_default() });
        let extra = h.len().saturating_sub(LOG_MAX);
        h.drain(..extra);
    }
    conn.shutdown(Shutdown::Both).ok();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(name: &str, method: &str, url: &str, status: u16, body: &str) -> Request {
        Request { name: name.into(), method: method.into(), url: url.into(), examples: vec![Example { name: "ok".into(), status, reason: String::new(), headers: vec![("x-from".into(), "mock".into())], body: body.into() }], ..Default::default() }
    }

    #[test]
    fn urls_become_paths() {
        for (url, path) in [("{{baseUrl}}/users/:id", "/users/:id"), ("https://api.example.com/v1/items?a=1", "/v1/items"), ("{{host}}:3000/x/", "/x"), ("localhost:8080/ping", "/ping"), ("users/{id}", "/users/{id}"), ("https://api.example.com", "/"), ("/a/b#frag", "/a/b")] {
            assert_eq!(route_path(url), path, "{url}");
        }
    }

    #[test]
    fn routes_match_by_method_and_path_and_the_most_literal_wins() {
        let rs = routes(&[req("one", "GET", "{{baseUrl}}/users/:id", 200, "{\"id\":1}"), req("me", "GET", "{{baseUrl}}/users/me", 200, "{\"me\":true}"), req("make", "POST", "{{baseUrl}}/users", 201, "{}"), Request { name: "no example".into(), url: "/nothing".into(), ..Default::default() }]);
        assert_eq!(rs.len(), 3);
        let who = |m: &str, t: &str| answer(&rs, m, t, None).1.map(|r| r.request.as_str()).unwrap_or("");
        assert_eq!(who("GET", "/users/42?x=1"), "one");
        assert_eq!(who("GET", "/users/me"), "me");
        assert_eq!(who("POST", "/users"), "make");
        assert_eq!(who("DELETE", "/users/42"), "");
        let (miss, _) = answer(&rs, "GET", "/nope", None);
        assert_eq!(miss.status, 404);
        assert!(miss.body.contains("/users/:id") && miss.body.contains("No saved example for GET /nope"), "{}", miss.body);
    }

    #[test]
    fn serves_the_example_over_http_and_logs_the_hit() {
        let server = MockServer::start(&[req("one", "GET", "{{baseUrl}}/users/:id", 201, "{\"id\":7}")]).unwrap();
        let get = |path: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
            write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        let ok = get("/users/7");
        assert!(ok.starts_with("HTTP/1.1 201 "), "{ok}");
        assert!(ok.contains("x-from: mock") && ok.contains("Content-Length: 8") && ok.ends_with("{\"id\":7}"), "{ok}");
        assert!(get("/other").starts_with("HTTP/1.1 404 "));
        let hits = server.hits();
        assert_eq!(hits.iter().map(|h| (h.path.as_str(), h.status, h.request.as_str())).collect::<Vec<_>>(), [("/users/7", 201, "one"), ("/other", 404, "")]);
    }
}
