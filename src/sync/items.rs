//! What is synced, as separate small things: each setting, shortcut, connection, environment and
//! saved reply, and each file of the notes and collections, under a path of its own. Read from the
//! app's files here, and written back into them.

use super::{Config, Device};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub type Items = BTreeMap<String, Vec<u8>>;

/// What can be left out on a device: its id, what it's called, what is in it.
pub const PARTS: [(&str, &str, &str); 9] = [
    ("look", "Theme and layout", "Theme, sidebar, views and spaces"),
    ("zoom", "Zoom", "Interface and code size. Leave it out when your screens differ"),
    ("editor", "Editor", "Auto save, wrap, minimap, Markdown and the rest of Settings"),
    ("shortcuts", "Shortcuts", "The ones you changed"),
    ("connections", "Database connections", "Without their passwords"),
    ("api", "API collections and environments", "Those kept in the app; secret values stay here"),
    ("notes", "Notes: Everywhere", "With their pictures and diagrams"),
    ("project-notes", "Notes: projects", "Matched by each project's repository"),
    ("replies", "Saved replies", "For pull requests"),
];

const LOOK: [&str; 4] = ["theme", "sidebar", "nav", "spaces"];
const ZOOM: [&str; 2] = ["font_size", "ui_zoom"];
const EDITOR: [&str; 12] = ["blame", "autosave", "checks", "formatonsave", "wrap", "minimap", "changesonly", "diffinline", "mdopen", "mdeye", "stickyscroll", "updates"];

/// Files bigger than this stay here (GitHub takes none over 100 MB).
const BIG: u64 = 45 << 20;

/// The part a path belongs to; None for what this version doesn't know (left as it is).
pub fn part(path: &str) -> Option<&'static str> {
    if let Some(k) = path.strip_prefix("settings/") {
        return if LOOK.contains(&k) {
            Some("look")
        } else if ZOOM.contains(&k) {
            Some("zoom")
        } else {
            EDITOR.contains(&k).then_some("editor")
        };
    }
    let (first, rest) = path.split_once('/')?;
    match first {
        "shortcuts" => Some("shortcuts"),
        "connections" => Some("connections"),
        "replies" => Some("replies"),
        "notes" => Some("notes"),
        "api" if rest.starts_with("collections/") || rest.starts_with("environments/") => Some("api"),
        "projects" => match rest.split_once('/')?.1.split_once('/')?.0 {
            "notes" => Some("project-notes"),
            "connections" => Some("connections"),
            "environments" => Some("api"),
            _ => None,
        },
        _ => None,
    }
}

/// The project a path belongs to.
pub fn project(path: &str) -> Option<&str> {
    path.strip_prefix("projects/")?.split_once('/').map(|p| p.0)
}

/// One value, where the newest device can only replace the other's.
pub fn is_single(path: &str) -> bool {
    path.starts_with("settings/") || path.starts_with("shortcuts/")
}

pub fn is_note(path: &str) -> bool {
    matches!(part(path), Some("notes" | "project-notes")) && path.ends_with(".md")
}

/// A path that stays inside its folder whatever wrote it, and is of a kind kept there.
pub fn is_safe(path: &str) -> bool {
    let clean = path.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.contains('\\') && !p.chars().any(char::is_control));
    let ext = path.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map(|e| e.1.to_lowercase()).unwrap_or_default();
    clean
        && match part(path) {
            Some("notes" | "project-notes") => ext == "md" || (path.contains("/assets/") && matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "heic" | "avif")),
            Some("connections" | "replies") => ext == "json",
            _ => true,
        }
}

/// Whether this system can have a file by that name.
pub fn fits_here(path: &str) -> bool {
    !cfg!(windows)
        || !path.split('/').any(|p| {
            let stem = p.split('.').next().unwrap_or(p).to_uppercase();
            p.contains([':', '*', '?', '"', '<', '>', '|']) || p.ends_with(['.', ' ']) || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()))
        })
}

/// A shortcut's name as a file's (`editor::FindUsages`), and back.
fn enc(id: &str) -> String {
    id.replace('%', "%25").replace(':', "%3A").replace('/', "%2F").replace('\\', "%5C").replace(' ', "%20").replace('|', "%7C").replace('"', "%22")
}

fn dec(s: &str) -> String {
    percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned()
}

