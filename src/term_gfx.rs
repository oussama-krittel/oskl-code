//! Pictures in the terminal: the Kitty graphics protocol, Sixel and iTerm2's inline images, as
//! Ghostty, Kitty, WezTerm and iTerm2 draw them (`kitty icat`, `chafa`, `img2sixel`, `yazi`,
//! `timg`, image previews in zellij and tmux…).
//!
//! The program's output goes through `Filter` before the terminal reads it. A picture's escape
//! sequence is decoded and replaced by placeholder cells, one per cell the picture covers: the
//! character U+100000 + (row << 8 | column) in a foreground colour that is the picture's id. The
//! grid keeps them like text (scrolling, clearing, a program drawing over them), and the view draws
//! the picture where they are. The filter also answers what programs ask to know the terminal can
//! draw pictures: the cell size in pixels, Sixel's limits and the Kitty graphics queries.

use base64::Engine as _;
use gpui::RenderImage;
use std::collections::HashMap;
#[cfg(unix)]
use std::{fs::File, io::Read};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

/// First placeholder character; the row and column of the cell in the picture are added to it.
pub const PLACEHOLDER: u32 = 0x10_0000;
/// Pictures up to this many cells in each direction (the placeholder holds 8 bits of each).
const MAX_CELLS: u32 = 255;
/// A picture's escape sequence longer than this is passed through as it is.
const MAX_SEQUENCE: usize = 96 * 1024 * 1024;

/// A picture ready to draw, and how many cells it covers.
pub struct Pic {
    pub image: Arc<RenderImage>,
    pub cols: u32,
    pub rows: u32,
    /// Deleted by the program (Kitty's `a=d`): its cells stay, the picture isn't drawn.
    pub deleted: bool,
}

/// What the view and the filter share: the pictures, and the cell size for programs that ask.
#[derive(Default)]
pub struct Shared {
    pub pics: HashMap<u32, Pic>,
    next: u32,
    /// A cell's size in device pixels, and the grid's size in cells.
    pub cell_px: (f32, f32),
    pub grid: (u32, u32),
    /// Kitty pictures sent and not shown yet (`a=t`), by the program's id.
    kitty: HashMap<u32, image::RgbaImage>,
    /// Pictures shown, by the program's Kitty id: deleting by id finds them.
    kitty_shown: HashMap<u32, Vec<u32>>,
}

impl Shared {
    fn add(&mut self, img: image::RgbaImage, cols: u32, rows: u32) -> u32 {
        self.next = self.next % 0xFF_FFFF + 1;
        let id = self.next;
        // GPUI draws BGRA.
        let mut img = img;
        for p in img.pixels_mut() {
            p.0.swap(0, 2);
        }
        let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(img)]));
        self.pics.insert(id, Pic { image, cols, rows, deleted: false });
        // Old pictures go once there are many (their cells, if still on screen, show nothing).
        if self.pics.len() > 400 {
            let mut ids: Vec<u32> = self.pics.keys().copied().collect();
            ids.sort_by_key(|i| (*i + 0x100_0000 - id) % 0x100_0000);
            for old in ids.into_iter().take(100) {
                self.pics.remove(&old);
            }
        }
        id
    }

    /// How many cells a picture of `w`×`h` pixels covers.
    fn cells_for(&self, w: u32, h: u32) -> (u32, u32) {
        let (cw, ch) = if self.cell_px.0 > 0. { self.cell_px } else { (16., 32.) };
        let cols = ((w as f32 / cw).ceil() as u32).clamp(1, MAX_CELLS);
        let rows = ((h as f32 / ch).ceil() as u32).clamp(1, MAX_CELLS);
        (cols, rows)
    }
}

