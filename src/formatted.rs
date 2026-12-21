//! Putting a formatter's text in place of the one it was given: only the part that differs is
//! replaced, and the cursor stays by the same code.

use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};
use std::time::{Duration, Instant};

/// `text`'s characters that aren't spaces, and where each one is.
fn solid(text: &[char]) -> (Vec<char>, Vec<usize>) {
    text.iter().enumerate().filter(|(_, c)| !c.is_whitespace()).map(|(i, c)| (*c, i)).unzip()
}

/// Which solid character of `new` is the `i`th of `old`, and whether it really is that one (else
/// it's gone: where it was).
fn follow(old: &[char], new: &[char], i: usize) -> (usize, bool) {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if i < head {
        return (i, true);
    }
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    if old.len() - i <= tail {
        return (new.len() - (old.len() - i), true);
    }
    let ops = capture_diff_slices_deadline(Algorithm::Myers, &old[head..old.len() - tail], &new[head..new.len() - tail], Some(Instant::now() + Duration::from_millis(150)));
    for op in ops {
        let (o, w) = (op.old_range(), op.new_range());
        if o.contains(&(i - head)) {
            let into = i - head - o.start;
            return match op {
                DiffOp::Equal { .. } => (head + w.start + into, true),
                _ => (head + w.start + into.min(w.len()), into < w.len()),
            };
        }
    }
    (new.len() - tail, false)
}

/// Where the cursor at `cursor` in `old` goes in `new` (both in characters).
pub fn cursor_in(old: &str, new: &str, cursor: usize) -> usize {
    let (o, n): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let cursor = cursor.min(o.len());
    let ((os, op), (ns, np)) = (solid(&o), solid(&n));
    let before = op.partition_point(|p| *p < cursor);
    let line_end = o[cursor..].iter().take_while(|c| **c != '\n').all(|c| c.is_whitespace());
    // Right before a character, it stays right before it; else right after the one it follows.
    if before < os.len() && op[before] == cursor && !line_end && (cursor == 0 || o[cursor - 1].is_whitespace()) {
        return np.get(follow(&os, &ns, before).0).copied().unwrap_or(n.len());
    }
    let to = before.checked_sub(1).map_or(0, |last| {
        let (at, same) = follow(&os, &ns, last);
        if same { np[at] + 1 } else { at.checked_sub(1).map_or(0, |i| np[i] + 1) }
    });
    if !line_end || to == 0 {
        return to;
    }
    // At a line's end it stays there: past the semicolon or comma just added.
    let end = n[to..].iter().position(|c| *c == '\n').map_or(n.len(), |i| to + i);
    if n[to..end].iter().all(|c| matches!(c, ';' | ',')) { end } else { to }
}

/// `new` for a file still being typed in, and the cursor in it. A formatter takes away the space
/// just typed at a line's end and the empty line just opened: they stay, with the cursor after
/// them. None: there's no such place left in `new`, so this isn't the moment to format.
pub fn while_typing(old: &str, new: &str, cursor: usize) -> Option<(String, usize)> {
    let o: Vec<char> = old.chars().collect();
    let cursor = cursor.min(o.len());
    let start = o[..cursor].iter().rposition(|c| !c.is_whitespace()).map_or(0, |i| i + 1);
    let line_end = o[cursor..].iter().take_while(|c| **c != '\n').all(|c| c.is_whitespace());
    if start == cursor || !line_end {
        return Some((new.to_string(), cursor_in(old, new, cursor)));
    }
    let typed = &o[start..cursor];
    let n: Vec<char> = new.chars().collect();
    let at = if start == 0 { 0 } else { cursor_in(old, new, start) };
    let mut rest = if o[cursor..].iter().all(|c| c.is_whitespace()) {
        // The end of the file: whatever was after the cursor stays too.
        if n[at..].iter().any(|c| !c.is_whitespace()) {
            return None;
        }
        &o[cursor..]
    } else {
        &n[at..]
    };
    if rest.first().is_some_and(|c| *c != '\n') && start > 0 {
        return None;
    }
    // Empty lines the formatter kept are the ones typed: not twice.
    for _ in 0..typed.iter().filter(|c| **c == '\n').count() {
        if rest.len() < 2 || rest[0] != '\n' || rest[1] != '\n' || o[cursor..].iter().all(|c| c.is_whitespace()) {
            break;
        }
        rest = &rest[1..];
    }
    // Above the first line, the line being typed is one of its own.
    let own = if start == 0 && rest.first().is_some_and(|c| *c != '\n') { "\n" } else { "" };
    let text = format!("{}{own}{}", n[..at].iter().chain(typed).collect::<String>(), rest.iter().collect::<String>());
    Some((text, at + typed.len()))
}