/// What a person calls it.
pub fn title(path: &str, body: Option<&[u8]>) -> String {
    let last = path.rsplit('/').next().unwrap_or(path);
    let stem = last.rsplit_once('.').map_or(last, |s| s.0);
    let json = || body.and_then(|b| serde_json::from_slice::<Value>(b).ok());
    let named = |v: Option<Value>| v.and_then(|v| v["name"].as_str().map(str::to_string)).filter(|n| !n.trim().is_empty());
    if let Some(k) = path.strip_prefix("settings/") {
        let label = match k {
            "theme" => "Theme",
            "sidebar" => "Sidebar side",
            "nav" => "Where the views are",
            "spaces" => "Where the spaces are",
            "font_size" => "Code text size",
            "ui_zoom" => "Interface zoom",
            "blame" => "Blame",
            "autosave" => "Auto save",
            "checks" => "Checks",
            "formatonsave" => "Format on save",
            "wrap" => "Wrap",
            "minimap" => "Minimap",
            "changesonly" => "Diffs: only the changes",
            "diffinline" => "Diffs: one column",
            "mdopen" => "How Markdown opens",
            "mdeye" => "Markdown's eye",
            "stickyscroll" => "Sticky scroll",
            "updates" => "Auto update",
            k => k,
        };
        return label.into();
    }
    match part(path) {
        Some("shortcuts") => format!("Shortcut: {}", dec(last).rsplit("::").next().unwrap_or_default()),
        Some("notes" | "project-notes") => format!("Note “{stem}”"),
        Some("connections") => format!("Connection “{}”", named(json()).unwrap_or_else(|| stem.into())),
        Some("api") if last.ends_with(".json") && last != "bruno.json" => format!("Environment “{}”", named(json()).unwrap_or_else(|| stem.into())),
        Some("api") => format!("API: {}", path.trim_start_matches("api/collections/").trim_end_matches(".bru")),
        Some("replies") => format!("Reply “{}”", named(json()).unwrap_or_else(|| stem.into())),
        _ => path.into(),
    }
}

/// A project's name out of its key (`github.com~sam~shelf`).
pub fn project_name(key: &str) -> String {
    let parts: Vec<&str> = key.split('~').collect();
    match parts.as_slice() {
        ["local", name, _] => name.to_string(),
        [_, rest @ ..] if !rest.is_empty() => rest.join("/"),
        _ => key.to_string(),
    }
}

// ---------------------------------------------------------------- values that name this device

/// JSON with its keys in order: the same content is the same bytes on every device.
fn tidy(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<_> = o.iter().collect();
            keys.sort_by(|a, b| a.0.cmp(b.0));
            Value::Object(keys.into_iter().map(|(k, v)| (k.clone(), tidy(v))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(tidy).collect()),
        v => v.clone(),
    }
}

pub fn bytes(v: &Value) -> Vec<u8> {
    let mut out = serde_json::to_vec_pretty(&tidy(v)).unwrap_or_default();
    out.push(b'\n');
    out
}

/// A connection's fields that are files here.
const FILES: [&str; 3] = ["ssh_key", "ca_file", "database"];

/// `/Users/sam/.ssh/key` as `~/.ssh/key`, a file of the project as `{project}/dev.db`.
fn shorten(s: &str, home: &Path, project: Option<&Path>) -> String {
    for (dir, name) in project.map(|p| (p, "{project}")).into_iter().chain([(home, "~")]) {
        if let Ok(rest) = Path::new(s).strip_prefix(dir)
            && !rest.as_os_str().is_empty()
        {
            return format!("{name}/{}", crate::system::slashed(rest));
        }
    }
    s.to_string()
}

fn lengthen(s: &str, home: &Path, project: Option<&Path>) -> String {
    for (dir, name) in project.map(|p| (p, "{project}/")).into_iter().chain([(home, "~/")]) {
        if let Some(rest) = s.strip_prefix(name) {
            return rest.split('/').fold(dir.to_path_buf(), |d, p| d.join(p)).to_string_lossy().into_owned();
        }
    }
    s.to_string()
}

// ---------------------------------------------------------------- where things are here

impl Device {
    fn api_of(&self, root: &Path) -> PathBuf {
        crate::api::project_dir(&self.dir.join("api"), root)
    }

    fn notes_of(&self, root: &Path) -> PathBuf {
        self.dir.join("notes/projects").join(crate::notes::project_folder(root))
    }

