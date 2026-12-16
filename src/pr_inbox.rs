//! The open pull requests as an inbox (what needs you, what came back, what waits), and the
//! macOS notifications for what changes in them between two reads.

use crate::git::gh::{Author, Checks, Pr, checks};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where a pull request sits for me, in the order the list shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    /// Someone asked me to review it.
    Review,
    /// Mine, with changes requested or comments since my last push.
    Returned,
    /// Mine (or someone else's) with nothing for me to do.
    Waiting,
    /// Mine, approved, its checks green.
    Ready,
    /// Mine, a check failed.
    Failing,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Review, Group::Returned, Group::Waiting, Group::Ready, Group::Failing];

    pub fn title(self) -> &'static str {
        match self {
            Group::Review => "Needs your review",
            Group::Returned => "Returned to you",
            Group::Waiting => "Waiting on others",
            Group::Ready => "Ready to merge",
            Group::Failing => "Checks failing",
        }
    }

    /// What folds it (see `ui::fold_caption`).
    pub fn fold_key(self) -> &'static str {
        match self {
            Group::Review => "prs.group.review",
            Group::Returned => "prs.group.returned",
            Group::Waiting => "prs.group.waiting",
            Group::Ready => "prs.group.ready",
            Group::Failing => "prs.group.failing",
        }
    }
}

fn is(a: &Author, me: &str) -> bool {
    a.login.eq_ignore_ascii_case(me)
}

/// Someone else, and a person: the bots' comments don't send a pull request back.
fn other_person(a: &Author, me: &str) -> bool {
    !a.login.is_empty() && !is(a, me) && !a.login.ends_with("[bot]") && !a.login.starts_with("app/")
}

/// My pull request, with changes asked for or comments after the newest commit.
fn returned(p: &Pr, me: &str) -> bool {
    if p.review_decision.as_deref() == Some("CHANGES_REQUESTED") {
        return true;
    }
    // Without the commits' dates there is nothing to be "since".
    let Some(pushed) = p.commits.iter().map(|c| c.committed_date.as_str()).max() else { return false };
    p.comments.iter().any(|c| other_person(&c.author, me) && c.created_at.as_str() > pushed)
        || p.latest_reviews.iter().any(|r| other_person(&r.author, me) && r.state == "COMMENTED" && r.submitted_at.as_str() > pushed)
}

pub fn group(p: &Pr, me: &str) -> Group {
    if !is(&p.author, me) {
        return if p.review_requests.iter().any(|r| r.login.eq_ignore_ascii_case(me)) { Group::Review } else { Group::Waiting };
    }
    if returned(p, me) {
        return Group::Returned;
    }
    if p.is_draft {
        return Group::Waiting;
    }
    match checks(&p.status_check_rollup) {
        Checks::Failing => Group::Failing,
        Checks::Passing | Checks::None if p.review_decision.as_deref() == Some("APPROVED") => Group::Ready,
        _ => Group::Waiting,
    }
}

/// The pull requests by group (empty ones left out), each group in the list's own order.
pub fn grouped<'a>(prs: &'a [Pr], me: &str) -> Vec<(Group, Vec<&'a Pr>)> {
    Group::ALL.into_iter().map(|g| (g, prs.iter().filter(|p| group(p, me) == g).collect::<Vec<_>>())).filter(|(_, l)| !l.is_empty()).collect()
}

/// What one read of a pull request says that a notification cares about.
#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    pub title: String,
    /// My review is asked for.
    pub requested: bool,
    pub mine: bool,
    pub checks: Checks,
    /// Comments and reviews by other people.
    pub activity: usize,
}

pub fn snap(p: &Pr, me: &str) -> Snap {
    let mine = is(&p.author, me);
    Snap {
        title: format!("#{} {}", p.number, p.title),
        requested: !mine && p.review_requests.iter().any(|r| r.login.eq_ignore_ascii_case(me)),
        mine,
        checks: checks(&p.status_check_rollup),
        activity: p.comments.iter().filter(|c| other_person(&c.author, me)).count() + p.latest_reviews.iter().filter(|r| other_person(&r.author, me)).count(),
    }
}

/// What to tell about between two reads: (title, text) of each notification. A pull request
/// not seen before only counts for a request (it may be new); the rest needs something to
/// compare with.
pub fn changes(before: &HashMap<u64, Snap>, now: &HashMap<u64, Snap>) -> Vec<(&'static str, String)> {
    let mut numbers: Vec<&u64> = now.keys().collect();
    numbers.sort();
    let mut out = Vec::new();
    for n in numbers {
        let (new, old) = (&now[n], before.get(n));
        if new.requested && !old.is_some_and(|o| o.requested) {
            out.push(("Review requested", new.title.clone()));
        }
        let Some(old) = old.filter(|_| new.mine) else { continue };
        if old.checks == Checks::Pending && matches!(new.checks, Checks::Passing | Checks::Failing) {
            out.push((if new.checks == Checks::Passing { "Checks passed" } else { "Checks failed" }, new.title.clone()));
        }
        if new.activity > old.activity {
            out.push(("New comment on your pull request", new.title.clone()));
        }
    }
    out
}

static NOTIFY: AtomicBool = AtomicBool::new(true);

/// Whether pull request changes notify (the Settings switch).
pub fn notify_on() -> bool {
    NOTIFY.load(Ordering::Relaxed)
}

