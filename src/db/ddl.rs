//! Changing a table's structure: the edits waiting in the Structure tab become the DDL of each
//! engine. Pure: the statements are built here (and tested), `engine::alter` runs them.

use super::sql::{Column, ForeignKey, Index, Structure, ident, lit, table_ref};
use super::Kind;

/// One change to a table, kept until Save.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// A new column; `primary` only matters in a new table.
    AddColumn { column: Column, primary: bool },
    /// An existing column, renamed or given another type, nullability or default.
    Alter { from: String, to: Column },
    DropColumn(String),
    AddIndex { name: String, columns: Vec<String>, unique: bool },
    DropIndex(String),
    AddFk(ForeignKey),
    DropFk(String),
}

/// What the edits do on an engine.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub statements: Vec<String>,
    /// What this engine can't do in place (the table would have to be rebuilt), in words. Save waits while there are any.
    pub blocked: Vec<String>,
    /// What to know before saving.
    pub notes: Vec<String>,
}

/// Whether the engine undoes DDL that fails halfway (MySQL commits each statement as it goes).
pub fn transactional(kind: Kind) -> bool {
    kind != Kind::MySql
}

/// The table's name (without its database) as the statements write it: the engines' own
/// forms of it (SQLite and SQL Server pick the database with a name or a `USE`).
fn table_name(kind: Kind, path: &[String]) -> Option<String> {
    match (kind, path) {
        (Kind::Postgres, [_, s, t]) | (Kind::SqlServer, [_, s, t]) => Some(format!("{}.{}", ident(kind, s), ident(kind, t))),
        (Kind::MySql, [d, t]) => Some(format!("{}.{}", ident(kind, d), ident(kind, t))),
        (Kind::Sqlite, [_, t]) => Some(ident(kind, t)),
        _ => None,
    }
}

/// The table a foreign key points to, as REFERENCES writes it.
fn ref_name(kind: Kind, path: &[String]) -> String {
    match (kind, path) {
        (Kind::Postgres | Kind::SqlServer, [_, s, t]) => format!("{}.{}", ident(kind, s), ident(kind, t)),
        (_, p) => p.iter().skip(if kind == Kind::MySql { 0 } else { p.len().saturating_sub(1) }).map(|x| ident(kind, x)).collect::<Vec<_>>().join("."),
    }
}

fn names(kind: Kind, cols: &[String]) -> String {
    cols.iter().map(|c| ident(kind, c)).collect::<Vec<_>>().join(", ")
}

/// A default the user typed, as the engine can take it (SQLite wants anything but a literal in parentheses).
fn written_default(kind: Kind, d: &str) -> String {
    let d = d.trim();
    let literal = d.starts_with(['(', '\'', '"']) || d.parse::<f64>().is_ok() || ["null", "true", "false", "current_timestamp", "current_date", "current_time"].contains(&d.to_lowercase().as_str());
    if kind == Kind::Sqlite && !literal { format!("({d})") } else { d.to_string() }
}

/// A column's default as SQL (what the form shows and what a changed column is compared with):
/// MySQL's information schema gives a text default without its quotes.
pub fn default_sql(kind: Kind, c: &Column) -> Option<String> {
    let d = c.default.as_deref()?;
    if kind != Kind::MySql {
        return Some(d.to_string());
    }
    let up = d.to_uppercase();
    let plain = d.parse::<f64>().is_ok() || up == "NULL" || up.starts_with("CURRENT_") || d.contains('(') || d.starts_with('\'');
    Some(if plain { d.to_string() } else { lit(kind, d) })
}

/// `name type [NOT NULL] [DEFAULT …]` as the engine writes a column.
fn column_def(kind: Kind, c: &Column) -> String {
    let mut s = format!("{} {}", ident(kind, &c.name), c.ty.trim());
    match kind {
        Kind::MySql | Kind::SqlServer => s.push_str(if c.nullable { " NULL" } else { " NOT NULL" }),
        _ if !c.nullable => s.push_str(" NOT NULL"),
        _ => {}
    }
    if let Some(d) = c.default.as_deref().filter(|d| !d.trim().is_empty()) {
        s.push_str(&format!(" DEFAULT {}", written_default(kind, d)));
    }
    if kind == Kind::MySql {
        if c.extra.contains("auto_increment") {
            s.push_str(" AUTO_INCREMENT");
        }
        if let Some(i) = c.extra.find("on update ") {
            s.push_str(&format!(" ON UPDATE {}", c.extra[i + 10..].to_uppercase()));
        }
    }
    s
}

