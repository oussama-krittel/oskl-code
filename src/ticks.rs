//! "Reviewed" checks kept across restarts: what was checked, with a stamp of the file as it was
//! then (its blob, or when it was written), so a file changed since is to review again.

use crate::git;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Where (a repository and "work", "pr-12", "main..dev"), then each file and its stamp.
type All = BTreeMap<String, BTreeMap<String, String>>;

static LOCK: Mutex<()> = Mutex::new(());

fn file() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/oskl/reviewed.json"))
}

fn key(root: &Path, scope: &str) -> String {
    format!("{}\n{scope}", root.display())
}

fn read() -> All {
    file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn load(root: &Path, scope: &str) -> BTreeMap<String, String> {
    read().remove(&key(root, scope)).unwrap_or_default()
}

pub fn save(root: &Path, scope: &str, ticks: BTreeMap<String, String>) {
    let _one = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = file() else { return };
    let mut all = read();
    if ticks.is_empty() {
        all.remove(&key(root, scope));
    } else {
        all.insert(key(root, scope), ticks);
    }
    // Repositories gone from this Mac.
    all.retain(|k, _| k.lines().next().is_some_and(|r| Path::new(r).exists()));
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    crate::util::write_private(&f, serde_json::to_string(&all).unwrap_or_default().as_bytes()).ok();
}

/// The files' blobs at `rev`; a deleted one has none.
fn blobs<'a>(root: &Path, rev: &str, paths: impl Iterator<Item = &'a String>) -> BTreeMap<String, String> {
    if rev == git::WORK {
        // The files as they are now.
        return paths
            .map(|p| {
                let stamp = std::fs::read(root.join(p)).map_or("deleted".to_string(), |bytes| {
                    use std::hash::{DefaultHasher, Hash, Hasher};
                    let mut h = DefaultHasher::new();
                    bytes.hash(&mut h);
                    h.finish().to_string()
                });
                (p.clone(), stamp)
            })
            .collect();
    }
    let paths: Vec<&str> = paths.map(String::as_str).collect();
    let mut out: BTreeMap<String, String> = paths.iter().map(|p| (p.to_string(), "deleted".to_string())).collect();
    for some in paths.chunks(500) {
        let args: Vec<&str> = ["--literal-pathspecs", "ls-tree", "-z", "--full-tree", rev, "--"].into_iter().chain(some.iter().copied()).collect();
        // Unreadable: nothing is known of them, rather than taken as deleted.
        let Ok(list) = git::run(root, &args) else { return BTreeMap::new() };
        for line in list.split('\0') {
            if let Some((meta, path)) = line.split_once('\t')
                && let Some(blob) = meta.split(' ').nth(2)
            {
                out.insert(path.to_string(), blob.to_string());
            }
        }
    }
    out
}

/// The files of `scope` checked before that are still the same at `rev`.
pub fn kept(root: &Path, scope: &str, rev: &str) -> HashSet<String> {
    let was = load(root, scope);
    if was.is_empty() {
        return HashSet::new();
    }
    let now = blobs(root, rev, was.keys());
    was.into_iter().filter(|(p, b)| now.get(p) == Some(b)).map(|(p, _)| p).collect()
}

pub fn keep(root: &Path, scope: &str, rev: &str, paths: &HashSet<String>) {
    let now = blobs(root, rev, paths.iter());
    if now.is_empty() && !paths.is_empty() {
        return;
    }
    save(root, scope, now);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_changed_since_is_to_review_again() {
        let dir = std::env::temp_dir().join(format!("oskl-ticks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let g = |a: &[&str]| git::run(&dir, &[&["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"], a].concat()).unwrap();
        g(&["init", "-q"]);
        for (n, t) in [("a.txt", "1"), ("b.txt", "1"), ("c.txt", "1")] {
            std::fs::write(dir.join(n), t).unwrap();
        }
        g(&["add", "."]);
        g(&["commit", "-qm", "one"]);
        let all: HashSet<String> = ["a.txt", "b.txt", "gone.txt"].map(String::from).into();
        let was = blobs(&dir, "HEAD", all.iter());
        assert_eq!(was["gone.txt"], "deleted");
        std::fs::write(dir.join("b.txt"), "2").unwrap();
        g(&["commit", "-qam", "two"]);
        let now = blobs(&dir, "HEAD", all.iter());
        assert_eq!(was["a.txt"], now["a.txt"]);
        assert_ne!(was["b.txt"], now["b.txt"]);
        std::fs::remove_dir_all(dir).ok();
    }
}
