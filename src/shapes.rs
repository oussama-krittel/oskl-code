//! Drawings in Office files (the same ones in Word and PowerPoint): their colors, fills, outlines
//! and forms, as paths.

use crate::office::Node;
use crate::pages::{Cmd, Paint, Shape};
use std::collections::HashMap;

/// English Metric Units, as sizes are written, to points.
pub fn emu(v: f32) -> f32 {
    v / 12_700.
}

/// A theme's named colors.
#[derive(Clone, Default)]
pub struct Colors {
    named: HashMap<String, u32>,
    /// What a slide master calls them: bg1 → lt1.
    map: HashMap<String, String>,
}

impl Colors {
    pub fn new(theme: Option<&Node>) -> Colors {
        let mut named = HashMap::new();
        for slot in theme.and_then(|t| t.find("clrScheme")).into_iter().flat_map(|s| &s.kids) {
            let color = slot.kids.first().and_then(|c| if &*c.name == "sysClr" { c.attr("lastClr") } else { c.val() });
            if let Some(v) = color.and_then(|v| u32::from_str_radix(v, 16).ok()) {
                named.insert(slot.name.to_string(), v);
            }
        }
        let map = [("bg1", "lt1"), ("tx1", "dk1"), ("bg2", "lt2"), ("tx2", "dk2")].map(|(a, b)| (a.to_string(), b.to_string())).into();
        Colors { named, map }
    }

    pub fn remap(&mut self, map: &Node) {
        for (k, v) in &map.attrs {
            self.map.insert(k.to_string(), v.to_string());
        }
    }

    pub fn named(&self, name: &str) -> Option<u32> {
        let name = self.map.get(name).map_or(name, |n| n.as_str());
        self.named.get(name).copied()
    }

    /// A color element inside `n` (a fill, a line): its RGB and how solid it is. `ph` is the color
    /// a style's own placeholder stands for.
    pub fn inside(&self, n: &Node, ph: Option<(u32, f32)>) -> Option<(u32, f32)> {
        n.kids.iter().find_map(|c| self.color(c, ph))
    }

    pub fn color(&self, c: &Node, ph: Option<(u32, f32)>) -> Option<(u32, f32)> {
        let (base, mut alpha) = match &*c.name {
            "srgbClr" => (u32::from_str_radix(c.val()?, 16).ok()?, 1.),
            "schemeClr" if c.val() == Some("phClr") => ph?,
            "schemeClr" => (self.named(c.val()?)?, 1.),
            "sysClr" => (c.attr("lastClr").and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(if c.val() == Some("window") { 0xFFFFFF } else { 0 }), 1.),
            "scrgbClr" => {
                let p = |k| ((c.num(k).unwrap_or(0.) / 100_000.).clamp(0., 1.).powf(1. / 2.2) * 255.) as u32;
                (p("r") << 16 | p("g") << 8 | p("b"), 1.)
            }
            "prstClr" => (
                match c.val()? {
                    "white" => 0xFFFFFF,
                    "red" => 0xFF0000,
                    "green" => 0x008000,
                    "blue" => 0x0000FF,
                    "yellow" => 0xFFFF00,
                    "gray" | "grey" => 0x808080,
                    "orange" => 0xFFA500,
                    _ => 0,
                },
                1.,
            ),
            _ => return None,
        };
        let mut rgb = [16, 8, 0].map(|s| ((base >> s) & 0xFF) as f32 / 255.);
        for m in &c.kids {
            let v = m.num("val").unwrap_or(100_000.) / 100_000.;
            match &*m.name {
                "alpha" => alpha *= v,
                "shade" => rgb = rgb.map(|c| c * v),
                "tint" => rgb = rgb.map(|c| 1. - (1. - c) * v),
                "lumMod" | "lumOff" | "satMod" | "hueOff" => {
                    let (h, mut s, mut l) = hsl(rgb);
                    match &*m.name {
                        "lumMod" => l *= v,
                        "lumOff" => l += v,
                        "satMod" => s *= v,
                        _ => {}
                    }
                    rgb = from_hsl(h, s.clamp(0., 1.), l.clamp(0., 1.));
                }
                _ => {}
            }
        }
        let [r, g, b] = rgb.map(|c| (c.clamp(0., 1.) * 255.).round() as u32);
        Some((r << 16 | g << 8 | b, alpha.clamp(0., 1.)))
    }

