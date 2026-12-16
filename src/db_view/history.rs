//! Queries written before: each one run (or left unrun when its tab closed), newest first, and the
//! saved ones, which stay.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub conn: String,
    pub path: Vec<String>,
    pub text: String,
    #[serde(default)]
    pub saved: bool,
}

const KEPT: usize = 300;

fn file() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/oskl/query-history.json"))
}

pub fn read() -> Vec<Entry> {
    file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// What to show for a connection: the saved ones first.
pub fn of(conn: &str) -> Vec<Entry> {
    let (mut saved, rest): (Vec<_>, Vec<_>) = read().into_iter().filter(|e| e.conn == conn).partition(|e| e.saved);
    saved.extend(rest);
    saved
}

fn write(all: &[Entry]) {
    let Some(p) = file() else { return };
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    // Queries can hold values: readable by this user only.
    crate::util::write_private(&p, serde_json::to_string(all).unwrap_or_default().as_bytes()).ok();
}

fn add(all: &mut Vec<Entry>, conn: &str, path: &[String], text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let saved = all.iter().any(|e| e.conn == conn && e.text == text && e.saved);
    all.retain(|e| !(e.conn == conn && e.text == text));
    all.insert(0, Entry { conn: conn.into(), path: path.to_vec(), text: text.into(), saved });
    let mut n = 0;
    all.retain(|e| {
        n += usize::from(!e.saved);
        e.saved || n <= KEPT
    });
}

pub fn remember(conn: &str, path: &[String], text: &str) {
    let mut all = read();
    add(&mut all, conn, path, text);
    write(&all);
}

pub fn set_saved(conn: &str, text: &str, saved: bool) {
    let mut all = read();
    for e in all.iter_mut().filter(|e| e.conn == conn && e.text == text) {
        e.saved = saved;
    }
    write(&all);
}

/// Forgets a connection's queries (not the saved ones).
pub fn clear(conn: &str) {
    let mut all = read();
    all.retain(|e| e.saved || e.conn != conn);
    write(&all);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_queries_outlive_the_rest() {
        let mut all = Vec::new();
        add(&mut all, "c", &[], "select 0 -- keep");
        all[0].saved = true;
        for i in 0..KEPT + 20 {
            add(&mut all, "c", &[], &format!("select {i}"));
        }
        add(&mut all, "c", &[], "select 0 -- keep");
        add(&mut all, "c", &[], "  ");
        assert_eq!(all.len(), KEPT + 1);
        assert!(all[0].saved && all[0].text == "select 0 -- keep", "run again: on top, still saved");
    }
}
