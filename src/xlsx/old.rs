//! Workbooks from before 2007 (.xls): records one after another (BIFF 5 and 8), in a small file
//! system of their own (a "compound file").

use super::*;
use crate::office::{INDEXED, Look, Xf, builtin_format};

fn le16(b: &[u8], i: usize) -> u16 {
    b.get(i..i + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn le32(b: &[u8], i: usize) -> u32 {
    b.get(i..i + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn double(b: &[u8], i: usize) -> f64 {
    b.get(i..i + 8).map_or(0., |b| f64::from_le_bytes(b.try_into().unwrap()))
}

pub const COMPOUND: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Whether the file is a bare list of records, with no file system around it.
pub fn is_bare(b: &[u8]) -> bool {
    b.len() > 8 && b[0] == 0x09 && matches!(b[1], 0 | 2 | 4 | 8) && matches!(le16(b, 2), 4..=16)
}

/// The workbook in a file starting with `COMPOUND`.
pub fn unwrap(b: &[u8]) -> Result<Vec<u8>, String> {
    let broken = || "it's damaged, or the download stopped half way".to_string();
    let (shift, mini_shift) = (le16(b, 30) as u32, le16(b, 32) as u32);
    if !(7..=16).contains(&shift) || mini_shift >= shift {
        return Err(broken());
    }
    let size = 1usize << shift;
    let sector = |n: u32| (n as usize + 1).checked_mul(size).and_then(|at| b.get(at..(at + size).min(b.len()))).filter(|s| !s.is_empty());
    let numbers = |s: &[u8]| s.chunks_exact(4).map(|c| le32(c, 0)).collect::<Vec<_>>();
    // Which sector follows which: listed in sectors that are listed in the header, and beyond.
    let mut lists: Vec<u32> = (0..109).map(|i| le32(b, 76 + i * 4)).collect();
    let mut next = le32(b, 68);
    for _ in 0..b.len() / size {
        let Some(s) = sector(next) else { break };
        let mut more = numbers(s);
        next = more.pop().unwrap_or(u32::MAX);
        lists.extend(more);
    }
    let mut follows: Vec<u32> = Vec::new();
    for n in lists.into_iter().filter(|n| *n < 0xFFFF_FFFA) {
        let mut part = sector(n).map(numbers).unwrap_or_default();
        part.resize(size / 4, u32::MAX);
        follows.extend(part);
    }
    let chain = |mut n: u32, follows: &[u32]| {
        let mut out = Vec::new();
        while n < 0xFFFF_FFFA && out.len() <= follows.len() {
            out.push(n);
            n = follows.get(n as usize).copied().unwrap_or(u32::MAX);
        }
        out
    };
    let whole = |start: u32| chain(start, &follows).into_iter().filter_map(sector).flatten().copied().collect::<Vec<u8>>();
    let entries = whole(le32(b, 48));
    let entry = |want: &str| {
        entries.chunks_exact(128).find(|e| {
            let n = (le16(e, 64) as usize / 2).saturating_sub(1).min(31);
            let name: Vec<u16> = (0..n).map(|i| le16(e, i * 2)).collect();
            matches!(e[66], 2 | 5) && String::from_utf16_lossy(&name).eq_ignore_ascii_case(want)
        })
    };
    if entry("EncryptedPackage").is_some() {
        return Err(LOCKED.into());
    }
    let book = entry("Workbook").or_else(|| entry("Book")).ok_or("there's no workbook in it")?;
    let (start, len) = (le32(book, 116), le32(book, 120) as usize);
    let mut out = if len >= le32(b, 56) as usize {
        whole(start)
    } else {
        // A small one shares sectors with others: in the root's data, cut finer.
        let root = whole(le32(&entries, 116));
        let fine = numbers(&whole(le32(b, 60)));
        let size = 1usize << mini_shift;
        chain(start, &fine).into_iter().filter_map(|n| root.get(n as usize * size..((n as usize + 1) * size).min(root.len()))).flatten().copied().collect()
    };
    out.truncate(len);
    if out.is_empty() { Err(broken()) } else { Ok(out) }
}

const LOCKED: &str = "it's locked with a password, which only Excel can open";

/// A record's data, and what continues it: a text cut in two says again how its letters are kept.
struct Parts<'a> {
    parts: Vec<&'a [u8]>,
    part: usize,
    at: usize,
}

impl Parts<'_> {
    fn byte(&mut self) -> Option<u8> {
        while self.at >= self.parts.get(self.part)?.len() {
            (self.part, self.at) = (self.part + 1, 0);
        }
        self.at += 1;
        Some(self.parts[self.part][self.at - 1])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.byte()?, self.byte()?]))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(self.u16()? as u32 | (self.u16()? as u32) << 16)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        (0..n).try_for_each(|_| self.byte().map(|_| ()))
    }

    /// `n` letters, after the byte that says how they're kept.
    fn letters(&mut self, n: usize, mut flags: u8) -> Option<String> {
        let mut out: Vec<u16> = Vec::with_capacity(n.min(1 << 15));
        while out.len() < n {
            if self.at >= self.parts.get(self.part)?.len() {
                (self.part, self.at) = (self.part + 1, 0);
                flags = self.byte()?;
            }
            out.push(if flags & 1 != 0 { self.u16()? } else { self.byte()? as u16 });
        }
        Some(String::from_utf16_lossy(&out))
    }

    /// A text of `n` letters (BIFF 8), what else is kept of it passed over.
    fn text(&mut self, n: usize) -> Option<String> {
        let flags = self.byte()?;
        let runs = if flags & 8 != 0 { self.u16()? as usize } else { 0 };
        let more = if flags & 4 != 0 { self.u32()? as usize } else { 0 };
        let t = self.letters(n, flags)?;
        // (What follows the last text may be cut off: the text is whole.)
        self.skip(runs * 4 + more);
        Some(t)
    }
}

