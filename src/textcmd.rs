//! Text commands (`:sort`, `:upper`, `:snake`… and the same in ⌘P): line commands work on the
//! lines the selection touches (the whole file with no selection), case commands on each
//! selection (the word under the cursor with none). One undo step each.

use crate::buffer::{Buffer, EditKind, Sel};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    Sort,
    Unique,
    Reverse,
    Join,
    Trim,
    Upper,
    Lower,
    Title,
    Camel,
    Snake,
    Kebab,
    Pascal,
}

pub fn parse(name: &str) -> Option<Cmd> {
    Some(match name {
        "sort" => Cmd::Sort,
        "uniq" | "unique" => Cmd::Unique,
        "reverse" | "rev" => Cmd::Reverse,
        "join" => Cmd::Join,
        "trim" => Cmd::Trim,
        "upper" => Cmd::Upper,
        "lower" => Cmd::Lower,
        "title" => Cmd::Title,
        "camel" => Cmd::Camel,
        "snake" => Cmd::Snake,
        "kebab" => Cmd::Kebab,
        "pascal" => Cmd::Pascal,
        _ => return None,
    })
}

/// Runs a command on the buffer as one undo step.
pub fn run(b: &mut Buffer, cmd: Cmd) {
    if matches!(cmd, Cmd::Sort | Cmd::Unique | Cmd::Reverse | Cmd::Join | Cmd::Trim) {
        b.single_cursor();
        lines(b, cmd);
    } else {
        b.each_cursor(false, |b| case(b, cmd));
    }
}

fn lines(b: &mut Buffer, cmd: Cmd) {
    let last = b.line_count() - 1;
    let (a, mut z) = if b.sel.is_empty() { (0, last) } else { b.selected_rows() };
    // The empty "line" after a final newline isn't one to sort or join.
    if z == last && z > a && b.line_len(z) == 0 {
        z -= 1;
    }
    let old: Vec<String> = (a..=z).map(|r| b.line(r)).collect();
    let new: Vec<String> = match cmd {
        Cmd::Sort => {
            let mut v = old.clone();
            v.sort();
            v
        }
        Cmd::Unique => {
            let mut seen = HashSet::new();
            old.iter().filter(|l| seen.insert(l.as_str())).cloned().collect()
        }
        Cmd::Reverse => old.iter().rev().cloned().collect(),
        Cmd::Join => {
            let mut out = String::new();
            for l in old.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(l);
            }
            vec![out]
        }
        _ => old.iter().map(|l| l.trim_end_matches([' ', '\t']).to_string()).collect(),
    };
    if new == old {
        return;
    }
    let start = b.line_start(a);
    let range = start..b.line_start(z) + b.line_len(z);
    let text = new.join("\n");
    let end = start + text.chars().count();
    // A selection stays selected (the new lines); a cursor stays where it was.
    let sel = if b.sel.is_empty() { Sel::at(b.sel.head.min(end)) } else { Sel { anchor: start, head: end } };
    b.replace(range, &text, Some(sel), EditKind::Other);
}

