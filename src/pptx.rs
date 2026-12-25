//! PowerPoint files (.pptx) as pictures of their slides: the theme's colors and fonts, what a slide
//! takes from its layout and its master, text, shapes, pictures, tables, charts and diagrams.

use crate::docx::{bullet, crop, numbered};
use crate::office::{Media, Node, Zip, guarded, relations};
use crate::pages::{BREAK, Breaker, Fonts, Item, Lines, Look, Page, Pages, Paint, Reading, Rich, Shape, Spacing};
use crate::shapes::{Colors, Frame, emu, group_frame};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

type Rels = HashMap<String, (String, String)>;

/// A slide, a layout or a master.
struct Part {
    node: Node,
    rels: Rels,
}

/// What a master brings.
struct Theme {
    part: Part,
    colors: Colors,
    /// Fonts for headings, for text.
    fonts: (String, String),
    /// Background fills by number.
    backs: Vec<Node>,
}

/// A run's look, as far as it's said.
#[derive(Clone, Default)]
struct RunLook {
    size: Option<f32>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    color: Option<u32>,
    font: Option<String>,
    raise: Option<i8>,
    caps: Option<bool>,
}

#[derive(Clone, PartialEq)]
enum Mark {
    None,
    Char(String),
    Number(String, usize),
}

#[derive(Clone, Default)]
struct ParaLook {
    align: Option<u8>,
    left: Option<f32>,
    first: Option<f32>,
    line: Option<Spacing>,
    /// Points, or a share of the text's size (negative).
    before: Option<f32>,
    after: Option<f32>,
    mark: Option<Mark>,
    mark_font: Option<String>,
    mark_color: Option<u32>,
    mark_size: Option<f32>,
    tabs: Option<Vec<crate::pages::Tab>>,
    run: RunLook,
}

macro_rules! fill_in {
    ($a:expr, $b:expr, $($f:ident),*) => { $(if $a.$f.is_none() { $a.$f = $b.$f.clone(); })* };
}

impl ParaLook {
    /// Takes what it leaves unsaid from `b`.
    fn under(&mut self, b: &ParaLook) {
        fill_in!(self, b, align, left, first, line, before, after, mark, mark_font, mark_color, mark_size, tabs);
        self.run.under(&b.run);
    }
}

impl RunLook {
    fn under(&mut self, b: &RunLook) {
        fill_in!(self, b, size, bold, italic, underline, strike, color, font, raise, caps);
    }
}

/// How a box holds its text.
#[derive(Clone, Default)]
struct Room {
    /// Left, top, right, bottom.
    insets: [Option<f32>; 4],
    stand: Option<u8>,
    nowrap: Option<bool>,
    /// Text made smaller to fit: by how much, and how much its lines are pulled together.
    fit: Option<(f32, f32)>,
}

struct Deck {
    zip: Zip,
    media: Media,
    fonts: Fonts,
    themes: HashMap<String, Rc<Theme>>,
    layouts: HashMap<String, Rc<(Part, Rc<Theme>)>>,
    defaults: Option<Rc<Node>>,
    tables: Option<Node>,
    line: u64,
}

/// What a shape on a slide takes its look from.
struct Around<'a> {
    theme: &'a Theme,
    colors: Colors,
    rels: &'a Rels,
    /// The same placeholder on the layout, on the master.
    layout: Option<&'a Node>,
    /// On the slide itself (its text can be selected), and the slide's number.
    own: bool,
    number: usize,
}

pub fn read(path: &Path, text: Arc<gpui::TextSystem>) -> Result<Pages, String> {
    let path = path.to_path_buf();
    guarded(std::panic::AssertUnwindSafe(move || read_deck(&path, text)))
}

fn read_deck(path: &Path, text: Arc<gpui::TextSystem>) -> Result<Pages, String> {
    let mut zip = Zip::open(path)?;
    let x = zip.read("ppt/presentation.xml").ok_or("no slides in this file (is it the old .ppt format?)")?;
    let root = Node::parse(&x);
    let main = root.kid("presentation").ok_or("no slides in this file")?;
    let rels = relations(&mut zip, "ppt/presentation.xml");
    let size = main.kid("sldSz");
    let (w, h) = (emu(size.and_then(|s| s.num("cx")).unwrap_or(9_144_000.)), emu(size.and_then(|s| s.num("cy")).unwrap_or(6_858_000.)));
    let first = main.num("firstSlideNum").unwrap_or(1.) as usize;
    let slides: Vec<String> = main.kid("sldIdLst").into_iter().flat_map(|l| l.all("sldId")).filter_map(|s| Some(rels.get(s.attr("r:id")?)?.1.clone())).collect();
    let tables = zip.read("ppt/tableStyles.xml").map(|x| Node::parse(&x));
    let mut deck = Deck { zip, media: Media::default(), fonts: Fonts::new(text), themes: HashMap::new(), layouts: HashMap::new(), defaults: main.kid("defaultTextStyle").cloned().map(Rc::new), tables, line: 0 };
    let mut pages = Vec::new();
    for (i, file) in slides.iter().enumerate() {
        let mut page = Page { w, h, items: Vec::new() };
        // A slide that can't be read is still there, empty.
        if deck.slide(file, first + i, &mut page) {
            pages.push(page);
        }
    }
    if pages.is_empty() {
        return Err("there are no slides in it".into());
    }
    Ok(Pages { pages, _media: deck.media, slides: true, heads: Vec::new() })
}

fn placeholder(sp: &Node) -> Option<&Node> {
    sp.kids.iter().find(|k| k.name.starts_with("nv"))?.at(&["nvPr", "ph"])
}

/// The box on a layout (or a master) a slide's box is the filling of.
fn same_place<'a>(tree: Option<&'a Node>, ph: &Node, by_kind: bool) -> Option<&'a Node> {
    let kind = |p: &Node| match p.attr("type").unwrap_or("obj") {
        "ctrTitle" => "title".to_string(),
        "subTitle" | "obj" | "tbl" | "chart" | "dgm" | "media" | "clipArt" | "pic" => "body".to_string(),
        k => k.to_string(),
    };
    let all = || tree.into_iter().flat_map(|t| t.kids.iter()).filter_map(|s| Some((s, placeholder(s)?)));
    let by_index = ph.attr("idx").filter(|_| !by_kind).and_then(|i| all().find(|(_, p)| p.attr("idx") == Some(i)));
    by_index.or_else(|| all().find(|(_, p)| p.attr("type").is_some() && p.attr("type") == ph.attr("type"))).or_else(|| all().find(|(_, p)| kind(p) == kind(ph))).map(|(s, _)| s)
}

