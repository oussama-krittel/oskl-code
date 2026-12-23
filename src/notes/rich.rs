//! A line of a note as it's read: its text and how each part looks, and the same as Markdown.

use std::ops::Range;

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub mark: bool,
    pub code: bool,
    /// A web address, a file's path, or `[[a note's name]]`.
    pub link: Option<String>,
}

/// One of the looks the toolbar and the shortcuts switch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Bold,
    Italic,
    Strike,
    Mark,
    Code,
}

impl Style {
    pub fn has(&self, l: Look) -> bool {
        match l {
            Look::Bold => self.bold,
            Look::Italic => self.italic,
            Look::Strike => self.strike,
            Look::Mark => self.mark,
            Look::Code => self.code,
        }
    }

    pub fn set(&mut self, l: Look, on: bool) {
        *match l {
            Look::Bold => &mut self.bold,
            Look::Italic => &mut self.italic,
            Look::Strike => &mut self.strike,
            Look::Mark => &mut self.mark,
            Look::Code => &mut self.code,
        } = on;
    }
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Rich {
    pub text: String,
    /// Lengths in bytes, one after the other, covering the text; none is empty.
    runs: Vec<(usize, Style)>,
}

impl Rich {
    pub fn plain(text: impl Into<String>) -> Rich {
        Rich::styled(text, Style::default())
    }