/// SQL Server: drops the default of a column (it has a constraint with a name of its own, which a
/// column can't be dropped or given another default without).
fn drop_default_mssql(table: &str, column: &str) -> String {
    format!(
        "DECLARE @dc sysname = (SELECT dc.name FROM sys.default_constraints dc JOIN sys.columns c ON c.object_id = dc.parent_object_id AND c.column_id = dc.parent_column_id WHERE dc.parent_object_id = OBJECT_ID({}) AND c.name = {}); IF @dc IS NOT NULL BEGIN DECLARE @q nvarchar(max) = N'ALTER TABLE ' + {} + N' DROP CONSTRAINT ' + QUOTENAME(@dc); EXEC sp_executesql @q; END",
        lit(Kind::SqlServer, table),
        lit(Kind::SqlServer, column),
        lit(Kind::SqlServer, table)
    )
}

fn same_type(a: &str, b: &str) -> bool {
    let n = |s: &str| s.to_lowercase().split_whitespace().collect::<Vec<_>>().join("");
    n(a) == n(b)
}

fn rebuild(what: &str) -> String {
    format!("SQLite can't {what} in place: the table has to be rebuilt (a new table made, the rows copied, the old one dropped, the new one renamed). That isn't done here.")
}

/// The statements for `edits` on the table at `path`, whose structure is `st`.
pub fn plan(kind: Kind, path: &[String], st: &Structure, edits: &[Edit]) -> Plan {
    let mut p = Plan::default();
    let Some(t) = table_name(kind, path) else {
        p.blocked.push("Not a table of this connection".into());
        return p;
    };
    // The table written for sp_rename and the default helper: schema.table.
    let mssql_table = format!("{}.{}", ident(kind, path.get(1).map_or("dbo", |s| s)), ident(kind, path.last().map_or("", |s| s)));
    if kind == Kind::SqlServer {
        p.statements.push(format!("USE {}", ident(kind, &path[0])));
    }
    let old = |name: &str| st.columns.iter().find(|c| c.name == name);
    let mut out = |s: String| p.statements.push(s);
    let mut blocked: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    // Foreign keys and indexes first (a column they use may go), then columns.
    for e in edits {
        if let Edit::DropFk(n) = e {
            match kind {
                Kind::Sqlite => blocked.push(rebuild(&format!("drop the foreign key {n}"))),
                Kind::MySql => out(format!("ALTER TABLE {t} DROP FOREIGN KEY {}", ident(kind, n))),
                _ => out(format!("ALTER TABLE {t} DROP CONSTRAINT {}", ident(kind, n))),
            }
        }
    }
    for e in edits {
        if let Edit::DropIndex(n) = e {
            out(match kind {
                Kind::Postgres => format!("DROP INDEX {}.{}", ident(kind, &path[1]), ident(kind, n)),
                Kind::Sqlite => format!("DROP INDEX {}.{}", ident(kind, &path[0]), ident(kind, n)),
                _ => format!("DROP INDEX {} ON {t}", ident(kind, n)),
            });
        }
    }
    for e in edits {
        if let Edit::DropColumn(c) = e {
            if kind == Kind::SqlServer {
                out(drop_default_mssql(&mssql_table, c));
            }
            out(format!("ALTER TABLE {t} DROP COLUMN {}", ident(kind, c)));
        }
    }
    for e in edits {
        let Edit::Alter { from, to } = e else { continue };
        let Some(was) = old(from) else { continue };
        let (ty, null, def) = (!same_type(&was.ty, &to.ty), was.nullable != to.nullable, default_sql(kind, was).map(|d| d.trim().to_string()) != to.default.clone().map(|d| d.trim().to_string()).filter(|d| !d.is_empty()));
        let (f, n) = (ident(kind, from), ident(kind, &to.name));
        match kind {
            Kind::Postgres => {
                if ty {
                    out(format!("ALTER TABLE {t} ALTER COLUMN {f} TYPE {} USING {f}::{}", to.ty.trim(), to.ty.trim()));
                }
                if null {
                    out(format!("ALTER TABLE {t} ALTER COLUMN {f} {} NOT NULL", if to.nullable { "DROP" } else { "SET" }));
                }
                if def {
                    out(match to.default.as_deref().filter(|d| !d.trim().is_empty()) {
                        Some(d) => format!("ALTER TABLE {t} ALTER COLUMN {f} SET DEFAULT {}", d.trim()),
                        None => format!("ALTER TABLE {t} ALTER COLUMN {f} DROP DEFAULT"),
                    });
                }
                if from != &to.name {
                    out(format!("ALTER TABLE {t} RENAME COLUMN {f} TO {n}"));
                }
            }
            Kind::MySql => {
                if from != &to.name {
                    out(format!("ALTER TABLE {t} CHANGE COLUMN {f} {}", column_def(kind, to)));
                } else if ty || null || def {
                    out(format!("ALTER TABLE {t} MODIFY COLUMN {}", column_def(kind, to)));
                }
                if ty || null || def || from != &to.name {
                    notes.push("MySQL writes the column's whole definition again: a character set, collation or comment it has isn't kept.".into());
                }
            }
            Kind::SqlServer => {
                if ty || null {
                    out(format!("ALTER TABLE {t} ALTER COLUMN {f} {} {}", to.ty.trim(), if to.nullable { "NULL" } else { "NOT NULL" }));
                }
                if def {
                    out(drop_default_mssql(&mssql_table, from));
                    if let Some(d) = to.default.as_deref().filter(|d| !d.trim().is_empty()) {
                        out(format!("ALTER TABLE {t} ADD DEFAULT {} FOR {f}", d.trim()));
                    }
                }
                if from != &to.name {
                    out(format!("EXEC sp_rename {}, {}, 'COLUMN'", lit(kind, &format!("{mssql_table}.{f}")), lit(kind, &to.name)));
                }
            }
            Kind::Sqlite => {
                if ty || null || def {
                    blocked.push(rebuild(&format!("change {}'s type, NOT NULL or default", from)));
                } else if from != &to.name {
                    out(format!("ALTER TABLE {t} RENAME COLUMN {f} TO {n}"));
                }
            }
            _ => {}
        }
    }
    for e in edits {
        let Edit::AddColumn { column: c, .. } = e else { continue };
        if c.name.trim().is_empty() || c.ty.trim().is_empty() && kind != Kind::Sqlite {
            blocked.push("A column needs a name and a type".into());
            continue;
        }
        if kind == Kind::Sqlite && !c.nullable && c.default.as_deref().is_none_or(|d| d.trim().is_empty()) {
            blocked.push(format!("SQLite adds a NOT NULL column only with a default ({})", c.name));
            continue;
        }
        out(match kind {
            Kind::SqlServer => format!("ALTER TABLE {t} ADD {}", column_def(kind, c)),
            _ => format!("ALTER TABLE {t} ADD COLUMN {}", column_def(kind, c)),
        });
    }
    for e in edits {
        if let Edit::AddIndex { name, columns, unique } = e {
            if columns.is_empty() || name.trim().is_empty() {
                blocked.push("An index needs a name and columns".into());
                continue;
            }
            let on = if kind == Kind::Sqlite { format!("{}.{}", ident(kind, &path[0]), ident(kind, name)) } else { ident(kind, name) };
            let table = if kind == Kind::Sqlite { ident(kind, path.last().map_or("", |s| s)) } else { t.clone() };
            out(format!("CREATE {}INDEX {on} ON {table} ({})", if *unique { "UNIQUE " } else { "" }, names(kind, columns)));
        }
    }
    for e in edits {
        if let Edit::AddFk(f) = e {
            if f.columns.is_empty() || f.columns.len() != f.ref_columns.len() || f.table.is_empty() {
                blocked.push("A foreign key needs a table and as many referenced columns as columns".into());
            } else if kind == Kind::Sqlite {
                blocked.push(rebuild(&format!("add the foreign key {}", f.name)));
            } else {
                out(format!("ALTER TABLE {t} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})", ident(kind, &f.name), names(kind, &f.columns), ref_name(kind, &f.table), names(kind, &f.ref_columns)));
            }
        }
    }
    notes.dedup();
    if !transactional(kind) && p.statements.len() > 1 {
        notes.push("MySQL commits each statement as it runs: if one fails, the ones before it stay.".into());
    }
    p.blocked = blocked;
    p.notes = notes;
    p
}

