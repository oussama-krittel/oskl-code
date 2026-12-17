//! Editing a table's structure (the Structure tab) and making a new table: columns, indexes and
//! foreign keys are changed as pending edits, like rows, with Preview SQL and Save. The DDL is
//! built in `db::ddl`.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;
use crate::db::ddl::{self, Edit};
use crate::db::sql::{Column, ForeignKey, Structure};

/// The edits waiting to be saved, and the small form being filled for the next one.
#[derive(Default)]
pub(super) struct Design {
    pub(super) edits: Vec<Edit>,
    form: Option<Form>,
    /// Why the form's edit wasn't taken.
    form_error: Option<String>,
    show_sql: bool,
    saving: bool,
    error: Option<String>,
}

/// A table being made: the schema it goes in, its name, and its columns as edits.
pub(super) struct NewTable {
    pub(super) conn: Conn,
    pub(super) schema: Vec<String>,
    name: Entity<Editor>,
    pub(super) design: Design,
}

impl NewTable {
    pub(super) fn new(conn: Conn, schema: Vec<String>, cx: &mut App) -> NewTable {
        NewTable { conn, schema, name: input("Table name", "", cx), design: Design::default() }
    }
}

/// Which column a form changes.
#[derive(Clone, PartialEq)]
enum Target {
    New,
    /// A column of the table.
    Existing(String),
    /// A column added by an edit not saved yet.
    Added(String),
}

enum Form {
    Column { target: Target, name: Entity<Editor>, ty: Entity<Editor>, default: Entity<Editor>, nullable: bool, primary: bool },
    Index { name: Entity<Editor>, columns: Vec<String>, unique: bool },
    Fk { name: Entity<Editor>, columns: Vec<String>, tables: Option<Result<Vec<Vec<String>>, String>>, table: Option<Vec<String>>, target: Option<Result<Arc<Structure>, String>>, ref_columns: Vec<String> },
}

/// How a column stands among the edits.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mark {
    Same,
    New,
    Changed,
    Dropped,
}

struct ColRow {
    column: Column,
    default: String,
    mark: Mark,
    key: bool,
}

fn same_column(kind: Kind, was: &Column, to: &Column) -> bool {
    let n = |s: &str| s.to_lowercase().split_whitespace().collect::<String>();
    was.name == to.name
        && n(&was.ty) == n(&to.ty)
        && was.nullable == to.nullable
        && ddl::default_sql(kind, was).map(|d| d.trim().to_string()).unwrap_or_default() == to.default.clone().map(|d| d.trim().to_string()).unwrap_or_default()
}

/// The columns as they will be, each with how it was changed: the table's own (changed or dropped), then new ones.
fn column_rows(kind: Kind, base: &Structure, edits: &[Edit]) -> Vec<ColRow> {
    let mut rows: Vec<ColRow> = base
        .columns
        .iter()
        .map(|c| {
            let altered = edits.iter().find_map(|e| match e {
                Edit::Alter { from, to } if *from == c.name => Some(to.clone()),
                _ => None,
            });
            let dropped = edits.iter().any(|e| matches!(e, Edit::DropColumn(n) if *n == c.name));
            let (column, default, mark) = match altered {
                Some(to) => {
                    let d = to.default.clone().unwrap_or_default();
                    (to, d, Mark::Changed)
                }
                None => (c.clone(), ddl::default_sql(kind, c).unwrap_or_default(), if dropped { Mark::Dropped } else { Mark::Same }),
            };
            ColRow { key: base.keys.contains(&c.name), column, default, mark }
        })
        .collect();
    for e in edits {
        if let Edit::AddColumn { column, primary } = e {
            rows.push(ColRow { default: column.default.clone().unwrap_or_default(), column: column.clone(), mark: Mark::New, key: *primary });
        }
    }
    rows
}

fn mark_color(m: Mark) -> Option<gpui::Hsla> {
    match m {
        Mark::Same => None,
        Mark::New => Some(theme::success()),
        Mark::Changed => Some(theme::warning()),
        Mark::Dropped => Some(theme::danger()),
    }
}

/// What the Structure tab and a new table need to know about where they are.
struct Ctx {
    conn: Conn,
    /// The table's path, or (a new table) its schema's.
    path: Vec<String>,
    new: bool,
    base: Arc<Structure>,
}

fn small(id: impl Into<gpui::ElementId>, text: &str) -> gpui::Stateful<gpui::Div> {
    ui::button(id, text.to_string(), None, ui::Btn::Ghost).h(theme::row_h()).px(px(6.)).text_size(theme::text_sm())
}

impl DbView {
    fn dz(&self) -> Option<&Design> {
        match &self.body {
            Body::Data(d) => Some(&d.design),
            Body::NewTable(n) => Some(&n.design),
            _ => None,
        }
    }

    fn dz_mut(&mut self) -> Option<&mut Design> {
        match &mut self.body {
            Body::Data(d) => Some(&mut d.design),
            Body::NewTable(n) => Some(&mut n.design),
            _ => None,
        }
    }

    fn dz_ctx(&self) -> Option<Ctx> {
        match &self.body {
            Body::Data(d) => match &d.structure {
                Some(Ok(s)) => Some(Ctx { conn: d.conn.clone(), path: d.path.clone(), new: false, base: s.clone() }),
                _ => None,
            },
            Body::NewTable(n) => Some(Ctx { conn: n.conn.clone(), path: n.schema.clone(), new: true, base: Arc::new(Structure::default()) }),
            _ => None,
        }
    }

