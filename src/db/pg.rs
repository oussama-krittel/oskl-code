//! PostgreSQL (tokio-postgres). Queries use the simple protocol: any SQL runs as typed
//! (several statements, transactions, DDL), and values come back as text, ready to show.

use super::sql::{self, Column, ForeignKey, Index, Structure, split_list};
use super::{Conn, Grid, Kind, Node, NodeKind, Page, PageSpec, cell};
use anyhow::{Result, anyhow};
use futures::StreamExt;
use std::sync::Arc;
use std::time::Duration;
use tokio_postgres::{SimpleQueryMessage, config::SslMode};

/// A connection, and what ends a query on it when nobody waits for its answer any more.
pub struct Client {
    inner: Arc<tokio_postgres::Client>,
    tls: postgres_native_tls::MakeTlsConnector,
    /// One query at a time: a stopped one is over before the next starts.
    turn: Arc<tokio::sync::Mutex<()>>,
}

impl Client {
    pub fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }
}

/// A query being answered. Dropped before its end (Stop, the tab closed), the server is told to
/// stop it, and the connection is free once it has.
struct Running {
    turn: Option<tokio::sync::OwnedMutexGuard<()>>,
    inner: Arc<tokio_postgres::Client>,
    tls: postgres_native_tls::MakeTlsConnector,
}

impl Drop for Running {
    fn drop(&mut self) {
        let Some(turn) = self.turn.take() else { return };
        let (inner, tls) = (self.inner.clone(), self.tls.clone());
        super::engine::runtime().spawn(async move {
            tokio::time::timeout(Duration::from_secs(5), inner.cancel_token().cancel_query(tls)).await.ok();
            // Answered only after what was running ended.
            tokio::time::timeout(Duration::from_secs(10), inner.simple_query("")).await.ok();
            drop(turn);
        });
    }
}

/// Counted exactly up to this many rows; past it, "100,000+" (or the server's estimate).
const COUNT_CAP: u64 = 100_000;

/// A connection string for tokio-postgres, which knows `sslmode` disable, prefer and require
/// only; cloud providers' strings say verify-ca or verify-full. Those become require, and
/// what they ask for is returned: (certificate must be trusted, its name must match).
fn sslmode_verify(url: &str) -> (String, bool, bool) {
    let ca = url.contains("sslmode=verify-ca");
    let full = url.contains("sslmode=verify-full");
    (url.replace("sslmode=verify-ca", "sslmode=require").replace("sslmode=verify-full", "sslmode=require"), ca || full, full)
}

pub async fn connect(conn: &Conn, secret: &str, db: &str) -> Result<Client> {
    let (secret, url_verify, url_names) = if conn.use_url { sslmode_verify(secret) } else { (secret.to_string(), false, false) };
    let mut cfg: tokio_postgres::Config = if conn.use_url {
        secret.parse().map_err(|e| anyhow!("connection string: {e}"))?
    } else {
        let mut c = tokio_postgres::Config::new();
        c.host(&conn.host).port(conn.port).user(&conn.user);
        if !secret.is_empty() {
            c.password(secret);
        }
        c
    };
    if !db.is_empty() {
        cfg.dbname(db);
    }
    cfg.application_name("OSKL Code").connect_timeout(super::engine::CONNECT_TIMEOUT);
    if conn.read_only {
        cfg.options("-c default_transaction_read_only=on");
    }
    if !conn.use_url {
        cfg.ssl_mode(if conn.tls { SslMode::Require } else { SslMode::Prefer });
    }
    // Like libpq: "prefer" doesn't check the certificate; "require" does unless told to trust it.
    let check = (conn.tls && !conn.trust_cert) || url_verify;
    let names = (conn.tls && !conn.trust_cert) || url_names;
    let mut tls = native_tls::TlsConnector::builder();
    tls.danger_accept_invalid_certs(!check).danger_accept_invalid_hostnames(!names);
    if !conn.ca_file.is_empty() {
        let pem = std::fs::read(&conn.ca_file).map_err(|e| anyhow!("CA certificate file: {e}"))?;
        let cert = native_tls::Certificate::from_pem(&pem).or_else(|_| native_tls::Certificate::from_der(&pem)).map_err(|e| anyhow!("CA certificate file: {e}"))?;
        tls.add_root_certificate(cert);
    }
    let tls = tls.build()?;
    let tls = postgres_native_tls::MakeTlsConnector::new(tls);
    let (client, connection) = cfg.connect(tls.clone()).await?;
    tokio::spawn(async move {
        connection.await.ok();
    });
    Ok(Client { inner: Arc::new(client), tls, turn: Default::default() })
}

