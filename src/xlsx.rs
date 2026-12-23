//! Excel workbooks (.xlsx; the older kinds in `old` and `loose`), read quickly: the sheets at the same time, their cells by a scanner of
//! their own (a sheet is little else than cells), kept in 12 bytes each. A number is written the way
//! its format says only when it's shown or copied.

use crate::office::{Styles, Zip, attr, entity, format_number, guarded, is_date, local, read_styles, theme_colors, unescape};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

mod loose;
mod old;

/// Excel's own limits.
const MAX_ROWS: usize = 1_048_576;
const MAX_COLS: usize = 16_384;
/// The most cells kept of one sheet (the rest are left, and said so).
const MAX_CELLS: usize = 12_000_000;

const COL: u16 = 0x3FFF;
const TEXT: u16 = 0;
const SHARED: u16 = 1 << 14;
const NUMBER: u16 = 2 << 14;
const BLANK: u16 = 3 << 14;

/// A cell: its column and what it holds, its style, then where its text is (start and length, or
/// its place among the shared ones) or the number itself.
#[derive(Clone, Copy)]
struct Cell {
    col: u16,
    look: u16,
    a: u32,
    b: u32,
}

/// Texts one after another, by number.
#[derive(Default)]
struct Texts {
    text: String,
    ends: Vec<usize>,
}

impl Texts {
    fn get(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends.get(i - 1).copied().unwrap_or(0) };
        self.ends.get(i).map_or("", |e| &self.text[start..*e])
    }
}

/// A sheet's cells: only the ones with something in them, row by row.
pub struct Cells {
    /// Where each row's cells start, and the end of the last.
    starts: Vec<u32>,
    cells: Vec<Cell>,
    text: String,
    shared: Arc<Texts>,
    pub styles: Arc<Styles>,
}

/// A cell as the view needs it.
#[derive(Clone, Copy)]
pub struct At<'a> {
    cell: Cell,
    of: &'a Cells,
}

impl<'a> At<'a> {
    pub fn col(&self) -> usize {
        (self.cell.col & COL) as usize
    }

    pub fn look(&self) -> usize {
        self.cell.look as usize
    }

    pub fn number(&self) -> Option<f64> {
        (self.cell.col & !COL == NUMBER).then(|| f64::from_bits((self.cell.a as u64) << 32 | self.cell.b as u64))
    }

    /// A number that is a day or a time.
    pub fn is_date(&self) -> bool {
        self.of.styles.xfs.get(self.look()).is_some_and(|x| is_date(&x.format))
    }

    /// Its text, as shown.
    pub fn text(&self) -> Cow<'a, str> {
        let c = self.cell;
        match c.col & !COL {
            TEXT => Cow::Borrowed(&self.of.text[c.a as usize..(c.a + c.b) as usize]),
            SHARED => Cow::Borrowed(self.of.shared.get(c.a as usize)),
            NUMBER => Cow::Owned(format_number(self.number().unwrap_or(0.), self.of.styles.xfs.get(self.look()).map_or("General", |x| &x.format))),
            _ => Cow::Borrowed(""),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self.cell.col & !COL {
            TEXT => self.cell.b == 0,
            SHARED => self.of.shared.get(self.cell.a as usize).is_empty(),
            NUMBER => false,
            _ => true,
        }
    }
}

impl Cells {
    pub fn rows(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }

    /// A row's cells from column `from` on, by column.
    pub fn row(&self, r: usize, from: usize) -> impl DoubleEndedIterator<Item = At<'_>> {
        let cells = match (self.starts.get(r), self.starts.get(r + 1)) {
            (Some(a), Some(b)) => &self.cells[*a as usize..*b as usize],
            _ => &[],
        };
        let i = cells.partition_point(|c| ((c.col & COL) as usize) < from);
        cells[i..].iter().map(move |c| At { cell: *c, of: self })
    }

    pub fn get(&self, r: usize, c: usize) -> Option<At<'_>> {
        self.row(r, c).next().filter(|x| x.col() == c)
    }

    /// The last cell with text before column `c`.
    pub fn before(&self, r: usize, c: usize) -> Option<At<'_>> {
        self.row(r, 0).take_while(|x| x.col() < c).filter(|x| !x.is_empty()).last()
    }

    /// The furthest column used, and one.
    pub fn cols(&self) -> usize {
        self.cells.iter().map(|c| (c.col & COL) as usize + 1).max().unwrap_or(0)
    }
}

