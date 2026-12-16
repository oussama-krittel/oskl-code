//! Bruno's "bru lang": the plain-text `.bru` files a Bruno collection is made of, read and
//! written the way Bruno does (https://docs.usebruno.com/bru-lang/overview), so Bruno opens
//! what this writes and this opens what Bruno wrote.
//!
//! A file is blocks: `name { key: value … }` (a dictionary, `~` before a key marks it off,
//! `@description('…')` above it is its note), `name { raw text, indented two spaces }` (bodies,
//! scripts, tests, docs) and `name [ item … ]` (lists). A multi-line value is `'''` lines `'''`
//! with four spaces of indent. A block ends at the first line that is just `}`.
//!
//! What the app has and Bruno has no place for (TLS and proxy settings, the order requests are
//! sent in, checks Bruno's `assert` can't say…) goes in the request's `settings` block (a
//! folder's `meta`) as `oskl.*` keys, which Bruno reads past. Blocks this doesn't understand
//! (examples, gRPC, NTLM…) are kept as they were and written back.

use super::{Auth, Body, Folder, Kind, OAuth2, Request, Row, SetVar, Settings, Test};
use std::collections::HashMap;

// ---------------------------------------------------------------- reading blocks

/// One block of a file: its name, its text between the braces, and all of it as written.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub name: String,
    pub body: String,
    pub raw: String,
}

/// The blocks of a file, in order. Anything between them that isn't a block is skipped.
pub fn blocks(text: &str) -> Vec<Block> {
    let text = text.replace("\r\n", "\n");
    let t = text.as_str();
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        let rest = &t[i..];
        i += rest.len() - rest.trim_start().len();
        if i >= t.len() {
            break;
        }
        let start = i;
        let rest = &t[i..];
        let name_end = rest.find(|c: char| c.is_whitespace() || c == '{' || c == '[').unwrap_or(rest.len());
        let name = &rest[..name_end];
        let after = rest[name_end..].trim_start_matches([' ', '\t']);
        let open = rest.len() - after.len();
        let (close, skip) = match after.chars().next() {
            Some('{') => ("\n}", 1),
            Some('[') => ("\n]", 1),
            // A `key: value` line between blocks (an environment's `color:`): not ours.
            _ => {
                i += rest.find('\n').map_or(rest.len(), |n| n + 1);
                continue;
            }
        };
        let from = i + open + skip;
        // `name {}`: nothing in it.
        let inner = &t[from..];
        let (body, end) = if inner.trim_start_matches([' ', '\t']).starts_with(&close[1..]) {
            ("", from + inner.len() - inner.trim_start_matches([' ', '\t']).len() + 1)
        } else {
            match inner.find(close) {
                Some(n) => (&inner[..n], from + n + close.len()),
                None => (inner, t.len()),
            }
        };
        out.push(Block { name: name.to_string(), body: body.to_string(), raw: t[start..end].to_string() });
        i = end;
    }
    out
}

/// A key and its value from a dictionary block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pair {
    pub key: String,
    pub value: String,
    pub on: bool,
    pub desc: Option<String>,
    /// A list value (`tags: [ … ]`).
    pub list: Option<Vec<String>>,
}

struct Cur<'a> {
    s: &'a str,
    p: usize,
}

impl<'a> Cur<'a> {
    fn peek(&self) -> Option<char> {
        self.s[self.p..].chars().next()
    }
    fn starts(&self, x: &str) -> bool {
        self.s[self.p..].starts_with(x)
    }
    fn rest(&self) -> &'a str {
        &self.s[self.p..]
    }
    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.p += self.peek().map_or(0, char::len_utf8);
        }
    }
    fn skip_blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.p += 1;
        }
    }
    fn skip_line(&mut self) {
        self.p = self.s[self.p..].find('\n').map_or(self.s.len(), |n| self.p + n + 1);
    }
    /// Up to (not including) the first char `stop` says, and past it.
    fn take_until(&mut self, stop: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let n = rest.find(|c| stop(c)).unwrap_or(rest.len());
        self.p += n;
        &rest[..n]
    }
}

/// Text between `'''` marks as the value it stands for: four spaces of indent off each line.
fn multiline(content: &str) -> String {
    content.split('\n').map(|l| l.chars().skip(4).collect::<String>()).collect::<Vec<_>>().join("\n").trim().to_string()
}

fn unescape_double(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

/// A description from inside `'''`: the common indent off, and the escaped `'''` back.
fn description_block(content: &str) -> String {
    let mut lines: Vec<&str> = content.split('\n').collect();
    if lines.first().is_some_and(|l| l.is_empty()) {
        lines.remove(0);
    }
    if lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let min = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let text = lines.iter().map(|l| if l.trim().is_empty() { "" } else { &l[min.min(l.len())..] }).collect::<Vec<_>>().join("\n");
    text.replace("\\'\\'\\'", "'''").replace("\\\\'", "\\'")
}

/// The `@name(arg)` at the cursor; None (cursor unmoved) when it's a key that starts with `@`.
fn annotation(c: &mut Cur) -> Option<(String, Option<String>)> {
    let save = c.p;
    c.p += 1;
    let name = c.take_until(|ch| matches!(ch, '(' | ' ' | '\t' | '\r' | '\n' | ':')).to_string();
    let mut arg = None;
    if c.peek() == Some('(') {
        c.p += 1;
        let v = if c.starts("'''") {
            c.p += 3;
            let end = c.rest().find("'''").unwrap_or(c.rest().len());
            let v = description_block(&c.rest()[..end]);
            c.p += end + 3.min(c.rest().len() - end);
            v
        } else if c.peek() == Some('\'') {
            c.p += 1;
            let v = c.take_until(|ch| ch == '\'').to_string();
            c.p += 1;
            v
        } else if c.peek() == Some('"') {
            c.p += 1;
            let start = c.p;
            while let Some(ch) = c.peek() {
                if ch == '\\' {
                    c.p += 1 + c.s[c.p + 1..].chars().next().map_or(0, char::len_utf8);
                } else if ch == '"' {
                    break;
                } else {
                    c.p += ch.len_utf8();
                }
            }
            let v = unescape_double(&c.s[start..c.p]);
            c.p += 1;
            v
        } else {
            c.take_until(|ch| ch == ')').to_string()
        };
        if c.peek() == Some(')') {
            c.p += 1;
        }
        arg = Some(v);
    }
    c.skip_blanks();
    if c.peek() == Some(':') {
        c.p = save;
        return None;
    }
    c.skip_line();
    Some((name, arg))
}

/// The pairs of a dictionary block's text.
pub fn pairs(body: &str) -> Vec<Pair> {
    let mut c = Cur { s: body, p: 0 };
    let mut out = Vec::new();
    let mut desc: Option<String> = None;
    loop {
        c.skip_ws();
        if c.p >= body.len() {
            break;
        }
        if c.peek() == Some('@')
            && let Some((name, arg)) = annotation(&mut c)
        {
            if name == "description" {
                desc = Some(arg.unwrap_or_default());
            }
            continue;
        }
        let mut on = true;
        if c.peek() == Some('~') {
            on = false;
            c.p += 1;
        }
        let key = if c.peek() == Some('"') {
            c.p += 1;
            let start = c.p;
            while let Some(ch) = c.peek() {
                if ch == '\\' && c.s[c.p + 1..].starts_with('"') {
                    c.p += 2;
                } else if ch == '"' || ch == '\n' {
                    break;
                } else {
                    c.p += ch.len_utf8();
                }
            }
            let k = c.s[start..c.p].replace("\\\"", "\"");
            if c.peek() == Some('"') {
                c.p += 1;
            }
            k
        } else {
            c.take_until(|ch| ch == ':' || ch.is_whitespace()).to_string()
        };
        c.skip_blanks();
        if c.peek() != Some(':') {
            c.skip_line();
            desc = None;
            continue;
        }
        c.p += 1;
        c.skip_blanks();
        let mut pair = Pair { key, on, desc: desc.take(), ..Default::default() };
        if c.starts("'''") {
            c.p += 3;
            let end = c.rest().find("'''").unwrap_or(c.rest().len());
            pair.value = multiline(&c.rest()[..end]);
            c.p += end + 3.min(c.rest().len() - end);
            // `@contentType(…)` after the closing marks.
            let tail = c.take_until(|ch| ch == '\n').trim();
            if !tail.is_empty() {
                pair.value = format!("{} {tail}", pair.value);
            }
        } else if c.peek() == Some('[') && c.rest()[1..].split('\n').next().is_some_and(|l| l.trim().is_empty()) {
            c.skip_line();
            let mut items = Vec::new();
            loop {
                let line = c.take_until(|ch| ch == '\n').trim();
                c.p += 1.min(c.rest().len());
                if line == "]" || c.p >= body.len() {
                    break;
                }
                if !line.is_empty() {
                    items.push(line.trim_end_matches(',').trim().to_string());
                }
            }
            pair.list = Some(items);
        } else {
            pair.value = c.take_until(|ch| ch == '\n').trim().to_string();
        }
        out.push(pair);
    }
    out
}

/// A text block's text: the blank lines after the brace dropped, two spaces of indent off.
pub fn text(body: &str) -> String {
    body.trim_start_matches('\n').split('\n').map(|l| l.strip_prefix("  ").unwrap_or(l)).collect::<Vec<_>>().join("\n")
}

fn rows(b: &Block) -> Vec<Row> {
    pairs(&b.body).into_iter().map(|p| Row { on: p.on, key: p.key, value: p.value, desc: p.desc.unwrap_or_default(), flag: false }).collect()
}

fn map(b: &Block) -> HashMap<String, String> {
    pairs(&b.body).into_iter().filter(|p| p.on).map(|p| (p.key, p.value)).collect()
}

// ---------------------------------------------------------------- writing blocks

fn indent(s: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    s.split('\n').map(|l| format!("{pad}{l}")).collect::<Vec<_>>().join("\n")
}

fn key_str(k: &str) -> String {
    if k.contains([':', '"', '{', '}', ' ']) { format!("\"{}\"", k.replace('"', "\\\"")) } else { k.to_string() }
}

fn val_str(v: &str) -> String {
    let v = v.replace('\r', "");
    if v.contains('\n') { format!("'''\n{}\n'''", indent(&v, 2)) } else { v }
}

fn annotation_line(desc: &str) -> String {
    if desc.is_empty() {
        return String::new();
    }
    if desc.contains('\n') {
        let esc = desc.replace("\\'", "\\\\'").replace("'''", "\\'\\'\\'");
        return format!("@description('''\n{}\n''')\n", indent(&esc, 2));
    }
    if desc.contains('\'') {
        return format!("@description(\"{}\")\n", desc.replace('\\', "\\\\").replace('"', "\\\""));
    }
    format!("@description('{desc}')\n")
}

/// A row as a line (or lines) of a dictionary: `@description`, `~`, the key, its value.
fn row_line(r: &Row, quote: bool) -> String {
    let key = if quote { key_str(&r.key) } else { r.key.clone() };
    format!("{}{}{key}: {}", annotation_line(&r.desc), if r.on { "" } else { "~" }, val_str(&r.value))
}

fn dict(name: &str, lines: &[String]) -> Option<String> {
    (!lines.is_empty()).then(|| format!("{name} {{\n{}\n}}", indent(&lines.join("\n"), 2)))
}

fn rows_block(name: &str, rows: &[Row], quote: bool) -> Option<String> {
    dict(name, &rows.iter().map(|r| row_line(r, quote)).collect::<Vec<_>>())
}

fn text_block(name: &str, text: &str) -> Option<String> {
    (!text.is_empty()).then(|| format!("{name} {{\n{}\n}}", indent(&text.replace('\r', ""), 2)))
}

fn kv(k: &str, v: &str) -> String {
    format!("{k}: {v}")
}

fn join(blocks: Vec<String>) -> String {
    if blocks.is_empty() { String::new() } else { format!("{}\n", blocks.join("\n\n")) }
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.parse::<f64>().is_ok() && !s.starts_with('+') && s.trim() == s
}

// ---------------------------------------------------------------- auth

const METHODS: [&str; 9] = ["get", "post", "put", "patch", "delete", "head", "options", "trace", "connect"];

pub fn auth_mode(a: &Auth) -> &'static str {
    match a {
        Auth::Inherit => "inherit",
        Auth::None => "none",
        Auth::Basic { .. } => "basic",
        Auth::Bearer { .. } => "bearer",
        Auth::Apikey { .. } => "apikey",
        Auth::Digest { .. } => "digest",
        Auth::Oauth2(_) => "oauth2",
        Auth::Aws { .. } => "awsv4",
    }
}