/// The structure the edits lead to.
pub fn apply(st: &Structure, edits: &[Edit]) -> Structure {
    let mut s = st.clone();
    for e in edits {
        match e {
            Edit::AddColumn { column, primary } => {
                s.columns.push(column.clone());
                if *primary {
                    s.keys.push(column.name.clone());
                }
            }
            Edit::Alter { from, to } => {
                if let Some(c) = s.columns.iter_mut().find(|c| c.name == *from) {
                    *c = to.clone();
                }
                let rename = |v: &mut Vec<String>| v.iter_mut().filter(|x| *x == from).for_each(|x| *x = to.name.clone());
                rename(&mut s.keys);
                s.indexes.iter_mut().for_each(|i| rename(&mut i.columns));
                s.fks.iter_mut().for_each(|f| rename(&mut f.columns));
            }
            Edit::DropColumn(c) => {
                s.columns.retain(|x| x.name != *c);
                s.keys.retain(|x| x != c);
            }
            Edit::AddIndex { name, columns, unique } => s.indexes.push(Index { name: name.clone(), columns: columns.clone(), unique: *unique, primary: false }),
            Edit::DropIndex(n) => s.indexes.retain(|i| i.name != *n),
            Edit::AddFk(f) => s.fks.push(f.clone()),
            Edit::DropFk(n) => s.fks.retain(|f| f.name != *n),
        }
    }
    s
}

