//! Docker: its containers, images, volumes and networks, asked of the engine itself (`engine`),
//! whichever program runs it. The `docker` command is only used for what it does better: Compose,
//! building, and a container's terminal and log. Asked only while something on screen shows it
//! (`store`).

pub mod board;
pub mod browse;
pub mod compose;
pub mod engine;
pub mod files;
pub mod panel;
pub mod parts;
pub mod project;
pub mod store;
pub mod view;

pub use engine::{Engine, Fail};
use engine::enc;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What this app's own containers are marked with (a volume's files are read through one): they
/// aren't listed.
pub const HELPER: &str = "dev.oskl.helper";

/// In tests nothing is asked of a real Docker: they give the views what they show. (Unless
/// pictures of a live one are drawn: `preview/shots`.)
pub(crate) fn off_stage() -> bool {
    cfg!(test) && std::env::var_os("OSKL_SHOTS").is_none()
}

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
    pub image_id: String,
    pub run: Run,
    /// "Up 3 hours (healthy)", "Exited (0) 2 days ago".
    pub status: String,
    pub ports: Vec<Port>,
    /// Compose: the project it's part of, its service there, and where the project is.
    pub project: Option<String>,
    pub service: Option<String>,
    pub folder: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    /// The volumes and networks it uses (and its address on each).
    pub volumes: Vec<String>,
    pub networks: Vec<(String, String)>,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub id: String,
    /// `node:22-alpine`; none for one a newer build took the name of.
    pub tags: Vec<String>,
    pub size: u64,
    pub created: i64,
}

impl Image {
    pub fn name(&self) -> String {
        self.tags.first().cloned().unwrap_or_else(|| short(&self.id).to_string())
    }

    /// The containers made from it, running or not.
    pub fn used_by<'a>(&self, all: &'a [Container]) -> Vec<&'a Container> {
        all.iter().filter(|c| c.image_id == self.id).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    pub name: String,
    pub driver: String,
    /// The Compose project it was made for.
    pub project: Option<String>,
    pub created: String,
}

impl Volume {
    /// Docker gave it the name: 64 letters and digits.
    pub fn nameless(&self) -> bool {
        self.name.len() == 64 && self.name.chars().all(|c| c.is_ascii_hexdigit())
    }

    pub fn label(&self) -> String {
        if self.nameless() { format!("{}…", &self.name[..12]) } else { self.name.clone() }
    }

    pub fn used_by<'a>(&self, all: &'a [Container]) -> Vec<&'a Container> {
        all.iter().filter(|c| c.volumes.contains(&self.name)).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub subnet: String,
    pub project: Option<String>,
}

impl Network {
    /// Docker's own three: they can't be deleted.
    pub fn built_in(&self) -> bool {
        matches!(self.name.as_str(), "bridge" | "host" | "none" | "podman")
    }

    pub fn used_by<'a>(&self, all: &'a [Container]) -> Vec<(&'a Container, String)> {
        all.iter().filter_map(|c| c.networks.iter().find(|n| n.0 == self.name).map(|n| (c, n.1.clone()))).collect()
    }
}

/// An id as people write it.
pub fn short(id: &str) -> &str {
    let id = id.strip_prefix("sha256:").unwrap_or(id);
    &id[..id.len().min(12)]
}

/// `12.4 MB`, as Docker counts (1 MB is 1000 kB).
pub fn size(n: u64) -> String {
    let (mut v, mut unit) = (n as f64, "B");
    for u in ["kB", "MB", "GB", "TB"] {
        if v < 1000. {
            break;
        }
        (v, unit) = (v / 1000., u);
    }
    if unit == "B" { format!("{n} B") } else if v < 10. { format!("{v:.2} {unit}") } else if v < 100. { format!("{v:.1} {unit}") } else { format!("{v:.0} {unit}") }
}

/// Memory, as computers count it (1 GiB is 1024 MiB).
pub fn memory(n: u64) -> String {
    let m = n as f64 / (1 << 20) as f64;
    if m < 10. { format!("{m:.1} MB") } else if m < 1000. { format!("{m:.0} MB") } else { format!("{:.1} GB", m / 1024.) }
}

/// "3 hours ago".
pub fn ago(unix: i64) -> String {
    let s = (chrono::Utc::now().timestamp() - unix).max(0);
    let many = |n: i64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match s {
        0..60 => "just now".into(),
        60..3600 => many(s / 60, "minute"),
        3600..86400 => many(s / 3600, "hour"),
        86400..2592000 => many(s / 86400, "day"),
        2592000..31536000 => many(s / 2592000, "month"),
        _ => many(s / 31536000, "year"),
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
            Starter::Colima(bin) => run(quiet(beside(bin)).arg("start"), 600).map(|_| ()).map_err(|e| last_said(&e)),
            Starter::App(_, path) => crate::system::open(path).map_err(|e| e.to_string()),
        }
    }
}

/// How an engine that runs is stopped: by the program that started it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopper {
    pub name: String,
    program: PathBuf,
    args: Vec<String>,
}

impl Stopper {
    #[cfg(all(test, unix))]
    pub fn pretend(name: &str, line: &str) -> Self {
        Stopper { name: name.into(), program: "/bin/sh".into(), args: vec!["-c".into(), line.into()] }
    }

