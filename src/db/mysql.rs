//! MySQL and MariaDB (mysql_async). A script is split into statements (`sql::statements`),
//! each run alone, so each has its own result. Values come back as text.

use super::sql::{self, Column, ForeignKey, Index, Structure, split_list};
use super::{Conn, Grid, Kind, Node, NodeKind, Page, PageSpec, cell};
use anyhow::{Result, anyhow};
use mysql_async::prelude::Queryable;
use mysql_async::{Opts, OptsBuilder, SslOpts, Value};

pub type Client = mysql_async::Conn;

/// What ends a query on the server: closing the connection alone lets it run on.
pub struct Kill {
    opts: Opts,
    id: u32,
}

impl Kill {
    pub fn now(&self) {
        let (opts, id) = (self.opts.clone(), self.id);
        super::engine::runtime().spawn(async move {
            let kill = async {
                let mut c = mysql_async::Conn::new(opts).await?;
                c.query_drop(format!("KILL QUERY {id}")).await?;
                c.disconnect().await
            };
            tokio::time::timeout(std::time::Duration::from_secs(5), kill).await.ok();
        });
    }
}

const COUNT_CAP: u64 = 100_000;

pub async fn connect(conn: &Conn, secret: &str) -> Result<(Client, Kill)> {
    // Backslashes in values are escaped as the literals written here expect.
    let mut init = vec!["SET SESSION sql_mode = REPLACE(@@sql_mode, 'NO_BACKSLASH_ESCAPES', '')".to_string()];
    if conn.read_only {
        init.push("SET SESSION TRANSACTION READ ONLY".into());
    }
    let mut b = OptsBuilder::default()
        .ip_or_hostname(conn.host.clone())
        .tcp_port(conn.port)
        .user((!conn.user.is_empty()).then(|| conn.user.clone()))
        .pass((!secret.is_empty()).then(|| secret.to_string()))
        .db_name((!conn.database.is_empty()).then(|| conn.database.clone()))
        .prefer_socket(false)
        .tcp_nodelay(true)
        // UPDATE counts the rows it matched, not only those whose value changed.
        .client_found_rows(true)
        .init(init);
    if conn.tls {
        let mut ssl = SslOpts::default().with_danger_accept_invalid_certs(conn.trust_cert).with_danger_skip_domain_validation(conn.trust_cert);
        if !conn.ca_file.is_empty() {
            ssl = ssl.with_root_certs(vec![std::path::PathBuf::from(&conn.ca_file).into()]);
        }
        b = b.ssl_opts(ssl);
    }
    let opts: Opts = b.into();
    let c = tokio::time::timeout(super::engine::CONNECT_TIMEOUT, mysql_async::Conn::new(opts.clone())).await.map_err(|_| anyhow!("no answer from the server"))??;
    let kill = Kill { opts, id: c.id() };
    Ok((c, kill))
}

pub async fn version(c: &mut Client) -> Result<String> {
    let v: Option<String> = c.query_first("SELECT VERSION()").await?;
    let v = v.unwrap_or_default();
    Ok(format!("{} {v}", if v.to_lowercase().contains("mariadb") { "MariaDB" } else { "MySQL" }))
}

fn q(s: &str) -> String {
    sql::ident(Kind::MySql, s)
}

fn l(s: &str) -> String {
    sql::lit(Kind::MySql, s)
}

fn text(v: Value) -> Option<String> {
    match v {
        Value::NULL => None,
        Value::Bytes(b) => cell(match String::from_utf8(b) {
            Ok(s) => s,
            Err(e) => format!("0x{}", e.as_bytes().iter().take(super::MAX_VALUE / 2).map(|x| format!("{x:02X}")).collect::<String>()),
        }),
        other => Some(other.as_sql(true).trim_matches('\'').to_string()),
    }
}

/// Runs one statement: its rows (capped), or what it changed.
async fn run_one(c: &mut Client, sql: &str) -> Result<Grid> {
    let mut res = c.query_iter(sql).await?;
    let cols = res.columns();
    let affected = res.affected_rows();
    let Some(cols) = cols.filter(|c| !c.is_empty()) else {
        res.drop_result().await?;
        return Ok(Grid::note(if affected > 0 { format!("{affected} row{} affected", if affected == 1 { "" } else { "s" }) } else { "Done".to_string() }));
    };
    let mut g = Grid { columns: cols.iter().map(|c| c.name_str().to_string()).collect(), types: cols.iter().map(|c| format!("{:?}", c.column_type()).trim_start_matches("MYSQL_TYPE_").to_lowercase()).collect(), ..Default::default() };
    while let Some(row) = res.next().await? {
        g.push(row.unwrap().into_iter().map(text).collect());
    }
    g.note = format!("{} row{}{}", g.rows.len(), if g.rows.len() == 1 { "" } else { "s" }, if g.more { "+" } else { "" });
    Ok(g)
}

async fn rows(c: &mut Client, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
    Ok(run_one(c, sql).await?.rows)
}

pub async fn query(c: &mut Client, db: Option<&str>, text: &str) -> Result<Vec<Grid>> {
    if let Some(d) = db {
        c.query_drop(format!("USE {}", q(d))).await?;
    }
    let mut out = Vec::new();
    for r in sql::statements(Kind::MySql, text) {
        out.push(run_one(c, &text[r]).await?);
    }
    if out.is_empty() {
        out.push(Grid::note("Nothing to run"));
    }
    Ok(out)
}

