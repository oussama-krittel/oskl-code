//! What each system does its own way: opening a file or an address with its default app, showing
//! files in the file manager, asking about a process. The rest of the app calls these and knows
//! no system's programs.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The program that opens a file or an address with its default app.
#[cfg(target_os = "macos")]
const OPEN: &str = "open";
#[cfg(not(target_os = "macos"))]
const OPEN: &str = "xdg-open";

/// Opens a file or an address with its default app, without waiting for it.
pub fn open(target: impl AsRef<std::ffi::OsStr>) -> std::io::Result<()> {
    Command::new(OPEN).arg(target).spawn().map(|_| ())
}

/// Opens a file with its default app, or says why it can't (waits: not on the main thread).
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
    #[cfg(not(target_os = "macos"))]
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
#[cfg(not(target_os = "macos"))]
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

/// `file://` and the path, with everything but plain letters escaped.
#[cfg(any(test, not(target_os = "macos")))]
pub fn file_url(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for b in p.as_os_str().as_bytes() {
        match b {
            b'/' | b'.' | b'-' | b'_' | b'~' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Whether a process has started others that haven't ended.
#[cfg(target_os = "macos")]
pub fn has_children(pid: u32) -> bool {
    Command::new("/usr/bin/pgrep").args(["-P", &pid.to_string()]).output().is_ok_and(|o| !o.stdout.is_empty())
}

/// Whether a process has started others that haven't ended.
#[cfg(not(target_os = "macos"))]
pub fn has_children(pid: u32) -> bool {
    let Ok(all) = std::fs::read_dir("/proc") else { return false };
    all.flatten().filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())).filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok()).any(|s| parent(&s) == Some(pid))
}

/// The parent in a line of `/proc/<pid>/stat`: after the program's name, which can hold anything.
#[cfg(any(test, not(target_os = "macos")))]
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
#[cfg(not(target_os = "macos"))]
pub fn folder_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// The shell to use when `$SHELL` doesn't say.
pub const SHELL: &str = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" };

/// Where files that can be made again are kept: `~/Library/Caches/<name>`, or
/// `$XDG_CACHE_HOME/<name>` (`~/.cache` by default).
pub fn caches(name: &str) -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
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
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        assert!(has_children(std::process::id()));
        assert!(!has_children(child.id()));
        child.kill().ok();
        child.wait().ok();
    }

    #[test]
    fn names_with_anything_in_them_are_read() {
        assert_eq!(parent("4120 (a) b (c)) S 977 4120 4120 0 -1"), Some(977));
        assert_eq!(parent("nothing"), None);
        assert_eq!(file_url(Path::new("/tmp/it's a é.md")), "file:///tmp/it%27s%20a%20%C3%A9.md");
    }
}