    /// Stops it, and makes sure: some of these programs say all is well when they found nothing to stop.
    pub fn stop(&self, engine: Option<&Engine>) -> Result<(), String> {
        run(quiet(beside(&self.program)).args(&self.args), 300).map_err(|e| last_said(&e))?;
        let Some(e) = engine else { return Ok(()) };
        for _ in 0..20 {
            if e.ask("GET", "/_ping", None, Duration::from_secs(2)).is_err() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err("it still answers".into())
    }
}

/// Which program an engine is of, known by where it answers: its name, the command that stops it,
/// and that command's words. None: it can't be stopped from here (another computer's, or the
/// system's own, which only an administrator stops).
fn run_by(at: &std::path::Path) -> Option<(String, &'static str, Vec<String>)> {
    let part = |n: usize| at.components().rev().nth(n).map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
    let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect();
    Some(match (part(2).as_str(), part(1).as_str()) {
        (".colima" | "colima", profile) => (if profile == "default" { "Colima".into() } else { format!("Colima ({profile})") }, "colima", words(&["stop", profile])),
        (".orbstack", "run") => ("OrbStack".into(), "orbctl", words(&["stop"])),
        (_, ".rd") => ("Rancher Desktop".into(), "rdctl", words(&["shutdown"])),
        (".docker", "run" | "desktop") => ("Docker Desktop".into(), "docker", words(&["desktop", "stop"])),
        _ => return None,
    })
}

pub fn stopper(e: &Engine) -> Option<Stopper> {
    let at = PathBuf::from(e.host.strip_prefix("unix://").unwrap_or_default());
    // (`/var/run/docker.sock` is often a link to one of these.)
    let at = std::fs::canonicalize(&at).unwrap_or(at);
    let (name, program, args) = match run_by(&at) {
        Some(x) => x,
        // Windows' pipe: Docker Desktop makes it.
        None if cfg!(windows) && e.host.starts_with("npipe:") => ("Docker Desktop".into(), "docker", vec!["desktop".into(), "stop".into()]),
        None => return None,
    };
    let program = match program {
        "docker" => self::program(),
        "rdctl" => at.parent().and_then(|d| crate::tools::runs_from(&d.join("bin"), program)).or_else(|| find(program, &[])),
        p => find(p, &["/opt/homebrew/bin", "/usr/local/bin", "/Applications/OrbStack.app/Contents/MacOS/bin"]),
    }?;
    Some(Stopper { name, program, args })
}

/// A program that looks for others of its own (Colima for `limactl`): they're beside it, whatever
/// the PATH says.
fn beside(bin: &std::path::Path) -> Command {
    let mut c = crate::tools::command(bin);
    let path = crate::tools::search_path().into_iter().chain(bin.parent().map(PathBuf::from));
    if let Ok(p) = std::env::join_paths(path) {
        c.env("PATH", p);
    }
    c
}

/// The last thing a program complained of, without what a log puts around it
/// (`time="…" level=fatal msg="no space left"`).
fn last_said(all: &str) -> String {
    let line = all.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it didn't say why").trim();
    match line.split_once("msg=\"") {
        Some((_, m)) => m.strip_suffix('"').unwrap_or(m).replace("\\\"", "\""),
        None => line.to_string(),
    }
}

/// Why there's nothing to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Down {
    /// Nothing that runs containers is installed.
    Missing,
    Stopped(Vec<Starter>),
    /// Linux: this user isn't allowed to talk to it.
    NotAllowed,
    Other(String),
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

// ---------------------------------------------------------------- what there is

/// The engine to use: the one picked, else the current one, else the first that answers. (Opened
/// from the Dock, the shell's choice may not be known, or be of an engine that is off.)
pub fn choose(picked: Option<&Engine>) -> Result<Engine, Down> {
    let all = engine::engines();
    let first = picked.cloned().or_else(|| all.iter().find(|e| e.current).cloned());
    let answers = |e: &Engine| e.ask("GET", "/_ping", None, Duration::from_secs(4)).map(|_| ());
    if let Some(e) = &first {
        match answers(e) {
            Ok(()) => return Ok(e.clone()),
            Err(Fail::NotAllowed) => return Err(Down::NotAllowed),
            Err(Fail::Away) => {}
            Err(f) => return Err(Down::Other(f.say())),
        }
    }
    if picked.is_none() {
        // (Only on this computer: another one's isn't what was meant.)
        if let Some(e) = all.iter().filter(|e| Some(*e) != first.as_ref() && (e.host.starts_with("unix:") || e.host.starts_with("npipe:"))).find(|e| answers(e).is_ok()) {
            return Ok(e.clone());
        }
    }
    let ways = starters();
    Err(if ways.is_empty() && program().is_none() { Down::Missing } else { Down::Stopped(ways) })
}

/// What the engine is, for the top of the dashboard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub version: String,
    pub system: String,
    pub cores: u64,
    pub memory: u64,
}