    /// The fill written in `n` (its first one): Some(None) when it says there is none.
    pub fn fill(&self, n: &Node, ph: Option<(u32, f32)>) -> Option<Option<Paint>> {
        n.kids.iter().find_map(|f| self.paint(f, ph))
    }

    pub fn paint(&self, f: &Node, ph: Option<(u32, f32)>) -> Option<Option<Paint>> {
        Some(match &*f.name {
            "noFill" => None,
            "solidFill" => self.inside(f, ph).map(|(c, a)| Paint::Solid(c, a)),
            "pattFill" => f.kid("fgColor").or(f.kid("fgClr")).and_then(|c| self.inside(c, ph)).map(|(c, a)| Paint::Solid(c, a * 0.6)),
            "gradFill" => {
                let mut stops: Vec<(f32, u32, f32)> = f.kid("gsLst")?.all("gs").filter_map(|g| self.inside(g, ph).map(|(c, a)| (g.num("pos").unwrap_or(0.) / 100_000., c, a))).collect();
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                match stops.as_slice() {
                    [] => None,
                    [one] => Some(Paint::Solid(one.1, one.2)),
                    _ => Some(Paint::Gradient(stops, f.kid("lin").and_then(|l| l.num("ang")).unwrap_or(5_400_000.) / 60_000.)),
                }
            }
            _ => return None,
        })
    }
}

