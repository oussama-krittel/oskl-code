//! Devices with folders of their own, and one repository between them.

use super::*;
use serde_json::{Value, json};

struct Shelf {
    root: PathBuf,
}

impl Shelf {
    fn new(name: &str) -> Shelf {
        let root = std::env::temp_dir().join(format!("oskl-sync-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(&root).unwrap();
        let root = crate::system::canonical(&root).unwrap();
        git(&root, &["init", "-q", "--bare", "hub.git"]);
        Shelf { root }
    }

    fn hub(&self) -> String {
        self.root.join("hub.git").to_string_lossy().into_owned()
    }

    /// A device with its settings, not connected yet.
    fn device(&self, name: &str, settings: &str) -> Device {
        let home = self.root.join(name);
        let d = Device { dir: home.join(".config/oskl"), home };
        write(&d.dir.join("settings"), settings);
        d
    }

    fn connected(&self, name: &str, settings: &str) -> Device {
        let d = self.device(name, settings);
        connect(&d, &self.hub(), false).unwrap();
        d
    }

    /// The files in the repository.
    fn there(&self) -> BTreeMap<String, String> {
        let out = git(&self.root.join("hub.git"), &["ls-tree", "-r", "--name-only", "-z", "main"]);
        out.split('\0').filter(|p| !p.is_empty()).map(|p| (p.to_string(), git(&self.root.join("hub.git"), &["show", &format!("main:{p}")]))).collect()
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").args(["-c", "user.name=Sam Lee", "-c", "user.email=sam@example.com"]).args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn note(d: &Device, name: &str) -> PathBuf {
    d.dir.join("notes/everywhere").join(name)
}

fn quiet(r: &Report) {
    assert_eq!((r.asks(), r.waiting.len(), r.left.len(), r.twins.len()), (0, 0, 0, 0), "{r:?}");
}

#[test]
fn a_new_device_gets_what_the_others_have() {
    let s = Shelf::new("new");
    let a = s.connected("a", "v = 2\ntheme = nord\nfont_size = 14\nrecent = /work/shelf\n");
    write(&a.dir.join("keys"), "version = 2\ndirections = h j k l\neditor::FindUsages = cmd-shift-u, f7\n");
    write(&note(&a, "Plans/Spring sale.md"), "- [ ] posters\n");
    write(&note(&a, "Plans/assets/one.png"), "\u{0}picture");
    write(&a.dir.join("saved-replies.json"), r#"[{"name":"Thanks","text":"Thanks, merged."}]"#);
    let first = run(&a).unwrap();
    quiet(&first);
    assert!(first.sent > 6 && first.changed.is_empty(), "{first:?}");
    let there = s.there();
    assert_eq!(there["settings/theme"], "nord");
    assert!(there.contains_key(MARKER) && there.contains_key("README.md"));
    assert!(!there.keys().any(|p| p.contains("recent")) && !there.values().any(|t| t.contains("/work/shelf")), "folders of a device stay there: {there:?}");
    assert_eq!(run(&a).unwrap(), Report::default(), "nothing changed: nothing sent");

    let b = s.connected("b", "v = 2\ntheme = dark\nfont_size = 12\nrecent = /home/sam/other\n");
    write(&note(&b, "Mine.md"), "here first\n");
    let r = run(&b).unwrap();
    quiet(&r);
    assert_eq!(read(&b.dir.join("settings")), "v = 2\ntheme = nord\nfont_size = 14\nrecent = /home/sam/other\n");
    assert!(read(&b.dir.join("keys")).contains("editor::FindUsages = cmd-shift-u, f7"));
    assert_eq!(read(&note(&b, "Plans/Spring sale.md")), "- [ ] posters\n");
    assert_eq!(std::fs::read(note(&b, "Plans/assets/one.png")).unwrap(), b"\0picture");
    assert!(read(&b.dir.join("saved-replies.json")).contains("merged."));
    // Its own values are put aside, its own notes go to the others.
    assert_eq!(read(&r.put_aside.unwrap().join("settings/theme")), "dark");
    run(&a).unwrap();
    assert_eq!(read(&note(&a, "Mine.md")), "here first\n");
}

#[test]
fn changes_in_different_places_come_together() {
    let s = Shelf::new("together");
    let (a, b) = (s.connected("a", "theme = nord\nwrap = off\nminimap = on\n"), s.connected("b", ""));
    write(&note(&a, "List.md"), "- one\n- two\n- three\n- four\n- five\n");
    run(&a).unwrap();
    run(&b).unwrap();
    write(&note(&a, "List.md"), "- ONE\n- two\n- three\n- four\n- five\n");
    write(&a.dir.join("settings"), "theme = nord\nwrap = on\nminimap = on\n");
    write(&note(&b, "List.md"), "- one\n- two\n- three\n- four\n- FIVE\n");
    write(&b.dir.join("settings"), "theme = nord\nwrap = off\nminimap = off\n");
    quiet(&run(&a).unwrap());
    quiet(&run(&b).unwrap());
    quiet(&run(&a).unwrap());
    for d in [&a, &b] {
        assert_eq!(read(&note(d, "List.md")), "- ONE\n- two\n- three\n- four\n- FIVE\n");
        assert_eq!(read(&d.dir.join("settings")), "theme = nord\nwrap = on\nminimap = off\n");
    }
    // Deleted on one: gone on the other. Deleted on one and changed on the other: kept.
    std::fs::remove_file(note(&a, "List.md")).unwrap();
    run(&a).unwrap();
    run(&b).unwrap();
    assert!(!note(&b, "List.md").exists());
    write(&note(&b, "Again.md"), "x\n");
    run(&b).unwrap();
    run(&a).unwrap();
    std::fs::remove_file(note(&a, "Again.md")).unwrap();
    write(&note(&b, "Again.md"), "x, and more\n");
    run(&b).unwrap();
    run(&a).unwrap();
    assert_eq!(read(&note(&a, "Again.md")), "x, and more\n");
}

#[test]
fn the_same_thing_changed_twice_is_asked() {
    let s = Shelf::new("clash");
    let (a, b) = (s.connected("a", "theme = nord\n"), s.connected("b", ""));
    write(&note(&a, "Plan.md"), "red\n");
    write(&note(&a, "Shop.md"), "open\n");
    run(&a).unwrap();
    run(&b).unwrap();
    for (d, theme, color) in [(&a, "dark", "blue"), (&b, "light", "green")] {
        write(&d.dir.join("settings"), &format!("theme = {theme}\n"));
        write(&note(d, "Plan.md"), &format!("{color}\n"));
        write(&note(d, "Shop.md"), &format!("{color}\n"));
    }
    quiet(&run(&a).unwrap());
    let r = run(&b).unwrap();
    assert_eq!(r.clashes.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Note “Plan”", "Note “Shop”", "Theme"]);
    // Until it's answered each keeps its own, however often it syncs.
    assert_eq!(run(&b).unwrap().clashes.len(), 3);
    assert_eq!((read(&b.dir.join("settings")).as_str(), s.there()["settings/theme"].as_str()), ("theme = light\n", "dark"));
    settle(&b, &r.clashes[0], Choice::Both).unwrap();
    settle(&b, &r.clashes[1], Choice::Mine).unwrap();
    settle(&b, &r.clashes[2], Choice::Theirs).unwrap();
    quiet(&run(&b).unwrap());
    quiet(&run(&a).unwrap());
    for d in [&a, &b] {
        assert_eq!(read(&d.dir.join("settings")), "theme = dark\n");
        assert_eq!((read(&note(d, "Plan.md")), read(&note(d, "Plan (other device).md"))), ("green\n".into(), "blue\n".into()));
        assert_eq!(read(&note(d, "Shop.md")), "green\n");
    }
}

#[test]
fn todays_page_begun_on_two_devices() {
    let s = Shelf::new("today");
    let (a, b) = (s.connected("a", ""), s.connected("b", ""));
    write(&note(&a, "Days/2026-12-24.md"), "- [ ] wrap\n");
    write(&note(&b, "Days/2026-12-24.md"), "- [ ] wrap\n- [ ] send\n");
    write(&note(&a, "Days/2026-12-25.md"), "rest\n");
    write(&note(&b, "Days/2026-12-25.md"), "walk\n");
    run(&a).unwrap();
    let r = run(&b).unwrap();
    assert_eq!(r.clashes.len(), 1, "one holds the other; the other two differ: {r:?}");
    assert!(r.clashes[0].path.ends_with("2026-12-25.md"));
    run(&a).unwrap();
    assert_eq!(read(&note(&a, "Days/2026-12-24.md")), "- [ ] wrap\n- [ ] send\n");
}

fn conn(d: &Device) -> Vec<Value> {
    serde_json::from_str(&read(&d.dir.join("connections.json"))).unwrap_or_default()
}

#[test]
fn projects_are_matched_by_their_repository() {
    let s = Shelf::new("projects");
    let clone = |at: &str, url: &str| {
        let p = s.root.join(at);
        std::fs::create_dir_all(&p).unwrap();
        git(&p, &["init", "-q"]);
        if !url.is_empty() {
            git(&p, &["remote", "add", "origin", url]);
        }
        p
    };
    let pa = clone("a/work/shelf", "https://github.com/Sam/Shelf.git");
    let a = s.connected("a", &format!("recent = {}\n", pa.display()));
    let notes = |d: &Device, root: &Path| d.dir.join("notes/projects").join(crate::notes::project_folder(root));
    write(&notes(&a, &pa).join("Plan.md"), "shelves\n");
    write(&a.dir.join("connections.json"), &serde_json::to_string(&json!([
        {"id": "c1", "name": "Shop", "project": pa, "kind": "Sqlite", "database": pa.join("dev.db"), "ssh_key": a.home.join(".ssh/id"), "port": 1},
        {"id": "c2", "name": "Everywhere", "project": null, "kind": "Postgres", "host": "127.0.0.1", "port": 5432}
    ])).unwrap());
    // A folder with no repository of its own.
    let loose = s.root.join("a/drafts");
    std::fs::create_dir_all(&loose).unwrap();
    write(&notes(&a, &loose).join("Idea.md"), "a lamp\n");
    write(&a.dir.join("settings"), &format!("recent = {}\nrecent = {}\n", pa.display(), loose.display()));
    quiet(&run(&a).unwrap());
    let there = s.there();
    assert_eq!(there["projects/github.com~sam~shelf/notes/Plan.md"], "shelves\n");
    let c1 = &there["projects/github.com~sam~shelf/connections/c1.json"];
    assert!(c1.contains("{project}/dev.db") && c1.contains("~/.ssh/id") && !c1.contains(&*crate::system::slashed(&s.root)), "{c1}");

    // The same repository, elsewhere, cloned another way.
    let b = s.connected("b", "");
    let r = run(&b).unwrap();
    assert_eq!(r.waiting.iter().map(|w| w.1.as_str()).collect::<Vec<_>>(), ["sam/shelf", "drafts"], "which folders they are isn't known yet");
    assert_eq!(conn(&b).len(), 1, "the project's connection waits too");
    let pb = clone("b/code/my-shelf", "git@github.com:sam/shelf.git");
    write(&b.dir.join("settings"), &format!("recent = {}\n", pb.display()));
    let r = run(&b).unwrap();
    assert_eq!(r.waiting.len(), 1);
    assert_eq!(read(&notes(&b, &pb).join("Plan.md")), "shelves\n");
    let c = conn(&b).into_iter().find(|c| c["id"] == "c1").unwrap();
    assert_eq!((c["project"].as_str().map(PathBuf::from), c["database"].as_str().map(PathBuf::from)), (Some(pb.clone()), Some(pb.join("dev.db"))));
    assert_eq!(c["ssh_key"].as_str().map(PathBuf::from), Some(b.home.join(".ssh").join("id")));
    // The other one is told where it is.
    let mine = s.root.join("b/my drafts");
    std::fs::create_dir_all(&mine).unwrap();
    link(&b, &r.waiting[0].0, &mine);
    quiet(&run(&b).unwrap());
    assert_eq!(read(&notes(&b, &mine).join("Idea.md")), "a lamp\n");
    // Nothing of b's paths goes back, and nothing changes for a.
    assert_eq!(run(&a).unwrap(), Report::default());

    // A second folder of the same project isn't mixed with the first.
    let twin = clone("b/code/shelf-2", "git@github.com:sam/shelf.git");
    write(&notes(&b, &twin).join("Plan.md"), "another\n");
    write(&b.dir.join("settings"), &format!("recent = {}\nrecent = {}\n", twin.display(), pb.display()));
    let r = run(&b).unwrap();
    assert_eq!((r.twins, r.sent), (vec![twin.clone()], 0));
    assert_eq!(s.there()["projects/github.com~sam~shelf/notes/Plan.md"], "shelves\n");
    // The project moved: its notes aren't deleted anywhere.
    std::fs::remove_dir_all(&pb).unwrap();
    run(&b).unwrap();
    assert!(s.there().contains_key("projects/github.com~sam~shelf/notes/Plan.md"));
}

#[test]
fn passwords_never_leave() {
    let s = Shelf::new("secrets");
    let a = s.connected("a", "");
    write(&a.dir.join("api/environments.json"), &serde_json::to_string(&json!([
        {"id": "e1", "name": "Dev", "dotenv": "/work/.env", "vars": [{"key": "host", "value": "localhost", "flag": false}, {"key": "token", "value": "hunter2hunter2", "flag": true}]},
        {"id": "e2", "name": "Live", "vars": [{"key": "API_TOKEN", "value": "hunter2hunter2", "flag": false}]}
    ])).unwrap());
    let bru = a.dir.join("api/collections/Shop");
    write(&bru.join("bruno.json"), r#"{"name":"Shop"}"#);
    write(&bru.join("Good.bru"), "auth:bearer {\n  token: {{token}}\n}\n");
    write(&bru.join("Bad.bru"), "auth:basic {\n  username: sam\n  password: hunter2hunter2\n}\n");
    write(&bru.join(".env"), "TOKEN=hunter2hunter2\n");
    write(&note(&a, "Keys.md"), "the key: ghp_abcdefghijklmnopqrstuvwxyz0123456789AB\n");
    let r = run(&a).unwrap();
    assert_eq!(r.held.iter().map(|h| h.0.as_str()).collect::<Vec<_>>(), ["api/collections/Shop/Bad.bru", "api/environments/e2.json", "notes/Keys.md"], "{r:?}");
    let all = git(&s.root.join("hub.git"), &["log", "-p", "--all"]);
    assert!(!all.contains("hunter2") && !all.contains("ghp_") && !all.contains("/work/.env"), "{all}");
    assert!(all.contains("Good.bru") && all.contains("localhost"));
    // Said to be fine: it goes.
    Config::edit(&a, |c| {
        c.allowed.insert("notes/Keys.md".into());
    });
    let r = run(&a).unwrap();
    assert_eq!((r.held.len(), r.sent), (2, 1));
    // The other device's own .env stays linked when the environment changes elsewhere.
    let b = s.connected("b", "");
    run(&b).unwrap();
    let env = |d: &Device| serde_json::from_str::<Vec<Value>>(&read(&d.dir.join("api/environments.json"))).unwrap();
    let mut mine = env(&b);
    mine[0]["dotenv"] = json!("/home/sam/.env");
    mine[0]["vars"].as_array_mut().unwrap().push(json!({"key": "page", "value": "2", "flag": false}));
    write(&b.dir.join("api/environments.json"), &serde_json::to_string(&mine).unwrap());
    let mut theirs = env(&a);
    theirs[0]["vars"][0]["value"] = json!("shop.test");
    write(&a.dir.join("api/environments.json"), &serde_json::to_string(&theirs).unwrap());
    run(&a).unwrap();
    quiet(&run(&b).unwrap());
    let e = &env(&b)[0];
    assert_eq!((e["dotenv"].as_str(), e["vars"][0]["value"].as_str(), e["vars"][2]["value"].as_str()), (Some("/home/sam/.env"), Some("shop.test"), Some("2")));
}

#[test]
fn what_is_left_out_stays_out() {
    let s = Shelf::new("off");
    let (a, b) = (s.connected("a", "theme = nord\nui_zoom = 1.20\n"), s.connected("b", "theme = dark\nui_zoom = 0.90\n"));
    write(&note(&a, "Plan.md"), "red\n");
    run(&a).unwrap();
    Config::edit(&b, |c| c.off.extend(["zoom".to_string(), "notes".to_string()]));
    run(&b).unwrap();
    assert_eq!(read(&b.dir.join("settings")), "theme = nord\nui_zoom = 0.90\n");
    assert!(!note(&b, "Plan.md").exists());
    assert_eq!(s.there()["settings/ui_zoom"], "1.20");
    // Left out later: nothing is deleted anywhere, and it comes back when it's on again.
    Config::edit(&a, |c| c.off.extend(["notes".to_string()]));
    std::fs::remove_file(note(&a, "Plan.md")).unwrap();
    run(&a).unwrap();
    assert!(s.there().contains_key("notes/Plan.md"));
    Config::edit(&a, |c| c.off.clear());
    run(&a).unwrap();
    assert_eq!(read(&note(&a, "Plan.md")), "red\n");
}

#[test]
fn a_lost_folder_deletes_nothing_elsewhere() {
    let s = Shelf::new("lost");
    let a = s.connected("a", "theme = nord\n");
    for i in 0..5 {
        write(&note(&a, &format!("Note {i}.md")), "x\n");
    }
    write(&a.dir.join("connections.json"), r#"[{"id":"c1","name":"Shop"}]"#);
    run(&a).unwrap();
    std::fs::remove_dir_all(a.dir.join("notes")).unwrap();
    std::fs::remove_file(a.dir.join("settings")).unwrap();
    let r = run(&a).unwrap();
    assert_eq!((r.many_gone, r.sent), (5, 0));
    assert_eq!(read(&a.dir.join("settings")), "v = 2\ntheme = nord\n", "settings come back by themselves");
    settle_gone(&a, false).unwrap();
    quiet(&run(&a).unwrap());
    assert_eq!(read(&note(&a, "Note 3.md")), "x\n");
    // Meant: gone there too, that time only.
    std::fs::remove_dir_all(a.dir.join("notes")).unwrap();
    settle_gone(&a, true).unwrap();
    assert_eq!(run(&a).unwrap().sent, 5);
    assert!(!s.there().keys().any(|p| p.starts_with("notes/")) && !Config::load(&a).delete_many);
    // A list that can't be read isn't an empty one.
    write(&a.dir.join("connections.json"), "[{\"id\":");
    assert!(matches!(run(&a), Err(Fail::Other(e)) if e.contains("connections.json")));
    assert!(s.there().contains_key("connections/c1.json"));
}

#[test]
fn out_of_reach_nothing_is_lost() {
    let s = Shelf::new("away");
    let a = s.connected("a", "theme = nord\n");
    run(&a).unwrap();
    let (hub, away) = (s.root.join("hub.git"), s.root.join("away.git"));
    std::fs::rename(&hub, &away).unwrap();
    write(&a.dir.join("settings"), "theme = dark\n");
    write(&note(&a, "Plan.md"), "red\n");
    assert_eq!(run(&a), Err(Fail::Gone));
    assert_eq!(run(&a), Err(Fail::Gone), "the lock is free again");
    assert_eq!(read(&note(&a, "Plan.md")), "red\n");
    std::fs::rename(&away, &hub).unwrap();
    assert_eq!(run(&a).unwrap().sent, 2);
    // Another device was first, between looking and sending: once more, and both are there.
    let b = s.connected("b", "");
    run(&b).unwrap();
    write(&note(&a, "From a.md"), "a\n");
    write(&note(&b, "From b.md"), "b\n");
    let plan = look(&a).unwrap();
    run(&b).unwrap();
    assert_eq!(plan.finish(), Err(Fail::Again));
    run(&a).unwrap();
    let there = s.there();
    assert!(there.contains_key("notes/From a.md") && there.contains_key("notes/From b.md"));
    // What changes here while it looks isn't overwritten.
    write(&note(&b, "Plan.md"), "blue\n");
    run(&b).unwrap();
    let mut plan = look(&a).unwrap();
    plan.values();
    write(&note(&a, "Plan.md"), "just typed\n");
    plan.finish().unwrap();
    assert_eq!(read(&note(&a, "Plan.md")), "just typed\n");
    assert_eq!(run(&a).unwrap().clashes.len(), 1);
}

#[test]
fn only_a_repository_of_its_own_and_only_its_own_files() {
    let s = Shelf::new("foreign");
    let a = s.connected("a", "theme = nord\n");
    let work = s.root.join("work");
    git(&s.root, &["clone", "-q", "hub.git", "work"]);
    let push = |files: &[(&str, &str)]| {
        for (p, t) in files {
            write(&work.join(p), t);
        }
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-qm", "x"]);
        git(&work, &["push", "-q", "origin", "HEAD:main"]);
    };
    push(&[("README.md", "hello\n")]);
    // Made with a README on the site: fine.
    quiet(&run(&a).unwrap());
    git(&work, &["pull", "-q", "--rebase", "origin", "main"]);
    // A path that isn't one of its own is never written here, and stays there.
    push(&[("notes/run.sh", "x"), ("notes/.hidden/x.md", "x"), ("settings/later", "x"), ("api/collections/.git/config", "x"), ("future/thing", "x")]);
    assert_eq!(run(&a).unwrap(), Report::default());
    assert!(!note(&a, "run.sh").exists() && !read(&a.dir.join("settings")).contains("later"));
    for p in ["notes/../../x.md", "notes/a\\..\\x.md", "notes//x.md", "/notes/x.md"] {
        assert!(!items::is_safe(p), "{p}");
    }
    assert!(s.there().contains_key("future/thing"));
    push(&[(MARKER, "{ \"form\": 2 }")]);
    assert_eq!(run(&a), Err(Fail::Newer));
    git(&s.root, &["init", "-q", "--bare", "code.git"]);
    git(&work, &["rm", "-q", MARKER]);
    git(&work, &["commit", "-qm", "x"]);
    git(&work, &["push", "-q", "../code.git", "HEAD:main"]);
    let b = s.device("b", "");
    connect(&b, &s.root.join("code.git").to_string_lossy(), false).unwrap();
    assert_eq!(run(&b), Err(Fail::Foreign));
    // Disconnected: everything stays where it is.
    disconnect(&a);
    assert!(read(&a.dir.join("settings")).contains("nord") && !Config::load(&a).connected());
}

#[test]
fn json_comes_together_by_its_fields() {
    let m = |b: Value, x: Value, y: Value| items::merge_json(&b, &x, &y);
    let b = json!({"name": "Dev", "port": 1, "old": true});
    assert_eq!(m(b.clone(), json!({"name": "Dev", "port": 2, "old": true}), json!({"name": "Test", "port": 1})), Some(json!({"name": "Test", "port": 2})));
    assert_eq!(m(b.clone(), json!({"name": "Dev", "port": 2, "old": true}), json!({"name": "Dev", "port": 3, "old": true})), None);
    let v = |rows: &[(&str, &str)]| Value::Array(rows.iter().map(|(k, v)| json!({"key": k, "value": v})).collect());
    assert_eq!(m(v(&[("a", "1"), ("b", "1")]), v(&[("a", "2"), ("b", "1"), ("c", "1")]), v(&[("a", "1")])), Some(v(&[("a", "2"), ("c", "1")])));
}
