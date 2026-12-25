//! Puts a document on its pages: lines and rows one under another, on to the next page where they
//! don't fit, with the rules Word follows (headings stay with their text, no line left alone).

use super::*;
use crate::pages::{Breaker, End, Fonts, Item, Line, Lines, Page, Reading};

/// Something that isn't split over pages: a line, a row. Its items from its top.
struct Chunk {
    y: f32,
    h: f32,
    under: Vec<Item>,
    items: Vec<Item>,
}

/// A page being filled.
struct Sheet {
    section: usize,
    number: usize,
    /// The section's first page.
    first: bool,
    under: Vec<Item>,
    items: Vec<Item>,
    over: Vec<Item>,
}

/// What the page's own numbers are, for the text that shows them.
#[derive(Clone, Default)]
struct Numbers {
    page: String,
    pages: String,
    section: String,
}

struct Flow<'a> {
    doc: &'a Document,
    fonts: Fonts,
    sheets: Vec<Sheet>,
    sec: usize,
    col: usize,
    y: f32,
    /// Where the page's text starts and ends, and where the columns start.
    top: f32,
    bottom: f32,
    col_top: f32,
    /// How far down any column reached.
    lowest: f32,
    /// Drawings text goes around on this page: (left, top, right, bottom).
    around: Vec<[f32; 4]>,
    /// Footnotes of this page, and their height.
    notes: Vec<Chunk>,
    notes_h: f32,
    line: u64,
    heads: HashMap<(String, bool), f32>,
    /// A paragraph ended with a page break: what comes next starts the page (a section does so by
    /// itself: one page, not two; and nothing next, none).
    turn: bool,
    /// Laying what's in a table's cell.
    in_cell: bool,
    toc: Vec<crate::pages::Head>,
}

pub fn pages(doc: Document, text: Arc<gpui::TextSystem>) -> Pages {
    let mut flow = Flow { doc: &doc, fonts: Fonts::new(text), sheets: Vec::new(), sec: 0, col: 0, y: 0., top: 0., bottom: 0., col_top: 0., lowest: 0., around: Vec::new(), notes: Vec::new(), notes_h: 0., line: 0, heads: HashMap::new(), turn: false, in_cell: false, toc: Vec::new() };
    for i in 0..doc.sections.len() {
        flow.section(i);
    }
    let heads = std::mem::take(&mut flow.toc);
    let out = flow.finish();
    Pages { pages: out, _media: doc.media, slides: false, heads }
}

fn push_all(to: &mut Vec<Item>, items: Vec<Item>, x: f32, y: f32) {
    to.extend(items.into_iter().map(|mut i| {
        i.shift(x, y);
        i
    }));
}

/// The text with its page numbers in.
fn with_numbers(r: &Rich, n: &Numbers) -> Option<Rich> {
    if !r.text.contains([FIELD_PAGE, FIELD_PAGES, FIELD_SECTION]) {
        return None;
    }
    let mut out = Rich { objects: r.objects.clone(), ..Default::default() };
    let mut from = 0;
    for (end, look) in &r.looks {
        let part = r.text[from..*end].replace(FIELD_PAGES, &n.pages).replace(FIELD_SECTION, &n.section).replace(FIELD_PAGE, &n.page);
        out.push(&part, look);
        from = *end;
        if from == r.label {
            out.label = out.text.len();
        }
    }
    Some(out)
}

fn lines_of(p: &ParaProps, google: bool) -> Lines {
    Lines { align: p.align.unwrap_or(0), left: p.left.unwrap_or(0.), right: p.right.unwrap_or(0.), first: p.first.unwrap_or(0.), spacing: p.line.unwrap_or(Spacing::Times(1.)), tabs: p.tabs.clone().unwrap_or_default(), tab: 36., nowrap: false, around: if google { 1.5 } else { 0. } }
}

/// The lines around a paragraph or a cell: which sides (top, left, bottom, right).
fn frame(b: &Borders, sides: [bool; 4], x: f32, y: f32, w: f32, h: f32, out: &mut Vec<Item>) {
    for i in 0..4 {
        let Some(Some(l)) = b[i].filter(|_| sides[i]) else { continue };
        let half = l.w / 2.;
        out.push(match i {
            0 => Item::Fill { x: x - half, y: y - half, w: w + l.w, h: l.w, color: l.color },
            1 => Item::Fill { x: x - half, y: y - half, w: l.w, h: h + l.w, color: l.color },
            2 => Item::Fill { x: x - half, y: y + h - half, w: w + l.w, h: l.w, color: l.color },
            _ => Item::Fill { x: x + w - half, y: y - half, w: l.w, h: h + l.w, color: l.color },
        });
    }
}

/// Whether two paragraphs share one box.
fn same_box(a: &ParaProps, b: &ParaProps) -> bool {
    a.borders.is_some() && a.borders == b.borders && a.left == b.left && a.right == b.right
}

fn next_to(blocks: &[Block], i: usize) -> Option<&Para> {
    match blocks.get(i)? {
        Block::Para(p) => Some(p),
        _ => None,
    }
}

