//! Previews: images shown as pictures instead of bytes, and live previews of Markdown and SVG
//! that follow the editor as you type (⇧⌘V in place, ⌘K V beside). Markdown is parsed with
//! pulldown-cmark and drawn with the app's own elements. Nothing is fetched from the network:
//! remote images show as links.

use crate::editor::Editor;
use crate::highlight::{self, LineSpans};
use crate::request::Request;
use crate::{headings, theme, ui};
use gpui::prelude::*;
use gpui_kit::component::scroll::ScrollableElement;
use gpui::*;
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

mod builder;
mod diagram;
mod images;
mod mermaid;
mod model;
pub use model::code_lang;
mod pages;
mod refresh;
mod drawings;
mod render;
mod tiles;
#[cfg(test)]
mod doc_tests;
#[cfg(test)]
mod gfm_tests;
#[cfg(test)]
mod shots;
#[cfg(test)]
mod tests;
use self::{builder::*, images::*, mermaid::*, model::*, render::*, tiles::*};
// Named, so they win over the same names in `gpui::*`.
use self::{images::hash, model::Style};
pub use self::{drawings::{Drawings, is_mermaid}, images::image_size, model::Markdown, render::Opener};
#[cfg_attr(target_os = "macos", allow(unused_imports))]
pub(crate) use self::mermaid::outline_text;
pub(crate) use self::{mermaid::mermaid_svg, model::slug, tiles::set_display_scale};

actions!(preview, [CopyText, SelectAllText, LineDown, LineUp, PageDown, PageUp, ToTop, ToBottom, ZoomIn, ZoomOut, ZoomFit]);

/// ⌘C / ⌘A in a preview: its text (Markdown, Word, PDF) or its cells (CSV, Excel).
pub fn bind_keys() {
    let c = Some("Preview");
    // Only a Markdown page: tables and sheets move between cells with these.
    let m = Some("Preview && markdown");
    // A picture or a diagram.
    let p = Some("Preview && picture");
    crate::keybindings::collect([
        crate::keybindings::kb("cmd-c", CopyText, c),
        crate::keybindings::kb("cmd-a", SelectAllText, c),
        // Markdown text: ⌘B is the sidebar's everywhere else. Listed here, after the workspace's
        // keys: a key without a context ties with one in the editor's, and the later one wins.
        crate::keybindings::kb("cmd-b", crate::editor::MdBold, Some("Editor && markdown")),
        crate::keybindings::kb("cmd-i", crate::editor::MdItalic, Some("Editor && markdown")),
        // A page read with the keyboard, like a browser.
        crate::keybindings::kb("down", LineDown, m),
        crate::keybindings::kb("up", LineUp, m),
        crate::keybindings::kb("pagedown", PageDown, m),
        crate::keybindings::kb("space", PageDown, m),
        crate::keybindings::kb("pageup", PageUp, m),
        crate::keybindings::kb("shift-space", PageUp, m),
        crate::keybindings::kb("home", ToTop, m),
        crate::keybindings::kb("cmd-up", ToTop, m),
        crate::keybindings::kb("end", ToBottom, m),
        crate::keybindings::kb("cmd-down", ToBottom, m),
        crate::keybindings::kb("=", ZoomIn, p),
        crate::keybindings::kb("+", ZoomIn, p),
        crate::keybindings::kb("-", ZoomOut, p),
        crate::keybindings::kb("0", ZoomFit, p),
    ]);
}

/// Prose in Markdown reads better in the system font than in the code font.
const PROSE_FONT: &str = theme::UI_FONT;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Image,
    Svg,
    Markdown,
    /// CSV / TSV, as a table.
    Table,
    /// Word and PowerPoint: their pages.
    Doc,
    /// Excel: its sheets as tables.
    Sheet,
    /// Its pages, drawn by macOS.
    Pdf,
    /// One Mermaid diagram of a Markdown page, in a tab of its own.
    Diagram,
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico" => Kind::Image,
        "svg" => Kind::Svg,
        "md" | "markdown" | "mdx" => Kind::Markdown,
        "csv" | "tsv" | "tab" => Kind::Table,
        "docx" | "docm" | "dotx" | "doc" | "pptx" | "pptm" | "ppsx" | "potx" | "ppt" => Kind::Doc,
        "xlsx" | "xlsm" | "xltx" | "xls" => Kind::Sheet,
        "pdf" => Kind::Pdf,
        _ => return None,
    })
}

