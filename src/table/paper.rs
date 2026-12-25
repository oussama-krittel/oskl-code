//! A workbook's sheet drawn as it looks in Excel: white, with its colors and borders, row heights,
//! merged cells, text running over empty cells, and frozen rows and columns. Only the cells in view
//! are looked at, both ways, so a sheet of a million rows scrolls like a small one.

use super::*;
use crate::office::Look;
use crate::xlsx::SheetData;
use gpui::{AnyElement, MouseButton, MouseDownEvent, MouseMoveEvent, point, size};

/// Excel's own colors: the sheet is white whatever the theme, as the colors in it expect.
const PAPER: u32 = 0xFFFFFF;
const GRID: u32 = 0xE1E1E1;
const HEAD: u32 = 0xF3F3F3;
const HEAD_LINE: u32 = 0xC8C8C8;
const HEAD_TEXT: u32 = 0x5C5C5C;
const INK: u32 = 0x000000;
/// One device pixel on a Retina screen: the line Excel draws for a thin border.
const HAIR: f32 = 0.5;
/// Excel's selection.
const SELECT: u32 = 0x217346;
const HEAD_SEL: u32 = 0xD3E3D6;
/// The column letters' height, and the most rows a selection's sum looks at.
const HEAD_H: f32 = 20.;
const SUM_ROWS: usize = 1_100_000;

/// A sheet's rows and columns, placed.
pub struct Paper {
    pub cells: crate::xlsx::Cells,
    pub(super) merges: Vec<(usize, usize, usize, usize)>,
    /// A usual row's height, then the rows that have their own: (row, height, how much taller all
    /// of these before it are than usual ones).
    row_h: f32,
    own: Vec<(u32, f32, f64)>,
    frozen: (usize, usize),
    grid: bool,
    pub(super) cut: bool,
    /// Where it's scrolled to.
    at: (f64, f64),
}

impl Paper {
    /// Where a row starts, from the sheet's top (at 100%).
    fn y(&self, r: usize) -> f64 {
        let i = self.own.partition_point(|o| (o.0 as usize) < r);
        let more = i.checked_sub(1).map_or(0., |i| self.own[i].2 + (self.own[i].1 - self.row_h) as f64);
        r as f64 * self.row_h as f64 + more
    }

    /// The file changed: it's read again and shown at the same place.
    pub(super) fn keep_place(&mut self, old: &Paper) {
        self.at = old.at;
    }

    fn height(&self, r: usize) -> f32 {
        self.own.binary_search_by_key(&(r as u32), |o| o.0).map_or(self.row_h, |i| self.own[i].1)
    }

    /// The row at `y` (the last one before `end` past them all).
    fn row_at(&self, y: f64, end: usize) -> usize {
        let (mut a, mut b) = (0, end);
        while a + 1 < b {
            let m = (a + b) / 2;
            if self.y(m) <= y { a = m } else { b = m }
        }
        a
    }

    /// Rows shown: on past the last one, empty, like Excel's.
    fn rows(&self) -> usize {
        (self.cells.rows() + 30).max(100)
    }

    /// The merged range a cell is in.
    pub(super) fn merge(&self, r: usize, c: usize) -> Option<(usize, usize, usize, usize)> {
        self.merges.iter().copied().find(|m| (m.0..=m.2).contains(&r) && (m.1..=m.3).contains(&c))
    }
}

/// Points to pixels, as text sizes and heights are given.
const PT: f32 = 4. / 3.;
/// The size of a text in its cell: the app's font is a little wider than Excel's.
fn text_px(look: &Look) -> f32 {
    look.size.unwrap_or(11.) * 1.2
}

/// About how wide a text is (the app's font), before it's really measured.
fn about(text: &str, px: f32) -> f32 {
    text.chars().map(|c| if c.is_ascii_uppercase() || c == 'm' || c == 'w' { 0.68 } else if c as u32 > 0x2E80 { 1. } else if matches!(c, 'i' | 'l' | 'j' | 't' | 'f' | 'I' | ' ' | '.' | ',' | '\'' | '|') { 0.3 } else { 0.56 }).sum::<f32>() * px
}

