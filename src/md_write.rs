//! Writing helpers for Markdown files: ⌘B / ⌘I, moving between table cells (and lining the table
//! up), names for pasted pictures. Edits on a buffer; the editor only calls them.

use crate::buffer::{Buffer, EditKind, Sel};
use std::path::{Path, PathBuf};

/// ⌘B / ⌘I: wraps the selection (or the word at the cursor) in `mark`, or takes the mark off when
/// it's there already. With nothing to wrap, an empty pair with the cursor between.
pub fn toggle_mark(b: &mut Buffer, mark: &str) {
    let m = mark.chars().count();
    let mut r = b.sel.range();
    if r.is_empty() {
        r = b.word_range_at(b.sel.head);
        if !b.slice(r.clone()).starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            let at = b.sel.head;
            return b.replace(at..at, &format!("{mark}{mark}"), Some(Sel::at(at + m)), EditKind::Other);
        }
    }
    let text = b.slice(r.clone());
    let n = text.chars().count();
    let (start, end) = (r.start, r.end);
    if n >= 2 * m && text.starts_with(mark) && text.ends_with(mark) {
        let inner: String = text.chars().skip(m).take(n - 2 * m).collect();
        b.replace(r, &inner, Some(Sel { anchor: start, head: start + n - 2 * m }), EditKind::Other);
    } else if start >= m && b.slice(start - m..start) == mark && b.slice(end..(end + m).min(b.len())) == mark {
        b.replace(start - m..end + m, &text, Some(Sel { anchor: start - m, head: start - m + n }), EditKind::Other);
    } else {
        b.replace(r, &format!("{mark}{text}{mark}"), Some(Sel { anchor: start + m, head: start + m + n }), EditKind::Other);
    }
}

// ---------------------------------------------------------------- tables

/// The cells of a table row, trimmed, the outer pipes optional; `\|` stays inside its cell.
fn cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = if t.ends_with('|') && !t.ends_with("\\|") { &t[..t.len() - 1] } else { t };
    let mut out = vec![String::new()];
    let mut escaped = false;
    for c in t.chars() {
        match c {
            '|' if !escaped => out.push(String::new()),
            _ => out.last_mut().expect("one cell").push(c),
        }
        escaped = c == '\\' && !escaped;
    }
    out.into_iter().map(|c| c.trim().to_string()).collect()
}

fn is_separator(cells: &[String]) -> bool {
    !cells.is_empty() && cells.iter().all(|c| c.len() >= 1 && c.trim_matches(':').chars().all(|x| x == '-') && c.contains('-'))
}

/// The rows (first, last) of the table the row is in: lines holding a `|`, with a separator row
/// right under the first.
fn table_at(b: &Buffer, row: usize) -> Option<(usize, usize)> {
    let piped = |r: usize| b.line(r).contains('|');
    if !piped(row) {
        return None;
    }
    let (mut first, mut last) = (row, row);
    while first > 0 && piped(first - 1) {
        first -= 1;
    }
    while last + 1 < b.line_count() && piped(last + 1) {
        last += 1;
    }
    (last > first && is_separator(&cells(&b.line(first + 1)))).then_some((first, last))
}

/// Which cell a column (chars from the line's start) is in.
fn cell_at(line: &str, col: usize) -> usize {
    let lead = line.chars().take_while(|c| c.is_whitespace()).count();
    let mut escaped = false;
    let mut pipes = 0usize;
    for (i, c) in line.chars().enumerate().take(col) {
        if c == '|' && !escaped && i >= lead {
            pipes += 1;
        }
        escaped = c == '\\' && !escaped;
    }
    pipes.saturating_sub(usize::from(line.trim_start().starts_with('|')))
}

