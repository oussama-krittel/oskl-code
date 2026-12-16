//! What a mode shows when nothing of its own is open: where to start in it. A child of `workspace`.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::shell::shortcut;
use super::ws_chrome::{Mode, ReviewSource};
use super::*;
use crate::api_view::ApiOpen;
use crate::db_view::Open;

impl Workspace {
    /// The mode a tab belongs to.
    pub(super) fn tab_mode(kind: &TabKind) -> Mode {
        match kind {
            TabKind::Editor(_) | TabKind::Preview(_) | TabKind::Terminal(_) => Mode::Code,
            TabKind::Diff(_) | TabKind::DiffEdit(_) | TabKind::Merge(_) | TabKind::Pr(_) => Mode::Review,
            TabKind::Commit(_) => Mode::Review,
            TabKind::Git(_) => Mode::History,
            TabKind::Db(_) => Mode::Data,
            TabKind::Api(_) => Mode::Api,
        }
    }

    /// Shows what this mode had in front last in the split with the keyboard; with nothing of
    /// its own open, its home.
    pub(super) fn show_mode_tab(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.active.and_then(|a| self.tabs.get(a)).map(|t| Self::tab_mode(&t.kind));
        if front == Some(mode) {
            return;
        }
        let Some(pane) = self.pane(self.focused_pane) else { return };
        let last = self.shell.mode_tabs.get(&mode).copied().filter(|t| pane.items.contains(t));
        let tab = last.or_else(|| pane.items.iter().rev().copied().find(|t| self.tab_ix(*t).is_some_and(|ix| Self::tab_mode(&self.tabs[ix].kind) == mode)));
        match tab.and_then(|t| self.tab_ix(t)) {
            Some(ix) => self.activate(ix, window, cx),
            None => {
                let fp = self.focused_pane;
                if let Some(p) = self.pane_mut(fp) {
                    p.active = None;
                }
                self.sync_active();
            }
        }
    }

    /// A tab came to the front: its mode remembers it, and the sidebar goes with it into and out
    /// of the tools (a table brings the connections, a file brings the files back).
    pub(super) fn follow_tab(&mut self, ix: usize) {
        let Some(tab) = self.tabs.get(ix) else { return };
        let mode = Self::tab_mode(&tab.kind);
        self.shell.mode_tabs.insert(mode, tab.id);
        let tool = |m: Mode| matches!(m, Mode::Data | Mode::Api);
        let now = self.mode();
        if now.is_some_and(|now| now != mode && (tool(now) || tool(mode))) {
            self.side = match mode {
                Mode::Code => Side::Files,
                Mode::Review if self.shell.review_source == ReviewSource::PullRequests => Side::Prs,
                Mode::Review => Side::Git,
                Mode::History => Side::History,
                Mode::Data => Side::Databases,
                Mode::Api => Side::Api,
            };
        }
    }

    fn home(&self, id: &'static str, icon: &'static str, title: &str, about: &str) -> gpui_kit::component::scroll::Scrollable<Stateful<Div>> {
        div().id(id).debug_selector(move || id.to_string()).size_full().overflow_y_scrollbar().bg(theme::bg_editor()).child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .max_w(px(720.))
                .mx_auto()
                .px(px(32.))
                .pt(px(40.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(ui::icon(icon, theme::accent_text()).size(px(22.)))
                        .child(div().text_size(theme::text_2xl()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(title.to_string())),
                )
                .child(div().text_size(theme::text_lg()).text_color(theme::fg_dim()).child(about.to_string())),
        )
    }

    fn home_body() -> Div {
        div().flex().flex_col().gap(px(20.)).w_full().max_w(px(720.)).mx_auto().px(px(32.)).pt(px(20.)).pb(px(40.))
    }

    fn home_list(title: &str) -> Div {
        div().flex().flex_col().gap(px(2.)).child(div().px(px(8.)).mb(px(4.)).text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_muted()).child(title.to_string()))
    }

    fn home_row(id: String) -> Stateful<Div> {
        let sel = id.clone();
        ui::row(SharedString::from(id), false, false).debug_selector(move || sel.clone()).h(px(34.)).gap(px(10.)).text_size(theme::text_lg()).text_color(theme::fg()).cursor_pointer()
    }

    fn home_name(text: impl Into<SharedString>) -> Div {
        div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(text.into())
    }