/// The auth's block, and the `oskl.*` keys for what Bruno's has no place for.
fn auth_block(a: &Auth) -> (Option<String>, Vec<(String, String)>) {
    let mut extra = Vec::new();
    let block = match a {
        Auth::Inherit | Auth::None => None,
        Auth::Basic { user, pass } => dict("auth:basic", &[kv("username", user), kv("password", pass)]),
        Auth::Digest { user, pass } => dict("auth:digest", &[kv("username", user), kv("password", pass)]),
        Auth::Bearer { token, prefix } => {
            if !prefix.is_empty() && prefix != "Bearer" {
                extra.push(("oskl.bearerPrefix".into(), prefix.clone()));
            }
            dict("auth:bearer", &[kv("token", token)])
        }
        Auth::Apikey { key, value, query } => dict("auth:apikey", &[kv("key", key), kv("value", value), kv("placement", if *query { "queryparams" } else { "header" })]),
        Auth::Aws { access_key, secret_key, session_token, region, service } => dict(
            "auth:awsv4",
            &[kv("accessKeyId", access_key), kv("secretAccessKey", secret_key), kv("sessionToken", session_token), kv("service", service), kv("region", region), kv("profileName", "")],
        ),
        Auth::Oauth2(o) => {
            if !o.audience.is_empty() {
                extra.push(("oskl.audience".into(), o.audience.clone()));
            }
            let grant = if o.grant.is_empty() { "client_credentials" } else { o.grant.as_str() };
            let mut l = vec![kv("grant_type", grant)];
            match grant {
                "password" => l.extend([kv("access_token_url", &o.token_url), kv("refresh_token_url", ""), kv("username", &o.username), kv("password", &o.password), kv("client_id", &o.client_id), kv("client_secret", &o.client_secret), kv("scope", &o.scope)]),
                "authorization_code" => l.extend([
                    kv("callback_url", &o.redirect_uri),
                    kv("authorization_url", &o.auth_url),
                    kv("access_token_url", &o.token_url),
                    kv("refresh_token_url", ""),
                    kv("client_id", &o.client_id),
                    kv("client_secret", &o.client_secret),
                    kv("scope", &o.scope),
                    kv("state", ""),
                    kv("pkce", &o.pkce.to_string()),
                ]),
                _ => l.extend([kv("access_token_url", &o.token_url), kv("refresh_token_url", ""), kv("client_id", &o.client_id), kv("client_secret", &o.client_secret), kv("scope", &o.scope)]),
            }
            l.extend([
                kv("credentials_placement", if o.basic_client_auth { "basic_auth_header" } else { "body" }),
                kv("credentials_id", "credentials"),
                kv("token_source", "access_token"),
                kv("token_placement", "header"),
                kv("token_header_prefix", if o.prefix.is_empty() { "Bearer" } else { &o.prefix }),
                kv("auto_fetch_token", "true"),
                kv("auto_refresh_token", "false"),
            ]);
            dict("auth:oauth2", &l)
        }
    };
    (block, extra)
}

/// The auth a mode names, from its block (None: a mode the app can't edit).
fn parse_auth(mode: &str, blocks: &[Block], extra: &HashMap<String, String>) -> Option<Auth> {
    let find = |n: &str| blocks.iter().find(|b| b.name == n).map(map).unwrap_or_default();
    let g = |m: &HashMap<String, String>, k: &str| m.get(k).cloned().unwrap_or_default();
    Some(match mode {
        "inherit" => Auth::Inherit,
        "none" | "" => Auth::None,
        "basic" => {
            let m = find("auth:basic");
            Auth::Basic { user: g(&m, "username"), pass: g(&m, "password") }
        }
        "digest" => {
            let m = find("auth:digest");
            Auth::Digest { user: g(&m, "username"), pass: g(&m, "password") }
        }
        "bearer" => {
            let m = find("auth:bearer");
            Auth::Bearer { token: g(&m, "token"), prefix: extra.get("oskl.bearerPrefix").cloned().unwrap_or_else(|| "Bearer".into()) }
        }
        "apikey" => {
            let m = find("auth:apikey");
            Auth::Apikey { key: g(&m, "key"), value: g(&m, "value"), query: g(&m, "placement") == "queryparams" }
        }
        "awsv4" => {
            let m = find("auth:awsv4");
            Auth::Aws { access_key: g(&m, "accessKeyId"), secret_key: g(&m, "secretAccessKey"), session_token: g(&m, "sessionToken"), region: g(&m, "region"), service: g(&m, "service") }
        }
        "oauth2" => {
            let m = find("auth:oauth2");
            let prefix = g(&m, "token_header_prefix");
            Auth::Oauth2(OAuth2 {
                grant: g(&m, "grant_type"),
                auth_url: g(&m, "authorization_url"),
                token_url: g(&m, "access_token_url"),
                client_id: g(&m, "client_id"),
                client_secret: g(&m, "client_secret"),
                scope: g(&m, "scope"),
                audience: extra.get("oskl.audience").cloned().unwrap_or_default(),
                username: g(&m, "username"),
                password: g(&m, "password"),
                redirect_uri: g(&m, "callback_url"),
                pkce: g(&m, "pkce") == "true",
                basic_client_auth: g(&m, "credentials_placement") == "basic_auth_header",
                prefix: if prefix.is_empty() { "Bearer".into() } else { prefix },
            })
        }
        _ => return None,
    })
}