/// The rows lined up: every column as wide as its widest cell, the separator's colons kept.
/// Also each cell's end column in every row.
fn align(rows: &[Vec<String>], indent: &str) -> (Vec<String>, Vec<Vec<usize>>) {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let width = |c: usize| rows.iter().enumerate().filter(|(i, _)| *i != 1).map(|(_, r)| r.get(c).map_or(0, |s| s.chars().count())).max().unwrap_or(0).max(3);
    let widths: Vec<usize> = (0..cols).map(width).collect();
    let kind = |c: usize| {
        let s = rows.get(1).and_then(|r| r.get(c)).map(String::as_str).unwrap_or("");
        (s.starts_with(':'), s.ends_with(':') && s.len() > 1)
    };
    let (mut lines, mut ends) = (Vec::new(), Vec::new());
    for (i, row) in rows.iter().enumerate() {
        let mut line = format!("{indent}|");
        let mut end = Vec::new();
        for (c, w) in widths.iter().enumerate() {
            let text = row.get(c).map(String::as_str).unwrap_or("");
            let (left, right) = kind(c);
            let len = text.chars().count();
            let (cell, lead, len) = if i == 1 {
                let dashes = w - usize::from(left) - usize::from(right);
                (format!("{}{}{}", if left { ":" } else { "" }, "-".repeat(dashes), if right { ":" } else { "" }), 0, 0)
            } else {
                let pad = w - len;
                match (left, right) {
                    (false, true) => (format!("{}{text}", " ".repeat(pad)), pad, len),
                    (true, true) => (format!("{}{text}{}", " ".repeat(pad / 2), " ".repeat(pad - pad / 2)), pad / 2, len),
                    _ => (format!("{text}{}", " ".repeat(pad)), 0, len),
                }
            };
            line.push(' ');
            end.push(line.chars().count() + lead + len);
            line.push_str(&cell);
            line.push_str(" |");
        }
        lines.push(line);
        ends.push(end);
    }
    (lines, ends)
}

/// Tab / ⇧Tab in a table: lines the table's pipes up and moves to the next (previous) cell, at
/// the end of its text; Tab in the last cell adds a row. False (nothing done) outside a table.
pub fn table_tab(b: &mut Buffer, back: bool) -> bool {
    if !b.sel.is_empty() || !b.extra.is_empty() {
        return false;
    }
    let (row, col) = b.pos_to_rc(b.sel.head);
    let Some((first, last)) = table_at(b, row) else { return false };
    let indent: String = b.line(first).chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let mut rows: Vec<Vec<String>> = (first..=last).map(|r| cells(&b.line(r))).collect();
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1);
    let (at, n) = (row - first, rows.len());
    let cell = cell_at(&b.line(row), col).min(cols - 1);
    // Row 1 is the separator line: nothing to type there.
    let next = |at: usize| if at == 0 { 2 } else { at + 1 };
    let target = if back {
        match (at, cell) {
            (1, _) => (0, cols - 1),
            (0, 0) => (0, 0),
            (2, 0) => (0, cols - 1),
            (r, 0) => (r - 1, cols - 1),
            (r, c) => (r, c - 1),
        }
    } else if at != 1 && cell + 1 < cols {
        (at, cell + 1)
    } else if next(at) < n {
        (next(at), 0)
    } else {
        rows.push(vec![String::new(); cols]);
        (n, 0)
    };
    let (lines, ends) = align(&rows, &indent);
    let from = b.line_start(first);
    let to = b.line_start(last) + b.line_len(last);
    let before: usize = lines[..target.0].iter().map(|l| l.chars().count() + 1).sum();
    let place = from + before + ends[target.0][target.1];
    b.replace(from..to, &lines.join("\n"), Some(Sel::at(place)), EditKind::Other);
    true
}

// ---------------------------------------------------------------- pictures

/// The Markdown for a picture at `rel` (relative to the page): a path with spaces goes in `<>`.
pub fn image_markdown(rel: &str) -> String {
    if rel.contains([' ', '(', ')']) { format!("![](<{rel}>)") } else { format!("![]({rel})") }
}

/// A name for a pasted picture, from the date and time ("2026-12-04-163012").
pub fn stamp_name() -> String {
    chrono::Local::now().format("%Y-%m-%d-%H%M%S").to_string()
}

/// A file name in `dir` that isn't taken: `stem.ext`, then `stem-1.ext`, `stem-2.ext`…
pub fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let name = |n: usize| if n == 0 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") };
    (0..).map(|n| dir.join(name(n))).find(|p| !p.exists()).expect("some name is free")
}

pub fn is_picture(path: &Path) -> bool {
    path.extension().is_some_and(|e| matches!(e.to_string_lossy().to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "heic"))
}