/// Pictures open as a preview (there's no text to edit). Markdown and SVG open as text.
pub fn opens_as_preview(path: &Path) -> bool {
    matches!(kind_of(path), Some(Kind::Image | Kind::Doc | Kind::Sheet | Kind::Pdf))
}

pub fn is_markdown(path: &Path) -> bool {
    kind_of(path) == Some(Kind::Markdown)
}

/// Text files that can also be shown rendered.
pub fn has_preview(path: &Path) -> bool {
    matches!(kind_of(path), Some(Kind::Svg | Kind::Markdown | Kind::Table))
}

pub struct PreviewView {
    focus: FocusHandle,
    pub path: PathBuf,
    /// The revision shown, for a file opened from git (a commit, the index).
    pub rev: Option<String>,
    pub kind: Kind,
    /// The editor a Markdown / SVG preview follows; None shows the file on disk.
    pub source: Option<Entity<Editor>>,
    /// The text's editor this page took the tab of: Code puts it back, with what it can undo.
    /// (The page itself reads the file.)
    pub kept: Option<Entity<Editor>>,
    version: Option<u64>,
    blocks: Rc<Vec<Block>>,
    /// The Markdown page's text, headings and numbering, and how tall its blocks were drawn.
    index: Rc<Index>,
    heights: Rc<std::cell::RefCell<Heights>>,
    /// ⌘F: what's searched for, where it was found (a text of the index, a part of it) and the
    /// match shown.
    find: Option<regex::Regex>,
    hits: Vec<(usize, Range<usize>)>,
    hit: Option<usize>,
    /// The source line each block starts on, to go between the page and its text.
    lines: Vec<usize>,
    /// The editor's cursor row last looked at, and the one the page scrolls to once it's read again.
    followed: Option<usize>,
    follow: Option<usize>,
    /// The width of the whole view (the headings show beside the page when there's room).
    view_w: Rc<std::cell::Cell<f32>>,
    headings: headings::Headings,
    /// What the picture shows: the file, or a snapshot of the SVG being edited (a temp file,
    /// so it's drawn as sharply as files are).
    shown: PathBuf,
    /// A CSV's (or spreadsheet's) table.
    table: Option<Entity<crate::table::TableView>>,
    table_task: Option<Task<()>>,
    /// A Word document, as Word shows it.
    doc: Option<Entity<crate::pages::PagesView>>,
    pdf: Option<Entity<crate::pdf::PdfView>>,
    /// A diagram's Mermaid text and its drawing (None while it's drawn).
    pub(crate) diagram: String,
    drawn: Option<Result<Diagram, String>>,
    /// A picture's size on screen when it's fitted, and how much that scales its own size.
    fitted: std::cell::Cell<(f32, f32, f32)>,
    /// A picture being dragged: where the pointer was last; and whether the press moved it.
    pan: Option<Point<Pixels>>,
    panned: bool,
    /// The shown picture's own width and height (read once per file).
    natural: std::cell::RefCell<Option<(PathBuf, Option<(f32, f32)>)>>,
    snapshot: Option<PathBuf>,
    light: bool,
    /// The file changed on disk; reloaded on the next draw.
    stale: bool,
    /// The theme the page was built in: diagrams are redrawn in a new one's colors.
    theme: theme::Theme,
    info: String,
    scroll: ScrollHandle,
    refresh_task: Option<Task<()>>,
    /// Mermaid diagrams on show, to free the ones that go away (edited or closed).
    diagrams: Vec<PathBuf>,
    /// Pinch zoom of the whole page (1 = 100%), and where the page was drawn.
    zoom: f32,
    /// The code text size (⌘+, ⌘−): the page's text follows it, its code blocks are that size.
    font_size: f32,
    /// The page's width at 100% when zooming started (kept while zoomed), and its last width.
    locked_w: Option<f32>,
    page_w: Rc<std::cell::Cell<f32>>,
    area: Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// Where each diagram was last drawn (by its file), to draw only those near the screen.
    boxes: Rc<std::cell::RefCell<std::collections::HashMap<PathBuf, Bounds<Pixels>>>>,
    /// Each diagram's last step whose tiles all finished loading (shown until a new one has),
    /// and the tile pictures decoded now: any not shown any more is freed.
    ready: Rc<std::cell::RefCell<std::collections::HashMap<PathBuf, f32>>>,
    decoded: std::collections::HashSet<PathBuf>,
    /// The zoom diagram pictures are drawn for: it follows the zoom once a pinch pauses, so
    /// pinching only stretches what's there (smooth) and a sharp one is drawn after.
    sharp_zoom: f32,
    settle: Option<Task<()>>,
    /// Hands freed memory back to macOS a moment after pictures come and go.
    relief: Option<Task<()>>,
    /// The page's pictures (diagrams, images), decoded here rather than in GPUI's app-wide
    /// cache, so the ones not shown any more and all of them on closing are really freed.
    images: Entity<RetainAllImageCache>,
    /// Text selected in the Markdown page.
    sel: crate::sel::Selection,
    /// The other pages of the project that link to this one, with their titles ("Linked from").
    linked: Vec<(PathBuf, String)>,
    linked_task: Option<Task<()>>,
    _sub: Option<Subscription>,
}

