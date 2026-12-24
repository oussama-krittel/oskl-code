//! Compose files (`compose.yaml`, `docker-compose.yml`): the services and names in one, what
//! Compose would refuse, and what can be typed next. YAML's own errors are `datafiles`'.

use crate::complete::{Item, Kind};
use crate::editor::{Diag, Severity};
use std::path::Path;

/// `compose.yaml`, `docker-compose.yml`, `compose.dev.yaml`, `docker-compose.override.yml`.
pub fn is_file(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_lowercase()) else { return false };
    let Some(stem) = name.strip_suffix(".yml").or(name.strip_suffix(".yaml")) else { return false };
    let base = stem.split('.').next().unwrap_or(stem);
    matches!(base, "compose" | "docker-compose") || base.starts_with("docker-compose-") || base.starts_with("compose-")
}

const TOP: [&str; 9] = ["services", "networks", "volumes", "configs", "secrets", "name", "include", "models", "version"];

const SERVICE: [&str; 97] = [
    "annotations", "attach", "blkio_config", "build", "cap_add", "cap_drop", "cgroup", "cgroup_parent", "command", "configs", "container_name", "cpu_count", "cpu_percent", "cpu_period", "cpu_quota", "cpu_rt_period", "cpu_rt_runtime", "cpu_shares", "cpus", "cpuset", "credential_spec", "depends_on", "deploy", "develop", "device_cgroup_rules", "devices", "dns", "dns_opt", "dns_search", "domainname", "driver_opts", "entrypoint", "env_file", "environment", "expose", "extends", "external_links", "extra_hosts", "gpus", "group_add", "healthcheck", "hostname", "image", "init", "ipc", "isolation", "labels", "label_file", "links", "logging", "mac_address", "mem_limit", "mem_reservation", "mem_swappiness", "memswap_limit", "models", "network_mode", "networks", "oom_kill_disable", "oom_score_adj", "pid", "pids_limit", "platform", "ports", "post_start", "pre_stop", "privileged", "profiles", "provider", "pull_policy", "read_only", "restart", "runtime", "scale", "secrets", "security_opt", "shm_size", "stdin_open", "stop_grace_period", "stop_signal", "storage_opt", "sysctls", "tmpfs", "tty", "ulimits", "use_api_socket", "user", "userns_mode", "uts", "volumes", "volumes_from", "working_dir", "mem_swap_limit", "cpu_rt", "stdin", "net", "log_driver",
];
/// The last ones above were taken out of Compose long ago: read, but not offered.
const OLD: [&str; 5] = ["mem_swap_limit", "cpu_rt", "stdin", "net", "log_driver"];

const BUILD: [&str; 20] = ["context", "dockerfile", "dockerfile_inline", "args", "target", "cache_from", "cache_to", "platforms", "secrets", "ssh", "labels", "network", "shm_size", "extra_hosts", "additional_contexts", "no_cache", "pull", "tags", "privileged", "ulimits"];
const HEALTH: [&str; 7] = ["test", "interval", "timeout", "retries", "start_period", "start_interval", "disable"];

/// A key of the file, or an item of a list, with the keys it's under.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub path: Vec<String>,
    /// What follows it on its line, without quotes and comments.
    pub value: String,
    pub item: bool,
    pub row: usize,
    pub col: usize,
    pub len: usize,
}