impl Sheet {
    /// A workbook's sheet, with its looks, sizes and merged cells.
    pub fn spreadsheet(d: SheetData) -> Sheet {
        let default_w = d.col_w.map_or(64., |w| (w * 7. + 5.).round());
        // Empty columns past the data too, like a sheet (at least A to Z).
        let cols = d.cells.cols().max(d.widths.len().min(200)).max(26);
        let widths: Vec<f32> = (0..cols).map(|c| d.widths.get(c).copied().flatten().map_or(default_w, |w| if w == 0. { 0. } else { (w * 7. + 5.).round() })).collect();
        let row_h = d.row_h.unwrap_or(15.).clamp(0., 409.) * PT;
        let mut own: Vec<(u32, f32)> = d.heights.iter().map(|(r, h)| (*r, h.clamp(0., 409.) * PT)).collect();
        // Rows without a height whose text is bigger or wraps: as tall as it needs, as Excel makes them.
        let looks = &d.cells.styles.xfs;
        let tall: Vec<bool> = looks.iter().map(|x| x.look.wrap || text_px(&x.look) * 1.3 > row_h + 2.).collect();
        if row_h > 0. && tall.contains(&true) {
            let set = own.len();
            for r in 0..d.cells.rows() {
                if own[..set].binary_search_by_key(&(r as u32), |o| o.0).is_ok() {
                    continue;
                }
                let mut need = row_h;
                for c in d.cells.row(r, 0).filter(|c| tall.get(c.look()).copied().unwrap_or(false) && !c.is_empty()) {
                    let look = &looks[c.look()].look;
                    let (px, w) = (text_px(look), widths[c.col()].max(8.) - 6.);
                    let lines = if look.wrap && !d.merges.iter().any(|m| (m.0..=m.2).contains(&r) && (m.1..=m.3).contains(&c.col())) { c.text().split('\n').map(|l| (about(l, px) / w).ceil().max(1.)).sum() } else { 1. };
                    need = need.max(lines * px * 1.25 + 3.);
                }
                if need > row_h {
                    own.push((r as u32, need.min(546.)));
                }
            }
            own.sort_by_key(|o| o.0);
        }
        let mut more = 0f64;
        let own = own
            .into_iter()
            .map(|(r, h)| {
                let o = (r, h, more);
                more += (h - row_h) as f64;
                o
            })
            .collect();
        let paper = Paper { cells: d.cells, merges: d.merges, row_h, own, frozen: d.frozen, grid: d.grid, cut: d.cut, at: (0., 0.) };
        Sheet { name: d.name, store: Store::Book(paper), cols, header: false, widths }
    }

    pub(super) fn paper(&self) -> Option<&Paper> {
        match &self.store {
            Store::Book(p) => Some(p),
            _ => None,
        }
    }

    pub(super) fn paper_mut(&mut self) -> Option<&mut Paper> {
        match &mut self.store {
            Store::Book(p) => Some(p),
            _ => None,
        }
    }
}

/// Where everything is on screen: sizes at this zoom, in the app's points.
struct Place {
    z: f32,
    pane: (f32, f32),
    /// Row numbers' width and column letters' height.
    left: f32,
    top: f32,
    /// Where each column starts, and the end of the last.
    xs: Vec<f64>,
    /// Frozen rows and columns, and the room they take.
    frozen: (usize, usize),
    fw: f32,
    fh: f32,
    at: (f64, f64),
    rows: usize,
}

impl Place {
    fn x(&self, c: usize) -> f32 {
        let x = self.xs[c.min(self.xs.len() - 1)] * self.z as f64;
        self.left + (x - if c >= self.frozen.1 { self.at.0 } else { 0. }) as f32
    }

    fn y(&self, p: &Paper, r: usize) -> f32 {
        self.top + (p.y(r) * self.z as f64 - if r >= self.frozen.0 { self.at.1 } else { 0. }) as f32
    }

    /// The columns between two places on screen (past the frozen ones).
    fn cols(&self) -> Range<usize> {
        let from = (self.at.0 + self.fw as f64) / self.z as f64;
        let to = (self.at.0 + (self.pane.0 - self.left) as f64) / self.z as f64;
        let n = self.xs.len() - 1;
        let a = self.xs.partition_point(|x| *x <= from).saturating_sub(1).max(self.frozen.1).min(n);
        a..self.xs.partition_point(|x| *x < to).clamp(a, n)
    }

