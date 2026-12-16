//! The window's frame: the full-height sidebar (traffic lights, workspace button, the mode's
//! content, the spaces at its foot), the toolbar with the modes, the mode line under every card, the palette and the toast. A child of `workspace`.

use super::shell::shortcut;
use super::*;

/// The toolbar's height; the traffic lights sit in the middle of the sidebar's strip of it.
pub(super) const TOOLBAR_H: f32 = 40.;
/// Under every card: what it shows and where, and the pane's buttons.
pub(super) const MODELINE_H: f32 = 26.;
/// The inset of what sits in the sidebar, and of what floats over the stage.
pub(super) const GAP: f32 = 8.;

/// What the window is for right now: a group of sidebar contents, each with its own stage.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Mode {
    Code,
    Review,
    History,
    Data,
    Api,
}

/// Where Review's queue comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum ReviewSource {
    #[default]
    Changes,
    PullRequests,
}

impl Mode {
    const REPO: [Mode; 3] = [Mode::Code, Mode::Review, Mode::History];
    const TOOLS: [Mode; 2] = [Mode::Data, Mode::Api];

    pub(super) const ALL: [Mode; 5] = [Mode::Code, Mode::Review, Mode::History, Mode::Data, Mode::Api];

    pub(super) fn icon(self) -> &'static str {
        match self {
            Mode::Code => "files",
            Mode::Review => "git",
            Mode::History => "history",
            Mode::Data => "database",
            Mode::Api => "api",
        }
    }

    pub(super) fn about(self) -> &'static str {
        match self {
            Mode::Code => "files and what is open",
            Mode::Review => "go through the changes, then commit",
            Mode::History => "branches and commits",
            Mode::Data => "databases, tables and queries",
            Mode::Api => "requests, collections and environments",
        }
    }

    pub(super) fn keys(self) -> String {
        let n = Mode::ALL.iter().position(|m| *m == self).unwrap_or(0) + 1;
        let action = ["ModeCode", "ModeReview", "ModeHistory", "ModeData", "ModeApi"][n - 1];
        shortcut(action, &format!("⌥⌘{n}"))
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Mode::Code => "Code",
            Mode::Review => "Review",
            Mode::History => "History",
            Mode::Data => "Data",
            Mode::Api => "API",
        }
    }

    /// The old activity bar's selectors, kept on the buttons that took its place.
    fn selector(self) -> &'static str {
        match self {
            Mode::Code => "act-files",
            Mode::Review => "act-git",
            Mode::History => "act-history",
            Mode::Data => "act-databases",
            Mode::Api => "act-api",
        }
    }

    fn tip(self) -> String {
        format!("{}: {} ({})", self.label(), self.about(), self.keys())
    }
}

/// The icon a tab shows (on top of its split and on drag chips).
pub(super) fn tab_icon(kind: &str, terminal: bool) -> Svg {
    if terminal {
        return ui::small_icon("terminal", theme::fg_dim());
    }
    if let Some(m) = kind.strip_prefix("api:") {
        return ui::icon("api", if m.is_empty() { theme::fg_dim() } else { theme::c(crate::api::method_color(m)) }).size(px(14.));
    }
    match kind.strip_prefix("db:") {
        Some(k) => ui::icon(&format!("db-{k}"), theme::c(crate::db::Kind::ALL.into_iter().find(|x| x.id() == k).map(|x| x.color()).unwrap_or(0x888888))).size(px(14.)),
        None => ui::file_icon(kind).size(px(14.)),
    }
}

impl Workspace {
    pub(super) fn mode(&self) -> Option<Mode> {
        match self.side {
            Side::Files | Side::Search | Side::Outline => Some(Mode::Code),
            Side::Git | Side::Prs => Some(Mode::Review),
            Side::History => Some(Mode::History),
            Side::Databases => Some(Mode::Data),
            Side::Api => Some(Mode::Api),
            Side::Settings | Side::Keys => None,
        }
    }

