//! Files named .xls that aren't workbooks: the web page, XML or list of values that many sites
//! hand out as an "Excel" download (Excel opens them too), and one with nothing in it yet.

use super::*;
use crate::office::{Look, Xf};
use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252};

/// Text kept as a Windows code page has it (an old workbook's).
pub fn decode_page(b: &[u8], page: u16) -> String {
    let label = match page {
        1200 => "utf-16le".to_string(),
        932 => "shift_jis".into(),
        936 => "gbk".into(),
        949 => "euc-kr".into(),
        950 => "big5".into(),
        10000 | 0x8000 => "macintosh".into(),
        65001 => "utf-8".into(),
        n => format!("windows-{n}"),
    };
    Encoding::for_label(label.as_bytes()).unwrap_or(WINDOWS_1252).decode(b).0.into_owned()
}

fn decode(b: &[u8]) -> String {
    let start = &b[..b.len().min(2048)];
    let enc = Encoding::for_bom(b).map(|(e, _)| e).or_else(|| {
        // UTF-16 without its mark: every other byte of plain text is zero.
        let zeros = |odd: usize| start.iter().skip(odd).step_by(2).filter(|c| **c == 0).count() * 5 > start.len();
        if zeros(1) { Some(UTF_16LE) } else if zeros(0) { Some(UTF_16BE) } else { None }
    });
    let enc = enc.or_else(|| std::str::from_utf8(b).is_ok().then_some(UTF_8)).or_else(|| {
        let at = start.windows(8).position(|w| w.eq_ignore_ascii_case(b"charset="))? + 8;
        let name = start[at..].strip_prefix(b"\"").unwrap_or(&start[at..]);
        Encoding::for_label(&name[..name.iter().position(|c| !c.is_ascii_alphanumeric() && *c != b'-' && *c != b'_')?])
    });
    enc.unwrap_or(WINDOWS_1252).decode(b).0.into_owned()
}