    fn rows(&self, p: &Paper) -> Range<usize> {
        let a = p.row_at((self.at.1 + self.fh as f64) / self.z as f64, self.rows).max(self.frozen.0);
        let b = p.row_at((self.at.1 + (self.pane.1 - self.top) as f64) / self.z as f64, self.rows) + 1;
        a..b.clamp(a, self.rows)
    }

    /// How far it scrolls each way.
    fn most(&self, p: &Paper) -> (f64, f64) {
        let z = self.z as f64;
        ((self.xs[self.xs.len() - 1] * z - (self.pane.0 - self.left) as f64).max(0.), (p.y(self.rows) * z - (self.pane.1 - self.top) as f64).max(0.))
    }
}

/// Borders of `w` points on these sides (left 1, right 2, top 4, bottom 8).
fn edges<E: Styled>(mut el: E, sides: u8, w: f32) -> E {
    let w: gpui::AbsoluteLength = gpui::px(w).into();
    let b = &mut el.style().border_widths;
    for (bit, side) in [(1, &mut b.left), (2, &mut b.right), (4, &mut b.top), (8, &mut b.bottom)] {
        if sides & bit != 0 {
            *side = Some(w);
        }
    }
    el
}

fn boxed(x: f32, y: f32, w: f32, h: f32) -> gpui::Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
}

impl TableView {
    fn place(&self) -> Option<Place> {
        let s = self.sheets.get(self.current)?;
        let p = s.paper()?;
        let (z, area) = (self.zoom, self.area.get().size);
        let pane = (area.width / gpui::px(1.) / crate::ui::scale(), area.height / gpui::px(1.) / crate::ui::scale());
        let left = (if p.rows() > 100_000 { 58. } else if p.rows() > 9_999 { 46. } else { 38. }) * z;
        let top = HEAD_H * z;
        let mut xs = Vec::with_capacity(s.cols + 1);
        let mut x = 0f64;
        xs.push(0.);
        for w in &s.widths {
            x += *w as f64;
            xs.push(x);
        }
        // Frozen parts that would leave no room to scroll the rest scroll too.
        let frozen_h = p.y(p.frozen.0) as f32 * z;
        let fr = if frozen_h > (pane.1 - top) * 0.75 { 0 } else { p.frozen.0.min(p.rows()) };
        let frozen_w = xs[p.frozen.1.min(s.cols)] as f32 * z;
        let fc = if frozen_w > (pane.0 - left) * 0.75 { 0 } else { p.frozen.1.min(s.cols) };
        let mut at = Place { z, pane, left, top, frozen: (fr, fc), fw: if fc == 0 { 0. } else { frozen_w }, fh: if fr == 0 { 0. } else { frozen_h }, at: p.at, rows: p.rows(), xs };
        let most = at.most(p);
        at.at = (p.at.0.clamp(0., most.0), p.at.1.clamp(0., most.1));
        Some(at)
    }

    /// Scrolls the sheet, and says whether it moved.
    pub fn scroll_paper(&mut self, dx: f32, dy: f32) -> bool {
        let Some(at) = self.place() else { return false };
        let Some(p) = self.sheets.get_mut(self.current).and_then(Sheet::paper_mut) else { return false };
        let most = at.most(p);
        let s = crate::ui::scale();
        let to = ((at.at.0 - (dx / s) as f64).clamp(0., most.0), (at.at.1 - (dy / s) as f64).clamp(0., most.1));
        std::mem::replace(&mut p.at, to) != to
    }

    /// Zooms the sheet, the cell at `at` (from the pane's corner) staying there.
    pub(super) fn zoom_paper(&mut self, at: (f32, f32), zoom: f32) {
        let was = self.place();
        self.zoom = zoom;
        let (Some(was), Some(now)) = (was, self.place()) else { return };
        let Some(p) = self.sheets.get_mut(self.current).and_then(Sheet::paper_mut) else { return };
        let (k, s) = ((now.z / was.z) as f64, crate::ui::scale());
        // Over what's frozen, or the numbers: the first cell past it stays.
        let one = |at: f32, scrolled: f64, before: (f32, f32), after: (f32, f32)| {
            let x = at / s;
            if x <= before.0 + before.1 { scrolled * k } else { (scrolled + (x - before.0) as f64) * k - (x - after.0) as f64 }
        };
        let most = now.most(p);
        p.at = (one(at.0, was.at.0, (was.left, was.fw), (now.left, now.fw)).clamp(0., most.0), one(at.1, was.at.1, (was.top, was.fh), (now.top, now.fh)).clamp(0., most.1));
    }

