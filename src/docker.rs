//! Docker, through its own command line: whichever engine that talks to (Docker Desktop, Colima,
//! OrbStack, Podman's stand-in…). Read only while something on screen shows it.

pub mod panel;
pub mod view;

use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    Running,
    Paused,
    Restarting,
    Stopped,
}

/// A container's port, reached from here at `host`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub host: String,
    pub inside: String,
}

impl Port {
    /// Its page, for one that may have one.
    pub fn url(&self) -> Option<String> {
        (self.inside.ends_with("/tcp") && self.host.chars().all(|c| c.is_ascii_digit())).then(|| format!("http://localhost:{}", self.host))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub run: Run,
    /// "Up 3 hours (healthy)", "Exited (0) 2 days ago".
    pub status: String,
    pub ports: Vec<Port>,
    /// Compose: the project it's part of, and its service there.
    pub project: Option<String>,
    pub service: Option<String>,
}

impl Container {
    pub fn on(&self) -> bool {
        self.run != Run::Stopped
    }

    /// Something is wrong with it: its health check fails, or it ended with an error.
    pub fn ill(&self) -> bool {
        self.status.contains("(unhealthy)") || self.run == Run::Restarting || (self.status.starts_with("Exited (") && !["Exited (0)", "Exited (143)", "Exited (137)", "Exited (130)"].iter().any(|s| self.status.starts_with(s)))
    }

    /// In its project's list the service says it.
    pub fn label(&self) -> &str {
        self.service.as_deref().filter(|_| self.project.is_some()).unwrap_or(&self.name)
    }
}

/// How to start an engine that isn't running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Starter {
    Colima(PathBuf),
    /// A program that is opened: its name and where it is.
    App(&'static str, PathBuf),
}

impl Starter {
    pub fn name(&self) -> &'static str {
        match self {
            Starter::Colima(_) => "Colima",
            Starter::App(n, _) => n,
        }
    }

    /// Starts it, and waits for what can be waited for.
    pub fn start(&self) -> Result<(), String> {
        match self {
            Starter::Colima(bin) => run(quiet(crate::tools::command(bin)).arg("start"), 600).map(|_| ()).map_err(|e| e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Colima didn't start").to_string()),
            Starter::App(_, path) => crate::system::open(path).map_err(|e| e.to_string()),
        }
    }
}

/// Why there's nothing to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Down {
    /// No `docker` command.
    Missing,
    Stopped(Vec<Starter>),
    /// Linux: this user isn't allowed to talk to it.
    NotAllowed,
    Other(String),
}

/// An engine `docker` knows by name (a context).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    pub name: String,
    pub at: String,
    pub current: bool,
}

/// The engine used: the one picked, or the one that answered.
static USED: Mutex<Option<String>> = Mutex::new(None);

pub fn used() -> Option<String> {
    USED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn choose(engine: Option<String>) {
    *USED.lock().unwrap_or_else(|e| e.into_inner()) = engine;
}

/// `docker`: on the shell's PATH, else where it's usually put. (`OSKL_DOCKER`: the tests' own.)
pub fn program() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("OSKL_DOCKER") {
        return Some(p.into());
    }
    find("docker", &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/Applications/Docker.app/Contents/Resources/bin", r"C:\Program Files\Docker\Docker\resources\bin"])
}

fn find(name: &str, usual: &[&str]) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let more = [home.join(".docker/bin"), home.join(".orbstack/bin"), home.join(".local/bin")];
    crate::tools::search_path().into_iter().chain(usual.iter().map(PathBuf::from)).chain(more).find_map(|d| crate::tools::runs_from(&d, name))
}

