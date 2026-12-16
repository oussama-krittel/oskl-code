//! A connection's Server activity tab: the sessions and queries running on the server, as a
//! list that refreshes every 2 seconds while it is on screen, with Cancel query and Terminate session.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;
use crate::db::activity::{self, Session};
use std::time::Duration;

pub(super) struct Activity {
    pub(super) conn: Conn,
    list: Option<Result<Vec<Session>, String>>,
    loading: bool,
    /// The session whose whole query is shown.
    picked: Option<i64>,
    /// What the last Cancel or Terminate said.
    note: Option<Result<String, String>>,
    /// When it was last drawn: it only reads while someone looks.
    seen: Instant,
    task: Option<Task<()>>,
    tick: Option<Task<()>>,
}

impl Activity {
    pub(super) fn new(conn: Conn) -> Activity {
        Activity { conn, list: None, loading: false, picked: None, note: None, seen: Instant::now(), task: None, tick: None }
    }

    pub(super) fn seen_now(&mut self) {
        self.seen = Instant::now();
    }
}

/// How often the list is read while the tab is on screen, and how long after it was drawn it still counts as being looked at.
const EVERY: Duration = Duration::from_secs(2);
const LOOKED_AT: Duration = Duration::from_secs(6);

impl DbView {
    fn activity_mut(&mut self) -> Option<&mut Activity> {
        match &mut self.body {
            Body::Activity(a) => Some(a),
            _ => None,
        }
    }

