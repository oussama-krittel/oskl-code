//! Settings, shortcuts, notes, connections and API collections, the same on every device: kept in
//! a private Git repository of the person's own (GitHub, or any other).
//!
//! Each thing is a small file there (`items`). A sync compares three states of each: here, there,
//! and as it was when both last agreed (`Base`). Changed on one side only: the other gets it.
//! Changed on both: put together where that's possible, else it's asked, and until it's answered
//! each device keeps its own. Nothing is overwritten that isn't in the repository's history, or
//! put aside in `sync/replaced`. Passwords are in the system's own store and never part of this.
//!
//! It runs in three steps, since windows write some of these files too: `look` (reads, asks,
//! decides), `Plan::values` (on the windows' thread), `Plan::finish` (notes and sending).

pub mod items;
mod remote;

use items::{Change, Items};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The marker that a repository is this app's, and the form its files are in.
const MARKER: &str = "oskl-sync.json";
const FORM: u64 = 1;
const README: &str = "# OSKL Code sync\n\nSettings, shortcuts, notes, connections and API collections of [OSKL Code](https://github.com/oussama-krittel/oskl-code), kept the same on every device by the app. Keep this repository private.\n\nPasswords and secret values aren't here: they stay in each device's own password store. Older versions of everything are in the history.\n";

/// How often it syncs by itself, in minutes.
pub const EVERY: [(u32, &str); 5] = [(5, "5 min"), (15, "15 min"), (30, "30 min"), (60, "1 hour"), (1440, "1 day")];

