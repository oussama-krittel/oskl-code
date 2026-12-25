use super::*;

// ---------------------------------------------------------------- Markdown elsewhere

/// Markdown parsed once and drawn in another view (a pull request's conversation, a preview box).
pub struct Markdown(pub(super) Vec<Block>);

impl Markdown {
    /// The blocks in a column; relative links and pictures are from `base`, files open with `open`.
    pub fn render(&self, base: &Path, images: &Entity<RetainAllImageCache>, open: Opener) -> AnyElement {
        self.render_in(base, images, open, None, 0, 720.).0
    }

    /// `render`, its text selectable (dragged across, ⌘C) as part of `sel`; `first_line` puts
    /// it in reading order among the others on the page.
    pub fn render_selectable(&self, base: &Path, images: &Entity<RetainAllImageCache>, open: Opener, sel: &crate::sel::Selection, first_line: u64) -> AnyElement {
        self.render_in(base, images, open, Some(sel.clone()), first_line, 720.).0
    }

    /// `render` in the width there is, with the pictures it's made of (to let go of later).
    pub(super) fn render_wide(&self, images: &Entity<RetainAllImageCache>, wide: f32) -> (AnyElement, Vec<PathBuf>) {
        self.render_in(Path::new(""), images, Rc::new(|_, _, _, _| {}), None, 0, wide)
    }

    pub(super) fn render_in(&self, base: &Path, images: &Entity<RetainAllImageCache>, open: Opener, sel: Option<crate::sel::Selection>, first_line: u64, wide: f32) -> (AnyElement, Vec<PathBuf>) {
        let mut r = Renderer {
            sel,
            line: first_line,
            cell: None,
            base: base.to_path_buf(),
            open,
            n: 0,
            color: theme::fg(),
            boxes: Default::default(),
            ready: Default::default(),
            decoded: Default::default(),
            sharp_zoom: 1.,
            text_scale: 1.,
            text_w: wide,
            wanted: Vec::new(),
            images: images.clone(),
            shown: Vec::new(),
            // shortcut: every diagram counts as on screen (a PR's few), upgrade by measuring the view if a page has many.
            everywhere: true,
            jump: None,
            toggle: None,
            enlarge: None,
            plain: false,
            near: Bounds::new(point(gpui::px(-1e6), gpui::px(-1e6)), size(gpui::px(2e6), gpui::px(2e6))),
            keep: Bounds::new(point(gpui::px(-1e6), gpui::px(-1e6)), size(gpui::px(2e6), gpui::px(2e6))),
            paras: 0,
            list_depth: 0,
            wrap: true,
            strong: FontWeight::SEMIBOLD,
        };
        // Beside the interface (a pull request, a chat): its sizes follow the interface zoom.
        PAGE_SCALE.with(|s| s.set(ui::scale()));
        let children: Vec<AnyElement> = self
            .0
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let above = if i > 0 && matches!(b, Block::Heading(..)) { 6. } else { 0. };
                div().flex().flex_col().pt(px(above)).child(r.block(b)).into_any_element()
            })
            .collect();
        let el = div().flex().flex_col().gap(px(8.)).font_family(PROSE_FONT).text_size(px(13.)).line_height(relative(1.5)).text_color(theme::fg()).children(children).into_any_element();
        PAGE_SCALE.with(|s| s.set(1.));
        (el, r.shown)
    }
}

impl Markdown {
    /// GitHub-style text (a pull request's description, its comments): ```mermaid fences are
    /// drawn, once `fetch_waiting` has drawn them (a placeholder meanwhile).
    pub fn parse_doc(text: &str) -> Self {
        Markdown(parse(text))
    }

