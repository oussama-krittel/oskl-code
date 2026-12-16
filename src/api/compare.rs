//! A line-by-line comparison of two response bodies.

use similar::{ChangeTag, TextDiff};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Same,
    Added,
    Removed,
    /// "… 12 unchanged lines": what was folded away.
    Folded(usize),
}

/// The lines that differ, with `context` unchanged lines around each change and the rest folded.
pub fn lines(old: &str, new: &str, context: usize) -> Vec<(Mark, String)> {
    let all: Vec<(Mark, String)> = TextDiff::from_lines(old, new)
        .iter_all_changes()
        .map(|c| {
            let mark = match c.tag() {
                ChangeTag::Equal => Mark::Same,
                ChangeTag::Insert => Mark::Added,
                ChangeTag::Delete => Mark::Removed,
            };
            (mark, c.value().trim_end_matches(['\n', '\r']).to_string())
        })
        .collect();
    // Which unchanged lines are close enough to a change to stay.
    let near: Vec<bool> = (0..all.len()).map(|i| all[i.saturating_sub(context)..(i + context + 1).min(all.len())].iter().any(|(m, _)| *m != Mark::Same)).collect();
    let mut out: Vec<(Mark, String)> = Vec::new();
    for (i, line) in all.into_iter().enumerate() {
        if line.0 != Mark::Same || near[i] {
            out.push(line);
        } else if let Some((Mark::Folded(n), _)) = out.last_mut() {
            *n += 1;
        } else {
            out.push((Mark::Folded(1), String::new()));
        }
    }
    out
}

/// How many lines were added and removed.
pub fn counts(diff: &[(Mark, String)]) -> (usize, usize) {
    (diff.iter().filter(|(m, _)| *m == Mark::Added).count(), diff.iter().filter(|(m, _)| *m == Mark::Removed).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changed_shows_with_a_little_around_it() {
        let old: String = (1..=20).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 10\n", "line ten\n");
        let d = lines(&old, &new, 2);
        let marks: Vec<Mark> = d.iter().map(|(m, _)| *m).collect();
        assert_eq!(marks, [Mark::Folded(7), Mark::Same, Mark::Same, Mark::Removed, Mark::Added, Mark::Same, Mark::Same, Mark::Folded(8)]);
        assert_eq!(counts(&d), (1, 1));
        assert_eq!(d[4].1, "line ten");
        assert_eq!(counts(&lines("a\n", "a\n", 2)), (0, 0), "nothing differs");
    }
}
