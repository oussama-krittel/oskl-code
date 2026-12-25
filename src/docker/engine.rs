//! Reaching a Docker engine: where the ones on this computer answer, and asking them (the Docker
//! Engine API: HTTP over a socket, https://docs.docker.com/reference/api/engine/). Everything
//! that tells Docker Desktop, Colima, OrbStack and the others apart is here: the rest of the app
//! only knows an `Engine`.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A Docker engine: the name it goes by, and where it answers (`unix:///…/docker.sock`,
/// `npipe:////./pipe/docker_engine`, `tcp://host:2375`, `ssh://…`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    pub name: String,
    pub host: String,
    /// The one the `docker` command uses now.
    pub current: bool,
    /// Its name as one of `docker`'s contexts: with it `docker` also knows its certificates.
    pub context: Option<String>,
}

/// Why an engine didn't do what was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    /// Nothing answers there.
    Away,
    /// It's there, and this person isn't allowed in.
    NotAllowed,
    /// It answered no: its status, and its own words.
    Said(u16, String),
    Broken(String),
}

impl Fail {
    pub fn say(&self) -> String {
        match self {
            Fail::Away => "Docker doesn't answer".into(),
            Fail::NotAllowed => "Docker refused this user".into(),
            Fail::Said(_, e) | Fail::Broken(e) => e.clone(),
        }
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Fail {
        use std::io::ErrorKind::*;
        match e.kind() {
            PermissionDenied => Fail::NotAllowed,
            NotFound | ConnectionRefused | ConnectionReset | ConnectionAborted | BrokenPipe | NotConnected => Fail::Away,
            TimedOut | WouldBlock => Fail::Broken("Docker didn't answer in time".into()),
            _ => Fail::Broken(e.to_string()),
        }
    }
}

// ---------------------------------------------------------------- the engines there are

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Where `docker` keeps its settings.
fn docker_dir() -> PathBuf {
    std::env::var_os("DOCKER_CONFIG").map(PathBuf::from).unwrap_or_else(|| home().join(".docker"))
}

/// Where an engine answers when nothing says otherwise.
const USUAL: &str = if cfg!(windows) { "npipe:////./pipe/docker_engine" } else { "unix:///var/run/docker.sock" };

/// Every engine known here: the one the shell is set to, `docker`'s contexts, and the sockets the
/// usual programs make. The current one first.
pub fn engines() -> Vec<Engine> {
    let set = std::env::var("DOCKER_HOST").ok().or_else(crate::tools::shell_docker_host).filter(|h| !h.is_empty());
    found(&docker_dir(), &home(), set, std::env::var("DOCKER_CONTEXT").ok())
}

fn found(dir: &Path, home: &Path, set: Option<String>, context: Option<String>) -> Vec<Engine> {
    let config: Value = std::fs::read(dir.join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let chosen = context.or_else(|| config["currentContext"].as_str().map(str::to_string)).filter(|c| !c.is_empty() && c != "default");
    let mut out: Vec<Engine> = Vec::new();
    // Its sockets by another name are one engine: the first name stays.
    let mut add = |name: String, host: String, current: bool, context: Option<String>| match out.iter_mut().find(|e| e.host == host) {
        Some(e) => {
            e.current |= current;
            e.context = e.context.take().or(context);
        }
        None => out.push(Engine { name, host, current, context }),
    };
    let mut contexts: Vec<(String, String)> = std::fs::read_dir(dir.join("contexts/meta"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| serde_json::from_slice::<Value>(&std::fs::read(e.path().join("meta.json")).ok()?).ok())
        .filter_map(|v| Some((v["Name"].as_str()?.to_string(), v["Endpoints"]["docker"]["Host"].as_str()?.to_string())))
        .collect();
    contexts.sort();
    for (name, host) in contexts {
        // (`DOCKER_HOST` wins over the context, as for `docker` itself.)
        let current = set.is_none() && chosen.as_ref() == Some(&name);
        add(name.clone(), host, current, Some(name));
    }
    // The sockets of the programs people have. Only those that are there.
    let mut sockets: Vec<(String, PathBuf)> = vec![("Docker Desktop".into(), home.join(".docker/run/docker.sock")), ("Docker Desktop".into(), home.join(".docker/desktop/docker.sock")), ("OrbStack".into(), home.join(".orbstack/run/docker.sock")), ("Rancher Desktop".into(), home.join(".rd/docker.sock"))];
    // (Colima keeps its machines in one of two places.)
    let mut colima: Vec<PathBuf> = [home.join(".colima"), home.join(".config/colima")].iter().flat_map(std::fs::read_dir).flatten().flatten().map(|e| e.path()).collect();
    colima.sort();
    sockets.extend(colima.into_iter().map(|p| {
        let profile = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        (if profile == "default" { "Colima".into() } else { format!("Colima ({profile})") }, p.join("docker.sock"))
    }));
    if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
        sockets.extend([("Docker (rootless)".into(), run.join("docker.sock")), ("Podman".into(), run.join("podman/podman.sock"))]);
    }
    if !cfg!(windows) {
        for (name, p) in sockets.into_iter().filter(|(_, p)| p.exists()) {
            add(name, format!("unix://{}", p.display()), false, None);
        }
    }
    if let Some(h) = &set {
        add("DOCKER_HOST".into(), h.clone(), true, None);
    }
    let nothing_chosen = set.is_none() && chosen.is_none();
    if nothing_chosen || cfg!(windows) || Path::new("/var/run/docker.sock").exists() {
        add("default".into(), USUAL.into(), nothing_chosen, Some("default".into()));
    }
    out.sort_by_key(|e| !e.current);
    out
}

// ---------------------------------------------------------------- a connection

/// What is read and written: a socket, a pipe, or a program that passes both on.
trait Wire: Read + Write + Send {
    /// Reading gives up after this long; false where that can't be set.
    fn patience(&self, _: Option<Duration>) -> bool {
        false
    }
}

#[cfg(unix)]
impl Wire for std::os::unix::net::UnixStream {
    fn patience(&self, d: Option<Duration>) -> bool {
        self.set_read_timeout(d).is_ok()
    }
}

impl Wire for std::net::TcpStream {
    fn patience(&self, d: Option<Duration>) -> bool {
        self.set_read_timeout(d).is_ok()
    }
}

/// Windows' named pipes are opened like files.
#[cfg(windows)]
impl Wire for std::fs::File {}

/// `docker system dial-stdio`: how `docker` itself passes an engine's connection on. For the
/// engines behind ssh or certificates, which it knows how to reach.
struct Through(std::process::Child);

impl Read for Through {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.0.stdout.as_mut().map_or(Ok(0), |o| o.read(b))
    }
}

impl Write for Through {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.stdin.as_mut().map_or(Ok(0), |i| i.write(b))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.stdin.as_mut().map_or(Ok(()), |i| i.flush())
    }
}

