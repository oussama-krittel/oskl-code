//! New versions, from the repository's GitHub releases: found at launch and once a day (unless
//! switched off), installed only when asked. The release's .zip is downloaded, checked against
//! the release's own SHA256SUMS.txt, unpacked, and put in place of the app; the app then starts
//! again. Nothing here runs on the UI thread except reading the state.

use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::Command;
use std::time::Duration;

gpui::actions!(update, [CheckForUpdates]);

const REPO: &str = "oussama-krittel/oskl-code";
/// The release's file for this system.
const ZIP: &str = if cfg!(target_os = "macos") {
    "OSKL-Code-macOS.zip"
} else if cfg!(windows) {
    "OSKL-Code-Windows-x64.zip"
} else if cfg!(target_arch = "aarch64") {
    "OSKL-Code-Linux-arm64.tar.gz"
} else {
    "OSKL-Code-Linux-x64.tar.gz"
};

/// A release newer than this app.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Its notes (Markdown), and its page on GitHub.
    pub notes: String,
    pub page: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum State {
    #[default]
    Quiet,
    /// Asked by hand: being looked for.
    Checking,
    Found(Release),
    /// Being downloaded (percent), then put in place.
    Downloading(Release, u8),
    Installing(Release),
    Failed(Release, String),
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

#[cfg(test)]
thread_local! {
    /// The app tests pretend to run from.
    pub static TEST_APP: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

pub fn state() -> State {
    STATE.with(|s| s.borrow().clone())
}

pub fn set_state(state: State) {
    STATE.with(|s| *s.borrow_mut() = state);
}

/// Looks for a new version a little after launch, then once a day, while that's switched on.
pub fn watch(cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(8)).await;
        loop {
            if crate::settings::Settings::load().updates && matches!(state(), State::Quiet | State::Found(_)) {
                let found = cx.background_executor().spawn(async { latest() }).await;
                if let Ok(found) = found && matches!(state(), State::Quiet | State::Found(_)) {
                    set_state(found.map_or(State::Quiet, State::Found));
                    cx.update(|cx| cx.refresh_windows());
                }
            }
            cx.background_executor().timer(Duration::from_secs(24 * 3600)).await;
        }
    })
    .detach();
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Whether version `tag` ("v1.2.0" or "1.2.0") comes after `than`.
pub fn newer(tag: &str, than: &str) -> bool {
    let parts = |v: &str| -> Option<Vec<u64>> {
        let v = v.trim().trim_start_matches('v');
        // A pre-release ("1.2.0-beta") is never offered.
        if v.contains('-') {
            return None;
        }
        v.split('.').map(|p| p.parse().ok()).collect()
    };
    match (parts(tag), parts(than)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn agent(timeout: u64) -> ureq::Agent {
    // ureq is built with native-tls only: without saying so it picks rustls and panics on https.
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build();
    ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(Duration::from_secs(timeout))).user_agent("OSKL-Code").build().into()
}

/// The newest release, if it's newer than this app.
pub fn latest() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut res = agent(20).get(&url).header("Accept", "application/vnd.github+json").call().map_err(|e| format!("Couldn't reach GitHub: {e}"))?;
    let json: serde_json::Value = res.body_mut().read_json().map_err(|e| format!("GitHub's answer couldn't be read: {e}"))?;
    let tag = json["tag_name"].as_str().unwrap_or_default();
    if !newer(tag, current()) {
        return Ok(None);
    }
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        notes: json["body"].as_str().unwrap_or_default().to_string(),
        page: json["html_url"].as_str().unwrap_or_default().to_string(),
    }))
}

/// The checksum `sums` (a SHA256SUMS.txt) gives for `name`.
pub fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (sum, file) = l.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name).then(|| sum.trim().to_lowercase())
    })
}