    /// Brings a cell into view.
    pub(super) fn reveal(&mut self, r: usize, c: usize) {
        let Some(at) = self.place() else { return };
        let Some(p) = self.sheets.get_mut(self.current).and_then(Sheet::paper_mut) else { return };
        let mut to = at.at;
        if c >= at.frozen.1 {
            let (a, b) = (at.x(c), at.x(c + 1));
            if a < at.left + at.fw {
                to.0 -= (at.left + at.fw - a) as f64;
            } else if b > at.pane.0 {
                to.0 += (b - at.pane.0).min(a - at.left - at.fw) as f64;
            }
        }
        if r >= at.frozen.0 {
            let (a, b) = (at.y(p, r), at.y(p, r + 1));
            if a < at.top + at.fh {
                to.1 -= (at.top + at.fh - a) as f64;
            } else if b > at.pane.1 {
                to.1 += (b - at.pane.1).min(a - at.top - at.fh) as f64;
            }
        }
        p.at = to;
    }

    /// The rows a page down moves by.
    pub(super) fn page_rows(&self) -> usize {
        self.place().zip(self.sheets.get(self.current).and_then(Sheet::paper)).map_or(20, |(at, p)| at.rows(p).len().saturating_sub(2).max(1))
    }

    /// The row and column under the pointer; None for the one it's over the numbers or letters of.
    fn cell_at(&self, pos: gpui::Point<Pixels>) -> Option<(Option<usize>, Option<usize>)> {
        let at = self.place()?;
        let s = self.sheets.get(self.current)?;
        let p = s.paper()?;
        let rel = pos - self.area.get().origin;
        let (x, y) = (rel.x / gpui::px(1.) / crate::ui::scale(), rel.y / gpui::px(1.) / crate::ui::scale());
        let z = at.z as f64;
        let col = (x >= at.left).then(|| {
            let v = (x - at.left) as f64 + if x - at.left >= at.fw { at.at.0 } else { 0. };
            at.xs.partition_point(|e| *e * z <= v).saturating_sub(1).min(s.cols - 1)
        });
        let row = (y >= at.top).then(|| p.row_at(((y - at.top) as f64 + if y - at.top >= at.fh { at.at.1 } else { 0. }) / z, at.rows));
        Some((row, col))
    }

    fn press_paper(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((r, c)) = self.cell_at(ev.position) else { return };
        let (rows, cols) = self.sheets.get(self.current).map_or((1, 1), |s| (s.rows().max(1), s.cols));
        match (r, c) {
            (Some(r), Some(c)) => self.select(r, c, ev.modifiers.shift, window, cx),
            // A whole row or column, by its number or letter; the corner, all of it.
            (r, c) => {
                self.sel = Some((r.unwrap_or(0), c.unwrap_or(0)));
                self.sel_end = Some((r.unwrap_or(rows - 1), c.unwrap_or(cols - 1)));
                window.focus(&self.focus, cx);
                cx.notify();
            }
        }
    }

