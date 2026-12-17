//! Compare tabs: a table's rows against another table's (same primary key), or a schema's structure
//! against another's. Pick the other side from a list, read both, see what differs.

use super::*;
use crate::db::compare::{self, MAX_COMPARE_ROWS, RowDiff, SchemaDiff};
use crate::db::ddl;
use crate::db::sql::Structure;
use gpui::uniform_list;
use gpui_kit::component::scroll::ScrollableElement as _;
use std::ops::Range;

/// Lines of one kind a result lists (the rest are counted).
const SHOWN: usize = 300;
const CELL_W: f32 = 150.;
const TAG_W: f32 = 86.;

pub(super) struct Compare {
    pub(super) conn: Conn,
    /// The table's path, or (a structure compare) the schema's.
    pub(super) left: Vec<String>,
    structure: bool,
    right_conn: Conn,
    /// The connections it can be compared with: the same type, connected.
    conns: Vec<Conn>,
    options: Option<Result<Vec<Vec<String>>, String>>,
    filter: Entity<Editor>,
    running: bool,
    outcome: Option<Outcome>,
    task: Option<Task<()>>,
    options_task: Option<Task<()>>,
}

enum Outcome {
    Failed(String),
    Rows(Box<RowsResult>),
    Schema(Box<SchemaResult>),
}

struct RowsResult {
    right: String,
    diff: RowDiff,
    truncated: bool,
    lines: Arc<Vec<Line>>,
}

struct SchemaResult {
    right: Vec<String>,
    right_title: String,
    diff: SchemaDiff,
    left_all: Vec<(String, Structure)>,
    right_all: Vec<(String, Structure)>,
    /// The script on show: (it changes the left, else the right; its statements).
    script: Option<(bool, ddl::Plan)>,
}

