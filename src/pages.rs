//! Pages with everything on them placed (a Word document's, a presentation's slides), and the view
//! that shows them. Text is broken into lines here, with the Mac's own shaping, off the main
//! thread: only then is it known what goes on which page.

use crate::theme;
use gpui::{FontWeight, Pixels, SharedString, TextRun, TextSystem, WindowTextSystem};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

mod small;
mod view;
pub use view::PagesView;

/// How a run of text looks.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// The font the document asks for.
    pub font: SharedString,
    /// Points.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: u32,
    pub back: Option<u32>,
    /// Raised (1) or lowered (-1), and smaller.
    pub raise: i8,
}

impl Default for Look {
    fn default() -> Self {
        Look { font: "".into(), size: 11., bold: false, italic: false, underline: false, strike: false, color: 0, back: None, raise: 0 }
    }
}

/// The font a name shows in here: a document's own when this Mac has it, else one as close as can
/// be, made as wide as the one asked for so that lines break about where they did.
#[derive(Clone)]
pub struct Face {
    pub family: SharedString,
    scale: f32,
    /// A line's height, for a size of 1.
    line: f32,
}

/// (asked, shown in, its size for the same width, line height)
const STAND_INS: &[(&str, &str, f32, f32)] = &[
    // (Carlito comes with the app: `carlito`.)
    ("calibri", "Carlito", 1., 1.2207),
    ("calibri light", "Carlito", 1., 1.2207),
    ("carlito", "Carlito", 1., 1.2207),
    ("aptos", "Helvetica Neue", 0.97, 1.22),
    ("aptos display", "Helvetica Neue", 0.95, 1.22),
    ("aptos narrow", "Arial Narrow", 1.05, 1.22),
    ("segoe ui", "Helvetica Neue", 0.99, 1.33),
    ("candara", "Gill Sans", 1.1, 1.22),
    ("corbel", "Gill Sans", 1.08, 1.22),
    ("cambria", "Palatino", 0.97, 1.172),
    ("constantia", "Palatino", 1., 1.22),
    ("garamond", "Times New Roman", 0.95, 1.125),
    ("eb garamond", "Times New Roman", 0.95, 1.2),
    ("book antiqua", "Palatino", 1., 1.24),
    ("palatino linotype", "Palatino", 1., 1.35),
    ("century gothic", "Futura", 1.05, 1.226),
    ("century", "Georgia", 0.98, 1.2),
    ("consolas", "Menlo", 0.913, 1.17),
    ("cascadia code", "Menlo", 0.97, 1.17),
    ("cascadia mono", "Menlo", 0.97, 1.17),
    ("lucida console", "Menlo", 1., 1.),
    ("roboto", "Helvetica Neue", 0.98, 1.17),
    ("roboto mono", "Menlo", 1., 1.32),
    ("inter", "Helvetica Neue", 1.05, 1.21),
    ("open sans", "Helvetica Neue", 1.05, 1.36),
    ("lato", "Helvetica Neue", 0.97, 1.2),
    ("montserrat", "Avenir Next", 1.1, 1.22),
    ("poppins", "Avenir Next", 1.1, 1.5),
    ("source sans pro", "Helvetica Neue", 0.92, 1.26),
    ("liberation sans", "Arial", 1., 1.149),
    ("liberation serif", "Times New Roman", 1., 1.149),
    ("liberation mono", "Courier New", 1., 1.133),
    ("times", "Times New Roman", 1., 1.149),
    ("symbol", "Helvetica Neue", 1., 1.22),
    ("wingdings", "Helvetica Neue", 1., 1.15),
];

/// Line heights of fonts Macs have, as Word sets them.
const LINES: &[(&str, f32)] = &[("Arial", 1.149), ("Helvetica", 1.15), ("Helvetica Neue", 1.19), ("Times New Roman", 1.149), ("Georgia", 1.136), ("Verdana", 1.215), ("Tahoma", 1.207), ("Courier New", 1.133), ("Trebuchet MS", 1.16), ("Arial Narrow", 1.147), ("Comic Sans MS", 1.39), ("Impact", 1.22)];

pub struct Fonts {
    text: Arc<TextSystem>,
    faces: std::cell::RefCell<HashMap<SharedString, Face>>,
}

impl Fonts {
    pub fn new(text: Arc<TextSystem>) -> Fonts {
        Fonts { text, faces: Default::default() }
    }

    pub fn system(&self) -> Arc<TextSystem> {
        self.text.clone()
    }