    /// Draws the diagrams and downloads the web pictures that parsed or drawn documents are
    /// waiting for, in the background; `done` runs after each (parse again to show it).
    pub fn fetch_waiting<T: 'static>(cx: &mut Context<T>, done: fn(&mut T, &mut Context<T>)) {
        for job in PENDING.with(|p| std::mem::take(&mut *p.borrow_mut())) {
            let draw = cx.background_executor().spawn(async move { job.draw() });
            cx.spawn(async move |this, cx| {
                let _ = draw.await;
                this.update(cx, |v, cx| done(v, cx)).ok();
            })
            .detach();
        }
        for url in REMOTE_WANTED.with(|w| std::mem::take(&mut *w.borrow_mut())) {
            if !REMOTE_BUSY.lock().unwrap().insert(url.clone()) {
                continue;
            }
            let file = remote_image_file(&url);
            let get = cx.background_executor().spawn(async move {
                let ok = std::panic::catch_unwind(|| download_image(&url, &file)).unwrap_or(false);
                REMOTE_BUSY.lock().unwrap().remove(&url);
                if !ok {
                    REMOTE_FAILED.lock().unwrap().insert(url);
                }
                ok
            });
            cx.spawn(async move |this, cx| {
                if get.await {
                    this.update(cx, |v, cx| done(v, cx)).ok();
                }
            })
            .detach();
        }
    }
}

// ---------------------------------------------------------------- Markdown model

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Style {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) code: bool,
    pub(super) strike: bool,
    pub(super) link: bool,
}

/// Inline text: the string, styled runs (byte lengths) and link ranges.
#[derive(Clone, Debug, Default)]
pub(super) struct Inline {
    pub(super) text: String,
    pub(super) runs: Vec<(usize, Style)>,
    pub(super) links: Vec<(Range<usize>, String)>,
}

#[derive(Clone, Debug)]
pub(super) struct Item {
    pub(super) task: Option<bool>,
    /// The source line (0-based) the item starts on: where a task's box is written.
    pub(super) line: usize,
    pub(super) blocks: Vec<Block>,
}

#[derive(Clone, Debug)]
pub(super) enum Block {
    Heading(u8, Inline),
    Para(Inline),
    /// Code (tabs expanded) and the language its fence names.
    Code(String, Option<String>),
    /// The page's front matter (`---` at its start): names and values.
    Front(Vec<(String, String)>),
    /// A quote, or (GitHub's `> [!NOTE]`…) a callout of that kind.
    Quote(Option<BlockQuoteKind>, Vec<Block>),
    /// A footnote's text (`[^1]: …`), gathered at the end of the page.
    Footnote(String, Vec<Block>),
    List(Option<u64>, Vec<Item>),
    Rule,
    /// Column alignment, then rows (the first is the header).
    Table(Vec<Alignment>, Vec<Vec<Inline>>),
    /// HTML's `<p align="center">` (or right): what's inside, aligned.
    Align(Alignment, Vec<Block>),
    /// HTML's `<img>`: where, its alt text, and the width and height it asks for.
    /// `link`: a picture inside a link (a badge) opens it.
    Img { url: String, alt: String, w: Option<f32>, h: Option<f32>, link: Option<String> },
    /// Pictures side by side (badges, a row of screenshots).
    Row(Vec<Block>),
    /// A ```mermaid fence: the drawn diagram, or why it couldn't be (and its source).
    Mermaid(Result<Diagram, String>, String),
    /// A diagram still being drawn (in the background), by its text.
    MermaidPending,
}

/// A Mermaid diagram drawn to an SVG file (temporary, freed when no longer shown).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Diagram {
    pub(super) path: PathBuf,
    pub(super) w: f32,
    pub(super) h: f32,
    /// The picture this one replaces (another theme's colors, the text before an edit): it
    /// stays on screen, at this one's size, until this one has loaded, so nothing moves or
    /// goes blank meanwhile.
    pub(super) stand_in: Option<Box<Diagram>>,
}

pub(super) enum Frame {
    Quote(Option<BlockQuoteKind>, Vec<Block>),
    Note(String, Vec<Block>),
    List(Option<u64>, Vec<Item>),
    Item(Option<bool>, Vec<Block>, usize),
    Table(Vec<Alignment>, Vec<Vec<Inline>>, Vec<Inline>),
}