/// The text that puts a picture's placeholders at the cursor. `after`: Kitty leaves the cursor
/// after the picture's last cell; Sixel and iTerm2 at the start of the line under it.
fn placeholders(id: u32, cols: u32, rows: u32, grid_cols: u32, next_line: bool) -> Vec<u8> {
    // Never as wide as the grid: the last column would wrap.
    let cols = cols.min(grid_cols.saturating_sub(1).max(1)).min(MAX_CELLS);
    let mut s = format!("\x1b[38;2;{};{};{}m", (id >> 16) & 255, (id >> 8) & 255, id & 255);
    for r in 0..rows.min(MAX_CELLS) {
        for c in 0..cols {
            s.push(char::from_u32(PLACEHOLDER + (r << 8 | c)).unwrap_or(' '));
        }
        if r + 1 < rows {
            // Back to the picture's first column, one line down (scrolling at the bottom).
            s.push_str(&format!("\x1b[{cols}D\x1bD"));
        }
    }
    s.push_str("\x1b[39m");
    if next_line {
        s.push_str("\r\n");
    }
    s.into_bytes()
}

/// The terminal's own file; Windows has two pipes, held elsewhere: answers wait to be sent.
#[cfg(unix)]
type Answers = File;
#[cfg(windows)]
type Answers = Vec<u8>;

/// Reads the program's output, decoding pictures and answering questions about them.
pub struct Filter {
    /// Where answers go (and, on Unix, what is read).
    file: Answers,
    shared: Arc<Mutex<Shared>>,
    /// Read and not looked at yet (an escape sequence cut by the end of a read waits here).
    input: Vec<u8>,
    /// Ready for the terminal.
    output: Vec<u8>,
    out_pos: usize,
    /// A Kitty picture sent in chunks (`m=1`): its first chunk's keys and the data so far.
    kitty_chunks: Option<(HashMap<char, String>, Vec<u8>)>,
}

/// Looked at for an end again only when one may have arrived: a picture comes in many small reads.
const LONG: usize = 4096;

impl Filter {
    pub fn new(file: Answers, shared: Arc<Mutex<Shared>>) -> Self {
        Self { file, shared, input: Vec::new(), output: Vec::new(), out_pos: 0, kitty_chunks: None }
    }

    fn reply(&mut self, text: &str) {
        let _ = self.file.write_all(text.as_bytes());
    }