/// The records from `at`, up to the end of their part: what kind, where, their data.
fn records(b: &[u8], at: usize) -> impl Iterator<Item = (u16, &[u8], usize)> {
    let (mut i, mut deep) = (at, 0);
    std::iter::from_fn(move || {
        loop {
            let (id, len) = (le16(b, i), le16(b, i + 2) as usize);
            let data = b.get(i + 4..(i + 4 + len).min(b.len()))?;
            let here = i;
            i += 4 + len;
            match id {
                // A part inside this one (a chart on the sheet) is passed over.
                0x0809 => deep += 1,
                0x000A => {
                    deep -= 1;
                    if deep <= 0 {
                        return None;
                    }
                }
                _ if deep <= 1 => return Some((id, data, here)),
                _ => {}
            }
        }
    })
}

/// `data` with the CONTINUE records after it.
fn whole<'a>(b: &'a [u8], at: usize, data: &'a [u8]) -> Parts<'a> {
    let mut parts = vec![data];
    let mut i = at + 4 + data.len();
    while le16(b, i) == 0x003C {
        let len = le16(b, i + 2) as usize;
        let Some(d) = b.get(i + 4..i + 4 + len) else { break };
        parts.push(d);
        i += 4 + len;
    }
    Parts { parts, part: 0, at: 0 }
}

/// Numbers are often kept short: 30 bits of a whole one or of a fraction, maybe times 100.
fn short(rk: u32) -> f64 {
    let n = if rk & 2 != 0 { ((rk as i32) >> 2) as f64 } else { f64::from_bits(((rk & !3) as u64) << 32) };
    if rk & 1 != 0 { n / 100. } else { n }
}

fn error(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        _ => "#N/A",
    }
}

struct Font {
    look: Look,
    color: u16,
}

/// A style as the file keeps it: its colors by number.
struct Style {
    font: u16,
    format: u16,
    look: Look,
    fill: Option<u16>,
    border: u16,
}

