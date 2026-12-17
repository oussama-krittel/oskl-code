//! Reading a CSV or JSON file to put in a table: its columns and rows as text, and which of them
//! goes to which column of the table (by name, until the user says otherwise).

use std::path::Path;

/// The most rows an import takes (they wait in memory as pending changes until saved).
pub const MAX_ROWS: usize = 200_000;
/// The biggest file read.
const MAX_BYTES: u64 = 200 << 20;

/// A file read: its column names and rows of text (None is NULL: an empty CSV cell, a JSON null).
#[derive(Debug, Default, PartialEq)]
pub struct Source {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// The file had more rows than `MAX_ROWS`: the rest wasn't read.
    pub cut: bool,
}

/// Reads a `.csv`, `.tsv` or `.json` file (a JSON array of objects, or one object a line).
pub fn read(path: &Path) -> Result<Source, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(format!("This file is {} MB: the limit is {} MB. Split it.", size >> 20, MAX_BYTES >> 20));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8(bytes).map_err(|_| "The file isn't UTF-8 text.".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "json" | "ndjson" | "jsonl" => json(text),
        "csv" | "tsv" | "tab" | "txt" | "psv" => csv(path, text),
        _ if text.trim_start().starts_with(['{', '[']) => json(text),
        _ => csv(path, text),
    }
}

/// The first row names the columns; a short row has NULLs after its last cell.
pub fn csv(path: &Path, text: &str) -> Result<Source, String> {
    let b = text.as_bytes();
    let sep = crate::table::separator(path, text.lines().next().unwrap_or(""));
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut i = 0;
    let mut cut = false;
    while i < b.len() {
        // A record ends at a newline outside quotes.
        let start = i;
        loop {
            i = crate::table::cell_end(b, i, sep);
            if b.get(i) == Some(&sep) {
                i += 1;
            } else {
                break;
            }
        }
        let record = crate::table::fields(&b[start..i], sep);
        i += 1;
        if record.len() == 1 && record[0].trim().is_empty() {
            continue;
        }
        if records.len() > MAX_ROWS {
            cut = true;
            break;
        }
        records.push(record);
    }
    let mut it = records.into_iter();
    let columns: Vec<String> = it.next().ok_or("The file is empty.")?.into_iter().map(|c| c.trim().to_string()).collect();
    if columns.iter().all(String::is_empty) {
        return Err("The first row should name the columns.".into());
    }
    let rows = it.map(|r| (0..columns.len()).map(|c| r.get(c).filter(|v| !v.is_empty()).cloned()).collect()).collect();
    Ok(Source { columns, rows, cut })
}