// ---------------------------------------------------------------- checks and variables

fn quoted(v: &str) -> String {
    if matches!(v, "true" | "false" | "null") || is_number(v) { v.to_string() } else { format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"")) }
}

fn unquoted(v: &str) -> String {
    let v = v.trim();
    match v.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => v.to_string(),
    }
}

/// A check as one line of Bruno's `assert` block: `res.status: eq 200`.
fn to_assert(t: &Test) -> Option<(String, String)> {
    let path = t.path.trim();
    let key = match t.what.as_str() {
        "status" => "res.status".to_string(),
        "time" => "res.responseTime".to_string(),
        "content-type" => "res.headers.content-type".to_string(),
        "header" if !path.is_empty() => format!("res.headers.{path}"),
        "body" => "res.body".to_string(),
        "json" => match path {
            "" | "$" => "res.body".to_string(),
            p if p.starts_with("$.") => format!("res.body.{}", &p[2..]),
            p if p.starts_with("$[") => format!("res.body{}", &p[1..]),
            _ => return None,
        },
        _ => return None,
    };
    let v = &t.value;
    let rhs = match t.op.as_str() {
        "equal" => format!("eq {}", quoted(v)),
        "not-equal" => format!("neq {}", quoted(v)),
        "contains" => format!("contains {}", quoted(v)),
        "not-contains" => format!("notContains {}", quoted(v)),
        "<" => format!("lt {}", quoted(v)),
        "<=" => format!("lte {}", quoted(v)),
        ">" => format!("gt {}", quoted(v)),
        ">=" => format!("gte {}", quoted(v)),
        "count" => format!("length {}", quoted(v)),
        "matches" => format!("matches {}", quoted(v)),
        "exists" => "isDefined".to_string(),
        "not-exists" => "isUndefined".to_string(),
        "type" => match v.as_str() {
            "number" => "isNumber".into(),
            "string" => "isString".into(),
            "boolean" => "isBoolean".into(),
            "array" => "isArray".into(),
            "null" => "isNull".into(),
            _ => return None,
        },
        _ => return None,
    };
    Some((key, rhs))
}

fn from_assert(key: &str, rhs: &str, on: bool) -> Option<Test> {
    let (what, path) = if key == "res.status" {
        ("status", String::new())
    } else if key == "res.responseTime" {
        ("time", String::new())
    } else if key == "res.headers.content-type" {
        ("content-type", String::new())
    } else if let Some(h) = key.strip_prefix("res.headers.") {
        ("header", h.to_string())
    } else if key == "res.body" {
        ("body", String::new())
    } else if let Some(p) = key.strip_prefix("res.body.") {
        ("json", format!("$.{p}"))
    } else if key.starts_with("res.body[") {
        ("json", format!("${}", &key["res.body".len()..]))
    } else {
        return None;
    };
    let (op, arg) = rhs.split_once(' ').map_or((rhs, ""), |(a, b)| (a, b));
    let (op, value) = match op {
        "eq" => ("equal", unquoted(arg)),
        "neq" => ("not-equal", unquoted(arg)),
        "contains" => ("contains", unquoted(arg)),
        "notContains" => ("not-contains", unquoted(arg)),
        "lt" => ("<", unquoted(arg)),
        "lte" => ("<=", unquoted(arg)),
        "gt" => (">", unquoted(arg)),
        "gte" => (">=", unquoted(arg)),
        "length" => ("count", unquoted(arg)),
        "matches" => ("matches", unquoted(arg)),
        "isDefined" => ("exists", String::new()),
        "isUndefined" => ("not-exists", String::new()),
        "isNumber" => ("type", "number".into()),
        "isString" => ("type", "string".into()),
        "isBoolean" => ("type", "boolean".into()),
        "isArray" => ("type", "array".into()),
        "isNull" => ("type", "null".into()),
        _ => return None,
    };
    Some(Test { on, what: what.into(), path, op: op.into(), value })
}

/// `vars:post-response`: a variable and where in the response it comes from.
fn to_post_var(s: &SetVar) -> Option<String> {
    if s.scope != "environment" {
        return None;
    }
    let p = s.path.trim();
    Some(match s.from.as_str() {
        "status" => "res.status".to_string(),
        "body" => "res.body".to_string(),
        "header" if !p.is_empty() => format!("res.headers.{p}"),
        "json" => match p {
            "" | "$" | "$." => "res.body".to_string(),
            p if p.starts_with("$.") => format!("res.body.{}", &p[2..]),
            p if p.starts_with("$[") => format!("res.body{}", &p[1..]),
            _ => return None,
        },
        _ => return None,
    })
}

fn from_post_var(var: &str, expr: &str, on: bool) -> Option<SetVar> {
    let e = expr.trim().trim_start_matches('$');
    let (from, path) = if e == "res.status" {
        ("status", String::new())
    } else if e == "res.body" {
        ("json", "$.".to_string())
    } else if let Some(h) = e.strip_prefix("res.headers.") {
        ("header", h.to_string())
    } else if let Some(p) = e.strip_prefix("res.body.") {
        ("json", format!("$.{p}"))
    } else if e.starts_with("res.body[") {
        ("json", format!("${}", &e["res.body".len()..]))
    } else {
        return None;
    };
    Some(SetVar { on, var: var.to_string(), from: from.into(), path, scope: "environment".into() })
}

// ---------------------------------------------------------------- requests

/// What a request file says about itself without its details (for the tree).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Peek {
    pub name: String,
    pub method: String,
    pub seq: u32,
}

pub fn peek(text: &str, fallback_name: &str) -> Peek {
    let mut p = Peek { name: fallback_name.to_string(), method: "GET".into(), seq: 1 };
    let mut ws = false;
    let mut sse = false;
    let mut grpc = false;
    for b in blocks(text) {
        match b.name.as_str() {
            "meta" => {
                for kv in pairs(&b.body) {
                    match kv.key.as_str() {
                        "name" if !kv.value.is_empty() => p.name = kv.value,
                        "seq" => p.seq = kv.value.parse().unwrap_or(1),
                        "type" if kv.value == "ws" => ws = true,
                        "type" if kv.value == "grpc" => grpc = true,
                        _ => {}
                    }
                }
            }
            "ws" => ws = true,
            "grpc" => grpc = true,
            "settings" => sse = pairs(&b.body).iter().any(|k| k.key == "oskl.kind" && k.value == "sse"),
            n if METHODS.contains(&n) => p.method = n.to_uppercase(),
            "http" => {
                if let Some(m) = pairs(&b.body).into_iter().find(|k| k.key == "method") {
                    p.method = m.value.to_uppercase();
                }
            }
            _ => {}
        }
    }
    if grpc {
        p.method = "gRPC".into();
    } else if ws {
        p.method = "WS".into();
    } else if sse {
        p.method = "SSE".into();
    }
    p
}

fn bool_of(s: &str) -> bool {
    s == "true"
}

