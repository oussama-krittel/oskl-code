//! SQLite (rusqlite, with its own SQLite built in). A file; "databases" are the file's `main`
//! and what it attached. Calls block, so the engine runs them on a blocking thread, and Stop
//! interrupts the running statement.

use super::sql::{self, Column, ForeignKey, Index, Structure};
use super::{Conn, Grid, Kind, Node, NodeKind, Page, PageSpec, cell};
use anyhow::{Result, anyhow};
use rusqlite::{Connection, InterruptHandle, OpenFlags, types::ValueRef};
use std::sync::Mutex;

const COUNT_CAP: u64 = 100_000;

pub struct Db {
    conn: Mutex<Connection>,
    pub interrupt: InterruptHandle,
}

pub fn open(conn: &Conn) -> Result<Db> {
    open_file(&conn.database, conn.read_only)
}

fn open_file(path: &str, read_only: bool) -> Result<Db> {
    if path.trim().is_empty() {
        return Err(anyhow!("Choose the database file"));
    }
    let flags = if read_only { OpenFlags::SQLITE_OPEN_READ_ONLY } else { OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE };
    let c = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(Db { interrupt: c.get_interrupt_handle(), conn: Mutex::new(c) })
}

fn lock(db: &Db) -> std::sync::MutexGuard<'_, Connection> {
    db.conn.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn version(db: &Db) -> Result<String> {
    let v: String = lock(db).query_row("SELECT sqlite_version()", [], |r| r.get(0))?;
    Ok(format!("SQLite {v}"))
}

fn text(v: ValueRef) -> Option<String> {
    match v {
        ValueRef::Null => None,
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(f.to_string()),
        ValueRef::Text(t) => cell(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Some(format!("x'{}'", b.iter().take(super::MAX_VALUE / 2).map(|x| format!("{x:02X}")).collect::<String>() + if b.len() > super::MAX_VALUE / 2 { "…" } else { "" })),
    }
}

/// Runs one statement: its rows (capped) or what it changed.
fn run_one(c: &Connection, sql: &str) -> Result<Grid> {
    let mut stmt = c.prepare(sql)?;
    let n = stmt.column_count();
    if n == 0 {
        let rows = stmt.execute([])?;
        return Ok(Grid::note(if rows > 0 { format!("{rows} row{} affected", if rows == 1 { "" } else { "s" }) } else { "Done".to_string() }));
    }
    let columns: Vec<String> = stmt.column_names().into_iter().map(str::to_string).collect();
    let mut g = Grid { columns, ..Default::default() };
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if !g.push((0..n).map(|i| r.get_ref(i).map(text)).collect::<Result<_, _>>()?) {
            break;
        }
    }
    g.note = format!("{} row{}{}", g.rows.len(), if g.rows.len() == 1 { "" } else { "s" }, if g.more { "+" } else { "" });
    Ok(g)
}

fn rows(c: &Connection, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
    Ok(run_one(c, sql)?.rows)
}

fn q(s: &str) -> String {
    sql::ident(Kind::Sqlite, s)
}

pub fn query(db: &Db, text: &str) -> Result<Vec<Grid>> {
    let c = lock(db);
    let mut out = Vec::new();
    for r in sql::statements(Kind::Sqlite, text) {
        out.push(run_one(&c, &text[r])?);
    }
    if out.is_empty() {
        out.push(Grid::note("Nothing to run"));
    }
    Ok(out)
}

pub fn children(db: &Db, path: &[String]) -> Result<Vec<Node>> {
    let c = lock(db);
    Ok(match path {
        [] => rows(&c, "PRAGMA database_list")?
            .into_iter()
            .filter_map(|r| r.get(1).cloned().flatten())
            .map(|name| Node { label: name.clone(), detail: String::new(), kind: NodeKind::Database, path: vec![name] })
            .collect(),
        [d] => rows(&c, &format!("SELECT name, type FROM {}.sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name", q(d)))?
            .into_iter()
            .map(|r| {
                let name = r[0].clone().unwrap_or_default();
                let view = r[1].as_deref() == Some("view");
                Node { label: name.clone(), detail: if view { "view".into() } else { String::new() }, kind: if view { NodeKind::View } else { NodeKind::Table }, path: vec![d.clone(), name] }
            })
            .collect(),
        _ => Vec::new(),
    })
}

