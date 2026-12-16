//! Rows of a result as text for the clipboard: TSV (what ⌘C gives), CSV, Markdown, JSON, INSERTs.

use super::export::{Format, Writer};
use super::sql::{self, Change};
use super::{Grid, Kind};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CopyAs {
    Tsv,
    Csv,
    Markdown,
    Json,
    Insert,
}

impl CopyAs {
    pub const ALL: [CopyAs; 5] = [CopyAs::Insert, CopyAs::Csv, CopyAs::Tsv, CopyAs::Markdown, CopyAs::Json];

    pub fn label(self) -> &'static str {
        match self {
            CopyAs::Tsv => "TSV",
            CopyAs::Csv => "CSV",
            CopyAs::Markdown => "Markdown",
            CopyAs::Json => "JSON",
            CopyAs::Insert => "INSERT statements",
        }
    }
}

/// A TSV field as spreadsheets read it: quoted when it holds a tab, a line break or a quote.
fn tsv_field(s: &str) -> String {
    if s.contains(['\t', '\n', '\r', '"']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// A Markdown table cell: `|` escaped, line breaks as `<br>`.
fn md_field(s: &str) -> String {
    s.replace('\\', "\\\\").replace('|', "\\|").replace("\r\n", "<br>").replace(['\n', '\r'], "<br>")
}

/// The `rows` (indexes into the grid, in the order given) written as `how`. `table` is how the
/// INSERTs name their table (already quoted).
pub fn rows_as(kind: Kind, table: &str, g: &Grid, rows: &[usize], how: CopyAs) -> String {
    let picked: Vec<&Vec<Option<String>>> = rows.iter().filter_map(|r| g.rows.get(*r)).collect();
    let cell = |v: &Option<String>| v.clone().unwrap_or_default();
    match how {
        CopyAs::Tsv => std::iter::once(g.columns.iter().map(|c| tsv_field(c)).collect::<Vec<_>>().join("\t"))
            .chain(picked.iter().map(|r| r.iter().map(|v| tsv_field(&cell(v))).collect::<Vec<_>>().join("\t")))
            .collect::<Vec<_>>()
            .join("\n"),
        CopyAs::Markdown => {
            let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
            let mut out = vec![line(g.columns.iter().map(|c| md_field(c)).collect()), line(g.columns.iter().map(|_| "---".to_string()).collect())];
            out.extend(picked.iter().map(|r| line(r.iter().map(|v| md_field(&cell(v))).collect())));
            out.join("\n")
        }
        CopyAs::Insert => picked
            .iter()
            .map(|r| {
                // Numbers and booleans unquoted, by the column's type.
                let ty = |c: &str| Some(g.columns.iter().position(|x| x == c).and_then(|i| g.types.get(i)).map_or("", String::as_str));
                format!("{};", sql::statement_typed(kind, table, &Change::Insert { values: g.columns.iter().cloned().zip(r.iter().cloned()).collect() }, &ty))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        CopyAs::Csv | CopyAs::Json => {
            let part = Grid { columns: g.columns.clone(), types: g.types.clone(), rows: picked.into_iter().cloned().collect(), ..Default::default() };
            let format = if how == CopyAs::Csv { Format::Csv } else { Format::Json };
            let mut w = Writer::new(Vec::new(), format, g.columns.clone()).expect("writing to memory");
            w.page(&part).expect("writing to memory");
            String::from_utf8(w.finish().expect("writing to memory")).unwrap_or_default().trim_end().to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Grid {
        Grid {
            columns: vec!["id".into(), "name".into(), "note".into()],
            types: vec!["integer".into(), "text".into(), "text".into()],
            rows: vec![
                vec![Some("1".into()), Some("O'Neil, \"Jr\"".into()), None],
                vec![Some("2".into()), Some("a|b\nc\td".into()), Some("x".into())],
                vec![Some("3".into()), Some("skipped".into()), None],
            ],
            ..Default::default()
        }
    }

    #[test]
    fn rows_are_copied_in_every_format() {
        let g = grid();
        let pick = [0, 1];
        assert_eq!(
            rows_as(Kind::Postgres, "\"t\"", &g, &pick, CopyAs::Insert),
            "INSERT INTO \"t\" (\"id\", \"name\", \"note\") VALUES (1, 'O''Neil, \"Jr\"', NULL);\nINSERT INTO \"t\" (\"id\", \"name\", \"note\") VALUES (2, 'a|b\nc\td', 'x');"
        );
        assert_eq!(rows_as(Kind::MySql, "`t`", &g, &[0], CopyAs::Insert), "INSERT INTO `t` (`id`, `name`, `note`) VALUES (1, 'O''Neil, \"Jr\"', NULL);");
        assert_eq!(rows_as(Kind::Sqlite, "t", &g, &[], CopyAs::Insert), "");
        // Commas and quotes: quoted; a NULL is empty.
        assert_eq!(rows_as(Kind::Postgres, "t", &g, &pick, CopyAs::Csv), "id,name,note\n1,\"O'Neil, \"\"Jr\"\"\",\n2,\"a|b\nc\td\",x");
        assert_eq!(rows_as(Kind::Postgres, "t", &g, &pick, CopyAs::Tsv), "id\tname\tnote\n1\t\"O'Neil, \"\"Jr\"\"\"\t\n2\t\"a|b\nc\td\"\tx");
        // The pipe is escaped, the line break is <br>.
        assert_eq!(rows_as(Kind::Postgres, "t", &g, &pick, CopyAs::Markdown), "| id | name | note |\n| --- | --- | --- |\n| 1 | O'Neil, \"Jr\" |  |\n| 2 | a\\|b<br>c\td | x |");
        let json: serde_json::Value = serde_json::from_str(&rows_as(Kind::Postgres, "t", &g, &pick, CopyAs::Json)).unwrap();
        assert_eq!(json, serde_json::json!([{"id": 1, "name": "O'Neil, \"Jr\"", "note": null}, {"id": 2, "name": "a|b\nc\td", "note": "x"}]));
    }
}