impl EventEmitter<Request> for PreviewView {}

/// Full screen.
impl PreviewView {
    pub fn is_slides(&self, cx: &App) -> bool {
        self.doc.as_ref().is_some_and(|d| d.read(cx).is_slides())
    }

    /// The page of a document in view (tests).
    #[cfg(test)]
    pub fn page_shown(&self, cx: &App) -> usize {
        self.doc.as_ref().map_or(0, |d| d.read(cx).current())
    }

    /// Whether it's made of pages, that the arrows turn in full screen.
    pub fn has_pages(&self) -> bool {
        self.doc.is_some() || self.pdf.is_some()
    }

    /// Only what is shown, without the bars around it: a page at a time, whole. And back, as it was.
    pub fn set_bare(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(p) = &self.pdf {
            p.update(cx, |p, cx| p.set_bare(on, cx));
        }
        if let Some(d) = &self.doc {
            d.update(cx, |d, cx| d.set_bare(on, cx));
        }
    }

    /// Keys that move through pages and slides.
    fn page_key(&mut self, ev: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let done = match self.kind {
            Kind::Markdown if ev.keystroke.key == "escape" && self.headings.close() => {
                cx.notify();
                true
            }
            Kind::Doc => self.doc.as_ref().is_some_and(|d| d.update(cx, |d, cx| d.key(ev, cx))),
            Kind::Pdf => self.pdf.as_ref().is_some_and(|p| p.update(cx, |p, cx| p.key(ev, cx))),
            _ => false,
        };
        if done {
            cx.stop_propagation();
        }
    }
}

impl PreviewView {
    /// The headings of the page's text (⌘⇧O).
    pub fn symbols(&self, cx: &App) -> Arc<Vec<crate::symbols::Symbol>> {
        Arc::new(crate::symbols::of(&self.path, &self.text(cx)))
    }

    pub fn new(path: PathBuf, source: Option<Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kind = kind_of(&path).unwrap_or(Kind::Markdown);
        Self::with_kind(path, kind, String::new(), source, window, cx)
    }

    /// The Mermaid diagram `src` of the page `path`, to look at closely.
    pub fn diagram(path: PathBuf, src: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_kind(path, Kind::Diagram, src, None, window, cx)
    }

    fn with_kind(path: PathBuf, kind: Kind, diagram: String, source: Option<Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sub = source.as_ref().map(|ed| cx.observe_in(ed, window, |view, _, window, cx| view.source_changed(window, cx)));
        let mut view = Self {
            focus: cx.focus_handle(),
            shown: path.clone(),
            diagram,
            drawn: None,
            fitted: Default::default(),
            pan: None,
            panned: false,
            natural: Default::default(),
            table: None,
            table_task: None,
            doc: None,
            pdf: None,
            path,
            rev: None,
            kind,
            source,
            kept: None,
            version: None,
            blocks: Rc::default(),
            index: Rc::default(),
            heights: Rc::default(),
            find: None,
            hits: Vec::new(),
            hit: None,
            lines: Vec::new(),
            followed: None,
            follow: None,
            view_w: Default::default(),
            headings: Default::default(),
            snapshot: None,
            light: false,
            stale: false,
            theme: theme::current(),
            info: String::new(),
            scroll: ScrollHandle::new(),
            refresh_task: None,
            diagrams: Vec::new(),
            zoom: 1.,
            font_size: PAGE_CODE,
            locked_w: None,
            page_w: Default::default(),
            area: Default::default(),
            boxes: Default::default(),
            ready: Default::default(),
            decoded: Default::default(),
            sharp_zoom: 1.,
            settle: None,
            relief: None,
            images: RetainAllImageCache::new(cx),
            sel: Default::default(),
            linked: Vec::new(),
            linked_task: None,
            _sub: sub,
        };
        view.refresh(window, cx);
        view.load_links(cx);
        // Opened from text: where the cursor is.
        if let Some(row) = view.source.as_ref().map(|ed| ed.read(cx).cursor_rc().0) {
            view.followed = Some(row);
            view.show_line(row, cx);
        }
        view
    }