fn tree(part: &Node) -> Option<&Node> {
    part.kids.first()?.at(&["cSld", "spTree"])
}

impl Deck {
    fn part(&mut self, file: &str) -> Option<Part> {
        let x = self.zip.read(file)?;
        Some(Part { node: Node::parse(&x), rels: relations(&mut self.zip, file) })
    }

    fn theme(&mut self, file: &str) -> Option<Rc<Theme>> {
        if let Some(t) = self.themes.get(file) {
            return Some(t.clone());
        }
        let part = self.part(file)?;
        let theme = part.rels.values().find(|r| r.0 == "theme").map(|r| r.1.clone()).and_then(|f| self.zip.read(&f)).map(|x| Node::parse(&x));
        let mut colors = Colors::new(theme.as_ref());
        if let Some(map) = part.node.at(&["sldMaster", "clrMap"]) {
            colors.remap(map);
        }
        let font = |which: &str| theme.as_ref().and_then(|t| t.find(which)).and_then(|f| f.kid("latin")).and_then(|l| l.attr("typeface")).unwrap_or("").to_string();
        let backs = theme.as_ref().and_then(|t| t.find("bgFillStyleLst")).map(|l| l.kids.clone()).unwrap_or_default();
        let t = Rc::new(Theme { fonts: (font("majorFont"), font("minorFont")), part, colors, backs });
        self.themes.insert(file.to_string(), t.clone());
        Some(t)
    }

    fn layout(&mut self, file: &str) -> Option<Rc<(Part, Rc<Theme>)>> {
        if let Some(l) = self.layouts.get(file) {
            return Some(l.clone());
        }
        let part = self.part(file)?;
        let master = part.rels.values().find(|r| r.0 == "slideMaster")?.1.clone();
        let l = Rc::new((part, self.theme(&master)?));
        self.layouts.insert(file.to_string(), l.clone());
        Some(l)
    }

    /// Draws a slide. False for one hidden from the show.
    fn slide(&mut self, file: &str, number: usize, page: &mut Page) -> bool {
        let Some(slide) = self.part(file) else { return true };
        let Some(root) = slide.node.kids.first() else { return true };
        if matches!(root.attr("show"), Some("0" | "false")) {
            return false;
        }
        let Some(layout) = slide.rels.values().find(|r| r.0 == "slideLayout").map(|r| r.1.clone()).and_then(|f| self.layout(&f)) else { return true };
        let (layout, theme) = (&layout.0, &layout.1);
        let top = layout.node.kids.first();
        let colors_of = |n: Option<&Node>| {
            let mut c = theme.colors.clone();
            for part in [top, n].into_iter().flatten() {
                if let Some(m) = part.at(&["clrMapOvr", "overrideClrMapping"]) {
                    c.remap(m);
                }
            }
            c
        };
        let colors = colors_of(Some(root));
        // The background: its own, the layout's, the master's.
        let master = theme.part.node.kids.first();
        for (node, rels) in [(Some(root), &slide.rels), (top, &layout.rels), (master, &theme.part.rels)] {
            if let Some(bg) = node.and_then(|n| n.at(&["cSld", "bg"])) {
                self.background(bg, theme, &colors, rels, page);
                break;
            }
        }
        // The master's own shapes, the layout's, then the slide's.
        let shows = |n: Option<&Node>| !n.is_some_and(|n| matches!(n.attr("showMasterSp"), Some("0" | "false")));
        let mut under = Vec::new();
        if shows(Some(root)) {
            if shows(top) {
                under.push((&theme.part, &theme.part.rels));
            }
            under.push((layout, &layout.rels));
        }
        for (part, rels) in under {
            let around = Around { theme, colors: colors_of(None), rels, layout: None, own: false, number };
            for s in tree(&part.node).into_iter().flat_map(|t| &t.kids).filter(|s| placeholder(s).is_none()) {
                self.thing(s, &around, None, &mut page.items);
            }
        }
        let around = Around { theme, colors, rels: &slide.rels, layout: tree(&layout.node), own: true, number };
        for s in tree(&slide.node).into_iter().flat_map(|t| &t.kids) {
            self.thing(s, &around, None, &mut page.items);
        }
        true
    }

    fn background(&mut self, bg: &Node, theme: &Theme, colors: &Colors, rels: &Rels, page: &mut Page) {
        let (fill, ph) = if let Some(r) = bg.kid("bgRef") {
            let i = r.num("idx").unwrap_or(0.) as usize;
            (theme.backs.get(i.saturating_sub(1001)), colors.inside(r, None))
        } else {
            (bg.kid("bgPr").and_then(|p| p.kids.first()), None)
        };
        let Some(fill) = fill else { return };
        let (w, h) = (page.w, page.h);
        if &*fill.name == "blipFill" {
            if let Some((path, ..)) = fill.at(&["blip"]).and_then(|b| b.attr("r:embed")).and_then(|id| rels.get(id)).and_then(|t| self.media.picture(&mut self.zip, &t.1)) {
                page.items.push(Item::Image { x: 0., y: 0., w, h, path, crop: crop(fill) });
            }
            return;
        }
        match colors.paint(fill, ph) {
            Some(Some(Paint::Solid(color, 1.))) => page.items.push(Item::Fill { x: 0., y: 0., w, h, color }),
            Some(Some(paint)) => page.items.push(Item::Shape { x: 0., y: 0., shape: Arc::new(Shape { cmds: crate::shapes::rect(0., 0., w, h), fill: Some(paint), stroke: None }) }),
            _ => {}
        }
    }