enum Fetched {
    Rows(Box<RowDiff>, bool),
    Schema(Vec<(String, Structure)>, Vec<(String, Structure)>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tag {
    Columns,
    Section,
    OnlyLeft,
    OnlyRight,
    Left,
    Right,
}

#[derive(Clone, Debug)]
struct Line {
    tag: Tag,
    cells: Vec<String>,
    hot: Vec<bool>,
}

fn cell_text(v: &Option<String>) -> String {
    v.as_deref().map_or("NULL".to_string(), |s| sql_ui::drawn(&s.replace(['\n', '\r', '\t'], " "), 120))
}

/// The lines of a result, each of one row's height: the columns, then each kind of difference.
fn lines_of(d: &RowDiff) -> Vec<Line> {
    let section = |text: String| Line { tag: Tag::Section, cells: vec![text], hot: vec![false] };
    let row = |tag: Tag, cells: &[Option<String>], hot: &[usize]| Line { tag, hot: (0..cells.len()).map(|i| hot.contains(&i)).collect(), cells: cells.iter().map(cell_text).collect() };
    let mut out = vec![Line { tag: Tag::Columns, cells: d.columns.clone(), hot: vec![false; d.columns.len()] }];
    let more = |n: usize| (n > SHOWN).then(|| section(format!("… and {} more not shown", n - SHOWN)));
    if !d.only_left.is_empty() {
        out.push(section(format!("Only on the left ({})", d.only_left.len())));
        out.extend(d.only_left.iter().take(SHOWN).map(|r| row(Tag::OnlyLeft, r, &[])));
        out.extend(more(d.only_left.len()));
    }
    if !d.only_right.is_empty() {
        out.push(section(format!("Only on the right ({})", d.only_right.len())));
        out.extend(d.only_right.iter().take(SHOWN).map(|r| row(Tag::OnlyRight, r, &[])));
        out.extend(more(d.only_right.len()));
    }
    if !d.changed.is_empty() {
        out.push(section(format!("Changed ({}): the left row, then the right one; the cells that differ are marked", d.changed.len())));
        for c in d.changed.iter().take(SHOWN) {
            out.push(row(Tag::Left, &c.left, &c.cols));
            out.push(row(Tag::Right, &c.right, &c.cols));
        }
        out.extend(more(d.changed.len()));
    }
    out
}

impl Compare {
    pub(super) fn new(conn: Conn, left: Vec<String>, structure: bool, cx: &mut App) -> Compare {
        let conns: Vec<Conn> = db::load().into_iter().filter(|c| c.kind == conn.kind && (c.id == conn.id || engine::connected(&c.id))).collect();
        Compare { right_conn: conn.clone(), conn, left, structure, conns, options: None, filter: input("Filter", "", cx), running: false, outcome: None, task: None, options_task: None }
    }

    /// The list to pick from couldn't be read (the connection wasn't connected yet).
    pub(super) fn needs_options(&self) -> bool {
        matches!(self.options, Some(Err(_)))
    }

    /// The left side as it's named in the tab.
    fn left_title(&self) -> String {
        self.left.iter().skip(usize::from(matches!(self.conn.kind, Kind::Postgres | Kind::SqlServer))).cloned().collect::<Vec<_>>().join(" / ")
    }
}

impl DbView {
    fn cmp_mut(&mut self) -> Option<&mut Compare> {
        match &mut self.body {
            Body::Compare(c) => Some(c),
            _ => None,
        }
    }

    /// Reads what the right side can be (its tables, or its schemas).
    pub(super) fn load_compare_options(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.cmp_mut() else { return };
        c.options = None;
        let (conn, structure) = (c.right_conn.clone(), c.structure);
        let work = engine::run(async move { if structure { compare::schemas(conn).await } else { compare::tables(conn).await } });
        c.options_task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Some(c) = v.cmp_mut() {
                    c.options = Some(r);
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn pick_right_conn(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(c) = self.cmp_mut() else { return };
        if let Some(r) = c.conns.get(i) {
            c.right_conn = r.clone();
        }
        self.load_compare_options(cx);
    }

    /// The other side was picked: both are read and compared.
    fn run_compare(&mut self, right: Vec<String>, cx: &mut Context<Self>) {
        let Some(c) = self.cmp_mut() else { return };
        let (lc, rc, left, structure) = (c.conn.clone(), c.right_conn.clone(), c.left.clone(), c.structure);
        let right_title = format!("{}: {}", rc.title(), right.join(" / "));
        let (kind, r2) = (lc.kind, right.clone());
        c.running = true;
        c.outcome = None;
        let work = engine::run(async move {
            if structure {
                let l = compare::load_schema(lc.clone(), left.clone()).await?;
                let r = compare::load_schema(rc.clone(), r2).await?;
                Ok(Fetched::Schema(l, r))
            } else {
                let ls = engine::structure(lc.clone(), left.clone()).await?;
                let rs = engine::structure(rc.clone(), r2.clone()).await?;
                let key = compare::same_key(&ls, &rs).map_err(|e| anyhow::anyhow!(e))?;
                let (lg, lt) = compare::fetch(lc, left, key.clone()).await?;
                let (rg, rt) = compare::fetch(rc, r2, key.clone()).await?;
                let diff = compare::compare_rows(&lg, &rg, &key).map_err(|e| anyhow::anyhow!(e))?;
                Ok(Fetched::Rows(Box::new(diff), lt || rt))
            }
        });
        c.task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                let Some(c) = v.cmp_mut() else { return };
                c.running = false;
                c.outcome = Some(match r {
                    Err(e) => Outcome::Failed(e),
                    Ok(Fetched::Rows(diff, truncated)) => {
                        let lines = Arc::new(lines_of(&diff));
                        Outcome::Rows(Box::new(RowsResult { right: right_title, diff: *diff, truncated, lines }))
                    }
                    Ok(Fetched::Schema(l, r)) => {
                        let diff = compare::compare_schemas(kind, &l, &r);
                        Outcome::Schema(Box::new(SchemaResult { right, right_title, diff, left_all: l, right_all: r, script: None }))
                    }
                });
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The DDL that makes one schema like the other: shown, and copied with its button.
    fn show_script(&mut self, change_left: bool, cx: &mut Context<Self>) {
        let Some(c) = self.cmp_mut() else { return };
        let (kind, left_path) = (c.conn.kind, c.left.clone());
        let Some(Outcome::Schema(s)) = &mut c.outcome else { return };
        let plan = if change_left { ddl::migrate(kind, &left_path, &s.left_all, &s.right_all) } else { ddl::migrate(kind, &s.right, &s.right_all, &s.left_all) };
        s.script = Some((change_left, plan));
        cx.notify();
    }

    fn compare_again(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.cmp_mut() {
            c.outcome = None;
            c.task = None;
            c.running = false;
        }
        cx.notify();
    }

    // ------------------------------------------------------------ drawing

    pub(super) fn render_compare(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Body::Compare(c) = &self.body else { return div().into_any_element() };
        let what = if c.structure { "structure of" } else { "rows of" };
        let summary = match &c.outcome {
            Some(Outcome::Rows(r)) => format!("with {}", r.right),
            Some(Outcome::Schema(s)) => format!("with {}", s.right_title),
            _ => String::new(),
        };
        let head = ui::bar()
            .h(crate::theme::h_header())
            .px(px(12.))
            .gap(px(8.))
            .bg(theme::bg_editor())
            .when_some(c.conn.mark(), |el, col| el.border_t_2().border_color(theme::c(col)))
            .child(ui::small_icon("table", theme::fg_dim()))
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(format!("Compare the {what} {}", c.left_title())))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(summary))
            .when(c.outcome.is_some(), |el| el.child(button("db-cmp-change", "Compare with another…", None, false).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| v.compare_again(cx)))));
        let body: gpui::AnyElement = match (&c.outcome, c.running) {
            (_, true) => div().p(px(12.)).text_color(theme::fg_muted()).child("Reading both sides…").into_any_element(),
            (Some(Outcome::Failed(e)), _) => div().m(px(12.)).p(px(8.)).rounded(theme::r_md()).bg(theme::soft(theme::danger())).text_color(theme::fg()).debug_selector(|| "db-cmp-error".into()).child(e.clone()).into_any_element(),
            (Some(Outcome::Rows(r)), _) => self.render_rows_result(r, cx),
            (Some(Outcome::Schema(s)), _) => self.render_schema_result(s, cx),
            (None, _) => self.render_picker(c, window, cx),
        };
        div().flex().flex_col().size_full().text_size(theme::text_md()).child(head).child(div().flex_1().min_h_0().flex().flex_col().child(body)).into_any_element()
    }

    /// Where to compare with: the connection, and a list of tables (or schemas) to click.
    fn render_picker(&self, c: &Compare, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let what = if c.structure { "schema" } else { "table" };
        let filter = c.filter.read(cx).text().to_lowercase();
        let own = |p: &Vec<String>| c.right_conn.id == c.conn.id && *p == c.left;
        let list: gpui::AnyElement = match &c.options {
            None => div().p(px(12.)).text_color(theme::fg_muted()).child(format!("Reading the {what}s…")).into_any_element(),
            Some(Err(e)) => div().m(px(12.)).p(px(8.)).rounded(theme::r_md()).bg(theme::soft(theme::danger())).text_color(theme::fg()).child(e.clone()).into_any_element(),
            Some(Ok(all)) => {
                let items: Arc<Vec<(Vec<String>, String)>> = Arc::new(all.iter().filter(|p| !own(p)).map(|p| (p.clone(), p.join(" / "))).filter(|(_, label)| filter.is_empty() || label.to_lowercase().contains(&filter)).collect());
                if items.is_empty() {
                    ui::empty_state("search", format!("No {what} to compare with"), "Nothing matches, or there is no other one on this connection.").into_any_element()
                } else {
                    let n = items.len();
                    { let h = crate::ui::list_handle("db-cmp-options"); crate::ui::scrolled(uniform_list(
                        "db-cmp-options",
                        n,
                        cx.processor(move |_: &mut DbView, range: Range<usize>, _, cx| {
                            range
                                .map(|i| {
                                    let (path, label) = items[i].clone();
                                    div()
                                        .id(("db-cmp-option", i))
                                        .debug_selector(move || format!("db-cmp-option-{i}"))
                                        .flex()
                                        .items_center()
                                        .h(px(26.))
                                        .px(px(12.))
                                        .hover(|d| d.bg(theme::ghost_hover()))
                                        .child(label)
                                        .on_click(cx.listener(move |v, _, _, cx| v.run_compare(path.clone(), cx)))
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&h)
                    .flex_1()
                    .min_h_0(), &h) }
                    .into_any_element()
                }
            }
        };
        let conns = (c.conns.len() > 1).then(|| {
            div().flex().flex_wrap().gap(px(6.)).children(c.conns.iter().enumerate().map(|(i, k)| {
                let on = k.id == c.right_conn.id;
                div()
                    .id(("db-cmp-conn", i))
                    .debug_selector(move || format!("db-cmp-conn-{i}"))
                    .flex()
                    .items_center()
                    .h(px(24.))
                    .px(px(10.))
                    .rounded(theme::r_md())
                    .bg(if on { theme::accent_soft() } else { theme::ghost_fill() })
                    .child(k.title())
                    .on_click(cx.listener(move |v, _, _, cx| v.pick_right_conn(i, cx)))
            }))
        });
        let note = if c.structure { "Pick the schema to compare with (the same type of server, on this connection or another connected one)." } else { "Pick the table to compare with. Both need the same primary key; rows are matched by it." };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .pt(px(10.))
            .child(div().px(px(12.)).text_color(theme::fg_dim()).child(note))
            .children(conns.map(|el| el.px(px(12.))))
            .child(div().px(px(12.)).child(ui::field(c.filter.clone(), has_focus(&c.filter, window, cx)).w(px(280.)).debug_selector(|| "db-cmp-filter".into())))
            .child(list)
            .into_any_element()
    }

    fn render_rows_result(&self, r: &RowsResult, cx: &mut Context<Self>) -> gpui::AnyElement {
        let d = &r.diff;
        let pill = |n: usize, text: &str, color: gpui::Hsla| ui::pill(format!("{n} {text}"), color);
        let notes: Vec<String> = [
            r.truncated.then(|| format!("Only the first {MAX_COMPARE_ROWS} rows of each table (in key order) were read: a row listed as only on one side may just be past the other side's first {MAX_COMPARE_ROWS}.")),
            (!d.left_only_columns.is_empty()).then(|| format!("Only the left has: {} (not compared).", d.left_only_columns.join(", "))),
            (!d.right_only_columns.is_empty()).then(|| format!("Only the right has: {} (not compared).", d.right_only_columns.join(", "))),
        ]
        .into_iter()
        .flatten()
        .collect();
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .child(pill(d.only_left.len(), "only on the left", theme::danger()))
            .child(pill(d.only_right.len(), "only on the right", theme::success()))
            .child(pill(d.changed.len(), "changed", theme::warning()))
            .child(pill(d.same, "the same", theme::fg_muted()));
        let notes = div().flex().flex_col().gap(px(2.)).px(px(12.)).pb(px(6.)).text_size(theme::text_sm()).text_color(theme::fg_dim()).debug_selector(|| "db-cmp-notes".into()).children(notes.into_iter().map(|n| div().child(n)));
        if d.is_alike() {
            return div().flex().flex_col().flex_1().min_h_0().child(head).child(notes).child(ui::empty_state("check", "The rows are the same", "Every row of one is in the other, with the same values.")).into_any_element();
        }
        let lines = r.lines.clone();
        let total_w = TAG_W + CELL_W * d.columns.len().max(1) as f32 + 12.;
        let list = { let h = crate::ui::list_handle("db-cmp-lines"); crate::ui::scrolled(uniform_list(
            "db-cmp-lines",
            lines.len(),
            cx.processor(move |_: &mut DbView, range: Range<usize>, _, _| range.map(|i| line_el(&lines[i], total_w)).collect::<Vec<_>>()),
        )
        .track_scroll(&h)
        .size_full(), &h) };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .debug_selector(|| "db-cmp-rows".into())
            .child(head)
            .child(notes)
            .child(div().id("db-cmp-scroll").flex_1().min_h_0().overflow_x_scrollbar().child(div().h_full().w(px(total_w)).child(list)))
            .into_any_element()
    }

    fn render_schema_result(&self, s: &SchemaResult, cx: &mut Context<Self>) -> gpui::AnyElement {
        let d = &s.diff;
        if d.is_alike() {
            return ui::empty_state("check", "The structure is the same", format!("{} tables, each with the same columns, indexes and foreign keys.", d.same)).into_any_element();
        }
        let list = |title: String, color: gpui::Hsla, names: &[String]| {
            div().flex().flex_col().mb(px(10.)).child(div().py(px(2.)).font_weight(FontWeight::SEMIBOLD).text_color(color).child(title)).children(names.iter().map(|n| div().px(px(8.)).h(px(22.)).child(n.clone())))
        };
        let line_color = |l: &str| match l.chars().next() {
            Some('+') => theme::success(),
            Some('−') => theme::danger(),
            _ => theme::warning(),
        };
        let script = s.script.as_ref().map(|(change_left, plan)| {
            let text = ddl::script(&plan.statements);
            let copy = text.clone();
            let n = plan.statements.len();
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(10.))
                .rounded(theme::r_md())
                .bg(theme::bg_card())
                .border_1()
                .border_color(theme::border())
                .debug_selector(|| "db-cmp-script".into())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Makes the {} like the {}: {n} statement{}", if *change_left { "left" } else { "right" }, if *change_left { "right" } else { "left" }, if n == 1 { "" } else { "s" })))
                        .child(div().flex_1())
                        .child(button("db-cmp-copy", "Copy SQL", Some("copy"), true).on_click(cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            cx.emit(Request::Message(format!("Copied {n} statement{}", if n == 1 { "" } else { "s" })));
                        }))),
                )
                .child(div().text_size(theme::text_sm()).text_color(theme::fg_dim()).child("It drops what the other side doesn't have. Read it before it is run."))
                .children(plan.blocked.iter().map(|b| div().text_size(theme::text_sm()).text_color(theme::danger()).child(b.clone())))
                .children(plan.notes.iter().map(|b| div().text_size(theme::text_sm()).text_color(theme::fg_dim()).child(b.clone())))
                .child(div().id("db-cmp-script-text").max_h(px(260.)).overflow_y_scrollbar().font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::fg()).child(if text.is_empty() { "-- nothing to change".to_string() } else { text }))
        });
        div()
            .id("db-cmp-schema")
            .debug_selector(|| "db-cmp-schema".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .p(px(12.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .pb(px(10.))
                    .child(ui::pill(format!("{} only on the left", d.only_left.len()), theme::danger()))
                    .child(ui::pill(format!("{} only on the right", d.only_right.len()), theme::success()))
                    .child(ui::pill(format!("{} different", d.changed.len()), theme::warning()))
                    .child(ui::pill(format!("{} the same", d.same), theme::fg_muted()))
                    .child(div().flex_1())
                    .child(button("db-cmp-make-right", "SQL: make the right like the left", None, false).on_click(cx.listener(|v, _, _, cx| v.show_script(false, cx))))
                    .child(button("db-cmp-make-left", "SQL: make the left like the right", None, false).on_click(cx.listener(|v, _, _, cx| v.show_script(true, cx)))),
            )
            .children(script.map(|el| el.mb(px(12.))))
            .when(!d.only_left.is_empty(), |el| el.child(list(format!("Tables only on the left ({})", d.only_left.len()), theme::danger(), &d.only_left)))
            .when(!d.only_right.is_empty(), |el| el.child(list(format!("Tables only on the right ({})", d.only_right.len()), theme::success(), &d.only_right)))
            .when(!d.changed.is_empty(), |el| {
                el.child(div().py(px(2.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::warning()).child(format!("Tables that differ ({}): − only on the left, + only on the right, ~ different", d.changed.len())))
                    .children(d.changed.iter().map(|t| {
                        div()
                            .flex()
                            .flex_col()
                            .mb(px(8.))
                            .child(div().px(px(8.)).py(px(2.)).font_weight(FontWeight::MEDIUM).child(t.name.clone()))
                            .children(t.lines.iter().map(|l| div().px(px(16.)).min_h(px(20.)).font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(line_color(l)).child(l.clone())))
                    }))
            })
            .into_any_element()
    }
}

/// One line of a rows result.
fn line_el(l: &Line, total_w: f32) -> gpui::Div {
    let (tag, color, bg) = match l.tag {
        Tag::Columns => ("", theme::fg_dim(), None),
        Tag::Section => ("", theme::fg(), None),
        Tag::OnlyLeft => ("left only", theme::danger(), Some(theme::soft(theme::danger()))),
        Tag::OnlyRight => ("right only", theme::success(), Some(theme::soft(theme::success()))),
        Tag::Left => ("left", theme::fg_dim(), None),
        Tag::Right => ("right", theme::fg_dim(), None),
    };
    let row = div().flex().flex_none().items_center().h(px(22.)).min_w(px(total_w)).when_some(bg, |d, b| d.bg(b));
    if l.tag == Tag::Section {
        return row.mt(px(6.)).px(px(12.)).font_weight(FontWeight::SEMIBOLD).child(l.cells[0].clone());
    }
    row.when(l.tag == Tag::Columns, |d| d.text_size(theme::text_sm()).font_weight(FontWeight::MEDIUM).text_color(theme::fg_dim()).border_b_1().border_color(theme::border()))
        .child(div().flex_none().w(px(TAG_W)).px(px(12.)).text_size(theme::text_sm()).text_color(color).child(tag))
        .children(l.cells.iter().zip(&l.hot).map(|(c, hot)| {
            div().flex_none().w(px(CELL_W)).h_full().flex().items_center().px(px(6.)).overflow_hidden().text_ellipsis().whitespace_nowrap().when(*hot, |d| d.bg(theme::soft(theme::warning())).font_weight(FontWeight::MEDIUM)).child(c.clone())
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::compare::Changed;

    #[test]
    fn a_result_is_listed_in_rows_of_one_height() {
        let s = |v: &str| Some(v.to_string());
        let d = RowDiff {
            columns: vec!["id".into(), "name".into()],
            only_left: vec![vec![s("1"), s("a")]],
            only_right: (0..400).map(|i| vec![s(&i.to_string()), None]).collect(),
            changed: vec![Changed { left: vec![s("2"), s("x")], right: vec![s("2"), s("y")], cols: vec![1] }],
            ..Default::default()
        };
        let l = lines_of(&d);
        let tags: Vec<Tag> = l.iter().map(|x| x.tag).collect();
        assert_eq!(tags[..3], [Tag::Columns, Tag::Section, Tag::OnlyLeft]);
        assert_eq!(l.iter().filter(|x| x.tag == Tag::OnlyRight).count(), SHOWN, "a long list is cut");
        assert!(l.iter().any(|x| x.tag == Tag::Section && x.cells[0].contains("100 more not shown")));
        let (left, right) = (l.iter().find(|x| x.tag == Tag::Left).unwrap(), l.iter().find(|x| x.tag == Tag::Right).unwrap());
        assert_eq!((left.hot.clone(), right.cells[1].clone()), (vec![false, true], "y".to_string()));
        assert_eq!(l.iter().find(|x| x.tag == Tag::OnlyRight).unwrap().cells[1], "NULL");
    }
}