fn case(b: &mut Buffer, cmd: Cmd) {
    let s = b.sel;
    let r = if s.is_empty() { b.word_range_at(s.head) } else { s.range() };
    let old = b.slice(r.clone());
    // A cursor between punctuation has no word to change.
    if old.is_empty() || (s.is_empty() && !old.chars().next().is_some_and(is_word)) {
        return;
    }
    let new = convert(cmd, &old);
    if new == old {
        return;
    }
    let n = new.chars().count();
    let sel = if s.is_empty() {
        Sel::at(r.start + (s.head - r.start).min(n))
    } else if s.anchor <= s.head {
        Sel { anchor: r.start, head: r.start + n }
    } else {
        Sel { anchor: r.start + n, head: r.start }
    };
    b.replace(r, &new, Some(sel), EditKind::Other);
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn capitalize(w: &str) -> String {
    let mut c = w.chars();
    c.next().map(|f| f.to_uppercase().chain(c.flat_map(|c| c.to_lowercase())).collect()).unwrap_or_default()
}

/// "fooBar", "foo_bar", "HTTPServer", "foo-bar" → foo, Bar…: split on anything that isn't a
/// letter or digit, and where lower case meets upper case.
fn words(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let prev = i.checked_sub(1).map(|p| chars[p]).filter(|p| p.is_alphanumeric());
        let next = chars.get(i + 1);
        let boundary = c.is_uppercase()
            && prev.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit() || (p.is_uppercase() && next.is_some_and(|n| n.is_lowercase())));
        if boundary && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The text in the case a command asks for.
pub fn convert(cmd: Cmd, s: &str) -> String {
    match cmd {
        Cmd::Upper => s.to_uppercase(),
        Cmd::Lower => s.to_lowercase(),
        Cmd::Title => {
            let mut prev = ' ';
            s.chars()
                .flat_map(|c| {
                    let out: Vec<char> = if prev.is_alphanumeric() || prev == '\'' { c.to_lowercase().collect() } else { c.to_uppercase().collect() };
                    prev = c;
                    out
                })
                .collect()
        }
        Cmd::Camel | Cmd::Snake | Cmd::Kebab | Cmd::Pascal => {
            let w = words(s);
            if w.is_empty() {
                return s.to_string();
            }
            // A name keeps the _ or $ it starts with and the _ it ends with.
            let lead: String = s.chars().take_while(|c| *c == '_' || *c == '$').collect();
            let trail: String = s.chars().rev().take_while(|c| *c == '_').collect();
            let body = match cmd {
                Cmd::Snake => w.iter().map(|w| w.to_lowercase()).collect::<Vec<_>>().join("_"),
                Cmd::Kebab => w.iter().map(|w| w.to_lowercase()).collect::<Vec<_>>().join("-"),
                Cmd::Pascal => w.iter().map(|w| capitalize(w)).collect(),
                _ => w.iter().enumerate().map(|(i, w)| if i == 0 { w.to_lowercase() } else { capitalize(w) }).collect(),
            };
            format!("{lead}{body}{trail}")
        }
        _ => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_between_cases() {
        for (cmd, want) in [
            (Cmd::Camel, "httpServerV2"),
            (Cmd::Pascal, "HttpServerV2"),
            (Cmd::Snake, "http_server_v2"),
            (Cmd::Kebab, "http-server-v2"),
        ] {
            assert_eq!(convert(cmd, "HTTPServer_v2"), want);
            assert_eq!(convert(cmd, "http server v2"), want);
        }
        assert_eq!(convert(Cmd::Snake, "_privateName"), "_private_name");
        assert_eq!(convert(Cmd::Title, "don't PANIC, ok"), "Don't Panic, Ok");
    }

    #[test]
    fn line_commands_take_the_selected_lines_or_the_file() {
        let mut b = Buffer::new("c\na\nb\na\n");
        run(&mut b, Cmd::Sort);
        assert_eq!(b.text(), "a\na\nb\nc\n");
        run(&mut b, Cmd::Unique);
        assert_eq!(b.text(), "a\nb\nc\n");
        b.sel = Sel { anchor: 2, head: 5 }; // "b\nc"
        run(&mut b, Cmd::Reverse);
        assert_eq!(b.text(), "a\nc\nb\n");
        b.undo();
        assert_eq!(b.text(), "a\nb\nc\n");
        b.sel = Sel::at(0);
        run(&mut b, Cmd::Join);
        assert_eq!(b.text(), "a b c\n");
    }

    #[test]
    fn case_commands_change_every_cursor_in_one_undo_step() {
        let mut b = Buffer::new("fooBar x\nbazQux");
        b.sel = Sel::at(2);
        b.extra = vec![Sel::at(11)];
        run(&mut b, Cmd::Snake);
        assert_eq!(b.text(), "foo_bar x\nbaz_qux");
        assert_eq!(b.all_sels().len(), 2);
        b.undo();
        assert_eq!(b.text(), "fooBar x\nbazQux");
    }
}