    /// Reads the list now, and again every 2 s while the tab is looked at.
    pub(super) fn start_activity(&mut self, cx: &mut Context<Self>) {
        self.load_activity(cx);
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let alive = this.update(cx, |v, cx| {
                    if matches!(&v.body, Body::Activity(a) if a.seen.elapsed() < LOOKED_AT && !a.loading) {
                        v.load_activity(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        if let Some(a) = self.activity_mut() {
            a.tick = Some(tick);
        }
    }

    pub(super) fn load_activity(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.activity_mut() else { return };
        a.loading = true;
        let work = engine::run(activity::list(a.conn.clone()));
        a.task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Some(a) = v.activity_mut() {
                    a.loading = false;
                    // A failed read keeps the last list on screen, with the reason above it.
                    match (r, &a.list) {
                        (Ok(l), _) => {
                            a.list = Some(Ok(l));
                            if a.note.as_ref().is_some_and(|n| n.is_err()) {
                                a.note = None;
                            }
                        }
                        (Err(e), Some(Ok(_))) => a.note = Some(Err(e)),
                        (Err(e), _) => a.list = Some(Err(e)),
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Asks, then cancels the session's query or ends the session.
    fn ask_stop(&mut self, s: Session, terminate: bool, cx: &mut Context<Self>) {
        let Some(a) = self.activity_mut() else { return };
        let conn = a.conn.clone();
        let (title, button, what) = if terminate {
            (format!("Terminate session {}?", s.id), "Terminate session", "Its connection closes, and what it hasn't committed is rolled back.")
        } else {
            (format!("Cancel the query of session {}?", s.id), "Cancel query", "The query stops; the session stays connected.")
        };
        let query: String = activity::one_line(&s.query).chars().take(300).collect();
        let weak = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title,
            detail: format!("{} on {}{}. {what}\n\n{query}", if s.user.is_empty() { "A session" } else { &s.user }, conn.title(), if s.database.is_empty() { String::new() } else { format!(" ({})", s.database) }),
            buttons: vec![button.into()],
            danger: true,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
                let (conn, id) = (conn.clone(), s.id);
                if let Some(v) = weak.upgrade() {
                    v.update(cx, |v, cx| v.stop_session(conn, id, terminate, cx));
                }
            }),
        }));
    }

    fn stop_session(&mut self, conn: Conn, id: i64, terminate: bool, cx: &mut Context<Self>) {
        let work = engine::run(activity::stop(conn, id, terminate));
        cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Some(a) = v.activity_mut() {
                    a.note = Some(r.map(|_| if terminate { format!("Session {id} terminated") } else { format!("Asked session {id} to cancel its query") }));
                }
                v.load_activity(cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_activity(&self, a: &Activity, cx: &mut Context<Self>) -> gpui::AnyElement {
        let can_cancel = activity::can_cancel(a.conn.kind);
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(crate::theme::h_header())
            .px(px(12.))
            .border_b_1()
            .border_color(theme::border())
            .when_some(a.conn.mark(), |el, c| el.border_t_2().border_color(theme::c(c)))
            .child(ui::small_icon("database", theme::fg_dim()))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child("Server activity"))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{} · refreshes every 2 s while you look", a.conn.title())))
            .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(match &a.list {
                Some(Ok(l)) => format!("{} session{}", l.len(), if l.len() == 1 { "" } else { "s" }),
                _ => String::new(),
            }))
            .child(ui::icon_button("db-activity-refresh", "refresh").debug_selector(|| "db-activity-refresh".into()).tooltip(ui::tooltip("Refresh now")).on_click(cx.listener(|v, _, _, cx| v.load_activity(cx))));
        let note = a.note.clone().map(|n| match n {
            Ok(t) => div().debug_selector(|| "db-activity-note".into()).mx(px(12.)).mt(px(6.)).text_color(theme::fg_dim()).child(t),
            Err(e) => div().debug_selector(|| "db-activity-note".into()).mx(px(12.)).mt(px(6.)).p(px(8.)).rounded(theme::r_md()).bg(theme::soft(theme::danger())).text_color(theme::fg()).child(e),
        });
        let cell = |w: f32, text: String| div().w(px(w)).flex_none().px(px(8.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(text);
        let body: gpui::AnyElement = match &a.list {
            None => div().p(px(12.)).text_color(theme::fg_muted()).child("Reading…").into_any_element(),
            Some(Err(e)) if e.contains("Not connected") => ui::empty_state("database", "Not connected", format!("Connect to {} to see its activity.", a.conn.title())).into_any_element(),
            Some(Err(e)) => div().m(px(12.)).p(px(8.)).rounded(theme::r_md()).bg(theme::soft(theme::danger())).text_color(theme::fg()).child(e.clone()).into_any_element(),
            Some(Ok(l)) if l.is_empty() => ui::empty_state("table", "Nothing running", "No other sessions are connected right now.").into_any_element(),
            Some(Ok(l)) => div()
                .id("db-activity-list")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .children(l.iter().map(|s| {
                    let open = a.picked == Some(s.id);
                    let running = !matches!(s.state.as_str(), "idle" | "sleeping" | "Sleep") && !s.state.starts_with("idle");
                    let (id, st1, st2) = (s.id, s.clone(), s.clone());
                    div()
                        .id(("db-session", s.id as usize))
                        .debug_selector(move || format!("db-session-{id}"))
                        .flex()
                        .flex_col()
                        .border_b_1()
                        .border_color(theme::border())
                        .when(open, |d| d.bg(theme::accent_soft()))
                        .hover(|d| d.bg(theme::ghost_hover()))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Some(a) = v.activity_mut() {
                                a.picked = if a.picked == Some(id) { None } else { Some(id) };
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .h(px(28.))
                                .child(cell(70., s.id.to_string()).font_family(theme::mono_font()).text_color(theme::fg_dim()))
                                .child(cell(110., s.user.clone()))
                                .child(cell(110., s.database.clone()).text_color(theme::fg_dim()))
                                .child(cell(150., s.state.clone()).text_color(if running { theme::success() } else { theme::fg_muted() }))
                                .child(cell(90., activity::duration(s.secs)).font_family(theme::mono_font()))
                                .child(div().flex_1().min_w_0().px(px(8.)).overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::mono_font()).text_color(theme::fg()).child(activity::one_line(&s.query)))
                                .when(can_cancel, |el| {
                                    el.child(
                                        ui::button(("db-session-cancel", s.id as usize), "Cancel query", None, ui::Btn::Ghost)
                                            .debug_selector(move || format!("db-session-cancel-{id}"))
                                            .h(theme::row_h())
                                            .px(px(6.))
                                            .text_size(theme::text_sm())
                                            .on_click(cx.listener(move |v, _, _, cx| {
                                                cx.stop_propagation();
                                                v.ask_stop(st1.clone(), false, cx);
                                            })),
                                    )
                                })
                                .child(
                                    ui::button(("db-session-terminate", s.id as usize), "Terminate", None, ui::Btn::Ghost)
                                        .debug_selector(move || format!("db-session-terminate-{id}"))
                                        .h(theme::row_h())
                                        .px(px(6.))
                                        .mr(px(8.))
                                        .text_size(theme::text_sm())
                                        .text_color(theme::danger())
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            cx.stop_propagation();
                                            v.ask_stop(st2.clone(), true, cx);
                                        })),
                                ),
                        )
                        .when(open, |el| el.child(div().px(px(78.)).pb(px(8.)).font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::fg()).child(if s.query.is_empty() { "(no query)".to_string() } else { s.query.chars().take(20_000).collect() })))
                }))
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .text_size(theme::text_md())
            .child(head)
            .children(note)
            .child(
                div().flex().flex_none().items_center().h(px(26.)).mt(px(6.)).border_b_1().border_color(theme::border()).text_size(theme::text_sm()).font_weight(FontWeight::MEDIUM).text_color(theme::fg_dim())
                    .child(cell(70., "ID".into()))
                    .child(cell(110., "User".into()))
                    .child(cell(110., "Database".into()))
                    .child(cell(150., "State".into()))
                    .child(cell(90., "Duration".into()))
                    .child(div().flex_1().px(px(8.)).child("Query (click a row for all of it)")),
            )
            .child(body)
            .into_any_element()
    }
}
