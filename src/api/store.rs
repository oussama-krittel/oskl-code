//! Collections on disk as Bruno collections: a folder with `bruno.json`, a `.bru` file per
//! request, a directory per folder, `environments/*.bru` for environments
//! (https://docs.usebruno.com/get-started/bruno-basics/create-a-collection), so they can be
//! read, diffed and kept in git next to the code, and Bruno itself opens them.
//!
//! The app's windows need a stable id for each collection, folder, request and environment
//! (tabs, history and drag and drop hold them); a file has only its path, and a path changes
//! when something is renamed or moved. So the app keeps an index (path → id) in its own store,
//! and a file renamed here keeps its id. A file renamed outside (git, Finder) is a new one.

use super::bru;
use super::{Collection, Environment, Folder, Item, Kind, Request, new_id};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

// ---------------------------------------------------------------- the index

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
struct Opened {
    dir: PathBuf,
    /// Shown only in this project's windows (None: in all of them).
    project: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
struct Index {
    ids: HashMap<String, String>,
    /// A linked .env file per environment (a path on this machine: not kept in the file).
    dotenv: HashMap<String, String>,
    /// Collections the user opened or made here.
    opened: Vec<Opened>,
    /// Collections the user closed (they stay on disk; found inside a project they stay hidden).
    closed: Vec<PathBuf>,
    #[serde(skip)]
    by_id: HashMap<String, String>,
    #[serde(skip)]
    dirty: bool,
}

impl Index {
    fn read(path: &Path) -> Index {
        let mut i: Index = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        i.by_id = i.ids.iter().map(|(p, id)| (id.clone(), p.clone())).collect();
        i
    }

    fn write(&mut self, path: &Path) {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).ok();
        }
        if let Ok(json) = serde_json::to_vec_pretty(&*self) {
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, path)).ok();
        }
        self.dirty = false;
    }

    /// (With `/` on Windows too: what's under a folder is found by how its key starts.)
    fn key(p: &Path) -> String {
        crate::system::slashed(p)
    }

    /// The id of what's at `p`: its own, or a new one kept from now on.
    fn id_of(&mut self, p: &Path) -> String {
        if let Some(id) = self.ids.get(&Self::key(p)) {
            return id.clone();
        }
        let id = new_id();
        self.set(p, &id);
        id
    }

    fn path_of(&self, id: &str) -> Option<PathBuf> {
        self.by_id.get(id).map(PathBuf::from)
    }

    fn set(&mut self, p: &Path, id: &str) {
        let k = Self::key(p);
        if self.ids.get(&k).is_some_and(|x| x == id) {
            return;
        }
        // One id, one place.
        if let Some(old) = self.by_id.remove(id) {
            self.ids.remove(&old);
        }
        if let Some(prev) = self.ids.insert(k.clone(), id.to_string()) {
            self.by_id.remove(&prev);
        }
        self.by_id.insert(id.to_string(), k);
        self.dirty = true;
    }

    /// Forgets `p` and everything under it.
    fn forget(&mut self, p: &Path) {
        let (k, under) = (Self::key(p), format!("{}/", Self::key(p)));
        let gone: Vec<String> = self.ids.keys().filter(|x| **x == k || x.starts_with(&under)).cloned().collect();
        for g in gone {
            if let Some(id) = self.ids.remove(&g) {
                self.by_id.remove(&id);
                self.dotenv.remove(&id);
            }
            self.dirty = true;
        }
    }

    /// `from` (a file or folder) is now `to`: what's under it moves too, ids kept.
    fn moved(&mut self, from: &Path, to: &Path) {
        let (k, under) = (Self::key(from), format!("{}/", Self::key(from)));
        let moving: Vec<(String, String)> = self.ids.iter().filter(|(x, _)| **x == k || x.starts_with(&under)).map(|(x, id)| (x.clone(), id.clone())).collect();
        for (old, id) in moving {
            self.ids.remove(&old);
            let new = format!("{}{}", Self::key(to), &old[k.len()..]);
            self.by_id.insert(id.clone(), new.clone());
            self.ids.insert(new, id);
            self.dirty = true;
        }
    }
}

static INDEXES: LazyLock<Mutex<HashMap<PathBuf, Index>>> = LazyLock::new(Default::default);

/// Runs `f` on the index (kept in the store, written when `f` changed it). Don't nest.
fn with_index<R>(f: impl FnOnce(&mut Index) -> R) -> Option<R> {
    let path = super::base(None)?.join("index.json");
    let mut all = INDEXES.lock().unwrap_or_else(|e| e.into_inner());
    let idx = all.entry(path.clone()).or_insert_with(|| Index::read(&path));
    let r = f(idx);
    if idx.dirty {
        idx.write(&path);
    }
    Some(r)
}

// ---------------------------------------------------------------- names and files

/// A name as a file name (Bruno's rule: what a file system doesn't allow becomes `-`).
pub fn sanitize(name: &str) -> String {
    let s: String = name.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32 { '-' } else { c }).collect();
    let s: String = s.trim().trim_end_matches(['.', ' ']).chars().take(120).collect();
    if s.is_empty() { "Untitled".into() } else { s }
}

/// `stem` (plus `ext`) not taken yet in `dir`: `stem (2)` and so on.
fn unique(dir: &Path, stem: &str, ext: &str) -> String {
    let mut n = 1;
    loop {
        let name = if n == 1 { stem.to_string() } else { format!("{stem} ({n})") };
        if !dir.join(format!("{name}{ext}")).exists() {
            return name;
        }
        n += 1;
    }
}