/// A request from a `.bru` file. `fallback_name` (the file's name) stands in for a missing one.
pub fn parse_request(text: &str, fallback_name: &str) -> Request {
    let bl = blocks(text);
    let mut r = Request { name: fallback_name.to_string(), ..Default::default() };
    let mut http: HashMap<String, String> = HashMap::new();
    let mut settings: HashMap<String, String> = HashMap::new();
    let mut form_text = HashMap::<&str, String>::new();
    let mut asserts: Vec<Test> = Vec::new();
    let mut have_query = false;
    r.bru.seq = 1;
    for b in &bl {
        let n = b.name.as_str();
        match n {
            "meta" => {
                for p in pairs(&b.body) {
                    match p.key.as_str() {
                        "name" if !p.value.is_empty() => r.name = p.value,
                        "seq" => r.bru.seq = p.value.parse().unwrap_or(1),
                        "tags" => r.bru.tags = p.list.unwrap_or_default(),
                        _ => {}
                    }
                }
            }
            "ws" => {
                r.kind = Kind::Websocket;
                http = map(b);
            }
            "grpc" => {
                r.kind = Kind::Grpc;
                http = map(b);
                r.grpc.method = http.get("method").cloned().unwrap_or_default();
                r.grpc.proto = http.get("protoPath").cloned().unwrap_or_default();
                r.grpc.method_type = http.get("methodType").cloned().unwrap_or_default();
            }
            "http" => {
                http = map(b);
                r.method = http.get("method").map(|m| m.to_uppercase()).unwrap_or_else(|| "GET".into());
            }
            n if METHODS.contains(&n) => {
                r.method = n.to_uppercase();
                http = map(b);
            }
            "params:query" | "query" => {
                have_query = true;
                r.params = rows(b);
            }
            "params:path" => r.path_params = rows(b),
            "headers" => r.headers = rows(b),
            "body:json" | "body" => {
                form_text.insert("json", text_of(b));
            }
            "body:text" => {
                form_text.insert("text", text_of(b));
            }
            "body:xml" => {
                form_text.insert("xml", text_of(b));
            }
            "body:sparql" => {
                form_text.insert("sparql", text_of(b));
            }
            "body:graphql" => {
                form_text.insert("graphql", text_of(b));
            }
            "body:graphql:vars" => {
                form_text.insert("graphql:vars", text_of(b));
            }
            "body:form-urlencoded" => {
                form_text.insert("form", b.body.clone());
            }
            "body:multipart-form" => {
                form_text.insert("multipart", b.body.clone());
            }
            "body:file" => {
                form_text.insert("file", b.body.clone());
            }
            "body:ws" => {
                let m = map(b);
                form_text.insert("ws", m.get("content").cloned().unwrap_or_default());
            }
            // The first message is the one edited; more (streaming) are written back as they were.
            "body:grpc" if !form_text.contains_key("grpc") => {
                form_text.insert("grpc", map(b).get("content").cloned().unwrap_or_default());
            }
            "vars:pre-request" => r.bru.pre_vars = rows(b),
            "vars:post-response" => {
                for p in pairs(&b.body) {
                    match from_post_var(&p.key, &p.value, p.on) {
                        Some(s) => r.set_vars.push(s),
                        None => r.bru.post_vars.push(Row { on: p.on, key: p.key, value: p.value, desc: p.desc.unwrap_or_default(), flag: false }),
                    }
                }
            }
            "assert" => {
                // Checks the app has no form for (`$res.body.x: isJson`…) are written back as they were.
                let mut other = Vec::new();
                for p in pairs(&b.body) {
                    match from_assert(&p.key, &p.value, p.on) {
                        Some(t) => asserts.push(t),
                        None => other.push(format!("{}{}: {}", if p.on { "" } else { "~" }, p.key, p.value)),
                    }
                }
                if !other.is_empty() {
                    r.bru.raw.push(("assert".into(), format!("assert {{\n{}\n}}", indent(&other.join("\n"), 2))));
                }
            }
            "script:pre-request" => r.pre_script = text_of(b),
            "script:post-response" => r.post_script = text_of(b),
            "docs" => r.docs = text_of(b),
            "settings" => settings = pairs(&b.body).into_iter().map(|p| (p.key, p.value)).collect(),
            n if n == "auth" || n.starts_with("auth:") => {}
            n => r.bru.raw.push((n.to_string(), b.raw.clone())),
        }
    }
    // Unsupported auth modes keep their block.
    let mode = http.get("auth").cloned().unwrap_or_default();
    match parse_auth(&mode, &bl, &settings) {
        Some(a) => r.auth = a,
        None => {
            r.auth = Auth::None;
            r.bru.auth_mode = mode.clone();
            r.bru.raw.extend(bl.iter().filter(|b| b.name == format!("auth:{mode}")).map(|b| (b.name.clone(), b.raw.clone())));
        }
    }
    r.url = http.get("url").cloned().unwrap_or_default();
    if matches!(r.kind, Kind::Websocket) {
        r.method = "GET".into();
        r.body = Body::Text { text: form_text.remove("ws").unwrap_or_default() };
    } else if matches!(r.kind, Kind::Grpc) {
        r.method = "GET".into();
        r.body = Body::Json { text: form_text.remove("grpc").unwrap_or_default() };
    } else {
        let t = |k: &str, f: &HashMap<&str, String>| f.get(k).cloned().unwrap_or_default();
        let mode = http.get("body").cloned().unwrap_or_else(|| if form_text.contains_key("json") { "json".into() } else { "none".into() });
        r.body = match mode.as_str() {
            "json" => Body::Json { text: t("json", &form_text) },
            "xml" => Body::Xml { text: t("xml", &form_text) },
            "text" if settings.get("oskl.body").is_some_and(|k| k == "html") => Body::Html { text: t("text", &form_text) },
            "text" => Body::Text { text: t("text", &form_text) },
            "sparql" => Body::Text { text: t("sparql", &form_text) },
            "formUrlEncoded" => Body::Form { rows: rows(&Block { name: String::new(), body: t("form", &form_text), raw: String::new() }) },
            "multipartForm" => Body::Multipart { rows: multipart_rows(&t("multipart", &form_text)) },
            "file" => {
                let path = pairs(&t("file", &form_text)).into_iter().find(|p| p.on).map(|p| file_arg(&p.value).0).unwrap_or_default();
                Body::Binary { path }
            }
            "graphql" => Body::Graphql { query: t("graphql", &form_text), variables: t("graphql:vars", &form_text) },
            _ => Body::None,
        };
    }
    if !have_query {
        r.params = super::send::query_rows(&r.url);
    }
    // The tests: Bruno's `assert`, then what it couldn't say.
    r.tests = asserts;
    if let Some(j) = settings.get("oskl.tests") {
        r.tests.extend(serde_json::from_str::<Vec<Test>>(j).unwrap_or_default());
    }
    if let Some(j) = settings.get("oskl.setVars") {
        r.set_vars.extend(serde_json::from_str::<Vec<SetVar>>(j).unwrap_or_default());
    }
    if let Some(j) = settings.get("oskl.preRequests") {
        r.pre_requests = serde_json::from_str(j).unwrap_or_default();
    }
    if let Some(j) = settings.get("oskl.examples") {
        r.examples = serde_json::from_str(j).unwrap_or_default();
    }
    if let Some(j) = settings.get("oskl.grpcImports") {
        r.grpc.imports = serde_json::from_str(j).unwrap_or_default();
    }
    if settings.get("oskl.kind").is_some_and(|k| k == "sse") {
        r.kind = Kind::Sse;
    }
    let s = &mut r.settings;
    if let Some(v) = settings.get("encodeUrl") {
        s.encode_url = bool_of(v);
    }
    if let Some(v) = settings.get("followRedirects") {
        s.follow_redirects = bool_of(v);
    }
    if let Some(v) = settings.get("maxRedirects").and_then(|v| v.parse().ok()) {
        s.max_redirects = v;
    }
    if let Some(v) = settings.get("timeout").and_then(|v| v.parse::<u64>().ok()).filter(|v| *v > 0) {
        s.timeout_ms = v;
    }
    if let Some(v) = settings.get("oskl.http") {
        s.http = v.clone();
    }
    s.verify_tls = settings.get("oskl.verifyTls").is_none_or(|v| v != "false");
    for (k, field) in [("oskl.proxy", &mut s.proxy), ("oskl.noProxy", &mut s.no_proxy), ("oskl.clientCert", &mut s.client_cert), ("oskl.caCert", &mut s.ca_cert)] {
        if let Some(v) = settings.get(k) {
            *field = v.clone();
        }
    }
    r
}

fn text_of(b: &Block) -> String {
    text(&b.body)
}

/// `@file(path) @contentType(x)` → (path, content type).
fn file_arg(v: &str) -> (String, String) {
    let (main, ct) = match v.find(" @contentType(") {
        Some(i) => (&v[..i], v[i + " @contentType(".len()..].trim_end_matches(')').to_string()),
        None => (v, String::new()),
    };
    match main.trim().strip_prefix("@file(").and_then(|m| m.strip_suffix(')')) {
        Some(p) => (p.to_string(), ct),
        None => (main.to_string(), ct),
    }
}

fn multipart_rows(body: &str) -> Vec<Row> {
    pairs(body)
        .into_iter()
        .map(|p| {
            let file = p.value.trim_start().starts_with("@file(");
            let value = if file { file_arg(&p.value).0 } else { p.value.split(" @contentType(").next().unwrap_or("").to_string() };
            Row { on: p.on, key: p.key, value, desc: p.desc.unwrap_or_default(), flag: file }
        })
        .collect()
}

