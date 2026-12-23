//! Charts in Office files, drawn from the numbers the file keeps with them: columns and bars, lines,
//! areas, pies and rings, points.

use crate::office::Node;
use crate::pages::{Breaker, Cmd, Fonts, Item, Lines, Look, Paint, Reading, Rich, Shape};
use crate::shapes::{Colors, arc, rect};
use std::sync::Arc;

struct Series {
    name: String,
    values: Vec<Option<f64>>,
    /// Where points stand, when they aren't by category.
    xs: Vec<Option<f64>>,
    color: u32,
    /// Colors of single points (a pie's slices).
    points: Vec<(usize, u32)>,
}

const INK: u32 = 0x595959;
const GRID: u32 = 0xD9D9D9;

/// Text on one line, from its top left corner: its items, and its size.
fn label(fonts: &Fonts, text: &str, size: f32, font: &str) -> (Vec<Item>, f32, f32) {
    inked(fonts, text, size, font, INK)
}

fn inked(fonts: &Fonts, text: &str, size: f32, font: &str, color: u32) -> (Vec<Item>, f32, f32) {
    let look = Arc::new(Look { font: font.to_string().into(), size, color, ..Default::default() });
    let mut rich = Rich::default();
    rich.push(&text.replace('\n', " "), &look);
    let style = Lines { nowrap: true, ..Default::default() };
    let lines = Breaker::new(fonts, &rich, &style, &look).rest(10_000., &mut Reading { line: 0, piece: 0, join: "", aside: true });
    let (w, h) = lines.first().map_or((0., 0.), |l| (l.w, l.h));
    (lines.into_iter().next().map(|l| l.items).unwrap_or_default(), w, h)
}

fn put(out: &mut Vec<Item>, items: Vec<Item>, x: f32, y: f32) {
    out.extend(items.into_iter().map(|mut i| {
        i.shift(x, y);
        i
    }));
}

fn shape(cmds: Vec<Cmd>, fill: Option<u32>, line: Option<(u32, f32)>) -> Item {
    Item::Shape { x: 0., y: 0., shape: Arc::new(Shape { cmds, fill: fill.map(|c| Paint::Solid(c, 1.)), stroke: line.map(|(c, w)| (c, w, 1., false)) }) }
}

fn points(n: Option<&Node>) -> Vec<(usize, String)> {
    let Some(cache) = n.and_then(|n| ["numCache", "strCache", "numLit", "strLit"].iter().find_map(|k| n.find(k))) else { return Vec::new() };
    cache.all("pt").filter_map(|p| Some((p.num("idx")? as usize, p.kid("v")?.text.trim().to_string()))).collect()
}

fn numbers(n: Option<&Node>) -> Vec<Option<f64>> {
    let mut out = Vec::new();
    for (i, v) in points(n).into_iter().filter(|p| p.0 < 100_000) {
        if out.len() <= i {
            out.resize(i + 1, None);
        }
        out[i] = v.parse().ok();
    }
    out
}

/// A round step for about five lines up a scale.
fn step(range: f64) -> f64 {
    let raw = (range / 5.).max(1e-12);
    let tens = 10f64.powf(raw.log10().floor());
    [1., 2., 2.5, 5., 10.].iter().map(|k| k * tens).find(|s| *s >= raw * 0.999).unwrap_or(raw)
}

fn number(v: f64, code: &str) -> String {
    if code.is_empty() || code == "General" {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        crate::office::format_number(v, code)
    }
}

