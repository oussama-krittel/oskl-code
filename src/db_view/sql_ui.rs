//! SQL tables: the WHERE box and filters, row edits kept as pending changes until saved, the
//! structure tab, a cell's right-click menu, and Export (CSV or JSON).

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;
use crate::db::export::{self, Format};
use crate::db::sql::{self, Change, Op, Structure};
use std::sync::{LazyLock, Mutex};

/// Filters to open tables with (a foreign key's target), taken by the tab that opens.
static OPEN_WITH: LazyLock<Mutex<Vec<(Open, String)>>> = LazyLock::new(Default::default);

pub(super) fn take_filter(open: &Open) -> Option<String> {
    let mut all = OPEN_WITH.lock().unwrap();
    all.iter().position(|(o, _)| o == open).map(|i| all.remove(i).1)
}

/// A new tab is wanted for this (it opens filtered), not the one that shows the table.
pub(super) fn has_filter(open: &Open) -> bool {
    OPEN_WITH.lock().unwrap().iter().any(|(o, _)| o == open)
}

pub(super) struct CellEdit {
    row: usize,
    col: usize,
    editor: Entity<Editor>,
    _sub: Subscription,
}

/// Row changes not saved yet. The grid holds the new values; this holds what they replace.
#[derive(Default)]
pub(super) struct Pending {
    /// Cells changed: (row, column) → the value read from the database (a new row has none).
    edited: HashMap<(usize, usize), Option<String>>,
    /// Rows marked to be deleted.
    deleted: HashSet<usize>,
    /// The rows read from the database; the `added` after them are new.
    base: usize,
    added: usize,
    /// New rows filled from a file: their rows, and the columns set (even to NULL) in each.
    imported: Vec<(std::ops::Range<usize>, Vec<usize>)>,
}

impl Pending {
    /// Nothing changed, over the rows just read.
    pub(super) fn of(rows: usize) -> Pending {
        Pending { base: rows, ..Default::default() }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.edited.is_empty() && self.deleted.is_empty() && self.added == 0
    }

    #[cfg(test)]
    pub(super) fn is_imported_for_test(&self) -> usize {
        self.imported.len()
    }

    #[cfg(test)]
    pub(super) fn edit_for_test(&mut self, at: (usize, usize), original: Option<String>) {
        self.edited.insert(at, original);
    }

    #[cfg(test)]
    pub(super) fn delete_for_test(&mut self, row: usize) {
        self.deleted.insert(row);
    }

    #[cfg(test)]
    pub(super) fn add_for_test(&mut self, row: usize, col: usize) {
        self.added += 1;
        self.edited.insert((row, col), None);
    }

    pub(super) fn is_new(&self, row: usize) -> bool {
        row >= self.base
    }

    pub(super) fn changed(&self, row: usize, col: usize) -> bool {
        self.edited.contains_key(&(row, col)) || self.imported.iter().any(|(rows, cols)| rows.contains(&row) && cols.contains(&col))
    }

    /// `rows` new rows were added after the ones shown, with these columns filled.
    pub(super) fn add_imported(&mut self, rows: usize, cols: Vec<usize>) {
        let start = self.base + self.added;
        self.imported.push((start..start + rows, cols));
        self.added += rows;
    }

    /// How many rows will be changed: updated, deleted and inserted.
    pub(super) fn count(&self) -> usize {
        let rows: HashSet<usize> = self.edited.keys().map(|k| k.0).filter(|r| !self.is_new(*r) && !self.deleted.contains(r)).collect();
        let (old_deleted, new_deleted) = (self.deleted.iter().filter(|r| !self.is_new(**r)).count(), self.deleted.iter().filter(|r| self.is_new(**r)).count());
        rows.len() + old_deleted + self.added.saturating_sub(new_deleted)
    }

    pub(super) fn deleted(&self, row: usize) -> bool {
        self.deleted.contains(&row)
    }

    /// The changes to save, by row; `keys` are the primary key's columns.
    #[cfg(test)]
    pub(super) fn changes(&self, grid: &Grid, keys: &[String]) -> Vec<Change> {
        self.changes_upto(grid, keys, usize::MAX)
    }

