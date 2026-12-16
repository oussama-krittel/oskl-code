//! The Pull requests list, shown in Review mode under the source switch: the repository's pull
//! requests (read with `gh`), filtered by state; a click reviews one in its own tab. With several
//! repositories, each has a root row and its own pull requests under it.

use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::git::gh::{self, Whose};
use crate::git_panel::pr::PrView;
use crate::pr_inbox::{self, Group, Snap};
use crate::request::Request;
use crate::theme;
use crate::ui::{self, px};
use gpui::prelude::*;
use gpui::*;
use std::collections::HashMap;
use std::path::PathBuf;

actions!(pr_panel, [Leave, Find]);
// The state tabs (Open, Merged…) step with ← → here: this list has no folders.
use crate::list_keys::{Collapse as PrevState, Down, Expand as NextState, Open, Preview, Refresh as Reload, Up};

pub fn bind_keys() {
    // Not while typing in the search box.
    let c = Some("PrPanel && !typing");
    crate::keybindings::collect([
        crate::keybindings::kb("escape", Leave, c),
        crate::keybindings::kb("/", Find, c),
    ]);
}

/// The fold key of a repository's group ("prs.repo.<name>"): `ui::fold_caption` wants a
/// `&'static str`, so each name's key is made once and kept.
fn repo_fold_key(name: &str) -> &'static str {
    static KEYS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, &'static str>>> = std::sync::OnceLock::new();
    let mut keys = KEYS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    keys.entry(name.to_string()).or_insert_with(|| Box::leak(format!("prs.repo.{name}").into_boxed_str()))
}

/// What a merged pull request is drawn in (one value for the panel and the review tab).
pub fn merged() -> Hsla {
    theme::c(0xc678dd)
}

const STATES: [(&str, &str); 4] = [("open", "Open"), ("merged", "Merged"), ("closed", "Closed"), ("all", "All")];

const WHOSE: [(Whose, &str); 3] = [(Whose::All, "Everyone's"), (Whose::ToReview, "To review"), (Whose::Mine, "Mine")];

/// How many a list reads at first, and how many more "Show more" adds.
const PAGE: usize = 50;

/// How old a list on screen gets before it's read again.
const STALE: std::time::Duration = std::time::Duration::from_secs(120);