/// The file's keys and items by how far they're in, as Compose files are written. (Values in
/// `{…}` and texts after `|` aren't looked into.)
pub fn outline(text: &str) -> Vec<Node> {
    let mut out = Vec::new();
    // The keys around the line being read: how far in, and the name.
    let mut around: Vec<(usize, String)> = Vec::new();
    // Inside a `|` text: until something no further in than this.
    let mut skip: Option<usize> = None;
    for (row, line) in text.split('\n').enumerate() {
        let line = line.trim_end_matches('\r');
        let mut indent = line.chars().take_while(|c| *c == ' ').count();
        let mut rest = line.trim_start();
        if rest.is_empty() || rest.starts_with('#') || rest == "---" {
            continue;
        }
        if let Some(s) = skip {
            if indent > s {
                continue;
            }
            skip = None;
        }
        // `- item`, `- key: value`, `- - x`. (A list may be written no further in than its key.)
        let mut item = false;
        while let Some(after) = rest.strip_prefix("- ").or(if rest == "-" { Some("") } else { None }) {
            around.retain(|a| a.0 < indent || (a.0 == indent && a.1 != "-"));
            around.push((indent, "-".into()));
            item = true;
            let more = 2 + after.len() - after.trim_start().len();
            indent += more;
            rest = after.trim_start();
        }
        if rest.is_empty() {
            continue;
        }
        around.retain(|a| a.0 < indent);
        let path = |around: &[(usize, String)]| around.iter().map(|a| a.1.clone()).filter(|k| k != "-").collect::<Vec<_>>();
        match key(rest) {
            Some((name, value)) => {
                let mut p = path(&around);
                p.push(name.clone());
                let shown = clean(value);
                if matches!(shown.trim_end_matches(|c: char| c.is_ascii_digit() || c == '+' || c == '-'), "|" | ">") {
                    skip = Some(indent);
                }
                out.push(Node { path: p, value: shown, item: false, row, col: indent, len: name.chars().count() });
                around.push((indent, name));
            }
            None if item => {
                let shown = clean(rest);
                out.push(Node { path: path(&around), len: shown.chars().count().max(1), value: shown, item: true, row, col: indent });
            }
            None => {}
        }
    }
    out
}

/// `name: value` (`"name": value` too): not `80:80` nor `http://x`, where no space follows.
fn key(s: &str) -> Option<(String, &str)> {
    if let Some(q) = s.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let end = s[1..].find(q)? + 1;
        let rest = s[end + 1..].strip_prefix(':')?;
        return (rest.is_empty() || rest.starts_with(' ')).then(|| (s[1..end].to_string(), rest));
    }
    let at = s.find(": ").or_else(|| s.trim_end().ends_with(':').then(|| s.trim_end().len() - 1))?;
    let name = &s[..at];
    (!name.contains(" #") && !name.starts_with(['{', '[', '&', '*', '|', '>'])).then(|| (name.to_string(), &s[at + 1..]))
}

fn clean(v: &str) -> String {
    let v = v.trim();
    if let Some(q) = v.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        return v[1..].split(q).next().unwrap_or_default().to_string();
    }
    if v.starts_with('#') { String::new() } else { v.split(" #").next().unwrap_or(v).trim().to_string() }
}

/// The services, in the file's order, with the line each starts on.
pub fn services(text: &str) -> Vec<(String, usize)> {
    outline(text).into_iter().filter(|n| !n.item && n.path.len() == 2 && n.path[0] == "services").map(|n| (n.path[1].clone(), n.row)).collect()
}

/// The project's name when the file says it.
pub fn name(text: &str) -> Option<String> {
    outline(text).into_iter().find(|n| n.path == ["name"] && !n.value.is_empty() && !n.value.contains('$')).map(|n| n.value)
}

/// Names under a top-level key (`volumes`, `networks`…).
fn named(all: &[Node], top: &str) -> Vec<String> {
    let mut out: Vec<String> = all.iter().filter(|n| !n.item && n.path.len() == 2 && n.path[0] == top).map(|n| n.path[1].clone()).collect();
    // (`volumes: {data: {}}`: on one line, only looked at for the names.)
    for n in all.iter().filter(|n| n.path == [top] && n.value.starts_with('{')) {
        out.extend(n.value.split(['{', ',', '}']).filter_map(|p| p.split_once(':')).map(|p| p.0.trim().to_string()));
    }
    out
}