pub fn set_notify(on: bool) {
    NOTIFY.store(on, Ordering::Relaxed);
}

/// A macOS notification. The same text isn't shown twice within ten minutes (every window
/// reads the same pull requests).
pub fn notify(title: &str, text: &str) {
    static SHOWN: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
    if cfg!(test) {
        return;
    }
    let key = format!("{title}\n{text}");
    {
        let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
        shown.retain(|(_, at)| at.elapsed().as_secs() < 600);
        if shown.iter().any(|(k, _)| *k == key) {
            return;
        }
        shown.push((key, std::time::Instant::now()));
    }
    // The text goes in as arguments, never into the script.
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run"])
        .args([title, text])
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::gh::{Check, Comment, PrCommit, Requested, Review};

    fn pr(n: u64, author: &str) -> Pr {
        Pr { number: n, title: format!("T{n}"), author: Author { login: author.into() }, ..Default::default() }
    }

    fn check(conclusion: &str) -> Check {
        Check { conclusion: Some(conclusion.into()), ..Default::default() }
    }

    #[test]
    fn open_pull_requests_are_sorted_into_the_inbox_groups() {
        let mut ask = pr(1, "ann");
        ask.review_requests = vec![Requested { login: "ME".into(), ..Default::default() }];
        assert_eq!(group(&ask, "me"), Group::Review);
        // Someone else's, nothing asked of me.
        assert_eq!(group(&pr(2, "ann"), "me"), Group::Waiting);

        let mut mine = pr(3, "me");
        assert_eq!(group(&mine, "me"), Group::Waiting);
        mine.status_check_rollup = vec![check("SUCCESS")];
        mine.review_decision = Some("APPROVED".into());
        assert_eq!(group(&mine, "me"), Group::Ready);
        mine.review_decision = Some("REVIEW_REQUIRED".into());
        assert_eq!(group(&mine, "me"), Group::Waiting);
        mine.status_check_rollup.push(check("FAILURE"));
        assert_eq!(group(&mine, "me"), Group::Failing);
        mine.is_draft = true;
        assert_eq!(group(&mine, "me"), Group::Waiting, "a draft isn't failing at anyone");

        let mut back = pr(4, "me");
        back.review_decision = Some("CHANGES_REQUESTED".into());
        assert_eq!(group(&back, "me"), Group::Returned);
    }

    #[test]
    fn comments_after_the_last_push_return_a_pull_request() {
        let mut p = pr(5, "me");
        p.commits = vec![PrCommit { committed_date: "2026-12-01T10:00:00Z".into(), ..Default::default() }, PrCommit { committed_date: "2026-12-02T10:00:00Z".into(), ..Default::default() }];
        let said = |who: &str, at: &str| Comment { author: Author { login: who.into() }, created_at: at.into(), ..Default::default() };
        p.comments = vec![said("ann", "2026-12-01T12:00:00Z"), said("me", "2026-12-03T12:00:00Z"), said("ci[bot]", "2026-12-03T13:00:00Z")];
        assert_eq!(group(&p, "me"), Group::Waiting, "before the push, mine, and a bot's don't count");
        p.comments.push(said("ann", "2026-12-03T14:00:00Z"));
        assert_eq!(group(&p, "me"), Group::Returned);
        p.comments.clear();
        p.latest_reviews = vec![Review { author: Author { login: "bob".into() }, state: "COMMENTED".into(), submitted_at: "2026-12-04T09:00:00Z".into(), ..Default::default() }];
        assert_eq!(group(&p, "me"), Group::Returned);
    }

    #[test]
    fn groups_keep_their_order_and_leave_out_the_empty() {
        let mut a = pr(1, "ann");
        a.review_requests = vec![Requested { login: "me".into(), ..Default::default() }];
        let list = vec![pr(2, "bob"), a, pr(3, "cy")];
        let g = grouped(&list, "me");
        assert_eq!(g.iter().map(|(g, l)| (*g, l.iter().map(|p| p.number).collect::<Vec<_>>())).collect::<Vec<_>>(), [(Group::Review, vec![1]), (Group::Waiting, vec![2, 3])]);
    }

    #[test]
    fn notifications_tell_only_what_changed_and_not_what_was_always_so() {
        let mine = |checks: Checks, activity: usize| Snap { title: "#1 Mine".into(), requested: false, mine: true, checks, activity };
        let theirs = |requested: bool| Snap { title: "#2 Theirs".into(), requested, mine: false, checks: Checks::None, activity: 0 };
        let map = |a: Snap, b: Snap| HashMap::from([(1, a), (2, b)]);
        let before = map(mine(Checks::Pending, 1), theirs(false));
        // Nothing changed: silence.
        assert!(changes(&before, &before).is_empty());
        let now = map(mine(Checks::Failing, 2), theirs(true));
        assert_eq!(
            changes(&before, &now),
            [("Checks failed", "#1 Mine".to_string()), ("New comment on your pull request", "#1 Mine".to_string()), ("Review requested", "#2 Theirs".to_string())]
        );
        // A pull request not read before: a request counts, checks and comments have no "before".
        let fresh = HashMap::from([(1, mine(Checks::Passing, 3)), (2, theirs(true))]);
        assert_eq!(changes(&HashMap::new(), &fresh), [("Review requested", "#2 Theirs".to_string())]);
        // Already asked before: not again.
        assert!(changes(&now, &now).is_empty());
    }
}
