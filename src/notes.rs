//! Notes: pages of text, to-dos, lists and diagrams, kept as Markdown files outside the
//! repositories (`~/.config/oskl/notes`): some for each project, some for everywhere; one per day
//! or in folders.

pub mod board;
mod board_ui;
pub(crate) mod clip;
pub mod doc;
pub mod files;
pub mod page;
pub mod panel;
pub mod rich;

use std::path::{Path, PathBuf};

/// What the list and an open note ask of the workspace, and tell each other.
#[derive(Clone, Debug)]
pub enum NoteEvent {
    /// Show a note.
    Open(PathBuf),
    /// Show a file of the project.
    OpenFile(PathBuf),
    /// Files changed: the list reads them again.
    Changed,
    Moved { from: PathBuf, to: PathBuf },
    /// To the Trash: its tab closes.
    Gone(PathBuf),
    Say(String, bool),
}

/// The folder every note is under.
pub fn base() -> PathBuf {
    #[cfg(test)]
    {
        // Each test has its own.
        let id = format!("{:?}", std::thread::current().id()).replace(|c: char| !c.is_ascii_alphanumeric(), "");
        std::env::temp_dir().join(format!("oskl-notes-{}-{id}", std::process::id()))
    }
    #[cfg(not(test))]
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join(".config/oskl/notes")
}

/// The notes that belong to no project.
pub fn everywhere() -> PathBuf {
    base().join("everywhere")
}

/// A project's notes, by where it is.
pub fn of_project(root: &Path) -> PathBuf {
    base().join("projects").join(project_folder(root))
}

/// The name of that folder.
pub fn project_folder(root: &Path) -> String {
    let name: String = root.to_string_lossy().chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' }).collect();
    name.trim_matches('_').to_string()
}

/// The folder of notes (a project's, or the ones for everywhere) a note is in.
pub fn home_of(note: &Path) -> PathBuf {
    let b = base();
    let depth = if note.starts_with(b.join("projects")) { 2 } else { 1 };
    match note.strip_prefix(&b) {
        Ok(rel) => b.join(rel.iter().take(depth).collect::<PathBuf>()),
        Err(_) => note.parent().unwrap_or(note).to_path_buf(),
    }
}

pub fn is_note(p: &Path) -> bool {
    p.starts_with(base()) && p.extension().is_some_and(|e| e == "md")
}

pub fn name(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

const DAYS: &str = "Days";

/// Today's note, in a set of notes.
pub fn day(home: &Path, on: chrono::NaiveDate) -> PathBuf {
    home.join(DAYS).join(format!("{}.md", on.format("%Y-%m-%d")))
}

pub fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

/// The day a note is for.
pub fn day_of(p: &Path) -> Option<chrono::NaiveDate> {
    (p.parent()?.file_name()? == DAYS).then(|| chrono::NaiveDate::parse_from_str(&name(p), "%Y-%m-%d").ok()).flatten()
}

/// "Wednesday 23 December 2026", or "Today", "Yesterday" for the list.
pub fn day_label(d: chrono::NaiveDate, short: bool) -> String {
    let ago = (today() - d).num_days();
    match ago {
        0 if short => "Today".into(),
        1 if short => "Yesterday".into(),
        -1 if short => "Tomorrow".into(),
        _ if short && d.format("%Y").to_string() == today().format("%Y").to_string() => d.format("%a %-d %b").to_string(),
        _ if short => d.format("%-d %b %Y").to_string(),
        _ => d.format("%A %-d %B %Y").to_string(),
    }
}

/// A name a file can have.
pub fn clean_name(s: &str) -> String {
    let s: String = s.trim().chars().map(|c| if matches!(c, '/' | ':' | '\\' | '\n' | '|' | '[' | ']' | '#') { '-' } else { c }).take(120).collect();
    s.trim_start_matches('.').trim().to_string()
}

/// `dir/name.md`, or `name 2`, `name 3`… when it's taken.
pub fn free(dir: &Path, name: &str, ext: &str) -> PathBuf {
    (1..).map(|n| dir.join(if n == 1 { format!("{name}{ext}") } else { format!("{name} {n}{ext}") })).find(|p| !p.exists()).expect("some name is free")
}

pub fn write(p: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    // Whole or not at all: never half a note.
    let tmp = p.with_extension("md.part");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, p)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub folder: bool,
    pub depth: usize,
    pub bookmarked: bool,
    pub done: usize,
    pub todos: usize,
    /// Nothing is written on it.
    pub blank: bool,
    /// The first line found that has the words searched for.
    pub line: String,
}