pub async fn version(c: &Client) -> Result<String> {
    let v = scalar(c, "SELECT version()").await?.unwrap_or_default();
    Ok(v.split(" on ").next().unwrap_or(&v).split(',').next().unwrap_or(&v).to_string())
}

/// `"name"`, quotes doubled.
pub fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// `'text'`, quotes doubled.
fn lit(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// A LIKE pattern finding `s` anywhere (its own % _ \ taken literally).
fn contains(s: &str) -> String {
    let esc = s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    lit(&format!("%{esc}%"))
}

/// Runs SQL and collects every statement's rows (capped) and outcome.
async fn run(c: &Client, sql: &str) -> Result<Vec<Grid>> {
    let turn = c.turn.clone().lock_owned().await;
    let mut running = Running { turn: Some(turn), inner: c.inner.clone(), tls: c.tls.clone() };
    let result = answer(&c.inner, sql).await;
    running.turn = None;
    result
}

async fn answer(c: &tokio_postgres::Client, sql: &str) -> Result<Vec<Grid>> {
    let stream = c.simple_query_raw(sql).await?;
    futures::pin_mut!(stream);
    let mut out = Vec::new();
    let mut cur: Option<Grid> = None;
    while let Some(msg) = stream.next().await {
        match msg? {
            SimpleQueryMessage::RowDescription(cols) => {
                cur = Some(Grid { columns: cols.iter().map(|c| c.name().to_string()).collect(), ..Default::default() });
            }
            SimpleQueryMessage::Row(row) => {
                if let Some(g) = cur.as_mut()
                    && g.rows.len() < super::MAX_ROWS
                {
                    g.push((0..row.len()).map(|i| row.get(i).and_then(cell)).collect());
                } else if let Some(g) = cur.as_mut() {
                    g.more = true;
                }
            }
            SimpleQueryMessage::CommandComplete(n) => match cur.take() {
                Some(mut g) => {
                    g.note = format!("{n} row{}", if n == 1 { "" } else { "s" });
                    out.push(g);
                }
                None => out.push(Grid::note(if n > 0 { format!("{n} row{} affected", if n == 1 { "" } else { "s" }) } else { "Done".to_string() })),
            },
            _ => {}
        }
    }
    if let Some(g) = cur {
        out.push(g);
    }
    Ok(out)
}

async fn scalar(c: &Client, sql: &str) -> Result<Option<String>> {
    Ok(run(c, sql).await?.into_iter().next().and_then(|g| g.rows.into_iter().next()).and_then(|r| r.into_iter().next()).flatten())
}

async fn rows(c: &Client, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
    Ok(run(c, sql).await?.into_iter().next().map(|g| g.rows).unwrap_or_default())
}

pub async fn children(c: &Client, _conn: &Conn, path: &[String]) -> Result<Vec<Node>> {
    let text = |r: &[Option<String>], i: usize| r.get(i).cloned().flatten().unwrap_or_default();
    Ok(match path {
        [] => rows(c, "SELECT datname FROM pg_database WHERE NOT datistemplate AND datallowconn ORDER BY datname")
            .await?
            .into_iter()
            .map(|r| {
                let name = text(&r, 0);
                Node { label: name.clone(), detail: String::new(), kind: NodeKind::Database, path: vec![name] }
            })
            .collect(),
        [db] => rows(
            c,
            "SELECT n.nspname, count(c.oid) FROM pg_namespace n LEFT JOIN pg_class c ON c.relnamespace = n.oid AND c.relkind IN ('r','p','v','m','f') \
             WHERE n.nspname NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema' GROUP BY n.nspname ORDER BY n.nspname = 'public' DESC, n.nspname",
        )
        .await?
        .into_iter()
        .map(|r| {
            let name = text(&r, 0);
            Node { label: name.clone(), detail: text(&r, 1), kind: NodeKind::Schema, path: vec![db.clone(), name] }
        })
        .collect(),
        [db, schema] => rows(
            c,
            &format!(
                "SELECT c.relname, c.relkind::text, c.reltuples::bigint FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = {} AND c.relkind IN ('r','p','v','m','f') ORDER BY c.relname",
                lit(schema)
            ),
        )
        .await?
        .into_iter()
        .map(|r| {
            let name = text(&r, 0);
            let view = matches!(text(&r, 1).as_str(), "v" | "m");
            let n: i64 = text(&r, 2).parse().unwrap_or(-1);
            Node {
                label: name.clone(),
                detail: if view { "view".into() } else if n > 0 { super::short_count(n as u64) } else { String::new() },
                kind: if view { NodeKind::View } else { NodeKind::Table },
                path: vec![db.clone(), schema.clone(), name],
            }
        })
        .collect(),
        _ => Vec::new(),
    })
}

pub async fn page(c: &Client, path: &[String], spec: &PageSpec) -> Result<Page> {
    let [_, schema, table] = path else { return Err(anyhow!("not a table")) };
    let from = format!("{}.{} AS t", ident(schema), ident(table));
    let search = if spec.search.trim().is_empty() {
        String::new()
    } else {
        let what = spec.column.as_deref().map(|c| format!("t.{}::text", ident(c))).unwrap_or_else(|| "t::text".into());
        format!("{what} ILIKE {} ESCAPE '\\'", contains(spec.search.trim()))
    };
    let filter = sql::where_sql(Kind::Postgres, &search, spec).map_err(|e| anyhow!(e))?;
    let order = spec.sort.as_ref().map(|(c, desc)| format!(" ORDER BY t.{} {} NULLS LAST", ident(c), if *desc { "DESC" } else { "ASC" })).unwrap_or_default();
    let mut grid = run(c, &format!("SELECT * FROM {from}{filter}{order} LIMIT {} OFFSET {}", spec.limit, spec.offset)).await?.into_iter().next().unwrap_or_default();
    // The columns' types (the simple protocol doesn't say); a failure only leaves them out.
    let q = format!("SELECT a.attname, format_type(a.atttypid, a.atttypmod) FROM pg_attribute a WHERE a.attrelid = {}::regclass AND a.attnum > 0 AND NOT a.attisdropped", lit(&format!("{}.{}", ident(schema), ident(table))));
    if let Ok(found) = rows(c, &q).await {
        let types: Vec<String> = grid.columns.iter().map(|n| found.iter().find(|r| r.first().and_then(|v| v.as_deref()) == Some(n)).and_then(|r| r.get(1)?.as_deref()).map(super::short_type).unwrap_or_default()).collect();
        grid.types = types;
    }
    // Big tables (unsearched): the server's estimate. Otherwise counted, up to COUNT_CAP.
    let estimate: i64 = if filter.is_empty() {
        scalar(c, &format!("SELECT reltuples::bigint FROM pg_class WHERE oid = {}::regclass", lit(&format!("{}.{}", ident(schema), ident(table)))))
            .await
            .ok()
            .flatten()
            .and_then(|s| s.parse().ok())
            .unwrap_or(-1)
    } else {
        -1
    };
    let (total, est) = if estimate > COUNT_CAP as i64 {
        (estimate as u64, true)
    } else {
        let n: u64 = scalar(c, &format!("SELECT count(*) FROM (SELECT 1 FROM {from}{filter} LIMIT {}) x", COUNT_CAP + 1)).await?.and_then(|s| s.parse().ok()).unwrap_or(0);
        (n.min(COUNT_CAP), n > COUNT_CAP)
    };
    Ok(Page { grid: Grid { note: String::new(), more: false, ..grid }, total: Some(total), estimate: est })
}

/// Rows a statement changed.
async fn changed(c: &tokio_postgres::Client, sql: &str) -> Result<u64> {
    let done = c.simple_query(sql).await?;
    Ok(done.iter().find_map(|m| if let SimpleQueryMessage::CommandComplete(n) = m { Some(*n) } else { None }).unwrap_or(0))
}

/// Runs the statements in one transaction; each must change exactly one row, else nothing is kept.
#[cfg(test)]
pub async fn save(c: &Client, statements: &[String]) -> Result<()> {
    save_counted(c, &sql::one_row_each(statements)).await
}

pub async fn save_counted(c: &Client, statements: &[sql::Counted]) -> Result<()> {
    let turn = c.turn.clone().lock_owned().await;
    let mut running = Running { turn: Some(turn), inner: c.inner.clone(), tls: c.tls.clone() };
    let db = &c.inner;
    db.simple_query("BEGIN").await?;
    let mut result = Ok(());
    for (i, (s, want)) in statements.iter().enumerate() {
        result = match changed(db, s).await {
            Ok(n) if n == *want => continue,
            Ok(n) => Err(anyhow!(sql::not_rows(i, n, *want))),
            Err(e) => Err(e),
        };
        break;
    }
    if result.is_ok() {
        result = db.simple_query("COMMIT").await.map(|_| ()).map_err(Into::into);
    }
    if result.is_err() {
        db.simple_query("ROLLBACK").await.ok();
    }
    running.turn = None;
    result
}

pub async fn structure(c: &Client, path: &[String]) -> Result<Structure> {
    let [_, schema, table] = path else { return Err(anyhow!("not a table")) };
    let rel = format!("{}::regclass", lit(&format!("{}.{}", ident(schema), ident(table))));
    let mut s = Structure::default();
    let cols = rows(c, &format!("SELECT a.attname, format_type(a.atttypid, a.atttypmod), NOT a.attnotnull, pg_get_expr(d.adbin, d.adrelid) FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum WHERE a.attrelid = {rel} AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum")).await?;
    s.columns = cols.into_iter().map(|r| Column { name: r[0].clone().unwrap_or_default(), ty: super::short_type(r[1].as_deref().unwrap_or("")), nullable: r[2].as_deref() == Some("t"), default: r[3].clone(), ..Default::default() }).collect();
    s.view = scalar(c, &format!("SELECT relkind::text FROM pg_class WHERE oid = {rel}")).await?.is_some_and(|k| k != "r" && k != "p");
    let names = |keys: &str, rel: &str, attrs: &str| format!("(SELECT string_agg(a.attname, chr(31) ORDER BY k.ord) FROM unnest({keys}::int2[]) WITH ORDINALITY k(attnum, ord) JOIN pg_attribute a ON a.attrelid = {rel} AND a.attnum = k.attnum{attrs})");
    for r in rows(c, &format!("SELECT i.relname, ix.indisunique, ix.indisprimary, {} FROM pg_index ix JOIN pg_class i ON i.oid = ix.indexrelid WHERE ix.indrelid = {rel} ORDER BY ix.indisprimary DESC, i.relname", names("ix.indkey", "ix.indrelid", ""))).await? {
        let (columns, primary) = (split_list(&r[3]), r[2].as_deref() == Some("t"));
        if primary {
            s.keys = columns.clone();
        }
        s.indexes.push(Index { name: r[0].clone().unwrap_or_default(), columns, unique: r[1].as_deref() == Some("t"), primary });
    }
    for r in rows(c, &format!("SELECT c.conname, {}, n.nspname, r.relname, {} FROM pg_constraint c JOIN pg_class r ON r.oid = c.confrelid JOIN pg_namespace n ON n.oid = r.relnamespace WHERE c.contype = 'f' AND c.conrelid = {rel} ORDER BY c.conname", names("c.conkey", "c.conrelid", ""), names("c.confkey", "c.confrelid", ""))).await? {
        s.fks.push(ForeignKey { name: r[0].clone().unwrap_or_default(), columns: split_list(&r[1]), table: vec![path[0].clone(), r[2].clone().unwrap_or_default(), r[3].clone().unwrap_or_default()], ref_columns: split_list(&r[4]) });
    }
    Ok(s)
}

pub async fn query(c: &Client, text: &str) -> Result<Vec<Grid>> {
    if text.trim().is_empty() {
        return Ok(vec![Grid::note("Nothing to run")]);
    }
    run(c, text).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_modes_of_a_connection_string_connect() {
        let url = "postgres://u:p@db.example.com:5432/app?sslmode=verify-full";
        assert!(url.parse::<tokio_postgres::Config>().is_err(), "the driver itself refuses it");
        let (fixed, verify, names) = sslmode_verify(url);
        assert_eq!((verify, names), (true, true));
        assert_eq!(fixed.parse::<tokio_postgres::Config>().unwrap().get_ssl_mode(), SslMode::Require);
        let (fixed, verify, names) = sslmode_verify("postgres://u@h/app?sslmode=verify-ca&connect_timeout=3");
        assert_eq!((verify, names), (true, false), "verify-ca checks the certificate, not the name");
        assert!(fixed.parse::<tokio_postgres::Config>().is_ok());
        assert_eq!(sslmode_verify("postgres://u@h/app?sslmode=require").1, false);
    }

    /// Run by hand against a throwaway server, like the next one.
    #[test]
    fn rows_are_edited_and_the_structure_is_read() {
        use super::super::sql::{self, Change};
        let Ok(url) = std::env::var("OSKL_TEST_PG") else { return };
        let kind = super::super::Kind::Postgres;
        let mut conn = Conn::new(kind);
        conn.use_url = true;
        super::super::engine::runtime().block_on(async {
            let c = connect(&conn, &url, "").await.unwrap();
            query(&c, "DROP TABLE IF EXISTS kid, par; CREATE TABLE par (id serial PRIMARY KEY, \"Na me\" text, data jsonb, at timestamptz, ok boolean, n numeric); CREATE TABLE kid (a int, b uuid, par int REFERENCES par(id), PRIMARY KEY (a, b)); CREATE INDEX kid_par ON kid(par); INSERT INTO par VALUES (default, 'one', '{\"k\":1}', '2026-01-02 03:04:05+00', true, 1.50), (default, 'two', null, null, null, null)").await.unwrap();
            let path: Vec<String> = ["postgres", "public", "par"].map(String::from).into();
            let st = structure(&c, &path).await.unwrap();
            assert_eq!((st.keys.as_slice(), st.columns.len(), st.view), (&["id".to_string()][..], 6, false));
            let kid = structure(&c, &["postgres", "public", "kid"].map(String::from)).await.unwrap();
            assert_eq!(kid.keys, ["a", "b"]);
            assert_eq!((kid.fks[0].table.last().unwrap().as_str(), kid.fks[0].ref_columns.clone()), ("par", vec!["id".to_string()]));
            assert!(kid.indexes.iter().any(|i| i.name == "kid_par"));

            let all = || async { page(&c, &path, &PageSpec { limit: 50, sort: Some(("id".into(), false)), ..Default::default() }).await.unwrap().grid };
            let first = all().await.rows[0].clone();
            let table = sql::table_ref(kind, &path).unwrap();
            let make = |ch: &[Change]| ch.iter().map(|x| sql::statement(kind, &table, x)).collect::<Vec<_>>();
            let key = |v: &str| vec![("id".to_string(), Some(v.to_string()))];
            // Every type, written as it's shown, and the ones a careless quote breaks.
            let names = all().await.columns;
            let set: Vec<_> = names.iter().zip(&first).skip(1).map(|(n, v)| (n.clone(), v.clone())).collect();
            let odd = "it's \\ \"q\"; DROP TABLE par; --";
            save(&c, &make(&[
                Change::Update { key: key("2"), set },
                Change::Update { key: key("1"), set: vec![("Na me".into(), Some(odd.into())), ("ok".into(), None)] },
                Change::Insert { values: vec![("Na me".into(), Some("three".into()))] },
                Change::Insert { values: vec![] },
            ])).await.unwrap();
            let g = all().await;
            assert_eq!(g.rows.len(), 4);
            assert_eq!(g.rows[1][1..], first[1..]);
            assert_eq!((g.rows[0][1].as_deref(), g.rows[0][4].as_deref()), (Some(odd), None));
            // One row that isn't there: nothing of the rest is saved, and the connection still works.
            let e = save(&c, &make(&[Change::Delete { key: key("1") }, Change::Delete { key: key("99") }])).await;
            assert!(e.is_err() && all().await.rows.len() == 4);
            assert!(save(&c, &make(&[Change::Delete { key: key("1") }, Change::Update { key: key("2"), set: vec![("n".into(), Some("x".into()))] }])).await.is_err());
            assert_eq!(all().await.rows.len(), 4);
            save(&c, &make(&[Change::Delete { key: key("1") }])).await.unwrap();
            assert_eq!(all().await.rows.len(), 3);
            // The WHERE box.
            let cond = sql::condition(kind, "Na me", sql::Op::Contains, &Some("thr".into()));
            let p = page(&c, &path, &PageSpec { limit: 50, filter: cond, ..Default::default() }).await.unwrap();
            assert_eq!(p.grid.rows.len(), 1);
            query(&c, "DROP TABLE kid, par").await.unwrap();
        });
    }

    /// Run by hand against a throwaway server (OSKL_TEST_PG): the DDL of `db::ddl` changes a table in one transaction.
    #[test]
    fn structure_changes_run_in_one_transaction() {
        use super::super::ddl::{self, Edit};
        let Ok(url) = std::env::var("OSKL_TEST_PG") else { return };
        let mut conn = Conn::new(super::super::Kind::Postgres);
        conn.use_url = true;
        super::super::engine::runtime().block_on(async {
            let c = connect(&conn, &url, "").await.unwrap();
            query(&c, "DROP TABLE IF EXISTS ddl_kid, ddl_par; CREATE TABLE ddl_par (id serial PRIMARY KEY, name varchar(20), note text DEFAULT 'x'); CREATE TABLE ddl_kid (id int, par int); CREATE INDEX ddl_par_name ON ddl_par (name); INSERT INTO ddl_par (name) VALUES ('Ann')").await.unwrap();
            let path: Vec<String> = ["postgres", "public", "ddl_par"].map(String::from).into();
            let st = structure(&c, &path).await.unwrap();
            let col = |name: &str, ty: &str, nullable: bool, default: Option<&str>| Column { name: name.into(), ty: ty.into(), nullable, default: default.map(String::from), ..Default::default() };
            let edits = vec![
                Edit::DropIndex("ddl_par_name".into()),
                Edit::DropColumn("note".into()),
                Edit::Alter { from: "name".into(), to: col("title", "varchar(40)", false, Some("'n'")) },
                Edit::AddColumn { column: col("age", "integer", true, Some("7")), primary: false },
                Edit::AddIndex { name: "ddl_par_title".into(), columns: vec!["title".into()], unique: true },
            ];
            let plan = ddl::plan(Kind::Postgres, &path, &st, &edits);
            let counted: Vec<_> = plan.statements.iter().map(|s| (s.clone(), 0)).collect();
            save_counted(&c, &counted).await.unwrap();
            let after = structure(&c, &path).await.unwrap();
            assert_eq!(after.columns.iter().map(|c| (c.name.as_str(), c.ty.as_str(), c.nullable)).collect::<Vec<_>>(), [("id", "integer", false), ("title", "varchar(40)", false), ("age", "integer", true)]);
            assert!(after.indexes.iter().any(|i| i.name == "ddl_par_title" && i.unique) && !after.indexes.iter().any(|i| i.name == "ddl_par_name"));
            // A foreign key on the other table, then a statement that fails: the transaction is undone.
            let kid: Vec<String> = ["postgres", "public", "ddl_kid"].map(String::from).into();
            let fk = Edit::AddFk(super::super::sql::ForeignKey { name: "ddl_fk".into(), columns: vec!["par".into()], table: path.clone(), ref_columns: vec!["id".into()] });
            let plan = ddl::plan(Kind::Postgres, &kid, &structure(&c, &kid).await.unwrap(), &[fk]);
            save_counted(&c, &plan.statements.iter().map(|s| (s.clone(), 0)).collect::<Vec<_>>()).await.unwrap();
            assert_eq!(structure(&c, &kid).await.unwrap().fks.len(), 1);
            let bad = [("ALTER TABLE \"public\".\"ddl_kid\" ADD COLUMN \"x\" int".to_string(), 0), ("ALTER TABLE \"public\".\"ddl_nope\" ADD COLUMN \"y\" int".to_string(), 0)];
            assert!(save_counted(&c, &bad).await.is_err());
            assert_eq!(structure(&c, &kid).await.unwrap().columns.len(), 2, "the first statement was undone");
            // A new table.
            let mut fresh = Structure::default();
            fresh.columns = vec![col("id", "serial", false, None), col("who", "integer", true, None)];
            fresh.keys = vec!["id".into()];
            let made = ddl::create_table(Kind::Postgres, &["postgres".into(), "public".into()], "ddl_new", &fresh);
            save_counted(&c, &made.statements.iter().map(|s| (s.clone(), 0)).collect::<Vec<_>>()).await.unwrap();
            assert_eq!(structure(&c, &["postgres", "public", "ddl_new"].map(String::from)).await.unwrap().keys, ["id"]);
            query(&c, "DROP TABLE ddl_new, ddl_kid, ddl_par").await.unwrap();
        });
    }

    /// Run by hand against a throwaway server: OSKL_TEST_PG=postgres://… cargo test stopping
    #[test]
    fn stopping_a_query_ends_it_on_the_server() {
        let Ok(url) = std::env::var("OSKL_TEST_PG") else { return };
        let mut conn = Conn::new(super::super::Kind::Postgres);
        conn.use_url = true;
        super::super::engine::runtime().block_on(async {
            let c = connect(&conn, &url, "").await.unwrap();
            let watch = connect(&conn, &url, "").await.unwrap();
            tokio::time::timeout(Duration::from_millis(500), query(&c, "SELECT pg_sleep(30)")).await.unwrap_err();
            let t = std::time::Instant::now();
            assert_eq!(scalar(&c, "SELECT 'next'").await.unwrap().as_deref(), Some("next"));
            assert!(t.elapsed() < Duration::from_secs(3), "the next one doesn't wait: {:?}", t.elapsed());
            let left = scalar(&watch, "SELECT count(*) FROM pg_stat_activity WHERE state = 'active' AND query LIKE '%pg_sleep(30)%' AND pid <> pg_backend_pid()").await.unwrap();
            assert_eq!(left.as_deref(), Some("0"), "nothing left running");
        });
    }
}