#[derive(Default)]
pub(super) struct Builder {
    pub(super) out: Vec<Block>,
    /// ```mermaid fences stay code (the chat draws no diagrams).
    pub(super) no_diagrams: bool,
    /// Inline code naming a file in this folder becomes a link to it (the chat).
    pub(super) files_in: Option<PathBuf>,
    /// Diagrams met so far.
    pub(super) diagrams: usize,
    pub(super) stack: Vec<Frame>,
    pub(super) inline: Option<Inline>,
    pub(super) heading: Option<u8>,
    pub(super) bold: u32,
    pub(super) italic: u32,
    pub(super) strike: u32,
    pub(super) links: Vec<String>,
    /// Inline HTML in the text: open `<a>` links, and `<code>`/`<kbd>` spans.
    pub(super) html_links: u32,
    pub(super) html_code: u32,
    pub(super) code: Option<(Option<String>, String)>,
    /// A picture being read: where, its alt text, and the link it's inside (a badge).
    pub(super) image: Option<(String, String, Option<String>)>,
    /// Images met in the paragraph being read: drawn as blocks after it.
    pub(super) images: Vec<Block>,
    pub(super) html: Option<String>,
    /// Where the event being read starts in the text, the text's line ends, and the lines before
    /// the text (a page's front matter): to say which source line a block or item is on.
    pub(super) at: usize,
    pub(super) newlines: Vec<usize>,
    pub(super) base: usize,
    /// The source line each top-level block of `out` starts on, and where the one being read did.
    pub(super) lines: Vec<usize>,
    pub(super) top: usize,
}

pub(super) fn parse(text: &str) -> Vec<Block> {
    parse_with(text, None)
}

pub(super) fn parse_with(text: &str, files_in: Option<&Path>) -> Vec<Block> {
    parse_lines(text, files_in, 0, false).0
}

/// The blocks, and the source line each starts on (`base` lines come before `text`). `wiki`:
/// `[[name]]` is a link to another page of the project (a page, not a chat or a PR's text).
pub(super) fn parse_lines(text: &str, files_in: Option<&Path>, base: usize, wiki: bool) -> (Vec<Block>, Vec<usize>) {
    let mut b = Builder { no_diagrams: files_in.is_some(), files_in: files_in.map(Path::to_path_buf), base, newlines: text.match_indices('\n').map(|(i, _)| i).collect(), ..Default::default() };
    let mut opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES | Options::ENABLE_GFM;
    if wiki {
        opts |= Options::ENABLE_WIKILINKS;
    }
    for (ev, range) in Parser::new_ext(text, opts).into_offset_iter() {
        b.at = range.start;
        b.event(ev);
    }
    b.flush_inline();
    // Footnotes at the end of the page, under a line, as on GitHub.
    let (notes, mut out): (Vec<(Block, usize)>, Vec<(Block, usize)>) = b.out.into_iter().zip(b.lines).partition(|(b, _)| matches!(b, Block::Footnote(..)));
    if let Some((_, first)) = notes.first() {
        out.push((Block::Rule, *first));
        out.extend(notes);
    }
    out.into_iter().unzip()
}

/// A Markdown file: its front matter, then its text. A long list comes in parts, so only the
/// part on screen is drawn.
// shortcut: one huge table or code block is still drawn whole, split them too if such pages feel slow.
pub(super) fn parse_page(text: &str) -> (Vec<Block>, Vec<usize>) {
    let (front, body) = front_matter(text).unwrap_or_default();
    let (mut out, mut lines) = (Vec::new(), Vec::new());
    if !front.is_empty() {
        out.push(Block::Front(front));
        lines.push(0);
    }
    let (src, base) = if body.is_empty() && out.is_empty() { (text, 0) } else { (body, text[..text.len() - body.len()].matches('\n').count()) };
    let (blocks, block_lines) = parse_lines(src, None, base, true);
    for (b, line) in blocks.into_iter().zip(block_lines) {
        match b {
            Block::List(start, items) => {
                for (k, part) in items.chunks(LIST_PART).enumerate() {
                    out.push(Block::List(start.map(|n| n + (k * LIST_PART) as u64), part.to_vec()));
                    lines.push(if k == 0 { line } else { part[0].line });
                }
            }
            b => {
                out.push(b);
                lines.push(line);
            }
        }
    }
    (out, lines)
}