    /// The code text size changed: the page's text changes with it, the same place in view.
    pub fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        let by = size / self.font_size;
        if by == 1. {
            return;
        }
        if self.zoom > 1. {
            self.reset_zoom(cx);
        }
        self.font_size = size;
        // Everything is measured again; until then, about as much taller as the text is.
        for b in &mut self.heights.borrow_mut().blocks {
            *b = (b.0 * by, 0.);
        }
        let off = self.scroll.offset();
        self.scroll.set_offset(point(off.x, off.y * by));
        cx.notify();
    }

    /// How much bigger than its normal size the page's text is.
    fn text_scale(&self) -> f32 {
        self.font_size / PAGE_CODE
    }

    /// Where each block starts down the page, as it's drawn now (and where the last one ends).
    fn tops(&self) -> Vec<f32> {
        let mut y = PAGE_PAD_Y * self.zoom;
        let heights = self.heights.borrow();
        std::iter::once(y)
            .chain(heights.blocks.iter().map(|b| {
                y += b.0 * self.zoom;
                y
            }))
            .collect()
    }

    /// Scrolls to a place down the page; `margin` is left above it.
    fn scroll_to(&mut self, y: f32, margin: f32, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(self.scroll.offset().x, gpui::px((margin - y).min(0.))));
        cx.notify();
    }

    /// Scrolls to a heading (or a footnote) of the page, by its anchor.
    pub fn jump_to(&mut self, anchor: &str, cx: &mut Context<Self>) {
        if let Some(block) = self.index.anchors.get(&unescape(anchor).to_lowercase()).copied() {
            self.jump_to_block(block, cx);
        }
    }

    /// How far down the page (at the top of the view) the source line `line` is: its block's top,
    /// or a share of a long block (a list, a code block) by how far into it the line is.
    fn line_y(&self, line: usize) -> Option<f32> {
        let b = block_at(&self.lines, line);
        let start = *self.lines.get(b)?;
        let tops = self.tops();
        let (from, to) = (*tops.get(b)?, *tops.get(b + 1)?);
        Some(match self.lines.get(b + 1) {
            Some(&next) if next > start && line > start => from + (to - from) * ((line - start) as f32 / (next - start) as f32).min(1.),
            _ => from + space_above(b.checked_sub(1).map(|p| &self.blocks[p]), &self.blocks[b]) * self.zoom * self.text_scale(),
        })
    }

    /// The source line (0-based) at the top of the view: for the text to open there.
    pub fn top_line(&self) -> usize {
        let top = -f32::from(self.scroll.offset().y);
        let tops = self.tops();
        let b = tops.partition_point(|t| *t <= top + 1.).saturating_sub(1).min(self.lines.len().saturating_sub(1));
        let Some(&line) = self.lines.get(b) else { return 0 };
        match self.lines.get(b + 1) {
            Some(&next) if next > line && tops[b + 1] > tops[b] => line + (((top - tops[b]).max(0.) / (tops[b + 1] - tops[b])).min(1.) * (next - line) as f32) as usize,
            _ => line,
        }
    }

    /// Shows the block of a source line (0-based) at the top.
    pub fn show_line(&mut self, line: usize, cx: &mut Context<Self>) {
        if let Some(y) = self.line_y(line) {
            self.scroll_to(y, 40., cx);
        }
    }

    /// The editor's cursor moved to `line`: the page follows when that's off the screen.
    fn follow_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(y) = self.line_y(line) else { return };
        let (top, screen) = (-f32::from(self.scroll.offset().y), f32::from(self.scroll.bounds().size.height));
        if y < top + 20. || y > top + screen - 80. {
            self.scroll_to(y, (screen / 3.).max(40.), cx);
        }
    }

    /// A click on a task's box: ticks or unticks it in the text, at the line it's on.
    fn toggle_task(&mut self, line: usize, done: bool, window: &mut Window, cx: &mut Context<Self>) {
        let said = |cx: &mut Context<Self>, req: Request| cx.emit(req);
        let gone = || Request::Message("That line isn't a checkbox any more: the page is reading the file again".into());
        let Some(ed) = self.source.clone() else {
            // Not open in an editor: the file itself, read again just before it's written.
            match std::fs::read_to_string(&self.path) {
                Ok(text) => match task_toggled(&text, line, done) {
                    Some(new) => match std::fs::write(&self.path, new) {
                        Ok(()) => {}
                        Err(e) => said(cx, Request::Error(format!("Can't save {}: {e}", self.path.display()))),
                    },
                    None => said(cx, gone()),
                },
                Err(e) => said(cx, Request::Error(format!("Can't read {}: {e}", self.path.display()))),
            }
            return self.refresh(window, cx);
        };
        let (text, clean, read_only) = {
            let e = ed.read(cx);
            (e.buf.line(line), !e.buf.is_dirty(), e.read_only)
        };
        let Some(col) = task_col(&text, done) else { return said(cx, gone()) };
        if read_only {
            return said(cx, Request::Message("This file is read only".into()));
        }
        // One undo step in the text, the cursor where it was; saved only when nothing else was unsaved.
        let saved = ed.update(cx, |ed, cx| {
            let (at, sel) = (ed.buf.rc_to_pos(line, col), ed.buf.sel);
            ed.replace_range(at..at + 1, if done { " " } else { "x" }, cx);
            ed.buf.sel = sel;
            if clean { ed.save(cx) } else { Ok(()) }
        });
        if let Err(e) = saved {
            said(cx, Request::Error(format!("Ticked, but not saved: {e}")));
        }
        // The page reads the text now, not after the pause `source_changed` waits for (the editor's
        // own notifications, from highlighting and git, keep pushing that pause back).
        self.refresh_task = None;
        self.refresh(window, cx);
    }

    fn jump_to_block(&mut self, block: usize, cx: &mut Context<Self>) {
        let y = self.tops()[block] + space_above(block.checked_sub(1).map(|b| &self.blocks[b]), &self.blocks[block]) * self.zoom * self.text_scale();
        self.scroll_to(y, 24., cx);
    }

    /// ⌘F: marks every match and goes to the first at or after the top of the screen. How many,
    /// and the one shown.
    pub fn set_find(&mut self, re: Option<regex::Regex>, cx: &mut Context<Self>) -> (usize, Option<usize>) {
        self.find = re;
        self.hit = None;
        self.collect_hits();
        if self.hits.is_empty() {
            cx.notify();
            return (0, None);
        }
        let top = -f32::from(self.scroll.offset().y);
        let tops = self.tops();
        let first = self.hits.iter().position(|h| tops[self.index.texts[h.0].block + 1] > top).unwrap_or(0);
        self.show_hit(first, cx);
        (self.hits.len(), self.hit)
    }

    /// Next (or previous) match, wrapping around.
    pub fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) -> Option<usize> {
        let n = self.hits.len();
        if n == 0 {
            return None;
        }
        let next = self.hit.map_or(0, |c| if forward { (c + 1) % n } else { (c + n - 1) % n });
        self.show_hit(next, cx);
        self.hit
    }

    fn collect_hits(&mut self) {
        self.hits = match &self.find {
            Some(re) => self.index.texts.iter().enumerate().flat_map(|(i, t)| re.find_iter(&t.text).filter(|m| !m.is_empty()).map(move |m| (i, m.range()))).take(20_000).collect(),
            None => Vec::new(),
        };
        self.hit = self.hit.filter(|h| *h < self.hits.len());
        self.mark_hits();
    }

    fn mark_hits(&self) {
        let mut marks: std::collections::BTreeMap<_, Vec<_>> = Default::default();
        for (k, (text, range)) in self.hits.iter().enumerate() {
            marks.entry(self.index.texts[*text].order).or_default().push((range.clone(), self.hit == Some(k)));
        }
        self.sel.set_marks(marks);
    }

    fn show_hit(&mut self, hit: usize, cx: &mut Context<Self>) {
        self.hit = Some(hit);
        self.mark_hits();
        // Its line's place in its block (a long list, a long code block): near enough to show it.
        let text = &self.index.texts[self.hits[hit].0];
        let (from, to) = (self.index.starts[text.block].line, self.index.starts[text.block + 1].line);
        let tops = self.tops();
        let part = (text.order.0 - from) as f32 - 0.5;
        let y = tops[text.block] + (tops[text.block + 1] - tops[text.block]) * part / (to - from).max(1) as f32;
        let (top, screen) = (-f32::from(self.scroll.offset().y), f32::from(self.scroll.bounds().size.height));
        if y < top + 60. || y > top + screen - 60. {
            self.scroll_to(y, screen / 3., cx);
        }
        cx.notify();
    }

    /// Scrolls a Markdown page by `by` pixels (down is positive), within its length.
    fn scroll_by(&mut self, by: f32, cx: &mut Context<Self>) {
        if self.kind != Kind::Markdown {
            return;
        }
        let (off, max) = (self.scroll.offset(), self.scroll.max_offset());
        let y = (f32::from(off.y) - by).clamp(-f32::from(max.y), 0.);
        self.scroll.set_offset(point(off.x, gpui::px(y)));
        cx.notify();
    }

    /// A screen less a line, so the last line read stays in view.
    fn page(&self) -> f32 {
        (f32::from(self.scroll.bounds().size.height) - 40.).max(40.)
    }

    fn copy_text(&mut self, _: &CopyText, _: &mut Window, cx: &mut Context<Self>) {
        let text = match self.kind {
            Kind::Markdown => self.index.selected(&self.sel),
            Kind::Doc => self.doc.as_ref().map(|d| d.read(cx).selected_text()).unwrap_or_default(),
            Kind::Table | Kind::Sheet => self.table.as_ref().map(|t| t.read(cx).copy_text()).unwrap_or_default(),
            Kind::Pdf => self.pdf.as_ref().map(|p| p.read(cx).selected_text()).unwrap_or_default(),
            Kind::Diagram => self.diagram.clone(),
            Kind::Image | Kind::Svg => String::new(),
        };
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn select_all_text(&mut self, _: &SelectAllText, _: &mut Window, cx: &mut Context<Self>) {
        match self.kind {
            Kind::Markdown => {
                if let (Some(first), Some(last)) = (self.index.texts.first(), self.index.texts.last()) {
                    self.sel.select_between(first.order, last.order, last.text.len());
                }
            }
            Kind::Doc => {
                if let Some(d) = &self.doc {
                    d.update(cx, |d, cx| d.select_all(cx));
                }
            }
            Kind::Table | Kind::Sheet => {
                if let Some(t) = &self.table {
                    t.update(cx, |t, cx| t.select_all(cx));
                }
            }
            Kind::Pdf => {
                if let Some(p) = &self.pdf {
                    p.update(cx, |p, cx| p.select_all(cx));
                }
            }
            Kind::Image | Kind::Svg | Kind::Diagram => {}
        }
        cx.notify();
    }

    /// What ⌘C would copy now (tests).
    #[cfg(test)]
    pub fn selected_text(&self, cx: &App) -> String {
        match self.kind {
            Kind::Markdown => self.index.selected(&self.sel),
            Kind::Doc => self.doc.as_ref().map(|d| d.read(cx).selected_text()).unwrap_or_default(),
            Kind::Table | Kind::Sheet => self.table.as_ref().map(|t| t.read(cx).copy_text()).unwrap_or_default(),
            Kind::Pdf => self.pdf.as_ref().map(|p| p.read(cx).selected_text()).unwrap_or_default(),
            Kind::Diagram => self.diagram.clone(),
            Kind::Image | Kind::Svg => String::new(),
        }
    }

    pub fn title(&self) -> String {
        let mut name = self.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if let Some(rev) = &self.rev {
            name = format!("{name} ({rev})");
        }
        match self.kind {
            Kind::Image | Kind::Sheet | Kind::Pdf | Kind::Doc => name,
            Kind::Table => format!("Table {name}"),
            Kind::Diagram => format!("Diagram {name}"),
            _ => format!("Preview {name}"),
        }
    }

    /// The page's text as indexed and as drawn so far (tests).
    #[cfg(test)]
    pub fn texts(&self) -> (Vec<(crate::sel::Order, String)>, Vec<(crate::sel::Order, String)>) {
        (self.index.texts.iter().map(|t| (t.order, t.text.clone())).collect(), self.sel.drawn())
    }

    /// Whether every block has been measured at the page's width (tests).
    #[cfg(test)]
    pub fn all_measured(&self) -> bool {
        let width = self.page_w.get() / self.zoom - 2. * PAGE_PAD_X;
        self.heights.borrow().blocks.iter().all(|b| (b.1 - width).abs() < 2.)
    }

    #[cfg(test)]
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    /// Which tasks of the page are ticked, in order (tests).
    #[cfg(test)]
    pub fn tasks(&self) -> Vec<bool> {
        self.blocks.iter().flat_map(|b| if let Block::List(_, items) = b { items.iter().filter_map(|i| i.task).collect() } else { Vec::new() }).collect()
    }

    /// The page's text: what's typed in the editor it follows, else the file.
    pub(crate) fn text(&self, cx: &App) -> String {
        match &self.source {
            Some(ed) => ed.read(cx).text(),
            None => std::fs::read_to_string(&self.path).unwrap_or_default(),
        }
    }
}

