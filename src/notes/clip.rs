//! What's pasted into a note, as its blocks: the formatted copy other apps leave beside the plain
//! text (HTML, or RTF turned into it by macOS), or the plain text with its list signs understood.

use super::doc::{Block, Doc, Kind};
use super::rich::{Rich, Style};

#[cfg(test)]
thread_local!(pub static HTML: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) });

/// The formatted copy on the clipboard, as HTML.
#[cfg(test)]
pub fn formatted() -> Option<String> {
    HTML.with(|h| h.borrow().clone())
}

/// The formatted copy on the clipboard, as HTML.
#[cfg(not(test))]
pub fn formatted() -> Option<String> {
    on_clipboard()
}

/// Kept open while the app runs: on X11 each opening asks the display server anew.
#[cfg(not(target_os = "macos"))]
#[cfg_attr(test, allow(dead_code))]
fn on_clipboard() -> Option<String> {
    thread_local! {
        static BOARD: std::cell::RefCell<Option<arboard::Clipboard>> = const { std::cell::RefCell::new(None) };
    }
    const MOST: usize = 4 << 20;
    BOARD.with_borrow_mut(|b| {
        if b.is_none() {
            *b = arboard::Clipboard::new().ok();
        }
        b.as_mut()?.get().html().ok().filter(|h| !h.is_empty() && h.len() <= MOST)
    })
}