pub(super) const LIST_PART: usize = 40;

/// The `---` block of `name: value` lines a page may start with, and the text after it. Anything
/// else between the lines: not front matter (a rule, a heading).
pub(super) fn front_matter(text: &str) -> Option<(Vec<(String, String)>, &str)> {
    let mut rest = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut line = || {
        let (l, after) = rest.split_once('\n')?;
        rest = after;
        Some(l.trim_end())
    };
    if line()? != "---" {
        return None;
    }
    let mut out: Vec<(String, String)> = Vec::new();
    loop {
        let l = match line() {
            Some(l) => l,
            // The closing line may be the file's last, without a line end.
            None if rest.trim_end() == "---" => {
                rest = "";
                break;
            }
            None => return None,
        };
        if l == "---" || l == "..." {
            break;
        }
        if l.trim().is_empty() || l.starts_with('#') {
            continue;
        }
        let nested = l.starts_with([' ', '\t', '-']);
        match l.split_once(':').filter(|(k, v)| !nested && !k.contains(' ') && (v.is_empty() || v.starts_with(' '))) {
            Some((k, v)) => {
                let v = v.trim();
                let v = v.strip_prefix('[').and_then(|v| v.strip_suffix(']')).unwrap_or(v);
                out.push((k.to_string(), v.trim_matches(['"', '\'']).to_string()));
            }
            // A list, or text going on: part of the value before.
            None => {
                let (_, v) = out.last_mut().filter(|_| nested)?;
                let part = l.trim().trim_start_matches("- ").trim_matches(['"', '\'']);
                if v.is_empty() || v == "|" || v == ">" {
                    *v = part.to_string();
                } else {
                    *v = format!("{v}, {part}");
                }
            }
        }
    }
    Some((out, rest))
}

/// What's in a page before one of its blocks: lines of text, ids and paragraphs given out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Count {
    pub(super) line: u64,
    pub(super) n: usize,
    pub(super) paras: usize,
}

/// A piece of a page's text, numbered as the renderer numbers it.
#[derive(Debug)]
pub(super) struct Text {
    pub(super) order: crate::sel::Order,
    pub(super) text: String,
    pub(super) join: &'static str,
    pub(super) block: usize,
}

pub(super) struct Head {
    pub(super) level: u8,
    pub(super) text: String,
    pub(super) block: usize,
}

/// A page's text in reading order (to select, copy and search it without drawing it), its
/// headings, and where each block's numbering starts (so a block can be drawn without those
/// before it). The numbers are `Renderer::block`'s: both change together.
#[derive(Default)]
pub(super) struct Index {
    pub(super) texts: Vec<Text>,
    pub(super) heads: Vec<Head>,
    /// Headings and footnotes by their anchor: the block they're in.
    pub(super) anchors: std::collections::HashMap<String, usize>,
    pub(super) slugs: std::collections::HashMap<String, usize>,
    /// One more than there are blocks: the last is the page's end.
    pub(super) starts: Vec<Count>,
    pub(super) diagrams: Vec<bool>,
    /// What each block's height depends on, and a guess at it until it's drawn.
    pub(super) keys: Vec<u64>,
    pub(super) guesses: Vec<f32>,
    pub(super) at: Count,
}

impl Index {
    pub(super) fn of(blocks: &[Block]) -> Self {
        let mut ix = Index::default();
        for (i, b) in blocks.iter().enumerate() {
            ix.starts.push(ix.at);
            let first = ix.texts.len();
            ix.add(b, i);
            let above = space_above(i.checked_sub(1).map(|p| &blocks[p]), b);
            let mut key = format!("{:?} {above}", std::mem::discriminant(b));
            let mut guess = 16.;
            for t in &ix.texts[first..] {
                key.push_str(&t.text);
                key.push('\n');
                guess += (1 + t.text.len() / 90) as f32 * 26.;
            }
            ix.keys.push(hash(&key));
            ix.guesses.push(guess);
            ix.diagrams.push(has_diagram(b));
        }
        ix.starts.push(ix.at);
        ix
    }