fn column_names(c: &Connection, db: &str, table: &str) -> Result<Vec<String>> {
    Ok(rows(c, &format!("PRAGMA {}.table_info({})", q(db), sql::lit(Kind::Sqlite, table)))?.into_iter().filter_map(|r| r.get(1).cloned().flatten()).collect())
}

pub fn page(db: &Db, path: &[String], spec: &PageSpec) -> Result<Page> {
    let c = lock(db);
    let table = sql::table_ref(Kind::Sqlite, path).ok_or_else(|| anyhow!("not a table"))?;
    let columns = if spec.search.trim().is_empty() || spec.column.is_some() { Vec::new() } else { column_names(&c, &path[0], &path[1])? };
    let filter = sql::where_sql(Kind::Sqlite, &sql::search_sql(Kind::Sqlite, &columns, spec), spec).map_err(|e| anyhow!(e))?;
    let order = sql::order_sql(Kind::Sqlite, spec);
    let grid = run_one(&c, &format!("SELECT * FROM {table}{filter}{order} LIMIT {} OFFSET {}", spec.limit, spec.offset))?;
    let n: u64 = rows(&c, &format!("SELECT count(*) FROM (SELECT 1 FROM {table}{filter} LIMIT {})", COUNT_CAP + 1))?.first().and_then(|r| r[0].as_deref()?.parse().ok()).unwrap_or(0);
    Ok(Page { grid: Grid { note: String::new(), more: false, ..grid }, total: Some(n.min(COUNT_CAP)), estimate: n > COUNT_CAP })
}

pub fn structure(db: &Db, path: &[String]) -> Result<Structure> {
    let c = lock(db);
    let [d, t] = path else { return Err(anyhow!("not a table")) };
    let (dq, tl) = (q(d), sql::lit(Kind::Sqlite, t));
    let mut s = Structure::default();
    let mut pk: Vec<(i64, String)> = Vec::new();
    for r in rows(&c, &format!("PRAGMA {dq}.table_info({tl})"))? {
        let name = r[1].clone().unwrap_or_default();
        let ord: i64 = r[5].as_deref().and_then(|v| v.parse().ok()).unwrap_or(0);
        if ord > 0 {
            pk.push((ord, name.clone()));
        }
        s.columns.push(Column { name, ty: r[2].clone().unwrap_or_default().to_lowercase(), nullable: r[3].as_deref() != Some("1"), default: r[4].clone(), ..Default::default() });
    }
    pk.sort();
    s.keys = pk.into_iter().map(|(_, n)| n).collect();
    s.view = rows(&c, &format!("SELECT type FROM {dq}.sqlite_master WHERE name = {tl}"))?.first().is_some_and(|r| r[0].as_deref() == Some("view"));
    // One foreign key spans several rows (one per column).
    let mut fks: Vec<(String, ForeignKey)> = Vec::new();
    for r in rows(&c, &format!("PRAGMA {dq}.foreign_key_list({tl})"))? {
        let (id, to_table) = (r[0].clone().unwrap_or_default(), r[2].clone().unwrap_or_default());
        let (from, to) = (r[3].clone().unwrap_or_default(), r[4].clone().unwrap_or_default());
        match fks.iter_mut().find(|(i, _)| *i == id) {
            Some((_, f)) => {
                f.columns.push(from);
                f.ref_columns.push(to);
            }
            None => fks.push((id.clone(), ForeignKey { name: format!("fk {id}"), columns: vec![from], table: vec![d.clone(), to_table], ref_columns: vec![to] })),
        }
    }
    s.fks = fks.into_iter().map(|(_, f)| f).collect();
    for r in rows(&c, &format!("PRAGMA {dq}.index_list({tl})"))? {
        let name = r[1].clone().unwrap_or_default();
        let cols = rows(&c, &format!("PRAGMA {dq}.index_info({})", sql::lit(Kind::Sqlite, &name)))?.into_iter().filter_map(|r| r[2].clone()).collect();
        s.indexes.push(Index { name, columns: cols, unique: r[2].as_deref() == Some("1"), primary: r[3].as_deref() == Some("pk") });
    }
    Ok(s)
}

