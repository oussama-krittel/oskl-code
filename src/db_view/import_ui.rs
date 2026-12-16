//! Import CSV or JSON into a table: pick a file, see its first rows mapped to the table's columns
//! (by name; each file column's target can be changed or skipped), then the rows are added as new
//! rows, to be looked over, previewed as SQL and saved like any other change (one transaction).

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;
use crate::db::import::{self, Source};
use std::sync::{LazyLock, Mutex};

/// Tables the Databases panel asked to import into: the tab showing one takes it when drawn.
static ASKED: LazyLock<Mutex<Vec<Open>>> = LazyLock::new(Default::default);

/// The panel's "Import CSV or JSON…": the tab for this table starts it.
pub fn ask(open: &Open) {
    ASKED.lock().unwrap().push(open.clone());
}

/// A file read and how it maps to the table.
pub(super) struct Import {
    file: String,
    source: Source,
    /// For each of the file's columns, the table column it goes to (None: skipped).
    map: Vec<Option<usize>>,
}

/// Rows of the file shown mapped.
const PREVIEW_ROWS: usize = 5;

impl DbView {
    /// Whether the panel asked this tab to start an import (looked at while it's drawn).
    pub(super) fn take_import_request(&mut self, cx: &mut Context<Self>) {
        let mut asked = ASKED.lock().unwrap();
        if let Some(i) = asked.iter().position(|o| *o == self.open) {
            asked.remove(i);
            drop(asked);
            self.start_import(cx);
        }
    }

    /// Why rows can't be imported here (None: they can).
    fn import_block(&self) -> Option<String> {
        let Body::Data(d) = &self.body else { return Some("Open a table first".into()) };
        if !d.conn.kind.is_sql() || !d.has_data || d.compass.is_some() {
            return Some("Import works on SQL tables".into());
        }
        if d.conn.read_only {
            return Some("This connection is read-only".into());
        }
        match (&d.structure, &d.grid) {
            (Some(Ok(s)), _) if s.view => Some("A view can't take rows".into()),
            (Some(Ok(_)), Some(g)) if !g.grid.columns.is_empty() => None,
            (Some(Err(e)), _) => Some(e.clone()),
            _ => Some("The table is still being read: try again in a moment".into()),
        }
    }

