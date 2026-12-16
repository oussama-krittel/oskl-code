//! What the SQL engines share: splitting a script into statements, quoting names and values,
//! filters, and the statements that save edited rows.

use super::{Kind, PageSpec};
use std::ops::Range;

/// A table's columns, keys and indexes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Structure {
    pub columns: Vec<Column>,
    /// The primary key's columns, in order (none: rows can't be told apart, so not edited).
    pub keys: Vec<String>,
    pub fks: Vec<ForeignKey>,
    pub indexes: Vec<Index>,
    pub view: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: String,
    pub nullable: bool,
    pub default: Option<String>,
    /// MySQL: what its EXTRA says (`auto_increment`, `on update …`); kept when the column is redefined.
    pub extra: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForeignKey {
    pub name: String,
    pub columns: Vec<String>,
    /// The table it points to, as a tree path.
    pub table: Vec<String>,
    pub ref_columns: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
}

/// What the engines join a list of names with (and `split_list` splits).
pub const SEP: char = '\u{1f}';

pub fn split_list(s: &Option<String>) -> Vec<String> {
    s.as_deref().filter(|s| !s.is_empty()).map(|s| s.split(SEP).map(str::to_string).collect()).unwrap_or_default()
}

// ---------------------------------------------------------------- statements

fn ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// The end (past the closing quote) of the quoted text starting at `i`.
fn skip_quoted(b: &[u8], i: usize, q: u8, backslash: bool) -> usize {
    let mut j = i + 1;
    while j < b.len() {
        if backslash && b[j] == b'\\' {
            j += 2;
        } else if b[j] == q {
            if b.get(j + 1) == Some(&q) {
                j += 2;
            } else {
                return j + 1;
            }
        } else {
            j += 1;
        }
    }
    b.len()
}

/// A `$tag$` opening at `i` (PostgreSQL): the text past it, and the tag.
fn dollar_tag(b: &[u8], i: usize) -> Option<&[u8]> {
    if i > 0 && ident_char(b[i - 1]) {
        return None;
    }
    let mut j = i + 1;
    while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') && !(j == i + 1 && b[j].is_ascii_digit()) {
        j += 1;
    }
    (b.get(j) == Some(&b'$')).then(|| &b[i..=j])
}