    /// What a selection of several cells adds up to.
    pub(super) fn sums(&mut self) -> Option<SharedString> {
        let key = (self.current, self.sel?, self.sel_end?);
        if let Some((k, text)) = &self.sums
            && *k == key
        {
            return text.clone();
        }
        let ((r0, c0), (r1, c1)) = self.range()?;
        let p = self.sheets.get(self.current)?.paper()?;
        let (mut filled, mut numbers, mut sum, mut days) = (0usize, 0usize, 0f64, false);
        for r in r0..(r1 + 1).min(p.cells.rows()).min(r0 + SUM_ROWS) {
            for x in p.cells.row(r, c0).take_while(|x| x.col() <= c1).filter(|x| !x.is_empty()) {
                filled += 1;
                if let Some(n) = x.number() {
                    numbers += 1;
                    sum += n;
                    days |= numbers == 1 && x.is_date();
                }
            }
        }
        let show = |n: f64| {
            let s = crate::office::format_number((n * 1e4).round() / 1e4, "General");
            let (int, rest) = s.split_once('.').map_or((s.as_str(), None), |(a, b)| (a, Some(b)));
            let (sign, int) = int.strip_prefix('-').map_or(("", int), |i| ("-", i));
            format!("{sign}{}{}", int.parse().map_or(int.to_string(), group), rest.map(|r| format!(".{r}")).unwrap_or_default())
        };
        let text = (filled > 1).then(|| {
            let count = format!("Count {}", group(filled));
            if numbers > 0 && !days { format!("Sum {}   Average {}   {count}", show(sum), show(sum / numbers as f64)).into() } else { count.into() }
        });
        self.sums = Some((key, text.clone()));
        text
    }

