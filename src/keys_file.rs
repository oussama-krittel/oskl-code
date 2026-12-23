//! The shortcuts as a JSON file, to edit by hand or give to an AI ("map these like …"): every
//! command with what it does, its default keys and its keys now, and how to write keys. Read
//! back, only the commands in it change, and only what can work: what would change and what
//! can't is said first (`check`), nothing is applied here.

use crate::keybindings::{Config, Entry, conflict, blocks_typing, is_arrow_alias, normalize, reserved};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const HOW: &[&str] = &[
    "Change \"keys\" and leave \"command\" as it is. The other fields only explain.",
    "A key is written cmd-shift-p: any of cmd, ctrl, alt and shift, then the key, joined with -. One pressed after another is separated by a space: cmd-k cmd-s.",
    "The keys are single characters, or: enter, escape, tab, space, backspace, delete, up, down, left, right, home, end, pageup, pagedown, f1 to f20.",
    "\"keys\" is a list: several shortcuts for one command, or none ([]).",
    "Two commands can't have the same keys when they work in the same place (\"where\"; \"everywhere\" is every place).",
    "Commands can be left out: they keep the keys they have. Import the file in OSKL Code, Settings > Shortcuts: it shows what will change before anything does.",
];

/// Everything, as the file.
pub fn export(cfg: &Config, entries: &[Entry]) -> String {
    let shortcuts: Vec<Value> = entries
        .iter()
        .map(|e| {
            json!({
                "command": e.id,
                "does": e.desc,
                "section": e.section,
                "where": e.ctx.as_deref().unwrap_or("everywhere"),
                "default": Config { dirs: cfg.dirs.clone(), ..Config::default() }.effective(e),
                "keys": cfg.effective(e),
            })
        })
        .collect();
    let mut out = serde_json::to_string_pretty(&json!({
        "about": "OSKL Code keyboard shortcuts",
        "how": HOW,
        "taken_by_macos": TAKEN,
        "shortcuts": shortcuts,
    }))
    .unwrap_or_default();
    out.push('\n');
    out
}

/// Keys macOS keeps for itself, for whoever picks new ones.
const TAKEN: &[&str] = &["cmd-tab", "cmd-space", "ctrl-space", "cmd-h", "alt-cmd-h", "cmd-m", "alt-cmd-escape", "shift-cmd-3", "shift-cmd-4", "shift-cmd-5", "ctrl-cmd-q", "ctrl-cmd-f", "alt-cmd-d", "ctrl-up", "ctrl-down", "ctrl-left", "ctrl-right", "cmd-q"];

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub desc: String,
    pub section: String,
    pub from: Vec<String>,
    pub to: Vec<String>,
}

/// What importing a file would do.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The shortcuts after it.
    pub next: Config,
    pub changes: Vec<Change>,
    /// What's left as it is, and why.
    pub problems: Vec<String>,
}

/// Reads a file (as exported, or just `{"command": "keys"}`) against the shortcuts now.
pub fn check(text: &str, now: &Config, entries: &[Entry]) -> Result<Plan, String> {
    let json: Value = serde_json::from_str(unfenced(text)).map_err(|e| format!("This isn't valid JSON: {e}"))?;
    let asked = rows(&json).ok_or("There are no shortcuts in this file. Export one to see how it's written.")?;
    let (mut next, mut problems) = (now.clone(), Vec::new());
    let mut touched: BTreeSet<usize> = BTreeSet::new();
    for (command, keys) in asked {
        let Some(ix) = entries.iter().position(|e| e.id == command) else {
            problems.push(format!("There's no command \"{command}\""));
            continue;
        };
        let e = &entries[ix];
        let keys = match keys.map_err(|bad| format!("{}: {bad}", e.desc)).and_then(|k| usable(e, &k, &now.effective(e))) {
            Ok(k) => k,
            Err(why) => {
                problems.push(why);
                continue;
            }
        };
        if touched.contains(&ix) {
            problems.push(format!("{} is in the file twice: the last one counts", e.desc));
        }
        set(&mut next, e, keys);
        touched.insert(ix);
    }
    touched.retain(|ix| next.effective(&entries[*ix]) != now.effective(&entries[*ix]));
    // Clashes, once every change is in (so two commands can swap keys): a change that asks for a
    // key another command has goes back. That can take a key again, so until nothing clashes.
    while let Some((ix, key, other)) = touched.iter().find_map(|&ix| {
        let (e, had) = (&entries[ix], now.effective(&entries[ix]));
        // (Keys it already had aren't the file's doing.)
        next.effective(e).into_iter().filter(|k| !had.contains(k)).find_map(|k| conflict(&next, entries, &k, e.ctx.as_deref(), &e.id).map(|o| (ix, k, o)))
    }) {
        let e = &entries[ix];
        problems.push(format!("{}: {} is already used by {} › {}", e.desc, crate::keybindings::label(&key), other.section, other.desc));
        match now.overrides.get(&e.id) {
            Some(keys) => next.overrides.insert(e.id.clone(), keys.clone()),
            None => next.overrides.remove(&e.id),
        };
        touched.remove(&ix);
    }
    let changes = touched
        .iter()
        .map(|ix| {
            let e = &entries[*ix];
            Change { desc: e.desc.clone(), section: e.section.clone(), from: now.effective(e), to: next.effective(e) }
        })
        .collect();
    Ok(Plan { next, changes, problems })
}