pub fn info(e: &Engine) -> Result<Info, Fail> {
    let v = e.get("/info")?;
    Ok(Info { version: text(&v["ServerVersion"]), system: text(&v["OperatingSystem"]), cores: v["NCPU"].as_u64().unwrap_or(0), memory: v["MemTotal"].as_u64().unwrap_or(0) })
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// Every container, running or not, in name order.
pub fn containers(e: &Engine) -> Result<Vec<Container>, Fail> {
    let v = e.get("/containers/json?all=1")?;
    let mut all: Vec<Container> = v.as_array().into_iter().flatten().filter(|c| c["Labels"][HELPER].is_null()).map(container).collect();
    all.sort_by(|a, b| a.label().to_lowercase().cmp(&b.label().to_lowercase()).then_with(|| a.name.cmp(&b.name)));
    Ok(all)
}

fn container(v: &Value) -> Container {
    let label = |k: &str| v["Labels"][k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let names: Vec<&str> = v["Names"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|n| n.trim_start_matches('/')).collect();
    let mut ports: Vec<Port> = Vec::new();
    for p in v["Ports"].as_array().into_iter().flatten() {
        // (Once each: Docker lists IPv4 and IPv6 apart.)
        if let Some(host) = p["PublicPort"].as_u64() {
            let p = Port { host: host.to_string(), inside: format!("{}/{}", p["PrivatePort"], p["Type"].as_str().unwrap_or("tcp")) };
            if !ports.contains(&p) {
                ports.push(p);
            }
        }
    }
    ports.sort_by_key(|p| p.host.parse::<u32>().unwrap_or(0));
    let folder = label("com.docker.compose.project.working_dir").map(PathBuf::from);
    Container {
        id: text(&v["Id"]),
        // (One others link to has several names.)
        name: names.iter().find(|n| !n.contains('/')).or(names.first()).copied().unwrap_or_default().to_string(),
        // (An image whose name went to a newer one is only known by its id.)
        image: v["Image"].as_str().map(|i| if i.starts_with("sha256:") { short(i).to_string() } else { i.to_string() }).unwrap_or_default(),
        image_id: text(&v["ImageID"]),
        run: match v["State"].as_str().unwrap_or_default() {
            "running" => Run::Running,
            "paused" => Run::Paused,
            "restarting" => Run::Restarting,
            _ => Run::Stopped,
        },
        status: text(&v["Status"]),
        ports,
        project: label("com.docker.compose.project"),
        service: label("com.docker.compose.service"),
        files: label("com.docker.compose.project.config_files").map(|f| f.split(',').map(|p| folder.as_ref().map_or_else(|| PathBuf::from(p), |d| d.join(p))).collect()).unwrap_or_default(),
        folder,
        volumes: v["Mounts"].as_array().into_iter().flatten().filter(|m| m["Type"] == "volume").map(|m| text(&m["Name"])).collect(),
        networks: v["NetworkSettings"]["Networks"].as_object().into_iter().flatten().map(|(k, n)| (k.clone(), text(&n["IPAddress"]))).collect(),
    }
}

/// The images with a name, the biggest first; then what newer builds left behind.
pub fn images(e: &Engine) -> Result<Vec<Image>, Fail> {
    let v = e.get("/images/json")?;
    let mut all: Vec<Image> = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|i| Image {
            id: text(&i["Id"]),
            tags: i["RepoTags"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|t| *t != "<none>:<none>").map(str::to_string).collect(),
            size: i["Size"].as_u64().unwrap_or(0),
            created: i["Created"].as_i64().unwrap_or(0),
        })
        .collect();
    all.sort_by_key(|i| (i.tags.is_empty(), std::cmp::Reverse(i.size)));
    Ok(all)
}

pub fn volumes(e: &Engine) -> Result<Vec<Volume>, Fail> {
    let v = e.get("/volumes")?;
    let mut all: Vec<Volume> = v["Volumes"].as_array().into_iter().flatten().map(|v| Volume { name: text(&v["Name"]), driver: text(&v["Driver"]), project: v["Labels"]["com.docker.compose.project"].as_str().map(str::to_string), created: text(&v["CreatedAt"]) }).collect();
    all.sort_by_key(|v| (v.nameless(), v.name.to_lowercase()));
    Ok(all)
}

pub fn networks(e: &Engine) -> Result<Vec<Network>, Fail> {
    let v = e.get("/networks")?;
    let mut all: Vec<Network> = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| Network { id: text(&n["Id"]), name: text(&n["Name"]), driver: text(&n["Driver"]), subnet: n["IPAM"]["Config"].as_array().into_iter().flatten().filter_map(|c| c["Subnet"].as_str()).collect::<Vec<_>>().join(", "), project: n["Labels"]["com.docker.compose.project"].as_str().map(str::to_string) })
        .collect();
    all.sort_by_key(|n| (n.built_in(), n.name.to_lowercase()));
    Ok(all)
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

// ---------------------------------------------------------------- what they use

/// The engine's counters for a container at a moment: how busy it is comes from two of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Count {
    cpu: u64,
    system: u64,
    cores: u64,
    pub memory: u64,
    pub limit: u64,
    pub received: u64,
    pub sent: u64,
    pub read: u64,
    pub written: u64,
}

/// (`one-shot`: without it the engine takes a second to count twice itself.)
pub fn count(e: &Engine, id: &str) -> Result<Count, Fail> {
    Ok(read_count(&e.ask("GET", &format!("/containers/{id}/stats?stream=false&one-shot=true"), None, Duration::from_secs(6))?.json()?))
}

fn read_count(v: &Value) -> Count {
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let m = &v["memory_stats"];
    // What the system keeps of files doesn't count as used: it gives it back when asked.
    let kept = m["stats"]["inactive_file"].as_u64().or_else(|| m["stats"]["total_inactive_file"].as_u64()).unwrap_or(0);
    let nets = || v["networks"].as_object().into_iter().flatten().map(|x| x.1);
    let disk = |op: &str| v["blkio_stats"]["io_service_bytes_recursive"].as_array().into_iter().flatten().filter(|x| x["op"].as_str().is_some_and(|o| o.eq_ignore_ascii_case(op))).map(|x| n(&x["value"])).sum();
    Count {
        cpu: n(&v["cpu_stats"]["cpu_usage"]["total_usage"]),
        system: n(&v["cpu_stats"]["system_cpu_usage"]),
        cores: n(&v["cpu_stats"]["online_cpus"]).max(1),
        memory: n(&m["usage"]).saturating_sub(kept),
        limit: n(&m["limit"]),
        received: nets().map(|x| n(&x["rx_bytes"])).sum(),
        sent: nets().map(|x| n(&x["tx_bytes"])).sum(),
        read: disk("read"),
        written: disk("write"),
    }
}

impl Count {
    /// Percent of one core since `before` (200: two of them all the time).
    pub fn cpu_since(&self, before: &Count) -> f64 {
        let (cpu, system) = (self.cpu.saturating_sub(before.cpu) as f64, self.system.saturating_sub(before.system) as f64);
        if system > 0. { cpu / system * self.cores as f64 * 100. } else { 0. }
    }
}

// ---------------------------------------------------------------- doing things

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