/// What a list was read for: a repository, the state, whose, the words searched.
type ListKey = (PathBuf, &'static str, Whose, String);

type Listed = Result<Vec<gh::Pr>, String>;

pub struct PrPanel {
    focus: FocusHandle,
    root: Option<PathBuf>,
    /// One of `STATES`' keys.
    pub state: &'static str,
    /// Each repository's list per state as last read (switching back shows it at once while
    /// it's read again).
    lists: HashMap<ListKey, Listed>,
    /// Whose pull requests, the search box and what it asked for last, and how many to read.
    pub whose: Whose,
    search: Entity<Editor>,
    query: String,
    limit: usize,
    read_at: Option<std::time::Instant>,
    _typing: Option<Task<()>>,
    _subs: Vec<Subscription>,
    /// Lists still being read.
    pending: usize,
    selected: Option<(PathBuf, u64)>,
    _load: Vec<Task<()>>,
    /// The workspace's repositories (root, name) when there are several: each is listed under
    /// its own root row. Empty with one repository, whose root is `root`.
    groups: Vec<(PathBuf, String)>,
    /// The workspace's repositories (the picker's menu), and whether that menu is open.
    repos: Vec<Entity<crate::repo::Repo>>,
    menu: Option<ui::PopMenu<PrPanel>>,
    /// The one repository picked in the picker (None: all of them).
    only: Option<PathBuf>,
    list_scroll: ScrollHandle,
    /// Who gh is signed in as: open pull requests are grouped by what they ask of them.
    me: Option<String>,
    fetching_me: bool,
    /// Each repository's pull requests of mine and for my review as last read for the
    /// notifications (absent until the first read, which tells nothing).
    watched: HashMap<PathBuf, HashMap<u64, Snap>>,
}

/// One thing in a repository's list: an inbox group's heading (with how many are in it), or a row.
enum Item<'a> {
    Head(Group, usize),
    Row(&'a gh::Pr),
}

impl EventEmitter<Request> for PrPanel {}

impl PrPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.placeholder = "Search, or a number".into();
            e
        });
        let subs = vec![cx.subscribe(&search, |p, _, ev: &EditorEvent, cx| match ev {
            // A moment after the last letter.
            EditorEvent::Changed => {
                p._typing = Some(cx.spawn(async move |p, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                    p.update(cx, |p, cx| p.search_now(cx)).ok();
                }));
            }
            EditorEvent::Submit => p.search_now(cx),
            EditorEvent::Cancel => {
                p.search.update(cx, |e, cx| e.set_text("", cx));
                p.search_now(cx);
            }
            _ => {}
        })];
        // Drawn again now and then, so a list that's on screen is read again once it's old.
        cx.spawn(async move |p, cx| {
            loop {
                cx.background_executor().timer(STALE).await;
                if p.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        // Notifications: a first read a few seconds in, then as often as the lists are read.
        cx.spawn(async move |p, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(8)).await;
            loop {
                if p.update(cx, |p, cx| p.watch(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(STALE).await;
            }
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            root: None,
            state: "open",
            lists: HashMap::new(),
            whose: Whose::All,
            search,
            query: String::new(),
            limit: PAGE,
            read_at: None,
            _typing: None,
            _subs: subs,
            pending: 0,
            selected: None,
            _load: Vec::new(),
            groups: Vec::new(),
            repos: Vec::new(),
            menu: None,
            only: None,
            list_scroll: ScrollHandle::new(),
            me: None,
            fetching_me: false,
            watched: HashMap::new(),
        }
    }

    /// Who gh is signed in as, asked once (it's what the groups are about).
    fn fetch_me(&mut self, cx: &mut Context<Self>) {
        let (Some(root), false, None) = (self.roots().first().cloned(), self.fetching_me, &self.me) else { return };
        self.fetching_me = true;
        let task = cx.background_executor().spawn(async move { gh::viewer(&root) });
        cx.spawn(async move |p, cx| {
            let me = task.await;
            p.update(cx, |p, cx| {
                p.me = me;
                p.fetching_me = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads my pull requests and those waiting for my review, and tells (macOS notification)
    /// what changed since the last read: a review asked of me, checks done on mine, a comment on
    /// mine. The first read of a repository only remembers.
    fn watch(&mut self, cx: &mut Context<Self>) {
        if !pr_inbox::notify_on() {
            // Switched on again later, it starts afresh instead of telling what happened meanwhile.
            self.watched.clear();
            return;
        }
        let roots: Vec<PathBuf> = if self.groups.is_empty() { self.root.iter().cloned().collect() } else { self.groups.iter().map(|g| g.0.clone()).collect() };
        if roots.is_empty() {
            return;
        }
        let known = self.me.clone();
        let task = cx.background_executor().spawn(async move {
            let me = known.or_else(|| gh::viewer(&roots[0]))?;
            let read: Vec<_> = roots
                .into_iter()
                .filter_map(|root| {
                    let mut prs = gh::list(&root, "open", Whose::Mine, "", PAGE).ok()?;
                    let asked: Vec<_> = gh::list(&root, "open", Whose::ToReview, "", PAGE).ok()?.into_iter().filter(|a| !prs.iter().any(|p| p.number == a.number)).collect();
                    prs.extend(asked);
                    Some((root, prs))
                })
                .collect();
            Some((me, read))
        });
        cx.spawn(async move |p, cx| {
            let Some((me, read)) = task.await else { return };
            let notes = p
                .update(cx, |p, cx| {
                    p.me = Some(me.clone());
                    let mut notes = Vec::new();
                    for (root, prs) in read {
                        let now: HashMap<u64, Snap> = prs.iter().map(|x| (x.number, pr_inbox::snap(x, &me))).collect();
                        if let Some(before) = p.watched.get(&root) {
                            notes.extend(pr_inbox::changes(before, &now));
                        }
                        p.watched.insert(root, now);
                    }
                    cx.notify();
                    notes
                })
                .unwrap_or_default();
            if !notes.is_empty() && pr_inbox::notify_on() {
                cx.background_executor()
                    .spawn(async move {
                        for (title, text) in notes {
                            pr_inbox::notify(title, &text);
                        }
                    })
                    .detach();
            }
        })
        .detach();
    }

    /// The open pull requests read so far, for ⌘P: (repository, number, title, author).
    pub fn known(&self) -> Vec<(PathBuf, u64, String, String)> {
        let mut out: Vec<_> = self
            .lists
            .iter()
            .filter(|(k, _)| k.1 == "open" && k.2 == Whose::All)
            .filter_map(|(k, l)| Some((&k.0, l.as_ref().ok()?)))
            .flat_map(|(root, l)| l.iter().map(move |p| (root.clone(), p.number, p.title.clone(), p.author.login.clone())))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn key(&self, root: &std::path::Path) -> ListKey {
        (root.to_path_buf(), self.state, self.whose, self.query.clone())
    }

    fn listed(&self, root: &std::path::Path) -> Option<&Listed> {
        self.lists.get(&self.key(root))
    }

    /// Lists what the search box says now.
    fn search_now(&mut self, cx: &mut Context<Self>) {
        self._typing = None;
        let q = self.search.read(cx).text().trim().to_string();
        if q != self.query {
            self.query = q;
            self.limit = PAGE;
            self.reload(cx);
        }
    }

    fn pick(&mut self, state: &'static str, whose: Whose, cx: &mut Context<Self>) {
        (self.state, self.whose, self.limit) = (state, whose, PAGE);
        self.reload(cx);
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    /// The repositories whose pull requests are listed.
    fn roots(&self) -> Vec<PathBuf> {
        if self.groups.is_empty() { self.root.iter().cloned().collect() } else { self.groups.iter().filter(|g| self.only.as_ref().is_none_or(|o| *o == g.0)).map(|g| g.0.clone()).collect() }
    }

    /// The repository to list when the workspace has one; read the first time and when it changes.
    pub fn set_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.root.as_ref() != Some(&root) {
            self.root = Some(root);
            self.selected = None;
            if self.groups.is_empty() {
                self.reload(cx);
            }
        }
    }

    /// The workspace's repositories (the panel lists them all when there are several).
    pub fn set_repos(&mut self, repos: Vec<Entity<crate::repo::Repo>>, _shown: Entity<crate::repo::Repo>, cx: &mut Context<Self>) {
        let groups: Vec<_> = if repos.len() > 1 { repos.iter().map(|r| (r.read(cx).root.clone(), r.read(cx).name())).collect() } else { Vec::new() };
        self.repos = repos;
        if groups != self.groups {
            self.groups = groups;
            self.menu = None;
            if self.only.as_ref().is_some_and(|o| !self.groups.iter().any(|g| g.0 == *o)) {
                self.only = None;
            }
            self.reload(cx);
        }
    }

    /// The review tab in front (None: another tab): its row is marked in the list.
    pub fn set_pr(&mut self, pr: Option<Entity<PrView>>, cx: &mut Context<Self>) {
        if let Some(p) = &pr {
            let p = p.read(cx);
            let key = (p.repo.read(cx).root.clone(), p.number);
            if self.selected.as_ref() != Some(&key) {
                self.selected = Some(key);
                cx.notify();
            }
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.fetch_me(cx);
        let (state, roots, whose, limit) = (self.state, self.roots(), self.whose, self.limit);
        self.pending = roots.len();
        self.read_at = Some(std::time::Instant::now());
        self._load = roots
            .into_iter()
            .map(|root| {
                let key = self.key(&root);
                let query = self.query.clone();
                let task = cx.background_executor().spawn(async move { gh::list(&root, state, whose, &query, limit).map_err(|e| e.to_string()) });
                cx.spawn(async move |p, cx| {
                    let prs = task.await;
                    p.update(cx, |p, cx| {
                        p.lists.insert(key, prs);
                        p.pending = p.pending.saturating_sub(1);
                        cx.notify();
                    })
                    .ok();
                })
            })
            .collect();
        cx.notify();
    }

    fn render_row(&self, root: &PathBuf, group: usize, p: &gh::Pr, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let n = p.number;
        let state_color = match p.state.as_str() {
            "MERGED" => merged(),
            "CLOSED" => theme::danger(),
            _ if p.is_draft => theme::fg_muted(),
            _ => theme::success(),
        };
        let (check, check_color) = match gh::checks(&p.status_check_rollup) {
            gh::Checks::Passing => ("✓", theme::success()),
            gh::Checks::Failing => ("✗", theme::danger()),
            gh::Checks::Pending => ("●", theme::warning()),
            gh::Checks::None => ("", theme::fg_muted()),
        };
        let review = match (p.is_draft, p.review_decision.as_deref()) {
            (true, _) => Some(("draft", theme::fg_muted())),
            (_, Some("APPROVED")) => Some(("approved", theme::success())),
            (_, Some("CHANGES_REQUESTED")) => Some(("changes requested", theme::warning())),
            _ => None,
        };
        let age = github_time(&p.updated_at).map(crate::util::short_time).unwrap_or_default();
        let selected = self.selected.as_ref().is_some_and(|(r, s)| r == root && *s == n);
        let tip = format!("#{n} {}\n{} → {} · by {}", p.title, p.head_ref_name, p.base_ref_name, p.author.login);
        let root = root.clone();
        div()
            .id((SharedString::from(format!("pr-row-{group}")), n as usize))
            .debug_selector(move || format!("pr-row-{n}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(40.))
            .mx(px(8.))
            .px(px(8.))
            .rounded(theme::r_sm())
            .when(selected, |d| d.bg(if focused { theme::selected_focused() } else { theme::selected() }))
            .when(!selected, |d| d.hover(|s| s.bg(theme::ghost_hover())))
            .tooltip(ui::tooltip_text(tip))
            .on_click(cx.listener(move |p, ev: &ClickEvent, _, cx| {
                p.selected = Some((root.clone(), n));
                cx.emit(if ev.click_count() >= 2 { Request::OpenPr(root.clone(), n) } else { Request::PreviewPr(root.clone(), n) });
                cx.notify();
            }))
            .child(div().flex_none().self_start().mt(px(6.)).child(ui::small_icon("pull-request", state_color)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(theme::text_md())
                            .text_color(theme::fg())
                            .child(div().min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().child(p.title.clone()))
                            .when(!check.is_empty(), |d| d.child(div().flex_none().text_size(theme::text_sm()).text_color(check_color).child(check))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(theme::text_sm())
                            .text_color(theme::fg_muted())
                            .whitespace_nowrap()
                            .child(div().flex_none().child(format!("#{n}")))
                            .child(div().min_w_0().overflow_hidden().text_ellipsis().child(format!("· {}", p.author.login)))
                            .when(!age.is_empty(), |d| d.child(div().flex_none().child(format!("· {age}"))))
                            .when_some(review, |d, (t, c)| d.child(div().flex_none().text_color(c).child(format!("· {t}")))),
                    ),
            )
    }

    /// What a repository's list says instead of rows: (icon, title, hint). None when it has rows.
    fn problem(&self, shown: &Listed) -> Option<(&'static str, String, String)> {
        let name = STATES.iter().find(|(k, _)| *k == self.state).map_or("", |s| s.1).to_lowercase();
        match shown {
            Err(e) if e.contains("No such file") || e.contains("not found") => Some(("pull-request", "GitHub CLI not found".into(), "Install it (brew install gh), then sign in with gh auth login.".into())),
            Err(e) if e.contains("auth") => Some(("pull-request", "Sign in to GitHub".into(), "Run gh auth login in a terminal, then refresh.".into())),
            Err(e) => Some(("warning", "Couldn't list the pull requests".into(), e.lines().next().unwrap_or("").to_string())),
            Ok(l) if l.is_empty() && !self.query.is_empty() => Some(("search", "Nothing found".into(), format!("No pull request here matches \u{201c}{}\u{201d}.", self.query))),
            Ok(l) if l.is_empty() && self.whose == Whose::ToReview => Some(("check", "Nothing to review".into(), "No pull request is waiting for your review.".into())),
            Ok(l) if l.is_empty() => Some(("pull-request", if self.state == "all" { "No pull requests".into() } else { format!("No {name} pull requests") }, "Pick another state above.".into())),
            Ok(_) => None,
        }
    }

    /// The repositories drawn, with their names (empty with one repository, which has no group row).
    fn shown_groups(&self) -> Vec<(PathBuf, String)> {
        if self.groups.is_empty() { self.root.iter().map(|r| (r.clone(), String::new())).collect() } else { self.groups.iter().filter(|g| self.only.as_ref().is_none_or(|o| *o == g.0)).cloned().collect() }
    }

    /// A repository's pull requests as last read (none while unread, or when the read failed).
    fn rows(&self, root: &PathBuf) -> &[gh::Pr] {
        match self.listed(root) {
            Some(Ok(l)) => l,
            _ => &[],
        }
    }

    /// A repository's list as drawn: open ones under their inbox group's heading (while a group
    /// is folded only the heading), the rest as they were read.
    fn layout(&self, root: &PathBuf) -> Vec<Item<'_>> {
        let rows = self.rows(root);
        let Some(me) = self.me.as_deref().filter(|_| self.state == "open") else { return rows.iter().map(Item::Row).collect() };
        pr_inbox::grouped(rows, me)
            .into_iter()
            .flat_map(|(g, l)| {
                let (n, open) = (l.len(), !ui::is_folded(g.fold_key()));
                std::iter::once(Item::Head(g, n)).chain(l.into_iter().filter(move |_| open).map(Item::Row))
            })
            .collect()
    }

    /// The rows the keyboard walks: (repository, number, index among the list's children).
    fn slots(&self) -> Vec<(PathBuf, u64, usize)> {
        let (many, mut at, mut out) = (!self.groups.is_empty(), 0, Vec::new());
        if ui::is_folded("prs.list") {
            return out;
        }
        for (root, name) in self.shown_groups() {
            if many {
                at += 1;
                if ui::is_folded(repo_fold_key(&name)) {
                    continue;
                }
            }
            let rows = self.rows(&root);
            at += rows.is_empty() as usize;
            for item in self.layout(&root) {
                if let Item::Row(p) = item {
                    out.push((root.clone(), p.number, at));
                }
                at += 1;
            }
            // Show more.
            at += (rows.len() >= self.limit) as usize;
        }
        out
    }

    /// ↑/↓: the selected row moves (None: the first), staying in view.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let slots = self.slots();
        let now = self.selected.as_ref().and_then(|(r, n)| slots.iter().position(|s| s.0 == *r && s.1 == *n));
        let to = match now {
            Some(i) => (i as isize + by).clamp(0, slots.len() as isize - 1) as usize,
            None => 0,
        };
        if let Some((root, n, at)) = slots.get(to) {
            self.selected = Some((root.clone(), *n));
            self.list_scroll.scroll_to_item(*at);
            cx.notify();
        }
    }

    fn step_state(&mut self, by: isize, cx: &mut Context<Self>) {
        let i = STATES.iter().position(|s| s.0 == self.state).unwrap_or(0) as isize;
        self.pick(STATES[(i + by).rem_euclid(STATES.len() as isize) as usize].0, self.whose, cx);
    }

    /// A button under an empty state's text.
    fn retry(id: &'static str, label: &'static str, cx: &mut Context<Self>, run: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> Stateful<Div> {
        ui::button(id, label, None, ui::Btn::Secondary).debug_selector(move || id.to_string()).on_click(cx.listener(move |p, _, _, cx| run(p, cx)))
    }

    /// One repository's heading, which folds its rows.
    fn group_head(&self, name: &str, n: Option<usize>, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity().downgrade();
        ui::fold_caption(repo_fold_key(name), name.to_string(), move |_, cx| {
            me.update(cx, |_, cx| cx.notify()).ok();
        })
        .debug_selector({
            let name = name.to_string();
            move || format!("pr-repo-{name}")
        })
        .mt(px(4.))
        .when_some(n.filter(|n| *n > 0), |d, n| d.child(ui::count(n.to_string())))
    }

    fn render_list(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let segment = |key: &'static str, label: &'static str, on: bool| ui::segment(key, label, on).debug_selector(move || format!("pr-filter-{key}"));
        let groups = self.shown_groups();
        let loading = self.pending > 0;
        let count: Option<usize> = groups.iter().map(|g| self.listed(&g.0).and_then(|l| l.as_ref().ok()).map(|l| l.len())).sum();
        let any_read = groups.iter().any(|g| self.listed(&g.0).is_some());
        let many = !self.groups.is_empty();
        let focused = self.focus.contains_focused(window, cx);
        let folded = ui::is_folded("prs.list");
        let body: AnyElement = match groups.first() {
            _ if folded => div().into_any_element(),
            None => ui::empty_state("pull-request", "No repository", "Open a folder with a GitHub repository.").into_any_element(),
            Some(_) if !any_read => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .flex_col()
                .gap(px(8.))
                .debug_selector(|| "pr-loading".into())
                .child(fetching("pr-loading", false))
                .child(div().text_color(theme::fg_muted()).child("Fetching pull requests from GitHub…"))
                .into_any_element(),
            Some((root, _)) if !many => match self.listed(root).and_then(|l| self.problem(l).map(|p| (p, l.is_err()))) {
                Some(((icon, title, hint), failed)) => {
                    let state = self.state;
                    ui::empty_state(icon, title, hint)
                        .when(failed, |d| d.child(Self::retry("pr-retry", "Retry", cx, |p, cx| p.reload(cx))))
                        .when(!failed && state != "all" && self.query.is_empty(), |d| d.child(Self::retry("pr-show-all", "Show all", cx, |p, cx| p.pick("all", Whose::All, cx))))
                        .into_any_element()
                }
                None => self.render_rows(root, 0, focused, cx).into_any_element(),
            },
            Some(_) => {
                let mut kids: Vec<AnyElement> = Vec::new();
                for (gi, (root, name)) in groups.iter().enumerate() {
                    let l = self.listed(root);
                    kids.push(self.group_head(name, l.and_then(|l| l.as_ref().ok()).map(|l| l.len()), cx).into_any_element());
                    if ui::is_folded(repo_fold_key(name)) {
                        continue;
                    }
                    let note = |t: String| div().px(px(16.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(t).into_any_element();
                    match l.map(|l| (self.problem(l), l)) {
                        None => kids.push(note("Reading…".into())),
                        Some((Some((_, title, hint)), _)) => kids.push(note(if hint.starts_with("Pick") { title } else { format!("{title}: {hint}") })),
                        Some((None, _)) => kids.extend(self.row_els(root, gi, focused, cx)),
                    }
                }
                self.scroller(kids).into_any_element()
            }
        };
        let me = cx.entity().downgrade();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                ui::fold_caption("prs.list", "Pull requests", move |_, cx| {
                    me.update(cx, |_, cx| cx.notify()).ok();
                })
                .when_some(count.filter(|c| *c > 0), |d, c| d.child(ui::count(c.to_string())))
                .child(ui::icon_button("pr-new", "plus").debug_selector(|| "pr-new".into()).tooltip(ui::tooltip("Open a pull request from the current branch")).on_click(cx.listener(|_, _, _, cx| cx.emit(Request::NewPr))))
                .child(
                    ui::icon_button("pr-refresh", "refresh")
                        .debug_selector(|| "pr-refresh".into())
                        .tooltip(ui::tooltip("Read them again (R)"))
                        .when(!loading, |b| b.on_click(cx.listener(|p, _, _, cx| p.reload(cx)))),
                ),
            )
            .when(many && !folded, |d| d.child(self.picker(window, cx)))
            // Read again with a list shown: a thin bar running under the caption.
            .child(div().flex_none().h(px(2.)).w_full().when(loading && any_read, |d| d.debug_selector(|| "pr-refreshing".into()).child(progress_bar("pr-refresh-bar", None))))
            .when(!folded, |d| {
                let searching = self.search.focus_handle(cx).contains_focused(window, cx);
                d.child(ui::field(self.search.clone(), searching).id("pr-search").debug_selector(|| "pr-search".into()).flex_none().mx(px(8.)).mb(px(6.)))
                    .child(ui::segmented().mx(px(8.)).mb(px(6.)).children(WHOSE.map(|(w, label)| {
                        ui::segment(("pr-whose", w as usize), label, self.whose == w).debug_selector(move || format!("pr-whose-{w:?}")).on_click(cx.listener(move |p, _, _, cx| p.pick(p.state, w, cx)))
                    })))
                    .child(ui::segmented().mx(px(8.)).mb(px(6.)).children(STATES.map(|(key, label)| {
                        segment(key, label, self.state == key).on_click(cx.listener(move |p, _, _, cx| p.pick(key, p.whose, cx)))
                    })))
            })
            .child(body)
            .into_any_element()
    }

    /// The repository picker (with several repositories): limits the list to one of them, which
    /// also becomes the workspace's current repository; "All repositories" lists them all.
    fn picker(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = self.only.as_ref().and_then(|o| self.groups.iter().find(|g| g.0 == *o)).map(|g| g.1.clone());
        div()
            .id("pr-repo-picker")
            .debug_selector(|| "pr-repo-picker".into())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(theme::row_h())
            .mx(px(8.))
            .mb(px(4.))
            .px(px(8.))
            .rounded(theme::r_sm())
            .border_1()
            .border_color(if self.menu.is_some() { theme::focus_border() } else { theme::border() })
            .hover(|s| s.bg(theme::ghost_hover()))
            .tooltip(ui::tooltip("Whose pull requests are listed"))
            .child(match &name {
                Some(n) => ui::repo_badge(n).into_any_element(),
                None => ui::small_icon("repo", theme::fg_dim()).into_any_element(),
            })
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(theme::fg()).child(name.unwrap_or_else(|| "All repositories".into())))
            .child(ui::small_icon("chevron-down", theme::fg_dim()))
            .on_click(cx.listener(|p, _, _, cx| {
                p.menu = if p.menu.is_some() { None } else { Some(ui::PopMenu::below(p.repo_menu(cx), false)) };
                cx.notify();
            }))
            .children(self.menu.as_ref().map(|m| ui::pop_menu(m, |p| &mut p.menu, window, cx)))
    }

    /// The picker's menu: all repositories, then each one with its branch.
    fn repo_menu(&self, cx: &App) -> Vec<Option<ui::PopItem<Self>>> {
        let mut out = vec![ui::pop_item("All repositories", "", |p: &mut Self, _, cx| {
            p.only = None;
            p.reload(cx);
        })
        .map(|i| i.checked(self.only.is_none()).sel("pr-repo-item-all"))];
        for r in &self.repos {
            let repo = r.read(cx);
            let (root, name) = (repo.root.clone(), repo.name());
            let on = self.only.as_ref() == Some(&root);
            out.push(
                ui::pop_item(name.clone(), repo.branch_label(), move |p: &mut Self, _, cx| {
                    p.only = Some(root.clone());
                    p.reload(cx);
                    cx.emit(Request::SelectRepo(root.clone()));
                })
                .map(|i| i.checked(on).sel(format!("pr-repo-item-{name}"))),
            );
        }
        out
    }

    /// The scrolling list: its children are group headings, notes and rows, in the order `slots` counts.
    fn scroller(&self, kids: Vec<AnyElement>) -> Stateful<Div> {
        div().id("pr-list").flex().flex_col().gap(px(2.)).flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.list_scroll).child(crate::ui::scrollbar(&self.list_scroll)).pb(px(8.)).children(kids)
    }

    /// An inbox group's heading: its name and how many, folding its rows.
    fn inbox_head(&self, g: Group, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let key = g.fold_key();
        ui::fold_caption(key, g.title(), move |_, cx| {
            me.update(cx, |_, cx| cx.notify()).ok();
        })
        .debug_selector(move || format!("pr-group-{key}"))
        .child(ui::count(n.to_string()))
        .into_any_element()
    }

    fn row_els(&self, root: &PathBuf, group: usize, focused: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut els: Vec<AnyElement> = self
            .layout(root)
            .into_iter()
            .map(|item| match item {
                Item::Head(g, n) => self.inbox_head(g, n, cx),
                Item::Row(p) => self.render_row(root, group, p, focused, cx).into_any_element(),
            })
            .collect();
        // As many as were asked for: there may be more.
        if self.rows(root).len() >= self.limit {
            els.push(
                ui::button(("pr-more", group), "Show more", None, ui::Btn::Ghost)
                    .debug_selector(|| "pr-more".into())
                    .mx(px(8.))
                    .on_click(cx.listener(|p, _, _, cx| {
                        p.limit += PAGE;
                        p.reload(cx);
                    }))
                    .into_any_element(),
            );
        }
        els
    }

    /// One repository's rows, scrolling in a list of their own.
    fn render_rows(&self, root: &PathBuf, group: usize, focused: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        self.scroller(self.row_els(root, group, focused, cx))
    }
}

impl Render for PrPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending == 0 && window.is_window_active() && self.read_at.is_some_and(|t| t.elapsed() > STALE) {
            self.reload(cx);
        }
        let typing = self.search.focus_handle(cx).contains_focused(window, cx);
        div()
            .key_context(if typing { "PrPanel ListPanel typing" } else { "PrPanel ListPanel" })
            .on_action(cx.listener(|p, _: &Find, window, cx| window.focus(&p.search.focus_handle(cx), cx)))
            .track_focus(&self.focus)
            .on_action(cx.listener(|p, _: &Down, _, cx| p.step(1, cx)))
            .on_action(cx.listener(|p, _: &Up, _, cx| p.step(-1, cx)))
            .on_action(cx.listener(|p, _: &Open, _, cx| {
                if let Some((root, n)) = p.selected.clone().filter(|s| p.slots().iter().any(|x| x.0 == s.0 && x.1 == s.1)) {
                    cx.emit(Request::OpenPr(root, n));
                }
            }))
            .on_action(cx.listener(|p, _: &Preview, _, cx| {
                if let Some((root, n)) = p.selected.clone().filter(|s| p.slots().iter().any(|x| x.0 == s.0 && x.1 == s.1)) {
                    cx.emit(Request::PreviewPr(root, n));
                }
            }))
            .on_action(cx.listener(|p, _: &Reload, _, cx| {
                if p.pending == 0 {
                    p.reload(cx)
                }
            }))
            .on_action(cx.listener(|p, _: &PrevState, _, cx| p.step_state(-1, cx)))
            .on_action(cx.listener(|p, _: &NextState, _, cx| p.step_state(1, cx)))
            .on_action(cx.listener(|p, _: &Leave, window, cx| {
                if p.menu.take().is_some() {
                    cx.notify();
                } else {
                    window.dispatch_action(Box::new(crate::workspace::FocusEditor), cx);
                }
            }))
            .relative()
            .size_full()
            .text_size(theme::text_md())
            .child(self.render_list(window, cx))
    }
}

/// GitHub's "2026-11-14T10:00:00Z" as seconds since 1970.
pub fn github_time(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|t| t.timestamp())
}

#[cfg(test)]
mod tests {
    use super::github_time as updated_at;

    #[test]
    fn reads_github_times() {
        assert_eq!(updated_at("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(updated_at("2026-11-14T10:00:00Z"), Some(1_794_650_400));
        assert_eq!(updated_at("soon"), None);
    }
}

/// A turning arrow while something is read.
/// Bringing something down from GitHub: an arrow dropping into its tray, over a running bar
/// (`big` for a whole page; small for a list).
pub(crate) fn fetching(id: &'static str, big: bool) -> Div {
    let (icon, bar) = if big { (30., 200.) } else { (18., 110.) };
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(if big { 12. } else { 8. }))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .size(px(icon + 8.))
                .overflow_hidden()
                .child(
                    div()
                        .relative()
                        .child(ui::icon("arrow-down", theme::accent_text()).size(px(icon)))
                        .with_animation(SharedString::from(format!("{id}-arrow")), Animation::new(std::time::Duration::from_millis(1100)).repeat(), move |d, t| {
                            // Drops in, settles, fades into the tray.
                            let y = -icon * 0.6 + icon * 0.75 * t.min(0.7) / 0.7;
                            d.top(px(y)).opacity(if t > 0.75 { (1. - t) * 4. } else { 1. })
                        }),
                )
                .child(div().flex_none().w(px(icon * 0.9)).h(px(2.)).rounded(px(1.)).bg(theme::fg_muted())),
        )
        .child(progress_bar(id, Some(bar)))
}

/// A bar with a piece running along it (how long is unknown): `width`, else all there is.
pub(crate) fn progress_bar(id: &'static str, width: Option<f32>) -> Div {
    div()
        .relative()
        .h(px(if width.is_some() { 3. } else { 2. }))
        .when_some(width, |d, w| d.w(px(w)))
        .when(width.is_none(), |d| d.w_full())
        .rounded(px(2.))
        .overflow_hidden()
        .bg(theme::border())
        .child(
            div()
                .absolute()
                .top_0()
                .h_full()
                .w(relative(0.35))
                .rounded(px(2.))
                .bg(theme::accent())
                .with_animation(SharedString::from(format!("{id}-run")), Animation::new(std::time::Duration::from_millis(1200)).repeat().with_easing(ease_in_out), |d, t| d.left(relative(-0.35 + 1.35 * t))),
        )
}

pub(crate) fn spinner(id: impl Into<ElementId>, size: f32) -> impl IntoElement {
    ui::icon("refresh", theme::fg_muted())
        .size(px(size))
        .with_animation(id, Animation::new(std::time::Duration::from_millis(900)).repeat(), |icon, t| icon.with_transformation(Transformation::rotate(percentage(t))))
}
