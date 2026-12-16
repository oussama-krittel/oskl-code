//! Writing rows to a file as CSV or JSON, page after page.

use super::{Grid, TextStyle};
use std::io::{self, Write};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Csv,
    Json,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Json => "json",
        }
    }
}

/// Past this many rows an export of a table stops, and says so.
pub const MAX_EXPORT_ROWS: usize = 1_000_000;

/// Adds the columns of `g` that `acc` hasn't got yet (MongoDB: documents have different fields).
pub fn union_columns(acc: &mut Vec<String>, g: &Grid) {
    for c in &g.columns {
        if !acc.contains(c) {
            acc.push(c.clone());
        }
    }
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

fn is_number_type(ty: &str) -> bool {
    let t = ty.to_lowercase();
    ["int", "bigint", "smallint", "tinyint", "numeric", "decimal", "float", "double", "real", "money", "serial"].iter().any(|p| t.starts_with(p)) || ["tiny", "short", "long", "longlong", "int24", "newdecimal"].contains(&t.as_str())
}

/// A value as JSON: numbers and booleans by the column's type, else text.
fn json_value(ty: &str, v: &Option<String>) -> String {
    let Some(v) = v else { return "null".into() };
    let t = ty.to_lowercase();
    if is_number_type(&t) && v.parse::<serde_json::Number>().is_ok() {
        return v.clone();
    }
    if matches!(t.as_str(), "boolean" | "bool") {
        match v.as_str() {
            "t" | "true" | "1" => return "true".into(),
            "f" | "false" | "0" => return "false".into(),
            _ => {}
        }
    }
    serde_json::Value::String(v.clone()).to_string()
}

pub struct Writer<W: Write> {
    out: W,
    format: Format,
    columns: Vec<String>,
    wrote_any: bool,
    pub rows: usize,
}

impl<W: Write> Writer<W> {
    /// `columns`: all of them (the CSV header, the JSON keys); rows are matched to them by name.
    pub fn new(mut out: W, format: Format, columns: Vec<String>) -> io::Result<Self> {
        match format {
            Format::Csv => writeln!(out, "{}", columns.iter().map(|c| csv_field(c)).collect::<Vec<_>>().join(","))?,
            Format::Json => out.write_all(b"[")?,
        }
        Ok(Writer { out, format, columns, wrote_any: false, rows: 0 })
    }

    pub fn page(&mut self, g: &Grid) -> io::Result<()> {
        // Where each wanted column is in this page (a document may lack a field).
        let at: Vec<Option<usize>> = self.columns.iter().map(|c| g.columns.iter().position(|x| x == c)).collect();
        for (i, row) in g.rows.iter().enumerate() {
            match self.format {
                Format::Csv => writeln!(self.out, "{}", at.iter().map(|a| a.and_then(|a| row.get(a)).and_then(|v| v.as_deref()).map(csv_field).unwrap_or_default()).collect::<Vec<_>>().join(","))?,
                Format::Json => {
                    self.out.write_all(if self.wrote_any { b",\n" } else { b"\n" })?;
                    match g.trees.as_ref().and_then(|t| t.get(i)) {
                        Some(doc) => self.out.write_all(doc.text(TextStyle::Json).as_bytes())?,
                        None => {
                            let fields: Vec<String> = self
                                .columns
                                .iter()
                                .zip(&at)
                                .filter_map(|(c, a)| {
                                    let a = (*a)?;
                                    let ty = g.types.get(a).map_or("", |s| s.as_str());
                                    Some(format!("{}: {}", serde_json::Value::String(c.clone()), json_value(ty, row.get(a).unwrap_or(&None))))
                                })
                                .collect();
                            write!(self.out, "  {{{}}}", fields.join(", "))?;
                        }
                    }
                    self.wrote_any = true;
                }
            }
            self.rows += 1;
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        if self.format == Format::Json {
            self.out.write_all(if self.wrote_any { b"\n]\n" } else { b"]\n" })?;
        }
        self.out.flush()?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cols: &[&str], types: &[&str], rows: &[&[Option<&str>]]) -> Grid {
        Grid {
            columns: cols.iter().map(|c| c.to_string()).collect(),
            types: types.iter().map(|c| c.to_string()).collect(),
            rows: rows.iter().map(|r| r.iter().map(|v| v.map(str::to_string)).collect()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn csv_columns_line_up_across_pages_of_documents() {
        let a = grid(&["_id", "name"], &[], &[&[Some("1"), Some("Ann, \"A\"")]]);
        let b = grid(&["_id", "age", "name"], &[], &[&[Some("2"), Some("30"), None]]);
        let mut cols = Vec::new();
        union_columns(&mut cols, &a);
        union_columns(&mut cols, &b);
        assert_eq!(cols, ["_id", "name", "age"]);
        let mut w = Writer::new(Vec::new(), Format::Csv, cols).unwrap();
        w.page(&a).unwrap();
        w.page(&b).unwrap();
        assert_eq!(w.rows, 2);
        assert_eq!(String::from_utf8(w.finish().unwrap()).unwrap(), "_id,name,age\n1,\"Ann, \"\"A\"\"\",\n2,,30\n");
    }

    #[test]
    fn json_keeps_numbers_booleans_and_nulls() {
        let g = grid(&["id", "ok", "name", "zip"], &["integer", "boolean", "text", "text"], &[&[Some("1"), Some("t"), Some("a\"b"), Some("012")], &[Some("2"), Some("f"), None, Some("1")]]);
        let mut w = Writer::new(Vec::new(), Format::Json, g.columns.clone()).unwrap();
        w.page(&g).unwrap();
        let text = String::from_utf8(w.finish().unwrap()).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v[0], serde_json::json!({"id": 1, "ok": true, "name": "a\"b", "zip": "012"}));
        assert_eq!(v[1]["name"], serde_json::Value::Null);
        let mut empty = Writer::new(Vec::new(), Format::Json, vec![]).unwrap();
        empty.page(&Grid::default()).unwrap();
        assert_eq!(String::from_utf8(empty.finish().unwrap()).unwrap(), "[]\n");
    }
}
