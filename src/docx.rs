//! Word documents (.docx) as Word shows them: on pages of their own size, with headers, footers and
//! page numbers, the document's fonts and colors, lists, tables, pictures, drawings and footnotes.
//! Read here; `flow` puts it all on pages.

use crate::office::{Media, Node, Zip, guarded, relations};
use crate::pages::{BREAK, COLUMN, Look, OBJECT, Object, PAGE, Pages, Rich, Spacing, Stop, Tab};
use crate::shapes::{Colors, Frame};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

mod flow;

/// In a paragraph's text: the page's number, how many there are, how many in the section.
const FIELD_PAGE: char = '\u{e000}';
const FIELD_PAGES: char = '\u{e001}';
const FIELD_SECTION: char = '\u{e002}';

/// A run's look (unset: as the style above says).
#[derive(Clone, Debug, Default, PartialEq)]
struct RunProps {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    color: Option<Option<u32>>,
    highlight: Option<Option<u32>>,
    /// Points.
    size: Option<f32>,
    font: Option<String>,
    caps: Option<bool>,
    small_caps: Option<bool>,
    hidden: Option<bool>,
    raise: Option<i8>,
}

macro_rules! over {
    ($top:expr, $under:expr, $($f:ident),*) => { Self { $($f: $top.$f.clone().or_else(|| $under.$f.clone())),* } };
}