    /// Whether anything is kept here for a project.
    pub fn has_things(&self, root: &Path) -> bool {
        let notes = std::fs::read_dir(self.notes_of(root)).is_ok_and(|mut d| d.next().is_some());
        notes || self.api_of(root).join("environments.json").is_file()
    }

    /// The file a note or a collection's file is, here.
    pub fn file(&self, cfg: &Config, path: &str) -> Option<PathBuf> {
        let under = |dir: PathBuf, rest: &str| Some(rest.split('/').fold(dir, |d, p| d.join(p)));
        if let Some(rest) = path.strip_prefix("notes/") {
            return under(self.dir.join("notes/everywhere"), rest);
        }
        if let Some(rest) = path.strip_prefix("api/collections/") {
            return under(self.dir.join("api/collections"), rest);
        }
        let (key, rest) = path.strip_prefix("projects/")?.split_once('/')?;
        under(self.notes_of(cfg.projects.get(key)?), rest.strip_prefix("notes/")?)
    }

    /// The list a connection, an environment or a reply is in.
    fn list(&self, cfg: &Config, path: &str) -> Option<PathBuf> {
        let (dir, _) = path.rsplit_once('/')?;
        match dir {
            "connections" => Some(self.dir.join("connections.json")),
            "replies" => Some(self.dir.join("saved-replies.json")),
            "api/environments" => Some(self.dir.join("api/environments.json")),
            _ => {
                let (key, what) = dir.strip_prefix("projects/")?.split_once('/')?;
                let root = cfg.projects.get(key)?;
                match what {
                    "connections" => Some(self.dir.join("connections.json")),
                    "environments" => Some(self.api_of(root).join("environments.json")),
                    _ => None,
                }
            }
        }
    }
}

/// `key = value` lines.
fn lines(p: &Path, sep: &str) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(p).unwrap_or_default();
    text.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| l.split_once(sep)).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

/// A JSON list (none: empty). One that can't be read stops the sync: it isn't an empty one.
fn list(p: &Path) -> Result<Vec<Value>, String> {
    match std::fs::read(p) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{} can't be read: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

fn reply_id(v: &Value) -> String {
    super::id(v["text"].as_str().unwrap_or_default().as_bytes())[..16].to_string()
}

fn id_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path).trim_end_matches(".json")
}

/// Everything synced, as it is here now, and the paths that are here but can't go.
pub fn gather(dev: &Device, cfg: &Config) -> Result<(Items, BTreeSet<String>), String> {
    let (mut out, mut stay) = (Items::new(), BTreeSet::new());
    for (k, v) in lines(&dev.dir.join("settings"), "=") {
        out.insert(format!("settings/{k}"), v.into_bytes());
    }
    for (k, v) in lines(&dev.dir.join("keys"), " = ").into_iter().filter(|(k, _)| k != "version") {
        out.insert(format!("shortcuts/{}", enc(&k)), v.into_bytes());
    }
    let roots: BTreeMap<&Path, &str> = cfg.projects.iter().map(|(k, p)| (p.as_path(), k.as_str())).collect();
    for mut c in list(&dev.dir.join("connections.json"))? {
        let Some(id) = c["id"].as_str().filter(|i| i.chars().all(|c| c.is_ascii_alphanumeric())).map(str::to_string) else { continue };
        let root = c["project"].as_str().map(PathBuf::from);
        let at = match root.as_deref().map(|r| roots.get(r)) {
            None => format!("connections/{id}.json"),
            Some(Some(key)) => format!("projects/{key}/connections/{id}.json"),
            Some(None) => continue,
        };
        let Some(o) = c.as_object_mut() else { continue };
        o.remove("project");
        for f in FILES {
            if let Some(Value::String(s)) = o.get_mut(f) {
                *s = shorten(s, &dev.home, root.as_deref());
            }
        }
        out.insert(at, bytes(&c));
    }
    let envs = std::iter::once((dev.dir.join("api/environments.json"), "api/environments".to_string())).chain(cfg.projects.iter().map(|(k, p)| (dev.api_of(p).join("environments.json"), format!("projects/{k}/environments"))));
    for (file, at) in envs {
        for mut e in list(&file)? {
            let Some(id) = e["id"].as_str().filter(|i| i.chars().all(|c| c.is_ascii_alphanumeric())).map(str::to_string) else { continue };
            if let Some(o) = e.as_object_mut() {
                // Files and folders of this device.
                for k in ["project", "dir", "dotenv"] {
                    o.remove(k);
                }
                // (Secret values aren't in the file; never, should one be.)
                for v in o.get_mut("vars").and_then(Value::as_array_mut).into_iter().flatten().filter(|v| v["flag"] == true) {
                    v["value"] = "".into();
                }
            }
            out.insert(format!("{at}/{id}.json"), bytes(&e));
        }
    }
    for r in list(&dev.dir.join("saved-replies.json"))? {
        out.insert(format!("replies/{}.json", reply_id(&r)), bytes(&r));
    }
    let mut trees = vec![(dev.dir.join("notes/everywhere"), "notes".to_string()), (dev.dir.join("api/collections"), "api/collections".to_string())];
    trees.extend(cfg.projects.iter().map(|(k, p)| (dev.notes_of(p), format!("projects/{k}/notes"))));
    for (dir, at) in trees {
        walk(&dir, &at, &mut out, &mut stay)?;
    }
    out.retain(|p, _| is_safe(p));
    Ok((out, stay))
}