impl Drop for PreviewView {
    fn drop(&mut self) {
        if let Some(f) = self.snapshot.take() {
            std::fs::remove_file(f).ok();
        }
    }
}

impl Focusable for PreviewView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new_theme = matches!(self.kind, Kind::Markdown | Kind::Diagram) && self.theme != theme::current();
        if std::mem::take(&mut self.stale) || new_theme {
            self.refresh(window, cx);
        }
        let body = match self.kind {
            Kind::Markdown => {
                let (page, shown, wanted) = self.render_markdown(cx);
                self.fetch_remote_images(cx);
                self.note_loaded(wanted, window, cx);
                self.keep_pictures(shown, window, cx);
                page
            }
            Kind::Image | Kind::Svg => self.render_image(cx),
            Kind::Diagram => self.render_diagram(window, cx),
            Kind::Doc => match &self.doc {
                Some(d) => d.clone().into_any_element(),
                None => ui::empty_state("refresh", "Reading the document", "It shows as soon as it is read.").size_full().into_any_element(),
            },
            Kind::Pdf => self.pdf.clone().map(|p| p.into_any_element()).unwrap_or_else(|| div().into_any_element()),
            Kind::Table | Kind::Sheet => match &self.table {
                Some(t) => t.clone().into_any_element(),
                None if self.info.is_empty() => ui::empty_state("refresh", "Reading the table", "It shows as soon as it is read.").size_full().into_any_element(),
                None => ui::empty_state("warning", "Can't show this table", self.info.clone()).size_full().into_any_element(),
            },
        };
        let me = cx.entity().downgrade();
        div()
            .key_context(match self.kind {
                Kind::Markdown => "Preview markdown",
                Kind::Image | Kind::Svg | Kind::Diagram => "Preview picture",
                _ => "Preview",
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::page_key))
            .on_action(cx.listener(Self::copy_text))
            .on_action(cx.listener(Self::select_all_text))
            .on_action(cx.listener(|v, _: &LineDown, _, cx| v.scroll_by(40., cx)))
            .on_action(cx.listener(|v, _: &LineUp, _, cx| v.scroll_by(-40., cx)))
            .on_action(cx.listener(|v, _: &PageDown, _, cx| v.scroll_by(v.page(), cx)))
            .on_action(cx.listener(|v, _: &PageUp, _, cx| v.scroll_by(-v.page(), cx)))
            .on_action(cx.listener(|v, _: &ToTop, _, cx| v.scroll_by(-1e9, cx)))
            .on_action(cx.listener(|v, _: &ToBottom, _, cx| v.scroll_by(1e9, cx)))
            .on_action(cx.listener(|v, _: &ZoomIn, _, cx| v.zoom_by(ZOOM_STEP, cx)))
            .on_action(cx.listener(|v, _: &ZoomOut, _, cx| v.zoom_by(1. / ZOOM_STEP, cx)))
            .on_action(cx.listener(|v, _: &ZoomFit, _, cx| v.zoom_by(0., cx)))
            // A press starts afresh (a drag makes a new selection); ⌘C then works here.
            .capture_any_mouse_down(cx.listener(|v, _, window, cx| {
                if v.sel.has_selection() {
                    v.sel.clear();
                    cx.notify();
                }
                if !matches!(v.kind, Kind::Table | Kind::Sheet) {
                    window.focus(&v.focus, cx);
                }
            }))
            .relative()
            .size_full()
            .bg(theme::bg_editor())
            // Seen here before what's inside scrolls with it. (Not under something over the page.)
            .child(
                canvas(
                    |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
                    move |_, over, window, _| {
                        window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture && crate::keybindings::cmd(&ev.modifiers) && over.should_handle_scroll(window) && me.update(cx, |v, cx| v.wheel(ev, cx)).unwrap_or(false) {
                                cx.stop_propagation();
                            }
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(body)
    }
}

/// Drops a picture from the image cache and the GPU (it's shown no more, or changed).
pub(crate) fn release(path: &Path, window: &mut Window, cx: &mut App) {
    let resource = Resource::Path(Arc::from(path));
    if let Some(Ok(image)) = window.get_asset::<ImgResourceLoader>(&resource, cx) {
        window.drop_image(image).ok();
    }
    ImageSource::Resource(resource).remove_asset(cx);
}


// ---------------------------------------------------------------- memory

/// Hands memory freed by big pictures (decoded diagrams and their copies) back to macOS,
/// instead of it staying counted against the app: the app's allocator, then the system's.
fn give_memory_back() {
    unsafe { libmimalloc_sys::mi_collect(true) };
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}

/// Deletes the temporary diagram and SVG files of earlier runs (closed or crashed).
pub fn clean_old_temp_files() {
    let ours = std::process::id().to_string();
    let Ok(dir) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(rest) = name.strip_prefix("oskl-mermaid-").or_else(|| name.strip_prefix("oskl-svg-")).or_else(|| name.strip_prefix("oskl-docx-")) else { continue };
        let pid = rest.split('-').next().unwrap_or("");
        // Another copy of the app may still be showing its own.
        let running = pid.parse().is_ok_and(crate::system::running);
        if pid == ours || pid.is_empty() || running {
            continue;
        }
        if name.starts_with("oskl-docx-") {
            std::fs::remove_dir_all(e.path()).ok();
        } else if name.ends_with(".svg") {
            std::fs::remove_file(e.path()).ok();
        }
    }
}