/// Folders (first) and notes, each under its folder. With words to find: only the notes that have them all.
pub fn list(home: &Path, words: &str) -> Vec<Entry> {
    fn walk(dir: &Path, depth: usize, words: &[String], out: &mut Vec<Entry>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut all: Vec<(bool, String, PathBuf)> = rd
            .flatten()
            .map(|e| (e.path().is_dir(), e.file_name().to_string_lossy().to_lowercase(), e.path()))
            .filter(|(d, n, p)| !n.starts_with('.') && if *d { n != "assets" } else { p.extension().is_some_and(|e| e == "md") })
            .collect();
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (folder, _, path) in all {
            let mut e = Entry { path: path.clone(), folder, depth, bookmarked: false, done: 0, todos: 0, blank: false, line: String::new() };
            if folder {
                if words.is_empty() {
                    out.push(e);
                }
                walk(&path, depth + 1, words, out);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            if !words.is_empty() {
                let (low, title) = (text.to_lowercase(), name(&path).to_lowercase());
                if !words.iter().all(|w| low.contains(w) || title.contains(w)) {
                    continue;
                }
                let hit = text.lines().filter(|l| !l.starts_with('{')).find(|l| words.iter().any(|w| l.to_lowercase().contains(w)));
                e.line = hit.map(|l| rich::Rich::from_md(l.trim().trim_start_matches(['#', '>', '-', ' '])).text).unwrap_or_default();
                e.depth = 0;
            }
            (e.bookmarked, e.done, e.todos) = doc::glance(&text);
            e.blank = doc::blank(&text);
            out.push(e);
        }
    }
    let words: Vec<String> = words.to_lowercase().split_whitespace().map(String::from).collect();
    let mut out = Vec::new();
    walk(home, 0, &words, &mut out);
    out
}

/// Moves or renames a note or a folder; the links to a renamed note follow it.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    // "ideas" to "Ideas" is the same file here.
    if to.exists() && from.to_string_lossy().to_lowercase() != to.to_string_lossy().to_lowercase() {
        return Err(std::io::Error::other("There's already one with that name"));
    }
    std::fs::rename(from, to)?;
    let (old, new) = (name(from), name(to));
    if to.is_file() && old != new {
        for e in list(&home_of(to), "").into_iter().filter(|e| !e.folder) {
            if let Ok(t) = std::fs::read_to_string(&e.path) {
                let n = t.replace(&format!("[[{old}]]"), &format!("[[{new}]]")).replace(&format!("[[{old}|"), &format!("[[{new}|"));
                if n != t {
                    write(&e.path, &n)?;
                }
            }
        }
    }
    // Its pictures are beside it.
    if to.is_file() && from.parent() != to.parent() {
        let (a, b) = (from.parent().unwrap_or(from).join("assets"), to.parent().unwrap_or(to).join("assets"));
        let text = std::fs::read_to_string(to).unwrap_or_default();
        for f in std::fs::read_dir(&a).into_iter().flatten().flatten() {
            if text.contains(&format!("assets/{}", f.file_name().to_string_lossy())) && !b.join(f.file_name()).exists() {
                std::fs::create_dir_all(&b)?;
                std::fs::copy(f.path(), b.join(f.file_name()))?;
            }
        }
    }
    Ok(())
}

/// The note called `name`: the one nearest to `from` when there are several.
pub fn find(from: &Path, wanted: &str) -> Option<PathBuf> {
    let same = |p: &Path| name(p).to_lowercase() == wanted.trim().to_lowercase();
    let here = home_of(from);
    let mut found: Vec<PathBuf> = [here.clone(), everywhere()].iter().take(if here == everywhere() { 1 } else { 2 }).flat_map(|h| list(h, "")).filter(|e| !e.folder && same(&e.path)).map(|e| e.path).collect();
    found.sort_by_key(|p| (p.parent() != from.parent(), !p.starts_with(&here)));
    found.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_listed_found_and_renamed_with_their_links() {
        let home = of_project(Path::new("/work/bookshelf"));
        assert!(!home.starts_with("/work"));
        write(&home.join("Plan.md"), "---\nbookmarked: true\n---\n- [x] shelves\n- [ ] labels, see [[Ideas]]\n").unwrap();
        write(&home.join("Design/Ideas.md"), "A **blue** shelf\n").unwrap();
        write(&day(&home, today()), "- [ ] now\n").unwrap();
        let l = list(&home, "");
        let shown: Vec<_> = l.iter().map(|e| format!("{}{}", "  ".repeat(e.depth), name(&e.path))).collect();
        assert_eq!(shown[0], "Days");
        assert_eq!(shown[2..], ["Design", "  Ideas", "Plan"]);
        let plan = l.iter().find(|e| name(&e.path) == "Plan").unwrap();
        assert!(plan.bookmarked && (plan.done, plan.todos) == (1, 2));
        let hits = list(&home, "blue shelf");
        assert_eq!((hits.len(), hits[0].line.as_str()), (1, "A blue shelf"));
        assert_eq!(home_of(&hits[0].path), home);
        assert_eq!(find(&plan.path, "ideas"), Some(home.join("Design/Ideas.md")));
        rename(&home.join("Design/Ideas.md"), &home.join("Design/Colors.md")).unwrap();
        assert!(std::fs::read_to_string(&plan.path).unwrap().contains("[[Colors]]"));
        assert!(rename(&home.join("Design/Colors.md"), &home.join("Plan.md")).is_err(), "never over another");
        assert_eq!(day_of(&day(&home, today())), Some(today()));
        std::fs::remove_dir_all(base()).ok();
    }
}
