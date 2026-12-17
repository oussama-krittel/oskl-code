//! The tables (and views, collections…) seen in each connection's tree, kept on disk by name
//! so ⌘P finds them after a restart without expanding the tree first. Names only.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// The most paths kept for one connection.
const MAX_PER_CONN: usize = 20_000;

type Paths = BTreeMap<String, Vec<Vec<String>>>;

fn file() -> Option<PathBuf> {
    // Tests never touch the real folder.
    #[cfg(test)]
    return None;
    #[cfg(not(test))]
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/oskl/known-tables.json"))
}

fn read(file: &std::path::Path) -> Paths {
    std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// What was seen, by connection id: the tree paths of the tables.
pub fn all() -> BTreeMap<String, Vec<Vec<String>>> {
    file().map(|f| read(&f)).unwrap_or_default()
}

/// One writer at a time: each reads the file, changes it and writes it back.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Notes the tables found under `parent` (they replace what was known under it).
pub fn remember(conn: &str, parent: &[String], found: Vec<Vec<String>>) {
    let Some(f) = file() else { return };
    let _one = WRITING.lock();
    let mut all = read(&f);
    update(all.entry(conn.to_string()).or_default(), parent, found);
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    if let Ok(json) = serde_json::to_vec(&all) {
        crate::util::write_private(&f, &json).ok();
    }
}

/// A connection was deleted.
pub fn forget(conn: &str) {
    let Some(f) = file() else { return };
    let _one = WRITING.lock();
    let mut all = read(&f);
    if all.remove(conn).is_some()
        && let Ok(json) = serde_json::to_vec(&all)
    {
        crate::util::write_private(&f, &json).ok();
    }
}

fn update(known: &mut Vec<Vec<String>>, parent: &[String], found: Vec<Vec<String>>) {
    known.retain(|p| !(p.len() == parent.len() + 1 && p.starts_with(parent)));
    known.extend(found);
    known.truncate(MAX_PER_CONN);
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_found_under_a_schema_replaces_what_was_there() {
        let p = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut known = vec![p(&["db", "public", "old"]), p(&["db", "sales", "orders"])];
        super::update(&mut known, &p(&["db", "public"]), vec![p(&["db", "public", "users"])]);
        assert_eq!(known, vec![p(&["db", "sales", "orders"]), p(&["db", "public", "users"])]);
    }
}