fn set(cfg: &mut Config, e: &Entry, keys: Vec<String>) {
    let defaults: Vec<String> = e.defaults.iter().map(|k| cfg.resolve(k)).collect();
    if keys == defaults {
        cfg.overrides.remove(&e.id);
    } else {
        cfg.overrides.insert(e.id.clone(), keys);
    }
}

/// An AI's answer pasted whole often has the JSON between ``` lines.
fn unfenced(text: &str) -> &str {
    let t = text.trim().trim_start_matches('\u{feff}');
    let Some(a) = t.find("```") else { return t };
    let inner = &t[a + 3..];
    let inner = inner.split_once('\n').map_or(inner, |(_, rest)| rest);
    inner.split("```").next().unwrap_or(inner).trim()
}

type Row = (String, Result<Vec<String>, String>);

/// The commands of a file and the keys asked for each.
fn rows(json: &Value) -> Option<Vec<Row>> {
    let list = json.get("shortcuts").unwrap_or(json);
    let row = |command: &str, keys: &Value| {
        let keys = match keys {
            Value::String(s) if s.trim().is_empty() => Ok(Vec::new()),
            Value::String(s) => Ok(vec![s.clone()]),
            Value::Null => Ok(Vec::new()),
            Value::Array(a) => a.iter().map(|k| k.as_str().map(String::from).ok_or_else(|| format!("{k} isn't a key"))).collect(),
            other => Err(format!("{other} isn't a list of keys")),
        };
        (command.to_string(), keys)
    };
    let out: Vec<Row> = match list {
        Value::Array(a) => a.iter().filter_map(|r| Some(row(r.get("command")?.as_str()?, r.get("keys")?))).collect(),
        Value::Object(o) => o.iter().filter(|(k, _)| k.contains(':')).map(|(k, v)| row(k, v)).collect(),
        _ => return None,
    };
    (!out.is_empty()).then_some(out)
}

/// The keys as the app writes them, if they can all be used for `e`.
fn usable(e: &Entry, keys: &[String], had: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for k in keys {
        let bad = |why: String| format!("{}: {why}", e.desc);
        // As it was in the export: nothing to check (some defaults are special cases).
        if had.contains(k) {
            out.push(k.clone());
            continue;
        }
        let key = canonical(k).ok_or_else(|| bad(format!("\"{k}\" isn't a key")))?;
        let label = crate::keybindings::label(&key);
        if had.contains(&key) || e.defaults.contains(&key) {
            // Its own default is always fine to go back to.
        } else if let Some(why) = reserved(&key) {
            return Err(bad(format!("{label} is used by {why}")));
        } else if blocks_typing(&key, e.ctx.as_deref()) {
            return Err(bad(format!("{label} alone would stop you typing")));
        } else if is_arrow_alias(&key) {
            return Err(bad(format!("{label} is an arrow key on your direction letters")));
        }
        if !out.contains(&key) {
            out.push(key);
        }
    }
    Ok(out)
}

/// One way of writing keys, from the many: `Cmd+Shift+P`, `⇧⌘P`, `command-shift-p`,
/// `Ctrl + K, Ctrl + S`. None for a key that doesn't exist.
pub fn canonical(keys: &str) -> Option<String> {
    let mut s = keys.trim().to_string();
    for (sign, word) in [('⌘', "cmd-"), ('⌥', "alt-"), ('⌃', "ctrl-"), ('⇧', "shift-")] {
        s = s.replace(sign, word);
    }
    let plus = regex::Regex::new(r"\s*\+\s*").expect("a fixed pattern");
    // `+` joins, except where it's the key itself: at the end, after a joiner.
    let (s, end) = match s.strip_suffix("-+").or_else(|| s.strip_suffix("++")) {
        Some(rest) => (rest.to_string(), "-+"),
        None if s == "+" => return normalize("+"),
        None => (s, ""),
    };
    let s = plus.replace_all(&s, "-").replace("-,", "-\u{1}").replace(", ", " ").replace('\u{1}', ",") + end;
    let parts: Option<Vec<String>> = s.split_whitespace().map(one).collect();
    let parts = parts.filter(|p| !p.is_empty())?;
    normalize(&parts.join(" "))
}