    /// The first `limit` of them (the preview of a big import shows a few).
    pub(super) fn changes_upto(&self, grid: &Grid, keys: &[String], limit: usize) -> Vec<Change> {
        let mut out = Vec::new();
        for (r, row) in grid.rows.iter().enumerate() {
            if out.len() >= limit {
                break;
            }
            let at = |c: usize| self.edited.get(&(r, c)).cloned().unwrap_or_else(|| row[c].clone());
            if self.is_new(r) {
                if !self.deleted(r) {
                    out.push(Change::Insert { values: (0..row.len()).filter(|c| self.changed(r, *c)).map(|c| (grid.columns[c].clone(), row[c].clone())).collect() });
                }
                continue;
            }
            let key = || keys.iter().filter_map(|k| grid.columns.iter().position(|c| c == k)).map(|c| (grid.columns[c].clone(), at(c))).collect::<Vec<_>>();
            if self.deleted(r) {
                out.push(Change::Delete { key: key() });
                continue;
            }
            let set: Vec<_> = (0..row.len()).filter(|c| self.changed(r, *c)).map(|c| (grid.columns[c].clone(), row[c].clone())).collect();
            if !set.is_empty() {
                out.push(Change::Update { key: key(), set });
            }
        }
        out
    }
}

/// The changes the SQL preview writes out.
const PREVIEW_CHANGES: usize = 40;

/// The statements for `changes` (the first of `total`) as they will be sent, one per line group.
fn preview_sql(kind: Kind, table: &str, changes: &[Change], total: usize) -> String {
    let mut text = sql::batched(kind, table, changes).into_iter().map(|(s, _)| s + ";").collect::<Vec<_>>().join("\n");
    if total > changes.len() {
        text.push_str(&format!("\n-- … and {} more changes", total - changes.len()));
    }
    text
}