    /// The cells of some rows and columns, in their part of the pane (`x`, `y`, `w`, `h`).
    #[allow(clippy::too_many_arguments)]
    fn paper_part(&self, s: &Sheet, p: &Paper, at: &Place, rows: Range<usize>, cols: Range<usize>, (x, y, w, h): (f32, f32, f32, f32), window: &Window) -> AnyElement {
        let z = at.z;
        let left = |c: usize| at.x(c) - x;
        let top = |r: usize| at.y(p, r) - y;
        let looks = &p.cells.styles.xfs;
        let plain = Look::default();
        let mut under: Vec<AnyElement> = Vec::new();
        let mut texts: Vec<AnyElement> = Vec::new();
        // The merged ranges that show here; their cells are drawn as one.
        let merged: Vec<_> = p.merges.iter().copied().filter(|m| m.0 < rows.end && m.2 >= rows.start && m.1 < cols.end && m.3 >= cols.start).collect();
        let in_merge = |r: usize, c: usize| merged.iter().any(|m| (m.0..=m.2).contains(&r) && (m.1..=m.3).contains(&c));
        for r in rows.clone() {
            let rh = p.height(r);
            if rh == 0. {
                continue;
            }
            let (ty, rh) = (top(r), rh * z);
            // Text from a cell out of view on the left can run into this part.
            let from_left = p.cells.before(r, cols.start).filter(|c| cols.start - c.col() < 30 && !in_merge(r, c.col()));
            for cell in from_left.into_iter().chain(p.cells.row(r, cols.start).take_while(|c| c.col() < cols.end)) {
                let c = cell.col();
                let cw = s.widths.get(c).copied().unwrap_or(0.) * z;
                if cw == 0. || in_merge(r, c) {
                    continue;
                }
                let look = looks.get(cell.look()).map_or(&plain, |x| &x.look);
                if look.visible() && c >= cols.start {
                    under.push(paint_box(look, p.grid, left(c), ty, cw, rh));
                }
                if cell.is_empty() {
                    continue;
                }
                let text = cell.text();
                let number = cell.number().is_some();
                // Text too long for its cell runs over the empty ones beside it.
                let mut span = cw;
                if !number && !look.wrap && matches!(look.align, 0 | 1) {
                    let need = about(&text, text_px(look)) * z + 10. * z;
                    let mut to = c + 1;
                    let mut taken = p.cells.row(r, to).filter(|x| !x.is_empty()).map(|x| x.col());
                    let next = taken.next().unwrap_or(usize::MAX);
                    while span < need && to < s.cols && to < next && !in_merge(r, to) {
                        span += s.widths[to] * z;
                        to += 1;
                    }
                }
                texts.push(cell_text(look, &text, number, z, left(c), ty, span, cw, rh, window));
            }
        }
        for m in &merged {
            let (mx, my) = (left(m.1), top(m.0));
            let (mw, mh) = (at.x(m.3 + 1) - at.x(m.1), at.y(p, m.2 + 1) - at.y(p, m.0));
            let cell = p.cells.get(m.0, m.1);
            let look = cell.and_then(|c| looks.get(c.look())).map_or(&plain, |x| &x.look);
            // Its far edges are the last cell's own.
            let far = p.cells.get(m.2, m.3).and_then(|c| looks.get(c.look())).map_or(0, |x| x.look.borders);
            let mut whole = look.clone();
            whole.borders |= far & (2 | 8);
            under.push(paint_box(&whole, p.grid, mx, my, mw, mh));
            if let Some(cell) = cell.filter(|c| !c.is_empty()) {
                texts.push(cell_text(look, &cell.text(), cell.number().is_some(), z, mx, my, mw, mw, mh, window));
            }
        }
        // Lines between the cells.
        let scale = crate::ui::scale();
        let lines: Option<(Vec<f32>, Vec<f32>)> = p.grid.then(|| (cols.clone().map(|c| left(c + 1) * scale).collect(), rows.clone().map(|r| top(r + 1) * scale).collect()));
        let grid = gpui::canvas(|_, _, _| {}, move |b, _, window, _| {
            let Some((xs, ys)) = lines else { return };
            for x in xs {
                window.paint_quad(gpui::fill(Bounds::new(b.origin + point(gpui::px(x - HAIR), Pixels::ZERO), size(gpui::px(HAIR), b.size.height)), theme::c(GRID)));
            }
            for y in ys {
                window.paint_quad(gpui::fill(Bounds::new(b.origin + point(Pixels::ZERO, gpui::px(y - HAIR)), size(b.size.width, gpui::px(HAIR))), theme::c(GRID)));
            }
        });
        // The selection: a frame around it, the cells of a range tinted.
        let mut over: Vec<AnyElement> = Vec::new();
        if let (Some((r0, c0)), Some(((ra, ca), (rb, cb)))) = (self.sel, self.range()) {
            let (ra, ca, rb, cb) = if self.sel_end.is_none() { p.merge(r0, c0).unwrap_or((ra, ca, rb, cb)) } else { (ra, ca, rb, cb) };
            let (rb, cb) = (rb.min(at.rows - 1), cb.min(s.cols - 1));
            if ra < rows.end && rb >= rows.start && ca < cols.end && cb >= cols.start {
                // Its sides that are off this part stay off it.
                let (sx, sy) = (left(ca).max(-20.), top(ra).max(-20.));
                let (ex, ey) = ((at.x(cb + 1) - x).min(w + 20.), (at.y(p, rb + 1) - y).min(h + 20.));
                over.push(boxed(sx, sy, ex - sx, ey - sy).when(self.sel_end.is_some(), |d| d.bg(theme::c(SELECT).opacity(0.1))).border_2().border_color(theme::c(SELECT)).into_any_element());
            }
            // Text that isn't all shown opens in place, down over the cells below.
            if self.sel_end.is_none()
                && rows.contains(&r0)
                && cols.contains(&c0)
                && let Some(cell) = p.cells.get(r0, c0).filter(|c| !c.is_empty())
            {
                let look = looks.get(cell.look()).map_or(&plain, |x| &x.look);
                let (text, size) = (cell.text(), text_px(look) * z);
                let (cw, ch) = (at.x(cb + 1) - at.x(ca), at.y(p, rb + 1) - at.y(p, ra));
                let lines: f32 = text.split('\n').map(|l| (about(l, size) / (cw - 6. * z).max(8.)).ceil().max(1.)).sum();
                if if look.wrap { lines * size * 1.2 > ch } else { lines > 1. } {
                    over.push(
                        gpui::deferred(
                            div()
                                .absolute()
                                .left(px(left(ca)))
                                .top(px(top(ra)))
                                .w(px(cw.max(160. * z)))
                                .min_h(px(ch))
                                .px(px(3. * z))
                                .py(px(2. * z))
                                .bg(theme::c(look.fill.unwrap_or(PAPER)))
                                .border_2()
                                .border_color(theme::c(SELECT))
                                .shadow_md()
                                .text_size(px(size))
                                .line_height(px(size * 1.25))
                                .text_color(theme::c(look.color.unwrap_or(INK)))
                                .when(look.bold, |d| d.font_weight(FontWeight::BOLD))
                                .when(look.italic, |d| d.italic())
                                .whitespace_normal()
                                .child(text.chars().take(4000).collect::<String>()),
                        )
                        .with_priority(1)
                        .into_any_element(),
                    );
                }
            }
        }
        boxed(x, y, w, h).overflow_hidden().bg(theme::c(PAPER)).child(grid.absolute().size_full()).children(under).children(texts).children(over).into_any_element()
    }