    /// A shape, a picture, a table, a group of them. `group`: the frame around it, and the one it is
    /// measured in.
    fn thing(&mut self, n: &Node, around: &Around, group: Option<&(Frame, Frame)>, out: &mut Vec<Item>) {
        if n.kids.iter().find(|k| k.name.starts_with("nv")).and_then(|k| k.kid("cNvPr")).is_some_and(|c| matches!(c.attr("hidden"), Some("1" | "true"))) {
            return;
        }
        let placed = |f: Frame| group.map_or(f, |(g, inside)| f.within(g, inside));
        match &*n.name {
            "grpSp" => {
                let Some((own, inside)) = group_frame(n.kid("grpSpPr")) else {
                    n.kids.iter().for_each(|k| self.thing(k, around, group, out));
                    return;
                };
                let g = (placed(own), inside);
                n.kids.iter().for_each(|k| self.thing(k, around, Some(&g), out));
            }
            "sp" | "cxnSp" | "pic" => self.shape(n, around, &placed, out),
            "graphicFrame" => {
                let ph = placeholder(n);
                let on = ph.and_then(|p| same_place(around.layout, p, false));
                let Some(f) = n.kid("xfrm").and_then(Frame::read).or_else(|| on.and_then(|l| l.at(&["spPr", "xfrm"])).and_then(Frame::read)).map(placed) else { return };
                let Some(data) = n.at(&["graphic", "graphicData"]) else { return };
                if let Some(t) = data.kid("tbl") {
                    self.table(t, f, around, out);
                } else if let Some(id) = data.kid("chart").and_then(|c| c.attr("r:id")) {
                    let Some(x) = around.rels.get(id).and_then(|t| self.zip.read(&t.1)) else { return };
                    for mut i in crate::charts::draw(&Node::parse(&x), f.w, f.h, &self.fonts, &around.theme.fonts.1, &around.colors) {
                        i.shift(f.x, f.y);
                        out.push(i);
                    }
                } else if let Some(d) = data.kid("relIds") {
                    self.diagram(d, f, around, out);
                }
            }
            _ => {}
        }
    }

    /// A diagram (SmartArt): PowerPoint keeps it drawn too, as plain shapes.
    fn diagram(&mut self, d: &Node, f: Frame, around: &Around, out: &mut Vec<Item>) {
        let data = d.attr("r:dm").and_then(|id| around.rels.get(id)).and_then(|t| self.zip.read(&t.1)).map(|x| Node::parse(&x));
        let id = data.as_ref().and_then(|d| d.find("dataModelExt")).and_then(|e| e.attr("relId"));
        let file = id.and_then(|id| around.rels.get(id)).or_else(|| around.rels.values().find(|r| r.0 == "diagramDrawing")).map(|r| r.1.clone());
        let Some(part) = file.and_then(|f| self.part(&f)) else { return };
        let inner = Around { theme: around.theme, colors: around.colors.clone(), rels: &part.rels, layout: None, own: around.own, number: around.number };
        let group = (f, Frame { x: 0., y: 0., ..f });
        for s in part.node.find("spTree").into_iter().flat_map(|t| &t.kids) {
            self.thing(s, &inner, Some(&group), out);
        }
    }

    fn shape(&mut self, n: &Node, around: &Around, placed: &dyn Fn(Frame) -> Frame, out: &mut Vec<Item>) {
        let ph = placeholder(n);
        let on_layout = ph.and_then(|p| same_place(around.layout, p, false));
        let master = tree(&around.theme.part.node);
        // The master's box is found by what the layout's one is.
        let on_master = ph.and_then(|p| same_place(master, on_layout.and_then(placeholder).unwrap_or(p), true));
        let props = n.kid("spPr");
        let chain = [Some(n), on_layout, on_master];
        let Some(f) = chain.iter().flatten().find_map(|s| s.at(&["spPr", "xfrm"]).and_then(Frame::read)).map(placed) else { return };
        let empty = Node::default();
        let props = props.unwrap_or(&empty);
        // A picture, or a shape filled with one.
        let picture = n.kid("blipFill").or(props.kid("blipFill"));
        if let Some(fill) = picture
            && let Some(id) = fill.kid("blip").and_then(|b| b.attr("r:embed"))
            && let Some((path, ..)) = around.rels.get(id).map(|t| t.1.clone()).and_then(|t| self.media.picture(&mut self.zip, &t))
        {
            out.push(Item::Image { x: f.x, y: f.y, w: f.w, h: f.h, path, crop: crop(fill) });
        }
        // What fill, line and form it doesn't say come from its placeholder's.
        let mut whole = props.clone();
        for from in [on_layout, on_master].into_iter().flatten().filter_map(|s| s.kid("spPr")) {
            let has = |names: &[&str], w: &Node| w.kids.iter().any(|k| names.contains(&&*k.name));
            let fills = ["noFill", "solidFill", "gradFill", "blipFill", "pattFill", "grpFill"];
            for k in &from.kids {
                let set: &[&str] = match &*k.name {
                    "ln" => &["ln"],
                    "prstGeom" | "custGeom" => &["prstGeom", "custGeom"],
                    k if fills.contains(&k) => &fills,
                    _ => continue,
                };
                if !has(set, &whole) {
                    whole.kids.push(k.clone());
                }
            }
        }
        let style = n.kid("style");
        if picture.is_none() || whole.kid("ln").is_some() {
            if picture.is_some() {
                whole.kids.retain(|k| !k.name.ends_with("Fill"));
                whole.kids.push(Node { name: "noFill".into(), ..Default::default() });
            }
            for s in crate::shapes::read(&whole, style, &f, &around.colors) {
                out.push(Item::Shape { x: f.x, y: f.y, shape: Arc::new(s) });
            }
        }

        let Some(body) = n.kid("txBody") else { return };
        // Where its look comes from, the nearest first.
        let kind = ph.map(|p| on_layout.and_then(placeholder).and_then(|l| l.attr("type")).or(p.attr("type")).unwrap_or("obj"));
        let styles = around.theme.part.node.kids.first().and_then(|m| m.kid("txStyles"));
        let named = styles.and_then(|s| {
            s.kid(match kind {
                Some("title" | "ctrTitle") => "titleStyle",
                Some("body" | "subTitle" | "obj" | "tbl" | "chart" | "dgm" | "pic" | "media" | "clipArt") => "bodyStyle",
                _ => "otherStyle",
            })
        });
        let defaults = self.defaults.clone();
        let mut lists: Vec<&Node> = chain.iter().flatten().filter_map(|s| s.at(&["txBody", "lstStyle"])).collect();
        lists.extend(named);
        lists.extend(defaults.as_deref());
        let mut room = Room::default();
        for b in chain.iter().flatten().filter_map(|s| s.at(&["txBody", "bodyPr"])) {
            let r = body_room(b);
            for i in 0..4 {
                room.insets[i] = room.insets[i].or(r.insets[i]);
            }
            fill_in!(room, r, stand, nowrap, fit);
        }
        // The style's color for text on it.
        let ink = style.and_then(|s| s.kid("fontRef")).and_then(|r| around.colors.inside(r, None)).map(|c| c.0);
        // A diagram's text has a frame of its own. A shape on its side: the text stays upright, in the
        // room the turned shape covers.
        let mut at = f;
        if let Some(t) = n.kid("txXfrm").and_then(Frame::read).map(placed) {
            at = t;
        } else if (f.turn.rem_euclid(180.) - 90.).abs() < 45. {
            at = Frame { x: f.x + (f.w - f.h) / 2., y: f.y + (f.h - f.w) / 2., w: f.h, h: f.w, ..f };
        }
        self.text(body, &lists, &room, ink, at, around, out);
    }