/// A name for a new index or foreign key: `ix_table_a_b`.
pub fn auto_name(prefix: &str, table: &str, cols: &[String]) -> String {
    let mut n = format!("{prefix}_{table}_{}", cols.join("_"));
    n.retain(|c| c.is_alphanumeric() || c == '_');
    n.chars().take(60).collect()
}

/// The statements that make the table `name` in the schema at `schema`, as `st` describes it
/// (its primary key, foreign keys and indexes with it).
pub fn create_table(kind: Kind, schema: &[String], name: &str, st: &Structure) -> Plan {
    let mut p = Plan::default();
    let mut path = schema.to_vec();
    path.push(name.to_string());
    let Some(t) = table_ref(kind, &path) else {
        p.blocked.push("Not a schema of this connection".into());
        return p;
    };
    if name.trim().is_empty() || st.columns.is_empty() {
        p.blocked.push("A table needs a name and a column".into());
        return p;
    }
    if st.columns.iter().any(|c| c.name.trim().is_empty() || c.ty.trim().is_empty() && kind != Kind::Sqlite) {
        p.blocked.push("Every column needs a name and a type".into());
        return p;
    }
    let mut lines: Vec<String> = st.columns.iter().map(|c| format!("  {}", column_def(kind, c))).collect();
    if !st.keys.is_empty() {
        lines.push(format!("  PRIMARY KEY ({})", names(kind, &st.keys)));
    }
    for f in &st.fks {
        if f.columns.is_empty() || f.columns.len() != f.ref_columns.len() || f.table.is_empty() {
            p.blocked.push("A foreign key needs a table and as many referenced columns as columns".into());
            continue;
        }
        lines.push(format!("  CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})", ident(kind, &f.name), names(kind, &f.columns), ref_name(kind, &f.table), names(kind, &f.ref_columns)));
    }
    if kind == Kind::SqlServer {
        p.statements.push(format!("USE {}", ident(kind, &schema[0])));
    }
    p.statements.push(format!("CREATE TABLE {t} (\n{}\n)", lines.join(",\n")));
    for i in st.indexes.iter().filter(|i| !i.primary) {
        if i.columns.is_empty() {
            continue;
        }
        let on = if kind == Kind::Sqlite { format!("{}.{}", ident(kind, &schema[0]), ident(kind, &i.name)) } else { ident(kind, &i.name) };
        let table = if kind == Kind::Sqlite { ident(kind, name) } else { t.clone() };
        p.statements.push(format!("CREATE {}INDEX {on} ON {table} ({})", if i.unique { "UNIQUE " } else { "" }, names(kind, &i.columns)));
    }
    p
}

/// What turns `current` into `wanted` (both a table's structure), as edits. Primary keys aren't compared.
pub fn edits_between(kind: Kind, current: &Structure, wanted: &Structure) -> Vec<Edit> {
    let mut e = Vec::new();
    for f in &current.fks {
        if !wanted.fks.iter().any(|w| same_fk(f, w)) {
            e.push(Edit::DropFk(f.name.clone()));
        }
    }
    for i in current.indexes.iter().filter(|i| !i.primary) {
        if !wanted.indexes.iter().any(|w| !w.primary && w.name == i.name && w.columns == i.columns && w.unique == i.unique) {
            e.push(Edit::DropIndex(i.name.clone()));
        }
    }
    for c in &current.columns {
        if !wanted.columns.iter().any(|w| w.name == c.name) {
            e.push(Edit::DropColumn(c.name.clone()));
        }
    }
    for w in &wanted.columns {
        match current.columns.iter().find(|c| c.name == w.name) {
            None => e.push(Edit::AddColumn { column: w.clone(), primary: false }),
            Some(c) if !same_type(&c.ty, &w.ty) || c.nullable != w.nullable || default_sql(kind, c) != default_sql(kind, w) => {
                // `to` as the wanted column says it (its default written as SQL), with the current column's extras.
                let mut to = w.clone();
                to.default = default_sql(kind, w);
                e.push(Edit::Alter { from: c.name.clone(), to });
            }
            _ => {}
        }
    }
    for i in wanted.indexes.iter().filter(|i| !i.primary) {
        if !current.indexes.iter().any(|c| !c.primary && c.name == i.name && c.columns == i.columns && c.unique == i.unique) {
            e.push(Edit::AddIndex { name: i.name.clone(), columns: i.columns.clone(), unique: i.unique });
        }
    }
    for f in &wanted.fks {
        if !current.fks.iter().any(|c| same_fk(c, f)) {
            e.push(Edit::AddFk(f.clone()));
        }
    }
    e
}