    /// Switches the sidebar (and, for History, the stage) to a mode.
    pub(super) fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.shell.zen = false;
        self.side_visible = true;
        self.side = match mode {
            Mode::Code if matches!(self.side, Side::Search | Side::Outline) => self.side,
            Mode::Code => Side::Files,
            Mode::Review if self.shell.review_source == ReviewSource::PullRequests => Side::Prs,
            Mode::Review => Side::Git,
            Mode::History => Side::History,
            Mode::Data => Side::Databases,
            Mode::Api => Side::Api,
        };
        match mode {
            Mode::History => self.show_history(window, cx),
            _ => self.show_mode_tab(mode, window, cx),
        }
        if self.side == Side::Git && self.active.is_none() {
            self.show_first_change(cx);
        }
        self.focus_sidebar(window, cx);
        cx.notify();
    }

    /// Review's stage: unless a diff is already in front, the first change of the repository in
    /// front (conflicts, then what is not staged, then what is).
    fn show_first_change(&mut self, cx: &mut Context<Self>) {
        let front_is_diff = self.active.and_then(|a| self.tabs.get(a)).is_some_and(|t| matches!(t.kind, TabKind::Diff(_) | TabKind::DiffEdit(_) | TabKind::Merge(_)));
        if front_is_diff {
            return;
        }
        self.git_panel.update(cx, |p, cx| p.open_first_unreviewed(cx));
    }

    /// Review's source: the working tree's changes, or the pull requests.
    pub(super) fn set_review_source(&mut self, source: ReviewSource, window: &mut Window, cx: &mut Context<Self>) {
        self.shell.review_source = source;
        self.set_mode(Mode::Review, window, cx);
    }

    /// History's stage: the Git tab of the repository in front; its branches go to the sidebar.
    pub(super) fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.git_root(cx);
        self.open_git_tab(root, window, cx);
        if let Some(v) = self.history_view(cx) {
            v.update(cx, |v, cx| v.set_tree_hidden(true, cx));
        }
    }

    /// The Git tab of the repository in front, if one is open.
    pub(super) fn history_view(&self, cx: &App) -> Option<Entity<crate::git_panel::view::GitView>> {
        let root = self.git_root(cx);
        self.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Git(v) if v.read(cx).repo.read(cx).root == root => Some(v.clone()),
            _ => None,
        })
    }

    // ------------------------------------------------------------------ toolbar

    fn mode_group(&self, modes: &[Mode], cx: &mut Context<Self>) -> Div {
        let current = self.mode();
        let changes = self.change_count(cx);
        div().flex().flex_none().items_center().gap(px(2.)).children(modes.iter().map(|&m| {
            let on = current == Some(m);
            let (others, all) = self.shell.mode_icons;
            let icon = all || (others && !on);
            div()
                .id(m.selector())
                .debug_selector(move || m.selector().to_string())
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(if icon { 7. } else { 11. }))
                .rounded(theme::r_md())
                .whitespace_nowrap()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on { theme::fg_bright() } else { theme::fg_dim() })
                .when(on, |d| d.bg(theme::ghost_fill()))
                .when(!on, |d| d.hover(|s| s.bg(theme::ghost_hover()).text_color(theme::fg())))
                .tooltip(ui::tooltip_text(m.tip()))
                .on_click(cx.listener(move |ws, _, w, cx| ws.set_mode(m, w, cx)))
                .map(|d| if icon { d.child(ui::small_icon(m.icon(), if on { theme::fg_bright() } else { theme::fg_dim() })) } else { d.child(m.label()) })
                // How much there is to review, seen from anywhere.
                .when(m == Mode::Review && changes > 0, |d| d.child(div().text_color(theme::git_modified()).child(changes.to_string())))
        }))
    }

    /// What is in front, in words, for the middle of the toolbar.
    fn front_title(&self, cx: &App) -> (String, String) {
        let Some(tab) = self.active.and_then(|a| self.tabs.get(a)) else {
            return (self.root(cx).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), String::new());
        };
        let (title, _, _) = self.tab_title(tab, cx);
        let place = self.tab_root(tab, cx).filter(|_| !matches!(tab.kind, TabKind::Git(_))).and_then(|r| r.file_name().map(|n| n.to_string_lossy().to_string()));
        (title, place.map(|p| format!("in {p}")).unwrap_or_default())
    }

    pub(super) fn render_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let lights_here = !window.is_fullscreen() && (!self.side_visible || self.settings.sidebar_right || self.shell.overlay);
        let (title, place) = self.front_title(cx);
        let button = |id: &'static str, icon: &'static str, tip: &'static str, on: bool| ui::icon_toggle(id, icon, on).debug_selector(move || id.to_string()).tooltip(ui::tooltip(tip));
        let find_label = shortcut("FindFile", "⌘P");
        div()
            .id("toolbar")
            .debug_selector(|| "toolbar".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(if self.shell.mode_icons.1 { 6. } else { 10. }))
            .h(px(TOOLBAR_H))
            .pr(px(GAP))
            .pl(if lights_here { gpui::px(LIGHTS_W) } else { px(GAP) })
            .border_b_1()
            .border_color(theme::border())
            // One surface with the content, unless this window has a color of its own to show.
            .when(self.shell.color.is_some(), |d| d.bg(self.chrome_bg()))
            .when(!self.side_visible || self.shell.overlay, |d| {
                d.child(button("title-sidebar", "sidebar", "Show the sidebar (⌘B)", false).on_click(cx.listener(|ws, _, w, cx| ws.toggle_sidebar(&ToggleSidebar, w, cx))))
            })
            .child(self.mode_group(&Mode::REPO, cx))
            .child(div().flex_none().w(gpui::px(1.)).h(px(14.)).bg(theme::border()))
            .child(self.mode_group(&Mode::TOOLS, cx))
            .child(
                div()
                    .when(self.shell.compact, |d| d.invisible())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .gap(px(6.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(title))
                    .when(!place.is_empty(), |d| d.child(div().flex_none().text_color(theme::fg_dim()).child(place))),
            )
            .child(
                div()
                    .id("title-cmd")
                    .debug_selector(|| "title-cmd".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .w(px(if self.shell.compact { 34. } else { 230. }))
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(theme::r_md())
                    .bg(theme::ghost_fill())
                    .text_color(theme::fg_muted())
                    .hover(|s| s.text_color(theme::fg_dim()))
                    .tooltip(ui::tooltip("Find files, commands, branches, tables and requests (⌘P)"))
                    .child(ui::small_icon("search", theme::fg_muted()))
                    .when(!self.shell.compact, |d| d.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child("Find anything")).child(ui::kbd(find_label)))
                    .on_click(cx.listener(|ws, _, w, cx| ws.open_cmd(CmdMode::Files, "", w, cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .child(button("title-panel", "panel", "Output panel (⌘J)", self.output_visible).on_click(cx.listener(|ws, _, w, cx| ws.toggle_output(&ToggleOutput, w, cx))))
                    .child(
                        button("act-settings", "settings", "Settings and shortcuts (⌘,)", self.settings_shown())
                            .on_click(cx.listener(|ws, _, w, cx| ws.toggle_settings(w, cx))),
                    ),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------------ sidebar

    /// The top of the sidebar: room for the traffic lights, and the sidebar's own toggle.
    fn render_lights_strip(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .h(px(TOOLBAR_H))
            .pr(px(GAP))
            .pl(if window.is_fullscreen() || self.settings.sidebar_right { px(4.) } else { gpui::px(LIGHTS_W) })
            .child(
                ui::icon_button("title-sidebar", "sidebar")
                    .debug_selector(|| "title-sidebar".into())
                    .tooltip(ui::tooltip("Hide the sidebar (⌘B)"))
                    .on_click(cx.listener(|ws, _, w, cx| ws.toggle_sidebar(&ToggleSidebar, w, cx))),
            )
    }

    /// The workspace button: the project (or the workspace of several repositories) and its branch.
    fn render_workspace_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = if self.has_project { self.root(cx).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() } else { "No folder".into() };
        let detail = if self.repos.len() > 1 {
            let r = self.git.read(cx);
            format!("{} · {} · {} repositories", r.name(), r.branch_label(), self.repos.len())
        } else {
            let r = self.git.read(cx);
            let st = &r.status;
            let sync = match (st.behind, st.ahead) {
                (0, 0) => String::new(),
                (b, a) => format!("{}{}", if a > 0 { format!(" ↑{a}") } else { String::new() }, if b > 0 { format!(" ↓{b}") } else { String::new() }),
            };
            format!("{}{sync}", r.branch_label())
        };
        let busy = self.git.read(cx).busy.clone();
        div()
            .id("title-project")
            .debug_selector(|| "title-project".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .mx(px(GAP))
            .px(px(8.))
            .py(px(6.))
            .rounded(theme::r_lg())
            .hover(|s| s.bg(theme::ghost_hover()))
            .tooltip(ui::tooltip("Repositories, branch, pull and push; projects, folders and this window's color"))
            // The click that opens the menu is not an outside click.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|ws, _, w, cx| {
                ws.shell.project_menu = !ws.shell.project_menu;
                if !ws.shell.project_menu && ws.cancel_color_input(cx) {
                    ws.focus_active(w, cx);
                }
                cx.notify();
            }))
            .child(if self.has_project && self.git.read(cx).root.join(".git").exists() { ui::repo_tile(&self.git.read(cx).name(), 26.).into_any_element() } else { ui::icon("folder", theme::fg_dim()).into_any_element() })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(name))
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(theme::text_sm())
                            .text_color(theme::fg_muted())
                            
                            .child(busy.map(|b| format!("⟳ {b}")).unwrap_or(detail)),
                    ),
            )
            .child(ui::small_icon("chevron-down", theme::fg_muted()).size(px(12.)))
            .into_any_element()
    }

    /// A segmented switch at the top of a mode's sidebar (Files | Search, the review source).
    fn side_switch(&self, items: Vec<(&'static str, &'static str, bool, Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>)>, cx: &mut Context<Self>) -> Div {
        div().flex_none().px(px(GAP)).pb(px(4.)).child(ui::segmented().w_full().children(items.into_iter().map(|(id, label, on, act)| {
            ui::segment(id, label, on).debug_selector(move || id.to_string()).on_click(cx.listener(move |ws, _, w, cx| act(ws, w, cx)))
        })))
    }

    /// The sidebar's content for the mode (and Settings / Shortcuts).
    pub(super) fn render_side_content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.side {
            Side::Files | Side::Search | Side::Outline => {
                let (search, outline) = (self.side == Side::Search, self.side == Side::Outline);
                let switch = self.has_project.then(|| {
                    self.side_switch(
                        vec![
                            ("side-files", "Files", !search && !outline, Box::new(|ws: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
                                ws.side = Side::Files;
                                ws.focus_sidebar(w, cx);
                            })),
                            ("side-search", "Search", search, Box::new(|ws: &mut Self, w: &mut Window, cx: &mut Context<Self>| ws.search_all(&SearchAll, w, cx))),
                            ("side-outline", "Outline", outline, Box::new(|ws: &mut Self, w: &mut Window, cx: &mut Context<Self>| ws.show_outline(w, cx))),
                        ],
                        cx,
                    )
                });
                let body = if search {
                    self.search.clone().into_any_element()
                } else if outline {
                    self.render_outline(cx)
                } else {
                    self.tree.clone().into_any_element()
                };
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .children(switch)
                    .child(div().flex_1().min_h_0().child(body))
                    .into_any_element()
            }
            Side::Git | Side::Prs => {
                let src = self.shell.review_source;
                let switch = self.side_switch(
                    vec![
                        ("review-src-changes", "Changes", src == ReviewSource::Changes, Box::new(|ws: &mut Self, w: &mut Window, cx: &mut Context<Self>| ws.set_review_source(ReviewSource::Changes, w, cx))),
                        ("act-prs", "Pull requests", src == ReviewSource::PullRequests, Box::new(|ws: &mut Self, w: &mut Window, cx: &mut Context<Self>| ws.set_review_source(ReviewSource::PullRequests, w, cx))),
                    ],
                    cx,
                );
                // What this branch changed, one press from anywhere in Review.
                let base = self.review_base(cx);
                // With several repositories, each row of the list has its own.
                let against = (src == ReviewSource::Changes && self.repos.len() < 2 && !self.git.read(cx).status.is_initial()).then(|| {
                    div().flex_none().flex().gap(px(2.)).px(px(GAP)).pb(px(6.)).child(
                        ui::button("review-against", "", Some("git"), ui::Btn::Secondary)
                            .debug_selector(|| "review-against".into())
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .tooltip(ui::tooltip_text(format!("Review everything you changed since {base}, committed or not")))
                            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(format!("My changes since {base}")))
                            .on_click(cx.listener(|ws, _, w, cx| ws.review_against(w, cx))),
                    )
                    .child(ui::icon_button("review-base", "chevron-down").debug_selector(|| "review-base".into()).h(theme::h_ctl()).tooltip(ui::tooltip("More ways to review")).on_click(cx.listener(|ws, ev: &ClickEvent, _, cx| ws.open_review_menu(ev.position(), cx))))
                });
                let body = if self.side == Side::Prs {
                    let root = self.git.read(cx).root.clone();
                    let pr = self.active.and_then(|i| match &self.tabs.get(i)?.kind {
                        TabKind::Pr(v) => Some(v.clone()),
                        _ => None,
                    });
                    let (repos, git) = (self.repos.clone(), self.git.clone());
                    self.pr_panel.update(cx, |p, cx| {
                        p.set_repos(repos, git, cx);
                        p.set_root(root, cx);
                        p.set_pr(pr, cx);
                    });
                    self.pr_panel.clone().into_any_element()
                } else {
                    self.git_panel.clone().into_any_element()
                };
                div().size_full().flex().flex_col().child(switch).children(against).child(div().flex_1().min_h_0().child(body)).into_any_element()
            }
            Side::History => self.render_history_side(cx),
            Side::Databases => {
                let roots = self.db_roots(cx);
                self.db_panel.update(cx, |p, cx| p.set_roots(roots, cx));
                self.db_panel.clone().into_any_element()
            }
            Side::Api => {
                let roots = self.api_roots(cx);
                self.api_panel.update(cx, |p, cx| p.set_roots(roots, cx));
                self.api_panel.clone().into_any_element()
            }
            Side::Keys | Side::Settings => self.render_settings_nav(cx),
        }
    }

    /// Everything Review's start page offers, for when tabs cover it.
    fn open_review_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (done, total) = self.git_panel.read(cx).review_progress(cx);
        let mut items = Vec::new();
        if done < total {
            let label = if done == 0 { "Start reviewing" } else { "Review the next file" };
            items.push(ui::pop_item(label, format!("{} left", total - done), |ws: &mut Self, _, cx| {
                ws.git_panel.update(cx, |p, cx| p.open_first_unreviewed(cx));
            }).map(|i| i.sel("review-next")));
            items.push(None);
        }
        items.push(ui::pop_item(format!("My changes since {}", self.review_base(cx)), "", |ws: &mut Self, w, cx| ws.review_against(w, cx)).map(|i| i.sel("review-work")));
        items.push(ui::pop_item("My changes since another branch…", "", |ws: &mut Self, w, cx| ws.pick_review_base(w, cx)).map(|i| i.sel("review-other-base")));
        items.push(ui::pop_item("Compare two branches…", "", |ws: &mut Self, w, cx| ws.open_cmd(CmdMode::Command, "compare ", w, cx)).map(|i| i.sel("review-compare")));
        self.kind_menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }

    /// History's sidebar: the repositories (to pick whose history), then its branches, remotes,
    /// tags and stashes, from the Git tab in the stage.
    fn render_history_side(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.git_root(cx);
        let repos = (self.repos.len() > 1).then(|| {
            let ws = cx.entity().downgrade();
            let folded = ui::is_folded("history.repositories");
            div().flex().flex_col().flex_none().child(ui::fold_caption("history.repositories", "Repositories", move |_, cx| {
                ws.update(cx, |_, cx| cx.notify()).ok();
            }).child(ui::count(self.repos.len().to_string()))).children(self.repos.iter().enumerate().filter(|_| !folded).map(|(i, r)| {
                let r = r.read(cx);
                let root = r.root.clone();
                let on = root == current;
                ui::row(("history-repo", i), on, false)
                    .debug_selector(move || format!("history-repo-{i}"))
                    .child(ui::repo_badge(&r.name()))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).child(root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()))
                    .child(div().flex_none().font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(r.branch_label()))
                    .on_click(cx.listener(move |ws, _, w, cx| {
                        ws.select_repo(&root, w, cx);
                        ws.show_history(w, cx);
                    }))
            }))
        });
        let refs = self.history_view(cx).map(|v| v.read(cx).refs.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(repos)
            .child(div().flex_1().min_h_0().flex().children(refs.map(|r| r.into_any_element())).when(self.history_view(cx).is_none(), |d| {
                // A restored session can come back in History with nothing open: one click opens it.
                d.child(ui::empty_state("history", "No history open", "Open the repository's branches and commits.").child(
                    ui::button("history-open", "Show history", Some("history"), ui::Btn::Primary).debug_selector(|| "history-open".into()).on_click(cx.listener(|ws, _, w, cx| ws.show_history(w, cx))),
                ))
            }))
            .into_any_element()
    }

    /// The spaces, as pills at the foot of the sidebar.
    fn render_spaces(&self, cx: &mut Context<Self>) -> AnyElement {
        let pills = self.spaces.iter().enumerate().map(|(i, sp)| {
            let on = i == self.space;
            let color = space_color(sp.color);
            let (titles, tabs) = self.space_panes(i, cx);
            let what = titles.iter().filter(|t| !t.is_empty()).take(4).cloned().collect::<Vec<_>>().join(", ");
            let tip = format!(
                "{} (⌃{})\n{}\nDouble-click to rename{}",
                sp.name,
                i + 1,
                if what.is_empty() { "Nothing open".to_string() } else { format!("{what} ({tabs} tab{})", if tabs == 1 { "" } else { "s" }) },
                if on && self.spaces.len() > 1 { ", ⌃⌘W closes it" } else { "" }
            );
            let group = SharedString::from(format!("space-pill-{i}"));
            div()
                .id(("space-mark", i))
                .debug_selector(move || format!("space-mark-{i}"))
                .group(group.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(9.))
                .rounded(px(12.))
                .whitespace_nowrap()
                .text_size(theme::text_sm())
                .when(on, |d| d.bg(theme::ghost_fill()).text_color(theme::fg()).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.text_color(theme::fg_dim()).hover(|s| s.bg(theme::ghost_hover()).text_color(theme::fg())))
                .tooltip(ui::tooltip_text(tip))
                .on_click(cx.listener(move |ws, ev: &ClickEvent, w, cx| {
                    ws.switch_space(i, w, cx);
                    if ev.click_count() >= 2 {
                        ws.open_cmd(CmdMode::Command, "space rename ", w, cx);
                    }
                }))
                .child(div().flex_none().size(px(8.)).rounded_full().bg(color))
                .child(div().max_w(px(90.)).overflow_hidden().text_ellipsis().child(sp.name.clone()))
                .when(self.spaces.len() > 1, |d| {
                    d.child(
                        div()
                            .id(("space-close", i))
                            .debug_selector(move || format!("space-close-{i}"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(14.))
                            .rounded_full()
                            .opacity(0.)
                            .group_hover(group, |s| s.opacity(1.))
                            .hover(|s| s.bg(theme::soft(theme::danger())))
                            .tooltip(ui::tooltip("Close this space (its tabs move to another)"))
                            .on_click(cx.listener(move |ws, _, w, cx| {
                                cx.stop_propagation();
                                ws.ask_close_space(i, w, cx);
                            }))
                            .child(ui::small_icon("close", theme::fg_dim()).size(px(10.))),
                    )
                })
        });
        div()
            .id("space-rail")
            .debug_selector(|| "space-rail".into())
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .mx(px(GAP))
            .mb(px(GAP))
            .pt(px(GAP))
            .border_t_1()
            .border_color(theme::border())
            .children(pills)
            .child(div().flex_1())
            .child(ui::icon_button("space-new", "plus").debug_selector(|| "space-new".into()).tooltip(ui::tooltip("New space (⌃⌘N)")).on_click(cx.listener(|ws, _, w, cx| {
                ws.new_space(None, w, cx);
            })))
            .child(ui::icon_button("space-overview", "maximize").debug_selector(|| "space-overview".into()).tooltip(ui::tooltip("All spaces (⌃⌘O)")).on_click(cx.listener(|ws, _, w, cx| ws.toggle_overview(w, cx))))
            .into_any_element()
    }

    /// The whole sidebar column.
    pub(super) fn render_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let content = self.render_side_content(cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.render_lights_strip(window, cx))
            .child(self.render_workspace_button(cx))
            .child(div().flex_1().min_h_0().mt(px(4.)).pl(px(4.)).pr(px(GAP)).text_size(theme::text_md()).debug_selector(|| "side-panel".into()).child(content))
            .child(self.render_spaces(cx))
    }

    // ------------------------------------------------------------------ cards

    /// A pane: its content, then its mode line. Flat: a hairline parts it from the next one.
    pub(super) fn card(&self) -> Div {
        div().relative().size_full().flex().flex_col().bg(theme::bg_editor()).overflow_hidden()
    }

    /// The file type on the mode line: click to pick another (highlighting, preview, the
    /// name a new file is saved under).
    fn kind_button(&self, id: usize, label: String, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(SharedString::from(format!("status-kind-{id}")))
            .debug_selector(move || format!("status-kind-{id}"))
            .flex_none()
            .px(px(4.))
            .rounded(theme::r_sm())
            .hover(|s| s.bg(theme::ghost_hover()).text_color(theme::fg()))
            .tooltip(ui::tooltip("File type: click to change it"))
            .child(label)
            .on_click(cx.listener(move |ws, ev: &ClickEvent, _, cx| {
                ws.set_focused_pane(id);
                if ws.kind_menu.take().is_none() {
                    ws.open_kind_menu(id, ev.position(), cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// The editor shown in a split, if an editor is what it shows.
    fn active_editor_of(&self, pane: usize, _cx: &App) -> Option<Entity<Editor>> {
        let tid = self.pane(pane)?.active?;
        match &self.tabs[self.tab_ix(tid)?].kind {
            TabKind::Editor(e) => Some(e.clone()),
            _ => None,
        }
    }

    /// Opens the file type menu at `at`, over the mode line it was opened from, for `pane`'s editor.
    fn open_kind_menu(&mut self, pane: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(ed) = self.active_editor_of(pane, cx) else { return };
        let current = ed.read(cx).type_ext();
        let items = Editor::KINDS
            .iter()
            .map(|(name, ext)| {
                let ed = ed.clone();
                ui::pop_item(*name, format!(".{ext}"), move |_: &mut Self, _, cx| ed.update(cx, |e, cx| e.set_kind(ext, cx))).map(|i| i.checked(current == *ext).sel(format!("kind-{ext}")))
            })
            .collect();
        self.kind_menu = Some(ui::PopMenu::new(at, items));
    }

    /// A Markdown or SVG file's views, on its card's mode line: its text, rendered in its place,
    /// or rendered in the split to the right (following as you type).
    fn preview_switch(&self, id: usize, previewing: bool, cx: &mut Context<Self>) -> AnyElement {
        let seg = |key: &str, label: &'static str, on: bool, tip: &'static str| {
            let sel = format!("{key}-{id}");
            ui::segment(SharedString::from(sel.clone()), label, on).h(px(18.)).debug_selector(move || sel.clone()).tooltip(ui::tooltip(tip))
        };
        ui::segmented()
            .p(px(1.))
            .font_family(theme::ui_font())
            .child(seg("view-code", "Code", !previewing, "The file's text (⇧⌘V switches)").on_click(cx.listener(move |ws, _, w, cx| {
                ws.set_focused_pane(id);
                if previewing {
                    ws.toggle_preview(&TogglePreview, w, cx);
                }
            })))
            .child(seg("view-preview", "Preview", previewing, "Rendered, in its place (⇧⌘V switches)").on_click(cx.listener(move |ws, _, w, cx| {
                ws.set_focused_pane(id);
                if !previewing {
                    ws.toggle_preview(&TogglePreview, w, cx);
                }
            })))
            .child(seg("view-beside", "Beside", false, "Rendered in the split to the right, following as you type (⌃⌘V)").on_click(cx.listener(move |ws, _, w, cx| {
                ws.set_focused_pane(id);
                if previewing {
                    ws.toggle_preview(&TogglePreview, w, cx);
                }
                ws.preview_to_side(&PreviewToSide, w, cx);
            })))
            .into_any_element()
    }

    /// Under a card: what it shows (path, symbol, position) and the pane's buttons. The pane
    /// in front also shows the window-wide bits the status bar used to: problems, Live Server.
    pub(super) fn render_modeline(&self, id: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(pane) = self.pane(id) else { return div().into_any_element() };
        let front = id == self.focused_pane;
        let ix = pane.active.and_then(|t| self.tab_ix(t));
        let count = pane.items.len();
        let (can_back, can_fwd) = (!pane.back.is_empty(), !pane.fwd.is_empty());
        let glyph = |gid: &'static str, icon: &'static str, tip: &'static str| {
            let key = SharedString::from(format!("{gid}-{id}"));
            ui::icon_button(key.clone(), icon).debug_selector(move || key.to_string()).size(px(20.)).tooltip(ui::tooltip(tip))
        };
        let badge = |text: &'static str, accent: bool| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(18.))
                .px(px(7.))
                .rounded(px(5.))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if accent { theme::accent_soft() } else { theme::ghost_fill() })
                .text_color(if accent { theme::accent_text() } else { theme::fg() })
                .child(text)
        };
        let group = SharedString::from(format!("modeline-{id}"));
        let roomy = self.pane_bounds.borrow().get(&id).map(|b| b.size.width / gpui::px(1.) / ui::scale()).unwrap_or(f32::MAX) >= 620.;
        let mut left = div().flex().flex_1().min_w_0().items_center().gap(px(12.)).overflow_hidden().whitespace_nowrap();
        let mut right = div().flex().flex_none().items_center().gap(px(10.));
        match ix.map(|ix| &self.tabs[ix].kind) {
            Some(TabKind::Editor(e)) => {
                let (path, blame, symbol, pos, lang, details) = {
                    let e = e.read(cx);
                    let symbols = e.symbols();
                    let (row, col) = e.cursor_rc();
                    let names: Vec<String> = crate::symbols::around(&symbols, row).iter().rev().take(2).rev().map(|s| s.name.clone()).collect();
                    let sel = e.buf.sel.range().len();
                    let pos = if sel > 0 { format!("{}:{} ({sel})", row + 1, col + 1) } else { format!("{}:{}", row + 1, col + 1) };
                    let lang = e.type_label();
                    let indent = if e.buf.indent.starts_with('\t') { "tabs".to_string() } else { format!("spaces {}", e.buf.indent.len()) };
                    let details = format!("{indent} · utf-8 · {}", if e.buf.crlf { "crlf" } else { "lf" });
                    (e.path.clone(), e.blame_gutter, names.join(" › "), pos, lang, details)
                };
                left = left.child(badge(if self.tab_dirty(ix.unwrap_or(0), cx) { "EDITED" } else { "FILE" }, false));
                if let Some(path) = path {
                    let home = std::env::var("HOME").unwrap_or_default();
                    let shown = self.rel(&path, cx).replacen(&home, "~", 1);
                    let repo = self.repo_for(&path, cx);
                    let (root, rel) = {
                        let r = repo.read(cx);
                        (r.root.clone(), path.strip_prefix(&r.root).ok().map(|p| p.to_string_lossy().to_string()))
                    };
                    let changed = rel.as_ref().is_some_and(|rel| repo.read(cx).status.unstaged.iter().any(|c| c.path == *rel));
                    let finding = self.find_on.as_ref().is_some_and(|(p, _)| *p == id);
                    let ext = self.active_editor_of(id, cx).map(|e| e.read(cx).type_ext()).unwrap_or_default();
                    if preview::has_preview(std::path::Path::new(&format!("x.{ext}"))) {
                        right = right.child(self.preview_switch(id, false, cx));
                    }
                    let history_path = path.clone();
                    left = left
                        .child(div().id(SharedString::from(format!("crumb-{id}"))).debug_selector(move || format!("crumb-{id}")).min_w_0().overflow_hidden().text_ellipsis().text_color(theme::fg_dim()).child(shown))
                        // The symbol the cursor is in: click to list the file's symbols.
                        .child(
                            div()
                                .id(SharedString::from(format!("crumb-symbol-{id}")))
                                .debug_selector(move || format!("crumb-symbol-{id}"))
                                .flex_none()
                                .max_w(px(240.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .when(!symbol.is_empty(), |d| {
                                    d.px(px(4.))
                                        .rounded(theme::r_sm())
                                        .hover(|s| s.bg(theme::ghost_hover()))
                                        .tooltip(ui::tooltip("Go to a symbol in this file (⌘⇧O)"))
                                        .child(format!("› {symbol}"))
                                        .on_click(cx.listener(move |ws, _, w, cx| {
                                            ws.set_focused_pane(id);
                                            ws.go_to_symbol(&GoToSymbol, w, cx);
                                        }))
                                }),
                        );
                    right = right
                        .when(changed, |d| {
                            let (root, rel) = (root.clone(), rel.clone().unwrap_or_default());
                            d.child(
                                div()
                                    .id(SharedString::from(format!("crumb-changes-{id}")))
                                    .debug_selector(move || format!("crumb-changes-{id}"))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .px(px(6.))
                                    .rounded(theme::r_sm())
                                    .hover(|s| s.bg(theme::ghost_hover()))
                                    .tooltip(ui::tooltip("What changed in this file against the index"))
                                    .child(div().size(px(6.)).rounded_full().bg(theme::warning()))
                                    .child("changes")
                                    .on_click(cx.listener(move |ws, _, w, cx| {
                                        ws.set_focused_pane(id);
                                        if ws.git_root(cx) != root {
                                            ws.select_repo(&root, w, cx);
                                        }
                                        ws.open_diff(DiffSpec { path: rel.clone(), old_path: None, left: Rev::Index, right: Rev::Working, back: None }, false, w, cx);
                                    })),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("status-pos-{id}")))
                                .debug_selector(move || format!("status-pos-{id}"))
                                .px(px(4.))
                                .rounded(theme::r_sm())
                                .hover(|s| s.bg(theme::ghost_hover()))
                                .tooltip(ui::tooltip("Go to line (⌃G)"))
                                .child(pos)
                                .on_click(cx.listener(move |ws, _, w, cx| {
                                    ws.set_focused_pane(id);
                                    ws.go_to_line(&GoToLine, w, cx);
                                })),
                        )
                        .when(roomy, |d| d.child(div().child(details)))
                        .child(self.kind_button(id, lang, cx))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(ui::icon_toggle(SharedString::from(format!("crumb-history-{id}")), "history", false).debug_selector(move || format!("crumb-history-{id}")).size(px(20.)).tooltip(ui::tooltip("This file's history")).on_click(cx.listener(move |ws, _, w, cx| {
                                    ws.handle_request(&Request::FileHistory(history_path.clone()), w, cx);
                                })))
                                .child(ui::icon_toggle(SharedString::from(format!("crumb-blame-{id}")), "blame", blame).debug_selector(move || format!("crumb-blame-{id}")).size(px(20.)).tooltip(ui::tooltip("Blame: who wrote each line (⌥⌘B)")).on_click(cx.listener(move |ws, _, w, cx| {
                                    ws.set_focused_pane(id);
                                    ws.toggle_blame(&ToggleBlame, w, cx);
                                })))
                                .child(ui::icon_toggle(SharedString::from(format!("crumb-find-{id}")), "search", finding).debug_selector(move || format!("crumb-find-{id}")).size(px(20.)).tooltip(ui::tooltip("Find in this file (⌘F)")).on_click(cx.listener(move |ws, _, w, cx| {
                                    ws.set_focused_pane(id);
                                    ws.open_find(false, w, cx);
                                })))
                                .child({
                                    let on = crate::editor::word_wrap();
                                    ui::icon_toggle(SharedString::from(format!("wrap-{id}")), "wrap", on).debug_selector(move || format!("wrap-{id}")).size(px(20.)).tooltip(ui::tooltip("Word wrap (⌥Z)")).on_click(cx.listener(|ws, _, _, cx| {
                                        let on = !crate::editor::word_wrap();
                                        ws.set_word_wrap(on, cx);
                                    }))
                                }),
                        );
                } else {
                    // A new file: its name, where it'll be kept, and its position.
                    let name = ix.map(|ix| self.tab_title(&self.tabs[ix], cx).0).unwrap_or_default();
                    left = left
                        .child(div().id(SharedString::from(format!("crumb-{id}"))).debug_selector(move || format!("crumb-{id}")).min_w(px(40.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg_dim()).tooltip(ui::tooltip("Not saved to a file yet: kept with this folder until you save it (⌘S) or close it")).child(name))
                        .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg_muted()).child("not saved yet"));
                    let ext = self.active_editor_of(id, cx).map(|e| e.read(cx).type_ext()).unwrap_or_default();
                    if preview::has_preview(std::path::Path::new(&format!("x.{ext}"))) {
                        right = right.child(self.preview_switch(id, false, cx));
                    }
                    right = right.child(div().child(pos)).child(self.kind_button(id, lang, cx));
                }
            }
            Some(kind) => {
                let word = match kind {
                    TabKind::Diff(_) | TabKind::DiffEdit(_) => "DIFF",
                    TabKind::Commit(_) => "COMMIT",
                    TabKind::Terminal(_) => "TERM",
                    TabKind::Merge(_) => "MERGE",
                    TabKind::Preview(_) => "VIEW",
                    TabKind::Db(_) => "DATA",
                    TabKind::Api(_) => "API",
                    TabKind::Git(_) => "HISTORY",
                    TabKind::Pr(_) => "PR",
                    TabKind::Editor(_) => unreachable!(),
                };
                if let TabKind::Preview(v) = kind
                    && v.read(cx).kind != preview::Kind::Diagram
                    && preview::has_preview(&v.read(cx).path)
                {
                    right = right.child(self.preview_switch(id, true, cx));
                }
                let title = ix.map(|ix| self.tab_name(&self.tabs[ix], cx)).unwrap_or_default();
                left = left.child(badge(word, matches!(kind, TabKind::Diff(_) | TabKind::DiffEdit(_) | TabKind::Pr(_)))).child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(theme::fg_dim()).child(title));
            }
            None => {}
        }
        // The window-wide bits, on the card in front.
        if front {
            let html = self.active_editor().and_then(|e| e.read(cx).path.clone()).filter(|p| crate::live_server::is_html(p));
            let live_port = self.live.as_ref().map(|l| l.port);
            let (errors, warnings) = self.problem_counts();
            right = right
                .when_some(html.clone(), |d, p| {
                    d.child(ui::icon_button("status-open-browser", "globe").debug_selector(|| "status-open-browser".into()).size(px(20.)).tooltip(ui::tooltip("Open this page in the default browser (:browser)")).on_click(cx.listener(move |ws, _, window, cx| ws.open_in_browser(p.clone(), window, cx))))
                })
                .when_some(html.filter(|_| live_port.is_none()), |d, p| {
                    d.child(
                        div()
                            .id("status-go-live")
                            .debug_selector(|| "status-go-live".into())
                            .px(px(6.))
                            .rounded(theme::r_sm())
                            .hover(|s| s.bg(theme::ghost_hover()))
                            .tooltip(ui::tooltip("Live Server: serve this page and reload the browser when a file changes (:golive)"))
                            .child("Go Live")
                            .on_click(cx.listener(move |ws, _, window, cx| ws.go_live(p.clone(), window, cx))),
                    )
                })
                .when_some(live_port, |d, port| {
                    d.child(
                        div()
                            .id("status-live")
                            .debug_selector(|| "status-live".into())
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(6.))
                            .rounded(theme::r_sm())
                            .hover(|s| s.bg(theme::ghost_hover()))
                            .tooltip(ui::tooltip("Live Server is running: open, copy its address, turn the pages' scripts on or off, stop it"))
                            .child(div().size(px(6.)).rounded_full().bg(theme::success()))
                            .child(format!("live :{port}"))
                            .on_click(cx.listener(|ws, ev: &ClickEvent, _, cx| {
                                if ws.live_menu.take().is_none() {
                                    ws.open_live_menu(ev.position());
                                }
                                cx.notify();
                            })),
                    )
                    .child(ui::icon_button("status-live-stop", "close").debug_selector(|| "status-live-stop".into()).size(px(18.)).tooltip(ui::tooltip("Stop Live Server")).on_click(cx.listener(|ws, _, _, cx| ws.stop_live(cx))))
                })
                .child(
                    div()
                        .id("status-problems")
                        .debug_selector(|| "status-problems".into())
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(4.))
                        .rounded(theme::r_sm())
                        .hover(|s| s.bg(theme::ghost_hover()))
                        .tooltip(ui::tooltip("Problems (:problems): lint and type check on save"))
                        .child(ui::small_icon("error", if errors > 0 { Severity::Error.color() } else { theme::fg_muted() }).size(px(12.)))
                        .child(errors.to_string())
                        .child(ui::small_icon("warning", if warnings > 0 { Severity::Warning.color() } else { theme::fg_muted() }).size(px(12.)))
                        .child(warnings.to_string())
                        .when(self.tsc_running, |d| d.child("tsc…"))
                        .on_click(cx.listener(|ws, _, _, cx| ws.toggle_problems(cx))),
                );
            // Each language server running, and what it costs; a click stops it.
            for (kind, mb) in crate::lsp::status(cx) {
                let label = kind.label();
                let text = match mb {
                    None => format!("{label} starting…"),
                    Some(mb) if mb >= 1024 => format!("{label} {:.1} GB", mb as f64 / 1024.),
                    Some(mb) => format!("{label} {mb} MB"),
                };
                right = right.child(
                    div()
                        .id(SharedString::from(format!("status-lsp-{label}")))
                        .debug_selector(move || format!("status-lsp-{label}"))
                        .px(px(4.))
                        .rounded(theme::r_sm())
                        .text_color(theme::fg_muted())
                        .hover(|s| s.bg(theme::ghost_hover()))
                        .tooltip(ui::tooltip_text(format!("The {label} language server (memory of it and its helpers). It runs while {label} files are open and stops after 5 idle minutes. Click to stop it now")))
                        .child(text)
                        .on_click(cx.listener(move |_, _, _, cx| crate::lsp::stop(kind, cx))),
                );
            }
        }
        // The pane's own buttons: the ones it needs at rest, the others on hover.
        let buttons = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(1.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(1.))
                    .when(count > 1 && roomy, |d| {
                        d.child(glyph("prev", "chevron-left", "Previous in this split (⌃⇧Tab)").on_click(cx.listener(move |ws, _, w, cx| {
                            ws.set_focused_pane(id);
                            ws.cycle_buffer(-1, w, cx);
                        })))
                        .child(glyph("next", "chevron-right", "Next in this split (⌃Tab)").on_click(cx.listener(move |ws, _, w, cx| {
                            ws.set_focused_pane(id);
                            ws.cycle_buffer(1, w, cx);
                        })))
                    })
                    .when((can_back || can_fwd) && roomy, |d| {
                        d.child(glyph("nav-back", "arrow-left", "Go back (⌃-)").when(!can_back, |g| g.opacity(0.35)).on_click(cx.listener(move |ws, _, w, cx| {
                            ws.set_focused_pane(id);
                            ws.navigate(true, w, cx);
                        })))
                        .child(glyph("nav-fwd", "arrow-right", "Go forward (⌃⇧-)").when(!can_fwd, |g| g.opacity(0.35)).on_click(cx.listener(move |ws, _, w, cx| {
                            ws.set_focused_pane(id);
                            ws.navigate(false, w, cx);
                        })))
                    })
                    .child(glyph("split-d", "inline", "Split down (⌘⇧\\)").on_click(cx.listener(move |ws, _, w, cx| {
                        ws.set_focused_pane(id);
                        ws.split(false, w, cx);
                    })))
                    .child(glyph("term", "terminal", "Terminal here (⌘T)").on_click(cx.listener(move |ws, _, w, cx| {
                        ws.set_focused_pane(id);
                        ws.open_terminal_view(None, w, cx);
                    })))
                    .when(self.panes.len() > 1, |d| {
                        d.child(glyph("max", "maximize", "Maximize or restore (⌘⌥Enter, double-click this line)").on_click(cx.listener(move |ws, _, _, cx| {
                            ws.set_focused_pane(id);
                            ws.zoomed = !ws.zoomed;
                            cx.notify();
                        })))
                    }),
            )
            .child(glyph("split-r", "split", "Split right (⌘\\)").on_click(cx.listener(move |ws, _, w, cx| {
                ws.set_focused_pane(id);
                ws.split(true, w, cx);
            })))
            .when(ix.is_some(), |d| {
                d.child(glyph("close-item", "close", "Close (⌘W)").on_click(cx.listener(move |ws, _, w, cx| {
                    ws.set_focused_pane(id);
                    if let Some(a) = ws.active {
                        ws.close_tab(a, false, w, cx);
                    }
                })))
            })
            .when(ix.is_none() && self.panes.len() > 1, |d| d.child(glyph("close-pane", "close", "Close this split (⌘⇧W)").on_click(cx.listener(move |ws, _, w, cx| ws.close_pane(id, w, cx)))));
        div()
            .id(SharedString::from(format!("modeline-{id}")))
            .debug_selector(move || format!("modeline-{id}"))
            .group(group)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(MODELINE_H))
            .pl(px(4.))
            .pr(px(4.))
            .border_t_1()
            .border_color(theme::border())
            .text_size(theme::text_sm())
            .text_color(theme::fg_muted())
            .when(self.zoomed && front, |d| d.child(badge("MAX", true)))
            .on_click(cx.listener(move |ws, ev: &ClickEvent, _, cx| {
                // Double-click the mode line to maximize / restore the split.
                if ev.click_count() == 2 && ws.panes.len() > 1 {
                    ws.set_focused_pane(id);
                    ws.zoomed = !ws.zoomed;
                    cx.notify();
                }
            }))
            .child(left)
            .child(right)
            .child(buttons)
            .into_any_element()
    }

    // ------------------------------------------------------------------ palette and toast

    /// The command line, as a sheet near the top of the window: the field, then what matches.
    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mode = self.cmd_mode?;
        let (prefix, hint) = match mode {
            CmdMode::Command => (":", "Tab completes · ↑↓ history · Esc"),
            CmdMode::Search => ("/", "Enter keeps · ⌘G next · Esc"),
            CmdMode::Files => ("›", "Esc"),
            CmdMode::Buffers => ("≡", "↑↓ · Enter shows · Esc"),
            CmdMode::Symbols => ("@", "↑↓ · Enter goes there · Esc"),
            CmdMode::CompareTo => ("⇄", "↑↓ · Enter compares · Esc"),
            CmdMode::Usages => ("⇶", "↑↓ · Enter goes there · Esc"),
            CmdMode::Rename => ("✎", "Enter renames everywhere · Esc"),
            CmdMode::Themes => ("◐", "↑↓ · Enter keeps · Esc"),
        };
        let list = self.render_cmd_popup(cx);
        // A theme being picked shows on the window: a narrow sheet at the side, nothing dimmed.
        let themes = mode == CmdMode::Themes;
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(relative(if themes { 0.08 } else { 0.12 }))
                .when(themes, |d| d.justify_end().pr(px(24.)))
                // A search in the file in front stays visible under it: no scrim then.
                .when(mode != CmdMode::Search && !themes, |d| d.bg(theme::scrim()))
                .child(
                    div()
                        .id("palette")
                        .debug_selector(|| "palette".into())
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w(px(if themes { 360. } else { 620. }))
                        .max_w(relative(0.92))
                        .flex()
                        .flex_col()
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(theme::border())
                        .rounded(theme::r_xl())
                        .shadow_lg()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .h(px(44.))
                                .px(px(14.))
                                .text_size(theme::text_lg())
                                .child(div().flex_none().w(px(14.)).font_family(theme::mono_font()).text_color(theme::accent_text()).child(prefix))
                                .child(div().flex_1().min_w_0().child(self.cmd.clone()))
                                .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(hint)),
                        )
                        .children(list.map(|l| div().border_t_1().border_color(theme::border()).child(l)))
                        .when(mode == CmdMode::Files, |d| {
                            let tip = |key: &'static str, what: &'static str| div().flex().items_center().gap(px(5.)).child(ui::kbd(key)).child(what);
                            d.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_x(px(14.))
                                    .gap_y(px(4.))
                                    .px(px(14.))
                                    .py(px(7.))
                                    .border_t_1()
                                    .border_color(theme::border())
                                    .text_size(theme::text_sm())
                                    .text_color(theme::fg_muted())
                                    .child(tip("↵", "open"))
                                    .child(tip(">", "commands"))
                                    .child(tip("@", "symbols"))
                                    .child(tip(":", "command line")),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    /// A message (`flash`), floating at the bottom of the stage.
    pub(super) fn render_toast(&self) -> Option<AnyElement> {
        let (msg, err) = self.message.clone()?;
        if self.cmd_mode.is_some() {
            return None;
        }
        Some(
            div()
                .absolute()
                .bottom(px(GAP + MODELINE_H + 10.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("toast")
                        .debug_selector(|| "toast".into())
                        .max_w(px(640.))
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(theme::r_lg())
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(if err { theme::danger() } else { theme::border() })
                        .shadow_lg()
                        .text_size(theme::text_md())
                        .text_color(if err { theme::danger() } else { theme::fg() })
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(msg),
                )
                .into_any_element(),
        )
    }
}