pub(super) fn write_if_changed(path: &Path, text: &str) -> Result<bool, String> {
    if std::fs::read_to_string(path).is_ok_and(|t| t == text) {
        return Ok(false);
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

fn is_hidden_or_ignored(name: &str, ignore: &[String]) -> bool {
    name.starts_with('.') || ignore.iter().any(|i| i == name)
}

pub(super) fn bruno_json(dir: &Path) -> serde_json::Value {
    std::fs::read(dir.join("bruno.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(serde_json::Value::Null)
}

fn ignore_list(v: &serde_json::Value) -> Vec<String> {
    v.get("ignore").and_then(|i| i.as_array()).map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_else(|| vec!["node_modules".into(), ".git".into()])
}

// ---------------------------------------------------------------- which collections there are

/// Where a new collection goes by default: `<project>/bruno`, or the store for windows
/// without a project.
pub fn default_parent(project: Option<&Path>) -> Option<PathBuf> {
    match project {
        Some(p) => Some(p.join("bruno")),
        None => Some(super::base(None)?.join("collections")),
    }
}

/// The folders of the collections these windows show, with the project each belongs to:
/// those opened or made here, and those found in the projects (`bruno.json` in the project or
/// up to three folders down, so a `git pull` brings them in).
fn collection_dirs(roots: &[PathBuf]) -> Vec<(PathBuf, Option<PathBuf>)> {
    let (opened, closed) = with_index(|i| (i.opened.clone(), i.closed.clone())).unwrap_or_default();
    let mut out: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let mut add = |dir: PathBuf, project: Option<PathBuf>| {
        if !closed.contains(&dir) && dir.join("bruno.json").is_file() && !out.iter().any(|(d, _)| *d == dir) {
            out.push((dir, project));
        }
    };
    for o in opened {
        if o.project.as_ref().is_none_or(|p| roots.contains(p)) {
            add(o.dir, o.project);
        }
    }
    for root in roots {
        add(root.clone(), Some(root.clone()));
        for d in found_in(root) {
            add(d, Some(root.clone()));
        }
    }
    out
}

/// The collections in a project. Asked for as often as a tab is drawn, so a look at the disk is
/// good for a second.
fn found_in(root: &Path) -> Vec<PathBuf> {
    type Seen = std::collections::HashMap<PathBuf, (std::time::Instant, Vec<PathBuf>)>;
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let look = || {
        let mut found = Vec::new();
        find_collections(&root.join("bruno"), 1, &mut found);
        find_collections(root, 3, &mut found);
        found
    };
    if cfg!(test) {
        return look();
    }
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_default();
    if let Some((at, found)) = seen.get(root)
        && at.elapsed().as_millis() < 1000
    {
        return found.clone();
    }
    let found = look();
    seen.insert(root.to_path_buf(), (std::time::Instant::now(), found.clone()));
    found
}

/// The folders with a `bruno.json` inside `dir`, up to `depth` levels down (not inside one
/// another, and not where packages and build output are).
fn find_collections(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    dirs.sort();
    for d in dirs {
        let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "dist" | "build" | "vendor" | "Pods") {
            continue;
        }
        if d.join("bruno.json").is_file() {
            out.push(d);
        } else if depth > 1 {
            find_collections(&d, depth - 1, out);
        }
    }
}

/// Cheap to compute: changes when a file or folder of a collection is added, removed, renamed
/// or edited (what the panel checks to see changes made outside).
fn dir_fingerprint(dir: &Path, ignore: &[String], h: &mut u64) {
    let mix = |h: &mut u64, bytes: &[u8]| {
        for b in bytes {
            *h = (*h ^ *b as u64).wrapping_mul(0x100000001b3);
        }
    };
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if is_hidden_or_ignored(&name, ignore) {
                continue;
            }
            mix(h, name.as_bytes());
            dir_fingerprint(&e.path(), ignore, h);
        } else if name.ends_with(".bru") || name == "bruno.json" {
            mix(h, name.as_bytes());
            if let Ok(m) = e.metadata() {
                mix(h, &m.len().to_le_bytes());
                if let Some(d) = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
                    mix(h, &d.as_nanos().to_le_bytes());
                }
            }
        }
    }
}

/// A number that changes when anything the API panel shows from disk changes.
pub fn fingerprint(roots: &[PathBuf]) -> u64 {
    drop(Fresh);
    let mut h: u64 = 0xcbf29ce484222325;
    for (dir, _) in collection_dirs(roots) {
        h = (h ^ dir.to_string_lossy().len() as u64).wrapping_mul(0x100000001b3);
        dir_fingerprint(&dir, &ignore_list(&bruno_json(&dir)), &mut h);
    }
    // The environments kept outside collections.
    for p in std::iter::once(None).chain(roots.iter().cloned().map(Some)) {
        if let Some(m) = super::envs_path(p.as_deref()).and_then(|f| std::fs::metadata(f).ok())
            && let Some(d) = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        {
            h = (h ^ d.as_nanos() as u64 ^ m.len()).wrapping_mul(0x100000001b3);
        }
    }
    h
}

// ---------------------------------------------------------------- reading a collection

/// A collection's tree as last read: when it was last checked against the disk, and the
/// fingerprint it had. Windows ask for collections while drawing, so a check at most twice a
/// second keeps that cheap; what this app writes, and `fingerprint` (what the panel asks
/// before it reads again), drop it so the next read is from disk.
static TREES: LazyLock<Mutex<HashMap<PathBuf, (std::time::Instant, u64, Collection)>>> = LazyLock::new(Default::default);

struct Fresh;

impl Drop for Fresh {
    fn drop(&mut self) {
        TREES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn load_folder(idx: &mut Index, root: &Path, dir: &Path, is_root: bool, ignore: &[String]) -> (u32, Folder) {
    let mut f = bru::parse_folder(&read(&dir.join(if is_root { "collection.bru" } else { "folder.bru" })), is_root);
    f.id = idx.id_of(dir);
    if f.name.is_empty() {
        f.name = file_name(dir);
    }
    let seq = f.bru.seq;
    f.pre_requests = f.pre_requests.iter().map(|rel| idx.id_of(&root.join(rel))).collect();
    let mut folders: Vec<(u32, Folder)> = Vec::new();
    let mut reqs: Vec<(u32, Item)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(t) = e.file_type() else { continue };
            let path = e.path();
            if t.is_dir() {
                // A collection of its own inside this one isn't a folder of it.
                if is_hidden_or_ignored(&name, ignore) || (is_root && name == "environments") || path.join("bruno.json").is_file() {
                    continue;
                }
                folders.push(load_folder(idx, root, &path, false, ignore));
            } else if t.is_file() && name.ends_with(".bru") && name != "folder.bru" && name != "collection.bru" {
                let p = bru::peek(&read(&path), &stem(&path));
                reqs.push((p.seq, Item { id: idx.id_of(&path), name: p.name, method: p.method }));
            }
        }
    }
    // By their place; without one (no folder.bru) after those with one, by name.
    folders.sort_by_key(|(s, f)| (if *s == 0 { u32::MAX } else { *s }, f.name.to_lowercase()));
    reqs.sort_by_key(|(s, i)| (*s, i.name.to_lowercase()));
    f.folders = folders.into_iter().map(|(_, f)| f).collect();
    f.requests = reqs.into_iter().map(|(_, i)| i).collect();
    (seq, f)
}