    /// The text of a box, laid in it.
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, body: &Node, lists: &[&Node], room: &Room, ink: Option<u32>, f: Frame, around: &Around, out: &mut Vec<Item>) {
        let inset = |i: usize, or: f32| room.insets[i].unwrap_or(or);
        let (l, t, r, b) = (inset(0, 7.2), inset(1, 3.6), inset(2, 7.2), inset(3, 3.6));
        let width = (f.w - l - r).max(4.);
        let high = f.h - t - b;
        let first = self.line;
        let (mut scale, tight) = room.fit.unwrap_or((1., 0.));
        let (mut lines, mut total);
        loop {
            self.line = first;
            (lines, total) = self.paragraphs(body, lists, ink, width, scale, tight, room.nowrap == Some(true), around);
            // Fonts that stand in for the file's own can be wider: made to fit again.
            if room.fit.is_none() || total <= high + 1. || scale < 0.3 {
                break;
            }
            scale *= 0.96;
        }
        let y = f.y + t + match room.stand {
            Some(1) => (high - total) / 2.,
            Some(2) => high - total,
            _ => 0.,
        };
        for (at, items) in lines {
            for mut i in items {
                i.shift(f.x + l, y + at);
                out.push(i);
            }
        }
    }

    /// Paragraphs one under another: each line's items and how far down it is, and the whole height.
    #[allow(clippy::too_many_arguments)]
    fn paragraphs(&mut self, body: &Node, lists: &[&Node], ink: Option<u32>, width: f32, scale: f32, tight: f32, nowrap: bool, around: &Around) -> (Vec<(f32, Vec<Item>)>, f32) {
        let mut out = Vec::new();
        let mut y = 0f32;
        let mut counts: HashMap<usize, usize> = HashMap::new();
        for (pi, p) in body.all("p").enumerate() {
            let ppr = p.kid("pPr");
            let level = ppr.and_then(|p| p.num("lvl")).unwrap_or(0.) as usize;
            let mut look = ppr.map(|n| para_look(n, around)).unwrap_or_default();
            // A paragraph's own run look isn't its runs'.
            look.run = RunLook::default();
            let name = format!("lvl{}pPr", level + 1);
            for l in lists {
                for n in [l.kid(&name), l.kid("defPPr")].into_iter().flatten() {
                    look.under(&para_look(n, around));
                }
            }
            if let Some(c) = ink {
                // Stronger than the master's, weaker than its own.
                let own = lists.first().and_then(|l| l.kid(&name)).and_then(|n| para_look(n, around).run.color);
                look.run.color = own.or(Some(c));
            }
            let base = look.run.clone();
            let size = base.size.unwrap_or(18.);
            let drawn = |r: &RunLook| Look {
                font: r.font.clone().filter(|f| !f.is_empty()).unwrap_or_else(|| around.theme.fonts.1.clone()).into(),
                size: r.size.unwrap_or(18.) * scale,
                bold: r.bold.unwrap_or(false),
                italic: r.italic.unwrap_or(false),
                underline: r.underline.unwrap_or(false),
                strike: r.strike.unwrap_or(false),
                color: r.color.unwrap_or_else(|| around.colors.named("tx1").unwrap_or(0)),
                back: None,
                raise: r.raise.unwrap_or(0),
            };
            let mut rich = Rich::default();
            let runs: Vec<(&Node, RunLook)> = p
                .kids
                .iter()
                .filter(|k| matches!(&*k.name, "r" | "br" | "fld"))
                .map(|k| {
                    let mut r = k.kid("rPr").map(|n| run_look(n, around)).unwrap_or_default();
                    r.under(&base);
                    (k, r)
                })
                .collect();
            let has_text = runs.iter().any(|r| &*r.0.name != "br");
            if has_text {
                let start = &runs[0].1;
                let mark = match look.mark.clone().unwrap_or(Mark::None) {
                    Mark::None => {
                        counts.retain(|l, _| *l < level);
                        None
                    }
                    Mark::Char(c) => {
                        counts.retain(|l, _| *l < level);
                        Some(bullet(&c, look.mark_font.as_deref().unwrap_or("")))
                    }
                    Mark::Number(kind, from) => {
                        counts.retain(|l, _| *l <= level);
                        let n = counts.entry(level).and_modify(|n| *n += 1).or_insert(from);
                        let format = match kind.as_str() {
                            k if k.starts_with("alphaLc") => "lowerLetter",
                            k if k.starts_with("alphaUc") => "upperLetter",
                            k if k.starts_with("romanLc") => "lowerRoman",
                            k if k.starts_with("romanUc") => "upperRoman",
                            _ => "decimal",
                        };
                        let n = numbered(*n, format);
                        Some(if kind.ends_with("ParenBoth") { format!("({n})") } else if kind.ends_with("ParenR") { format!("{n})") } else if kind.ends_with("Plain") { n } else { format!("{n}.") })
                    }
                };
                if let Some(m) = mark {
                    let mut l = drawn(start);
                    (l.underline, l.strike, l.raise) = (false, false, 0);
                    l.color = look.mark_color.unwrap_or(l.color);
                    l.size *= look.mark_size.unwrap_or(1.);
                    let hangs = look.first.unwrap_or(0.) < 0.;
                    rich.push(&format!("{m}{}", if hangs { "\t" } else { " " }), &Arc::new(l));
                    rich.label = rich.text.len();
                }
            }
            for (k, r) in &runs {
                let l = Arc::new(drawn(r));
                match &*k.name {
                    "br" => rich.push(&BREAK.to_string(), &l),
                    _ => {
                        let text = k.kid("t").map_or("", |t| t.text.as_str());
                        let text = if k.attr("type") == Some("slidenum") { around.number.to_string() } else { text.replace('\n', " ") };
                        rich.push(&if r.caps == Some(true) { text.to_uppercase() } else { text }, &l);
                    }
                }
            }
            let mut end = p.kid("endParaRPr").map(|n| run_look(n, around)).unwrap_or_default();
            end.under(&base);
            let end = drawn(&end);
            let space = |v: Option<f32>| match v {
                Some(v) if v < 0. => -v * size * scale * 1.2,
                Some(v) => v * scale,
                None => 0.,
            };
            if pi > 0 {
                y += space(look.before);
            }
            let spacing = match look.line {
                Some(Spacing::Times(k)) => Spacing::Times((k - tight).max(0.5)),
                Some(s) => s,
                None => Spacing::Times(1. - tight),
            };
            let style = Lines { align: look.align.unwrap_or(0), left: look.left.unwrap_or(0.), right: 0., first: look.first.unwrap_or(0.), spacing, tabs: look.tabs.clone().unwrap_or_default(), tab: 72., nowrap, around: 0. };
            self.line += 1;
            let mut read = Reading { line: self.line, piece: 0, join: "", aside: !around.own };
            for line in Breaker::new(&self.fonts, &rich, &style, &end).rest(width, &mut read) {
                let mut items = line.items;
                // Text wider than its box, in the middle of it: over both sides.
                let over = line.w - width;
                if nowrap && over > 0. && style.align > 0 {
                    items.iter_mut().for_each(|i| i.shift(if style.align == 2 { -over } else { -over / 2. }, 0.));
                }
                out.push((y, items));
                y += line.h;
            }
            y += space(look.after);
        }
        (out, y)
    }

    fn table(&mut self, t: &Node, f: Frame, around: &Around, out: &mut Vec<Item>) {
        let pr = t.kid("tblPr");
        let on = |k: &str| pr.and_then(|p| p.attr(k)).is_some_and(|v| v == "1" || v == "true");
        let id = pr.and_then(|p| p.kid("tableStyleId")).map(|i| i.text.trim().to_string());
        let tables = self.tables.take();
        let style = id.as_ref().and_then(|id| tables.as_ref()?.kids.first()?.all("tblStyle").find(|s| s.attr("styleId") == Some(id)));
        // The usual style, which files needn't write out.
        let usual = style.is_none() && id.as_deref() == Some("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}");
        let cols: Vec<f32> = t.kid("tblGrid").into_iter().flat_map(|g| g.all("gridCol")).map(|c| emu(c.num("w").unwrap_or(0.))).collect();
        let k = if cols.iter().sum::<f32>() > 0. { f.w / cols.iter().sum::<f32>() } else { 1. };
        let cols: Vec<f32> = cols.iter().map(|c| c * k).collect();
        let rows: Vec<&Node> = t.all("tr").collect();
        let count = rows.len();
        struct Made {
            x: f32,
            w: f32,
            row: usize,
            down: usize,
            text: Vec<(f32, Vec<Item>)>,
            high: f32,
            insets: [f32; 4],
            stand: u8,
            fill: Option<Paint>,
            lines: [Option<(u32, f32)>; 4],
        }
        let mut heights: Vec<f32> = rows.iter().map(|r| emu(r.num("h").unwrap_or(0.))).collect();
        let mut cells: Vec<Made> = Vec::new();
        let defaults = self.defaults.clone();
        for (ri, r) in rows.iter().enumerate() {
            let line = self.line + 1;
            let mut in_row = 0;
            for (ci, c) in r.all("tc").enumerate() {
                let yes = |k: &str| matches!(c.attr(k), Some("1" | "true"));
                if yes("hMerge") || yes("vMerge") {
                    continue;
                }
                let span = c.num("gridSpan").unwrap_or(1.).max(1.) as usize;
                let down = c.num("rowSpan").unwrap_or(1.).max(1.) as usize;
                let tcpr = c.kid("tcPr");
                // The parts of the style the cell is in, the strongest first.
                let mut parts: Vec<&str> = Vec::new();
                let (first_row, last_row) = (on("firstRow") && ri == 0, on("lastRow") && ri + 1 == count);
                let (first_col, last_col) = (on("firstCol") && ci == 0, on("lastCol") && ci + span >= cols.len());
                for (yes, n) in [(first_row, "firstRow"), (last_row, "lastRow"), (first_col, "firstCol"), (last_col, "lastCol")] {
                    if yes {
                        parts.push(n);
                    }
                }
                let band = (ri + 1 - on("firstRow") as usize) % 2;
                if on("bandRow") && !first_row && !last_row {
                    parts.push(if band == 1 { "band1H" } else { "band2H" });
                }
                if on("bandCol") && !first_col && !last_col {
                    parts.push(if (ci + 1 - on("firstCol") as usize) % 2 == 1 { "band1V" } else { "band2V" });
                }
                parts.push("wholeTbl");
                let styled: Vec<&Node> = parts.iter().filter_map(|p| style?.kid(p)).collect();
                let strong = first_row || last_row || first_col || last_col;
                let colors = &around.colors;
                let accent = colors.named("accent1").unwrap_or(0x4472C4);
                let mixed = |share: f32| [16, 8, 0].iter().fold(0, |m, s| m | (((accent >> s & 0xFF) as f32 * share + 255. * (1. - share)) as u32) << s);
                let fill = tcpr
                    .and_then(|p| colors.fill(p, None))
                    .or_else(|| styled.iter().find_map(|s| s.at(&["tcStyle", "fill"]).and_then(|f| colors.fill(f, None)).or_else(|| s.at(&["tcStyle", "fillRef"]).and_then(|r| colors.inside(r, None)).map(|(c, a)| Some(Paint::Solid(c, a))))))
                    .unwrap_or_else(|| usual.then(|| Paint::Solid(if strong { accent } else if on("bandRow") && band == 1 { mixed(0.4) } else { mixed(0.2) }, 1.)));
                let edge = |own: &str, side: &str, inner: &str, outside: bool| -> Option<(u32, f32)> {
                    let read = |l: &Node| match colors.fill(l, None) {
                        Some(Some(Paint::Solid(c, _))) => Some(Some((c, l.num("w").map_or(1., emu)))),
                        Some(None) => Some(None),
                        _ => None,
                    };
                    if let Some(l) = tcpr.and_then(|p| p.kid(own)).and_then(read) {
                        return l;
                    }
                    let name = if outside { side } else { inner };
                    styled
                        .iter()
                        .find_map(|s| {
                            let b = s.at(&["tcStyle", "tcBdr"])?;
                            let e = b.kid(name).or_else(|| b.kid(side))?;
                            e.kid("ln").and_then(read).or_else(|| e.kid("lnRef").and_then(|r| colors.inside(r, None)).map(|c| Some((c.0, 1.))))
                        })
                        .unwrap_or(usual.then_some((0xFFFFFF, 1.)))
                };
                let lines = [edge("lnL", "left", "insideV", ci == 0), edge("lnT", "top", "insideH", ri == 0), edge("lnR", "right", "insideV", ci + span >= cols.len()), edge("lnB", "bottom", "insideH", ri + down >= count)];
                let mut ink = styled.iter().find_map(|s| colors.inside(s.kid("tcTxStyle")?, None)).map(|c| c.0);
                let mut bold = styled.iter().any(|s| s.kid("tcTxStyle").is_some_and(|t| t.attr("b") == Some("on")));
                if usual && strong {
                    (ink, bold) = (Some(colors.named("bg1").unwrap_or(0xFFFFFF)), true);
                }
                // Bold from the style, as a list style under the cell's own.
                let heavy = Node::parse(format!("<l>{}</l>", (1..=9).map(|i| format!("<lvl{i}pPr><defRPr b=\"1\"/></lvl{i}pPr>")).collect::<String>()).as_bytes());
                let mut lists: Vec<&Node> = c.at(&["txBody", "lstStyle"]).into_iter().collect();
                if bold {
                    lists.extend(heavy.kids.first());
                }
                lists.extend(defaults.as_deref());
                let inset = |k: &str, or: f32| tcpr.and_then(|p| p.num(k)).map_or(or, emu);
                let insets = [inset("marL", 7.2), inset("marT", 3.6), inset("marR", 7.2), inset("marB", 3.6)];
                let x = cols[..ci.min(cols.len())].iter().sum::<f32>();
                let w = cols[ci.min(cols.len())..(ci + span).min(cols.len())].iter().sum::<f32>();
                let (mut text, high) = c.kid("txBody").map(|b| self.paragraphs(b, &lists, ink, (w - insets[0] - insets[2]).max(4.), 1., 0., false, around)).unwrap_or_default();
                // A row reads as one line, its cells apart.
                for (li, i) in text.iter_mut().enumerate().flat_map(|(li, l)| l.1.iter_mut().map(move |i| (li, i))) {
                    if let Item::Text(t) = i
                        && t.order.is_some()
                    {
                        t.order = Some((line, in_row));
                        t.join = if in_row == 0 { "" } else if li == 0 || t.join == "\t" { "\t" } else { " " };
                        in_row += 1;
                    }
                }
                if down == 1 {
                    heights[ri] = heights[ri].max(high + insets[1] + insets[3]);
                }
                let stand = match tcpr.and_then(|p| p.attr("anchor")) {
                    Some("ctr") => 1,
                    Some("b") => 2,
                    _ => 0,
                };
                cells.push(Made { x, w, row: ri, down, text, high, insets, stand, fill, lines });
            }
        }
        self.tables = tables;
        let top = |r: usize| heights[..r.min(count)].iter().sum::<f32>();
        for c in &mut cells {
            let (x, y) = (f.x + c.x, f.y + top(c.row));
            let h = top(c.row + c.down) - top(c.row);
            if let Some(p) = c.fill.take() {
                out.push(match p {
                    Paint::Solid(color, 1.) => Item::Fill { x, y, w: c.w, h, color },
                    p => Item::Shape { x, y, shape: Arc::new(Shape { cmds: crate::shapes::rect(0., 0., c.w, h), fill: Some(p), stroke: None }) },
                });
            }
        }
        for c in cells {
            let (x, y) = (f.x + c.x, f.y + top(c.row));
            let h = top(c.row + c.down) - top(c.row);
            let free = h - c.insets[1] - c.insets[3] - c.high;
            let ty = y + c.insets[1] + [0., free / 2., free][c.stand as usize].max(0.);
            for (at, items) in c.text {
                for mut i in items {
                    i.shift(x + c.insets[0], ty + at);
                    out.push(i);
                }
            }
            for (i, l) in c.lines.into_iter().enumerate() {
                let Some((color, lw)) = l else { continue };
                let half = lw / 2.;
                out.push(match i {
                    0 => Item::Fill { x: x - half, y, w: lw, h, color },
                    1 => Item::Fill { x, y: y - half, w: c.w, h: lw, color },
                    2 => Item::Fill { x: x + c.w - half, y, w: lw, h, color },
                    _ => Item::Fill { x, y: y + h - half, w: c.w, h: lw, color },
                });
            }
        }
    }
}

