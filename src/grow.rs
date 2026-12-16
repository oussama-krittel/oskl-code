//! Grow the selection by code structure (⌃⇧⌘→): the word, then what the syntax tree says
//! encloses it (a string's text and the string, an argument list's insides and the list, a
//! block's insides and the block, the function…), up to the whole file. Without a grammar the
//! brackets around it stand in for the tree. Shrinking (⌃⇧⌘←) is the editor putting back what
//! each step replaced.

use crate::buffer::{Buffer, Sel};
use crate::highlight::{self, Lang};
use std::ops::Range;
use tree_sitter::{Node, Tree};

// shortcut: past this size only the word and the whole file are steps (parsing runs on the UI thread), upgrade by parsing in the background.
const MAX_BYTES: usize = 1_500_000;

/// Grows every cursor's selection one step; whether any changed.
pub fn grow(b: &mut Buffer, lang: Option<Lang>) -> bool {
    let text = b.text();
    let tree = lang.filter(|_| text.len() <= MAX_BYTES).and_then(highlight::grammar).and_then(|g| {
        let mut p = tree_sitter::Parser::new();
        p.set_language(&g).ok()?;
        p.parse(&text, None)
    });
    let step = |s: Sel| {
        let r = s.range();
        let bytes = b.rope.char_to_byte(r.start)..b.rope.char_to_byte(r.end);
        next(b, &text, tree.as_ref(), bytes).map_or(s, |n| Sel { anchor: b.rope.byte_to_char(n.start), head: b.rope.byte_to_char(n.end) })
    };
    let main = step(b.sel);
    let extra: Vec<Sel> = b.extra.iter().map(|s| step(*s)).collect();
    let changed = main != b.sel || extra != b.extra;
    b.sel = main;
    b.extra = extra;
    b.merge_cursors();
    changed
}

/// The smallest range around `r` (bytes) that is bigger than it.
fn next(b: &Buffer, text: &str, tree: Option<&Tree>, r: Range<usize>) -> Option<Range<usize>> {
    let mut steps: Vec<Range<usize>> = Vec::new();
    // The word under the cursor, or the one it just passed.
    let p = b.rope.byte_to_char(r.start);
    let word = [p, p.saturating_sub(1)]
        .into_iter()
        .map(|p| b.word_range_at(p))
        .find(|w| b.char_at(w.start).is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$'));
    steps.extend(word.map(|w| b.rope.char_to_byte(w.start)..b.rope.char_to_byte(w.end)));
    if let Some(tree) = tree {
        let mut node = tree.root_node().descendant_for_byte_range(r.start, r.end);
        while let Some(n) = node {
            steps.extend(inside(text, n));
            steps.push(n.byte_range());
            node = n.parent();
        }
    } else if text.len() <= MAX_BYTES {
        steps.extend(brackets(text, &r));
    }
    steps.push(0..text.len());
    steps.into_iter().find(|s| s.start <= r.start && s.end >= r.end && *s != r)
}

/// What is between a node's own brackets or quotes ("(a, b)" → "a, b").
fn inside(text: &str, node: Node) -> Option<Range<usize>> {
    let n = node.child_count();
    let (open, close) = (node.child(0)?, node.child(n.checked_sub(1)?)?);
    if n < 2 {
        return None;
    }
    let pair = (text.get(open.byte_range())?, text.get(close.byte_range())?);
    let quoted = matches!(pair, ("\"", "\"") | ("'", "'") | ("`", "`"));
    if !quoted && !matches!(pair, ("(", ")") | ("[", "]") | ("{", "}")) {
        return None;
    }
    let range = open.end_byte()..close.start_byte();
    if quoted { Some(range).filter(|r| !r.is_empty()) } else { trimmed(text, range) }
}

fn trimmed(text: &str, r: Range<usize>) -> Option<Range<usize>> {
    let s = text.get(r.clone())?;
    let t = s.trim();
    let start = r.start + s.len() - s.trim_start().len();
    (!t.is_empty()).then(|| start..start + t.len())
}

/// Without a grammar: the insides of each pair of brackets around `r`, and the pair, going out.
// shortcut: quotes and comments aren't skipped, so a bracket inside a string can pair with the wrong one; upgrade by lexing strings first.
fn brackets(text: &str, r: &Range<usize>) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let (mut out, mut from) = (Vec::new(), r.start);
    while let Some(open) = (0..from).rev().try_fold(0usize, |depth, i| match b[i] {
        b')' | b']' | b'}' => Ok(depth + 1),
        b'(' | b'[' | b'{' if depth == 0 => Err(i),
        b'(' | b'[' | b'{' => Ok(depth - 1),
        _ => Ok(depth),
    }).err() {
        from = open;
        let close = (open + 1..b.len()).try_fold(0usize, |depth, i| match b[i] {
            b'(' | b'[' | b'{' => Ok(depth + 1),
            b')' | b']' | b'}' if depth == 0 => Err(i),
            b')' | b']' | b'}' => Ok(depth - 1),
            _ => Ok(depth),
        }).err();
        if let Some(close) = close.filter(|c| *c >= r.end) {
            out.extend(trimmed(text, open + 1..close));
            out.push(open..close + 1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the selection is after each press, from a cursor after `at`.
    fn steps(src: &str, at: &str, lang: Option<Lang>) -> Vec<String> {
        let mut b = Buffer::new(src);
        b.sel = Sel::at(src.find(at).unwrap() + at.len());
        let mut out = Vec::new();
        while grow(&mut b, lang) {
            out.push(b.slice(b.sel.range()));
        }
        out
    }

    #[test]
    fn grows_by_brackets_without_a_grammar() {
        assert_eq!(steps("a(b[c d])", "c", None), ["c", "c d", "[c d]", "b[c d]", "(b[c d])", "a(b[c d])"]);
    }

    #[test]
    fn grows_by_the_syntax_tree() {
        let src = "fn f() { g(1, \"ab cd\"); }";
        let s = steps(src, "c", Some(Lang::Rust));
        assert_eq!(&s[..5], ["cd", "ab cd", "\"ab cd\"", "1, \"ab cd\"", "(1, \"ab cd\")"]);
        assert!(s.contains(&"g(1, \"ab cd\");".to_string()) && s.contains(&"g(1, \"ab cd\")".to_string()));
        assert_eq!(s.last().unwrap(), src);
    }

    #[test]
    fn every_cursor_grows() {
        let mut b = Buffer::new("(a) (b)");
        b.sel = Sel::at(2);
        b.extra = vec![Sel::at(6)];
        assert!(grow(&mut b, None) && grow(&mut b, None));
        let got: Vec<String> = b.all_sels().iter().map(|s| b.slice(s.range())).collect();
        assert_eq!(got, ["(a)", "(b)"]);
    }
}