/// Downloads `rel`'s app, checks it and unpacks it: the new `OSKL Code.app`, in a folder of its
/// own. `progress` gets the percent done.
pub fn fetch(rel: &Release, progress: impl Fn(u8)) -> Result<PathBuf, String> {
    if cfg!(test) {
        return Err("tests download nothing".into());
    }
    let base = format!("https://github.com/{REPO}/releases/download/v{}", rel.version);
    let dir = std::env::temp_dir().join(format!("oskl-update-{}", rel.version));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let agent = agent(600);
    let sums = agent.get(&format!("{base}/SHA256SUMS.txt")).call().and_then(|mut r| r.body_mut().read_to_string()).map_err(|e| format!("Couldn't download the release's checksums: {e}"))?;
    let want = sum_for(&sums, ZIP).ok_or("The release has no checksum for its .zip")?;
    let mut res = agent.get(&format!("{base}/{ZIP}")).call().map_err(|e| format!("Couldn't download the update: {e}"))?;
    let total = res.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    let zip = dir.join(ZIP);
    let mut file = std::fs::File::create(&zip).map_err(|e| e.to_string())?;
    let mut body = res.body_mut().with_config().limit(1 << 30).reader();
    let (mut hash, mut done, mut buf, mut said) = (Sha256::new(), 0u64, vec![0u8; 1 << 16], 0u8);
    loop {
        let n = body.read(&mut buf).map_err(|e| format!("The download stopped: {e}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if let Some(t) = total.filter(|t| *t > 0) {
            let pct = (done * 100 / t).min(100) as u8;
            if pct != said {
                said = pct;
                progress(pct);
            }
        }
    }
    drop(file);
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != want {
        return Err("The download doesn't match the release's checksum: it wasn't installed".into());
    }
    unpack(&zip, &dir, &rel.version)
}

/// The app's folder in the archive, unpacked into `dir`, if it's version `version`.
#[cfg(not(target_os = "macos"))]
fn unpack(archive: &Path, dir: &Path, version: &str) -> Result<PathBuf, String> {
    let out = dir.join("unpacked");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let ok = crate::system::command(crate::system::TAR).arg("-xf").arg(archive).arg("-C").arg(&out).status().is_ok_and(|s| s.success());
    let app = out.join(FOLDER);
    if !ok || !app.join(PROGRAM).is_file() {
        return Err("The download couldn't be unpacked".into());
    }
    if std::fs::read_to_string(app.join("VERSION")).unwrap_or_default().trim() != version {
        return Err(format!("The download isn't version {version}"));
    }
    Ok(app)
}

/// The app in `zip`, unpacked into `dir`, if it's version `version`.
#[cfg(target_os = "macos")]
fn unpack(zip: &Path, dir: &Path, version: &str) -> Result<PathBuf, String> {
    let out = dir.join("unpacked");
    let ok = Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(zip).arg(&out).status().is_ok_and(|s| s.success());
    let app = out.join("OSKL Code.app");
    if !ok || !app.join("Contents/MacOS").is_dir() {
        return Err("The download couldn't be unpacked".into());
    }
    let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap_or_default();
    if !plist.contains(&format!("<string>{version}</string>")) {
        return Err(format!("The download isn't version {version}"));
    }
    Ok(app)
}

/// The folder a Linux download holds, and the program in it (`packaging/linux/build.sh`).
#[cfg_attr(target_os = "macos", allow(dead_code))]
const FOLDER: &str = "oskl-code";
#[cfg_attr(target_os = "macos", allow(dead_code))]
const PROGRAM: &str = if cfg!(windows) { "oskl-code.exe" } else { "bin/oskl-code" };

/// Copies a folder whole.
#[cfg(windows)]
fn copy(from: &Path, to: &Path) -> bool {
    fn all(from: &Path, to: &Path) -> std::io::Result<()> {
        if from.is_dir() {
            std::fs::create_dir_all(to)?;
            for e in std::fs::read_dir(from)? {
                let e = e?;
                all(&e.path(), &to.join(e.file_name()))?;
            }
            return Ok(());
        }
        std::fs::copy(from, to).map(|_| ())
    }
    all(from, to).is_ok()
}

/// Copies an app whole, links and permissions included.
#[cfg(not(windows))]
fn copy(from: &Path, to: &Path) -> bool {
    let mut c = if cfg!(target_os = "macos") { Command::new("/usr/bin/ditto") } else { Command::new("cp") };
    if !cfg!(target_os = "macos") {
        c.arg("-a");
    }
    c.arg(from).arg(to).status().is_ok_and(|s| s.success())
}

/// The app bundle this runs from (None when run outside one, as in development).
pub fn running_app() -> Option<PathBuf> {
    #[cfg(test)]
    return TEST_APP.with(|a| a.borrow().clone());
    #[cfg(not(test))]
    app_around_exe()
}

#[cfg(not(test))]
fn app_around_exe() -> Option<PathBuf> {
    let exe = crate::system::canonical(std::env::current_exe().ok()?).ok()?;
    // Outside macOS: the folder the download holds, wherever it was put. (Installed by the
    // system's own packages there's none: they bring the updates.)
    let is_app = |p: &Path| if cfg!(target_os = "macos") { p.extension().is_some_and(|e| e == "app") } else { p.file_name().is_some_and(|n| n == FOLDER) && p.join("VERSION").is_file() };
    exe.ancestors().find(|p| is_app(p)).map(Path::to_path_buf)
}

/// Puts what is in `new` in `app`. Windows lets a running program be renamed, not replaced, and
/// not the folder it is in: each piece is copied beside the old one, then swapped in by renaming.
/// What fails is put back as it was.
#[cfg(windows)]
pub fn replace(app: &Path, new: &Path) -> Result<(), String> {
    let beside = |name: &std::ffi::OsStr, what: &str| app.join(format!(".{}.{what}", name.to_string_lossy()));
    let gone = |p: &Path| if p.is_dir() { std::fs::remove_dir_all(p).ok() } else { std::fs::remove_file(p).ok() };
    clean(app);
    let names: Vec<std::ffi::OsString> = std::fs::read_dir(new).map_err(|e| format!("Couldn't read the update: {e}"))?.flatten().map(|e| e.file_name()).collect();
    if !names.iter().all(|n| copy(&new.join(n), &beside(n, "new"))) {
        names.iter().for_each(|n| {
            gone(&beside(n, "new"));
        });
        return Err(format!("Couldn't write in {}: install the update from its page instead", app.display()));
    }
    for (i, n) in names.iter().enumerate() {
        let (now, old) = (app.join(n), beside(n, "old"));
        let moved = !now.exists() || std::fs::rename(&now, &old).is_ok();
        if moved && std::fs::rename(beside(n, "new"), &now).is_ok() {
            continue;
        }
        let e = std::io::Error::last_os_error();
        for n in &names[..=i] {
            if beside(n, "old").exists() {
                gone(&app.join(n));
                std::fs::rename(beside(n, "old"), app.join(n)).ok();
            }
        }
        names.iter().for_each(|n| {
            gone(&beside(n, "new"));
        });
        return Err(format!("Couldn't replace the app: {e}"));
    }
    clean(app);
    Ok(())
}

/// Deletes what an update left beside the app (the program it replaced was still running).
#[cfg(windows)]
pub fn clean(app: &Path) {
    for e in std::fs::read_dir(app).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.ends_with(".old") {
            if e.path().is_dir() { std::fs::remove_dir_all(e.path()).ok() } else { std::fs::remove_file(e.path()).ok() };
        }
    }
}

