//! The text of a PDF outside macOS: the letters each page draws, with where they are, put into
//! lines. Pages are read when first needed and only a few are kept.

use crate::pdf_text::{Picked, Spot};
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt, interpret_page};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{BezPath, Point, Rect, Vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

/// Pages whose letters are kept.
const KEEP: usize = 6;

/// A letter (or a ligature's letters): where it starts and ends on its line's baseline, and how
/// tall it is, in the page's points.
struct Letter {
    text: String,
    from: Point,
    to: Point,
    size: f64,
}

/// Letters that follow each other on one baseline.
struct Line {
    letters: std::ops::Range<usize>,
    /// The way it reads (across, mostly), and the way up from it.
    along: Vec2,
    base: Point,
    size: f64,
}

impl Line {
    /// How far along the line, and how far below its baseline, `p` is.
    fn at(&self, p: Point) -> (f64, f64) {
        let d = p - self.base;
        (d.dot(self.along), self.along.cross(d))
    }
}

struct Page {
    size: (f64, f64),
    letters: Vec<Letter>,
    lines: Vec<Line>,
}

/// An open PDF (kept while it's shown, after the first press on it).
pub struct PdfText {
    pdf: Pdf,
    pages: RefCell<Vec<(usize, Rc<Page>)>>,
}

/// Notes each letter drawn; draws nothing.
#[derive(Default)]
struct Reader(Vec<Letter>);

impl<'a> Device<'a> for Reader {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for g in run.glyphs() {
            let text = match g.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => continue,
            };
            let width = match &**g {
                Glyph::Outline(o) => o.advance_width(),
                Glyph::Type3(t) => t.advance_width(),
            };
            // Letters are drawn in thousandths of the font's size.
            let place = props.transform * g.transform();
            let (from, to) = (place * Point::ZERO, place * Point::new(width.unwrap_or(500.).max(0.) as f64, 0.));
            let size = (place * Point::new(0., 1000.) - from).hypot();
            if size.is_finite() && size > 0. && from.is_finite() && to.is_finite() {
                self.0.push(Letter { text, from, to, size });
            }
        }
    }
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// Puts letters into lines, in the order the page draws them, with the spaces that are only gaps.
fn lines(drawn: Vec<Letter>) -> (Vec<Letter>, Vec<Line>) {
    let (mut letters, mut lines): (Vec<Letter>, Vec<Line>) = (Vec::with_capacity(drawn.len()), Vec::new());
    for l in drawn {
        let step = l.to - l.from;
        let last = lines.last_mut().zip(letters.last());
        // The way this letter reads; one with no width goes the way its line does.
        let along = if step.hypot() > 1e-6 { step / step.hypot() } else { last.as_ref().map_or(Vec2::new(1., 0.), |(n, _)| n.along) };
        let gap = last.and_then(|(n, before)| {
            let size = n.size.max(l.size);
            let (x, down) = n.at(l.from);
            let gap = x - n.at(before.to).0;
            (n.along.dot(along) > 0.98 && down.abs() < size * 0.45 && gap > -size * 0.6 && gap < size * 6.).then_some((gap, before.to, before.text.ends_with(char::is_whitespace)))
        });
        match gap {
            Some((gap, end, spaced)) => {
                let n = lines.last_mut().expect("a line to go on");
                if gap > l.size * 0.18 && !spaced && !l.text.starts_with(char::is_whitespace) {
                    letters.push(Letter { text: " ".into(), from: end, to: l.from, size: l.size });
                }
                n.size = n.size.max(l.size);
                letters.push(l);
                n.letters.end = letters.len();
            }
            None if l.text.trim().is_empty() => {}
            None => {
                lines.push(Line { letters: letters.len()..letters.len() + 1, along, base: l.from, size: l.size });
                letters.push(l);
            }
        }
    }
    (letters, lines)
}

impl Page {
    fn read(pdf: &Pdf, n: usize) -> Option<Page> {
        let page = pdf.pages().get(n)?;
        let (w, h) = page.render_dimensions();
        let cache = InterpreterCache::new();
        let place = page.initial_transform(true).to_kurbo();
        let mut state = Context::new(place, Rect::new(0., 0., w as f64, h as f64), &cache, page.xref(), InterpreterSettings::default());
        let mut reader = Reader::default();
        interpret_page(page, &mut state, &mut reader);
        let (letters, lines) = lines(reader.0);
        Some(Page { size: (w.max(1e-3) as f64, h.max(1e-3) as f64), letters, lines })
    }