    pub(super) fn piece(&mut self, order: crate::sel::Order, text: &str, join: &'static str, block: usize) {
        self.texts.push(Text { order, text: text.to_string(), join, block });
    }

    pub(super) fn line(&mut self, text: &str, block: usize) {
        self.at.line += 1;
        self.piece((self.at.line, 0), text, "", block);
    }

    pub(super) fn code(&mut self, text: &str, block: usize) {
        self.at.n += 1;
        text.split('\n').for_each(|l| self.line(l, block));
    }

    pub(super) fn add(&mut self, b: &Block, block: usize) {
        match b {
            Block::Heading(level, inl) => {
                self.line(&inl.text, block);
                // A second "Usage" heading is "usage-1", as on GitHub.
                let base = slug(&inl.text);
                let seen = self.slugs.entry(base.clone()).or_insert(0);
                let anchor = if *seen == 0 { base } else { format!("{base}-{seen}") };
                *seen += 1;
                self.anchors.insert(anchor, block);
                self.heads.push(Head { level: *level, text: inl.text.clone(), block });
            }
            Block::Para(inl) => {
                self.at.paras += 1;
                self.line(&inl.text, block);
            }
            Block::Code(text, _) => self.code(text, block),
            Block::Front(rows) => {
                for (k, v) in rows {
                    self.line(k, block);
                    self.piece((self.at.line, 1), v, ": ", block);
                }
            }
            Block::Footnote(label, inner) => {
                self.anchors.insert(format!("fn-{}", label.to_lowercase()), block);
                inner.iter().for_each(|b| self.add(b, block));
            }
            Block::Quote(_, inner) | Block::Align(_, inner) | Block::Row(inner) => inner.iter().for_each(|b| self.add(b, block)),
            Block::List(_, items) => items.iter().flat_map(|i| &i.blocks).for_each(|b| self.add(b, block)),
            Block::Rule => {}
            Block::Table(_, rows) => {
                self.at.n += 1;
                for row in rows {
                    self.at.line += 1;
                    for (c, cell) in row.iter().enumerate() {
                        self.piece((self.at.line, c as u32), &cell.text, "\t", block);
                    }
                }
            }
            // A missing picture's note takes a line: kept free either way.
            Block::Img { link, .. } => {
                self.at.line += 1;
                self.at.n += link.is_some() as usize;
            }
            Block::Mermaid(Ok(_), _) | Block::MermaidPending => self.at.n += 1,
            Block::Mermaid(Err(_), src) => {
                self.at.n += 1;
                self.code(src, block);
            }
        }
    }

    /// The selected text, whether its blocks are drawn or not.
    pub(super) fn selected(&self, sel: &crate::sel::Selection) -> String {
        sel.text_of(self.texts.iter().map(|t| (t.order, &*t.text, t.join)))
    }
}

pub(super) fn has_diagram(b: &Block) -> bool {
    match b {
        Block::Mermaid(Ok(_), _) | Block::MermaidPending => true,
        Block::Quote(_, inner) | Block::Footnote(_, inner) | Block::Align(_, inner) | Block::Row(inner) => inner.iter().any(has_diagram),
        Block::List(_, items) => items.iter().flat_map(|i| &i.blocks).any(has_diagram),
        _ => false,
    }
}

/// How tall a page's blocks are at 100%, and the page width they were drawn at (0: a guess).
#[derive(Default)]
pub(super) struct Heights {
    pub(super) blocks: Vec<(f32, f32)>,
    /// The first block on screen, and how much those above it grew since the last frame.
    pub(super) first: usize,
    pub(super) shift: f32,
}