/// The page's widest text, and the room around it.
const PAGE_W: f32 = 864.;
const PAGE_PAD_X: f32 = 40.;
const PAGE_PAD_Y: f32 = 40.;
/// The size of the code on the page at its normal size (its other sizes are relative to it).
const PAGE_CODE: f32 = 13.;
/// The least text width the headings beside the page leave it.
const OUTLINE_PAGE_W: f32 = 640.;
const OUTLINE: &str = "md-outline";
/// How far the page zooms in (100% is the least).
const PAGE_ZOOM_MAX: f32 = 4.;
/// How far a picture can be magnified past its fitted size.
const IMAGE_ZOOM_MAX: f32 = 12.;
/// One press of a picture's zoom buttons.
const ZOOM_STEP: f32 = 1.25;
/// The same for pages, documents and tables, with ⌘= and ⌘−.
const PAGE_ZOOM_STEP: f32 = 1.1;
/// The biggest picture a diagram is drawn at (in pixels; 4 bytes each, and decoding makes a
/// few copies for a moment): past it, it's stretched instead. A bit more while zoomed in.
const MAX_SHARP_PIXELS: f32 = 2_000_000.;
const MAX_SHARP_PIXELS_ZOOMED: f32 = 4_000_000.;

thread_local! {
    /// The page zoom while a Markdown page is being built; 1 otherwise.
    static PAGE_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.) };
}

/// `gpui::px` times the page zoom: the Markdown page uses this one (it shadows gpui's), so
/// pinching zooms all of it.
fn px(v: f32) -> Pixels {
    gpui::px(v * PAGE_SCALE.with(|s| s.get()))
}