fn style(d: &[u8], new: bool) -> Style {
    let mut look = Look { borders: 0, ..Default::default() };
    let align = d.get(6).copied().unwrap_or(0);
    look.align = match align & 7 {
        1 | 5 => 1,
        2 | 6 => 2,
        3 => 3,
        _ => 0,
    };
    look.wrap = align & 8 != 0;
    look.valign = match align >> 4 & 7 {
        0 => 2,
        1 => 1,
        _ => 0,
    };
    // How each side is drawn (left, right, top, bottom), its color, then the fill's pattern and color.
    let (sides, colors, pattern, fill) = if new {
        look.indent = d.get(8).copied().unwrap_or(0) & 15;
        let (a, b, c) = (le32(d, 10), le32(d, 14), le16(d, 18));
        ([a & 15, a >> 4 & 15, a >> 8 & 15, a >> 12 & 15], [a >> 16 & 127, a >> 23 & 127, b & 127, b >> 7 & 127], b >> 26, c & 127)
    } else {
        let (c, a, b, e) = (le16(d, 8), le16(d, 10) as u32, le16(d, 12) as u32, le16(d, 14) as u32);
        ([b >> 3 & 7, b >> 6 & 7, b & 7, a >> 6 & 7], [e & 127, e >> 7 & 127, b >> 9 & 127, a >> 9 & 127], a & 63, c & 127)
    };
    let mut border = 0;
    for (i, kind) in sides.into_iter().enumerate().filter(|(_, k)| *k != 0) {
        look.borders |= 1 << i;
        look.border_w = look.border_w.max(match kind {
            5 | 6 => 2.,
            2 | 8 | 10 | 12 | 13 => 1.5,
            _ => 1.,
        });
        border = colors[i] as u16;
    }
    Style { font: le16(d, 0), format: le16(d, 2), look, fill: (pattern != 0).then_some(fill), border }
}