/// Runs the statements in one transaction; each must change exactly one row, else nothing is kept.
#[cfg(test)]
pub fn save(db: &Db, statements: &[String]) -> Result<()> {
    save_counted(db, &sql::one_row_each(statements))
}

pub fn save_counted(db: &Db, statements: &[sql::Counted]) -> Result<()> {
    let mut c = lock(db);
    let tx = c.transaction()?;
    for (i, (s, want)) in statements.iter().enumerate() {
        let n = tx.execute(s, [])? as u64;
        if n != *want {
            return Err(anyhow!(sql::not_rows(i, n, *want)));
        }
    }
    tx.commit()?;
    Ok(())
}

/// Runs DDL in one transaction (SQLite has transactional DDL). Not counted like row changes are:
/// `execute` reports the rows the last INSERT, UPDATE or DELETE changed, even after a statement that changes none.
pub fn alter(db: &Db, statements: &[String]) -> Result<()> {
    let mut c = lock(db);
    let tx = c.transaction()?;
    for s in statements {
        tx.execute_batch(s)?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::sql::{Cells, Change};
    use super::*;

    fn cells(v: &[(&str, Option<&str>)]) -> Cells {
        v.iter().map(|(c, v)| (c.to_string(), v.map(str::to_string))).collect()
    }

    /// The DDL of `db::ddl` on a real file: columns added, renamed and dropped, an index, a new table with a foreign key.
    #[test]
    fn structure_changes_run_on_a_real_file() {
        use crate::db::ddl::{self, Edit};
        let dir = std::env::temp_dir().join(format!("oskl-sqlite-ddl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = open_file(dir.join("d.db").to_str().unwrap(), false).unwrap();
        query(&db, "CREATE TABLE person (id INTEGER PRIMARY KEY, name TEXT, note TEXT); CREATE INDEX person_name ON person (name); INSERT INTO person (name, note) VALUES ('Ann', 'x')").unwrap();
        let path: Vec<String> = vec!["main".into(), "person".into()];
        let st = structure(&db, &path).unwrap();
        let col = |name: &str, ty: &str, nullable: bool, default: Option<&str>| Column { name: name.into(), ty: ty.into(), nullable, default: default.map(String::from), ..Default::default() };
        let edits = vec![
            Edit::DropIndex("person_name".into()),
            Edit::DropColumn("note".into()),
            Edit::Alter { from: "name".into(), to: col("title", "text", true, None) },
            Edit::AddColumn { column: col("age", "integer", false, Some("0")), primary: false },
            Edit::AddIndex { name: "person_title".into(), columns: vec!["title".into()], unique: true },
        ];
        let plan = ddl::plan(Kind::Sqlite, &path, &st, &edits);
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        alter(&db, &plan.statements).unwrap();
        let after = structure(&db, &path).unwrap();
        assert_eq!(after.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["id", "title", "age"]);
        assert_eq!(after.indexes.iter().map(|i| (i.name.as_str(), i.unique)).collect::<Vec<_>>(), [("person_title", true)]);
        assert_eq!(rows(&lock(&db), "SELECT title, age FROM person").unwrap(), vec![vec![Some("Ann".into()), Some("0".into())]], "the rows keep their values");
        // A failing statement undoes the ones before it.
        let bad = ["ALTER TABLE \"person\" ADD COLUMN \"extra\" text".to_string(), "ALTER TABLE \"nope\" ADD COLUMN \"x\" text".to_string()];
        assert!(alter(&db, &bad).is_err());
        assert_eq!(structure(&db, &path).unwrap().columns.len(), 3, "nothing was kept");
        // A new table with a primary key, a foreign key and an index.
        let mut fresh = Structure::default();
        fresh.columns = vec![col("id", "integer", false, None), col("owner", "integer", true, None)];
        fresh.keys = vec!["id".into()];
        fresh.fks = vec![ForeignKey { name: "fk_owner".into(), columns: vec!["owner".into()], table: vec!["main".into(), "person".into()], ref_columns: vec!["id".into()] }];
        fresh.indexes = vec![Index { name: "pet_owner".into(), columns: vec!["owner".into()], unique: false, primary: false }];
        let made = ddl::create_table(Kind::Sqlite, &["main".into()], "pet", &fresh);
        alter(&db, &made.statements).unwrap();
        let pet = structure(&db, &["main".into(), "pet".into()]).unwrap();
        assert_eq!((pet.keys.clone(), pet.fks[0].table.last().cloned(), pet.indexes.iter().any(|i| i.name == "pet_owner")), (vec!["id".to_string()], Some("person".to_string()), true));
        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_sqlite_file_is_browsed_edited_and_rolled_back() {
        let dir = std::env::temp_dir().join(format!("oskl-sqlite-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.db");
        let db = open_file(file.to_str().unwrap(), false).unwrap();
        let r = query(&db, "CREATE TABLE person (id INTEGER PRIMARY KEY, name TEXT NOT NULL, note TEXT); CREATE TABLE pet (id INTEGER PRIMARY KEY, owner INTEGER REFERENCES person(id)); INSERT INTO person (name) VALUES ('Ann; the first'), ('Bob'); SELECT * FROM person; CREATE VIEW v AS SELECT 1 AS one").unwrap();
        assert_eq!((r.len(), r[2].note.as_str(), r[3].rows.len()), (5, "2 rows affected", 2));
        let names: Vec<_> = children(&db, &["main".into()]).unwrap().into_iter().map(|n| (n.label, n.kind)).collect();
        assert_eq!(names, [("person".into(), NodeKind::Table), ("pet".into(), NodeKind::Table), ("v".into(), NodeKind::View)]);
        let path: Vec<String> = vec!["main".into(), "person".into()];
        let p = page(&db, &path, &PageSpec { limit: 10, search: "ann".into(), filter: "id < 5".into(), ..Default::default() }).unwrap();
        assert_eq!((p.grid.rows.len(), p.total), (1, Some(1)));
        let s = structure(&db, &path).unwrap();
        assert_eq!((s.keys.as_slice(), s.columns.len(), s.columns[1].nullable), (["id".to_string()].as_slice(), 3, false));
        assert_eq!(structure(&db, &["main".into(), "pet".into()]).unwrap().fks[0].table, ["main", "person"]);
        assert!(structure(&db, &["main".into(), "v".into()]).unwrap().view);

        let table = sql::table_ref(Kind::Sqlite, &path).unwrap();
        let st = |c: Change| sql::statement(Kind::Sqlite, &table, &c);
        // An edit, a NULL, an insert and a delete: saved together.
        save(&db, &[
            st(Change::Update { key: cells(&[("id", Some("1"))]), set: cells(&[("name", Some("Ann O'Neil")), ("note", None)]) }),
            st(Change::Insert { values: cells(&[("name", Some("Cy"))]) }),
            st(Change::Delete { key: cells(&[("id", Some("2"))]) }),
        ])
        .unwrap();
        let now = rows(&lock(&db), "SELECT id, name, note FROM person ORDER BY id").unwrap();
        assert_eq!(now, vec![vec![Some("1".into()), Some("Ann O'Neil".into()), None], vec![Some("3".into()), Some("Cy".into()), None]]);
        // The second statement matches no row: the first is undone too.
        let e = save(&db, &[st(Change::Update { key: cells(&[("id", Some("1"))]), set: cells(&[("name", Some("changed"))]) }), st(Change::Delete { key: cells(&[("id", Some("99"))]) })]).unwrap_err();
        assert!(e.to_string().contains("Statement 2 changed 0 rows"), "{e}");
        assert_eq!(rows(&lock(&db), "SELECT name FROM person WHERE id = 1").unwrap()[0][0].as_deref(), Some("Ann O'Neil"));
        // An error inside the script (a NOT NULL) rolls back too.
        assert!(save(&db, &[st(Change::Update { key: cells(&[("id", Some("1"))]), set: cells(&[("name", Some("x"))]) }), st(Change::Insert { values: cells(&[("note", Some("no name"))]) })]).is_err());
        assert_eq!(rows(&lock(&db), "SELECT name FROM person WHERE id = 1").unwrap()[0][0].as_deref(), Some("Ann O'Neil"));
        drop(db);
        // Read-only: refuses a write.
        let ro = open_file(file.to_str().unwrap(), true).unwrap();
        assert!(query(&ro, "DELETE FROM person").is_err());
        assert_eq!(query(&ro, "SELECT count(*) FROM person").unwrap()[0].rows[0][0].as_deref(), Some("2"));
        drop(ro);
        std::fs::remove_dir_all(&dir).ok();
    }
}