/// The same for several containers, at the same time (a program may take ten seconds to stop).
pub fn act(e: &Engine, what: Act, ids: &[String]) -> Result<(), Fail> {
    let one = |id: &str| -> Result<(), Fail> {
        let path = match what {
            Act::Start => format!("/containers/{id}/start"),
            Act::Stop => format!("/containers/{id}/stop"),
            Act::Restart => format!("/containers/{id}/restart"),
            Act::Pause => format!("/containers/{id}/pause"),
            Act::Unpause => format!("/containers/{id}/unpause"),
            Act::Remove => return e.tell("DELETE", &format!("/containers/{id}?force=1"), None, 120).map(|_| ()),
        };
        e.tell("POST", &path, None, 120).map(|_| ())
    };
    std::thread::scope(|s| {
        let all: Vec<_> = ids.iter().map(|id| s.spawn(move || one(id))).collect();
        all.into_iter().map(|t| t.join().unwrap_or(Err(Fail::Broken("It stopped halfway".into())))).collect::<Vec<_>>()
    })
    .into_iter()
    .find(|r| r.is_err())
    .unwrap_or(Ok(()))
}

pub fn remove_image(e: &Engine, i: &Image) -> Result<(), Fail> {
    // By each of its names: by its id Docker refuses one that has several.
    let names = if i.tags.is_empty() { vec![i.id.clone()] } else { i.tags.clone() };
    names.iter().try_for_each(|n| e.tell("DELETE", &format!("/images/{}", enc(n)), None, 120).map(|_| ()))
}

pub fn remove_volume(e: &Engine, name: &str) -> Result<(), Fail> {
    e.tell("DELETE", &format!("/volumes/{}", enc(name)), None, 60).map(|_| ())
}

pub fn remove_network(e: &Engine, id: &str) -> Result<(), Fail> {
    e.tell("DELETE", &format!("/networks/{id}"), None, 60).map(|_| ())
}

/// The ports an image says its program listens on, for the form that runs it.
pub fn image_ports(e: &Engine, id: &str) -> Vec<String> {
    let v = e.get(&format!("/images/{}/json", enc(id))).unwrap_or_default();
    v["Config"]["ExposedPorts"].as_object().into_iter().flatten().map(|p| p.0.clone()).collect()
}

/// What an image is run with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewContainer {
    pub image: String,
    /// Empty: Docker makes one up.
    pub name: String,
    /// `8080:80`, one to a line.
    pub ports: String,
    /// `NAME=value`, one to a line.
    pub env: String,
    /// `data:/var/lib/data` or `/my/folder:/app`, one to a line.
    pub volumes: String,
}

impl NewContainer {
    /// As the engine takes it; what's written wrong, said.
    fn body(&self) -> Result<Value, String> {
        let lines = |s: &str| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect::<Vec<_>>();
        let (mut open, mut bound) = (serde_json::Map::new(), serde_json::Map::new());
        for p in lines(&self.ports) {
            let (host, inside) = p.rsplit_once(':').ok_or_else(|| format!("`{p}`: write a port as `8080:80` (here, then in the container)"))?;
            let inside = if inside.contains('/') { inside.to_string() } else { format!("{inside}/tcp") };
            let (ip, port) = host.rsplit_once(':').unwrap_or(("", host));
            if port.parse::<u16>().is_err() || inside.split('/').next().is_none_or(|n| n.parse::<u16>().is_err()) {
                return Err(format!("`{p}` isn't a port: write `8080:80`"));
            }
            open.insert(inside.clone(), json!({}));
            bound.insert(inside, json!([{ "HostIp": ip, "HostPort": port }]));
        }
        let env = lines(&self.env);
        if let Some(bad) = env.iter().find(|e| !e.contains('=')) {
            return Err(format!("`{bad}`: write a variable as `NAME=value`"));
        }
        let binds = lines(&self.volumes);
        if let Some(bad) = binds.iter().find(|b| !b.contains(":/")) {
            return Err(format!("`{bad}`: write `volume:/folder` or `/my/folder:/folder`"));
        }
        Ok(json!({ "Image": self.image, "Env": env, "ExposedPorts": open, "HostConfig": { "PortBindings": bound, "Binds": binds } }))
    }
}

/// Makes a container and starts it. Gives its id. (One that doesn't start is deleted again.)
pub fn run_image(e: &Engine, new: &NewContainer) -> Result<String, Fail> {
    let body = new.body().map_err(Fail::Broken)?;
    let name = if new.name.trim().is_empty() { String::new() } else { format!("?name={}", enc(new.name.trim())) };
    let id = text(&e.tell("POST", &format!("/containers/create{name}"), Some(&body), 60)?["Id"]);
    if let Err(f) = e.tell("POST", &format!("/containers/{id}/start"), None, 60) {
        e.tell("DELETE", &format!("/containers/{id}?force=1"), None, 30).ok();
        return Err(f);
    }
    Ok(id)
}

// ---------------------------------------------------------------- the space they take

/// What a kind of thing takes on disk, and what would be free without what isn't used.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Space {
    pub total: u64,
    pub free: u64,
    /// How many would go.
    pub unused: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    pub containers: Space,
    pub images: Space,
    pub volumes: Space,
    pub cache: Space,
    /// Each volume's size.
    pub each: std::collections::HashMap<String, u64>,
}

impl Disk {
    pub fn total(&self) -> u64 {
        self.containers.total + self.images.total + self.volumes.total + self.cache.total
    }
}

/// Slow: the engine walks through everything. Only when asked for.
pub fn disk(e: &Engine) -> Result<Disk, Fail> {
    Ok(read_disk(&e.ask("GET", "/system/df", None, Duration::from_secs(120))?.json()?))
}