/// A sheet as read: its cells, column widths (Excel's character units, 0 hidden), merged ranges
/// (first row, col, last row, col) and row heights (points, 0 hidden).
pub struct SheetData {
    pub name: String,
    pub cells: Cells,
    pub widths: Vec<Option<f32>>,
    pub col_w: Option<f32>,
    pub merges: Vec<(usize, usize, usize, usize)>,
    pub row_h: Option<f32>,
    pub heights: Vec<(u32, f32)>,
    /// Rows and columns that stay in place.
    pub frozen: (usize, usize),
    pub grid: bool,
    /// Too big: the last cells were left out.
    pub cut: bool,
}

/// A workbook's sheets (hidden ones left out).
pub fn read(path: &Path) -> Result<Vec<SheetData>, String> {
    let path = path.to_path_buf();
    guarded(move || read_book(&path))
}

fn each_element(x: &[u8], mut f: impl FnMut(&[u8], &quick_xml::events::BytesStart)) {
    let mut r = Reader::from_reader(x);
    let mut buf = Vec::new();
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) => f(local(e.name().as_ref()), &e),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
}

/// By what's in the file, whatever its name says.
fn read_book(path: &Path) -> Result<Vec<SheetData>, String> {
    let mut start = [0u8; 8];
    let n = std::io::Read::read(&mut std::fs::File::open(path).map_err(|e| e.to_string())?, &mut start).map_err(|e| e.to_string())?;
    if start.starts_with(b"PK") {
        return read_zipped(path);
    }
    // A new file: nothing written in it yet.
    if n == 0 {
        return Ok(vec![blank("Sheet1".into(), Default::default())]);
    }
    let b = std::fs::read(path).map_err(|e| e.to_string())?;
    if start == *old::COMPOUND {
        old::read(&old::unwrap(&b)?)
    } else if old::is_bare(&b) {
        old::read(&b)
    } else {
        loose::read(&b)
    }
}

fn read_zipped(path: &Path) -> Result<Vec<SheetData>, String> {
    let mut z = Zip::open(path)?;
    // How each cell style looks, and how it shows numbers.
    let theme = z.read("xl/theme/theme1.xml").map(|x| theme_colors(&x)).unwrap_or_default();
    let styles = Arc::new(z.read("xl/styles.xml").map(|x| read_styles(&x, &theme)).unwrap_or_default());
    let mut rels: HashMap<String, String> = HashMap::new();
    if let Some(x) = z.read("xl/_rels/workbook.xml.rels") {
        each_element(&x, |name, e| {
            if name == b"Relationship"
                && let (Some(id), Some(t)) = (attr(e, b"Id"), attr(e, b"Target"))
            {
                let t = t.trim_start_matches('/');
                rels.insert(id, if t.starts_with("xl/") { t.to_string() } else { format!("xl/{t}") });
            }
        });
    }
    // Sheet names, in order, and their files.
    let mut found: Vec<(String, String, bool)> = Vec::new();
    if let Some(x) = z.read("xl/workbook.xml") {
        each_element(&x, |name, e| {
            if name == b"sheet"
                && let Some(file) = attr(e, b"id").and_then(|id| rels.get(&id).cloned())
            {
                let hidden = attr(e, b"state").is_some_and(|s| s != "visible");
                found.push((attr(e, b"name").unwrap_or_default(), file, hidden));
            }
        });
    }
    if found.iter().any(|f| !f.2) {
        found.retain(|f| !f.2);
    }
    if found.is_empty() {
        return Err("no sheets in this workbook".into());
    }
    let strings = z.packed("xl/sharedStrings.xml");
    let sheets: Vec<_> = found.into_iter().filter_map(|(name, file, _)| Some((name, z.packed(&file)?))).collect();
    drop(z);
    // The texts and every sheet at the same time, a few at once.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4).min(sheets.len());
    let shared = std::thread::scope(|s| {
        let strings = s.spawn(|| strings.and_then(|p| p.unpack()).map(|x| read_strings(&x)).unwrap_or_default());
        let running: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    while let Some((name, packed)) = sheets.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        if let Some(x) = packed.unpack() {
                            let i = sheets.iter().position(|s| std::ptr::eq(&s.1, packed)).unwrap_or(0);
                            let sheet = read_sheet(name.clone(), &x, &styles);
                            done.lock().unwrap().push((i, sheet));
                        }
                    }
                })
            })
            .collect();
        let mut whole = true;
        for r in running {
            whole &= r.join().is_ok();
        }
        strings.join().ok().filter(|_| whole)
    });
    let shared = Arc::new(shared.ok_or("this file has something this reader doesn't understand")?);
    let mut out = done.into_inner().unwrap();
    out.sort_by_key(|(i, _)| *i);
    Ok(out
        .into_iter()
        .map(|(_, mut s)| {
            s.cells.shared = shared.clone();
            s
        })
        .collect())
}

