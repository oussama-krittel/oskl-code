//! A table's Data View: the card's header strip, its rows, and the query console docked under them.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

/// Redis searches hashes and sets (by field or member); RabbitMQ shows details only.
fn is_searchable(d: &Data) -> bool {
    match d.conn.kind {
        Kind::RabbitMq => false,
        Kind::Redis => d.grid.as_ref().is_some_and(|g| matches!(g.grid.columns.first().map(String::as_str), Some("field" | "member"))),
        _ => true,
    }
}

/// Where a query runs: the database (and collection), else the connection.
fn query_place(d: &Data) -> String {
    let scope = scope_of(d.conn.kind, &d.path);
    match (&scope.database, &scope.collection) {
        (Some(db), Some(c)) => format!("{db} · {c}"),
        (Some(db), None) => db.clone(),
        _ => d.conn.title(),
    }
}

/// The result summary: rows and time, or what is going on.
fn status_text(d: &Data) -> String {
    match (&d.running, &d.query_error, d.results.get(d.result_ix)) {
        (Some(t), _, _) => format!("Running… {:.1}s", t.elapsed().as_secs_f32()),
        (_, Some(_), _) => "Failed".into(),
        _ if d.plan.is_some() => format!("Plan{}", d.took.map(|t| format!(" · {} ms", t.as_millis())).unwrap_or_default()),
        (_, _, Some(g)) => {
            let n = g.grid.rows.len();
            let rows = if g.grid.columns.is_empty() { g.grid.note.clone() } else { format!("{n}{} row{}", if g.grid.more { "+" } else { "" }, if n == 1 { "" } else { "s" }) };
            format!("{rows}{}", d.took.map(|t| format!(" · {} ms", t.as_millis())).unwrap_or_default())
        }
        _ => String::new(),
    }
}

/// The status text, in the Shell's bar and the console's header.
fn status_label(d: &Data) -> gpui::Div {
    div()
        .debug_selector(|| "db-query-status".into())
        .flex_none()
        .max_w(gpui::relative(0.5))
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_size(theme::text_sm())
        .text_color(if d.query_error.is_some() { theme::danger() } else { theme::fg_muted() })
        .child(status_text(d))
}

/// Run, or Stop while running.
fn run_button(d: &Data, cx: &mut Context<DbView>) -> gpui::Stateful<gpui::Div> {
    let running = d.running.is_some();
    button("db-run", if running { "Stop" } else { "Run" }, Some(if running { "stop" } else { "arrow-right" }), true)
        .h(theme::row_h())
        .px(px(8.))
        .tooltip(ui::tooltip(if running { "Stop the query" } else { "Run the selection or the statement at the cursor (⌘↵)" }))
        .on_click(cx.listener(|v, _, _, cx| v.stop_or_run(cx)))
}

/// Run all: every statement in the editor.
fn run_all_button(cx: &mut Context<DbView>) -> gpui::Stateful<gpui::Div> {
    button("db-run-all", "Run all", None, false).h(theme::row_h()).px(px(8.)).tooltip(ui::tooltip("Run every statement (⇧⌘↵)")).on_click(cx.listener(|v, _, w, cx| v.run_all(&RunAll, w, cx)))
}

/// Explain: the plan of the statement, not run.
fn explain_button(cx: &mut Context<DbView>) -> gpui::Stateful<gpui::Div> {
    button("db-explain-query", "Explain", None, false).h(theme::row_h()).px(px(8.)).tooltip(ui::tooltip("Show the plan of the selection or the statement at the cursor, without running it (⌥⌘E)")).on_click(cx.listener(|v, _, _, cx| v.explain_query(false, cx)))
}

/// Explain Analyze: runs the statement for real and measures each step.
fn analyze_button(cx: &mut Context<DbView>) -> gpui::Stateful<gpui::Div> {
    button("db-explain-analyze", "Analyze", None, false)
        .h(theme::row_h())
        .px(px(8.))
        .tooltip(ui::tooltip("Explain Analyze: runs the query for real, then shows each step's rows and time. Plain SELECTs only"))
        .on_click(cx.listener(|v, _, _, cx| v.explain_query(true, cx)))
}