    pub fn face(&self, name: &SharedString) -> Face {
        if let Some(f) = self.faces.borrow().get(name) {
            return f.clone();
        }
        let line = |family: &str| LINES.iter().find(|l| l.0 == family).map_or(1.2, |l| l.1);
        let face = if theme::has_font(name) {
            Face { family: name.clone(), scale: 1., line: line(name) }
        } else if let Some((_, family, scale, line)) = STAND_INS.iter().find(|s| s.0 == name.to_lowercase()) {
            Face { family: (*family).into(), scale: *scale, line: *line }
        } else {
            let n = name.to_lowercase();
            let family = if ["mono", "code", "courier"].iter().any(|w| n.contains(w)) {
                "Menlo"
            } else if n.contains("serif") && !n.contains("sans") || ["roman", "garamond", "baskerville", "merriweather", "playfair", "lora"].iter().any(|w| n.contains(w)) {
                "Times New Roman"
            } else {
                "Helvetica Neue"
            };
            Face { family: family.into(), scale: 0.97, line: 1.2 }
        };
        if face.family == "Carlito" && !theme::has_font("Carlito") {
            carlito(&self.text);
        }
        #[cfg(not(target_os = "macos"))]
        let face = there(face);
        self.faces.borrow_mut().insert(name.clone(), face.clone());
        face
    }

    /// How a run is drawn: its font, and its size there.
    fn drawn(&self, l: &Look) -> (gpui::Font, f32, f32) {
        let f = self.face(&l.font);
        let font = gpui::Font {
            weight: if l.bold { FontWeight::BOLD } else { FontWeight::NORMAL },
            style: if l.italic { gpui::FontStyle::Italic } else { gpui::FontStyle::Normal },
            ..gpui::font(f.family)
        };
        (font, l.size * f.scale * if l.raise != 0 { 0.65 } else { 1. }, l.size * f.line)
    }
}

/// Carlito (SIL Open Font License: assets/fonts/carlito), made as wide as Calibri letter by letter,
/// so that a document breaks its lines and pages where Word does. Read, and in memory, only once a
/// document asks for it.
fn carlito(text: &TextSystem) {
    static ONCE: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());
    let me = text as *const TextSystem as usize;
    let mut done = ONCE.lock().unwrap_or_else(|e| e.into_inner());
    if done.contains(&me) {
        return;
    }
    done.push(me);
    macro_rules! font {
        ($name:literal) => {
            include_bytes!(concat!("../assets/fonts/carlito/Carlito-", $name, ".ttf.z")).as_slice()
        };
    }
    let fonts = [font!("Regular"), font!("Bold"), font!("Italic"), font!("BoldItalic")];
    let fonts = fonts.iter().filter_map(|z| miniz_oxide::inflate::decompress_to_vec_zlib(z).ok()).map(std::borrow::Cow::Owned).collect();
    text.add_fonts(fonts).ok();
}

/// The Mac fonts above by what there is outside macOS: the first installed (the last comes with the
/// app), and how much smaller its letters are set to take the same room.
#[cfg(not(target_os = "macos"))]
fn there(face: Face) -> Face {
    if theme::has_font(&face.family) {
        return face;
    }
    let f = face.family.to_lowercase();
    let fonts: &[(&str, f32)] = if ["menlo", "courier", "mono"].iter().any(|w| f.contains(w)) {
        &[("Consolas", 1.05), ("Liberation Mono", 1.), ("DejaVu Sans Mono", 1.)]
    } else if ["times", "georgia", "palatino", "baskerville", "garamond", "didot", "charter", "cambria", "serif"].iter().any(|w| f.contains(w)) {
        &[("Times New Roman", 1.), ("Liberation Serif", 1.), ("Tinos", 1.), ("Nimbus Roman", 1.), ("Noto Serif", 0.9), ("DejaVu Serif", 0.86), ("DejaVu Sans", 0.8)]
    } else {
        &[("Arial", 1.), ("Liberation Sans", 1.), ("Arimo", 1.), ("Nimbus Sans", 1.), ("Noto Sans", 0.95), ("DejaVu Sans", 0.87)]
    };
    let (family, scale) = fonts.iter().find(|(n, _)| theme::has_font(n)).or(fonts.last()).unwrap();
    Face { family: (*family).into(), scale: face.scale * scale, line: face.line }
}

/// A place in a document's reading order: its line (a paragraph, or a table's row), and the piece.
pub type Order = (u64, u32);