/// Shared strings: most text lives there, cells point to it.
fn read_strings(x: &[u8]) -> Texts {
    let mut out = Texts::default();
    let (mut in_t, mut phonetic) = (false, false);
    let mut r = Reader::from_reader(x);
    let mut buf = Vec::new();
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"t" => in_t = !phonetic,
                b"rPh" => phonetic = true,
                _ => {}
            },
            Ok(Event::Text(t)) if in_t => match std::str::from_utf8(&t) {
                Ok(s) => out.text.push_str(s),
                Err(_) => out.text.push_str(&String::from_utf8_lossy(&t)),
            },
            Ok(Event::CData(t)) if in_t => out.text.push_str(&String::from_utf8_lossy(&t)),
            Ok(Event::GeneralRef(g)) if in_t => out.text.push_str(&entity(&g)),
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"t" => in_t = false,
                b"rPh" => phonetic = false,
                b"si" => out.ends.push(out.text.len()),
                _ => {}
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"si" => out.ends.push(out.text.len()),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// "B12" → (11, 1): zero-based row and column.
fn cell_ref(r: &[u8]) -> Option<(usize, usize)> {
    let (mut col, mut row) = (0usize, 0usize);
    for c in r {
        match c {
            b'A'..=b'Z' | b'a'..=b'z' if row == 0 => col = col.checked_mul(26)?.checked_add((c.to_ascii_uppercase() - b'A') as usize + 1)?,
            b'0'..=b'9' => row = row.checked_mul(10)?.checked_add((c - b'0') as usize)?,
            b'$' => {}
            _ => return None,
        }
    }
    Some((row.checked_sub(1)?, col.checked_sub(1)?))
}

/// The attributes in a tag's text: (name, value as written).
fn attrs(mut t: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let eq = memchr::memchr(b'=', t)?;
        let name = t[..eq].trim_ascii();
        let name = name.rsplit(|c| c.is_ascii_whitespace()).next().unwrap_or(name);
        let rest = t[eq + 1..].trim_ascii_start();
        let quote = *rest.first()?;
        let end = memchr::memchr(quote, &rest[1..])? + 1;
        t = &rest[end + 1..];
        Some((name, &rest[1..end]))
    })
}

fn num<T: std::str::FromStr>(b: &[u8]) -> Option<T> {
    std::str::from_utf8(b).ok()?.trim().parse().ok()
}

fn yes(v: &[u8]) -> bool {
    v == b"1" || v == b"true"
}

/// A sheet with nothing in it.
fn blank(name: String, styles: Arc<Styles>) -> SheetData {
    SheetData { name, cells: Cells { starts: vec![0], cells: Vec::new(), text: String::new(), shared: Default::default(), styles }, widths: Vec::new(), col_w: None, merges: Vec::new(), row_h: None, heights: Vec::new(), frozen: (0, 0), grid: true, cut: false }
}