    /// The statements the edits come to (a new table: its CREATE TABLE).
    fn dz_plan(&self, cx: &App) -> Option<ddl::Plan> {
        let (ctx, dz) = (self.dz_ctx()?, self.dz()?);
        Some(if ctx.new {
            let Body::NewTable(n) = &self.body else { return None };
            ddl::create_table(ctx.conn.kind, &ctx.path, n.name.read(cx).text().trim(), &ddl::apply(&ctx.base, &dz.edits))
        } else {
            ddl::plan(ctx.conn.kind, &ctx.path, &ctx.base, &dz.edits)
        })
    }

    fn dz_edit(&mut self, f: impl FnOnce(&mut Vec<Edit>), cx: &mut Context<Self>) {
        if let Some(d) = self.dz_mut() {
            f(&mut d.edits);
            d.error = None;
        }
        cx.notify();
    }

    /// Drop, or take back the drop of, a column, index or foreign key.
    fn dz_toggle_drop(&mut self, what: Edit, cx: &mut Context<Self>) {
        self.dz_edit(
            |edits| {
                if let Some(i) = edits.iter().position(|e| *e == what) {
                    edits.remove(i);
                } else {
                    if let Edit::DropColumn(c) = &what {
                        edits.retain(|e| !matches!(e, Edit::Alter { from, .. } if from == c));
                    }
                    edits.push(what);
                }
            },
            cx,
        );
    }

    /// Takes back a new column, index or foreign key.
    fn dz_remove_added(&mut self, what: Edit, cx: &mut Context<Self>) {
        self.dz_edit(|edits| edits.retain(|e| *e != what), cx);
    }

    // ------------------------------------------------------------ forms

    fn open_column_form(&mut self, target: Target, cx: &mut Context<Self>) {
        let (Some(ctx), Some(dz)) = (self.dz_ctx(), self.dz()) else { return };
        let rows = column_rows(ctx.conn.kind, &ctx.base, &dz.edits);
        // A column renamed by an edit shows under its new name.
        let shown = match &target {
            Target::New => None,
            Target::Added(n) => Some(n.clone()),
            Target::Existing(from) => Some(dz.edits.iter().find_map(|e| match e {
                Edit::Alter { from: f, to } if f == from => Some(to.name.clone()),
                _ => None,
            }).unwrap_or_else(|| from.clone())),
        };
        let found = shown.and_then(|n| rows.iter().find(|r| r.column.name == n));
        let (name, ty, default, nullable, primary) = match &found {
            Some(r) => (r.column.name.clone(), r.column.ty.clone(), r.default.clone(), r.column.nullable, r.key),
            None => (String::new(), String::new(), String::new(), true, false),
        };
        let hint = match ctx.conn.kind {
            Kind::Postgres => "integer, text, varchar(80), serial…",
            Kind::MySql => "int, varchar(80), text, datetime…",
            Kind::SqlServer => "int, nvarchar(80), datetime2…",
            _ => "integer, text, real…",
        };
        let form = Form::Column { target, name: input("Name", &name, cx), ty: input(hint, &ty, cx), default: input("Default, as SQL (optional)", &default, cx), nullable, primary };
        if let Some(d) = self.dz_mut() {
            d.form = Some(form);
            d.form_error = None;
        }
        cx.notify();
    }

    fn open_index_form(&mut self, cx: &mut Context<Self>) {
        let name = input("Name (made from its columns when empty)", "", cx);
        if let Some(d) = self.dz_mut() {
            d.form = Some(Form::Index { name, columns: Vec::new(), unique: false });
            d.form_error = None;
        }
        cx.notify();
    }