impl Heights {
    /// The page was read again: blocks that are still there keep their heights.
    pub(super) fn follow(&mut self, old: &Index, new: &Index) {
        let known: std::collections::HashMap<u64, (f32, f32)> = old.keys.iter().copied().zip(self.blocks.drain(..)).collect();
        self.blocks = new.keys.iter().zip(&new.guesses).map(|(k, guess)| known.get(k).copied().unwrap_or((*guess, 0.))).collect();
    }

    pub(super) fn measured(&mut self, i: usize, size: Size<Pixels>, zoom: f32) {
        let (h, w) = (size.height / gpui::px(1.) / zoom, size.width / gpui::px(1.) / zoom);
        if let Some(b) = self.blocks.get_mut(i) {
            let grew = (h - b.0) * zoom;
            *b = (h, w);
            // (Fractions of a point too: zoomed, every block is a little off, and they add up.)
            if i < self.first {
                self.shift += grew;
            }
        }
    }
}

/// The room above a block of a page: a heading stands apart from what's before it and close to
/// what it's about.
pub(super) fn space_above(before: Option<&Block>, b: &Block) -> f32 {
    match (before, b) {
        // Markdown Preview's rhythm at a 15 px body: a blank line (4) plus the block's own margin.
        (None, _) => 0.,
        (_, Block::Heading(..)) => 28.,
        // Parts of one long list.
        (Some(Block::List(..)), Block::List(..)) => 6.,
        (Some(Block::Footnote(..)), Block::Footnote(..)) => 6.,
        (Some(Block::Front(..)), _) => 28.,
        (_, Block::Quote(None, _)) => 22.,
        (_, Block::Table(..) | Block::Quote(Some(_), _) | Block::Mermaid(..) | Block::MermaidPending) => 28.,
        _ => 16.,
    }
}

/// The colors of a code block, kept for the ones drawn lately.
pub(super) fn code_spans(lang: &str, text: &str) -> Option<Arc<LineSpans>> {
    thread_local! {
        static KEPT: std::cell::RefCell<std::collections::HashMap<u64, Option<Arc<LineSpans>>>> = Default::default();
    }
    let lang = code_lang(lang)?;
    let key = hash(&format!("{lang:?}\n{text}"));
    if let Some(kept) = KEPT.with(|k| k.borrow().get(&key).cloned()) {
        return kept;
    }
    let spans = highlight::highlight(lang, text).map(Arc::new);
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        if k.len() > 500 {
            k.clear();
        }
        k.insert(key, spans.clone());
    });
    spans
}

/// GitHub's `:name:` emoji, the ones pull requests and READMEs use most.
pub(super) const EMOJI: &[(&str, &str)] = &[
    ("+1", "👍"), ("-1", "👎"), ("thumbsup", "👍"), ("thumbsdown", "👎"), ("white_check_mark", "✅"), ("heavy_check_mark", "✔️"), ("check", "✔️"),
    ("x", "❌"), ("warning", "⚠️"), ("rocket", "🚀"), ("bug", "🐛"), ("sparkles", "✨"), ("memo", "📝"), ("tada", "🎉"), ("construction", "🚧"),
    ("fire", "🔥"), ("lock", "🔒"), ("unlock", "🔓"), ("art", "🎨"), ("zap", "⚡"), ("recycle", "♻️"), ("boom", "💥"), ("bulb", "💡"), ("eyes", "👀"),
    ("point_right", "👉"), ("point_left", "👈"), ("information_source", "ℹ️"), ("no_entry", "⛔"), ("no_entry_sign", "🚫"), ("hammer", "🔨"),
    ("wrench", "🔧"), ("package", "📦"), ("arrow_up", "⬆️"), ("arrow_down", "⬇️"), ("arrow_right", "➡️"), ("arrow_left", "⬅️"), ("question", "❓"),
    ("exclamation", "❗"), ("heavy_plus_sign", "➕"), ("heavy_minus_sign", "➖"), ("link", "🔗"), ("camera", "📷"), ("clipboard", "📋"),
    ("chart_with_upwards_trend", "📈"), ("green_circle", "🟢"), ("red_circle", "🔴"), ("yellow_circle", "🟡"), ("large_blue_circle", "🔵"),
    ("star", "⭐"), ("heart", "❤️"), ("smile", "😄"), ("smiley", "😃"), ("wink", "😉"), ("thinking", "🤔"), ("pray", "🙏"), ("clap", "👏"),
    ("muscle", "💪"), ("100", "💯"), ("hourglass", "⌛"), ("stopwatch", "⏱️"), ("gear", "⚙️"), ("mag", "🔍"), ("books", "📚"), ("book", "📖"),
    ("pencil2", "✏️"), ("lipstick", "💄"), ("globe_with_meridians", "🌐"), ("iphone", "📱"), ("computer", "💻"), ("whale", "🐳"),
    ("white_circle", "⚪"), ("black_circle", "⚫"), ("ok", "🆗"), ("new", "🆕"), ("speech_balloon", "💬"), ("bell", "🔔"), ("key", "🔑"),
    ("shield", "🛡️"), ("test_tube", "🧪"), ("broom", "🧹"), ("rotating_light", "🚨"), ("adhesive_bandage", "🩹"), ("pushpin", "📌"),
    ("triangular_flag_on_post", "🚩"), ("label", "🏷️"), ("bookmark", "🔖"), ("calendar", "📅"), ("email", "📧"), ("lady_beetle", "🐞"),
];