/// A request as a `.bru` file.
pub fn write_request(r: &Request) -> String {
    let mut out: Vec<String> = Vec::new();
    let graphql = matches!(r.body, Body::Graphql { .. });
    let ws = r.kind == Kind::Websocket;
    let grpc = r.kind == Kind::Grpc;
    // meta
    let mut meta = vec![kv("name", &r.name), kv("type", if grpc { "grpc" } else if ws { "ws" } else if graphql { "graphql" } else { "http" }), kv("seq", &r.bru.seq.max(1).to_string())];
    if !r.bru.tags.is_empty() {
        meta.push(format!("tags: [\n{}\n]", indent(&r.bru.tags.join("\n"), 2)));
    }
    out.extend(dict("meta", &meta));
    // the method block
    let (auth, mut extra) = auth_block(&r.auth);
    let mode = if r.auth == Auth::None && !r.bru.auth_mode.is_empty() { r.bru.auth_mode.as_str() } else { auth_mode(&r.auth) };
    let body_mode = match &r.body {
        Body::None => "none",
        Body::Json { .. } => "json",
        Body::Xml { .. } => "xml",
        Body::Text { .. } | Body::Html { .. } => "text",
        Body::Form { .. } => "formUrlEncoded",
        Body::Multipart { .. } => "multipartForm",
        Body::Binary { .. } => "file",
        Body::Graphql { .. } => "graphql",
    };
    let url = r.url.replace('\n', "");
    if grpc {
        let g = &r.grpc;
        let mut lines = vec![kv("url", &url), kv("method", &g.method), kv("body", "grpc"), kv("auth", mode)];
        if !g.method_type.is_empty() {
            lines.push(kv("methodType", &g.method_type));
        }
        if !g.proto.is_empty() {
            lines.push(kv("protoPath", &g.proto));
        }
        out.extend(dict("grpc", &lines));
    } else if ws {
        out.extend(dict("ws", &[kv("url", &url), kv("body", "ws"), kv("auth", mode)]));
    } else {
        let m = r.method.to_lowercase();
        let lines = [kv("url", &url), kv("body", body_mode), kv("auth", mode)];
        if METHODS.contains(&m.as_str()) {
            out.extend(dict(&m, &lines));
        } else {
            out.extend(dict("http", &[vec![kv("method", &r.method)], lines.to_vec()].concat()));
        }
    }
    out.extend(rows_block("params:query", &r.params, true));
    out.extend(rows_block("params:path", &r.path_params, false));
    out.extend(rows_block("headers", &r.headers, true));
    out.extend(auth);
    // the body
    match &r.body {
        Body::None => {}
        Body::Json { text } if grpc => out.extend(dict("body:grpc", &[kv("name", "message 1"), format!("content: '''\n{}\n'''", indent(&text.replace('\r', ""), 2))])),
        Body::Json { text } => out.extend(text_block("body:json", text)),
        Body::Xml { text } => out.extend(text_block("body:xml", text)),
        Body::Text { text } | Body::Html { text } => {
            if matches!(r.body, Body::Html { .. }) {
                extra.push(("oskl.body".into(), "html".into()));
            }
            if ws {
                out.extend(dict("body:ws", &[kv("name", "message 1"), format!("content: '''\n{}\n'''", indent(&text.replace('\r', ""), 2))]));
            } else {
                out.extend(text_block("body:text", text));
            }
        }
        Body::Form { rows } => out.extend(rows_block("body:form-urlencoded", rows, true)),
        Body::Multipart { rows } => {
            let lines: Vec<String> = rows.iter().map(|r| row_line(&Row { value: if r.flag { format!("@file({})", r.value) } else { r.value.clone() }, ..r.clone() }, true)).collect();
            out.extend(dict("body:multipart-form", &lines));
        }
        Body::Binary { path } => out.extend(dict("body:file", &[kv("file", &format!("@file({path})"))])),
        Body::Graphql { query, variables } => {
            out.extend(text_block("body:graphql", query));
            out.extend(text_block("body:graphql:vars", variables));
        }
    }
    out.extend(rows_block("vars:pre-request", &r.bru.pre_vars, false));
    // variables from the response, and checks
    let (mut post, mut loose_vars): (Vec<String>, Vec<&SetVar>) = (Vec::new(), Vec::new());
    for s in &r.set_vars {
        match to_post_var(s) {
            Some(expr) if from_post_var(&s.var, &expr, s.on).as_ref() == Some(s) => post.push(row_line(&Row { on: s.on, key: s.var.clone(), value: expr, ..Default::default() }, false)),
            _ => loose_vars.push(s),
        }
    }
    post.extend(r.bru.post_vars.iter().map(|v| row_line(v, false)));
    out.extend(dict("vars:post-response", &post));
    let (mut asserts, mut loose_tests): (Vec<String>, Vec<&Test>) = (Vec::new(), Vec::new());
    for t in &r.tests {
        match to_assert(t) {
            Some((k, v)) if from_assert(&k, &v, t.on).as_ref() == Some(t) => asserts.push(format!("{}{k}: {v}", if t.on { "" } else { "~" })),
            _ => loose_tests.push(t),
        }
    }
    out.extend(dict("assert", &asserts));
    out.extend(text_block("script:pre-request", &r.pre_script));
    out.extend(text_block("script:post-response", &r.post_script));
    // settings: Bruno's, then ours
    let s = &r.settings;
    let mut st = vec![kv("encodeUrl", &s.encode_url.to_string()), kv("followRedirects", &s.follow_redirects.to_string()), kv("maxRedirects", &s.max_redirects.to_string()), kv("timeout", &s.timeout_ms.to_string())];
    let d = Settings::default();
    if s.http != d.http {
        st.push(kv("oskl.http", &s.http));
    }
    if !s.verify_tls {
        st.push(kv("oskl.verifyTls", "false"));
    }
    for (k, v) in [("oskl.proxy", &s.proxy), ("oskl.noProxy", &s.no_proxy), ("oskl.clientCert", &s.client_cert), ("oskl.caCert", &s.ca_cert)] {
        if !v.is_empty() {
            st.push(kv(k, v));
        }
    }
    if r.kind == Kind::Sse {
        st.push(kv("oskl.kind", "sse"));
    }
    if !r.grpc.imports.is_empty() {
        st.push(kv("oskl.grpcImports", &serde_json::to_string(&r.grpc.imports).unwrap_or_default()));
    }
    if !r.pre_requests.is_empty() {
        st.push(kv("oskl.preRequests", &serde_json::to_string(&r.pre_requests).unwrap_or_default()));
    }
    if !r.examples.is_empty() {
        st.push(kv("oskl.examples", &serde_json::to_string(&r.examples).unwrap_or_default()));
    }
    if !loose_tests.is_empty() {
        st.push(kv("oskl.tests", &serde_json::to_string(&loose_tests).unwrap_or_default()));
    }
    if !loose_vars.is_empty() {
        st.push(kv("oskl.setVars", &serde_json::to_string(&loose_vars).unwrap_or_default()));
    }
    st.extend(extra.iter().map(|(k, v)| kv(k, v)));
    out.extend(dict("settings", &st));
    out.extend(text_block("docs", &r.docs));
    // What the app doesn't read: kept as it was (an auth block only while its mode is the one in use).
    let keep_auth = r.auth == Auth::None;
    out.extend(r.bru.raw.iter().filter(|(n, _)| keep_auth || !n.starts_with("auth:")).map(|(_, raw)| raw.clone()));
    join(out)
}

// ---------------------------------------------------------------- folders and collections

/// A `folder.bru` or `collection.bru`: its settings (name and order for a folder).
pub fn parse_folder(text: &str, root: bool) -> Folder {
    let bl = blocks(text);
    let mut f = Folder { name: String::new(), auth: if root { Auth::None } else { Auth::Inherit }, ..Default::default() };
    f.bru.seq = 0;
    let mut meta: HashMap<String, String> = HashMap::new();
    let mut mode = String::new();
    for b in &bl {
        match b.name.as_str() {
            "meta" => {
                for p in pairs(&b.body) {
                    match p.key.as_str() {
                        "name" => f.name = p.value.clone(),
                        "seq" => f.bru.seq = p.value.parse().unwrap_or(0),
                        "tags" => f.bru.tags = p.list.clone().unwrap_or_default(),
                        _ => {}
                    }
                    meta.insert(p.key, p.value);
                }
            }
            "headers" => f.headers = rows(b),
            "auth" => mode = map(b).get("mode").cloned().unwrap_or_default(),
            "vars:pre-request" => f.vars = rows(b),
            "script:pre-request" => f.pre_script = text_of(b),
            "script:post-response" => f.post_script = text_of(b),
            n if n == "auth" || n.starts_with("auth:") => {}
            n => f.bru.raw.push((n.to_string(), b.raw.clone())),
        }
    }
    if !mode.is_empty() {
        match parse_auth(&mode, &bl, &meta) {
            Some(a) => f.auth = a,
            None => {
                f.auth = Auth::None;
                f.bru.auth_mode = mode.clone();
                f.bru.raw.extend(bl.iter().filter(|b| b.name == format!("auth:{mode}")).map(|b| (b.name.clone(), b.raw.clone())));
            }
        }
    }
    if let Some(j) = meta.get("oskl.preRequests") {
        f.pre_requests = serde_json::from_str(j).unwrap_or_default();
    }
    f
}

