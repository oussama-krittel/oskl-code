//! Query parameters: `:name` in a query asks for values in a small form before it runs. The
//! values are kept per tab, and written into the query as literals quoted for the engine.

use super::*;

/// The form asking for values: the SQL to run (a plan request when `explain`), and a box for each name.
pub(super) struct ParamForm {
    sql: String,
    explain: Option<bool>,
    fields: Vec<(String, Entity<Editor>)>,
    _subs: Vec<Subscription>,
}

impl DbView {
    /// Runs `sql`, or asks for the values of its `:name` parameters first (SQL only).
    pub(super) fn run_or_ask(&mut self, sql: String, explain: Option<bool>, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        let kind = d.conn.kind;
        let mut names: Vec<String> = Vec::new();
        for (n, _) in if kind.is_sql() { db::sql::params(kind, &sql) } else { Vec::new() } {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        if names.is_empty() {
            return self.run_text(sql, explain, cx);
        }
        let mut subs = Vec::new();
        let fields = names
            .into_iter()
            .map(|n| {
                let old = d.param_values.iter().find(|(k, _)| *k == n).map(|(_, v)| v.as_str()).unwrap_or("");
                let editor = input("value", old, cx);
                subs.push(cx.subscribe(&editor, |v: &mut DbView, _, ev: &EditorEvent, cx| {
                    if matches!(ev, EditorEvent::Submit) {
                        v.submit_params(cx);
                    }
                }));
                (n, editor)
            })
            .collect();
        d.params = Some(ParamForm { sql, explain, fields, _subs: subs });
        d.focus_params = true;
        cx.notify();
    }

    /// The values typed are kept for next time, and the query runs with them.
    pub(super) fn submit_params(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        let Some(form) = d.params.take() else { return };
        let values: Vec<(String, String)> = form.fields.iter().map(|(n, e)| (n.clone(), e.read(cx).text())).collect();
        for (n, v) in &values {
            match d.param_values.iter_mut().find(|(k, _)| k == n) {
                Some(old) => old.1 = v.clone(),
                None => d.param_values.push((n.clone(), v.clone())),
            }
        }
        let sql = db::sql::bind(d.conn.kind, &form.sql, &values);
        self.run_text(sql, form.explain, cx);
    }

    pub(super) fn cancel_params(&mut self, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body {
            d.params = None;
        }
        cx.notify();
    }

    /// The first box of the form takes the keyboard (the form was just opened).
    pub(super) fn focus_params(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        if std::mem::take(&mut d.focus_params)
            && let Some((_, e)) = d.params.as_ref().and_then(|p| p.fields.first())
        {
            window.focus(&e.read(cx).focus_target(cx), cx);
        }
    }

    pub(super) fn render_params(&self, d: &Data, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let form = d.params.as_ref()?;
        Some(
            div()
                .debug_selector(|| "db-params".into())
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(6.))
                .px(px(12.))
                .py(px(8.))
                .border_t_1()
                .border_color(theme::border())
                .bg(theme::bg_card())
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child("Query parameters"))
                .child(div().flex().flex_wrap().gap(px(8.)).children(form.fields.iter().enumerate().map(|(i, (name, e))| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_none().font_family(theme::mono_font()).text_color(theme::fg_dim()).child(format!(":{name}")))
                        .child(ui::field(e.clone(), false).w(px(200.)).debug_selector(move || format!("db-param-{i}")))
                })))
                .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("Written into the query quoted for this database. Type NULL for NULL; empty is an empty text."))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(button("db-params-run", if form.explain.is_some() { "Explain" } else { "Run" }, Some("arrow-right"), true).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| v.submit_params(cx))))
                        .child(button("db-params-cancel", "Cancel", None, false).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| v.cancel_params(cx)))),
                ),
        )
    }
}