pub fn read(b: &[u8]) -> Result<Vec<SheetData>, String> {
    if let Some(what) = [(&b"%PDF"[..], "a PDF"), (b"\x89PNG", "a picture"), (b"\xFF\xD8\xFF", "a picture"), (b"GIF8", "a picture"), (b"\x1F\x8B", "a compressed (.gz) file"), (b"Rar!", "a .rar archive"), (b"7z\xBC\xAF", "a .7z archive"), (b"{\\rtf", "an RTF document")].iter().find(|(s, _)| b.starts_with(s)) {
        return Err(format!("it's {} with the name of a workbook", what.1));
    }
    let t = decode(b);
    let odd = t.chars().take(4096).filter(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')).count();
    if odd > 4 {
        return Err("it isn't a workbook, or it's damaged".into());
    }
    let start = t.get(..t.floor_char_boundary(65_536)).unwrap_or(&t).to_ascii_lowercase();
    if start.contains("schemas-microsoft-com:office:spreadsheet") && start.contains("<workbook") {
        return Ok(xml(&t));
    }
    if ["<html", "<table", "<!doctype html", "<body"].iter().any(|s| start.contains(s)) {
        return Ok(vec![web_page(&t)]);
    }
    Ok(vec![values(&t)])
}

/// Plain, then bold.
fn styles() -> Arc<Styles> {
    Arc::new(Styles { xfs: [false, true].map(|bold| Xf { look: Look { bold, ..Default::default() }, format: "General".into() }).into() })
}

/// Cells as they're found.
#[derive(Default)]
struct Found {
    cells: Vec<(u32, Cell)>,
    text: String,
    cut: bool,
}

impl Found {
    fn put(&mut self, r: usize, c: usize, t: &str, bold: bool) {
        if t.is_empty() || r >= MAX_ROWS || c >= MAX_COLS {
            return;
        }
        if self.cells.len() >= MAX_CELLS || self.text.len() + t.len() > u32::MAX as usize {
            self.cut = true;
            return;
        }
        // A number only when it reads the same as one: 007 and 1.50 stay as they're written.
        let n = t.parse::<f64>().ok().filter(|n| n.is_finite() && t.len() < 16 && format_number(*n, "General") == t);
        let (tag, a, b) = n.map_or_else(|| keep(&mut self.text, t), |n| (NUMBER, (n.to_bits() >> 32) as u32, n.to_bits() as u32));
        self.cells.push((r as u32, Cell { col: c as u16 | tag, look: bold as u16, a, b }));
    }

    fn sheet(self, name: String) -> SheetData {
        let mut s = blank(name, styles());
        s.cells.text = self.text;
        s.cut = self.cut;
        // As wide as what's in them (nothing says how wide).
        let mut widths: Vec<usize> = Vec::new();
        for (r, c) in self.cells.iter().take(20_000) {
            let col = (c.col & COL) as usize;
            let len = if c.col & !COL == TEXT { s.cells.text[c.a as usize..(c.a + c.b) as usize].lines().map(|l| l.chars().count()).max().unwrap_or(0) } else { 10 };
            // (A title's own row is no measure of its column.)
            if self.cells.iter().take(20_000).filter(|x| x.0 == *r).take(2).count() < 2 && len > 40 {
                continue;
            }
            if widths.len() <= col {
                widths.resize(col + 1, 0);
            }
            widths[col] = widths[col].max(len.min(48));
        }
        s.widths = widths.into_iter().map(|w| (w > 8).then_some(w as f32 + 1.5)).collect();
        fill(&mut s, self.cells);
        s
    }
}

/// Values with commas, tabs or semicolons between them.
fn values(t: &str) -> SheetData {
    let mut t = t.trim_start_matches('\u{FEFF}');
    let mut sep = None;
    // Excel's own first line: which sign is between the values.
    if let Some(rest) = t.strip_prefix("sep=").filter(|r| r.as_bytes().get(1).is_some_and(|c| matches!(c, b'\r' | b'\n'))) {
        sep = rest.bytes().next();
        t = rest.split_once('\n').map_or("", |r| r.1);
    }
    let b = t.as_bytes();
    let sep = sep.unwrap_or_else(|| crate::table::separator(Path::new(""), t.lines().next().unwrap_or("")));
    let starts = crate::table::row_starts(b);
    let mut out = Found::default();
    for (r, a) in starts.iter().enumerate() {
        let end = starts.get(r + 1).copied().unwrap_or(b.len());
        for (c, f) in crate::table::fields(&b[*a..end], sep).iter().enumerate() {
            out.put(r, c, f.trim(), false);
        }
    }
    out.sheet("Sheet1".into())
}

/// A web page's tables, one under the other, with the text around them.
fn web_page(t: &str) -> SheetData {
    let b = t.as_bytes();
    let mut out = Found::default();
    let mut merges = Vec::new();
    // Cells reaching down into the rows below: (column, up to, last row).
    let mut down: Vec<(usize, usize, usize)> = Vec::new();
    let (mut row, mut col) = (0usize, 0usize);
    let mut table = 0usize;
    let mut text = String::new();
    // The cell being read: bold, how far right and down it reaches.
    let mut cell: Option<(bool, usize, usize)> = None;
    let mut i = 0;
    let mut close = |out: &mut Found, down: &mut Vec<(usize, usize, usize)>, text: &mut String, cell: &mut Option<(bool, usize, usize)>, row: usize, col: &mut usize| {
        let Some((bold, across, deep)) = cell.take() else { return };
        while let Some(d) = down.iter().find(|d| (d.0..d.1).contains(col) && d.2 >= row) {
            *col = d.1;
        }
        out.put(row, *col, tidy(text).as_str(), bold);
        if across > 1 || deep > 1 {
            merges.push((row, *col, row + deep - 1, *col + across - 1));
        }
        if deep > 1 {
            down.push((*col, *col + across, row + deep - 1));
        }
        *col += across;
        text.clear();
    };
    while i < b.len() {
        let Some(lt) = memchr::memchr(b'<', &b[i..]).map(|n| i + n) else {
            text.push_str(&t[i..]);
            break;
        };
        text.push_str(&t[i..lt]);
        if b[lt..].starts_with(b"<!--") {
            i = memchr::memmem::find(&b[lt..], b"-->").map_or(b.len(), |n| lt + n + 3);
            continue;
        }
        let Some(gt) = memchr::memchr(b'>', &b[lt..]).map(|n| lt + n) else { break };
        i = gt + 1;
        let inner = &b[lt + 1..gt];
        let closing = inner.first() == Some(&b'/');
        let inner = &inner[closing as usize..];
        let end = inner.iter().position(|c| c.is_ascii_whitespace() || *c == b'/').unwrap_or(inner.len());
        let name = String::from_utf8_lossy(&inner[..end]).to_ascii_lowercase();
        match (name.as_str(), closing) {
            // What isn't shown.
            ("style" | "script" | "title" | "xml", false) => {
                let until = format!("</{name}");
                i = b[i..].windows(until.len()).position(|w| w.eq_ignore_ascii_case(until.as_bytes())).map_or(b.len(), |n| i + n);
            }
            ("table", false) => {
                table += 1;
                if table == 1 {
                    // The text before it, in rows of its own.
                    for line in std::mem::take(&mut text).split('\u{1}').map(tidy).filter(|l| !l.is_empty()) {
                        out.put(row, 0, &line, false);
                        row += 1;
                    }
                    col = 0;
                }
            }
            ("table", true) => {
                if table == 1 {
                    close(&mut out, &mut down, &mut text, &mut cell, row, &mut col);
                    row += (col > 0) as usize;
                    col = 0;
                    down.clear();
                    text.clear();
                }
                table = table.saturating_sub(1);
            }
            // (A table inside a cell is that cell's text.)
            ("tr", _) if table == 1 => {
                close(&mut out, &mut down, &mut text, &mut cell, row, &mut col);
                if col > 0 {
                    row += 1;
                }
                col = 0;
                text.clear();
            }
            ("td" | "th", closing) if table == 1 => {
                close(&mut out, &mut down, &mut text, &mut cell, row, &mut col);
                if !closing {
                    let mut c = (name == "th", 1, 1);
                    for (k, v) in attrs(&inner[end..]) {
                        let n = || num::<usize>(v).unwrap_or(1).clamp(1, 1000);
                        if k.eq_ignore_ascii_case(b"colspan") {
                            c.1 = n();
                        } else if k.eq_ignore_ascii_case(b"rowspan") {
                            c.2 = n();
                        }
                    }
                    cell = Some(c);
                    text.clear();
                }
            }
            ("br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "caption", _) => text.push('\u{1}'),
            ("td" | "th", _) => text.push(' '),
            _ => {}
        }
    }
    close(&mut out, &mut down, &mut text, &mut cell, row, &mut col);
    row += (col > 0) as usize;
    for line in text.split('\u{1}').map(tidy).filter(|l| !l.is_empty()) {
        out.put(row, 0, &line, false);
        row += 1;
    }
    let mut s = out.sheet("Sheet1".into());
    s.merges = merges;
    s
}

/// Text as a page shows it: runs of spaces are one, `\u{1}` a new line.
fn tidy(t: &str) -> String {
    let t = crate::notes::clip::unescape(t);
    let lines: Vec<String> = t.split('\u{1}').map(|l| l.replace('\u{A0}', " ").split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    lines.join("\n").trim().to_string()
}

/// Excel 2003's XML: a workbook in one file.
fn xml(t: &str) -> Vec<SheetData> {
    let mut out: Vec<SheetData> = Vec::new();
    let (mut name, mut found, mut merges) = (String::new(), Found::default(), Vec::new());
    let (mut row, mut col, mut data) = (0usize, 0usize, None::<String>);
    let mut r = Reader::from_str(t);
    loop {
        let ev = r.read_event();
        let (e, empty) = match &ev {
            Ok(Event::Start(e)) => (Some(e), false),
            Ok(Event::Empty(e)) => (Some(e), true),
            _ => (None, false),
        };
        if let Some(e) = e {
            let n = |k: &[u8]| attr(e, k).and_then(|v| v.parse::<usize>().ok());
            match local(e.name().as_ref()) {
                b"Worksheet" => (name, row, col) = (attr(e, b"Name").unwrap_or_default(), 0, 0),
                b"Row" => {
                    row = n(b"Index").map_or(row, |i| i.saturating_sub(1));
                    col = 0;
                    row += empty as usize;
                }
                b"Cell" => {
                    col = n(b"Index").map_or(col, |i| i.saturating_sub(1));
                    let (across, deep) = (n(b"MergeAcross").unwrap_or(0).min(MAX_COLS), n(b"MergeDown").unwrap_or(0).min(MAX_ROWS));
                    if across + deep > 0 {
                        merges.push((row, col, row + deep, col + across));
                    }
                    col += empty as usize;
                }
                b"Data" if !empty => data = Some(String::new()),
                _ => {}
            }
            continue;
        }
        match ev {
            Ok(Event::Text(t)) => {
                if let Some(d) = &mut data {
                    d.push_str(&String::from_utf8_lossy(&t));
                }
            }
            Ok(Event::CData(t)) => {
                if let Some(d) = &mut data {
                    d.push_str(&String::from_utf8_lossy(&t));
                }
            }
            Ok(Event::GeneralRef(g)) => {
                if let Some(d) = &mut data {
                    d.push_str(&entity(&g));
                }
            }
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"Data" => {
                    // A day at midnight: "2026-03-14T00:00:00.000".
                    let d = data.take().unwrap_or_default();
                    found.put(row, col, d.strip_suffix("T00:00:00.000").unwrap_or(&d), false);
                }
                b"Cell" => col += 1,
                b"Row" => row += 1,
                b"Worksheet" => {
                    let mut s = std::mem::take(&mut found).sheet(std::mem::take(&mut name));
                    s.merges = std::mem::take(&mut merges);
                    out.push(s);
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if out.is_empty() {
        out.push(found.sheet("Sheet1".into()));
    }
    out
}