fn json_cell(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// An array of objects, or an object a line; the columns are all the keys, in the order they first appear.
pub fn json(text: &str) -> Result<Source, String> {
    let all: Vec<serde_json::Value> = match serde_json::from_str::<serde_json::Value>(text) {
        Ok(serde_json::Value::Array(a)) => a,
        Ok(o @ serde_json::Value::Object(_)) => vec![o],
        Ok(_) => return Err("The JSON should be an array of objects.".into()),
        // Not one document: an object a line?
        Err(first) => text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .enumerate()
            .map(|(n, l)| serde_json::from_str(l).map_err(|e| if n == 0 { format!("Not JSON: {first}") } else { format!("Line {}: {e}", n + 1) }))
            .collect::<Result<_, _>>()?,
    };
    let mut columns: Vec<String> = Vec::new();
    for v in &all {
        let serde_json::Value::Object(o) = v else { return Err("Each item should be an object, like {\"name\": \"Ann\"}.".into()) };
        for k in o.keys() {
            if !columns.contains(k) {
                columns.push(k.clone());
            }
        }
    }
    let cut = all.len() > MAX_ROWS;
    let rows = all.iter().take(MAX_ROWS).map(|v| columns.iter().map(|c| v.get(c).and_then(json_cell)).collect()).collect();
    Ok(Source { columns, rows, cut })
}

/// "First Name", "first_name" and "FIRSTNAME" are one name.
fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// For each of the file's columns, the table column it goes to by name (None: skipped). A table
/// column is filled from one file column at most: the first.
pub fn match_columns(file: &[String], table: &[String]) -> Vec<Option<usize>> {
    let mut taken = vec![false; table.len()];
    let mut pick = |name: &str, exact: bool| {
        let found = table.iter().enumerate().position(|(i, t)| !taken[i] && if exact { t == name } else { plain(t) == plain(name) && !plain(t).is_empty() });
        if let Some(i) = found {
            taken[i] = true;
        }
        found
    };
    // Exact names first, so "Name" and "name" each find their own.
    let exact: Vec<Option<usize>> = file.iter().map(|f| pick(f, true)).collect();
    file.iter().zip(exact).map(|(f, e)| e.or_else(|| pick(f, false))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_is_read_with_quotes_and_empty_cells_as_null() {
        let text = "id;Name;note\n1;\"O'Neil; \"\"Jr\"\"\";\n2;Bob;\"two\nlines\"\n\n3;Cy\n";
        let s = csv(Path::new("x.csv"), text).unwrap();
        assert_eq!(s.columns, ["id", "Name", "note"]);
        assert_eq!(
            s.rows,
            vec![
                vec![Some("1".into()), Some("O'Neil; \"Jr\"".into()), None],
                vec![Some("2".into()), Some("Bob".into()), Some("two\nlines".into())],
                vec![Some("3".into()), Some("Cy".into()), None],
            ]
        );
        assert!(csv(Path::new("x.csv"), "").is_err());
        assert_eq!(csv(Path::new("x.tsv"), "a\tb\n1\t2").unwrap().rows, vec![vec![Some("1".into()), Some("2".into())]]);
    }

    #[test]
    fn json_is_read_as_an_array_or_a_line_each() {
        let s = json(r#"[{"id": 1, "name": "Ann", "tags": ["a"], "n": null}, {"id": 2, "ok": true, "name": "Bob"}]"#).unwrap();
        assert_eq!(s.columns, ["id", "name", "tags", "n", "ok"]);
        assert_eq!(s.rows[0], vec![Some("1".into()), Some("Ann".into()), Some("[\"a\"]".into()), None, None]);
        assert_eq!(s.rows[1][4].as_deref(), Some("true"));
        let lines = json("{\"a\": 1}\n\n{\"a\": 2, \"b\": \"x\"}\n").unwrap();
        assert_eq!((lines.columns.clone(), lines.rows.len()), (vec!["a".to_string(), "b".into()], 2));
        assert!(json("[1, 2]").is_err() && json("nope").is_err() && json("3").is_err());
    }

    #[test]
    fn columns_are_matched_by_name() {
        let table: Vec<String> = ["id", "first_name", "Name", "name", "created_at"].map(String::from).into();
        let file: Vec<String> = ["ID", "First Name", "name", "Name", "extra", "created_at", "id"].map(String::from).into();
        // "name" and "Name" each take the one spelled alike; so does the plain "id" (the exact one wins the column
        // from "ID"); "First Name" finds first_name.
        assert_eq!(match_columns(&file, &table), [None, Some(1), Some(3), Some(2), None, Some(4), Some(0)]);
        assert_eq!(match_columns(&["ID".to_string(), "Created At".into()], &table), [Some(0), Some(4)]);
    }

    #[test]
    fn a_file_is_read_by_its_kind() {
        let dir = std::env::temp_dir().join(format!("oskl-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (c, j, big) = (dir.join("a.csv"), dir.join("b.json"), dir.join("big.csv"));
        std::fs::write(&c, "\u{feff}a,b\n1,2\n").unwrap();
        std::fs::write(&j, "[{\"a\": 1}]").unwrap();
        std::fs::write(&big, format!("a\n{}", "1\n".repeat(MAX_ROWS + 5))).unwrap();
        assert_eq!(read(&c).unwrap().columns, ["a", "b"], "a byte order mark isn't part of the first name");
        assert_eq!(read(&j).unwrap().rows.len(), 1);
        let s = read(&big).unwrap();
        assert!(s.cut && s.rows.len() == MAX_ROWS, "{} rows", s.rows.len());
        assert!(read(&dir.join("missing.csv")).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