impl RunProps {
    /// `self`, with what it leaves unset taken from `under`.
    fn over(&self, under: &Self) -> Self {
        over!(self, under, bold, italic, underline, strike, color, highlight, size, font, caps, small_caps, hidden, raise)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Border {
    w: f32,
    color: u32,
    space: f32,
}

/// Top, left, bottom, right, between rows, between columns. Some(None): said to have none.
type Borders = [Option<Option<Border>>; 6];

fn borders_over(a: &Borders, b: &Borders) -> Borders {
    std::array::from_fn(|i| a[i].or(b[i]))
}

#[derive(Clone, Debug, Default, PartialEq)]
struct ParaProps {
    /// 0 left, 1 center, 2 right, 3 justified.
    align: Option<u8>,
    shade: Option<Option<u32>>,
    /// Space before and after (points).
    before: Option<f32>,
    after: Option<f32>,
    line: Option<Spacing>,
    left: Option<f32>,
    right: Option<f32>,
    first: Option<f32>,
    keep_next: Option<bool>,
    keep_lines: Option<bool>,
    new_page: Option<bool>,
    widows: Option<bool>,
    contextual: Option<bool>,
    tabs: Option<Vec<Tab>>,
    borders: Option<Borders>,
    /// Its list, and the level in it.
    list: Option<String>,
    level: Option<usize>,
    /// How deep a heading it is, from 1; 0: it's text.
    heading: Option<u8>,
}

impl ParaProps {
    fn over(&self, under: &Self) -> Self {
        let mut p = over!(self, under, align, shade, before, after, line, left, right, first, keep_next, keep_lines, new_page, widows, contextual, tabs, borders, list, level, heading);
        // Tab stops add up (one put at a place already taken replaces it).
        if let (Some(a), Some(b)) = (&self.tabs, &under.tabs) {
            let mut all = a.clone();
            all.extend(b.iter().filter(|t| !a.iter().any(|x| (x.at - t.at).abs() < 0.5)).cloned());
            all.sort_by(|a, b| a.at.total_cmp(&b.at));
            p.tabs = Some(all);
        }
        p
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Wrap {
    /// Over or under the text.
    None,
    /// Text goes beside it.
    Around,
    /// Text goes above and below it.
    Below,
}

/// Where a floating drawing stands: from what, at an edge or the middle, or this far in.
#[derive(Clone, Debug)]
struct Spot {
    from: String,
    align: Option<String>,
    offset: f32,
}

/// A drawing that floats: its parts, placed from its corner.
struct Float {
    w: f32,
    h: f32,
    x: Spot,
    y: Spot,
    wrap: Wrap,
    behind: bool,
    gap: f32,
    parts: Vec<Part>,
}

struct Part {
    frame: Frame,
    what: Drawn,
}

enum Drawn {
    Image(Object),
    /// Shapes, with the text in them: its room from the edges (left, top, right, bottom), and
    /// where it stands (0 top, 1 middle, 2 bottom).
    Form { shapes: Vec<crate::pages::Shape>, text: Vec<Block>, room: [f32; 4], stand: u8 },
}

struct Para {
    props: ParaProps,
    style: String,
    rich: Rich,
    /// The look of its end, for an empty one's height.
    mark: Look,
    floats: Vec<Float>,
    /// Where Word last started a new page in it.
    hints: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Merge {
    None,
    Start,
    Goes,
}

struct Cell {
    blocks: Vec<Block>,
    shade: Option<u32>,
    span: usize,
    merge: Merge,
    /// 0 top, 1 middle, 2 bottom.
    stand: u8,
    borders: Borders,
    /// Top, left, bottom, right.
    room: [f32; 4],
}

#[derive(Default)]
struct Row {
    cells: Vec<Cell>,
    /// Columns left empty before the first cell.
    skip: usize,
    height: Option<(f32, bool)>,
    /// Said again on each page the table goes on to.
    head: bool,
    whole: bool,
}

struct Table {
    rows: Vec<Row>,
    cols: Vec<f32>,
    /// Points, or a share of the room there is (negative).
    want: Option<f32>,
    align: u8,
    indent: f32,
}

enum Block {
    Para(Box<Para>),
    Table(Box<Table>),
}

#[derive(Clone, Debug, PartialEq)]
struct Section {
    w: f32,
    h: f32,
    /// Top, left, bottom, right.
    margin: [f32; 4],
    header: f32,
    footer: f32,
    /// By kind: default, first, even.
    headers: [Option<String>; 3],
    footers: [Option<String>; 3],
    first_differs: bool,
    /// Goes on the same page as the section before.
    goes_on: bool,
    cols: Vec<(f32, f32)>,
    start: Option<usize>,
    numbers: String,
}

struct Document {
    sections: Vec<(Section, Vec<Block>)>,
    /// Headers and footers by their file.
    parts: HashMap<String, Vec<Block>>,
    notes: HashMap<String, Vec<Block>>,
    even_differs: bool,
    /// Written by Google Docs: laid out with its rules where they aren't Word's.
    google: bool,
    media: Media,
}

fn hex(v: &str) -> Option<u32> {
    if v.eq_ignore_ascii_case("auto") {
        return None;
    }
    u32::from_str_radix(v.trim_start_matches('#'), 16).ok()
}

fn highlight(name: &str) -> Option<u32> {
    Some(match name {
        "yellow" => 0xFFFF00,
        "green" => 0x00FF00,
        "cyan" => 0x00FFFF,
        "magenta" => 0xFF00FF,
        "blue" => 0x0000FF,
        "red" => 0xFF0000,
        "darkBlue" => 0x000080,
        "darkCyan" => 0x008080,
        "darkGreen" => 0x008000,
        "darkMagenta" => 0x800080,
        "darkRed" => 0x800000,
        "darkYellow" => 0x808000,
        "darkGray" => 0x808080,
        "lightGray" => 0xC0C0C0,
        "black" => 0x000000,
        "white" => 0xFFFFFF,
        _ => return None,
    })
}

/// Twentieths of a point, as Word writes its sizes.
fn twips(n: &Node, key: &str) -> Option<f32> {
    n.num(key).map(|v| v / 20.)
}

fn border(n: &Node) -> Option<Border> {
    match n.val() {
        None | Some("nil" | "none") => None,
        Some(kind) => Some(Border { w: (n.num("sz").unwrap_or(4.) / 8.).clamp(0.25, 6.) * if kind == "double" { 1.5 } else { 1. }, color: n.attr("color").and_then(hex).unwrap_or(0), space: n.num("space").unwrap_or(0.) }),
    }
}

fn borders(n: Option<&Node>) -> Borders {
    let mut out = Borders::default();
    for b in n.into_iter().flat_map(|n| &n.kids) {
        let i = match &*b.name {
            "top" => 0,
            "left" | "start" => 1,
            "bottom" => 2,
            "right" | "end" => 3,
            "insideH" => 4,
            "insideV" => 5,
            _ => continue,
        };
        out[i] = Some(border(b));
    }
    out
}

/// Room inside a cell: top, left, bottom, right.
fn cell_room(n: Option<&Node>) -> [Option<f32>; 4] {
    let get = |a: &str, b: &str| n.and_then(|n| n.kid(a).or_else(|| n.kid(b))).and_then(|m| twips(m, "w"));
    [get("top", "top"), get("left", "start"), get("bottom", "bottom"), get("right", "end")]
}

#[derive(Default, Clone)]
struct CellLook {
    shade: Option<Option<u32>>,
    borders: Borders,
}

/// A table style's look, for the whole table or a part of it (its first row, every other row).
#[derive(Default, Clone)]
struct TableLook {
    run: RunProps,
    para: ParaProps,
    cell: CellLook,
}

#[derive(Default)]
struct Style {
    based_on: Option<String>,
    run: RunProps,
    para: ParaProps,
    table: TableLook,
    room: [Option<f32>; 4],
    parts: HashMap<String, TableLook>,
}

struct Level {
    format: String,
    text: String,
    start: usize,
    para: ParaProps,
    run: RunProps,
    /// What stands between the number and the text.
    after: &'static str,
}

struct List {
    /// Lists of the same kind count on from each other.
    kind: String,
    levels: Vec<Option<Arc<Level>>>,
    restart: HashMap<usize, usize>,
}

struct Reader {
    zip: Zip,
    colors: Colors,
    /// The theme's fonts: for headings, for the text.
    fonts: (String, String),
    styles: HashMap<String, Style>,
    lists: HashMap<String, List>,
    base_run: RunProps,
    base_para: ParaProps,
    default_para: String,
    media: Media,
    counters: HashMap<(String, usize), usize>,
    restarted: std::collections::HashSet<(String, usize)>,
    notes: usize,
    note_numbers: HashMap<String, usize>,
    /// The number of the note being read.
    note: usize,
    /// Complex fields being read: their instruction, and whether their result is reached.
    fields: Vec<(String, bool)>,
}

type Rels = HashMap<String, (String, String)>;

/// Reads a .docx and puts it on pages (off the main thread: it unzips its pictures into a
/// temporary folder, and shapes all of its text).
pub fn read(path: &Path, text: Arc<gpui::TextSystem>) -> Result<Pages, String> {
    let path = path.to_path_buf();
    guarded(std::panic::AssertUnwindSafe(move || Ok(flow::pages(read_docx(&path)?, text))))
}

fn roman(mut n: usize) -> String {
    let mut out = String::new();
    for (v, s) in [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
        while n >= v {
            out.push_str(s);
            n -= v;
        }
    }
    out
}

/// A number as a list or a page shows it.
pub fn numbered(n: usize, format: &str) -> String {
    let letters = |n: usize| if n == 0 { String::new() } else { ((b'a' + ((n - 1) % 26) as u8) as char).to_string().repeat((n - 1) / 26 + 1) };
    match format {
        "lowerRoman" => roman(n),
        "upperRoman" => roman(n).to_uppercase(),
        "lowerLetter" => letters(n),
        "upperLetter" => letters(n).to_uppercase(),
        "decimalZero" => format!("{n:02}"),
        "ordinal" => format!("{n}{}", match (n % 10, n % 100) { (1, m) if m != 11 => "st", (2, m) if m != 12 => "nd", (3, m) if m != 13 => "rd", _ => "th" }),
        "none" => String::new(),
        _ => n.to_string(),
    }
}

/// A bullet written in a symbol font, as a character other fonts have.
pub fn bullet(text: &str, font: &str) -> String {
    text.chars()
        .map(|c| match c as u32 & 0xFF {
            _ if !(0xF000..=0xF0FF).contains(&(c as u32)) && !(font.contains("Wingdings") || font == "Symbol") => {
                if c == 'o' && font.contains("Courier") { '○' } else { c }
            }
            0xB7 | 0x6C | 0x9F => '•',
            0xA7 | 0x6E => '▪',
            0xA8 | 0x6F | 0x71 => '▫',
            0xD8 => '➢',
            0xFC => '✓',
            0xFB => '✗',
            0x76 => '❖',
            0xE0 | 0xE8 | 0xF0 => '→',
            0x2D => '–',
            _ => '•',
        })
        .collect()
}

/// The paragraphs and tables in a part, through what only wraps them.
fn each_block<'a>(n: &'a Node, f: &mut dyn FnMut(&'a Node)) {
    for k in &n.kids {
        match &*k.name {
            "p" | "tbl" | "sectPr" => f(k),
            "sdt" => {
                if let Some(c) = k.kid("sdtContent") {
                    each_block(c, f);
                }
            }
            "customXml" | "ins" | "moveTo" => each_block(k, f),
            _ => {}
        }
    }
}

impl Reader {
    fn font(&self, n: &Node) -> Option<String> {
        let themed = n.attr("asciiTheme").or(n.attr("hAnsiTheme")).map(|t| if t.starts_with("major") { &self.fonts.0 } else { &self.fonts.1 }).filter(|f| !f.is_empty());
        themed.cloned().or_else(|| n.attr("ascii").or(n.attr("hAnsi")).map(String::from))
    }

    fn color(&self, n: &Node) -> Option<u32> {
        n.val().and_then(hex).or_else(|| {
            let name = match n.attr("themeColor")? {
                "text1" | "dark1" => "dk1",
                "background1" | "light1" => "lt1",
                "text2" | "dark2" => "dk2",
                "background2" | "light2" => "lt2",
                "hyperlink" => "hlink",
                "followedHyperlink" => "folHlink",
                n => n,
            };
            self.colors.named(name)
        })
    }

    fn run_props(&self, n: Option<&Node>) -> RunProps {
        let mut p = RunProps::default();
        for e in n.into_iter().flat_map(|n| &n.kids) {
            match &*e.name {
                "b" => p.bold = Some(e.on()),
                "i" => p.italic = Some(e.on()),
                "u" => p.underline = Some(e.on()),
                "strike" | "dstrike" => p.strike = Some(e.on()),
                "caps" => p.caps = Some(e.on()),
                "smallCaps" => p.small_caps = Some(e.on()),
                "vanish" => p.hidden = Some(e.on()),
                "color" => p.color = Some(self.color(e)),
                "highlight" => p.highlight = Some(e.val().and_then(highlight)),
                "shd" if p.highlight.is_none() => p.highlight = Some(e.attr("fill").and_then(hex)),
                "sz" => p.size = e.num("val").map(|v| v / 2.),
                "rFonts" => p.font = self.font(e),
                "vertAlign" => {
                    p.raise = Some(match e.val() {
                        Some("superscript") => 1,
                        Some("subscript") => -1,
                        _ => 0,
                    })
                }
                _ => {}
            }
        }
        p
    }

    fn para_props(&self, n: Option<&Node>) -> ParaProps {
        let mut p = ParaProps::default();
        for e in n.into_iter().flat_map(|n| &n.kids) {
            match &*e.name {
                "jc" => {
                    p.align = Some(match e.val() {
                        Some("center") => 1,
                        Some("right" | "end") => 2,
                        Some("both" | "distribute") => 3,
                        _ => 0,
                    })
                }
                "shd" => p.shade = Some(e.attr("fill").and_then(hex)),
                "spacing" => {
                    let auto = |k| matches!(e.attr(k), Some("1" | "true" | "on"));
                    p.before = if auto("beforeAutospacing") { Some(14.) } else { twips(e, "before") };
                    p.after = if auto("afterAutospacing") { Some(14.) } else { twips(e, "after") };
                    p.line = e.num("line").map(|v| match e.attr("lineRule") {
                        Some("exact") => Spacing::Exactly(v / 20.),
                        Some("atLeast") => Spacing::AtLeast(v / 20.),
                        _ => Spacing::Times(v / 240.),
                    });
                }
                "ind" => {
                    p.left = twips(e, "left").or_else(|| twips(e, "start"));
                    p.right = twips(e, "right").or_else(|| twips(e, "end"));
                    p.first = twips(e, "hanging").map(|v| -v).or_else(|| twips(e, "firstLine"));
                }
                "keepNext" => p.keep_next = Some(e.on()),
                "outlineLvl" => p.heading = e.num("val").or_else(|| e.val().and_then(|v| v.parse().ok())).map(|v| if v < 9. { v as u8 + 1 } else { 0 }),
                "keepLines" => p.keep_lines = Some(e.on()),
                "pageBreakBefore" => p.new_page = Some(e.on()),
                "widowControl" => p.widows = Some(e.on()),
                "contextualSpacing" => p.contextual = Some(e.on()),
                "pBdr" => p.borders = Some(borders(Some(e))),
                "tabs" => {
                    p.tabs = Some(
                        e.all("tab")
                            .filter(|t| t.val() != Some("clear") && t.val() != Some("bar"))
                            .filter_map(|t| {
                                Some(Tab {
                                    at: twips(t, "pos")?,
                                    kind: match t.val() {
                                        Some("center") => Stop::Center,
                                        Some("right" | "end" | "decimal") => Stop::Right,
                                        _ => Stop::Left,
                                    },
                                    fill: match t.attr("leader") {
                                        Some("dot" | "middleDot") => Some('.'),
                                        Some("hyphen") => Some('-'),
                                        Some("underscore" | "heavy") => Some('_'),
                                        _ => None,
                                    },
                                })
                            })
                            .collect(),
                    )
                }
                "numPr" => {
                    p.list = e.kid("numId").and_then(|n| n.val()).map(String::from);
                    p.level = e.kid("ilvl").and_then(|n| n.num("val")).map(|v| v as usize);
                }
                _ => {}
            }
        }
        p
    }

    fn cell_look(&self, n: Option<&Node>) -> CellLook {
        CellLook { shade: n.and_then(|n| n.kid("shd")).map(|s| s.attr("fill").and_then(hex)), borders: borders(n.and_then(|n| n.kid("tcBorders"))) }
    }

    fn read_styles(&mut self, root: &Node) {
        let Some(s) = root.kid("styles") else { return };
        if let Some(d) = s.kid("docDefaults") {
            self.base_run = self.run_props(d.at(&["rPrDefault", "rPr"]));
            self.base_para = self.para_props(d.at(&["pPrDefault", "pPr"]));
        }
        for n in s.all("style") {
            let id = n.attr("styleId").unwrap_or("").to_string();
            if n.attr("type") == Some("paragraph") && matches!(n.attr("default"), Some("1" | "true")) {
                self.default_para = id.clone();
            }
            let look = |n: &Node, borders_of: &str| {
                let mut cell = self.cell_look(n.kid("tcPr"));
                cell.borders = borders_over(&cell.borders, &borders(n.at(&["tblPr", borders_of])));
                TableLook { run: self.run_props(n.kid("rPr")), para: self.para_props(n.kid("pPr")), cell }
            };
            let style = Style {
                based_on: n.kid("basedOn").and_then(|b| b.val()).map(String::from),
                run: self.run_props(n.kid("rPr")),
                para: self.para_props(n.kid("pPr")),
                table: look(n, "tblBorders"),
                room: cell_room(n.at(&["tblPr", "tblCellMar"])),
                parts: n.all("tblStylePr").map(|p| (p.attr("type").unwrap_or("").to_string(), look(p, "tblBorders"))).collect(),
            };
            // (Word's own headings are known by their name too.)
            let mut style = style;
            let named = n.kid("name").and_then(|n| n.val()).map(|n| n.to_lowercase());
            if let Some(l) = named.as_deref().and_then(|n| n.strip_prefix("heading ")).and_then(|l| l.trim().parse::<u8>().ok()).filter(|l| (1..=9).contains(l)) {
                style.para.heading = style.para.heading.or(Some(l));
            }
            self.styles.insert(id, style);
        }
    }

    fn read_lists(&mut self, root: &Node) {
        let Some(root) = root.kid("numbering") else { return };
        let mut kinds: HashMap<&str, &Node> = HashMap::new();
        for a in root.all("abstractNum") {
            kinds.insert(a.attr("abstractNumId").unwrap_or(""), a);
        }
        let level = |l: &Node| {
            let run = self.run_props(l.kid("rPr"));
            let format = l.kid("numFmt").and_then(|f| f.val()).unwrap_or("decimal").to_string();
            let text = l.kid("lvlText").and_then(|t| t.val()).unwrap_or("").to_string();
            let font = l.at(&["rPr", "rFonts"]).and_then(|f| f.attr("ascii")).unwrap_or("");
            let bulleted = format == "bullet";
            Arc::new(Level {
                text: if bulleted { bullet(&text, font) } else { text },
                start: l.kid("start").and_then(|s| s.num("val")).unwrap_or(1.) as usize,
                para: self.para_props(l.kid("pPr")),
                // A symbol font's own characters were changed for ones of the text's font.
                run: RunProps { font: if bulleted { None } else { run.font.clone() }, ..run },
                after: match l.kid("suff").and_then(|s| s.val()) {
                    Some("space") => " ",
                    Some("nothing") => "",
                    _ => "\t",
                },
                format,
            })
        };
        let mut lists = HashMap::new();
        for n in root.all("num") {
            let kind = n.kid("abstractNumId").and_then(|a| a.val()).unwrap_or("").to_string();
            let mut levels: Vec<Option<Arc<Level>>> = vec![None; 9];
            let mut from = kinds.get(kind.as_str()).copied();
            // A list that only names a style is the list of that style.
            if let Some(link) = from.and_then(|k| k.kid("numStyleLink")).and_then(|l| l.val()) {
                from = kinds.values().find(|k| k.kid("styleLink").and_then(|l| l.val()) == Some(link)).copied();
            }
            for l in from.into_iter().flat_map(|k| k.all("lvl")) {
                if let Some(slot) = levels.get_mut(l.num("ilvl").unwrap_or(0.) as usize) {
                    *slot = Some(level(l));
                }
            }
            let mut restart = HashMap::new();
            for o in n.all("lvlOverride") {
                let i = o.num("ilvl").unwrap_or(0.) as usize;
                if let Some(s) = o.kid("startOverride").and_then(|s| s.num("val")) {
                    restart.insert(i, s as usize);
                }
                if let (Some(l), Some(slot)) = (o.kid("lvl"), levels.get_mut(i)) {
                    *slot = Some(level(l));
                }
            }
            lists.insert(n.attr("numId").unwrap_or("").to_string(), List { kind, levels, restart });
        }
        self.lists = lists;
    }

    /// A style with everything it's based on folded in.
    fn style(&self, id: &str) -> (RunProps, ParaProps) {
        let (mut run, mut para) = (RunProps::default(), ParaProps::default());
        let mut at = Some(id);
        for _ in 0..12 {
            let Some(s) = at.and_then(|i| self.styles.get(i)) else { break };
            run = run.over(&s.run);
            para = para.over(&s.para);
            at = s.based_on.as_deref();
        }
        (run, para)
    }

    fn look(&self, p: &RunProps) -> Look {
        Look {
            font: p.font.clone().unwrap_or_else(|| "Times New Roman".into()).into(),
            size: p.size.unwrap_or(10.),
            bold: p.bold.unwrap_or(false),
            italic: p.italic.unwrap_or(false),
            underline: p.underline.unwrap_or(false),
            strike: p.strike.unwrap_or(false),
            color: p.color.flatten().unwrap_or(0),
            back: p.highlight.flatten(),
            raise: p.raise.unwrap_or(0),
        }
    }

    fn blocks(&mut self, n: &Node, rels: &Rels, table: &TableLook) -> Vec<Block> {
        let mut nodes = Vec::new();
        each_block(n, &mut |b| nodes.push(b));
        nodes
            .into_iter()
            .filter_map(|b| match &*b.name {
                "p" => self.para(b, rels, table).map(|p| Block::Para(Box::new(p))),
                "tbl" => Some(Block::Table(Box::new(self.table(b, rels)))),
                _ => None,
            })
            .collect()
    }

    fn para(&mut self, n: &Node, rels: &Rels, table: &TableLook) -> Option<Para> {
        let ppr = n.kid("pPr");
        let own = self.para_props(ppr);
        let style = ppr.and_then(|p| p.kid("pStyle")).and_then(|s| s.val()).unwrap_or(&self.default_para).to_string();
        let (style_run, style_para) = self.style(&style);
        // A table's own look goes under the style, and over the document's defaults.
        let run = style_run.over(&table.run).over(&self.base_run);
        let mut props = own.over(&style_para);
        let mut label = None;
        if let Some(id) = props.list.clone().filter(|l| l != "0") {
            let at = props.level.unwrap_or(0).min(8);
            if let Some((level, text)) = self.count(&id, at) {
                // Its indents: the paragraph's own, then the list's (a style's that names the list itself, before).
                props = if own.list.is_some() { own.over(&level.para).over(&style_para) } else { own.over(&style_para).over(&level.para) };
                label = Some((level, text));
            }
        }
        let props = props.over(&table.para).over(&self.base_para);
        let mark_props = self.run_props(ppr.and_then(|p| p.kid("rPr"))).over(&run);
        let mark = self.look(&mark_props);
        let mut out = Para { props, style, rich: Rich::default(), mark, floats: Vec::new(), hints: Vec::new() };
        if let Some((level, text)) = label {
            let mut p = level.run.over(&mark_props);
            p.underline = level.run.underline;
            p.highlight = None;
            out.rich.push(&format!("{text}{}", if text.is_empty() { "" } else { level.after }), &Arc::new(self.look(&p)));
            out.rich.label = out.rich.text.len();
        }
        self.runs(n, rels, &run, &mut out);
        // A paragraph whose mark is hidden, with nothing in it, isn't there.
        (!(mark_props.hidden == Some(true) && out.rich.text.is_empty() && out.floats.is_empty())).then_some(out)
    }

    /// The next number of a list, written out.
    fn count(&mut self, id: &str, at: usize) -> Option<(Arc<Level>, String)> {
        let list = self.lists.get(id)?;
        let level = list.levels.get(at)?.clone()?;
        let kind = list.kind.clone();
        if let Some(from) = list.restart.get(&at)
            && self.restarted.insert((id.to_string(), at))
        {
            self.counters.insert((kind.clone(), at), from.saturating_sub(1));
        }
        // Deeper levels start again under each item.
        self.counters.retain(|(k, l), _| *k != kind || *l <= at);
        *self.counters.entry((kind.clone(), at)).or_insert(level.start.saturating_sub(1)) += 1;
        if level.format == "bullet" {
            return Some((level.clone(), level.text.clone()));
        }
        let mut text = level.text.clone();
        for l in 0..=at {
            let of = list.levels.get(l).cloned().flatten();
            let n = self.counters.get(&(kind.clone(), l)).copied().or(of.as_ref().map(|o| o.start)).unwrap_or(1);
            text = text.replace(&format!("%{}", l + 1), &numbered(n, of.as_ref().map_or("decimal", |o| &o.format)));
        }
        Some((level, text))
    }

    fn runs(&mut self, n: &Node, rels: &Rels, under: &RunProps, out: &mut Para) {
        for k in &n.kids {
            match &*k.name {
                "r" => self.run(k, rels, under, out),
                "hyperlink" | "ins" | "smartTag" | "customXml" | "moveTo" | "dir" | "bdo" => self.runs(k, rels, under, out),
                "sdt" => {
                    if let Some(c) = k.kid("sdtContent") {
                        self.runs(c, rels, under, out);
                    }
                }
                "fldSimple" => match field(k.attr("instr").unwrap_or("")) {
                    Some(c) => {
                        let look = k.kid("r").map_or_else(|| self.look(under), |r| self.look(&self.run_look(r, under)));
                        out.rich.push(&c.to_string(), &Arc::new(look));
                    }
                    None => self.runs(k, rels, under, out),
                },
                "oMath" | "oMathPara" => {
                    // A formula: its letters and signs in a row.
                    fn letters(n: &Node, out: &mut String) {
                        for k in &n.kids {
                            if &*k.name == "t" { out.push_str(&k.text) } else { letters(k, out) }
                        }
                    }
                    let mut t = String::new();
                    letters(k, &mut t);
                    out.rich.push(&t, &Arc::new(Look { italic: true, ..self.look(under) }));
                }
                _ => {}
            }
        }
    }

    fn run_look(&self, r: &Node, under: &RunProps) -> RunProps {
        let own = self.run_props(r.kid("rPr"));
        match r.at(&["rPr", "rStyle"]).and_then(|s| s.val()) {
            Some(s) => own.over(&self.style(s).0).over(under),
            None => own.over(under),
        }
    }

    fn run(&mut self, r: &Node, rels: &Rels, under: &RunProps, out: &mut Para) {
        let props = self.run_look(r, under);
        let look = Arc::new(self.look(&props));
        let hidden = props.hidden == Some(true);
        for k in &r.kids {
            // The result of a field shown as it is now.
            let known = self.fields.iter().any(|(i, _)| field(i).is_some());
            let waiting = self.fields.last().is_some_and(|f| !f.1);
            match &*k.name {
                "fldChar" => match k.attr("fldCharType") {
                    Some("begin") => self.fields.push((String::new(), false)),
                    Some("separate") => {
                        if let Some(f) = self.fields.last_mut() {
                            f.1 = true;
                        }
                    }
                    Some("end") => {
                        if let Some(c) = self.fields.pop().and_then(|f| field(&f.0))
                            && !hidden
                        {
                            out.rich.push(&c.to_string(), &look);
                        }
                    }
                    _ => {}
                },
                "instrText" => {
                    if let Some(f) = self.fields.last_mut() {
                        f.0.push_str(&k.text);
                    }
                }
                _ if known || waiting || hidden => {}
                "t" => {
                    // Spaces around text count only when it says so.
                    let text = if k.attr("xml:space") == Some("preserve") { k.text.as_str() } else { k.text.trim() };
                    if props.caps == Some(true) {
                        out.rich.push(&text.to_uppercase(), &look);
                    } else if props.small_caps == Some(true) {
                        let small = Arc::new(Look { size: look.size * 0.8, ..(*look).clone() });
                        for c in text.chars() {
                            let look = if c.is_lowercase() { &small } else { &look };
                            out.rich.push(&c.to_uppercase().to_string(), look);
                        }
                    } else {
                        // Characters in here have meanings of their own.
                        let clean = text.replace([OBJECT, PAGE, COLUMN, FIELD_PAGE, FIELD_PAGES, FIELD_SECTION], "");
                        let font = props.font.as_deref().unwrap_or("");
                        let clean = if font.contains("Wingdings") || font == "Symbol" { bullet(&clean, font) } else { clean };
                        out.rich.push(&clean.replace('\n', " "), &look);
                    }
                }
                "tab" | "ptab" => out.rich.push("\t", &look),
                "br" | "cr" => {
                    let c = match k.attr("type") {
                        Some("page") => PAGE,
                        Some("column") => COLUMN,
                        _ => BREAK,
                    };
                    out.rich.push(&c.to_string(), &look);
                }
                "noBreakHyphen" => out.rich.push("\u{2011}", &look),
                "sym" => {
                    let c = k.attr("char").and_then(|c| u32::from_str_radix(c, 16).ok()).and_then(char::from_u32);
                    if let Some(c) = c {
                        out.rich.push(&bullet(&c.to_string(), k.attr("font").unwrap_or("")), &look);
                    }
                }
                "lastRenderedPageBreak" => out.hints.push(out.rich.text.len()),
                "footnoteReference" | "endnoteReference" => {
                    self.notes += 1;
                    let kind = if &*k.name == "footnoteReference" { 'f' } else { 'e' };
                    let id = format!("{kind}{}", k.attr("id").unwrap_or(""));
                    self.note_numbers.insert(id.clone(), self.notes);
                    out.rich.notes.push((out.rich.text.len(), id));
                    out.rich.push(&self.notes.to_string(), &Arc::new(Look { raise: 1, ..(*look).clone() }));
                }
                "footnoteRef" | "endnoteRef" => out.rich.push(&self.note.to_string(), &Arc::new(Look { raise: 1, ..(*look).clone() })),
                "drawing" => self.drawing(k, rels, &look, out),
                "pict" | "object" => self.old_picture(k, rels, &look, out),
                _ => {}
            }
        }
    }

    /// A picture in the text, or a drawing that floats.
    fn drawing(&mut self, n: &Node, rels: &Rels, look: &Arc<Look>, out: &mut Para) {
        let Some(d) = n.kids.iter().find(|k| matches!(&*k.name, "inline" | "anchor")) else { return };
        let ext = d.kid("extent");
        let size = |k| crate::shapes::emu(ext.and_then(|e| e.num(k)).unwrap_or(0.));
        let (w, h) = (size("cx"), size("cy"));
        let frame = Frame { w, h, ..Default::default() };
        let mut parts = Vec::new();
        for k in d.at(&["graphic", "graphicData"]).into_iter().flat_map(|g| &g.kids) {
            self.part(k, rels, frame, &mut parts);
        }
        if parts.is_empty() {
            return;
        }
        let inline = &*d.name == "inline";
        if inline && parts.len() == 1 && matches!(parts[0].what, Drawn::Image(_)) {
            let Some(Part { what: Drawn::Image(o), .. }) = parts.pop() else { return };
            out.rich.objects.push(Object { w, h, ..o });
            out.rich.push(&OBJECT.to_string(), look);
            return;
        }
        let spot = |name: &str| {
            let p = d.kid(name);
            Spot { from: p.and_then(|p| p.attr("relativeFrom")).unwrap_or(if name == "positionH" { "column" } else { "paragraph" }).to_string(), align: p.and_then(|p| p.kid("align")).map(|a| a.text.trim().to_string()), offset: crate::shapes::emu(p.and_then(|p| p.kid("posOffset")).and_then(|o| o.text.trim().parse().ok()).unwrap_or(0.)) }
        };
        let wrap = if inline || d.kid("wrapTopAndBottom").is_some() {
            Wrap::Below
        } else if ["wrapSquare", "wrapTight", "wrapThrough"].iter().any(|w| d.kid(w).is_some()) {
            Wrap::Around
        } else {
            Wrap::None
        };
        let gap = crate::shapes::emu(d.num("distL").unwrap_or(0.).max(d.num("distR").unwrap_or(0.)));
        out.floats.push(Float { w, h, x: spot("positionH"), y: spot("positionV"), wrap, behind: matches!(d.attr("behindDoc"), Some("1" | "true")), gap, parts });
    }

    /// One drawing of a group (or the only one).
    fn part(&mut self, n: &Node, rels: &Rels, frame: Frame, out: &mut Vec<Part>) {
        match &*n.name {
            "pic" => {
                if let Some(o) = self.picture(n, rels, frame) {
                    out.push(Part { frame, what: Drawn::Image(o) });
                }
            }
            "wsp" => {
                let Some(props) = n.kid("spPr") else { return };
                let own = props.kid("xfrm").and_then(Frame::read).map_or(frame, |f| Frame { turn: f.turn, flip: f.flip, ..frame });
                let shapes = crate::shapes::read(props, n.kid("style"), &own, &self.colors);
                let text = n.at(&["txbx", "txbxContent"]).map(|t| self.blocks(t, rels, &TableLook::default())).unwrap_or_default();
                let body = n.kid("bodyPr");
                let inset = |k, or: f32| crate::shapes::emu(body.and_then(|b| b.num(k)).unwrap_or(or));
                let stand = match body.and_then(|b| b.attr("anchor")) {
                    Some("ctr") => 1,
                    Some("b") => 2,
                    _ => 0,
                };
                out.push(Part { frame, what: Drawn::Form { shapes, text, room: [inset("lIns", 91_440.), inset("tIns", 45_720.), inset("rIns", 91_440.), inset("bIns", 45_720.)], stand } });
            }
            "wgp" | "grpSp" | "wpc" => {
                let inside = crate::shapes::group_frame(n.kid("grpSpPr")).map_or(Frame { x: 0., y: 0., ..frame }, |g| g.1);
                for k in &n.kids {
                    let x = match &*k.name {
                        "grpSp" => k.at(&["grpSpPr", "xfrm"]),
                        _ => k.at(&["spPr", "xfrm"]),
                    };
                    if let Some(f) = x.and_then(Frame::read) {
                        self.part(k, rels, f.within(&frame, &inside), out);
                    }
                }
            }
            _ => {}
        }
    }

    fn picture(&mut self, n: &Node, rels: &Rels, frame: Frame) -> Option<Object> {
        let fill = n.kid("blipFill")?;
        let blip = fill.kid("blip")?;
        let target = &rels.get(blip.attr("r:embed")?)?.1;
        let (path, ..) = self.media.picture(&mut self.zip, target)?;
        let edge = n.at(&["spPr", "ln"]).and_then(|l| match self.colors.fill(l, None) {
            Some(Some(crate::pages::Paint::Solid(c, a))) if a > 0. => Some((crate::shapes::emu(l.num("w").unwrap_or(9525.)).clamp(0.25, 12.), c)),
            _ => None,
        });
        Some(Object { w: frame.w, h: frame.h, path, crop: crop(fill), edge })
    }

    /// Pictures the older way (VML).
    fn old_picture(&mut self, n: &Node, rels: &Rels, look: &Arc<Look>, out: &mut Para) {
        let Some(data) = n.find("imagedata") else { return };
        let Some(target) = data.attr("r:id").and_then(|id| rels.get(id)).map(|t| t.1.clone()) else { return };
        let Some((path, pw, ph)) = self.media.picture(&mut self.zip, &target) else { return };
        let style = n.find("shape").and_then(|s| s.attr("style")).unwrap_or("");
        let get = |key: &str| {
            let v = style.split(';').find_map(|s| s.trim().strip_prefix(key)?.strip_prefix(':'))?;
            let number: f32 = v.trim_end_matches(|c: char| c.is_alphabetic()).trim().parse().ok()?;
            Some(if v.ends_with("in") { number * 72. } else if v.ends_with("px") { number * 0.75 } else { number })
        };
        let (w, h) = (get("width").unwrap_or(pw * 0.75), get("height").unwrap_or(ph * 0.75));
        out.rich.objects.push(Object { w, h, path, crop: [0.; 4], edge: None });
        out.rich.push(&OBJECT.to_string(), look);
    }

    fn table(&mut self, n: &Node, rels: &Rels) -> Table {
        let pr = n.kid("tblPr");
        // Its style, with what that one is based on.
        let (mut whole, mut room, mut parts) = (TableLook::default(), [None; 4], HashMap::<String, TableLook>::new());
        let mut at = pr.and_then(|p| p.kid("tblStyle")).and_then(|s| s.val()).or(Some("TableNormal"));
        for _ in 0..12 {
            let Some(s) = at.and_then(|i| self.styles.get(i)) else { break };
            let join = |a: &TableLook, b: &TableLook| TableLook { run: a.run.over(&b.run), para: a.para.over(&b.para), cell: CellLook { shade: a.cell.shade.or(b.cell.shade), borders: borders_over(&a.cell.borders, &b.cell.borders) } };
            whole = join(&whole, &TableLook { run: s.run.clone(), para: s.para.clone(), cell: s.table.cell.clone() });
            for (k, v) in &s.parts {
                let e = parts.entry(k.clone()).or_default();
                *e = join(e, v);
            }
            room = std::array::from_fn(|i| room[i].or(s.room[i]));
            at = s.based_on.as_deref();
        }
        let own_room = cell_room(pr.and_then(|p| p.kid("tblCellMar")));
        let room: [f32; 4] = std::array::from_fn(|i| own_room[i].or(room[i]).unwrap_or(if i % 2 == 1 { 5.4 } else { 0. }));
        let edges = borders_over(&borders(pr.and_then(|p| p.kid("tblBorders"))), &whole.cell.borders);
        // Which parts of the style show.
        let set = pr.and_then(|p| p.kid("tblLook"));
        let bits = set.and_then(|l| l.val()).and_then(|v| u32::from_str_radix(v, 16).ok());
        let has = |name: &str, bit: u32, or: bool| set.and_then(|l| l.attr(name)).map(|v| v == "1" || v == "true").or(bits.map(|b| b & bit != 0)).unwrap_or(or);
        let (first_row, last_row, first_col, last_col) = (has("firstRow", 0x20, true), has("lastRow", 0x40, false), has("firstColumn", 0x80, true), has("lastColumn", 0x100, false));
        let (no_rows, no_cols) = (has("noHBand", 0x200, false), has("noVBand", 0x400, true));

        let cols: Vec<f32> = n.kid("tblGrid").into_iter().flat_map(|g| g.all("gridCol")).map(|c| twips(c, "w").unwrap_or(0.)).collect();
        let mut rows_in: Vec<&Node> = Vec::new();
        fn find_rows<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
            for k in &n.kids {
                match &*k.name {
                    "tr" => out.push(k),
                    "sdt" | "sdtContent" | "ins" | "customXml" => find_rows(k, out),
                    _ => {}
                }
            }
        }
        find_rows(n, &mut rows_in);
        let count = rows_in.len();
        let mut rows = Vec::new();
        for (ri, r) in rows_in.into_iter().enumerate() {
            let trpr = r.kid("trPr");
            let mut row = Row {
                skip: trpr.and_then(|t| t.kid("gridBefore")).and_then(|g| g.num("val")).unwrap_or(0.) as usize,
                height: trpr.and_then(|t| t.kid("trHeight")).and_then(|h| Some((twips(h, "val")?, h.attr("hRule") == Some("exact")))),
                head: trpr.and_then(|t| t.kid("tblHeader")).is_some_and(|h| h.on()),
                whole: trpr.and_then(|t| t.kid("cantSplit")).is_some_and(|h| h.on()),
                cells: Vec::new(),
            };
            let mut cells: Vec<&Node> = Vec::new();
            fn find_cells<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
                for k in &n.kids {
                    match &*k.name {
                        "tc" => out.push(k),
                        "sdt" | "sdtContent" | "ins" | "customXml" => find_cells(k, out),
                        _ => {}
                    }
                }
            }
            find_cells(r, &mut cells);
            let n_cells = cells.len();
            let mut col = row.skip;
            for (ci, c) in cells.into_iter().enumerate() {
                let tcpr = c.kid("tcPr");
                let span = tcpr.and_then(|t| t.kid("gridSpan")).and_then(|g| g.num("val")).unwrap_or(1.).max(1.) as usize;
                // The parts of the style this cell is in, the strongest first.
                let (is_first, is_last) = (first_row && ri == 0, last_row && ri + 1 == count);
                let (is_left, is_right) = (first_col && ci == 0, last_col && ci + 1 == n_cells);
                let mut on: Vec<&str> = Vec::new();
                for (yes, name) in [
                    (is_first, "firstRow"),
                    (is_last, "lastRow"),
                    (is_left, "firstCol"),
                    (is_right, "lastCol"),
                    (!no_rows && !is_first && !is_last && (ri - first_row as usize % (ri + 1)) % 2 == 0, "band1Horz"),
                    (!no_rows && !is_first && !is_last && (ri - first_row as usize % (ri + 1)) % 2 == 1, "band2Horz"),
                    (!no_cols && !is_left && !is_right && col % 2 == first_col as usize, "band1Vert"),
                    (!no_cols && !is_left && !is_right && col % 2 != first_col as usize, "band2Vert"),
                ] {
                    if yes {
                        on.push(name);
                    }
                }
                let mut look = TableLook::default();
                let own = self.cell_look(tcpr);
                look.cell = own;
                for p in on.iter().filter_map(|p| parts.get(*p)) {
                    look.run = look.run.over(&p.run);
                    look.para = look.para.over(&p.para);
                    look.cell.shade = look.cell.shade.or(p.cell.shade);
                    // A part's inner lines are only inside it.
                    let mut b = p.cell.borders;
                    for (side, inner, edge) in [(1, 5, ci == 0), (3, 5, ci + 1 == n_cells)] {
                        if !edge && b[inner].is_some() {
                            b[side] = b[inner];
                        }
                    }
                    look.cell.borders = borders_over(&look.cell.borders, &b);
                }
                look.run = look.run.over(&whole.run);
                look.para = look.para.over(&whole.para);
                let shade = look.cell.shade.or(whole.cell.shade).flatten();
                // Its sides: its own, or the table's (its edges outside, its lines inside).
                let table_side = [if ri == 0 { edges[0] } else { edges[4] }, if ci == 0 { edges[1] } else { edges[5] }, if ri + 1 == count { edges[2] } else { edges[4] }, if ci + 1 == n_cells { edges[3] } else { edges[5] }];
                let sides: Borders = std::array::from_fn(|i| if i < 4 { look.cell.borders[i].or(table_side[i]) } else { None });
                let cell_rooms = cell_room(tcpr.and_then(|t| t.kid("tcMar")));
                row.cells.push(Cell {
                    blocks: self.blocks(c, rels, &look),
                    shade,
                    span,
                    merge: match tcpr.and_then(|t| t.kid("vMerge")) {
                        Some(m) if m.val() == Some("restart") => Merge::Start,
                        Some(_) => Merge::Goes,
                        None => Merge::None,
                    },
                    stand: match tcpr.and_then(|t| t.kid("vAlign")).and_then(|v| v.val()) {
                        Some("center") => 1,
                        Some("bottom") => 2,
                        _ => 0,
                    },
                    borders: sides,
                    room: std::array::from_fn(|i| cell_rooms[i].unwrap_or(room[i])),
                });
                col += span;
            }
            rows.push(row);
        }
        let w = pr.and_then(|p| p.kid("tblW"));
        let want = w.and_then(|w| {
            let v: f32 = w.attr("w")?.trim_end_matches('%').parse().ok()?;
            match w.attr("type") {
                _ if v <= 0. => None,
                Some("pct") => Some(-(if w.attr("w")?.ends_with('%') { v / 100. } else { v / 5000. })),
                Some("dxa") => Some(v / 20.),
                _ => None,
            }
        });
        let align = match pr.and_then(|p| p.kid("jc")).and_then(|j| j.val()) {
            Some("center") => 1,
            Some("right" | "end") => 2,
            _ => 0,
        };
        Table { rows, cols, want, align, indent: pr.and_then(|p| p.kid("tblInd")).and_then(|i| twips(i, "w")).unwrap_or(0.) }
    }

    fn section(&self, n: &Node, rels: &Rels, before: Option<&Section>) -> Section {
        let (size, mar) = (n.kid("pgSz"), n.kid("pgMar"));
        let m = |k, or| mar.and_then(|m| twips(m, k)).unwrap_or(or);
        let w = size.and_then(|s| twips(s, "w")).unwrap_or(612.).clamp(72., 4000.);
        let h = size.and_then(|s| twips(s, "h")).unwrap_or(792.).clamp(72., 4000.);
        let gutter = m("gutter", 0.);
        let margin = [m("top", 72.), m("left", 72.) + gutter, m("bottom", 72.), m("right", 72.)];
        let named = |kind: &str| {
            let mut out: [Option<String>; 3] = Default::default();
            for r in n.all(kind) {
                let i = match r.attr("type") {
                    Some("first") => 1,
                    Some("even") => 2,
                    _ => 0,
                };
                out[i] = r.attr("r:id").and_then(|id| rels.get(id)).map(|t| t.1.clone());
            }
            // Not said: as in the section before.
            if let Some(b) = before {
                let old = if kind == "headerReference" { &b.headers } else { &b.footers };
                for i in 0..3 {
                    out[i] = out[i].take().or_else(|| old[i].clone());
                }
            }
            out
        };
        let text_w = (w - margin[1] - margin[3]).max(36.);
        let c = n.kid("cols");
        let count = c.and_then(|c| c.num("num")).unwrap_or(1.).clamp(1., 12.) as usize;
        let space = c.and_then(|c| twips(c, "space")).unwrap_or(36.);
        let own: Vec<(f32, f32)> = c.into_iter().flat_map(|c| c.all("col")).map(|c| (twips(c, "w").unwrap_or(0.), twips(c, "space").unwrap_or(0.))).collect();
        let cols = if own.len() == count && count > 1 {
            let mut x = 0.;
            own.iter()
                .map(|(w, s)| {
                    let at = x;
                    x += w + s;
                    (at, *w)
                })
                .collect()
        } else {
            let w = ((text_w - space * (count - 1) as f32) / count as f32).max(20.);
            (0..count).map(|i| (i as f32 * (w + space), w)).collect()
        };
        let numbers = n.kid("pgNumType");
        Section {
            w,
            h,
            margin,
            header: m("header", 36.),
            footer: m("footer", 36.),
            headers: named("headerReference"),
            footers: named("footerReference"),
            first_differs: n.kid("titlePg").is_some_and(|t| t.on()),
            goes_on: n.kid("type").and_then(|t| t.val()) == Some("continuous"),
            cols,
            start: numbers.and_then(|p| p.num("start")).map(|v| v as usize),
            numbers: numbers.and_then(|p| p.attr("fmt")).unwrap_or("decimal").to_string(),
        }
    }
}

/// The parts of a picture cut off, from its fill.
pub fn crop(fill: &Node) -> [f32; 4] {
    let r = fill.kid("srcRect");
    ["l", "t", "r", "b"].map(|k| (r.and_then(|r| r.num(k)).unwrap_or(0.) / 100_000.).clamp(0., 0.95))
}

/// A field worked out here, by its instruction.
fn field(instruction: &str) -> Option<char> {
    match instruction.split_whitespace().next()?.to_uppercase().as_str() {
        "PAGE" => Some(FIELD_PAGE),
        "NUMPAGES" => Some(FIELD_PAGES),
        "SECTIONPAGES" => Some(FIELD_SECTION),
        _ => None,
    }
}

fn read_docx(path: &Path) -> Result<Document, String> {
    let mut zip = Zip::open(path)?;
    let x = zip.read("word/document.xml").ok_or("no document in this file (is it the old .doc format?)")?;
    let rels = relations(&mut zip, "word/document.xml");
    let mut part = |name: &str| zip.read(name).map(|x| Node::parse(&x));
    let theme = part("word/theme/theme1.xml");
    let fonts = |which: &str| theme.as_ref().and_then(|t| t.find(which)).and_then(|f| f.kid("latin")).and_then(|l| l.attr("typeface")).unwrap_or("").to_string();
    let (styles, lists, settings) = (part("word/styles.xml"), part("word/numbering.xml"), part("word/settings.xml"));
    let mut r = Reader {
        colors: Colors::new(theme.as_ref()),
        fonts: (fonts("majorFont"), fonts("minorFont")),
        zip,
        styles: HashMap::new(),
        lists: HashMap::new(),
        base_run: RunProps::default(),
        base_para: ParaProps::default(),
        default_para: "Normal".into(),
        media: Media::default(),
        counters: HashMap::new(),
        restarted: Default::default(),
        notes: 0,
        note_numbers: HashMap::new(),
        note: 0,
        fields: Vec::new(),
    };
    if let Some(s) = &styles {
        r.read_styles(s);
    }
    if let Some(l) = &lists {
        r.read_lists(l);
    }
    // (It marks every paragraph as never revised, and says nothing of the program that wrote it.)
    let google = String::from_utf8_lossy(&x[..x.len().min(1 << 16)]).contains("rsidDel=\"00000000\"") && r.zip.read("docProps/app.xml").is_none();
    let doc = Node::parse(&x);
    drop(x);
    let body = doc.at(&["document", "body"]).ok_or("no document in this file")?;
    // A section's settings are written at its end.
    let mut nodes = Vec::new();
    each_block(body, &mut |b| nodes.push(b));
    let mut sections: Vec<(Section, Vec<Block>)> = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    let plain = TableLook::default();
    for b in nodes {
        let end = match &*b.name {
            "sectPr" => Some(b),
            "tbl" => {
                blocks.push(Block::Table(Box::new(r.table(b, &rels))));
                None
            }
            _ => {
                let end = b.at(&["pPr", "sectPr"]);
                if let Some(p) = r.para(b, &rels, &plain) {
                    // An empty paragraph that only ends the section takes no room.
                    if end.is_none() || !p.rich.text.is_empty() || !p.floats.is_empty() {
                        blocks.push(Block::Para(Box::new(p)));
                    }
                }
                end
            }
        };
        if let Some(s) = end {
            let s = r.section(s, &rels, sections.last().map(|s| &s.0));
            sections.push((s, std::mem::take(&mut blocks)));
        }
    }
    if !blocks.is_empty() || sections.is_empty() {
        let s = r.section(&Node::default(), &rels, sections.last().map(|s| &s.0));
        sections.push((s, blocks));
    }
    r.fields.clear();
    let mut parts = HashMap::new();
    for file in sections.iter().flat_map(|(s, _)| s.headers.iter().chain(&s.footers)).flatten().cloned().collect::<std::collections::BTreeSet<_>>() {
        let Some(x) = r.zip.read(&file).map(|x| Node::parse(&x)) else { continue };
        let rels = relations(&mut r.zip, &file);
        let blocks = x.kids.first().map(|n| r.blocks(n, &rels, &plain)).unwrap_or_default();
        r.fields.clear();
        parts.insert(file, blocks);
    }
    let mut notes = HashMap::new();
    for (file, kind, tag) in [("word/footnotes.xml", 'f', "footnote"), ("word/endnotes.xml", 'e', "endnote")] {
        let Some(x) = r.zip.read(file).map(|x| Node::parse(&x)) else { continue };
        let rels = relations(&mut r.zip, file);
        for n in x.kids.iter().flat_map(|n| n.all(tag)).filter(|n| n.attr("type").is_none_or(|t| t == "normal")) {
            let id = format!("{kind}{}", n.attr("id").unwrap_or(""));
            r.note = r.note_numbers.get(&id).copied().unwrap_or(0);
            let blocks = r.blocks(n, &rels, &plain);
            notes.insert(id, blocks);
        }
    }
    let even_differs = settings.as_ref().and_then(|s| s.at(&["settings", "evenAndOddHeaders"])).is_some_and(|e| e.on());
    Ok(Document { sections, parts, notes, even_differs, google, media: r.media })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Item;

    pub fn made(name: &str, body: &str, more: &[(&str, &str)]) -> Pages {
        let p = std::env::temp_dir().join(format!("oskl-doc-{name}-{}.docx", std::process::id()));
        let doc = format!("<w:document><w:body>{body}</w:body></w:document>");
        let mut files = vec![("word/document.xml", doc.as_str())];
        files.extend_from_slice(more);
        crate::office::tests::zip(&p, &files);
        let d = read(&p, crate::pages::test_text()).unwrap();
        std::fs::remove_file(p).ok();
        d
    }

    /// The text on a page: (what, x, y, size, color, bold).
    fn texts(p: &crate::pages::Page) -> Vec<(String, f32, f32, f32, u32)> {
        p.items
            .iter()
            .filter_map(|i| match i {
                Item::Text(t) => Some((t.text.to_string(), t.x, t.y, t.size, u32::from(gpui::Rgba::from(t.runs[0].color)) >> 8)),
                _ => None,
            })
            .collect()
    }

    fn all(p: &crate::pages::Page) -> String {
        texts(p).into_iter().map(|t| t.0).collect::<Vec<_>>().join("|")
    }

    const PAGE: &str = r#"<w:pgSz w:w="6000" w:h="4000"/><w:pgMar w:top="1000" w:bottom="1000" w:left="1000" w:right="1000" w:header="400" w:footer="400"/>"#;

    #[test]
    fn documents_keep_their_styles_lists_and_tables() {
        let d = made(
            "look",
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Plan</w:t></w:r></w:p>
            <w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">Ship it </w:t></w:r><w:r><w:rPr><w:b/><w:color w:val="FF0000"/><w:highlight w:val="yellow"/></w:rPr><w:t>today</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Under</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Second</w:t></w:r></w:p>
            <w:tbl><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="1000"/></w:tblGrid>
              <w:tr><w:tc><w:tcPr><w:shd w:fill="D9E2F3"/></w:tcPr><w:p><w:r><w:t>Name</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Qty</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
            &[
                ("word/styles.xml", r#"<w:styles><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:rPr><w:color w:val="2F5496"/><w:sz w:val="32"/></w:rPr></w:style></w:styles>"#),
                ("word/numbering.xml", r#"<w:numbering><w:abstractNum w:abstractNumId="7"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="7"/></w:num></w:numbering>"#),
            ],
        );
        let page = &d.pages[0];
        assert_eq!((page.w, page.h), (612., 792.));
        let t = texts(page);
        // (A font standing in for a missing one is set smaller, to take the same room.)
        let near = if cfg!(target_os = "macos") { 1. } else { 4. };
        assert!(t[0].0 == "Plan" && t[0].1 == 72. && (t[0].2 - 72.).abs() < 4. && (t[0].3 - 16.).abs() < near, "the heading's style, at the page's margins: {t:?}");
        assert_eq!(t[0].4 & 0xF0F0F0, 0x205090);
        assert!(t[1].1 > 200., "in the middle: {t:?}");
        let read = all(page);
        for part in ["1.", "1.a)", "2.", "First", "Under", "Second", "Name", "Qty"] {
            assert!(read.contains(part), "{part} in {read}");
        }
        let (name, qty) = (t.iter().find(|t| t.0 == "Name").unwrap(), t.iter().find(|t| t.0 == "Qty").unwrap());
        assert_eq!((name.2, (qty.1 - name.1).round()), (qty.2, 100.), "cells side by side, as wide as their columns");
        assert!(page.items.iter().any(|i| matches!(i, Item::Fill { w: 100., color: 0xD9E2F3, .. })));
    }

    #[test]
    fn pages_have_headers_footers_and_numbers() {
        let long = r#"<w:p><w:r><w:t>Line</w:t></w:r></w:p>"#.repeat(20);
        let sect = format!(r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/><w:headerReference w:type="first" r:id="f"/><w:footerReference w:type="default" r:id="n"/>{PAGE}<w:titlePg/></w:sectPr>"#);
        let head = |t: &str| format!("<w:hdr><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:hdr>");
        let (h, f) = (head("Every page"), head("The cover"));
        let d = made(
            "heads",
            &format!(r#"{long}<w:p><w:r><w:br w:type="page"/></w:r><w:r><w:t>Alone</w:t></w:r></w:p>{sect}"#),
            &[
                ("word/_rels/document.xml.rels", r#"<Relationships><Relationship Id="h" Target="header1.xml"/><Relationship Id="f" Target="header2.xml"/><Relationship Id="n" Target="footer1.xml"/></Relationships>"#),
                ("word/header1.xml", &h),
                ("word/header2.xml", &f),
                (
                    "word/footer1.xml",
                    r#"<w:ftr><w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>9</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> of </w:t></w:r><w:fldSimple w:instr="NUMPAGES"><w:r><w:t>9</w:t></w:r></w:fldSimple></w:p></w:ftr>"#,
                ),
            ],
        );
        let n = d.pages.len();
        assert!(n >= 3, "{n} pages");
        assert_eq!((d.pages[0].w, d.pages[0].h), (300., 200.));
        assert!(all(&d.pages[0]).starts_with("The cover") && !all(&d.pages[0]).contains("Page "), "the first page has its own: {}", all(&d.pages[0]));
        let second = all(&d.pages[1]);
        assert!(second.starts_with("Every page") && second.replace('|', "").contains(&format!("Page 2 of {n}")), "{second}");
        assert!(all(&d.pages[n - 1]).contains("Alone") && !all(&d.pages[n - 1]).contains("Line"), "after a page break: {}", all(&d.pages[n - 1]));
        // Nothing runs into the margins.
        for p in &d.pages {
            assert!(texts(p).iter().filter(|t| t.0 == "Line").all(|t| t.2 >= 50. && t.2 < 150.));
        }
    }

    #[test]
    fn headings_stay_with_their_text_and_tables_go_on() {
        let line = r#"<w:p><w:r><w:t>Line</w:t></w:r></w:p>"#;
        let head = r#"<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>"#;
        // As many lines as leave room for the heading alone.
        let room = texts(&made("fit", &format!("{}<w:sectPr>{PAGE}</w:sectPr>", line.repeat(30)), &[]).pages[0]).len();
        let d = made("keep", &format!("{}{head}{line}<w:sectPr>{PAGE}</w:sectPr>", line.repeat(room - 1)), &[]);
        assert!(!all(&d.pages[0]).contains("Heading") && all(&d.pages[1]).starts_with("Heading|Line"), "{} / {}", all(&d.pages[0]), all(&d.pages[1]));

        let row = |t: &str, head: &str| format!(r#"<w:tr><w:trPr>{head}</w:trPr><w:tc><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc></w:tr>"#);
        let rows: String = (0..20).map(|i| row(&format!("r{i}"), "")).collect();
        let d = made("rows", &format!(r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{}{rows}</w:tbl><w:sectPr>{PAGE}</w:sectPr>"#, row("Name", "<w:tblHeader/>")), &[]);
        assert!(d.pages.len() > 1);
        assert!(d.pages.iter().all(|p| all(p).starts_with("Name|r")), "its first row on every page");
        let read: Vec<String> = d.pages.iter().flat_map(|p| texts(p)).map(|t| t.0).filter(|t| t.starts_with('r')).collect();
        assert_eq!(read, (0..20).map(|i| format!("r{i}")).collect::<Vec<_>>(), "every row once, in order");
    }

    #[test]
    fn a_page_break_and_a_new_section_make_one_page() {
        let (line, turn) = (r#"<w:p><w:r><w:t>Line</w:t></w:r></w:p>"#, r#"<w:r><w:br w:type="page"/></w:r>"#);
        // As Google Docs ends a cover: both in the same paragraph.
        let cover = format!(r#"<w:p><w:pPr><w:sectPr>{PAGE}</w:sectPr></w:pPr>{turn}</w:p>"#);
        let count = |name: &str, body: String| made(name, &format!("{body}<w:sectPr>{PAGE}</w:sectPr>"), &[]).pages.iter().map(all).collect::<Vec<_>>();
        assert_eq!(count("cover", format!("{line}{cover}{line}")), ["Line", "Line"], "no empty page between");
        assert_eq!(count("break", format!("{line}<w:p>{turn}</w:p>{line}")), ["Line", "Line"]);
        assert_eq!(count("two", format!("{line}<w:p>{turn}</w:p><w:p>{turn}</w:p>{line}")), ["Line", "", "Line"], "an empty page asked for is there");
        assert_eq!(count("middle", format!(r#"<w:p><w:r><w:t>One</w:t></w:r>{turn}<w:r><w:t>Two</w:t></w:r></w:p>"#)), ["One", "Two"]);
        assert_eq!(count("last", format!("{line}<w:p>{turn}</w:p>")), ["Line"], "nothing after it: no page for that");
    }

    #[test]
    fn a_heading_waits_for_the_three_lines_that_stay_together() {
        // Three lines can't leave one alone: with room for two of them, the heading goes along.
        let line = r#"<w:p><w:r><w:t>Line</w:t></w:r></w:p>"#;
        let room = texts(&made("fit3", &format!("{}<w:sectPr>{PAGE}</w:sectPr>", line.repeat(30)), &[]).pages[0]).len();
        let three = r#"<w:p><w:r><w:t>a</w:t><w:br/><w:t>b</w:t><w:br/><w:t>c</w:t></w:r></w:p>"#;
        let d = made("three", &format!(r#"{}<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>{three}<w:sectPr>{PAGE}</w:sectPr>"#, line.repeat(room - 3)), &[]);
        assert!(all(&d.pages[1]).starts_with("Heading|a|b|c"), "{}", all(&d.pages[1]));
    }

    /// Measured on documents that Google Docs made into PDFs.
    #[test]
    fn a_document_of_google_docs_is_spaced_as_there() {
        let para = |t: &str, before: u32, after: u32, more: &str| format!(r#"<w:p MARK><w:pPr>{more}<w:spacing w:before="{before}" w:after="{after}"/></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#);
        let line = r#"<w:pBdr><w:bottom w:val="single" w:sz="10" w:space="6" w:color="0000FF"/></w:pBdr>"#;
        let body = format!("{}{}{}{}<w:sectPr>{PAGE}</w:sectPr>", para("One", 0, 200, ""), para("Two", 120, 100, ""), para("Three", 240, 0, line), para("Four", 0, 0, ""));
        let gaps = |name: &str, mark: &str, more: &[(&str, &str)]| {
            let y: Vec<f32> = texts(&made(name, &body.replace("MARK", mark), more).pages[0]).iter().map(|t| t.2).collect();
            let h = y[3] - y[2];
            (y[1] - y[0], y[2] - y[1], h)
        };
        let word = gaps("word", "", &[]);
        let google = gaps("google", r#"w:rsidDel="00000000""#, &[]);
        let near = |a: f32, b: f32| (a - b).abs() < 0.05;
        // After 10 and before 6: 16 in Word, 10 there. After 5 and before 12: 17, and 12.
        assert!(near(word.0 - google.0, 6.) && near(word.1 - google.1, 5.), "{word:?} {google:?}");
        // The line under a heading has its own room: 6, and its width in whole pixels.
        assert!(near(google.2 - word.2, 7.5), "{word:?} {google:?}");
        // One that Word wrote after is Word's.
        assert_eq!(gaps("both", r#"w:rsidDel="00000000""#, &[("docProps/app.xml", "<Properties/>")]), word);
    }

    #[test]
    fn headings_are_listed_with_their_places() {
        let head = |style: &str, t: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#);
        let styles = r#"<w:styles><w:style w:type="paragraph" w:styleId="H1"><w:name w:val="heading 1"/></w:style><w:style w:type="paragraph" w:styleId="H3"><w:name w:val="heading 3"/></w:style><w:style w:type="paragraph" w:styleId="Mine"><w:name w:val="Shelf"/><w:basedOn w:val="H1"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style></w:styles>"#;
        let d = made("toc", &format!(r#"{}<w:p><w:r><w:t>text</w:t></w:r></w:p>{}{}<w:p><w:r><w:br w:type="page"/></w:r></w:p>{}<w:sectPr>{PAGE}</w:sectPr>"#, head("H1", "1. Books"), head("Mine", "Atlases"), head("H1", " "), head("H3", "1.1. Maps")), &[("word/styles.xml", styles)]);
        assert_eq!(d.heads.iter().map(|h| (h.level, h.text.as_ref(), h.page)).collect::<Vec<_>>(), [(1, "1. Books", 0), (2, "Atlases", 0), (3, "1.1. Maps", 1)], "by their style's name or its level; not an empty one");
        assert!(d.heads[1].y > d.heads[0].y && (d.heads[2].y - 50.).abs() < 1.);
    }
}