/// A text added to a sheet's, and the cell that points to it.
fn keep(all: &mut String, t: &str) -> (u16, u32, u32) {
    let at = all.len() as u32;
    all.push_str(t);
    (TEXT, at, t.len() as u32)
}

/// Cells in any order, put in their places (the last one of two in the same place stays).
fn fill(s: &mut SheetData, mut all: Vec<(u32, Cell)>) {
    all.sort_by_key(|(r, c)| (*r, c.col & COL));
    s.cells.starts = vec![0];
    s.cells.cells = Vec::with_capacity(all.len());
    let mut last = None;
    for (r, c) in all {
        while s.cells.starts.len() <= r as usize {
            s.cells.starts.push(s.cells.cells.len() as u32);
        }
        if last.replace((r, c.col & COL)) == Some((r, c.col & COL)) {
            s.cells.cells.pop();
        }
        s.cells.cells.push(c);
    }
    if last.is_some() {
        s.cells.starts.push(s.cells.cells.len() as u32);
    }
    s.heights.sort_by_key(|h| h.0);
    s.heights.dedup_by_key(|h| h.0);
    s.cells.text.shrink_to_fit();
}

fn read_sheet(name: String, x: &[u8], styles: &Arc<Styles>) -> SheetData {
    // The cells are between <sheetData> and </sheetData>; what's around them is small.
    let find = |from: usize| memchr::memmem::find(&x[from..], b"sheetData").map(|i| from + i);
    let open = find(0);
    let close = open.and_then(|o| memchr::memmem::rfind(x, b"sheetData").filter(|c| *c > o));
    let tag = |i: usize| memchr::memrchr(b'<', &x[..i]).unwrap_or(i);
    let (before, body, after) = match (open, close) {
        (Some(o), Some(c)) => (&x[..tag(o)], &x[o..tag(c)], &x[c..]),
        (Some(o), None) => (&x[..tag(o)], &x[..0], &x[o..]),
        _ => (x, &x[..0], &x[..0]),
    };
    // Up to the end of the tag the cut left open.
    let after = memchr::memchr(b'>', after).map_or(&after[..0], |i| &after[i + 1..]);
    let mut s = blank(name, styles.clone());
    let mut hidden_rows = false;
    each_element(before, |name, e| {
        let f = |k: &[u8]| attr(e, k).and_then(|v| v.parse::<f32>().ok());
        let on = |k: &[u8]| attr(e, k).is_some_and(|v| yes(v.as_bytes()));
        match name {
            b"sheetView" => s.grid = attr(e, b"showGridLines").is_none_or(|v| yes(v.as_bytes())),
            b"pane" if attr(e, b"state").is_some_and(|v| v.starts_with("frozen")) => s.frozen = (f(b"ySplit").unwrap_or(0.) as usize, f(b"xSplit").unwrap_or(0.) as usize),
            b"sheetFormatPr" => {
                s.row_h = f(b"defaultRowHeight");
                s.col_w = f(b"defaultColWidth");
                hidden_rows = on(b"zeroHeight");
            }
            b"col" => {
                let (min, max) = (f(b"min").unwrap_or(1.) as usize, f(b"max").unwrap_or(1.) as usize);
                let w = if on(b"hidden") { Some(0.) } else { f(b"width") };
                for c in min.saturating_sub(1)..max.min(1024) {
                    if s.widths.len() <= c {
                        s.widths.resize(c + 1, None);
                    }
                    s.widths[c] = w;
                }
            }
            _ => {}
        }
    });
    read_cells(body, &mut s, styles);
    if hidden_rows {
        s.row_h = Some(0.);
    }
    each_element(after, |name, e| {
        if name == b"mergeCell"
            && let Some((a, b)) = attr(e, b"ref").and_then(|r| r.split_once(':').map(|(a, b)| (cell_ref(a.as_bytes()), cell_ref(b.as_bytes()))))
            && let (Some(a), Some(b)) = (a, b)
        {
            s.merges.push((a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)));
        }
    });
    s
}