    /// Moves what can be decided from `input` to `output`.
    fn process(&mut self) {
        let mut i = 0;
        let buf = std::mem::take(&mut self.input);
        let n = buf.len();
        while i < n {
            // Plain bytes up to the next escape.
            let Some(off) = buf[i..].iter().position(|b| *b == 0x1b) else {
                self.output.extend_from_slice(&buf[i..]);
                i = n;
                break;
            };
            self.output.extend_from_slice(&buf[i..i + off]);
            i += off;
            if i + 1 >= n {
                break; // An escape at the very end: wait for the next byte.
            }
            match buf[i + 1] {
                b'_' => match find_st(&buf, i + 2) {
                    Some((end, next)) => {
                        let body = &buf[i + 2..end];
                        if body.first() == Some(&b'G') {
                            self.kitty(&body[1..]);
                        } else {
                            self.output.extend_from_slice(&buf[i..next]);
                        }
                        i = next;
                    }
                    None if n - i > MAX_SEQUENCE => {
                        self.output.extend_from_slice(&buf[i..i + 2]);
                        i += 2;
                    }
                    None => break,
                },
                b'P' => {
                    // DCS: Sixel is ESC P <digits and ;> q.
                    let mut j = i + 2;
                    while j < n && (buf[j].is_ascii_digit() || buf[j] == b';') {
                        j += 1;
                    }
                    if j >= n {
                        break;
                    }
                    if buf[j] != b'q' {
                        self.output.extend_from_slice(&buf[i..i + 2]);
                        i += 2;
                        continue;
                    }
                    match find_st(&buf, j + 1) {
                        Some((end, next)) => {
                            let params = String::from_utf8_lossy(&buf[i + 2..j]).to_string();
                            self.sixel(&params, &buf[j + 1..end]);
                            i = next;
                        }
                        None if n - i > MAX_SEQUENCE => {
                            self.output.extend_from_slice(&buf[i..i + 2]);
                            i += 2;
                        }
                        None => break,
                    }
                }
                b']' => {
                    // OSC 1337;File=…: iTerm2's inline images. Others pass.
                    const ITERM: &[u8] = b"1337;File=";
                    let head = &buf[i + 2..n.min(i + 2 + ITERM.len())];
                    if !ITERM.starts_with(head) {
                        self.output.extend_from_slice(&buf[i..i + 2]);
                        i += 2;
                        continue;
                    }
                    if head.len() < ITERM.len() {
                        break;
                    }
                    match find_osc_end(&buf, i + 2) {
                        Some((end, next)) => {
                            let body = buf[i + 2 + ITERM.len()..end].to_vec();
                            self.iterm(&body);
                            i = next;
                        }
                        None if n - i > MAX_SEQUENCE => {
                            self.output.extend_from_slice(&buf[i..i + 2]);
                            i += 2;
                        }
                        None => break,
                    }
                }
                b'[' => {
                    // CSI: answered here when it's about pictures; the rest passes.
                    let mut j = i + 2;
                    while j < n && (0x20..0x40).contains(&buf[j]) {
                        j += 1;
                    }
                    if j >= n {
                        if n - i > 64 {
                            self.output.extend_from_slice(&buf[i..i + 2]);
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    let params = &buf[i + 2..j];
                    if !self.csi(params, buf[j]) {
                        self.output.extend_from_slice(&buf[i..j + 1]);
                    }
                    i = j + 1;
                }
                _ => {
                    self.output.extend_from_slice(&buf[i..i + 1]);
                    i += 1;
                }
            }
        }
        self.input = buf[i..].to_vec();
    }

    /// A CSI the terminal can't answer about pictures; true when it's answered (and dropped).
    fn csi(&mut self, params: &[u8], fin: u8) -> bool {
        let (cw, ch, cols, rows) = {
            let s = self.shared.lock().unwrap();
            (s.cell_px.0.round() as u32, s.cell_px.1.round() as u32, s.grid.0, s.grid.1)
        };
        match (params, fin) {
            // A cell in pixels. (The device attributes and the text area are answered by the
            // terminal, in the order asked: programs take the attributes as the last answer.)
            (b"16", b't') => self.reply(&format!("\x1b[6;{ch};{cw}t")),
            // XTSMGRAPHICS: Sixel colour registers, and the largest Sixel picture.
            (b"?1;1;0" | b"?1;1", b'S') => self.reply("\x1b[?1;0;1024S"),
            (b"?2;1;0" | b"?2;1", b'S') => self.reply(&format!("\x1b[?2;0;{};{}S", cols * cw, rows * ch)),
            _ => return false,
        }
        true
    }

    /// Shows a picture at the cursor.
    fn show(&mut self, img: image::RgbaImage, cells: Option<(u32, u32)>, next_line: bool) -> u32 {
        let mut s = self.shared.lock().unwrap();
        let (cols, rows) = match cells {
            Some((c, r)) if c > 0 && r > 0 => (c.min(MAX_CELLS), r.min(MAX_CELLS)),
            // Only one given: the other keeps the picture's proportions.
            Some((c, 0)) if c > 0 => {
                let (cw, ch) = if s.cell_px.0 > 0. { s.cell_px } else { (16., 32.) };
                let r = (img.height() as f32 * c as f32 * cw / img.width().max(1) as f32 / ch).ceil() as u32;
                (c.min(MAX_CELLS), r.clamp(1, MAX_CELLS))
            }
            Some((0, r)) if r > 0 => {
                let (cw, ch) = if s.cell_px.0 > 0. { s.cell_px } else { (16., 32.) };
                let c = (img.width() as f32 * r as f32 * ch / img.height().max(1) as f32 / cw).ceil() as u32;
                (c.clamp(1, MAX_CELLS), r.min(MAX_CELLS))
            }
            _ => s.cells_for(img.width(), img.height()),
        };
        let grid_cols = s.grid.0.max(2);
        let id = s.add(img, cols.min(grid_cols.saturating_sub(1).max(1)), rows);
        drop(s);
        self.output.extend(placeholders(id, cols, rows, grid_cols, next_line));
        id
    }

    // ------------------------------------------------------------ Kitty graphics

    fn kitty(&mut self, body: &[u8]) {
        let (control, payload) = match body.iter().position(|b| *b == b';') {
            Some(p) => (&body[..p], &body[p + 1..]),
            None => (body, &[][..]),
        };
        let mut keys: HashMap<char, String> = String::from_utf8_lossy(control)
            .split(',')
            .filter_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                Some((k.chars().next()?, v.to_string()))
            })
            .collect();
        let more = keys.get(&'m').is_some_and(|m| m == "1");
        // Chunks after the first carry only m= (and maybe q=): the first one's keys hold.
        let mut data = match self.kitty_chunks.take() {
            Some((first, data)) => {
                let quiet = keys.get(&'q').cloned();
                keys = first;
                if let Some(q) = quiet {
                    keys.insert('q', q);
                }
                data
            }
            None => Vec::new(),
        };
        data.extend_from_slice(payload);
        if more {
            self.kitty_chunks = Some((keys, data));
            return;
        }
        let get = |k: char| keys.get(&k).map(String::as_str);
        let num = |k: char| get(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        let action = get('a').unwrap_or("t");
        let id = num('i');
        let quiet = num('q');
        let answer = |f: &mut Self, msg: &str| {
            let ok = msg == "OK";
            if id > 0 && (quiet == 0 || (quiet == 1 && !ok)) {
                f.reply(&format!("\x1b_Gi={id};{msg}\x1b\\"));
            }
        };
        match action {
            "d" => {
                let what = get('d').unwrap_or("a");
                let mut s = self.shared.lock().unwrap();
                if what.eq_ignore_ascii_case("i") {
                    for p in s.kitty_shown.remove(&id).unwrap_or_default() {
                        if let Some(pic) = s.pics.get_mut(&p) {
                            pic.deleted = true;
                        }
                    }
                    if what == "I" {
                        s.kitty.remove(&id);
                    }
                } else {
                    for pic in s.pics.values_mut() {
                        pic.deleted = true;
                    }
                    s.kitty_shown.clear();
                    if what == "A" {
                        s.kitty.clear();
                    }
                }
            }
            "p" => {
                let img = self.shared.lock().unwrap().kitty.get(&id).cloned();
                match img {
                    Some(img) => {
                        let shown = self.show(img, Some((num('c'), num('r'))), false);
                        self.shared.lock().unwrap().kitty_shown.entry(id).or_default().push(shown);
                        answer(self, "OK");
                    }
                    None => answer(self, "ENOENT:no such image"),
                }
            }
            "q" | "t" | "T" => match kitty_image(&keys, &data) {
                Ok(img) => {
                    if action == "q" {
                        return answer(self, "OK");
                    }
                    if action == "T" {
                        let shown = self.show(img.clone(), Some((num('c'), num('r'))), false);
                        self.shared.lock().unwrap().kitty_shown.entry(id).or_default().push(shown);
                    }
                    if id > 0 {
                        self.shared.lock().unwrap().kitty.insert(id, img);
                    }
                    answer(self, "OK");
                }
                Err(e) => answer(self, &format!("EINVAL:{e}")),
            },
            _ => answer(self, "EINVAL:unsupported action"),
        }
    }

    // ------------------------------------------------------------ Sixel and iTerm2

    fn sixel(&mut self, params: &str, data: &[u8]) {
        let transparent = params.split(';').nth(1) == Some("1");
        if let Some(img) = decode_sixel(data, transparent) {
            self.show(img, None, true);
        }
    }

    fn iterm(&mut self, body: &[u8]) {
        let Some(colon) = body.iter().position(|b| *b == b':') else { return };
        let args = String::from_utf8_lossy(&body[..colon]).to_string();
        let get = |k: &str| args.split(';').find_map(|kv| kv.split_once('=').filter(|(key, _)| *key == k).map(|(_, v)| v.to_string()));
        // Without inline=1 it's a download, not a picture to show.
        if get("inline").as_deref() != Some("1") {
            return;
        }
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(strip_ws(&body[colon + 1..])) else { return };
        let Ok(img) = image::load_from_memory(&bytes) else { return };
        let img = img.to_rgba8();
        let (cw, ch) = {
            let s = self.shared.lock().unwrap();
            if s.cell_px.0 > 0. { s.cell_px } else { (16., 32.) }
        };
        let grid_cols = self.shared.lock().unwrap().grid.0.max(2);
        // width / height: N cells, Npx, N%, or auto.
        let size = |v: Option<String>, cell: f32, total: f32| -> Option<u32> {
            let v = v?;
            if v == "auto" {
                None
            } else if let Some(px) = v.strip_suffix("px") {
                px.parse::<f32>().ok().map(|p| (p / cell).ceil() as u32)
            } else if let Some(pc) = v.strip_suffix('%') {
                pc.parse::<f32>().ok().map(|p| (p / 100. * total).ceil() as u32)
            } else {
                v.parse().ok()
            }
        };
        let cols = size(get("width"), cw, grid_cols as f32).unwrap_or(0);
        let rows = size(get("height"), ch, 50.).unwrap_or(0);
        self.show(img, Some((cols, rows)), true);
    }
}

impl Filter {
    /// Fills `buf` with what is ready for the terminal, if anything is.
    fn give(&mut self, buf: &mut [u8]) -> Option<usize> {
        if self.out_pos >= self.output.len() {
            return None;
        }
        let n = buf.len().min(self.output.len() - self.out_pos);
        buf[..n].copy_from_slice(&self.output[self.out_pos..self.out_pos + n]);
        self.out_pos += n;
        if self.out_pos == self.output.len() {
            self.output.clear();
            self.out_pos = 0;
        }
        Some(n)
    }