/// Git's own id of a file's content.
pub fn id(b: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(format!("blob {}\0", b.len()));
    h.update(b);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Where the app keeps its files, and the home folder paths are shortened by.
#[derive(Clone, Debug)]
pub struct Device {
    pub dir: PathBuf,
    pub home: PathBuf,
}

impl Device {
    pub fn here() -> Option<Device> {
        // (A test's own, as its settings.)
        let dir = crate::settings::path()?.parent()?.to_path_buf();
        Some(Device { dir, home: std::env::var_os("HOME").map(PathBuf::from)? })
    }

    fn own(&self) -> PathBuf {
        self.dir.join("sync")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    /// The repository's address (empty: not connected).
    pub repo: String,
    /// Signed in through the GitHub CLI.
    pub gh: bool,
    pub auto: bool,
    /// Minutes between two syncs by itself.
    pub every: u32,
    /// The parts and the projects left out on this device.
    pub off: BTreeSet<String>,
    pub off_projects: BTreeSet<String>,
    /// Things that look like they hold a password and may go all the same.
    pub allowed: BTreeSet<String>,
    /// The projects known here: their key in the repository, and their folder.
    pub projects: BTreeMap<String, PathBuf>,
    /// Many things deleted at once go through, this one time.
    pub delete_many: bool,
    /// When it last went through (unix seconds).
    pub last: i64,
}

impl Default for Config {
    fn default() -> Self {
        Config { repo: String::new(), gh: false, auto: true, every: 15, off: BTreeSet::new(), off_projects: BTreeSet::new(), allowed: BTreeSet::new(), projects: BTreeMap::new(), delete_many: false, last: 0 }
    }
}

/// One change of the configuration at a time: the windows and a sync both make them.
static WRITING: Mutex<()> = Mutex::new(());

impl Config {
    pub fn load(dev: &Device) -> Config {
        std::fs::read(dev.own().join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Changes what is on disk now, not what was read some time ago.
    pub fn edit(dev: &Device, f: impl FnOnce(&mut Config)) -> Config {
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = Config::load(dev);
        f(&mut c);
        std::fs::create_dir_all(dev.own()).ok();
        crate::util::write_private(&dev.own().join("config.json"), &serde_json::to_vec_pretty(&c).unwrap_or_default()).ok();
        c
    }

    pub fn connected(&self) -> bool {
        !self.repo.is_empty()
    }

    /// Whether a path is this device's to sync.
    fn has(&self, path: &str) -> bool {
        items::part(path).is_some_and(|p| !self.off.contains(p)) && items::project(path).is_none_or(|k| self.projects.contains_key(k) && !self.off_projects.contains(k))
    }

    /// The page of the repository, to open.
    pub fn page(&self) -> Option<String> {
        remote::web_address(&self.repo).map(|u| u.trim_end_matches(".git").to_string())
    }
}

/// As both sides last had it: each path's id, and the text of what can be put together.
struct Base {
    dir: PathBuf,
    ids: BTreeMap<String, String>,
}

impl Base {
    fn load(dev: &Device) -> Base {
        let ids = std::fs::read(dev.own().join("base.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Base { dir: dev.own().join("base"), ids }
    }

    fn text(&self, path: &str) -> Option<Vec<u8>> {
        let id = self.ids.get(path)?;
        std::fs::read(self.dir.join(id)).ok().filter(|b| super::sync::id(b) == *id)
    }

    fn set(&mut self, path: &str, body: Option<&[u8]>) {
        let Some(b) = body else {
            self.ids.remove(path);
            return;
        };
        let new = id(b);
        if merges(path) && !self.dir.join(&new).exists() {
            std::fs::create_dir_all(&self.dir).ok();
            std::fs::write(self.dir.join(&new), b).ok();
        }
        self.ids.insert(path.to_string(), new);
    }

    fn save(&self, dev: &Device) -> Result<(), Fail> {
        std::fs::create_dir_all(dev.own()).ok();
        crate::util::write_private(&dev.own().join("base.json"), &serde_json::to_vec(&self.ids).unwrap_or_default()).map_err(|e| Fail::Other(format!("The sync's own notes couldn't be saved: {e}")))?;
        let kept: BTreeSet<&String> = self.ids.values().collect();
        for f in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if !kept.contains(&f.file_name().to_string_lossy().into_owned()) {
                std::fs::remove_file(f.path()).ok();
            }
        }
        Ok(())
    }
}

/// Whether two changed versions can be put together.
fn merges(path: &str) -> bool {
    path.ends_with(".md") || path.ends_with(".bru") || path.ends_with(".json")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    NoGit,
    Offline,
    SignedOut,
    Gone,
    /// The repository holds something else.
    Foreign,
    /// Written by a newer version of the app.
    Newer,
    Public,
    /// Another copy of the app is at it.
    Busy,
    /// Another device was first: once more.
    Again,
    Other(String),
}

impl Fail {
    pub fn say(&self, gh: bool) -> String {
        match self {
            Fail::NoGit => "Git isn't installed, and sync needs it. Everything stays on this device until then.".into(),
            Fail::Offline => "The repository can't be reached. Your changes stay here and go at the next sync.".into(),
            Fail::SignedOut if gh => "GitHub isn't signed in on this device. Your changes stay here until it is.".into(),
            Fail::SignedOut => "The repository didn't let this device in: check the sign-in or the SSH key Git uses for it.".into(),
            Fail::Gone => "The repository isn't there, or this account can't see it.".into(),
            Fail::Foreign => "This repository holds something else. Use an empty one.".into(),
            Fail::Newer => "Another device has a newer OSKL Code. Update this one to go on syncing.".into(),
            Fail::Public => "Anybody can read this repository. Make it private, then sync again: nothing was sent.".into(),
            Fail::Busy => "Another OSKL Code is syncing right now.".into(),
            Fail::Again => "Other devices kept changing things. It goes on at the next sync.".into(),
            Fail::Other(e) => e.clone(),
        }
    }
}

/// Changed on two devices, and only a person can say which.
#[derive(Clone, Debug, PartialEq)]
pub struct Clash {
    pub path: String,
    pub title: String,
    pub mine: Vec<u8>,
    pub theirs: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    Mine,
    Theirs,
    /// Notes: the other one beside it.
    Both,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub sent: usize,
    /// What changed here: each path, and whether it's new.
    pub changed: Vec<(String, bool)>,
    pub clashes: Vec<Clash>,
    /// Looks like it holds a password: its path, its name and what was seen.
    pub held: Vec<(String, String, String)>,
    /// Projects other devices have things for, and which folder they are here isn't known: key, name.
    pub waiting: Vec<(String, String)>,
    /// Folders not synced: another folder here is the same project.
    pub twins: Vec<PathBuf>,
    /// What can't be here or go: its name and why.
    pub left: Vec<(String, String)>,
    /// So many deleted at once that it's asked first.
    pub many_gone: usize,
    /// Values of this device replaced by the first sync are in this folder.
    pub put_aside: Option<PathBuf>,
}

impl Report {
    /// How many things wait for an answer.
    pub fn asks(&self) -> usize {
        self.clashes.len() + self.held.len() + (self.many_gone > 0) as usize
    }
}

/// One sync at a time, whichever copy of the app does it.
struct Lock(PathBuf);

impl Lock {
    fn take(dev: &Device) -> Result<Lock, Fail> {
        let p = dev.own().join("lock");
        std::fs::create_dir_all(dev.own()).ok();
        // One left by a copy that was stopped.
        let old = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 600);
        if old {
            std::fs::remove_file(&p).ok();
        }
        std::fs::OpenOptions::new().write(true).create_new(true).open(&p).map(|_| Lock(p)).map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { Fail::Busy } else { Fail::Other(e.to_string()) })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

/// What a sync will do.
pub struct Plan {
    dev: Device,
    cfg: Config,
    remote: remote::Remote,
    /// The commit it was decided on.
    head: Option<String>,
    base: Base,
    changes: Vec<Change>,
    /// What each path is there, for the base once it's here.
    there: BTreeMap<String, Option<Vec<u8>>>,
    push: BTreeMap<String, Option<Vec<u8>>>,
    marked: bool,
    done: BTreeSet<String>,
    report: Report,
    _lock: Lock,
}

/// The projects whose things are here: the folders opened lately, and those already known.
fn find_projects(dev: &Device, cfg: &mut Config, theirs: &BTreeSet<String>, report: &mut Report) {
    let text = std::fs::read_to_string(dev.dir.join("settings")).unwrap_or_default();
    let mut roots: Vec<PathBuf> = text.lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| k.trim() == "recent").map(|(_, v)| PathBuf::from(v.trim())).collect();
    let conns: Vec<serde_json::Value> = std::fs::read(dev.dir.join("connections.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let of_conns: Vec<PathBuf> = conns.iter().filter_map(|c| c["project"].as_str()).map(PathBuf::from).collect();
    for r in &of_conns {
        if !roots.contains(r) {
            roots.push(r.clone());
        }
    }
    let known: BTreeSet<PathBuf> = cfg.projects.values().cloned().collect();
    let wanted = theirs.iter().any(|k| !cfg.projects.contains_key(k) && !cfg.off_projects.contains(k));
    // (The folder of windows without a project is none.)
    for root in roots.into_iter().filter(|r| !known.contains(r) && r.is_dir() && !r.starts_with(&dev.dir)) {
        let has = of_conns.contains(&root) || dev.has_things(&root);
        if !has && !wanted {
            continue;
        }
        let key = match remote::project_address(&root) {
            Some(at) => at.replace('/', "~").chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '~') { c } else { '_' }).collect(),
            None if !has => continue,
            None => {
                let name: String = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' }).collect();
                let own = id(format!("{}{:?}", root.display(), std::time::SystemTime::now()).as_bytes());
                format!("local~{name}~{}", &own[..8])
            }
        };
        match cfg.projects.get(&key) {
            // Two folders of one project: the first stays the one synced, while it's there.
            Some(p) if p.is_dir() => {
                if has {
                    report.twins.push(root);
                }
            }
            _ if has || theirs.contains(&key) => {
                cfg.projects.insert(key, root);
            }
            _ => {}
        }
    }
    report.waiting = theirs.iter().filter(|k| !cfg.projects.contains_key(*k) && !cfg.off_projects.contains(*k)).map(|k| (k.clone(), items::project_name(k))).collect();
}

/// Reads both sides and decides. Changes nothing here but the sync's own files.
pub fn look(dev: &Device) -> Result<Plan, Fail> {
    let lock = Lock::take(dev)?;
    let mut cfg = Config::load(dev);
    if !cfg.connected() {
        return Err(Fail::Other("Sync isn't connected".into()));
    }
    let remote = remote::Remote::new(dev.own().join("repo.git"), &cfg.repo, cfg.gh);
    check_private(dev, &cfg.repo)?;
    let head = remote.fetch()?;
    let mut theirs = match &head {
        Some(sha) => remote.tree(sha)?,
        None => BTreeMap::new(),
    };
    let marked = theirs.contains_key(MARKER);
    if marked {
        let m = remote.read(&[theirs[MARKER].clone()])?;
        let form = m.values().next().and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok()).and_then(|v| v["form"].as_u64());
        if form.is_none_or(|f| f > FORM) {
            return Err(Fail::Newer);
        }
    } else if theirs.keys().any(|p| !["readme.md", "readme", "license", "license.md", ".gitignore", ".gitattributes"].contains(&p.to_lowercase().as_str())) {
        // (A new repository may come with these.)
        return Err(Fail::Foreign);
    }
    theirs.retain(|p, _| items::is_safe(p));
    let mut report = Report::default();
    let before = cfg.projects.clone();
    let keys: BTreeSet<String> = theirs.keys().filter_map(|p| items::project(p)).map(str::to_string).collect();
    find_projects(dev, &mut cfg, &keys, &mut report);
    let mut base = Base::load(dev);
    if cfg.projects != before {
        let found = cfg.projects.clone();
        cfg = Config::edit(dev, |c| {
            for (k, p) in found {
                c.projects.entry(k).and_modify(|x| if !x.is_dir() { *x = p.clone() }).or_insert(p);
            }
        });
        // Another folder than before: what's in it is new, not what was left of the other's.
        base.ids.retain(|p, _| items::project(p).is_none_or(|k| before.get(k) == cfg.projects.get(k)));
    }
    // What was left out since: both sides start afresh when it's back.
    base.ids.retain(|p, _| cfg.has(p));

    let (mine, stay) = items::gather(dev, &cfg).map_err(Fail::Other)?;
    for p in &stay {
        report.left.push((items::title(p, None), "too big, or it can't be read".into()));
    }
    let ids: BTreeMap<&str, String> = mine.iter().filter(|(p, _)| cfg.has(p)).map(|(p, b)| (p.as_str(), id(b))).collect();
    let was: BTreeSet<String> = base.ids.keys().cloned().collect();
    let all: BTreeSet<&str> = was.iter().map(String::as_str).chain(ids.keys().copied()).chain(theirs.keys().map(String::as_str)).filter(|p| cfg.has(p) && !stay.contains(*p)).collect();

    enum Way {
        Same,
        Take,
        Push,
        Both,
    }
    let mut ways: Vec<(&str, Way)> = Vec::new();
    for path in all {
        let (b, m, t) = (base.ids.get(path), ids.get(path), theirs.get(path));
        let way = if m == t {
            Way::Same
        } else if b == m {
            Way::Take
        } else if b == t {
            // A setting isn't deleted, only missing from a file that is.
            if m.is_none() && path.starts_with("settings/") { Way::Take } else { Way::Push }
        } else if m.is_none() || (b.is_none() && items::is_single(path) && t.is_some()) {
            // Deleted here and changed there: it stays. A first sync: the others' values.
            Way::Take
        } else if t.is_none() {
            Way::Push
        } else {
            Way::Both
        };
        if matches!(way, Way::Take) && t.is_some() && !items::fits_here(path) {
            report.left.push((items::title(path, None), "its name can't be used on Windows: rename it on the other device".into()));
            continue;
        }
        ways.push((path, way));
    }

    // Everything of a kind gone at once is more likely a lost folder than a wish.
    let gone: Vec<&str> = ways.iter().filter(|(p, w)| matches!(w, Way::Push) && !ids.contains_key(p)).map(|w| w.0).collect();
    let mut hold: BTreeSet<&str> = BTreeSet::new();
    if !cfg.delete_many {
        for (part, _, _) in items::PARTS {
            let of = |p: &&str| items::part(p) == Some(part);
            let (n, had) = (gone.iter().filter(|p| of(p)).count(), base.ids.keys().filter(|p| of(&p.as_str())).count());
            if (n >= 3 && n == had) || (n >= 10 && n * 2 > had) {
                hold.extend(gone.iter().copied().filter(|p| of(p)));
            }
        }
    }
    report.many_gone = hold.len();

    let need: Vec<String> = ways.iter().filter(|(_, w)| matches!(w, Way::Take | Way::Both)).filter_map(|(p, _)| theirs.get(*p)).cloned().collect::<BTreeSet<_>>().into_iter().collect();
    let bodies = remote.read(&need)?;
    let body = |p: &str| theirs.get(p).and_then(|i| bodies.get(i)).cloned();
    let mut plan = Plan { dev: dev.clone(), cfg: cfg.clone(), remote, head, base, changes: Vec::new(), there: BTreeMap::new(), push: BTreeMap::new(), marked, done: BTreeSet::new(), report, _lock: lock };
    let own: Vec<String> = ways.iter().map(|w| w.0.to_string()).collect();
    for (path, way) in own.into_iter().zip(ways.iter().map(|w| &w.1)) {
        let here = mine.get(&path);
        let over = ids.get(path.as_str()).cloned();
        match way {
            Way::Same => plan.base.set(&path, here.map(Vec::as_slice)),
            Way::Take => {
                let new = body(&path);
                if theirs.contains_key(&path) && new.is_none() {
                    return Err(Fail::Other("A file is missing from the repository's answer".into()));
                }
                plan.there.insert(path.clone(), new.clone());
                plan.changes.push(Change { path, over, new });
            }
            Way::Push if hold.contains(path.as_str()) => {}
            Way::Push => plan.push(path, here.cloned()),
            Way::Both => {
                let (Some(m), Some(t)) = (here.cloned(), body(&path)) else { continue };
                match together(dev, &path, plan.base.text(&path), &m, &t) {
                    Some(new) => {
                        if new != t {
                            plan.push(path.clone(), Some(new.clone()));
                        }
                        plan.there.insert(path.clone(), Some(t));
                        if new != m {
                            plan.changes.push(Change { path, over, new: Some(new) });
                        } else {
                            plan.done.insert(path);
                        }
                    }
                    None => plan.report.clashes.push(Clash { title: items::title(&path, Some(&m)), path, mine: m, theirs: t }),
                }
            }
        }
    }
    Ok(plan)
}

/// Both versions as one, when what changed in each doesn't touch.
fn together(dev: &Device, path: &str, base: Option<Vec<u8>>, mine: &[u8], theirs: &[u8]) -> Option<Vec<u8>> {
    if path.ends_with(".json") {
        let read = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).ok();
        let was = base.as_deref().and_then(read).unwrap_or(serde_json::Value::Null);
        return items::merge_json(&was, &read(mine)?, &read(theirs)?).map(|v| items::bytes(&v));
    }
    if !merges(path) {
        return None;
    }
    match base {
        Some(b) => remote::merge_text(&dev.own().join("tmp"), mine, &b, theirs),
        // Never the same before (today's page, begun on two devices): only when one holds the other.
        None if theirs.trim_ascii().is_empty() || mine.starts_with(theirs.trim_ascii_end()) => Some(mine.to_vec()),
        None if mine.trim_ascii().is_empty() || theirs.starts_with(mine.trim_ascii_end()) => Some(theirs.to_vec()),
        None => None,
    }
}

impl Plan {
    fn push(&mut self, path: String, body: Option<Vec<u8>>) {
        if let Some(b) = &body
            && !self.cfg.allowed.contains(&path)
            && let Some(what) = items::secret_in(&path, b)
        {
            self.report.held.push((path.clone(), items::title(&path, Some(b)), what));
            return;
        }
        self.push.insert(path, body);
    }

    /// Puts aside what a first sync replaces: it was never sent anywhere.
    fn keep(&mut self, all: &[Change], mine: &Items) {
        let first: Vec<&Change> = all.iter().filter(|c| c.over.is_some() && !self.base.ids.contains_key(&c.path)).collect();
        if first.is_empty() {
            return;
        }
        let dir = self.dev.own().join("replaced").join(chrono::Local::now().format("%Y-%m-%d %H.%M.%S").to_string());
        for c in first {
            if let Some(b) = mine.get(&c.path) {
                let p = c.path.split('/').fold(dir.clone(), |d, s| d.join(s));
                p.parent().map(std::fs::create_dir_all);
                std::fs::write(p, b).ok();
            }
        }
        self.report.put_aside = Some(dir);
    }

    /// The values the windows write too: on their thread. Gives the paths changed.
    pub fn values(&mut self) -> BTreeSet<String> {
        let mine: Vec<Change> = self.changes.iter().filter(|c| !c.is_file()).cloned().collect();
        if mine.is_empty() {
            return BTreeSet::new();
        }
        if let Ok((now, _)) = items::gather(&self.dev, &self.cfg) {
            self.keep(&mine, &now);
        }
        let done = items::write_values(&self.dev, &self.cfg, &mine);
        self.done.extend(done.iter().cloned());
        done
    }

    /// The notes and collections, then sends what changed here.
    pub fn finish(mut self) -> Result<Report, Fail> {
        let files: Vec<Change> = self.changes.iter().filter(|c| c.is_file()).cloned().collect();
        self.done.extend(items::write_files(&self.dev, &self.cfg, &files));
        for c in files.iter().filter(|c| c.over.is_none() && c.new.is_some() && !self.done.contains(&c.path)) {
            // (Nothing was here by that name, and yet there is: `ideas` and `Ideas`.)
            self.report.left.push((items::title(&c.path, None), "there's already one by that name, or it couldn't be written".into()));
        }
        self.report.changed = self.changes.iter().filter(|c| self.done.contains(&c.path)).map(|c| (c.path.clone(), c.over.is_none())).collect();
        for p in &self.done {
            if let Some(t) = self.there.get(p) {
                self.base.set(p, t.as_deref());
            }
        }
        self.base.save(&self.dev)?;
        // Put together but not written here: not sent either, both are as they were.
        let done = &self.done;
        let there = &self.there;
        self.push.retain(|p, _| !there.contains_key(p) || done.contains(p));
        self.report.sent = self.push.len();
        if !self.push.is_empty() || !self.marked {
            let mut files = self.push.clone();
            if !self.marked {
                files.insert(MARKER.into(), Some(format!("{{ \"form\": {FORM} }}\n").into_bytes()));
                files.insert("README.md".into(), Some(README.into()));
            }
            let from = if cfg!(target_os = "macos") { "macOS" } else if cfg!(windows) { "Windows" } else { "Linux" };
            let n = self.push.len();
            self.remote.send(self.head.as_deref(), &files, &format!("{n} change{} from {from}", if n == 1 { "" } else { "s" }))?;
            for (p, b) in &self.push {
                self.base.set(p, b.as_deref());
            }
            self.base.save(&self.dev)?;
        }
        Config::edit(&self.dev, |c| {
            c.last = chrono::Utc::now().timestamp();
            c.delete_many = false;
        });
        Ok(self.report)
    }
}

/// Nothing goes to a repository everybody can read. Asked once per run of the app, and again
/// after it was.
fn check_private(dev: &Device, repo: &str) -> Result<(), Fail> {
    static FINE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    if FINE.lock().unwrap_or_else(|e| e.into_inner()).contains(repo) {
        return Ok(());
    }
    let scratch = dev.own().join("tmp");
    std::fs::create_dir_all(&scratch).ok();
    if remote::is_public(repo, &scratch) {
        return Err(Fail::Public);
    }
    FINE.lock().unwrap_or_else(|e| e.into_inner()).insert(repo.to_string());
    Ok(())
}

/// Connects this device to a repository. The first sync is the caller's.
pub fn connect(dev: &Device, repo: &str, gh: bool) -> Result<(), Fail> {
    if !remote::good_address(repo) {
        return Err(Fail::Other("That isn't a repository's address".into()));
    }
    let _lock = Lock::take(dev)?;
    forget(dev);
    check_private(dev, repo)?;
    let r = remote::Remote::new(dev.own().join("repo.git"), repo, gh);
    r.fetch()?;
    Config::edit(dev, |c| {
        c.repo = repo.trim().to_string();
        c.gh = gh;
        c.last = 0;
    });
    Ok(())
}

/// What both sides last agreed on: of no use with another repository.
fn forget(dev: &Device) {
    std::fs::remove_dir_all(dev.own().join("repo.git")).ok();
    std::fs::remove_dir_all(dev.own().join("base")).ok();
    std::fs::remove_file(dev.own().join("base.json")).ok();
}

/// Stops syncing. Everything stays here, and in the repository.
pub fn disconnect(dev: &Device) {
    Config::edit(dev, |c| {
        c.repo.clear();
        c.last = 0;
    });
    forget(dev);
}

/// Answers a clash: the next sync carries it out.
pub fn settle(dev: &Device, clash: &Clash, choice: Choice) -> Result<(), String> {
    let _lock = Lock::take(dev).map_err(|e| e.say(false))?;
    let cfg = Config::load(dev);
    if choice == Choice::Both {
        let file = dev.file(&cfg, &clash.path).ok_or("Only notes can be kept both")?;
        let dir = file.parent().ok_or("The note has no folder")?;
        let beside = crate::notes::free(dir, &format!("{} (other device)", crate::notes::name(&file)), ".md");
        crate::notes::write(&beside, &String::from_utf8_lossy(&clash.theirs)).map_err(|e| e.to_string())?;
    }
    let mut base = Base::load(dev);
    // As if both had agreed on the one that isn't wanted: only the other is a change then.
    base.set(&clash.path, Some(if choice == Choice::Theirs { &clash.mine } else { &clash.theirs }));
    base.save(dev).map_err(|e| e.say(false))
}

/// Many things deleted at once: gone everywhere, or back here.
pub fn settle_gone(dev: &Device, delete: bool) -> Result<(), String> {
    if delete {
        Config::edit(dev, |c| c.delete_many = true);
        return Ok(());
    }
    let _lock = Lock::take(dev).map_err(|e| e.say(false))?;
    let mut base = Base::load(dev);
    let (mine, stay) = items::gather(dev, &Config::load(dev))?;
    base.ids.retain(|p, _| mine.contains_key(p) || stay.contains(p));
    base.save(dev).map_err(|e| e.say(false))
}

/// A project's things go to this folder here.
pub fn link(dev: &Device, key: &str, root: &Path) {
    Config::edit(dev, |c| {
        c.projects.retain(|_, p| p != root);
        c.projects.insert(key.to_string(), root.to_path_buf());
        c.off_projects.remove(key);
    });
}

/// All of it at once, when no window writes these files (and in tests).
#[cfg(test)]
pub fn run(dev: &Device) -> Result<Report, Fail> {
    for _ in 0..4 {
        let mut plan = look(dev)?;
        plan.values();
        match plan.finish() {
            Err(Fail::Again) => continue,
            r => return r,
        }
    }
    Err(Fail::Again)
}

// ---------------------------------------------------------------- what the windows show

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Quiet,
    Busy,
    Failed(Fail),
}

/// The sync as every window shows it.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub state: State,
    pub report: Report,
    /// (Read from disk once, and after each change: windows draw often.)
    pub cfg: Config,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

pub fn shown() -> Shown {
    SHOWN.with(|s| s.borrow_mut().get_or_insert_with(|| Shown { cfg: Device::here().map(|d| Config::load(&d)).unwrap_or_default(), ..Default::default() }).clone())
}

pub fn show(f: impl FnOnce(&mut Shown)) {
    let mut now = shown();
    if let Some(d) = Device::here() {
        now.cfg = Config::load(&d);
    }
    f(&mut now);
    SHOWN.with(|s| *s.borrow_mut() = Some(now));
}

#[cfg(test)]
#[path = "sync/tests.rs"]
mod tests;
