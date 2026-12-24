//! The repository the synced things are in, reached through `git` alone: a bare copy beside the
//! settings, read and written without ever checking files out (a note's name may be one this
//! system can't have).

use super::Fail;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BRANCH: &str = "refs/heads/main";
const THEIRS: &str = "refs/remotes/origin/main";
const OURS: &str = "refs/heads/ours";
const NOWHERE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

pub struct Remote {
    /// The bare copy.
    dir: PathBuf,
    url: String,
    /// Sign in the way the GitHub CLI is signed in.
    gh: bool,
}

/// What git said, as something to tell and act on.
fn why(err: &str) -> Fail {
    let low = err.to_lowercase();
    let has = |all: &[&str]| all.iter().any(|w| low.contains(w));
    if has(&["non-fast-forward", "fetch first", "[rejected]", "cannot lock ref", "[remote rejected] ours -> main (failed", "stale info"]) {
        Fail::Again
    } else if has(&["could not resolve", "couldn't resolve", "couldn't connect", "could not connect", "failed to connect", "connection refused", "connection timed out", "operation timed out", "timed out", "network is unreachable", "no route to host", "connection reset", "operation too slow", "temporary failure in name", "the remote end hung up", "network is down"]) {
        Fail::Offline
    } else if has(&["authentication failed", "could not read username", "could not read password", "permission denied", "terminal prompts disabled", "invalid credentials", "invalid username", "host key verification failed", "error: 401", "error: 403", "gh auth login"]) {
        Fail::SignedOut
    } else if has(&["repository not found", "does not appear to be a git repository", "not found", "error: 404", "does not exist"]) {
        Fail::Gone
    } else {
        Fail::Other(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Git stopped without saying why").trim().trim_start_matches("fatal: ").to_string())
    }
}

/// `git`, asking nothing: what it would ask is an error here.
fn quiet_git() -> Command {
    let mut c = crate::tools::command(crate::git::program());
    c.env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never").env("SSH_ASKPASS_REQUIRE", "never");
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_ASKPASS", "SSH_ASKPASS", "GIT_OBJECT_DIRECTORY", "GIT_NAMESPACE"] {
        c.env_remove(v);
    }
    let hooks = format!("core.hooksPath={NOWHERE}");
    c.args(["-c", &hooks, "-c", "core.askPass=", "-c", "http.lowSpeedLimit=500", "-c", "http.lowSpeedTime=30", "-c", "push.gpgSign=false", "-c", "color.ui=false"]);
    c
}

fn run(mut c: Command, input: Option<Vec<u8>>) -> Result<Vec<u8>, Fail> {
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { Fail::NoGit } else { Fail::Other(e.to_string()) })?;
    // Written beside the reading: a full pipe on either side would stop both.
    let writer = input.zip(child.stdin.take()).map(|(bytes, mut to)| std::thread::spawn(move || to.write_all(&bytes)));
    let out = child.wait_with_output().map_err(|e| Fail::Other(e.to_string()))?;
    if let Some(w) = writer {
        w.join().ok();
    }
    if out.status.success() { Ok(out.stdout) } else { Err(why(&String::from_utf8_lossy(&out.stderr))) }
}

/// An address git can be given: not one it would read as an option or as a program to run.
pub fn good_address(url: &str) -> bool {
    let u = url.trim();
    !u.is_empty() && !u.starts_with('-') && !u.contains("::") && !u.contains(char::is_control)
}

/// The web address a repository can be read at without signing in, if it has one.
pub fn web_address(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    if let Some(rest) = url.strip_prefix("https://").or(url.strip_prefix("http://")) {
        // (Without a name and password written in it.)
        let (host, path) = rest.split_once('/')?;
        return Some(format!("https://{}/{path}", host.rsplit('@').next()?));
    }
    if let Some(rest) = url.strip_prefix("ssh://") {
        let (host, path) = rest.split_once('/')?;
        return Some(format!("https://{}/{path}", host.rsplit('@').next()?.split(':').next()?));
    }
    // git@github.com:owner/repo (not C:\folder, nor /a/path).
    let (host, path) = url.split_once(':')?;
    (host.contains('@') && !host.contains('/')).then(|| format!("https://{}/{path}", host.rsplit('@').next().unwrap_or(host)))
}