fn body_room(b: &Node) -> Room {
    let inset = |k| b.num(k).map(emu);
    Room {
        insets: [inset("lIns"), inset("tIns"), inset("rIns"), inset("bIns")],
        stand: b.attr("anchor").map(|a| match a {
            "ctr" => 1,
            "b" => 2,
            _ => 0,
        }),
        nowrap: b.attr("wrap").map(|w| w == "none"),
        fit: b.kid("normAutofit").map(|f| (f.num("fontScale").map_or(1., |v| v / 100_000.), f.num("lnSpcReduction").unwrap_or(0.) / 100_000.)),
    }
}

fn run_look(n: &Node, around: &Around) -> RunLook {
    let yes = |k: &str| n.attr(k).map(|v| v == "1" || v == "true");
    let link = n.kid("hlinkClick").filter(|h| h.attr("r:id").is_some_and(|i| !i.is_empty()));
    RunLook {
        size: n.num("sz").map(|v| v / 100.),
        bold: yes("b"),
        italic: yes("i"),
        underline: n.attr("u").map(|v| v != "none").or(link.map(|_| true)),
        strike: n.attr("strike").map(|v| v != "noStrike"),
        color: link.and_then(|_| around.colors.named("hlink")).or_else(|| match around.colors.fill(n, None) {
            Some(Some(Paint::Solid(c, _))) => Some(c),
            Some(Some(Paint::Gradient(s, _))) => s.first().map(|s| s.1),
            _ => None,
        }),
        font: n.kid("latin").and_then(|l| l.attr("typeface")).map(|f| match f {
            f if f.starts_with("+mj") => around.theme.fonts.0.clone(),
            f if f.starts_with("+mn") => around.theme.fonts.1.clone(),
            f => f.to_string(),
        }),
        raise: n.num("baseline").map(|b| if b > 0. { 1 } else if b < 0. { -1 } else { 0 }),
        caps: n.attr("cap").map(|c| c != "none"),
    }
}