#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
fn on_clipboard() -> Option<String> {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    const MOST: usize = 4 << 20;
    let data = |kind: &std::ffi::CStr| -> Option<Vec<u8>> {
        // Objects of the system, read on the main thread; the bytes are copied before they go.
        unsafe {
            let kind: *mut Object = msg_send![class!(NSString), stringWithUTF8String: kind.as_ptr()];
            let board: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
            let data: *mut Object = msg_send![board, dataForType: kind];
            if data.is_null() {
                return None;
            }
            let (bytes, n): (*const u8, usize) = (msg_send![data, bytes], msg_send![data, length]);
            (!bytes.is_null() && n > 0 && n <= MOST).then(|| std::slice::from_raw_parts(bytes, n).to_vec())
        }
    };
    if let Some(d) = data(c"public.html") {
        return Some(String::from_utf8_lossy(&d).into_owned());
    }
    // TextEdit, Pages and Notes leave RTF.
    let rtf = data(c"public.rtf")?;
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut p = Command::new("/usr/bin/textutil").args(["-convert", "html", "-format", "rtf", "-stdin", "-stdout"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut into = p.stdin.take()?;
    let writes = std::thread::spawn(move || into.write_all(&rtf).ok());
    let out = p.wait_with_output().ok()?;
    writes.join().ok();
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The blocks of a plain text: lists by whatever sign they have, and its lines as they were.
pub fn from_text(t: &str) -> Vec<Block> {
    Doc::from_md(&tidy(t)).blocks
}

/// The signs lists have elsewhere, as Markdown's.
fn sign(t: &str) -> Option<(String, &str)> {
    let c = t.chars().next()?;
    let rest = &t[c.len_utf8()..];
    let spaced = rest.starts_with(' ');
    match c {
        '•' | '◦' | '▪' | '▫' | '‣' | '●' | '○' | '■' | '⁃' | '∙' | '·' | '–' | '-' | '*' | '+' if spaced => Some(("- ".into(), rest.trim_start())),
        '☐' | '□' | '❑' | '❏' => Some(("- [ ] ".into(), rest.trim_start())),
        '☑' | '☒' | '✅' | '✔' | '✓' => Some(("- [x] ".into(), rest.trim_start_matches('\u{fe0f}').trim_start())),
        '[' => ["[ ] ", "[] "].iter().find_map(|s| t.strip_prefix(s)).map(|r| ("- [ ] ".into(), r.trim_start())).or_else(|| t.strip_prefix("[x] ").or(t.strip_prefix("[X] ")).map(|r| ("- [x] ".into(), r.trim_start()))),
        '0'..='9' => {
            let n = t.bytes().take_while(u8::is_ascii_digit).count();
            let rest = t[n..].strip_prefix(['.', ')'])?;
            (n < 4 && rest.starts_with(' ')).then(|| (format!("{}. ", &t[..n]), rest.trim_start()))
        }
        _ => None,
    }
}

fn number(l: &str) -> Option<u32> {
    let t = l.trim_start();
    let n = t.bytes().take_while(u8::is_ascii_digit).count();
    t[n..].starts_with(". ").then(|| t[..n].parse().ok()).flatten()
}

fn column(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

/// Neither a list's nor any other sign starts it.
fn is_plain(l: &str) -> bool {
    let t = l.trim_start();
    !t.is_empty() && sign(t).is_none() && !t.starts_with(['#', '>', '|', '`', '<']) && !t.starts_with("![") && !t.chars().all(|c| matches!(c, '-' | '*' | '_'))
}

fn tidy(t: &str) -> String {
    let t = t.replace("\r\n", "\n").replace(['\r', '\u{2028}'], "\n").replace('\t', "    ").replace('\u{a0}', " ");
    let mut lines: Vec<String> = Vec::new();
    // The number last seen: its line here, its column.
    let mut last: Option<(usize, usize, u32)> = None;
    let mut code = false;
    for l in t.lines() {
        if l.trim_start().starts_with("```") {
            code = !code;
            last = None;
        } else if !code {
            let (col, body) = (column(l), l.trim_start());
            let signed = sign(body).filter(|_| body.chars().any(|c| !matches!(c, '-' | '*' | ' ')));
            let l = signed.map(|(s, rest)| format!("{}{s}{rest}", " ".repeat(col))).unwrap_or(l.to_string());
            if let Some(n) = number(&l) {
                // What's between two numbers that follow each other belongs to the first.
                if let Some((at, c, m)) = last
                    && c == col
                    && n == m + 1
                    && lines[at + 1..].iter().all(|x| x.trim().is_empty() || is_plain(x) || sign(x.trim_start()).is_some())
                {
                    let under = lines.split_off(at + 1);
                    for x in under.into_iter().filter(|x| !x.trim().is_empty()) {
                        if !is_plain(&x) {
                            lines.push(if column(&x) < col + 2 { format!("    {x}") } else { x });
                        } else {
                            goes_on(&mut lines, &x);
                        }
                    }
                }
                if last.is_none_or(|(_, c, _)| col <= c) {
                    last = Some((lines.len(), col, n));
                }
            } else if l.trim_start().starts_with('#') {
                last = None;
            } else if is_plain(&l) && lines.last().is_some_and(|p| !p.trim().is_empty()) {
                if lines.last().is_some_and(|p| sign(p.trim_start()).is_some() || p.starts_with("  ")) {
                    goes_on(&mut lines, &l);
                    continue;
                }
                if lines.last().is_some_and(|p| is_plain(p) && !wrapped(p)) {
                    lines.push(String::new());
                }
            }
            lines.push(l);
            continue;
        }
        lines.push(l.to_string());
    }
    lines.join("\n")
}

/// It was cut to fit a width: the sentence goes on in the next line.
fn wrapped(l: &str) -> bool {
    (60..=100).contains(&l.chars().count()) && !l.trim_end().ends_with(['.', '!', '?', ':', ';'])
}

/// A line that belongs to the item above it, on a line of its own.
fn goes_on(lines: &mut Vec<String>, l: &str) {
    if let Some(p) = lines.last_mut().filter(|p| !wrapped(p) && !p.ends_with('\\')) {
        p.push('\\');
    }
    lines.push(format!("  {}", l.trim_start()));
}

/// The blocks of a formatted copy; nothing when it says no more than its plain text (code from an
/// editor, with only its colors).
pub fn from_html(html: &str) -> Option<Vec<Block>> {
    let low = html.to_ascii_lowercase();
    let start = low.find("<body").or(low.find("<!--startfragment")).unwrap_or(0);
    let mut top = String::new();
    top.extend(low[start..].chars().take(700));
    if top.contains("white-space: pre;") || top.contains("white-space:pre;") {
        return None;
    }
    let mut r = Reader { src: html, low: &low, stack: Vec::new(), style: Style::default(), cur: Rich::default(), out: Vec::new(), item: None, level: 0, code: None, table: None };
    r.read();
    let out = r.out;
    // An editor's own colored text.
    if let [one] = &out[..]
        && one.kind == Kind::Code(String::new())
        && top.contains("font-family")
    {
        return None;
    }
    out.iter().any(|b| b.kind != Kind::Text || b.text.runs().any(|(_, s)| *s != Style::default())).then_some(out)
}

struct Reader<'a> {
    src: &'a str,
    low: &'a str,
    /// The tags open, each with the looks from before it.
    stack: Vec<(String, Style)>,
    style: Style,
    cur: Rich,
    out: Vec<Block>,
    /// The list item being read, till its text is out.
    item: Option<(Kind, u8)>,
    /// How deep Word says the paragraph is in its list.
    level: u8,
    code: Option<(String, String)>,
    table: Option<Vec<Vec<String>>>,
}

const BLOCKS: [&str; 26] = ["p", "div", "section", "article", "header", "footer", "main", "aside", "nav", "ul", "ol", "li", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "pre", "tr", "dl", "dt", "dd", "figure", "address"];
const EMPTY: [&str; 9] = ["br", "hr", "img", "input", "meta", "link", "wbr", "col", "source"];
const SKIPPED: [&str; 9] = ["script", "style", "head", "title", "template", "svg", "button", "noscript", "select"];

impl Reader<'_> {
    fn read(&mut self) {
        let (src, low) = (self.src, self.low);
        let mut at = 0;
        while at < src.len() {
            let rest = &src[at..];
            let next = rest.as_bytes().get(1).copied().unwrap_or(0);
            if !rest.starts_with('<') || !(next.is_ascii_alphabetic() || matches!(next, b'/' | b'!' | b'?')) {
                let n = rest.char_indices().skip(1).find(|c| c.1 == '<').map_or(rest.len(), |c| c.0);
                self.text(&unescape(&rest[..n]));
                at += n;
                continue;
            }
            if rest.starts_with("<!--") {
                at += rest.find("-->").map_or(rest.len(), |n| n + 3);
                continue;
            }
            // To its end, past any `>` inside quotes.
            let mut quote = None;
            let end = rest.bytes().position(|b| match quote {
                Some(q) => {
                    if b == q {
                        quote = None;
                    }
                    false
                }
                None if b == b'"' || b == b'\'' => {
                    quote = Some(b);
                    false
                }
                None => b == b'>',
            });
            let end = end.unwrap_or(rest.len());
            let (tag, tag_low) = (&rest[1..end], &low[at + 1..at + end]);
            at = (at + end + 1).min(src.len());
            if next == b'!' || next == b'?' {
                continue;
            }
            let name: String = tag_low.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric() || *c == ':').collect();
            if next == b'/' {
                self.close(&name);
            } else if SKIPPED.contains(&name.as_str()) {
                if !tag.ends_with('/') {
                    at += low[at..].find(&format!("</{name}")).unwrap_or(0);
                }
            } else {
                self.open(&name, tag, at);
            }
        }
        self.finish();
        while !self.stack.is_empty() {
            let name = self.stack[self.stack.len() - 1].0.clone();
            self.close(&name);
        }
        self.finish();
    }

    fn has(&self, name: &str) -> bool {
        self.stack.iter().any(|t| t.0 == name)
    }

    fn lists(&self) -> usize {
        self.stack.iter().filter(|t| t.0 == "ul" || t.0 == "ol").count()
    }

    fn text(&mut self, t: &str) {
        if let Some((_, code)) = &mut self.code {
            return code.push_str(t);
        }
        let mut s = String::new();
        for c in t.chars() {
            if c.is_whitespace() {
                let before = s.chars().last().or_else(|| self.cur.text.chars().last());
                if before.is_some_and(|b| b != ' ' && b != '\n') {
                    s.push(' ');
                }
            } else if !matches!(c, '\u{200b}' | '\u{feff}') {
                s.push(c);
            }
        }
        self.cur.push(Rich::styled(s, self.style.clone()));
    }

    fn line_break(&mut self) {
        if let Some((_, code)) = &mut self.code {
            code.push('\n');
        } else if !self.cur.is_empty() {
            self.cur.push(Rich::plain("\n"));
        }
    }

    /// Where one paragraph ends and another starts: inside an item or a cell it's the same one going on.
    fn boundary(&mut self) {
        if let Some((_, code)) = &mut self.code {
            if !code.is_empty() && !code.ends_with('\n') {
                code.push('\n');
            }
        } else if self.table.is_some() || self.item.is_some() {
            if !self.cur.text.trim().is_empty() && !self.cur.text.ends_with('\n') {
                self.cur.push(Rich::plain("\n"));
            }
        } else {
            self.finish();
        }
    }

    /// Puts out what's been read as a block.
    fn finish(&mut self) {
        let r = trimmed(std::mem::take(&mut self.cur));
        let level = std::mem::take(&mut self.level);
        if r.is_empty() {
            return;
        }
        if let Some((kind, indent)) = self.item.take() {
            let (kind, r) = match boxed(&r) {
                Some((k, n)) if kind == Kind::Bullet => (k, trimmed(r.slice(n..r.len()))),
                _ => (kind, r),
            };
            self.out.push(Block { kind, indent, text: r });
            return;
        }
        let heading = self.stack.iter().find_map(|t| t.0.strip_prefix('h').and_then(|n| n.parse::<u8>().ok()));
        if let Some(n) = heading {
            let mut r = r;
            let n_all = r.len();
            r.restyle(0..n_all, |s| s.bold = false);
            return self.out.push(Block::new(Kind::Heading(n.clamp(1, 3)), one_line(r)));
        }
        if self.has("blockquote") {
            return self.out.push(Block::new(Kind::Quote, r));
        }
        // Lines with a list's signs typed in them.
        let mut from = 0;
        let mut lines = Vec::new();
        for l in r.text.split('\n') {
            lines.push((sign(l.replace('\u{a0}', " ").trim_start()).map(|(s, rest)| (s, rest.len())), from..from + l.len()));
            from += l.len() + 1;
        }
        if lines.iter().all(|l| l.0.is_none()) {
            return self.out.push(Block::new(Kind::Text, r));
        }
        for (s, at) in lines {
            let (kind, from) = match s {
                Some((s, left)) => (
                    match s.as_str() {
                        "- " => Kind::Bullet,
                        "- [ ] " => Kind::Todo(false),
                        "- [x] " => Kind::Todo(true),
                        _ => Kind::Number,
                    },
                    at.end - left,
                ),
                None => (Kind::Text, at.start),
            };
            let indent = if kind.is_list() { level } else { 0 };
            self.out.push(Block { kind, indent, text: trimmed(r.slice(from..at.end)) });
        }
    }

    fn open(&mut self, name: &str, tag: &str, at: usize) {
        match name {
            "br" => return self.line_break(),
            "hr" => {
                if self.code.is_none() && self.table.is_none() {
                    self.item = None;
                    self.finish();
                    self.out.push(Block::new(Kind::Rule, Rich::default()));
                }
                return;
            }
            "input" => {
                if let Some((kind, _)) = &mut self.item
                    && attr(tag, "type").is_some_and(|t| t.eq_ignore_ascii_case("checkbox"))
                {
                    *kind = Kind::Todo(attr(tag, "checked").is_some());
                }
                return;
            }
            _ if EMPTY.contains(&name) => return,
            _ => {}
        }
        if BLOCKS.contains(&name) {
            // What HTML lets people leave open.
            if self.stack.last().is_some_and(|t| t.0 == "p") {
                self.close("p");
            }
            if name == "li"
                && let Some(li) = self.stack.iter().rposition(|t| t.0 == "li")
                && !self.stack[li..].iter().any(|t| t.0 == "ul" || t.0 == "ol")
            {
                self.close("li");
            }
            if matches!(name, "ul" | "ol" | "li" | "pre") && self.table.is_none() && self.code.is_none() {
                self.finish();
                self.item = None;
            } else {
                self.boundary();
            }
        }
        self.stack.push((name.to_string(), self.style.clone()));
        match name {
            "b" | "strong" => self.style.bold = true,
            "i" | "em" => self.style.italic = true,
            "s" | "del" | "strike" => self.style.strike = true,
            "mark" => self.style.mark = true,
            "code" | "kbd" | "samp" | "tt" => {
                if let Some((lang, _)) = &mut self.code {
                    *lang = language(tag).unwrap_or(std::mem::take(lang));
                } else {
                    self.style.code = true;
                }
            }
            "a" => self.style.link = attr(tag, "href").filter(|h| ["http://", "https://", "mailto:"].iter().any(|p| h.starts_with(p))).map(|h| h.replace([' ', '\n'], "%20")),
            "pre" if self.table.is_none() && self.code.is_none() => self.code = Some((language(tag).unwrap_or_default(), String::new())),
            "li" if self.table.is_none() => {
                let ordered = self.stack.iter().rev().find(|t| t.0 == "ul" || t.0 == "ol").is_some_and(|t| t.0 == "ol");
                let kind = match attr(tag, "aria-checked") {
                    Some(on) => Kind::Todo(on == "true"),
                    None if ordered => Kind::Number,
                    None => Kind::Bullet,
                };
                self.item = Some((kind, self.lists().saturating_sub(1).min(5) as u8));
            }
            "table" if self.table.is_none() && self.code.is_none() => {
                // Tables of a page's layout are no tables.
                let inside = &self.low[at..];
                let inside = &inside[..inside.find("</table").unwrap_or(inside.len())];
                if !["<table", "<li", "<h1", "<h2", "<h3", "<pre"].iter().any(|t| inside.contains(t)) {
                    self.item = None;
                    self.finish();
                    self.table = Some(Vec::new());
                }
            }
            "tr" => {
                if let Some(t) = &mut self.table {
                    self.cur = Rich::default();
                    t.push(Vec::new());
                }
            }
            "td" | "th" => {
                if self.table.is_some() {
                    self.cur = Rich::default();
                } else {
                    self.boundary();
                }
            }
            _ => {}
        }
        let Some(css) = attr(tag, "style").map(|s| s.to_ascii_lowercase()) else { return };
        for (k, v) in css.split(';').filter_map(|d| d.split_once(':')) {
            match (k.trim(), v.trim()) {
                ("font-weight", v) => self.style.bold = v == "bold" || v == "bolder" || v.parse::<u32>().is_ok_and(|n| n >= 600),
                ("font-style", v) => self.style.italic = v == "italic" || v == "oblique",
                ("text-decoration" | "text-decoration-line", v) if v.contains("line-through") => self.style.strike = true,
                ("mso-list", v) => {
                    self.level = v.split_whitespace().find_map(|w| w.strip_prefix("level")?.parse::<u8>().ok()).map_or(self.level, |n| n.saturating_sub(1).min(5));
                }
                _ => {}
            }
        }
    }

    fn close(&mut self, name: &str) {
        let Some(ix) = self.stack.iter().rposition(|t| t.0 == name) else { return };
        match name {
            "pre" => {
                if let Some((lang, code)) = self.code.take() {
                    self.out.push(Block::new(Kind::Code(lang), Rich::plain(code.trim_matches('\n').replace('\u{a0}', " "))));
                }
            }
            "td" | "th" if self.table.is_some() => {
                let cell = one_line(trimmed(std::mem::take(&mut self.cur))).to_md().replace('|', "\\|");
                if let Some(row) = self.table.as_mut().and_then(|t| t.last_mut()) {
                    row.push(cell);
                }
            }
            "table" => {
                if let Some(rows) = self.table.take() {
                    self.cur = Rich::default();
                    self.end_table(rows);
                }
            }
            "li" | "ul" | "ol" if self.table.is_none() && self.code.is_none() => {
                self.finish();
                self.item = None;
            }
            _ if BLOCKS.contains(&name) => self.boundary(),
            _ => {}
        }
        self.style = self.stack[ix].1.clone();
        self.stack.truncate(ix);
    }

    fn end_table(&mut self, rows: Vec<Vec<String>>) {
        let rows: Vec<_> = rows.into_iter().filter(|r| r.iter().any(|c| !c.is_empty())).collect();
        let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
        if wide < 2 {
            return self.out.extend(rows.into_iter().flatten().map(|c| Block::new(Kind::Text, Rich::from_md(&c))));
        }
        let mut md = String::new();
        for (i, mut r) in rows.into_iter().enumerate() {
            r.resize(wide, String::new());
            md.push_str(&format!("| {} |\n", r.join(" | ")));
            if i == 0 {
                md.push_str(&format!("|{}\n", "---|".repeat(wide)));
            }
        }
        self.out.push(Block::new(Kind::Raw, Rich::plain(md.trim_end())));
    }
}

/// "[ ] " typed at the start of an item: a to-do, and how long the sign is.
fn boxed(r: &Rich) -> Option<(Kind, usize)> {
    let (s, rest) = sign(&r.text).filter(|(s, _)| s.contains('['))?;
    Some((Kind::Todo(s.contains('x')), r.len() - rest.len()))
}

fn trimmed(r: Rich) -> Rich {
    let (a, b) = (r.len() - r.text.trim_start().len(), r.text.trim_end().len());
    if a >= b { Rich::default() } else { r.slice(a..b) }
}

fn one_line(mut r: Rich) -> Rich {
    while let Some(i) = r.text.find('\n') {
        r.splice(i..i + 1, Rich::plain(" "));
    }
    r
}

fn language(tag: &str) -> Option<String> {
    let class = attr(tag, "class")?;
    let l = class.split_whitespace().find_map(|c| c.strip_prefix("language-").or(c.strip_prefix("lang-")))?;
    Some(l.chars().filter(|c| c.is_alphanumeric() || matches!(c, '+' | '#' | '-')).collect())
}

/// An attribute of a tag; empty when it has no value.
fn attr(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag.split_once(|c: char| c.is_whitespace())?.1;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if rest.is_empty() {
            return None;
        }
        let n = rest.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(rest.len());
        let key = &rest[..n];
        let after = rest[n..].trim_start();
        let value;
        (value, rest) = match after.strip_prefix('=').map(str::trim_start) {
            Some(v) if v.starts_with(['"', '\'']) => v[1..].split_once(&v[..1]).unwrap_or((&v[1..], "")),
            Some(v) => v.split_at(v.find(char::is_whitespace).unwrap_or(v.len())),
            None => ("", if n == 0 { "" } else { after }),
        };
        if key.eq_ignore_ascii_case(name) {
            return Some(unescape(value));
        }
    }
}