    /// Looks at what the program wrote (nothing: it's gone). False when that was all.
    fn take(&mut self, chunk: &[u8]) -> bool {
        if chunk.is_empty() {
            // What was held back goes as it is.
            if self.input.is_empty() {
                return false;
            }
            self.output.append(&mut self.input);
            return true;
        }
        let waiting = self.input.len() > LONG && self.input.len() < MAX_SEQUENCE;
        self.input.extend_from_slice(chunk);
        // (An unfinished sequence gives nothing: more is read, or the loop is told to wait.)
        if !waiting || chunk.iter().any(|b| matches!(b, 0x07 | b'\\')) {
            self.process();
        }
        true
    }

    /// Reads through the filter from `source`.
    pub fn read_from(&mut self, buf: &mut [u8], mut source: impl FnMut(&mut Self, &mut [u8]) -> io::Result<usize>) -> io::Result<usize> {
        loop {
            if let Some(n) = self.give(buf) {
                return Ok(n);
            }
            let mut chunk = [0u8; 64 * 1024];
            let n = source(self, &mut chunk)?;
            if !self.take(&chunk[..n]) {
                return Ok(0);
            }
        }
    }

    /// The answers to a program's questions, for its input.
    #[cfg(windows)]
    pub fn answers(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.file)
    }
}

