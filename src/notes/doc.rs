//! A note's page: one block under the other (text, headings, to-dos, lists, code, pictures,
//! diagrams), and the Markdown file it's kept as.

use super::board::Board;
use super::rich::Rich;

#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    /// The note's name, first on its page: the file's, not in it.
    Title,
    Text,
    Heading(u8),
    Todo(bool),
    Bullet,
    Number,
    Quote,
    /// Its language.
    Code(String),
    /// Something this page has no block for (a table, HTML): kept as written.
    Raw,
    Rule,
    /// Where the picture is, beside the note or on the web.
    Picture(String),
    Board(Board),
}

impl Kind {
    pub fn is_list(&self) -> bool {
        matches!(self, Kind::Todo(_) | Kind::Bullet | Kind::Number)
    }

    /// Whether there's text to type in it.
    pub fn has_text(&self) -> bool {
        !matches!(self, Kind::Rule | Kind::Picture(_) | Kind::Board(_))
    }

    /// Typed as it is: no bold, no links, Enter is a new line of the same block.
    pub fn is_code(&self) -> bool {
        matches!(self, Kind::Code(_) | Kind::Raw)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Block {
    pub kind: Kind,
    /// How deep in a list.
    pub indent: u8,
    pub text: Rich,
}

impl Block {
    pub fn new(kind: Kind, text: Rich) -> Block {
        Block { kind, indent: 0, text }
    }

    pub fn empty() -> Block {
        Block::new(Kind::Text, Rich::default())
    }

    fn at(mut self, indent: u8) -> Block {
        self.indent = indent;
        self
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Doc {
    pub bookmarked: bool,
    /// Other lines between the `---` at the top, kept as they are.
    front: Vec<String>,
    pub blocks: Vec<Block>,
}

impl Default for Doc {
    fn default() -> Doc {
        Doc { bookmarked: false, front: Vec::new(), blocks: vec![Block::empty()] }
    }
}

/// The lines between the `---` at the top, and what follows.
fn front_matter(src: &str) -> (Vec<&str>, &str) {
    let Some(rest) = src.strip_prefix("---\n") else { return (Vec::new(), src) };
    match rest.split_once("\n---\n") {
        Some((f, body)) if f.lines().all(|l| l.contains(':') || l.starts_with([' ', '-']) || l.is_empty()) => (f.lines().collect(), body),
        _ => (Vec::new(), src),
    }
}

pub fn blank(src: &str) -> bool {
    front_matter(src).1.trim().is_empty()
}

/// What the list shows of a note without opening it: bookmarked, to-dos done and all of them.
pub fn glance(src: &str) -> (bool, usize, usize) {
    let (front, body) = front_matter(src);
    let (mut done, mut all) = (0, 0);
    let mut code = false;
    for l in body.lines().map(str::trim_start) {
        if l.starts_with("```") {
            code = !code;
        } else if !code && let Some(on) = l.strip_prefix(['-', '*', '+']).and_then(|l| checkbox(l.trim_start())).map(|(on, _)| on) {
            all += 1;
            done += on as usize;
        }
    }
    (front.contains(&"bookmarked: true"), done, all)
}

fn checkbox(s: &str) -> Option<(bool, &str)> {
    let on = s.starts_with("[x]") || s.starts_with("[X]");
    let rest = if on { &s[3..] } else { s.strip_prefix("[ ]")? };
    (rest.is_empty() || rest.starts_with(' ')).then(|| (on, rest.strip_prefix(' ').unwrap_or(rest)))
}

/// The list item a line starts: its kind and the rest of it.
fn item(l: &str) -> Option<(Kind, &str)> {
    if let Some(rest) = l.strip_prefix(['-', '*', '+']) {
        if rest.is_empty() {
            return Some((Kind::Bullet, ""));
        }
        let rest = rest.strip_prefix(' ')?;
        return Some(match checkbox(rest.trim_start()) {
            Some((on, t)) => (Kind::Todo(on), t),
            None => (Kind::Bullet, rest),
        });
    }
    let n = l.bytes().take_while(u8::is_ascii_digit).count();
    let rest = l[n..].strip_prefix(['.', ')'])?;
    (n > 0 && n < 10 && (rest.is_empty() || rest.starts_with(' '))).then(|| (Kind::Number, rest.trim_start()))
}

fn picture(l: &str) -> Option<(String, String)> {
    let rest = l.strip_prefix("![")?;
    let (alt, rest) = rest.split_once("](")?;
    let src = rest.strip_suffix(')')?;
    (!src.contains(')')).then(|| (alt.to_string(), src.trim_matches(['<', '>']).to_string()))
}

fn is_rule(l: &str) -> bool {
    let l = l.trim();
    l.len() >= 3 && ['-', '*', '_'].iter().any(|c| l.chars().all(|x| x == *c))
}

/// What a line starts by itself, whatever is above it.
fn starts_block(l: &str) -> bool {
    let t = l.trim_start();
    heading(t).is_some() || t.starts_with("```") || t.starts_with('>') || t.starts_with('|') || is_rule(t) || item(t).is_some() || picture(t).is_some()
}

fn heading(l: &str) -> Option<(u8, &str)> {
    let n = l.bytes().take_while(|b| *b == b'#').count();
    let rest = &l[n..];
    ((1..=6).contains(&n) && (rest.is_empty() || rest.starts_with(' '))).then(|| (n as u8, rest.trim()))
}

impl Doc {
    pub fn from_md(src: &str) -> Doc {
        let src = src.replace("\r\n", "\n").replace('\t', "    ");
        let (front, body) = front_matter(&src);
        let mut doc = Doc {
            bookmarked: front.contains(&"bookmarked: true"),
            front: front.iter().filter(|l| !l.starts_with("bookmarked:")).map(|l| l.to_string()).collect(),
            blocks: Vec::new(),
        };
        let lines: Vec<&str> = body.lines().collect();
        let mut i = 0;
        // Columns the lists being read start at.
        let mut depth: Vec<usize> = Vec::new();
        while i < lines.len() {
            let l = lines[i];
            let t = l.trim_start();
            let col = l.len() - t.len();
            if t.is_empty() {
                let n = lines[i..].iter().take_while(|l| l.trim().is_empty()).count();
                i += n;
                // One line parts two blocks; an empty block has one on each side.
                if i < lines.len() {
                    for _ in 0..n.saturating_sub(if doc.blocks.is_empty() { 0 } else { 1 }) / 2 {
                        doc.blocks.push(Block::empty());
                    }
                }
                continue;
            }
            let in_list = doc.blocks.last().is_some_and(|b| b.kind.is_list());
            if let Some((kind, rest)) = item(t).filter(|_| !is_rule(t)) {
                if !in_list {
                    depth.clear();
                }
                while depth.last().is_some_and(|c| *c > col) {
                    depth.pop();
                }
                // Under an item only when it's past its sign.
                if depth.last().is_none_or(|c| col >= *c + 2) {
                    depth.push(col);
                }
                let mut text = rest.to_string();
                i += 1;
                while let Some(n) = lines.get(i).filter(|n| !n.trim().is_empty() && !starts_block(n)) {
                    join(&mut text, n);
                    i += 1;
                }
                doc.blocks.push(Block::new(kind, Rich::from_md(&text)).at((depth.len() - 1).min(5) as u8));
                continue;
            }
            if let Some((n, rest)) = heading(t) {
                doc.blocks.push(Block::new(Kind::Heading(n.min(3)), Rich::from_md(rest)));
                i += 1;
            } else if let Some(lang) = t.strip_prefix("```") {
                let fence = t.len() - t.trim_start_matches('`').len();
                let lang = lang.trim_start_matches('`').trim().to_string();
                let mut body = Vec::new();
                i += 1;
                while i < lines.len() && !(lines[i].trim_start().starts_with(&t[..fence]) && lines[i].trim().chars().all(|c| c == '`')) {
                    body.push(lines[i].get(col..).filter(|_| lines[i][..col.min(lines[i].len())].trim().is_empty()).unwrap_or(lines[i]));
                    i += 1;
                }
                i += 1;
                let body = body.join("\n");
                doc.blocks.push(match lang.as_str() {
                    "board" => Block::new(Kind::Board(Board::from_text(&body)), Rich::default()),
                    _ => Block::new(Kind::Code(lang), Rich::plain(body)),
                });
            } else if is_rule(t) {
                doc.blocks.push(Block::new(Kind::Rule, Rich::default()));
                i += 1;
            } else if let Some((alt, src)) = picture(t.trim_end()) {
                doc.blocks.push(Block::new(Kind::Picture(src), Rich::plain(alt)));
                i += 1;
            } else if t.starts_with('>') {
                let mut text = String::new();
                while let Some(q) = lines.get(i).and_then(|l| l.trim_start().strip_prefix('>')) {
                    if text.is_empty() { text = q.trim_start().into() } else { join(&mut text, q) }
                    i += 1;
                }
                doc.blocks.push(Block::new(Kind::Quote, Rich::from_md(&text)));
            } else if t.starts_with('|') || (t.starts_with('<') && t[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '!' || c == '/')) {
                let n = lines[i..].iter().take_while(|l| !l.trim().is_empty()).count();
                doc.blocks.push(Block::new(Kind::Raw, Rich::plain(lines[i..i + n].join("\n"))));
                i += n;
            } else {
                let mut text = t.to_string();
                i += 1;
                while let Some(n) = lines.get(i).filter(|n| !n.trim().is_empty() && !starts_block(n)) {
                    join(&mut text, n);
                    i += 1;
                }
                doc.blocks.push(Block::new(Kind::Text, Rich::from_md(text.trim_end())));
            }
        }
        if doc.blocks.is_empty() {
            doc.blocks.push(Block::empty());
        }
        doc
    }

    pub fn to_md(&self) -> String {
        let mut out = String::new();
        if self.bookmarked || !self.front.is_empty() {
            out.push_str("---\n");
            for l in &self.front {
                out.push_str(l);
                out.push('\n');
            }
            if self.bookmarked {
                out.push_str("bookmarked: true\n");
            }
            out.push_str("---\n");
        }
        let first = self.first();
        let last = self.blocks.iter().rposition(|b| b.kind != Kind::Text || !b.text.is_empty()).map_or(0, |i| i + 1).max(first);
        for (i, b) in self.blocks[..last].iter().enumerate().skip(first) {
            if i > first {
                // A list of another kind is another list.
                let kind = |k: &Kind| std::mem::discriminant(k);
                let same = b.indent > 0 || self.blocks[..i].iter().rev().find(|x| x.indent == 0).is_some_and(|x| kind(&x.kind) == kind(&b.kind));
                out.push_str(if b.kind.is_list() && self.blocks[i - 1].kind.is_list() && same { "\n" } else { "\n\n" });
            }
            let pad = "    ".repeat(b.indent as usize);
            let text = || b.text.to_md().replace('\n', &format!("\n{pad}  "));
            match &b.kind {
                Kind::Title => {}
                Kind::Text => {
                    let t = b.text.to_md();
                    if starts_block(&t) || t.starts_with(['<', ' ']) {
                        // "1. " and "- " typed as text stay text.
                        let n = if t.starts_with(|c: char| c.is_ascii_digit()) { t.bytes().take_while(u8::is_ascii_digit).count() } else { 0 };
                        out.push_str(&t[..n]);
                        out.push('\\');
                        out.push_str(&t[n..]);
                    } else {
                        out.push_str(&t);
                    }
                }
                Kind::Heading(n) => out.push_str(&format!("{} {}", "#".repeat(*n as usize), b.text.to_md().replace("\\\n", " "))),
                Kind::Todo(on) => out.push_str(&format!("{pad}- [{}] {}", if *on { 'x' } else { ' ' }, text())),
                Kind::Bullet => out.push_str(&format!("{pad}- {}", text())),
                Kind::Number => out.push_str(&format!("{pad}{}. {}", self.number(i), text())),
                Kind::Quote => out.push_str(&format!("> {}", b.text.to_md().replace('\n', "\n> "))),
                Kind::Code(lang) => {
                    let fence = if b.text.text.contains("```") { "````" } else { "```" };
                    out.push_str(&format!("{fence}{lang}\n{}\n{fence}", b.text.text));
                }
                Kind::Raw => out.push_str(&b.text.text),
                Kind::Rule => out.push_str("---"),
                Kind::Picture(src) if src.contains([' ', '(', ')']) => out.push_str(&format!("![{}](<{src}>)", b.text.text)),
                Kind::Picture(src) => out.push_str(&format!("![{}]({src})", b.text.text)),
                Kind::Board(board) => out.push_str(&format!("```board\n{}\n```", board.to_text())),
            }
        }
        out.push('\n');
        out
    }

    /// Where what's written starts: after the title, when it's on the page.
    pub fn first(&self) -> usize {
        self.blocks.first().is_some_and(|b| b.kind == Kind::Title) as usize
    }

    /// There's always a line to write on.
    pub fn fill(&mut self) {
        if self.blocks.len() == self.first() {
            self.blocks.push(Block::empty());
        }
    }

    /// The number a numbered item shows: its place among those beside it.
    pub fn number(&self, ix: usize) -> usize {
        let me = self.blocks[ix].indent;
        1 + self.blocks[..ix].iter().rev().take_while(|b| b.kind.is_list() && (b.indent > me || (b.indent == me && b.kind == Kind::Number))).filter(|b| b.indent == me).count()
    }

    /// The block and what's under it in the list.
    pub fn family(&self, ix: usize) -> std::ops::Range<usize> {
        let me = &self.blocks[ix];
        let n = if me.kind.is_list() { self.blocks[ix + 1..].iter().take_while(|b| b.kind.is_list() && b.indent > me.indent).count() } else { 0 };
        ix..ix + 1 + n
    }

    pub fn todos(&self) -> (usize, usize) {
        self.blocks.iter().fold((0, 0), |(d, n), b| match b.kind {
            Kind::Todo(on) => (d + on as usize, n + 1),
            _ => (d, n),
        })
    }
}

/// A line that goes on from the one above: on its own line only when that one ends in `\`.
fn join(text: &mut String, next: &str) {
    if text.ends_with('\\') || text.ends_with("  ") {
        let keep = text.trim_end_matches([' ', '\\']).len();
        text.truncate(keep);
        text.push_str("\\\n");
    } else {
        text.push(' ');
    }
    text.push_str(next.trim());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_kept_as_ordinary_markdown() {
        let md = "---\ntags: a\nbookmarked: true\n---\n# Plan\n\nSome **text**\\\non two lines\n\n- [ ] first\n- [x] second\n    - under it\n\n1. one\n2. two\n    1. inner\n3. three\n\n> said\n\n```rust\nfn main() {}\n\n// end\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n\n![a shelf](assets/shelf.png)\n\nend\n";
        let d = Doc::from_md(md);
        assert_eq!(d.to_md(), md);
        assert!(d.bookmarked);
        assert_eq!(d.todos(), (1, 2));
        assert_eq!(glance(md), (true, 1, 2));
        assert_eq!(d.blocks[2].kind, Kind::Todo(false));
        assert_eq!(d.blocks[4].indent, 1);
    }

    #[test]
    fn empty_lines_and_typed_signs_come_back() {
        let mut d = Doc::default();
        d.blocks = ["a", "", "", "- not a list", "1. nor this", "# nor this", "b"].map(|t| Block::new(Kind::Text, Rich::plain(t))).into();
        let again = Doc::from_md(&d.to_md());
        assert_eq!(again.blocks, d.blocks, "{}", d.to_md());
        // Written elsewhere: lines that go on are one paragraph, `*` lists are lists.
        let d = Doc::from_md("one\ntwo\n* x\n  more\n* y\n");
        assert_eq!(d.blocks.iter().map(|b| b.text.text.as_str()).collect::<Vec<_>>(), ["one two", "x more", "y"]);
    }

    #[test]
    fn numbers_follow_the_order() {
        let d = Doc::from_md("1. a\n1. b\n    - c\n1. d\n\ntext\n\n5. e\n");
        assert_eq!([0, 1, 3, 5].map(|i| d.number(i)), [1, 2, 3, 1]);
        assert_eq!(d.family(1), 1..3);
    }
}
