//! Links between Markdown files: `[[name]]` and `[[name#heading]]` find name.md anywhere in the
//! project (the nearest one), and a page lists the pages that link to it.

use regex::Regex;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The `[[…]]` around a column of a line: its range (chars, brackets included), the page's name
/// and the heading after `#`. `[[name|shown text]]` is read as `name`.
pub fn wiki_at(line: &str, col: usize) -> Option<(Range<usize>, String, Option<String>)> {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i + 1 < chars.len() {
        if chars[i] == '[' && chars[i + 1] == '[' {
            let close = (i + 2..chars.len().saturating_sub(1)).find(|&j| chars[j] == ']' && chars[j + 1] == ']')?;
            if (i..close + 2).contains(&col) {
                let inner: String = chars[i + 2..close].iter().collect();
                let target = inner.split('|').next().unwrap_or("");
                let (name, heading) = match target.split_once('#') {
                    Some((n, h)) => (n.trim(), Some(h.trim().to_string()).filter(|h| !h.is_empty())),
                    None => (target.trim(), None),
                };
                return (!name.is_empty() || heading.is_some()).then(|| (i..close + 2, name.to_string(), heading));
            }
            i = close + 2;
        } else {
            i += 1;
        }
    }
    None
}

/// The folder the project's files are listed from: the page's git repository, else its folder.
pub fn project_root(page_dir: &Path) -> PathBuf {
    page_dir.ancestors().find(|d| d.join(".git").exists()).unwrap_or(page_dir).to_path_buf()
}

type Cache = Option<(PathBuf, Instant, Arc<Vec<PathBuf>>)>;
static NOTES: Mutex<Cache> = Mutex::new(None);

/// Every Markdown file of the project (absolute paths, sorted). The list is kept for a few
/// seconds: links are clicked and typed in bursts.
pub fn notes(root: &Path) -> Arc<Vec<PathBuf>> {
    if let Some((r, at, list)) = NOTES.lock().unwrap().as_ref()
        && r == root
        && at.elapsed() < Duration::from_secs(8)
    {
        return list.clone();
    }
    let files = if root.join(".git").exists() { crate::git::list_files(root) } else { crate::repo::walk_files(root, 100_000) };
    let list: Arc<Vec<PathBuf>> = Arc::new(files.into_iter().filter(|f| crate::preview::is_markdown(Path::new(f))).map(|f| root.join(f)).filter(|p| p.is_file()).collect());
    *NOTES.lock().unwrap() = Some((root.to_path_buf(), Instant::now(), list.clone()));
    list
}

/// A page name for comparing: no `.md`, lower case.
fn key(name: &str) -> String {
    let n = name.trim().trim_start_matches("./");
    let n = n.strip_suffix(".md").or_else(|| n.strip_suffix(".markdown")).unwrap_or(n);
    n.to_lowercase()
}

/// How far apart two folders are in the tree: steps up from one (counted twice: a page next to
/// the one linking, or below it, is likelier meant than one in a folder above) plus steps down to
/// the other.
fn distance(a: &Path, b: &Path) -> usize {
    let common = a.components().zip(b.components()).take_while(|(x, y)| x == y).count();
    2 * (a.components().count() - common) + (b.components().count() - common)
}

/// The page a link names, among `notes`: the file whose name (or path's end, for `dir/name`)
/// matches, the nearest to `from_dir` when several do.
pub fn pick(notes: &[PathBuf], from_dir: &Path, name: &str) -> Option<PathBuf> {
    let want = key(name);
    if want.is_empty() {
        return None;
    }
    let suffix = format!("/{want}");
    notes
        .iter()
        .filter(|p| {
            let k = key(&crate::system::slashed(p));
            k == want || k.ends_with(&suffix)
        })
        .min_by_key(|p| (distance(from_dir, p.parent().unwrap_or(Path::new(""))), p.components().count()))
        .cloned()
}

/// The page `[[name]]` links to, seen from a page in `from_dir`.
pub fn resolve(from_dir: &Path, name: &str) -> Option<PathBuf> {
    pick(&notes(&project_root(from_dir)), from_dir, name)
}

