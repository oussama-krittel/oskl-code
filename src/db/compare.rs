//! Comparing two tables' rows (same primary key) and two schemas' structures. The comparing is pure
//! (and tested); reading the rows and the structures goes through the engine.

use super::sql::{self, Structure};
use super::{Conn, Grid, Kind, NodeKind, Scope, engine};
use anyhow::{Result, anyhow};
use std::collections::HashMap;

/// The most rows read from each table; past it the comparison covers the first ones (by key).
pub const MAX_COMPARE_ROWS: usize = 20_000;
/// Rows a statement reads.
const PAGE: usize = 1000;

type Cells = Vec<Option<String>>;

/// A row on both sides whose values differ: the two rows (over the compared columns) and which columns differ.
#[derive(Clone, Debug, PartialEq)]
pub struct Changed {
    pub left: Cells,
    pub right: Cells,
    pub cols: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowDiff {
    /// The columns both tables have, in the left table's order: what is compared and shown.
    pub columns: Vec<String>,
    pub only_left: Vec<Cells>,
    pub only_right: Vec<Cells>,
    pub changed: Vec<Changed>,
    pub same: usize,
    /// Columns only one side has (not compared).
    pub left_only_columns: Vec<String>,
    pub right_only_columns: Vec<String>,
}

impl RowDiff {
    pub fn is_alike(&self) -> bool {
        self.only_left.is_empty() && self.only_right.is_empty() && self.changed.is_empty()
    }
}

/// Compares two sets of rows by `key` (columns both have): the rows only one has, the rows both
/// have that differ in a column, and how many are the same.
pub fn compare_rows(left: &Grid, right: &Grid, key: &[String]) -> Result<RowDiff, String> {
    let pos = |g: &Grid, c: &str| g.columns.iter().position(|x| x == c);
    let mut d = RowDiff::default();
    // (left index, right index) of each compared column.
    let both: Vec<(usize, usize)> = left
        .columns
        .iter()
        .enumerate()
        .filter_map(|(i, c)| pos(right, c).map(|j| (i, j)))
        .collect();
    d.columns = both.iter().map(|(i, _)| left.columns[*i].clone()).collect();
    d.left_only_columns = left.columns.iter().filter(|c| pos(right, c).is_none()).cloned().collect();
    d.right_only_columns = right.columns.iter().filter(|c| pos(left, c).is_none()).cloned().collect();
    if key.is_empty() {
        return Err("There is no primary key to match rows by".into());
    }
    let key_at: Vec<(usize, usize)> = key.iter().map(|k| pos(left, k).zip(pos(right, k)).ok_or_else(|| format!("Both tables need the column {k}"))).collect::<Result<_, _>>()?;
    let pick = |row: &Cells, at: &[(usize, usize)], side: bool| -> Cells { at.iter().map(|(l, r)| row.get(if side { *l } else { *r }).cloned().flatten()).collect() };
    let mut right_by_key: HashMap<Cells, usize> = HashMap::new();
    for (i, r) in right.rows.iter().enumerate() {
        right_by_key.entry(pick(r, &key_at, false)).or_insert(i);
    }
    let mut seen = vec![false; right.rows.len()];
    for l in &left.rows {
        let lrow: Cells = both.iter().map(|(i, _)| l.get(*i).cloned().flatten()).collect();
        match right_by_key.get(&pick(l, &key_at, true)) {
            None => d.only_left.push(lrow),
            Some(&j) => {
                seen[j] = true;
                let rrow: Cells = both.iter().map(|(_, j2)| right.rows[j].get(*j2).cloned().flatten()).collect();
                let cols: Vec<usize> = (0..lrow.len()).filter(|c| lrow[*c] != rrow[*c]).collect();
                if cols.is_empty() {
                    d.same += 1;
                } else {
                    d.changed.push(Changed { left: lrow, right: rrow, cols });
                }
            }
        }
    }
    for (j, r) in right.rows.iter().enumerate() {
        if !seen[j] {
            d.only_right.push(both.iter().map(|(_, j2)| r.get(*j2).cloned().flatten()).collect());
        }
    }
    Ok(d)
}

/// The primary keys must be the same columns (in any order); the left's order is what's used.
pub fn same_key(left: &Structure, right: &Structure) -> Result<Vec<String>, String> {
    if left.keys.is_empty() {
        return Err("The table has no primary key, so its rows can't be matched".into());
    }
    let mut a = left.keys.clone();
    let mut b = right.keys.clone();
    a.sort();
    b.sort();
    if a != b {
        let show = |k: &[String]| if k.is_empty() { "none".to_string() } else { k.join(", ") };
        return Err(format!("The primary keys differ: ({}) and ({})", show(&left.keys), show(&right.keys)));
    }
    Ok(left.keys.clone())
}

/// The statement for a page of rows ordered by the key.
pub fn page_sql(kind: Kind, table: &str, key: &[String], offset: usize, limit: usize) -> String {
    let order = key.iter().map(|k| sql::ident(kind, k)).collect::<Vec<_>>().join(", ");
    match kind {
        Kind::SqlServer => format!("SELECT * FROM {table} ORDER BY {order} OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY"),
        _ => format!("SELECT * FROM {table} ORDER BY {order} LIMIT {limit} OFFSET {offset}"),
    }
}

fn scope_of(kind: Kind, path: &[String]) -> Scope {
    match kind {
        Kind::Postgres | Kind::SqlServer | Kind::MySql => Scope { database: path.first().cloned(), collection: None },
        _ => Scope::default(),
    }
}

/// The rows of a table in key order, up to `MAX_COMPARE_ROWS` (and whether there were more).
pub async fn fetch(conn: Conn, path: Vec<String>, key: Vec<String>) -> Result<(Grid, bool)> {
    let table = sql::table_ref(conn.kind, &path).ok_or_else(|| anyhow!("not a table"))?;
    let mut all = Grid::default();
    loop {
        let text = page_sql(conn.kind, &table, &key, all.rows.len(), PAGE);
        let page = engine::query(conn.clone(), scope_of(conn.kind, &path), text).await?.into_iter().next().unwrap_or_default();
        let n = page.rows.len();
        if all.columns.is_empty() {
            all.columns = page.columns;
        }
        all.rows.extend(page.rows);
        if n < PAGE {
            return Ok((all, false));
        }
        if all.rows.len() > MAX_COMPARE_ROWS {
            all.rows.truncate(MAX_COMPARE_ROWS);
            return Ok((all, true));
        }
    }
}

// ---------------------------------------------------------------- structure

/// What differs for one table (in both schemas): the lines say so, `+` and `−` as seen from the right schema.
#[derive(Clone, Debug, PartialEq)]
pub struct TableDiff {
    pub name: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SchemaDiff {
    pub only_left: Vec<String>,
    pub only_right: Vec<String>,
    pub changed: Vec<TableDiff>,
    pub same: usize,
}

impl SchemaDiff {
    pub fn is_alike(&self) -> bool {
        self.only_left.is_empty() && self.only_right.is_empty() && self.changed.is_empty()
    }
}

fn shown(kind: Kind, c: &sql::Column) -> String {
    format!("{} {}{}{}", c.name, c.ty, if c.nullable { "" } else { " not null" }, super::ddl::default_sql(kind, c).map(|d| format!(" default {d}")).unwrap_or_default())
}

/// How the tables differ, table by table: columns, indexes and foreign keys. `+` the right has it
/// and the left doesn't, `−` the left has it and the right doesn't, `~` both have it, differently.
pub fn compare_schemas(kind: Kind, left: &[(String, Structure)], right: &[(String, Structure)]) -> SchemaDiff {
    let mut d = SchemaDiff::default();
    for (name, l) in left {
        let Some((_, r)) = right.iter().find(|(n, _)| n == name) else {
            d.only_left.push(name.clone());
            continue;
        };
        let mut lines = Vec::new();
        for c in &l.columns {
            match r.columns.iter().find(|x| x.name == c.name) {
                None => lines.push(format!("− column {}", shown(kind, c))),
                Some(x) if shown(kind, c).to_lowercase() != shown(kind, x).to_lowercase() => lines.push(format!("~ column {}  →  {}", shown(kind, c), shown(kind, x))),
                _ => {}
            }
        }
        lines.extend(r.columns.iter().filter(|x| !l.columns.iter().any(|c| c.name == x.name)).map(|x| format!("+ column {}", shown(kind, x))));
        let index = |i: &sql::Index| format!("{}{} ({})", if i.unique { "unique " } else { "" }, i.name, i.columns.join(", "));
        for i in l.indexes.iter().filter(|i| !i.primary) {
            match r.indexes.iter().find(|x| x.name == i.name) {
                None => lines.push(format!("− index {}", index(i))),
                Some(x) if x.columns != i.columns || x.unique != i.unique => lines.push(format!("~ index {}  →  {}", index(i), index(x))),
                _ => {}
            }
        }
        lines.extend(r.indexes.iter().filter(|x| !x.primary && !l.indexes.iter().any(|i| i.name == x.name)).map(|x| format!("+ index {}", index(x))));
        if l.keys != r.keys {
            lines.push(format!("~ primary key ({})  →  ({})", l.keys.join(", "), r.keys.join(", ")));
        }
        let fk = |f: &sql::ForeignKey| format!("{} ({}) → {} ({})", f.name, f.columns.join(", "), f.table.last().cloned().unwrap_or_default(), f.ref_columns.join(", "));
        for f in &l.fks {
            match r.fks.iter().find(|x| x.name == f.name) {
                None => lines.push(format!("− foreign key {}", fk(f))),
                Some(x) if fk(x) != fk(f) => lines.push(format!("~ foreign key {}  →  {}", fk(f), fk(x))),
                _ => {}
            }
        }
        lines.extend(r.fks.iter().filter(|x| !l.fks.iter().any(|f| f.name == x.name)).map(|x| format!("+ foreign key {}", fk(x))));
        if lines.is_empty() {
            d.same += 1;
        } else {
            d.changed.push(TableDiff { name: name.clone(), lines });
        }
    }
    d.only_right = right.iter().filter(|(n, _)| !left.iter().any(|(m, _)| m == n)).map(|(n, _)| n.clone()).collect();
    d
}

/// The tables of the schema at `path` with their structures (views left out).
pub async fn load_schema(conn: Conn, path: Vec<String>) -> Result<Vec<(String, Structure)>> {
    let tables: Vec<_> = engine::children(conn.clone(), path).await?.into_iter().filter(|n| n.kind == NodeKind::Table).take(400).collect();
    let mut out = Vec::new();
    for t in tables {
        out.push((t.label, engine::structure(conn.clone(), t.path).await?));
    }
    Ok(out)
}

const SYSTEM: [&str; 9] = ["information_schema", "pg_catalog", "mysql", "sys", "performance_schema", "master", "tempdb", "model", "msdb"];

/// Where tables are in a connection, to pick from: PostgreSQL's and SQL Server's schemas (the
/// first 12 databases), MySQL's and SQLite's databases.
pub async fn schemas(conn: Conn) -> Result<Vec<Vec<String>>> {
    let dbs: Vec<_> = engine::children(conn.clone(), vec![]).await?.into_iter().filter(|d| !SYSTEM.contains(&d.label.as_str())).take(12).collect();
    if matches!(conn.kind, Kind::MySql | Kind::Sqlite) {
        return Ok(dbs.into_iter().map(|d| d.path).collect());
    }
    let mut out = Vec::new();
    for d in dbs {
        for s in engine::children(conn.clone(), d.path).await? {
            if s.kind == NodeKind::Schema && !SYSTEM.contains(&s.label.as_str()) {
                out.push(s.path);
            }
        }
    }
    Ok(out)
}

/// Every table of a connection, to pick from (what `schemas` covers, up to 2000).
pub async fn tables(conn: Conn) -> Result<Vec<Vec<String>>> {
    let mut out = Vec::new();
    for s in schemas(conn.clone()).await? {
        for n in engine::children(conn.clone(), s).await? {
            if n.kind == NodeKind::Table {
                out.push(n.path);
            }
        }
        if out.len() >= 2000 {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::sql::{Column, ForeignKey, Index};
    use super::*;

    fn grid(cols: &[&str], rows: &[&[Option<&str>]]) -> Grid {
        Grid { columns: cols.iter().map(|c| c.to_string()).collect(), rows: rows.iter().map(|r| r.iter().map(|v| v.map(String::from)).collect()).collect(), ..Default::default() }
    }

    #[test]
    fn rows_are_matched_by_key() {
        let l = grid(&["id", "name", "n", "extra"], &[&[Some("1"), Some("a"), Some("5"), None], &[Some("2"), Some("b"), None, None], &[Some("3"), Some("c"), Some("7"), None]]);
        // Another order of columns; 2 changed to NULL → a value, 3 gone, 4 new.
        let r = grid(&["n", "name", "id", "other"], &[&[Some("5"), Some("a"), Some("1"), None], &[Some("9"), Some("b"), Some("2"), None], &[Some("1"), Some("d"), Some("4"), None]]);
        let d = compare_rows(&l, &r, &["id".to_string()]).unwrap();
        assert_eq!(d.columns, ["id", "name", "n"]);
        assert_eq!((d.left_only_columns.clone(), d.right_only_columns.clone()), (vec!["extra".to_string()], vec!["other".to_string()]));
        assert_eq!(d.same, 1);
        assert_eq!(d.only_left, [vec![Some("3".into()), Some("c".into()), Some("7".into())]]);
        assert_eq!(d.only_right, [vec![Some("4".into()), Some("d".into()), Some("1".into())]]);
        assert_eq!(d.changed.len(), 1);
        assert_eq!((d.changed[0].cols.clone(), d.changed[0].left[2].clone(), d.changed[0].right[2].clone()), (vec![2], None, Some("9".into())), "NULL and a value differ");
        assert!(!d.is_alike());
        assert!(compare_rows(&l, &l, &["id".into()]).unwrap().is_alike());
        // A key on two columns; one that isn't there.
        let two = compare_rows(&l, &r, &["id".into(), "name".into()]).unwrap();
        assert_eq!(two.changed.len(), 1);
        assert!(compare_rows(&l, &r, &["nope".into()]).is_err() && compare_rows(&l, &r, &[]).is_err());
    }

    #[test]
    fn primary_keys_must_match() {
        let a = Structure { keys: vec!["a".into(), "b".into()], ..Default::default() };
        let b = Structure { keys: vec!["b".into(), "a".into()], ..Default::default() };
        assert_eq!(same_key(&a, &b).unwrap(), ["a", "b"]);
        assert!(same_key(&a, &Structure { keys: vec!["a".into()], ..Default::default() }).unwrap_err().contains("(a, b) and (a)"));
        assert!(same_key(&Structure::default(), &a).is_err());
    }

    #[test]
    fn pages_are_ordered_by_the_key() {
        let k = vec!["a".to_string(), "b".to_string()];
        assert_eq!(page_sql(Kind::Postgres, "\"t\"", &k, 2000, 1000), "SELECT * FROM \"t\" ORDER BY \"a\", \"b\" LIMIT 1000 OFFSET 2000");
        assert_eq!(page_sql(Kind::SqlServer, "[d].[s].[t]", &k, 0, 1000), "SELECT * FROM [d].[s].[t] ORDER BY [a], [b] OFFSET 0 ROWS FETCH NEXT 1000 ROWS ONLY");
        assert!(page_sql(Kind::MySql, "`t`", &k, 0, 5).contains("ORDER BY `a`, `b` LIMIT 5 OFFSET 0"));
    }

    #[test]
    fn schemas_are_compared_table_by_table() {
        let col = |n: &str, t: &str| Column { name: n.into(), ty: t.into(), nullable: true, ..Default::default() };
        let t1 = Structure {
            columns: vec![col("id", "int"), col("a", "text"), col("old", "int")],
            keys: vec!["id".into()],
            indexes: vec![Index { name: "ix".into(), columns: vec!["a".into()], unique: false, primary: false }, Index { name: "pk".into(), columns: vec!["id".into()], unique: true, primary: true }],
            fks: vec![ForeignKey { name: "fk".into(), columns: vec!["a".into()], table: vec!["db".into(), "o".into()], ref_columns: vec!["id".into()] }],
            ..Default::default()
        };
        let mut t2 = t1.clone();
        t2.columns[1].ty = "varchar(9)".into();
        t2.columns.remove(2);
        t2.columns.push(col("new", "int"));
        t2.indexes[0].unique = true;
        t2.fks.clear();
        let left = vec![("t".to_string(), t1.clone()), ("same".to_string(), t1.clone()), ("gone".to_string(), t1.clone())];
        let right = vec![("t".to_string(), t2), ("same".to_string(), t1), ("fresh".to_string(), Structure::default())];
        let d = compare_schemas(Kind::Postgres, &left, &right);
        assert_eq!((d.only_left.clone(), d.only_right.clone(), d.same), (vec!["gone".to_string()], vec!["fresh".to_string()], 1));
        assert_eq!(
            d.changed[0].lines,
            ["~ column a text  →  a varchar(9)", "− column old int", "+ column new int", "~ index ix (a)  →  unique ix (a)", "− foreign key fk (a) → o (id)"]
        );
        assert!(compare_schemas(Kind::Postgres, &left, &left).is_alike());
    }
}
