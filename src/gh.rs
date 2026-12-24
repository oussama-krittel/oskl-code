//! GitHub pull requests through the `gh` CLI (its sign-in, hosts and tokens, like a terminal).
//! `OSKL_GH` names another program to run instead (the tests' fake).

use super::run as git_run;
use anyhow::{Result, bail};
use serde::Deserialize;
use std::path::Path;
use std::process::Stdio;

/// The installed `gh`: on the login shell's PATH, else where Homebrew and the installer put it
/// (from the Dock the app's own PATH has neither).
pub(crate) fn gh_bin() -> std::path::PathBuf {
    if let Some(bin) = std::env::var_os("OSKL_GH") {
        return bin.into();
    }
    let dirs = crate::tools::search_path().into_iter().chain(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(Into::into));
    dirs.into_iter().find_map(|d| crate::tools::runs_from(&d, "gh")).unwrap_or_else(|| "gh".into())
}

fn gh_command() -> std::process::Command {
    let bin = gh_bin();
    // (The tests' fake is a shell script, which Windows doesn't run by itself.)
    if cfg!(all(test, windows)) && std::env::var_os("OSKL_GH").is_some() {
        let mut c = crate::tools::command(Path::new("sh"));
        // (Its `sh` would take `{owner}` in what it is given for a pattern.)
        c.arg(bin).env("MSYS", "noglob");
        return c;
    }
    crate::tools::command(&bin)
}