fn load_collection(idx: &mut Index, dir: &Path, project: Option<PathBuf>) -> Collection {
    let json = bruno_json(dir);
    let ignore = ignore_list(&json);
    let (_, mut root) = load_folder(idx, dir, dir, true, &ignore);
    root.name = json.get("name").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| file_name(dir));
    Collection { id: root.id.clone(), project, dir: Some(dir.to_path_buf()), root }
}

/// The collections these windows show: opened or made here, and those in the projects.
pub fn collections(roots: &[PathBuf]) -> Vec<Collection> {
    // A project's data in the old place first (this moves it to the store), then the old
    // format into Bruno folders.
    let bases: Vec<(Option<PathBuf>, PathBuf)> = std::iter::once(None).chain(roots.iter().cloned().map(Some)).filter_map(|p| Some((p.clone(), super::base(p.as_deref())?))).collect();
    for (project, base) in bases {
        convert_old(project.as_deref(), &base);
    }
    let mut out: Vec<Collection> = Vec::new();
    for (dir, project) in collection_dirs(roots) {
        let recent = TREES.lock().unwrap_or_else(|e| e.into_inner()).get(&dir).filter(|(at, ..)| at.elapsed() < std::time::Duration::from_millis(500)).map(|(_, _, c)| c.clone());
        let mut c = match recent {
            Some(c) => c,
            None => {
                let mut h: u64 = 0xcbf29ce484222325;
                dir_fingerprint(&dir, &ignore_list(&bruno_json(&dir)), &mut h);
                let same = TREES.lock().unwrap_or_else(|e| e.into_inner()).get(&dir).filter(|(_, fp, _)| *fp == h).map(|(_, _, c)| c.clone());
                let c = match same {
                    Some(c) => c,
                    None => {
                        let Some(c) = with_index(|i| load_collection(i, &dir, project.clone())) else { continue };
                        c
                    }
                };
                TREES.lock().unwrap_or_else(|e| e.into_inner()).insert(dir.clone(), (std::time::Instant::now(), h, c.clone()));
                c
            }
        };
        c.project = project;
        if !out.iter().any(|o| o.id == c.id) {
            out.push(c);
        }
    }
    out.sort_by_key(|c| c.name().to_lowercase());
    out
}

// ---------------------------------------------------------------- the old format

static NOTICES: LazyLock<Mutex<Vec<String>>> = LazyLock::new(Default::default);