fn hsl([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.;
    let d = max - min;
    if d == 0. {
        return (0., 0., l);
    }
    let s = if l > 0.5 { d / (2. - max - min) } else { d / (max + min) };
    let h = if max == r { (g - b) / d + if g < b { 6. } else { 0. } } else if max == g { (b - r) / d + 2. } else { (r - g) / d + 4. };
    (h / 6., s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s == 0. {
        return [l; 3];
    }
    let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
    let p = 2. * l - q;
    [h + 1. / 3., h, h - 1. / 3.].map(|t| {
        let t = t.rem_euclid(1.);
        if t < 1. / 6. {
            p + (q - p) * 6. * t
        } else if t < 0.5 {
            q
        } else if t < 2. / 3. {
            p + (q - p) * (2. / 3. - t) * 6.
        } else {
            p
        }
    })
}

/// Where a drawing is: its corner and size in points, turned (degrees), mirrored.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub turn: f32,
    pub flip: (bool, bool),
}

impl Frame {
    pub fn read(x: &Node) -> Option<Frame> {
        let (off, ext) = (x.kid("off"), x.kid("ext")?);
        let yes = |k| matches!(x.attr(k), Some("1" | "true"));
        Some(Frame {
            x: emu(off.and_then(|o| o.num("x")).unwrap_or(0.)),
            y: emu(off.and_then(|o| o.num("y")).unwrap_or(0.)),
            w: emu(ext.num("cx").unwrap_or(0.)),
            h: emu(ext.num("cy").unwrap_or(0.)),
            turn: x.num("rot").unwrap_or(0.) / 60_000.,
            flip: (yes("flipH"), yes("flipV")),
        })
    }

    /// The same, for something inside a group: the group's own frame, and the room its insides are
    /// measured in.
    pub fn within(self, group: &Frame, inside: &Frame) -> Frame {
        let (kx, ky) = (if inside.w > 0. { group.w / inside.w } else { 1. }, if inside.h > 0. { group.h / inside.h } else { 1. });
        Frame { x: group.x + (self.x - inside.x) * kx, y: group.y + (self.y - inside.y) * ky, w: self.w * kx, h: self.h * ky, ..self }
    }
}

/// A group's frame, and the one its insides are measured in.
pub fn group_frame(props: Option<&Node>) -> Option<(Frame, Frame)> {
    let x = props?.kid("xfrm")?;
    let own = Frame::read(x)?;
    let (o, e) = (x.kid("chOff"), x.kid("chExt"));
    let inside = Frame { x: emu(o.and_then(|o| o.num("x")).unwrap_or(0.)), y: emu(o.and_then(|o| o.num("y")).unwrap_or(0.)), w: emu(e.and_then(|e| e.num("cx")).unwrap_or(0.)), h: emu(e.and_then(|e| e.num("cy")).unwrap_or(0.)), ..Default::default() };
    Some((own, inside))
}

/// The shapes a drawing is made of (its body, the heads of its arrows), from the frame's corner.
/// `style`: the look it takes from the theme.
pub fn read(props: &Node, style: Option<&Node>, frame: &Frame, colors: &Colors) -> Vec<Shape> {
    let (w, h) = (frame.w, frame.h);
    let styled = |name: &str| style.and_then(|s| s.kid(name)).filter(|r| r.num("idx") != Some(0.)).and_then(|r| colors.inside(r, None));
    let fill = colors.fill(props, None).unwrap_or_else(|| styled("fillRef").map(|(c, a)| Paint::Solid(c, a)));
    let ln = props.kid("ln");
    let own = ln.and_then(|l| colors.fill(l, None));
    let line = match own {
        Some(Some(Paint::Solid(c, a))) => Some((c, a)),
        Some(Some(Paint::Gradient(stops, _))) => stops.first().map(|s| (s.1, s.2)),
        Some(None) => None,
        None => styled("lnRef"),
    };
    let width = ln.and_then(|l| l.num("w")).map(emu).unwrap_or(if style.is_some() { 1. } else { 0.75 });
    let dashed = ln.and_then(|l| l.kid("prstDash")).and_then(|d| d.val()).is_some_and(|d| d != "solid");
    let stroke = line.map(|(c, a)| (c, width, a, dashed));
    let (cmds, open) = match (props.kid("prstGeom"), props.kid("custGeom")) {
        (Some(g), _) => preset(g.attr("prst").unwrap_or("rect"), w, h, &Adjust(g)),
        (_, Some(g)) => (custom(g, w, h), false),
        _ => (rect(0., 0., w, h), false),
    };
    let mut out = Vec::new();
    // The heads of an arrow.
    if let Some((c, lw, a, _)) = stroke
        && open
    {
        let points: Vec<(f32, f32)> = cmds
            .iter()
            .filter_map(|c| match c {
                Cmd::Move(x, y) | Cmd::Line(x, y) => Some((*x, *y)),
                Cmd::Curve(p) => Some((p[4], p[5])),
                Cmd::Close => None,
            })
            .collect();
        let mut head = |tip: (f32, f32), from: (f32, f32)| {
            let (dx, dy) = (tip.0 - from.0, tip.1 - from.1);
            let l = (dx * dx + dy * dy).sqrt().max(0.01);
            let (ux, uy) = (dx / l, dy / l);
            let s = (lw * 3.).max(5.);
            let back = (tip.0 - ux * s, tip.1 - uy * s);
            let cmds = vec![Cmd::Move(tip.0, tip.1), Cmd::Line(back.0 - uy * s * 0.5, back.1 + ux * s * 0.5), Cmd::Line(back.0 + uy * s * 0.5, back.1 - ux * s * 0.5), Cmd::Close];
            out.push(Shape { cmds, fill: Some(Paint::Solid(c, a)), stroke: None });
        };
        let has = |k: &str| ln.and_then(|l| l.kid(k)).and_then(|e| e.attr("type")).is_some_and(|t| t != "none");
        if let [first, second, ..] = points[..]
            && has("headEnd")
        {
            head(first, second);
        }
        if let [.., before, last] = points[..]
            && has("tailEnd")
        {
            head(last, before);
        }
    }
    if fill.is_some() || stroke.is_some() {
        out.insert(0, Shape { cmds, fill: if open { None } else { fill }, stroke });
    }
    if frame.turn != 0. || frame.flip != (false, false) {
        for s in &mut out {
            for c in &mut s.cmds {
                turn(c, frame);
            }
        }
    }
    out
}

/// Mirrors and turns a point of a drawing around its middle.
pub fn turned(x: f32, y: f32, f: &Frame) -> (f32, f32) {
    let (cx, cy) = (f.w / 2., f.h / 2.);
    let (mut dx, mut dy) = (x - cx, y - cy);
    if f.flip.0 {
        dx = -dx;
    }
    if f.flip.1 {
        dy = -dy;
    }
    let (s, c) = f.turn.to_radians().sin_cos();
    (cx + dx * c - dy * s, cy + dx * s + dy * c)
}

fn turn(c: &mut Cmd, f: &Frame) {
    match c {
        Cmd::Move(x, y) | Cmd::Line(x, y) => (*x, *y) = turned(*x, *y, f),
        Cmd::Curve(p) => {
            for i in [0, 2, 4] {
                (p[i], p[i + 1]) = turned(p[i], p[i + 1], f);
            }
        }
        Cmd::Close => {}
    }
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Vec<Cmd> {
    polygon(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
}

fn polygon(points: &[(f32, f32)]) -> Vec<Cmd> {
    let mut out: Vec<Cmd> = points.iter().enumerate().map(|(i, p)| if i == 0 { Cmd::Move(p.0, p.1) } else { Cmd::Line(p.0, p.1) }).collect();
    out.push(Cmd::Close);
    out
}

/// How far a curve's handles reach to make a quarter of a circle.
const ROUND: f32 = 0.552_285;

pub fn ellipse(x: f32, y: f32, w: f32, h: f32) -> Vec<Cmd> {
    let (rx, ry) = (w / 2., h / 2.);
    let (cx, cy) = (x + rx, y + ry);
    let (kx, ky) = (rx * ROUND, ry * ROUND);
    vec![
        Cmd::Move(cx + rx, cy),
        Cmd::Curve([cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry]),
        Cmd::Curve([cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy]),
        Cmd::Curve([cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry]),
        Cmd::Curve([cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy]),
        Cmd::Close,
    ]
}

/// A rectangle with its corners rounded: top left, top right, bottom right, bottom left.
pub fn rounded(w: f32, h: f32, r: [f32; 4]) -> Vec<Cmd> {
    let r = r.map(|r| r.clamp(0., w.min(h) / 2.));
    let k = r.map(|r| r * (1. - ROUND));
    vec![
        Cmd::Move(r[0], 0.),
        Cmd::Line(w - r[1], 0.),
        Cmd::Curve([w - k[1], 0., w, k[1], w, r[1]]),
        Cmd::Line(w, h - r[2]),
        Cmd::Curve([w, h - k[2], w - k[2], h, w - r[2], h]),
        Cmd::Line(r[3], h),
        Cmd::Curve([k[3], h, 0., h - k[3], 0., h - r[3]]),
        Cmd::Line(0., r[0]),
        Cmd::Curve([0., k[0], k[0], 0., r[0], 0.]),
        Cmd::Close,
    ]
}

/// Part of an ellipse, from an angle over another (degrees, clockwise), as curves.
pub fn arc(cx: f32, cy: f32, rx: f32, ry: f32, start: f32, sweep: f32) -> Vec<Cmd> {
    let n = (sweep.abs() / 90.).ceil().max(1.) as usize;
    let step = (sweep / n as f32).to_radians();
    let k = 4. / 3. * (step / 4.).tan();
    let mut a = start.to_radians();
    let mut out = vec![Cmd::Move(cx + rx * a.cos(), cy + ry * a.sin())];
    for _ in 0..n {
        let b = a + step;
        out.push(Cmd::Curve([
            cx + rx * (a.cos() - k * a.sin()),
            cy + ry * (a.sin() + k * a.cos()),
            cx + rx * (b.cos() + k * b.sin()),
            cy + ry * (b.sin() - k * b.cos()),
            cx + rx * b.cos(),
            cy + ry * b.sin(),
        ]));
        a = b;
    }
    out
}

/// A preset's own numbers (`<a:gd name="adj1" fmla="val 25000"/>`).
struct Adjust<'a>(&'a Node);

impl Adjust<'_> {
    fn get(&self, name: &str, or: f32) -> f32 {
        let set = self.0.kid("avLst").and_then(|l| l.all("gd").find(|g| g.attr("name") == Some(name)));
        set.and_then(|g| g.attr("fmla")).and_then(|f| f.trim_start_matches("val").trim().parse::<f32>().ok()).unwrap_or(or) / 100_000.
    }
}

/// A named form, and whether it's an open line.
fn preset(name: &str, w: f32, h: f32, adj: &Adjust) -> (Vec<Cmd>, bool) {
    let s = w.min(h);
    let around = |points: &[(f32, f32)]| polygon(&points.iter().map(|(x, y)| (x * w, y * h)).collect::<Vec<_>>());
    let path = match name {
        "line" | "straightConnector1" => return (vec![Cmd::Move(0., 0.), Cmd::Line(w, h)], true),
        "bentConnector2" => return (vec![Cmd::Move(0., 0.), Cmd::Line(w, 0.), Cmd::Line(w, h)], true),
        "bentConnector3" | "bentConnector4" | "bentConnector5" => {
            let x = adj.get("adj1", 50_000.) * w;
            return (vec![Cmd::Move(0., 0.), Cmd::Line(x, 0.), Cmd::Line(x, h), Cmd::Line(w, h)], true);
        }
        n if n.starts_with("curvedConnector") => return (vec![Cmd::Move(0., 0.), Cmd::Curve([w * 0.5, 0., w * 0.5, h, w, h])], true),
        "arc" => {
            let (a, b) = (adj.get("adj1", 16_200_000.) * 100_000. / 60_000., adj.get("adj2", 0.) * 100_000. / 60_000.);
            return (arc(w / 2., h / 2., w / 2., h / 2., a, (b - a).rem_euclid(360.)), true);
        }
        "leftBrace" | "leftBracket" => {
            let m = w / 2.;
            return (vec![Cmd::Move(w, 0.), Cmd::Curve([m, 0., m, h * 0.1, m, h * 0.25]), Cmd::Curve([m, h * 0.45, 0., h * 0.5, 0., h * 0.5]), Cmd::Curve([0., h * 0.5, m, h * 0.55, m, h * 0.75]), Cmd::Curve([m, h * 0.9, m, h, w, h])], true);
        }
        "rightBrace" | "rightBracket" => {
            let m = w / 2.;
            return (vec![Cmd::Move(0., 0.), Cmd::Curve([m, 0., m, h * 0.1, m, h * 0.25]), Cmd::Curve([m, h * 0.45, w, h * 0.5, w, h * 0.5]), Cmd::Curve([w, h * 0.5, m, h * 0.55, m, h * 0.75]), Cmd::Curve([m, h * 0.9, m, h, 0., h])], true);
        }
        "roundRect" | "flowChartAlternateProcess" => rounded(w, h, [adj.get("adj", 16_667.) * s; 4]),
        "round1Rect" => rounded(w, h, [0., adj.get("adj", 16_667.) * s, 0., 0.]),
        "round2SameRect" => {
            let (t, b) = (adj.get("adj1", 16_667.) * s, adj.get("adj2", 0.) * s);
            rounded(w, h, [t, t, b, b])
        }
        "round2DiagRect" => {
            let (a, b) = (adj.get("adj1", 16_667.) * s, adj.get("adj2", 0.) * s);
            rounded(w, h, [a, b, a, b])
        }
        "flowChartTerminator" => rounded(w, h, [s / 2.; 4]),
        "ellipse" | "flowChartConnector" | "cloud" => ellipse(0., 0., w, h),
        "triangle" | "flowChartExtract" => {
            let a = adj.get("adj", 50_000.);
            around(&[(a, 0.), (1., 1.), (0., 1.)])
        }
        "flowChartMerge" => around(&[(0., 0.), (1., 0.), (0.5, 1.)]),
        "rtTriangle" => around(&[(0., 0.), (1., 1.), (0., 1.)]),
        "diamond" | "flowChartDecision" => around(&[(0.5, 0.), (1., 0.5), (0.5, 1.), (0., 0.5)]),
        "parallelogram" | "flowChartInputOutput" => {
            let a = if name == "parallelogram" { adj.get("adj", 25_000.) * s } else { w * 0.2 };
            polygon(&[(a, 0.), (w, 0.), (w - a, h), (0., h)])
        }
        "trapezoid" => {
            let a = adj.get("adj", 25_000.) * s;
            polygon(&[(a, 0.), (w - a, 0.), (w, h), (0., h)])
        }
        "pentagon" => around(&[(0.5, 0.), (1., 0.382), (0.809, 1.), (0.191, 1.), (0., 0.382)]),
        "hexagon" | "flowChartPreparation" => {
            let a = if name == "hexagon" { adj.get("adj", 25_000.) * s } else { w * 0.2 };
            polygon(&[(a, 0.), (w - a, 0.), (w, h / 2.), (w - a, h), (a, h), (0., h / 2.)])
        }
        "octagon" => {
            let a = adj.get("adj", 29_289.) * s;
            polygon(&[(a, 0.), (w - a, 0.), (w, a), (w, h - a), (w - a, h), (a, h), (0., h - a), (0., a)])
        }
        "homePlate" => {
            let a = adj.get("adj", 50_000.) * s;
            polygon(&[(0., 0.), (w - a, 0.), (w, h / 2.), (w - a, h), (0., h)])
        }
        "chevron" => {
            let a = adj.get("adj", 50_000.) * s;
            polygon(&[(0., 0.), (w - a, 0.), (w, h / 2.), (w - a, h), (0., h), (a, h / 2.)])
        }
        "rightArrow" | "leftArrow" => {
            let (t, l) = (h * (1. - adj.get("adj1", 50_000.)) / 2., adj.get("adj2", 50_000.) * s);
            let p = [(0., t), (w - l, t), (w - l, 0.), (w, h / 2.), (w - l, h), (w - l, h - t), (0., h - t)];
            polygon(&if name == "rightArrow" { p } else { p.map(|(x, y)| (w - x, y)) })
        }
        "downArrow" | "upArrow" => {
            let (t, l) = (w * (1. - adj.get("adj1", 50_000.)) / 2., adj.get("adj2", 50_000.) * s);
            let p = [(t, 0.), (t, h - l), (0., h - l), (w / 2., h), (w, h - l), (w - t, h - l), (w - t, 0.)];
            polygon(&if name == "downArrow" { p } else { p.map(|(x, y)| (x, h - y)) })
        }
        "leftRightArrow" => {
            let (t, l) = (h * (1. - adj.get("adj1", 50_000.)) / 2., adj.get("adj2", 50_000.) * s);
            polygon(&[(0., h / 2.), (l, 0.), (l, t), (w - l, t), (w - l, 0.), (w, h / 2.), (w - l, h), (w - l, h - t), (l, h - t), (l, h)])
        }
        "plus" | "mathPlus" => {
            let a = if name == "plus" { adj.get("adj", 25_000.) * s } else { s * 0.38 };
            polygon(&[(a, 0.), (w - a, 0.), (w - a, a), (w, a), (w, h - a), (w - a, h - a), (w - a, h), (a, h), (a, h - a), (0., h - a), (0., a), (a, a)])
        }
        "star5" | "star4" | "star6" | "star8" => {
            let n = name[4..].parse::<usize>().unwrap_or(5);
            let inner = if n == 5 { 0.382 } else { 0.6 };
            let points: Vec<(f32, f32)> = (0..n * 2)
                .map(|i| {
                    let a = (i as f32 * 180. / n as f32 - 90.).to_radians();
                    let r = if i % 2 == 0 { 0.5 } else { 0.5 * inner };
                    (0.5 + a.cos() * r, 0.5 + a.sin() * r)
                })
                .collect();
            around(&points)
        }
        "donut" => {
            let a = adj.get("adj", 25_000.) * s;
            let mut p = ellipse(0., 0., w, h);
            // The hole goes round the other way.
            let hole = ellipse(a, a, w - a * 2., h - a * 2.);
            p.extend(hole.into_iter().map(|mut c| {
                turn(&mut c, &Frame { w, h, flip: (true, false), ..Default::default() });
                c
            }));
            p
        }
        "pie" | "chord" => {
            let (a, b) = (adj.get("adj1", 0.) * 100_000. / 60_000., adj.get("adj2", 16_200_000.) * 100_000. / 60_000.);
            let mut p = arc(w / 2., h / 2., w / 2., h / 2., a, (b - a).rem_euclid(360.));
            if name == "pie" {
                p.push(Cmd::Line(w / 2., h / 2.));
            }
            p.push(Cmd::Close);
            p
        }
        "wedgeRectCallout" | "wedgeRoundRectCallout" | "wedgeEllipseCallout" => {
            let (px, py) = (w / 2. + adj.get("adj1", -20_833.) * w, h / 2. + adj.get("adj2", 62_500.) * h);
            let mut p = match name {
                "wedgeRectCallout" => rect(0., 0., w, h),
                "wedgeEllipseCallout" => ellipse(0., 0., w, h),
                _ => rounded(w, h, [adj.get("adj3", 16_667.) * s; 4]),
            };
            // Its tail, out of the edge below or above.
            let round = name == "wedgeRoundRectCallout";
            let x = if px < w / 2. { w * 0.17 } else { w * 0.58 };
            let tail = [Cmd::Line(x, 0.), Cmd::Line(px, py), Cmd::Line(x + w * 0.25, 0.)];
            if name == "wedgeEllipseCallout" {
                if py > h || py < 0. {
                    let y = if py > h { h * 0.93 } else { h * 0.07 };
                    p.extend(polygon(&[(x, y), (x + w * 0.25, y), (px, py)]));
                }
            } else if py > h {
                let at = if round { 5 } else { 3 };
                let low = [Cmd::Line(x + w * 0.25, h), Cmd::Line(px, py), Cmd::Line(x, h)];
                p.splice(at..at, low);
            } else if py < 0. {
                p.splice(1..1, tail);
            }
            p
        }
        "flowChartDocument" => vec![Cmd::Move(0., 0.), Cmd::Line(w, 0.), Cmd::Line(w, h * 0.85), Cmd::Curve([w * 0.6, h * 0.7, w * 0.4, h * 1.12, 0., h * 0.93]), Cmd::Close],
        "can" | "flowChartMagneticDisk" => {
            let r = (h * 0.12).min(w * 0.25);
            vec![Cmd::Move(0., r), Cmd::Curve([0., -r * 0.33, w, -r * 0.33, w, r]), Cmd::Line(w, h - r), Cmd::Curve([w, h + r * 0.33, 0., h + r * 0.33, 0., h - r]), Cmd::Close]
        }
        "snip1Rect" | "snip2SameRect" | "snip2DiagRect" | "foldedCorner" => {
            let a = 0.16667 * s;
            match name {
                "snip2SameRect" => polygon(&[(a, 0.), (w - a, 0.), (w, a), (w, h), (0., h), (0., a)]),
                "foldedCorner" => polygon(&[(0., 0.), (w, 0.), (w, h - a), (w - a, h), (0., h)]),
                _ => polygon(&[(0., 0.), (w - a, 0.), (w, a), (w, h), (0., h)]),
            }
        }
        _ => rect(0., 0., w, h),
    };
    (path, false)
}

/// A form drawn by hand: its own paths, each measured in its own size.
fn custom(g: &Node, w: f32, h: f32) -> Vec<Cmd> {
    let mut out = Vec::new();
    for p in g.kid("pathLst").into_iter().flat_map(|l| l.all("path")) {
        let (pw, ph) = (p.num("w").filter(|v| *v > 0.), p.num("h").filter(|v| *v > 0.));
        let (kx, ky) = (pw.map_or(1. / 12_700., |v| w / v), ph.map_or(1. / 12_700., |v| h / v));
        let mut last = (0f32, 0f32);
        for c in &p.kids {
            let pts: Vec<(f32, f32)> = c.all("pt").map(|p| (p.num("x").unwrap_or(0.) * kx, p.num("y").unwrap_or(0.) * ky)).collect();
            match (&*c.name, pts.as_slice()) {
                ("moveTo", [a, ..]) => {
                    out.push(Cmd::Move(a.0, a.1));
                    last = *a;
                }
                ("lnTo", [a, ..]) => {
                    out.push(Cmd::Line(a.0, a.1));
                    last = *a;
                }
                ("cubicBezTo", [a, b, z, ..]) => {
                    out.push(Cmd::Curve([a.0, a.1, b.0, b.1, z.0, z.1]));
                    last = *z;
                }
                ("quadBezTo", [q, z, ..]) => {
                    let mid = |p: (f32, f32)| (p.0 + (q.0 - p.0) * 2. / 3., p.1 + (q.1 - p.1) * 2. / 3.);
                    let (a, b) = (mid(last), mid(*z));
                    out.push(Cmd::Curve([a.0, a.1, b.0, b.1, z.0, z.1]));
                    last = *z;
                }
                ("arcTo", _) => {
                    let v = |k| c.num(k).unwrap_or(0.);
                    let (rx, ry) = (v("wR") * kx, v("hR") * ky);
                    let (a, sweep) = (v("stAng") / 60_000., v("swAng") / 60_000.);
                    let (cx, cy) = (last.0 - rx * a.to_radians().cos(), last.1 - ry * a.to_radians().sin());
                    let curves = arc(cx, cy, rx, ry, a, sweep);
                    if let Some(Cmd::Curve(p)) = curves.last() {
                        last = (p[4], p[5]);
                    }
                    out.extend(curves.into_iter().skip(1));
                }
                ("close", _) => out.push(Cmd::Close),
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_follow_the_theme_and_its_changes() {
        let theme = Node::parse(br#"<a:theme><a:clrScheme><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:accent1><a:srgbClr val="4472C4"/></a:accent1></a:clrScheme></a:theme>"#);
        let c = Colors::new(Some(&theme));
        let fill = |x: &str| c.fill(&Node::parse(x.as_bytes()), None);
        assert_eq!(fill(r#"<a:solidFill><a:schemeClr val="bg1"/></a:solidFill>"#), Some(Some(Paint::Solid(0xFFFFFF, 1.))));
        let Some(Some(Paint::Solid(light, a))) = fill(r#"<a:solidFill><a:schemeClr val="accent1"><a:lumMod val="40000"/><a:lumOff val="60000"/><a:alpha val="50000"/></a:schemeClr></a:solidFill>"#) else { panic!() };
        assert_eq!((light, a), (0xB4C7E7, 0.5), "the lighter blue Office shows");
        assert_eq!(fill("<a:noFill/>"), Some(None));
        assert_eq!(fill("<a:ln/>"), None);
    }

    #[test]
    fn drawings_turn_and_flip_around_their_middle() {
        let f = Frame { w: 10., h: 20., turn: 90., ..Default::default() };
        let (x, y) = turned(0., 0., &f);
        assert!((x - 15.).abs() < 0.01 && (y - 5.).abs() < 0.01, "{x} {y}");
        assert_eq!(turned(0., 0., &Frame { w: 10., h: 20., flip: (true, false), ..Default::default() }), (10., 0.));
    }
}
