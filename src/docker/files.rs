//! The files in a container or a volume: listed, opened, copied out and in.
//!
//! A running container lists its own folders. One that is stopped, or has no shell, is read from
//! the archive the engine makes of a folder. A volume is read through a small container of this
//! app's that only mounts it, to read (a file changed under a running database breaks it).

use super::engine::{enc, unframe};
use super::{Engine, Fail, HELPER};
use serde_json::{Value, json};
use std::io::Read;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Folder,
    File,
    Link,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: i64,
}

/// Bigger ones are saved, not opened.
pub const OPENED: u64 = 20 << 20;

/// `/a//b/../c` as `/a/c`.
pub fn tidy(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    format!("/{}", out.join("/"))
}

pub fn join(dir: &str, name: &str) -> String {
    tidy(&format!("{dir}/{name}"))
}

// ---------------------------------------------------------------- in a container

/// Runs a command in a container: whether it went well, and what it wrote.
fn exec(e: &Engine, id: &str, cmd: &[&str]) -> Result<(bool, Vec<u8>, Vec<u8>), Fail> {
    let made = e.tell("POST", &format!("/containers/{id}/exec"), Some(&json!({ "AttachStdout": true, "AttachStderr": true, "Cmd": cmd })), 15)?;
    let run = made["Id"].as_str().unwrap_or_default().to_string();
    let mut answer = e.ask("POST", &format!("/exec/{run}/start"), Some(("application/json", br#"{"Detach":false,"Tty":false}"#)), Duration::from_secs(20))?;
    let (out, err) = unframe(&mut answer, 32 << 20)?;
    let ended = e.get(&format!("/exec/{run}/json"))?;
    Ok((ended["ExitCode"] == 0, out, err))
}

/// `find` and `stat` are in every image that has a shell, small ones (busybox) too. Tabs between:
/// a name may have anything else.
const LIST: &str = r#"cd -- "$1" && find . -maxdepth 1 -mindepth 1 -exec stat -c '%F	%s	%Y	%n' {} +"#;

fn read_list(text: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = text
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            let (kind, size, at, name) = (p.next()?, p.next()?, p.next()?, p.next()?);
            let kind = match kind {
                "directory" => Kind::Folder,
                "symbolic link" => Kind::Link,
                k if k.starts_with("regular") => Kind::File,
                _ => Kind::Other,
            };
            Some(Entry { name: name.trim_start_matches("./").to_string(), kind, size: size.parse().unwrap_or(0), modified: at.parse().unwrap_or(0) })
        })
        .collect();
    sort(&mut all);
    all
}

fn sort(all: &mut [Entry]) {
    all.sort_by_key(|e| (e.kind != Kind::Folder, e.name.to_lowercase()));
}

/// What a folder holds.
pub fn list(e: &Engine, id: &str, running: bool, dir: &str) -> Result<Vec<Entry>, Fail> {
    if running {
        match exec(e, id, &["sh", "-c", LIST, "sh", dir]) {
            Ok((true, out, _)) => return Ok(read_list(&String::from_utf8_lossy(&out))),
            // An empty folder has nothing for `stat`, and it says so.
            Ok((false, out, err)) => {
                let said = String::from_utf8_lossy(&err).trim().to_string();
                if out.is_empty() && (said.contains("Permission denied") || said.contains("can't cd") || said.contains("can't open")) && !said.contains("not found") {
                    return Err(Fail::Broken(if said.contains("Permission denied") { "The container's user may not look in here".into() } else { "This folder isn't there".into() }));
                }
                if !out.is_empty() {
                    return Ok(read_list(&String::from_utf8_lossy(&out)));
                }
                if said.is_empty() {
                    return Ok(Vec::new());
                }
            }
            Err(Fail::Away) => return Err(Fail::Away),
            Err(_) => {} // no shell in it
        }
    }
    let mut answer = e.ask("GET", &format!("/containers/{id}/archive?path={}", enc(dir)), None, Duration::from_secs(20))?;
    // The archive is of everything inside: only its first level is wanted, and not for ever.
    let mut tar = Tar::new((&mut answer).take(400 << 20));
    let mut all: Vec<Entry> = Vec::new();
    let until = std::time::Instant::now() + Duration::from_secs(12);
    while let Some(h) = tar.next()? {
        let inside = h.path.split_once('/').map_or("", |p| p.1).trim_end_matches('/').to_string();
        if !inside.is_empty() && !inside.contains('/') {
            all.push(Entry { name: inside, kind: h.kind, size: h.size, modified: h.modified });
        }
        if std::time::Instant::now() > until {
            break;
        }
    }
    sort(&mut all);
    Ok(all)
}

/// A file's content (following a link). None: it's bigger than `most`.
pub fn get(e: &Engine, id: &str, path: &str, most: u64) -> Result<Option<Vec<u8>>, Fail> {
    let mut path = path.to_string();
    for _ in 0..8 {
        let mut answer = e.ask("GET", &format!("/containers/{id}/archive?path={}", enc(&path)), None, Duration::from_secs(60))?;
        let mut tar = Tar::new(&mut answer);
        let Some(h) = tar.next()? else { return Err(Fail::Broken("The file isn't there".into())) };
        if h.kind == Kind::Link {
            path = if h.link.starts_with('/') { tidy(&h.link) } else { join(path.rsplit_once('/').map_or("/", |p| p.0), &h.link) };
            continue;
        }
        if h.kind != Kind::File {
            return Err(Fail::Broken("That isn't a file".into()));
        }
        if h.size > most {
            return Ok(None);
        }
        return Ok(Some(tar.body()?));
    }
    Err(Fail::Broken("The link goes in circles".into()))
}

/// Copies a file or a folder out: a file as it is, a folder as a `.tar`.
pub fn save(e: &Engine, id: &str, path: &str, folder: bool, to: &std::path::Path) -> Result<(), Fail> {
    let mut out = std::fs::File::create(to)?;
    let mut answer = e.ask("GET", &format!("/containers/{id}/archive?path={}", enc(path)), None, Duration::from_secs(120))?;
    if folder {
        std::io::copy(&mut answer, &mut out)?;
        return Ok(());
    }
    let mut tar = Tar::new(&mut answer);
    match tar.next()? {
        Some(h) if h.kind == Kind::File => {
            std::io::copy(&mut (&mut tar.from).take(h.size), &mut out)?;
            Ok(())
        }
        Some(_) => Err(Fail::Broken("That isn't a file: open what the link points to".into())),
        None => Err(Fail::Broken("The file isn't there".into())),
    }
}

/// Copies a file of this computer into a container's folder.
pub fn put(e: &Engine, id: &str, dir: &str, name: &str, body: &[u8]) -> Result<(), Fail> {
    let tar = pack(name, body);
    e.ask("PUT", &format!("/containers/{id}/archive?path={}", enc(dir)), Some(("application/x-tar", &tar)), Duration::from_secs(120)).map(|_| ())
}

// ---------------------------------------------------------------- a volume

/// Where the volume is in the helper.
pub const MOUNTED: &str = "/volume";
/// Four megabytes, with what's needed to list files.
pub const TINY: &str = "busybox:stable";

/// An image already here that can list files.
fn helper_image(e: &Engine) -> Result<Option<String>, Fail> {
    let here: Vec<String> = super::images(e)?.into_iter().flat_map(|i| i.tags).collect();
    Ok([TINY, "busybox:", "alpine:"].iter().find_map(|w| here.iter().find(|t| t.starts_with(w))).cloned())
}

/// Starts the container a volume is read through: its id, or None when an image has to be
/// downloaded for it first. It goes by itself after two hours, should this app not take it away.
pub fn open_volume(e: &Engine, volume: &str) -> Result<Option<String>, Fail> {
    let Some(image) = helper_image(e)? else { return Ok(None) };
    let made = e.tell(
        "POST",
        "/containers/create",
        Some(&json!({
            "Image": image, "Entrypoint": ["sleep"], "Cmd": ["7200"], "User": "0", "Labels": { HELPER: "volume" },
            "HostConfig": { "Binds": [format!("{volume}:{MOUNTED}:ro")], "AutoRemove": true, "NetworkMode": "none" }
        })),
        30,
    )?;
    let id = made["Id"].as_str().unwrap_or_default().to_string();
    e.tell("POST", &format!("/containers/{id}/start"), None, 30)?;
    Ok(Some(id))
}

pub fn close_volume(e: &Engine, helper: &str) {
    e.tell("DELETE", &format!("/containers/{helper}?force=1"), None, 5).ok();
}

/// Downloads an image without a sign-in. (For one's own, `docker pull` in a terminal knows it.)
pub fn download(e: &Engine, image: &str) -> Result<(), Fail> {
    let (name, tag) = image.rsplit_once(':').unwrap_or((image, "latest"));
    let mut answer = e.ask("POST", &format!("/images/create?fromImage={}&tag={}", enc(name), enc(tag)), None, Duration::from_secs(120))?;
    let mut said = String::new();
    answer.read_to_string(&mut said)?;
    match said.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find_map(|v| v["error"].as_str().map(str::to_string)) {
        Some(e) => Err(Fail::Broken(e)),
        None => Ok(()),
    }
}

// ---------------------------------------------------------------- archives

/// What a file in an archive is.
#[derive(Clone, Debug, PartialEq)]
struct Head {
    path: String,
    kind: Kind,
    size: u64,
    modified: i64,
    link: String,
}

/// Reads a `.tar` as it comes: heads one after the other, a body when it's asked for.
struct Tar<R: Read> {
    from: R,
    /// Bytes of the last file not read yet, and the padding after it.
    left: u64,
    size: u64,
}

impl<R: Read> Tar<R> {
    fn new(from: R) -> Self {
        Tar { from, left: 0, size: 0 }
    }

    fn skip(&mut self) -> std::io::Result<()> {
        let n = std::mem::take(&mut self.left);
        std::io::copy(&mut (&mut self.from).take(n), &mut std::io::sink()).map(|_| ())
    }

    fn next(&mut self) -> std::io::Result<Option<Head>> {
        self.skip()?;
        let (mut long, mut link): (Option<String>, Option<String>) = (None, None);
        loop {
            let mut h = [0u8; 512];
            match self.from.read_exact(&mut h) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
                Err(e) => return Err(e),
            }
            if h.iter().all(|b| *b == 0) {
                return Ok(None);
            }
            let words = |r: std::ops::Range<usize>| String::from_utf8_lossy(&h[r]).split('\0').next().unwrap_or_default().trim().to_string();
            // Numbers are octal text; a big one, bytes with the first bit set.
            let number = |r: std::ops::Range<usize>| if h[r.start] & 0x80 != 0 { h[r.start + 1..r.end].iter().fold(0u64, |n, b| (n << 8) | *b as u64) } else { u64::from_str_radix(&words(r), 8).unwrap_or(0) };
            self.size = number(124..136);
            self.left = self.size.div_ceil(512) * 512;
            let kind = h[156];
            // A name too long for its place comes as a file before it (GNU's way, and POSIX's).
            if matches!(kind, b'L' | b'K' | b'x' | b'g') {
                let text = String::from_utf8_lossy(&self.body()?).into_owned();
                self.skip()?;
                match kind {
                    b'L' => long = Some(text.trim_end_matches('\0').to_string()),
                    b'K' => link = Some(text.trim_end_matches('\0').to_string()),
                    b'x' => {
                        for l in text.lines().filter_map(|l| l.split_once(' ')).map(|l| l.1) {
                            match l.split_once('=') {
                                Some(("path", v)) => long = Some(v.to_string()),
                                Some(("linkpath", v)) => link = Some(v.to_string()),
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let prefix = if &h[257..262] == b"ustar" && h[262] == 0 { words(345..500) } else { String::new() };
            let name = if prefix.is_empty() { words(0..100) } else { format!("{prefix}/{}", words(0..100)) };
            return Ok(Some(Head {
                path: long.unwrap_or(name).trim_start_matches("./").to_string(),
                kind: match kind {
                    b'0' | 0 | b'7' => Kind::File,
                    b'5' => Kind::Folder,
                    b'2' => Kind::Link,
                    _ => Kind::Other,
                },
                size: self.size,
                modified: number(136..148) as i64,
                link: link.unwrap_or_else(|| words(157..257)),
            }));
        }
    }

    fn body(&mut self) -> std::io::Result<Vec<u8>> {
        let mut b = Vec::new();
        (&mut self.from).take(self.size).read_to_end(&mut b)?;
        self.left -= b.len() as u64;
        Ok(b)
    }
}

/// An archive of one file.
fn pack(name: &str, body: &[u8]) -> Vec<u8> {
    let head = |name: &[u8], kind: u8, size: usize| {
        let mut h = [0u8; 512];
        h[..name.len().min(100)].copy_from_slice(&name[..name.len().min(100)]);
        let mut put = |at: usize, s: String| h[at..at + s.len()].copy_from_slice(s.as_bytes());
        put(100, "0000644\0".into());
        put(108, "0000000\0".into());
        put(116, "0000000\0".into());
        put(124, format!("{size:011o}\0"));
        put(136, format!("{:011o}\0", chrono::Utc::now().timestamp()));
        put(148, "        ".into());
        put(257, "ustar\x0000".into());
        h[156] = kind;
        let sum: u32 = h.iter().map(|b| *b as u32).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        h
    };
    let padded = |out: &mut Vec<u8>, b: &[u8]| {
        out.extend(b);
        out.extend(vec![0u8; b.len().next_multiple_of(512) - b.len()]);
    };
    let mut out = Vec::new();
    if name.len() > 99 {
        let mut long = name.as_bytes().to_vec();
        long.push(0);
        out.extend(head(b"././@LongLink", b'L', long.len()));
        padded(&mut out, &long);
    }
    out.extend(head(name.as_bytes(), b'0', body.len()));
    padded(&mut out, body);
    out.extend([0u8; 1024]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archive_is_written_and_read_back() {
        let long = format!("{}.txt", "a long name ".repeat(12));
        for name in ["note.txt", "été.txt", long.as_str()] {
            let tar = pack(name, b"hello");
            assert_eq!(tar.len() % 512, 0);
            let mut t = Tar::new(&tar[..]);
            let h = t.next().unwrap().unwrap();
            assert_eq!((h.path.as_str(), h.kind, h.size), (name, Kind::File, 5));
            assert_eq!(t.body().unwrap(), b"hello");
            assert_eq!(t.next().unwrap(), None);
        }
        // The system's own `tar` reads it, and makes ones with folders and links.
        let dir = std::env::temp_dir().join(format!("oskl-tar-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("shop/books")).unwrap();
        std::fs::write(dir.join("shop/list.txt"), "one\n").unwrap();
        std::fs::write(dir.join("shop/books/a.txt"), "two\n").unwrap();
        assert!(crate::system::command(crate::system::TAR).arg("-cf").arg(dir.join("t.tar")).arg("-C").arg(&dir).arg("shop").status().unwrap().success());
        let bytes = std::fs::read(dir.join("t.tar")).unwrap();
        let mut t = Tar::new(&bytes[..]);
        let mut seen = Vec::new();
        while let Some(h) = t.next().unwrap() {
            if h.path.ends_with("list.txt") && !h.path.contains("._") {
                assert_eq!(t.body().unwrap(), b"one\n");
            }
            seen.push((h.path.trim_end_matches('/').to_string(), h.kind));
        }
        assert!(seen.contains(&("shop/books".into(), Kind::Folder)) && seen.contains(&("shop/books/a.txt".into(), Kind::File)), "{seen:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_folder_is_read_folders_first() {
        let l = read_list("regular file\t12\t1700000000\t./b.txt\ndirectory\t64\t1700000000\t./Zoo\nregular empty file\t0\t1\t./a b.txt\nsymbolic link\t3\t1\t./now\n");
        assert_eq!(l.iter().map(|e| (e.name.as_str(), e.kind)).collect::<Vec<_>>(), [("Zoo", Kind::Folder), ("a b.txt", Kind::File), ("b.txt", Kind::File), ("now", Kind::Link)]);
        assert_eq!(tidy("/a//b/../c/."), "/a/c");
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(join("/a", ".."), "/");
    }
}