fn read_cells(b: &[u8], s: &mut SheetData, styles: &Styles) {
    let visible: Vec<bool> = styles.xfs.iter().map(|x| x.look.visible()).collect();
    let mut late: Vec<(usize, Cell)> = Vec::new();
    let mut last: Option<(usize, usize)> = None;
    // The cell being read.
    let (mut row, mut col, mut kind, mut look) = (0usize, 0usize, 0u8, 0usize);
    let (mut next_row, mut next_col) = (0usize, 0usize);
    let mut val: Vec<u8> = Vec::new();
    let mut in_value = false;
    let mut i = 0;
    while let Some(lt) = memchr::memchr(b'<', &b[i..]).map(|n| i + n) {
        if in_value {
            val.extend_from_slice(&b[i..lt]);
        }
        if b[lt..].starts_with(b"<!") {
            let (cdata, end): (bool, &[u8]) = if b[lt..].starts_with(b"<![CDATA[") { (true, b"]]>") } else { (false, b"-->") };
            let Some(e) = memchr::memmem::find(&b[lt..], end).map(|n| lt + n) else { break };
            if cdata && in_value {
                // As it reads once unescaped, like the rest.
                val.extend(quick_xml::escape::escape(String::from_utf8_lossy(&b[lt + 9..e])).as_bytes());
            }
            i = e + 3;
            continue;
        }
        let Some(gt) = memchr::memchr(b'>', &b[lt..]).map(|n| lt + n) else { break };
        i = gt + 1;
        let closing = b.get(lt + 1) == Some(&b'/');
        let empty = b[gt - 1] == b'/';
        let inner = &b[lt + 1 + closing as usize..gt - (empty && gt > lt + 1) as usize];
        let name_end = inner.iter().position(|c| c.is_ascii_whitespace()).unwrap_or(inner.len());
        let rest = &inner[name_end..];
        match (local(&inner[..name_end]), closing) {
            (b"row", false) => {
                let (mut ht, mut hidden) = (None, false);
                for (k, v) in attrs(rest) {
                    match k {
                        b"r" => next_row = num::<usize>(v).map_or(next_row, |n| n.saturating_sub(1)),
                        b"ht" => ht = num::<f32>(v),
                        b"hidden" => hidden = yes(v),
                        _ => {}
                    }
                }
                if next_row < MAX_ROWS
                    && let Some(h) = if hidden { Some(0.) } else { ht }
                {
                    s.heights.push((next_row as u32, h));
                }
                row = next_row;
                next_col = 0;
                next_row += 1;
            }
            (b"c", false) => {
                (col, kind, look) = (next_col, b'n', 0);
                for (k, v) in attrs(rest) {
                    match k {
                        b"r" => {
                            if let Some((r, c)) = cell_ref(v) {
                                (row, col) = (r, c);
                                next_row = r + 1;
                            }
                        }
                        b"s" => look = num(v).unwrap_or(0),
                        b"t" => {
                            kind = match v {
                                b"s" => b's',
                                b"b" => b'b',
                                b"n" => b'n',
                                _ => b't',
                            }
                        }
                        _ => {}
                    }
                }
                next_col = col + 1;
                val.clear();
                in_value = false;
            }
            (b"v" | b"t", false) => in_value = !empty,
            (b"v" | b"t", true) => in_value = false,
            _ => {}
        }
        // The cell is whole.
        if !(local(&inner[..name_end]) == b"c" && (closing || empty)) {
            continue;
        }
        if row >= MAX_ROWS || col >= MAX_COLS {
            continue;
        }
        if s.cells.cells.len() + late.len() >= MAX_CELLS || s.cells.text.len() + val.len() > u32::MAX as usize {
            s.cut = true;
            break;
        }
        let styled = visible.get(look).copied().unwrap_or(false);
        let text = |s: &mut SheetData, t: &str| {
            let at = s.cells.text.len() as u32;
            s.cells.text.push_str(t);
            (TEXT, at, t.len() as u32)
        };
        let (tag, a, bits) = match kind {
            _ if val.is_empty() => (BLANK, 0, 0),
            b's' => match num::<u32>(&val) {
                Some(n) => (SHARED, n, 0),
                None => (BLANK, 0, 0),
            },
            b'b' => text(s, if val.trim_ascii() == b"1" { "TRUE" } else { "FALSE" }),
            b'n' => match num::<f64>(&val) {
                Some(n) => (NUMBER, (n.to_bits() >> 32) as u32, n.to_bits() as u32),
                None => text(s, &unescape(&val)),
            },
            _ => match std::str::from_utf8(&val) {
                Ok(t) if memchr::memchr(b'&', &val).is_none() => text(s, t),
                _ => text(s, &unescape(&val)),
            },
        };
        if tag == BLANK && !styled {
            continue;
        }
        let cell = Cell { col: col as u16 | tag, look: look.min(u16::MAX as usize) as u16, a, b: bits };
        if last.is_some_and(|l| (row, col) <= l) {
            late.push((row, cell));
            continue;
        }
        last = Some((row, col));
        // Its row starts here (and the empty ones before it).
        while s.cells.starts.len() <= row {
            s.cells.starts.push(s.cells.cells.len() as u32);
        }
        s.cells.cells.push(cell);
    }
    if last.is_some() {
        s.cells.starts.push(s.cells.cells.len() as u32);
    }
    // Cells written out of order (not by Excel): put in their places.
    if !late.is_empty() {
        let old = std::mem::take(&mut s.cells.cells);
        let mut all: Vec<(usize, Cell)> = s.cells.starts.windows(2).enumerate().flat_map(|(r, w)| old[w[0] as usize..w[1] as usize].iter().map(move |c| (r, *c))).collect();
        all.extend(late);
        all.sort_by_key(|(r, c)| (*r, c.col & COL));
        s.cells.starts = vec![0];
        for (r, c) in all {
            while s.cells.starts.len() <= r {
                s.cells.starts.push(s.cells.cells.len() as u32);
            }
            s.cells.cells.push(c);
        }
        s.cells.starts.push(s.cells.cells.len() as u32);
    }
    s.heights.sort_by_key(|h| h.0);
    s.heights.dedup_by_key(|h| h.0);
    s.cells.cells.shrink_to_fit();
    s.cells.text.shrink_to_fit();
}