    /// The line nearest `p`, and how far away it is.
    fn line_at(&self, p: Point) -> Option<(&Line, f64)> {
        let away = |l: &Line| {
            let (x, down) = l.at(p);
            let ends = (l.at(self.letters[l.letters.start].from).0, l.at(self.letters[l.letters.end - 1].to).0);
            let dx = (ends.0 - x).max(x - ends.1).max(0.);
            // A letter reaches most of its size above its baseline, and a little below.
            let above = -down;
            let dy = (above - l.size * 0.85).max(-l.size * 0.25 - above).max(0.);
            dx.hypot(dy)
        };
        self.lines.iter().map(|l| (l, away(l))).min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The first letter a selection starting at `p` takes, and the one past the last a selection
    /// ending there does.
    fn cut(&self, p: Point) -> Option<(usize, usize)> {
        let (l, _) = self.line_at(p)?;
        let x = l.at(p).0;
        let first = l.letters.clone().find(|i| l.at(self.letters[*i].to).0 > x).unwrap_or(l.letters.end);
        let end = l.letters.clone().rev().find(|i| l.at(self.letters[*i].from).0 < x).map_or(l.letters.start, |i| i + 1);
        Some((first, end))
    }

    /// The text of these letters, a line each, and their boxes as fractions of the page.
    fn take(&self, range: std::ops::Range<usize>) -> (String, Vec<[f32; 4]>) {
        let (mut text, mut boxes) = (String::new(), Vec::new());
        for l in &self.lines {
            let (from, to) = (l.letters.start.max(range.start), l.letters.end.min(range.end));
            if from >= to {
                continue;
            }
            if !text.is_empty() {
                text.push('\n');
            }
            self.letters[from..to].iter().for_each(|c| text.push_str(&c.text));
            let up = Vec2::new(l.along.y, -l.along.x) * l.size;
            let (a, b) = (self.letters[from].from, self.letters[to - 1].to);
            let r = [a - up * 0.22, a + up * 0.8, b - up * 0.22, b + up * 0.8].iter().fold(Rect::from_points(a, b), |r, p| r.union_pt(*p));
            let (w, h) = self.size;
            boxes.push([r.x0 / w, r.y0 / h, r.x1 / w, r.y1 / h].map(|v| v.clamp(0., 1.) as f32));
        }
        (text, boxes)
    }
}

impl PdfText {
    pub fn open(path: &Path) -> Option<PdfText> {
        Some(PdfText { pdf: crate::pdf_other::load(path).ok()?, pages: Default::default() })
    }

    fn page(&self, n: usize) -> Option<Rc<Page>> {
        let mut kept = self.pages.borrow_mut();
        let page = match kept.iter().position(|(i, _)| *i == n) {
            Some(at) => kept.remove(at).1,
            None => Rc::new(Page::read(&self.pdf, n)?),
        };
        if kept.len() >= KEEP {
            kept.remove(0);
        }
        kept.push((n, page.clone()));
        Some(page)
    }

    fn point(page: &Page, at: Spot) -> Point {
        Point::new(at.1 as f64 * page.size.0, at.2 as f64 * page.size.1)
    }

    /// From one place to another (either order, across pages).
    pub fn between(&self, a: Spot, b: Spot) -> Option<Picked> {
        let (a, b) = if (b.0, b.2) < (a.0, a.2) { (b, a) } else { (a, b) };
        let cut = |at: Spot| self.page(at.0).and_then(|p| p.cut(Self::point(&p, at)));
        let (from, to) = (cut(a), cut(b));
        let mut picked = Picked::default();
        for n in a.0..=b.0 {
            let Some(page) = self.page(n) else { continue };
            // A page without text gives nothing; the others are taken whole between the two ends.
            let all = (0, page.letters.len());
            let range = match (n == a.0, n == b.0) {
                (true, true) => {
                    let (Some(from), Some(to)) = (from, to) else { continue };
                    (from.0.min(to.0), from.1.max(to.1))
                }
                (true, false) => (from.map_or(all.1, |f| f.0), all.1),
                (false, true) => (0, to.map_or(0, |t| t.1)),
                _ => all,
            };
            picked.add(n, page.take(range.0..range.1.max(range.0)));
        }
        (!picked.text.trim().is_empty()).then_some(picked)
    }

    /// The word (double click) or the line (triple click) there.
    pub fn around(&self, at: Spot, line: bool) -> Option<Picked> {
        let page = self.page(at.0)?;
        let p = Self::point(&page, at);
        let (l, away) = page.line_at(p)?;
        if away > l.size * 0.5 {
            return None;
        }
        let range = if line {
            l.letters.clone()
        } else {
            let x = l.at(p).0;
            let hit = l.letters.clone().find(|i| l.at(page.letters[*i].to).0 > x).unwrap_or(l.letters.end - 1);
            let word = |i: usize| page.letters[i].text.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '\'' | '’'));
            if !word(hit) {
                hit..hit + 1
            } else {
                let from = (l.letters.start..hit).rev().take_while(|i| word(*i)).last().unwrap_or(hit);
                let to = (hit..l.letters.end).take_while(|i| word(*i)).last().unwrap_or(hit) + 1;
                from..to
            }
        };
        let mut picked = Picked::default();
        picked.add(at.0, page.take(range));
        (!picked.text.trim().is_empty()).then_some(picked)
    }

    /// ⌘A: the whole document (highlighted as each page's text area).
    pub fn everything(&self) -> Option<Picked> {
        let mut picked = Picked::default();
        for n in 0..self.pdf.pages().len() {
            // (Read and let go: a long document's letters aren't all kept.)
            let Some(page) = Page::read(&self.pdf, n) else { continue };
            let (text, boxes) = page.take(0..page.letters.len());
            let area = boxes.into_iter().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
            picked.add(n, (text, area.into_iter().collect()));
        }
        (!picked.text.is_empty()).then_some(picked)
    }
}

impl Picked {
    fn add(&mut self, page: usize, (text, boxes): (String, Vec<[f32; 4]>)) {
        if text.is_empty() {
            return;
        }
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(&text);
        let all: &mut HashMap<_, _> = &mut self.boxes;
        all.entry(page).or_default().extend(boxes);
    }
}