/// The sheets of a workbook's records.
pub fn read(b: &[u8]) -> Result<Vec<SheetData>, String> {
    let new = match (le16(b, 0), le16(b, 4)) {
        (0x0809, 0x0600) => true,
        (0x0809, 0x0500) => false,
        _ => return Err("it's from before Excel 5 (1993), which this reader doesn't know".into()),
    };
    let mut page = 1252;
    // A short text: how many letters (in one byte, or two), then the letters.
    let text = |d: &[u8], at: usize, wide: bool, page: u16| -> Option<String> {
        let n = if wide { le16(d, at) as usize } else { *d.get(at)? as usize };
        let from = at + 1 + wide as usize;
        let rest = d.get(from..)?;
        if new { Parts { parts: vec![rest], part: 0, at: 0 }.text(n) } else { Some(loose::decode_page(&rest[..n.min(rest.len())], page)) }
    };
    let (mut fonts, mut formats, mut found, mut named) = (Vec::new(), HashMap::new(), Vec::new(), Vec::new());
    let mut palette = INDEXED;
    let mut shared = Texts::default();
    let mut from_1904 = false;
    for (id, d, at) in records(b, 0) {
        match id {
            0x002F => return Err(LOCKED.into()),
            0x0042 => page = le16(d, 0),
            0x0022 => from_1904 = le16(d, 0) == 1,
            0x0085 => {
                // (Sheets, not charts or macros; the hidden ones only when there's nothing else.)
                if d.get(5) == Some(&0) {
                    named.push((text(d, 6, false, page).unwrap_or_default(), le32(d, 0) as usize, d[4] & 3 != 0));
                }
            }
            0x0031 => {
                let flags = le16(d, 2);
                fonts.push(Font {
                    look: Look { bold: le16(d, 6) >= 600, italic: flags & 2 != 0, strike: flags & 8 != 0, underline: d.get(10).is_some_and(|u| *u != 0), size: Some(le16(d, 0) as f32 / 20.).filter(|s| *s > 0.), ..Default::default() },
                    color: le16(d, 4),
                });
            }
            0x041E => {
                formats.insert(le16(d, 0), text(d, 2, new, page).unwrap_or_default());
            }
            0x00E0 => found.push(style(d, new)),
            0x0092 => {
                for (i, c) in d.get(2..).unwrap_or(&[]).chunks_exact(4).take(56).enumerate() {
                    palette[i + 8] = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
                }
            }
            0x00FC => {
                let mut p = whole(b, at, d);
                p.skip(4);
                for _ in 0..p.u32().unwrap_or(0) {
                    let Some(t) = p.u16().and_then(|n| p.text(n as usize)) else { break };
                    shared.text.push_str(&t);
                    shared.ends.push(shared.text.len());
                }
            }
            _ => {}
        }
    }
    let color = |i: u16| palette.get(i as usize).copied();
    let xfs = found
        .into_iter()
        .map(|s| {
            // (There's no font 4: a slip of Excel's own, kept ever since.)
            let font = fonts.get(if s.font > 4 { s.font - 1 } else { s.font } as usize);
            let mut look = s.look;
            if let Some(f) = font {
                look = Look { bold: f.look.bold, italic: f.look.italic, strike: f.look.strike, underline: f.look.underline, size: f.look.size, color: color(f.color), ..look };
            }
            look.fill = s.fill.and_then(color);
            look.border_color = Some(s.border).filter(|_| look.borders != 0).and_then(color);
            Xf { look, format: formats.get(&s.format).cloned().unwrap_or_else(|| builtin_format(s.format as u32).to_string()) }
        })
        .collect();
    let styles = Arc::new(Styles { xfs });
    if named.iter().any(|s| !s.2) {
        named.retain(|s| !s.2);
    }
    if named.is_empty() {
        return Err("no sheets in this workbook".into());
    }
    let shared = Arc::new(shared);
    Ok(named.into_iter().map(|(name, at, _)| sheet(name, b, at, &styles, &shared, from_1904, &|d, at| text(d, at, true, page))).collect())
}

