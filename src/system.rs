//! What each system does its own way: opening a file or an address with its default app, showing
//! files in the file manager, asking about a process. The rest of the app calls these and knows
//! no system's programs.

use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
#[path = "system_windows.rs"]
pub mod windows;

/// A program to run. On Windows without the console window it would open for itself.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// A path with its links followed and `..` gone. Windows answers in a form (`\\?\C:\…`) many
/// programs, Git among them, don't take: it is given back as people write it.
pub fn canonical(p: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    let full = p.as_ref().canonicalize()?;
    Ok(if cfg!(windows) { plain_path(full) } else { full })
}

/// `\\?\C:\a` as `C:\a`, `\\?\UNC\server\share` as `\\server\share`; too long for that, as it was.
fn plain_path(p: PathBuf) -> PathBuf {
    const MOST: usize = 260;
    let Some(s) = p.to_str() else { return p };
    let plain = match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.len() >= MOST => return p,
        Some(rest) => match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
            None => return p,
        },
        None => return p,
    };
    PathBuf::from(plain)
}

/// A path inside a project as Git and the app write it: with `/`, on every system.
pub fn slashed(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { s.replace('\\', "/") } else { s.into_owned() }
}

/// What stands between a path's folders: Windows takes both.
pub const SEPARATORS: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };

/// `path:12:3 …` as the path and what follows its first colon (none: ""). A drive's own colon
/// (`C:\a.rs:12`) is part of the path.
pub fn split_place(s: &str) -> (&str, &str) {
    let b = s.as_bytes();
    let drive = if b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\') { 2 } else { 0 };
    match s[drive..].find(':') {
        Some(i) => (&s[..drive + i], &s[drive + i + 1..]),
        None => (s, ""),
    }
}

/// How to install a missing tool, for a message: Homebrew's command on a Mac, its name elsewhere.
pub fn to_install(tool: &str, brew: &str) -> String {
    if cfg!(target_os = "macos") { format!("brew install {brew}") } else { format!("{tool}, somewhere on your PATH") }
}

/// Only this user can read the file these options make. (On Windows the user's own folder,
/// where the app's files are, already keeps others out.)
pub fn private(options: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Whether a file is marked as one to run (Windows has no such mark: None).
pub fn marked_to_run(file: &std::fs::Metadata) -> Option<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(file.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        None
    }
}

/// The user's folder under the name the app and the tools it runs look for. Windows calls it
/// `USERPROFILE`: said once, at the start, before any thread.
pub fn name_home() {
    if cfg!(windows) && std::env::var_os("HOME").is_none_or(|h| h.is_empty()) {
        // Git's own order, so both read the same settings.
        let drive = std::env::var("HOMEDRIVE").ok().zip(std::env::var("HOMEPATH").ok()).map(|(d, p)| d + &p).filter(|p| Path::new(p).is_dir());
        if let Some(home) = drive.or_else(|| std::env::var("USERPROFILE").ok()) {
            unsafe { std::env::set_var("HOME", home) };
        }
    }
}

/// The program that opens a file or an address with its default app.
#[cfg(target_os = "macos")]
const OPEN: &str = "open";
#[cfg(target_os = "linux")]
const OPEN: &str = "xdg-open";

/// Opens a file or an address with its default app, without waiting for it.
pub fn open(target: impl AsRef<std::ffi::OsStr>) -> std::io::Result<()> {
    #[cfg(windows)]
    return windows::open(target.as_ref()).map_err(std::io::Error::other);
    #[cfg(not(windows))]
    Command::new(OPEN).arg(target).spawn().map(|_| ())
}

/// Opens a file with its default app, or says why it can't (waits: not on the main thread).
#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
pub fn open_and_wait(path: &Path) -> Result<(), String> {
    windows::open(path.as_os_str())
}

/// Opens a file with its default app, or says why it can't (waits: not on the main thread).
#[cfg(not(windows))]
#[cfg_attr(test, allow(dead_code))]
pub fn open_and_wait(path: &Path) -> Result<(), String> {
    let out = Command::new(OPEN).arg(path).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    #[cfg(target_os = "macos")]
    if said.contains("No application") {
        return Err("no app is set to open this kind of file (Finder: Get Info, Open with)".into());
    }
    // xdg-open's own: 3 is a missing tool, 4 a failed action.
    #[cfg(target_os = "linux")]
    if matches!(out.status.code(), Some(3 | 4)) {
        return Err("no app is set to open this kind of file".into());
    }
    Err(said.lines().next().unwrap_or(if cfg!(target_os = "macos") { "macOS refused" } else { "the system refused" }).to_string())
}

/// Shows files selected in the file manager.
#[cfg(target_os = "macos")]
pub fn reveal(paths: &[PathBuf]) -> std::io::Result<()> {
    Command::new(OPEN).arg("-R").args(paths).spawn().map(|_| ())
}

/// Shows files selected in the file manager; their folder, where it can't select.
#[cfg(target_os = "linux")]
pub fn reveal(paths: &[PathBuf]) -> std::io::Result<()> {
    let list: Vec<String> = paths.iter().map(|p| format!("'{}'", file_url(p))).collect();
    let shown = Command::new("gdbus")
        .args(["call", "--session", "--dest", "org.freedesktop.FileManager1", "--object-path", "/org/freedesktop/FileManager1"])
        .args(["--method", "org.freedesktop.FileManager1.ShowItems", &format!("[{}]", list.join(",")), ""])
        .output()
        .is_ok_and(|o| o.status.success());
    match paths.first() {
        Some(p) if !shown => open(p.parent().unwrap_or(p)),
        _ => Ok(()),
    }
}