/// The one stretch that differs: what to replace in `old` (in characters), and with what.
pub fn difference(old: &str, new: &str) -> (std::ops::Range<usize>, String) {
    let (o, n): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let head = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
    let tail = o[head..].iter().rev().zip(n[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    (head..o.len() - tail, n[head..n.len() - tail].iter().collect())
}

#[cfg(test)]
mod tests {
    use super::{cursor_in, difference, while_typing};

    /// `|` is the cursor.
    fn at(text: &str) -> (String, usize) {
        (text.replacen('|', "", 1), text.chars().position(|c| c == '|').unwrap())
    }
    fn moved(old: &str, new: &str) -> String {
        let (old, c) = at(old);
        let p = cursor_in(&old, new, c);
        new.chars().take(p).chain("|".chars()).chain(new.chars().skip(p)).collect()
    }
    fn typing(old: &str, new: &str) -> Option<String> {
        let (old, c) = at(old);
        while_typing(&old, new, c).map(|(t, p)| t.chars().take(p).chain("|".chars()).chain(t.chars().skip(p)).collect())
    }

    #[test]
    fn the_cursor_stays_by_the_same_code() {
        assert_eq!(moved("const x=1|\nlet y\n", "const x = 1;\nlet y;\n"), "const x = 1;|\nlet y;\n", "past the semicolon added");
        assert_eq!(moved("a\n      |foo()\n", "a;\n  foo();\n"), "a;\n  |foo();\n");
        assert_eq!(moved("f( a,b| ,c)", "f(a, b, c);"), "f(a, b|, c);");
        assert_eq!(moved("import 'b'\nimport 'a'\nlet é=\"va|l\"\n", "import 'a';\nimport 'b';\nlet é = 'val';\n"), "import 'a';\nimport 'b';\nlet é = 'va|l';\n");
        assert_eq!(moved("|", ""), "|");
        assert_eq!(moved("a|", ""), "|");
    }

    #[test]
    fn what_is_being_typed_is_not_taken_away() {
        assert_eq!(typing("x=1\n    |\ny=2\n", "x = 1;\n\ny = 2;\n").unwrap(), "x = 1;\n    |\ny = 2;\n");
        assert_eq!(typing("x = 1;\n    |\ny = 2;\n", "x = 1;\n\ny = 2;\n").unwrap(), "x = 1;\n    |\ny = 2;\n", "again: no line more");
        assert_eq!(typing("x=1\n|", "x = 1;\n").unwrap(), "x = 1;\n|", "the end of the file");
        assert_eq!(typing("x=1\n\n\n|\n", "x = 1;\n").unwrap(), "x = 1;\n\n\n|\n");
        assert_eq!(typing("a  b\nsome words |\nc\n", "a b\nsome words\nc\n").unwrap(), "a b\nsome words |\nc\n", "a space before the next word");
        assert_eq!(typing("if (a) {\n  |\n}\n", "if (a) {\n}\n").unwrap(), "if (a) {\n  |\n}\n");
        assert_eq!(typing("f(() => {\n  |\n})\n", "f(() => {});\n"), None, "nowhere to be: another time");
        assert_eq!(typing("x=1|\n", "x = 1;\n").unwrap(), "x = 1;|\n");
        assert_eq!(typing("  |\nx=1\n", "x = 1;\n").unwrap(), "  |x = 1;\n".replace("|x", "|\nx"));
    }

    #[test]
    fn only_what_differs_is_replaced() {
        assert_eq!(difference("a\nb=1\nc\n", "a\nb = 1\nc\n"), (3..4, " = ".into()));
        assert_eq!(difference("aa", "a"), (1..2, String::new()));
        assert_eq!(difference("a", "a"), (1..1, String::new()));
    }
}
