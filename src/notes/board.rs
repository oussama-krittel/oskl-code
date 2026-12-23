//! A diagram in a note: boxes, circles and text joined by arrows that stay attached. Kept as one
//! line of JSON for each thing on it.

use gpui::{Hsla, hsla};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    Box,
    Pill,
    Circle,
    Diamond,
    Store,
    Note,
    Text,
}

impl Form {
    pub const ALL: [(Form, &str, &str); 7] = [
        (Form::Box, "shape-box", "Box"),
        (Form::Pill, "shape-pill", "Rounded box"),
        (Form::Circle, "shape-circle", "Circle"),
        (Form::Diamond, "shape-diamond", "Decision"),
        (Form::Store, "database", "Database"),
        (Form::Note, "shape-note", "Sticky note"),
        (Form::Text, "shape-text", "Text"),
    ];

    pub fn size(self) -> (f32, f32) {
        match self {
            Form::Box | Form::Pill => (144., 64.),
            Form::Circle => (104., 104.),
            Form::Diamond => (152., 96.),
            Form::Store => (112., 88.),
            Form::Note => (136., 112.),
            Form::Text => (120., 32.),
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Shape {
    pub id: u32,
    pub form: Form,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub color: u8,
    #[serde(default)]
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum End {
    On(u32),
    At(f32, f32),
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Arrow {
    pub id: u32,
    pub from: End,
    pub to: End,
    #[serde(default)]
    pub color: u8,
    #[serde(default)]
    pub text: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Board {
    pub h: f32,
    pub shapes: Vec<Shape>,
    pub arrows: Vec<Arrow>,
}

pub const GRID: f32 = 8.;
pub const MIN_H: f32 = 160.;
pub const COLORS: usize = 8;

impl Default for Board {
    fn default() -> Board {
        Board { h: 320., shapes: Vec::new(), arrows: Vec::new() }
    }
}

#[derive(Serialize, Deserialize)]
struct Size {
    height: f32,
}

fn snap(v: f32) -> f32 {
    (v / GRID).round() * GRID
}

/// How far `p` is from the line from `a` to `b`.
fn off_line(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(0.01)).clamp(0., 1.);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

impl Shape {
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }

    pub fn holds(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x <= self.x + self.w && y <= self.y + self.h
    }

    /// Where a line from its middle towards `to` leaves it, a little outside.
    fn edge(&self, to: (f32, f32)) -> (f32, f32) {
        let c = self.center();
        let (dx, dy) = (to.0 - c.0, to.1 - c.1);
        let far = dx.hypot(dy);
        if far < 0.01 {
            return c;
        }
        let (hw, hh) = (self.w / 2., self.h / 2.);
        let t = match self.form {
            Form::Circle => 1. / ((dx / hw).powi(2) + (dy / hh).powi(2)).sqrt(),
            Form::Diamond => 1. / (dx.abs() / hw + dy.abs() / hh),
            _ => (hw / dx.abs().max(0.001)).min(hh / dy.abs().max(0.001)),
        } + 5. / far;
        (c.0 + dx * t, c.1 + dy * t)
    }
}

impl Board {
    pub fn from_text(s: &str) -> Board {
        let mut b = Board::default();
        for l in s.lines() {
            if let Ok(s) = serde_json::from_str::<Shape>(l) {
                b.shapes.push(s);
            } else if let Ok(a) = serde_json::from_str::<Arrow>(l) {
                b.arrows.push(a);
            } else if let Ok(s) = serde_json::from_str::<Size>(l) {
                b.h = s.height.clamp(MIN_H, 4000.);
            }
        }
        b.tidy();
        b
    }

    pub fn to_text(&self) -> String {
        let mut out = vec![serde_json::to_string(&Size { height: self.h }).unwrap_or_default()];
        out.extend(self.shapes.iter().filter_map(|s| serde_json::to_string(s).ok()));
        out.extend(self.arrows.iter().filter_map(|s| serde_json::to_string(s).ok()));
        out.join("\n")
    }

    pub fn shape(&self, id: u32) -> Option<&Shape> {
        self.shapes.iter().find(|s| s.id == id)
    }

    pub fn shape_mut(&mut self, id: u32) -> Option<&mut Shape> {
        self.shapes.iter_mut().find(|s| s.id == id)
    }

    fn next_id(&self) -> u32 {
        1 + self.shapes.iter().map(|s| s.id).chain(self.arrows.iter().map(|a| a.id)).max().unwrap_or(0)
    }

    /// Arrows whose shape is gone go too.
    fn tidy(&mut self) {
        let ids: Vec<u32> = self.shapes.iter().map(|s| s.id).collect();
        let there = |e: &End| match e {
            End::On(id) => ids.contains(id),
            End::At(..) => true,
        };
        self.arrows.retain(|a| there(&a.from) && there(&a.to) && a.from != a.to);
    }

    /// A new one with its middle at (x, y).
    pub fn add(&mut self, form: Form, x: f32, y: f32, color: u8) -> u32 {
        let id = self.next_id();
        let (w, h) = form.size();
        self.shapes.push(Shape { id, form, x: snap(x - w / 2.).max(0.), y: snap(y - h / 2.).max(0.), w, h, color, text: String::new() });
        self.fit();
        id
    }

    /// A free place for a new one of this size: beside the last, else the next row.
    pub fn free_spot(&self, form: Form, width: f32) -> (f32, f32) {
        let (w, h) = form.size();
        let mut y = 24.;
        loop {
            let mut x = 24.;
            while x + w <= width.max(w + 24.) {
                if !self.shapes.iter().any(|s| s.x < x + w + 24. && x < s.x + s.w + 24. && s.y < y + h + 24. && y < s.y + s.h + 24.) {
                    return (x + w / 2., y + h / 2.);
                }
                x += GRID * 2.;
            }
            y += GRID * 2.;
        }
    }

    pub fn join(&mut self, from: End, to: End, color: u8) -> Option<u32> {
        if from == to || self.arrows.iter().any(|a| a.from == from && a.to == to) {
            return None;
        }
        let id = self.next_id();
        self.arrows.push(Arrow { id, from, to, color, text: String::new() });
        Some(id)
    }

    pub fn remove(&mut self, ids: &[u32]) {
        self.shapes.retain(|s| !ids.contains(&s.id));
        self.arrows.retain(|a| !ids.contains(&a.id));
        self.tidy();
    }

    /// Moves them together, on the grid, never past the left or the top.
    pub fn move_by(&mut self, start: &[(u32, f32, f32)], dx: f32, dy: f32) {
        let dx = dx.max(-start.iter().map(|s| s.1).fold(f32::MAX, f32::min));
        let dy = dy.max(-start.iter().map(|s| s.2).fold(f32::MAX, f32::min));
        for (id, x, y) in start {
            if let Some(s) = self.shape_mut(*id) {
                (s.x, s.y) = (snap(x + dx), snap(y + dy));
            }
        }
        self.fit();
    }

    pub fn resize(&mut self, id: u32, w: f32, h: f32) {
        if let Some(s) = self.shape_mut(id) {
            (s.w, s.h) = (snap(w).max(40.), snap(h).max(24.));
        }
        self.fit();
    }

    /// Taller when something is near its bottom.
    pub fn fit(&mut self) {
        self.h = self.h.max(self.extent().1 + 24.).clamp(MIN_H, 4000.);
    }

    /// The right and the bottom of what's on it.
    pub fn extent(&self) -> (f32, f32) {
        let ends = self.arrows.iter().flat_map(|a| [a.from, a.to]).filter_map(|e| if let End::At(x, y) = e { Some((x, y)) } else { None });
        self.shapes.iter().map(|s| (s.x + s.w, s.y + s.h)).chain(ends).fold((0., 0.), |m: (f32, f32), p| (m.0.max(p.0), m.1.max(p.1)))
    }

    /// The two ends of an arrow, on the edges of what it joins.
    pub fn line(&self, a: &Arrow) -> ((f32, f32), (f32, f32)) {
        let mid = |e: End| match e {
            End::On(id) => self.shape(id).map_or((0., 0.), Shape::center),
            End::At(x, y) => (x, y),
        };
        let (m, n) = (mid(a.from), mid(a.to));
        let edge = |e: End, to| match e {
            End::On(id) => self.shape(id).map_or(to, |s| s.edge(to)),
            End::At(x, y) => (x, y),
        };
        (edge(a.from, n), edge(a.to, m))
    }

    /// What's under a point: the topmost shape, else an arrow close to it.
    pub fn hit(&self, x: f32, y: f32) -> Option<u32> {
        let shape = self.shapes.iter().rev().find(|s| s.holds(x, y)).map(|s| s.id);
        shape.or_else(|| {
            self.arrows.iter().find(|a| {
                let (p, q) = self.line(a);
                off_line((x, y), p, q) < 6.
            }).map(|a| a.id)
        })
    }

    /// The shapes wholly inside a box drawn from `p` to `q`: one it only touches isn't meant.
    pub fn inside(&self, p: (f32, f32), q: (f32, f32)) -> Vec<u32> {
        let (l, r, t, b) = (p.0.min(q.0), p.0.max(q.0), p.1.min(q.1), p.1.max(q.1));
        self.shapes.iter().filter(|s| s.x >= l && s.x + s.w <= r && s.y >= t && s.y + s.h <= b).map(|s| s.id).collect()
    }

    /// Those shapes and the arrows between them, on their own.
    pub fn part(&self, ids: &[u32]) -> Board {
        let mut b = Board { h: MIN_H, shapes: self.shapes.iter().filter(|s| ids.contains(&s.id)).cloned().collect(), arrows: self.arrows.clone() };
        b.tidy();
        b
    }

    /// Puts copies of another board's things on this one; their new ids.
    pub fn paste(&mut self, other: &Board, dx: f32, dy: f32) -> Vec<u32> {
        let base = self.next_id();
        let mut ids = Vec::new();
        for s in &other.shapes {
            let mut s = s.clone();
            s.id += base;
            (s.x, s.y) = ((s.x + dx).max(0.), (s.y + dy).max(0.));
            ids.push(s.id);
            self.shapes.push(s);
        }
        let end = |e: End| match e {
            End::On(id) => End::On(id + base),
            End::At(x, y) => End::At(x + dx, y + dy),
        };
        for a in &other.arrows {
            ids.push(a.id + base);
            self.arrows.push(Arrow { id: a.id + base, from: end(a.from), to: end(a.to), ..a.clone() });
        }
        self.fit();
        ids
    }

    // ------------------------------------------------------------ as a picture

    /// The board as SVG, in these colors.
    pub fn svg(&self, dark: bool, font: &str) -> (String, f32, f32) {
        let left = self.shapes.iter().map(|s| s.x).fold(f32::MAX, f32::min).min(self.extent().0) - 24.;
        let top = self.shapes.iter().map(|s| s.y).fold(f32::MAX, f32::min).min(self.extent().1) - 24.;
        let (w, h) = (self.extent().0 + 24. - left, self.extent().1 + 24. - top);
        let bg = if dark { "#17191e" } else { "#ffffff" };
        let ink = if dark { "#e6e8ec" } else { "#1d2026" };
        let hex = |c: Hsla| {
            let c = c.to_rgb();
            format!("#{:02x}{:02x}{:02x}", (c.r * 255.) as u8, (c.g * 255.) as u8, (c.b * 255.) as u8)
        };
        let mut out = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"{left} {top} {w} {h}\"><rect x=\"{left}\" y=\"{top}\" width=\"{w}\" height=\"{h}\" fill=\"{bg}\"/>");
        let write = |out: &mut String, text: &str, cx: f32, cy: f32, width: f32, back: bool| {
            let lines = wrap(text, width);
            for (i, l) in lines.iter().enumerate() {
                let y = cy + (i as f32 - (lines.len() as f32 - 1.) / 2.) * 18. + 4.5;
                if back {
                    let half = l.chars().count() as f32 * 3.6 + 4.;
                    out.push_str(&format!("<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"18\" fill=\"{bg}\"/>", cx - half, y - 13.5, half * 2.));
                }
                out.push_str(&format!("<text x=\"{cx}\" y=\"{y}\" font-family=\"{font}\" font-size=\"13\" fill=\"{ink}\" text-anchor=\"middle\">{}</text>", l.replace('&', "&amp;").replace('<', "&lt;")));
            }
        };
        for a in &self.arrows {
            let (p, q) = self.line(a);
            let c = hex(color(a.color, dark));
            let [l, r] = head(p, q);
            out.push_str(&format!("<path d=\"M{} {}L{} {}M{} {}L{} {}L{} {}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"1.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>", p.0, p.1, q.0, q.1, l.0, l.1, q.0, q.1, r.0, r.1));
            if !a.text.is_empty() {
                write(&mut out, &a.text, (p.0 + q.0) / 2., (p.1 + q.1) / 2., 160., true);
            }
        }
        for s in &self.shapes {
            let c = hex(color(s.color, dark));
            let (x, y, w, h) = (s.x, s.y, s.w, s.h);
            let look = format!("fill=\"{c}\" fill-opacity=\"{}\" stroke=\"{c}\" stroke-width=\"1.5\"", if s.form == Form::Note { 0.32 } else { 0.14 });
            match s.form {
                Form::Text => {}
                Form::Box | Form::Pill | Form::Note => {
                    let r = radius(s.form, h);
                    out.push_str(&format!("<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"{r}\" {look}/>"));
                }
                Form::Circle => out.push_str(&format!("<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" {look}/>", x + w / 2., y + h / 2., w / 2., h / 2.)),
                Form::Diamond => out.push_str(&format!("<path d=\"M{} {y}L{} {}L{} {}L{x} {}Z\" {look}/>", x + w / 2., x + w, y + h / 2., x + w / 2., y + h, y + h / 2.)),
                Form::Store => {
                    let (r, d) = (w / 2., LID);
                    out.push_str(&format!("<path d=\"M{x} {t}A{r} {d} 0 0 1 {e} {t}V{b}A{r} {d} 0 0 1 {x} {b}Z\" {look}/><path d=\"M{x} {t}A{r} {d} 0 0 0 {e} {t}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"1.5\"/>", t = y + d, b = y + h - d, e = x + w));
                }
            }
            write(&mut out, &s.text, x + w / 2., y + h / 2. + if s.form == Form::Store { LID / 2. } else { 0. }, w - 16., false);
        }
        out.push_str("</svg>");
        (out, w, h)
    }
}

/// How round the corners are.
pub fn radius(f: Form, h: f32) -> f32 {
    match f {
        Form::Pill => (h / 2.).min(32.),
        Form::Note => 3.,
        _ => 8.,
    }
}

/// The depth of a database's lid.
pub const LID: f32 = 10.;

/// The two back corners of the arrowhead at the end of the line from `p` to `q`.
pub fn head(p: (f32, f32), q: (f32, f32)) -> [(f32, f32); 2] {
    let a = (q.1 - p.1).atan2(q.0 - p.0);
    [2.6, -2.6].map(|d| (q.0 + 10. * (a + d).cos(), q.1 + 10. * (a + d).sin()))
}

pub fn color(ix: u8, dark: bool) -> Hsla {
    const HUES: [(f32, f32); COLORS] = [(220., 0.08), (212., 0.85), (152., 0.6), (42., 0.9), (14., 0.85), (338., 0.7), (268., 0.7), (186., 0.7)];
    let (h, s) = HUES[ix as usize % COLORS];
    hsla(h / 360., s, if dark { 0.64 } else { 0.46 }, 1.)
}

/// Lines no wider than `width` at 13 points, about.
fn wrap(text: &str, width: f32) -> Vec<String> {
    let max = (width / 7.).max(4.) as usize;
    let mut out = Vec::new();
    for l in text.lines() {
        let mut line = String::new();
        for w in l.split(' ') {
            if !line.is_empty() && line.chars().count() + 1 + w.chars().count() > max {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(w);
        }
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_stay_attached_and_go_with_their_shapes() {
        let mut b = Board::default();
        let a = b.add(Form::Box, 100., 60., 1);
        let c = b.add(Form::Circle, 400., 60., 0);
        assert!(b.join(End::On(a), End::On(c), 0).is_some());
        assert!(b.join(End::On(a), End::On(c), 0).is_none(), "one is enough");
        let before = b.line(&b.arrows[0]);
        b.move_by(&[(c, 348., 8.)], 0., 200.);
        let after = b.line(&b.arrows[0]);
        assert!(after.1.1 > before.1.1 + 100., "it follows");
        assert!(b.h > 320. - 0.1);
        assert_eq!(Board::from_text(&b.to_text()), b);
        let ids = b.paste(&b.part(&[a, c]), 16., 16.);
        assert_eq!((ids.len(), b.shapes.len(), b.arrows.len()), (3, 4, 2));
        b.remove(&[a]);
        assert_eq!((b.shapes.len(), b.arrows.len()), (3, 1));
    }

    #[test]
    fn a_new_shape_finds_a_free_place() {
        let mut b = Board::default();
        for _ in 0..12 {
            let (x, y) = b.free_spot(Form::Box, 600.);
            b.add(Form::Box, x, y, 0);
        }
        for (i, s) in b.shapes.iter().enumerate() {
            assert!(!b.shapes[i + 1..].iter().any(|o| o.x < s.x + s.w && s.x < o.x + o.w && o.y < s.y + s.h && s.y < o.y + o.h));
        }
        assert!(b.h >= b.extent().1);
        assert_eq!(b.hit(b.shapes[3].center().0, b.shapes[3].center().1), Some(b.shapes[3].id));
    }
}