/// Whether anybody can read the repository. What can't be asked (offline, no web address) isn't
/// known to be: false.
pub fn is_public(url: &str, scratch: &Path) -> bool {
    let Some(web) = web_address(url) else { return false };
    let mut c = quiet_git();
    // With none of this person's settings, sign-ins or `.netrc`: what a stranger gets.
    c.env("GIT_CONFIG_GLOBAL", NOWHERE).env("GIT_CONFIG_NOSYSTEM", "1").env("HOME", scratch).env("USERPROFILE", scratch).env_remove("XDG_CONFIG_HOME");
    c.current_dir(scratch).args(["-c", "credential.helper=", "ls-remote", "--heads", &web]);
    run(c, None).is_ok()
}

impl Remote {
    pub fn new(dir: PathBuf, url: &str, gh: bool) -> Remote {
        Remote { dir, url: url.trim().to_string(), gh }
    }

    fn git(&self, args: &[&str]) -> Command {
        let mut c = quiet_git();
        c.current_dir(&self.dir);
        if self.gh {
            // Only the CLI's sign-in: another account kept by the system isn't tried.
            let gh = crate::git::gh::gh_bin();
            let helper = format!("credential.helper=!\"{}\" auth git-credential", gh.to_string_lossy().replace('\\', "/"));
            c.args(["-c", "credential.helper=", "-c", &helper]);
        }
        // Keys only: never a question in a terminal the app was started from.
        if std::env::var_os("GIT_SSH_COMMAND").is_none() && std::env::var_os("GIT_SSH").is_none() {
            c.env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes -oConnectTimeout=15");
        }
        c.arg("--git-dir").arg(&self.dir).args(args);
        c
    }

    fn ask(&self, args: &[&str]) -> Result<Vec<u8>, Fail> {
        run(self.git(args), None)
    }

    fn sha(&self, name: &str) -> Option<String> {
        self.ask(&["rev-parse", "--verify", "-q", name]).ok().map(|o| String::from_utf8_lossy(&o).trim().to_string()).filter(|s| !s.is_empty())
    }

    /// The newest commit there (None: nothing in it yet), brought here.
    pub fn fetch(&self) -> Result<Option<String>, Fail> {
        if !self.dir.join("HEAD").is_file() {
            std::fs::create_dir_all(&self.dir).map_err(|e| Fail::Other(e.to_string()))?;
            let mut c = quiet_git();
            c.args(["init", "-q", "--bare"]).arg(&self.dir);
            run(c, None)?;
        }
        let said = String::from_utf8_lossy(&self.ask(&["ls-remote", &self.url, BRANCH])?).into_owned();
        let Some(there) = said.split_whitespace().next().map(str::to_string) else { return Ok(None) };
        if self.sha(THEIRS).as_deref() != Some(&there) {
            self.ask(&["fetch", "-q", "--depth", "1", "--no-tags", "--no-write-fetch-head", &self.url, &format!("+{BRANCH}:{THEIRS}")])?;
        }
        Ok(self.sha(THEIRS))
    }

    /// Every file of a commit: its path and its id.
    pub fn tree(&self, sha: &str) -> Result<BTreeMap<String, String>, Fail> {
        let out = self.ask(&["ls-tree", "-r", "-z", sha])?;
        Ok(out
            .split(|b| *b == 0)
            .filter_map(|l| {
                let l = std::str::from_utf8(l).ok()?;
                let (meta, path) = l.split_once('\t')?;
                let mut m = meta.split(' ');
                // Files only: no links, no repositories inside.
                let (mode, _, id) = (m.next()?, m.next()?, m.next()?);
                matches!(mode, "100644" | "100755").then(|| (path.to_string(), id.to_string()))
            })
            .collect())
    }

    /// The contents of files, by their ids.
    pub fn read(&self, ids: &[String]) -> Result<BTreeMap<String, Vec<u8>>, Fail> {
        let mut out = BTreeMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        let all = run(self.git(&["cat-file", "--batch"]), Some((ids.join("\n") + "\n").into_bytes()))?;
        let broken = || Fail::Other("Git's answer couldn't be read".into());
        let mut rest = &all[..];
        while !rest.is_empty() {
            let end = rest.iter().position(|b| *b == b'\n').ok_or_else(broken)?;
            let head = String::from_utf8_lossy(&rest[..end]).into_owned();
            let (Some(id), Some(size)) = (head.split(' ').next(), head.rsplit(' ').next().and_then(|n| n.parse::<usize>().ok())) else { return Err(broken()) };
            let body = rest.get(end + 1..end + 1 + size).ok_or_else(broken)?;
            out.insert(id.to_string(), body.to_vec());
            rest = rest.get(end + 2 + size..).unwrap_or_default();
        }
        Ok(out)
    }