pub async fn children(c: &mut Client, path: &[String]) -> Result<Vec<Node>> {
    let t = |r: &[Option<String>], i: usize| r.get(i).cloned().flatten().unwrap_or_default();
    Ok(match path {
        [] => rows(c, "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA ORDER BY SCHEMA_NAME IN ('mysql','sys','information_schema','performance_schema'), SCHEMA_NAME")
            .await?
            .into_iter()
            .map(|r| Node { label: t(&r, 0), detail: String::new(), kind: NodeKind::Database, path: vec![t(&r, 0)] })
            .collect(),
        [db] => rows(c, &format!("SELECT TABLE_NAME, TABLE_TYPE, TABLE_ROWS FROM information_schema.TABLES WHERE TABLE_SCHEMA = {} ORDER BY TABLE_NAME", l(db)))
            .await?
            .into_iter()
            .map(|r| {
                let view = t(&r, 1) == "VIEW";
                let n: u64 = t(&r, 2).parse().unwrap_or(0);
                Node { label: t(&r, 0), detail: if view { "view".into() } else if n > 0 { super::short_count(n) } else { String::new() }, kind: if view { NodeKind::View } else { NodeKind::Table }, path: vec![db.clone(), t(&r, 0)] }
            })
            .collect(),
        _ => Vec::new(),
    })
}

pub async fn page(c: &mut Client, path: &[String], spec: &PageSpec) -> Result<Page> {
    let table = sql::table_ref(Kind::MySql, path).ok_or_else(|| anyhow!("not a table"))?;
    let columns: Vec<String> = if spec.search.trim().is_empty() || spec.column.is_some() { Vec::new() } else { structure(c, path).await?.columns.into_iter().map(|c| c.name).collect() };
    let filter = sql::where_sql(Kind::MySql, &sql::search_sql(Kind::MySql, &columns, spec), spec).map_err(|e| anyhow!(e))?;
    let order = sql::order_sql(Kind::MySql, spec);
    let grid = run_one(c, &format!("SELECT * FROM {table}{filter}{order} LIMIT {} OFFSET {}", spec.limit, spec.offset)).await?;
    let n: u64 = rows(c, &format!("SELECT count(*) FROM (SELECT 1 FROM {table}{filter} LIMIT {}) x", COUNT_CAP + 1)).await?.first().and_then(|r| r[0].as_deref()?.parse().ok()).unwrap_or(0);
    Ok(Page { grid: Grid { note: String::new(), more: false, ..grid }, total: Some(n.min(COUNT_CAP)), estimate: n > COUNT_CAP })
}

pub async fn structure(c: &mut Client, path: &[String]) -> Result<Structure> {
    let [db, table] = path else { return Err(anyhow!("not a table")) };
    let at = format!("TABLE_SCHEMA = {} AND TABLE_NAME = {}", l(db), l(table));
    let mut s = Structure::default();
    for r in rows(c, &format!("SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE = 'YES', COLUMN_DEFAULT, EXTRA FROM information_schema.COLUMNS WHERE {at} ORDER BY ORDINAL_POSITION")).await? {
        s.columns.push(Column { name: r[0].clone().unwrap_or_default(), ty: r[1].clone().unwrap_or_default(), nullable: r[2].as_deref() == Some("1"), default: r[3].clone(), extra: r[4].clone().unwrap_or_default().to_lowercase() });
    }
    s.view = rows(c, &format!("SELECT TABLE_TYPE FROM information_schema.TABLES WHERE {at}")).await?.first().is_some_and(|r| r[0].as_deref() == Some("VIEW"));
    for r in rows(c, &format!("SELECT INDEX_NAME, MIN(NON_UNIQUE), GROUP_CONCAT(COLUMN_NAME ORDER BY SEQ_IN_INDEX SEPARATOR CHAR(31)) FROM information_schema.STATISTICS WHERE {at} GROUP BY INDEX_NAME ORDER BY INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME")).await? {
        let name = r[0].clone().unwrap_or_default();
        let columns = split_list(&r[2]);
        let primary = name == "PRIMARY";
        if primary {
            s.keys = columns.clone();
        }
        s.indexes.push(Index { name, columns, unique: r[1].as_deref() == Some("0"), primary });
    }
    for r in rows(c, &format!("SELECT CONSTRAINT_NAME, GROUP_CONCAT(COLUMN_NAME ORDER BY ORDINAL_POSITION SEPARATOR CHAR(31)), REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, GROUP_CONCAT(REFERENCED_COLUMN_NAME ORDER BY ORDINAL_POSITION SEPARATOR CHAR(31)) FROM information_schema.KEY_COLUMN_USAGE WHERE {at} AND REFERENCED_TABLE_NAME IS NOT NULL GROUP BY CONSTRAINT_NAME, REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME ORDER BY CONSTRAINT_NAME")).await? {
        s.fks.push(ForeignKey { name: r[0].clone().unwrap_or_default(), columns: split_list(&r[1]), table: vec![r[2].clone().unwrap_or_default(), r[3].clone().unwrap_or_default()], ref_columns: split_list(&r[4]) });
    }
    Ok(s)
}

/// Runs the statements in one transaction; each must change exactly one row, else nothing is kept.
pub async fn save_counted(c: &mut Client, statements: &[sql::Counted]) -> Result<()> {
    let mut tx = c.start_transaction(mysql_async::TxOpts::default()).await?;
    for (i, (s, want)) in statements.iter().enumerate() {
        let done = tx.query_drop(s).await;
        let n = tx.affected_rows();
        if let Err(e) = done {
            tx.rollback().await.ok();
            return Err(e.into());
        }
        if n != *want {
            tx.rollback().await.ok();
            return Err(anyhow!(sql::not_rows(i, n, *want)));
        }
    }
    tx.commit().await?;
    Ok(())
}
