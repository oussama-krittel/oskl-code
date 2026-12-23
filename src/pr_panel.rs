//! The Pull requests sidebar: the repository's pull requests (read with `gh`), filtered by
//! state; a click reviews one in its own tab (its files' tree is in the tab, beside the diff).

use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::git::gh::{self, Whose};
use crate::git_panel::pr::PrView;
use crate::request::Request;
use crate::theme;
use crate::ui::{self, px};
use gpui::prelude::*;
use gpui::*;
use std::path::PathBuf;

const STATES: [(&str, &str); 4] = [("open", "Open"), ("merged", "Merged"), ("closed", "Closed"), ("all", "All")];

const WHOSE: [(Whose, &str); 3] = [(Whose::All, "Everyone's"), (Whose::ToReview, "To review"), (Whose::Mine, "Mine")];

/// What a list was read for: a repository, the state, whose, the words searched.
type Key = (PathBuf, &'static str, Whose, String);

pub struct PrPanel {
    focus: FocusHandle,
    /// The repository in front (New pull request is for it).
    root: Option<PathBuf>,
    /// The repositories listed: the ones picked (Source Control's too), each under its name when
    /// there are several.
    roots: Vec<PathBuf>,
    /// One of `STATES`' keys.
    pub state: &'static str,
    pub whose: Whose,
    /// The search box, and the words listed now (a moment after they're typed).
    search: Entity<Editor>,
    query: String,
    _typing: Option<Task<()>>,
    /// Each repository's list of each choice as last read (switching back shows it at once while
    /// it's read again).
    lists: std::collections::HashMap<Key, Result<Vec<gh::Pr>, String>>,
    /// The state being read with gh.
    loading: Option<&'static str>,
    selected: Option<(PathBuf, u64)>,
    _load: Option<Task<()>>,
    /// The workspace's repositories (a picker shows when there are several, the same one as
    /// Source Control's) and the one shown.
    repos: Vec<Entity<crate::repo::Repo>>,
    picked: Vec<Entity<crate::repo::Repo>>,
    current: Option<Entity<crate::repo::Repo>>,
    pub(crate) repo_menu: bool,
    pub(crate) repo_several: bool,
    /// Repositories whose pull requests are folded away (several picked).
    folded: std::collections::HashSet<PathBuf>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Request> for PrPanel {}

impl PrPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.placeholder = "Search, or a number".into();
            e.ui_size = Some(12.);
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
        Self {
            focus: cx.focus_handle(),
            root: None,
            roots: Vec::new(),
            state: "open",
            whose: Whose::All,
            search,
            query: String::new(),
            _typing: None,
            lists: Default::default(),
            loading: None,
            selected: None,
            _load: None,
            repos: Vec::new(),
            picked: Vec::new(),
            current: None,
            repo_menu: false,
            repo_several: false,
            folded: Default::default(),
            _subs: subs,
        }
    }

    fn key(&self, root: &std::path::Path) -> Key {
        (root.to_path_buf(), self.state, self.whose, self.query.clone())
    }

    /// Lists what the search box says now.
    fn search_now(&mut self, cx: &mut Context<Self>) {
        self._typing = None;
        let q = self.search.read(cx).text().trim().to_string();
        if q != self.query {
            // Lists of earlier searches aren't kept.
            self.lists.retain(|k, _| k.3.is_empty());
            self.query = q;
            self.reload(cx);
        }
    }

    fn pick(&mut self, state: &'static str, whose: Whose, cx: &mut Context<Self>) {
        (self.state, self.whose) = (state, whose);
        self.reload(cx);
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    /// The repositories to list and the one in front; read when a new one is listed.
    pub fn set_roots(&mut self, roots: Vec<PathBuf>, front: PathBuf, cx: &mut Context<Self>) {
        self.root = Some(front);
        if self.roots != roots {
            let new = roots.iter().any(|r| !self.lists.contains_key(&self.key(r)));
            self.roots = roots;
            if new {
                self.reload(cx);
            }
            cx.notify();
        }
    }

    /// The workspace's repositories and the one shown (Source Control's too).
    pub fn set_repos(&mut self, repos: Vec<Entity<crate::repo::Repo>>, current: Entity<crate::repo::Repo>, picked: Vec<Entity<crate::repo::Repo>>, cx: &mut Context<Self>) {
        if self.current.as_ref() != Some(&current) || self.repos != repos || self.picked != picked {
            self.repos = repos;
            self.picked = picked;
            self.current = Some(current);
            cx.notify();
        }
    }

    /// The review tab in front (None: another tab): its row is marked in the list.
    pub fn set_pr(&mut self, pr: Option<Entity<PrView>>, cx: &mut Context<Self>) {
        if let Some(p) = &pr {
            let n = (p.read(cx).repo.read(cx).root.clone(), p.read(cx).number);
            if self.selected.as_ref() != Some(&n) {
                self.selected = Some(n);
                cx.notify();
            }
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.roots.is_empty() {
            return;
        }
        let state = self.state;
        self.loading = Some(state);
        // Each repository at the same time.
        let tasks: Vec<_> = self
            .roots
            .iter()
            .map(|root| {
                let (key, whose) = (self.key(root), self.whose);
                cx.background_executor().spawn(async move {
                    let prs = gh::list(&key.0, state, whose, &key.3, 100).map_err(|e| e.to_string());
                    (key, prs)
                })
            })
            .collect();
        self._load = Some(cx.spawn(async move |p, cx| {
            let mut got = Vec::new();
            for t in tasks {
                got.push(t.await);
            }
            p.update(cx, |p, cx| {
                for (key, prs) in got {
                    p.lists.insert(key, prs);
                }
                p.loading = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn render_row(&self, p: &gh::Pr, root: &PathBuf, cx: &mut Context<Self>) -> impl IntoElement {
        let n = p.number;
        let root = root.clone();
        let state_color = match p.state.as_str() {
            "MERGED" => rgb(0xa371f7).into(),
            "CLOSED" => theme::git_deleted(),
            _ if p.is_draft => theme::fg_muted(),
            _ => theme::git_added(),
        };
        let (check, check_color) = match gh::checks(&p.status_check_rollup) {
            gh::Checks::Passing => ("✓", theme::git_added()),
            gh::Checks::Failing => ("✗", theme::git_deleted()),
            gh::Checks::Pending => ("●", theme::git_modified()),
            gh::Checks::None => ("", theme::fg_muted()),
        };
        let review = match (p.is_draft, p.review_decision.as_deref()) {
            (true, _) => Some(("draft", theme::fg_muted())),
            (_, Some("APPROVED")) => Some(("approved", theme::git_added())),
            (_, Some("CHANGES_REQUESTED")) => Some(("changes requested", theme::git_deleted())),
            _ => None,
        };
        let age = github_time(&p.updated_at).map(crate::util::short_time).unwrap_or_default();
        let selected = self.selected.as_ref() == Some(&(root.clone(), n));
        let tip = format!("#{n} {}\n{} → {} · by {}", p.title, p.head_ref_name, p.base_ref_name, p.author.login);
        div()
            .id(("pr-row", n as usize))
            .debug_selector(move || format!("pr-row-{n}"))
            .flex()
            .gap(px(7.))
            .mx(px(6.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::selected()))
            .when(!selected, |d| d.hover(|s| s.bg(theme::hover())))
            .tooltip(ui::tooltip_text(tip))
            .on_click(cx.listener(move |p, _, _, cx| {
                p.selected = Some((root.clone(), n));
                cx.emit(Request::OpenPr(root.clone(), n));
                cx.notify();
            }))
            .child(div().flex_none().pt(px(2.)).child(ui::icon("pull-request", state_color).size(px(13.))))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg_bright()).child(p.title.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(10.5))
                            .text_color(theme::fg_muted())
                            .whitespace_nowrap()
                            .child(div().flex_none().child(format!("#{n}")))
                            .child(div().min_w_0().overflow_hidden().text_ellipsis().child(format!("· {}", p.author.login)))
                            .when(!age.is_empty(), |d| d.child(div().flex_none().child(format!("· {age}"))))
                            .when_some(review, |d, (t, c)| d.child(div().flex_none().text_color(c).child(format!("· {t}"))))
                            .child(div().flex_1())
                            .when(!check.is_empty(), |d| d.child(div().flex_none().text_color(check_color).child(check))),
                    ),
            )
    }

    /// Several repositories: each one's pull requests under its name.
    fn render_groups(&self, state_name: &str, cx: &mut Context<Self>) -> AnyElement {
        let groups: Vec<AnyElement> = self
            .roots
            .clone()
            .iter()
            .map(|root| {
                let name = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let list = self.lists.get(&self.key(root));
                let note = |text: String| div().pl(px(22.)).pr(px(10.)).py(px(3.)).text_color(theme::fg_muted()).child(text).into_any_element();
                let rows: Vec<AnyElement> = match list {
                    None => vec![note("Fetching…".into())],
                    Some(Err(e)) => vec![note(e.lines().next().unwrap_or("Couldn't list them").to_string())],
                    Some(Ok(l)) if l.is_empty() => vec![note(self.nothing(state_name).1)],
                    Some(Ok(l)) => l.clone().iter().map(|p| self.render_row(p, root, cx).into_any_element()).collect(),
                };
                let count = list.and_then(|l| l.as_ref().ok()).map(|l| l.len()).unwrap_or(0);
                let sel = format!("pr-group-{name}");
                let open = !self.folded.contains(root);
                let key = root.clone();
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(SharedString::from(sel.clone()))
                            .debug_selector(move || sel)
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.))
                            .h(px(26.))
                            .pl(px(8.))
                            .pr(px(10.))
                            .bg(theme::ca(0xffffff08))
                            .border_t_1()
                            .border_color(theme::border())
                            .text_size(px(12.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .on_click(cx.listener(move |p, _, _, cx| {
                                if !p.folded.remove(&key) {
                                    p.folded.insert(key.clone());
                                }
                                cx.notify();
                            }))
                            .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(10.)))
                            .child(ui::repo_badge(root, count == 0))
                            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(name))
                            .when(count > 0, |d| d.child(ui::badge(count.to_string(), theme::accent()).text_size(px(10.)).h(px(16.)).min_w(px(16.)))),
                    )
                    // Under its name, set in.
                    .when(open, |d| d.child(div().flex().flex_col().gap(px(1.)).pl(px(12.)).pt(px(2.)).pb(px(6.)).children(rows)))
                    .into_any_element()
            })
            .collect();
        div().id("pr-list").flex().flex_col().pb(px(8.)).flex_1().min_h_0().overflow_y_scroll().children(groups).into_any_element()
    }

    /// An empty list's icon, title and hint.
    fn nothing(&self, state_name: &str) -> (&'static str, String, String) {
        if !self.query.is_empty() {
            ("search", "Nothing found".into(), format!("No pull request here matches “{}”.", self.query))
        } else if self.whose == Whose::ToReview {
            ("check", "Nothing to review".into(), "No pull request is waiting for your review.".into())
        } else if self.state == "all" {
            ("pull-request", "No pull requests".into(), "Pick another choice above.".into())
        } else {
            ("pull-request", format!("No {state_name} pull requests"), "Pick another state above.".into())
        }
    }

    fn render_list(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let segment = |sel: String, label: &'static str, on: bool| {
            div()
                .id(SharedString::from(sel.clone()))
                .debug_selector(move || sel)
                .flex_1()
                .h(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .text_size(px(11.))
                .when(on, |d| d.bg(theme::bg_popup()).text_color(theme::fg_bright()).shadow_sm())
                .when(!on, |d| d.text_color(theme::fg_dim()).hover(|s| s.text_color(theme::fg_bright())))
                .child(label)
        };
        let track = || div().flex().flex_none().mx(px(12.)).mb(px(6.)).p(px(2.)).gap(px(2.)).rounded(px(6.)).bg(theme::hover());
        let name = STATES.iter().find(|(k, _)| *k == self.state).map_or("", |s| s.1).to_lowercase();
        let several = self.roots.len() > 1;
        let shown = if several { None } else { self.roots.first().and_then(|r| self.lists.get(&self.key(r))) };
        let loading = self.loading.is_some();
        let count = if several {
            let lists: Vec<_> = self.roots.iter().filter_map(|r| self.lists.get(&self.key(r))?.as_ref().ok()).collect();
            (!lists.is_empty()).then(|| lists.iter().map(|l| l.len()).sum())
        } else {
            shown.and_then(|p| p.as_ref().ok()).map(|p| p.len())
        };
        let root = self.roots.first().cloned().unwrap_or_default();
        let body: AnyElement = match shown {
            _ if several => self.render_groups(&name, cx),
            _ if self.root.is_none() => ui::empty_state("pull-request", "No repository", "Open a folder with a GitHub repository.").into_any_element(),
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .flex_col()
                .gap(px(10.))
                .debug_selector(|| "pr-loading".into())
                .child(fetching("pr-loading", false))
                .child(div().text_color(theme::fg_muted()).child("Fetching pull requests from GitHub…"))
                .into_any_element(),
            Some(Err(e)) if e.contains("No such file") || e.contains("not found") => {
                ui::empty_state("pull-request", "GitHub CLI not found", if cfg!(target_os = "macos") { "Install it (brew install gh), then sign in with gh auth login." } else { "Install it from cli.github.com, then sign in with gh auth login." }).into_any_element()
            }
            Some(Err(e)) if e.contains("auth") => ui::empty_state("pull-request", "Sign in to GitHub", "Run gh auth login in a terminal, then refresh.").into_any_element(),
            Some(Err(e)) => ui::empty_state("warning", "Couldn't list the pull requests", e.lines().next().unwrap_or("").to_string()).into_any_element(),
            Some(Ok(list)) if list.is_empty() => {
                let (icon, title, hint) = self.nothing(&name);
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .child(div().flex_none().child(ui::empty_state(icon, title, hint)))
                    .when(self.state != "all" || self.whose != Whose::All, |d| {
                        d.child(
                            ui::button("pr-show-all", "Show all", None, ui::Btn::Secondary)
                                .debug_selector(|| "pr-show-all".into())
                                .h(px(24.))
                                .text_size(px(11.5))
                                .cursor_pointer()
                                .on_click(cx.listener(|p, _, _, cx| {
                                    p.search.update(cx, |e, cx| e.set_text("", cx));
                                    p.query.clear();
                                    p.pick("all", Whose::All, cx);
                                })),
                        )
                    })
                    .into_any_element()
            }
            Some(Ok(list)) => div()
                .id("pr-list")
                .flex()
                .flex_col()
                .gap(px(1.))
                .pb(px(8.))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(list.clone().iter().map(|p| self.render_row(p, &root, cx).into_any_element()).collect::<Vec<_>>())
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(35.))
                    .pl(px(20.))
                    .pr(px(6.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::fg_bright())
                    .child("Pull requests")
                    .when_some(count.filter(|c| *c > 0), |d, c| d.child(div().text_color(theme::fg_muted()).font_weight(FontWeight::NORMAL).child(c.to_string())))
                    .child(div().flex_1())
                    .child(ui::icon_button("pr-compare", "compare").debug_selector(|| "pr-compare".into()).tooltip(ui::tooltip("Compare branches: pick the base and the branch compared, like a pull request")).on_click(cx.listener(|_, _, _, cx| cx.emit(Request::CompareBranches))))
                    .child(ui::icon_button("pr-new", "plus").debug_selector(|| "pr-new".into()).tooltip(ui::tooltip("Open a pull request from the current branch")).on_click(cx.listener(|_, _, _, cx| cx.emit(Request::NewPr))))
                    .child(ui::icon_button("pr-refresh", "refresh").debug_selector(|| "pr-refresh".into()).tooltip(ui::tooltip("Read them again")).when(!loading, |b| b.on_click(cx.listener(|p, _, _, cx| p.reload(cx))))),
            )
            .when_some(self.current.clone().filter(|_| self.repos.len() > 1), |d, repo| {
                let (repos, picked) = (self.repos.clone(), self.picked.clone());
                d.child(crate::git_panel::repo_choice("pr-repo", &repos, &picked, &repo, self.repo_menu, self.repo_several, |p: &mut Self, open, several, cx| {
                    p.repo_menu = open;
                    p.repo_several = several;
                    cx.notify();
                }, cx))
            })
            // Read again with a list shown: a thin bar running under the header.
            .child(div().flex_none().h(px(2.)).w_full().when(loading && count.is_some(), |d| d.debug_selector(|| "pr-refreshing".into()).child(progress_bar("pr-refresh-bar", None))))
            .child(
                ui::field(self.search.clone(), self.search.read(cx).focus_handle(cx).contains_focused(window, cx))
                    .debug_selector(|| "pr-search".into())
                    .flex_none()
                    .mx(px(12.))
                    .mb(px(6.)),
            )
            .child(track().children(WHOSE.map(|(w, label)| segment(format!("pr-whose-{w:?}"), label, self.whose == w).on_click(cx.listener(move |p, _, _, cx| p.pick(p.state, w, cx))))))
            .child(track().children(STATES.map(|(key, label)| segment(format!("pr-filter-{key}"), label, self.state == key).on_click(cx.listener(move |p, _, _, cx| p.pick(key, p.whose, cx))))))
            .child(body)
            .into_any_element()
    }
}

impl Render for PrPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.render_list(window, cx);
        div().key_context("PrPanel").track_focus(&self.focus).relative().size_full().text_size(px(12.)).child(body)
    }
}

/// GitHub's "2026-11-14T10:00:00Z" as seconds since 1970.
pub fn github_time(iso: &str) -> Option<i64> {
    let num = |r: std::ops::Range<usize>| iso.get(r)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// What a merged pull request is drawn in (one value for the panel and the review tab).
pub fn merged() -> Hsla {
    theme::c(0xc678dd)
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
                        .child(ui::icon("arrow-down", theme::accent()).size(px(icon)))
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
