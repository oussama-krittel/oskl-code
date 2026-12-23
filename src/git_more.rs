//! Smaller git features the menus build on: stale branches, stash and switch, `.gitignore`,
//! co-authors, committing straight to the default branch, and bisect.

use super::*;
use std::collections::HashSet;

// ---------------------------------------------------------------- clean up branches

/// A local branch that can probably go.
#[derive(Clone, Debug, PartialEq)]
pub struct Stale {
    pub name: String,
    /// Everything on it is in the default branch (so deleting loses nothing).
    pub merged: bool,
    /// Its upstream was deleted on the remote.
    pub gone: bool,
}

/// The default branch's name, and the local branches merged into it or whose upstream is gone:
/// never the current one, the default one, or one checked out in another worktree. A branch just
/// made from the default one (same tip, no upstream) isn't listed: nothing was done on it yet.
pub fn stale_branches(root: &Path, local: &[Branch]) -> (Option<String>, Vec<Stale>) {
    let default = default_branch(root, &remotes(root));
    let tips: HashMap<String, String> = run(root, &["for-each-ref", "--format=%(refname:short)%1f%(objectname)", "refs/heads"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\x1f').map(|(n, s)| (n.to_string(), s.to_string())))
        .collect();
    let merged: HashSet<String> = default
        .as_ref()
        .and_then(|d| run(root, &["for-each-ref", &format!("--merged=refs/heads/{d}"), "--format=%(refname:short)", "refs/heads"]).ok())
        .map(|s| s.lines().map(String::from).collect())
        .unwrap_or_default();
    let busy: HashSet<String> = parse_worktrees(&run(root, &["worktree", "list", "--porcelain"]).unwrap_or_default()).into_iter().filter_map(|w| w.branch).collect();
    let default_tip = default.as_ref().and_then(|d| tips.get(d));
    let stale = local
        .iter()
        .filter(|b| !b.head && Some(&b.name) != default.as_ref() && !busy.contains(&b.name))
        .filter_map(|b| {
            let is_merged = merged.contains(&b.name);
            let fresh = b.upstream.is_none() && tips.get(&b.name) == default_tip;
            ((is_merged && !fresh) || b.gone).then(|| Stale { name: b.name.clone(), merged: is_merged, gone: b.gone })
        })
        .collect();
    (default, stale)
}

// ---------------------------------------------------------------- stash and switch

/// A `git switch` / `git checkout` of a branch that git refused because of local changes.
pub fn switch_blocked(args: &[String], output: &str) -> bool {
    let switching = matches!(args.first().map(String::as_str), Some("switch" | "checkout"));
    let forced = args.iter().any(|a| matches!(a.as_str(), "-c" | "-C" | "-b" | "-B" | "-f" | "--force" | "--discard-changes" | "--merge" | "--" | "--create" | "--force-create"));
    switching && !forced && (output.contains("would be overwritten") || output.contains("commit your changes or stash"))
}

/// Puts the local changes (untracked files too) in a stash, runs `args` (a switch), and takes
/// them out again on the new branch. If the switch still fails the changes come straight back.
pub fn stash_switch(root: &Path, args: &[String]) -> Result<String> {
    let target = args.last().map(String::as_str).unwrap_or("the branch");
    let top = || run(root, &["rev-parse", "-q", "--verify", "refs/stash"]).ok();
    let before = top();
    run(root, &["stash", "push", "--include-untracked", "-m", &format!("Before switching to {target}")])?;
    let stashed = top() != before;
    let (ok, text) = run_user(root, args);
    if !ok {
        if stashed {
            run(root, &["stash", "pop"]).ok();
        }
        bail!("{}", text.trim());
    }
    if stashed && let Err(e) = run(root, &["stash", "pop"]) {
        bail!("Switched to {target}, but your changes didn't apply cleanly ({}). They are still in the stash", e.to_string().lines().next().unwrap_or(""));
    }
    Ok(format!("Switched to {target}{}", if stashed { " with your changes" } else { "" }))
}

// ---------------------------------------------------------------- .gitignore

/// The line for `.gitignore`: anchored at the top, special characters escaped, a folder with its slash.
pub fn ignore_line(path: &str, dir: bool) -> String {
    let mut line = String::from("/");
    for c in path.chars() {
        if matches!(c, '\\' | '*' | '?' | '[' | ']' | '#' | '!') {
            line.push('\\');
        }
        line.push(c);
    }
    if dir {
        line.push('/');
    }
    line
}

/// Adds `path` to the repository's top `.gitignore` (made if missing).
pub fn ignore(root: &Path, path: &str) -> Result<String> {
    let line = ignore_line(path, root.join(path).is_dir());
    let file = root.join(".gitignore");
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    if old.lines().any(|l| l.trim() == line) {
        return Ok(format!("{line} is already in .gitignore"));
    }
    let sep = if old.is_empty() || old.ends_with('\n') { "" } else { "\n" };
    std::fs::write(&file, format!("{old}{sep}{line}\n"))?;
    Ok(format!("Added {line} to .gitignore"))
}

// ---------------------------------------------------------------- co-authors

/// People who wrote commits here (name, email), the most active first.
pub fn authors(root: &Path) -> Vec<(String, String)> {
    let out = run(root, &["log", "-n5000", "--format=%aN%x1f%aE"]).unwrap_or_default();
    let mut count: HashMap<(String, String), usize> = HashMap::new();
    for l in out.lines() {
        if let Some((n, e)) = l.split_once('\x1f') {
            *count.entry((n.to_string(), e.to_string())).or_default() += 1;
        }
    }
    let mut v: Vec<_> = count.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().map(|(a, _)| a).collect()
}

/// The commit box's suggestions: `@` at the start of a line, then part of a name or email, offers
/// "Co-authored-by: Name <email>" lines (not for `me`).
pub fn coauthor_items(authors: &[(String, String)], me: Option<&str>, before: &str) -> Option<(String, Vec<crate::complete::Item>)> {
    let q = before.strip_prefix('@')?.to_lowercase();
    let items: Vec<_> = authors
        .iter()
        .filter(|(n, e)| Some(e.as_str()) != me && (n.to_lowercase().contains(&q) || e.to_lowercase().contains(&q)))
        .take(8)
        .map(|(n, e)| crate::complete::Item { label: format!("Co-authored-by: {n} <{e}>"), kind: crate::complete::Kind::Word, suffix: "", back: 0 })
        .collect();
    Some((before.to_string(), items))
}

/// The commit box's `@` suggestions for the repository in use (read from its log the first time).
pub struct CoAuthors {
    pub root: PathBuf,
    pub me: Option<String>,
    loaded: Option<PathBuf>,
    list: Vec<(String, String)>,
}

impl CoAuthors {
    pub fn new(root: PathBuf, me: Option<String>) -> Self {
        Self { root, me, loaded: None, list: Vec::new() }
    }

    /// For `Editor::suggest`.
    pub fn suggest(&mut self, before: &str) -> Option<(String, Vec<crate::complete::Item>)> {
        if !before.starts_with('@') || self.root.as_os_str().is_empty() {
            return None;
        }
        if self.loaded.as_ref() != Some(&self.root) {
            self.list = authors(&self.root);
            self.loaded = Some(self.root.clone());
        }
        coauthor_items(&self.list, self.me.as_deref(), before)
    }

    /// The editor's hook for these suggestions.
    pub fn hook(this: &std::rc::Rc<std::cell::RefCell<Self>>) -> std::rc::Rc<dyn Fn(&str) -> Option<(String, Vec<crate::complete::Item>)>> {
        let this = this.clone();
        std::rc::Rc::new(move |before: &str| this.borrow_mut().suggest(before))
    }
}

/// A message whose last lines are `Co-authored-by:` trailers gets the blank line before them that
/// git and GitHub need to read them as trailers.
pub fn tidy_trailers(message: &str) -> String {
    let lines: Vec<&str> = message.trim_end().lines().collect();
    let first = lines.iter().rposition(|l| !l.starts_with("Co-authored-by:")).map_or(0, |i| i + 1);
    if first == 0 || first == lines.len() || lines[first - 1].trim().is_empty() {
        return message.to_string();
    }
    let mut out: Vec<&str> = lines[..first].to_vec();
    out.push("");
    out.extend(&lines[first..]);
    out.join("\n")
}

// ---------------------------------------------------------------- the default branch

/// The branch checked out, when it is the repository's main one (main, master or what the remote's
/// HEAD says) and the repository has a remote: people commit there by accident. Not in a fresh repository.
pub fn default_branch_checked_out(root: &Path) -> Option<String> {
    let remotes = remotes(root);
    if remotes.is_empty() {
        return None;
    }
    let branch = run(root, &["symbolic-ref", "--short", "-q", "HEAD"]).ok()?.trim().to_string();
    run(root, &["rev-parse", "-q", "--verify", "HEAD"]).ok()?;
    let remote_head = remotes.iter().find_map(|r| {
        let head = run(root, &["symbolic-ref", "--short", "-q", &format!("refs/remotes/{r}/HEAD")]).ok()?;
        head.trim().strip_prefix(&format!("{r}/")).map(String::from)
    });
    (matches!(branch.as_str(), "main" | "master") || remote_head.as_deref() == Some(branch.as_str())).then_some(branch)
}

// ---------------------------------------------------------------- bisect

#[derive(Clone, Debug, PartialEq)]
pub struct Bisect {
    /// A bad commit is marked.
    pub bad: bool,
    /// How many good ones are.
    pub good: usize,
    /// About how many steps are left (once there is a bad and a good commit).
    pub steps: Option<usize>,
    /// The answer: the first bad commit's hash and subject.
    pub found: Option<(String, String)>,
}

impl Bisect {
    /// What the banner says.
    pub fn label(&self) -> String {
        match (&self.found, self.bad, self.good, self.steps) {
            (Some((sha, subject)), ..) => format!("First bad commit: {} {subject}", &sha[..sha.len().min(7)]),
            (None, false, ..) => "Bisecting: mark a bad commit".into(),
            (None, true, 0, _) => "Bisecting: mark a good commit".into(),
            (None, _, _, Some(1)) => "Bisecting: about 1 step left".into(),
            (None, _, _, Some(n)) => format!("Bisecting: about {n} steps left"),
            _ => "Bisecting".into(),
        }
    }
}

/// The answer git writes at the end of a bisect's log: "# first bad commit: [sha] subject", with
/// quotes around "bad" since Git 2.55.
fn first_bad(log: &str) -> Option<(String, String)> {
    let line = log.lines().rev().find_map(|l| l.strip_prefix("# first bad commit: [").or_else(|| l.strip_prefix("# first 'bad' commit: [")))?;
    let (sha, subject) = line.split_once("] ")?;
    Some((sha.to_string(), subject.to_string()))
}

/// The bisect in progress, if any (a cheap look at `.git` while there is none).
pub fn bisect_state(root: &Path) -> Option<Bisect> {
    let dir = git_dir(root)?;
    if !dir.join("BISECT_START").exists() {
        return None;
    }
    let bad = run(root, &["rev-parse", "-q", "--verify", "refs/bisect/bad"]).is_ok();
    let goods: Vec<String> = run(root, &["for-each-ref", "--format=%(refname)", "refs/bisect"]).unwrap_or_default().lines().filter(|r| r.starts_with("refs/bisect/good-")).map(String::from).collect();
    let steps = (bad && !goods.is_empty())
        .then(|| {
            let mut args = vec!["rev-list", "--bisect-vars", "refs/bisect/bad", "--not"];
            args.extend(goods.iter().map(String::as_str));
            let vars = run(root, &args).ok()?;
            vars.lines().find_map(|l| l.strip_prefix("bisect_steps=")).and_then(|n| n.trim().parse().ok())
        })
        .flatten();
    let found = std::fs::read_to_string(dir.join("BISECT_LOG")).ok().and_then(|log| first_bad(&log));
    Some(Bisect { bad, good: goods.len(), steps, found })
}

// ---------------------------------------------------------------- stacked branches

/// Sets each branch's `parent`: the newest other branch whose tip is in its history, when neither
/// is merged into the default branch yet (a branch built on another one, not on main).
pub fn stack_parents(root: &Path, local: &mut [Branch], default: Option<&str>) {
    // shortcut: past this many open branches the stacks aren't looked for, to keep refreshing cheap.
    const MAX: usize = 40;
    let merged: HashSet<String> = default.and_then(|d| run(root, &["for-each-ref", &format!("--merged=refs/heads/{d}"), "--format=%(refname:short)", "refs/heads"]).ok()).map(|s| s.lines().map(String::from).collect()).unwrap_or_default();
    let open: Vec<String> = local.iter().filter(|b| Some(b.name.as_str()) != default && !merged.contains(&b.name)).map(|b| b.name.clone()).collect();
    if open.len() < 2 || open.len() > MAX {
        return;
    }
    let tips: HashMap<String, String> = run(root, &["for-each-ref", "--format=%(refname:short)%1f%(objectname)", "refs/heads"]).unwrap_or_default().lines().filter_map(|l| l.split_once('\x1f').map(|(n, s)| (n.to_string(), s.to_string()))).collect();
    for b in local.iter_mut().filter(|b| open.contains(&b.name)) {
        let below = run(root, &["for-each-ref", &format!("--merged=refs/heads/{}", b.name), "--sort=-committerdate", "--format=%(refname:short)", "refs/heads"]).unwrap_or_default();
        let mut near: Vec<&str> = below.lines().filter(|n| *n != b.name && open.iter().any(|o| o == n) && tips.get(*n) != tips.get(&b.name)).collect();
        // The nearest is the one with the longest history (commits made in the same second tie by date).
        if near.len() > 1 {
            let len = |n: &str| run(root, &["rev-list", "--count", n]).ok().and_then(|c| c.trim().parse::<usize>().ok()).unwrap_or(0);
            near.sort_by_key(|n| std::cmp::Reverse(len(n)));
        }
        b.parent = near.first().map(|n| n.to_string());
    }
    // A parent that was amended, rebased or added to since: the child still holds a commit that
    // was its tip once, which its reflog tells.
    if local.iter().all(|b| b.parent.is_some() || !open.contains(&b.name)) {
        return;
    }
    let Some(logs) = run(root, &["rev-parse", "--git-common-dir"]).ok().map(|d| root.join(d.trim()).join("logs/refs/heads")) else { return };
    let mut was: HashMap<String, String> = HashMap::new();
    for name in &open {
        // (Not where the branch started: that's a tip of the one it was made from.)
        for line in std::fs::read_to_string(logs.join(name)).unwrap_or_default().lines().filter(|l| !l.contains("\tbranch: Created")) {
            if let Some(sha) = line.split(' ').nth(1) {
                was.insert(sha.to_string(), name.clone());
            }
        }
    }
    let base = default.unwrap_or("HEAD");
    for i in 0..local.len() {
        let name = local[i].name.clone();
        if local[i].parent.is_some() || !open.contains(&name) {
            continue;
        }
        let commits = run(root, &["rev-list", "-n200", &name, "--not", base]).unwrap_or_default();
        let found = commits.lines().filter_map(|c| was.get(c)).find(|p| **p != name).cloned();
        // Never in a circle.
        let mut up = found.clone();
        while let Some(p) = up.clone().filter(|p| *p != name) {
            up = local.iter().find(|b| b.name == p).and_then(|b| b.parent.clone());
        }
        if up.is_none() {
            local[i].parent = found;
        }
    }
}

/// The branches in tree order: each followed by the ones stacked on it (index, how deep).
pub fn stack_order(local: &[Branch]) -> Vec<(usize, usize)> {
    fn visit(local: &[Branch], i: usize, depth: usize, out: &mut Vec<(usize, usize)>) {
        out.push((i, depth));
        for (j, c) in local.iter().enumerate() {
            if c.parent.as_deref() == Some(local[i].name.as_str()) {
                visit(local, j, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    for (i, b) in local.iter().enumerate() {
        if b.parent.as_ref().is_none_or(|p| !local.iter().any(|l| &l.name == p)) {
            visit(local, i, 0, &mut out);
        }
    }
    out
}

/// (parent, child) for every branch stacked on `name`, parents first.
fn stacked_on(local: &[Branch], name: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for c in local.iter().filter(|c| c.parent.as_deref() == Some(name)) {
        out.push((name.to_string(), c.name.clone()));
        out.extend(stacked_on(local, &c.name));
    }
    out
}

/// What restacking `name` redoes: it onto its parent (when it has one) and everything on it.
pub fn restack_edges(local: &[Branch], name: &str) -> Vec<(String, String)> {
    let own = local.iter().find(|b| b.name == name).and_then(|b| b.parent.clone()).map(|p| (p, name.to_string()));
    own.into_iter().chain(stacked_on(local, name)).collect()
}

/// The stack `name` is in, bottom first: (the branch it is based on, the branch). The bottom
/// one is based on `default`.
pub fn stack_plan(local: &[Branch], name: &str, default: &str) -> Vec<(String, String)> {
    let mut root = name.to_string();
    while let Some(p) = local.iter().find(|b| b.name == root).and_then(|b| b.parent.clone()) {
        root = p;
    }
    std::iter::once((default.to_string(), root.clone())).chain(stacked_on(local, &root)).collect()
}

/// Puts each child back on top of its parent: `git rebase --onto parent <where the child left the
/// parent> child`, found by the parent's reflog, so a parent that was amended or rebased is
/// handled (without a reflog, the common ancestor is used). Stops at the first conflict, with
/// the rebase left for the banner to continue.
pub fn restack(root: &Path, edges: &[(String, String)]) -> Result<String> {
    let start = run(root, &["symbolic-ref", "--short", "-q", "HEAD"]).ok().map(|s| s.trim().to_string());
    let mut moved = 0;
    for (parent, child) in edges {
        let tip = run(root, &["rev-parse", parent])?.trim().to_string();
        let old = run(root, &["merge-base", "--fork-point", parent, child]).or_else(|_| run(root, &["merge-base", parent, child]))?.trim().to_string();
        if old == tip {
            continue;
        }
        let out = git(root).env("GIT_EDITOR", "true").args(["rebase", "--autostash", "--onto", parent, &old, child]).output()?;
        if !out.status.success() {
            bail!("Restacking {child} onto {parent} stopped: {}. Resolve it and continue the rebase, then restack again", String::from_utf8_lossy(&out.stderr).lines().find(|l| l.contains("CONFLICT")).unwrap_or("it conflicts").trim());
        }
        moved += 1;
    }
    if let Some(b) = start {
        run(root, &["switch", "-q", &b]).ok();
    }
    Ok(match moved {
        0 => "The stack is already on its parents".into(),
        1 => "Restacked 1 branch".into(),
        n => format!("Restacked {n} branches"),
    })
}

/// A pull request for each branch of the stack that has none, each into the branch below it.
pub fn stack_prs(root: &Path, plan: &[(String, String)]) -> Result<String> {
    let mut made = 0;
    for (base, branch) in plan {
        if gh::open_from(root, branch).is_some() {
            continue;
        }
        let (title, body) = gh::suggested_text(root, base, branch);
        gh::create(root, base, branch, &title, &body, false, &[]).map_err(|e| anyhow!("{branch}: {e}"))?;
        made += 1;
    }
    Ok(format!("Opened {made} pull request{}", if made == 1 { "" } else { "s" }))
}

// ---------------------------------------------------------------- split a commit

/// Why `sha` can't be split from here, if it can't.
pub fn split_problem(root: &Path, sha: &str) -> Option<&'static str> {
    let parents = run(root, &["rev-list", "--parents", "-n", "1", sha]).unwrap_or_default().split_whitespace().count();
    Some(if parents < 2 {
        "The first commit can't be split"
    } else if parents > 2 {
        "A merge commit can't be split"
    } else if run(root, &["merge-base", "--is-ancestor", sha, "HEAD"]).is_err() {
        "That commit isn't in the checked-out branch's history"
    } else if op_state(root).is_some() {
        "Finish the merge or rebase in progress first"
    } else if !run(root, &["status", "--porcelain", "--untracked-files=no"]).unwrap_or_default().trim().is_empty() {
        "Commit or stash your changes first: splitting rewrites the commits after it"
    } else {
        return None;
    })
}

/// The tree of `base` with `path` holding `text` (its mode as in `mode_from`), built in a scratch index (the real one is untouched).
fn tree_with(root: &Path, base: &str, path: &str, text: &str, mode_from: &str) -> Result<String> {
    let dir = git_dir(root).ok_or_else(|| anyhow!("no .git directory"))?;
    let idx = dir.join("oskl-split-index");
    std::fs::remove_file(&idx).ok();
    let in_index = |args: &[&str]| -> Result<String> {
        let out = git(root).env("GIT_INDEX_FILE", &idx).args(args).output()?;
        if !out.status.success() {
            bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let result = (|| {
        let mode = run(root, &["ls-tree", mode_from, "--", path]).ok().and_then(|l| l.split_whitespace().next().map(String::from)).unwrap_or_else(|| "100644".into());
        in_index(&["read-tree", base])?;
        let blob = run_with_stdin(root, &["hash-object", "-w", "--no-filters", "--stdin"], text)?;
        in_index(&["update-index", "--add", "--cacheinfo", &format!("{mode},{},{path}", blob.trim())])?;
        in_index(&["write-tree"])
    })();
    std::fs::remove_file(&idx).ok();
    result
}

/// A commit of `tree` on `parent`, by the author of `like` (its name, address and date).
fn commit_of(root: &Path, tree: &str, parent: &str, message: &str, like: &str) -> Result<String> {
    let who = run(root, &["log", "-1", "--format=%an%x1f%ae%x1f%aI", like])?;
    let mut f = who.trim().split('\x1f');
    let (name, email, date) = (f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or(""));
    let mut child = git(root)
        .env("GIT_AUTHOR_NAME", name)
        .env("GIT_AUTHOR_EMAIL", email)
        .env("GIT_AUTHOR_DATE", date)
        .args(["commit-tree", tree, "-p", parent, "-F", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?.write_all(message.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Splits `sha` by the new-file lines `rows` of `path`.
/// `remove` false: two commits, the selected lines first, then the rest of what `sha` did.
/// `remove` true: `sha` without the selected lines; they come back as unstaged changes.
/// The commits after it are replayed on the result; if they depend on those lines, nothing changes.
/// shortcut: a change is taken by the lines it adds, so a line that replaced another leaves the
/// old one removed on both sides; commits aren't signed.
pub fn split_commit(root: &Path, sha: &str, path: &str, rows: std::ops::Range<usize>, remove: bool) -> Result<String> {
    if let Some(why) = split_problem(root, sha) {
        bail!("{why}");
    }
    let sha = run(root, &["rev-parse", sha])?.trim().to_string();
    let parent = run(root, &["rev-parse", &format!("{sha}^")])?.trim().to_string();
    let old = read_rev(root, &Rev::Commit(parent.clone()), path).unwrap_or_default();
    let new = read_rev(root, &Rev::Commit(sha.clone()), path).ok_or_else(|| anyhow!("{path} isn't a text file in that commit"))?;
    let crlf = run(root, &["show", &format!("{sha}:{path}")]).is_ok_and(|t| t.contains("\r\n"));
    let text = |t: String| if crlf { t.replace('\n', "\r\n") } else { t };
    let end = new.lines().count() + 1;
    let kept = if remove {
        // Everything the commit did except the selected lines.
        let before = if rows.start > 0 { mix(&old, &new, 0..rows.start, true, false) } else { old.clone() };
        mix(&before, &new, rows.end..end, true, false)
    } else {
        mix(&old, &new, rows.clone(), true, false)
    };
    if kept == old && !remove || kept == new && remove {
        bail!("The selected lines hold no change from this commit");
    }
    let (subject, body) = {
        let m = run(root, &["log", "-1", "--format=%B", &sha])?;
        let m = m.trim_end().to_string();
        match m.split_once('\n') {
            Some((s, b)) => (s.to_string(), format!("\n{b}")),
            None => (m, String::new()),
        }
    };
    let head = run(root, &["rev-parse", "HEAD"])?.trim().to_string();
    let t_parent = format!("{parent}^{{tree}}");
    let t_sha = format!("{sha}^{{tree}}");
    let replacement = if remove {
        let tree = tree_with(root, &t_sha, path, &text(kept), &t_sha)?;
        if run(root, &["rev-parse", &t_parent])?.trim() == tree {
            bail!("That's everything the commit does: drop the commit instead");
        }
        commit_of(root, &tree, &parent, &format!("{subject}{body}\n"), &sha)?
    } else {
        let tree = tree_with(root, &t_parent, path, &text(kept), &t_sha)?;
        if run(root, &["rev-parse", &t_sha])?.trim() == tree {
            bail!("That's everything the commit does: select only part of it");
        }
        let first = commit_of(root, &tree, &parent, &format!("{subject} (1/2){body}\n"), &sha)?;
        let tree_sha = run(root, &["rev-parse", &t_sha])?.trim().to_string();
        commit_of(root, &tree_sha, &first, &format!("{subject} (2/2){body}\n"), &sha)?
    };
    if sha == head {
        run(root, &["reset", if remove { "--mixed" } else { "--soft" }, &replacement])?;
    } else {
        let out = git(root).env("GIT_EDITOR", "true").args(["rebase", "--rebase-merges", "--onto", &replacement, &sha]).output()?;
        if !out.status.success() {
            run(root, &["rebase", "--abort"]).ok();
            bail!("The commits after it build on those lines, so it can't be split without conflicts. Nothing was changed");
        }
        if remove && let Some(now) = read_rev(root, &Rev::Commit(head.clone()), path) {
            // Back as the file was at the tip: the selected lines show up as unstaged changes.
            std::fs::write(root.join(path), text(now))?;
        }
    }
    Ok(if remove { "Took the lines out of the commit: they are unstaged changes now".into() } else { "Split the commit in two".into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(name: &str) -> (PathBuf, impl Fn(&str) -> String) {
        let dir = std::env::temp_dir().join(format!("oskl-more-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.clone();
        let sh = move |c: &str| {
            let out = std::process::Command::new("sh").arg("-c").arg(c).current_dir(&d).env("GIT_EDITOR", "true").output().unwrap();
            assert!(out.status.success(), "{c}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false && echo a > a.txt && git add . && git commit -qm base");
        (dir, sh)
    }

    fn locals(dir: &Path) -> Vec<Branch> {
        repo_refs(dir).local
    }

    #[test]
    fn stale_branches_are_merged_or_gone_but_never_current_default_or_fresh() {
        let (dir, sh) = repo("stale");
        // merged: has a commit that main has too; fresh: nothing on it yet; open: unmerged work.
        sh("git switch -qc merged && echo m > m.txt && git add . && git commit -qm m && git switch -q main && git merge -q --ff-only merged && echo x > x.txt && git add . && git commit -qm x");
        sh("git branch fresh2");
        sh("git switch -qc open && echo o > o.txt && git add . && git commit -qm o");
        let (default, stale) = stale_branches(&dir, &locals(&dir));
        assert_eq!(default.as_deref(), Some("main"));
        let names: Vec<_> = stale.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["merged"], "{stale:?}");
        assert!(stale[0].merged && !stale[0].gone);
        // Checked out, it is never offered.
        sh("git switch -q merged");
        assert!(stale_branches(&dir, &locals(&dir)).1.iter().all(|s| s.name != "merged"));
        // An upstream that is gone offers an unmerged branch too.
        let mut b = locals(&dir);
        b.iter_mut().find(|b| b.name == "open").unwrap().gone = true;
        let (_, stale) = stale_branches(&dir, &b);
        assert_eq!(stale.iter().find(|s| s.name == "open").map(|s| (s.merged, s.gone)), Some((false, true)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_switch_refused_for_local_changes_is_stashed_switched_and_reapplied() {
        let (dir, sh) = repo("switch");
        sh("git switch -qc other && echo other > a.txt && git commit -qam other && git switch -q main && echo mine > a.txt && echo new > n.txt");
        let args: Vec<String> = ["switch", "other"].iter().map(|s| s.to_string()).collect();
        let (ok, text) = run_user(&dir, &args);
        assert!(!ok && switch_blocked(&args, &text), "{text}");
        assert!(!switch_blocked(&["switch".into(), "-c".into(), "x".into()], &text) && !switch_blocked(&["pull".into()], &text));
        // The same text on the other branch's changes conflicts when re-applied: the stash is kept.
        let err = stash_switch(&dir, &args).unwrap_err().to_string();
        assert!(err.contains("still in the stash"), "{err}");
        assert_eq!(sh("git branch --show-current"), "other");
        assert_eq!(sh("git stash list | wc -l").trim(), "1");
        // Without a clash, the changes come along.
        sh("git reset -q --hard && git clean -qfd && git stash drop -q && git switch -q main && echo mine > b.txt");
        sh("git switch -qc third && git commit -q --allow-empty -m t && git switch -q main");
        let args: Vec<String> = ["switch", "third"].iter().map(|s| s.to_string()).collect();
        assert!(stash_switch(&dir, &args).unwrap().contains("with your changes"));
        assert_eq!(sh("git branch --show-current"), "third");
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "mine\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ignoring_a_path_escapes_it_and_does_not_repeat_itself() {
        let (dir, _) = repo("ignore");
        assert_eq!(ignore_line("a b[1].txt", false), "/a b\\[1\\].txt");
        std::fs::write(dir.join(".gitignore"), "node_modules").unwrap();
        std::fs::create_dir(dir.join("out")).unwrap();
        ignore(&dir, "out").unwrap();
        ignore(&dir, "x.log").unwrap();
        assert!(ignore(&dir, "x.log").unwrap().contains("already"));
        assert_eq!(std::fs::read_to_string(dir.join(".gitignore")).unwrap(), "node_modules\n/out/\n/x.log\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn co_authors_are_suggested_from_the_log_and_the_trailer_gets_its_blank_line() {
        let (dir, sh) = repo("authors");
        sh("git -c user.name=Ada -c user.email=ada@x.dev commit -q --allow-empty -m a1 && git -c user.name=Ada -c user.email=ada@x.dev commit -q --allow-empty -m a2");
        let list = authors(&dir);
        assert_eq!(list[0], ("Ada".into(), "ada@x.dev".into()), "most active first: {list:?}");
        let labels = |before: &str, me: Option<&str>| coauthor_items(&list, me, before).map(|(_, i)| i.into_iter().map(|i| i.label).collect::<Vec<_>>());
        assert_eq!(labels("@ad", Some("t@t")).unwrap(), ["Co-authored-by: Ada <ada@x.dev>"]);
        assert!(labels("@ad", Some("ada@x.dev")).unwrap().is_empty(), "not yourself");
        assert!(labels("fix @ad", None).is_none() && labels("", None).is_none(), "only at a line's start");
        assert_eq!(tidy_trailers("fix\nCo-authored-by: A <a@a>"), "fix\n\nCo-authored-by: A <a@a>");
        assert_eq!(tidy_trailers("fix\n\nbody\nCo-authored-by: A <a@a>\nCo-authored-by: B <b@b>"), "fix\n\nbody\n\nCo-authored-by: A <a@a>\nCo-authored-by: B <b@b>");
        assert_eq!(tidy_trailers("fix\n\nCo-authored-by: A <a@a>"), "fix\n\nCo-authored-by: A <a@a>");
        assert_eq!(tidy_trailers("just a subject"), "just a subject");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_default_branch_warns_only_with_a_remote_and_history() {
        let (dir, sh) = repo("default");
        assert_eq!(default_branch_checked_out(&dir), None, "no remote: committing on main is normal");
        sh("git remote add origin /nowhere");
        assert_eq!(default_branch_checked_out(&dir).as_deref(), Some("main"));
        sh("git switch -qc feature");
        assert_eq!(default_branch_checked_out(&dir), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_bisects_answer_is_read_from_old_and_new_git() {
        for log in ["git bisect start\n# first bad commit: [abc] c5\n", "git bisect start\n# first 'bad' commit: [abc] c5\n"] {
            assert_eq!(first_bad(log), Some(("abc".into(), "c5".into())));
        }
        assert_eq!(first_bad("git bisect start\n# bad: [abc] c7\n"), None);
    }

    #[test]
    fn bisect_finds_the_first_bad_commit_and_says_how_far_it_is() {
        let (dir, sh) = repo("bisect");
        for i in 1..=7 {
            sh(&format!("echo {i} > f.txt && git add . && git commit -qm c{i}"));
        }
        assert_eq!(bisect_state(&dir), None);
        let first = sh("git rev-list --max-parents=0 HEAD");
        sh(&format!("git bisect start && git bisect bad HEAD && git bisect good {first}"));
        let b = bisect_state(&dir).unwrap();
        assert!(b.bad && b.good == 1 && b.steps.is_some() && b.found.is_none(), "{b:?}");
        assert!(b.label().starts_with("Bisecting: about"), "{}", b.label());
        // c5 is where it broke: answer by the file's number.
        for _ in 0..6 {
            if bisect_state(&dir).unwrap().found.is_some() {
                break;
            }
            let n: u32 = std::fs::read_to_string(dir.join("f.txt")).unwrap().trim().parse().unwrap_or(0);
            sh(&format!("git bisect {}", if n >= 5 { "bad" } else { "good" }));
        }
        let found = bisect_state(&dir).unwrap().found.expect("it ends with an answer");
        assert_eq!(found.1, "c5");
        assert!(bisect_state(&dir).unwrap().label().starts_with("First bad commit: "));
        sh("git bisect reset");
        assert_eq!(bisect_state(&dir), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn blame_skips_the_commits_in_the_ignore_file_and_follows_moved_lines() {
        let (dir, sh) = repo("blame");
        sh("printf 'compute_total_amount(order, taxes)\\nrender_receipt_header(order, user)\\n' > c.txt && git add . && git commit -qm code");
        let code = sh("git rev-parse HEAD");
        sh("printf 'compute_total_amount(order, taxes);\\nrender_receipt_header(order, user);\\n' > c.txt && git commit -qam format");
        let blamed = |dir: &Path| blame(dir, "c.txt", None, None).unwrap().lines.iter().map(|l| l.as_ref().unwrap().summary.clone()).collect::<Vec<_>>();
        assert_eq!(blamed(&dir), ["format", "format"]);
        let format = sh("git rev-parse HEAD");
        std::fs::write(dir.join(".git-blame-ignore-revs"), format!("# formatting\n{format}\n")).unwrap();
        assert_eq!(blamed(&dir), ["code", "code"], "{code}");
        // A line moved to another file keeps its first author.
        sh("rm .git-blame-ignore-revs && git mv c.txt d.txt && git commit -qam rename && cat d.txt > e.txt && echo more >> e.txt && echo more >> d.txt && git add . && git commit -qm copy");
        let e = blame(&dir, "e.txt", None, None).unwrap();
        assert_eq!(e.lines[0].as_ref().unwrap().summary, "format", "copied lines are traced back");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stacked_branches_find_their_parent_and_restack_after_it_changes() {
        let (dir, sh) = repo("stack");
        sh("git switch -qc a && echo a > a2.txt && git add . && git commit -qm a1 && git switch -qc b && echo b > b2.txt && git add . && git commit -qm b1 && git switch -qc d && echo d > d2.txt && git add . && git commit -qm d1 && git switch -q main && git switch -qc c && echo c > c2.txt && git add . && git commit -qm c1 && git switch -q a");
        let local = locals(&dir);
        let parent = |n: &str| local.iter().find(|b| b.name == n).unwrap().parent.clone();
        assert_eq!((parent("a"), parent("b"), parent("c"), parent("d"), parent("main")), (None, Some("a".into()), None, Some("b".into()), None));
        let order: Vec<(&str, usize)> = stack_order(&local).into_iter().map(|(i, d)| (local[i].name.as_str(), d)).collect();
        let at = |n: &str| order.iter().position(|(m, _)| *m == n).unwrap();
        assert_eq!(order[at("b")].1, 1);
        assert_eq!((at("b"), order[at("d")].1), (at("a") + 1, 2), "{order:?}");
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(restack_edges(&local, "a"), [pair("a", "b"), pair("b", "d")]);
        assert_eq!(stack_plan(&local, "b", "main"), [pair("main", "a"), pair("a", "b"), pair("b", "d")]);
        // The parent is amended: b still carries the old a1, until restacked.
        sh("echo more >> a2.txt && git commit -qa --amend --no-edit");
        assert_eq!(locals(&dir).iter().find(|b| b.name == "b").unwrap().parent.as_deref(), Some("a"), "still known to be stacked on it");
        assert_eq!(locals(&dir).iter().find(|b| b.name == "a").unwrap().parent, None, "not the other way round");
        assert_eq!(restack(&dir, &restack_edges(&local, "a")).unwrap(), "Restacked 2 branches");
        assert_eq!((sh("git rev-list --count a..b").as_str(), sh("git rev-list --count b..d").as_str()), ("1", "1"), "each has only its own commit on top");
        assert_eq!(sh("git branch --show-current"), "a");
        assert_eq!(restack(&dir, &restack_edges(&local, "a")).unwrap(), "The stack is already on its parents");
        // A branch merged into main is history, not a parent: b stands alone, d stays on b.
        sh("git switch -q main && git merge -q --no-ff -m merge a && git switch -q a");
        let local = locals(&dir);
        let parent = |n: &str| local.iter().find(|b| b.name == n).unwrap().parent.clone();
        assert_eq!((parent("a"), parent("b"), parent("d")), (None, None, Some("b".to_string())));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_commit_is_split_by_lines_either_into_two_or_back_into_the_working_tree() {
        let (dir, sh) = repo("split");
        sh("printf 'one\\ntwo\\nthree\\nfour\\n' > f.txt && git add . && git commit -qm feature");
        let feature = sh("git rev-parse HEAD");
        sh("echo later > g.txt && git add . && git commit -qm later");
        let orig = sh("git rev-parse HEAD");
        // Take "three" and "four" (lines 2..4) out of the commit: they come back unstaged.
        let msg = split_commit(&dir, &feature, "f.txt", 2..4, true).unwrap();
        assert!(msg.contains("unstaged"), "{msg}");
        assert_eq!(sh("git status --porcelain"), "M f.txt");
        assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "one\ntwo\nthree\nfour\n");
        assert_eq!(sh("git show HEAD~1:f.txt"), "one\ntwo");
        assert_eq!(sh("git log --format=%s"), "later\nfeature\nbase");
        // Back to how it was; now move lines 0..2 into a commit of their own, first.
        sh(&format!("git checkout -q -- . && git reset -q --hard {orig}"));
        split_commit(&dir, &feature, "f.txt", 0..2, false).unwrap();
        assert_eq!(sh("git log --format=%s").lines().collect::<Vec<_>>(), ["later", "feature (2/2)", "feature (1/2)", "base"]);
        assert_eq!(sh("git show HEAD~2:f.txt"), "one\ntwo");
        assert_eq!(sh("git show HEAD~1:f.txt"), "one\ntwo\nthree\nfour");
        assert_eq!(sh("git rev-parse HEAD^{tree}"), sh(&format!("git rev-parse {orig}^{{tree}}")), "the result is the same files");
        // A dirty tree, the first commit and a whole-commit selection are refused.
        let head = sh("git rev-parse HEAD");
        std::fs::write(dir.join("g.txt"), "dirty").unwrap();
        assert!(split_problem(&dir, &head).unwrap().contains("Commit or stash"));
        sh("git checkout -q -- .");
        assert!(split_problem(&dir, &head).is_none());
        let first = sh("git rev-list --max-parents=0 HEAD");
        assert_eq!(split_problem(&dir, &first), Some("The first commit can't be split"));
        let part1 = sh("git rev-parse HEAD~2");
        assert!(split_commit(&dir, &part1, "f.txt", 0..2, false).unwrap_err().to_string().contains("everything"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