impl<'a> Flow<'a> {
    fn sect(&self) -> &'a Section {
        &self.doc.sections[self.sec].0
    }

    // ------------------------------------------------------------ blocks in a box of their own

    /// A paragraph's decoration on one of its lines: its color, its borders.
    #[allow(clippy::too_many_arguments)]
    fn dress(&self, p: &ParaProps, before: Option<&ParaProps>, after: Option<&ParaProps>, width: f32, first: bool, last: bool, h: f32, under: &mut Vec<Item>, items: &mut Vec<Item>) {
        let left = p.left.unwrap_or(0.) + p.first.unwrap_or(0.).min(0.);
        let w = width - left - p.right.unwrap_or(0.);
        if let Some(Some(c)) = p.shade {
            under.push(Item::Fill { x: left, y: 0., w, h, color: c });
        }
        if let Some(b) = &p.borders {
            let sides = [first && !before.is_some_and(|q| same_box(q, p)), true, last && !after.is_some_and(|q| same_box(p, q)), true];
            let space = |i: usize| b[i].flatten().map_or(0., |l| l.space);
            let (t, l, bt, r) = (if sides[0] { space(0) } else { 0. }, space(1), if sides[2] { space(2) } else { 0. }, space(3));
            frame(b, sides, left - l, -t, w + l + r, h + t + bt, items);
        }
    }

    /// The room above a paragraph, after what's before it.
    fn above(&self, p: &Para, before: Option<&Para>) -> f32 {
        let joined = before.is_some_and(|b| p.props.contextual == Some(true) && b.style == p.style);
        let room = if joined { 0. } else { p.props.before.unwrap_or(0.) };
        // Google Docs leaves the larger of the two rooms between paragraphs, where Word leaves both.
        match before.filter(|_| self.doc.google) {
            Some(b) => (room - self.below(b, Some(p))).max(0.),
            None => room,
        }
    }

    /// The room a paragraph's lines above and under it take: none in Word, which draws them in the
    /// room between paragraphs.
    fn ruled(&self, p: &Para, before: Option<&Para>, after: Option<&Para>) -> (f32, f32) {
        let Some(b) = p.props.borders.as_ref().filter(|_| self.doc.google) else { return (0., 0.) };
        let room = |i: usize, joined: bool| b[i].flatten().filter(|_| !joined).map_or(0., |l| l.space + ((l.w / 0.75).round() * 0.75).max(0.75));
        (room(0, before.is_some_and(|q| same_box(&q.props, &p.props))), room(2, after.is_some_and(|q| same_box(&p.props, &q.props))))
    }

    fn below(&self, p: &Para, after: Option<&Para>) -> f32 {
        let joined = after.is_some_and(|a| p.props.contextual == Some(true) && a.style == p.style);
        if joined { 0. } else { p.props.after.unwrap_or(0.) }
    }

    /// Blocks laid one under another in `width` points (a cell, a header, a note, a text box):
    /// what they are, and their height.
    fn stack(&mut self, blocks: &'a [Block], width: f32, read: &mut Reading, numbers: &Numbers) -> (Vec<Chunk>, f32) {
        let mut out = Vec::new();
        let mut y = 0.;
        for (i, b) in blocks.iter().enumerate() {
            match b {
                Block::Para(p) => {
                    let (before, after) = (i.checked_sub(1).and_then(|i| next_to(blocks, i)), next_to(blocks, i + 1));
                    // The empty paragraph Word keeps after a table in a cell takes no room.
                    if self.in_cell && p.rich.text.is_empty() && p.floats.is_empty() && i > 0 && i + 1 == blocks.len() && matches!(blocks[i - 1], Block::Table(_)) {
                        continue;
                    }
                    let ruled = self.ruled(p, before, after);
                    y += self.above(p, before) + ruled.0;
                    for f in &p.floats {
                        let (mut under, mut items, h) = self.float_here(f, width, numbers);
                        let push = f.wrap == Wrap::Below;
                        if f.behind {
                            under.append(&mut items);
                        }
                        out.push(Chunk { y, h: if push { h } else { 0. }, under, items });
                        if push {
                            y += h;
                        }
                    }
                    let made = with_numbers(&p.rich, numbers);
                    let style = lines_of(&p.props, self.doc.google);
                    if i > 0 && read.join.is_empty() && read.piece > 0 {
                        read.join = " ";
                    }
                    let lines = Breaker::new(&self.fonts, made.as_ref().unwrap_or(&p.rich), &style, &p.mark).rest(width, read);
                    let n = lines.len();
                    for (k, l) in lines.into_iter().enumerate() {
                        let mut c = Chunk { y, h: l.h, under: Vec::new(), items: l.items };
                        self.dress(&p.props, before.map(|b| &b.props), after.map(|a| &a.props), width, k == 0, k + 1 == n, l.h, &mut c.under, &mut c.items);
                        y += l.h;
                        out.push(c);
                    }
                    y += ruled.1 + self.below(p, after);
                }
                Block::Table(t) => {
                    for r in self.table(t, width, read, numbers) {
                        let (at, h) = (y, r.h);
                        y += h;
                        out.push(Chunk { y: at, h, under: r.under(), items: r.items() });
                    }
                }
            }
        }
        (out, y)
    }

    /// A drawing's own items, from its corner.
    fn drawn(&mut self, f: &'a Float, numbers: &Numbers) -> Vec<Item> {
        let mut out = Vec::new();
        for p in &f.parts {
            let (x, y, w, h) = (p.frame.x, p.frame.y, p.frame.w, p.frame.h);
            match &p.what {
                Drawn::Image(o) => out.push(Item::Image { x, y, w, h, path: o.path.clone(), crop: o.crop }),
                Drawn::Form { shapes, text, room, stand } => {
                    out.extend(shapes.iter().map(|s| Item::Shape { x, y, shape: Arc::new(s.clone()) }));
                    if !text.is_empty() {
                        self.line += 1;
                        let mut read = Reading { line: self.line, piece: 0, join: "", aside: true };
                        let (chunks, th) = self.stack(text, (w - room[0] - room[2]).max(8.), &mut read, numbers);
                        let free = h - room[1] - room[3] - th;
                        let ty = y + room[1] + match stand {
                            1 => (free / 2.).max(0.),
                            2 => free.max(0.),
                            _ => 0.,
                        };
                        for c in chunks {
                            push_all(&mut out, c.under, x + room[0], ty + c.y);
                            push_all(&mut out, c.items, x + room[0], ty + c.y);
                        }
                    }
                }
            }
        }
        out
    }

    /// A floating drawing where there is no page to float on (a cell, a header): beside its text.
    fn float_here(&mut self, f: &'a Float, width: f32, numbers: &Numbers) -> (Vec<Item>, Vec<Item>, f32) {
        let x = match f.x.align.as_deref() {
            Some("center") => (width - f.w) / 2.,
            Some("right" | "outside") => width - f.w,
            Some(_) => 0.,
            None if f.x.from == "page" => 0.,
            None => f.x.offset,
        };
        let y = if f.y.from == "paragraph" || f.y.from == "line" { f.y.offset } else { 0. };
        let mut items = Vec::new();
        push_all(&mut items, self.drawn(f, numbers), x, y);
        (Vec::new(), items, f.h)
    }

    // ------------------------------------------------------------ tables

    fn table(&mut self, t: &'a Table, width: f32, read: &mut Reading, numbers: &Numbers) -> Vec<RowOut<'a>> {
        let count = t.rows.iter().map(|r| r.skip + r.cells.iter().map(|c| c.span).sum::<usize>()).max().unwrap_or(1).max(1);
        let mut cols = t.cols.clone();
        cols.resize(count.max(cols.len()), 0.);
        let want = t.want.map(|w| if w < 0. { -w * width } else { w });
        let known: f32 = cols.iter().sum();
        if known <= 0. {
            let n = cols.len() as f32;
            cols.fill(want.unwrap_or(width) / n);
        } else {
            // A column left without a width gets the usual one.
            let empty = cols.iter().filter(|c| **c <= 0.).count();
            if empty > 0 {
                let each = ((width - known) / empty as f32).max(18.);
                cols.iter_mut().filter(|c| **c <= 0.).for_each(|c| *c = each);
            }
            let total: f32 = cols.iter().sum();
            let to = want.unwrap_or(total);
            let to = if to > width * 1.15 { width } else { to };
            cols.iter_mut().for_each(|c| *c *= to / total);
        }
        let total: f32 = cols.iter().sum();
        let x0 = match t.align {
            1 => (width - total) / 2.,
            2 => width - total,
            _ => t.indent,
        };
        let mut out: Vec<RowOut> = Vec::new();
        // Merged down: (its row, its cell, its content's height).
        let mut open: Vec<(usize, usize, f32)> = Vec::new();
        for r in &t.rows {
            let mut c = r.skip;
            let mut row = RowOut { h: 0., cells: Vec::new() };
            let at = out.len();
            if !read.aside && read.join.is_empty() && read.piece == 0 {
                self.line += 1;
                read.line = self.line;
            }
            let nested = read.piece > 0 || read.join == "\t";
            for (i, cell) in r.cells.iter().enumerate() {
                let (a, b) = (c.min(cols.len()), (c + cell.span).min(cols.len()));
                let x = x0 + cols[..a].iter().sum::<f32>();
                let w = cols[a..b].iter().sum::<f32>();
                c += cell.span;
                let (mut chunks, mut h) = (Vec::new(), 0.);
                if cell.merge != Merge::Goes {
                    let inner = (w - cell.room[1] - cell.room[3]).max(6.);
                    if i > 0 && !read.aside {
                        read.join = "\t";
                    }
                    let was = std::mem::replace(&mut self.in_cell, true);
                    (chunks, h) = self.stack(&cell.blocks, inner, read, numbers);
                    self.in_cell = was;
                }
                let full = h + cell.room[0] + cell.room[2];
                match cell.merge {
                    Merge::None => row.h = row.h.max(full),
                    Merge::Start => {
                        open.push((at, row.cells.len(), full));
                    }
                    Merge::Goes => {}
                }
                // One color over all the rows a cell is merged over.
                let shade = match (cell.merge, out.last()) {
                    (Merge::Goes, Some(r)) => r.cells.iter().find(|k: &&CellOut| (k.x - x).abs() < 0.5).and_then(|k| k.shade),
                    _ => cell.shade,
                };
                row.cells.push(CellOut { shade, x, w, h: full, down: 0., chunks, cell });
            }
            if !read.aside && !nested {
                (read.piece, read.join) = (0, "");
            }
            if row.h == 0. {
                row.h = r.cells.iter().map(|c| c.room[0] + c.room[2]).fold(if r.height.is_some() { 0. } else { 10. }, f32::max);
            }
            match r.height {
                Some((h, true)) => row.h = h,
                Some((h, false)) => row.h = row.h.max(h),
                None => {}
            }
            if self.doc.google && r.height.is_none_or(|h| !h.1) {
                // (Its lines, half a pixel of each.)
                row.h += 0.375;
            }
            out.push(row);
        }
        // A cell merged over rows shorter than what's in it: the last of them grows.
        for (r, c, h) in open {
            let x = out[r].cells[c].x;
            let mut last = r;
            while out.get(last + 1).is_some_and(|n| n.cells.iter().any(|k| (k.x - x).abs() < 0.5 && k.cell.merge == Merge::Goes)) {
                last += 1;
            }
            let have: f32 = out[r..=last].iter().map(|r| r.h).sum();
            if h > have {
                out[last].h += h - have;
            }
            out[r].cells[c].down = out[r + 1..=last].iter().map(|r| r.h).sum();
        }
        out
    }

    // ------------------------------------------------------------ pages

    fn numbers(&self) -> Numbers {
        let n = self.sheets.last().map_or(1, |s| s.number);
        Numbers { page: numbered(n, &self.sect().numbers), pages: String::new(), section: String::new() }
    }

    /// Which header (or footer) a page has: default, first, even.
    fn kind(&self, s: &Section, sheet: &Sheet) -> usize {
        if s.first_differs && sheet.first {
            1
        } else if self.doc.even_differs && sheet.number.is_multiple_of(2) {
            2
        } else {
            0
        }
    }

    fn head_height(&mut self, s: &'a Section, file: Option<&'a String>, foot: bool) -> f32 {
        let Some(file) = file else { return 0. };
        let key = (format!("{file}\0{}", s.w), foot);
        if let Some(h) = self.heads.get(&key) {
            return *h;
        }
        let blocks = self.doc.parts.get(file).map_or(&[][..], |b| b);
        let numbers = Numbers { page: "1".into(), pages: "1".into(), section: "1".into() };
        let (_, h) = self.stack(blocks, s.w - s.margin[1] - s.margin[3], &mut Reading { line: 0, piece: 0, join: "", aside: true }, &numbers);
        self.heads.insert(key, h);
        h
    }

    fn new_page(&mut self) {
        self.turn = false;
        self.end_notes();
        let s = self.sect();
        let before = self.sheets.last();
        let first = before.is_none_or(|b| b.section != self.sec);
        let number = match (first, s.start) {
            (true, Some(n)) => n,
            _ => before.map_or(1, |b| b.number + 1),
        };
        let sheet = Sheet { section: self.sec, number, first, under: Vec::new(), items: Vec::new(), over: Vec::new() };
        let kind = self.kind(s, &sheet);
        self.sheets.push(sheet);
        let head = self.head_height(s, s.headers[kind].as_ref(), false);
        let foot = self.head_height(s, s.footers[kind].as_ref(), true);
        // A tall header pushes the text down; a margin below zero says it never does.
        self.top = if s.margin[0] < 0. { -s.margin[0] } else if head > 0. { s.margin[0].max(s.header + head) } else { s.margin[0] };
        let low = if s.margin[2] < 0. { -s.margin[2] } else if foot > 0. { s.margin[2].max(s.footer + foot) } else { s.margin[2] };
        self.bottom = (s.h - low).max(self.top + 40.);
        (self.y, self.col_top, self.lowest, self.col) = (self.top, self.top, self.top, 0);
        self.around.clear();
    }

    /// The next column, or the next page.
    fn next_column(&mut self) {
        self.lowest = self.lowest.max(self.y);
        if self.col + 1 < self.sect().cols.len() {
            self.col += 1;
            self.y = self.col_top;
        } else {
            self.new_page();
        }
    }

    /// Nothing on this page (or column) yet.
    fn at_top(&self) -> bool {
        self.y <= self.col_top + 0.01
    }

    fn end_notes(&mut self) {
        let notes = std::mem::take(&mut self.notes);
        let h = std::mem::take(&mut self.notes_h);
        let Some(sheet) = self.sheets.last_mut().filter(|_| !notes.is_empty()) else { return };
        let x = self.doc.sections[sheet.section].0.margin[1];
        let y = self.bottom - h;
        sheet.items.push(Item::Fill { x, y: y + 4., w: 144., h: 0.5, color: 0 });
        for c in notes {
            push_all(&mut sheet.under, c.under, x, y + 10. + c.y);
            push_all(&mut sheet.items, c.items, x, y + 10. + c.y);
        }
    }

    /// Where the column starts, and its width.
    fn column(&self) -> (f32, f32) {
        let s = self.sect();
        let (x, w) = s.cols[self.col.min(s.cols.len() - 1)];
        (s.margin[1] + x, w)
    }

    fn room_left(&self) -> f32 {
        self.bottom - self.notes_h - self.y
    }

    /// How tall the notes named on a line are.
    fn note_height(&mut self, line: &Line) -> f32 {
        if line.notes.is_empty() {
            return 0.;
        }
        let s = self.sect();
        let w = s.w - s.margin[1] - s.margin[3];
        let doc = self.doc;
        let mut h = if self.notes.is_empty() { 10. } else { 0. };
        for n in &line.notes {
            if let Some(b) = doc.notes.get(n) {
                h += self.stack(b, w, &mut Reading { line: 0, piece: 0, join: "", aside: true }, &Numbers::default()).1;
            }
        }
        h
    }

    fn add_notes(&mut self, line: &Line) {
        let s = self.sect();
        let w = s.w - s.margin[1] - s.margin[3];
        let doc = self.doc;
        for n in &line.notes {
            let Some(b) = doc.notes.get(n) else { continue };
            if self.notes.is_empty() {
                self.notes_h = 10.;
            }
            let (chunks, h) = self.stack(b, w, &mut Reading { line: 0, piece: 0, join: "", aside: true }, &Numbers::default());
            let from = self.notes_h - 10.;
            self.notes.extend(chunks.into_iter().map(|c| Chunk { y: c.y + from, ..c }));
            self.notes_h += h;
        }
    }

    fn section(&mut self, i: usize) {
        self.sec = i;
        let s = self.sect();
        let same_paper = self.sheets.last().is_some_and(|b| {
            let b = &self.doc.sections[b.section].0;
            (b.w, b.h) == (s.w, s.h)
        });
        if s.goes_on && i > 0 && same_paper && !self.turn {
            // On the same page, under everything before it.
            self.y = self.lowest.max(self.y);
            (self.col, self.col_top, self.lowest) = (0, self.y, self.y);
        } else {
            self.new_page();
        }
        let blocks = &self.doc.sections[i].1;
        for (k, b) in blocks.iter().enumerate() {
            if self.turn {
                self.new_page();
            }
            match b {
                Block::Para(p) => self.para(p, blocks, k),
                Block::Table(t) => self.place_table(t),
            }
        }
        self.lowest = self.lowest.max(self.y);
    }

    /// How tall a run of blocks that stay together is: headings, and the first lines after them.
    fn together(&mut self, blocks: &'a [Block], from: usize) -> f32 {
        let w = self.column().1;
        let mut h = 0.;
        let numbers = self.numbers();
        for (k, b) in blocks.iter().enumerate().skip(from).take(12) {
            let mut aside = Reading { line: 0, piece: 0, join: "", aside: true };
            match b {
                Block::Para(p) => {
                    let keeps = p.props.keep_next == Some(true);
                    let style = lines_of(&p.props, self.doc.google);
                    let lines = Breaker::new(&self.fonts, &p.rich, &style, &p.mark).rest(w, &mut aside);
                    if k > from {
                        h += self.above(p, next_to(blocks, k - 1));
                    }
                    if !keeps {
                        // Two lines of it at least; all of three, which can't leave one alone.
                        let least = if lines.len() == 3 && p.props.widows != Some(false) { 3 } else { 2 };
                        return h + lines.iter().take(least).map(|l| l.h).sum::<f32>();
                    }
                    h += lines.iter().map(|l| l.h).sum::<f32>() + self.ruled(p, next_to(blocks, k.wrapping_sub(1)), next_to(blocks, k + 1)).1 + self.below(p, next_to(blocks, k + 1));
                }
                Block::Table(t) => {
                    return h + self.table(t, w, &mut aside, &numbers).first().map_or(0., |r| r.h);
                }
            }
        }
        h
    }

    fn para(&mut self, p: &'a Para, blocks: &'a [Block], k: usize) {
        let (before, after) = (k.checked_sub(1).and_then(|i| next_to(blocks, i)), next_to(blocks, k + 1));
        if p.props.new_page == Some(true) && !self.at_top() {
            self.new_page();
        }
        // Word started a page here, and this one is about full: so does this.
        if p.hints.first() == Some(&p.rich.label) && self.nearly_full() {
            self.next_column();
        }
        let gap = self.above(p, before);
        if p.props.keep_next == Some(true) && !self.at_top() && before.is_none_or(|b| b.props.keep_next != Some(true)) {
            let h = self.together(blocks, k);
            if gap + h > self.room_left() && h < (self.bottom - self.top) * 0.8 {
                self.next_column();
            }
        }
        // No room above at the top of a page it only ran on to.
        if !(self.at_top() && self.sheets.len() > 1 && !self.sheets.last().is_some_and(|s| s.first) && p.props.new_page != Some(true)) {
            self.y += gap;
        }
        let ruled = self.ruled(p, before, after);
        self.y += ruled.0;
        self.line += 1;
        let mut read = Reading { line: self.line, piece: 0, join: "", aside: false };
        for f in &p.floats {
            self.float(f);
        }
        let numbers = self.numbers();
        let made = with_numbers(&p.rich, &numbers);
        let rich = made.as_ref().unwrap_or(&p.rich);
        let style = lines_of(&p.props, self.doc.google);
        let dress = [before.map(|b| &b.props), after.map(|a| &a.props)];
        if self.beside() {
            // Each line has the room the drawings beside it leave.
            let fresh = Fonts::new(self.fonts.system());
            let fonts = std::mem::replace(&mut self.fonts, fresh);
            let mut b = Breaker::new(&fonts, rich, &style, &p.mark);
            let mut first = true;
            loop {
                let (x, room) = self.beside_at(style.spacing, p.mark.size * 1.2);
                let Some(l) = b.next(x, room, &mut read) else { break };
                if l.h > self.room_left() && !self.at_top() {
                    self.next_column();
                }
                let end = l.end;
                self.put_line(p, l, dress, first, end == End::Last);
                first = false;
                if matches!(end, End::Page | End::Column) {
                    if end == End::Page { self.new_page() } else { self.next_column() }
                }
            }
            drop(b);
            self.fonts = fonts;
        } else {
            let w = self.column().1;
            let lines = Breaker::new(&self.fonts, rich, &style, &p.mark).rest(w, &mut read);
            self.place_lines(p, lines, dress);
        }
        self.y += ruled.1 + self.below(p, after);
    }

    /// Whether the page is so full that Word's own break is the right one.
    fn nearly_full(&self) -> bool {
        self.y - self.top > (self.bottom - self.top) * 0.82
    }

    fn put_line(&mut self, p: &Para, l: Line, dress: [Option<&ParaProps>; 2], first: bool, last: bool) {
        let (x, w) = self.column();
        self.add_notes(&l);
        let (mut under, mut items) = (Vec::new(), l.items);
        self.dress(&p.props, dress[0], dress[1], w, first, last, l.h, &mut under, &mut items);
        let y = self.y;
        if first && let Some(level) = p.props.heading.filter(|l| *l > 0) {
            let text: String = p.rich.text.chars().map(|c| if matches!(c, '\t' | crate::pages::BREAK) { ' ' } else { c }).filter(|c| !c.is_control() && *c != crate::pages::OBJECT).collect();
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !text.is_empty() {
                self.toc.push(crate::pages::Head { level, text: text.into(), page: self.sheets.len().saturating_sub(1), y });
            }
        }
        if let Some(s) = self.sheets.last_mut() {
            push_all(&mut s.under, under, x, y);
            push_all(&mut s.items, items, x, y);
        }
        self.y += l.h;
    }

    fn place_lines(&mut self, p: &Para, lines: Vec<Line>, dress: [Option<&ParaProps>; 2]) {
        let n = lines.len();
        let mut heights = Vec::with_capacity(n);
        for l in &lines {
            heights.push(l.h + self.note_height(l));
        }
        // The line Word last started a page with.
        let hint = |a: usize| p.hints.iter().any(|h| lines.get(a).is_some_and(|l| l.bytes.start < *h + l.bytes.len() / 2 && *h < l.bytes.end) && *h > 0);
        let hints: Vec<bool> = (0..n).map(hint).collect();
        let ends: Vec<End> = lines.iter().map(|l| l.end).collect();
        let mut lines = lines.into_iter();
        let mut i = 0;
        let (widows, whole) = (p.props.widows != Some(false), p.props.keep_lines == Some(true));
        while i < n {
            // How many fit here.
            let room = self.room_left();
            let (mut fit, mut h) = (0, 0.);
            while i + fit < n && h + heights[i + fit] <= room + 0.5 {
                if fit + i > 0 && hints[i + fit] && self.y + h - self.top > (self.bottom - self.top) * 0.82 {
                    break;
                }
                h += heights[i + fit];
                fit += 1;
                if matches!(ends[i + fit - 1], End::Page | End::Column) {
                    break;
                }
            }
            let broke = fit > 0 && matches!(ends[i + fit - 1], End::Page | End::Column);
            let left = n - i - fit;
            if left > 0 && !broke {
                if whole && i == 0 && !self.at_top() && heights.iter().sum::<f32>() < self.bottom - self.top {
                    fit = 0;
                } else if widows && fit > 0 {
                    // Never one line alone, at the foot of a page or at the top of the next.
                    if left == 1 && fit > 1 {
                        fit -= 1;
                    }
                    if i == 0 && fit == 1 && n > 1 {
                        fit = 0;
                    }
                }
            }
            if fit == 0 && self.at_top() {
                fit = 1;
            }
            for _ in 0..fit {
                let Some(l) = lines.next() else { break };
                self.put_line(p, l, dress, i == 0, i + 1 == n);
                i += 1;
            }
            if broke && ends[i - 1] == End::Page && i == n {
                self.turn = true;
            } else if broke && ends[i - 1] == End::Page {
                self.new_page();
            } else if i < n || broke {
                self.next_column();
            }
        }
    }

    // ------------------------------------------------------------ drawings that float

    fn float(&mut self, f: &'a Float) {
        let s = self.sect();
        let (cx, cw) = self.column();
        let (mx, mw) = (s.margin[1], s.w - s.margin[1] - s.margin[3]);
        let (x0, w0) = match f.x.from.as_str() {
            "page" => (0., s.w),
            "margin" | "insideMargin" | "outsideMargin" => (mx, mw),
            "leftMargin" => (0., mx),
            "rightMargin" => (mx + mw, s.margin[3]),
            _ => (cx, cw),
        };
        let x = x0 + match f.x.align.as_deref() {
            Some("center") => (w0 - f.w) / 2.,
            Some("right" | "outside") => w0 - f.w,
            Some(_) => 0.,
            None => f.x.offset,
        };
        let below = f.wrap == Wrap::Below;
        if below && f.h > self.room_left() && !self.at_top() {
            self.next_column();
        }
        let (y0, h0) = match f.y.from.as_str() {
            "page" => (0., s.h),
            "margin" => (self.top, self.bottom - self.top),
            "topMargin" => (0., self.top),
            "bottomMargin" => (self.bottom, s.h - self.bottom),
            _ => (self.y, 0.),
        };
        let y = y0 + match f.y.align.as_deref() {
            Some("center") => (h0 - f.h) / 2.,
            Some("bottom" | "outside") => h0 - f.h,
            Some(_) => 0.,
            None => f.y.offset,
        };
        // Kept on the page.
        let y = if f.wrap == Wrap::None { y } else { y.min(s.h - f.h).max(0.) };
        let numbers = self.numbers();
        let items = self.drawn(f, &numbers);
        if let Some(sheet) = self.sheets.last_mut() {
            push_all(if f.behind { &mut sheet.under } else if f.wrap == Wrap::None { &mut sheet.over } else { &mut sheet.items }, items, x, y);
        }
        match f.wrap {
            Wrap::Around => self.around.push([x - f.gap, y, x + f.w + f.gap, y + f.h]),
            Wrap::Below if y + f.h > self.y => self.y = y + f.h,
            _ => {}
        }
    }

    /// Something here for text to go around.
    fn beside(&self) -> bool {
        self.around.iter().any(|a| a[3] > self.y)
    }

    /// The widest room on a line here: from where in the column, and how much.
    fn beside_at(&mut self, spacing: Spacing, size: f32) -> (f32, f32) {
        let h = match spacing {
            Spacing::Exactly(h) | Spacing::AtLeast(h) => h.max(4.),
            Spacing::Times(k) => size * k.max(0.5),
        };
        for _ in 0..50 {
            let (x, w) = self.column();
            let mut free = vec![(x, x + w)];
            for a in self.around.iter().filter(|a| a[1] < self.y + h && a[3] > self.y) {
                free = free.into_iter().flat_map(|(l, r)| [(l, r.min(a[0])), (l.max(a[2]), r)]).filter(|(l, r)| r - l > 1.).collect();
            }
            let best = free.into_iter().max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
            if let Some((l, r)) = best.filter(|(l, r)| r - l >= 60_f32.min(w)) {
                return (l - x, r - l);
            }
            // No room beside it: under it.
            let under = self.around.iter().filter(|a| a[3] > self.y).map(|a| a[3]).fold(f32::MAX, f32::min);
            if under == f32::MAX {
                break;
            }
            self.y = under + 0.1;
            if self.room_left() < h {
                self.next_column();
            }
        }
        (0., self.column().1)
    }

    // ------------------------------------------------------------ rows on pages

    fn place_table(&mut self, t: &'a Table) {
        if self.beside() {
            self.y = self.around.iter().map(|a| a[3]).fold(self.y, f32::max);
        }
        let w = self.column().1;
        let numbers = self.numbers();
        let mut read = Reading { line: 0, piece: 0, join: "", aside: false };
        let rows = self.table(t, w, &mut read, &numbers);
        let heads = t.rows.iter().take_while(|r| r.head).count();
        let heads = if heads < t.rows.len() { heads } else { 0 };
        for (i, mut row) in rows.into_iter().enumerate() {
            let hinted = t.rows[i].cells.iter().any(|c| next_to(&c.blocks, 0).is_some_and(|p| p.hints.first() == Some(&p.rich.label)));
            if hinted && self.nearly_full() {
                self.next_column();
                self.heads(t, heads, i);
            }
            loop {
                let room = self.room_left();
                if row.h <= room + 0.5 {
                    self.put_row(row);
                    break;
                }
                let page = self.bottom - self.top;
                // A tall row goes on over the page; a short one moves whole.
                let splits = !t.rows[i].whole && row.h > page * 0.3 && room > page * 0.12 || row.h > page;
                if !splits && !self.at_top() {
                    self.next_column();
                    self.heads(t, heads, i);
                    continue;
                }
                match row.split(room) {
                    Some((here, rest)) => {
                        self.put_row(here);
                        row = rest;
                        self.next_column();
                        self.heads(t, heads, i);
                    }
                    None if self.at_top() => {
                        self.put_row(row);
                        break;
                    }
                    None => {
                        self.next_column();
                        self.heads(t, heads, i);
                    }
                }
            }
        }
    }

    /// The table's first rows, said again at the top of a page.
    fn heads(&mut self, t: &'a Table, heads: usize, at: usize) {
        if heads == 0 || at < heads {
            return;
        }
        let w = self.column().1;
        let numbers = self.numbers();
        let mut read = Reading { line: 0, piece: 0, join: "", aside: true };
        let rows = self.table(t, w, &mut read, &numbers);
        for r in rows.into_iter().take(heads) {
            if r.h < self.room_left() * 0.5 {
                self.put_row(r);
            }
        }
    }

    fn put_row(&mut self, row: RowOut) {
        let x = self.column().0;
        let (y, h) = (self.y, row.h);
        let (under, items) = (row.under(), row.items());
        if let Some(s) = self.sheets.last_mut() {
            push_all(&mut s.under, under, x, y);
            push_all(&mut s.items, items, x, y);
        }
        self.y += h;
    }

    // ------------------------------------------------------------ headers and footers

    fn finish(mut self) -> Vec<Page> {
        self.end_notes();
        let sheets = std::mem::take(&mut self.sheets);
        let total = sheets.len();
        let in_section: Vec<usize> = (0..self.doc.sections.len()).map(|i| sheets.iter().filter(|s| s.section == i).count()).collect();
        let mut out = Vec::with_capacity(total);
        for sheet in sheets {
            let s = &self.doc.sections[sheet.section].0;
            self.sec = sheet.section;
            let numbers = Numbers { page: numbered(sheet.number, &s.numbers), pages: total.to_string(), section: in_section[sheet.section].to_string() };
            let kind = self.kind(s, &sheet);
            let mut page = Page { w: s.w, h: s.h, items: Vec::with_capacity(sheet.items.len() + 8) };
            let w = s.w - s.margin[1] - s.margin[3];
            let (mut under, mut over) = (Vec::new(), Vec::new());
            for (file, foot) in [(&s.headers[kind], false), (&s.footers[kind], true)] {
                let Some(blocks) = file.as_ref().and_then(|f| self.doc.parts.get(f)) else { continue };
                let (chunks, h) = self.stack(blocks, w, &mut Reading { line: 0, piece: 0, join: "", aside: true }, &numbers);
                let y = if foot { s.h - s.footer - h } else { s.header };
                for c in chunks {
                    push_all(&mut under, c.under, s.margin[1], y + c.y);
                    push_all(&mut over, c.items, s.margin[1], y + c.y);
                }
            }
            page.items.extend(under);
            page.items.extend(over);
            page.items.extend(sheet.under);
            page.items.extend(sheet.items);
            page.items.extend(sheet.over);
            out.push(page);
        }
        out
    }
}