/// What the app has to tell the user about (collections just converted): said once.
pub fn take_notices() -> Vec<String> {
    std::mem::take(&mut *NOTICES.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Collections saved the old way (`collection.json` and a JSON file per request, in the app's
/// store) become Bruno folders (`<project>/bruno/<name>`, or in the store for windows without a
/// project), keeping their ids so history and open tabs still find them. The old files move to
/// `legacy-before-bruno` in the store as a backup.
fn convert_old(project: Option<&Path>, base: &Path) {
    let old = base.join("collections");
    let Ok(rd) = std::fs::read_dir(&old) else { return };
    let mut found: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join("collection.json").is_file()).collect();
    found.sort();
    for dir in found {
        let Some(mut c) = super::read_json::<Collection>(&dir.join("collection.json")) else { continue };
        let Some(parent) = default_parent(project) else { continue };
        c.project = project.map(Path::to_path_buf);
        c.dir = Some(parent.join(unique(&parent, &sanitize(c.name()), "")));
        let target = c.dir.clone().unwrap_or_default();
        let result = save_collection(&c).and_then(|_| {
            let mut c = c.clone();
            for id in c.root.all_requests() {
                if let Some(r) = super::read_json::<Request>(&dir.join("requests").join(format!("{id}.json"))) {
                    save_request(&mut c, &r, None)?;
                }
            }
            Ok(())
        });
        match result {
            Ok(()) => {
                let backup = base.join("legacy-before-bruno").join("collections").join(file_name(&dir));
                if let Some(d) = backup.parent() {
                    std::fs::create_dir_all(d).ok();
                }
                std::fs::rename(&dir, &backup).ok();
                NOTICES.lock().unwrap_or_else(|e| e.into_inner()).push(format!("“{}” is now a Bruno collection folder: {}. The old files are kept in {}.", c.name(), target.display(), backup.display()));
            }
            Err(e) => NOTICES.lock().unwrap_or_else(|e| e.into_inner()).push(format!("Couldn't convert “{}” to a Bruno folder yet: {e}", c.name())),
        }
    }
    std::fs::remove_dir(&old).ok();
}

// ---------------------------------------------------------------- opening, making, saving

fn remember(dir: &Path, project: Option<PathBuf>) {
    with_index(|i| {
        i.closed.retain(|d| d != dir);
        if !i.opened.iter().any(|o| o.dir == dir) {
            i.opened.push(Opened { dir: dir.to_path_buf(), project });
        }
        i.dirty = true;
    });
}

/// Opens a Bruno collection folder (one Bruno made too).
pub fn open_collection(dir: &Path, project: Option<PathBuf>) -> Result<Collection, String> {
    let _fresh = Fresh;
    if !dir.join("bruno.json").is_file() {
        return Err(format!("{} has no bruno.json: it isn't a Bruno collection.", dir.display()));
    }
    remember(dir, project.clone());
    with_index(|i| load_collection(i, dir, project)).ok_or_else(|| "no home folder".to_string())
}

/// A new collection `parent/<name>` (or in the default place).
pub fn new_collection(name: &str, parent: Option<&Path>, project: Option<PathBuf>) -> Result<Collection, String> {
    let _fresh = Fresh;
    let parent = match parent {
        Some(p) => p.to_path_buf(),
        None => default_parent(project.as_deref()).ok_or("no home folder")?,
    };
    let mut c = Collection::new(name, project);
    c.dir = Some(parent.join(unique(&parent, &sanitize(name), "")));
    save_collection(&c)?;
    open_collection(&c.dir.clone().unwrap_or_default(), c.project.clone())
}

/// Takes a collection off the list; its folder stays as it is.
pub fn close_collection(c: &Collection) {
    let _fresh = Fresh;
    if let Some(dir) = coll_dir(c) {
        with_index(|i| {
            i.opened.retain(|o| o.dir != dir);
            if !i.closed.contains(&dir) {
                i.closed.push(dir);
            }
            i.dirty = true;
        });
    }
}

/// The file a request, folder, collection or environment is kept in (by its id).
pub fn file_of(id: &str) -> Option<PathBuf> {
    let p = with_index(|i| i.path_of(id))??;
    if p.is_dir() { Some(p.join(if p.join("bruno.json").is_file() { "collection.bru" } else { "folder.bru" })) } else { Some(p) }
}

/// A collection's folder: where it was read from, or where it was saved before.
pub fn coll_dir(c: &Collection) -> Option<PathBuf> {
    c.dir.clone().or_else(|| with_index(|i| i.path_of(&c.id)).flatten())
}

pub fn save_collection(c: &Collection) -> Result<(), String> {
    let _fresh = Fresh;
    let dir = match coll_dir(c) {
        Some(d) => d,
        None => {
            let parent = default_parent(c.project.as_deref()).ok_or("no home folder")?;
            parent.join(unique(&parent, &sanitize(c.name()), ""))
        }
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // bruno.json: made once, and its name kept up to date (the rest of it is Bruno's).
    let mut json = bruno_json(&dir);
    if !json.is_object() {
        json = serde_json::json!({ "version": "1", "name": c.name(), "type": "collection", "ignore": ["node_modules", ".git"] });
    }
    json["name"] = c.name().into();
    write_if_changed(&dir.join("bruno.json"), &(serde_json::to_string_pretty(&json).map_err(|e| e.to_string())? + "\n"))?;
    remember(&dir, c.project.clone());
    let result = with_index(|idx| -> Result<(), String> {
        idx.set(&dir, &c.id);
        // The collection's own settings, and each folder's.
        let mut root = c.root.clone();
        root.pre_requests = rel_paths(idx, &dir, &root.pre_requests);
        let text = bru::write_folder(&root, true, 0);
        let file = dir.join("collection.bru");
        if text.is_empty() {
            if file.exists() {
                std::fs::remove_file(&file).ok();
            }
        } else {
            write_if_changed(&file, &text)?;
        }
        save_folders(idx, &dir, &dir, &c.root.folders)
    });
    result.ok_or("no home folder")?
}

fn rel_paths(idx: &Index, root: &Path, ids: &[String]) -> Vec<String> {
    ids.iter().filter_map(|id| idx.path_of(id)).filter_map(|p| p.strip_prefix(root).ok().map(crate::system::slashed)).collect()
}

fn save_folders(idx: &mut Index, root: &Path, parent: &Path, folders: &[Folder]) -> Result<(), String> {
    for (n, f) in folders.iter().enumerate() {
        let dir = match idx.path_of(&f.id).filter(|d| d.is_dir()) {
            Some(d) => {
                // Renamed here: its folder follows, when it was named after it.
                let old = bru::parse_folder(&read(&d.join("folder.bru")), false).name;
                let old = if old.is_empty() { file_name(&d) } else { old };
                if old != f.name && file_name(&d) == sanitize(&old) && sanitize(&f.name) != file_name(&d) {
                    let to = d.with_file_name(unique(d.parent().unwrap_or(parent), &sanitize(&f.name), ""));
                    if std::fs::rename(&d, &to).is_ok() {
                        idx.moved(&d, &to);
                        to
                    } else {
                        d
                    }
                } else {
                    d
                }
            }
            None => parent.join(unique(parent, &sanitize(&f.name), "")),
        };
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        idx.set(&dir, &f.id);
        let mut out = f.clone();
        out.pre_requests = rel_paths(idx, root, &f.pre_requests);
        write_if_changed(&dir.join("folder.bru"), &bru::write_folder(&out, false, n as u32 + 1))?;
        save_folders(idx, root, &dir, &f.folders)?;
    }
    Ok(())
}

/// Deletes the collection's folder (everything in it) from disk.
pub fn delete_collection(c: &Collection) -> Result<(), String> {
    let _fresh = Fresh;
    let dir = coll_dir(c).ok_or("no home folder")?;
    #[cfg(not(test))]
    let r = trash::delete(&dir).map_err(|e| e.to_string());
    #[cfg(test)]
    let r = std::fs::remove_dir_all(&dir).map_err(|e| e.to_string());
    r?;
    with_index(|i| {
        i.forget(&dir);
        i.opened.retain(|o| o.dir != dir);
    });
    Ok(())
}

// ---------------------------------------------------------------- requests

fn cert_key(id: &str) -> String {
    format!("cert/{id}")
}

pub fn load_request(c: &Collection, id: &str) -> Option<Request> {
    let dir = coll_dir(c)?;
    let path = with_index(|i| i.path_of(id))??;
    let text = std::fs::read_to_string(&path).ok()?;
    let mut r = bru::parse_request(&text, &stem(&path));
    r.id = id.to_string();
    r.pre_requests = with_index(|i| r.pre_requests.iter().map(|rel| i.id_of(&dir.join(rel))).collect())?;
    r.settings.client_cert_pass = super::secret(&cert_key(id));
    Some(r)
}

fn folder_dir(idx: &Index, c: &Collection, cdir: &Path, folder: Option<&str>, req_id: &str) -> PathBuf {
    let by_arg = folder.and_then(|f| if f == c.root.id { Some(cdir.to_path_buf()) } else { idx.path_of(f) });
    let by_tree = || c.root.chain_to(req_id).last().and_then(|f| if f.id == c.root.id { Some(cdir.to_path_buf()) } else { idx.path_of(&f.id) });
    by_arg.filter(|d| d.is_dir()).or_else(|| by_tree().filter(|d| d.is_dir())).unwrap_or_else(|| cdir.to_path_buf())
}

fn next_seq(dir: &Path) -> u32 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".bru") && !matches!(e.file_name().to_string_lossy().as_ref(), "folder.bru" | "collection.bru"))
        .map(|e| bru::peek(&read(&e.path()), "").seq)
        .max()
        .unwrap_or(0)
        + 1
}