    /// "Import…": asks for a file, reads it in the background, shows how it maps.
    pub(super) fn start_import(&mut self, cx: &mut Context<Self>) {
        if let Some(why) = self.import_block() {
            return cx.emit(Request::Error(why));
        }
        let ask = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Import".into()) });
        cx.spawn(async move |this, cx| {
            let Some(path) = ask.await.ok().and_then(|r| r.ok()).flatten().and_then(|p| p.into_iter().next()) else { return };
            let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let read = cx.background_executor().spawn(async move { import::read(&path) }).await;
            this.update(cx, |v, cx| {
                let Body::Data(d) = &mut v.body else { return };
                match read {
                    Ok(source) => {
                        let table: Vec<String> = d.grid.as_ref().map(|g| g.grid.columns.clone()).unwrap_or_default();
                        let map = import::match_columns(&source.columns, &table);
                        d.inner = Inner::DataView;
                        d.import = Some(Import { file, source, map });
                    }
                    Err(e) => cx.emit(Request::Error(format!("Import failed: {e}"))),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The menu of table columns a file column can go to (or be skipped).
    fn open_target_menu(&mut self, file_col: usize, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let Body::Data(d) = &self.body else { return };
        let columns = d.grid.as_ref().map(|g| g.grid.columns.clone()).unwrap_or_default();
        let mut items = vec![ui::pop_item::<DbView>("Skip this column", "", move |v, _, cx| v.set_target(file_col, None, cx)), None];
        items.extend(columns.into_iter().enumerate().map(|(i, c)| ui::pop_item::<DbView>(c, "", move |v, _, cx| v.set_target(file_col, Some(i), cx))));
        self.menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }

    /// A table column is filled from one file column only: the one that had it lets go.
    fn set_target(&mut self, file_col: usize, to: Option<usize>, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body
            && let Some(imp) = &mut d.import
        {
            if let Some(t) = to {
                imp.map.iter_mut().filter(|m| **m == Some(t)).for_each(|m| *m = None);
            }
            imp.map[file_col] = to;
        }
        cx.notify();
    }

    pub(super) fn cancel_import(&mut self, cx: &mut Context<Self>) {
        if let Body::Data(d) = &mut self.body {
            d.import = None;
        }
        cx.notify();
    }

    /// The rows of the file become new rows of the table, in the changes waiting to be saved.
    fn apply_import(&mut self, cx: &mut Context<Self>) {
        let Body::Data(d) = &mut self.body else { return };
        let (Some(imp), Some(g)) = (d.import.take(), d.grid.as_mut()) else { return };
        let width = g.grid.columns.len();
        let mut cols: Vec<usize> = imp.map.iter().flatten().copied().collect();
        cols.sort_unstable();
        let rows = &mut Arc::make_mut(&mut g.grid).rows;
        let first = rows.len();
        for r in &imp.source.rows {
            let mut row = vec![None; width];
            for (from, to) in imp.map.iter().enumerate() {
                if let Some(to) = to {
                    row[*to] = r.get(from).cloned().flatten();
                }
            }
            rows.push(row);
        }
        let n = imp.source.rows.len();
        g.list.splice(first..first, n);
        g.list.scroll_to_reveal_item(first);
        d.pending.add_imported(n, cols);
        cx.emit(Request::Message(format!("{n} row{} added from {}: look them over, then Save", if n == 1 { "" } else { "s" }, imp.file)));
        cx.notify();
    }

    /// The import's page in place of the rows: the mapping, a preview, Cancel and Add.
    pub(super) fn render_import(&self, d: &Data, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let imp = d.import.as_ref()?;
        let table = d.grid.as_ref().map(|g| g.grid.columns.clone()).unwrap_or_default();
        let used = imp.map.iter().flatten().count();
        let n = imp.source.rows.len();
        let sample = |c: usize| imp.source.rows.iter().take(3).filter_map(|r| r.get(c).cloned().flatten()).map(|v| sql_ui::drawn(&v.replace(['\n', '\r'], " "), 24)).collect::<Vec<_>>().join(", ");
        let mapping = imp.source.columns.iter().enumerate().map(|(i, name)| {
            let to = imp.map[i].and_then(|t| table.get(t).cloned());
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(30.))
                .child(div().w(px(180.)).flex_none().overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::MEDIUM).text_color(if to.is_some() { theme::fg() } else { theme::fg_muted() }).child(if name.is_empty() { format!("(column {})", i + 1) } else { name.clone() }))
                .child(ui::small_icon("arrow-right", theme::fg_dim()))
                .child(
                    ui::button(("db-import-target", i), "", None, ui::Btn::Secondary)
                        .debug_selector(move || format!("db-import-target-{i}"))
                        .h(theme::row_h())
                        .px(px(8.))
                        .w(px(190.))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, ev: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            v.open_target_menu(i, ev.position, cx);
                        }))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(if to.is_some() { theme::fg() } else { theme::fg_muted() }).child(to.clone().unwrap_or_else(|| "Skip".into())))
                        .child(ui::small_icon("chevron-down", theme::fg_dim()).size(px(12.))),
                )
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(sample(i)))
        });
        // The first rows as they will be in the table: its columns, the file's values where mapped.
        let mapped_of = |t: usize| imp.map.iter().position(|m| *m == Some(t));
        let preview = div()
            .flex()
            .flex_col()
            .text_size(theme::text_sm())
            .child(div().flex().children(table.iter().enumerate().map(|(t, c)| div().w(px(130.)).flex_none().px(px(6.)).py(px(3.)).overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::MEDIUM).text_color(if mapped_of(t).is_some() { theme::fg() } else { theme::fg_muted() }).child(c.clone()))))
            .children(imp.source.rows.iter().take(PREVIEW_ROWS).map(|r| {
                div().flex().border_t_1().border_color(theme::border()).children((0..table.len()).map(|t| {
                    let text = match mapped_of(t) {
                        Some(f) => r.get(f).cloned().flatten().map(|v| sql_ui::drawn(&v.replace(['\n', '\r'], " "), 40)),
                        None => None,
                    };
                    let (text, color) = match (mapped_of(t), text) {
                        (Some(_), Some(v)) => (v, theme::fg()),
                        (Some(_), None) => ("null".into(), theme::fg_muted()),
                        (None, _) => ("default".into(), theme::fg_muted()),
                    };
                    div().w(px(130.)).flex_none().px(px(6.)).py(px(3.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(color).child(text)
                }))
            }));
        Some(
            div()
                .id("db-import")
                .debug_selector(|| "db-import".into())
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .p(px(16.))
                .gap(px(12.))
                .child(div().text_size(theme::text_lg()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(format!("Import {} into {}", imp.file, d.path.last().cloned().unwrap_or_default())))
                .child(div().text_color(theme::fg_muted()).child(format!("{} row{} found{}. Each column goes to the table column of the same name; change or skip any. Empty CSV cells and JSON nulls become NULL.", group_digits(n as u64), if n == 1 { "" } else { "s" }, if imp.source.cut { format!(" (the first {} only)", group_digits(import::MAX_ROWS as u64)) } else { String::new() })))
                .child(div().flex().flex_col().children(mapping))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("First rows as they will be added"))
                .child(div().id("db-import-preview").overflow_x_scrollbar().rounded(theme::r_md()).border_1().border_color(theme::border()).child(preview))
                .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("The rows are added to the table as new rows, not saved yet: Preview SQL shows what will run. Save inserts them in one transaction, 500 to a statement; if one fails, none is added."))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(button("db-import-add", &format!("Add {} row{}", group_digits(n as u64), if n == 1 { "" } else { "s" }), Some("plus"), true).when(used == 0 || n == 0, |b| b.opacity(0.5)).when(used > 0 && n > 0, |b| b.on_click(cx.listener(|v, _, _, cx| v.apply_import(cx)))))
                        .child(button("db-import-cancel", "Cancel", None, false).on_click(cx.listener(|v, _, _, cx| v.cancel_import(cx))))
                        .when(used == 0, |el| el.child(div().flex().items_center().text_color(theme::warning()).child("No column matches the table's: choose where each goes."))),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::sql::{self, Change};

    #[test]
    fn imported_rows_count_as_new_changes() {
        let mut p = Pending::of(3);
        p.add_imported(4, vec![1, 2]);
        assert_eq!(p.is_imported_for_test(), 1);
        assert!(p.is_new(3) && p.is_new(6) && !p.is_new(2));
        assert!(p.changed(3, 1) && p.changed(6, 2) && !p.changed(3, 0) && !p.changed(2, 1), "the mapped columns are set, even to NULL");
        assert_eq!(p.count(), 4);
        p.delete_for_test(4);
        assert_eq!(p.count(), 3, "a new row marked for deletion is no change");
        // The inserts, in the order of the rows, with the mapped columns only.
        let grid = Grid { columns: vec!["id".into(), "a".into(), "b".into()], rows: (0..7).map(|i| vec![None, Some(i.to_string()), None]).collect(), ..Default::default() };
        let changes = p.changes(&grid, &["id".into()]);
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[0], Change::Insert { values: vec![("a".into(), Some("3".into())), ("b".into(), None)] });
        assert_eq!(p.changes_upto(&grid, &["id".into()], 1).len(), 1);
        let sent = sql::batched(Kind::Sqlite, "\"t\"", &changes);
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0].1, sent[0].0.starts_with("INSERT INTO \"t\" (\"a\", \"b\") VALUES ('3', NULL),")), (3, true));
    }
}