/// A heading for comparing: letters and digits only, lower case.
fn plain(h: &str) -> String {
    h.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The row (0-based) of a heading in a page's text.
pub fn heading_row(text: &str, heading: &str) -> Option<usize> {
    let want = plain(heading);
    let mut fence = None;
    text.lines().enumerate().find_map(|(row, line)| {
        if crate::buffer::md_in_fence(line, &mut fence) {
            return None;
        }
        crate::buffer::md_heading(line).filter(|_| plain(line.trim_start_matches([' ', '#'])) == want).map(|_| row)
    })
}

/// A page's title for a list: its first heading, else its file name.
fn title(text: &str, path: &Path) -> String {
    text.lines().find(|l| crate::buffer::md_heading(l).is_some()).map(|l| l.trim_start_matches([' ', '#']).trim().to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())
}

/// Whether `text` (a page in `dir`) links to `target`: by `[[name]]` (as `name` resolves from
/// there) or by a relative link to the file.
fn links_to(text: &str, dir: &Path, target: &Path, notes: &[PathBuf], wiki: &Regex, rel: &Regex) -> bool {
    wiki.captures_iter(text).any(|c| {
        let name = c[1].split(['|', '#']).next().unwrap_or("");
        pick(notes, dir, name).is_some_and(|p| p == target)
    }) || rel.captures_iter(text).any(|c| {
        let url = c[1].split('#').next().unwrap_or("");
        !url.contains("://") && crate::system::canonical(dir.join(url.replace("%20", " "))).ok().is_some_and(|p| Some(p) == crate::system::canonical(&target).ok())
    })
}

/// The other pages of the project that link to `page`, with their titles, by name. Reads every
/// Markdown file that mentions the page's name: run it off the UI thread.
pub fn linked_from(page: &Path) -> Vec<(PathBuf, String)> {
    let Some(dir) = page.parent() else { return Vec::new() };
    let all = notes(&project_root(dir));
    let stem = key(&page.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let (wiki, rel) = (Regex::new(r"\[\[([^\[\]]+)\]\]").expect("valid"), Regex::new(r"\]\(<?([^)>\s]*\.(?:md|markdown))(?:#[^)>]*)?>?\)").expect("valid"));
    let mut out = Vec::new();
    for other in all.iter().filter(|p| p.as_path() != page) {
        let Ok(text) = std::fs::read_to_string(other) else { continue };
        if text.len() > 2_000_000 || !text.to_lowercase().contains(&stem) {
            continue;
        }
        if links_to(&text, other.parent().unwrap_or(Path::new("")), page, &all, &wiki, &rel) {
            out.push((other.clone(), title(&text, other)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wikilinks_are_read_from_a_line() {
        let line = "see [[plans/Q3]] and [[notes#Next steps|the steps]]";
        assert_eq!(wiki_at(line, 6), Some((4..16, "plans/Q3".into(), None)));
        assert_eq!(wiki_at(line, 30), Some((21..51, "notes".into(), Some("Next steps".into()))));
        assert_eq!(wiki_at(line, 0), None);
        assert_eq!(wiki_at("[[]] [x]", 1), None);
    }

    #[test]
    fn the_nearest_page_of_that_name_wins() {
        let notes: Vec<PathBuf> = ["/p/a/todo.md", "/p/b/c/todo.md", "/p/b/Plan.md", "/p/docs/x/plan.md"].iter().map(PathBuf::from).collect();
        assert_eq!(pick(&notes, Path::new("/p/b/c"), "todo"), Some("/p/b/c/todo.md".into()));
        assert_eq!(pick(&notes, Path::new("/p/a"), "TODO.md"), Some("/p/a/todo.md".into()));
        assert_eq!(pick(&notes, Path::new("/p/docs"), "plan"), Some("/p/docs/x/plan.md".into()), "docs/x is a step down from docs; b is a step up and one down");
        assert_eq!(pick(&notes, Path::new("/p/a"), "x/plan"), Some("/p/docs/x/plan.md".into()), "with a folder, its end must match");
        assert_eq!(pick(&notes, Path::new("/p"), "missing"), None);
        assert_eq!(heading_row("# A\n\n```\n# not\n```\n## Next steps!\n", "next steps"), Some(5));
    }

    #[test]
    fn pages_list_who_links_to_them() {
        let root = std::env::temp_dir().join(format!("oskl-md-links-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/target.md"), "# Target\n").unwrap();
        std::fs::write(root.join("a.md"), "# Alpha\n\nSee [[target]].\n").unwrap();
        std::fs::write(root.join("b.md"), "see [the target](docs/target.md#x)\n").unwrap();
        std::fs::write(root.join("c.md"), "nothing about it, only [[target-practice]]\n").unwrap();
        std::process::Command::new("git").args(["init", "-q"]).current_dir(&root).output().unwrap();
        let list = notes(&root);
        assert_eq!(list.len(), 4, "{list:?}");
        let who: Vec<(String, String)> = linked_from(&root.join("docs/target.md")).into_iter().map(|(p, t)| (p.file_name().unwrap().to_string_lossy().to_string(), t)).collect();
        assert_eq!(who, [("a.md".to_string(), "Alpha".to_string()), ("b.md".to_string(), "b".to_string())]);
        std::fs::remove_dir_all(&root).ok();
    }
}