struct CellOut<'a> {
    shade: Option<u32>,
    x: f32,
    w: f32,
    /// What's in it, with its own room around.
    h: f32,
    /// How far it goes on under its row (merged down).
    down: f32,
    chunks: Vec<Chunk>,
    cell: &'a Cell,
}

struct RowOut<'a> {
    h: f32,
    cells: Vec<CellOut<'a>>,
}

impl<'a> RowOut<'a> {
    fn under(&self) -> Vec<Item> {
        self.cells.iter().filter_map(|c| c.shade.map(|s| Item::Fill { x: c.x, y: 0., w: c.w, h: self.h, color: s })).collect()
    }

    fn items(self) -> Vec<Item> {
        let mut out = Vec::new();
        for c in self.cells {
            let free = self.h + c.down - c.h;
            let y = c.cell.room[0] + match c.cell.stand {
                1 => (free / 2.).max(0.),
                2 => free.max(0.),
                _ => 0.,
            };
            // Inside a merged cell there are no lines.
            let merged = [c.cell.merge != Merge::Goes, true, c.cell.merge == Merge::None || c.down == 0. && c.cell.merge == Merge::Start, true];
            for k in c.chunks {
                push_all(&mut out, k.under, c.x + c.cell.room[1], y + k.y);
                push_all(&mut out, k.items, c.x + c.cell.room[1], y + k.y);
            }
            frame(&c.cell.borders, merged, c.x, 0., c.w, self.h, &mut out);
        }
        out
    }