/// Puts `new` where `app` is: copied beside it first, then swapped in by renaming, so a failure
/// leaves the app as it was.
#[cfg(not(windows))]
pub fn replace(app: &Path, new: &Path) -> Result<(), String> {
    let parent = app.parent().ok_or("The app has no folder")?;
    let name = app.file_name().ok_or("The app has no name")?.to_string_lossy().to_string();
    let (staged, old) = (parent.join(format!(".{name}.new")), parent.join(format!(".{name}.old")));
    std::fs::remove_dir_all(&staged).ok();
    std::fs::remove_dir_all(&old).ok();
    let copied = copy(new, &staged);
    if !copied {
        std::fs::remove_dir_all(&staged).ok();
        return Err(format!("Couldn't write in {}: install the update from its page instead", parent.display()));
    }
    std::fs::rename(app, &old).map_err(|e| {
        std::fs::remove_dir_all(&staged).ok();
        format!("Couldn't replace the app: {e}")
    })?;
    if let Err(e) = std::fs::rename(&staged, app) {
        std::fs::rename(&old, app).ok();
        return Err(format!("Couldn't replace the app: {e}"));
    }
    std::fs::remove_dir_all(&old).ok();
    Ok(())
}

/// Opens `app` again once this process has quit.
#[cfg(windows)]
pub fn reopen_after_quit(app: &Path) {
    let program = app.join(PROGRAM).to_string_lossy().replace('\'', "''");
    let script = format!("Wait-Process -Id {} -ErrorAction SilentlyContinue; Start-Process -FilePath '{program}'", std::process::id());
    // (Not what the terminals of this one set for themselves: the new one would think it's in one.)
    crate::system::command("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &script]).env_remove("TERM").env_remove("COLORTERM").spawn().ok();
}

/// Opens `app` again once this process has quit.
#[cfg(not(windows))]
pub fn reopen_after_quit(app: &Path) {
    let start = if cfg!(target_os = "macos") { "/usr/bin/open \"$0\"".to_string() } else { format!("exec \"$0/{PROGRAM}\"") };
    let script = format!("while kill -0 {} 2>/dev/null; do sleep 0.2; done; {start}", std::process::id());
    // (Not what the terminals of this one set for themselves: the new one would think it's in one,
    // and not ask the shell where its programs are.)
    Command::new("/bin/sh").args(["-c", &script]).arg(app).env_remove("TERM").env_remove("COLORTERM").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().ok();
}

/// Release notes as plain lines for the card: no Markdown marks, at most `max` lines.
pub fn plain_notes(notes: &str, max: usize) -> Vec<String> {
    let link = regex::Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").expect("a fixed pattern");
    notes
        .lines()
        // How to install it is for those who don't have it.
        .take_while(|l| l.trim() != "## Install")
        .filter(|l| !l.trim_start().starts_with("!["))
        .map(|l| link.replace_all(l, "$1").into_owned())
        .map(|l| l.trim().trim_start_matches('#').trim().replace("**", "").replace('`', ""))
        .map(|l| if let Some(rest) = l.strip_prefix("- ").or(l.strip_prefix("* ")) { format!("• {rest}") } else { l })
        .filter(|l| !l.is_empty())
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_later_versions_are_offered() {
        assert!(newer("v1.0.0", "0.2.3"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(!newer("v0.2.3", "0.2.3"));
        assert!(!newer("v0.2.2", "0.2.3"));
        assert!(!newer("v2.0.0-beta", "1.0.0"), "not a pre-release");
        assert!(!newer("latest", "1.0.0"));
    }

    #[test]
    fn the_checksum_is_found_by_file_name() {
        let sums = format!("7fe2  OSKL-Code-macOS.dmg\nF034  {ZIP}\n");
        assert_eq!(sum_for(&sums, ZIP).as_deref(), Some("f034"));
        assert_eq!(sum_for(&sums, "other.zip"), None);
    }

    /// Needs the internet: that this system's certificates are found (packaging/linux/try.sh).
    #[test]
    fn github_answers_over_https() {
        if std::env::var("OSKL_NET").is_err() {
            return;
        }
        let found = agent(30).get("https://github.com").call().map(|r| r.status().as_u16()).map_err(|e| e.to_string());
        assert_eq!(found, Ok(200));
    }

    #[test]
    fn notes_read_plainly() {
        assert_eq!(plain_notes("## New\n\n- **Fast** start\n- `x` key\n", 5), ["New", "• Fast start", "• x key"]);
        assert_eq!(plain_notes("All of it: [the docs](https://example.com/).\n![pic](a.png)\n## Install\nDownload it", 9), ["All of it: the docs."]);
    }

    #[test]
    fn the_app_is_swapped_whole_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("oskl-swap-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let (app, new) = (dir.join("Apps/OSKL Code.app"), dir.join("new/OSKL Code.app"));
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(app.join("Contents/MacOS/oskl-code"), "old").unwrap();
        std::fs::create_dir_all(new.join("Contents/MacOS")).unwrap();
        std::fs::write(new.join("Contents/MacOS/oskl-code"), "new").unwrap();
        replace(&app, &new).unwrap();
        assert_eq!(std::fs::read_to_string(app.join("Contents/MacOS/oskl-code")).unwrap(), "new");
        assert_eq!(std::fs::read_dir(dir.join("Apps")).unwrap().count(), 1, "nothing left beside it");
        // Nothing to copy: the app stays as it was.
        assert!(replace(&app, &dir.join("missing.app")).is_err());
        assert_eq!(std::fs::read_to_string(app.join("Contents/MacOS/oskl-code")).unwrap(), "new");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_download_of_another_version_is_refused() {
        let dir = std::env::temp_dir().join(format!("oskl-untar-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let app = dir.join("src/oskl-code");
        std::fs::create_dir_all(app.join(PROGRAM).parent().unwrap()).unwrap();
        std::fs::write(app.join(PROGRAM), "").unwrap();
        std::fs::write(app.join("VERSION"), "1.0.1\n").unwrap();
        let tar = dir.join("a.tar.gz");
        assert!(crate::system::command(crate::system::TAR).arg("-czf").arg(&tar).arg("-C").arg(dir.join("src")).arg("oskl-code").status().unwrap().success());
        assert!(unpack(&tar, &dir.join("one"), "1.0.1").is_ok());
        assert!(unpack(&tar, &dir.join("two"), "1.0.2").is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_unpacked_app_of_another_version_is_refused() {
        let dir = std::env::temp_dir().join(format!("oskl-unpack-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let app = dir.join("src/OSKL Code.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(app.join("Contents/Info.plist"), "<key>CFBundleShortVersionString</key><string>1.0.1</string>").unwrap();
        let zip = dir.join("a.zip");
        assert!(Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&app).arg(&zip).status().unwrap().success());
        assert!(unpack(&zip, &dir.join("one"), "1.0.1").is_ok());
        assert!(unpack(&zip, &dir.join("two"), "1.0.2").is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