fn para_look(n: &Node, around: &Around) -> ParaLook {
    let space = |k: &str| {
        let s = n.kid(k)?;
        s.kid("spcPts").and_then(|p| p.num("val")).map(|v| v / 100.).or_else(|| s.kid("spcPct").and_then(|p| p.num("val")).map(|v| -v / 100_000.))
    };
    ParaLook {
        align: n.attr("algn").map(|a| match a {
            "ctr" => 1,
            "r" => 2,
            "just" | "dist" => 3,
            _ => 0,
        }),
        left: n.num("marL").map(emu),
        first: n.num("indent").map(emu),
        line: space("lnSpc").map(|v| if v < 0. { Spacing::Times(-v) } else { Spacing::Exactly(v) }),
        before: space("spcBef"),
        after: space("spcAft"),
        mark: n.kids.iter().find_map(|k| match &*k.name {
            "buNone" => Some(Mark::None),
            "buChar" => Some(Mark::Char(k.attr("char").unwrap_or("•").to_string())),
            "buAutoNum" => Some(Mark::Number(k.attr("type").unwrap_or("").to_string(), k.num("startAt").unwrap_or(1.) as usize)),
            "buBlip" => Some(Mark::Char("•".into())),
            _ => None,
        }),
        mark_font: n.kid("buFont").and_then(|f| f.attr("typeface")).map(String::from),
        mark_color: n.kid("buClr").and_then(|c| around.colors.inside(c, None)).map(|c| c.0),
        mark_size: n.kid("buSzPct").and_then(|s| s.num("val")).map(|v| v / 100_000.),
        tabs: n.kid("tabLst").map(|t| {
            t.all("tab")
                .map(|t| crate::pages::Tab {
                    at: emu(t.num("pos").unwrap_or(0.)),
                    kind: match t.attr("algn") {
                        Some("ctr") => crate::pages::Stop::Center,
                        Some("r" | "dec") => crate::pages::Stop::Right,
                        _ => crate::pages::Stop::Left,
                    },
                    fill: None,
                })
                .collect()
        }),
        run: n.kid("defRPr").map(|r| run_look(r, around)).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(name: &str, slide: &str, more: &[(&str, &str)]) -> Pages {
        let p = std::env::temp_dir().join(format!("oskl-deck-{name}-{}.pptx", std::process::id()));
        let rels = |l: &[(&str, &str, &str)]| format!("<Relationships>{}</Relationships>", l.iter().map(|(i, t, f)| format!(r#"<Relationship Id="{i}" Type="x/{t}" Target="{f}"/>"#)).collect::<String>());
        let tree = |s: &str| format!("<p:cSld><p:spTree>{s}</p:spTree></p:cSld>");
        let master = format!(
            r#"<p:sldMaster>{}<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2"/><p:txStyles><p:titleStyle><a:lvl1pPr algn="ctr"><a:defRPr sz="4400"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></a:defRPr></a:lvl1pPr></p:titleStyle><p:bodyStyle><a:lvl1pPr marL="228600" indent="-228600"><a:buChar char="•"/><a:defRPr sz="2800"/></a:lvl1pPr></p:bodyStyle></p:txStyles></p:sldMaster>"#,
            tree(r#"<p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="1270000" y="0"/><a:ext cx="6350000" cy="1270000"/></a:xfrm></p:spPr><p:txBody><a:bodyPr lIns="0" rIns="0"/></p:txBody></p:sp>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="1270000" y="1905000"/><a:ext cx="6350000" cy="2540000"/></a:xfrm></p:spPr></p:sp>"#)
        );
        let layout = format!("<p:sldLayout>{}</p:sldLayout>", tree(r#"<p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>"#));
        let slide = format!("<p:sld>{}</p:sld>", tree(slide));
        let (main, r1, r2, r3) = (rels(&[("m", "slideMaster", "slideMasters/m.xml"), ("a", "slide", "slides/a.xml"), ("b", "slide", "slides/b.xml")]), rels(&[("l", "slideLayout", "../slideLayouts/l.xml")]), rels(&[("m", "slideMaster", "../slideMasters/m.xml")]), rels(&[("t", "theme", "../theme/t.xml")]));
        let mut files = vec![
            ("ppt/presentation.xml", r#"<p:presentation><p:sldIdLst><p:sldId r:id="a"/><p:sldId r:id="b"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#),
            ("ppt/_rels/presentation.xml.rels", main.as_str()),
            ("ppt/slides/a.xml", slide.as_str()),
            ("ppt/slides/_rels/a.xml.rels", r1.as_str()),
            ("ppt/slides/b.xml", r#"<p:sld show="0"/>"#),
            ("ppt/slideLayouts/l.xml", layout.as_str()),
            ("ppt/slideLayouts/_rels/l.xml.rels", r2.as_str()),
            ("ppt/slideMasters/m.xml", master.as_str()),
            ("ppt/slideMasters/_rels/m.xml.rels", r3.as_str()),
            ("ppt/theme/t.xml", r#"<a:theme><a:clrScheme><a:dk1><a:srgbClr val="000000"/></a:dk1><a:accent1><a:srgbClr val="FF0000"/></a:accent1></a:clrScheme></a:theme>"#),
        ];
        files.extend_from_slice(more);
        crate::office::tests::zip(&p, &files);
        let d = read(&p, crate::pages::test_text()).unwrap();
        std::fs::remove_file(p).ok();
        d
    }

    fn texts(d: &Pages) -> Vec<&crate::pages::Text> {
        d.pages[0].items.iter().filter_map(|i| if let Item::Text(t) = i { Some(t) } else { None }).collect()
    }

    #[test]
    fn slides_take_places_and_looks_from_their_master() {
        let d = deck(
            "looks",
            r#"<p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>Hello</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:nvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:rPr sz="1200"/><a:t>First</a:t></a:r></a:p><a:p><a:pPr><a:buAutoNum type="arabicParenR"/></a:pPr><a:r><a:t>Second</a:t></a:r></a:p></p:txBody></p:sp>
            <p:grpSp><p:grpSpPr><a:xfrm><a:off x="1270000" y="1270000"/><a:ext cx="1270000" cy="1270000"/><a:chOff x="0" y="0"/><a:chExt cx="2540000" cy="2540000"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr/><p:spPr><a:xfrm><a:off x="1270000" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm><a:prstGeom prst="rect"/><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></p:spPr></p:sp></p:grpSp>"#,
            &[],
        );
        assert_eq!((d.pages.len(), d.slides, d.pages[0].w, d.pages[0].h), (1, true, 720., 405.), "the hidden slide isn't there");
        let t = texts(&d);
        let read: Vec<&str> = t.iter().map(|t| t.text.as_ref()).collect();
        assert_eq!(read, ["Hello", "•", "First", "1)", "Second"]);
        assert!(t[0].x > 250. && t[0].x < 350. && t[0].size > if cfg!(target_os = "macos") { 38. } else { 34. }, "the title, in the middle of its place: {} {}", t[0].x, t[0].size);
        let red = gpui::Rgba::from(t[0].runs[0].color);
        assert!(red.r > 0.95 && red.g < 0.05);
        assert!(t[1].y >= 150. && (t[2].size - 12.).abs() < if cfg!(target_os = "macos") { 1. } else { 2.5 } && t[4].size > if cfg!(target_os = "macos") { 24. } else { 20. }, "the body under it");
        assert!((t[2].x - (100. + 7.2 + 18.)).abs() < 0.1, "text hangs beside its bullet: {}", t[2].x);
        // A shape in a group, half as big as the group measures it.
        let Some(Item::Shape { x, y, shape }) = d.pages[0].items.iter().find(|i| matches!(i, Item::Shape { .. })) else { panic!() };
        assert_eq!((*x, *y, &shape.fill), (150., 100., &Some(Paint::Solid(0xFF0000, 1.))));
        assert_eq!(shape.cmds[2], crate::pages::Cmd::Line(50., 50.));
    }

    #[test]
    fn tables_and_charts_are_drawn() {
        let cell = |t: &str| format!("<a:tc><a:txBody><a:p><a:r><a:t>{t}</a:t></a:r></a:p></a:txBody></a:tc>");
        let frame = |c: &str| format!(r#"<p:graphicFrame><p:xfrm><a:off x="0" y="0"/><a:ext cx="5080000" cy="2540000"/></p:xfrm><a:graphic><a:graphicData>{c}</a:graphicData></a:graphic></p:graphicFrame>"#);
        let table = format!(r#"<a:tbl><a:tblPr firstRow="1"/><a:tblGrid><a:gridCol w="2540000"/><a:gridCol w="2540000"/></a:tblGrid><a:tr h="254000">{}{}</a:tr><a:tr h="254000">{}{}</a:tr></a:tbl>"#, cell("Title"), cell("Copies"), cell("Lamps"), cell("12"));
        let d = deck("table", &frame(&table), &[]);
        let t = texts(&d);
        assert_eq!(t.iter().map(|t| t.text.as_ref()).collect::<Vec<_>>(), ["Title", "Copies", "Lamps", "12"]);
        assert_eq!((t[0].y, t[1].x - t[0].x), (t[1].y, 200.));
        assert!(t[2].y > t[0].y + 19.);
        // Copied as a table: cells apart by tabs.
        assert_eq!((t[0].order.unwrap().0, t[1].join), (t[1].order.unwrap().0, "\t"));

        let rels = r#"<Relationships><Relationship Id="l" Type="x/slideLayout" Target="../slideLayouts/l.xml"/><Relationship Id="c" Type="x/chart" Target="../charts/c.xml"/></Relationships>"#;
        let points = |k: &str, l: [&str; 2]| format!("<c:{k}>{}</c:{k}>", l.iter().enumerate().map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)).collect::<String>());
        let chart = format!(r#"<c:chartSpace><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:cat><c:strRef>{}</c:strRef></c:cat><c:val><c:numRef>{}</c:numRef></c:val></c:ser></c:barChart><c:valAx/></c:plotArea></c:chart></c:chartSpace>"#, points("strCache", ["North", "South"]), points("numCache", ["10", "5"]));
        // The chart's part comes in place of the slide's own relations.
        let d = deck("chart", &frame(r#"<c:chart r:id="c"/>"#), &[("ppt/charts/c.xml", &chart), ("ppt/slides/_rels/a.xml.rels", rels)]);
        let bars: Vec<f32> = d.pages[0].items.iter().filter_map(|i| if let Item::Fill { h, color: 0xFF0000, .. } = i { Some(*h) } else { None }).collect();
        assert_eq!(bars.len(), 2);
        assert!((bars[0] / bars[1] - 2.).abs() < 0.01, "twice as tall: {bars:?}");
        assert!(texts(&d).iter().any(|t| t.text == "South"));
    }
}