fn sheet(name: String, b: &[u8], at: usize, styles: &Arc<Styles>, shared: &Arc<Texts>, from_1904: bool, text: &dyn Fn(&[u8], usize) -> Option<String>) -> SheetData {
    let mut s = blank(name, styles.clone());
    s.cells.shared = shared.clone();
    let visible: Vec<bool> = styles.xfs.iter().map(|x| x.look.visible()).collect();
    let dates: Vec<bool> = styles.xfs.iter().map(|x| is_date(&x.format)).collect();
    let mut cells = Vec::new();
    // A formula whose text comes in the next record.
    let mut waits: Option<(u16, u16, u16)> = None;
    let mut split = (0, 0);
    let mut frozen = false;
    for (id, d, at) in records(b, at) {
        let (r, c, xf) = (le16(d, 0), le16(d, 2), le16(d, 4));
        if cells.len() >= MAX_CELLS || s.cells.text.len() > u32::MAX as usize - 0x1_0000 {
            s.cut = true;
            break;
        }
        let number = |n: f64, xf: u16| {
            let n = if from_1904 && dates.get(xf as usize) == Some(&true) { n + 1462. } else { n };
            (NUMBER, (n.to_bits() >> 32) as u32, n.to_bits() as u32)
        };
        let mut put = |r: u16, c: u16, xf: u16, (tag, a, b): (u16, u32, u32)| {
            if (c as usize) < MAX_COLS && (tag != BLANK || visible.get(xf as usize) == Some(&true)) {
                cells.push((r as u32, Cell { col: c | tag, look: xf, a, b }));
            }
        };
        match id {
            0x00FD => put(r, c, xf, (SHARED, le32(d, 6), 0)),
            0x0204 | 0x00D6 => {
                let t = text(d, 6).unwrap_or_default();
                put(r, c, xf, keep(&mut s.cells.text, &t));
            }
            0x0203 => put(r, c, xf, number(double(d, 6), xf)),
            0x027E => put(r, c, xf, number(short(le32(d, 6)), xf)),
            0x00BD => {
                for (i, x) in d.get(4..d.len().saturating_sub(2)).unwrap_or(&[]).chunks_exact(6).enumerate() {
                    put(r, c.saturating_add(i as u16), le16(x, 0), number(short(le32(x, 2)), le16(x, 0)));
                }
            }
            0x0201 => put(r, c, xf, (BLANK, 0, 0)),
            0x00BE => {
                for (i, x) in d.get(4..d.len().saturating_sub(2)).unwrap_or(&[]).chunks_exact(2).enumerate() {
                    put(r, c.saturating_add(i as u16), le16(x, 0), (BLANK, 0, 0));
                }
            }
            0x0205 | 0x0006 => {
                let formula = id == 0x0006;
                // What it says: a number, or marked as something else.
                let kind = match (formula, d.get(6..14)) {
                    (true, Some(v)) if v[6..8] == [0xFF, 0xFF] => (v[0], v[2]),
                    (true, _) => {
                        put(r, c, xf, number(double(d, 6), xf));
                        continue;
                    }
                    _ => (1 + (d.get(7) == Some(&1)) as u8, d.get(6).copied().unwrap_or(0)),
                };
                match kind {
                    (0, _) => waits = Some((r, c, xf)),
                    (1, v) => put(r, c, xf, keep(&mut s.cells.text, if v != 0 { "TRUE" } else { "FALSE" })),
                    (2, v) => put(r, c, xf, keep(&mut s.cells.text, error(v))),
                    _ => put(r, c, xf, (BLANK, 0, 0)),
                }
            }
            0x0207 => {
                if let Some((r, c, xf)) = waits.take() {
                    let mut p = whole(b, at, d);
                    let t = if p.parts.len() > 1 { p.u16().and_then(|n| p.text(n as usize)) } else { text(d, 0) };
                    put(r, c, xf, keep(&mut s.cells.text, &t.unwrap_or_default()));
                }
            }
            0x0208 => {
                let hidden = d.get(12).is_some_and(|f| f & 0x20 != 0);
                let h = le16(d, 6);
                if hidden || h & 0x8000 == 0 {
                    s.heights.push((r as u32, if hidden { 0. } else { (h & 0x7FFF) as f32 / 20. }));
                }
            }
            0x0225 => s.row_h = Some(if le16(d, 0) & 2 != 0 { 0. } else { le16(d, 2) as f32 / 20. }),
            0x0055 => s.col_w = Some(le16(d, 0)).filter(|w| *w != 8).map(|w| w as f32 + 0.71),
            0x0099 => s.col_w = Some(le16(d, 0) as f32 / 256.),
            0x007D => {
                let w = if le16(d, 8) & 1 != 0 { 0. } else { xf as f32 / 256. };
                for c in r as usize..=(c as usize).min(1023) {
                    if s.widths.len() <= c {
                        s.widths.resize(c + 1, None);
                    }
                    s.widths[c] = Some(w);
                }
            }
            0x00E5 => s.merges.extend(d.get(2..).unwrap_or(&[]).chunks_exact(8).map(|m| (le16(m, 0) as usize, le16(m, 4) as usize, le16(m, 2) as usize, le16(m, 6) as usize))),
            0x023E => {
                s.grid = r & 2 != 0;
                frozen = r & 8 != 0;
            }
            0x0041 => split = (c as usize, r as usize),
            _ => {}
        }
    }
    if frozen {
        s.frozen = split;
    }
    fill(&mut s, cells);
    s
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn rec(out: &mut Vec<u8>, id: u16, d: &[u8]) {
        out.extend(id.to_le_bytes());
        out.extend((d.len() as u16).to_le_bytes());
        out.extend(d);
    }

    fn words(w: &[u16]) -> Vec<u8> {
        w.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// A workbook as Excel 97 keeps it: every kind of cell, and a text cut in two.
    pub fn records_97() -> Vec<u8> {
        let mut out = Vec::new();
        let bof = |kind: u16| [words(&[0x0600, kind, 0x0DBB, 0x07CC]), vec![0; 8]].concat();
        rec(&mut out, 0x0809, &bof(5));
        rec(&mut out, 0x0042, &words(&[1200]));
        for (bold, color) in [(400, 0x7FFF), (400, 0x7FFF), (400, 0x7FFF), (400, 0x7FFF), (700, 10)] {
            rec(&mut out, 0x0031, &[words(&[200, 0, color, bold, 0]), vec![0, 2, 0, 0, 5, 0], b"Arial".to_vec()].concat());
        }
        rec(&mut out, 0x041E, &[words(&[164, 10]), vec![0], b"yyyy\\-mm\\-d".to_vec()].concat()[..]);
        // The sixteen every file has, then: plain, a date, bold red on yellow with a border.
        let xf = |font: u16, format: u16, own: bool, more: [u8; 14]| [words(&[font, format, if own { 1 } else { 0xFFF5 }]), more.to_vec()].concat();
        let plain = [0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0x20];
        for _ in 0..15 {
            rec(&mut out, 0x00E0, &xf(0, 0, false, plain));
        }
        rec(&mut out, 0x00E0, &xf(0, 0, true, plain));
        rec(&mut out, 0x00E0, &xf(0, 14, true, plain));
        rec(&mut out, 0x00E0, &xf(5, 4, true, [0x22, 0, 0, 0, 0x10, 0x10, 0x08, 0x04, 0x08, 0x04, 0, 0x04, 0x0D, 0x20]));
        let at = out.len() + 4;
        rec(&mut out, 0x0085, &[vec![0, 0, 0, 0, 0, 0, 6, 0], b"Orders".to_vec()].concat());
        // "Item", "Größe 日", and "Pen and paper" cut after "Pen ", its rest in two bytes a letter.
        let wide: Vec<u8> = "Größe 日".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        rec(&mut out, 0x00FC, &[words(&[3, 0, 3, 0]), words(&[4]), vec![0], b"Item".to_vec(), words(&[7]), vec![1], wide, words(&[13]), vec![0], b"Pen ".to_vec()].concat());
        rec(&mut out, 0x003C, &[vec![1], "and paper".encode_utf16().flat_map(|c| c.to_le_bytes()).collect()].concat());
        rec(&mut out, 0x000A, &[]);
        let start = (out.len() as u32).to_le_bytes();
        out[at..at + 4].copy_from_slice(&start);
        rec(&mut out, 0x0809, &bof(0x10));
        rec(&mut out, 0x007D, &words(&[1, 1, 5120, 15, 0, 0]));
        rec(&mut out, 0x0200, &words(&[0, 0, 4, 0, 0, 6, 0]));
        for r in 0..4 {
            rec(&mut out, 0x0208, &words(&[r, 0, 6, if r == 1 { 600 } else { 255 }, 0, 0, 0x0100 | (r == 1) as u16 * 0x40, 15]));
        }
        let shared = |out: &mut Vec<u8>, r, c, xf, i| rec(out, 0x00FD, &words(&[r, c, xf, i, 0]));
        shared(&mut out, 0, 0, 17, 0);
        shared(&mut out, 0, 1, 15, 1);
        shared(&mut out, 1, 0, 15, 2);
        rec(&mut out, 0x0203, &[words(&[1, 1, 15]), 2.5f64.to_le_bytes().to_vec()].concat());
        rec(&mut out, 0x027E, &[words(&[1, 2, 16]), (46095u32 << 2 | 2).to_le_bytes().to_vec()].concat());
        // Two in one: 12.34 (kept as 1234, over 100) and -7.
        rec(&mut out, 0x00BD, &[words(&[2, 0]), words(&[15]), (1234u32 << 2 | 3).to_le_bytes().to_vec(), words(&[17]), ((-7i32 << 2) as u32 | 2).to_le_bytes().to_vec(), words(&[1])].concat());
        rec(&mut out, 0x0205, &[words(&[2, 2, 15]), vec![1, 0]].concat());
        rec(&mut out, 0x0205, &[words(&[2, 3, 15]), vec![7, 1]].concat());
        // =1+2.5 and ="a"&"b", with their results.
        let formula = |r: u16, c: u16, value: [u8; 8], code: &[u8]| [words(&[r, c, 15]), value.to_vec(), vec![0; 6], words(&[code.len() as u16]), code.to_vec()].concat();
        rec(&mut out, 0x0006, &formula(3, 0, 3.5f64.to_le_bytes(), &[0x1E, 1, 0, 0x1F, 0, 0, 0, 0, 0, 0, 4, 0x40, 3]));
        rec(&mut out, 0x0006, &formula(3, 1, [0, 0, 0, 0, 0, 0, 0xFF, 0xFF], &[0x17, 1, 0, b'a', 0x17, 1, 0, b'b', 8]));
        rec(&mut out, 0x0207, &[words(&[2]), vec![0], b"ab".to_vec()].concat());
        rec(&mut out, 0x023E, &words(&[0x06B4 | 8, 0, 0, 64, 0, 0, 0, 0, 0]));
        rec(&mut out, 0x0041, &[words(&[0, 1, 1, 0]), vec![2, 0]].concat());
        rec(&mut out, 0x00E5, &words(&[1, 4, 5, 0, 1]));
        rec(&mut out, 0x000A, &[]);
        out
    }

    /// The same in its compound file.
    pub fn compound(mut book: Vec<u8>, name: &str) -> Vec<u8> {
        // (Under 4096 bytes it would go among the small ones.)
        let len = book.len().max(4096);
        book.resize(len.div_ceil(512) * 512, 0);
        let n = (book.len() / 512) as u32;
        let mut out = COMPOUND.to_vec();
        out.extend([0; 16]);
        out.extend(words(&[0x3E, 3, 0xFFFE, 9, 6, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 4096, 0, 0xFFFE, 0xFFFF, 0, 0, 0xFFFE, 0xFFFF, 0, 0, 0, 0]));
        out.resize(512, 0xFF);
        // Sector 0: what follows what. Sector 1: the names. Then the workbook.
        let mut fat = vec![0xFFFF_FFFDu32, 0xFFFF_FFFE];
        fat.extend((0..n).map(|i| if i + 1 == n { 0xFFFF_FFFE } else { i + 3 }));
        fat.resize(128, u32::MAX);
        out.extend(fat.iter().flat_map(|f| f.to_le_bytes()));
        let entry = |name: &str, kind: u8, child: u32, start: u32, len: u32| {
            let mut e: Vec<u8> = name.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
            let n = if name.is_empty() { 0 } else { e.len() as u16 + 2 };
            e.resize(64, 0);
            e.extend(n.to_le_bytes());
            e.extend([kind, 1]);
            e.extend([u32::MAX, u32::MAX, child].iter().flat_map(|v| v.to_le_bytes()));
            e.resize(116, 0);
            e.extend([start, len, 0].iter().flat_map(|v| v.to_le_bytes()));
            e
        };
        out.extend(entry("Root Entry", 5, 1, 0xFFFF_FFFE, 0));
        out.extend(entry(name, 2, u32::MAX, 2, len as u32));
        out.extend(entry("", 0, u32::MAX, 0, 0));
        out.extend(entry("", 0, u32::MAX, 0, 0));
        out.extend(book);
        out
    }
}
