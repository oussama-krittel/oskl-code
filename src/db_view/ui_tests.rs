//! The structure editor, new tables, the diagram, compare tabs and the Redis tools, through a window
//! (a SQLite file, so no server is needed).

use super::*;
use gpui::{TestAppContext, VisualTestContext};

fn click_on(cx: &mut VisualTestContext, sel: &'static str) {
    let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
}

fn wait_for(cx: &mut VisualTestContext, what: &str, done: impl Fn(&mut VisualTestContext) -> bool) {
    for _ in 0..400 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

/// A saved connection to a new SQLite file with two tables (and rows).
fn sqlite(tag: &str, script: &str) -> (Conn, PathBuf) {
    let dir = std::env::temp_dir().join(format!("oskl-ui-db-{}-{tag}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    unsafe { std::env::set_var("HOME", &dir) };
    let mut c = Conn::new(Kind::Sqlite);
    c.database = dir.join("t.db").to_string_lossy().into_owned();
    db::save(&c, None).unwrap();
    engine::open(&c.id);
    let seed = engine::run(engine::query(c.clone(), Scope::default(), script.into()));
    futures::executor::block_on(seed).unwrap();
    (c, dir)
}

const SCRIPT: &str = "CREATE TABLE person (id INTEGER PRIMARY KEY, name TEXT, note TEXT); CREATE TABLE pet (id INTEGER PRIMARY KEY, owner INTEGER REFERENCES person(id), name TEXT); CREATE TABLE lonely (id INTEGER PRIMARY KEY); INSERT INTO person (name, note) VALUES ('Ann', 'a'), ('Bob', 'b'); INSERT INTO pet (owner, name) VALUES (1, 'Rex')";

fn open(cx: &mut TestAppContext, what: Open) -> (gpui::Entity<DbView>, &mut VisualTestContext) {
    cx.executor().allow_parking();
    cx.add_window_view(|window, cx| DbView::new(what, None, window, cx))
}

fn columns_of(c: &Conn, table: &str) -> Vec<String> {
    let st = futures::executor::block_on(engine::run(engine::structure(c.clone(), vec!["main".into(), table.into()]))).unwrap();
    st.columns.iter().map(|c| c.name.clone()).collect()
}

#[gpui::test]
fn a_tables_structure_is_edited_previewed_and_saved(cx: &mut TestAppContext) {
    let (c, dir) = sqlite("edit", SCRIPT);
    let (view, cx) = open(cx, Open::Data { conn: c.id.clone(), path: vec!["main".into(), "person".into()] });
    wait_for(cx, "the rows", |cx| view.read_with(cx, |v, _| v.data_summary()).is_some());
    click_on(cx, "db-tab-structure");
    wait_for(cx, "the columns", |cx| cx.debug_bounds("db-design-col-2").is_some());
    // A column is added through the form; the bar says so, and the SQL is the engine's.
    click_on(cx, "db-design-add-col");
    view.update(cx, |v, cx| {
        v.design_fill("name", "age", cx);
        v.design_fill("type", "integer", cx);
        v.design_fill("default", "0", cx);
    });
    click_on(cx, "db-design-form-apply");
    assert!(cx.debug_bounds("db-design-bar").is_some(), "the change waits in a bar");
    assert!(cx.debug_bounds("db-design-col-3").is_some(), "the new column is listed");
    // The note column is dropped, and a name that is taken is refused.
    click_on(cx, "db-design-col-drop-2");
    click_on(cx, "db-design-add-col");
    view.update(cx, |v, cx| {
        v.design_fill("name", "age", cx);
        v.design_fill("type", "text", cx);
    });
    click_on(cx, "db-design-form-apply");
    assert!(cx.debug_bounds("db-design-form-error").is_some(), "a column named age exists already");
    click_on(cx, "db-design-form-cancel");
    click_on(cx, "db-design-preview");
    let sql = view.read_with(cx, |v, cx| v.design_statements(cx));
    assert_eq!(sql, ["ALTER TABLE \"person\" DROP COLUMN \"note\"", "ALTER TABLE \"person\" ADD COLUMN \"age\" integer DEFAULT 0"]);
    // A type change is something SQLite can't do in place: it says so, and Save waits.
    click_on(cx, "db-design-col-edit-0");
    view.update(cx, |v, cx| v.design_fill("type", "text", cx));
    click_on(cx, "db-design-form-apply");
    assert!(cx.debug_bounds("db-design-blocked").is_some(), "SQLite names what needs the table rebuilt");
    click_on(cx, "db-design-col-edit-0");
    view.update(cx, |v, cx| v.design_fill("type", "integer", cx));
    click_on(cx, "db-design-form-apply");
    assert!(cx.debug_bounds("db-design-blocked").is_none());
    // Save asks first (a column is dropped), then runs the statements.
    click_on(cx, "db-design-save");
    view.update(cx, |v, cx| v.design_save_now(cx));
    wait_for(cx, "the structure to be saved", |_| columns_of(&c, "person") == ["id", "name", "age"]);
    wait_for(cx, "the edits to clear", |cx| cx.debug_bounds("db-design-bar").is_none());
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn a_new_table_is_made_from_the_editor(cx: &mut TestAppContext) {
    let (c, dir) = sqlite("new", SCRIPT);
    let (view, cx) = open(cx, Open::NewTable { conn: c.id.clone(), path: vec!["main".into()] });
    assert!(cx.debug_bounds("db-new-table-name").is_some());
    click_on(cx, "db-design-add-col");
    view.update(cx, |v, cx| {
        v.design_fill("name", "id", cx);
        v.design_fill("type", "integer", cx);
    });
    click_on(cx, "db-design-primary");
    click_on(cx, "db-design-null");
    click_on(cx, "db-design-form-apply");
    // No name yet: Create table waits, the bar says what's missing.
    assert!(cx.debug_bounds("db-design-blocked").is_some());
    view.update(cx, |v, cx| v.design_fill("table", "toy", cx));
    click_on(cx, "db-design-add-fk");
    wait_for(cx, "the tables to point to", |cx| cx.debug_bounds("db-design-fk-table-0").is_some());
    view.update(cx, |v, cx| v.design_fill("name", "", cx));
    click_on(cx, "db-design-fkcol-0");
    click_on(cx, "db-design-fk-table-0");
    wait_for(cx, "its columns", |cx| cx.debug_bounds("db-design-ref-0").is_some());
    click_on(cx, "db-design-form-apply");
    assert!(cx.debug_bounds("db-design-fk-0").is_some(), "the foreign key is listed");
    let sql = view.read_with(cx, |v, cx| v.design_statements(cx));
    assert_eq!(sql.len(), 1);
    assert!(sql[0].starts_with("CREATE TABLE \"main\".\"toy\"") && sql[0].contains("PRIMARY KEY (\"id\")") && sql[0].contains("FOREIGN KEY (\"id\") REFERENCES \"lonely\" (\"id\")"), "{sql:?}");
    view.update(cx, |v, cx| v.design_save_now(cx));
    wait_for(cx, "the table", |_| columns_of(&c, "toy") == ["id"]);
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn the_diagram_draws_the_tables_and_opens_one(cx: &mut TestAppContext) {
    let (c, dir) = sqlite("diagram", SCRIPT);
    let (view, cx) = open(cx, Open::Diagram { conn: c.id.clone(), path: vec!["main".into()] });
    wait_for(cx, "the boxes", |cx| cx.debug_bounds("db-dia-box-0").is_some() && cx.debug_bounds("db-dia-box-2").is_some());
    assert_eq!(view.read_with(cx, |v, _| v.title().0), "Diagram: main");
    // Zooming and fitting don't lose the boxes.
    click_on(cx, "db-dia-in");
    click_on(cx, "db-dia-fit");
    assert!(cx.debug_bounds("db-dia-box-0").is_some());
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn two_tables_rows_are_compared(cx: &mut TestAppContext) {
    let (c, dir) = sqlite("rows", &format!("{SCRIPT}; CREATE TABLE person2 (id INTEGER PRIMARY KEY, name TEXT, note TEXT); INSERT INTO person2 (name, note) VALUES ('Ann', 'changed'), ('Cy', 'c')"));
    let (_view, cx) = open(cx, Open::Compare { conn: c.id.clone(), path: vec!["main".into(), "person".into()], structure: false });
    wait_for(cx, "the tables to pick from", |cx| cx.debug_bounds("db-cmp-option-2").is_some());
    // The other tables, by name: lonely, person2, pet (this one isn't offered).
    click_on(cx, "db-cmp-option-1");
    wait_for(cx, "the result", |cx| cx.debug_bounds("db-cmp-rows").is_some() || cx.debug_bounds("db-cmp-error").is_some());
    assert!(cx.debug_bounds("db-cmp-rows").is_some(), "person and person2 differ: Bob is only on the left, Cy only on the right, Ann's note changed");
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn tables_without_the_same_key_are_not_compared(cx: &mut TestAppContext) {
    let (c, dir) = sqlite("nokey", &format!("{SCRIPT}; CREATE TABLE loose (a TEXT)"));
    let (_view, cx) = open(cx, Open::Compare { conn: c.id.clone(), path: vec!["main".into(), "person".into()], structure: false });
    wait_for(cx, "the tables to pick from", |cx| cx.debug_bounds("db-cmp-option-0").is_some());
    // By name: lonely, loose, pet.
    click_on(cx, "db-cmp-option-1");
    wait_for(cx, "the answer", |cx| cx.debug_bounds("db-cmp-error").is_some());
    std::fs::remove_dir_all(dir).ok();
}

#[gpui::test]
fn two_schemas_structures_are_compared(cx: &mut TestAppContext) {
    let dir_other = std::env::temp_dir().join(format!("oskl-ui-db-{}-other.db", std::process::id()));
    std::fs::remove_file(&dir_other).ok();
    let script = format!("{SCRIPT}; ATTACH DATABASE '{}' AS other; CREATE TABLE other.person (id INTEGER PRIMARY KEY, name TEXT); CREATE TABLE other.extra (id INTEGER)", dir_other.display());
    let (c, dir) = sqlite("schemas", &script);
    let (_view, cx) = open(cx, Open::Compare { conn: c.id.clone(), path: vec!["main".into()], structure: true });
    wait_for(cx, "the schemas to pick from", |cx| cx.debug_bounds("db-cmp-option-0").is_some());
    click_on(cx, "db-cmp-option-0");
    wait_for(cx, "the result", |cx| cx.debug_bounds("db-cmp-schema").is_some());
    click_on(cx, "db-cmp-make-right");
    assert!(cx.debug_bounds("db-cmp-script").is_some(), "the SQL that makes the other like this one is shown");
    std::fs::remove_dir_all(dir).ok();
    std::fs::remove_file(dir_other).ok();
}

#[gpui::test]
fn the_delete_keys_tool_draws(cx: &mut TestAppContext) {
    let mut c = Conn::new(Kind::Redis);
    c.port = 1; // nothing listens: the tool still draws
    db::save(&c, None).unwrap();
    let (view, cx) = open(cx, Open::Redis { conn: c.id.clone(), db: "0".into(), tool: RedisTool::Delete { pattern: "user:*".into() } });
    assert!(cx.debug_bounds("db-redis-pattern").is_some() && cx.debug_bounds("db-redis-find").is_some());
    assert_eq!(view.read_with(cx, |v, _| v.title().0), "Delete keys");
}

#[gpui::test]
fn monitor_warns_before_it_starts(cx: &mut TestAppContext) {
    let mut c = Conn::new(Kind::Redis);
    c.port = 1;
    db::save(&c, None).unwrap();
    let (_view, cx) = open(cx, Open::Redis { conn: c.id.clone(), db: "0".into(), tool: RedisTool::Monitor });
    assert!(cx.debug_bounds("db-redis-monitor-warning").is_some() && cx.debug_bounds("db-redis-live-start").is_some());
}