/// The `assets` folder beside a page, made when it isn't there.
fn assets_for(page: &Path) -> std::io::Result<PathBuf> {
    let dir = page.parent().unwrap_or(Path::new(".")).join("assets");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// What to write in the page for a file in its `assets` folder.
fn reference(file: &Path) -> String {
    image_markdown(&format!("assets/{}", file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()))
}

/// A pasted picture's bytes saved in `assets/` beside the page, named from the date and time.
/// Returns what to write in the page.
pub fn save_picture(page: &Path, bytes: &[u8], ext: &str) -> std::io::Result<String> {
    let target = free_name(&assets_for(page)?, &stamp_name(), ext);
    std::fs::write(&target, bytes)?;
    Ok(reference(&target))
}

/// A dropped picture file copied into `assets/`, under its own name (a number added when that's
/// taken). Returns what to write in the page.
pub fn copy_picture(page: &Path, file: &Path) -> std::io::Result<String> {
    let dir = assets_for(page)?;
    // Already in there (dropped from the folder itself): no second copy.
    if file.parent() == Some(dir.as_path()) {
        return Ok(reference(file));
    }
    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(stamp_name);
    let ext = file.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| "png".into());
    let target = free_name(&dir, &stem, &ext);
    std::fs::copy(file, &target)?;
    Ok(reference(&target))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(text: &str, anchor: usize, head: usize) -> Buffer {
        let mut b = Buffer::new(text);
        b.sel = Sel { anchor, head };
        b
    }

    #[test]
    fn bold_and_italic_wrap_and_unwrap() {
        let mut b = buf("a word here", 2, 6);
        toggle_mark(&mut b, "**");
        assert_eq!(b.text(), "a **word** here");
        assert_eq!(b.slice(b.sel.range()), "word", "the word stays selected");
        toggle_mark(&mut b, "**");
        assert_eq!(b.text(), "a word here", "again takes it off");
        // The word at the cursor.
        let mut b = buf("a word here", 4, 4);
        toggle_mark(&mut b, "_");
        assert_eq!(b.text(), "a _word_ here");
        // A selection that includes the marks.
        let mut b = buf("a **word** here", 2, 10);
        toggle_mark(&mut b, "**");
        assert_eq!(b.text(), "a word here");
        // Between spaces: an empty pair with the cursor inside.
        let mut b = buf("a  b", 2, 2);
        toggle_mark(&mut b, "**");
        assert_eq!((b.text(), b.sel.head), ("a **** b".to_string(), 4));
        // Bold inside italic keeps both.
        let mut b = buf("_one_", 1, 4);
        toggle_mark(&mut b, "**");
        assert_eq!(b.text(), "_**one**_");
    }

    #[test]
    fn tab_moves_between_cells_and_lines_the_table_up() {
        let table = "| a | b |\n|---|:-:|\n| longer | x |";
        // From the header's first cell to its second: the table is lined up.
        let mut b = buf(table, 3, 3);
        assert!(table_tab(&mut b, false));
        assert_eq!(b.text(), "| a      |  b  |\n| ------ | :-: |\n| longer |  x  |");
        let (row, col) = b.pos_to_rc(b.sel.head);
        assert_eq!((row, b.line(row).chars().take(col).collect::<String>()), (0, "| a      |  b".to_string()), "at the end of the next cell's text");
        // Past the header's last cell: the first cell under the separator, never the separator.
        assert!(table_tab(&mut b, false));
        let (row, col) = b.pos_to_rc(b.sel.head);
        assert_eq!((row, col), (2, 8), "after `longer`");
        // The last cell of the last row adds a row.
        let mut b = buf("| a | b |\n|---|---|\n| 1 | 2 |", 25, 25);
        assert!(table_tab(&mut b, false));
        assert_eq!(b.line_count(), 4);
        assert_eq!(b.line(3), "|     |     |");
        assert_eq!(b.pos_to_rc(b.sel.head), (3, 1 + 1), "in the new row's first cell");
        // Back from the first cell under the separator: the header's last cell.
        let mut b = buf("| a | b |\n|---|---|\n| 1 | 2 |", 22, 22);
        assert!(table_tab(&mut b, true));
        assert_eq!(b.pos_to_rc(b.sel.head).0, 0);
        // Not in a table: a normal Tab; so for a pipe in plain text, and a selection.
        assert!(!table_tab(&mut buf("a | b\nplain", 1, 1), false));
        assert!(!table_tab(&mut buf("| a |\n|---|\n| 1 |", 2, 4), false));
        // Escaped pipes stay inside their cell.
        assert_eq!(cells("| a \\| b | c |"), ["a \\| b", "c"]);
    }

    #[test]
    fn pictures_are_named_and_written_as_markdown() {
        assert_eq!(image_markdown("assets/a.png"), "![](assets/a.png)");
        assert_eq!(image_markdown("assets/my pic.png"), "![](<assets/my pic.png>)");
        let dir = std::env::temp_dir().join(format!("oskl-md-pic-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let page = dir.join("note.md");
        let pasted = save_picture(&page, b"png", "png").unwrap();
        assert!(pasted.starts_with("![](assets/20") && pasted.ends_with(".png)"), "{pasted}");
        let src = dir.join("My shot.png");
        std::fs::write(&src, b"x").unwrap();
        assert_eq!(copy_picture(&page, &src).unwrap(), "![](<assets/My shot.png>)");
        assert_eq!(copy_picture(&page, &src).unwrap(), "![](<assets/My shot-1.png>)", "a taken name gets a number");
        assert!(dir.join("assets/My shot.png").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }
}