/// The web addresses written out in plain text (GitHub links them): their byte ranges and
/// where they go (`www.` gets https). Trailing punctuation stays text.
pub(super) fn bare_urls(t: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while from < t.len() {
        let next = ["https://", "http://", "www."].iter().filter_map(|p| t[from..].find(p).map(|i| from + i)).min();
        let Some(start) = next else { break };
        // Only at the start of a word.
        if start > 0 && t[..start].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '/' || c == '@') {
            from = start + 1;
            continue;
        }
        let mut end = t[start..].find(|c: char| c.is_whitespace() || c == '<').map_or(t.len(), |i| start + i);
        while end > start {
            let last = t[..end].chars().last().unwrap_or(' ');
            let open = t[start..end].matches('(').count();
            let close = t[start..end].matches(')').count();
            if ".,:;!?\"'*_".contains(last) || (last == ')' && close > open) {
                end -= last.len_utf8();
            } else {
                break;
            }
        }
        let url = &t[start..end];
        let min = if url.starts_with("www.") { 6 } else { 10 };
        if url.len() >= min {
            out.push((start..end, if url.starts_with("www.") { format!("https://{url}") } else { url.to_string() }));
        }
        from = end.max(start + 1);
    }
    out
}

/// A finished line of text, as GitHub shows it: `:name:` emoji, and web addresses written out
/// plainly as links (not in code, not already in a link).
pub(super) fn polish(mut inl: Inline) -> Inline {
    // The style at a byte, and whether a range is all plain text (no code, no link).
    let style_at = |runs: &[(usize, Style)], at: usize| {
        let mut end = 0;
        runs.iter().find(|(len, _)| {
            end += len;
            at < end
        }).map(|(_, s)| *s)
    };
    // Emoji, from the end so earlier byte offsets stay right.
    let mut found: Vec<(Range<usize>, &str)> = Vec::new();
    let mut from = 0;
    while let Some(i) = inl.text[from..].find(':').map(|i| from + i) {
        let after = &inl.text[i + 1..];
        let n = after.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-'))).unwrap_or(after.len());
        let word_start = !inl.text[..i].chars().last().is_some_and(|c| c.is_alphanumeric());
        match EMOJI.iter().find(|(name, _)| *name == &after[..n]) {
            Some((_, e)) if n > 0 && word_start && after[n..].starts_with(':') => {
                found.push((i..i + n + 2, e));
                from = i + n + 2;
            }
            _ => from = i + 1,
        }
    }
    for (r, e) in found.into_iter().rev() {
        let Some(st) = style_at(&inl.runs, r.start) else { continue };
        if st.code || st.link {
            continue;
        }
        // The run holding it (a name split across styles is left alone).
        let mut start = 0;
        let Some(k) = inl.runs.iter().position(|(len, _)| {
            let hit = r.start >= start && r.end <= start + len;
            start += len;
            hit
        }) else { continue };
        let delta = e.len() as isize - r.len() as isize;
        inl.runs[k].0 = (inl.runs[k].0 as isize + delta) as usize;
        for (lr, _) in &mut inl.links {
            if lr.start >= r.end {
                *lr = ((lr.start as isize + delta) as usize)..((lr.end as isize + delta) as usize);
            }
        }
        inl.text.replace_range(r, e);
    }
    // Web addresses: link ranges, and their runs split to wear the link style.
    for (r, url) in bare_urls(&inl.text) {
        if inl.links.iter().any(|(l, _)| l.start < r.end && r.start < l.end) {
            continue;
        }
        let mut at = 0;
        if inl.runs.iter().any(|(len, s)| {
            let hit = s.code && at < r.end && r.start < at + len;
            at += len;
            hit
        }) {
            continue;
        }
        let mut runs = Vec::new();
        let mut at = 0;
        for (len, st) in inl.runs.drain(..) {
            let (a, b) = (at, at + len);
            for (x, y, link) in [(a, r.start.clamp(a, b), false), (r.start.clamp(a, b), r.end.clamp(a, b), true), (r.end.clamp(a, b), b, false)] {
                if y > x {
                    runs.push((y - x, Style { link: st.link || link, ..st }));
                }
            }
            at = b;
        }
        inl.runs = runs;
        inl.links.push((r, url));
    }
    inl.links.sort_by_key(|(r, _)| r.start);
    inl
}