/// A piece of text on one line, all of it one size.
#[derive(Clone)]
pub struct Text {
    pub x: f32,
    pub y: f32,
    /// Its box's height: the font's own, so the text stands where it should.
    pub h: f32,
    pub size: f32,
    pub text: SharedString,
    pub runs: Vec<TextRun>,
    /// None for what isn't the document's own text (list numbers, headers, dots of a contents page).
    pub order: Option<Order>,
    pub join: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Curve([f32; 6]),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Solid(u32, f32),
    /// Two or more colors, from the first place (0 to 1) to the last, along an angle (degrees,
    /// clockwise from "to the right").
    Gradient(Vec<(f32, u32, f32)>, f32),
}

#[derive(Clone, Debug, Default)]
pub struct Shape {
    pub cmds: Vec<Cmd>,
    pub fill: Option<Paint>,
    /// Color, width, how solid, dashes.
    pub stroke: Option<(u32, f32, f32, bool)>,
}

#[derive(Clone)]
pub enum Item {
    Text(Text),
    Fill { x: f32, y: f32, w: f32, h: f32, color: u32 },
    Shape { x: f32, y: f32, shape: Arc<Shape> },
    /// A picture; the parts of it cut off at the left, top, right and bottom (0 to 1).
    Image { x: f32, y: f32, w: f32, h: f32, path: PathBuf, crop: [f32; 4] },
}

impl Item {
    pub fn shift(&mut self, dx: f32, dy: f32) {
        let (x, y) = match self {
            Item::Text(t) => (&mut t.x, &mut t.y),
            Item::Fill { x, y, .. } | Item::Shape { x, y, .. } | Item::Image { x, y, .. } => (x, y),
        };
        *x += dx;
        *y += dy;
    }
}

/// A page, its sizes in points. Items are drawn in order.
#[derive(Default)]
pub struct Page {
    pub w: f32,
    pub h: f32,
    pub items: Vec<Item>,
}

/// A heading: how deep it is (from 1), its text, and where it stands (its page, points from its top).
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub level: u8,
    pub text: SharedString,
    pub page: usize,
    pub y: f32,
}

/// Pages ready to show, with the pictures they use (their files go when it does).
#[derive(Default)]
pub struct Pages {
    pub pages: Vec<Page>,
    pub _media: crate::office::Media,
    /// One at a time (slides), rather than read down.
    pub slides: bool,
    pub heads: Vec<Head>,
}

// ---------------------------------------------------------------- text into lines

/// Something in a line that isn't text.
#[derive(Clone, Debug)]
pub struct Object {
    pub w: f32,
    pub h: f32,
    pub path: PathBuf,
    pub crop: [f32; 4],
    /// Its outline: how wide, and its color.
    pub edge: Option<(f32, u32)>,
}

/// In a paragraph's text: a line break, a page break, a column break, an object.
pub const BREAK: char = '\n';
pub const PAGE: char = '\u{c}';
pub const COLUMN: char = '\u{b}';
pub const OBJECT: char = '\u{fffc}';

/// Text with its looks; objects stand at the `OBJECT` characters, in order.
#[derive(Clone, Default)]
pub struct Rich {
    pub text: String,
    /// Where each look ends.
    pub looks: Vec<(usize, Arc<Look>)>,
    pub objects: Vec<Object>,
    /// The first bytes that are a list's number or bullet.
    pub label: usize,
    /// Notes named in the text: where, and which.
    pub notes: Vec<(usize, String)>,
}

impl Rich {
    pub fn push(&mut self, text: &str, look: &Arc<Look>) {
        if text.is_empty() {
            return;
        }
        self.text.push_str(text);
        match self.looks.last_mut() {
            Some((end, l)) if l == look => *end = self.text.len(),
            _ => self.looks.push((self.text.len(), look.clone())),
        }
    }