fn quiet(mut c: Command) -> Command {
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

/// The arguments and variables that say which engine: before any command's own.
pub fn towards(engine: Option<&str>) -> (Vec<String>, Vec<(String, String)>) {
    match engine {
        // (It wins over `DOCKER_HOST`.)
        Some(e) => (vec!["--context".into(), e.into()], Vec::new()),
        None => (Vec::new(), crate::tools::shell_docker_host().map(|h| ("DOCKER_HOST".into(), h)).into_iter().collect()),
    }
}

fn docker(engine: Option<&str>) -> Result<Command, String> {
    let mut c = crate::tools::command(&program().ok_or("no docker")?);
    let (args, env) = towards(engine);
    c.args(args).envs(env);
    Ok(quiet(c))
}

/// What a command printed; what it complained of, when it failed. Stopped after `secs`: an
/// engine that is asleep may never answer.
fn run(c: &mut Command, secs: u64) -> Result<String, String> {
    use std::io::Read;
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let read = |mut from: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            from.read_to_end(&mut b).ok();
            String::from_utf8_lossy(&b).into_owned()
        })
    };
    let out = child.stdout.take().map(|o| read(Box::new(o)));
    let err = child.stderr.take().map(|o| read(Box::new(o)));
    let until = Instant::now() + Duration::from_secs(secs);
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if Instant::now() > until => {
                child.kill().ok();
                child.wait().ok();
                return Err("Docker didn't answer in time".into());
            }
            None => std::thread::sleep(Duration::from_millis(15)),
        }
    };
    let get = |t: Option<std::thread::JoinHandle<String>>| t.and_then(|t| t.join().ok()).unwrap_or_default();
    if status.success() { Ok(get(out)) } else { Err(get(err).trim().to_string()) }
}

const FIELDS: &str = "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.State}}\t{{.Status}}\t{{.Ports}}\t{{.Label \"com.docker.compose.project\"}}\t{{.Label \"com.docker.compose.service\"}}";

/// Every container, running or not, in name order.
pub fn list() -> Result<Vec<Container>, Down> {
    if program().is_none() {
        return Err(Down::Missing);
    }
    let ask = |engine: Option<&str>| -> Result<Vec<Container>, String> {
        let text = run(docker(engine)?.args(["ps", "-a", "--no-trunc", "--format", FIELDS]), 15)?;
        Ok(parse_list(&text))
    };
    let picked = used();
    let first = match ask(picked.as_deref()) {
        Ok(l) => return Ok(l),
        Err(e) => e,
    };
    if first.to_lowercase().contains("permission denied") {
        return Err(Down::NotAllowed);
    }
    if !is_away(&first) {
        return Err(Down::Other(first));
    }
    // Opened from the Dock, `docker` may look in the default place while the engine is another
    // context: the first one on this computer that answers.
    if picked.is_none() {
        for e in engines().into_iter().filter(|e| e.at.starts_with("unix:") || e.at.starts_with("npipe:")) {
            if let Ok(l) = ask(Some(&e.name)) {
                choose(Some(e.name));
                return Ok(l);
            }
        }
    }
    Err(Down::Stopped(starters()))
}

fn is_away(err: &str) -> bool {
    let e = err.to_lowercase();
    ["cannot connect", "failed to connect", "error during connect", "is the docker daemon running", "no such file or directory", "connection refused", "the system cannot find the file", "didn't answer in time", "context deadline exceeded", "eof"].iter().any(|w| e.contains(w))
}

pub fn engines() -> Vec<Engine> {
    let Ok(mut c) = docker(None) else { return Vec::new() };
    let text = run(c.args(["context", "ls", "--format", "{{.Name}}\t{{.DockerEndpoint}}\t{{.Current}}"]), 10).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            Some(Engine { name: p.next()?.trim().trim_end_matches('*').trim().to_string(), at: p.next()?.trim().to_string(), current: p.next().is_some_and(|c| c.trim() == "true") })
        })
        .filter(|e| !e.name.is_empty())
        .collect()
}