fn read_disk(v: &Value) -> Disk {
    let n = |v: &Value| v.as_i64().unwrap_or(0).max(0) as u64;
    // (Newer engines sum it up under another name, and still give the lists asked for by older ones.)
    let list = |a: &str, b: &str| v[a].as_array().or_else(|| v[b]["Items"].as_array()).cloned().unwrap_or_default();
    let mut d = Disk::default();
    for c in list("Containers", "ContainerUsage").iter().filter(|c| c["Labels"][HELPER].is_null()) {
        let size = n(&c["SizeRw"]);
        d.containers.total += size;
        if !matches!(c["State"].as_str(), Some("running" | "paused" | "restarting")) {
            d.containers.free += size;
            d.containers.unused += 1;
        }
    }
    let images = list("Images", "ImageUsage");
    // (Layers shared by several images are on disk once.)
    let sum: u64 = images.iter().map(|i| n(&i["Size"]).saturating_sub(n(&i["SharedSize"]))).sum();
    d.images.total = v["LayersSize"].as_u64().or_else(|| v["ImageUsage"]["TotalSize"].as_u64()).unwrap_or(sum);
    for i in images.iter().filter(|i| n(&i["Containers"]) == 0) {
        d.images.free += n(&i["Size"]).saturating_sub(n(&i["SharedSize"]));
        d.images.unused += 1;
    }
    for x in list("Volumes", "VolumeUsage") {
        let size = n(&x["UsageData"]["Size"]);
        d.each.insert(text(&x["Name"]), size);
        d.volumes.total += size;
        if n(&x["UsageData"]["RefCount"]) == 0 {
            d.volumes.free += size;
            d.volumes.unused += 1;
        }
    }
    for b in list("BuildCache", "BuildCacheUsage").iter().filter(|b| b["Shared"] != true) {
        d.cache.total += n(&b["Size"]);
        if b["InUse"] != true {
            d.cache.free += n(&b["Size"]);
            d.cache.unused += 1;
        }
    }
    d
}

/// What a clean-up takes away: these and no others, so nothing goes that wasn't shown.
#[derive(Clone, Debug, Default)]
pub struct Rubbish {
    pub containers: Vec<Container>,
    pub images: Vec<Image>,
    /// Their data is gone for good.
    pub volumes: Vec<Volume>,
    pub networks: Vec<Network>,
    /// What building images keeps, to be faster the next time.
    pub cache: bool,
}

/// Gives how many wouldn't go: something started to use them meanwhile.
pub fn clean(e: &Engine, all: &Rubbish) -> Result<usize, Fail> {
    let mut kept = 0;
    let mut one = |how: Result<(), Fail>| match how {
        Err(Fail::Away) => Err(Fail::Away),
        Err(_) => {
            kept += 1;
            Ok(())
        }
        Ok(()) => Ok(()),
    };
    // (Not by force: one started since isn't deleted.)
    all.containers.iter().try_for_each(|c| one(e.tell("DELETE", &format!("/containers/{}", c.id), None, 60).map(|_| ())))?;
    all.images.iter().try_for_each(|i| one(remove_image(e, i)))?;
    all.volumes.iter().try_for_each(|v| one(remove_volume(e, &v.name)))?;
    all.networks.iter().try_for_each(|n| one(remove_network(e, &n.id)))?;
    if all.cache {
        e.tell("POST", "/build/prune?all=true", None, 600)?;
    }
    Ok(kept)
}

/// The line that builds a Dockerfile's image, for a terminal: named after its folder.
pub fn build_line(e: Option<&Engine>, file: &std::path::Path) -> String {
    let folder = file.parent().unwrap_or(std::path::Path::new("."));
    let name: String = folder.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let name = name.trim_matches('-');
    let to = e.map(towards).unwrap_or_default();
    format!("docker {to}build -t {} -f {} {}", if name.is_empty() { "app" } else { name }, quoted(&file.to_string_lossy()), quoted(&folder.to_string_lossy()))
}

/// One word of a terminal's line.
fn quoted(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '-' | '_' | ':' | '\\')) {
        w.to_string()
    } else if cfg!(windows) {
        format!("\"{w}\"")
    } else {
        format!("'{}'", w.replace('\'', r"'\''"))
    }
}

fn towards(e: &Engine) -> String {
    e.towards().iter().map(|a| quoted(a) + " ").collect()
}

/// What can be opened in a tab.
#[derive(Clone, Debug, PartialEq)]
pub enum Open {
    /// The dashboard, at one of its sections.
    Board(board::Section),
    /// The form that runs an image, by its name.
    Run(String),
    Container(String),
    /// A Compose project.
    Project(String),
    /// The one a Compose file is of.
    File(PathBuf),
    /// A volume's files.
    Volume(String),
}

// ---------------------------------------------------------------- one container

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