/// Saves a request to its file (a new one gets a file named after it, at the end of its
/// folder), renames the file with the request, and puts it in the collection's tree.
pub fn save_request(c: &mut Collection, req: &Request, folder: Option<&str>) -> Result<(), String> {
    let _fresh = Fresh;
    let cdir = coll_dir(c).ok_or("this collection isn't saved yet")?;
    let method = match req.kind {
        Kind::Http => req.method.clone(),
        Kind::Websocket => "WS".into(),
        Kind::Sse => "SSE".into(),
        Kind::Grpc => "gRPC".into(),
    };
    let tree = &*c;
    with_index(|idx| -> Result<PathBuf, String> {
        let mut r = req.clone();
        r.pre_requests = rel_paths(idx, &cdir, &req.pre_requests);
        let path = match idx.path_of(&req.id).filter(|p| p.is_file()) {
            Some(p) => {
                let old = bru::peek(&read(&p), &stem(&p));
                r.bru.seq = old.seq;
                // Renamed: the file follows, when it was named after the request.
                if old.name != req.name && stem(&p) == sanitize(&old.name) && sanitize(&req.name) != stem(&p) {
                    let dir = p.parent().unwrap_or(&cdir).to_path_buf();
                    let to = dir.join(format!("{}.bru", unique(&dir, &sanitize(&req.name), ".bru")));
                    write_if_changed(&p, &bru::write_request(&r))?;
                    std::fs::rename(&p, &to).map_err(|e| format!("{}: {e}", to.display()))?;
                    idx.moved(&p, &to);
                    return Ok(to);
                }
                p
            }
            None => {
                let dir = folder_dir(idx, tree, &cdir, folder, &req.id);
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                r.bru.seq = next_seq(&dir);
                dir.join(format!("{}.bru", unique(&dir, &sanitize(&req.name), ".bru")))
            }
        };
        write_if_changed(&path, &bru::write_request(&r))?;
        idx.set(&path, &req.id);
        Ok(path)
    })
    .ok_or("no home folder")??;
    // The certificate's password stays out of the file.
    super::set_secret(&cert_key(&req.id), &req.settings.client_cert_pass)?;
    let item = Item { id: req.id.clone(), name: req.name.clone(), method };
    if let Some(it) = find_item_mut(&mut c.root, &req.id) {
        *it = item;
    } else {
        c.root.folder_or_self(folder).requests.push(item);
    }
    Ok(())
}

fn find_item_mut<'a>(f: &'a mut Folder, id: &str) -> Option<&'a mut Item> {
    if let Some(i) = f.requests.iter_mut().find(|r| r.id == id) {
        return Some(i);
    }
    f.folders.iter_mut().find_map(|x| find_item_mut(x, id))
}

pub fn delete_request(c: &mut Collection, id: &str) -> Result<(), String> {
    let _fresh = Fresh;
    c.root.take(id);
    if let Some(p) = with_index(|i| i.path_of(id)).flatten() {
        std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        with_index(|i| i.forget(&p));
    }
    super::set_secret(&cert_key(id), "").ok();
    Ok(())
}

/// Deletes a folder and its requests' files.
pub fn delete_folder(c: &mut Collection, id: &str) -> Result<(), String> {
    let _fresh = Fresh;
    c.root.take_folder(id);
    if let Some(d) = with_index(|i| i.path_of(id)).flatten() {
        std::fs::remove_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        with_index(|i| i.forget(&d));
    }
    Ok(())
}

/// Writes the order the requests of a folder have in the tree into their files (`seq`).
/// (A folder's own place is written by `save_collection`.)
pub fn save_order(c: &Collection, folder: &str) -> Result<(), String> {
    let _fresh = Fresh;
    let f = c.root.find(folder).ok_or("that folder isn't there")?;
    with_index(|idx| -> Result<(), String> {
        for (n, item) in f.requests.iter().enumerate() {
            let Some(path) = idx.path_of(&item.id).filter(|p| p.is_file()) else { continue };
            let text = read(&path);
            if bru::peek(&text, "").seq as usize == n + 1 {
                continue;
            }
            let mut r = bru::parse_request(&text, &stem(&path));
            r.bru.seq = n as u32 + 1;
            write_if_changed(&path, &bru::write_request(&r))?;
        }
        Ok(())
    })
    .ok_or("no home folder")?
}

/// A copy of a request, saved next to it.
pub fn duplicate_request(c: &mut Collection, id: &str) -> Result<Request, String> {
    let mut r = load_request(c, id).ok_or("the request isn't there any more")?;
    r.id = new_id();
    r.name = format!("{} copy", r.name);
    let folder = c.root.chain_to(id).last().map(|f| f.id.clone());
    save_request(c, &r, folder.as_deref())?;
    Ok(r)
}

/// Moves a request into another folder (of the same collection), at its end.
pub fn move_request(c: &mut Collection, id: &str, to_folder: &str) -> Result<(), String> {
    let _fresh = Fresh;
    let cdir = coll_dir(c).ok_or("this collection isn't saved yet")?;
    let item = c.root.take(id).ok_or("not found")?;
    let moved = with_index(|idx| -> Result<(), String> {
        let from = idx.path_of(id).ok_or("not found")?;
        let dir = if to_folder == c.root.id { cdir.clone() } else { idx.path_of(to_folder).ok_or("that folder isn't there")? };
        let to = dir.join(format!("{}.bru", unique(&dir, &stem(&from), ".bru")));
        let mut r = bru::parse_request(&read(&from), &stem(&from));
        r.bru.seq = next_seq(&dir);
        std::fs::rename(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        idx.moved(&from, &to);
        write_if_changed(&to, &bru::write_request(&r))?;
        Ok(())
    });
    match moved {
        Some(Ok(())) => {
            c.root.folder_or_self(Some(to_folder)).requests.push(item);
            Ok(())
        }
        Some(Err(e)) => {
            c.root.folder_or_self(None).requests.push(item);
            Err(e)
        }
        None => Err("no home folder".into()),
    }
}

// ---------------------------------------------------------------- environments in collections

fn env_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir.join("environments")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "bru")).collect();
    v.sort();
    v
}