pub fn check(text: &str) -> Vec<Diag> {
    let all = outline(text);
    let mut out = Vec::new();
    let mut say = |n: &Node, severity: Severity, message: String| out.push(Diag { row: n.row, col: n.col, end_row: n.row, end_col: n.col + n.len, severity, message, source: "compose".into() });
    let services = named(&all, "services");
    // Another file may have the rest: names not found here are then not mistakes.
    let more = all.iter().any(|n| n.path[..1] == ["include"]);
    let (volumes, networks) = (named(&all, "volumes"), named(&all, "networks"));
    let mut ports: Vec<(String, String)> = Vec::new();
    for n in &all {
        let p: Vec<&str> = n.path.iter().map(String::as_str).collect();
        match p.as_slice() {
            [top] if !n.item && !TOP.contains(top) && !top.starts_with("x-") && *top != "<<" => {
                let near = services.is_empty() || SERVICE.contains(top);
                say(n, Severity::Error, format!("`{top}` isn't something Compose knows here{}", if near { ": services go under `services:`" } else { "" }));
            }
            ["version"] => say(n, Severity::Info, "Compose doesn't need `version` any more".into()),
            ["services", s, k] if !n.item && !SERVICE.contains(k) && !k.starts_with("x-") && *k != "<<" => say(n, Severity::Error, format!("`{k}` isn't something a service has (in `{s}`)")),
            ["services", _, "build", k] if !n.item && !BUILD.contains(k) && !k.starts_with("x-") && *k != "<<" && *k != "isolation" && *k != "entitlements" => say(n, Severity::Error, format!("`{k}` isn't something `build` has")),
            ["services", _, "healthcheck", k] if !n.item && !HEALTH.contains(k) && !k.starts_with("x-") && *k != "<<" => say(n, Severity::Error, format!("`{k}` isn't something `healthcheck` has")),
            ["services", s, "depends_on", rest @ ..] if rest.len() <= 1 => {
                let on = if n.item { n.value.as_str() } else { rest.first().copied().unwrap_or_default() };
                if !on.is_empty() && !on.contains('$') && !more && !services.iter().any(|x| x == on) {
                    say(n, Severity::Error, format!("There's no service called `{on}`"));
                } else if on == *s {
                    say(n, Severity::Error, format!("`{s}` can't wait for itself"));
                }
            }
            ["services", _, "networks", rest @ ..] if rest.len() <= 1 && !more => {
                let on = if n.item { n.value.as_str() } else { rest.first().copied().unwrap_or_default() };
                if !on.is_empty() && on != "default" && !on.contains('$') && !networks.iter().any(|x| x == on) {
                    say(n, Severity::Error, format!("The network `{on}` isn't under `networks:` at the end of the file"));
                }
            }
            ["services", _, "volumes"] if n.item && !more => {
                let from = n.value.split(':').next().unwrap_or_default();
                if n.value.contains(':') && !from.starts_with(['.', '/', '~', '$', '\\']) && from.len() > 1 && !from.contains('$') && !volumes.iter().any(|x| x == from) {
                    say(n, Severity::Error, format!("The volume `{from}` isn't under `volumes:` at the end of the file"));
                }
            }
            ["services", s, "ports"] if n.item && !n.value.contains('$') => {
                let mut parts: Vec<&str> = n.value.split('/').next().unwrap_or_default().rsplitn(3, ':').collect();
                parts.reverse();
                if parts.iter().rev().take(2).any(|p| !p.split('-').all(|x| x.parse::<u16>().is_ok())) {
                    say(n, Severity::Error, format!("`{}` isn't a port: write `\"8080:80\"`", n.value));
                } else if parts.len() > 1 {
                    let host = parts[..parts.len() - 1].join(":") + if n.value.ends_with("/udp") { "/udp" } else { "" };
                    if let Some((other, _)) = ports.iter().find(|x| x.1 == host && x.0 != *s) {
                        say(n, Severity::Warning, format!("Port {host} is `{other}`'s already: both can't run at once"));
                    }
                    ports.push((s.to_string(), host));
                }
            }
            _ => {}
        }
    }
    // A service is made from something.
    for n in all.iter().filter(|n| !n.item && n.path.len() == 2 && n.path[0] == "services" && n.value.is_empty()) {
        let has = |k: &str| all.iter().any(|x| x.path.len() >= 3 && x.path[..2] == n.path[..] && x.path[2] == k);
        if all.iter().any(|x| x.path.len() > 2 && x.path[..2] == n.path[..]) && !["image", "build", "extends", "provider", "<<"].iter().any(|k| has(k)) {
            // (An override file has only what changes.)
            say(n, Severity::Info, format!("`{}` has neither `image` nor `build`: fine only when another file gives one", n.path[1]));
        }
    }
    out.sort_by_key(|d| (d.row, d.col));
    out
}