/// What the query box takes, as a hint.
fn query_hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Postgres | Kind::SqlServer | Kind::MySql | Kind::Sqlite => "SQL — runs the selection or the statement at the cursor; ⇧⌘↵ runs all",
        Kind::MongoDb => "db.collection.find({…}), updateOne, aggregate([…])…",
        Kind::Redis => "Commands, one per line",
        Kind::RabbitMq => "API calls: GET /api/queues, or POST /api/… with a JSON body below",
    }
}

/// What a collection, key, queue or table is called in "This … is empty".
fn noun(d: &Data) -> &'static str {
    match d.conn.kind {
        Kind::MongoDb => "collection",
        Kind::Redis => "key",
        Kind::RabbitMq if d.path.first().is_some_and(|f| f == "Queues") => "queue",
        Kind::RabbitMq => "exchange",
        _ => "table",
    }
}

impl DbView {
    /// The rows could not be read: not connected (Connect), or what the server said (Retry).
    fn data_error(&self, d: &Data, e: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let id = d.conn.id.clone();
        if e.contains("Not connected") {
            return ui::empty_state("database", "Not connected", format!("Connect to {} to read this {}.", d.conn.title(), noun(d)))
                .child(button("db-connect-tab", "Connect", None, true).on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::Db(DbRequest::Changed { expand: Some(id.clone()) })))))
                .into_any_element();
        }
        let edit = d.conn.id.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .m(px(8.))
            .child(div().debug_selector(|| "db-load-error".into()).p(px(8.)).min_w_0().rounded(theme::r_md()).bg(theme::soft(theme::danger())).text_color(theme::fg()).child(e.to_string()))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button("db-retry", "Retry", None, true).on_click(cx.listener(|v, _, _, cx| v.load(cx))))
                    .when(!d.spec.filter.trim().is_empty(), |el| el.child(button("db-clear-where", "Clear WHERE", None, false).on_click(cx.listener(|v, _, _, cx| v.clear_where(cx)))))
                    .child(button("db-edit-conn", "Edit connection", None, false).on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Edit(edit.clone()))))))),
            )
            .into_any_element()
    }

    /// Under the column names of a table with no rows: said, with the way out when a filter caused it.
    fn empty_rows(&self, d: &Data, cx: &mut Context<Self>) -> gpui::Div {
        let filter = d.spec.search.trim().to_string();
        if filter.is_empty() && !d.spec.filter.trim().is_empty() {
            return ui::empty_state("search", "No rows match the WHERE", "Change the condition, or clear it.").child(button("db-clear-where", "Clear WHERE", None, false).on_click(cx.listener(|v, _, _, cx| v.clear_where(cx))));
        }
        if d.compass.is_some() {
            return ui::empty_state("collection", "No documents", "This collection is empty, or the filter matches nothing.");
        }
        if filter.is_empty() {
            return ui::empty_state("table", format!("This {} is empty", noun(d)), "There is nothing to show yet. Refresh to read it again.");
        }
        ui::empty_state("search", "No rows match the filter", format!("Nothing contains “{filter}”."))
            .child(button("db-clear-filter", "Clear filter", None, false).on_click(cx.listener(|v, _, _, cx| {
                if let Body::Data(d) = &v.body {
                    d.search.update(cx, |e, cx| e.set_text("", cx));
                }
                v.search_now(cx);
            })))
    }

    /// The card's header: what is open, its views, the filter, Refresh and Export.
    pub(super) fn data_header(&self, d: &Data, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let kind = d.conn.kind;
        let queue = kind == Kind::RabbitMq && d.path.first().is_some_and(|f| f == "Queues");
        let icon = match kind {
            Kind::MongoDb => "collection",
            Kind::Redis => "key",
            Kind::RabbitMq if queue => "queue",
            Kind::RabbitMq => "exchange",
            _ => "table",
        };
        let name = d.path.last().cloned().unwrap_or_default();
        let place = std::iter::once(d.conn.title()).chain(d.path.iter().take(d.path.len().saturating_sub(1)).cloned()).collect::<Vec<_>>().join(" / ");
        // MongoDB: Compass's tabs; the rest: Rows, and Results once a query has run.
        let views = match d.compass.as_deref() {
            Some(c) => Some(self.compass_views(d, c, cx)),
            None if kind.is_sql() || !d.results.is_empty() || d.query_error.is_some() || d.running.is_some() => {
                let view = |id: &'static str, text: &'static str, which: Inner, cx: &mut Context<Self>| {
                    ui::segment(id, text, d.inner == which).debug_selector(move || id.to_string()).on_click(cx.listener(move |v, _, _, cx| {
                        if let Body::Data(d) = &mut v.body {
                            d.inner = which;
                        }
                        cx.notify();
                    }))
                };
                let results = !d.results.is_empty() || d.query_error.is_some() || d.running.is_some();
                Some(ui::segmented().child(view("db-tab-data", "Rows", Inner::DataView, cx)).when(kind.is_sql(), |s| s.child(view("db-tab-structure", "Structure", Inner::Structure, cx))).when(results, |s| s.child(view("db-tab-results", "Results", Inner::Query, cx))))
            }
            None => None,
        };
        let compact = |b: gpui::Stateful<gpui::Div>| b.h(theme::row_h()).px(px(8.));
        ui::bar()
            .h(crate::theme::h_header())
            .px(px(12.))
            .gap(px(8.))
            .bg(theme::bg_editor())
            .overflow_hidden()
            // A marked connection (production…) shows its color along the top.
            .when_some(d.conn.mark(), |el, c| el.border_t_2().border_color(theme::c(c)))
            .when_some(d.conn.mark(), |el, c| el.child(ui::badge(d.conn.title(), theme::c(c)).debug_selector(|| "db-conn-mark".into()).max_w(px(160.)).overflow_hidden().text_ellipsis().whitespace_nowrap()))
            .when(d.conn.read_only, |el| el.child(ui::badge("Read-only", theme::fg_muted()).debug_selector(|| "db-read-only".into())))
            .child(ui::small_icon(icon, theme::fg_dim()))
            .child(div().flex_none().max_w(gpui::relative(0.3)).overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(name))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).font_family(theme::mono_font()).text_color(theme::fg_muted()).child(place))
            .children(views)
            .when(d.compass.is_none() && is_searchable(d), |el| el.child(ui::field(d.search.clone(), has_focus(&d.search, window, cx)).w(px(180.)).flex_shrink(1.)))
            .child(
                ui::icon_button("db-refresh", if d.loading { "stop" } else { "refresh" })
                    .debug_selector(|| "db-refresh".into())
                    .tooltip(ui::tooltip(if d.loading { "Stop" } else { "Refresh (⌘R)" }))
                    .on_click(cx.listener(|v, _, _, cx| v.stop_or_load(cx))),
            )
            .when(queue, |el| el.child(compact(button("db-peek", "Peek messages", Some("eye"), false)).on_click(cx.listener(|v, _, _, cx| v.peek_messages(cx)))))
            .when(kind.is_sql() && d.has_data && !d.conn.read_only, |el| {
                el.child(compact(button("db-import-open", "Import", None, false)).tooltip(ui::tooltip("Add rows from a CSV or JSON file")).on_click(cx.listener(|v, _, _, cx| v.start_import(cx))))
            })
            .when(kind != Kind::RabbitMq, |el| el.child(self.export_button(d, false, cx)))
    }

    /// The columns list or the rows-per-page list, where its button was clicked: a pick reads page one again.
    fn open_page_menu(&mut self, columns: bool, at: gpui::Point<gpui::Pixels>) {
        let Body::Data(d) = &self.body else { return };
        let again = |edit: Box<dyn Fn(&mut PageSpec)>| {
            move |v: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                if let Body::Data(d) = &mut v.body {
                    edit(&mut d.spec);
                    d.spec.offset = 0;
                }
                v.load(cx);
            }
        };
        let items = if columns {
            let all = d.grid.as_ref().map(|g| g.grid.columns.clone()).unwrap_or_default();
            std::iter::once(None)
                .chain(all.into_iter().map(Some))
                .map(|col: Option<String>| {
                    let (label, on) = (col.clone().unwrap_or_else(|| "All columns".into()), col == d.spec.column);
                    ui::pop_item(label, "", again(Box::new(move |s| s.column = col.clone()))).map(|i| i.checked(on))
                })
                .collect()
        } else {
            PAGE_SIZES.iter().map(|&n| ui::pop_item(format!("{n} rows"), "", again(Box::new(move |s| s.limit = n))).map(|i| i.checked(n == d.spec.limit))).collect()
        };
        self.menu = Some(ui::PopMenu::new(at, items));
    }

    pub(super) fn render_data_view(&self, d: &Data, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let kind = d.conn.kind;
        let (searchable, pageable) = (is_searchable(d), kind != Kind::RabbitMq);
        let (total, estimate) = match &d.page {
            Some(Ok(p)) => (p.total, p.estimate),
            _ => (None, false),
        };
        let shown = d.grid.as_ref().map(|g| g.grid.rows.len()).unwrap_or(0);
        let showing = match total {
            _ if d.loading && d.grid.is_none() => "Loading…".to_string(),
            Some(0) => "No records".to_string(),
            Some(t) => format!("Showing {}–{} of {}{} records", d.spec.offset + 1, d.spec.offset + shown, if estimate { "≈ " } else { "" }, group_digits(t)),
            None => format!("{shown} rows"),
        };
        let pages = total.map(|t| (t as usize).div_ceil(d.spec.limit.max(1)).max(1));
        let page_no = d.spec.offset / d.spec.limit.max(1) + 1;
        let col_label = d.spec.column.clone().unwrap_or_else(|| "All columns".into());
        let dropdown = |id: &'static str, text: String, columns: bool, cx: &mut Context<Self>| {
            ui::button(id, "", None, ui::Btn::Secondary)
                .debug_selector(move || id.to_string())
                .h(theme::row_h())
                .px(px(8.))
                .on_click(cx.listener(move |v, ev: &gpui::ClickEvent, _, cx| {
                    v.open_page_menu(columns, ev.position());
                    cx.notify();
                }))
                .child(div().max_w(px(170.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(text))
                .child(ui::small_icon("chevron-down", theme::fg_dim()).size(px(12.)))
        };
        let body: gpui::AnyElement = match (&d.page, &d.grid) {
            (Some(Err(e)), _) => self.data_error(d, e, cx),
            // No rows: the column names, and what to do about it under them.
            (_, Some(gv)) if !gv.grid.columns.is_empty() && gv.grid.rows.is_empty() && !d.loading => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(div().flex().flex_col().flex_none().h(px(31.)).overflow_hidden().child(self.render_grid(None, gv, false, cx)))
                .child(self.empty_rows(d, cx))
                .into_any_element(),
            (_, Some(gv)) if gv.grid.columns.is_empty() && !d.loading && d.spec.search.trim().is_empty() => self.empty_rows(d, cx).into_any_element(),
            (_, Some(gv)) if !gv.grid.columns.is_empty() => div().flex().flex_col().flex_1().min_h_0().child(self.render_grid(None, gv, kind != Kind::RabbitMq && kind != Kind::Redis, cx)).into_any_element(),
            (_, Some(gv)) => div().p(px(12.)).text_color(theme::fg_muted()).child(gv.grid.note.clone()).into_any_element(),
            _ => div().into_any_element(),
        };
        // An import being mapped takes the rows' place.
        let body = self.render_import(d, cx).unwrap_or(body);
        let note = d.grid.as_ref().map(|g| g.grid.note.clone()).filter(|n| !n.is_empty() && kind == Kind::Redis);
        div()
            .flex()
            .flex_col()
            .size_full()
            .when_some(d.compass.as_deref(), |el, c| el.child(div().px(px(12.)).pt(px(8.)).child(self.render_query_bar(c, window, cx))))
            .when(!matches!(d.page, Some(Err(_))), |el| {
                let docs = d.grid.as_ref().is_some_and(|g| g.grid.trees.is_some());
                // Narrow (a small split): the controls go on a line of their own rather than off the edge.
                el.child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .min_h(px(28.))
                        .px(px(12.))
                        .text_size(theme::text_sm())
                        .text_color(theme::fg_muted())
                        // (MongoDB: the range on the right says how many.)
                        .when(d.compass.is_none(), |el| el.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(showing)))
                        .when_some(note, |d, n| d.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(format!("· {n}"))))
                        .when(kind.is_sql() && d.has_data, |el| el.child(self.where_controls(d, window, cx)))
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .justify_end()
                                .min_w_0()
                                .items_center()
                                .gap(px(8.))
                                .when(d.compass.is_none() && searchable && kind != Kind::Redis, |el| el.child(div().flex_none().child(dropdown("db-columns", col_label, true, cx))))
                                .when(d.compass.is_none() && pageable, |el| el.child(div().flex_none().child(dropdown("db-sizes", format!("{} rows", d.spec.limit), false, cx))))
                                .when(d.compass.is_some(), |el| {
                                    let limit = d.spec.limit.max(1);
                                    let offset = d.spec.offset;
                                    let last = pages.unwrap_or(1);
                                    let arrow = |id: &'static str, icon: &'static str, on: bool| ui::icon_button(id, icon).debug_selector(move || id.to_string()).when(!on, |d| d.opacity(0.35));
                                    el.child(dropdown("db-sizes", format!("{}", d.spec.limit), false, cx))
                                        .child(div().debug_selector(|| "db-range".into()).child(match total {
                                            Some(0) | None if shown == 0 => "0 – 0 of 0".to_string(),
                                            Some(t) => format!("{} – {} of {}{}", group_digits((offset + 1) as u64), group_digits((offset + shown) as u64), if estimate { "≈ " } else { "" }, group_digits(t)),
                                            None => format!("{} – {}", offset + 1, offset + shown),
                                        }))
                                        .child(arrow("db-reload", "refresh", true).tooltip(ui::tooltip("Refresh")).on_click(cx.listener(|v, _, _, cx| v.load(cx))))
                                        .child(arrow("db-prev", "chevron-left", page_no > 1).when(page_no > 1, |b| b.on_click(cx.listener(move |v, _, _, cx| v.set_page(offset.saturating_sub(limit), cx)))))
                                        .child(arrow("db-next", "chevron-right", page_no < last).when(page_no < last, |b| b.on_click(cx.listener(move |v, _, _, cx| v.set_page(offset + limit, cx)))))
                                })
                                .when(docs || d.compass.is_some(), |el| el.child(mode_switch(d.doc_mode, cx))),
                        ),
                )
            })
            .children(self.render_changes_bar(d, cx))
            .child(match d.compass.as_deref().and_then(|c| self.render_explain(c, cx)) {
                Some(explain) => explain,
                None => body,
            })
            .when(d.compass.is_none() && pageable && pages.is_some_and(|p| p > 1), |el| {
                let pages = pages.unwrap_or(1);
                let limit = d.spec.limit.max(1);
                let offset = d.spec.offset;
                el.child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .items_center()
                        .gap(px(8.))
                        .py(px(4.))
                        .child(pager_button("db-prev", "Previous", "chevron-left").when(page_no > 1, |b| b.on_click(cx.listener(move |v, _, _, cx| v.set_page(offset.saturating_sub(limit), cx)))).when(page_no <= 1, |b| b.opacity(0.5)))
                        .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("Page {} of {}{}", group_digits(page_no as u64), if estimate { "≈ " } else { "" }, group_digits(pages as u64))))
                        .child(pager_button("db-next", "Next", "chevron-right").when(page_no < pages, |b| b.on_click(cx.listener(move |v, _, _, cx| v.set_page(offset + limit, cx)))).when(page_no >= pages, |b| b.opacity(0.5))),
                )
            })
            .into_any_element()
    }

    /// The result tabs, when a query gave several.
    fn result_tabs(&self, d: &Data, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        (d.results.len() > 1).then(|| {
            ui::bar().id("db-result-tabs").overflow_x_scroll().children(d.results.iter().enumerate().map(|(i, g)| {
                let text = if g.grid.columns.is_empty() { format!("{} · {}", i + 1, g.grid.note) } else { format!("Result {}", i + 1) };
                ui::tab(("db-result-tab", i), text, i == d.result_ix).max_w(px(260.)).overflow_hidden().text_ellipsis().on_click(cx.listener(move |v, _, _, cx| {
                    if let Body::Data(d) = &mut v.body {
                        d.result_ix = i;
                    }
                    cx.notify();
                }))
            }))
        })
    }

    /// The result on show: its rows, what happened, or what went wrong.
    fn results_body(&self, d: &Data, cx: &mut Context<Self>) -> gpui::AnyElement {
        if let (None, Some(plan)) = (&d.query_error, &d.plan) {
            return self.render_plan(plan, cx);
        }
        match (&d.query_error, d.results.get(d.result_ix)) {
            (Some(e), _) => div().debug_selector(|| "db-query-error".into()).m(px(8.)).p(px(8.)).rounded(theme::r_md()).bg(theme::soft(theme::danger())).text_color(theme::fg()).child(e.clone()).into_any_element(),
            (_, Some(gv)) if !gv.grid.columns.is_empty() => div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(self.render_grid(Some(d.result_ix), gv, false, cx))
                        .when(gv.grid.rows.is_empty(), |el| el.child(ui::empty_state("table", "No rows", "The query ran and returned no rows.")))
                        .when(gv.grid.more, |el| el.child(div().px(px(8.)).py(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("Showing the first {} rows; add a LIMIT (or a filter) for others.", db::MAX_ROWS)))),
                )
                .into_any_element(),
            (_, Some(gv)) => div().debug_selector(|| "db-query-note".into()).p(px(12.)).text_color(theme::fg()).child(gv.grid.note.clone()).into_any_element(),
            _ if d.running.is_some() => div().into_any_element(),
            _ => ui::empty_state("terminal", "No results yet", format!("Write a query above and press ⌘↵ to run it on {}.", query_place(d))).into_any_element(),
        }
    }

    /// Explain's plan as a tree: each step with its estimates, and with Analyze its rows, loops and
    /// time, a bar for its share of the whole, the slowest step marked.
    fn render_plan(&self, plan: &db::plan::Plan, cx: &mut Context<Self>) -> gpui::AnyElement {
        let steps = plan.flat();
        let slowest = plan.slowest();
        let num = |v: Option<f64>| v.map_or("–".to_string(), |v| group_digits(v.round().max(0.) as u64));
        let ms = |v: f64| if v < 1. { format!("{v:.3} ms") } else { format!("{v:.1} ms") };
        let cell = |w: f32, text: String, color: gpui::Hsla| div().flex_none().w(px(w)).text_align(gpui::TextAlign::Right).text_color(color).child(text);
        let head = |w: f32, text: &str| cell(w, text.to_string(), theme::fg_muted());
        let analyze = plan.analyze;
        let mut notes = plan.notes.clone();
        if !analyze {
            let can = matches!(&self.body, Body::Data(d) if db::plan::can_analyze(d.conn.kind));
            notes.push(if can { "Estimates only: nothing was run. Analyze measures each step." } else { "Estimates only: nothing was run." }.into());
        }
        div()
            .id("db-plan")
            .debug_selector(|| "db-plan".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                ui::bar()
                    .gap(px(8.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(if analyze { "Explain Analyze" } else { "Explain" }))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(notes.join(" · ")))
                    .child(ui::button("db-plan-close", "Close", Some("close"), ui::Btn::Ghost).h(theme::row_h()).px(px(6.)).on_click(cx.listener(|v, _, _, cx| {
                        if let Body::Data(d) = &mut v.body {
                            d.plan = None;
                        }
                        cx.notify();
                    }))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(4.))
                    .text_size(theme::text_sm())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().flex_1().text_color(theme::fg_muted()).child("Step"))
                    .child(head(72., "Est. rows"))
                    .child(head(64., "Cost"))
                    .when(analyze, |el| el.child(head(72., "Rows")).child(head(48., "Loops")).child(head(80., "Own time")).child(div().flex_none().w(px(90.)).text_color(theme::fg_muted()).child("Share"))),
            )
            .children(steps.iter().enumerate().map(|(i, (depth, n))| {
                let hot = slowest == Some(i);
                let share = n.self_ms.filter(|_| plan.total_ms > 0.).map_or(0., |t| (t / plan.total_ms).clamp(0., 1.)) as f32;
                div()
                    .id(("db-plan-step", i))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(3.))
                    .when(hot, |d| d.bg(theme::soft(theme::warning())))
                    .hover(|s| s.bg(theme::ghost_hover()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .pl(px(*depth as f32 * 18.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(div().flex_none().w(px(10.)).text_color(theme::fg_muted()).child(if *depth == 0 { "" } else { "└" }))
                                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme::fg()).child(n.label.clone()))
                                    .child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(theme::fg_dim()).child(n.detail.clone())),
                            )
                            .when(!n.cond.is_empty(), |el| el.child(div().pl(px(*depth as f32 * 18. + 16.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(n.cond.clone()))),
                    )
                    .child(cell(72., num(n.rows), theme::fg()).font_family(theme::mono_font()))
                    .child(cell(64., n.cost.map_or("–".into(), |c| format!("{c:.2}")), theme::fg()).font_family(theme::mono_font()))
                    .when(analyze, |el| {
                        el.child(cell(72., num(n.actual_rows), theme::fg()).font_family(theme::mono_font()))
                            .child(cell(48., num(n.loops), theme::fg()).font_family(theme::mono_font()))
                            .child(cell(80., n.self_ms.map_or("–".into(), ms), if hot { theme::warning() } else { theme::fg() }).font_family(theme::mono_font()))
                            .child(div().flex_none().w(px(90.)).h(px(4.)).rounded_full().bg(theme::ghost_fill()).child(div().h_full().w(gpui::relative(share)).rounded_full().bg(if hot { theme::warning() } else { theme::accent() })))
                    })
            }))
            .into_any_element()
    }

    /// What replaces the rows while a query's result is on show.
    pub(super) fn render_results(&self, d: &Data, cx: &mut Context<Self>) -> gpui::AnyElement {
        div().flex().flex_col().size_full().children(self.result_tabs(d, cx)).child(self.results_body(d, cx)).into_any_element()
    }

    /// MongoDB's Shell tab: the query above its results.
    pub(super) fn render_query(&self, d: &Data, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            // In a short split the query leaves the results their part.
            .child(div().h(px(220.)).max_h(gpui::relative(0.45)).flex_none().border_b_1().border_color(theme::border()).child(d.query.clone()))
            .child(
                ui::bar()
                    .gap(px(8.))
                    .px(px(12.))
                    .child(run_button(d, cx))
                    .child(ui::kbd("⌘↵"))
                    .when(db::plan::supported(d.conn.kind) && d.running.is_none(), |el| el.child(explain_button(cx)).when(db::plan::can_analyze(d.conn.kind), |el| el.child(analyze_button(cx))))
                    .child(self.history_button(d, cx))
                    .when(d.results.get(d.result_ix).is_some_and(|g| !g.grid.columns.is_empty() && g.grid.trees.is_none()), |el| el.child(self.export_button(d, true, cx)))
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("on {}", query_place(d))))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(crate::keybindings::shown(query_hint(d.conn.kind))))
                    .when(d.results.get(d.result_ix).is_some_and(|g| g.grid.trees.is_some()), |el| el.child(mode_switch(d.doc_mode, cx)))
                    .child(status_label(d)),
            )
            .children(self.result_tabs(d, cx))
            .child(self.results_body(d, cx))
            .into_any_element()
    }

    /// The queries written on this connection before: a click puts one in the editor, a star keeps it.
    fn history_button(&self, d: &Data, cx: &mut Context<Self>) -> gpui::AnyElement {
        let open = d.menu == Some(Menu::History);
        // Above the console at the bottom of a table; under the Shell's bar.
        let up = d.compass.is_none();
        let menu = open.then(|| {
            let rows: Vec<gpui::AnyElement> = history::of(&d.conn.id)
                .into_iter()
                .take(100)
                .enumerate()
                .map(|(i, e)| {
                    let (conn, text, saved) = (e.conn.clone(), e.text.clone(), e.saved);
                    let fill = e.text.clone();
                    ui::menu_item(("db-past", i), true)
                        .debug_selector(move || format!("db-past-{i}"))
                        .gap(px(8.))
                        .overflow_hidden()
                        .tooltip(ui::tooltip_text(e.text.chars().take(600).collect()))
                        .on_click(cx.listener(move |v, _, window, cx| {
                            if let Body::Data(d) = &mut v.body {
                                d.menu = None;
                                d.console_open = true;
                                // What's there now is kept too.
                                let now = d.query.read(cx).text();
                                if now.trim() != d.starter.trim() && now.trim() != fill.trim() {
                                    history::remember(&d.conn.id, &d.path, &now);
                                }
                                d.query.update(cx, |q, cx| q.apply_format(&fill, cx));
                                window.focus(&d.query.read(cx).focus_target(cx), cx);
                            }
                            cx.notify();
                        }))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::mono_font()).child(e.text.split_whitespace().collect::<Vec<_>>().join(" ")))
                        .child(
                            ui::button(("db-past-star", i), if saved { "Saved" } else { "Save" }, None, ui::Btn::Ghost)
                                .debug_selector(move || format!("db-past-star-{i}"))
                                .h(theme::row_h())
                                .px(px(6.))
                                .text_size(theme::text_sm())
                                .when(saved, |el| el.text_color(theme::accent_text()))
                                .tooltip(ui::tooltip(if saved { "Saved: stays on top. Click to stop keeping it" } else { "Keep this query on top of the list" }))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    history::set_saved(&conn, &text, !saved);
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                })
                .collect();
            let id = d.conn.id.clone();
            let empty = rows.is_empty();
            // Placed by an outer box: the kit's scrollbar wraps the menu in one that drops `absolute`.
            deferred(div().absolute().map(|el| if up { el.bottom(px(32.)).right_0() } else { el.top(px(32.)).left_0() }).w(px(520.)).child(
                ui::menu()
                    .id("db-past")
                    .debug_selector(|| "db-past".into())
                    .h_auto()
                    .max_h(px(360.))
                    .overflow_y_scrollbar()
                    .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                        if let Body::Data(d) = &mut v.body {
                            d.menu = None;
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .px(px(12.))
                            .py(px(4.))
                            .text_size(theme::text_sm())
                            .text_color(theme::fg_muted())
                            .child(div().flex_1().child(format!("Queries on {}", d.conn.title())))
                            .when(!empty, |el| {
                                el.child(ui::button("db-past-clear", "Clear", None, ui::Btn::Ghost).h(theme::row_h()).px(px(6.)).text_size(theme::text_sm()).tooltip(ui::tooltip("Forget these queries (saved ones stay)")).on_click(cx.listener(move |_, _, _, cx| {
                                    history::clear(&id);
                                    cx.notify();
                                })))
                            }),
                    )
                    .when(empty, |el| el.child(div().px(px(12.)).py(px(8.)).text_color(theme::fg_muted()).child("None yet. Each query you run is kept here.")))
                    .children(rows),
            ))
            .with_priority(1)
        });
        div()
            .relative()
            .flex_none()
            .child(
                ui::button("db-past-button", "", Some("history"), ui::Btn::Ghost)
                    .debug_selector(|| "db-past-button".into())
                    .h(theme::row_h())
                    .px(px(6.))
                    .tooltip(ui::tooltip("Earlier and saved queries"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Body::Data(d) = &mut v.body {
                            d.menu = (!open).then_some(Menu::History);
                        }
                        cx.notify();
                    })),
            )
            .children(menu)
            .into_any_element()
    }

    /// The query console docked under a table: its header always, its editor once opened. A
    /// result replaces the rows above it; the divider between them is dragged for the height.
    pub(super) fn render_console(&self, d: &Data, cx: &mut Context<Self>) -> gpui::Div {
        let open = d.console_open;
        let divider = if open {
            ui::splitter("db-console-resize", false, self.console_drag.is_some())
                .on_mouse_down(MouseButton::Left, cx.listener(|v, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Body::Data(d) = &v.body {
                        v.console_drag = Some((ev.position.y, d.console_h));
                    }
                }))
                .into_any_element()
        } else {
            ui::hairline().into_any_element()
        };
        let title = div()
            .id("db-tab-query")
            .debug_selector(|| "db-tab-query".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h_full()
            .tooltip(ui::tooltip(if open { "Hide the query editor" } else { "Write a query on this connection" }))
            .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(12.)))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child("Query"))
            .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("on {}", query_place(d))))
            .on_click(cx.listener(|v, _, window, cx| {
                let own = v.focus.clone();
                if let Body::Data(d) = &mut v.body {
                    d.console_open = !d.console_open;
                    let target = if d.console_open { d.query.read(cx).focus_target(cx) } else { own };
                    window.focus(&target, cx);
                }
                cx.notify();
            }));
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(12.))
            .bg(theme::bg_editor())
            .child(title)
            .child(div().flex_1().min_w_0().when(open, |el| el.overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(crate::keybindings::shown(query_hint(d.conn.kind)))))
            .when(d.results.get(d.result_ix).is_some_and(|g| g.grid.trees.is_some()), |el| el.child(mode_switch(d.doc_mode, cx)))
            .child(status_label(d))
            .child(self.history_button(d, cx))
            .when(d.results.get(d.result_ix).is_some_and(|g| !g.grid.columns.is_empty() && g.grid.trees.is_none()), |el| el.child(self.export_button(d, true, cx)))
            .child(run_button(d, cx))
            .when(d.conn.kind.is_sql() && d.running.is_none(), |el| el.child(run_all_button(cx)))
            .when(db::plan::supported(d.conn.kind) && d.running.is_none(), |el| el.child(explain_button(cx)).when(db::plan::can_analyze(d.conn.kind), |el| el.child(analyze_button(cx))))
            .child(ui::kbd("⌘↵"));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(divider)
            .child(header)
            .children(self.render_params(d, cx))
            // In a short split the query leaves the results their part.
            .when(open, |el| el.child(div().h(px(d.console_h)).max_h(gpui::relative(0.6)).flex_none().border_t_1().border_color(theme::border()).child(d.query.clone())))
    }
}