fn starters() -> Vec<Starter> {
    let mut out: Vec<Starter> = find("colima", &["/opt/homebrew/bin", "/usr/local/bin"]).map(Starter::Colima).into_iter().collect();
    let apps: &[(&'static str, &str)] = if cfg!(target_os = "macos") {
        &[("Docker Desktop", "/Applications/Docker.app"), ("OrbStack", "/Applications/OrbStack.app"), ("Rancher Desktop", "/Applications/Rancher Desktop.app")]
    } else if cfg!(windows) {
        &[("Docker Desktop", r"C:\Program Files\Docker\Docker\Docker Desktop.exe")]
    } else {
        &[]
    };
    out.extend(apps.iter().map(|(n, p)| (*n, PathBuf::from(p))).filter(|(_, p)| p.exists()).map(|(n, p)| Starter::App(n, p)));
    out
}

fn parse_list(text: &str) -> Vec<Container> {
    let mut all: Vec<Container> = text
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\t').map(str::trim);
            let mut next = || p.next().unwrap_or_default().to_string();
            let (id, name, image, state, status, ports, project, service) = (next(), next(), next(), next(), next(), next(), next(), next());
            let run = match state.to_lowercase().as_str() {
                "running" => Run::Running,
                "paused" => Run::Paused,
                "restarting" => Run::Restarting,
                _ => Run::Stopped,
            };
            let some = |s: String| (!s.is_empty()).then_some(s);
            // (A container others link to has several names.)
            let name = name.split(',').find(|n| !n.contains('/')).unwrap_or(&name).to_string();
            (!id.is_empty()).then(|| Container { id, name, image, run, status, ports: parse_ports(&ports), project: some(project), service: some(service) })
        })
        .collect();
    all.sort_by(|a, b| a.label().to_lowercase().cmp(&b.label().to_lowercase()).then_with(|| a.name.cmp(&b.name)));
    all
}

/// `0.0.0.0:5433->5432/tcp, [::]:5433->5432/tcp, 6379/tcp`: those reached from here, once each.
fn parse_ports(s: &str) -> Vec<Port> {
    let mut out: Vec<Port> = Vec::new();
    for (host, inside) in s.split(',').filter_map(|p| p.trim().split_once("->")) {
        let p = Port { host: host.rsplit(':').next().unwrap_or(host).to_string(), inside: inside.to_string() };
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// The containers of each Compose project, by name, then the ones on their own (None).
pub fn groups(all: &[Container]) -> Vec<(Option<String>, Vec<Container>)> {
    let mut by: std::collections::BTreeMap<String, Vec<Container>> = Default::default();
    for c in all {
        by.entry(c.project.clone().unwrap_or_default()).or_default().push(c.clone());
    }
    let alone = by.remove("");
    by.into_iter().map(|(k, v)| (Some(k), v)).chain(alone.map(|v| (None, v))).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Start,
    Stop,
    Restart,
    Pause,
    Unpause,
    /// With what it wrote in itself; its volumes stay.
    Remove,
}

impl Act {
    pub fn doing(self) -> &'static str {
        match self {
            Act::Start => "Starting…",
            Act::Stop => "Stopping…",
            Act::Restart => "Restarting…",
            Act::Pause => "Pausing…",
            Act::Unpause => "Resuming…",
            Act::Remove => "Deleting…",
        }
    }
}

pub fn act(what: Act, ids: &[String]) -> Result<(), String> {
    let args: &[&str] = match what {
        Act::Start => &["start"],
        Act::Stop => &["stop"],
        Act::Restart => &["restart"],
        Act::Pause => &["pause"],
        Act::Unpause => &["unpause"],
        Act::Remove => &["rm", "-f"],
    };
    let said = run(docker(used().as_deref())?.args(args).arg("--").args(ids), 120);
    said.map(|_| ()).map_err(|e| e.lines().next().unwrap_or("Docker refused").trim_start_matches("Error response from daemon: ").to_string())
}

/// What a container uses right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub cpu: String,
    pub memory: String,
    pub network: String,
}

pub fn usage(id: &str) -> Result<Usage, String> {
    let text = run(docker(used().as_deref())?.args(["stats", "--no-stream", "--format", "{{.CPUPerc}}\t{{.MemUsage}}\t{{.NetIO}}", "--", id]), 20)?;
    let mut p = text.trim().split('\t').map(|s| s.trim().to_string());
    let mut next = || p.next().unwrap_or_default();
    Ok(Usage { cpu: next(), memory: next(), network: next() })
}