/// Where the comment, string, quoted name or `$$…$$` body that starts at `i` ends, and whether it
/// counts as code (a comment doesn't). None: `i` is plain SQL.
fn skip_span(kind: Kind, text: &str, i: usize) -> Option<(usize, bool)> {
    let b = text.as_bytes();
    let mysql = kind == Kind::MySql;
    let line_end = |i: usize| b[i..].iter().position(|c| *c == b'\n').map_or(b.len(), |n| i + n);
    Some(match b[i] {
        b'-' if b.get(i + 1) == Some(&b'-') => (line_end(i), false),
        b'#' if mysql => (line_end(i), false),
        b'/' if b.get(i + 1) == Some(&b'*') => {
            // PostgreSQL and SQL Server nest them.
            let (mut depth, mut j) = (1, i + 2);
            while j < b.len() && depth > 0 {
                if b[j] == b'*' && b.get(j + 1) == Some(&b'/') {
                    depth -= 1;
                    j += 2;
                } else if b[j] == b'/' && b.get(j + 1) == Some(&b'*') && matches!(kind, Kind::Postgres | Kind::SqlServer) {
                    depth += 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            (j, false)
        }
        b'\'' => {
            let e_string = kind == Kind::Postgres && i > 0 && matches!(b[i - 1], b'e' | b'E') && (i < 2 || !ident_char(b[i - 2]));
            (skip_quoted(b, i, b'\'', mysql || e_string), true)
        }
        b'"' => (skip_quoted(b, i, b'"', mysql), true),
        b'`' if matches!(kind, Kind::MySql | Kind::Sqlite) => (skip_quoted(b, i, b'`', false), true),
        b'[' if kind == Kind::SqlServer => (b[i..].iter().position(|c| *c == b']').map_or(b.len(), |n| i + n + 1), true),
        b'$' if kind == Kind::Postgres => match dollar_tag(b, i) {
            Some(tag) => {
                let body = i + tag.len();
                (text[body..].find(std::str::from_utf8(tag).unwrap_or("$$")).map_or(b.len(), |n| body + n + tag.len()), true)
            }
            None => (i + 1, true),
        },
        _ => return None,
    })
}

/// The statements of a script, as byte ranges without their `;`. Quotes, comments and
/// `$$…$$` bodies hide semicolons; a piece with nothing but comments and spaces is no statement.
pub fn statements(kind: Kind, text: &str) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let (mut out, mut start, mut i, mut code) = (Vec::new(), 0, 0, false);
    while i < b.len() {
        if let Some((end, is_code)) = skip_span(kind, text, i) {
            code |= is_code;
            i = end;
        } else if b[i] == b';' {
            if code {
                out.push(start..i);
            }
            (start, code, i) = (i + 1, false, i + 1);
        } else {
            code |= !b[i].is_ascii_whitespace();
            i += 1;
        }
    }
    if code {
        out.push(start..b.len());
    }
    out.into_iter().map(|r| trim(text, r)).collect()
}

/// The `:name` parameters of a query, each with where it is (the colon included); a name repeated
/// is listed each time. Not a `::cast`, and nothing inside a string, quoted name or comment.
pub fn params(kind: Kind, text: &str) -> Vec<(String, Range<usize>)> {
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        if let Some((end, _)) = skip_span(kind, text, i) {
            i = end;
        } else if b[i] == b':' && b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_') && (i == 0 || (b[i - 1] != b':' && !ident_char(b[i - 1]))) {
            let end = (i + 1..b.len()).find(|j| !ident_char(b[*j]) || b[*j] >= 0x80).unwrap_or(b.len());
            out.push((text[i + 1..end].to_string(), i..end));
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// A parameter's value as a literal: NULL for `NULL`; a plain number as it is, except where a
/// quoted one is converted by the server (PostgreSQL and SQL Server compare `text = 5` strictly).
pub fn param_literal(kind: Kind, v: &str) -> String {
    match v.trim() {
        "NULL" => "NULL".into(),
        n if plain_number(n) && matches!(kind, Kind::MySql | Kind::Sqlite) => n.to_string(),
        _ => lit(kind, v),
    }
}

/// The query with each `:name` replaced by its value's literal (a name with no value stays).
pub fn bind(kind: Kind, text: &str, values: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (name, r) in params(kind, text) {
        out.push_str(&text[at..r.start]);
        match values.iter().find(|(n, _)| *n == name) {
            Some((_, v)) => out.push_str(&param_literal(kind, v)),
            None => out.push_str(&text[r.clone()]),
        }
        at = r.end;
    }
    out.push_str(&text[at..]);
    out
}

fn trim(text: &str, r: Range<usize>) -> Range<usize> {
    let s = &text[r.clone()];
    let start = r.start + (s.len() - s.trim_start().len());
    start..start + s.trim().len()
}

/// The statement the cursor (a byte offset) is in, or the one just before it; the last one when
/// the cursor is past them all.
pub fn statement_at(kind: Kind, text: &str, cursor: usize) -> Option<Range<usize>> {
    let all = statements(kind, text);
    all.iter().find(|r| cursor <= r.end + 1).or(all.last()).cloned()
}

// ---------------------------------------------------------------- names and values

/// A name quoted for the engine.
pub fn ident(kind: Kind, s: &str) -> String {
    match kind {
        Kind::SqlServer => format!("[{}]", s.replace(']', "]]")),
        Kind::MySql => format!("`{}`", s.replace('`', "``")),
        _ => format!("\"{}\"", s.replace('"', "\"\"")),
    }
}

/// A text value written as a literal for the engine (quotes doubled; backslashes as it reads them).
pub fn lit(kind: Kind, s: &str) -> String {
    match kind {
        Kind::SqlServer => format!("N'{}'", s.replace('\'', "''")),
        Kind::MySql => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''").replace('\0', "\\0")),
        Kind::Postgres if s.contains('\\') => format!("E'{}'", s.replace('\\', "\\\\").replace('\'', "''")),
        _ => format!("'{}'", s.replace('\'', "''")),
    }
}

pub fn value(kind: Kind, v: &Option<String>) -> String {
    v.as_deref().map_or("NULL".into(), |s| lit(kind, s))
}

/// Whether a column's type holds numbers or booleans (what the engines call it: PostgreSQL's
/// `numeric(10,2)`, MySQL's `longlong`, SQL Server's `intn`, SQLite's declared `INTEGER`).
fn is_number_type(kind: Kind, ty: &str) -> bool {
    let t = ty.trim().to_lowercase();
    if kind == Kind::Sqlite {
        // SQLite's own rule (its "affinity"): INT is integer, CHAR/CLOB/TEXT and BLOB are not numbers.
        return !t.is_empty() && !["char", "clob", "text", "blob"].iter().any(|w| t.contains(w));
    }
    let word = t.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
    matches!(
        word,
        "smallint" | "integer" | "int" | "int1" | "int2" | "int4" | "int8" | "int24" | "intn" | "bigint" | "tinyint" | "mediumint" | "tiny" | "short" | "long" | "longlong" | "serial" | "smallserial" | "bigserial"
            | "numeric" | "decimal" | "newdecimal" | "numericn" | "decimaln" | "real" | "float" | "float4" | "float8" | "floatn" | "double" | "money" | "money4" | "bool" | "boolean" | "bit" | "bitn"
    )
}

/// 12, -3.5, 1e9: written as is, no quotes needed (no leading zeros: `007` is text until told otherwise).
fn plain_number(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let (int, rest) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let frac_exp = rest.strip_prefix('.').map_or(rest, |r| r.trim_start_matches(|c: char| c.is_ascii_digit()));
    let exp = frac_exp.strip_prefix(['e', 'E']).map(|e| e.strip_prefix(['+', '-']).unwrap_or(e));
    !int.is_empty() && (int == "0" || !int.starts_with('0')) && s.len() < 40 && match (rest.starts_with('.'), exp) {
        (_, Some(e)) => !e.is_empty() && e.chars().all(|c| c.is_ascii_digit()),
        (true, None) => frac_exp.is_empty() && rest.len() > 1,
        (false, None) => rest.is_empty(),
    }
}

/// A value for a column of type `ty`: numbers and booleans without quotes, the rest as `value`.
/// With no type (a SQLite expression) a plain number is taken as one.
pub fn typed_value(kind: Kind, ty: &str, v: &Option<String>) -> String {
    let Some(s) = v.as_deref() else { return "NULL".into() };
    let numeric = if ty.trim().is_empty() { kind == Kind::Sqlite } else { is_number_type(kind, ty) };
    match s {
        _ if !numeric => lit(kind, s),
        _ if plain_number(s) => s.to_string(),
        // PostgreSQL's boolean reads `t` and `f`; SQL Server has no TRUE.
        "t" | "true" | "TRUE" | "f" | "false" | "FALSE" if ty.contains("bool") && kind != Kind::SqlServer => if s.starts_with(['t', 'T']) { "TRUE" } else { "FALSE" }.into(),
        _ => lit(kind, s),
    }
}

/// The table at a tree path, as written in a query.
pub fn table_ref(kind: Kind, path: &[String]) -> Option<String> {
    let q = |p: &[String]| p.iter().map(|s| ident(kind, s)).collect::<Vec<_>>().join(".");
    match (kind, path) {
        (Kind::Postgres, [_, schema, table]) => Some(q(&[schema.clone(), table.clone()])),
        (Kind::SqlServer, [_, _, _]) => Some(q(path)),
        (Kind::MySql | Kind::Sqlite, [_, _]) => Some(q(path)),
        _ => None,
    }
}

// ---------------------------------------------------------------- filters

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Eq,
    Ne,
    Gt,
    Lt,
    Contains,
    IsNull,
    NotNull,
}

impl Op {
    pub fn label(self) -> &'static str {
        match self {
            Op::Eq => "=",
            Op::Ne => "≠",
            Op::Gt => ">",
            Op::Lt => "<",
            Op::Contains => "contains",
            Op::IsNull => "is null",
            Op::NotNull => "is not null",
        }
    }
}