/// The names web pages give the letters from U+00A0 to U+00FF.
const LATIN: [&str; 96] = [
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf", "laquo", "not", "shy", "reg", "macr",
    "deg", "plusmn", "sup2", "sup3", "acute", "micro", "para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest",
    "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute", "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml",
    "ETH", "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute", "THORN", "szlig",
    "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil", "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml",
    "eth", "ntilde", "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc", "uuml", "yacute", "thorn", "yuml",
];

/// A web page's text with its named and numbered letters as they are.
pub(crate) fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let known = rest.find(';').filter(|n| *n < 12).and_then(|n| {
            let c = match &rest[1..n] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "bull" => '•',
                "ndash" => '–',
                "mdash" => '—',
                "hellip" => '…',
                "lsquo" => '‘',
                "rsquo" => '’',
                "ldquo" => '“',
                "rdquo" => '”',
                "euro" => '€',
                "rarr" => '→',
                x => {
                    if let Some(i) = LATIN.iter().position(|n| *n == x) {
                        return Some((char::from_u32(160 + i as u32)?, n));
                    }
                    let x = x.strip_prefix('#')?;
                    char::from_u32(x.strip_prefix(['x', 'X']).map_or_else(|| x.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?)?
                }
            };
            Some((c, n))
        });
        match known {
            Some((c, n)) => {
                out.push(c);
                rest = &rest[n + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(blocks: Vec<Block>) -> String {
        let mut d = Doc::from_md("");
        d.blocks = blocks;
        d.to_md().trim_end().to_string()
    }

    #[test]
    fn plain_lists_are_understood_whatever_their_signs() {
        let t = |s: &str| md(from_text(s));
        assert_eq!(t("1. Sync: the same everywhere.\n2. View: logs, and more.\n3. Linux version"), "1. Sync: the same everywhere.\n2. View: logs, and more.\n3. Linux version");
        assert_eq!(t("• one\n• two\n    ◦ under\n• three"), "- one\n- two\n    - under\n- three");
        assert_eq!(t("\t•\tone\n\t•\ttwo"), "- one\n- two");
        assert_eq!(t("1)\tone\n2)\ttwo"), "1. one\n2. two");
        assert_eq!(t("☐ milk\n☑ bread\n[ ] tea\n[x] salt"), "- [ ] milk\n- [x] bread\n- [ ] tea\n- [x] salt");
        assert_eq!(t("**Now** and *then*\n\n- a `b`"), "**Now** and *then*\n\n- a `b`");
        // The numbers go on past what's between them.
        assert_eq!(t("1. One\n\nMore of it.\n\n2. Two\n- a\n- b\n3. Three"), "1. One\\\n  More of it.\n2. Two\n    - a\n    - b\n3. Three");
        // Lines stay lines; a text cut at a width is one again.
        assert_eq!(t("Milk\nBread\nTea"), "Milk\n\nBread\n\nTea");
        assert_eq!(t("A long sentence that was cut to fit the width of a mail and that\ngoes on here."), "A long sentence that was cut to fit the width of a mail and that goes on here.");
        assert_eq!(t("```\n• as it is\n1) this\n```"), "```\n• as it is\n1) this\n```");
    }

    #[test]
    fn a_formatted_copy_keeps_its_looks() {
        let t = |s: &str| md(from_html(s).unwrap());
        assert_eq!(
            t("<meta charset='utf-8'><ol start=\"1\"><li><strong>Sync:</strong> the same <em>everywhere</em></li><li><p>View</p><ul><li>logs</li></ul></li><li>Linux</li></ol>"),
            "1. **Sync:** the same *everywhere*\n2. View\n    - logs\n3. Linux"
        );
        assert_eq!(t("<h2 style='font-weight:700'>Plan</h2><p>See <a href=\"https://example.com/a?b=1&amp;c=2\">this</a>, <del>not</del> <code>that</code>.<br>Next</p>"), "## Plan\n\nSee [this](https://example.com/a?b=1&c=2), ~~not~~ `that`.\\\nNext");
        assert_eq!(t("<pre><code class=\"language-rust\">fn main() {\n    a &lt; b;\n}\n</code></pre><blockquote><p>said</p></blockquote><hr><p>end</p>"), "```rust\nfn main() {\n    a < b;\n}\n```\n\n> said\n\n---\n\nend");
        assert_eq!(t("<ul><li><input type=checkbox checked> done<li><input type=\"checkbox\"> not</ul>"), "- [x] done\n- [ ] not");
        // Google Docs: everything in a `<b>` that isn't bold, looks as styles.
        assert_eq!(t("<b style=\"font-weight:normal;\"><p><span style=\"font-weight:700\">Bold</span><span style=\"font-weight:400;font-style:italic\"> slanted</span></p><ul><li role=\"checkbox\" aria-checked=\"true\"><p>x</p></li></ul></b>"), "**Bold** *slanted*\n\n- [x] x");
        // Word: signs typed in its paragraphs.
        assert_eq!(t("<body><p class=MsoListParagraph style='mso-list:l0 level1 lfo1'><![if !supportLists]><span>·<span>&nbsp;&nbsp; </span></span><![endif]>one</p><p style='mso-list:l0 level2 lfo1'>o&nbsp; </p><p style='mso-list:l0 level2 lfo1'>1.&nbsp; <b>two</b></p></body>"), "- one\n\no\n\n    1. **two**");
        assert_eq!(t("<table><tr><th>a</th><th>b</th></tr><tr><td><b>1</b></td><td>2|3</td></tr></table>"), "| a | b |\n|---|---|\n| **1** | 2\\|3 |");
        // Nothing more than the text says, or an editor's colors.
        assert!(from_html("<div><span style=\"color:red\">let a</span></div>").is_none());
        assert!(from_html("<meta charset='utf-8'><div style=\"font-family: Menlo; white-space: pre;\"><b>x</b></div>").is_none());
        // Broken or hostile: read as far as it goes, and no odd links.
        for s in ["<", "<b", "<b>x", "<a href='javascript:x'>é</a>", "</li></ul><li>é", "<table><td>x", "a < b & c &#xffffffff;", "<pre>", "<p title='>", "<p title='é", "é<é", "é", "<ol><li>é<ol>", "<script>x", "<style>é"] {
            let b = from_html(s).unwrap_or_default();
            assert!(b.iter().all(|b| b.text.runs().all(|(_, s)| s.link.is_none())), "{s}");
        }
    }
}