/// What a container was made with, for its Details.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    pub command: String,
    pub created: String,
    pub started: String,
    pub restart: String,
    pub networks: Vec<String>,
    /// Where from, and where in it.
    pub mounts: Vec<(String, String)>,
    pub env: Vec<(String, String)>,
    /// What its last health check said, when it failed.
    pub health: Option<String>,
}

pub fn details(id: &str) -> Result<Details, String> {
    let text = run(docker(used().as_deref())?.args(["inspect", "--type", "container", "--", id]), 15)?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(parse_details(&v[0]))
}

fn parse_details(v: &Value) -> Details {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let words = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
    // Seconds are enough; a container never started has a date of year 1.
    let when = |v: &Value| {
        let t = text(v);
        chrono::DateTime::parse_from_rfc3339(&t).ok().filter(|d| d.timestamp() > 0).map(|d| d.with_timezone(&chrono::Local).format("%-d %b %Y, %H:%M").to_string()).unwrap_or_default()
    };
    let command: Vec<String> = words(&v["Config"]["Entrypoint"]).into_iter().chain(words(&v["Config"]["Cmd"])).collect();
    let health = &v["State"]["Health"];
    Details {
        command: command.join(" "),
        created: when(&v["Created"]),
        started: when(&v["State"]["StartedAt"]),
        restart: match v["HostConfig"]["RestartPolicy"]["Name"].as_str() {
            Some("always") => "Always".into(),
            Some("unless-stopped") => "Unless stopped".into(),
            Some("on-failure") => "When it fails".into(),
            _ => "No".into(),
        },
        networks: v["NetworkSettings"]["Networks"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default(),
        mounts: v["Mounts"].as_array().into_iter().flatten().map(|m| (text(if m["Type"] == "volume" { &m["Name"] } else { &m["Source"] }), text(&m["Destination"]))).collect(),
        env: words(&v["Config"]["Env"]).into_iter().filter_map(|e| e.split_once('=').map(|(k, v)| (k.to_string(), v.to_string()))).collect(),
        health: (health["Status"] == "unhealthy").then(|| health["Log"].as_array().and_then(|l| l.last()).map(|l| text(&l["Output"]).trim().to_string()).unwrap_or_default()),
    }
}

/// Whether a variable's value is one to hide.
pub fn is_secret(key: &str) -> bool {
    let k = key.to_lowercase();
    ["pass", "secret", "token", "key", "credential", "auth", "_url", "dsn", "_uri"].iter().any(|w| k.contains(w))
}

/// The command that opens a shell in a container, for a terminal: bash when it has it.
pub fn shell_line(c: &Container) -> String {
    let line = ["docker".to_string()].into_iter().chain(towards(used().as_deref()).0).collect::<Vec<_>>().join(" ");
    format!("{line} exec -it {} sh -c 'command -v bash >/dev/null && exec bash || exec sh'", c.name)
}

/// What follows a container's log in a terminal of its own: the program, its arguments and its
/// variables.
pub fn log_program(id: &str, lines: usize) -> Option<(PathBuf, Vec<String>, Vec<(String, String)>)> {
    let (mut args, env) = towards(used().as_deref());
    args.extend(["logs", "--follow", "--tail", &lines.to_string(), id].map(String::from));
    Some((program()?, args, env))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: &str = "aa11\tshop-web-1\tshop-web\trunning\tUp 3 hours (healthy)\t0.0.0.0:8080->80/tcp, [::]:8080->80/tcp, 9000/tcp\tshop\tweb\nbb22\tshop-db-1\tpostgres:17\texited\tExited (1) 2 days ago\t\tshop\tdb\ncc33\tlone,shop-web-1/lone\tredis:8\tpaused\tUp 1 minute (Paused)\t127.0.0.1:6379->6379/tcp\t\t\n";

    #[test]
    fn containers_are_read_and_grouped() {
        let all = parse_list(PS);
        assert_eq!(all.iter().map(|c| c.label()).collect::<Vec<_>>(), ["db", "lone", "web"]);
        let web = &all[2];
        assert_eq!(web.ports, [Port { host: "8080".into(), inside: "80/tcp".into() }], "once, and only what is reached from here");
        assert_eq!(web.ports[0].url().as_deref(), Some("http://localhost:8080"));
        assert!(web.on() && !web.ill() && all[0].ill() && !all[0].on());
        assert_eq!(all[1].run, Run::Paused);
        let g = groups(&all);
        assert_eq!(g.iter().map(|(n, c)| (n.as_deref(), c.len())).collect::<Vec<_>>(), [(Some("shop"), 2), (None, 1)]);
    }

    #[test]
    fn an_engine_that_is_off_is_told_from_a_refusal() {
        for e in ["Cannot connect to the Docker daemon at unix:///x.sock. Is the docker daemon running?", "error during connect: open //./pipe/docker_engine: The system cannot find the file specified.", "Docker didn't answer in time"] {
            assert!(is_away(e), "{e}");
        }
        assert!(!is_away("Error response from daemon: client version 1.52 is too new"));
    }

    #[test]
    fn details_are_read() {
        let v: Value = serde_json::from_str(r#"{"Created":"2026-12-20T10:00:00.123456789Z","State":{"StartedAt":"0001-01-01T00:00:00Z","Health":{"Status":"unhealthy","Log":[{"Output":"no answer\n"}]}},
            "Config":{"Entrypoint":["docker-entrypoint.sh"],"Cmd":["postgres","-c","x=1"],"Env":["POSTGRES_PASSWORD=a=b","PATH=/bin"]},"HostConfig":{"RestartPolicy":{"Name":"unless-stopped"}},
            "NetworkSettings":{"Networks":{"shop_default":{}}},"Mounts":[{"Type":"volume","Name":"shop_data","Source":"/var/x","Destination":"/data"},{"Type":"bind","Source":"/work/shop","Destination":"/app"}]}"#).unwrap();
        let d = parse_details(&v);
        assert_eq!((d.command.as_str(), d.started.as_str(), d.restart.as_str()), ("docker-entrypoint.sh postgres -c x=1", "", "Unless stopped"));
        assert_eq!(d.mounts, [("shop_data".to_string(), "/data".to_string()), ("/work/shop".into(), "/app".into())]);
        assert_eq!(d.env[0], ("POSTGRES_PASSWORD".to_string(), "a=b".to_string()));
        assert!(is_secret(&d.env[0].0) && !is_secret(&d.env[1].0));
        assert_eq!(d.health.as_deref(), Some("no answer"));
    }

    /// With a real one: `OSKL_DOCKER_LIVE=<a container made for this, that may be deleted>`.
    #[test]
    fn a_real_docker_answers() {
        let Ok(name) = std::env::var("OSKL_DOCKER_LIVE") else { return };
        let one = || list().unwrap().into_iter().find(|c| c.name == name);
        let c = one().expect("it's listed");
        assert_eq!((c.run, c.project.as_deref(), c.service.as_deref()), (Run::Running, Some("bookshelf"), Some("web")));
        let ids = [c.id.clone()];
        let u = usage(&c.id).unwrap();
        assert!(u.cpu.ends_with('%') && u.memory.contains('/'), "{u:?}");
        let d = details(&c.id).unwrap();
        assert!(d.command.contains("sleep") && !d.started.is_empty() && d.env.iter().any(|e| e.0 == "SHOP"), "{d:?}");
        act(Act::Pause, &ids).unwrap();
        assert_eq!(one().unwrap().run, Run::Paused);
        act(Act::Unpause, &ids).unwrap();
        act(Act::Stop, &ids).unwrap();
        assert_eq!(one().unwrap().run, Run::Stopped);
        act(Act::Start, &ids).unwrap();
        assert_eq!(one().unwrap().run, Run::Running);
        assert!(engines().iter().any(|e| !e.name.is_empty()));
        assert!(act(Act::Start, &["nothing-by-that-name".into()]).unwrap_err().contains("No such container"));
        act(Act::Remove, &ids).unwrap();
        assert!(one().is_none());
    }
}