/// A LIKE pattern finding `s` anywhere, its own % _ \ taken literally.
fn contains_pattern(s: &str) -> String {
    format!("%{}%", s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

/// `column op value` as a condition for a WHERE.
pub fn condition(kind: Kind, column: &str, op: Op, v: &Option<String>) -> String {
    let c = ident(kind, column);
    let Some(text) = v else {
        return match op {
            Op::Ne | Op::NotNull => format!("{c} IS NOT NULL"),
            _ => format!("{c} IS NULL"),
        };
    };
    let l = lit(kind, text);
    match op {
        Op::Eq => format!("{c} = {l}"),
        Op::Ne => format!("{c} <> {l}"),
        Op::Gt => format!("{c} > {l}"),
        Op::Lt => format!("{c} < {l}"),
        Op::IsNull => format!("{c} IS NULL"),
        Op::NotNull => format!("{c} IS NOT NULL"),
        Op::Contains => contains(kind, &c, text),
    }
}

/// `column` (already quoted) holds `text`, ignoring case where the engine does.
pub fn contains(kind: Kind, column: &str, text: &str) -> String {
    let pat = lit(kind, &contains_pattern(text));
    match kind {
        Kind::Postgres => format!("{column}::text ILIKE {pat}"),
        Kind::SqlServer => format!("TRY_CAST({column} AS nvarchar(max)) LIKE {pat} ESCAPE '\\'"),
        Kind::MySql => format!("CAST({column} AS CHAR) LIKE {pat}"),
        _ => format!("CAST({column} AS TEXT) LIKE {pat} ESCAPE '\\'"),
    }
}

/// A condition added to the WHERE box's text with AND.
pub fn add_condition(existing: &str, cond: &str) -> String {
    let existing = existing.trim().trim_end_matches(';').trim();
    if existing.is_empty() {
        cond.to_string()
    } else if existing.to_lowercase().contains(" or ") {
        format!("({existing}) AND {cond}")
    } else {
        format!("{existing} AND {cond}")
    }
}

/// ` WHERE …` for a page: the search's condition (already written) and the WHERE box's text.
/// The box is one condition: a second statement in it is refused.
pub fn where_sql(kind: Kind, search: &str, spec: &PageSpec) -> Result<String, String> {
    let raw = spec.filter.trim().trim_end_matches(';').trim();
    if statements(kind, raw).len() > 1 {
        return Err("The WHERE box takes one condition, without ;".into());
    }
    let mut parts = Vec::new();
    if !search.is_empty() {
        parts.push(format!("({search})"));
    }
    if !raw.is_empty() {
        // On its own lines: a -- comment in it can't swallow the closing bracket.
        parts.push(format!("(\n{raw}\n)"));
    }
    Ok(if parts.is_empty() { String::new() } else { format!(" WHERE {}", parts.join(" AND ")) })
}

/// The search box's condition over these columns (any, or the one chosen); empty when no search.
pub fn search_sql(kind: Kind, columns: &[String], spec: &PageSpec) -> String {
    let text = spec.search.trim();
    if text.is_empty() {
        return String::new();
    }
    match &spec.column {
        Some(c) => contains(kind, &ident(kind, c), text),
        None => columns.iter().map(|c| contains(kind, &ident(kind, c), text)).collect::<Vec<_>>().join(" OR "),
    }
}

/// ` ORDER BY …` of a page (empty: unsorted).
pub fn order_sql(kind: Kind, spec: &PageSpec) -> String {
    spec.sort.as_ref().map(|(c, desc)| format!(" ORDER BY {} {}", ident(kind, c), if *desc { "DESC" } else { "ASC" })).unwrap_or_default()
}

// ---------------------------------------------------------------- edits

pub type Cells = Vec<(String, Option<String>)>;

/// A row change waiting to be saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// The row with this key gets these values.
    Update { key: Cells, set: Cells },
    /// A new row with these values (columns left out take their defaults).
    Insert { values: Cells },
    Delete { key: Cells },
}

fn matching(kind: Kind, key: &Cells) -> String {
    key.iter()
        .map(|(c, v)| match v {
            Some(_) => format!("{} = {}", ident(kind, c), value(kind, v)),
            None => format!("{} IS NULL", ident(kind, c)),
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// The statement for a change; each must change exactly one row.
pub fn statement(kind: Kind, table: &str, change: &Change) -> String {
    statement_typed(kind, table, change, &|_| None)
}

/// `statement`, writing the values of numeric and boolean columns without quotes: `ty` gives a column's
/// type (Some("") when it isn't known), or None to quote every value.
pub fn statement_typed<'a>(kind: Kind, table: &str, change: &Change, ty: &dyn Fn(&str) -> Option<&'a str>) -> String {
    let val = |c: &str, v: &Option<String>| match ty(c) {
        Some(t) => typed_value(kind, t, v),
        None => value(kind, v),
    };
    match change {
        Change::Update { key, set } => {
            let set: Vec<String> = set.iter().map(|(c, v)| format!("{} = {}", ident(kind, c), val(c, v))).collect();
            format!("UPDATE {table} SET {} WHERE {}", set.join(", "), matching(kind, key))
        }
        Change::Insert { values } if values.is_empty() => if kind == Kind::MySql { format!("INSERT INTO {table} () VALUES ()") } else { format!("INSERT INTO {table} DEFAULT VALUES") },
        Change::Insert { values } => {
            let cols: Vec<String> = values.iter().map(|(c, _)| ident(kind, c)).collect();
            let vals: Vec<String> = values.iter().map(|(c, v)| val(c, v)).collect();
            format!("INSERT INTO {table} ({}) VALUES ({})", cols.join(", "), vals.join(", "))
        }
        Change::Delete { key } => format!("DELETE FROM {table} WHERE {}", matching(kind, key)),
    }
}

/// Why a statement didn't change the rows it should (one, or a batch's).
pub fn not_rows(i: usize, n: u64, want: u64) -> String {
    if want == 1 {
        format!("Statement {} changed {n} rows instead of one (the row was changed or deleted meanwhile, or its key isn't unique). Nothing was saved.", i + 1)
    } else {
        format!("Statement {} added {n} rows instead of {want}. Nothing was saved.", i + 1)
    }
}

/// A statement to run and how many rows it must change, else nothing is saved.
pub type Counted = (String, u64);

/// Rows a batch of inserts may hold, and how many characters.
const BATCH_ROWS: usize = 500;
const BATCH_CHARS: usize = 1 << 20;

/// Each change as a statement, except that new rows following each other (with the same columns)
/// go in one `INSERT … VALUES (…), (…)` of up to 500 rows: a big import is a few statements.
pub fn batched(kind: Kind, table: &str, changes: &[Change]) -> Vec<Counted> {
    let (mut out, mut i) = (Vec::new(), 0);
    while i < changes.len() {
        let Change::Insert { values } = &changes[i] else {
            out.push((statement(kind, table, &changes[i]), 1));
            i += 1;
            continue;
        };
        if values.is_empty() {
            out.push((statement(kind, table, &changes[i]), 1));
            i += 1;
            continue;
        }
        let cols: Vec<&String> = values.iter().map(|(c, _)| c).collect();
        let (mut rows, mut chars) = (Vec::new(), 0);
        while let Some(Change::Insert { values: v }) = changes.get(i)
            && rows.len() < BATCH_ROWS
            && chars < BATCH_CHARS
            && v.len() == cols.len()
            && v.iter().zip(&cols).all(|((c, _), k)| c == *k)
        {
            let row = format!("({})", v.iter().map(|(_, x)| value(kind, x)).collect::<Vec<_>>().join(", "));
            chars += row.len();
            rows.push(row);
            i += 1;
        }
        let names: Vec<String> = cols.iter().map(|c| ident(kind, c)).collect();
        out.push((format!("INSERT INTO {table} ({}) VALUES {}", names.join(", "), rows.join(",\n")), rows.len() as u64));
    }
    out
}

/// Statements that each change one row.
#[cfg(test)]
pub fn one_row_each(statements: &[String]) -> Vec<Counted> {
    statements.iter().map(|s| (s.clone(), 1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(kind: Kind, t: &str) -> Vec<&str> {
        statements(kind, t).into_iter().map(|r| &t[r]).collect()
    }

    #[test]
    fn scripts_split_at_real_semicolons() {
        let t = "SELECT 'a;b'; -- x; y\nSELECT \"c;d\", $$e;f$$ /* g; */;\n\n  ;  UPDATE t SET a = $q$ ; $q$; SELECT E'it\\'s;'";
        assert_eq!(pieces(Kind::Postgres, t), ["SELECT 'a;b'", "-- x; y\nSELECT \"c;d\", $$e;f$$ /* g; */", "UPDATE t SET a = $q$ ; $q$", "SELECT E'it\\'s;'"]);
        assert_eq!(pieces(Kind::MySql, "SELECT 'it\\'s;'; SELECT `a;b` # c; d\n"), ["SELECT 'it\\'s;'", "SELECT `a;b` # c; d"]);
        assert_eq!(pieces(Kind::SqlServer, "SELECT [a;b]; SELECT N'x'';y'"), ["SELECT [a;b]", "SELECT N'x'';y'"]);
        assert!(pieces(Kind::Sqlite, "-- only a comment;\n /* and ; this */").is_empty());
        // $1 is a parameter, not a dollar quote.
        assert_eq!(pieces(Kind::Postgres, "SELECT $1; SELECT 2"), ["SELECT $1", "SELECT 2"]);
    }

    #[test]
    fn parameters_are_found_and_bound_safely() {
        let t = "SELECT :id::int, a[:n], x[1:2], 'it :s', \"q:c\", $$ :d $$ -- :c1\n/* :c2 */ FROM t WHERE name = :name AND id = :id AND ts > '2020-01-01 10:30'::timestamp";
        let names: Vec<String> = params(Kind::Postgres, t).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["id", "n", "name", "id"], "no casts, strings, quoted names, bodies or comments");
        assert!(params(Kind::Postgres, "SELECT $1, ? , a::text").is_empty(), "$1 and ? are left alone");
        assert_eq!(params(Kind::SqlServer, "SELECT [a:b], :x").len(), 1);
        let vals = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(bind(Kind::Postgres, "WHERE n = :name AND id = :id::int AND z = :z", &vals(&[("name", "O'Neil"), ("id", "5")])), "WHERE n = 'O''Neil' AND id = '5'::int AND z = :z");
        assert_eq!(bind(Kind::MySql, "LIMIT :n; -- :n\nSELECT :s", &vals(&[("n", "10"), ("s", "a\\b")])), "LIMIT 10; -- :n\nSELECT 'a\\\\b'");
        assert_eq!(bind(Kind::Sqlite, "SELECT :a, :b, :c", &vals(&[("a", "NULL"), ("b", "1; DROP TABLE t"), ("c", "007")])), "SELECT NULL, '1; DROP TABLE t', '007'");
        assert_eq!(bind(Kind::SqlServer, "SELECT :a", &vals(&[("a", "5")])), "SELECT N'5'");
    }

    #[test]
    fn the_statement_under_the_cursor_is_found() {
        let t = "SELECT 1;\nSELECT 2;\n";
        assert_eq!(&t[statement_at(Kind::Postgres, t, 3).unwrap()], "SELECT 1");
        assert_eq!(&t[statement_at(Kind::Postgres, t, 9).unwrap()], "SELECT 1", "right after its semicolon");
        assert_eq!(&t[statement_at(Kind::Postgres, t, 12).unwrap()], "SELECT 2");
        assert_eq!(&t[statement_at(Kind::Postgres, t, t.len()).unwrap()], "SELECT 2", "past the end: the last");
        assert_eq!(statement_at(Kind::Postgres, "  ", 1), None);
    }

    #[test]
    fn literals_are_escaped_per_engine() {
        assert_eq!(lit(Kind::Postgres, "it's"), "'it''s'");
        assert_eq!(lit(Kind::Postgres, "a\\b'"), "E'a\\\\b'''");
        assert_eq!(lit(Kind::MySql, "a\\b'"), "'a\\\\b'''");
        assert_eq!(lit(Kind::SqlServer, "é'"), "N'é'''");
        assert_eq!(lit(Kind::Sqlite, "a\\b"), "'a\\b'");
        assert_eq!(ident(Kind::MySql, "a`b"), "`a``b`");
        assert_eq!(ident(Kind::SqlServer, "a]b"), "[a]]b]");
        assert_eq!(ident(Kind::Postgres, "a\"b"), "\"a\"\"b\"");
        assert_eq!(value(Kind::Postgres, &None), "NULL");
    }

    #[test]
    fn numbers_and_booleans_are_written_without_quotes() {
        let v = |kind, ty: &str, s: &str| typed_value(kind, ty, &Some(s.into()));
        assert_eq!(v(Kind::Postgres, "numeric(10,2)", "12.50"), "12.50");
        assert_eq!(v(Kind::Postgres, "integer", "-7"), "-7");
        assert_eq!(v(Kind::Postgres, "float8", "1e-9"), "1e-9");
        assert_eq!(v(Kind::Postgres, "boolean", "t"), "TRUE");
        assert_eq!(v(Kind::Postgres, "boolean", "false"), "FALSE");
        assert_eq!(v(Kind::SqlServer, "bit", "1"), "1");
        assert_eq!(v(Kind::MySql, "longlong", "42"), "42");
        // Text stays text, a number that isn't one (NaN, a leading zero, a big exponent's cousin) is quoted.
        assert_eq!(v(Kind::Postgres, "text", "12"), "'12'");
        assert_eq!(v(Kind::Postgres, "numeric", "NaN"), "'NaN'");
        assert_eq!(v(Kind::Postgres, "integer", "007"), "'007'");
        assert_eq!(v(Kind::Postgres, "integer", "1; DROP TABLE t"), "'1; DROP TABLE t'");
        assert_eq!(v(Kind::Postgres, "", "12"), "'12'", "no type known: as before");
        assert_eq!(typed_value(Kind::Postgres, "integer", &None), "NULL");
        // SQLite: by the declared type, and by the value when there is none.
        assert_eq!(v(Kind::Sqlite, "integer", "5"), "5");
        assert_eq!(v(Kind::Sqlite, "varchar(20)", "5"), "'5'");
        assert_eq!(v(Kind::Sqlite, "", "5.5"), "5.5");
        assert_eq!(v(Kind::Sqlite, "", "5.5.5"), "'5.5.5'");
        assert_eq!(v(Kind::Sqlite, "", "abc"), "'abc'");
        let insert = Change::Insert { values: vec![("id".into(), Some("1".into())), ("name".into(), Some("x".into()))] };
        assert_eq!(statement_typed(Kind::Postgres, "t", &insert, &|c| Some(if c == "id" { "integer" } else { "text" })), "INSERT INTO t (\"id\", \"name\") VALUES (1, 'x')");
    }

    #[test]
    fn row_changes_become_statements() {
        let t = table_ref(Kind::Postgres, &["db".into(), "public".into(), "users".into()]).unwrap();
        assert_eq!(t, "\"public\".\"users\"");
        let key: Cells = vec![("id".into(), Some("7".into())), ("org".into(), None)];
        let up = Change::Update { key: key.clone(), set: vec![("name".into(), Some("O'Neil".into())), ("note".into(), None)] };
        assert_eq!(statement(Kind::Postgres, &t, &up), "UPDATE \"public\".\"users\" SET \"name\" = 'O''Neil', \"note\" = NULL WHERE \"id\" = '7' AND \"org\" IS NULL");
        assert_eq!(statement(Kind::Postgres, &t, &Change::Delete { key }), "DELETE FROM \"public\".\"users\" WHERE \"id\" = '7' AND \"org\" IS NULL");
        assert_eq!(statement(Kind::MySql, "`t`", &Change::Insert { values: vec![] }), "INSERT INTO `t` () VALUES ()");
        assert_eq!(statement(Kind::Sqlite, "\"t\"", &Change::Insert { values: vec![("a".into(), Some("1".into()))] }), "INSERT INTO \"t\" (\"a\") VALUES ('1')");
        assert_eq!(table_ref(Kind::MySql, &["shop".into(), "o".into()]).as_deref(), Some("`shop`.`o`"));
    }

    #[test]
    fn new_rows_are_inserted_in_batches() {
        let ins = |a: &str, b: &str| Change::Insert { values: vec![("a".into(), Some(a.into())), ("b".into(), Some(b.into()))] };
        let del = Change::Delete { key: vec![("id".into(), Some("1".into()))] };
        let mut changes = vec![del.clone(), ins("1", "x"), ins("2", "it's"), Change::Insert { values: vec![("a".into(), None)] }, ins("3", "y"), Change::Insert { values: vec![] }];
        let out = batched(Kind::Postgres, "t", &changes);
        assert_eq!(
            out,
            vec![
                ("DELETE FROM t WHERE \"id\" = '1'".to_string(), 1),
                ("INSERT INTO t (\"a\", \"b\") VALUES ('1', 'x'),\n('2', 'it''s')".to_string(), 2),
                ("INSERT INTO t (\"a\") VALUES (NULL)".to_string(), 1),
                ("INSERT INTO t (\"a\", \"b\") VALUES ('3', 'y')".to_string(), 1),
                ("INSERT INTO t DEFAULT VALUES".to_string(), 1),
            ]
        );
        changes = (0..1200).map(|i| ins(&i.to_string(), "z")).collect();
        let sizes: Vec<u64> = batched(Kind::Sqlite, "t", &changes).into_iter().map(|(_, n)| n).collect();
        assert_eq!(sizes, [500, 500, 200], "at most 500 rows a statement");
        assert!(not_rows(2, 3, 500).contains("instead of 500"));
    }

    #[test]
    fn filters_combine() {
        assert_eq!(condition(Kind::Postgres, "qty", Op::Gt, &Some("5".into())), "\"qty\" > '5'");
        assert_eq!(condition(Kind::Postgres, "note", Op::Eq, &None), "\"note\" IS NULL");
        assert_eq!(condition(Kind::Sqlite, "n", Op::Contains, &Some("50%_".into())), "CAST(\"n\" AS TEXT) LIKE '%50\\%\\_%' ESCAPE '\\'");
        assert_eq!(add_condition("", "a = 1"), "a = 1");
        assert_eq!(add_condition("x > 1;", "a = 1"), "x > 1 AND a = 1");
        assert_eq!(add_condition("x > 1 or y", "a = 1"), "(x > 1 or y) AND a = 1");
        let spec = PageSpec { filter: "id > 3 -- later".into(), search: "ann".into(), ..Default::default() };
        let w = where_sql(Kind::Sqlite, &search_sql(Kind::Sqlite, &["name".into()], &spec), &spec).unwrap();
        assert!(w.starts_with(" WHERE (CAST(\"name\" AS TEXT) LIKE '%ann%'") && w.ends_with("(\nid > 3 -- later\n)"), "{w}");
        assert!(where_sql(Kind::Sqlite, "", &PageSpec { filter: "1=1; DROP TABLE t".into(), ..Default::default() }).is_err());
        assert_eq!(where_sql(Kind::Sqlite, "", &PageSpec { filter: "name = 'a;b'".into(), ..Default::default() }).unwrap(), " WHERE (\nname = 'a;b'\n)");
    }
}