/// The environments of the collections these windows show.
pub fn collection_environments(roots: &[PathBuf]) -> Vec<Environment> {
    let dirs = collection_dirs(roots);
    with_index(|idx| {
        let mut out = Vec::new();
        for (dir, project) in dirs {
            for f in env_files(&dir) {
                let id = idx.id_of(&f);
                out.push(Environment { dotenv: idx.dotenv.get(&id).cloned().unwrap_or_default(), id, name: stem(&f), global: false, project: project.clone(), vars: bru::parse_env(&read(&f)), dir: Some(dir.clone()) });
            }
        }
        out
    })
    .unwrap_or_default()
}

/// Saves an environment into its collection (secret values go to the Keychain, the file has
/// their names).
pub fn save_environment(env: &Environment, dir: &Path) -> Result<(), String> {
    let _fresh = Fresh;
    let text = bru::write_env(&env.vars);
    with_index(|idx| -> Result<(), String> {
        let name = sanitize(&env.name);
        let path = match idx.path_of(&env.id).filter(|p| p.is_file()) {
            Some(p) if stem(&p) == name => p,
            Some(p) => {
                let to = p.with_file_name(format!("{}.bru", unique(p.parent().unwrap_or(dir), &name, ".bru")));
                std::fs::rename(&p, &to).map_err(|e| e.to_string())?;
                idx.moved(&p, &to);
                to
            }
            None => {
                let d = dir.join("environments");
                d.join(format!("{}.bru", unique(&d, &name, ".bru")))
            }
        };
        write_if_changed(&path, &text)?;
        idx.set(&path, &env.id);
        if env.dotenv.is_empty() {
            idx.dotenv.remove(&env.id);
        } else {
            idx.dotenv.insert(env.id.clone(), env.dotenv.clone());
        }
        idx.dirty = true;
        Ok(())
    })
    .ok_or("no home folder")?
}