fn walk(dir: &Path, at: &str, out: &mut Items, stay: &mut BTreeSet<String>) -> Result<(), String> {
    let all = match std::fs::read_dir(dir) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        // Not an empty folder: what's in it isn't gone.
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    for e in all {
        let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
        let Ok(name) = e.file_name().into_string() else { continue };
        let Ok(kind) = e.file_type() else { continue };
        let path = format!("{at}/{name}");
        if name.starts_with('.') || name == "node_modules" || crate::secrets::is_env_file(&name) {
            continue;
        }
        if kind.is_dir() {
            walk(&e.path(), &path, out, stay)?;
        } else if kind.is_file() && !name.ends_with(".part") && !name.ends_with(".tmp") {
            if e.metadata().is_ok_and(|m| m.len() > BIG) {
                stay.insert(path);
                continue;
            }
            match std::fs::read(e.path()) {
                Ok(b) => {
                    out.insert(path, b);
                }
                Err(_) => {
                    stay.insert(path);
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- writing it here

/// Something to write here (None: it's gone), over what was here when it was decided.
#[derive(Clone, Debug)]
pub struct Change {
    pub path: String,
    /// The id of what was here.
    pub over: Option<String>,
    pub new: Option<Vec<u8>>,
}

impl Change {
    /// A file of its own, not a line or a piece of one the windows write too.
    pub fn is_file(&self) -> bool {
        !is_single(&self.path) && !matches!(part(&self.path), Some("connections" | "replies")) && !(self.path.contains("/environments/") && !self.path.starts_with("api/collections/"))
    }
}

/// Writes changes to files. Gives those done; the rest changed meanwhile, or couldn't be written.
pub fn write_files(dev: &Device, cfg: &Config, changes: &[Change]) -> BTreeSet<String> {
    let mut done = BTreeSet::new();
    // What goes first: a note moved to another folder may take the place of a folder.
    for c in changes.iter().filter(|c| c.new.is_none()).chain(changes.iter().filter(|c| c.new.is_some())) {
        let Some(file) = dev.file(cfg, &c.path) else { continue };
        if std::fs::read(&file).ok().map(|b| super::id(&b)) != c.over {
            continue;
        }
        let ok = match &c.new {
            Some(b) => {
                let part = file.with_file_name(format!("{}.part", file.file_name().unwrap_or_default().to_string_lossy()));
                file.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&part, b).and_then(|_| std::fs::rename(&part, &file)).is_ok()
            }
            None => {
                // To the Trash, as when it's deleted here by hand.
                let gone = !file.exists() || (!cfg!(test) && trash::delete(&file).is_ok()) || std::fs::remove_file(&file).is_ok();
                let stop = [dev.dir.join("notes/everywhere"), dev.dir.join("api/collections"), dev.dir.join("notes/projects")];
                let mut up = file.parent();
                while let Some(d) = up.filter(|d| !stop.iter().any(|s| s == d) && std::fs::remove_dir(d).is_ok()) {
                    up = d.parent();
                }
                gone
            }
        };
        if ok {
            done.insert(c.path.clone());
        }
    }
    done
}

/// Writes changes to the settings, shortcuts, connections, environments and replies. Quick, and
/// done on the thread the windows write them on. Gives those done.
pub fn write_values(dev: &Device, cfg: &Config, changes: &[Change]) -> BTreeSet<String> {
    let mut done = BTreeSet::new();
    let Ok((now, _)) = gather_values(dev, cfg) else { return done };
    let still: Vec<&Change> = changes.iter().filter(|c| now.get(&c.path).map(|b| super::id(b)) == c.over).collect();
    for (file, prefix, sep) in [("settings", "settings/", " = "), ("keys", "shortcuts/", " = ")] {
        let mine: Vec<&&Change> = still.iter().filter(|c| c.path.starts_with(prefix)).collect();
        if mine.is_empty() {
            continue;
        }
        let p = dev.dir.join(file);
        let text = std::fs::read_to_string(&p).unwrap_or_else(|_| if file == "keys" { "version = 2\n".into() } else { "v = 2\n".into() });
        let mut all: Vec<String> = text.lines().map(str::to_string).collect();
        for c in &mine {
            let name = c.path[prefix.len()..].to_string();
            let name = if file == "keys" { dec(&name) } else { name };
            let line = c.new.as_ref().map(|v| format!("{name}{sep}{}", String::from_utf8_lossy(v).replace(['\n', '\r'], " ")));
            let at = all.iter().position(|l| l.split_once(if file == "keys" { " = " } else { "=" }).is_some_and(|(k, _)| k.trim() == name));
            match (at, line) {
                (Some(i), Some(l)) => all[i] = l,
                (None, Some(l)) => all.push(l),
                (Some(i), None) => {
                    all.remove(i);
                }
                (None, None) => {}
            }
        }
        if std::fs::create_dir_all(&dev.dir).and_then(|_| std::fs::write(&p, all.join("\n") + "\n")).is_ok() {
            done.extend(mine.iter().map(|c| c.path.clone()));
        }
    }
    let mut lists: BTreeMap<PathBuf, Vec<&Change>> = BTreeMap::new();
    for c in still.iter().filter(|c| !is_single(&c.path)) {
        if let Some(p) = dev.list(cfg, &c.path) {
            lists.entry(p).or_default().push(c);
        }
    }
    for (p, mut mine) in lists {
        let Ok(mut all) = list(&p) else { continue };
        // Gone first: a connection moved to a project is one gone and one new, by the same id.
        mine.sort_by_key(|c| c.new.is_some());
        for c in &mine {
            let root = project(&c.path).and_then(|k| cfg.projects.get(k));
            let id = id_of(&c.path);
            let reply = c.path.starts_with("replies/");
            let is_it = |v: &Value| if reply { reply_id(v) == id } else { v["id"] == id };
            let at = all.iter().position(is_it);
            let Some(body) = &c.new else {
                if let Some(i) = at {
                    all.remove(i);
                }
                continue;
            };
            let Ok(mut v) = serde_json::from_slice::<Value>(body) else { continue };
            let old = at.map(|i| all[i].clone()).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                adapt(o, &old, &c.path, dev, root.map(PathBuf::as_path));
            }
            match at {
                Some(i) => all[i] = v,
                None => all.push(v),
            }
        }
        let ok = p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && {
            let tmp = p.with_extension("json.part");
            std::fs::write(&tmp, serde_json::to_vec_pretty(&all).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, &p)).is_ok()
        };
        if ok {
            done.extend(mine.iter().map(|c| c.path.clone()));
        }
    }
    done
}

/// What is this device's own in a connection or an environment, put back.
fn adapt(o: &mut Map<String, Value>, old: &Value, path: &str, dev: &Device, root: Option<&Path>) {
    match part(path) {
        Some("connections") => {
            o.insert("project".into(), root.map_or(Value::Null, |r| r.to_string_lossy().into()));
            for f in FILES {
                if let Some(Value::String(s)) = o.get_mut(f) {
                    *s = lengthen(s, &dev.home, root);
                }
            }
        }
        Some("api") => {
            if let Some(d) = old.get("dotenv") {
                o.insert("dotenv".into(), d.clone());
            }
        }
        _ => {}
    }
}

/// Only what `write_values` writes.
fn gather_values(dev: &Device, cfg: &Config) -> Result<(Items, BTreeSet<String>), String> {
    gather(dev, cfg).map(|(mut all, s)| {
        all.retain(|p, _| !Change { path: p.clone(), over: None, new: None }.is_file());
        (all, s)
    })
}

// ---------------------------------------------------------------- both changed it

/// What changed in both, put together; None when both changed the same value.
pub fn merge_json(base: &Value, mine: &Value, theirs: &Value) -> Option<Value> {
    if mine == theirs || theirs == base {
        return Some(mine.clone());
    }
    if mine == base {
        return Some(theirs.clone());
    }
    match (mine, theirs) {
        (Value::Object(a), Value::Object(b)) => {
            let mut out = Map::new();
            for k in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
                let was = base.get(k);
                match (a.get(k), b.get(k)) {
                    (Some(x), Some(y)) => {
                        out.insert(k.clone(), merge_json(was.unwrap_or(&Value::Null), x, y)?);
                    }
                    // Taken out in one, as it was in the other: gone. Changed there: kept.
                    (Some(x), None) | (None, Some(x)) if was != Some(x) => {
                        out.insert(k.clone(), x.clone());
                    }
                    _ => {}
                }
            }
            Some(Value::Object(out))
        }
        // Rows with a name each (an environment's variables).
        (Value::Array(a), Value::Array(b)) => {
            let named = |v: &[Value]| -> Option<Vec<(String, Value)>> {
                let rows: Vec<(String, Value)> = v.iter().map(|r| Some((r.get("key")?.as_str()?.to_string(), r.clone()))).collect::<Option<_>>()?;
                let names: BTreeSet<&String> = rows.iter().map(|r| &r.0).collect();
                (names.len() == rows.len()).then_some(rows)
            };
            let (a, b, was) = (named(a)?, named(b)?, named(base.as_array().map(Vec::as_slice).unwrap_or_default())?);
            let get = |l: &[(String, Value)], k: &str| l.iter().find(|r| r.0 == k).map(|r| r.1.clone());
            let mut out = Vec::new();
            for (k, _) in a.iter().chain(b.iter().filter(|r| !a.iter().any(|x| x.0 == r.0))) {
                match (get(&a, k), get(&b, k), get(&was, k)) {
                    (Some(x), Some(y), w) => out.push(merge_json(&w.unwrap_or(Value::Null), &x, &y)?),
                    (Some(x), None, w) | (None, Some(x), w) if w.as_ref() != Some(&x) => out.push(x),
                    _ => {}
                }
            }
            Some(Value::Array(out))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------- what shouldn't leave

/// What looks like a password or a key typed into a note, a request or an environment.
pub fn secret_in(path: &str, body: &[u8]) -> Option<String> {
    if !matches!(part(path), Some("notes" | "project-notes" | "api" | "replies")) {
        return None;
    }
    let text = std::str::from_utf8(body).ok()?;
    if let Some(found) = text.lines().filter(|l| l.len() < 20_000).find_map(crate::secrets::scan_line) {
        return Some(found);
    }
    // (`{{token}}` names a variable: that's how it should be.)
    let typed = |v: &str| {
        let v = v.trim().trim_matches('"');
        v.len() >= 6 && !v.contains("{{")
    };
    let telling = |k: &str| {
        let k = k.to_lowercase();
        ["password", "passwd", "secret", "token", "api_key", "api-key", "apikey", "authorization", "private_key"].iter().any(|w| k.contains(w))
    };
    if path.ends_with(".bru") {
        let mut block = String::new();
        for l in text.lines() {
            if !l.starts_with(' ') && l.trim_end().ends_with('{') {
                block = l.trim_end().trim_end_matches('{').trim().to_string();
            } else if l.starts_with('}') {
                block.clear();
            } else if let Some((k, v)) = l.split_once(':')
                && (block.starts_with("auth") || block == "headers" || block.starts_with("vars") && !block.ends_with(":secret"))
                && (telling(k) || block == "auth:apikey" && k.trim() == "value")
                && !matches!(k.trim(), "access_token_url" | "refresh_token_url" | "token_placement" | "token_header_prefix" | "token_query_key" | "token_id" | "credentials_id")
                && typed(v)
            {
                return Some(format!("“{}” is typed in as it is", k.trim().trim_start_matches('~')));
            }
        }
    } else if path.ends_with(".json")
        && let Ok(v) = serde_json::from_str::<Value>(text)
    {
        for r in v["vars"].as_array().into_iter().flatten().filter(|r| r["flag"] != true) {
            if let (Some(k), Some(val)) = (r["key"].as_str(), r["value"].as_str())
                && telling(k)
                && typed(val)
            {
                return Some(format!("“{k}” isn't marked as a secret"));
            }
        }
    }
    None
}