/// Two foreign keys that do the same: the same name, columns and target (by table name).
fn same_fk(a: &ForeignKey, b: &ForeignKey) -> bool {
    a.name == b.name && a.columns == b.columns && a.ref_columns == b.ref_columns && a.table.last() == b.table.last()
}

/// The statements that make the tables of the schema at `target` (`current`) like `wanted`: new
/// tables created, changed ones altered, and the ones `wanted` doesn't have dropped (last).
pub fn migrate(kind: Kind, target: &[String], current: &[(String, Structure)], wanted: &[(String, Structure)]) -> Plan {
    let mut p = Plan::default();
    let mut drops = Vec::new();
    for (name, w) in wanted {
        // Foreign keys inside the schema point to the target's own tables.
        let mut w = w.clone();
        for f in &mut w.fks {
            if wanted.iter().any(|(n, _)| Some(n) == f.table.last()) {
                f.table = target.iter().cloned().chain(f.table.last().cloned()).collect();
            }
        }
        match current.iter().find(|(n, _)| n == name) {
            None => {
                let c = create_table(kind, target, name, &w);
                p.statements.extend(c.statements);
                p.blocked.extend(c.blocked);
            }
            Some((_, c)) => {
                let edits = edits_between(kind, c, &w);
                if edits.is_empty() {
                    continue;
                }
                let mut path = target.to_vec();
                path.push(name.clone());
                let one = plan(kind, &path, c, &edits);
                p.statements.extend(one.statements);
                p.blocked.extend(one.blocked.into_iter().map(|b| format!("{name}: {b}")));
                p.notes.extend(one.notes);
            }
        }
    }
    for (name, _) in current {
        if !wanted.iter().any(|(n, _)| n == name) {
            let mut path = target.to_vec();
            path.push(name.clone());
            if let Some(t) = table_ref(kind, &path) {
                drops.push(format!("DROP TABLE {t}"));
            }
        }
    }
    p.statements.extend(drops);
    // One `USE` (SQL Server) is enough.
    let mut used = false;
    p.statements.retain(|s| !s.starts_with("USE ") || !std::mem::replace(&mut used, true));
    p.notes.sort();
    p.notes.dedup();
    p
}