    /// The whole sheet: letters, numbers, and its parts (the frozen ones over the one that scrolls).
    pub(super) fn render_paper(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let pane = div().absolute().top_0().left_0().size_full().overflow_hidden().bg(theme::c(PAPER)).font_family(theme::UI_FONT);
        let Some(at) = self.place().filter(|p| p.pane.0 > 1.) else { return pane.into_any_element() };
        if let Some(p) = self.sheets.get_mut(self.current).and_then(Sheet::paper_mut) {
            p.at = at.at;
        }
        let Some((s, p)) = self.sheets.get(self.current).and_then(|s| Some((s, s.paper()?))) else { return pane.into_any_element() };
        let z = at.z;
        let (rows, cols) = (at.rows(p), at.cols());
        let (fr, fc) = (0..at.frozen.0, 0..at.frozen.1);
        let (l, t) = (at.left, at.top);
        let (bw, bh) = ((at.pane.0 - l - at.fw).max(0.), (at.pane.1 - t - at.fh).max(0.));
        let mut parts = vec![self.paper_part(s, p, &at, rows.clone(), cols.clone(), (l + at.fw, t + at.fh, bw, bh), window)];
        if !fr.is_empty() {
            parts.push(self.paper_part(s, p, &at, fr.clone(), cols.clone(), (l + at.fw, t, bw, at.fh), window));
        }
        if !fc.is_empty() {
            parts.push(self.paper_part(s, p, &at, rows.clone(), fc.clone(), (l, t + at.fh, at.fw, bh), window));
        }
        if !fr.is_empty() && !fc.is_empty() {
            parts.push(self.paper_part(s, p, &at, fr.clone(), fc.clone(), (l, t, at.fw, at.fh), window));
        }
        // Where the frozen parts end.
        let line = || div().absolute().bg(theme::c(0x9A9A9A));
        if at.fh > 0. {
            parts.push(line().left_0().right_0().top(px(t + at.fh)).h(gpui::px(1.)).into_any_element());
        }
        if at.fw > 0. {
            parts.push(line().top_0().bottom_0().left(px(l + at.fw)).w(gpui::px(1.)).into_any_element());
        }
        let range = self.range();
        let head = |x: f32, y: f32, w: f32, h: f32, on: bool, text: String| {
            edges(boxed(x, y, w, h), 2 | 8, HAIR)
                .border_color(theme::c(HEAD_LINE))
                .bg(theme::c(if on { HEAD_SEL } else { HEAD }))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .text_size(px(11. * z))
                .text_color(theme::c(if on { SELECT } else { HEAD_TEXT }))
                .when(on, |d| d.font_weight(FontWeight::BOLD))
                .child(text)
        };
        let letters = |cols: Range<usize>, x: f32, w: f32| {
            boxed(x, 0., w, t).overflow_hidden().bg(theme::c(HEAD)).children(cols.filter(|c| s.widths[*c] > 0.).map(|c| {
                let on = range.is_some_and(|((_, a), (_, b))| (a..=b).contains(&c));
                head(at.x(c) - x, 0., s.widths[c] * z, t, on, column_name(c))
                    // Drag its right edge to make the column wider or narrower.
                    .child(
                        div()
                            .id(("tbl-resize", c))
                            .debug_selector(move || format!("tbl-resize-{c}"))
                            .absolute()
                            .top_0()
                            .right_0()
                            .w(px(8.))
                            .h_full()
                            .cursor_col_resize()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |t, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let w = t.sheets.get(t.current).and_then(|s| s.widths.get(c).copied()).unwrap_or(64.);
                                    t.resizing = Some((c, ev.position.x, w));
                                }),
                            ),
                    )
            }))
        };
        let numbers = |rows: Range<usize>, y: f32, h: f32| {
            boxed(0., y, l, h).overflow_hidden().bg(theme::c(HEAD)).children(rows.filter(|r| p.height(*r) > 0.).map(|r| {
                let on = range.is_some_and(|((a, _), (b, _))| (a..=b).contains(&r));
                head(0., at.y(p, r) - y, l, p.height(r) * z, on, (r + 1).to_string())
            }))
        };
        pane.children(parts)
            .child(letters(cols, l + at.fw, bw))
            .child(letters(fc, l, at.fw))
            .child(numbers(rows, t + at.fh, bh))
            .child(numbers(fr, t, at.fh))
            .child(head(0., 0., l, t, false, String::new()))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_paper))
            .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
                if ev.dragging()
                    && v.dragging
                    && let Some((Some(r), Some(c))) = v.cell_at(ev.position)
                {
                    v.drag_over(r, c, cx);
                }
            }))
            .into_any_element()
    }
}