/// What can be typed at the cursor. `before`: the file up to it; `after`: the rest.
pub fn suggest(before: &str, after: &str) -> Option<(String, Vec<Item>)> {
    let line = before.rsplit('\n').next().unwrap_or_default();
    let trimmed = line.trim_start();
    let item = trimmed.starts_with("- ") || trimmed == "-";
    let typed = trimmed.trim_start_matches("- ").to_string();
    if trimmed.starts_with('#') {
        return None;
    }
    let whole = format!("{before}{after}");
    // The keys around this line: as if it were one.
    let head = &before[..before.len() - line.len()];
    let probe = format!("{head}{}{}zz: 1", &line[..line.len() - trimmed.len()], if item { "- " } else { "" });
    let path = outline(&probe).pop()?.path;
    let p: Vec<&str> = path[..path.len() - 1].iter().map(String::as_str).collect();
    let offer = |all: Vec<String>, kind: Kind, suffix: &'static str, prefix: &str| -> Option<(String, Vec<Item>)> {
        let low = prefix.to_lowercase();
        let items: Vec<Item> = all.into_iter().filter(|l| l.starts_with(&low) && *l != low).map(|label| Item { label, kind, suffix, back: 0 }).collect();
        (!items.is_empty() && !prefix.is_empty()).then(|| (prefix.to_string(), items))
    };
    let all = outline(&whole);
    // After `key: `.
    if let Some((k, v)) = typed.split_once(": ") {
        let (v, set): (&str, &[&str]) = match (p.as_slice(), k) {
            (["services", _], "restart") => (v, &["always", "unless-stopped", "on-failure", "no"]),
            (["services", _], "pull_policy") => (v, &["always", "missing", "never", "build"]),
            (["services", _, "depends_on", _], "condition") => (v, &["service_healthy", "service_started", "service_completed_successfully"]),
            _ => return None,
        };
        return offer(set.iter().map(|s| s.to_string()).collect(), Kind::Keyword, "", v);
    }
    if typed.contains([' ', ':', '"', '\'']) {
        return None;
    }
    let strings = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    match p.as_slice() {
        [] if !item => offer(strings(&TOP).into_iter().filter(|k| k != "version").collect(), Kind::Attr, ":", &typed),
        ["services", _] if !item => offer(SERVICE.iter().filter(|k| !OLD.contains(k)).map(|s| s.to_string()).collect(), Kind::Attr, ":", &typed),
        ["services", _, "build"] if !item => offer(strings(&BUILD), Kind::Attr, ":", &typed),
        ["services", _, "healthcheck"] if !item => offer(strings(&HEALTH), Kind::Attr, ":", &typed),
        ["services", s, "depends_on"] => {
            let names = named(&all, "services").into_iter().filter(|n| n != s && n != &format!("{typed}zz")).collect();
            offer(names, Kind::Type, if item { "" } else { ":" }, &typed)
        }
        ["services", _, "networks"] => offer(named(&all, "networks"), Kind::Type, if item { "" } else { ":" }, &typed),
        ["services", _, "volumes"] if item => offer(named(&all, "volumes"), Kind::Type, ":", &typed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "name: bookshelf\nservices:\n  web:\n    build:\n      context: .\n      target: dev\n    ports:\n      - \"3000:3000\" # the shop\n      - 127.0.0.1:9229:9229\n    depends_on:\n      db:\n        condition: service_healthy\n    command: >\n      sh -c \"npm ci\n      thing: not a key\"\n    networks: [front]\n  db:\n    image: postgres:17\n    restart: always\n    environment:\n      POSTGRES_PASSWORD: ${PW}\n    volumes:\n    - data:/var/lib/postgresql/data\n    - ./init:/docker-entrypoint-initdb.d:ro\nvolumes:\n  data:\nnetworks:\n  front: {}\nx-shared: 1\n";

    fn said(t: &str) -> Vec<(usize, String)> {
        check(t).into_iter().map(|d| (d.row, d.message)).collect()
    }

    #[test]
    fn a_good_file_is_read_and_has_no_problems() {
        assert_eq!(said(GOOD), []);
        assert_eq!(services(GOOD), [("web".to_string(), 2), ("db".to_string(), 16)]);
        assert_eq!(name(GOOD).as_deref(), Some("bookshelf"));
        let v: Vec<_> = outline(GOOD).into_iter().filter(|n| n.item && n.path.last().is_some_and(|k| k == "volumes")).map(|n| n.value).collect();
        assert_eq!(v, ["data:/var/lib/postgresql/data", "./init:/docker-entrypoint-initdb.d:ro"], "a list no further in than its key");
    }

    #[test]
    fn what_compose_would_refuse_is_said() {
        let with = |s: &str| said(&format!("services:\n  web:\n    image: a\n{s}"));
        assert!(with("    port:\n      - 80\n")[0].1.contains("`port` isn't something a service has"));
        assert!(with("    depends_on:\n      - cache\n")[0].1.contains("no service called `cache`"));
        assert!(with("    depends_on: \n      cache:\n        condition: x\n")[0].1.contains("no service called `cache`"));
        assert!(with("    volumes:\n      - data:/x\n")[0].1.contains("volume `data`"));
        assert_eq!(with("    volumes:\n      - ./a:/x\n      - /b:/y\n      - ~/c:/z\n      - ${D}:/w\n      - /only\n"), []);
        assert!(with("    networks:\n      - front\n")[0].1.contains("network `front`"));
        assert!(with("    ports:\n      - web:80\n")[0].1.contains("isn't a port"));
        assert!(with("    ports:\n      - 80:80\n  b:\n    image: b\n    ports:\n      - 80:8080\n")[0].1.contains("`web`'s already"));
        assert_eq!(with("    ports:\n      - 53:53/udp\n      - 8000-8010:8000-8010\n      - 80\n"), []);
        assert!(said("web:\n  image: a\n")[0].1.contains("under `services:`"));
        assert_eq!(said("include:\n  - other.yaml\nservices:\n  web:\n    image: a\n    depends_on: [db]\n    networks:\n      - front\n"), [], "another file may have them");
        assert_eq!(check("version: '3'\nservices:\n  a:\n    image: b\n")[0].severity, Severity::Info);
    }

    #[test]
    fn what_can_come_next_is_offered() {
        let labels = |b: &str, a: &str| suggest(b, a).map(|(_, i)| i.into_iter().map(|i| format!("{}{}", i.label, i.suffix)).collect::<Vec<_>>());
        assert_eq!(labels("ser", ""), Some(vec!["services:".into()]));
        assert_eq!(labels("services:\n  web:\n    ima", ""), Some(vec!["image:".into()]));
        assert_eq!(labels("services:\n  web:\n    depends_on:\n      - d", "\n  db:\n    image: x\n"), Some(vec!["db".into()]));
        assert_eq!(labels("services:\n  web:\n    restart: un", ""), Some(vec!["unless-stopped".into()]));
        assert_eq!(labels("services:\n  web:\n    build:\n      dock", ""), Some(vec!["dockerfile:".into(), "dockerfile_inline:".into()]));
        assert_eq!(labels("services:\n  web:\n    image: po", ""), None);
        assert_eq!(labels("services:\n  we", ""), None, "a name of one's own");
    }

    #[test]
    fn its_files_are_known() {
        for n in ["compose.yaml", "compose.yml", "docker-compose.yml", "docker-compose.dev.yml", "compose.override.yaml", "docker-compose-ci.yml"] {
            assert!(is_file(Path::new(n)), "{n}");
        }
        for n in ["composer.json", "values.yaml", "compose.json"] {
            assert!(!is_file(Path::new(n)), "{n}");
        }
    }
}