    fn open_fk_form(&mut self, cx: &mut Context<Self>) {
        let Some(ctx) = self.dz_ctx() else { return };
        let name = input("Name (made from its columns when empty)", "", cx);
        // The tables of the same schema (or database) it can point to.
        let schema: Vec<String> = if ctx.new { ctx.path.clone() } else { ctx.path[..ctx.path.len() - 1].to_vec() };
        let work = engine::run(engine::children(ctx.conn.clone(), schema));
        if let Some(d) = self.dz_mut() {
            d.form = Some(Form::Fk { name, columns: Vec::new(), tables: None, table: None, target: None, ref_columns: Vec::new() });
            d.form_error = None;
        }
        cx.spawn(async move |this, cx| {
            let r = work.await.map(|nodes| nodes.into_iter().filter(|n| n.kind == db::NodeKind::Table).map(|n| n.path).collect::<Vec<_>>());
            this.update(cx, |v, cx| {
                if let Some(Form::Fk { tables, .. }) = v.dz_mut().and_then(|d| d.form.as_mut()) {
                    *tables = Some(r);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A table was picked in the foreign key form: its columns are read.
    fn fk_pick_table(&mut self, path: Vec<String>, cx: &mut Context<Self>) {
        let Some(ctx) = self.dz_ctx() else { return };
        let work = engine::run(engine::structure(ctx.conn.clone(), path.clone()));
        if let Some(Form::Fk { table, target, ref_columns, .. }) = self.dz_mut().and_then(|d| d.form.as_mut()) {
            *table = Some(path.clone());
            *target = None;
            ref_columns.clear();
        }
        cx.spawn(async move |this, cx| {
            let r = work.await.map(Arc::new);
            this.update(cx, |v, cx| {
                if let Some(Form::Fk { table, target, ref_columns, .. }) = v.dz_mut().and_then(|d| d.form.as_mut())
                    && table.as_ref() == Some(&path)
                {
                    if let Ok(s) = &r {
                        *ref_columns = s.keys.clone();
                    }
                    *target = Some(r);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn close_form(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.dz_mut() {
            d.form = None;
            d.form_error = None;
        }
        cx.notify();
    }

    /// The form's Add or Apply: the edit is checked, then kept.
    fn apply_form(&mut self, cx: &mut Context<Self>) {
        let (Some(ctx), Some(dz)) = (self.dz_ctx(), self.dz()) else { return };
        let kind = ctx.conn.kind;
        let table = ctx.path.last().cloned().unwrap_or_default();
        let result = ddl::apply(&ctx.base, &dz.edits);
        let outcome: Result<Box<dyn FnOnce(&mut Vec<Edit>)>, String> = match &dz.form {
            None => return,
            Some(Form::Column { target, name, ty, default, nullable, primary }) => {
                let (name, ty, default) = (name.read(cx).text().trim().to_string(), ty.read(cx).text().trim().to_string(), default.read(cx).text().trim().to_string());
                let editing = match target {
                    Target::New => None,
                    Target::Existing(n) | Target::Added(n) => Some(n.clone()),
                };
                if name.is_empty() {
                    Err("A column needs a name".into())
                } else if ty.is_empty() && kind != Kind::Sqlite {
                    Err("A column needs a type".into())
                } else if result.columns.iter().any(|c| c.name == name && Some(&c.name) != editing.as_ref()) {
                    Err(format!("There is a column {name} already"))
                } else {
                    let column = Column { name, ty, nullable: *nullable, default: (!default.is_empty()).then_some(default), extra: String::new() };
                    let (target, primary) = (target.clone(), *primary);
                    Ok(Box::new(move |edits: &mut Vec<Edit>| match target {
                        Target::New => edits.push(Edit::AddColumn { column, primary }),
                        Target::Added(old) => {
                            if let Some(e) = edits.iter_mut().find(|e| matches!(e, Edit::AddColumn { column: c, .. } if c.name == old)) {
                                *e = Edit::AddColumn { column, primary };
                            }
                        }
                        Target::Existing(from) => {
                            edits.retain(|e| !matches!(e, Edit::Alter { from: f, .. } if *f == from));
                            if let Some(was) = ctx.base.columns.iter().find(|c| c.name == from) {
                                let to = Column { extra: was.extra.clone(), ..column };
                                if !same_column(kind, was, &to) {
                                    edits.push(Edit::Alter { from, to });
                                }
                            }
                        }
                    }))
                }
            }
            Some(Form::Index { name, columns, unique }) => {
                if columns.is_empty() {
                    Err("Pick the columns of the index".into())
                } else {
                    let typed = name.read(cx).text().trim().to_string();
                    let name = if typed.is_empty() { ddl::auto_name("ix", &table, columns) } else { typed };
                    if result.indexes.iter().any(|i| i.name == name) {
                        Err(format!("There is an index named {name} already"))
                    } else {
                        let e = Edit::AddIndex { name, columns: columns.clone(), unique: *unique };
                        Ok(Box::new(move |edits: &mut Vec<Edit>| edits.push(e)))
                    }
                }
            }
            Some(Form::Fk { name, columns, table: Some(target), ref_columns, .. }) => {
                if columns.is_empty() || columns.len() != ref_columns.len() {
                    Err(format!("Pick as many columns here ({}) as in {} ({})", columns.len(), target.last().cloned().unwrap_or_default(), ref_columns.len()))
                } else {
                    let typed = name.read(cx).text().trim().to_string();
                    let name = if typed.is_empty() { ddl::auto_name("fk", &table, columns) } else { typed };
                    if result.fks.iter().any(|f| f.name == name) {
                        Err(format!("There is a foreign key named {name} already"))
                    } else {
                        let e = Edit::AddFk(ForeignKey { name, columns: columns.clone(), table: target.clone(), ref_columns: ref_columns.clone() });
                        Ok(Box::new(move |edits: &mut Vec<Edit>| edits.push(e)))
                    }
                }
            }
            Some(Form::Fk { .. }) => Err("Pick the table it points to".into()),
        };
        match outcome {
            Ok(change) => {
                if let Some(d) = self.dz_mut() {
                    change(&mut d.edits);
                    d.form = None;
                    d.form_error = None;
                    d.error = None;
                }
            }
            Err(e) => {
                if let Some(d) = self.dz_mut() {
                    d.form_error = Some(e);
                }
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------ saving

    /// Save: columns to drop are asked about first.
    pub(super) fn design_save(&mut self, cx: &mut Context<Self>) {
        let (Some(plan), Some(dz), Some(ctx)) = (self.dz_plan(cx), self.dz(), self.dz_ctx()) else { return };
        if dz.saving || plan.statements.is_empty() || !plan.blocked.is_empty() {
            return;
        }
        let drops = dz.edits.iter().filter(|e| matches!(e, Edit::DropColumn(_))).count();
        if drops == 0 {
            return self.design_save_now(cx);
        }
        let weak = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: format!("Drop {drops} column{}?", if drops == 1 { "" } else { "s" }),
            detail: format!("From {} on {}. The data in {} is deleted and can't be brought back here.", ctx.path.last().cloned().unwrap_or_default(), ctx.conn.title(), if drops == 1 { "it" } else { "them" }),
            buttons: vec!["Drop and save".into()],
            danger: true,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
                if let Some(v) = weak.upgrade() {
                    v.update(cx, |v, cx| v.design_save_now(cx));
                }
            }),
        }));
    }

    pub(super) fn design_save_now(&mut self, cx: &mut Context<Self>) {
        let (Some(plan), Some(ctx)) = (self.dz_plan(cx), self.dz_ctx()) else { return };
        let table = match &self.body {
            Body::NewTable(n) => n.name.read(cx).text().trim().to_string(),
            _ => String::new(),
        };
        let work = engine::run(engine::alter(ctx.conn.clone(), ctx.path.clone(), plan.statements));
        if let Some(d) = self.dz_mut() {
            d.saving = true;
            d.error = None;
        }
        // Detached: it ends the transaction even if the tab was closed meanwhile.
        cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                let Some(d) = v.dz_mut() else { return };
                d.saving = false;
                match r {
                    Err(e) => d.error = Some(e),
                    Ok(()) if ctx.new => {
                        cx.emit(Request::Message(format!("Created {table}")));
                        cx.emit(Request::Db(DbRequest::Refresh { conn: ctx.conn.id.clone(), path: ctx.path.clone() }));
                        let mut path = ctx.path.clone();
                        path.push(table.clone());
                        cx.emit(Request::Db(DbRequest::Open(Open::Data { conn: ctx.conn.id.clone(), path })));
                        cx.emit(Request::Db(DbRequest::Close));
                    }
                    Ok(()) => {
                        *d = Design::default();
                        cx.emit(Request::Message("Saved the structure".into()));
                        if let Body::Data(d) = &mut v.body {
                            d.structure = None;
                        }
                        v.learn_names(cx);
                        v.load_now(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // ------------------------------------------------------------ drawing

    /// "N changes · Preview SQL · Discard · Save", with the SQL (and what can't be done) under it.
    fn render_design_bar(&self, dz: &Design, plan: &ddl::Plan, new: bool, cx: &mut Context<Self>) -> gpui::Div {
        let n = dz.edits.len();
        let blocked = !plan.blocked.is_empty() || plan.statements.is_empty();
        let compact = |b: gpui::Stateful<gpui::Div>| b.h(theme::row_h()).px(px(8.));
        let sql = ddl::script(&plan.statements);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .debug_selector(|| "db-design-bar".into())
            .mb(px(10.))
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
                    .child(div().text_color(theme::fg()).child(if new { "A new table".to_string() } else { format!("{n} change{}", if n == 1 { "" } else { "s" }) }))
                    .child(compact(ui::button("db-design-preview", if dz.show_sql { "Hide SQL" } else { "Preview SQL" }, None, ui::Btn::Ghost).debug_selector(|| "db-design-preview".into())).on_click(cx.listener(|v, _, _, cx| {
                        if let Some(d) = v.dz_mut() {
                            d.show_sql = !d.show_sql;
                        }
                        cx.notify();
                    })))
                    .child(div().flex_1())
                    .when(!new, |el| el.child(compact(button("db-design-discard", "Discard", None, false)).when(!dz.saving, |b| b.on_click(cx.listener(|v, _, _, cx| {
                        if let Some(d) = v.dz_mut() {
                            *d = Design::default();
                        }
                        cx.notify();
                    })))))
                    .child(
                        compact(button("db-design-save", if dz.saving { "Saving…" } else if new { "Create table" } else { "Save" }, Some("check"), true))
                            .when(dz.saving || blocked, |b| b.opacity(0.5))
                            .when(!dz.saving && !blocked, |b| b.on_click(cx.listener(|v, _, _, cx| v.design_save(cx)))),
                    ),
            )
            .children(plan.blocked.iter().map(|b| div().debug_selector(|| "db-design-blocked".into()).px(px(8.)).pb(px(4.)).text_size(theme::text_sm()).text_color(theme::danger()).child(b.clone())))
            .children(plan.notes.iter().map(|b| div().px(px(8.)).pb(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_dim()).child(b.clone())))
            .when_some(dz.error.clone(), |el, e| el.child(div().debug_selector(|| "db-design-error".into()).px(px(8.)).pb(px(6.)).text_size(theme::text_sm()).text_color(theme::danger()).child(e)))
            .when(dz.show_sql, |el| el.child(div().id("db-design-sql").max_h(px(180.)).overflow_y_scrollbar().px(px(8.)).pb(px(6.)).text_size(theme::text_sm()).font_family(theme::mono_font()).text_color(theme::fg()).child(sql)))
    }

    /// A new table's tab: its header, and the editor.
    pub(super) fn render_new_table(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Body::NewTable(n) = &self.body else { return div().into_any_element() };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                ui::bar()
                    .h(crate::theme::h_header())
                    .px(px(12.))
                    .gap(px(8.))
                    .bg(theme::bg_editor())
                    .when_some(n.conn.mark(), |el, c| el.border_t_2().border_color(theme::c(c)))
                    .child(ui::small_icon("table", theme::fg_dim()))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child("New table"))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(n.conn.title())),
            )
            .child(div().flex_1().min_h_0().child(self.render_design(window, cx)))
            .into_any_element()
    }

    /// The editable Structure tab (and a new table's body): columns, foreign keys and indexes with their edits.
    pub(super) fn render_design(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (Some(ctx), Some(dz)) = (self.dz_ctx(), self.dz()) else { return div().into_any_element() };
        let kind = ctx.conn.kind;
        let rows = column_rows(kind, &ctx.base, &dz.edits);
        let result = ddl::apply(&ctx.base, &dz.edits);
        let section = |title: &str, add: gpui::Stateful<gpui::Div>| div().flex().items_center().gap(px(8.)).px(px(8.)).py(px(4.)).child(div().font_weight(FontWeight::SEMIBOLD).child(title.to_string())).child(add);
        let add_button = |id: &'static str, text: &'static str| ui::button(id, text, Some("plus"), ui::Btn::Ghost).debug_selector(move || id.to_string()).h(theme::row_h()).px(px(6.)).text_size(theme::text_sm());
        let line = || div().flex().items_center().gap(px(8.)).min_h(px(26.)).px(px(8.)).rounded(theme::r_sm());
        let cell = |grow: f32, text: String| div().flex_basis(px(0.)).flex_grow(grow).min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(text);
        // Columns.
        let head = line().text_size(theme::text_sm()).text_color(theme::fg_dim()).child(cell(2., "Name".into())).child(cell(2., "Type".into())).child(cell(1., "Null".into())).child(cell(2., "Default".into())).child(cell(1., "Key".into())).child(div().w(px(104.)).flex_none());
        let columns: Vec<gpui::Stateful<gpui::Div>> = rows.iter().enumerate().map(|(i, r)| {
            let name = r.column.name.clone();
            let original = match r.mark {
                Mark::Changed => dz.edits.iter().find_map(|e| match e {
                    Edit::Alter { from, to } if to.name == r.column.name => Some(from.clone()),
                    _ => None,
                }),
                _ => None,
            };
            let target = match (r.mark, &original) {
                (Mark::New, _) => Target::Added(name.clone()),
                (_, Some(from)) => Target::Existing(from.clone()),
                _ => Target::Existing(name.clone()),
            };
            let (drop_edit, edit_target, remove) = match r.mark {
                Mark::New => (None, target.clone(), Some(Edit::AddColumn { column: r.column.clone(), primary: r.key })),
                _ => (Some(Edit::DropColumn(original.clone().unwrap_or_else(|| name.clone()))), target.clone(), None),
            };
            let dropped = r.mark == Mark::Dropped;
            line()
                .id(("db-design-col", i))
                .debug_selector(move || format!("db-design-col-{i}"))
                .when_some(mark_color(r.mark), |d, c| d.bg(theme::soft(c)))
                .when(dropped, |d| d.text_color(theme::fg_muted()))
                .child(cell(2., name.clone()).when(r.mark == Mark::Changed, |d| d.font_weight(FontWeight::MEDIUM)))
                .child(cell(2., r.column.ty.clone()))
                .child(cell(1., if r.column.nullable { "yes".into() } else { String::new() }))
                .child(cell(2., r.default.clone()).text_color(theme::fg_dim()))
                .child(cell(1., if r.key { "primary".into() } else { String::new() }))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .w(px(104.))
                        .justify_end()
                        .when(!dropped, |d| d.child(small(("db-design-col-edit", i), "Edit").debug_selector(move || format!("db-design-col-edit-{i}")).on_click(cx.listener(move |v, _, _, cx| v.open_column_form(edit_target.clone(), cx)))))
                        .child(
                            small(("db-design-col-drop", i), if dropped { "Undo" } else if remove.is_some() { "Remove" } else { "Drop" })
                                .debug_selector(move || format!("db-design-col-drop-{i}"))
                                .when(!dropped && remove.is_none(), |b| b.text_color(theme::danger()))
                                .on_click(cx.listener(move |v, _, _, cx| match (&drop_edit, &remove) {
                                    (_, Some(e)) => v.dz_remove_added(e.clone(), cx),
                                    (Some(e), _) => v.dz_toggle_drop(e.clone(), cx),
                                    _ => {}
                                })),
                        ),
                )
        }).collect();
        // Foreign keys.
        let fks = result.fks.iter().map(|f| (f.clone(), if ctx.base.fks.iter().any(|b| b.name == f.name) { Mark::Same } else { Mark::New })).chain(ctx.base.fks.iter().filter(|b| dz.edits.iter().any(|e| matches!(e, Edit::DropFk(n) if *n == b.name))).map(|f| (f.clone(), Mark::Dropped))).collect::<Vec<_>>();
        let fk_rows: Vec<gpui::Div> = fks.into_iter().enumerate().map(|(i, (f, mark))| {
            let (name, label) = (f.name.clone(), format!("{}: ({}) → {} ({})", f.name, f.columns.join(", "), f.table.last().cloned().unwrap_or_default(), f.ref_columns.join(", ")));
            let open = f.table.clone();
            let act = match mark {
                Mark::New => ("Remove", Edit::AddFk(f.clone())),
                _ => (if mark == Mark::Dropped { "Undo" } else { "Drop" }, Edit::DropFk(name.clone())),
            };
            line()
                .debug_selector(move || format!("db-design-fk-{i}"))
                .when_some(mark_color(mark), |d, c| d.bg(theme::soft(c)))
                .when(mark == Mark::Dropped, |d| d.text_color(theme::fg_muted()))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
                .when(mark == Mark::Same && !ctx.new, |d| d.child(small(("db-fk-open", i), "Open").debug_selector(move || format!("db-fk-open-{i}")).on_click(cx.listener(move |v, _, _, cx| v.open_with_filter(open.clone(), String::new(), cx)))))
                .child(small(("db-design-fk-drop", i), act.0).debug_selector(move || format!("db-design-fk-drop-{i}")).on_click(cx.listener(move |v, _, _, cx| match mark {
                    Mark::New => v.dz_remove_added(act.1.clone(), cx),
                    _ => v.dz_toggle_drop(act.1.clone(), cx),
                })))
        }).collect();
        // Indexes (the primary key's is part of the key, not edited).
        let idx = result.indexes.iter().map(|i| (i.clone(), if ctx.base.indexes.iter().any(|b| b.name == i.name) { Mark::Same } else { Mark::New })).chain(ctx.base.indexes.iter().filter(|b| dz.edits.iter().any(|e| matches!(e, Edit::DropIndex(n) if *n == b.name))).map(|i| (i.clone(), Mark::Dropped))).collect::<Vec<_>>();
        let idx_rows: Vec<gpui::Div> = idx.into_iter().enumerate().map(|(i, (ix, mark))| {
            let label = format!("{}  ({}){}", ix.name, ix.columns.join(", "), if ix.primary { "  primary key" } else if ix.unique { "  unique" } else { "" });
            let act = match mark {
                Mark::New => ("Remove", Edit::AddIndex { name: ix.name.clone(), columns: ix.columns.clone(), unique: ix.unique }),
                _ => (if mark == Mark::Dropped { "Undo" } else { "Drop" }, Edit::DropIndex(ix.name.clone())),
            };
            line()
                .debug_selector(move || format!("db-design-index-{i}"))
                .when_some(mark_color(mark), |d, c| d.bg(theme::soft(c)))
                .when(mark == Mark::Dropped, |d| d.text_color(theme::fg_muted()))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
                .when(!ix.primary, |d| d.child(small(("db-design-index-drop", i), act.0).debug_selector(move || format!("db-design-index-drop-{i}")).on_click(cx.listener(move |v, _, _, cx| match mark {
                    Mark::New => v.dz_remove_added(act.1.clone(), cx),
                    _ => v.dz_toggle_drop(act.1.clone(), cx),
                }))))
        }).collect();
        let plan = self.dz_plan(cx).unwrap_or_default();
        let show_bar = !dz.edits.is_empty() || ctx.new;
        let key_text = if result.keys.is_empty() { "None".to_string() } else { result.keys.join(", ") };
        div()
            .id("db-structure")
            .debug_selector(|| "db-structure".into())
            .size_full()
            .overflow_y_scrollbar()
            .p(px(12.))
            .text_size(theme::text_md())
            .when(ctx.new, |el| {
                let Body::NewTable(n) = &self.body else { return el };
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pb(px(10.))
                        .child(div().text_color(theme::fg_dim()).child(format!("New table in {}", ctx.path.iter().skip(if matches!(kind, Kind::Postgres | Kind::SqlServer) { 1 } else { 0 }).cloned().collect::<Vec<_>>().join(" / "))))
                        .child(ui::field(n.name.clone(), has_focus(&n.name, window, cx)).w(px(240.)).debug_selector(|| "db-new-table-name".into())),
                )
            })
            .when(show_bar, |el| el.child(self.render_design_bar(dz, &plan, ctx.new, cx)))
            .child(section("Columns", add_button("db-design-add-col", "Add column").on_click(cx.listener(|v, _, window, cx| {
                v.open_column_form(Target::New, cx);
                v.focus_form(window, cx);
            }))))
            .child(div().flex().flex_col().mb(px(6.)).child(head).children(columns))
            .when_some(self.render_design_form(dz, &result, window, cx), |el, f| el.child(f))
            .child(div().flex().flex_col().mb(px(12.)).child(div().px(px(8.)).py(px(4.)).font_weight(FontWeight::SEMIBOLD).child("Primary key")).child(div().px(px(8.)).text_color(theme::fg()).child(key_text)))
            .child(section("Foreign keys", add_button("db-design-add-fk", "Add foreign key").on_click(cx.listener(|v, _, _, cx| v.open_fk_form(cx)))))
            .child(div().flex().flex_col().mb(px(6.)).children(fk_rows).when(result.fks.is_empty() && ctx.base.fks.is_empty(), |el| el.child(div().px(px(8.)).text_color(theme::fg_muted()).child("None"))))
            .child(section("Indexes", add_button("db-design-add-index", "Add index").on_click(cx.listener(|v, _, window, cx| {
                v.open_index_form(cx);
                v.focus_form(window, cx);
            }))))
            .child(div().flex().flex_col().mb(px(6.)).children(idx_rows))
            .when(ctx.new, |el| el.child(div().px(px(8.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child("The primary key is picked with “Primary key” when a column is added.")))
            .into_any_element()
    }

    fn focus_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = match self.dz().and_then(|d| d.form.as_ref()) {
            Some(Form::Column { name, .. }) | Some(Form::Index { name, .. }) | Some(Form::Fk { name, .. }) => name.clone(),
            None => return,
        };
        window.focus(&first.read(cx).focus_target(cx), cx);
    }

    /// The small form of the edit being made, under its section.
    fn render_design_form(&self, dz: &Design, result: &Structure, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let form = dz.form.as_ref()?;
        let kind = self.dz_ctx()?.conn.kind;
        let caption = |text: &str, el: gpui::Div| div().flex().flex_col().gap(px(4.)).child(label(text)).child(el);
        let new_table = matches!(self.body, Body::NewTable(_));
        let buttons = |apply: &str, cx: &mut Context<Self>| {
            div()
                .flex()
                .gap(px(6.))
                .child(button("db-design-form-apply", apply, None, true).on_click(cx.listener(|v, _, _, cx| v.apply_form(cx))))
                .child(button("db-design-form-cancel", "Cancel", None, false).on_click(cx.listener(|v, _, _, cx| v.close_form(cx))))
        };
        // Columns to pick from (as they will be named).
        let chips = |picked: &[String], id: &'static str, set: fn(&mut Form, usize, String), cx: &mut Context<Self>| {
            div().flex().flex_wrap().gap(px(6.)).children(result.columns.iter().enumerate().map(|(i, c)| {
                let (on, name) = (picked.contains(&c.name), c.name.clone());
                div()
                    .id((id, i))
                    .debug_selector(move || format!("{id}-{i}"))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(22.))
                    .px(px(8.))
                    .rounded(theme::r_sm())
                    .bg(if on { theme::accent_soft() } else { theme::ghost_fill() })
                    .child(ui::check(on))
                    .child(c.name.clone())
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(f) = v.dz_mut().and_then(|d| d.form.as_mut()) {
                            set(f, i, name.clone());
                        }
                        cx.notify();
                    }))
            }))
        };
        let body = match form {
            Form::Column { name, ty, default, nullable, primary, target } => {
                let foc = [has_focus(name, window, cx), has_focus(ty, window, cx), has_focus(default, window, cx)];
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .gap(px(10.))
                            .child(caption("Name", field_box(name, 150., foc[0]).debug_selector(|| "db-design-name".into())))
                            .child(caption("Type", field_box(ty, 180., foc[1]).debug_selector(|| "db-design-type".into())))
                            .child(caption("Default", field_box(default, 200., foc[2]).debug_selector(|| "db-design-default".into())))
                            .child(caption("Null", div().h(theme::h_ctl()).flex().items_center().child(switch("db-design-null", *nullable).on_click(cx.listener(|v, _, _, cx| {
                                if let Some(Form::Column { nullable, .. }) = v.dz_mut().and_then(|d| d.form.as_mut()) {
                                    *nullable = !*nullable;
                                }
                                cx.notify();
                            })))))
                            .when(new_table, |el| {
                                el.child(caption("Primary key", div().h(theme::h_ctl()).flex().items_center().child(switch("db-design-primary", *primary).on_click(cx.listener(|v, _, _, cx| {
                                    if let Some(Form::Column { primary, .. }) = v.dz_mut().and_then(|d| d.form.as_mut()) {
                                        *primary = !*primary;
                                    }
                                    cx.notify();
                                })))))
                            })
                            .child(buttons(if *target == Target::New { "Add" } else { "Apply" }, cx)),
                    )
                    .when(kind == Kind::Sqlite && *target != Target::New, |el| el.child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("SQLite renames a column in place; a new type, NOT NULL or default needs the table rebuilt.")))
            }
            Form::Index { name, columns, unique } => {
                let foc = has_focus(name, window, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(caption("Name", field_box(name, 260., foc).debug_selector(|| "db-design-index-name".into())))
                    .child(caption("Columns", chips(columns, "db-design-pick", |f, _, n| {
                        if let Form::Index { columns, .. } = f {
                            match columns.iter().position(|x| *x == n) {
                                Some(p) => {
                                    columns.remove(p);
                                }
                                None => columns.push(n),
                            }
                        }
                    }, cx)))
                    .child(div().flex().items_center().gap(px(8.)).child(div().text_color(theme::fg()).child("Unique")).child(switch("db-design-unique", *unique).on_click(cx.listener(|v, _, _, cx| {
                        if let Some(Form::Index { unique, .. }) = v.dz_mut().and_then(|d| d.form.as_mut()) {
                            *unique = !*unique;
                        }
                        cx.notify();
                    }))))
                    .child(buttons("Add index", cx))
            }
            Form::Fk { name, columns, tables, table, target, ref_columns } => {
                let foc = has_focus(name, window, cx);
                let picker: gpui::AnyElement = match tables {
                    None => div().text_color(theme::fg_muted()).child("Reading the tables…").into_any_element(),
                    Some(Err(e)) => div().text_color(theme::danger()).child(e.clone()).into_any_element(),
                    Some(Ok(list)) => div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(list.iter().enumerate().map(|(i, p)| {
                            let (on, path) = (table.as_ref() == Some(p), p.clone());
                            div()
                                .id(("db-design-fk-table", i))
                                .debug_selector(move || format!("db-design-fk-table-{i}"))
                                .h(px(22.))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .rounded(theme::r_sm())
                                .bg(if on { theme::accent_soft() } else { theme::ghost_fill() })
                                .child(p.last().cloned().unwrap_or_default())
                                .on_click(cx.listener(move |v, _, _, cx| v.fk_pick_table(path.clone(), cx)))
                        }))
                        .into_any_element(),
                };
                let refs: Option<gpui::Div> = match target {
                    None if table.is_some() => Some(div().text_color(theme::fg_muted()).child("Reading its columns…")),
                    Some(Err(e)) => Some(div().text_color(theme::danger()).child(e.clone())),
                    Some(Ok(s)) => Some(div().flex().flex_wrap().gap(px(6.)).children(s.columns.iter().enumerate().map(|(i, c)| {
                        let (on, n) = (ref_columns.contains(&c.name), c.name.clone());
                        div()
                            .id(("db-design-ref", i))
                            .debug_selector(move || format!("db-design-ref-{i}"))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(22.))
                            .px(px(8.))
                            .rounded(theme::r_sm())
                            .bg(if on { theme::accent_soft() } else { theme::ghost_fill() })
                            .child(ui::check(on))
                            .child(c.name.clone())
                            .on_click(cx.listener(move |v, _, _, cx| {
                                if let Some(Form::Fk { ref_columns, .. }) = v.dz_mut().and_then(|d| d.form.as_mut()) {
                                    match ref_columns.iter().position(|x| *x == n) {
                                        Some(p) => {
                                            ref_columns.remove(p);
                                        }
                                        None => ref_columns.push(n.clone()),
                                    }
                                }
                                cx.notify();
                            }))
                    }))),
                    None => None,
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(caption("Name", field_box(name, 260., foc).debug_selector(|| "db-design-fk-name".into())))
                    .child(caption("Columns here", chips(columns, "db-design-fkcol", |f, _, n| {
                        if let Form::Fk { columns, .. } = f {
                            match columns.iter().position(|x| *x == n) {
                                Some(p) => {
                                    columns.remove(p);
                                }
                                None => columns.push(n),
                            }
                        }
                    }, cx)))
                    .child(caption("Points to (a table of the same schema)", div().child(picker)))
                    .when_some(refs, |el, r| el.child(caption("Its columns, in the same order", r)))
                    .child(buttons("Add foreign key", cx))
            }
        };
        Some(
            div()
                .debug_selector(|| "db-design-form".into())
                .flex()
                .flex_col()
                .gap(px(6.))
                .mb(px(12.))
                .mx(px(8.))
                .p(px(10.))
                .rounded(theme::r_md())
                .bg(theme::bg_card())
                .border_1()
                .border_color(theme::border())
                .child(body)
                .when_some(dz.form_error.clone(), |el, e| el.child(div().debug_selector(|| "db-design-form-error".into()).text_size(theme::text_sm()).text_color(theme::danger()).child(e))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(name: &str, ty: &str, nullable: bool, default: Option<&str>) -> Column {
        Column { name: name.into(), ty: ty.into(), nullable, default: default.map(String::from), ..Default::default() }
    }

    #[test]
    fn columns_show_how_the_edits_changed_them() {
        let base = Structure { columns: vec![col("id", "integer", false, None), col("a", "text", true, None), col("b", "text", true, Some("x"))], keys: vec!["id".into()], ..Default::default() };
        let edits = vec![
            Edit::Alter { from: "a".into(), to: col("a2", "text", false, None) },
            Edit::DropColumn("b".into()),
            Edit::AddColumn { column: col("c", "int", true, Some("0")), primary: false },
        ];
        let rows = column_rows(Kind::MySql, &base, &edits);
        assert_eq!(rows.iter().map(|r| (r.column.name.as_str(), r.mark)).collect::<Vec<_>>(), [("id", Mark::Same), ("a2", Mark::Changed), ("b", Mark::Dropped), ("c", Mark::New)]);
        assert!(rows[0].key && !rows[1].key);
        assert_eq!(rows[2].default, "'x'", "MySQL's text default is shown as SQL");
        assert!(same_column(Kind::MySql, &base.columns[2], &col("b", "TEXT", true, Some("'x'"))));
        assert!(!same_column(Kind::MySql, &base.columns[2], &col("b", "text", true, None)));
    }
}

#[cfg(test)]
impl DbView {
    /// Types into a field of the open form (`name`, `type`, `default`) or the new table's name (`table`).
    pub fn design_fill(&mut self, field: &str, text: &str, cx: &mut Context<Self>) {
        let target = match (field, self.dz().and_then(|d| d.form.as_ref()), &self.body) {
            ("table", _, Body::NewTable(n)) => Some(n.name.clone()),
            ("name", Some(Form::Column { name, .. }) | Some(Form::Index { name, .. }) | Some(Form::Fk { name, .. }), _) => Some(name.clone()),
            ("type", Some(Form::Column { ty, .. }), _) => Some(ty.clone()),
            ("default", Some(Form::Column { default, .. }), _) => Some(default.clone()),
            _ => None,
        };
        if let Some(e) = target {
            e.update(cx, |e, cx| e.set_text(text, cx));
        }
    }

    /// The edits waiting, as the statements they come to.
    pub fn design_statements(&self, cx: &App) -> Vec<String> {
        self.dz_plan(cx).map(|p| p.statements).unwrap_or_default()
    }
}