    fn look(&self, at: usize) -> Option<&Arc<Look>> {
        self.looks.get(self.looks.partition_point(|(e, _)| *e <= at)).map(|l| &l.1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spacing {
    /// Times the font's own.
    Times(f32),
    Exactly(f32),
    AtLeast(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stop {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub at: f32,
    pub kind: Stop,
    /// Dots (or another character) up to it.
    pub fill: Option<char>,
}

/// How a paragraph's lines are laid.
#[derive(Clone, Debug)]
pub struct Lines {
    /// 0 left, 1 center, 2 right, 3 both.
    pub align: u8,
    pub left: f32,
    pub right: f32,
    /// The first line's own indent, from `left` (negative: it hangs out).
    pub first: f32,
    pub spacing: Spacing,
    pub tabs: Vec<Tab>,
    pub tab: f32,
    /// Lines never break by themselves.
    pub nowrap: bool,
    /// Room left on each side of a picture in the text (Google Docs does), whose size is then of
    /// whole pixels, and which stands on the line like a letter.
    pub around: f32,
}

impl Lines {
    /// The room around a picture, with its outline.
    fn around(&self, o: &Object) -> f32 {
        self.around + if self.around > 0. && o.edge.is_some() { 1.125 } else { 0. }
    }

    /// A picture's size on the line.
    fn object(&self, o: &Object) -> (f32, f32) {
        let whole = |v: f32| if self.around > 0. { ((v / 0.75).round() * 0.75).max(0.75) } else { v };
        (whole(o.w), whole(o.h))
    }
}

impl Default for Lines {
    fn default() -> Self {
        Lines { align: 0, left: 0., right: 0., first: 0., spacing: Spacing::Times(1.), tabs: Vec::new(), tab: 36., nowrap: false, around: 0. }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    /// The line is full.
    Full,
    Break,
    Page,
    Column,
    /// The paragraph is done.
    Last,
}

/// A line ready to place: its items from its top left corner.
pub struct Line {
    pub h: f32,
    pub w: f32,
    pub items: Vec<Item>,
    pub end: End,
    pub notes: Vec<String>,
    /// The part of the paragraph's text on it.
    pub bytes: Range<usize>,
}

struct Piece {
    range: Range<usize>,
    layout: Arc<gpui::LineLayout>,
    runs: Vec<TextRun>,
    size: f32,
    /// The line's height it asks for, how much of it is above the text's foot, and its raise.
    line: f32,
    up: f32,
    raise: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum What {
    Word,
    Tab,
    Object(usize),
    Break(End),
}

struct Token {
    range: Range<usize>,
    what: What,
    /// Without the spaces at its end, and with them.
    w: f32,
    full: f32,
}

/// Where the next piece of text goes in the reading order.
#[derive(Clone, Copy)]
pub struct Reading {
    pub line: u64,
    pub piece: u32,
    /// What stands before its first piece, when copied after others of its line.
    pub join: &'static str,
    /// Not the document's own text.
    pub aside: bool,
}

/// A paragraph being broken into lines, one at a time (each can have its own room).
pub struct Breaker<'a> {
    rich: &'a Rich,
    style: &'a Lines,
    pieces: Vec<Piece>,
    tokens: Vec<Token>,
    at: usize,
    first: bool,
    /// An empty line's height.
    empty: (f32, f32),
    done: bool,
    dots: Box<dyn Fn(char, f32, usize) -> Option<Text> + 'a>,
}

fn f(p: Pixels) -> f32 {
    p / gpui::px(1.)
}

fn color(c: u32) -> gpui::Hsla {
    theme::c(c)
}

impl<'a> Breaker<'a> {
    /// `mark`: the look of a line with nothing on it.
    pub fn new(fonts: &'a Fonts, rich: &'a Rich, style: &'a Lines, mark: &Look) -> Breaker<'a> {
        let shaper = WindowTextSystem::new(fonts.text.clone());
        let text = rich.text.as_str();
        let special = |c: char| matches!(c, '\t' | BREAK | PAGE | COLUMN | OBJECT);
        // Text of one size, shaped whole.
        let mut pieces: Vec<Piece> = Vec::new();
        let mut from = 0;
        while from < text.len() {
            let c = text[from..].chars().next().unwrap_or(' ');
            if special(c) {
                from += c.len_utf8();
                continue;
            }
            let Some(look) = rich.look(from) else { break };
            let (_, size, _) = fonts.drawn(look);
            let mut to = from;
            let mut runs: Vec<TextRun> = Vec::new();
            let mut line = 0f32;
            for l in &rich.looks[rich.looks.partition_point(|(e, _)| *e <= from)..] {
                let (font, s, lh) = fonts.drawn(&l.1);
                if (s - size).abs() > 0.01 || l.1.raise != look.raise || (from < rich.label) != (to < rich.label) {
                    break;
                }
                let stop = text[to..l.0].find(special).map_or(l.0, |i| to + i);
                let stop = if to < rich.label { stop.min(rich.label) } else { stop };
                line = line.max(lh);
                let under = l.1.underline.then_some(gpui::UnderlineStyle { thickness: gpui::px((s * 0.06).max(0.6)), color: None, wavy: false });
                let strike = l.1.strike.then_some(gpui::StrikethroughStyle { thickness: gpui::px((s * 0.06).max(0.6)), color: None });
                runs.push(TextRun { len: stop - to, font, color: color(l.1.color), background_color: l.1.back.map(color), underline: under, strikethrough: strike });
                to = stop;
                if stop < l.0 || (to == rich.label && to > from) {
                    break;
                }
            }
            if to == from {
                break;
            }
            let layout = shaper.layout_line(&text[from..to], gpui::px(size), &runs, None);
            let (a, d) = (f(layout.ascent), f(layout.descent));
            let up = if a + d > 0. { line * a / (a + d) } else { line * 0.8 };
            let raise = match look.raise {
                1 => look.size * 0.33,
                -1 => look.size * -0.14,
                _ => 0.,
            };
            pieces.push(Piece { range: from..to, layout, runs, size, line, up, raise });
            from = to;
        }
        let mut b = Breaker { rich, style, pieces, tokens: Vec::new(), at: 0, first: true, empty: (0., 0.), done: false, dots: Box::new(|_, _, _| None) };
        let (_, _, line) = fonts.drawn(mark);
        b.empty = (line, line * 0.8);
        // Words, with the spaces after them.
        let mut objects = 0;
        let mut i = 0;
        while i < text.len() {
            let c = text[i..].chars().next().unwrap_or(' ');
            let what = match c {
                '\t' => What::Tab,
                BREAK => What::Break(End::Break),
                PAGE => What::Break(End::Page),
                COLUMN => What::Break(End::Column),
                OBJECT => {
                    objects += 1;
                    What::Object(objects - 1)
                }
                _ => What::Word,
            };
            if what != What::Word {
                let w = if let What::Object(o) = what { rich.objects.get(o).map_or(0., |o| style.object(o).0 + 2. * style.around(o)) } else { 0. };
                b.tokens.push(Token { range: i..i + c.len_utf8(), what, w, full: w });
                i += c.len_utf8();
                continue;
            }
            let (mut end, mut spaces) = (i, 0);
            let mut chars = text[i..].char_indices().peekable();
            while let Some((o, c)) = chars.next() {
                if special(c) {
                    break;
                }
                end = i + o + c.len_utf8();
                spaces = if c == ' ' { spaces + 1 } else { 0 };
                let next = chars.peek().map(|n| n.1);
                let cjk = |c: char| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF);
                let breaks = match next {
                    None => true,
                    Some(n) => (c == ' ' && n != ' ') || (matches!(c, '-' | '–' | '—') && n.is_alphabetic() && o > 0) || c == '\u{200b}' || (cjk(c) && !matches!(n, '。' | '、' | '，' | ')' | '）' | '」')) || (cjk(n) && c != '（' && c != '「'),
                };
                if breaks || end == rich.label {
                    break;
                }
            }
            let (w, full) = (b.width(i..end - spaces), b.width(i..end));
            b.tokens.push(Token { range: i..end, what: What::Word, w, full });
            i = end;
        }
        b.dots = Box::new(move |c, w, at| {
            let look = rich.look(at)?;
            let (font, size, _) = fonts.drawn(&Look { underline: false, strike: false, back: None, raise: 0, ..(**look).clone() });
            let one = f(shaper.layout_line(&c.to_string().repeat(20), gpui::px(size), &[TextRun { len: 20 * c.len_utf8(), font: font.clone(), color: color(0), background_color: None, underline: None, strikethrough: None }], None).width) / 20.;
            let n = if one > 0. { (w / one) as usize } else { 0 };
            (n > 1 && n < 2000).then(|| {
                let text: SharedString = c.to_string().repeat(n).into();
                Text { x: w - n as f32 * one, y: 0., h: 0., size, runs: vec![TextRun { len: text.len(), font, color: color(look.color), background_color: None, underline: None, strikethrough: None }], text, order: None, join: "" }
            })
        });
        b
    }

    fn piece(&self, at: usize) -> usize {
        self.pieces.partition_point(|p| p.range.end <= at)
    }

    /// How wide a part of the text is.
    fn width(&self, r: Range<usize>) -> f32 {
        let mut w = 0.;
        for p in &self.pieces[self.piece(r.start)..] {
            if p.range.start >= r.end {
                break;
            }
            let (a, b) = (r.start.max(p.range.start) - p.range.start, r.end.min(p.range.end) - p.range.start);
            w += f(p.layout.x_for_index(b) - p.layout.x_for_index(a));
        }
        w
    }

    /// Where the tab at `x` goes.
    fn stop(&self, x: f32, room: f32) -> Tab {
        let hang = (self.first && self.style.first < 0. && x < self.style.left - 0.1).then_some(self.style.left);
        let set = self.style.tabs.iter().find(|t| t.at > x + 0.1);
        match (set, hang) {
            (Some(t), None) if t.kind != Stop::Left || t.at <= room => Tab { at: t.at.min(room.max(x)), ..t.clone() },
            (Some(t), Some(h)) if t.at <= h => t.clone(),
            (_, Some(h)) => Tab { at: h, kind: Stop::Left, fill: None },
            _ => {
                let step = self.style.tab.max(4.);
                Tab { at: ((x + 0.5) / step).floor() * step + step, kind: Stop::Left, fill: None }
            }
        }
    }

    /// The next line, in `room` points from `x0` (both within the paragraph's own width). None
    /// when the paragraph is done.
    pub fn next(&mut self, x0: f32, room: f32, read: &mut Reading) -> Option<Line> {
        if self.done {
            return None;
        }
        let (left, right) = (self.style.left + if self.first { self.style.first } else { 0. }, self.style.right);
        let start = x0 + left;
        let edge = (x0 + room - right).max(start + 8.);
        // As many tokens as fit. `x`: where the text ends; a right or centered tab's text grows back
        // into the room before it.
        let (from, mut to) = (self.at, self.at);
        let mut spots: Vec<(f32, usize, Option<Tab>)> = Vec::new();
        let (mut x, mut seen) = (start, start);
        let mut held: Option<(Tab, f32, f32)> = None;
        let mut end = End::Last;
        while to < self.tokens.len() {
            let t = &self.tokens[to];
            match t.what {
                What::Break(e) => {
                    to += 1;
                    end = e;
                    break;
                }
                What::Tab => {
                    // After a centered (or right) tab with nothing at it, on from there.
                    if let Some((s, _, 0.)) = &held {
                        x = x.max(s.at);
                    }
                    let s = self.stop(x - x0, room - right);
                    let s = Tab { at: s.at + x0, ..s };
                    if s.at > edge + 0.5 && to > from && !self.style.nowrap {
                        end = End::Full;
                        break;
                    }
                    held = (s.kind != Stop::Left).then(|| (s.clone(), x, 0.));
                    if s.kind == Stop::Left {
                        x = s.at.max(x);
                    }
                    spots.push((x, to, Some(s)));
                    seen = x;
                    to += 1;
                    continue;
                }
                _ => {}
            }
            let (w, full) = (t.w, t.full);
            // Where it would end.
            let (nx, nfull) = match &mut held {
                Some((s, before, so_far)) => {
                    let place = |w: f32| if s.kind == Stop::Right { (s.at - w).max(*before) } else { (s.at - w / 2.).max(*before) };
                    let r = (place(*so_far + w) + *so_far + w, place(*so_far + full) + *so_far + full);
                    *so_far += full;
                    r
                }
                None => (x + w, x + full),
            };
            if nx > edge + 0.05 && to > from && !self.style.nowrap {
                end = End::Full;
                break;
            }
            if nx > edge + 0.05 && t.what == What::Word && !self.style.nowrap {
                // One word wider than the line: as much of it as fits.
                let range = t.range.clone();
                let mut cut = 0;
                for (i, c) in self.rich.text[range.clone()].char_indices() {
                    let e = i + c.len_utf8();
                    if cut > 0 && x + self.width(range.start..range.start + e) > edge {
                        break;
                    }
                    cut = e;
                }
                if cut < range.len() {
                    let at = range.start + cut;
                    let (a, b) = (self.width(range.start..at), self.width(at..range.end));
                    self.tokens[to] = Token { range: range.start..at, what: What::Word, w: a, full: a };
                    self.tokens.insert(to + 1, Token { range: at..range.end, what: What::Word, w: b, full: b });
                    seen = x + a;
                    to += 1;
                    end = End::Full;
                    break;
                }
            }
            seen = nx;
            x = nfull;
            to += 1;
        }
        // A line break at the very end leaves an empty line after it.
        self.done = to >= self.tokens.len() && end != End::Break;
        let line = self.place(from..to, spots, start, edge, seen, end, read);
        self.at = to;
        self.first = false;
        Some(line)
    }

    #[allow(clippy::too_many_arguments)]
    fn place(&self, tokens: Range<usize>, spots: Vec<(f32, usize, Option<Tab>)>, start: f32, edge: f32, seen: f32, end: End, read: &mut Reading) -> Line {
        let set = &self.tokens[tokens.clone()];
        // The line's height: what its text asks for.
        let (mut h, mut up) = (0f32, 0f32);
        let mut objects_h = 0f32;
        let mut pieces: Vec<usize> = Vec::new();
        for t in set {
            match t.what {
                What::Word => {
                    let mut p = self.piece(t.range.start);
                    while p < self.pieces.len() && self.pieces[p].range.start < t.range.end {
                        if pieces.last() != Some(&p) {
                            pieces.push(p);
                        }
                        p += 1;
                    }
                }
                What::Object(o) => objects_h = objects_h.max(self.rich.objects.get(o).map_or(0., |o| self.style.object(o).1 + self.style.around(o))),
                _ => {}
            }
        }
        let mut down = 0f32;
        for p in &pieces {
            let p = &self.pieces[*p];
            up = up.max(p.up);
            down = down.max(p.line - p.up);
        }
        if pieces.is_empty() && (objects_h == 0. || self.style.around > 0.) {
            (up, down) = (self.empty.1, self.empty.0 - self.empty.1);
        }
        h = h.max(up + down);
        let natural = h;
        let (h, base) = match self.style.spacing {
            Spacing::Times(k) => {
                let h = natural * k;
                // Tighter lines close up above the text; looser ones open below it.
                (h, if k < 1. { up - (natural - h) } else { up })
            }
            Spacing::Exactly(e) => (e, up + (e - natural) * 0.8),
            Spacing::AtLeast(a) => (natural.max(a), up + (a - natural).max(0.)),
        };
        // A picture stands on the line, and makes it as tall as it needs.
        let (h, base) = if objects_h > base && !matches!(self.style.spacing, Spacing::Exactly(_)) { (h - base + objects_h, objects_h) } else { (h, base) };
        let shift = match self.style.align {
            1 => ((edge - seen) / 2.).max(0.),
            2 => (edge - seen).max(0.),
            _ => 0.,
        };
        // Spread over the line: every space after its last tab takes its share.
        let last_tab = spots.last().map(|s| s.1 + 1).unwrap_or(tokens.start);
        let words = set.iter().enumerate().filter(|(i, t)| tokens.start + i >= last_tab && t.what == What::Word).count();
        let gaps = words.saturating_sub(1);
        let slack = edge - seen;
        let spread = if self.style.align == 3 && end == End::Full && gaps > 0 && slack > 0. && slack < (edge - start) * 0.5 { slack / gaps as f32 } else { 0. };

        let mut items: Vec<Item> = Vec::new();
        let mut spot = 0;
        let mut x = start + shift;
        let mut i = 0;
        // A right tab's text ends at it: how wide it is, up to the next tab.
        let group = |from: usize| -> f32 {
            let mut w = 0.;
            let g: Vec<&Token> = set[from - tokens.start..].iter().take_while(|t| matches!(t.what, What::Word | What::Object(_))).collect();
            for (n, t) in g.iter().enumerate() {
                w += if n + 1 == g.len() { t.w } else { t.full };
            }
            w
        };
        while i < set.len() {
            let t = &set[i];
            match t.what {
                What::Break(_) => {}
                What::Tab => {
                    if let Some((left, _, Some(s))) = spots.get(spot) {
                        let to = match s.kind {
                            Stop::Left => *left,
                            Stop::Right => (s.at - group(tokens.start + i + 1)).max(x - shift),
                            Stop::Center => (s.at - group(tokens.start + i + 1) / 2.).max(x - shift),
                        } + shift;
                        if let Some(c) = s.fill
                            && let Some(mut dots) = (self.dots)(c, to - x - 4., t.range.start)
                        {
                            dots.x += x + 2.;
                            dots.h = dots.size * 1.2;
                            dots.y = base - dots.h * 0.8;
                            items.push(Item::Text(dots));
                        }
                        x = to;
                    }
                    spot += 1;
                }
                What::Object(o) => {
                    if let Some(o) = self.rich.objects.get(o) {
                        let (w, h) = self.style.object(o);
                        let room = self.style.around(o);
                        // (With room around it, that's over the line's foot too.)
                        let (x, y) = (x + room, base - h - (room - self.style.around));
                        items.push(Item::Image { x, y, w, h, path: o.path.clone(), crop: o.crop });
                        if let Some((e, color)) = o.edge {
                            let fill = |x, y, w, h| Item::Fill { x, y, w, h, color };
                            items.extend([fill(x - e, y - e, w + 2. * e, e), fill(x - e, y + h, w + 2. * e, e), fill(x - e, y, e, h), fill(x + w, y, e, h)]);
                        }
                    }
                    x += t.full;
                }
                What::Word => {
                    // Words that follow one another are one piece, unless they're spread.
                    let mut j = i;
                    while spread == 0. && j + 1 < set.len() && set[j + 1].what == What::Word && (set[j + 1].range.start != self.rich.label || self.rich.label == 0) {
                        j += 1;
                    }
                    let range = t.range.start..set[j].range.end;
                    let mut p = self.piece(range.start);
                    let mut px = x;
                    while p < self.pieces.len() && self.pieces[p].range.start < range.end {
                        let piece = &self.pieces[p];
                        let (a, b) = (range.start.max(piece.range.start), range.end.min(piece.range.end));
                        let (ax, bx) = (f(piece.layout.x_for_index(a - piece.range.start)), f(piece.layout.x_for_index(b - piece.range.start)));
                        let (asc, desc) = (f(piece.layout.ascent), f(piece.layout.descent));
                        let label = a < self.rich.label;
                        let order = (!label && !read.aside).then(|| {
                            read.piece += 1;
                            (read.line, read.piece - 1)
                        });
                        items.push(Item::Text(Text {
                            x: px,
                            y: base - asc - piece.raise,
                            h: asc + desc,
                            size: piece.size,
                            text: self.rich.text[a..b].to_string().into(),
                            runs: part_of(&piece.runs, a - piece.range.start, b - piece.range.start),
                            join: if order.is_some() { std::mem::take(&mut read.join) } else { "" },
                            order,
                        }));
                        px += bx - ax;
                        p += 1;
                    }
                    x = px + if tokens.start + i >= last_tab { spread } else { 0. };
                    i = j;
                }
            }
            i += 1;
        }
        let bytes = set.first().map_or(0, |t| t.range.start)..set.last().map_or(0, |t| t.range.end);
        let notes = self.rich.notes.iter().filter(|(at, _)| bytes.contains(at)).map(|n| n.1.clone()).collect();
        Line { h: h.max(0.), w: seen - start, items, end, notes, bytes }
    }

    /// Every line, all of them as wide as each other.
    pub fn rest(&mut self, width: f32, read: &mut Reading) -> Vec<Line> {
        std::iter::from_fn(|| self.next(0., width, read)).collect()
    }
}

/// The runs of a part of the text (bytes `a` to `b`).
fn part_of(runs: &[TextRun], a: usize, b: usize) -> Vec<TextRun> {
    let mut at = 0;
    let mut out = Vec::new();
    for r in runs {
        let (from, to) = (at.max(a), (at + r.len).min(b));
        if from < to {
            out.push(TextRun { len: to - from, ..r.clone() });
        }
        at += r.len;
    }
    out
}

/// The system's text, as the app gets it, for tests.
#[cfg(all(test, target_os = "macos"))]
pub fn platform_text() -> Arc<dyn gpui::PlatformTextSystem> {
    Arc::new(gpui_apple::AppleTextSystem::new())
}
#[cfg(all(test, windows))]
pub fn platform_text() -> Arc<dyn gpui::PlatformTextSystem> {
    // One for the whole run, and for good: only a platform with windows has real text.
    static TEXT: std::sync::OnceLock<Arc<dyn gpui::PlatformTextSystem>> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        let platform = std::mem::ManuallyDrop::new(gpui_platform::current_platform(false));
        let text = platform.text_system();
        text.add_fonts(crate::theme::own_fonts()).expect("the app's fonts");
        text
    })
    .clone()
}
#[cfg(all(test, target_os = "linux"))]
pub fn platform_text() -> Arc<dyn gpui::PlatformTextSystem> {
    let text = gpui_wgpu::CosmicTextSystem::new("DejaVu Sans");
    gpui::PlatformTextSystem::add_fonts(&text, crate::theme::own_fonts()).expect("the app's fonts");
    Arc::new(text)
}

/// Text shaped as in the app, for tests.
#[cfg(test)]
pub fn test_text() -> Arc<TextSystem> {
    Arc::new(TextSystem::new(platform_text()))
}