/// `text` as drawn: cut at `max` characters (the value itself is kept whole).
pub(super) fn drawn(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

impl DbView {
    /// Why the table's cells can't be edited (None: they can).
    pub(super) fn edit_block(&self) -> Option<String> {
        let Body::Data(d) = &self.body else { return Some(String::new()) };
        if !d.conn.kind.is_sql() || !d.has_data || d.compass.is_some() {
            return Some(String::new());
        }
        if d.conn.read_only {
            return Some("Read-only connection".into());
        }
        // What's typed meanwhile would be dropped with the changes just saved.
        if d.saving {
            return Some("Saving…".into());
        }
        match &d.structure {
            None => Some(String::new()),
            Some(Err(e)) => Some(e.clone()),
            Some(Ok(s)) if s.view => Some("A view can't be edited".into()),
            Some(Ok(s)) if s.keys.is_empty() => Some("Read-only: this table has no primary key".into()),
            Some(Ok(_)) => None,
        }
    }

    /// How a cell of the data view stands: (changed, in a new row, in a row to delete).
    pub(super) fn pending_cell(&self, which: Option<usize>, r: usize, c: usize) -> (bool, bool, bool) {
        match (&self.body, which) {
            (Body::Data(d), None) if !d.pending.is_empty() => (d.pending.changed(r, c), d.pending.is_new(r), d.pending.deleted(r)),
            _ => (false, false, false),
        }
    }

    /// The box being typed into in this row: its column and editor.
    pub(super) fn cell_editor_at(&self, which: Option<usize>, r: usize) -> Option<(usize, Entity<Editor>)> {
        match (&self.body, which) {
            (Body::Data(d), None) => d.cell_edit.as_ref().filter(|e| e.row == r).map(|e| (e.col, e.editor.clone())),
            _ => None,
        }
    }

    /// Reads the table's structure (once; Refresh reads it again).
    pub(super) fn load_structure(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        if !d.has_data || !d.conn.kind.is_sql() || d.structure.is_some() {
            return;
        }
        d.structure = Some(Err("Reading…".into()));
        let work = engine::run(engine::structure(d.conn.clone(), d.path.clone()));
        cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Body::Data(d) = &mut v.body {
                    d.structure = Some(r.map(Arc::new));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------ filters

    /// The WHERE box was submitted: the table is read again with it.
    pub(super) fn apply_where(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        let text = d.where_box.read(cx).text();
        if text.trim() == d.spec.filter.trim() {
            return;
        }
        d.spec.filter = text;
        d.spec.offset = 0;
        self.load(cx);
    }

    pub(super) fn clear_where(&mut self, cx: &mut Context<Self>) {
        if let Body::Data(d) = &self.body {
            d.where_box.update(cx, |e, cx| e.set_text("", cx));
        }
        self.apply_where(cx);
    }

    /// `column op value` is added to the WHERE box (with AND) and applied.
    fn add_filter(&mut self, column: &str, op: Op, value: &Option<String>, cx: &mut Context<Self>) {
        let Body::Data(d) = &self.body else { return };
        let text = sql::add_condition(&d.where_box.read(cx).text(), &sql::condition(d.conn.kind, column, op, value));
        d.where_box.update(cx, |e, cx| e.set_text(&text, cx));
        self.apply_where(cx);
    }

    /// Opens a table in a tab of its own, filtered.
    pub(super) fn open_with_filter(&mut self, path: Vec<String>, filter: String, cx: &mut Context<Self>) {
        let Body::Data(d) = &self.body else { return };
        let open = Open::Data { conn: d.conn.id.clone(), path };
        OPEN_WITH.lock().unwrap().push((open.clone(), filter));
        cx.emit(Request::Db(DbRequest::Open(open)));
    }

    /// ⌘-click (`range` false) picks a row or lets it go; ⇧-click (`range`) picks the rows from the last one clicked.
    pub(super) fn pick_rows(&mut self, which: Option<usize>, r: usize, range: bool, cx: &mut Context<Self>) {
        let Some(gv) = self.grid_of_mut(which) else { return };
        if range {
            let from = gv.anchor.unwrap_or(r);
            gv.rows = (from.min(r)..=from.max(r)).collect();
        } else {
            if !gv.rows.remove(&r) {
                gv.rows.insert(r);
            }
            gv.anchor = Some(r);
        }
        gv.sel = None;
        self.sel.reset();
        cx.notify();
    }

    /// A right-click on a cell: filter by it, follow a foreign key, edit, copy it or the rows picked.
    pub(super) fn open_cell_menu(&mut self, which: Option<usize>, r: usize, c: usize, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        let Some(gv) = (match which {
            None => d.grid.as_mut(),
            Some(i) => d.results.get_mut(i),
        }) else {
            return;
        };
        let (Some(col), Some(value)) = (gv.grid.columns.get(c).cloned(), gv.grid.rows.get(r).and_then(|row| row.get(c)).cloned()) else { return };
        gv.sel = Some((r, c));
        // A right-click outside the rows picked picks that row alone.
        if !gv.rows.contains(&r) {
            gv.rows = BTreeSet::from([r]);
            gv.anchor = Some(r);
        }
        let n = gv.rows.len();
        let kind = d.conn.kind;
        let mut items: Vec<Option<ui::PopItem<DbView>>> = Vec::new();
        if kind.is_sql() && d.has_data && d.compass.is_none() && which.is_none() {
            let shown = value.as_deref().map_or("null".to_string(), |v| drawn(&v.replace(['\n', '\r'], " "), 24));
            if value.is_some() {
                for op in [Op::Eq, Op::Ne, Op::Gt, Op::Lt, Op::Contains] {
                    let (col, value) = (col.clone(), value.clone());
                    items.push(ui::pop_item::<DbView>(format!("Filter: {} {shown}", op.label()), "", move |v, _, cx| v.add_filter(&col, op, &value, cx)));
                }
            }
            for op in [Op::IsNull, Op::NotNull] {
                let col = col.clone();
                items.push(ui::pop_item::<DbView>(format!("Filter: {}", op.label()), "", move |v, _, cx| v.add_filter(&col, op, &None, cx)));
            }
            items.push(None);
            if let Some(Ok(st)) = &d.structure {
                for fk in st.fks.iter().filter(|f| f.columns.contains(&col)) {
                    // Each of its columns must have a value in this row.
                    let vals: Option<Vec<(String, String)>> = fk.columns.iter().zip(&fk.ref_columns).map(|(own, theirs)| Some((theirs.clone(), gv.grid.rows[r].get(gv.grid.columns.iter().position(|x| x == own)?)?.clone()?))).collect();
                    let Some(vals) = vals else { continue };
                    let filter = vals.iter().map(|(c, v)| sql::condition(kind, c, Op::Eq, &Some(v.clone()))).collect::<Vec<_>>().join(" AND ");
                    let what = vals.iter().map(|(c, v)| format!("{c} = {}", drawn(v, 24))).collect::<Vec<_>>().join(" and ");
                    let (path, label) = (fk.table.clone(), fk.table.last().cloned().unwrap_or_default());
                    items.push(ui::pop_item::<DbView>(format!("Open {label} where {what}"), "", move |v, _, cx| v.open_with_filter(path.clone(), filter.clone(), cx)));
                }
            }
        }
        let (copy, edit) = (value.clone().unwrap_or_default(), which.is_none() && self.edit_block().is_none());
        let deleted = matches!(&self.body, Body::Data(d) if d.pending.deleted(r));
        if edit {
            items.push(None);
            items.push(ui::pop_item::<DbView>("Edit cell", "", move |v, w, cx| v.start_cell_edit(r, c, w, cx)));
            items.push(ui::pop_item::<DbView>("Set NULL", "", move |v, _, cx| v.set_cell(r, c, None, cx)));
            items.push(ui::pop_item::<DbView>(if deleted { "Keep row" } else { "Delete row" }, "", move |v, _, cx| v.toggle_delete(r, cx)));
        }
        items.push(None);
        items.push(ui::pop_item::<DbView>("Copy value", "", move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))));
        items.push(None);
        let rows = if n == 1 { "row".to_string() } else { format!("{n} rows") };
        for how in db::copy::CopyAs::ALL {
            items.push(ui::pop_item::<DbView>(format!("Copy {rows} as {}", how.label()), if how == db::copy::CopyAs::Tsv { "⌘C" } else { "" }, move |v, _, cx| v.copy_rows_as(which, how, cx)));
        }
        // A separator first or twice in a row is dropped.
        let mut tidy: Vec<Option<ui::PopItem<DbView>>> = Vec::new();
        for it in items {
            if it.is_none() && tidy.last().is_none_or(|l| l.is_none()) {
                continue;
            }
            tidy.push(it);
        }
        self.menu = Some(ui::PopMenu::new(at, tidy));
        cx.notify();
    }

    // ------------------------------------------------------------ edits

    /// A double-click: the first click opened (or closed) the row; it's put back, the cell typed into.
    pub(super) fn edit_by_double_click(&mut self, which: Option<usize>, r: usize, c: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = self.open_before.take()
            && let Some(gv) = self.grid_of_mut(which)
            && gv.open != before
        {
            for row in [gv.open, before].into_iter().flatten() {
                gv.list.splice(row..row + 1, 1);
            }
            gv.open = before;
        }
        self.start_cell_edit(r, c, window, cx);
    }

    pub(super) fn start_cell_edit(&mut self, r: usize, c: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit_block().is_some() {
            return;
        }
        self.finish_cell_edit(true, cx);
        let Body::Data(d) = &mut self.body else { return };
        let Some(value) = d.grid.as_ref().and_then(|g| g.grid.rows.get(r)?.get(c).cloned()) else { return };
        let editor = input("", value.as_deref().unwrap_or(""), cx);
        let sub = cx.subscribe_in(&editor, window, |v: &mut DbView, _, ev: &EditorEvent, _, cx| {
            if matches!(ev, EditorEvent::Submit) {
                v.finish_cell_edit(true, cx);
            }
        });
        window.focus(&editor.read(cx).focus_target(cx), cx);
        d.cell_edit = Some(CellEdit { row: r, col: c, editor, _sub: sub });
        cx.notify();
    }

    /// Enter keeps what was typed in the cell; Esc drops it.
    pub(super) fn finish_cell_edit(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        let Some(e) = d.cell_edit.take() else { return };
        if keep {
            let text = e.editor.read(cx).text();
            self.set_cell(e.row, e.col, Some(text), cx);
        }
        cx.notify();
    }

    fn set_cell(&mut self, r: usize, c: usize, v: Option<String>, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        let Some(g) = &mut d.grid else { return };
        let Some(cell) = Arc::make_mut(&mut g.grid).rows.get_mut(r).and_then(|row| row.get_mut(c)) else { return };
        let old = std::mem::replace(cell, v.clone());
        if d.pending.is_new(r) {
            d.pending.edited.insert((r, c), None);
        } else {
            let original = d.pending.edited.get(&(r, c)).cloned().unwrap_or(old);
            if original == v {
                d.pending.edited.remove(&(r, c));
            } else {
                d.pending.edited.insert((r, c), original);
            }
        }
        cx.notify();
    }

    /// A new row at the end; cells left alone take the table's defaults.
    pub(super) fn add_row(&mut self, cx: &mut Context<Self>) {
        if self.edit_block().is_some() {
            return;
        }
        let Body::Data(d) = &mut self.body else { return };
        d.inner = Inner::DataView;
        let Some(g) = &mut d.grid else { return };
        let width = g.grid.columns.len();
        let g_rows = &mut Arc::make_mut(&mut g.grid).rows;
        let n = g_rows.len();
        g_rows.push(vec![None; width]);
        g.list.splice(n..n, 1);
        g.list.scroll_to_reveal_item(n);
        d.pending.added += 1;
        cx.notify();
    }

    fn toggle_delete(&mut self, r: usize, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        if !d.pending.deleted.remove(&r) {
            d.pending.deleted.insert(r);
        }
        cx.notify();
    }

    pub(super) fn discard_changes(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        d.pending = Pending::default();
        d.cell_edit = None;
        self.load_now(cx);
    }

    /// The pending changes, the first `limit` of them (None: nothing to save, or no key to tell rows apart).
    fn pending_changes(&self, limit: usize) -> Option<(Vec<Change>, String)> {
        let Body::Data(d) = &self.body else { return None };
        let (Some(g), Some(Ok(st))) = (&d.grid, &d.structure) else { return None };
        let table = sql::table_ref(d.conn.kind, &d.path)?;
        Some((d.pending.changes_upto(&g.grid, &st.keys, limit), table))
    }

    /// Row changes not saved yet (or being typed).
    pub fn has_changes(&self) -> bool {
        matches!(&self.body, Body::Data(d) if !d.pending.is_empty() || d.cell_edit.is_some() || !d.design.edits.is_empty()) || matches!(&self.body, Body::NewTable(n) if !n.design.edits.is_empty())
    }

    /// Save: rows to delete are asked about first.
    pub(super) fn save_changes(&mut self, cx: &mut Context<Self>) {
        self.finish_cell_edit(true, cx);
        let Some((changes, _)) = self.pending_changes(usize::MAX) else { return };
        let Body::Data(d) = &self.body else { return };
        if d.saving || changes.is_empty() {
            return;
        }
        let deletes = changes.iter().filter(|c| matches!(c, Change::Delete { .. })).count();
        if deletes == 0 {
            return self.save_now(cx);
        }
        let weak = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: format!("Delete {deletes} row{}?", if deletes == 1 { "" } else { "s" }),
            detail: format!("From {} on {}. This can't be undone here.", d.path.last().cloned().unwrap_or_default(), d.conn.title()),
            buttons: vec!["Delete and save".into()],
            danger: true,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
                if let Some(v) = weak.upgrade() {
                    v.update(cx, |v, cx| v.save_now(cx));
                }
            }),
        }));
    }

    fn save_now(&mut self, cx: &mut Context<Self>) {
        let Some((changes, table)) = self.pending_changes(usize::MAX) else { return };
        let Body::Data(d) = &mut self.body else { return };
        // New rows following each other go in as one INSERT of up to 500 rows each.
        let statements = sql::batched(d.conn.kind, &table, &changes);
        d.saving = true;
        d.save_error = None;
        let n = changes.len();
        let work = engine::run(engine::save(d.conn.clone(), d.path.clone(), statements));
        // Detached: it ends the transaction even if the tab was closed meanwhile.
        cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                let Body::Data(d) = &mut v.body else { return };
                d.saving = false;
                match r {
                    Ok(()) => {
                        d.pending = Pending::default();
                        cx.emit(Request::Message(format!("Saved {n} change{}", if n == 1 { "" } else { "s" })));
                        v.load_now(cx);
                    }
                    Err(e) => d.save_error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// "N changes · Preview SQL · Discard · Save", with the SQL under it when asked.
    pub(super) fn render_changes_bar(&self, d: &Data, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if d.pending.is_empty() {
            return None;
        }
        let n = d.pending.count();
        // The SQL as it will be sent (new rows in batches), for the first changes only: an import can be long.
        let sql_text = if d.show_sql { self.pending_changes(PREVIEW_CHANGES).map(|(c, table)| preview_sql(d.conn.kind, &table, &c, n)).unwrap_or_default() } else { String::new() };
        let compact = |b: gpui::Stateful<gpui::Div>| b.h(theme::row_h()).px(px(8.));
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .debug_selector(|| "db-changes".into())
                .mx(px(12.))
                .my(px(4.))
                .rounded(theme::r_md())
                .bg(theme::soft(theme::warning()))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(4.))
                        .child(div().text_color(theme::fg()).child(format!("{n} change{}", if n == 1 { "" } else { "s" })))
                        .child(compact(ui::button("db-preview-sql", if d.show_sql { "Hide SQL" } else { "Preview SQL" }, None, ui::Btn::Ghost).debug_selector(|| "db-preview-sql".into())).on_click(cx.listener(|v, _, _, cx| {
                            if let Body::Data(d) = &mut v.body {
                                d.show_sql = !d.show_sql;
                            }
                            cx.notify();
                        })))
                        .child(div().flex_1())
                        .child(compact(button("db-discard", "Discard", None, false)).when(!d.saving, |b| b.on_click(cx.listener(|v, _, _, cx| v.discard_changes(cx)))))
                        .child(compact(button("db-save-changes", if d.saving { "Saving…" } else { "Save" }, Some("check"), true)).when(!d.saving, |b| b.on_click(cx.listener(|v, _, _, cx| v.save_changes(cx))))),
                )
                .when_some(d.save_error.clone(), |el, e| el.child(div().debug_selector(|| "db-save-error".into()).px(px(8.)).pb(px(6.)).text_size(theme::text_sm()).text_color(theme::danger()).child(e)))
                .when(d.show_sql, |el| el.child(div().id("db-sql-preview").max_h(px(160.)).overflow_y_scrollbar().px(px(8.)).pb(px(6.)).text_size(theme::text_sm()).font_family(theme::mono_font()).text_color(theme::fg()).child(sql_text))),
        )
    }

    /// The WHERE box with its clear button, and Add row.
    pub(super) fn where_controls(&self, d: &Data, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let text = d.where_box.read(cx).text();
        let can_edit = self.edit_block().is_none();
        let note = self.edit_block().filter(|n| !n.is_empty() && !d.conn.read_only);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_dim()).child("WHERE"))
            .child(ui::field(d.where_box.clone(), has_focus(&d.where_box, window, cx)).w(px(280.)).flex_shrink(1.).debug_selector(|| "db-where".into()))
            .when(!text.trim().is_empty() || !d.spec.filter.trim().is_empty(), |el| el.child(ui::icon_button("db-where-clear", "close").debug_selector(|| "db-where-clear".into()).tooltip(ui::tooltip("Clear the filter")).on_click(cx.listener(|v, _, _, cx| v.clear_where(cx)))))
            .when(can_edit, |el| el.child(ui::button("db-add-row", "Add row", Some("plus"), ui::Btn::Secondary).debug_selector(|| "db-add-row".into()).h(theme::row_h()).px(px(8.)).tooltip(ui::tooltip("Add a row (saved with Save)")).on_click(cx.listener(|v, _, _, cx| v.add_row(cx)))))
            .when_some(note, |el, n| el.child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(n)))
    }

    // ------------------------------------------------------------ structure

    /// A table's columns, keys and indexes.
    pub(super) fn render_structure(&self, d: &Data, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let st: Arc<Structure> = match &d.structure {
            Some(Ok(s)) => s.clone(),
            Some(Err(e)) => return div().p(px(12.)).text_color(theme::fg_muted()).child(e.clone()).into_any_element(),
            None => return div().p(px(12.)).text_color(theme::fg_muted()).child("Reading…").into_any_element(),
        };
        // A table of a connection that can be written to is edited here; a view or a read-only one is only shown.
        if !d.conn.read_only && !st.view {
            return self.render_design(window, cx);
        }
        let block = |title: &str, head: &[&str], rows: Vec<Vec<String>>| {
            let widths = [2., 2., 1., 2., 1.];
            let line = |cells: Vec<String>, dim: bool| div().flex().gap(px(8.)).h(px(24.)).items_center().px(px(8.)).when(dim, |d| d.text_color(theme::fg_dim()).text_size(theme::text_sm())).children(cells.into_iter().enumerate().map(|(i, c)| div().flex_basis(px(0.)).flex_grow(widths[i.min(4)]).min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(c)));
            div()
                .flex()
                .flex_col()
                .mb(px(12.))
                .child(div().px(px(8.)).py(px(4.)).font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
                .child(line(head.iter().map(|h| h.to_string()).collect(), true))
                .children(rows.into_iter().map(|r| line(r, false)))
        };
        let yes = |b: bool| if b { "yes" } else { "" }.to_string();
        let columns = block(
            "Columns",
            &["Name", "Type", "Null", "Default", "Key"],
            st.columns.iter().map(|c| vec![c.name.clone(), c.ty.clone(), yes(c.nullable), c.default.clone().unwrap_or_default(), yes(st.keys.contains(&c.name)).replace("yes", "primary")]).collect(),
        );
        let indexes = block("Indexes", &["Name", "Columns", "Unique"], st.indexes.iter().map(|i| vec![i.name.clone(), i.columns.join(", "), if i.primary { "primary key".into() } else { yes(i.unique) }]).collect());
        let fks = st.fks.iter().enumerate().map(|(i, f)| {
            let path = f.table.clone();
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(26.))
                .px(px(8.))
                .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(format!("{}: ({}) → {} ({})", f.name, f.columns.join(", "), f.table.last().cloned().unwrap_or_default(), f.ref_columns.join(", "))))
                .child(
                    ui::button(("db-fk-open", i), "Open", None, ui::Btn::Ghost)
                        .debug_selector(move || format!("db-fk-open-{i}"))
                        .h(theme::row_h())
                        .px(px(8.))
                        .on_click(cx.listener(move |v, _, _, cx| v.open_with_filter(path.clone(), String::new(), cx))),
                )
        });
        div()
            .id("db-structure")
            .debug_selector(|| "db-structure".into())
            .size_full()
            .overflow_y_scrollbar()
            .p(px(12.))
            .text_size(theme::text_md())
            .child(columns)
            .child(div().flex().flex_col().mb(px(12.)).child(div().px(px(8.)).py(px(4.)).font_weight(FontWeight::SEMIBOLD).child("Primary key")).child(div().px(px(8.)).text_color(theme::fg()).child(if st.keys.is_empty() { "None".to_string() } else { st.keys.join(", ") })))
            .child(div().flex().flex_col().mb(px(12.)).child(div().px(px(8.)).py(px(4.)).font_weight(FontWeight::SEMIBOLD).child("Foreign keys")).children(fks).when(st.fks.is_empty(), |el| el.child(div().px(px(8.)).text_color(theme::fg_muted()).child("None"))))
            .child(indexes)
            .into_any_element()
    }

    // ------------------------------------------------------------ export

    /// Export, with CSV and JSON under it. `result`: the query's result on show, else the table.
    pub(super) fn export_button(&self, d: &Data, result: bool, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex_none()
            .child(
                ui::button(if result { "db-export-result" } else { "db-export" }, if d.exporting { "Exporting…" } else { "Export" }, None, ui::Btn::Secondary)
                    .debug_selector(move || if result { "db-export-result" } else { "db-export" }.to_string())
                    .h(theme::row_h())
                    .px(px(8.))
                    .tooltip(ui::tooltip("Export the rows as CSV or JSON"))
                    .on_click(cx.listener(move |v, ev: &gpui::ClickEvent, _, cx| {
                        let item = |label: &'static str, sel: &'static str, format: Format| ui::pop_item(label, "", move |v: &mut Self, _, cx| v.export(format, result, cx)).map(|i| i.sel(sel));
                        v.menu = Some(ui::PopMenu::new(ev.position(), vec![item("CSV", "db-export-csv", Format::Csv), item("JSON", "db-export-json", Format::Json)]));
                        cx.notify();
                    })),
            )
    }

    /// Writes the table (with its filter, search and sort), page after page, or the result on show.
    fn export(&mut self, format: Format, result: bool, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        if d.exporting {
            return;
        }
        let name = format!("{}.{}", d.path.last().cloned().unwrap_or_else(|| "export".into()).replace(['/', ':'], "_"), format.ext());
        let dir = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default();
        let ask = cx.prompt_for_new_path(&dir, Some(&name));
        let shown = if result { d.results.get(d.result_ix).map(|g| g.grid.clone()) } else { None };
        let (conn, path, spec) = (d.conn.clone(), d.path.clone(), d.spec.clone());
        d.exporting = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let target = ask.await.ok().and_then(|r| r.ok()).flatten();
            let outcome = match target {
                None => Ok(None),
                Some(file) => engine::run(async move {
                    let out = std::io::BufWriter::new(std::fs::File::create(&file)?);
                    let (rows, stopped) = match shown {
                        Some(g) => {
                            let mut w = export::Writer::new(out, format, g.columns.clone())?;
                            w.page(&g)?;
                            let n = w.rows;
                            w.finish()?;
                            (n, g.more.then(|| format!("the result was cut at {} rows", db::MAX_ROWS)))
                        }
                        None => export_table(&conn, &path, &spec, format, out).await?,
                    };
                    Ok(Some((file, rows, stopped)))
                })
                .await,
            };
            this.update(cx, |v, cx| {
                if let Body::Data(d) = &mut v.body {
                    d.exporting = false;
                }
                match outcome {
                    Ok(Some((file, rows, stopped))) => cx.emit(Request::Message(format!("Exported {rows} rows to {}{}", file.display(), stopped.map(|s| format!(" — stopped: {s}")).unwrap_or_default()))),
                    Ok(None) => {}
                    Err(e) => cx.emit(Request::Error(format!("Export failed: {e}"))),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// Reads the table page after page into the file. MongoDB's documents have different fields: the
/// pages are read once for the union of them, then again to write. Past `MAX_EXPORT_ROWS` it stops, and says so.
async fn export_table(conn: &Conn, path: &[String], spec: &PageSpec, format: Format, out: std::io::BufWriter<std::fs::File>) -> anyhow::Result<(usize, Option<String>)> {
    const PAGE: usize = 1000;
    let read = |offset: usize| engine::page(conn.clone(), path.to_vec(), PageSpec { offset, limit: PAGE, ..spec.clone() });
    // No more pages after this one.
    let end = |p: &db::Page, offset: usize| p.grid.rows.len() < PAGE || p.total.is_some_and(|t| t as usize <= offset + PAGE) || conn.kind == Kind::RabbitMq;
    let mut columns: Vec<String> = Vec::new();
    if conn.kind == Kind::MongoDb {
        let mut offset = 0;
        loop {
            let p = read(offset).await?;
            export::union_columns(&mut columns, &p.grid);
            offset += PAGE;
            if end(&p, offset - PAGE) || offset >= export::MAX_EXPORT_ROWS {
                break;
            }
        }
    }
    let (mut offset, mut out, mut writer) = (0, Some(out), None);
    let mut capped = false;
    loop {
        let p = read(offset).await?;
        let w = match &mut writer {
            Some(w) => w,
            None => {
                let cols = if columns.is_empty() { p.grid.columns.clone() } else { columns.clone() };
                writer.insert(export::Writer::new(out.take().expect("written once"), format, cols)?)
            }
        };
        w.page(&p.grid)?;
        if end(&p, offset) {
            break;
        }
        offset += PAGE;
        if offset >= export::MAX_EXPORT_ROWS {
            capped = true;
            break;
        }
    }
    let w = writer.expect("a first page was read");
    let rows = w.rows;
    w.finish()?;
    Ok((rows, capped.then(|| format!("a table's export keeps {} rows at most", group_digits(export::MAX_EXPORT_ROWS as u64)))))
}