#[cfg(unix)]
impl Read for Filter {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read_from(buf, |f, chunk| f.file.read(chunk))
    }
}

/// The end of an APC or DCS: the index of its ESC \ (or BEL) and of the byte after it.
fn find_st(buf: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut j = from;
    while j < buf.len() {
        match buf[j] {
            0x1b if buf.get(j + 1) == Some(&b'\\') => return Some((j, j + 2)),
            0x1b if j + 1 >= buf.len() => return None,
            0x07 => return Some((j, j + 1)),
            _ => j += 1,
        }
    }
    None
}

/// The end of an OSC: BEL, or ESC \.
fn find_osc_end(buf: &[u8], from: usize) -> Option<(usize, usize)> {
    find_st(buf, from)
}

fn strip_ws(b: &[u8]) -> Vec<u8> {
    b.iter().copied().filter(|c| !c.is_ascii_whitespace()).collect()
}

/// A Kitty picture from its keys and data (base64 already chunk-joined).
fn kitty_image(keys: &HashMap<char, String>, data: &[u8]) -> Result<image::RgbaImage, String> {
    let get = |k: char| keys.get(&k).map(String::as_str);
    let num = |k: char| get(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let raw = base64::engine::general_purpose::STANDARD.decode(strip_ws(data)).map_err(|_| "bad base64".to_string())?;
    // Where the bytes are: here, or in a file (a temporary one is removed after).
    let mut bytes = match get('t').unwrap_or("d") {
        "d" => raw,
        medium @ ("f" | "t") => {
            let path = String::from_utf8(raw).map_err(|_| "bad path".to_string())?;
            // Only plain files (a pipe would never end), and only the protocol's own temporary
            // files are removed: any program's output can name a path.
            if !std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() < MAX_SEQUENCE as u64) {
                return Err("not a file".into());
            }
            let read = std::fs::read(&path).map_err(|e| e.to_string())?;
            let real = std::fs::canonicalize(&path).unwrap_or_default();
            let temp = [std::env::temp_dir(), "/tmp".into()].iter().any(|d| crate::system::canonical(&d).is_ok_and(|d| real.starts_with(d)));
            if medium == "t" && temp && real.file_name().is_some_and(|n| n.to_string_lossy().contains("tty-graphics-protocol")) {
                let _ = std::fs::remove_file(&path);
            }
            read
        }
        _ => return Err("unsupported transmission".into()),
    };
    if get('o') == Some("z") {
        bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&bytes, 4 * MAX_SEQUENCE).map_err(|_| "bad zlib".to_string())?;
    }
    match num('f') {
        100 => image::load_from_memory(&bytes).map(|i| i.to_rgba8()).map_err(|e| e.to_string()),
        24 => {
            let (w, h) = (num('s'), num('v'));
            let rgba: Vec<u8> = bytes.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
            image::RgbaImage::from_raw(w, h, rgba).ok_or_else(|| "size doesn't match".into())
        }
        _ => image::RgbaImage::from_raw(num('s'), num('v'), bytes).ok_or_else(|| "size doesn't match".into()),
    }
}