    pub fn styled(text: impl Into<String>, style: Style) -> Rich {
        let text = text.into();
        let runs = if text.is_empty() { Vec::new() } else { vec![(text.len(), style)] };
        Rich { text, runs }
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn runs(&self) -> impl Iterator<Item = (Range<usize>, &Style)> {
        let mut at = 0;
        self.runs.iter().map(move |(n, s)| {
            at += n;
            (at - n..at, s)
        })
    }

    pub fn push(&mut self, other: Rich) {
        self.text.push_str(&other.text);
        self.runs.extend(other.runs);
        self.tidy();
    }

    fn tidy(&mut self) {
        let mut out: Vec<(usize, Style)> = Vec::with_capacity(self.runs.len());
        for (n, s) in self.runs.drain(..) {
            match out.last_mut() {
                _ if n == 0 => {}
                Some(l) if l.1 == s => l.0 += n,
                _ => out.push((n, s)),
            }
        }
        self.runs = out;
    }

    pub fn slice(&self, r: Range<usize>) -> Rich {
        let mut runs = Vec::new();
        for (at, s) in self.runs() {
            let (a, b) = (at.start.max(r.start), at.end.min(r.end));
            if a < b {
                runs.push((b - a, s.clone()));
            }
        }
        Rich { text: self.text[r].to_string(), runs }
    }

    pub fn splice(&mut self, r: Range<usize>, new: Rich) {
        let tail = self.slice(r.end..self.len());
        *self = self.slice(0..r.start);
        self.push(new);
        self.push(tail);
    }

    /// How what's typed at `at` looks: like what's before it. A link isn't carried on past its end.
    pub fn style_at(&self, at: usize) -> Style {
        let before = self.runs().find(|(r, _)| r.start < at && at <= r.end);
        let Some((r, s)) = before.or_else(|| self.runs().next()) else { return Style::default() };
        let mut s = s.clone();
        if at == r.end || at == 0 {
            s.link = None;
        }
        s
    }

    pub fn link_at(&self, at: usize) -> Option<(Range<usize>, String)> {
        self.runs().find(|(r, s)| r.contains(&at) && s.link.is_some()).map(|(r, s)| (r, s.link.clone().unwrap()))
    }

    /// Whether all of `r` has it.
    pub fn all(&self, r: Range<usize>, l: Look) -> bool {
        self.runs().filter(|(at, _)| at.start < r.end && r.start < at.end).all(|(_, s)| s.has(l))
    }

    pub fn restyle(&mut self, r: Range<usize>, f: impl Fn(&mut Style)) {
        let mut mid = self.slice(r.clone());
        for (_, s) in &mut mid.runs {
            f(s);
        }
        self.splice(r, mid);
    }

    // ------------------------------------------------------------ Markdown

    pub fn from_md(src: &str) -> Rich {
        let mut out = Rich::default();
        parse(src, &Style::default(), &mut out);
        out
    }

    pub fn to_md(&self) -> String {
        // Marks don't start or end on a space: `**bold **` isn't bold elsewhere.
        let mut me = self.clone();
        for l in [Look::Bold, Look::Italic, Look::Strike, Look::Mark] {
            let mut spans: Vec<Range<usize>> = Vec::new();
            for (r, s) in self.runs() {
                if s.has(l) {
                    match spans.last_mut() {
                        Some(p) if p.end == r.start => p.end = r.end,
                        _ => spans.push(r),
                    }
                }
            }
            for r in spans {
                let t = &self.text[r.clone()];
                let (a, b) = (r.start + t.len() - t.trim_start().len(), r.start + t.trim_end().len());
                if a >= b {
                    me.restyle(r, |s| s.set(l, false));
                } else {
                    me.restyle(r.start..a, |s| s.set(l, false));
                    me.restyle(b..r.end, |s| s.set(l, false));
                }
            }
        }
        let mut out = String::new();
        let mut open: Vec<Look> = Vec::new();
        const ALL: [Look; 4] = [Look::Bold, Look::Italic, Look::Strike, Look::Mark];
        let sign = |l: Look| match l {
            Look::Bold => "**",
            Look::Italic => "*",
            Look::Strike => "~~",
            Look::Mark => "==",
            Look::Code => "`",
        };
        for (r, s) in me.runs() {
            // Closed down to the first that ends here, then what goes on is opened again.
            let keep = open.iter().take_while(|l| s.has(**l)).count();
            while open.len() > keep {
                out.push_str(sign(open.pop().unwrap()));
            }
            for l in ALL {
                if s.has(l) && !open.contains(&l) {
                    out.push_str(sign(l));
                    open.push(l);
                }
            }
            let t = &me.text[r];
            let body = if s.code {
                let fence = if t.contains('`') { "``" } else { "`" };
                let pad = if t.contains('`') { " " } else { "" };
                format!("{fence}{pad}{t}{pad}{fence}")
            } else {
                escape(t)
            };
            match &s.link {
                Some(l) if note_name(l) == Some(t) => out.push_str(l),
                Some(l) if note_name(l).is_some() => out.push_str(&format!("[[{}|{t}]]", note_name(l).unwrap())),
                Some(l) if l == t && is_web(l) => out.push_str(l),
                Some(l) if l.contains([' ', '(', ')']) => out.push_str(&format!("[{body}](<{l}>)")),
                Some(l) => out.push_str(&format!("[{body}]({l})")),
                None => out.push_str(&body),
            }
        }
        while let Some(l) = open.pop() {
            out.push_str(sign(l));
        }
        out.replace('\n', "\\\n")
    }
}

/// `[[name]]` → name.
pub fn note_name(link: &str) -> Option<&str> {
    link.strip_prefix("[[")?.strip_suffix("]]")
}

pub fn is_web(s: &str) -> bool {
    (s.starts_with("https://") || s.starts_with("http://")) && s.len() > 9 && !s.contains(char::is_whitespace)
}

fn escape(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut prev = ' ';
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        let next = it.peek().copied().unwrap_or(' ');
        let needs = match c {
            '\\' | '*' | '`' | '[' => true,
            // Inside a word it's only an underscore.
            '_' => !(prev.is_alphanumeric() && next.is_alphanumeric()),
            '~' | '=' => next == c || prev == c,
            _ => false,
        };
        if needs {
            out.push('\\');
        }
        out.push(c);
        prev = c;
    }
    out
}

fn parse(src: &str, style: &Style, out: &mut Rich) {
    let mut plain = String::new();
    let mut rest = src;
    let mut prev = ' ';
    macro_rules! flush {
        () => {
            if !plain.is_empty() {
                out.push(Rich::styled(std::mem::take(&mut plain), style.clone()));
            }
        };
    }
    'next: while let Some(c) = rest.chars().next() {
        match c {
            '\\' => {
                if let Some(n) = rest[1..].chars().next().filter(|n| n.is_ascii_punctuation() || *n == '\n') {
                    plain.push(n);
                    rest = &rest[1 + n.len_utf8()..];
                    prev = n;
                    continue;
                }
            }
            '`' => {
                let n = rest.len() - rest.trim_start_matches('`').len();
                let fence = &rest[..n];
                if let Some(end) = rest[n..].find(fence) {
                    let mut t = &rest[n..n + end];
                    if t.len() > 2 && t.starts_with(' ') && t.ends_with(' ') {
                        t = &t[1..t.len() - 1];
                    }
                    flush!();
                    out.push(Rich::styled(t, Style { code: true, ..style.clone() }));
                    rest = &rest[n + end + n..];
                    prev = '`';
                    continue;
                }
            }
            '[' if rest.starts_with("[[") => {
                if let Some(end) = rest.find("]]").filter(|e| *e > 2 && !rest[2..*e].contains('\n')) {
                    let (name, shown) = rest[2..end].split_once('|').unwrap_or((&rest[2..end], &rest[2..end]));
                    flush!();
                    out.push(Rich::styled(shown, Style { link: Some(format!("[[{name}]]")), ..style.clone() }));
                    rest = &rest[end + 2..];
                    prev = ']';
                    continue;
                }
            }
            '[' if style.link.is_none() => {
                if let Some((label, url, len)) = link(rest) {
                    flush!();
                    parse(label, &Style { link: Some(url.to_string()), ..style.clone() }, out);
                    rest = &rest[len..];
                    prev = ')';
                    continue;
                }
            }
            'h' if style.link.is_none() && !prev.is_alphanumeric() => {
                let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"')).unwrap_or(rest.len());
                let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '*', '_', '~', '=']);
                if is_web(url) {
                    flush!();
                    out.push(Rich::styled(url, Style { link: Some(url.into()), ..style.clone() }));
                    rest = &rest[url.len()..];
                    prev = 'h';
                    continue;
                }
            }
            '*' | '_' | '~' | '=' => {
                for (sign, look) in [("**", Look::Bold), ("__", Look::Bold), ("~~", Look::Strike), ("==", Look::Mark), ("*", Look::Italic), ("_", Look::Italic)] {
                    let Some(after) = rest.strip_prefix(sign) else { continue };
                    let word = c == '_' && prev.is_alphanumeric();
                    if style.has(look) || word || after.starts_with(char::is_whitespace) {
                        continue;
                    }
                    if let Some(end) = closing(after, sign) {
                        flush!();
                        let mut s = style.clone();
                        s.set(look, true);
                        parse(&after[..end], &s, out);
                        rest = &after[end + sign.len()..];
                        prev = c;
                        continue 'next;
                    }
                }
            }
            _ => {}
        }
        plain.push(c);
        prev = c;
        rest = &rest[c.len_utf8()..];
    }
    flush!();
}