pub fn details(e: &Engine, id: &str) -> Result<Details, Fail> {
    Ok(parse_details(&e.get(&format!("/containers/{id}/json"))?))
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
pub fn shell_line(e: &Engine, c: &Container) -> String {
    let to = towards(e);
    format!("docker {to}exec -it {} sh -c 'command -v bash >/dev/null && exec bash || exec sh'", c.name)
}

/// What follows a container's log in a terminal of its own: the program and its arguments.
pub fn log_program(e: &Engine, id: &str, lines: usize) -> Option<(PathBuf, Vec<String>)> {
    let mut args = e.towards();
    args.extend(["logs", "--follow", "--tail", &lines.to_string(), id].map(String::from));
    Some((program()?, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    const LIST: &str = r#"[
        {"Id":"aa11","Names":["/shop-web-1"],"Image":"shop-web","ImageID":"sha256:1111","State":"running","Status":"Up 3 hours (healthy)",
         "Ports":[{"IP":"0.0.0.0","PrivatePort":80,"PublicPort":8080,"Type":"tcp"},{"IP":"::","PrivatePort":80,"PublicPort":8080,"Type":"tcp"},{"PrivatePort":9000,"Type":"tcp"}],
         "Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"web","com.docker.compose.project.working_dir":"/work/shop","com.docker.compose.project.config_files":"/work/shop/compose.yaml,compose.dev.yaml"},
         "Mounts":[{"Type":"volume","Name":"shop_data"},{"Type":"bind","Source":"/work"}],"NetworkSettings":{"Networks":{"shop_default":{"IPAddress":"172.18.0.2"}}}},
        {"Id":"bb22","Names":["/shop-db-1"],"Image":"sha256:abcdefabcdefabcdef","ImageID":"sha256:2222","State":"exited","Status":"Exited (1) 2 days ago","Ports":[],"Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"db"}},
        {"Id":"cc33","Names":["/shop-web-1/lone","/lone"],"Image":"redis:8","ImageID":"sha256:3333","State":"paused","Status":"Up 1 minute (Paused)","Ports":[{"IP":"127.0.0.1","PrivatePort":6379,"PublicPort":6379,"Type":"tcp"}],"Labels":{}},
        {"Id":"dd44","Names":["/helper"],"Image":"busybox","ImageID":"sha256:4444","State":"running","Status":"Up","Ports":[],"Labels":{"dev.oskl.helper":"volume"}}]"#;

    #[cfg(unix)]
    #[test]
    fn what_an_engine_has_is_read() {
        use engine::tests::{ok, pretend};
        let (e, asked) = pretend(vec![
            ok(LIST),
            ok(r#"[{"Id":"sha256:1111","RepoTags":["shop-web:latest","shop-web:2"],"Size":900,"Created":1700000000},{"Id":"sha256:9999","RepoTags":["<none>:<none>"],"Size":5000},{"Id":"sha256:3333","RepoTags":["redis:8"],"Size":4000}]"#),
            ok(r#"{"Volumes":[{"Name":"shop_data","Driver":"local","CreatedAt":"2026-12-20T10:00:00Z","Labels":{"com.docker.compose.project":"shop"}},{"Name":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","Driver":"local","Labels":null}]}"#),
            ok(r#"[{"Id":"n1","Name":"bridge","Driver":"bridge","IPAM":{"Config":[{"Subnet":"172.17.0.0/16"}]}},{"Id":"n2","Name":"shop_default","Driver":"bridge","IPAM":{"Config":[{"Subnet":"172.18.0.0/16"}]},"Labels":{"com.docker.compose.project":"shop"}}]"#),
        ]);
        let all = containers(&e).unwrap();
        assert_eq!(all.iter().map(|c| c.label()).collect::<Vec<_>>(), ["db", "lone", "web"], "not this app's own helper");
        let web = &all[2];
        assert_eq!(web.ports, [Port { host: "8080".into(), inside: "80/tcp".into() }], "once, and only what is reached from here");
        assert_eq!(web.ports[0].url().as_deref(), Some("http://localhost:8080"));
        assert_eq!(web.files, [PathBuf::from("/work/shop/compose.yaml"), "/work/shop/compose.dev.yaml".into()]);
        assert!(web.on() && !web.ill() && all[0].ill() && !all[0].on());
        assert_eq!((all[1].run, all[0].image.as_str()), (Run::Paused, "abcdefabcdef"));
        let g = groups(&all);
        assert_eq!(g.iter().map(|(n, c)| (n.as_deref(), c.len())).collect::<Vec<_>>(), [(Some("shop"), 2), (None, 1)]);

        let i = images(&e).unwrap();
        assert_eq!(i.iter().map(|i| i.name()).collect::<Vec<_>>(), ["redis:8", "shop-web:latest", "9999"], "the ones without a name last");
        assert_eq!((i[1].used_by(&all).len(), i[2].used_by(&all).len()), (1, 0));
        let v = volumes(&e).unwrap();
        assert_eq!((v[0].name.as_str(), v[0].used_by(&all).len(), v[1].label().as_str()), ("shop_data", 1, "0123456789ab…"));
        let n = networks(&e).unwrap();
        assert_eq!((n[0].name.as_str(), n[0].subnet.as_str(), n[1].built_in()), ("shop_default", "172.18.0.0/16", true));
        assert_eq!(n[0].used_by(&all)[0].1, "172.18.0.2");
        assert!(asked.lock().unwrap()[0].starts_with("GET /containers/json?all=1 "));
    }

    #[test]
    fn details_are_read() {
        let v: Value = serde_json::from_str(r#"{"Created":"2026-12-20T10:00:00.123456789Z","State":{"StartedAt":"0001-01-01T00:00:00Z","Health":{"Status":"unhealthy","Log":[{"Output":"no answer\n"}]}},
            "Config":{"Entrypoint":["docker-entrypoint.sh"],"Cmd":["postgres","-c","x=1"],"Env":["POSTGRES_PASSWORD=a=b","PATH=/bin"]},"HostConfig":{"RestartPolicy":{"Name":"unless-stopped"}},
            "Mounts":[{"Type":"volume","Name":"shop_data","Source":"/var/x","Destination":"/data"},{"Type":"bind","Source":"/work/shop","Destination":"/app"}]}"#).unwrap();
        let d = parse_details(&v);
        assert_eq!((d.command.as_str(), d.started.as_str(), d.restart.as_str()), ("docker-entrypoint.sh postgres -c x=1", "", "Unless stopped"));
        assert_eq!(d.mounts, [("shop_data".to_string(), "/data".to_string()), ("/work/shop".into(), "/app".into())]);
        assert_eq!(d.env[0], ("POSTGRES_PASSWORD".to_string(), "a=b".to_string()));
        assert!(is_secret(&d.env[0].0) && !is_secret(&d.env[1].0));
        assert_eq!(d.health.as_deref(), Some("no answer"));
    }

    #[test]
    fn the_form_says_what_is_written_wrong() {
        let new = NewContainer { image: "redis:8".into(), ports: "8080:80\n127.0.0.1:53:53/udp\n".into(), env: "A=1\n B=x=y ".into(), volumes: "data:/data".into(), ..Default::default() };
        let b = new.body().unwrap();
        assert_eq!(b["HostConfig"]["PortBindings"]["80/tcp"][0], json!({"HostIp": "", "HostPort": "8080"}));
        assert_eq!(b["HostConfig"]["PortBindings"]["53/udp"][0]["HostIp"], "127.0.0.1");
        assert_eq!((&b["Env"], &b["HostConfig"]["Binds"]), (&json!(["A=1", "B=x=y"]), &json!(["data:/data"])));
        for bad in [NewContainer { ports: "80".into(), ..new.clone() }, NewContainer { ports: "web:80".into(), ..new.clone() }, NewContainer { env: "A".into(), ..new.clone() }, NewContainer { volumes: "data".into(), ..new.clone() }] {
            assert!(bad.body().unwrap_err().contains('`'));
        }
    }

    #[test]
    fn the_space_is_summed_up_as_docker_does() {
        let d = read_disk(&json!({
            "LayersSize": 10_000,
            "Images": [{"Id": "a", "Size": 6000, "SharedSize": 1000, "Containers": 1}, {"Id": "b", "Size": 5000, "SharedSize": 1000, "Containers": 0}],
            "Containers": [{"SizeRw": 10, "State": "running", "Labels": {}}, {"SizeRw": 20, "State": "exited", "Labels": {}}],
            "Volumes": [{"Name": "v", "UsageData": {"Size": 7, "RefCount": 0}}, {"Name": "w", "UsageData": {"Size": -1, "RefCount": 1}}],
            "BuildCache": [{"Size": 100, "InUse": false, "Shared": false}, {"Size": 50, "InUse": true, "Shared": false}, {"Size": 9, "Shared": true}]
        }));
        assert_eq!(d.images, Space { total: 10_000, free: 4000, unused: 1 });
        assert_eq!(d.containers, Space { total: 30, free: 20, unused: 1 });
        assert_eq!(d.volumes, Space { total: 7, free: 7, unused: 1 });
        assert_eq!(d.cache, Space { total: 150, free: 100, unused: 1 });
        assert_eq!((d.each["v"], d.total()), (7, 10_187));
    }

    #[test]
    fn an_images_build_is_one_line() {
        let e = Engine { name: "colima".into(), host: "unix:///x".into(), current: true, context: Some("colima".into()) };
        assert_eq!(build_line(Some(&e), std::path::Path::new("/work/shop/Dockerfile")), "docker --context colima build -t shop -f /work/shop/Dockerfile /work/shop");
        if !cfg!(windows) {
            assert_eq!(build_line(None, std::path::Path::new("/work/My Shop/Dockerfile")), "docker build -t my-shop -f '/work/My Shop/Dockerfile' '/work/My Shop'");
        }
    }

    #[test]
    fn who_runs_an_engine_is_known_by_its_socket() {
        let of = |p: &str| run_by(std::path::Path::new(p)).map(|(n, c, a)| format!("{n}: {c} {}", a.join(" ")));
        assert_eq!(of("/home/sam/.colima/default/docker.sock").unwrap(), "Colima: colima stop default");
        assert_eq!(of("/home/sam/.config/colima/work/docker.sock").unwrap(), "Colima (work): colima stop work");
        assert_eq!(of("/home/sam/.docker/run/docker.sock").unwrap(), "Docker Desktop: docker desktop stop");
        assert_eq!(of("/home/sam/.orbstack/run/docker.sock").unwrap(), "OrbStack: orbctl stop");
        assert_eq!(of("/home/sam/.rd/docker.sock").unwrap(), "Rancher Desktop: rdctl shutdown");
        for other in ["/var/run/docker.sock", "/run/user/1000/podman/podman.sock", ""] {
            assert_eq!(of(other), None, "{other}: not ours to stop");
        }
    }

    #[test]
    fn what_a_program_says_is_told_without_its_log() {
        assert_eq!(last_said("time=\"2026-12-25T09:29:45Z\" level=info msg=starting\ntime=\"2026-12-25T09:29:45Z\" level=fatal msg=\"can't run \\\"limactl\\\"\"\n\n"), "can't run \"limactl\"");
        assert_eq!(last_said("one\nno space left\n"), "no space left");
        assert!(last_said("  \n").contains("didn't say"));
    }

    /// With a Colima profile made for this: `OSKL_COLIMA_LIVE=<profile>`. It's started and stopped.
    #[test]
    fn a_real_colima_starts_and_stops() {
        let Ok(profile) = std::env::var("OSKL_COLIMA_LIVE") else { return };
        let colima = find("colima", &["/opt/homebrew/bin", "/usr/local/bin"]).unwrap();
        println!("PATH {:?}, TERM {:?}, shell asked: {}", std::env::var("PATH"), std::env::var("TERM"), crate::tools::shell_path_ready().is_some());
        let without = run(quiet(crate::system::command(&colima)).arg("list"), 30);
        println!("as it was: {:?}", without.map(|_| "works").map_err(|e| last_said(&e)));
        run(quiet(beside(&colima)).args(["start", &profile, "--activate=false"]), 300).unwrap();
        let home = std::env::var("HOME").unwrap();
        let e = Engine { name: "live".into(), host: format!("unix://{home}/.colima/{profile}/docker.sock"), current: false, context: None };
        assert!(info(&e).unwrap().cores > 0);
        let s = stopper(&e).expect("Colima's");
        assert_eq!(s.name, format!("Colima ({profile})"));
        // Told of another place, Colima finds nothing to stop, and says all is well.
        let nowhere = Stopper { args: vec!["stop".into(), "no-such-profile".into()], ..s.clone() };
        assert_eq!(nowhere.stop(Some(&e)), Err("it still answers".into()));
        s.stop(Some(&e)).unwrap();
        assert!(e.ask("GET", "/_ping", None, Duration::from_secs(4)).is_err(), "it's off");
    }

    /// With a real engine made for this: `OSKL_DOCKER_LIVE=unix:///…/docker.sock`. It makes a
    /// container, a volume and a network of its own there, and takes them away.
    #[test]
    fn a_real_engine_does_it_all() {
        let Ok(host) = std::env::var("OSKL_DOCKER_LIVE") else { return };
        let e = Engine { name: "live".into(), host, current: true, context: None };
        assert!(info(&e).unwrap().cores > 0);
        files::download(&e, "nginx:alpine").unwrap();
        files::download(&e, files::TINY).unwrap();
        for n in ["oskl-live", "oskl-live-2"] {
            e.tell("DELETE", &format!("/containers/{n}?force=1"), None, 30).ok();
        }
        remove_volume(&e, "oskl-live-data").ok();
        let image = images(&e).unwrap().into_iter().find(|i| i.tags.contains(&"nginx:alpine".to_string())).unwrap();
        assert_eq!(image_ports(&e, "nginx:alpine"), ["80/tcp"]);
        let new = NewContainer { image: "nginx:alpine".into(), name: "oskl-live".into(), ports: "18080:80".into(), env: "SHOP=books".into(), volumes: "oskl-live-data:/data".into() };
        let id = run_image(&e, &new).unwrap();
        let one = || containers(&e).unwrap().into_iter().find(|c| c.name == "oskl-live");
        let c = one().expect("it's listed");
        assert_eq!((c.run, c.ports[0].host.as_str(), &c.volumes[0][..], &c.id), (Run::Running, "18080", "oskl-live-data", &id));
        assert!(image.used_by(std::slice::from_ref(&c)).len() == 1, "{} is the image of {}", image.id, c.image_id);
        // One that can't start is not left behind.
        let twice = run_image(&e, &NewContainer { name: "oskl-live-2".into(), ..new.clone() }).unwrap_err().say();
        assert!(twice.contains("port"), "{twice}");
        assert!(!containers(&e).unwrap().iter().any(|c| c.name == "oskl-live-2"));
        // What it uses.
        let a = count(&e, &id).unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        let b = count(&e, &id).unwrap();
        assert!(b.memory > 0 && b.cpu_since(&a) >= 0. && b.cpu_since(&a) < 1000., "{a:?} {b:?}");
        let d = details(&e, &id).unwrap();
        assert!(d.command.contains("nginx") && !d.started.is_empty() && d.env.iter().any(|e| e.0 == "SHOP"), "{d:?}");
        // Its files, running and stopped.
        let read = |on: bool, dir: &str| files::list(&e, &id, on, dir).unwrap();
        let etc = read(true, "/etc/nginx");
        assert!(etc.iter().any(|f| f.name == "nginx.conf" && f.kind == files::Kind::File && f.size > 0) && etc[0].kind == files::Kind::Folder, "{etc:?}");
        assert!(read(true, "/").iter().any(|f| f.name == "etc"));
        assert_eq!(read(true, "/data"), []);
        let body = files::get(&e, &id, "/etc/nginx/nginx.conf", files::OPENED).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&body).contains("worker_processes"));
        assert_eq!(files::get(&e, &id, "/etc/nginx/nginx.conf", 3).unwrap(), None, "too big to open");
        assert!(files::get(&e, &id, "/etc/os-release", files::OPENED).unwrap().is_some(), "a link is followed");
        files::put(&e, &id, "/data", "a note é.txt", b"hello").unwrap();
        assert_eq!(files::get(&e, &id, "/data/a note é.txt", 100).unwrap().unwrap(), b"hello");
        // The volume, through a container of this app's own.
        let helper = files::open_volume(&e, "oskl-live-data").unwrap().expect("its image is here");
        let inside = files::list(&e, &helper, true, files::MOUNTED).unwrap();
        assert_eq!(inside.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["a note é.txt"]);
        assert!(!containers(&e).unwrap().iter().any(|c| c.id == helper), "it isn't listed");
        assert!(files::put(&e, &helper, files::MOUNTED, "x", b"x").is_err(), "only to read");
        files::close_volume(&e, &helper);
        assert!(matches!(e.get(&format!("/containers/{helper}/json")), Err(Fail::Said(404, _))));
        for (what, run) in [(Act::Pause, Run::Paused), (Act::Unpause, Run::Running), (Act::Stop, Run::Stopped)] {
            act(&e, what, std::slice::from_ref(&id)).unwrap();
            assert_eq!(one().unwrap().run, run);
        }
        let stopped = read(false, "/etc/nginx");
        assert_eq!(stopped.iter().map(|f| &f.name).collect::<Vec<_>>(), etc.iter().map(|f| &f.name).collect::<Vec<_>>());
        act(&e, Act::Start, std::slice::from_ref(&id)).unwrap();
        act(&e, Act::Restart, std::slice::from_ref(&id)).unwrap();
        assert_eq!(one().unwrap().run, Run::Running);
        assert!(act(&e, Act::Start, &["nothing-by-that-name".into()]).unwrap_err().say().contains("No such container"));
        // Sizes, and a clean-up that takes only what it's told.
        assert!(disk(&e).unwrap().images.total > 0);
        let v = volumes(&e).unwrap().into_iter().find(|v| v.name == "oskl-live-data").unwrap();
        let what = Rubbish { containers: vec![one().unwrap()], volumes: vec![v.clone()], ..Default::default() };
        assert_eq!(clean(&e, &what).unwrap(), 2, "a running container and its volume stay");
        act(&e, Act::Stop, std::slice::from_ref(&id)).unwrap();
        assert_eq!(clean(&e, &what).unwrap(), 0);
        assert!(one().is_none() && !volumes(&e).unwrap().contains(&v));
        e.tell("POST", "/networks/create", Some(&json!({"Name": "oskl-live-net"})), 30).unwrap();
        let n = networks(&e).unwrap().into_iter().find(|n| n.name == "oskl-live-net").unwrap();
        remove_network(&e, &n.id).unwrap();
        assert!(!networks(&e).unwrap().iter().any(|n| n.name == "oskl-live-net"));
    }
}
