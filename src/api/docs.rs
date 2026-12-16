//! A collection (or one folder of it) written out as documentation, Markdown or one
//! self-contained HTML page: each request with its method and address, its docs, parameters,
//! headers, auth type, body and saved example responses.
//!
//! Secrets are never written. Variables stay as `{{names}}`; a literal value under a name that
//! looks like a secret (authorization, token, password, API key, cookie…), or in an auth
//! field, shows as "hidden". Environments aren't read at all.

use super::{Auth, Body, Collection, Folder, Kind, Request, Row};

/// What is written: a folder's name, its requests, its folders (requests first, as the app lists them last).
pub struct Node {
    pub name: String,
    pub requests: Vec<Request>,
    pub folders: Vec<Node>,
}

/// The folder `folder` of `c` (the collection itself when it's the root) with its requests read from disk.
pub fn collect(c: &Collection, folder: &str) -> Option<Node> {
    fn walk(c: &Collection, f: &Folder) -> Node {
        Node { name: f.name.clone(), requests: f.requests.iter().filter_map(|i| super::load_request(c, &i.id)).collect(), folders: f.folders.iter().map(|s| walk(c, s)).collect() }
    }
    c.root.find(folder).map(|f| walk(c, f))
}

const HIDDEN: &str = "hidden";

/// Does the name look like it holds a secret?
fn secret_name(name: &str) -> bool {
    let n: String = name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    ["authorization", "token", "secret", "password", "passwd", "apikey", "cookie", "credential", "privatekey", "signature", "xapi"].iter().any(|s| n.contains(s))
}

/// The value as it may be written: variables and words like Bearer as they are, anything else "hidden".
fn shown(v: &str) -> String {
    let mut rest = v.to_string();
    while let (Some(a), Some(b)) = (rest.find("{{"), rest.find("}}")) {
        if b < a {
            break;
        }
        rest.replace_range(a..b + 2, "");
    }
    let left = rest.trim();
    if left.is_empty() || ["Bearer", "Basic", "Token", "Digest"].contains(&left) { v.to_string() } else { HIDDEN.into() }
}

fn safe(name: &str, value: &str) -> String {
    if secret_name(name) { shown(value) } else { value.to_string() }
}