/// Decodes Sixel data (what follows the `q` of its DCS) into a picture.
pub fn decode_sixel(data: &[u8], transparent: bool) -> Option<image::RgbaImage> {
    // The 16 colours VT340 starts with, then any the data defines.
    let mut palette: Vec<[u8; 4]> = [
        (0, 0, 0), (20, 20, 80), (80, 13, 13), (20, 80, 20), (80, 20, 80), (20, 80, 80), (80, 80, 20), (53, 53, 53),
        (26, 26, 26), (33, 33, 60), (60, 26, 26), (33, 60, 33), (60, 33, 60), (33, 60, 60), (60, 60, 33), (80, 80, 80),
    ]
    .iter()
    .map(|&(r, g, b)| [pc(r), pc(g), pc(b), 255])
    .collect();
    palette.resize(256, [0, 0, 0, 255]);
    // Pixels no sixel covers are left clear (P2=1 asks for that; the background shows either way).
    let _ = transparent;
    let bg = [0u8, 0, 0, 0];
    let (mut w, mut h) = (0usize, 0usize);
    let mut pixels: Vec<[u8; 4]> = Vec::new();
    let mut stride = 0usize;
    let (mut x, mut y) = (0usize, 0usize);
    let mut color = 0usize;
    let mut i = 0;
    let num = |data: &[u8], i: &mut usize| -> Option<u32> {
        let start = *i;
        while *i < data.len() && data[*i].is_ascii_digit() {
            *i += 1;
        }
        std::str::from_utf8(&data[start..*i]).ok()?.parse().ok()
    };
    let grow = |pixels: &mut Vec<[u8; 4]>, stride: &mut usize, need_w: usize, need_h: usize, h: &mut usize| {
        if need_w > *stride || need_h > *h {
            let new_w = need_w.max(*stride).next_power_of_two().max(64).min(10_000);
            let new_h = need_h.max(*h);
            let mut grown = vec![bg; new_w * new_h];
            for row in 0..*h {
                grown[row * new_w..row * new_w + *stride].copy_from_slice(&pixels[row * *stride..row * *stride + *stride]);
            }
            *pixels = grown;
            *stride = new_w;
            *h = new_h;
        }
    };
    while i < data.len() {
        let c = data[i];
        match c {
            b'"' => {
                // Raster attributes: aspect, aspect, width, height.
                i += 1;
                let mut v = Vec::new();
                loop {
                    v.push(num(data, &mut i).unwrap_or(0));
                    if i < data.len() && data[i] == b';' {
                        i += 1;
                    } else {
                        break;
                    }
                }
                if let (Some(&pw), Some(&ph)) = (v.get(2), v.get(3))
                    && pw > 0
                    && ph > 0
                    && pw <= 10_000
                    && ph <= 10_000
                {
                    grow(&mut pixels, &mut stride, pw as usize, ph as usize, &mut h);
                    w = w.max(pw as usize);
                }
            }
            b'#' => {
                i += 1;
                let n = num(data, &mut i).unwrap_or(0) as usize % 256;
                if i < data.len() && data[i] == b';' {
                    i += 1;
                    let kind = num(data, &mut i).unwrap_or(2);
                    let mut v = [0u32; 3];
                    for slot in v.iter_mut() {
                        if i < data.len() && data[i] == b';' {
                            i += 1;
                            *slot = num(data, &mut i).unwrap_or(0);
                        }
                    }
                    palette[n] = if kind == 1 { hls(v[0], v[1], v[2]) } else { [pc(v[0]), pc(v[1]), pc(v[2]), 255] };
                }
                color = n;
            }
            b'!' => {
                i += 1;
                let count = num(data, &mut i).unwrap_or(1).min(10_000) as usize;
                if i < data.len() && (b'?'..=b'~').contains(&data[i]) {
                    let bits = data[i] - b'?';
                    grow(&mut pixels, &mut stride, x + count, y + 6, &mut h);
                    for dx in 0..count {
                        put(&mut pixels, stride, x + dx, y, bits, palette[color]);
                    }
                    x += count;
                    w = w.max(x);
                    i += 1;
                }
            }
            b'$' => {
                x = 0;
                i += 1;
            }
            b'-' => {
                x = 0;
                y += 6;
                i += 1;
            }
            b'?'..=b'~' => {
                grow(&mut pixels, &mut stride, x + 1, y + 6, &mut h);
                put(&mut pixels, stride, x, y, c - b'?', palette[color]);
                x += 1;
                w = w.max(x);
                i += 1;
            }
            _ => i += 1,
        }
        if y > 10_000 {
            break;
        }
    }
    // The height is where the last drawn band ends (or the raster's, if bigger).
    let w = w.min(stride);
    if w == 0 || h == 0 {
        return None;
    }
    let mut out = image::RgbaImage::new(w as u32, h as u32);
    for (py, row) in pixels.chunks(stride).take(h).enumerate() {
        for (px, p) in row.iter().take(w).enumerate() {
            out.put_pixel(px as u32, py as u32, image::Rgba(*p));
        }
    }
    Some(out)
}