/// Where `sign` closes in `s`: not after a space, not escaped, not in code.
fn closing(s: &str, sign: &str) -> Option<usize> {
    let b = s.as_bytes();
    let one = sign.len() == 1;
    let mark = sign.as_bytes()[0];
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'`' => {
                if let Some(e) = s[i + 1..].find('`') {
                    i += e + 1;
                }
            }
            c if c == mark => {
                let n = b[i..].iter().take_while(|x| **x == mark).count();
                let ok = i > 0 && !b[i - 1].is_ascii_whitespace();
                if one {
                    // `*a **b** c*`: a pair inside isn't the end.
                    if n % 2 == 1 && ok && (mark != b'_' || !b.get(i + n).is_some_and(|c| c.is_ascii_alphanumeric())) {
                        return Some(i + n - 1);
                    }
                } else if n >= 2 && ok {
                    return Some(i + n - 2);
                }
                i += n - 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// `[label](url)` at the start of `s`: label, address, length.
fn link(s: &str) -> Option<(&str, &str, usize)> {
    let mut depth = 0;
    let mut esc = false;
    let mut close = None;
    for (i, c) in s.char_indices() {
        match c {
            _ if esc => esc = false,
            '\\' => esc = true,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let after = s[close + 1..].strip_prefix('(')?;
    let (url, used) = match after.strip_prefix('<') {
        Some(a) => (&a[..a.find('>')?], a.find('>')? + 3),
        None => (&after[..after.find(')')?], after.find(')')? + 1),
    };
    (close > 1 && !url.is_empty()).then_some((&s[1..close], url.split(" \"").next().unwrap_or(url), close + 2 + used))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_go_to_markdown_and_back() {
        for md in ["plain", "**bold** and *italic*", "a **b *c* d** e", "~~gone~~ ==lit== `code`", "[a page](https://example.com/x) and [[Ideas]] or [[Ideas|these]]", "see https://example.com/a, then", "snake_case_name", "\\*not\\* \\[this\\]"] {
            let r = Rich::from_md(md);
            assert_eq!(Rich::from_md(&r.to_md()), r, "{md} → {}", r.to_md());
        }
        assert_eq!(Rich::from_md("a **b** c").text, "a b c");
        assert_eq!(Rich::from_md("2 * 3 * 4").text, "2 * 3 * 4");
        assert_eq!(Rich::from_md("[[Ideas]]").to_md(), "[[Ideas]]");
        // A mark that ends on a space is written so others read it too.
        let mut r = Rich::plain("one two");
        r.restyle(0..4, |s| s.bold = true);
        assert_eq!(r.to_md(), "**one** two");
    }

    #[test]
    fn edits_keep_the_looks_around_them() {
        let mut r = Rich::from_md("a **bold** end");
        let s = r.style_at(6);
        assert!(s.bold);
        r.splice(6..6, Rich::styled("er", s));
        assert_eq!(r.to_md(), "a **bolder** end");
        r.splice(0..4, Rich::default());
        assert_eq!(r.to_md(), "**lder** end");
        assert!(r.all(0..4, Look::Bold) && !r.all(0..5, Look::Bold));
    }
}