fn gh(root: &Path, args: &[&str]) -> Result<String> {
    let out = gh_command().current_dir(root).env("GH_PROMPT_DISABLED", "1").env("NO_COLOR", "1").args(args).stdin(Stdio::null()).output()?;
    if !out.status.success() {
        // `gh api` says only "Unprocessable Entity (HTTP 422)": GitHub's reason is in the answer.
        let why = serde_json::from_slice::<serde_json::Value>(&out.stdout).ok().map(|j| {
            let mut parts: Vec<String> = Vec::new();
            if let Some(m) = j.get("message").and_then(|m| m.as_str()) {
                parts.push(m.to_string());
            }
            for e in j.get("errors").and_then(|e| e.as_array()).into_iter().flatten() {
                match e.as_str().or_else(|| e.get("message").and_then(|m| m.as_str())) {
                    Some(m) => parts.push(m.to_string()),
                    None => parts.push(e.to_string()),
                }
            }
            parts.join(": ")
        });
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        match why.filter(|w| !w.is_empty()) {
            Some(w) => bail!("{w} ({})", err.trim_start_matches("gh: ")),
            None => bail!("{err}"),
        }
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The repository settings are synced through, by its name in the person's own account.
pub const SYNC_REPO: &str = "oskl-sync";

/// Why GitHub can't be used on this device yet.
#[derive(Clone, Debug, PartialEq)]
pub enum NotReady {
    /// The CLI isn't installed.
    NoCli,
    SignedOut,
    /// Offline, or what GitHub said.
    Other(String),
}

fn sync_gh(args: &[&str]) -> std::result::Result<String, NotReady> {
    gh(&std::env::temp_dir(), args).map_err(|e| {
        if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return NotReady::NoCli;
        }
        let e = e.to_string();
        let low = e.to_lowercase();
        if low.contains("gh auth login") || low.contains("401") || low.contains("bad credentials") {
            NotReady::SignedOut
        } else if low.contains("error connecting") || low.contains("could not resolve host") || low.contains("no such host") || low.contains("dial tcp") {
            NotReady::Other("GitHub can't be reached. Check the connection and try again.".into())
        } else {
            NotReady::Other(e)
        }
    })
}

/// Whose account it is, and whether the repository is there already (and private).
pub fn sync_repo() -> std::result::Result<(String, Option<bool>), NotReady> {
    let login = sync_gh(&["api", "user", "--jq", ".login"])?.trim().to_string();
    let found = match sync_gh(&["api", &format!("repos/{login}/{SYNC_REPO}"), "--jq", ".private"]) {
        Ok(private) => Some(private.trim() == "true"),
        Err(NotReady::Other(e)) if e.contains("404") || e.contains("Not Found") => None,
        Err(e) => return Err(e),
    };
    Ok((login, found))
}

/// Makes it, private.
pub fn make_sync_repo(login: &str) -> std::result::Result<(), NotReady> {
    sync_gh(&["repo", "create", &format!("{login}/{SYNC_REPO}"), "--private", "--description", "OSKL Code settings and notes, the same on every device"]).map(|_| ())
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Author {
    #[serde(default)]
    pub login: String,
}

/// A check run or a commit status (they name their outcome differently).
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Check {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub conclusion: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    /// The workflow a check run belongs to ("CI" in "CI / build").
    #[serde(default, rename = "workflowName")]
    pub workflow_name: String,
    /// Where a check run's log is (a commit status names its `targetUrl`).
    #[serde(default, rename = "detailsUrl")]
    pub details_url: String,
    #[serde(default, rename = "targetUrl")]
    pub target_url: String,
    #[serde(default)]
    pub description: String,
}

/// Where one check stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckState {
    Failing,
    Running,
    Queued,
    Passed,
    Skipped,
}

impl Check {
    pub fn name(&self) -> String {
        let name = if self.name.is_empty() { &self.context } else { &self.name };
        if self.workflow_name.is_empty() { name.clone() } else { format!("{} / {name}", self.workflow_name) }
    }

    /// Its page on GitHub (the run's log), if it has one.
    pub fn url(&self) -> Option<&str> {
        [&self.details_url, &self.target_url].into_iter().find(|u| !u.is_empty()).map(String::as_str)
    }

    /// The workflow run, and the job in it, this check's page is
    /// (`…/actions/runs/<run>/job/<job>`); None for a status from another service.
    pub fn run_ids(&self) -> Option<(u64, Option<u64>)> {
        let rest = self.url()?.split("/actions/runs/").nth(1)?;
        let mut parts = rest.split(['/', '?', '#']);
        let run = parts.next()?.parse().ok()?;
        let job = if parts.next() == Some("job") { parts.next().and_then(|j| j.parse().ok()) } else { None };
        Some((run, job))
    }

    pub fn state(&self) -> CheckState {
        let outcome = self.conclusion.clone().filter(|c| !c.is_empty()).or(self.state.clone()).unwrap_or_default().to_uppercase();
        match outcome.as_str() {
            "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => CheckState::Failing,
            "SUCCESS" => CheckState::Passed,
            "NEUTRAL" | "SKIPPED" | "STALE" => CheckState::Skipped,
            "EXPECTED" | "PENDING" => CheckState::Queued,
            _ => match self.status.as_deref().unwrap_or("").to_uppercase().as_str() {
                "IN_PROGRESS" => CheckState::Running,
                _ => CheckState::Queued,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Checks {
    None,
    Passing,
    Failing,
    Pending,
}

pub fn checks(list: &[Check]) -> Checks {
    if list.is_empty() {
        return Checks::None;
    }
    if list.iter().any(|c| c.state() == CheckState::Failing) {
        Checks::Failing
    } else if list.iter().all(|c| matches!(c.state(), CheckState::Passed | CheckState::Skipped)) {
        Checks::Passing
    } else {
        Checks::Pending
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Pr {
    pub number: u64,
    pub title: String,
    pub author: Author,
    pub head_ref_name: String,
    pub base_ref_name: String,
    pub is_draft: bool,
    pub review_decision: Option<String>,
    pub status_check_rollup: Vec<Check>,
    pub updated_at: String,
    /// OPEN, MERGED or CLOSED.
    pub state: String,
    /// What the inbox sorts open ones by (read only for the open list).
    pub review_requests: Vec<Requested>,
    pub latest_reviews: Vec<Review>,
    pub comments: Vec<Comment>,
    pub commits: Vec<PrCommit>,
}

/// Whose review is asked for: a person, or a team (its `slug`).
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Requested {
    pub login: String,
    pub slug: String,
}

impl Requested {
    pub fn name(&self) -> &str {
        if self.login.is_empty() { &self.slug } else { &self.login }
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Label {
    pub name: String,
    pub color: String,
    pub description: String,
}

/// Auto-merge switched on: it merges once the checks pass.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoMerge {
    pub merge_method: String,
    pub enabled_by: Author,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Comment {
    /// GitHub's node id (to edit or delete it).
    pub id: String,
    pub author: Author,
    pub body: String,
    pub created_at: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Review {
    /// GitHub's node id (to edit its text).
    pub id: String,
    /// Its number in the REST API, which the comments on lines name.
    #[serde(skip)]
    pub database_id: u64,
    pub author: Author,
    pub state: String,
    pub body: String,
    /// Empty while it is a draft not yet sent (PENDING), which GitHub gives as null.
    #[serde(deserialize_with = "null_as_empty")]
    pub submitted_at: String,
    /// The commit it was written on.
    #[serde(skip)]
    pub commit: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PrDetail {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub author: Author,
    pub state: String,
    pub url: String,
    pub head_ref_name: String,
    pub base_ref_name: String,
    pub head_ref_oid: String,
    /// The base branch's commit the pull request was last compared with (for a merged one:
    /// where the base was before it went in).
    pub base_ref_oid: String,
    /// Whose fork (or repository) the branch is in.
    pub head_repository_owner: Author,
    pub additions: u64,
    pub deletions: u64,
    pub is_draft: bool,
    pub review_decision: Option<String>,
    pub mergeable: String,
    /// CLEAN, BLOCKED, BEHIND, DIRTY, DRAFT, UNSTABLE, HAS_HOOKS or UNKNOWN (still working it out).
    pub merge_state_status: String,
    pub comments: Vec<Comment>,
    pub reviews: Vec<Review>,
    pub status_check_rollup: Vec<Check>,
    pub commits: Vec<PrCommit>,
    pub review_requests: Vec<Requested>,
    pub latest_reviews: Vec<Review>,
    pub assignees: Vec<Author>,
    pub labels: Vec<Label>,
    /// Set while it will merge by itself once its checks pass.
    pub auto_merge_request: Option<AutoMerge>,
    /// Threads of comments on lines, resolved or not.
    #[serde(skip)]
    pub threads: Vec<Thread>,
    /// Its branch pushed over (force-pushed): who, from which commit to which, when.
    #[serde(skip)]
    pub force_pushes: Vec<ForcePush>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForcePush {
    pub actor: String,
    pub before: String,
    pub after: String,
    pub at: String,
}

/// A thread of comments on lines: resolved or not, and the comment it starts with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Thread {
    pub id: String,
    pub resolved: bool,
    pub root: u64,
    /// Where it is (the lines a pending comment doesn't carry itself).
    pub line: Option<u64>,
    pub start_line: Option<u64>,
    pub side: Option<String>,
}

/// One of a pull request's commits.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PrCommit {
    pub oid: String,
    pub message_headline: String,
    pub message_body: String,
    pub authors: Vec<Author>,
    pub committed_date: String,
}

/// A comment on a line of the diff.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct LineComment {
    pub id: u64,
    /// The review it was sent with.
    pub pull_request_review_id: Option<u64>,
    /// The thread's first comment, for a reply.
    pub in_reply_to_id: Option<u64>,
    pub created_at: String,
    /// In your review that isn't sent yet: only you see it, until you send the review.
    #[serde(skip)]
    pub pending: bool,
    pub path: String,
    pub line: Option<u64>,
    pub original_line: Option<u64>,
    /// A comment on several lines: the first of them (to `line`), on `start_side`.
    pub start_line: Option<u64>,
    pub start_side: Option<String>,
    /// The diff up to the comment's line (its last lines are what it's about).
    pub diff_hunk: String,
    pub side: Option<String>,
    pub body: String,
    pub user: Author,
}

/// A text GitHub may give as null.
fn null_as_empty<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// Which pull requests to list, besides their state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Whose {
    #[default]
    All,
    /// Those asking for my review.
    ToReview,
    Mine,
}

/// The pull requests in `state`: open, merged, closed (without merging) or all; at most `limit`.
/// `search` is a number (that one) or words GitHub looks for.
pub fn list(root: &Path, state: &str, whose: Whose, search: &str, limit: usize) -> Result<Vec<Pr>> {
    const FIELDS: &str = "number,title,author,headRefName,baseRefName,isDraft,reviewDecision,statusCheckRollup,updatedAt,state";
    // What the inbox groups open ones by (the last push comes separately: see `last_commit_dates`).
    let open_fields = format!("{FIELDS},reviewRequests,latestReviews,comments");
    let fields = if state == "open" { open_fields.as_str() } else { FIELDS };
    let search = search.trim();
    if let Ok(n) = search.trim_start_matches('#').parse::<u64>() {
        return Ok(vec![serde_json::from_str(&gh(root, &["pr", "view", &n.to_string(), "--json", fields])?)?]);
    }
    let limit = limit.to_string();
    let query = match whose {
        Whose::All => search.to_string(),
        Whose::ToReview => format!("review-requested:@me {search}"),
        Whose::Mine => format!("author:@me {search}"),
    };
    let mut args = vec!["pr", "list", "--state", state, "--limit", &limit, "--json", fields];
    if !query.is_empty() {
        args.extend(["--search", query.trim()]);
    }
    let mut prs: Vec<Pr> = serde_json::from_str(&gh(root, &args)?)?;
    if state == "open" {
        let dates = last_commit_dates(root, &prs.iter().map(|p| p.number).collect::<Vec<_>>());
        for p in &mut prs {
            p.commits = dates.get(&p.number).map(|d| vec![PrCommit { committed_date: d.clone(), ..Default::default() }]).unwrap_or_default();
        }
    }
    // gh counts a merged pull request as closed too.
    if state == "closed" {
        prs.retain(|p| p.state != "MERGED");
    }
    Ok(prs)
}

pub fn view(root: &Path, n: u64) -> Result<(PrDetail, Vec<LineComment>)> {
    let fields = "number,title,body,author,state,url,headRefName,baseRefName,headRefOid,baseRefOid,headRepositoryOwner,additions,deletions,isDraft,reviewDecision,mergeable,mergeStateStatus,comments,reviews,statusCheckRollup,commits,reviewRequests,latestReviews,assignees,labels,autoMergeRequest";
    let mut detail: PrDetail = serde_json::from_str(&gh(root, &["pr", "view", &n.to_string(), "--json", fields])?)?;
    // Line comments aren't in `pr view`; without them the review still works.
    let mut lines: Vec<LineComment> = pages(root, &format!("repos/{{owner}}/{{repo}}/pulls/{n}/comments?per_page=100"));
    // The reviews' numbers, which their comments on lines name.
    #[derive(Deserialize)]
    struct Rest {
        id: u64,
        node_id: String,
        #[serde(default)]
        commit_id: Option<String>,
    }
    let rest: Vec<Rest> = pages(root, &format!("repos/{{owner}}/{{repo}}/pulls/{n}/reviews?per_page=100"));
    for r in &mut detail.reviews {
        if let Some(x) = rest.iter().find(|x| x.node_id == r.id) {
            r.database_id = x.id;
            r.commit = x.commit_id.clone().unwrap_or_default();
        }
    }
    if let Ok((threads, pushes)) = threads(root, n) {
        detail.threads = threads;
        detail.force_pushes = pushes;
    }
    // Your review not sent yet: its comments aren't in the list above, only under the review.
    for r in detail.reviews.iter().filter(|r| r.state == "PENDING" && r.database_id != 0) {
        let drafts: Vec<LineComment> = pages(root, &format!("repos/{{owner}}/{{repo}}/pulls/{n}/reviews/{}/comments?per_page=100", r.database_id));
        add_pending(&mut lines, drafts, r.database_id, &detail.threads);
    }
    Ok((detail, lines))
}

/// A pending review's comments, marked, with the lines GitHub gives only on their threads.
fn add_pending(lines: &mut Vec<LineComment>, drafts: Vec<LineComment>, review: u64, threads: &[Thread]) {
    for mut c in drafts {
        if lines.iter().any(|l| l.id == c.id) {
            continue;
        }
        c.pending = true;
        c.pull_request_review_id.get_or_insert(review);
        if c.line.is_none()
            && let Some(t) = threads.iter().find(|t| t.root == c.id)
        {
            c.line = t.line;
            c.original_line = c.original_line.or(t.line);
            c.start_line = t.start_line.filter(|s| Some(*s) != t.line);
            c.side = c.side.or_else(|| t.side.clone());
        }
        lines.push(c);
    }
}

/// Every page of a list in the REST API (`--paginate` prints one array after another); what
/// can't be read is left out.
fn pages<T: serde::de::DeserializeOwned>(root: &Path, url: &str) -> Vec<T> {
    let out = gh(root, &["api", url, "--paginate"]).unwrap_or_default();
    arrays(&out)
}

fn arrays<T: serde::de::DeserializeOwned>(text: &str) -> Vec<T> {
    serde_json::Deserializer::from_str(text).into_iter::<Vec<T>>().map_while(Result::ok).flatten().collect()
}

/// The pull request's threads of line comments (resolved or not), and its force pushes.
fn threads(root: &Path, n: u64) -> Result<(Vec<Thread>, Vec<ForcePush>)> {
    let (mut threads, pushes, mut next) = threads_page(root, n, "")?;
    while let Some(after) = next {
        let (more, _, then) = threads_page(root, n, &after)?;
        threads.extend(more);
        next = then;
    }
    Ok((threads, pushes))
}

/// The newest commit's date of each pull request, in small queries: asking `gh pr list` for
/// `commits` costs 100 commits × 100 authors each, past GitHub's limit for a page of 50.
fn last_commit_dates(root: &Path, numbers: &[u64]) -> std::collections::HashMap<u64, String> {
    let mut dates = std::collections::HashMap::new();
    for chunk in numbers.chunks(100) {
        let prs: String = chunk.iter().map(|n| format!("p{n}: pullRequest(number: {n}) {{ commits(last: 1) {{ nodes {{ commit {{ committedDate }} }} }} }} ")).collect();
        let query = format!("query($owner: String!, $name: String!) {{ repository(owner: $owner, name: $name) {{ {prs}}} }}");
        let Ok(out) = gh(root, &["api", "graphql", "-F", "owner={owner}", "-F", "name={repo}", "-f", &format!("query={query}")]) else { continue };
        let Ok(j) = serde_json::from_str::<serde_json::Value>(&out) else { continue };
        for n in chunk {
            if let Some(d) = j.pointer(&format!("/data/repository/p{n}/commits/nodes/0/commit/committedDate")).and_then(|d| d.as_str()) {
                dates.insert(*n, d.to_string());
            }
        }
    }
    dates
}

type ThreadsPage = (Vec<Thread>, Vec<ForcePush>, Option<String>);

/// A page of threads, the one after `cursor` (the first: ""), and the next page's cursor.
fn threads_page(root: &Path, n: u64, cursor: &str) -> Result<ThreadsPage> {
    let after = if cursor.is_empty() { String::new() } else { format!(", after: \"{cursor}\"") };
    let query = "query($owner: String!, $name: String!, $n: Int!) { repository(owner: $owner, name: $name) { pullRequest(number: $n) { reviewThreads(first: 100AFTER) { pageInfo { hasNextPage endCursor } nodes { id isResolved line startLine diffSide comments(first: 1) { nodes { databaseId } } } } timelineItems(itemTypes: [HEAD_REF_FORCE_PUSHED_EVENT], last: 50) { nodes { ... on HeadRefForcePushedEvent { actor { login } beforeCommit { oid abbreviatedOid } afterCommit { oid abbreviatedOid } createdAt } } } } } }".replace("AFTER", &after);
    let out = gh(root, &["api", "graphql", "-F", "owner={owner}", "-F", "name={repo}", "-F", &format!("n={n}"), "-f", &format!("query={query}")])?;
    let j: serde_json::Value = serde_json::from_str(&out)?;
    let nodes = j.pointer("/data/repository/pullRequest/reviewThreads/nodes").and_then(|n| n.as_array()).cloned().unwrap_or_default();
    let threads = nodes
        .iter()
        .map(|t| Thread {
            id: t["id"].as_str().unwrap_or_default().to_string(),
            resolved: t["isResolved"].as_bool().unwrap_or(false),
            root: t.pointer("/comments/nodes/0/databaseId").and_then(|d| d.as_u64()).unwrap_or(0),
            line: t["line"].as_u64(),
            start_line: t["startLine"].as_u64(),
            side: t["diffSide"].as_str().map(String::from),
        })
        .collect();
    let s = |v: &serde_json::Value, p: &str| v.pointer(p).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    let commit = |v: &serde_json::Value, p: &str| Some(s(v, &format!("/{p}/oid"))).filter(|o| !o.is_empty()).unwrap_or_else(|| s(v, &format!("/{p}/abbreviatedOid")));
    let pushes = j
        .pointer("/data/repository/pullRequest/timelineItems/nodes")
        .and_then(|n| n.as_array())
        .into_iter()
        .flatten()
        .map(|e| ForcePush { actor: s(e, "/actor/login"), before: commit(e, "beforeCommit"), after: commit(e, "afterCommit"), at: s(e, "/createdAt") })
        .filter(|f| !f.at.is_empty())
        .collect();
    let page = j.pointer("/data/repository/pullRequest/reviewThreads/pageInfo");
    let more = page.is_some_and(|p| p["hasNextPage"].as_bool() == Some(true));
    let next = page.filter(|_| more).and_then(|p| p["endCursor"].as_str()).map(String::from);
    Ok((threads, pushes, next))
}

/// The token `gh` is signed in with (github.com), asked once: pictures attached to a private
/// repository's pull requests only load with it. Kept in memory only.
pub fn auth_token() -> Option<String> {
    static TOKEN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    TOKEN
        .get_or_init(|| {
            let out = gh_command().args(["auth", "token", "--hostname", "github.com"]).env("GH_PROMPT_DISABLED", "1").stdin(Stdio::null()).output().ok()?;
            let t = String::from_utf8(out.stdout).ok()?.trim().to_string();
            (out.status.success() && !t.is_empty()).then_some(t)
        })
        .clone()
}

/// Who gh is signed in as.
pub fn viewer(root: &Path) -> Option<String> {
    gh(root, &["api", "user", "--jq", ".login"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn graphql(root: &Path, query: &str, vars: &[(&str, &str)]) -> Result<String> {
    let mut args: Vec<String> = vec!["api".into(), "graphql".into(), "-f".into(), format!("query={query}")];
    for (k, v) in vars {
        args.extend(["-f".into(), format!("{k}={v}")]);
    }
    gh(root, &args.iter().map(String::as_str).collect::<Vec<_>>())
}

/// What can be edited or deleted on the page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Editable {
    /// The pull request's description.
    Body,
    /// A comment on the conversation (its node id).
    Comment(String),
    /// A review's text (its node id).
    Review(String),
    /// A comment on a line (its number).
    Line(u64),
}

pub fn edit(root: &Path, n: u64, what: &Editable, body: &str) -> Result<String> {
    match what {
        Editable::Body => gh(root, &["pr", "edit", &n.to_string(), "--body", body]),
        Editable::Comment(id) => graphql(root, "mutation($id: ID!, $body: String!) { updateIssueComment(input: {id: $id, body: $body}) { clientMutationId } }", &[("id", id), ("body", body)]),
        Editable::Review(id) => graphql(root, "mutation($id: ID!, $body: String!) { updatePullRequestReview(input: {pullRequestReviewId: $id, body: $body}) { clientMutationId } }", &[("id", id), ("body", body)]),
        Editable::Line(id) => gh(root, &["api", "--method", "PATCH", &format!("repos/{{owner}}/{{repo}}/pulls/comments/{id}"), "-f", &format!("body={body}")]),
    }
}

pub fn delete(root: &Path, what: &Editable) -> Result<String> {
    match what {
        Editable::Comment(id) => graphql(root, "mutation($id: ID!) { deleteIssueComment(input: {id: $id}) { clientMutationId } }", &[("id", id)]),
        Editable::Line(id) => gh(root, &["api", "--method", "DELETE", &format!("repos/{{owner}}/{{repo}}/pulls/comments/{id}")]),
        _ => bail!("This can't be deleted"),
    }
}

/// Resolves the thread `id` (or opens it again).
pub fn resolve(root: &Path, id: &str, resolved: bool) -> Result<String> {
    let m = if resolved { "resolveReviewThread" } else { "unresolveReviewThread" };
    graphql(root, &format!("mutation($id: ID!) {{ {m}(input: {{threadId: $id}}) {{ clientMutationId }} }}"), &[("id", id)])
}

/// Brings the PR's commits here (as `refs/oskl/pr/<n>`) and its base up to date; returns
/// (base, head) to diff.
pub fn fetch(root: &Path, remote: &str, n: u64, base: &str) -> Result<(String, String)> {
    let head = format!("refs/oskl/pr/{n}");
    // Only gh's sign-in: git's own helpers (the keychain, Git Credential Manager) can wait
    // forever on a prompt nobody sees when the app runs them.
    // The base goes to a ref of our own too, and `--refmap=` stops git from also updating
    // refs/remotes/<remote>/<base> on its own: that fails in a clone with a stale remote branch
    // in the way (origin/fix next to origin/fix/…), which has nothing to do with this pull request.
    let base_ref = format!("refs/oskl/base/{n}");
    let args = with_gh_auth(&["fetch", "--quiet", "--no-write-fetch-head", "--refmap=", remote, &format!("+refs/pull/{n}/head:{head}"), &format!("+refs/heads/{base}:{base_ref}")]);
    git_run(root, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
    Ok((base_ref, head))
}

/// Makes sure commit `sha` is here (one pushed over is in no branch any more, but GitHub keeps it).
pub fn have_commit(root: &Path, remote: &str, sha: &str) -> bool {
    let known = || git_run(root, &["rev-parse", "--verify", "--quiet", &format!("{sha}^{{commit}}")]).is_ok();
    if known() {
        return true;
    }
    let args = with_gh_auth(&["fetch", "--quiet", "--no-write-fetch-head", "--refmap=", remote, sha]);
    git_run(root, &args.iter().map(String::as_str).collect::<Vec<_>>()).is_ok() && known()
}

/// What a link to the repository on the web points at.
#[allow(dead_code)] // Used by the inbox and web links, not brought over.
pub enum Spot<'a> {
    Commit(&'a str),
    Branch(&'a str),
    /// A file at a commit or branch (None: the newest pushed commit of the branch here), and the
    /// line (1-based).
    File { rev: Option<&'a str>, path: &'a str, line: Option<usize> },
}

/// The page on GitHub (or a server laid out like it) of a commit, branch, file or line.
#[allow(dead_code)] // Used by the inbox and web links, not brought over.
pub fn link(root: &Path, spot: Spot) -> Result<String> {
    let remotes = super::remotes(root);
    let Some(remote) = remotes.iter().find(|r| *r == "origin").or(remotes.first()) else { bail!("This repository has no remote to link to") };
    let url = git_run(root, &["remote", "get-url", remote])?;
    let Some(web) = web_of(url.trim()) else { bail!("The remote {remote} isn't on a web server") };
    let encode = |s: &str| s.split('/').map(crate::api::send::encode_component).collect::<Vec<_>>().join("/");
    Ok(match spot {
        Spot::Commit(sha) => format!("{web}/commit/{sha}"),
        Spot::Branch(b) => format!("{web}/tree/{}", encode(b.strip_prefix(&format!("{remote}/")).unwrap_or(b))),
        Spot::File { rev, path, line } => {
            let rev = match rev {
                Some(r) => git_run(root, &["rev-parse", &format!("{r}^{{commit}}")])?.trim().to_string(),
                // Commits not pushed yet aren't on GitHub: the newest one that is.
                None => ["@{upstream}".to_string(), format!("{remote}/HEAD")]
                    .iter()
                    .find_map(|up| git_run(root, &["merge-base", "HEAD", up]).ok())
                    .or_else(|| git_run(root, &["rev-parse", "HEAD"]).ok())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| "HEAD".into()),
            };
            format!("{web}/blob/{rev}/{}{}", encode(path), line.map(|l| format!("#L{l}")).unwrap_or_default())
        }
    })
}

/// A remote's address as its web page: git@host:owner/repo.git, ssh:// or https://.
fn web_of(url: &str) -> Option<String> {
    let rest = match url.split_once("://") {
        Some(("https" | "http" | "ssh" | "git", r)) => r.to_string(),
        Some(_) => return None,
        None => {
            let (host, path) = url.split_once(':')?;
            format!("{host}/{path}")
        }
    };
    let (host, path) = rest.split_once('/')?;
    // No name, password or port in the link.
    let host = host.rsplit('@').next()?.split(':').next()?;
    let path = path.trim_matches('/').trim_end_matches(".git");
    (!host.is_empty() && !path.is_empty()).then(|| format!("https://{host}/{path}"))
}

/// Git's own credential helpers swapped for gh's sign-in: the keychain or Git Credential
/// Manager can wait forever on a prompt nobody sees when the app runs them.
fn with_gh_auth(args: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    if std::env::var_os("OSKL_GH").is_none() {
        all.extend(["-c".into(), "credential.helper=".into(), "-c".into(), format!("credential.helper=!'{}' auth git-credential", gh_bin().display())]);
    }
    all.extend(args.iter().map(|a| a.to_string()));
    all
}

/// The branch pull requests go into by default: the remote's HEAD, else main or master.
pub fn default_branch(root: &Path) -> String {
    if let Ok(head) = git_run(root, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]) {
        let head = head.trim();
        if let Some((_, b)) = head.split_once('/') {
            return b.to_string();
        }
    }
    ["main", "master", "develop"]
        .into_iter()
        .find(|b| git_run(root, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{b}")]).is_ok())
        .unwrap_or("main")
        .to_string()
}

/// A title and description to start from: one commit's subject and body, or (several) the
/// branch's name in words.
pub fn suggested_text(root: &Path, base: &str, head: &str) -> (String, String) {
    let subjects = git_run(root, &["log", "--format=%s", &format!("{base}..{head}")]).unwrap_or_default();
    let subjects: Vec<&str> = subjects.lines().filter(|l| !l.trim().is_empty()).collect();
    if subjects.len() == 1 {
        let body = git_run(root, &["log", "-1", "--format=%b", head]).unwrap_or_default();
        return (subjects[0].to_string(), body.trim().to_string());
    }
    let name = head.rsplit('/').next().unwrap_or(head).replace(['-', '_'], " ");
    let mut c = name.chars();
    let title = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
    (title, String::new())
}

/// A branch a pull request can go from or into: on origin (as GitHub knows it), here, or both;
/// `unpushed`: commits here that origin doesn't have yet.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PrBranch {
    pub name: String,
    pub on_remote: bool,
    pub local: bool,
    pub unpushed: usize,
}

/// Origin's branches (by their name there), then branches only here; each with how far origin
/// is behind the one here.
pub fn pr_branches(root: &Path) -> Vec<PrBranch> {
    let refs = |pat: &str| git_run(root, &["for-each-ref", "--format=%(refname)", pat]).unwrap_or_default();
    let remote: Vec<String> = refs("refs/remotes/origin").lines().filter_map(|r| r.strip_prefix("refs/remotes/origin/")).filter(|b| *b != "HEAD").map(String::from).collect();
    let local: Vec<String> = refs("refs/heads").lines().filter_map(|r| r.strip_prefix("refs/heads/")).map(String::from).collect();
    let count = |range: String| git_run(root, &["rev-list", "--count", &range]).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let mut out: Vec<PrBranch> = remote
        .iter()
        .map(|b| {
            let here = local.contains(b);
            PrBranch { name: b.clone(), on_remote: true, local: here, unpushed: if here { count(format!("refs/remotes/origin/{b}..refs/heads/{b}")) } else { 0 } }
        })
        .collect();
    out.extend(local.iter().filter(|b| !remote.contains(b)).map(|b| PrBranch { name: b.clone(), on_remote: false, local: true, unpushed: 0 }));
    out
}

/// What to compare for a pull request from `head` into `base`: the base as origin has it, the
/// head as it is here (Create pushes it), else as origin has it.
pub fn pr_refs(root: &Path, base: &str, head: &str) -> (String, String) {
    let has = |r: &str| git_run(root, &["rev-parse", "--verify", "--quiet", r]).is_ok();
    let on = |b: &str| format!("refs/remotes/origin/{b}");
    let base = if has(&on(base)) { on(base) } else { base.to_string() };
    let head = if has(&format!("refs/heads/{head}")) { format!("refs/heads/{head}") } else if has(&on(head)) { on(head) } else { head.to_string() };
    (base, head)
}

/// Pushes `branch` to its remote (origin unless it has another), its upstream set.
pub fn push(root: &Path, branch: &str) -> Result<String> {
    let remote = git_run(root, &["config", &format!("branch.{branch}.remote")]).ok().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).unwrap_or_else(|| "origin".into());
    let args = with_gh_auth(&["push", "--quiet", "-u", &remote, branch]);
    git_run(root, &args.iter().map(String::as_str).collect::<Vec<_>>())
}

/// The open pull request from `head`, if there is one: its number.
pub fn open_from(root: &Path, head: &str) -> Option<u64> {
    let out = gh(root, &["pr", "list", "--head", head, "--state", "open", "--json", "number"]).ok()?;
    let prs: Vec<serde_json::Value> = serde_json::from_str(&out).ok()?;
    prs.first()?.get("number")?.as_u64()
}

/// Opens a pull request from `head` into `base`, pushing `head` first (its upstream set);
/// returns its number.
/// `reviewers`: logins to ask for a review.
pub fn create(root: &Path, base: &str, head: &str, title: &str, body: &str, draft: bool, reviewers: &[String]) -> Result<u64> {
    let remote = git_run(root, &["config", &format!("branch.{head}.remote")]).ok().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).unwrap_or_else(|| "origin".into());
    let push = with_gh_auth(&["push", "--quiet", "-u", &remote, head]);
    git_run(root, &push.iter().map(String::as_str).collect::<Vec<_>>())?;
    let mut args = vec!["pr", "create", "--base", base, "--head", head, "--title", title, "--body", body];
    if draft {
        args.push("--draft");
    }
    for r in reviewers {
        args.extend(["--reviewer", r]);
    }
    let out = gh(root, &args)?;
    // gh prints the new pull request's address, ending in its number.
    out.lines()
        .rev()
        .find_map(|l| l.trim().rsplit('/').next().and_then(|n| n.parse().ok()))
        .ok_or_else(|| anyhow::anyhow!("gh didn't say which pull request it opened: {}", out.trim()))
}

/// `kind`: approve, request-changes or comment.
pub fn review(root: &Path, n: u64, kind: &str, body: &str) -> Result<String> {
    let (num, flag) = (n.to_string(), format!("--{kind}"));
    let mut args = vec!["pr", "review", num.as_str(), flag.as_str()];
    if !body.trim().is_empty() {
        args.extend(["--body", body]);
    }
    gh(root, &args)
}

pub fn comment(root: &Path, n: u64, body: &str) -> Result<String> {
    gh(root, &["pr", "comment", &n.to_string(), "--body", body])
}

/// A comment on `line` of `path` (new side, or the old one for a removed line).
/// From line `start` to `line`, for a comment on several.
pub fn line_comment(root: &Path, n: u64, commit: &str, path: &str, start: Option<usize>, line: usize, new_side: bool, body: &str) -> Result<String> {
    let side = if new_side { "RIGHT" } else { "LEFT" };
    let range: Vec<String> = match start.filter(|s| *s < line) {
        Some(s) => vec!["-F".into(), format!("start_line={s}"), "-f".into(), format!("start_side={side}")],
        None => Vec::new(),
    };
    let (url, body, commit, path, line) = (format!("repos/{{owner}}/{{repo}}/pulls/{n}/comments"), format!("body={body}"), format!("commit_id={commit}"), format!("path={path}"), format!("line={line}"));
    let mut args: Vec<&str> = vec!["api", "--method", "POST", &url, "-f", &body, "-f", &commit, "-f", &path, "-F", &line, "-f", if new_side { "side=RIGHT" } else { "side=LEFT" }];
    args.extend(range.iter().map(String::as_str));
    gh(root, &args)
}

/// A comment of a review not sent yet: on `line` of `path`, new side or (a removed line) the old one.
#[derive(serde::Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DraftComment {
    pub path: String,
    pub line: usize,
    pub new_side: bool,
    pub body: String,
    /// On several lines: the first (to `line`).
    #[serde(default)]
    pub start_line: Option<usize>,
}

/// A part of a file's diff, as git (and GitHub) cut it: (old start, old count, new start, new
/// count). Only lines in one take comments.
pub type Hunk = (usize, usize, usize, usize);

/// The parts of `path`'s diff from `base` to `head`.
pub fn hunks(root: &Path, base: &str, head: &str, path: &str) -> Vec<Hunk> {
    let out = git_run(root, &["diff", "-U3", "--no-color", "--no-ext-diff", base, head, "--", path]).unwrap_or_default();
    out.lines().filter_map(|l| parse_hunk_header(l.strip_prefix("@@ ")?)).collect()
}

fn parse_hunk_header(h: &str) -> Option<Hunk> {
    let mut it = h.split_whitespace();
    let side = |s: &str| -> Option<(usize, usize)> {
        let (a, n) = s.split_once(',').map(|(a, n)| (a, n.parse().ok())).unwrap_or((s, Some(1)));
        Some((a.parse().ok()?, n?))
    };
    let (os, oc) = side(it.next()?.strip_prefix('-')?)?;
    let (ns, nc) = side(it.next()?.strip_prefix('+')?)?;
    Some((os, oc, ns, nc))
}

/// Which part `line` of a side is in.
pub fn hunk_index(hunks: &[Hunk], new_side: bool, line: usize) -> Option<usize> {
    hunks.iter().position(|&(os, oc, ns, nc)| {
        let (s, c) = if new_side { (ns, nc) } else { (os, oc) };
        line >= s && line < s + c
    })
}

/// GitHub takes this comment: its line, and its first line, in the same part of the diff.
pub fn fits(hunks: &[Hunk], c: &DraftComment) -> bool {
    let end = hunk_index(hunks, c.new_side, c.line);
    end.is_some() && c.start_line.filter(|s| *s < c.line).is_none_or(|s| hunk_index(hunks, c.new_side, s) == end)
}

/// Sends a review (see `submit_review`) of the diff `base`..`head`, after checking each comment
/// against it: one GitHub wouldn't take on its line goes into the review's text instead, so
/// the review isn't refused. Says how many went there.
#[allow(clippy::too_many_arguments)]
pub fn send_review(root: &Path, n: u64, base: &str, head: &str, event: &str, body: &str, comments: &[DraftComment]) -> Result<usize> {
    let mut parts: std::collections::HashMap<&str, Vec<Hunk>> = Default::default();
    let (mut ok, mut moved) = (Vec::new(), Vec::new());
    for c in comments {
        let h = parts.entry(&c.path).or_insert_with(|| hunks(root, base, head, &c.path));
        if fits(h, c) { ok.push(c.clone()) } else { moved.push(c) }
    }
    let mut text = body.trim().to_string();
    if !moved.is_empty() {
        text.push_str(if text.is_empty() { "" } else { "\n\n" });
        for c in &moved {
            let at = match c.start_line.filter(|s| *s < c.line) {
                Some(s) => format!("{}:{s}-{}", c.path, c.line),
                None => format!("{}:{}", c.path, c.line),
            };
            text.push_str(&format!("- `{at}`: {}\n", c.body.trim()));
        }
    }
    submit_review(root, n, head, event, &text, &ok)?;
    Ok(moved.len())
}

/// Sends a review: its comments on lines and `body`, as `event` (COMMENT, APPROVE or
/// REQUEST_CHANGES), on the pull request at `commit`.
pub fn submit_review(root: &Path, n: u64, commit: &str, event: &str, body: &str, comments: &[DraftComment]) -> Result<String> {
    let comments: Vec<serde_json::Value> = comments
        .iter()
        .map(|c| {
            let side = if c.new_side { "RIGHT" } else { "LEFT" };
            let mut j = serde_json::json!({"path": c.path, "line": c.line, "side": side, "body": c.body});
            if let Some(s) = c.start_line.filter(|s| *s < c.line) {
                j["start_line"] = s.into();
                j["start_side"] = side.into();
            }
            j
        })
        .collect();
    let mut review = serde_json::json!({"commit_id": commit, "event": event, "comments": comments});
    if !body.trim().is_empty() {
        review["body"] = body.into();
    }
    let file = std::env::temp_dir().join(format!("oskl-review-{}-{n}.json", std::process::id()));
    std::fs::write(&file, review.to_string())?;
    let out = gh(root, &["api", "--method", "POST", &format!("repos/{{owner}}/{{repo}}/pulls/{n}/reviews"), "--input", &file.to_string_lossy()]);
    let _ = std::fs::remove_file(&file);
    out
}

/// An answer in the thread that comment `to` starts.
pub fn reply(root: &Path, n: u64, to: u64, body: &str) -> Result<String> {
    gh(root, &["api", "--method", "POST", &format!("repos/{{owner}}/{{repo}}/pulls/{n}/comments/{to}/replies"), "-f", &format!("body={body}")])
}

/// Closes the pull request (with a comment first, when there's one), or opens it again.
pub fn set_open(root: &Path, n: u64, open: bool, comment: &str) -> Result<String> {
    let num = n.to_string();
    if !comment.trim().is_empty() {
        gh(root, &["pr", "comment", &num, "--body", comment])?;
    }
    gh(root, &["pr", if open { "reopen" } else { "close" }, &num])
}

pub fn checkout(root: &Path, n: u64) -> Result<String> {
    gh(root, &["pr", "checkout", &n.to_string()])
}

/// `how`: merge, squash or rebase.
/// `how`: merge, squash or rebase; the commit's message (`subject`, `body`) for a merge or a
/// squash (a rebase makes none).
pub fn merge(root: &Path, n: u64, how: &str, subject: &str, body: &str) -> Result<String> {
    let (num, flag) = (n.to_string(), format!("--{how}"));
    let mut args = vec!["pr", "merge", num.as_str(), flag.as_str()];
    if how != "rebase" {
        args.extend(["--subject", subject, "--body", body]);
    }
    gh(root, &args)
}

/// The ways the repository lets pull requests merge: merge, squash, rebase (in that order).
pub fn merge_methods(root: &Path) -> Vec<&'static str> {
    let out = gh(root, &["repo", "view", "--json", "mergeCommitAllowed,squashMergeAllowed,rebaseMergeAllowed"]).unwrap_or_default();
    let j: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
    let all = [("merge", "mergeCommitAllowed"), ("squash", "squashMergeAllowed"), ("rebase", "rebaseMergeAllowed")];
    let allowed: Vec<&'static str> = all.iter().filter(|(_, k)| j.get(k).and_then(|v| v.as_bool()).unwrap_or(true)).map(|(m, _)| *m).collect();
    if allowed.is_empty() { vec!["merge", "squash", "rebase"] } else { allowed }
}

/// What `gh run view` takes to print the failed steps' log of a check's job (or, without one, of
/// its whole run).
fn failed_log_args(run: u64, job: Option<u64>) -> Vec<String> {
    match job {
        Some(j) => vec!["run".into(), "view".into(), "--job".into(), j.to_string(), "--log-failed".into()],
        None => vec!["run".into(), "view".into(), run.to_string(), "--log-failed".into()],
    }
}

/// The log of what failed in `check`'s run, ready for the Output panel (see `clean_log`).
pub fn failed_log(root: &Path, check: &Check) -> Result<String> {
    let Some((run, job)) = check.run_ids() else { bail!("This check isn't a GitHub Actions run, so it has no log here") };
    let args = failed_log_args(run, job);
    Ok(clean_log(&gh(root, &args.iter().map(String::as_str).collect::<Vec<_>>())?))
}

/// An Actions log as lines the Output panel can link: `job<TAB>step<TAB>time message` becomes
/// `job | step | message`, colors go, and the runner's checkout folder is dropped from paths so
/// `src/a.ts:12:5` opens the file here.
pub fn clean_log(text: &str) -> String {
    static RUNNER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let runner = RUNNER.get_or_init(|| regex::Regex::new(r"/home/runner/work/[^/\s]+/[^/\s]+/").unwrap());
    let mut out = String::new();
    for line in super::strip_ansi(text).lines() {
        let mut cols = line.splitn(3, '\t');
        let line = match (cols.next(), cols.next(), cols.next()) {
            (Some(job), Some(step), Some(rest)) => {
                // The timestamp GitHub puts before each message.
                let msg = match rest.split_once(' ') {
                    Some((t, m)) if t.len() > 19 && t.ends_with('Z') && t.as_bytes().get(10) == Some(&b'T') => m,
                    _ => rest,
                };
                format!("{job} | {step} | {}", msg.trim_start_matches('\u{feff}'))
            }
            _ => line.to_string(),
        };
        out.push_str(&runner.replace_all(&line, ""));
        out.push('\n');
    }
    out
}

/// Runs the failed jobs of workflow run `run` again.
pub fn rerun_failed(root: &Path, run: u64) -> Result<String> {
    gh(root, &["run", "rerun", &run.to_string(), "--failed"])
}

/// Merges once the checks pass (`how`: merge, squash or rebase).
pub fn merge_auto(root: &Path, n: u64, how: &str) -> Result<String> {
    gh(root, &["pr", "merge", &n.to_string(), "--auto", &format!("--{how}")])
}

pub fn cancel_auto(root: &Path, n: u64) -> Result<String> {
    gh(root, &["pr", "merge", &n.to_string(), "--disable-auto"])
}

/// Ready for review, or (`ready` false) back to a draft.
pub fn set_ready(root: &Path, n: u64, ready: bool) -> Result<String> {
    let num = n.to_string();
    let mut args = vec!["pr", "ready", num.as_str()];
    if !ready {
        args.push("--undo");
    }
    gh(root, &args)
}

/// What a pull request keeps lists of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Reviewers,
    Assignees,
    Labels,
}

/// Adds and takes away reviewers, assignees or labels (by login or name).
pub fn edit_list(root: &Path, n: u64, field: Field, add: &[String], remove: &[String]) -> Result<String> {
    let what = match field {
        Field::Reviewers => "reviewer",
        Field::Assignees => "assignee",
        Field::Labels => "label",
    };
    let num = n.to_string();
    let mut args: Vec<String> = vec!["pr".into(), "edit".into(), num];
    for (verb, list) in [("add", add), ("remove", remove)] {
        for x in list {
            args.extend([format!("--{verb}-{what}"), x.clone()]);
        }
    }
    gh(root, &args.iter().map(String::as_str).collect::<Vec<_>>())
}

/// People to ask for a review or assign: the repository's collaborators, or (when GitHub won't
/// say, for lack of access) those who lately opened or reviewed pull requests.
pub fn people(root: &Path) -> Vec<String> {
    let said = gh(root, &["api", "repos/{owner}/{repo}/collaborators?per_page=100", "--paginate", "--jq", ".[].login"]).unwrap_or_default();
    let said: Vec<String> = said.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    if !said.is_empty() {
        return said;
    }
    let out = gh(root, &["pr", "list", "--state", "all", "--limit", "40", "--json", "author,latestReviews"]).unwrap_or_default();
    recent_people(&serde_json::from_str::<Vec<Pr>>(&out).unwrap_or_default())
}

/// Authors and reviewers of `prs`, the most active first (ties by who came first).
pub fn recent_people(prs: &[Pr]) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    for login in prs.iter().flat_map(|p| std::iter::once(&p.author).chain(p.latest_reviews.iter().map(|r| &r.author))).map(|a| &a.login).filter(|l| !l.is_empty()) {
        match seen.iter_mut().find(|(l, _)| l == login) {
            Some((_, n)) => *n += 1,
            None => seen.push((login.clone(), 1)),
        }
    }
    seen.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    seen.into_iter().map(|(l, _)| l).collect()
}

/// The repository's labels.
pub fn labels(root: &Path) -> Vec<Label> {
    let out = gh(root, &["label", "list", "--limit", "100", "--json", "name,color,description"]).unwrap_or_default();
    serde_json::from_str(&out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_comments_take_their_lines_from_their_threads() {
        let drafts: Vec<LineComment> = serde_json::from_str(r#"[{"id":7,"path":"a.ts","line":null,"body":"nit","user":{"login":"me"}}]"#).unwrap();
        let threads = vec![Thread { id: "T".into(), root: 7, line: Some(43), start_line: Some(43), side: Some("RIGHT".into()), ..Default::default() }];
        let mut lines = vec![LineComment { id: 1, line: Some(5), ..Default::default() }];
        add_pending(&mut lines, drafts.clone(), 99, &threads);
        let c = &lines[1];
        assert!(c.pending && !lines[0].pending);
        assert_eq!((c.line, c.start_line, c.side.as_deref(), c.pull_request_review_id), (Some(43), None, Some("RIGHT"), Some(99)));
        add_pending(&mut lines, drafts, 99, &threads);
        assert_eq!(lines.len(), 2, "not twice");
    }

    #[test]
    fn a_draft_review_without_a_date_still_reads() {
        let d: PrDetail = serde_json::from_str(r#"{"number":295,"reviews":[{"id":"R1","state":"PENDING","body":"draft","submittedAt":null},{"id":"R2","state":"APPROVED","submittedAt":"2026-12-01T10:00:00Z"}],"autoMergeRequest":null}"#).unwrap();
        assert_eq!(d.reviews[0].submitted_at, "");
        assert_eq!(d.reviews[1].submitted_at, "2026-12-01T10:00:00Z");
    }

    #[test]
    fn checks_sum_up_runs_and_statuses() {
        let c = |conclusion: Option<&str>, state: Option<&str>| Check { conclusion: conclusion.map(String::from), state: state.map(String::from), ..Default::default() };
        assert_eq!(checks(&[]), Checks::None);
        assert_eq!(checks(&[c(Some("SUCCESS"), None), c(None, Some("SUCCESS"))]), Checks::Passing);
        assert_eq!(checks(&[c(Some("SUCCESS"), None), c(Some("FAILURE"), None)]), Checks::Failing);
        assert_eq!(checks(&[c(Some("SUCCESS"), None), c(None, Some("PENDING"))]), Checks::Pending);
    }

    #[test]
    fn comments_fit_only_in_one_part_of_the_diff() {
        assert_eq!(parse_hunk_header("-34,6 +34,7 @@ mod java;"), Some((34, 6, 34, 7)));
        assert_eq!(parse_hunk_header("-0,0 +1 @@"), Some((0, 0, 1, 1)));
        let h = [(15, 7, 15, 8), (149, 8, 149, 8), (159, 12, 159, 46)];
        let c = |start: Option<usize>, line: usize| DraftComment { path: "a".into(), line, new_side: true, body: String::new(), start_line: start };
        assert!(fits(&h, &c(None, 20)));
        assert!(!fits(&h, &c(Some(20), 29)), "runs past its part");
        assert!(!fits(&h, &c(Some(155), 186)), "two parts");
        assert!(fits(&h, &c(Some(160), 170)));
        assert!(!fits(&h, &c(None, 1)));
    }

    #[test]
    fn every_page_is_read_and_remotes_become_web_links() {
        assert_eq!(arrays::<u64>("[1,2][3]\n[4]"), [1, 2, 3, 4]);
        for url in ["git@github.com:me/app.git", "https://me:token@github.com/me/app.git", "ssh://git@github.com:22/me/app", "https://github.com/me/app/"] {
            assert_eq!(web_of(url).as_deref(), Some("https://github.com/me/app"), "{url}");
        }
        assert_eq!(web_of("/srv/git/app.git"), None);
        assert_eq!(web_of("file:///srv/git/app.git"), None);
    }

    #[test]
    fn finds_the_installed_gh() {
        let bin = gh_bin();
        assert!(bin.is_file() || bin == Path::new("gh") || std::env::var_os("OSKL_GH").is_some(), "{bin:?}");
    }

    #[test]
    fn a_check_knows_its_run_and_job_and_the_failed_log_is_asked_for() {
        let c = |url: &str| Check { details_url: url.into(), ..Default::default() };
        assert_eq!(c("https://github.com/o/r/actions/runs/123/job/456").run_ids(), Some((123, Some(456))));
        assert_eq!(c("https://github.com/o/r/actions/runs/123?pr=7").run_ids(), Some((123, None)));
        assert_eq!(c("https://ci.example.com/build/9").run_ids(), None);
        assert_eq!(failed_log_args(123, Some(456)), ["run", "view", "--job", "456", "--log-failed"]);
        assert_eq!(failed_log_args(123, None), ["run", "view", "123", "--log-failed"]);
    }

    #[test]
    fn an_actions_log_is_cleaned_so_its_files_can_be_opened() {
        let log = "build\tRun tests\t2026-12-04T10:00:00.1234567Z \u{1b}[31m/home/runner/work/app/app/src/a.ts:12:5\u{1b}[0m error TS2322\nbuild\tRun tests\t2026-12-04T10:00:01.0000000Z Process completed with exit code 1.\nno columns here\n";
        assert_eq!(clean_log(log), "build | Run tests | src/a.ts:12:5 error TS2322\nbuild | Run tests | Process completed with exit code 1.\nno columns here\n");
        assert_eq!(crate::util::parse_location("build | Run tests | src/a.ts:12:5 error"), Some(("src/a.ts".into(), 12, 5)));
    }

    #[test]
    fn people_to_ask_are_those_active_lately() {
        let pr = |author: &str, reviewers: &[&str]| Pr { author: Author { login: author.into() }, latest_reviews: reviewers.iter().map(|r| Review { author: Author { login: r.to_string() }, ..Default::default() }).collect(), ..Default::default() };
        assert_eq!(recent_people(&[pr("ann", &["bob"]), pr("cy", &["bob", "ann"]), pr("", &[])]), ["ann", "bob", "cy"]);
    }

    #[test]
    fn the_lists_and_actions_of_a_pull_request_are_read() {
        let d: PrDetail = serde_json::from_str(r#"{"number":7,"reviewRequests":[{"__typename":"User","login":"bob"},{"__typename":"Team","name":"Core","slug":"core"}],"assignees":[{"login":"ann"}],"labels":[{"name":"bug","color":"d73a4a","description":"Broken"}],"autoMergeRequest":{"mergeMethod":"SQUASH","enabledBy":{"login":"ann"}}}"#).unwrap();
        assert_eq!(d.review_requests.iter().map(Requested::name).collect::<Vec<_>>(), ["bob", "core"]);
        assert_eq!((d.assignees[0].login.as_str(), d.labels[0].name.as_str()), ("ann", "bug"));
        assert_eq!(d.auto_merge_request.map(|a| a.merge_method), Some("SQUASH".to_string()));
        let none: PrDetail = serde_json::from_str(r#"{"number":8,"autoMergeRequest":null}"#).unwrap();
        assert!(none.auto_merge_request.is_none());
    }

    #[test]
    fn reads_gh_json() {
        let prs: Vec<Pr> = serde_json::from_str(r#"[{"number":7,"title":"Login","author":{"login":"ann"},"headRefName":"login","baseRefName":"main","isDraft":false,"reviewDecision":"APPROVED","statusCheckRollup":[{"__typename":"CheckRun","name":"ci","conclusion":"SUCCESS","status":"COMPLETED"}],"updatedAt":"2026-11-14T10:00:00Z"}]"#).unwrap();
        assert_eq!(prs[0].number, 7);
        assert_eq!(prs[0].author.login, "ann");
        assert_eq!(checks(&prs[0].status_check_rollup), Checks::Passing);
    }
}