pub fn delete_environment(env: &Environment) -> Result<(), String> {
    let _fresh = Fresh;
    if let Some(p) = with_index(|i| i.path_of(&env.id)).flatten() {
        std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        with_index(|i| i.forget(&p));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Auth, Body, Row, TEST_BASE};

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("oskl-bruno-{}", new_id()));
        TEST_BASE.with(|b| *b.borrow_mut() = Some(d.join("store")));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn files(dir: &Path) -> Vec<String> {
        fn walk(d: &Path, root: &Path, out: &mut Vec<String>) {
            let mut es: Vec<_> = std::fs::read_dir(d).unwrap().flatten().collect();
            es.sort_by_key(|e| e.file_name());
            for e in es {
                if e.path().is_dir() {
                    walk(&e.path(), root, out);
                } else {
                    out.push(crate::system::slashed(e.path().strip_prefix(root).unwrap()));
                }
            }
        }
        let mut v = Vec::new();
        walk(dir, dir, &mut v);
        v
    }

    #[test]
    fn a_collection_is_a_bruno_folder() {
        let d = temp();
        let project = d.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let mut c = new_collection("Shop API", None, Some(project.clone())).unwrap();
        let dir = project.join("bruno/Shop API");
        assert_eq!(c.dir.as_deref(), Some(dir.as_path()));
        let json: serde_json::Value = serde_json::from_str(&read(&dir.join("bruno.json"))).unwrap();
        assert_eq!(json, serde_json::json!({"version": "1", "name": "Shop API", "type": "collection", "ignore": ["node_modules", ".git"]}));
        // A folder and two requests.
        let orders = Folder { name: "Orders".into(), auth: Auth::Inherit, headers: vec![Row::new("X-Team", "core")], ..Default::default() };
        let fid = orders.id.clone();
        c.root.folders.push(orders);
        save_collection(&c).unwrap();
        let list = Request { name: "List orders".into(), url: "{{base}}/orders".into(), ..Default::default() };
        let mut create = Request { name: "Create order".into(), method: "POST".into(), url: "{{base}}/orders".into(), body: Body::Json { text: "{}".into() }, ..Default::default() };
        save_request(&mut c, &list, Some(&fid)).unwrap();
        save_request(&mut c, &create, Some(&fid)).unwrap();
        assert_eq!(files(&dir), ["Orders/Create order.bru", "Orders/List orders.bru", "Orders/folder.bru", "bruno.json"]);
        assert!(read(&dir.join("Orders/Create order.bru")).starts_with("meta {\n  name: Create order\n  type: http\n  seq: 2\n}\n\npost {\n  url: {{base}}/orders\n  body: json\n  auth: inherit\n}\n"));
        assert!(read(&dir.join("Orders/folder.bru")).contains("headers {\n  X-Team: core\n}"));
        // Read back: ids, order and details as saved.
        let back = collections(&[project.clone()]);
        assert_eq!(back.len(), 1);
        let reqs = &back[0].root.folders[0].requests;
        assert_eq!(reqs, &vec![Item { id: list.id.clone(), name: "List orders".into(), method: "GET".into() }, Item { id: create.id.clone(), name: "Create order".into(), method: "POST".into() }], "in the order they were made");
        assert_eq!(back[0].id, c.id);
        assert_eq!(back[0].root.folders[0].id, fid);
        assert_eq!(back[0].root.folders[0].headers, vec![Row::new("X-Team", "core")]);
        let got = load_request(&back[0], &create.id).unwrap();
        assert_eq!((got.name.as_str(), got.method.as_str(), got.body.clone()), ("Create order", "POST", Body::Json { text: "{}".into() }));
        assert_eq!(collections(&[]).len(), 0, "a project's collection isn't in other windows");
        // Renaming renames the file; the id stays.
        create.name = "Place order".into();
        save_request(&mut c, &create, None).unwrap();
        assert!(dir.join("Orders/Place order.bru").exists() && !dir.join("Orders/Create order.bru").exists());
        assert_eq!(load_request(&c, &create.id).unwrap().name, "Place order");
        assert_eq!(collections(&[project.clone()])[0].root.folders[0].requests[1].id, create.id);
        // A folder renamed: its directory follows, what's in it keeps its id.
        c.root.folders[0].name = "Purchases".into();
        save_collection(&c).unwrap();
        assert!(dir.join("Purchases/Place order.bru").exists() && !dir.join("Orders").exists());
        assert!(load_request(&collections(&[project.clone()])[0], &create.id).is_some());
        // Moved to the collection's top, then copied, then deleted.
        let root_id = c.root.id.clone();
        move_request(&mut c, &create.id, &root_id).unwrap();
        assert!(dir.join("Place order.bru").exists());
        let copy = duplicate_request(&mut c, &create.id).unwrap();
        assert!(dir.join("Place order copy.bru").exists());
        assert_eq!(load_request(&c, &copy.id).unwrap().bru.seq, 2);
        delete_request(&mut c, &copy.id).unwrap();
        assert!(!dir.join("Place order copy.bru").exists());
        delete_folder(&mut c, &fid).unwrap();
        assert!(!dir.join("Purchases").exists());
        assert!(load_request(&c, &list.id).is_none());
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn collections_are_found_down_to_three_folders() {
        let d = temp();
        for dir in ["api", "services/shop/bruno", "a/b/c/too-deep", "node_modules/pkg", ".hidden/x", "api/inner"] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
            std::fs::write(d.join(dir).join("bruno.json"), r#"{"version":"1","name":"x","type":"collection"}"#).unwrap();
        }
        let mut found = Vec::new();
        find_collections(&d, 3, &mut found);
        assert_eq!(found, [d.join("api"), d.join("services/shop/bruno")]);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn collections_made_by_bruno_open_and_stay_as_they_are() {
        let d = temp();
        let dir = d.join("elsewhere/pets");
        std::fs::create_dir_all(dir.join("Pets")).unwrap();
        std::fs::create_dir_all(dir.join("environments")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/x")).unwrap();
        std::fs::write(dir.join("bruno.json"), "{\n  \"version\": \"1\",\n  \"name\": \"Pet Store\",\n  \"type\": \"collection\",\n  \"scripts\": {\"moduleWhitelist\": [\"crypto\"]}\n}\n").unwrap();
        std::fs::write(dir.join("collection.bru"), "headers {\n  Accept: application/json\n}\n\nauth {\n  mode: bearer\n}\n\nauth:bearer {\n  token: {{token}}\n}\n").unwrap();
        std::fs::write(dir.join("Pets/folder.bru"), "meta {\n  name: Pets & friends\n  seq: 2\n}\n").unwrap();
        let get = "meta {\n  name: Get pet\n  type: http\n  seq: 2\n}\n\nget {\n  url: {{baseUrl}}/pets/:id\n  body: none\n  auth: inherit\n}\n\nparams:path {\n  id: 1\n}\n\nexample {\n  name: found\n}\n\ndocs {\n  One pet.\n}\n";
        std::fs::write(dir.join("Pets/Get pet.bru"), get).unwrap();
        std::fs::write(dir.join("Pets/List pets.bru"), "meta {\n  name: List pets\n  type: http\n  seq: 1\n}\n\nget {\n  url: {{baseUrl}}/pets\n  body: none\n  auth: inherit\n}\n").unwrap();
        std::fs::write(dir.join("Ping.bru"), "meta {\n  name: Ping\n  type: http\n  seq: 1\n}\n\nget {\n  url: http://x/ping\n}\n").unwrap();
        std::fs::write(dir.join("node_modules/x/Bad.bru"), "get {\n  url: no\n}\n").unwrap();
        std::fs::write(dir.join("environments/Local.bru"), "vars {\n  baseUrl: http://localhost:3000\n}\nvars:secret [\n  token\n]\n").unwrap();
        let c = open_collection(&dir, None).unwrap();
        assert_eq!(c.name(), "Pet Store");
        assert_eq!(c.root.headers, vec![Row::new("Accept", "application/json")]);
        assert_eq!(c.root.auth, Auth::Bearer { token: "{{token}}".into(), prefix: "Bearer".into() });
        assert_eq!(c.root.folders.len(), 1, "node_modules and environments aren't folders");
        let f = &c.root.folders[0];
        assert_eq!(f.name, "Pets & friends");
        assert_eq!(f.requests.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["List pets", "Get pet"], "in the order of seq");
        assert_eq!(c.root.requests[0].name, "Ping");
        assert_eq!(c.root.count(), 3);
        // Listed in every window from now on.
        assert_eq!(collections(&[]).iter().map(|c| c.name().to_string()).collect::<Vec<_>>(), ["Pet Store"]);
        // Its environment, with the secret's name only.
        let envs = collection_environments(&[]);
        assert_eq!((envs.len(), envs[0].name.as_str(), envs[0].vars.len(), envs[0].vars[1].flag), (1, "Local", 2, true));
        // Saving a request without changing it leaves the file byte for byte (so git sees nothing),
        // and a change keeps what the app doesn't edit (the example).
        let id = f.requests[1].id.clone();
        let mut c = c;
        let mut r = load_request(&c, &id).unwrap();
        save_request(&mut c, &r, None).unwrap();
        let after = read(&dir.join("Pets/Get pet.bru"));
        assert!(after.contains("example {\n  name: found\n}") && after.contains("docs {\n  One pet.\n}"), "{after}");
        r.headers.push(Row::new("X-A", "1"));
        save_request(&mut c, &r, None).unwrap();
        let after = read(&dir.join("Pets/Get pet.bru"));
        assert!(after.contains("headers {\n  X-A: 1\n}") && after.contains("example {\n  name: found\n}"), "{after}");
        // bruno.json keeps what Bruno put in it.
        save_collection(&c).unwrap();
        assert!(read(&dir.join("bruno.json")).contains("moduleWhitelist"));
        // Not a collection: refused.
        assert!(open_collection(&d.join("elsewhere"), None).is_err());
        // Closing leaves the files.
        close_collection(&c);
        assert!(collections(&[]).is_empty() && dir.join("Ping.bru").exists());
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn changes_made_outside_show_up() {
        let d = temp();
        let project = d.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let mut c = new_collection("Api", None, Some(project.clone())).unwrap();
        let roots = [project.clone()];
        let before = fingerprint(&roots);
        assert_eq!(before, fingerprint(&roots), "nothing changed: the same");
        let r = Request { name: "One".into(), ..Default::default() };
        save_request(&mut c, &r, None).unwrap();
        assert_ne!(before, fingerprint(&roots));
        // Another file arrives (a git pull), another is edited in an editor.
        let dir = project.join("bruno/Api");
        let after_save = fingerprint(&roots);
        std::fs::write(dir.join("Two.bru"), "meta {\n  name: Two\n  seq: 2\n}\n\npost {\n  url: http://x\n}\n").unwrap();
        assert_ne!(after_save, fingerprint(&roots));
        let names = |c: &Collection| c.root.requests.iter().map(|r| format!("{} {}", r.method, r.name)).collect::<Vec<_>>();
        assert_eq!(names(&collections(&roots)[0]), ["GET One", "POST Two"]);
        std::fs::write(dir.join("Two.bru"), "meta {\n  name: Two renamed\n  seq: 2\n}\n\nput {\n  url: http://x\n}\n").unwrap();
        fingerprint(&roots); // what the panel's check does before it reads again
        assert_eq!(names(&collections(&roots)[0]), ["GET One", "PUT Two renamed"]);
        // A project's collection folder that was never opened here is found by its place.
        let found = project.join("bruno/FromGit");
        std::fs::create_dir_all(&found).unwrap();
        std::fs::write(found.join("bruno.json"), "{\"version\":\"1\",\"name\":\"From git\",\"type\":\"collection\"}").unwrap();
        assert_eq!(collections(&roots).iter().map(|c| c.name().to_string()).collect::<Vec<_>>(), ["Api", "From git"]);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn environments_are_files_and_secrets_stay_out() {
        let d = temp();
        let mut c = new_collection("Api", Some(&d), None).unwrap();
        let dir = c.dir.clone().unwrap();
        let mut e = Environment { id: new_id(), name: "Dev".into(), dir: Some(dir.clone()), ..Default::default() };
        e.vars = vec![Row::new("baseUrl", "http://localhost:3000"), Row { flag: true, ..Row::new("token", "s3cret") }];
        crate::api::save_environment(&e).unwrap();
        let text = read(&dir.join("environments/Dev.bru"));
        assert_eq!(text, "vars {\n  baseUrl: http://localhost:3000\n}\nvars:secret [\n  token\n]\n");
        let all = crate::api::environments(&[]);
        let dev = all.iter().find(|x| x.id == e.id).expect("listed");
        assert_eq!(crate::api::with_secrets(dev).vars[1].value, "s3cret");
        // Renamed: the file follows.
        let mut e2 = crate::api::with_secrets(dev);
        e2.name = "Staging".into();
        crate::api::save_environment(&e2).unwrap();
        assert!(dir.join("environments/Staging.bru").exists() && !dir.join("environments/Dev.bru").exists());
        crate::api::delete_environment(&e2).unwrap();
        assert!(!dir.join("environments/Staging.bru").exists());
        c.root.name = "Renamed".into();
        save_collection(&c).unwrap();
        assert_eq!(collections(&[])[0].name(), "Renamed");
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn collections_in_the_old_format_become_bruno_folders() {
        let d = temp();
        let project = d.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        // The old store: collection.json with the tree, a JSON file per request.
        let store = crate::api::base(Some(&project)).unwrap();
        let old = store.join("collections/c1");
        std::fs::create_dir_all(old.join("requests")).unwrap();
        let mut req = Request { name: "Login".into(), method: "POST".into(), url: "{{base}}/login".into(), auth: Auth::Bearer { token: "t".into(), prefix: "Bearer".into() }, ..Default::default() };
        req.id = "r1".into();
        let coll = serde_json::json!({
            "id": "c1",
            "root": {"id": "c1", "name": "Legacy", "folders": [{"id": "f1", "name": "Auth", "requests": [{"id": "r1", "name": "Login", "method": "POST"}], "headers": [{"key": "X-A", "value": "1"}]}]}
        });
        std::fs::write(old.join("collection.json"), serde_json::to_vec(&coll).unwrap()).unwrap();
        std::fs::write(old.join("requests/r1.json"), serde_json::to_vec(&req).unwrap()).unwrap();
        let found = collections(&[project.clone()]);
        assert_eq!(found.iter().map(|c| c.name().to_string()).collect::<Vec<_>>(), ["Legacy"]);
        let c = &found[0];
        assert_eq!((c.id.as_str(), c.root.folders[0].id.as_str()), ("c1", "f1"), "ids kept, so history and tabs still find them");
        assert!(project.join("bruno/Legacy/Auth/Login.bru").is_file() && project.join("bruno/Legacy/Auth/folder.bru").is_file());
        let r = load_request(c, "r1").unwrap();
        assert_eq!((r.name.as_str(), r.method.as_str(), r.auth.clone()), ("Login", "POST", Auth::Bearer { token: "t".into(), prefix: "Bearer".into() }));
        assert_eq!(c.root.folders[0].headers, vec![Row::new("X-A", "1")]);
        // The old files are kept as a backup, and the user is told once.
        assert!(store.join("legacy-before-bruno/collections/c1/collection.json").is_file() && !old.exists());
        // (Other tests convert too: the notices are shared.)
        let said: Vec<String> = take_notices().into_iter().filter(|s| s.contains(d.to_str().unwrap())).collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("Legacy") && said[0].contains("legacy-before-bruno"), "{said:?}");
        assert_eq!(collections(&[project.clone()]).len(), 1, "converted once");
        assert!(!take_notices().iter().any(|s| s.contains(d.to_str().unwrap())));
        std::fs::remove_dir_all(d).ok();
    }
}