fn put(pixels: &mut [[u8; 4]], stride: usize, x: usize, y: usize, bits: u8, color: [u8; 4]) {
    for b in 0..6 {
        if bits & (1 << b) != 0 {
            if let Some(p) = pixels.get_mut((y + b) * stride + x) {
                *p = color;
            }
        }
    }
}

/// A Sixel percentage (0–100) as a byte.
fn pc(v: u32) -> u8 {
    (v.min(100) * 255 / 100) as u8
}

/// Sixel's HLS (hue 0–360 with blue at 0, lightness and saturation 0–100) as RGBA.
fn hls(h: u32, l: u32, s: u32) -> [u8; 4] {
    let (h, l, s) = (((h + 240) % 360) as f32 / 360., l.min(100) as f32 / 100., s.min(100) as f32 / 100.);
    let c = gpui::hsla(h, s, l, 1.).to_rgb();
    [(c.r * 255.) as u8, (c.g * 255.) as u8, (c.b * 255.) as u8, 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter() -> (Filter, Arc<Mutex<Shared>>) {
        let shared = Arc::new(Mutex::new(Shared { cell_px: (10., 20.), grid: (80, 24), ..Default::default() }));
        #[cfg(unix)]
        let file = File::open("/dev/null").unwrap();
        #[cfg(windows)]
        let file = Vec::new();
        (Filter::new(file, shared.clone()), shared)
    }

    fn run(f: &mut Filter, bytes: &[u8]) -> String {
        f.input.extend_from_slice(bytes);
        f.process();
        String::from_utf8_lossy(&std::mem::take(&mut f.output)).to_string()
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn cells(text: &str) -> Vec<(u32, u32)> {
        text.chars().filter(|c| (*c as u32) >= PLACEHOLDER).map(|c| ((c as u32 - PLACEHOLDER) >> 8, (c as u32 - PLACEHOLDER) & 255)).collect()
    }

    #[test]
    fn a_kitty_picture_becomes_placeholder_cells_and_text_around_it_passes() {
        let (mut f, shared) = filter();
        let data = base64::engine::general_purpose::STANDARD.encode(png(30, 40));
        let out = run(&mut f, format!("before\x1b_Ga=T,f=100,q=2;{data}\x1b\\after").as_bytes());
        assert!(out.starts_with("before") && out.ends_with("after"));
        // 30×40 px in 10×20 px cells: 3 columns, 2 rows.
        assert_eq!(cells(&out), vec![(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)]);
        assert_eq!(shared.lock().unwrap().pics.len(), 1);
    }

    #[test]
    fn a_picture_cut_across_reads_waits_for_its_end() {
        let (mut f, _) = filter();
        let data = base64::engine::general_purpose::STANDARD.encode(png(10, 20));
        let seq = format!("\x1b_Ga=T,f=100;{data}\x1b\\");
        let (a, b) = seq.split_at(seq.len() / 2);
        assert_eq!(run(&mut f, a.as_bytes()), "", "nothing until the end arrives");
        let out = run(&mut f, b.as_bytes());
        assert_eq!(cells(&out), vec![(0, 0)]);
    }

    #[test]
    fn kitty_chunks_queries_and_deletes() {
        let (mut f, shared) = filter();
        let data = base64::engine::general_purpose::STANDARD.encode(png(10, 20));
        let (a, b) = data.split_at(data.len() / 2);
        let out = run(&mut f, format!("\x1b_Ga=T,f=100,i=7,q=2,m=1;{a}\x1b\\\x1b_Gm=0;{b}\x1b\\").as_bytes());
        assert_eq!(cells(&out).len(), 1, "the chunks make one picture");
        // Shown again by its id, then deleted: its cells stay, the picture isn't drawn.
        let out = run(&mut f, b"\x1b_Ga=p,i=7,c=4,r=2,q=2\x1b\\");
        assert_eq!(cells(&out).len(), 8);
        run(&mut f, b"\x1b_Ga=d,d=i,i=7\x1b\\");
        assert!(shared.lock().unwrap().pics.values().all(|p| p.deleted));
    }

    #[test]
    fn sixel_decodes_colours_repeats_and_bands() {
        // Two bands: red 3 px wide, then 2 px of green under it.
        let img = decode_sixel(b"#1;2;100;0;0#1!3~-#2;2;0;100;0#2~~", false).unwrap();
        assert_eq!((img.width(), img.height()), (3, 12));
        assert_eq!(img.get_pixel(2, 5).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(1, 6).0, [0, 255, 0, 255]);
        let (mut f, _) = filter();
        let out = run(&mut f, b"\x1bPq#1;2;100;0;0#1~~~~\x1b\\$ ");
        assert_eq!(cells(&out), vec![(0, 0)]);
        assert!(out.ends_with("\r\n$ "), "the cursor goes under it");
    }

    #[test]
    fn iterm_inline_images_and_other_sequences() {
        let (mut f, _) = filter();
        let data = base64::engine::general_purpose::STANDARD.encode(png(40, 20));
        let out = run(&mut f, format!("\x1b]1337;File=inline=1;width=5:{data}\x07").as_bytes());
        assert_eq!(cells(&out).len(), 10, "5 columns as asked, and 2 rows (25 px tall) for its proportions");
        // A title, a colour, a cursor move and a DCS that isn't Sixel pass as they were.
        let plain = "\x1b]0;title\x07\x1b[31mred\x1b[2J\x1bP+q544e\x1b\\";
        assert_eq!(run(&mut f, plain.as_bytes()), plain);
        // More repeats than any picture has: cut, not a huge allocation.
        assert!(decode_sixel("!9999~".repeat(50).as_bytes(), false).unwrap().width() <= 10_000);
        // A path any output can name: not read unless it's a file, and never removed.
        let keep = std::env::temp_dir().join(format!("oskl-keep-{}.png", std::process::id()));
        std::fs::write(&keep, png(10, 20)).unwrap();
        let path = base64::engine::general_purpose::STANDARD.encode(keep.to_string_lossy().as_bytes());
        assert_eq!(cells(&run(&mut f, format!("\x1b_Ga=T,f=100,t=t,q=2;{path}\x1b\\").as_bytes())).len(), 1);
        assert!(keep.exists(), "only the protocol's own temporary files go");
        std::fs::remove_file(&keep).unwrap();
    }
}