/// A folder's (or, for the collection, `root`) settings as a file. `seq` is the folder's place.
pub fn write_folder(f: &Folder, root: bool, seq: u32) -> String {
    let mut out: Vec<String> = Vec::new();
    let (auth, extra) = auth_block(&f.auth);
    let mut meta = Vec::new();
    if !root {
        meta.push(kv("name", &f.name));
        meta.push(kv("seq", &seq.to_string()));
    }
    if !f.bru.tags.is_empty() {
        meta.push(format!("tags: [\n{}\n]", indent(&f.bru.tags.join("\n"), 2)));
    }
    if !f.pre_requests.is_empty() {
        meta.push(kv("oskl.preRequests", &serde_json::to_string(&f.pre_requests).unwrap_or_default()));
    }
    meta.extend(extra.iter().map(|(k, v)| kv(k, v)));
    out.extend(dict("meta", &meta));
    out.extend(rows_block("headers", &f.headers, true));
    let mode = match &f.auth {
        Auth::Inherit if root => "none",
        Auth::None if !f.bru.auth_mode.is_empty() => f.bru.auth_mode.as_str(),
        a => auth_mode(a),
    };
    if !(root && mode == "none") {
        out.extend(dict("auth", &[kv("mode", mode)]));
    }
    out.extend(auth);
    out.extend(rows_block("vars:pre-request", &f.vars, false));
    out.extend(text_block("script:pre-request", &f.pre_script));
    out.extend(text_block("script:post-response", &f.post_script));
    let keep_auth = f.auth == Auth::None;
    out.extend(f.bru.raw.iter().filter(|(n, _)| keep_auth || !n.starts_with("auth:")).map(|(_, raw)| raw.clone()));
    join(out)
}

// ---------------------------------------------------------------- environments

/// An environment file's variables; secret ones come with an empty value and `flag` set.
pub fn parse_env(text: &str) -> Vec<Row> {
    let mut out = Vec::new();
    let mut secrets = Vec::new();
    for b in blocks(text) {
        match b.name.as_str() {
            "vars" => out.extend(rows(&b)),
            "vars:secret" => {
                let mut c = Cur { s: &b.body, p: 0 };
                // Names separated by commas or lines, each maybe with a note above and a `~`.
                let mut desc: Option<String> = None;
                loop {
                    c.skip_ws();
                    if c.p >= b.body.len() {
                        break;
                    }
                    if c.peek() == Some('@') {
                        let save = c.p;
                        if let Some((n, a)) = annotation(&mut c) {
                            if n == "description" {
                                desc = a;
                            }
                            continue;
                        }
                        c.p = save;
                    }
                    let item = c.take_until(|ch| ch == ',' || ch == '\n').trim().to_string();
                    c.p += 1.min(c.rest().len());
                    if item.is_empty() {
                        continue;
                    }
                    let (on, key) = match item.strip_prefix('~') {
                        Some(k) => (false, k.to_string()),
                        None => (true, item),
                    };
                    secrets.push(Row { on, key, value: String::new(), desc: desc.take().unwrap_or_default(), flag: true });
                }
            }
            _ => {}
        }
    }
    out.extend(secrets);
    out
}