    /// A commit on top of `on` with these files written (or, with None, gone), sent. `Again` when
    /// another device was first.
    pub fn send(&self, on: Option<&str>, files: &BTreeMap<String, Option<Vec<u8>>>, say: &str) -> Result<(), Fail> {
        let mut s: Vec<u8> = Vec::new();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let quoted = |p: &str| format!("\"{}\"", p.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"));
        s.extend(format!("feature done\ncommit {OURS}\ncommitter OSKL Code <sync@oskl.invalid> {now} +0000\ndata {}\n{say}\n", say.len()).bytes());
        if let Some(sha) = on {
            s.extend(format!("from {sha}\n").bytes());
        }
        for (path, body) in files.iter().filter(|(_, b)| b.is_none()).chain(files.iter().filter(|(_, b)| b.is_some())) {
            match body {
                None => s.extend(format!("D {}\n", quoted(path)).bytes()),
                Some(b) => {
                    s.extend(format!("M 100644 inline {}\ndata {}\n", quoted(path), b.len()).bytes());
                    s.extend(b);
                    s.push(b'\n');
                }
            }
        }
        s.extend(b"done\n");
        self.ask(&["update-ref", "-d", OURS]).ok();
        run(self.git(&["fast-import", "--quiet", "--force"]), Some(s))?;
        self.ask(&["push", "-q", &self.url, &format!("{OURS}:{BRANCH}")])?;
        if let Some(sha) = self.sha(OURS) {
            self.ask(&["update-ref", THEIRS, &sha])?;
        }
        Ok(())
    }
}

/// `git merge-file`: what changed from `base` in both, or None when they changed the same lines.
pub fn merge_text(scratch: &Path, mine: &[u8], base: &[u8], theirs: &[u8]) -> Option<Vec<u8>> {
    std::fs::create_dir_all(scratch).ok()?;
    let files = [("mine", mine), ("base", base), ("theirs", theirs)].map(|(n, b)| (scratch.join(n), b));
    for (p, b) in &files {
        std::fs::write(p, b).ok()?;
    }
    let mut c = quiet_git();
    c.current_dir(scratch).args(["merge-file", "-p", "-q"]).args(files.iter().map(|f| &f.0)).stdin(Stdio::null());
    let out = c.output().ok()?;
    for (p, _) in &files {
        std::fs::remove_file(p).ok();
    }
    out.status.success().then_some(out.stdout)
}

/// A project's own address, the same on every device whichever way it was cloned
/// (`github.com/owner/repo`), with the folder inside the repository when it's part of one.
pub fn project_address(root: &Path) -> Option<String> {
    let ask = |args: &[&str]| {
        let mut c = quiet_git();
        c.current_dir(root).args(args);
        run(c, None).ok().map(|o| String::from_utf8_lossy(&o).trim().to_string())
    };
    let url = ask(&["config", "--get", "remote.origin.url"]).filter(|u| !u.is_empty())?;
    let web = web_address(&url)?;
    let mut at = web.trim_start_matches("https://").trim_end_matches('/').trim_end_matches(".git").to_lowercase();
    let inside = ask(&["rev-parse", "--show-prefix"]).unwrap_or_default();
    if !inside.is_empty() {
        at.push('/');
        at.push_str(inside.trim_end_matches('/'));
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_told_apart() {
        for u in ["https://github.com/sam/shelf.git", "git@github.com:sam/shelf.git", "ssh://git@github.com:22/sam/shelf.git", "https://sam:pw@github.com/sam/shelf.git"] {
            assert_eq!(web_address(u).as_deref(), Some("https://github.com/sam/shelf.git"), "{u}");
        }
        for u in ["/srv/shelf.git", r"C:\shelf.git", "../shelf"] {
            assert_eq!(web_address(u), None, "{u}");
        }
        assert!(good_address("git@github.com:sam/shelf.git"));
        for u in ["", "--upload-pack=x", "ext::sh -c x"] {
            assert!(!good_address(u), "{u}");
        }
    }

    #[test]
    fn what_git_says_is_understood() {
        assert_eq!(why("fatal: unable to access 'https://x/': Could not resolve host: x"), Fail::Offline);
        assert_eq!(why("fatal: could not read Username for 'https://github.com': terminal prompts disabled"), Fail::SignedOut);
        assert_eq!(why("remote: Repository not found.\nfatal: repository 'https://x/' not found"), Fail::Gone);
        assert_eq!(why(" ! [rejected]        ours -> main (fetch first)"), Fail::Again);
        assert_eq!(why("fatal: something new\n"), Fail::Other("something new".into()));
    }
}