/// A sheet from its text (tests).
#[cfg(test)]
pub fn read_text(x: &str) -> SheetData {
    read_sheet("Sheet".into(), x.as_bytes(), &Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_bytes(name: &str, b: &[u8]) -> Result<Vec<SheetData>, String> {
        let p = std::env::temp_dir().join(format!("oskl-{}-{name}.xls", std::process::id()));
        std::fs::write(&p, b).unwrap();
        let out = read(&p);
        std::fs::remove_file(p).ok();
        out
    }

    /// Any file, printed: OSKL_XLS=path.
    #[test]
    fn a_given_file_reads() {
        let Some(p) = std::env::var_os("OSKL_XLS") else { return };
        for s in read(Path::new(&p)).unwrap() {
            println!("{} {}x{} {:?} {:?}", s.name, s.cells.rows(), s.cells.cols(), &s.widths[..s.widths.len().min(9)], s.merges.first());
            (0..s.cells.rows().min(5)).for_each(|r| println!("{:?}", row(&s, r)));
        }
    }

    #[test]
    fn a_blank_file_is_an_empty_sheet() {
        let s = read_bytes("blank", b"").unwrap();
        assert_eq!((s.len(), s[0].name.as_str(), s[0].cells.rows()), (1, "Sheet1", 0));
        assert_eq!(read_bytes("spaces", b"\n \n").unwrap()[0].cells.cols(), 0);
    }

    #[test]
    fn old_workbooks_read_as_sheets() {
        let book = old::tests::records_97();
        let file = old::tests::compound(book.clone(), "Workbook");
        if let Some(p) = std::env::var_os("OSKL_XLS_OUT") {
            std::fs::write(p, &file).unwrap();
        }
        for file in [&file, &book] {
            let sheets = read_bytes("old", file).unwrap();
            assert_eq!((sheets.len(), sheets[0].name.as_str()), (1, "Orders"));
            let s = &sheets[0];
            assert_eq!(row(s, 0), [(0, "Item".into()), (1, "Größe 日".into())]);
            assert_eq!(row(s, 1), [(0, "Pen and paper".into()), (1, "2.5".into()), (2, "2026-03-14".into())], "a text cut in two is whole");
            assert_eq!(row(s, 2), [(0, "12.34".into()), (1, "-7.00".into()), (2, "TRUE".into()), (3, "#DIV/0!".into())]);
            assert_eq!(row(s, 3), [(0, "3.5".into()), (1, "ab".into())], "formulas show their results");
            assert_eq!((s.frozen, s.merges.as_slice(), s.widths.as_slice()), ((1, 0), &[(4, 0, 5, 1)][..], &[None, Some(20.)][..]));
            assert_eq!(s.heights[1], (1, 30.));
            let look = &s.cells.styles.xfs[s.cells.get(0, 0).unwrap().look()].look;
            assert!(look.bold && look.align == 2 && look.color == Some(0xFF0000) && look.fill == Some(0xFFFF00) && look.borders == 10, "{look:?}");
        }
        // Cut short, or bytes changed: an error or what's left of it, never a crash.
        for n in (0..file.len()).step_by(37) {
            read_bytes("cut", &file[..n]).ok();
            let mut bad = file.clone();
            bad[n] ^= 0xFF;
            read_bytes("bad", &bad).ok();
        }
        let locked = read_bytes("locked", &old::tests::compound(vec![1; 5000], "EncryptedPackage"));
        assert!(locked.is_err_and(|e| e.contains("password")));
    }

    #[test]
    fn other_files_named_xls_open_as_excel_opens_them() {
        // A web page, as many sites hand out.
        let page = "<html><head><meta charset=\"utf-8\"><style>td{color:red}</style></head><body><h3>Orders &amp; more</h3><table border=1><tr><th>Item</th><th colspan='2'>Price</th></tr>\n<TR><TD rowspan=\"2\">Pen<br>bl&eacute;ue</TD><TD>1.50</TD><td>007</td></TR><tr><td>42</td><td>&nbsp;x  y</td></tr></table></body></html>";
        let s = &read_bytes("page", page.as_bytes()).unwrap()[0];
        assert_eq!(row(s, 0), [(0, "Orders & more".into())]);
        assert_eq!(row(s, 1), [(0, "Item".into()), (1, "Price".into())]);
        assert_eq!(row(s, 2), [(0, "Pen\nbléue".into()), (1, "1.50".into()), (2, "007".into())], "as written");
        assert_eq!(row(s, 3), [(1, "42".into()), (2, "x y".into())], "past the cell that reaches down");
        assert_eq!(s.merges, [(1, 1, 1, 2), (2, 0, 3, 0)]);
        assert!(s.cells.get(3, 1).unwrap().number() == Some(42.) && s.cells.get(2, 2).unwrap().number().is_none());
        // Values: tabs in UTF-16 (Excel's "Unicode text"), semicolons in an old encoding, Excel's first line.
        let wide: Vec<u8> = std::iter::once(0xFEFF).chain("a\tb\r\n\"x\ty\"\té\r\n".encode_utf16()).flat_map(u16::to_le_bytes).collect();
        let s = &read_bytes("wide", &wide).unwrap()[0];
        assert_eq!((row(s, 0), row(s, 1)), (vec![(0, "a".into()), (1, "b".into())], vec![(0, "x\ty".into()), (1, "é".into())]));
        assert_eq!(row(&read_bytes("latin", b"caf\xE9;2\n").unwrap()[0], 0), [(0, "café".into()), (1, "2".into())]);
        assert_eq!(row(&read_bytes("sep", b"sep=|\r\na,b|c\r\n").unwrap()[0], 0), [(0, "a,b".into()), (1, "c".into())]);
        // Excel 2003's XML.
        let book = r#"<?xml version="1.0"?><Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet" xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet"><Worksheet ss:Name="One"><Table><Row><Cell><Data ss:Type="String">a &amp; b</Data></Cell><Cell ss:Index="3" ss:MergeAcross="1"><Data ss:Type="Number">7</Data></Cell></Row><Row ss:Index="4"><Cell><Data ss:Type="DateTime">2026-03-14T00:00:00.000</Data></Cell></Row></Table></Worksheet><Worksheet ss:Name="Two"><Table/></Worksheet></Workbook>"#;
        let s = read_bytes("xml", book.as_bytes()).unwrap();
        assert_eq!(s.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
        assert_eq!((row(&s[0], 0), row(&s[0], 3)), (vec![(0, "a & b".into()), (2, "7".into())], vec![(0, "2026-03-14".into())]));
        assert_eq!(s[0].merges, [(0, 2, 0, 3)]);
        assert!(read_bytes("pdf", b"%PDF-1.7 ...").is_err_and(|e| e.contains("a PDF")));
        assert!(read_bytes("junk", &[1, 2, 3, 4, 5, 6, 7, 8, 14, 15, 16]).is_err());
    }

    fn row(s: &SheetData, r: usize) -> Vec<(usize, String)> {
        s.cells.row(r, 0).map(|c| (c.col(), c.text().into_owned())).collect()
    }

    #[test]
    fn workbooks_read_as_sheets() {
        let p = std::env::temp_dir().join(format!("oskl-{}.xlsx", std::process::id()));
        crate::office::tests::zip(&p, &[
            ("xl/workbook.xml", r#"<workbook><sheets><sheet name="Orders" sheetId="1" r:id="rId1"/><sheet name="Secret" sheetId="3" state="hidden" r:id="rId1"/><sheet name="Empty" sheetId="2" r:id="rId2"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="/xl/worksheets/sheet2.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", r#"<sst><si><t>Item</t></si><si><r><t>Pen</t></r><r><t xml:space="preserve"> &amp; ink</t></r></si><si><t>When</t></si></sst>"#),
            ("xl/styles.xml", r#"<styleSheet><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/></cellXfs></styleSheet>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetViews><sheetView showGridLines="0"><pane xSplit="1" ySplit="2" topLeftCell="B3" state="frozen"/></sheetView></sheetViews><cols><col min="2" max="3" width="20"/><col min="4" max="4" width="9" hidden="1"/></cols><sheetData><row r="1" ht="30" customHeight="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>2</v></c></row><row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2"><f>A1&gt;2</f><v>2.5</v></c><c r="C2" s="1"><v>46095</v></c><c r="D2" t="b"><v>1</v></c></row><row r="4"><c t="inlineStr"><is><t>a &lt; b</t></is></c><c t="str"><v><![CDATA[c & d]]></v></c></row><row r="3"><c r="B3"><v>-7</v></c></row></sheetData><mergeCells count="1"><mergeCell ref="A5:B6"/></mergeCells></worksheet>"#),
            ("xl/worksheets/sheet2.xml", r#"<worksheet><sheetData/></worksheet>"#),
        ]);
        let sheets = read(&p).unwrap();
        std::fs::remove_file(p).ok();
        assert_eq!(sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Orders", "Empty"], "the hidden one is left out");
        let s = &sheets[0];
        assert_eq!(row(s, 0), [(0, "Item".into()), (2, "When".into())]);
        assert_eq!(row(s, 1), [(0, "Pen & ink".into()), (1, "2.5".into()), (2, "2026-03-14".into()), (3, "TRUE".into())]);
        assert_eq!(row(s, 2), [(1, "-7".into())], "a row out of order is in its place");
        assert_eq!(row(s, 3), [(0, "a < b".into()), (1, "c & d".into())], "cells without their names follow on");
        assert_eq!((s.cells.rows(), s.cells.cols(), sheets[1].cells.rows()), (4, 4, 0));
        assert_eq!((s.frozen, s.grid, s.heights.as_slice(), s.merges.as_slice()), ((2, 1), false, &[(0, 30.)][..], &[(4, 0, 5, 1)][..]));
        assert_eq!(s.widths, [None, Some(20.), Some(20.), Some(0.)]);
        assert!(s.cells.get(1, 2).unwrap().is_date() && s.cells.get(1, 1).unwrap().number() == Some(2.5) && s.cells.get(0, 1).is_none());
    }
}