/// The environment as a file: its plain variables, and the secrets' names (never their values).
pub fn write_env(vars: &[Row]) -> String {
    let (secret, plain): (Vec<&Row>, Vec<&Row>) = vars.iter().partition(|v| v.flag);
    let mut out = String::new();
    if plain.is_empty() {
        out.push_str("vars {\n}\n");
    } else {
        out.push_str(&format!("vars {{\n{}\n}}\n", indent(&plain.iter().map(|r| row_line(r, false)).collect::<Vec<_>>().join("\n"), 2)));
    }
    if !secret.is_empty() {
        let names: Vec<String> = secret.iter().map(|r| format!("{}{}{}", annotation_line(&r.desc), if r.on { "" } else { "~" }, r.key)).collect();
        out.push_str(&format!("vars:secret [\n{}\n]\n", indent(&names.join(",\n"), 2)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bruno's own test fixture (packages/bruno-lang/v2/tests/fixtures/request.bru).
    const BRUNO_REQUEST: &str = r#"meta {
  name: Send Bulk SMS
  type: http
  seq: 1
  tags: [
    foo
    bar
  ]
}

get {
  url: https://api.textlocal.in/send/:id
  body: json
  auth: bearer
}

params:query {
  apiKey: secret
  numbers: 998877665
  "key with spaces": is allowed
  "colon:parameter": is allowed
  "nested escaped \"quote\"": is allowed
  "{braces}": is allowed
  ~"disabled:colon:parameter": is allowed
  ~message: hello
}

params:path {
  id: 123
}

headers {
  content-type: application/json
  Authorization: Bearer 123
  ~transaction-id: {{transactionId}}
}

auth:bearer {
  token: 123
}

body:json {
  {
    "hello": "world"
  }
}

vars:pre-request {
  departingDate: 2020-01-01
  ~returningDate: 2020-01-02
}

vars:post-response {
  token: res.body.token
  ~petId: res.body.id
}

assert {
  res.status: eq 200
  ~res.body.message: eq "success"
}

script:pre-request {
  const foo = 'bar';
}

tests {
  test("status", function () {
    expect(res.status).to.equal(200);
  });
}

settings {
  encodeUrl: true
  followRedirects: false
  maxRedirects: 0
  timeout: 60000
}

docs {
  This request needs auth token to be set in the headers.
}
"#;

    #[test]
    fn a_file_bruno_wrote_is_read() {
        let r = parse_request(BRUNO_REQUEST, "x");
        assert_eq!((r.name.as_str(), r.method.as_str(), r.url.as_str()), ("Send Bulk SMS", "GET", "https://api.textlocal.in/send/:id"));
        assert_eq!((r.bru.seq, r.bru.tags.clone()), (1, vec!["foo".to_string(), "bar".to_string()]));
        assert_eq!(r.auth, Auth::Bearer { token: "123".into(), prefix: "Bearer".into() });
        assert_eq!(r.body, Body::Json { text: "{\n  \"hello\": \"world\"\n}".into() });
        assert_eq!(r.params.len(), 8);
        assert_eq!(r.params[4].key, "nested escaped \"quote\"");
        assert!(!r.params[6].on && r.params[6].key == "disabled:colon:parameter");
        assert_eq!(r.path_params, vec![Row::new("id", "123")]);
        assert_eq!(r.headers[2], Row { on: false, ..Row::new("transaction-id", "{{transactionId}}") });
        assert_eq!(r.set_vars.iter().map(|s| (s.var.as_str(), s.path.as_str(), s.on)).collect::<Vec<_>>(), [("token", "$.token", true), ("petId", "$.id", false)]);
        assert_eq!(r.bru.pre_vars.len(), 2);
        assert_eq!(r.tests.iter().map(|t| (t.what.as_str(), t.op.as_str(), t.value.as_str(), t.on)).collect::<Vec<_>>(), [("status", "equal", "200", true), ("json", "equal", "success", false)]);
        assert_eq!(r.pre_script, "const foo = 'bar';");
        assert_eq!((r.settings.follow_redirects, r.settings.max_redirects, r.settings.timeout_ms), (false, 0, 60_000));
        assert!(r.docs.starts_with("This request needs auth"));
        assert!(r.bru.raw.iter().any(|(n, _)| n == "tests"), "the tests block is kept, not run");
    }

    /// Bruno's own fixture (bruno-lang/v2/tests/fixtures/request.bru), verbatim: its older
    /// spellings (`$res.`), a note-less `~@` variable, blocks for every body and auth kind.
    #[test]
    fn brunos_own_fixture_is_read_and_written_back() {
        let file = include_str!("bru_fixture.bru");
        let r = parse_request(file, "x");
        assert_eq!((r.method.as_str(), r.url.as_str(), r.bru.seq), ("GET", "https://api.textlocal.in/send/:id", 1));
        assert_eq!(r.auth, Auth::Bearer { token: "123".into(), prefix: "Bearer".into() });
        assert_eq!(r.headers.len(), 8);
        assert_eq!(
            r.set_vars.iter().map(|s| (s.var.as_str(), s.path.as_str(), s.on)).collect::<Vec<_>>(),
            [("token", "$.token", true), ("@orderNumber", "$.orderNumber", true), ("petId", "$.id", false), ("@transactionId", "$.transactionId", false)]
        );
        let out = write_request(&r);
        // What has no form here is still in the file, as it was.
        assert!(out.contains("assert {\n  $res.status: 200\n  ~$res.body.message: success\n}"), "{out}");
        assert!(out.contains("tests {\n  function onResponse(request, response) {\n    expect(response.status).to.equal(200);\n  }\n}"), "{out}");
        let mut again = parse_request(&out, "x");
        again.id = r.id.clone();
        assert_eq!(again, r, "{out}");
        assert_eq!(write_request(&again), out, "writing is stable");
    }

    #[test]
    fn reading_then_writing_gives_the_same_file() {
        let r = parse_request(BRUNO_REQUEST, "x");
        let back = write_request(&r);
        let mut again = parse_request(&back, "x");
        again.id = r.id.clone();
        assert_eq!(again, r, "{back}");
        // Writing is stable: the second file is the first.
        assert_eq!(write_request(&again), back);
        assert!(back.contains("  \"colon:parameter\": is allowed\n"), "{back}");
        assert!(back.contains("tests {\n  test(\"status\", function () {\n    expect(res.status).to.equal(200);\n  });\n}"), "{back}");
    }

    fn rich() -> Request {
        Request {
            name: "Create order".into(),
            method: "POST".into(),
            url: "{{base}}/orders/:id?dry=1".into(),
            params: vec![Row::new("dry", "1"), Row { on: false, desc: "only for tests".into(), ..Row::new("debug", "true") }],
            path_params: vec![Row::new("id", "7")],
            headers: vec![Row::new("Accept", "application/json"), Row { on: false, ..Row::new("X-Trace", "1") }],
            body: Body::Json { text: "{\n  \"qty\": 2,\n\n  \"note\": \"a\\nb\"\n}\n".into() },
            auth: Auth::Bearer { token: "{{token}}".into(), prefix: "Token".into() },
            tests: vec![
                Test { on: true, what: "status".into(), path: String::new(), op: "equal".into(), value: "201".into() },
                Test { on: true, what: "json".into(), path: "$.items[0].id".into(), op: "exists".into(), value: String::new() },
                Test { on: false, what: "header".into(), path: "Content-Type".into(), op: "contains".into(), value: "json".into() },
                Test { on: true, what: "time".into(), path: String::new(), op: "<".into(), value: "800".into() },
                Test { on: true, what: "schema".into(), path: String::new(), op: String::new(), value: "{\"type\":\"object\"}".into() },
                Test { on: true, what: "json".into(), path: "user.name".into(), op: "type".into(), value: "string".into() },
            ],
            set_vars: vec![
                SetVar { on: true, var: "orderId".into(), from: "json".into(), path: "$.id".into(), scope: "environment".into() },
                SetVar { on: true, var: "etag".into(), from: "header".into(), path: "ETag".into(), scope: "environment".into() },
                SetVar { on: true, var: "sid".into(), from: "cookie".into(), path: "sid".into(), scope: "global".into() },
            ],
            pre_requests: vec!["Auth/Login.bru".into()],
            pre_script: "tc.setVar('a', 1);\n\nconsole.log('x');".into(),
            post_script: "tc.test('ok', () => {});".into(),
            docs: "# Orders\n\nCreates one.".into(),
            settings: Settings { timeout_ms: 5000, follow_redirects: false, max_redirects: 3, verify_tls: false, http: "1.1".into(), proxy: "http://p:8080".into(), ca_cert: "/etc/ca.pem".into(), encode_url: false, ..Default::default() },
            ..Default::default()
        }
    }

    #[test]
    fn saved_examples_survive_a_round_trip_and_old_files_have_none() {
        let ex = super::super::Example { name: "ok".into(), status: 200, reason: "OK".into(), headers: vec![("Content-Type".into(), "application/json".into())], body: "{\n  \"a\": \"'''x\"\n}".into() };
        let r = Request { name: "R".into(), url: "http://x".into(), examples: vec![ex.clone()], ..Default::default() };
        let text = write_request(&r);
        assert_eq!(parse_request(&text, "x").examples, vec![ex]);
        assert!(parse_request(&write_request(&Request::default()), "x").examples.is_empty());
        let old: Request = serde_json::from_str(r#"{"name":"old","url":"http://x"}"#).unwrap();
        assert!(old.examples.is_empty());
    }

    #[test]
    fn grpc_requests_are_brunos_grpc_block_and_survive_a_round_trip() {
        let r = Request {
            name: "Say hello".into(),
            kind: Kind::Grpc,
            url: "grpcs://api.example.com:443".into(),
            body: Body::Json { text: "{\n  \"name\": \"{{who}}\"\n}".into() },
            headers: vec![Row::new("authorization", "Bearer {{token}}")],
            grpc: super::super::grpc::Grpc { proto: "protos/hello.proto".into(), imports: vec!["vendor".into()], method: "/demo.Greeter/Hello".into(), method_type: "unary".into() },
            ..Default::default()
        };
        let text = write_request(&r);
        assert!(text.contains("type: grpc") && text.contains("grpc {\n  url: grpcs://api.example.com:443\n  method: /demo.Greeter/Hello\n  body: grpc\n  auth: inherit\n  methodType: unary\n  protoPath: protos/hello.proto\n}"), "{text}");
        assert!(text.contains("body:grpc {\n  name: message 1\n  content: \'\'\'\n"), "{text}");
        let back = parse_request(&text, "x");
        assert_eq!((back.kind, &back.grpc, &back.body, &back.url), (Kind::Grpc, &r.grpc, &r.body, &r.url));
        assert_eq!(back.headers, r.headers);
        assert_eq!(peek(&text, "x").method, "gRPC");
        // What Bruno writes: more messages are kept, the first is edited.
        let bruno = "meta {\n  name: Stream\n  type: grpc\n  seq: 2\n}\n\ngrpc {\n  url: localhost:50051\n  method: /demo.Greeter/Watch\n  body: grpc\n  auth: none\n  methodType: server-streaming\n}\n\nbody:grpc {\n  name: message 1\n  content: \'\'\'\n    {\"a\": 1}\n  \'\'\'\n}\n\nbody:grpc {\n  name: message 2\n  content: \'\'\'\n    {\"a\": 2}\n  \'\'\'\n}\n";
        let p = parse_request(bruno, "x");
        assert_eq!((p.kind, p.grpc.method.as_str(), p.grpc.method_type.as_str(), &p.body), (Kind::Grpc, "/demo.Greeter/Watch", "server-streaming", &Body::Json { text: "{\"a\": 1}".into() }));
        assert!(write_request(&p).contains("message 2"));
    }

    #[test]
    fn everything_the_app_has_survives_a_round_trip() {
        let r = rich();
        let text = write_request(&r);
        let mut back = parse_request(&text, "x");
        back.id = r.id.clone();
        back.bru.seq = r.bru.seq;
        assert_eq!(back.tests.len(), r.tests.len());
        // Exact except the order of checks (Bruno's assert ones come first, the rest after).
        let mut a = r.tests.clone();
        let mut b = back.tests.clone();
        a.sort_by_key(|t| format!("{t:?}"));
        b.sort_by_key(|t| format!("{t:?}"));
        assert_eq!(a, b, "{text}");
        let mut a = r.set_vars.clone();
        let mut b = back.set_vars.clone();
        a.sort_by_key(|t| format!("{t:?}"));
        b.sort_by_key(|t| format!("{t:?}"));
        assert_eq!(a, b, "{text}");
        let (mut r2, mut b2) = (r.clone(), back.clone());
        r2.tests.clear();
        b2.tests.clear();
        r2.set_vars.clear();
        b2.set_vars.clear();
        b2.bru = r2.bru.clone();
        assert_eq!(b2, r2, "{text}");
        // Bruno sees the checks it can run, in its own words.
        assert!(text.contains("res.status: eq 201"), "{text}");
        assert!(text.contains("res.body.items[0].id: isDefined"), "{text}");
        assert!(text.contains("~res.headers.Content-Type: contains \"json\""), "{text}");
        assert!(text.contains("orderId: res.body.id"), "{text}");
        assert!(text.contains("etag: res.headers.ETag"), "{text}");
        assert!(text.contains("@description('only for tests')\n  ~debug: true"), "{text}");
        assert!(!text.contains("sid: "), "a variable Bruno can't set in a scope stays in settings only: {text}");
    }

    #[test]
    fn bodies_of_every_kind() {
        let kinds = [
            Body::None,
            Body::Json { text: "{}".into() },
            Body::Xml { text: "<a>\n  <b/>\n</a>".into() },
            Body::Text { text: "plain\n  indented\n".into() },
            Body::Html { text: "<p>hi</p>".into() },
            Body::Form { rows: vec![Row::new("a b", "1"), Row { on: false, ..Row::new("c", "x: y") }] },
            Body::Multipart { rows: vec![Row::new("name", "ada"), Row { flag: true, ..Row::new("avatar", "/tmp/a.png") }, Row::new("note", "line1\nline2")] },
            Body::Binary { path: "/tmp/data.bin".into() },
            Body::Graphql { query: "{\n  me { id }\n}".into(), variables: "{\"a\": 1}".into() },
        ];
        for body in kinds {
            let r = Request { name: "b".into(), method: "PUT".into(), url: "http://x".into(), body: body.clone(), ..Default::default() };
            let text = write_request(&r);
            let back = parse_request(&text, "b");
            assert_eq!(back.body, body, "{text}");
            assert_eq!(back.method, "PUT");
        }
        let g = write_request(&Request { name: "g".into(), body: Body::Graphql { query: "{ a }".into(), variables: String::new() }, ..Default::default() });
        assert!(g.contains("type: graphql") && g.contains("body: graphql") && g.contains("body:graphql {\n  { a }\n}"), "{g}");
        let m = write_request(&Request { name: "m".into(), body: Body::Multipart { rows: vec![Row { flag: true, ..Row::new("f", "/x/y.png") }] }, ..Default::default() });
        assert!(m.contains("body: multipartForm") && m.contains("f: @file(/x/y.png)"), "{m}");
    }

    #[test]
    fn every_auth_kind_comes_back() {
        let auths = [
            Auth::Inherit,
            Auth::None,
            Auth::Basic { user: "u".into(), pass: "p w".into() },
            Auth::Bearer { token: "{{t}}".into(), prefix: "Bearer".into() },
            Auth::Bearer { token: "t".into(), prefix: "Token".into() },
            Auth::Apikey { key: "X-Key".into(), value: "k".into(), query: true },
            Auth::Apikey { key: "X-Key".into(), value: "k".into(), query: false },
            Auth::Digest { user: "u".into(), pass: "p".into() },
            Auth::Aws { access_key: "AK".into(), secret_key: "SK".into(), session_token: "ST".into(), region: "eu-west-1".into(), service: "s3".into() },
            Auth::Oauth2(OAuth2 { grant: "client_credentials".into(), token_url: "http://t".into(), client_id: "c".into(), client_secret: "s".into(), scope: "a b".into(), audience: "api".into(), basic_client_auth: true, prefix: "Bearer".into(), ..Default::default() }),
            Auth::Oauth2(OAuth2 { grant: "authorization_code".into(), auth_url: "http://a".into(), token_url: "http://t".into(), client_id: "c".into(), redirect_uri: "http://localhost:9/cb".into(), pkce: true, prefix: "Bearer".into(), ..Default::default() }),
            Auth::Oauth2(OAuth2 { grant: "password".into(), token_url: "http://t".into(), username: "u".into(), password: "p".into(), client_id: "c".into(), prefix: "Bearer".into(), ..Default::default() }),
        ];
        for a in auths {
            let r = Request { name: "a".into(), auth: a.clone(), ..Default::default() };
            let text = write_request(&r);
            assert_eq!(parse_request(&text, "a").auth, a, "{text}");
        }
    }

    #[test]
    fn what_the_app_cant_edit_is_kept_as_it_was() {
        let file = "meta {\n  name: NTLM thing\n  type: http\n  seq: 3\n}\n\nget {\n  url: http://x\n  body: none\n  auth: ntlm\n}\n\nauth:ntlm {\n  username: u\n  password: p\n  domain: d\n}\n\nexample {\n  name: Ok\n  status: 200\n}\n";
        let r = parse_request(file, "x");
        assert_eq!(r.auth, Auth::None);
        let out = write_request(&r);
        assert!(out.contains("auth: ntlm") && out.contains("auth:ntlm {\n  username: u\n  password: p\n  domain: d\n}") && out.contains("example {\n  name: Ok\n  status: 200\n}"), "{out}");
        // Choosing another auth drops the old block.
        let mut changed = r.clone();
        changed.auth = Auth::Bearer { token: "t".into(), prefix: "Bearer".into() };
        let out = write_request(&changed);
        assert!(out.contains("auth: bearer") && !out.contains("auth:ntlm") && out.contains("example {"), "{out}");
    }

    #[test]
    fn multi_line_values_and_text_survive() {
        let r = Request { name: "ml".into(), headers: vec![Row::new("X-Long", "a\nb\n  c")], docs: "one\n\n  two\n}\nthree".into(), ..Default::default() };
        let text = write_request(&r);
        assert!(text.contains("  X-Long: '''\n    a\n    b\n      c\n  '''\n"), "{text}");
        let back = parse_request(&text, "ml");
        assert_eq!(back.headers[0].value, "a\nb\n  c");
        // A closing brace at the start of a line inside docs is indented, so it can't end the block.
        assert_eq!(back.docs, r.docs);
    }

    #[test]
    fn other_methods_websockets_and_streams() {
        let custom = write_request(&Request { name: "p".into(), method: "PURGE".into(), url: "http://x".into(), ..Default::default() });
        assert!(custom.contains("http {\n  method: PURGE\n  url: http://x"), "{custom}");
        assert_eq!(parse_request(&custom, "p").method, "PURGE");
        let ws = Request { name: "live".into(), kind: Kind::Websocket, url: "ws://x/live".into(), body: Body::Text { text: "{\"hi\":1}".into() }, ..Default::default() };
        let text = write_request(&ws);
        assert!(text.contains("type: ws") && text.contains("ws {\n  url: ws://x/live"), "{text}");
        let back = parse_request(&text, "live");
        assert_eq!((back.kind, back.url.as_str(), back.body.clone()), (Kind::Websocket, "ws://x/live", ws.body.clone()));
        let sse = Request { name: "feed".into(), kind: Kind::Sse, url: "http://x/events".into(), ..Default::default() };
        let t = write_request(&sse);
        assert_eq!(parse_request(&t, "feed").kind, Kind::Sse);
        assert_eq!(peek(&t, "feed").method, "SSE");
        assert_eq!(peek(&text, "live").method, "WS");
        assert_eq!(peek(BRUNO_REQUEST, "x"), Peek { name: "Send Bulk SMS".into(), method: "GET".into(), seq: 1 });
    }

    #[test]
    fn folders_and_collections() {
        let f = Folder {
            name: "Orders".into(),
            auth: Auth::Bearer { token: "{{t}}".into(), prefix: "Bearer".into() },
            headers: vec![Row::new("X-Team", "core")],
            vars: vec![Row::new("limit", "10")],
            pre_script: "tc.log('hi')".into(),
            pre_requests: vec!["Auth/Login.bru".into()],
            ..Default::default()
        };
        let text = write_folder(&f, false, 2);
        assert!(text.starts_with("meta {\n  name: Orders\n  seq: 2\n"), "{text}");
        let back = parse_folder(&text, false);
        assert_eq!((back.name.as_str(), back.bru.seq), ("Orders", 2));
        assert_eq!((back.auth.clone(), back.headers.clone(), back.vars.clone(), back.pre_script.clone(), back.pre_requests.clone()), (f.auth.clone(), f.headers.clone(), f.vars.clone(), f.pre_script.clone(), f.pre_requests.clone()));
        // Bruno's collection.bru fixture.
        let c = parse_folder("meta {\n  type: collection\n}\n\nheaders {\n  content-type: application/json\n  ~transaction-id: {{transactionId}}\n}\n\nauth {\n  mode: none\n}\n\nvars:pre-request {\n  a: 1\n}\n\nvars:post-response {\n  ~t: res.body.t\n}\n\nscript:pre-request {\n  console.log(1);\n}\n\ndocs {\n  hello\n}\n", true);
        assert_eq!((c.headers.len(), c.vars.len(), c.auth.clone(), c.pre_script.as_str()), (2, 1, Auth::None, "console.log(1);"));
        let out = write_folder(&c, true, 0);
        assert!(out.contains("vars:post-response") && out.contains("docs {\n  hello\n}") && !out.contains("auth {"), "{out}");
        assert_eq!(write_folder(&Folder { auth: Auth::None, ..Default::default() }, true, 0), "");
    }

    #[test]
    fn environments_keep_secret_values_out() {
        let vars = vec![Row::new("baseUrl", "https://api.example.com"), Row { on: false, desc: "off for now".into(), ..Row::new("old", "x") }, Row { flag: true, ..Row::new("token", "s3cret") }, Row::new("pem", "-----BEGIN-----\nabc\n-----END-----")];
        let text = write_env(&vars);
        assert!(!text.contains("s3cret"), "{text}");
        assert_eq!(
            text,
            "vars {\n  baseUrl: https://api.example.com\n  @description('off for now')\n  ~old: x\n  pem: '''\n    -----BEGIN-----\n    abc\n    -----END-----\n  '''\n}\nvars:secret [\n  token\n]\n"
        );
        let back = parse_env(&text);
        assert_eq!(back.len(), 4);
        assert_eq!(back[2].value, "-----BEGIN-----\nabc\n-----END-----");
        assert_eq!(back[3], Row { flag: true, ..Row::new("token", "") });
        assert_eq!(back[1], Row { on: false, desc: "off for now".into(), ..Row::new("old", "x") });
        // A file Bruno wrote.
        let b = parse_env("vars {\n  host: http://localhost:3000\n  apiKey: abc\n}\nvars:secret [\n  token,\n  ~other\n]\n");
        assert_eq!(b.iter().map(|r| (r.key.as_str(), r.flag, r.on)).collect::<Vec<_>>(), [("host", false, true), ("apiKey", false, true), ("token", true, true), ("other", true, false)]);
        assert_eq!(write_env(&[]), "vars {\n}\n");
    }

    #[test]
    fn odd_files_are_read_without_losing_the_rest() {
        // CRLF, a block with nothing in it, blank lines, a stray line between blocks.
        let r = parse_request("meta {\r\n  name: Win\r\n}\r\n\r\nheaders {\r\n}\r\n\r\ncolor: red\r\n\r\nget {\r\n  url: http://x\r\n}\r\n", "f");
        assert_eq!((r.name.as_str(), r.url.as_str(), r.headers.len()), ("Win", "http://x", 0));
        assert_eq!(parse_request("", "empty").name, "empty");
        // A URL in brackets isn't a list.
        assert_eq!(parse_request("get {\n  url: [::1]:3000/x\n}\n", "f").url, "[::1]:3000/x");
    }
}