#[cfg(windows)]
pub use windows::{folder_of, has_children, reveal, running};

/// `file://` and the path, with everything but plain letters escaped.
pub fn file_url(p: &Path) -> String {
    // On Windows the drive comes after a slash of its own.
    let path = slashed(p);
    let mut out = String::from(if path.starts_with('/') { "file://" } else { "file:///" });
    for b in path.as_bytes() {
        match b {
            b'/' | b'.' | b'-' | b'_' | b'~' | b':' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Whether a process is still running.
#[cfg(unix)]
pub fn running(pid: u32) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    i32::try_from(pid).is_ok_and(|p| p > 0 && unsafe { kill(p, 0) } == 0)
}

/// Whether a process has started others that haven't ended.
#[cfg(target_os = "macos")]
pub fn has_children(pid: u32) -> bool {
    Command::new("/usr/bin/pgrep").args(["-P", &pid.to_string()]).output().is_ok_and(|o| !o.stdout.is_empty())
}

/// Whether a process has started others that haven't ended.
#[cfg(target_os = "linux")]
pub fn has_children(pid: u32) -> bool {
    let Ok(all) = std::fs::read_dir("/proc") else { return false };
    all.flatten().filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())).filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok()).any(|s| parent(&s) == Some(pid))
}

/// The parent in a line of `/proc/<pid>/stat`: after the program's name, which can hold anything.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn parent(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// The folder a process is in now. Asked of macOS directly (`proc_pidinfo`), never `lsof`.
#[cfg(target_os = "macos")]
pub fn folder_of(pid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut std::ffi::c_void, size: i32) -> i32;
    }
    // PROC_PIDVNODEPATHINFO fills a `proc_vnodepathinfo`: the current folder's vnode info (152
    // bytes) and path (1024), then the root folder's.
    const FLAVOR: i32 = 9;
    const SIZE: usize = 2352;
    const PATH_AT: usize = 152;
    let mut buf = [0u8; SIZE];
    let got = unsafe { proc_pidinfo(pid as i32, FLAVOR, 0, buf.as_mut_ptr().cast(), SIZE as i32) };
    if got < (PATH_AT + 1) as i32 {
        return None;
    }
    let path = &buf[PATH_AT..PATH_AT + 1024];
    let end = path.iter().position(|b| *b == 0).filter(|e| *e > 0)?;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&path[..end])))
}

/// The folder a process is in now.
#[cfg(target_os = "linux")]
pub fn folder_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// `tar`: Windows has one of its own (Git's, which may come first on PATH, reads no ZIPs).
pub const TAR: &str = if cfg!(windows) { r"C:\Windows\System32\tar.exe" } else { "tar" };

/// The shell to use when `$SHELL` doesn't say.
pub const SHELL: &str = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" };

/// Where files that can be made again are kept: `~/Library/Caches/<name>`, or
/// `$XDG_CACHE_HOME/<name>` (`~/.cache` by default), or `%LOCALAPPDATA%\<name>\cache`.
pub fn caches(name: &str) -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(windows) {
        let all = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).or_else(|| Some(home()?.join("AppData/Local")))?;
        return Some(all.join(name).join("cache"));
    }
    let all = if cfg!(target_os = "macos") {
        home()?.join("Library/Caches")
    } else {
        std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| Some(home()?.join(".cache")))?
    };
    Some(all.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_says_its_folder_and_whether_it_runs_others() {
        let here = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(folder_of(std::process::id()).and_then(|p| p.canonicalize().ok()), Some(here));
        assert_eq!(folder_of(u32::MAX - 1), None);
        let mut child = if cfg!(windows) { command("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn() } else { command("sleep").arg("30").spawn() }.unwrap();
        assert!(has_children(std::process::id()));
        assert!(!has_children(child.id()));
        child.kill().ok();
        child.wait().ok();
    }

    #[test]
    fn names_with_anything_in_them_are_read() {
        #[cfg(unix)]
        assert_eq!(parent("4120 (a) b (c)) S 977 4120 4120 0 -1"), Some(977));
        #[cfg(unix)]
        assert_eq!(parent("nothing"), None);
        assert_eq!(file_url(Path::new("/tmp/it's a é.md")), "file:///tmp/it%27s%20a%20%C3%A9.md");
    }

    #[test]
    fn windows_paths_read_as_people_write_them() {
        assert_eq!(split_place(r"C:\shop\a.rs:12:3"), (r"C:\shop\a.rs", "12:3"));
        assert_eq!(split_place("src/a.rs:12"), ("src/a.rs", "12"));
        assert_eq!(split_place("a:12"), ("a", "12"));
        assert_eq!(split_place(r"C:\shop\a.rs"), (r"C:\shop\a.rs", ""));
        let plain = |s: &str| plain_path(PathBuf::from(s)).to_string_lossy().into_owned();
        assert_eq!(plain(r"\\?\C:\shop\a.rs"), r"C:\shop\a.rs");
        assert_eq!(plain(r"\\?\UNC\server\share\a"), r"\\server\share\a");
        assert_eq!(plain("/shop/a.rs"), "/shop/a.rs");
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(plain(&long), long, "too long for the plain form");
        #[cfg(windows)]
        assert_eq!(file_url(Path::new(r"C:\shop\a b.md")), "file:///C:/shop/a%20b.md");
    }
}