/// A cell's color and borders, over the lines between cells.
fn paint_box(look: &Look, grid: bool, x: f32, y: f32, w: f32, h: f32) -> AnyElement {
    let cell = boxed(x, y, w, h).bg(theme::c(look.fill.unwrap_or(PAPER)));
    let cell = if look.borders != 0 {
        // A border on the left or top lies on the line it shares with the cell before.
        edges(cell, look.borders, look.border_w.max(HAIR)).border_color(theme::c(look.border_color.unwrap_or(INK)))
    } else if grid && look.fill.is_none() {
        edges(cell, 2 | 8, HAIR).border_color(theme::c(GRID))
    } else {
        cell
    };
    cell.into_any_element()
}

/// A cell's text: where its style puts it, on one line or wrapped, `span` wide (`own` is its own
/// cell's width: a number too wide for it is shown as Excel does).
#[allow(clippy::too_many_arguments)]
fn cell_text(look: &Look, text: &str, number: bool, z: f32, x: f32, y: f32, span: f32, own: f32, h: f32, window: &Window) -> AnyElement {
    let size = text_px(look) * z;
    let align = match look.align {
        0 if number => 3,
        0 => 1,
        a => a,
    };
    let mut shown = if look.wrap { text.chars().take(4000).collect() } else { cut(text) };
    if number && !look.wrap && about(&shown, size) > own * 0.75 {
        let font = gpui::Font { weight: if look.bold { FontWeight::BOLD } else { FontWeight::NORMAL }, ..gpui::font(theme::UI_FONT) };
        let run = gpui::TextRun { len: shown.len(), font, color: gpui::black(), background_color: None, underline: None, strikethrough: None };
        let w = window.text_system().layout_line(&shown, gpui::px(size), &[run], None).width / gpui::px(1.);
        if w > own + 1. {
            shown = "#".repeat(((own - 4. * z) / (size * 0.62)).max(1.) as usize);
        }
    }
    let side = (3. + look.indent as f32 * 9.) * z;
    boxed(x, y, span, h)
        .flex()
        .flex_col()
        .overflow_hidden()
        .map(|d| match look.valign {
            2 => d.justify_start(),
            1 => d.justify_center(),
            _ => d.justify_end(),
        })
        .pl(px(if align == 3 { 3. * z } else { side }))
        .pr(px(if align == 3 { side } else { 3. * z }))
        .text_size(px(size))
        .line_height(px(size * 1.25))
        .text_color(theme::c(look.color.unwrap_or(INK)))
        .when(look.bold, |d| d.font_weight(FontWeight::BOLD))
        .when(look.italic, |d| d.italic())
        .when(look.underline, |d| d.underline())
        .when(look.strike, |d| d.line_through())
        .child(
            div()
                .w_full()
                .flex_none()
                .map(|d| if look.wrap { d.whitespace_normal() } else { d.whitespace_nowrap() })
                .map(|d| match align {
                    2 => d.text_center(),
                    3 => d.text_right(),
                    _ => d,
                })
                .child(shown),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_of_any_height_have_their_places() {
        let cells = crate::xlsx::read_text(r#"<worksheet><sheetData><row r="2" ht="30"><c r="A2"><v>1</v></c></row><row r="4" hidden="1"><c r="A4"><v>2</v></c></row></sheetData></worksheet>"#);
        let s = Sheet::spreadsheet(cells);
        let p = s.paper().unwrap();
        assert_eq!([0, 1, 2, 3, 4].map(|r| p.y(r).round()), [0., 20., 60., 80., 80.]);
        assert_eq!([5., 25., 59., 61., 85.].map(|y| p.row_at(y, 100)), [0, 1, 1, 2, 4], "the hidden row is never the one");
    }
}