/// JSON with the values of secret-looking keys hidden (other text as it is).
fn clean_json(text: &str) -> String {
    fn walk(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    if secret_name(k) && let serde_json::Value::String(s) = x {
                        *s = shown(s);
                    } else {
                        walk(x);
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(mut v) => {
            walk(&mut v);
            serde_json::to_string_pretty(&v).unwrap_or_else(|_| text.to_string())
        }
        Err(_) => text.to_string(),
    }
}

/// The address with the values of secret-looking query parameters hidden.
fn clean_url(url: &str) -> String {
    let Some((base, q)) = url.split_once('?') else { return url.to_string() };
    let (q, frag) = q.split_once('#').map_or((q, None), |(a, b)| (a, Some(b)));
    let q: Vec<String> = q.split('&').map(|p| p.split_once('=').map_or(p.to_string(), |(k, v)| format!("{k}={}", safe(k, v)))).collect();
    format!("{base}?{}{}", q.join("&"), frag.map(|f| format!("#{f}")).unwrap_or_default())
}

/// A request's auth in words, without its values.
fn auth_note(a: &Auth) -> String {
    let v = |x: &str| if x.is_empty() { "empty".to_string() } else { shown(x) };
    match a {
        Auth::Inherit => "as the folder or collection says".into(),
        Auth::None => "none".into(),
        Auth::Basic { user, pass } => format!("Basic (user {}, password {})", v(user), v(pass)),
        Auth::Digest { user, pass } => format!("Digest (user {}, password {})", v(user), v(pass)),
        Auth::Bearer { token, .. } => format!("Bearer (token {})", v(token)),
        Auth::Apikey { key, value, query } => format!("API key {key} in the {} (value {})", if *query { "query" } else { "headers" }, v(value)),
        Auth::Oauth2(o) => format!("OAuth 2.0, {} (client id {}, secret {})", o.grant, v(&o.client_id), v(&o.client_secret)),
        Auth::Aws { access_key, region, service, .. } => format!("AWS Signature (access key {}, region {region}, service {service})", v(access_key)),
    }
}

fn method_of(r: &Request) -> String {
    match r.kind {
        Kind::Http => r.method.clone(),
        Kind::Websocket => "WS".into(),
        Kind::Sse => "SSE".into(),
        Kind::Grpc => "gRPC".into(),
    }
}

/// The body as (what it is, the text), or None.
fn body_of(r: &Request) -> Option<(String, String, &'static str)> {
    let rows = |rows: &[Row]| rows.iter().filter(|x| x.on).map(|x| format!("{}={}", x.key, safe(&x.key, &x.value))).collect::<Vec<_>>().join("\n");
    match &r.body {
        Body::None => None,
        Body::Json { text } => Some(("JSON".into(), clean_json(text), "json")),
        Body::Xml { text } => Some(("XML".into(), text.clone(), "xml")),
        Body::Text { text } => Some(("Text".into(), text.clone(), "")),
        Body::Html { text } => Some(("HTML".into(), text.clone(), "html")),
        Body::Form { rows: x } => Some(("Form".into(), rows(x), "")),
        Body::Multipart { rows: x } => Some(("Multipart".into(), x.iter().filter(|x| x.on).map(|x| format!("{}={}", x.key, if x.flag { format!("(file {})", x.value) } else { safe(&x.key, &x.value) })).collect::<Vec<_>>().join("\n"), "")),
        Body::Binary { path } => Some(("File".into(), path.clone(), "")),
        Body::Graphql { query, variables } => Some(("GraphQL".into(), if variables.trim().is_empty() { query.clone() } else { format!("{query}\n\n# variables\n{}", clean_json(variables)) }, "graphql")),
    }
}

/// The rows that are on, with secret-looking values hidden: (name, value, note).
fn table_rows(rows: &[Row]) -> Vec<(String, String, String)> {
    rows.iter().filter(|r| r.on && !r.key.is_empty()).map(|r| (r.key.clone(), safe(&r.key, &r.value), r.desc.clone())).collect()
}

/// The sections of a request, as (title, rows) tables, shared by both formats.
fn tables(r: &Request) -> Vec<(&'static str, Vec<(String, String, String)>)> {
    let mut out = vec![("Query parameters", table_rows(&r.params)), ("Path parameters", table_rows(&r.path_params)), (if r.kind == Kind::Grpc { "Metadata" } else { "Headers" }, table_rows(&r.headers))];
    out.retain(|(_, rows)| !rows.is_empty());
    out
}

/// The example's headers, as rows (secret-looking ones hidden).
fn example_headers(h: &[(String, String)]) -> Vec<(String, String, String)> {
    h.iter().map(|(k, v)| (k.clone(), safe(k, v), String::new())).collect()
}

fn address(r: &Request) -> String {
    if r.kind == Kind::Grpc && !r.grpc.method.is_empty() { format!("{} {}", clean_url(&r.url), r.grpc.method) } else { clean_url(&r.url) }
}

// ---------------------------------------------------------------- Markdown

pub fn markdown(root: &Node) -> String {
    let mut out = format!("# {}\n\n", root.name);
    md_node(root, 1, &mut out);
    out
}

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

fn md_table(title: &str, rows: &[(String, String, String)], out: &mut String) {
    out.push_str(&format!("**{title}**\n\n| Name | Value | Description |\n|---|---|---|\n"));
    for (k, v, d) in rows {
        out.push_str(&format!("| `{}` | `{}` | {} |\n", md_cell(k), md_cell(v), md_cell(d)));
    }
    out.push('\n');
}

fn fence(text: &str, lang: &str) -> String {
    // Longer than any run of backticks inside.
    let n = text.split(|c| c != '`').map(str::len).max().unwrap_or(0).max(2) + 1;
    let f = "`".repeat(n);
    format!("{f}{lang}\n{}\n{f}\n\n", text.trim_end())
}

fn md_node(n: &Node, depth: usize, out: &mut String) {
    // Requests first, then folders.
    for r in &n.requests {
        let h = "#".repeat((depth + 1).min(6));
        out.push_str(&format!("{h} {} {}\n\n`{} {}`\n\n", method_of(r), r.name, method_of(r), address(r)));
        if !r.docs.trim().is_empty() {
            out.push_str(r.docs.trim());
            out.push_str("\n\n");
        }
        for (title, rows) in tables(r) {
            md_table(title, &rows, out);
        }
        if !matches!(r.auth, Auth::Inherit) {
            out.push_str(&format!("**Auth:** {}\n\n", auth_note(&r.auth)));
        }
        if let Some((kind, text, lang)) = body_of(r) {
            out.push_str(&format!("**Body ({kind})**\n\n{}", fence(&text, lang)));
        }
        if !r.examples.is_empty() {
            out.push_str("**Examples**\n\n");
        }
        for e in &r.examples {
            let h = "#".repeat((depth + 2).min(6));
            out.push_str(&format!("{h} {} {} {}\n\n", e.status, if e.reason.is_empty() { "" } else { &e.reason }, if e.name.is_empty() { String::new() } else { format!("({})", e.name) }));
            let hs = example_headers(&e.headers);
            if !hs.is_empty() {
                md_table("Headers", &hs, out);
            }
            if !e.body.trim().is_empty() {
                out.push_str(&fence(&clean_json(&e.body), if serde_json::from_str::<serde_json::Value>(&e.body).is_ok() { "json" } else { "" }));
            }
        }
    }
    for f in &n.folders {
        out.push_str(&format!("{} {}\n\n", "#".repeat((depth + 1).min(6)), f.name));
        md_node(f, depth + 1, out);
    }
}

// ---------------------------------------------------------------- HTML

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const CSS: &str = "*{box-sizing:border-box}body{margin:0;font:15px/1.55 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;color:#1f2328;background:#fff;display:flex}\
nav{position:sticky;top:0;align-self:flex-start;width:300px;height:100vh;overflow:auto;padding:20px;border-right:1px solid #d8dee4;background:#f6f8fa;flex:none}\
nav h2{margin:0 0 12px;font-size:16px}nav ul{list-style:none;margin:0;padding-left:14px}nav>ul{padding-left:0}nav a{display:flex;gap:6px;padding:2px 0;color:inherit;text-decoration:none;font-size:13px}nav a:hover{color:#0969da}\
nav .f{font-weight:600;margin-top:8px;font-size:13px}main{flex:1;min-width:0;max-width:960px;padding:32px 40px}h1{margin-top:0}h2.folder{margin-top:40px;border-bottom:1px solid #d8dee4;padding-bottom:6px}\
section.req{margin:28px 0;padding:20px;border:1px solid #d8dee4;border-radius:10px}section.req h3{margin:0 0 8px;font-size:18px}\
.m{display:inline-block;min-width:52px;text-align:center;padding:1px 6px;border-radius:5px;font:600 11px ui-monospace,Menlo,monospace;color:#fff;background:#6e7781}\
.GET{background:#2da44e}.POST{background:#bf8700}.PUT{background:#0969da}.PATCH{background:#8250df}.DELETE{background:#cf222e}.WS,.SSE,.gRPC{background:#1b7c83}\
code,pre{font:13px ui-monospace,Menlo,monospace}.url{display:block;padding:6px 10px;background:#f6f8fa;border-radius:6px;word-break:break-all}pre{padding:10px 12px;background:#f6f8fa;border-radius:6px;overflow:auto;margin:6px 0 14px}\
table{border-collapse:collapse;width:100%;margin:6px 0 14px;font-size:13px}th,td{text-align:left;padding:4px 8px;border-bottom:1px solid #d8dee4;vertical-align:top}th{color:#656d76;font-weight:600}\
h4{margin:16px 0 4px;font-size:13px;color:#656d76;text-transform:uppercase;letter-spacing:.04em}.ex{margin-top:10px;padding-left:12px;border-left:3px solid #d8dee4}.st{font-weight:600}\
@media(prefers-color-scheme:dark){body{background:#0d1117;color:#e6edf3}nav{background:#161b22;border-color:#30363d}section.req,th,td,h2.folder,.ex{border-color:#30363d}.url,pre{background:#161b22}th,h4{color:#8b949e}nav a:hover{color:#58a6ff}}\
@media(max-width:800px){body{display:block}nav{position:static;width:auto;height:auto}main{padding:20px}}\
@media print{nav{display:none}body{display:block}section.req{break-inside:avoid}}";

pub fn html(root: &Node) -> String {
    let mut toc = String::new();
    let mut body = String::new();
    let mut n = 0;
    html_node(root, 2, &mut n, &mut toc, &mut body);
    format!("<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{t}</title><style>{CSS}</style></head><body>\n<nav><h2>{t}</h2><ul>{toc}</ul></nav>\n<main><h1>{t}</h1>\n{body}</main></body></html>\n", t = esc(&root.name))
}

fn html_table(title: &str, rows: &[(String, String, String)], out: &mut String) {
    out.push_str(&format!("<h4>{title}</h4><table><tr><th>Name</th><th>Value</th><th>Description</th></tr>"));
    for (k, v, d) in rows {
        out.push_str(&format!("<tr><td><code>{}</code></td><td><code>{}</code></td><td>{}</td></tr>", esc(k), esc(v), esc(d)));
    }
    out.push_str("</table>");
}

fn html_node(node: &Node, depth: usize, n: &mut usize, toc: &mut String, out: &mut String) {
    for r in &node.requests {
        *n += 1;
        let m = method_of(r);
        toc.push_str(&format!("<li><a href=\"#r{n}\"><span class=\"m {m}\">{m}</span><span>{}</span></a></li>", esc(&r.name)));
        out.push_str(&format!("<section class=\"req\" id=\"r{n}\"><h3><span class=\"m {m}\">{m}</span> {}</h3><code class=\"url\">{}</code>", esc(&r.name), esc(&address(r))));
        if !r.docs.trim().is_empty() {
            // The notes as written (Markdown isn't rendered): paragraphs apart.
            for p in r.docs.trim().split("\n\n") {
                out.push_str(&format!("<p style=\"white-space:pre-wrap\">{}</p>", esc(p.trim())));
            }
        }
        for (title, rows) in tables(r) {
            html_table(title, &rows, out);
        }
        if !matches!(r.auth, Auth::Inherit) {
            out.push_str(&format!("<h4>Auth</h4><p>{}</p>", esc(&auth_note(&r.auth))));
        }
        if let Some((kind, text, _)) = body_of(r) {
            out.push_str(&format!("<h4>Body ({kind})</h4><pre>{}</pre>", esc(&text)));
        }
        for e in &r.examples {
            out.push_str(&format!("<div class=\"ex\"><h4>Example{}</h4><p class=\"st\">{} {}</p>", if e.name.is_empty() { String::new() } else { format!(": {}", esc(&e.name)) }, e.status, esc(&e.reason)));
            let hs = example_headers(&e.headers);
            if !hs.is_empty() {
                html_table("Headers", &hs, out);
            }
            if !e.body.trim().is_empty() {
                out.push_str(&format!("<pre>{}</pre>", esc(&clean_json(&e.body))));
            }
            out.push_str("</div>");
        }
        out.push_str("</section>\n");
    }
    for f in &node.folders {
        *n += 1;
        toc.push_str(&format!("<li class=\"f\"><a href=\"#r{n}\">{}</a><ul>", esc(&f.name)));
        out.push_str(&format!("<h2 class=\"folder\" id=\"r{n}\">{}</h2>\n", esc(&f.name)));
        html_node(f, depth + 1, n, toc, out);
        toc.push_str("</ul></li>");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Example;

    fn node() -> Node {
        let r = Request {
            name: "Get <user>".into(),
            method: "GET".into(),
            url: "{{baseUrl}}/users/:id?api_key=abc123&page=2".into(),
            docs: "Returns one user.\n\nNeeds a token.".into(),
            headers: vec![Row::new("Authorization", "Bearer s3cr3t-value"), Row::new("X-Trace", "{{trace}}"), Row::new("Accept", "application/json")],
            auth: Auth::Bearer { token: "literal-token-xyz".into(), prefix: "Bearer".into() },
            body: Body::Json { text: "{\"name\":\"ann\",\"password\":\"hunter2\",\"note\":\"{{note}}\"}".into() },
            examples: vec![Example { name: "found".into(), status: 200, reason: "OK".into(), headers: vec![("Set-Cookie".into(), "sid=zzz".into()), ("Content-Type".into(), "application/json".into())], body: "{\"id\":1,\"access_token\":\"tok123\"}".into() }],
            ..Default::default()
        };
        Node { name: "Shop".into(), requests: Vec::new(), folders: vec![Node { name: "Users".into(), requests: vec![r], folders: Vec::new() }] }
    }

    #[test]
    fn markdown_has_everything_and_no_secret() {
        let md = markdown(&node());
        for want in ["# Shop", "## Users", "GET Get <user>", "`GET {{baseUrl}}/users/:id?api_key=hidden&page=2`", "Returns one user.", "| `Accept` | `application/json` |", "| `X-Trace` | `{{trace}}` |", "**Auth:** Bearer (token hidden)", "**Body (JSON)**", "\"note\": \"{{note}}\"", "200 OK (found)", "\"id\": 1"] {
            assert!(md.contains(want), "missing {want:?} in\n{md}");
        }
        for secret in ["abc123", "s3cr3t-value", "literal-token-xyz", "hunter2", "tok123", "sid=zzz"] {
            assert!(!md.contains(secret), "{secret} leaked:\n{md}");
        }
    }

    #[test]
    fn html_is_one_page_with_a_table_of_contents_and_escapes() {
        let h = html(&node());
        assert!(h.starts_with("<!doctype html>") && h.contains("<style>") && !h.contains("<link") && !h.contains("<script"));
        assert!(h.contains("<nav>") && h.contains("href=\"#r2\"") && h.contains("id=\"r2\""), "{h}");
        assert!(h.contains("Get &lt;user&gt;") && !h.contains("Get <user>"));
        for secret in ["abc123", "s3cr3t-value", "literal-token-xyz", "hunter2", "tok123", "sid=zzz"] {
            assert!(!h.contains(secret), "{secret} leaked");
        }
    }
}