fn one(stroke: &str) -> Option<String> {
    let stroke = stroke.to_lowercase();
    // The key is what's after the last joiner; `-` itself as the key ends in `--` (or is all).
    let (mods, key) = if stroke == "-" { ("", "-") } else if let Some(m) = stroke.strip_suffix("--") { (m, "-") } else { stroke.rsplit_once('-').unwrap_or(("", &stroke)) };
    let mut out = String::new();
    for m in mods.split('-').filter(|m| !m.is_empty()) {
        out.push_str(match m {
            "cmd" | "command" | "meta" | "super" | "win" => "cmd-",
            "ctrl" | "control" => "ctrl-",
            "alt" | "option" | "opt" => "alt-",
            "shift" => "shift-",
            "fn" => "",
            _ => return None,
        });
    }
    let named = match key {
        "return" => "enter",
        "esc" => "escape",
        "del" => "delete",
        "pgup" | "page_up" => "pageup",
        "pgdn" | "pgdown" | "page_down" => "pagedown",
        "arrowup" | "uparrow" => "up",
        "arrowdown" | "downarrow" => "down",
        "arrowleft" | "leftarrow" => "left",
        "arrowright" | "rightarrow" => "right",
        "spacebar" => "space",
        "plus" => "+",
        "minus" => "-",
        "backslash" => "\\",
        "slash" => "/",
        "comma" => ",",
        "period" => ".",
        "backtick" | "grave" => "`",
        k => k,
    };
    let known = matches!(named, "enter" | "escape" | "tab" | "space" | "backspace" | "delete" | "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown")
        || named.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=20).contains(&n))
        || named.chars().count() == 1;
    known.then(|| out + named)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Entry> {
        crate::keybindings::load_all_for_tests();
        crate::keybindings::entries()
    }
    fn id(entries: &[Entry], end: &str) -> String {
        entries.iter().find(|e| e.id.ends_with(end)).unwrap_or_else(|| panic!("{end}")).id.clone()
    }

    #[test]
    fn keys_are_read_however_they_are_written() {
        for (from, to) in [
            ("cmd-shift-p", "shift-cmd-p"), ("Cmd+Shift+P", "shift-cmd-p"), ("⇧⌘P", "shift-cmd-p"), ("command + shift + p", "shift-cmd-p"),
            ("ctrl-k ctrl-s", "ctrl-k ctrl-s"), ("Ctrl+K, Ctrl+S", "ctrl-k ctrl-s"), ("⌘K ⌘S", "cmd-k cmd-s"),
            ("option+Return", "alt-enter"), ("cmd-+", "cmd-+"), ("Cmd++", "cmd-+"), ("cmd--", "cmd--"), ("cmd+-", "cmd--"), ("cmd-,", "cmd-,"), ("F12", "f12"), ("ctrl+PageDown", "ctrl-pagedown"), ("⌘\\", "cmd-\\"),
        ] {
            assert_eq!(canonical(from), normalize(to), "{from}");
            assert!(canonical(from).is_some(), "{from}");
        }
        for bad in ["cmd-banana", "hyper-p", "", "cmd-", "f42"] {
            assert_eq!(canonical(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_export_read_back_changes_nothing() {
        let entries = all();
        let mut cfg = Config::default();
        cfg.overrides.insert(id(&entries, "::FindFile"), vec!["cmd-e".into()]);
        cfg.dirs = ["h".into(), "j".into(), "k".into(), "l".into()];
        let text = export(&cfg, &entries);
        let plan = check(&text, &cfg, &entries).unwrap();
        assert_eq!((plan.changes.len(), plan.problems.as_slice()), (0, &[][..]));
        assert_eq!(plan.next, cfg);
        let json: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["shortcuts"].as_array().unwrap().len(), entries.len(), "every command");
        assert!(json["shortcuts"][0]["does"].as_str().is_some_and(|d| !d.is_empty()));
    }

    #[test]
    fn only_the_commands_in_the_file_change() {
        let entries = all();
        let (find, line) = (id(&entries, "::FindFile"), id(&entries, "::ToggleBlame"));
        let mut cfg = Config::default();
        cfg.overrides.insert(line.clone(), vec!["f9".into()]);
        // An AI's answer: a short file, its own way of writing keys, in a code fence.
        let plan = check(&format!("Here you go:\n```json\n{{\"shortcuts\": [{{\"command\": \"{find}\", \"keys\": [\"{}+F13\"]}}]}}\n```\nEnjoy!", if cfg!(target_os = "macos") { "Ctrl+Alt+Cmd" } else { "Ctrl+Alt+Shift" }), &cfg, &entries).unwrap();
        assert_eq!(plan.problems, [""; 0]);
        assert_eq!(plan.changes.len(), 1);
        assert_eq!(plan.next.overrides[&find], [if cfg!(target_os = "macos") { "ctrl-alt-cmd-f13" } else { "ctrl-alt-shift-f13" }]);
        assert_eq!(plan.next.overrides[&line], ["f9"], "not in the file: as it was");
        // The shortest form, and none at all.
        let plan = check(&format!("{{\"{find}\": \"f13\", \"{line}\": []}}"), &cfg, &entries).unwrap();
        assert_eq!((plan.next.overrides[&find].clone(), plan.next.overrides[&line].clone()), (vec!["f13".to_string()], vec![]));
    }

    #[test]
    fn what_cannot_work_is_said_and_left_alone() {
        let entries = all();
        let (find, blame) = (id(&entries, "::FindFile"), id(&entries, "::ToggleBlame"));
        let cfg = Config::default();
        let try_ = |find_keys: &str| {
            let p = check(&format!("{{\"{find}\": \"{find_keys}\", \"no:such::Thing\": \"f13\", \"{blame}\": \"f14\"}}"), &cfg, &entries).unwrap();
            assert!(!p.next.overrides.contains_key(&find), "{find_keys}: left alone");
            assert_eq!(p.next.overrides[&blame], ["f14"], "the good one still counts");
            assert_eq!(p.problems.len(), 2, "{:?}", p.problems);
            p.problems.iter().find(|m| !m.contains("no:such::Thing")).unwrap().clone()
        };
        assert!(try_("cmd-banana").contains("isn't a key"));
        if cfg!(target_os = "macos") {
            assert!(try_("cmd-tab").contains("app switcher"));
        } else {
            assert!(try_("alt-tab").contains("switching windows"));
        }
        assert!(try_("x").contains("stop you typing"));
        assert!(try_(&crate::keybindings::here("cmd-s")).contains("already used by"), "Save has it");
        // Two changes that want the same key: one gets it, the other is said.
        let p = check(&format!("{{\"{find}\": \"f14\", \"{blame}\": \"f14\"}}"), &cfg, &entries).unwrap();
        assert_eq!((p.changes.len(), p.problems.len()), (1, 1));
        assert!(p.problems[0].contains("already used by"));
        assert!(check("not json", &cfg, &entries).unwrap_err().contains("isn't valid JSON"));
        assert!(check("{\"a\": 1}", &cfg, &entries).unwrap_err().contains("no shortcuts"));
    }

    #[test]
    fn two_commands_can_swap_keys_and_a_chain_that_breaks_goes_back() {
        let entries = all();
        let (find, save, blame) = (id(&entries, "::FindFile"), id(&entries, "workspace::Save"), id(&entries, "::ToggleBlame"));
        let cfg = Config::default();
        let (f, s, b) = {
            let k = |i: &str| cfg.effective(entries.iter().find(|e| e.id == i).unwrap())[0].clone();
            (k(&find), k(&save), k(&blame))
        };
        let swap = check(&format!("{{\"{find}\": \"{s}\", \"{save}\": \"{f}\"}}"), &cfg, &entries).unwrap();
        assert_eq!((swap.changes.len(), swap.problems.len()), (2, 0), "{:?}", swap.problems);
        // Blame's keys are taken by Find, but Blame can't move to a key that isn't one: Find stays too.
        let chain = check(&format!("{{\"{find}\": \"{}\", \"{blame}\": \"cmd-banana\"}}", b.replace('\\', "\\\\")), &cfg, &entries).unwrap();
        assert_eq!((chain.changes.len(), chain.problems.len()), (0, 2), "{:?}", chain.problems);
        assert_eq!(chain.next, cfg);
    }
}