    fn home_note(text: impl Into<SharedString>) -> Div {
        div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_md()).text_color(theme::fg_muted()).child(text.into())
    }

    /// The home of the mode the sidebar shows, or None (Code's start screen, or nothing to say).
    pub(super) fn render_home(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_project {
            return None;
        }
        match self.mode()? {
            Mode::Data => Some(self.render_data_home(cx)),
            Mode::Api => Some(self.render_api_home(cx)),
            Mode::Review => Some(self.render_review_home(cx)),
            Mode::Code | Mode::History => None,
        }
    }

    fn render_data_home(&self, cx: &mut Context<Self>) -> AnyElement {
        let panel = self.db_panel.read(cx);
        let conns: Vec<(crate::db::Conn, bool)> = panel.conns().iter().map(|c| (c.clone(), crate::db::engine::connected(&c.id))).collect();
        let tables: Vec<(String, Vec<String>, String, String)> = panel.tables().into_iter().take(12).map(|(c, p, l)| (c.clone(), p, l, panel.title_of(&c))).collect();
        let rows = conns.iter().enumerate().map(|(i, (c, live))| {
            let (id, id2, id3, live) = (c.id.clone(), c.id.clone(), c.id.clone(), *live);
            Self::home_row(format!("home-db-{i}"))
                .h(px(44.))
                .child(crate::db_view::kind_badge(c.kind).size(px(20.)))
                .child(div().flex_1().min_w_0().flex().flex_col().child(Self::home_name(c.title()).font_weight(FontWeight::MEDIUM)).child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).overflow_hidden().text_ellipsis().whitespace_nowrap().child(if live { format!("{}, connected", c.kind.label()) } else { format!("{} on {}", c.kind.label(), c.host) })))
                .when(live, |d| d.child(div().flex_none().size(px(7.)).rounded_full().bg(theme::success())))
                .child(ui::button(SharedString::from(format!("home-db-edit-{i}")), "Edit", None, ui::Btn::Ghost).on_click(cx.listener(move |ws, _, w, cx| {
                    cx.stop_propagation();
                    ws.open_db(Open::Edit(id2.clone()), false, w, cx);
                })))
                .child(ui::button(SharedString::from(format!("home-db-go-{i}")), if live { "New query" } else { "Connect" }, None, if live { ui::Btn::Secondary } else { ui::Btn::Primary }).debug_selector(move || format!("home-db-go-{i}")).on_click(cx.listener(move |ws, _, w, cx| {
                    cx.stop_propagation();
                    if live {
                        ws.open_db(Open::Query { conn: id3.clone(), path: Vec::new() }, false, w, cx);
                    } else {
                        ws.db_panel.update(cx, |p, cx| p.connect(&id3, cx));
                    }
                })))
                .on_click(cx.listener(move |ws, _, _, cx| ws.db_panel.update(cx, |p, cx| p.show_conn(&id, cx))))
        });
        let table_rows = tables.into_iter().enumerate().map(|(i, (conn, path, label, title))| {
            Self::home_row(format!("home-table-{i}"))
                .child(ui::small_icon("table", theme::fg_dim()))
                .child(Self::home_name(label))
                .child(Self::home_note(title))
                .on_click(cx.listener(move |ws, _, w, cx| ws.open_db(Open::Data { conn: conn.clone(), path: path.clone() }, false, w, cx)))
        });
        let any_table = table_rows.len() > 0;
        self.home("home-data", "database", "Databases", "Open a table, or write a query.")
            .child(
                Self::home_body()
                    .when(!conns.is_empty(), |d| d.child(Self::home_list("Connections").children(rows)))
                    .when(any_table, |d| d.child(Self::home_list("Tables").children(table_rows)))
                    .when(conns.is_empty(), |d| d.child(div().px(px(8.)).text_color(theme::fg_dim()).child("No connections yet. PostgreSQL, MySQL, SQLite, SQL Server, MongoDB, Redis and RabbitMQ work here.")))
                    .child(div().flex().child(ui::button("home-db-new", "New connection", Some("plus"), if conns.is_empty() { ui::Btn::Primary } else { ui::Btn::Secondary }).debug_selector(|| "home-db-new".into()).on_click(cx.listener(|ws, _, w, cx| ws.open_db(Open::New, false, w, cx))))),
            )
            .into_any_element()
    }

    fn render_api_home(&self, cx: &mut Context<Self>) -> AnyElement {
        let panel = self.api_panel.read(cx);
        let requests = panel.requests();
        let total = requests.len();
        let recent: Vec<(String, String, String, u16, String)> = panel.history().iter().take(6).map(|v| (v.id.clone(), v.request.method.clone(), v.request.url.clone(), v.status, crate::api_panel::ago(v.at))).collect();
        let saved = requests.into_iter().take(12).enumerate().map(|(i, (coll, name, item))| {
            let id = item.id.clone();
            Self::home_row(format!("home-req-{i}"))
                .child(crate::api_view::method_tag(&item.method))
                .child(Self::home_name(item.name.clone()))
                .child(Self::home_note(name))
                .on_click(cx.listener(move |ws, _, w, cx| ws.open_api(ApiOpen::Request { coll: coll.clone(), id: id.clone() }, false, w, cx)))
        });
        let recent_rows = recent.into_iter().enumerate().map(|(i, (id, method, url, status, when))| {
            Self::home_row(format!("home-visit-{i}"))
                .child(crate::api_view::method_tag(&method))
                .child(Self::home_note(url).text_color(theme::fg()))
                .when(status > 0, |d| d.child(div().flex_none().text_size(theme::text_md()).text_color(crate::api_view::status_color(status)).child(status.to_string())))
                .child(div().flex_none().text_size(theme::text_md()).text_color(theme::fg_muted()).child(when))
                .on_click(cx.listener(move |ws, _, w, cx| ws.open_api(ApiOpen::Visit(id.clone()), false, w, cx)))
        });
        let any_recent = recent_rows.len() > 0;
        let act = |id: &'static str, label: &'static str, icon: &'static str, kind: ui::Btn| ui::button(id, label, Some(icon), kind).debug_selector(move || id.to_string());
        self.home("home-api", "api", "API requests", "Send a request, or open a saved one.")
            .child(
                Self::home_body()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(act("home-api-new", "New request", "plus", ui::Btn::Primary).on_click(cx.listener(|ws, _, w, cx| ws.open_api(ApiOpen::New { coll: None, folder: None, req: None }, false, w, cx))))
                            .child(act("home-api-coll", "New collection", "new-folder", ui::Btn::Secondary).on_click(cx.listener(|ws, _, w, cx| ws.api_panel.update(cx, |p, cx| p.new_collection(w, cx)))))
                            .child(act("home-api-open", "Open collection…", "folder-open", ui::Btn::Secondary).on_click(cx.listener(|ws, _, _, cx| ws.api_panel.update(cx, |p, cx| p.open_collection(cx)))))
                            .child(act("home-api-import", "Import…", "arrow-down", ui::Btn::Secondary).tooltip(ui::tooltip("Postman, Insomnia, OpenAPI, a Bruno folder, .env")).on_click(cx.listener(|ws, _, _, cx| ws.api_panel.update(cx, |p, cx| p.import(cx))))),
                    )
                    .when(any_recent, |d| d.child(Self::home_list("Sent lately").children(recent_rows)))
                    .when(total > 0, |d| d.child(Self::home_list(&if total > 12 { format!("Saved requests (12 of {total}; ⌘P finds the rest)") } else { "Saved requests".to_string() }).children(saved))),
            )
            .into_any_element()
    }

    fn render_review_home(&self, cx: &mut Context<Self>) -> AnyElement {
        let n = self.change_count(cx);
        let branch = self.git.read(cx).branch_label();
        let (title, about) = match n {
            0 => ("Nothing to review".to_string(), format!("No changes on {branch}. Edits show up here.")),
            1 => ("1 file to review".to_string(), format!("On {branch}.")),
            n => (format!("{n} files to review"), format!("On {branch}.")),
        };
        let keys = |k: &str| k.split(" or ").map(|k| ui::kbd(k.to_string())).collect::<Vec<_>>();
        let hint = |label: &'static str, k: &str| div().flex().items_center().gap(px(8.)).h(px(28.)).px(px(8.)).text_color(theme::fg_dim()).child(div().flex_1().child(label)).children(keys(k));
        self.home("home-review", "git", &title, &about)
            .child(
                Self::home_body()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .when(n > 0, |d| {
                                d.child(ui::button("home-review-start", "Start reviewing", Some("git"), ui::Btn::Primary).debug_selector(|| "home-review-start".into()).on_click(cx.listener(|ws, _, _, cx| {
                                    ws.git_panel.update(cx, |p, cx| p.open_first_unreviewed(cx));
                                })))
                            })
                            .child({
                                let base = self.review_base(cx);
                                ui::button("home-review-work", format!("My changes since {base}"), Some("split"), ui::Btn::Secondary).debug_selector(|| "home-review-work".into()).tooltip(ui::tooltip("Everything changed here since that branch, committed or not")).on_click(cx.listener(|ws, _, w, cx| ws.review_against(w, cx)))
                            })
                            .child(ui::button("home-review-prs", "Pull requests", Some("pull-request"), if n == 0 { ui::Btn::Primary } else { ui::Btn::Secondary }).debug_selector(|| "home-review-prs".into()).on_click(cx.listener(|ws, _, w, cx| ws.set_review_source(ReviewSource::PullRequests, w, cx))))
                            .child(ui::button("home-review-compare", "Compare branches", Some("split"), ui::Btn::Secondary).on_click(cx.listener(|ws, _, w, cx| ws.open_cmd(CmdMode::Command, "compare ", w, cx)))),
                    )
                    .child(
                        Self::home_list("While reviewing")
                            .child(hint("Next or previous change", "F7 or ⇧F7"))
                            .child(hint("Mark the file reviewed (in the list)", "V"))
                            .child(hint("Find a file or a command", &shortcut("FindFile", "⌘P"))),
                    ),
            )
            .into_any_element()
    }

    /// How many files have changes, in all the workspace's repositories.
    pub(super) fn change_count(&self, cx: &App) -> usize {
        self.repos
            .iter()
            .map(|r| {
                let st = &r.read(cx).status;
                let mut paths: Vec<&str> = st.staged.iter().chain(&st.unstaged).chain(&st.conflicts).map(|c| c.path.as_str()).collect();
                paths.sort_unstable();
                paths.dedup();
                paths.len()
            })
            .sum()
    }
}