    /// What fits in `room` points, and the rest. None when nothing would.
    fn split(&mut self, room: f32) -> Option<(RowOut<'a>, RowOut<'a>)> {
        let mut rest_h = 0f32;
        let fits = |c: &CellOut| c.chunks.iter().filter(|k| k.y + k.h + c.cell.room[0] <= room).count();
        // Every cell with something in it shows some of it here.
        if self.cells.iter().any(|c| !c.chunks.is_empty() && fits(c) == 0) {
            return None;
        }
        let mut here = RowOut { h: room, cells: Vec::new() };
        let mut rest = RowOut { h: 0., cells: Vec::new() };
        for mut c in std::mem::take(&mut self.cells) {
            let n = fits(&c);
            let mut tail = c.chunks.split_off(n);
            let from = tail.first().map_or(0., |k| k.y);
            tail.iter_mut().for_each(|k| k.y -= from);
            let around = c.cell.room[0] + c.cell.room[2];
            let tail_h = tail.last().map_or(0., |k| k.y + k.h) + around;
            rest_h = rest_h.max(tail_h);
            rest.cells.push(CellOut { shade: c.shade, x: c.x, w: c.w, h: tail_h, down: 0., chunks: tail, cell: c.cell });
            c.h = c.chunks.last().map_or(0., |k| k.y + k.h) + around;
            c.down = 0.;
            here.cells.push(c);
        }
        rest.h = rest_h;
        Some((here, rest))
    }
}