impl Wire for Through {}

impl Drop for Through {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

impl Engine {
    fn connect(&self) -> Result<Box<dyn Wire>, Fail> {
        #[cfg(unix)]
        if let Some(path) = self.host.strip_prefix("unix://") {
            return Ok(Box::new(std::os::unix::net::UnixStream::connect(path)?));
        }
        #[cfg(windows)]
        if let Some(path) = self.host.strip_prefix("npipe://") {
            let path = path.replace('/', "\\");
            // (All its ends are taken for a moment: "pipe busy", 231.)
            for _ in 0..40 {
                match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
                    Ok(f) => return Ok(Box::new(f)),
                    Err(e) if e.raw_os_error() == Some(231) => std::thread::sleep(Duration::from_millis(50)),
                    Err(e) => return Err(e.into()),
                }
            }
            return Err(Fail::Broken("Docker is busy".into()));
        }
        let certificates = self.context.is_none() && std::env::var("DOCKER_TLS_VERIFY").is_ok_and(|v| !v.is_empty());
        if let Some(at) = self.host.strip_prefix("tcp://").filter(|_| !certificates && !self.has_certificates()) {
            use std::net::ToSocketAddrs;
            let to = at.trim_end_matches('/').to_socket_addrs()?.next().ok_or(Fail::Away)?;
            return Ok(Box::new(std::net::TcpStream::connect_timeout(&to, Duration::from_secs(5))?));
        }
        let mut c = crate::tools::command(&super::program().ok_or(Fail::Broken("The docker command is needed to reach this engine".into()))?);
        c.args(self.towards()).args(["system", "dial-stdio"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
        Ok(Box::new(Through(c.spawn()?)))
    }

    /// The context comes with certificates (`docker context create --docker "host=…,ca=…"`).
    fn has_certificates(&self) -> bool {
        let Some(name) = &self.context else { return false };
        use sha2::{Digest, Sha256};
        let id: String = Sha256::digest(name.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        docker_dir().join("contexts/tls").join(id).join("docker").is_dir()
    }

    /// What makes the `docker` command talk to this engine: before its own arguments.
    pub fn towards(&self) -> Vec<String> {
        match &self.context {
            Some(c) => vec!["--context".into(), c.clone()],
            None => vec!["--host".into(), self.host.clone()],
        }
    }

    /// Asks. `patience`: how long an answer, or the next piece of one, may take.
    pub fn ask(&self, method: &str, path: &str, body: Option<(&str, &[u8])>, patience: Duration) -> Result<Answer, Fail> {
        let mut wire = self.connect()?;
        wire.patience(Some(patience));
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: docker\r\nUser-Agent: OSKL-Code\r\nConnection: close\r\n");
        if let Some((kind, b)) = body {
            head += &format!("Content-Type: {kind}\r\nContent-Length: {}\r\n", b.len());
        } else if method == "POST" {
            head += "Content-Length: 0\r\n";
        }
        head += "\r\n";
        wire.write_all(head.as_bytes())?;
        if let Some((_, b)) = body {
            wire.write_all(b)?;
        }
        wire.flush()?;
        let answer = Answer::read(BufReader::new(wire))?;
        if answer.status < 400 { Ok(answer) } else { Err(answer.refusal()) }
    }

    pub fn get(&self, path: &str) -> Result<Value, Fail> {
        self.ask("GET", path, None, Duration::from_secs(20))?.json()
    }

    /// Does something, and waits until it's done.
    pub fn tell(&self, method: &str, path: &str, body: Option<&Value>, patience: u64) -> Result<Value, Fail> {
        let text = body.map(|b| b.to_string());
        self.ask(method, path, text.as_ref().map(|t| ("application/json", t.as_bytes())), Duration::from_secs(patience))?.json()
    }
}

/// An answer: its status, and its body as it arrives.
pub struct Answer {
    pub status: u16,
    from: BufReader<Box<dyn Wire>>,
    left: Left,
}

enum Left {
    Bytes(u64),
    /// In pieces: what's left of this one, and whether it was the last.
    Pieces(u64, bool),
    /// Until the connection is closed.
    All,
}

impl Answer {
    fn read(mut from: BufReader<Box<dyn Wire>>) -> Result<Answer, Fail> {
        let mut line = String::new();
        if from.read_line(&mut line)? == 0 {
            return Err(Fail::Away);
        }
        let status = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| Fail::Broken("That isn't a Docker engine".into()))?;
        let mut left = if matches!(status, 204 | 304) { Left::Bytes(0) } else { Left::All };
        loop {
            line.clear();
            if from.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
            let (k, v) = line.split_once(':').unwrap_or((&line, ""));
            match k.to_lowercase().as_str() {
                "content-length" if !matches!(status, 204 | 304) => left = Left::Bytes(v.trim().parse().unwrap_or(0)),
                "transfer-encoding" if v.to_lowercase().contains("chunked") => left = Left::Pieces(0, false),
                _ => {}
            }
        }
        Ok(Answer { status, from, left })
    }

    fn refusal(mut self) -> Fail {
        let status = self.status;
        let mut text = String::new();
        (&mut self).take(64 << 10).read_to_string(&mut text).ok();
        let said = serde_json::from_str::<Value>(&text).ok().and_then(|v| v["message"].as_str().map(str::to_string)).unwrap_or(text);
        Fail::Said(status, if said.trim().is_empty() { format!("Docker answered {status}") } else { said.trim().to_string() })
    }

    /// The whole of it (Null when there's nothing).
    pub fn json(mut self) -> Result<Value, Fail> {
        let mut b = Vec::new();
        self.read_to_end(&mut b)?;
        if b.iter().all(u8::is_ascii_whitespace) {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&b).map_err(|e| Fail::Broken(format!("Docker's answer couldn't be read: {e}")))
    }

    /// The bytes as they come, without making sense of them: only whether something was said.
    pub fn raw(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        self.from.read(out)
    }

    /// Reading gives up after so long; false where it can't be told to.
    pub fn patience(&self, d: Duration) -> bool {
        self.from.get_ref().patience(Some(d))
    }
}

impl Read for Answer {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        match &mut self.left {
            Left::All => self.from.read(out),
            Left::Bytes(0) => Ok(0),
            Left::Bytes(n) => {
                let most = (*n).min(out.len() as u64) as usize;
                let got = self.from.read(&mut out[..most])?;
                *n -= got as u64;
                Ok(got)
            }
            Left::Pieces(_, true) => Ok(0),
            Left::Pieces(n, last) => {
                if *n == 0 {
                    let mut line = String::new();
                    self.from.read_line(&mut line)?;
                    *n = u64::from_str_radix(line.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
                    if *n == 0 {
                        *last = true;
                        return Ok(0);
                    }
                }
                let most = (*n).min(out.len() as u64) as usize;
                let got = self.from.read(&mut out[..most])?;
                *n -= got as u64;
                if *n == 0 || got == 0 {
                    // The line break after each piece.
                    let mut end = String::new();
                    self.from.read_line(&mut end)?;
                }
                Ok(got)
            }
        }
    }
}

/// What a container's program wrote, both of its outputs: Docker sends them in frames (a kind,
/// a length, the bytes) unless the container has a terminal.
pub fn unframe(from: &mut impl Read, most: usize) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut head = [0u8; 8];
    while out.len() + err.len() < most {
        match from.read_exact(&mut head) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        let n = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as u64;
        let to = if head[0] == 2 { &mut err } else { &mut out };
        from.take(n).read_to_end(to)?;
    }
    Ok((out, err))
}

/// A part of a path or a query, as an address takes it.
pub fn enc(s: &str) -> String {
    crate::util::url_encode(s)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// An engine that gives these answers, one for each question, and keeps what it was asked.
    #[cfg(unix)]
    pub fn pretend(answers: Vec<String>) -> (Engine, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        // (A socket's path is short: not in the long temporary folder of a Mac.)
        let path = PathBuf::from(format!("/tmp/oskl-{}-{}.sock", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::remove_file(&path).ok();
        let at = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (keep, host) = (asked.clone(), format!("unix://{}", path.display()));
        std::thread::spawn(move || {
            for a in answers {
                let Ok((mut s, _)) = at.accept() else { return };
                let mut b = [0u8; 65536];
                let n = s.read(&mut b).unwrap_or(0);
                keep.lock().unwrap().push(String::from_utf8_lossy(&b[..n]).into_owned());
                s.write_all(a.as_bytes()).ok();
            }
            std::fs::remove_file(&path).ok();
        });
        (Engine { name: "test".into(), host, current: true, context: None }, asked)
    }

    #[cfg(unix)]
    pub fn ok(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
    }

    #[cfg(unix)]
    #[test]
    fn answers_are_read_whole_in_pieces_and_when_refused() {
        let (e, asked) = pretend(vec![
            ok(r#"{"a":1}"#),
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n[1,2\r\n3\r\n,3]\r\n0\r\n\r\n".into(),
            "HTTP/1.1 204 No Content\r\n\r\n".into(),
            "HTTP/1.1 409 Conflict\r\nContent-Length: 27\r\n\r\n{\"message\":\"volume in use\"}".into(),
            "HTTP/1.1 200 OK\r\n\r\n{\"b\":2}".into(),
        ]);
        assert_eq!(e.get("/x").unwrap()["a"], 1);
        assert_eq!(e.get("/x").unwrap(), serde_json::json!([1, 2, 3]));
        assert_eq!(e.tell("POST", "/containers/a/stop", Some(&serde_json::json!({"t": 1})), 5).unwrap(), Value::Null);
        assert_eq!(e.tell("DELETE", "/volumes/v", None, 5), Err(Fail::Said(409, "volume in use".into())));
        assert_eq!(e.get("/x").unwrap()["b"], 2);
        let asked = asked.lock().unwrap();
        assert!(asked[2].starts_with("POST /containers/a/stop HTTP/1.1\r\n") && asked[2].ends_with("\r\n\r\n{\"t\":1}"), "{}", asked[2]);
        let away = Engine { host: "unix:///nowhere/docker.sock".into(), ..e.clone() };
        assert_eq!(away.get("/x"), Err(Fail::Away));
    }

    #[test]
    fn frames_are_told_apart() {
        let mut b: Vec<u8> = Vec::new();
        for (kind, text) in [(1u8, "one\n"), (2, "oh no\n"), (1, "two\n")] {
            b.extend([kind, 0, 0, 0]);
            b.extend((text.len() as u32).to_be_bytes());
            b.extend(text.as_bytes());
        }
        assert_eq!(unframe(&mut &b[..], 1 << 20).unwrap(), (b"one\ntwo\n".to_vec(), b"oh no\n".to_vec()));
    }

    #[test]
    fn every_engine_is_found_and_the_current_one_is_first() {
        let home = std::env::temp_dir().join(format!("oskl-engines-{}", std::process::id()));
        std::fs::remove_dir_all(&home).ok();
        let dir = home.join(".docker");
        for (id, name, host) in [("1", "colima", format!("unix://{}", home.join(".colima/default/docker.sock").display())), ("2", "server", "ssh://sam@shop.test".into())] {
            std::fs::create_dir_all(dir.join("contexts/meta").join(id)).unwrap();
            std::fs::write(dir.join("contexts/meta").join(id).join("meta.json"), serde_json::json!({"Name": name, "Endpoints": {"docker": {"Host": host}}}).to_string()).unwrap();
        }
        for p in [".colima/default", ".colima/work", ".orbstack/run"] {
            std::fs::create_dir_all(home.join(p)).unwrap();
            std::fs::write(home.join(p).join("docker.sock"), "").unwrap();
        }
        std::fs::write(dir.join("config.json"), r#"{"currentContext":"server"}"#).unwrap();
        let names = |set: Option<&str>, ctx: Option<&str>| found(&dir, &home, set.map(Into::into), ctx.map(Into::into)).into_iter().map(|e| (e.name, e.current)).collect::<Vec<_>>();
        let all = names(None, None);
        assert_eq!(all[0], ("server".to_string(), true));
        assert_eq!(all.iter().filter(|e| e.1).count(), 1);
        if !cfg!(windows) {
            assert!(all.contains(&("colima".into(), false)) && all.contains(&("Colima (work)".into(), false)) && all.contains(&("OrbStack".into(), false)), "{all:?}");
            assert!(!all.iter().any(|e| e.0 == "Colima"), "the same socket as the context `colima`");
        }
        assert_eq!(names(Some("tcp://1.2.3.4:2375"), None)[0], ("DOCKER_HOST".into(), true));
        assert_eq!(names(None, Some("colima"))[0], ("colima".into(), true));
        assert_eq!(found(&dir, &home, None, None)[0].towards(), ["--context", "server"]);
        std::fs::remove_dir_all(&home).ok();
    }
}