/// The block a source line (0-based) is in: the last one starting at or above it.
pub(super) fn block_at(lines: &[usize], line: usize) -> usize {
    let mut best: Option<(usize, usize)> = None;
    for (i, &l) in lines.iter().enumerate() {
        if l <= line && best.is_none_or(|(_, b)| l > b) {
            best = Some((i, l));
        }
    }
    best.map_or(0, |b| b.0)
}

/// The column of the char inside `[ ]` on a task item's line, when it's ticked as `done` says.
pub(super) fn task_col(line: &str, done: bool) -> Option<usize> {
    crate::buffer::md_start(line)?.task.filter(|(_, d)| *d == done).map(|(col, _)| col)
}

/// The text with the task on source line `line` (0-based) ticked or unticked; None when that
/// line no longer is a task in the state the page showed.
pub(super) fn task_toggled(text: &str, line: usize, done: bool) -> Option<String> {
    let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
    let row = text[start..].split('\n').next()?;
    let col = task_col(row.trim_end_matches('\r'), done)?;
    let at = start + row.char_indices().nth(col)?.0;
    let mut out = text.to_string();
    out.replace_range(at..at + 1, if done { " " } else { "x" });
    Some(out)
}

/// A link's `%20`s and the like, as the text they stand for.
pub(super) fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A heading's anchor, as GitHub makes it: lower case, punctuation gone, spaces as dashes.
pub(crate) fn slug(text: &str) -> String {
    text.trim().to_lowercase().chars().filter_map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { Some(c) } else if c == ' ' { Some('-') } else { None }).collect()
}

/// The highlighting language of a fence (` ```ts `).
pub fn code_lang(lang: &str) -> Option<highlight::Lang> {
    let l = lang.to_ascii_lowercase();
    let ext = match l.as_str() {
        "typescript" => "ts",
        "javascript" | "jsx" | "mjs" => "js",
        "jsonc" | "json5" => "json",
        "scss" | "less" => "css",
        "xml" | "vue" | "svelte" => "html",
        "rust" => "rs",
        "python" => "py",
        "shell" | "zsh" | "console" | "bash" => "sh",
        "yml" => "yaml",
        "csharp" | "c#" => "cs",
        "ruby" => "rb",
        "kotlin" => "kt",
        other => other,
    };
    highlight::detect(Path::new(&format!("x.{ext}")))
}