/// The plan as a script.
pub fn script(statements: &[String]) -> String {
    statements.iter().map(|s| format!("{s};")).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(name: &str, ty: &str, nullable: bool, default: Option<&str>) -> Column {
        Column { name: name.into(), ty: ty.into(), nullable, default: default.map(String::from), ..Default::default() }
    }

    fn base() -> Structure {
        Structure {
            columns: vec![col("id", "integer", false, None), col("name", "varchar(40)", true, None), col("note", "text", true, Some("'x'"))],
            keys: vec!["id".into()],
            indexes: vec![Index { name: "t_pkey".into(), columns: vec!["id".into()], unique: true, primary: true }, Index { name: "ix_name".into(), columns: vec!["name".into()], unique: false, primary: false }],
            fks: vec![ForeignKey { name: "fk_o".into(), columns: vec!["id".into()], table: vec!["db".into(), "public".into(), "o".into()], ref_columns: vec!["id".into()] }],
            ..Default::default()
        }
    }

    fn path(kind: Kind) -> Vec<String> {
        match kind {
            Kind::Postgres | Kind::SqlServer => vec!["db".into(), "public".into(), "t".into()],
            _ => vec!["db".into(), "t".into()],
        }
    }

    fn all_edits() -> Vec<Edit> {
        vec![
            Edit::DropFk("fk_o".into()),
            Edit::DropIndex("ix_name".into()),
            Edit::DropColumn("note".into()),
            Edit::Alter { from: "name".into(), to: col("title", "varchar(80)", false, Some("'n'")) },
            Edit::AddColumn { column: col("age", "int", true, None), primary: false },
            Edit::AddIndex { name: "ix_age".into(), columns: vec!["age".into(), "title".into()], unique: true },
            Edit::AddFk(ForeignKey { name: "fk_p".into(), columns: vec!["age".into()], table: vec!["db".into(), "public".into(), "p".into()], ref_columns: vec!["id".into()] }),
        ]
    }

    #[test]
    fn postgres_ddl() {
        let p = plan(Kind::Postgres, &path(Kind::Postgres), &base(), &all_edits());
        assert_eq!(
            p.statements,
            [
                "ALTER TABLE \"public\".\"t\" DROP CONSTRAINT \"fk_o\"",
                "DROP INDEX \"public\".\"ix_name\"",
                "ALTER TABLE \"public\".\"t\" DROP COLUMN \"note\"",
                "ALTER TABLE \"public\".\"t\" ALTER COLUMN \"name\" TYPE varchar(80) USING \"name\"::varchar(80)",
                "ALTER TABLE \"public\".\"t\" ALTER COLUMN \"name\" SET NOT NULL",
                "ALTER TABLE \"public\".\"t\" ALTER COLUMN \"name\" SET DEFAULT 'n'",
                "ALTER TABLE \"public\".\"t\" RENAME COLUMN \"name\" TO \"title\"",
                "ALTER TABLE \"public\".\"t\" ADD COLUMN \"age\" int",
                "CREATE UNIQUE INDEX \"ix_age\" ON \"public\".\"t\" (\"age\", \"title\")",
                "ALTER TABLE \"public\".\"t\" ADD CONSTRAINT \"fk_p\" FOREIGN KEY (\"age\") REFERENCES \"public\".\"p\" (\"id\")",
            ]
        );
        assert!(p.blocked.is_empty() && p.notes.is_empty());
        let drop_default = plan(Kind::Postgres, &path(Kind::Postgres), &base(), &[Edit::Alter { from: "note".into(), to: col("note", "text", true, None) }]);
        assert_eq!(drop_default.statements, ["ALTER TABLE \"public\".\"t\" ALTER COLUMN \"note\" DROP DEFAULT"]);
        let same = plan(Kind::Postgres, &path(Kind::Postgres), &base(), &[Edit::Alter { from: "note".into(), to: col("note", "TEXT", true, Some("'x'")) }]);
        assert!(same.statements.is_empty(), "nothing changed, nothing to run");
    }

    #[test]
    fn mysql_ddl() {
        let mut st = base();
        st.columns[0].extra = "auto_increment".into();
        st.columns[2].default = Some("x".into());
        let edits = vec![
            Edit::DropFk("fk_o".into()),
            Edit::DropIndex("ix_name".into()),
            Edit::Alter { from: "id".into(), to: col("id", "bigint", false, None) },
            Edit::Alter { from: "name".into(), to: col("title", "varchar(80)", false, Some("'n'")) },
            Edit::Alter { from: "note".into(), to: col("note", "text", true, Some("'x'")) },
            Edit::AddColumn { column: col("age", "int", true, Some("0")), primary: false },
            Edit::AddFk(ForeignKey { name: "fk_p".into(), columns: vec!["age".into()], table: vec!["db".into(), "p".into()], ref_columns: vec!["id".into()] }),
        ];
        let mut with_extra = edits.clone();
        with_extra[2] = Edit::Alter { from: "id".into(), to: Column { extra: "auto_increment".into(), ..col("id", "bigint", false, None) } };
        let p = plan(Kind::MySql, &path(Kind::MySql), &st, &with_extra);
        assert_eq!(
            p.statements,
            [
                "ALTER TABLE `db`.`t` DROP FOREIGN KEY `fk_o`",
                "DROP INDEX `ix_name` ON `db`.`t`",
                "ALTER TABLE `db`.`t` MODIFY COLUMN `id` bigint NOT NULL AUTO_INCREMENT",
                "ALTER TABLE `db`.`t` CHANGE COLUMN `name` `title` varchar(80) NOT NULL DEFAULT 'n'",
                "ALTER TABLE `db`.`t` ADD COLUMN `age` int NULL DEFAULT 0",
                "ALTER TABLE `db`.`t` ADD CONSTRAINT `fk_p` FOREIGN KEY (`age`) REFERENCES `db`.`p` (`id`)",
            ],
            "a text default MySQL reports without quotes is the same as one written with them"
        );
        assert!(p.notes.iter().any(|n| n.contains("commits each statement")) && p.notes.iter().any(|n| n.contains("whole definition")));
        assert!(!transactional(Kind::MySql) && transactional(Kind::Postgres) && transactional(Kind::SqlServer) && transactional(Kind::Sqlite));
        assert_eq!(default_sql(Kind::MySql, &col("a", "t", true, Some("it's"))).as_deref(), Some("'it''s'"));
        assert_eq!(default_sql(Kind::MySql, &col("a", "t", true, Some("CURRENT_TIMESTAMP"))).as_deref(), Some("CURRENT_TIMESTAMP"));
    }

    #[test]
    fn sql_server_ddl() {
        let p = plan(Kind::SqlServer, &path(Kind::SqlServer), &base(), &all_edits());
        let s = &p.statements;
        assert_eq!(s[0], "USE [db]");
        assert_eq!(s[1], "ALTER TABLE [public].[t] DROP CONSTRAINT [fk_o]");
        assert_eq!(s[2], "DROP INDEX [ix_name] ON [public].[t]");
        assert!(s[3].starts_with("DECLARE @dc sysname") && s[3].contains("N'[public].[t]'") && s[3].contains("N'note'"), "{}", s[3]);
        assert_eq!(s[4], "ALTER TABLE [public].[t] DROP COLUMN [note]");
        assert_eq!(s[5], "ALTER TABLE [public].[t] ALTER COLUMN [name] varchar(80) NOT NULL");
        assert!(s[6].starts_with("DECLARE @dc"));
        assert_eq!(s[7], "ALTER TABLE [public].[t] ADD DEFAULT 'n' FOR [name]");
        assert_eq!(s[8], "EXEC sp_rename N'[public].[t].[name]', N'title', 'COLUMN'");
        assert_eq!(s[9], "ALTER TABLE [public].[t] ADD [age] int NULL");
        assert_eq!(s[10], "CREATE UNIQUE INDEX [ix_age] ON [public].[t] ([age], [title])");
        assert_eq!(s[11], "ALTER TABLE [public].[t] ADD CONSTRAINT [fk_p] FOREIGN KEY ([age]) REFERENCES [public].[p] ([id])");
    }

    #[test]
    fn sqlite_does_what_alter_table_can_and_says_the_rest() {
        let path = path(Kind::Sqlite);
        let edits = vec![
            Edit::DropIndex("ix_name".into()),
            Edit::DropColumn("note".into()),
            Edit::Alter { from: "name".into(), to: col("title", "varchar(40)", true, None) },
            Edit::AddColumn { column: col("age", "int", false, Some("0")), primary: false },
            Edit::AddColumn { column: col("tag", "text", false, None), primary: false },
            Edit::AddColumn { column: col("at", "text", true, Some("datetime('now')")), primary: false },
            Edit::AddIndex { name: "ix_age".into(), columns: vec!["age".into()], unique: false },
        ];
        let p = plan(Kind::Sqlite, &path, &base(), &edits);
        assert_eq!(
            p.statements,
            [
                "DROP INDEX \"db\".\"ix_name\"",
                "ALTER TABLE \"t\" DROP COLUMN \"note\"",
                "ALTER TABLE \"t\" RENAME COLUMN \"name\" TO \"title\"",
                "ALTER TABLE \"t\" ADD COLUMN \"age\" int NOT NULL DEFAULT 0",
                "ALTER TABLE \"t\" ADD COLUMN \"at\" text DEFAULT (datetime('now'))",
                "CREATE INDEX \"db\".\"ix_age\" ON \"t\" (\"age\")",
            ]
        );
        assert_eq!(p.blocked.len(), 1, "{:?}", p.blocked);
        assert!(p.blocked[0].contains("NOT NULL column only with a default"));
        let rebuilt = plan(Kind::Sqlite, &path, &base(), &[Edit::Alter { from: "id".into(), to: col("id", "text", false, None) }, Edit::DropFk("fk_o".into()), Edit::AddFk(ForeignKey { name: "n".into(), columns: vec!["id".into()], table: vec!["db".into(), "o".into()], ref_columns: vec!["id".into()] })]);
        assert!(rebuilt.statements.is_empty() && rebuilt.blocked.len() == 3 && rebuilt.blocked.iter().all(|b| b.contains("rebuilt")), "{:?}", rebuilt.blocked);
    }

    #[test]
    fn names_are_quoted_and_checked() {
        let mut st = base();
        st.columns[1].name = "we\"ird".into();
        let p = plan(Kind::Postgres, &path(Kind::Postgres), &st, &[Edit::DropColumn("we\"ird".into()), Edit::AddColumn { column: col("", "int", true, None), primary: false }, Edit::AddIndex { name: "i".into(), columns: vec![], unique: false }]);
        assert_eq!(p.statements, ["ALTER TABLE \"public\".\"t\" DROP COLUMN \"we\"\"ird\""]);
        assert_eq!(p.blocked.len(), 2);
        assert_eq!(auto_name("ix", "my table", &["a".into(), "b c".into()]), "ix_mytable_a_bc");
    }

    #[test]
    fn the_edits_lead_to_a_structure() {
        let s = apply(&base(), &all_edits());
        assert_eq!(s.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["id", "title", "age"]);
        assert_eq!((s.indexes.iter().filter(|i| !i.primary).map(|i| i.name.as_str()).collect::<Vec<_>>(), s.fks.iter().map(|f| f.name.as_str()).collect::<Vec<_>>()), (vec!["ix_age"], vec!["fk_p"]));
    }

    #[test]
    fn a_new_table_is_created_whole() {
        let st = Structure {
            columns: vec![col("id", "serial", false, None), col("owner", "integer", true, None), col("at", "timestamp", true, Some("now()"))],
            keys: vec!["id".into()],
            indexes: vec![Index { name: "ix_at".into(), columns: vec!["at".into()], unique: false, primary: false }],
            fks: vec![ForeignKey { name: "fk_owner".into(), columns: vec!["owner".into()], table: vec!["db".into(), "public".into(), "people".into()], ref_columns: vec!["id".into()] }],
            ..Default::default()
        };
        let p = create_table(Kind::Postgres, &["db".into(), "public".into()], "orders", &st);
        assert_eq!(p.statements[0], "CREATE TABLE \"public\".\"orders\" (\n  \"id\" serial NOT NULL,\n  \"owner\" integer,\n  \"at\" timestamp DEFAULT now(),\n  PRIMARY KEY (\"id\"),\n  CONSTRAINT \"fk_owner\" FOREIGN KEY (\"owner\") REFERENCES \"public\".\"people\" (\"id\")\n)");
        assert_eq!(p.statements[1], "CREATE INDEX \"ix_at\" ON \"public\".\"orders\" (\"at\")");
        let lite = create_table(Kind::Sqlite, &["main".into()], "o", &st);
        assert!(lite.statements[0].starts_with("CREATE TABLE \"main\".\"o\"") && lite.statements[1] == "CREATE INDEX \"main\".\"ix_at\" ON \"o\" (\"at\")" && lite.statements[0].contains("(\"id\")"), "{:?}", lite.statements);
        let ms = create_table(Kind::SqlServer, &["db".into(), "dbo".into()], "o", &st);
        assert_eq!(ms.statements[0], "USE [db]");
        assert!(ms.statements[1].starts_with("CREATE TABLE [db].[dbo].[o]"));
        assert!(create_table(Kind::MySql, &["db".into()], "", &st).blocked.len() == 1);
        assert!(create_table(Kind::MySql, &["db".into()], "t", &Structure::default()).blocked.len() == 1);
    }

    #[test]
    fn schemas_are_made_alike() {
        let a = vec![("t".to_string(), base()), ("gone".to_string(), base())];
        let mut changed = base();
        changed.columns[1].ty = "text".into();
        changed.columns.push(col("extra", "int", true, None));
        changed.indexes.retain(|i| i.primary);
        let b = vec![("t".to_string(), changed), ("fresh".to_string(), Structure { columns: vec![col("id", "int", false, None)], keys: vec!["id".into()], ..Default::default() })];
        let target: Vec<String> = vec!["db".into(), "public".into()];
        let p = migrate(Kind::Postgres, &target, &a, &b);
        assert_eq!(
            p.statements,
            [
                "DROP INDEX \"public\".\"ix_name\"",
                "ALTER TABLE \"public\".\"t\" ALTER COLUMN \"name\" TYPE text USING \"name\"::text",
                "ALTER TABLE \"public\".\"t\" ADD COLUMN \"extra\" int",
                "CREATE TABLE \"public\".\"fresh\" (\n  \"id\" int NOT NULL,\n  PRIMARY KEY (\"id\")\n)",
                "DROP TABLE \"public\".\"gone\"",
            ]
        );
        // Alike: nothing to do.
        assert!(migrate(Kind::Postgres, &target, &a, &a).statements.is_empty());
        assert_eq!(script(&["A".into(), "B".into()]), "A;\nB;");
    }
}