/// The chart, in `w` by `h` points.
pub fn draw(root: &Node, w: f32, h: f32, fonts: &Fonts, font: &str, colors: &Colors) -> Vec<Item> {
    let mut out = Vec::new();
    let Some(chart) = root.at(&["chartSpace", "chart"]) else { return out };
    let Some(plot) = chart.kid("plotArea") else { return out };
    if let Some(Some(Paint::Solid(c, _))) = root.at(&["chartSpace", "spPr"]).and_then(|p| colors.fill(p, None)) {
        out.push(Item::Fill { x: 0., y: 0., w, h, color: c });
    }
    let accents: Vec<u32> = (1..=6).map(|i| colors.named(&format!("accent{i}")).unwrap_or([0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5, 0x70AD47][i - 1])).collect();
    let solid = |n: Option<&Node>| -> Option<u32> {
        let p = n?;
        let c = |f: Option<Option<Paint>>| match f {
            Some(Some(Paint::Solid(c, _))) => Some(c),
            Some(Some(Paint::Gradient(s, _))) => s.first().map(|s| s.1),
            _ => None,
        };
        c(colors.fill(p, None)).or_else(|| c(p.kid("ln").and_then(|l| colors.fill(l, None))))
    };

    // What is drawn, one kind over another.
    let kinds: Vec<&Node> = plot.kids.iter().filter(|k| k.name.ends_with("Chart")).collect();
    let mut groups: Vec<(&Node, Vec<Series>)> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut n = 0;
    for k in kinds {
        let mut all = Vec::new();
        for s in k.all("ser") {
            let at = s.kid("idx").and_then(|i| i.num("val")).map_or(n, |v| v as usize);
            n += 1;
            let cats = points(s.kid("cat"));
            for (i, c) in cats.into_iter().filter(|c| c.0 < 10_000) {
                if names.len() <= i {
                    names.resize(i + 1, String::new());
                }
                names[i] = c;
            }
            let props = s.kid("spPr");
            all.push(Series {
                name: points(s.kid("tx")).into_iter().next().map(|p| p.1).unwrap_or_else(|| format!("Series {n}")),
                values: numbers(s.kid("val").or(s.kid("yVal"))),
                xs: numbers(s.kid("xVal")),
                color: solid(props).unwrap_or(accents[at % 6]),
                points: s.all("dPt").filter_map(|d| Some((d.kid("idx")?.num("val")? as usize, solid(d.kid("spPr"))?))).collect(),
            });
        }
        groups.push((k, all));
    }
    if groups.iter().all(|g| g.1.is_empty()) {
        return out;
    }
    let round = matches!(&*groups[0].0.name, "pieChart" | "doughnutChart" | "pie3DChart" | "ofPieChart");
    let small = (h / 24.).clamp(7., 12.);

    // Its title.
    let mut top = 6.;
    let title: String = {
        fn text(n: &Node, out: &mut String) {
            for k in &n.kids {
                if &*k.name == "t" { out.push_str(&k.text) } else { text(k, out) }
            }
        }
        let mut t = String::new();
        if let Some(n) = chart.kid("title") {
            text(n, &mut t);
            if t.is_empty() && groups.iter().map(|g| g.1.len()).sum::<usize>() == 1 {
                t = groups[0].1[0].name.clone();
            }
        }
        t
    };
    if !title.is_empty() {
        let (items, tw, th) = label(fonts, &title, small * 1.4, font);
        put(&mut out, items, (w - tw) / 2., top);
        top += th + 6.;
    }

    // The names of its colors.
    let mut bottom = h - 6.;
    let mut right = w - 10.;
    if let Some(l) = chart.kid("legend") {
        let entries: Vec<(String, u32)> = if round {
            let s = &groups[0].1[0];
            (0..s.values.len()).map(|i| (names.get(i).cloned().unwrap_or_default(), slice(s, i, &accents))).collect()
        } else {
            groups.iter().flat_map(|g| g.1.iter().map(|s| (s.name.clone(), s.color))).collect()
        };
        let made: Vec<(Vec<Item>, f32, f32, u32)> = entries.into_iter().map(|(t, c)| {
            let (i, w, h) = label(fonts, &t, small, font);
            (i, w, h, c)
        }).collect();
        let side = matches!(l.kid("legendPos").and_then(|p| p.val()), Some("r" | "l" | "tr") | None);
        if side {
            let lw = made.iter().map(|m| m.1).fold(0., f32::max).min(w * 0.35) + small * 1.6;
            let lh: f32 = made.iter().map(|m| m.2 + 3.).sum();
            let mut y = top + ((bottom - top - lh) / 2.).max(0.);
            right -= lw + 8.;
            for (items, _, lh, c) in made {
                out.push(Item::Fill { x: right + 8., y: y + lh / 2. - small * 0.3, w: small * 0.6, h: small * 0.6, color: c });
                put(&mut out, items, right + 8. + small, y);
                y += lh + 3.;
            }
        } else {
            let total: f32 = made.iter().map(|m| m.1 + small * 2.2).sum();
            let lh = made.first().map_or(0., |m| m.2);
            let mut x = ((w - total) / 2.).max(4.);
            let y = if l.kid("legendPos").and_then(|p| p.val()) == Some("t") {
                top += lh + 6.;
                top - lh - 6.
            } else {
                bottom -= lh + 6.;
                bottom + 6.
            };
            for (items, lw, lh, c) in made {
                out.push(Item::Fill { x, y: y + lh / 2. - small * 0.3, w: small * 0.6, h: small * 0.6, color: c });
                put(&mut out, items, x + small, y);
                x += lw + small * 2.2;
            }
        }
    }

    if round {
        let s = &groups[0].1[0];
        let total: f64 = s.values.iter().flatten().filter(|v| **v > 0.).sum();
        let r = ((right - 10.).min(bottom - top) / 2. - 4.).max(4.);
        let (cx, cy) = ((right + 10.) / 2., (top + bottom) / 2.);
        let hole = if &*groups[0].0.name == "doughnutChart" { groups[0].0.kid("holeSize").and_then(|h| h.num("val")).unwrap_or(50.) / 100. } else { 0. };
        let shows = groups[0].0.find("dLbls");
        let on = |k: &str| shows.and_then(|d| d.kid(k)).is_some_and(|k| k.on());
        let mut a = groups[0].0.kid("firstSliceAng").and_then(|f| f.num("val")).unwrap_or(0.) - 90.;
        for (i, v) in s.values.iter().enumerate() {
            let v = v.unwrap_or(0.).max(0.);
            if v == 0. || total == 0. {
                continue;
            }
            let sweep = (v / total * 360.) as f32;
            let mut p = arc(cx, cy, r, r, a, sweep);
            if hole > 0. {
                let mut inner = arc(cx, cy, r * hole, r * hole, a + sweep, -sweep);
                if let Some(Cmd::Move(x, y)) = inner.first().copied() {
                    inner[0] = Cmd::Line(x, y);
                }
                p.extend(inner);
            } else {
                p.push(Cmd::Line(cx, cy));
            }
            p.push(Cmd::Close);
            out.push(shape(p, Some(slice(s, i, &accents)), Some((0xFFFFFF, 1.))));
            if on("showPercent") || on("showVal") {
                let t = if on("showPercent") { format!("{:.0}%", v / total * 100.) } else { number(v, "") };
                let c = slice(s, i, &accents);
                let light = (c >> 16 & 0xFF) * 3 + (c >> 8 & 0xFF) * 6 + (c & 0xFF);
                let (items, tw, th) = inked(fonts, &t, small, font, if light > 1500 { 0x404040 } else { 0xFFFFFF });
                let (m, at) = ((a + sweep / 2.).to_radians(), r * if hole > 0. { (1. + hole) / 2. } else { 0.65 });
                put(&mut out, items, cx + m.cos() * at - tw / 2., cy + m.sin() * at - th / 2.);
            }
            a += sweep;
        }
        return out;
    }

    // The scale: every value (stacked ones added up), and zero unless the file says otherwise.
    let sideways = groups[0].0.kid("barDir").and_then(|d| d.val()) == Some("bar");
    let scattered = groups.iter().any(|g| matches!(&*g.0.name, "scatterChart" | "bubbleChart"));
    let stacked = |g: &Node| match g.kid("grouping").and_then(|g| g.val()) {
        Some("stacked") => 1,
        Some("percentStacked") => 2,
        _ => 0,
    };
    let count = names.len().max(groups.iter().flat_map(|g| g.1.iter().map(|s| s.values.len())).max().unwrap_or(0)).max(1);
    let (mut lo, mut hi) = (0f64, f64::MIN);
    for (g, all) in &groups {
        match stacked(g) {
            0 => all.iter().flat_map(|s| s.values.iter().flatten()).for_each(|v| (lo, hi) = (lo.min(*v), hi.max(*v))),
            1 => (0..count).for_each(|i| {
                let v = |up: bool| all.iter().filter_map(|s| s.values.get(i).copied().flatten()).filter(|v| (*v > 0.) == up).sum::<f64>();
                (lo, hi) = (lo.min(v(false)), hi.max(v(true)));
            }),
            _ => hi = hi.max(1.),
        }
    }
    let axis = plot.all("valAx").last();
    let set = |k: &str| axis.and_then(|a| a.at(&["scaling", k])).and_then(|m| m.num("val")).map(f64::from);
    let by = axis.and_then(|a| a.kid("majorUnit")).and_then(|m| m.num("val")).map(f64::from);
    let raw = step((hi - lo).max(1e-9));
    let lo = set("min").unwrap_or((lo / raw).floor() * raw);
    let hi = set("max").unwrap_or(((hi + (hi - lo) * 0.04) / raw).ceil() * raw).max(lo + 1e-9);
    let by = by.filter(|b| *b > 0. && (hi - lo) / b < 60.).unwrap_or_else(|| step(hi - lo));
    let percent = groups.iter().any(|g| stacked(g.0) == 2);
    let code = axis.and_then(|a| a.kid("numFmt")).and_then(|f| f.attr("formatCode")).unwrap_or("");
    let ticks: Vec<f64> = (0..=((hi - lo) / by + 0.001) as usize).map(|i| lo + by * i as f64).collect();
    let hidden = |a: Option<&Node>| a.and_then(|a| a.kid("delete")).is_some_and(|d| d.on());
    let marks: Vec<(f64, Vec<Item>, f32, f32)> = ticks
        .iter()
        .map(|v| {
            let t = if hidden(axis) { String::new() } else if percent { format!("{:.0}%", v * 100.) } else { number(*v, code) };
            let (i, w, h) = label(fonts, &t, small, font);
            (*v, i, w, h)
        })
        .collect();
    let named = plot.kid("catAx").or(plot.kid("dateAx"));
    let cats: Vec<(Vec<Item>, f32, f32)> = if scattered || hidden(named) { Vec::new() } else { names.iter().map(|n| label(fonts, n, small, font)).collect() };
    let line_h = small * 1.4;
    let widest = |all: &mut dyn Iterator<Item = f32>| all.fold(0f32, f32::max);
    let left = 8. + if sideways { widest(&mut cats.iter().map(|c| c.1)).min(w * 0.35) } else { widest(&mut marks.iter().map(|m| m.2)) } + 5.;
    let foot = bottom - line_h - 4.;
    let (pw, ph) = ((right - left).max(10.), (foot - top).max(10.));
    // A value's place along its axis, and a category's middle along the other.
    let along = |v: f64| ((v - lo) / (hi - lo)) as f32;
    let grid = axis.is_none_or(|a| a.kid("majorGridlines").is_some());
    for (v, items, tw, th) in marks {
        if sideways {
            let x = left + along(v) * pw;
            if grid {
                out.push(Item::Fill { x, y: top, w: 0.6, h: ph, color: GRID });
            }
            put(&mut out, items, x - tw / 2., foot + 3.);
        } else {
            let y = foot - along(v) * ph;
            if grid {
                out.push(Item::Fill { x: left, y, w: pw, h: 0.6, color: GRID });
            }
            put(&mut out, items, left - tw - 5., y - th / 2.);
        }
    }
    let each = if sideways { ph } else { pw } / count as f32;
    // As many names as have room.
    let skip = if sideways { ((line_h / each).ceil() as usize).max(1) } else { ((widest(&mut cats.iter().map(|c| c.1)) + 4.) / each).ceil().max(1.) as usize };
    for (i, (items, tw, th)) in cats.into_iter().enumerate().filter(|(i, _)| i % skip == 0) {
        let at = (i as f32 + 0.5) * each;
        if sideways {
            put(&mut out, items, left - tw - 5., foot - at - th / 2.);
        } else {
            put(&mut out, items, left + at - tw / 2., foot + 3.);
        }
    }
    let zero = along(0f64.clamp(lo, hi));

    for (g, all) in &groups {
        let stack = stacked(g);
        let total = |i: usize| all.iter().filter_map(|s| s.values.get(i).copied().flatten()).map(f64::abs).sum::<f64>().max(1e-12);
        let share = |i: usize, v: f64| if stack == 2 { v / total(i) } else { v };
        match &*g.name {
            "barChart" | "bar3DChart" => {
                let gap = g.kid("gapWidth").and_then(|v| v.num("val")).unwrap_or(150.) / 100.;
                let over = if stack > 0 { 1. } else { g.kid("overlap").and_then(|v| v.num("val")).unwrap_or(0.) / 100. };
                let n = all.len().max(1) as f32;
                let bar = each / (n - (n - 1.) * over + gap);
                let mut sums = vec![(0f64, 0f64); count];
                for (si, s) in all.iter().enumerate() {
                    for (i, v) in s.values.iter().enumerate().filter_map(|(i, v)| Some((i, share(i, (*v)?)))) {
                        let (a, b) = if stack > 0 {
                            let from = if v >= 0. { &mut sums[i].0 } else { &mut sums[i].1 };
                            let a = *from;
                            *from += v;
                            (along(a), along(*from))
                        } else {
                            (zero, along(v))
                        };
                        let at = i as f32 * each + bar * gap / 2. + si as f32 * bar * (1. - over);
                        let (a, b) = (a.min(b).clamp(0., 1.), a.max(b).clamp(0., 1.));
                        let color = s.points.iter().find(|p| p.0 == i).map_or(s.color, |p| p.1);
                        out.push(if sideways { Item::Fill { x: left + a * pw, y: foot - at - bar, w: (b - a) * pw, h: bar, color } } else { Item::Fill { x: left + at, y: foot - b * ph, w: bar, h: (b - a) * ph, color } });
                    }
                }
            }
            "scatterChart" | "bubbleChart" => {
                let xs: Vec<f64> = all.iter().flat_map(|s| s.xs.iter().flatten().copied()).collect();
                let (x0, x1) = xs.iter().fold((0f64, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
                let st = step((x1 - x0).max(1e-9));
                let x1 = (x1 / st).ceil() * st;
                for t in 0..=((x1 - x0) / st + 0.001).min(40.) as usize {
                    let v = x0 + st * t as f64;
                    let (items, tw, _) = label(fonts, &number(v, ""), small, font);
                    put(&mut out, items, left + ((v - x0) / (x1 - x0)) as f32 * pw - tw / 2., foot + 3.);
                }
                let lines = g.kid("scatterStyle").and_then(|s| s.val()).is_some_and(|s| s.contains("line") || s.contains("smooth"));
                for (s, node) in all.iter().zip(g.all("ser")) {
                    let pts: Vec<(f32, f32)> = s.values.iter().enumerate().filter_map(|(i, y)| Some((left + ((s.xs.get(i).copied().flatten().unwrap_or(i as f64) - x0) / (x1 - x0)) as f32 * pw, foot - along((*y)?) * ph))).collect();
                    let bare = node.at(&["spPr", "ln", "noFill"]).is_some();
                    if lines && !bare {
                        out.push(shape(path(&pts), None, Some((s.color, 1.5))));
                    }
                    for (x, y) in pts {
                        out.push(shape(crate::shapes::ellipse(x - 2.5, y - 2.5, 5., 5.), Some(s.color), None));
                    }
                }
            }
            kind => {
                let area = kind.starts_with("area");
                let mut under = vec![0f64; count];
                for (s, node) in all.iter().zip(g.all("ser")) {
                    let mut pts: Vec<(f32, f32)> = Vec::new();
                    let mut base: Vec<(f32, f32)> = Vec::new();
                    for (i, v) in s.values.iter().enumerate().filter_map(|(i, v)| Some((i, share(i, (*v)?)))) {
                        let from = under[i];
                        let v = if stack > 0 { from + v } else { v };
                        if stack > 0 {
                            under[i] = v;
                        }
                        // Areas go from edge to edge.
                        let x = left + if area && count > 1 { i as f32 / (count - 1) as f32 * pw } else { (i as f32 + 0.5) * each };
                        pts.push((x, foot - along(v) * ph));
                        base.push((x, foot - if stack > 0 { along(from) } else { zero } * ph));
                    }
                    if area {
                        pts.extend(base.into_iter().rev());
                        let mut p = path(&pts);
                        p.push(Cmd::Close);
                        out.push(shape(p, Some(s.color), None));
                    } else {
                        out.push(shape(path(&pts), None, Some((s.color, 2.))));
                        if node.at(&["marker", "symbol"]).and_then(|m| m.val()).is_some_and(|m| m != "none") {
                            for (x, y) in pts {
                                out.push(shape(crate::shapes::ellipse(x - 2.5, y - 2.5, 5., 5.), Some(s.color), None));
                            }
                        }
                    }
                }
            }
        }
    }
    // The line the values stand on.
    let base = if sideways { rect(left + zero * pw, top, 0.6, ph) } else { rect(left, foot - zero * ph, pw, 0.6) };
    out.push(shape(base, Some(0xBFBFBF), None));
    out
}

fn slice(s: &Series, i: usize, accents: &[u32]) -> u32 {
    s.points.iter().find(|p| p.0 == i).map_or(accents[i % accents.len()], |p| p.1)
}

fn path(points: &[(f32, f32)]) -> Vec<Cmd> {
    points.iter().enumerate().map(|(i, p)| if i == 0 { Cmd::Move(p.0, p.1) } else { Cmd::Line(p.0, p.1) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_have_round_steps() {
        assert_eq!(step(100.), 20.);
        assert_eq!(step(7.), 2.);
        assert_eq!(step(0.9), 0.2);
        assert_eq!(number(0.2 + 0.4, ""), "0.6");
    }
}
