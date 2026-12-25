//! A read-only table: CSV/TSV files (each column in its own color, like the editor shows them)
//! and spreadsheet sheets. Only the rows on screen are parsed and drawn; a CSV is kept once
//! (big files are mapped from disk, not read in) with where each row starts.

use crate::theme;
use crate::ui::px;
use gpui::prelude::*;
use gpui::{Bounds, Context, FontWeight, Pixels, SharedString, UniformListScrollHandle, Window, div, uniform_list};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

mod paper;

/// Files bigger than this are mapped from disk instead of read into memory.
const MAP_OVER: u64 = 32 * 1024 * 1024;
/// The most of one cell shown (the rest is cut, with an ellipsis).
const CELL_MAX: usize = 300;

enum Text {
    Owned(Arc<str>),
    Mapped(Arc<memmap2::Mmap>),
}

impl Text {
    fn bytes(&self) -> &[u8] {
        match self {
            Text::Owned(s) => s.as_bytes(),
            Text::Mapped(m) => m,
        }
    }
}

enum Store {
    /// Delimited text: the text, where each row starts, the separator.
    Delimited { text: Text, starts: Vec<usize>, sep: u8 },
    /// A workbook's sheet, drawn as it looks in Excel.
    Book(paper::Paper),
}

/// How a spreadsheet cell looks (from the workbook's styles).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Text and background colors (RGB).
    pub color: Option<u32>,
    pub fill: Option<u32>,
    /// Points.
    pub size: Option<f32>,
    /// Borders drawn: left 1, right 2, top 4, bottom 8.
    pub borders: u8,
    pub border_color: Option<u32>,
    /// How heavy the borders are (points): thin, medium, thick.
    pub border_w: f32,
    /// 0 as usual (numbers right, text left), 1 left, 2 center, 3 right.
    pub align: u8,
    pub wrap: bool,
    /// 0 at the bottom (as usual), 1 in the middle, 2 at the top.
    pub valign: u8,
    pub indent: u8,
}

impl Look {
    /// Shows something even with no text in the cell.
    pub fn visible(&self) -> bool {
        self.fill.is_some() || self.borders != 0
    }
}

pub struct Sheet {
    pub name: String,
    store: Store,
    cols: usize,
    /// The first row names the columns (CSV); otherwise columns are lettered (A, B…).
    header: bool,
    widths: Vec<f32>,
}

/// The separator a delimited file uses (by its name, else by its first line).
pub fn separator(path: &Path, first_line: &str) -> u8 {
    match path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
        Some("tsv" | "tab") => b'\t',
        Some("psv") => b'|',
        _ => {
            let count = |c: char| first_line.matches(c).count();
            [',', ';', '\t', '|'].into_iter().max_by_key(|c| count(*c)).filter(|c| count(*c) > 0).map(|c| c as u8).unwrap_or(b',')
        }
    }
}

/// Where each row starts (a newline inside quotes doesn't end one).
pub fn row_starts(b: &[u8]) -> Vec<usize> {
    let mut out = vec![0];
    let mut quoted = false;
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'"' => quoted = !quoted,
            b'\n' if !quoted && i + 1 < b.len() => out.push(i + 1),
            _ => {}
        }
    }
    if b.is_empty() {
        out.clear();
    }
    out
}

/// One row's fields ("" quotes and doubled quotes inside them understood).
pub fn fields(line: &[u8], sep: u8) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<u8> = Vec::new();
    let mut quoted = false;
    let mut i = 0;
    while i < line.len() {
        let c = line[i];
        match c {
            b'"' if quoted && line.get(i + 1) == Some(&b'"') => {
                cur.push(b'"');
                i += 1;
            }
            b'"' if quoted => quoted = false,
            b'"' if cur.iter().all(|c| c.is_ascii_whitespace()) => {
                cur.clear();
                quoted = true;
            }
            c if c == sep && !quoted => out.push(String::from_utf8_lossy(&std::mem::take(&mut cur)).into_owned()),
            c => cur.push(c),
        }
        i += 1;
    }
    out.push(String::from_utf8_lossy(&cur).trim_end_matches(['\r', '\n']).to_string());
    out
}

impl Sheet {
    /// A delimited file (read, or mapped when it's big), or `text` when given (what's in the
    /// editor, unsaved changes and all).
    pub fn delimited(path: &Path, text: Option<String>) -> std::io::Result<Sheet> {
        let text = match text {
            Some(t) => Text::Owned(t.into()),
            None => {
                let f = std::fs::File::open(path)?;
                if f.metadata()?.len() > MAP_OVER {
                    // Safety: read only; a file changed under us shows what's there when drawn.
                    Text::Mapped(Arc::new(unsafe { memmap2::Mmap::map(&f)? }))
                } else {
                    Text::Owned(String::from_utf8_lossy(&std::fs::read(path)?).into())
                }
            }
        };
        let b = text.bytes();
        let first = b.split(|c| *c == b'\n').next().unwrap_or(&[]);
        let sep = separator(path, &String::from_utf8_lossy(first));
        let starts = row_starts(b);
        let mut s = Sheet { name: String::new(), store: Store::Delimited { text, starts, sep }, cols: 0, header: true, widths: Vec::new() };
        s.measure();
        Ok(s)
    }

    pub fn rows(&self) -> usize {
        match &self.store {
            Store::Delimited { starts, .. } => starts.len(),
            Store::Book(p) => p.cells.rows(),
        }
    }

    pub fn row(&self, i: usize) -> Vec<String> {
        match &self.store {
            Store::Delimited { text, starts, sep } => {
                let b = text.bytes();
                let Some(&a) = starts.get(i) else { return Vec::new() };
                let e = starts.get(i + 1).copied().unwrap_or(b.len());
                fields(&b[a..e], *sep)
            }
            Store::Book(p) => {
                let mut out = Vec::new();
                for c in p.cells.row(i, 0) {
                    out.resize(c.col(), String::new());
                    out.push(c.text().into_owned());
                }
                out
            }
        }
    }

    /// Column count and widths from the first rows (a few hundred: enough, and quick).
    fn measure(&mut self) {
        let n = self.rows().min(300);
        let mut widths: Vec<usize> = Vec::new();
        for i in 0..n {
            for (c, f) in self.row(i).iter().enumerate() {
                let w = f.chars().count().min(48);
                if c >= widths.len() {
                    widths.push(w);
                } else {
                    widths[c] = widths[c].max(w);
                }
            }
        }
        self.cols = widths.len().max(1);
        self.widths = widths.into_iter().map(|w| (w as f32 * 7.6 + 22.).clamp(48., 380.)).collect();
        self.widths.resize(self.cols, 60.);
    }

    #[cfg(test)]
    pub fn cols(&self) -> usize {
        self.cols
    }
}

/// A spreadsheet column's letters: 0 → A, 26 → AA.
pub fn column_name(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

pub struct TableView {
    pub sheets: Vec<Sheet>,
    pub current: usize,
    list: UniformListScrollHandle,
    pub zoom: f32,
    /// Columns in colors (CSV, like the editor shows them).
    rainbow: bool,
    pub area: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// The selected cell (row, column), as in a spreadsheet, and the far corner of a range
    /// (shift-click, a drag, shift-arrows, ⌘A); ⌘C copies it (cells by tabs, rows by lines).
    pub sel: Option<(usize, usize)>,
    pub sel_end: Option<(usize, usize)>,
    /// A press is being dragged over cells.
    dragging: bool,
    /// A column being resized: (column, where the drag started, its width then).
    resizing: Option<(usize, Pixels, f32)>,
    focus: gpui::FocusHandle,
    /// Scrolled sideways (points), and the most it can be.
    hx: f32,
    hx_max: f32,
    /// A gesture's direction, decided when it starts: true sideways, false up and down.
    sideways: Option<bool>,
    last_scroll: Option<std::time::Instant>,
    /// What the selected cells add up to, for this sheet and selection.
    sums: Option<Sums>,
}

type Sums = ((usize, (usize, usize), (usize, usize)), Option<SharedString>);

impl TableView {
    pub fn new(sheets: Vec<Sheet>, rainbow: bool, cx: &mut Context<Self>) -> TableView {
        TableView { sheets, current: 0, list: UniformListScrollHandle::new(), zoom: 1., rainbow, area: Default::default(), sel: None, sel_end: None, dragging: false, resizing: None, focus: cx.focus_handle(), hx: 0., hx_max: 0., sideways: None, last_scroll: None, sums: None }
    }

    #[cfg(test)]
    pub fn width(&self, c: usize) -> f32 {
        self.sheets[self.current].widths[c]
    }

    /// The text of a cell, as shown (whole).
    #[cfg(test)]
    pub fn cell_text(&self, r: usize, c: usize) -> String {
        let Some(s) = self.sheets.get(self.current) else { return String::new() };
        s.row(r).get(c).map(|t| t.to_string()).unwrap_or_default()
    }

    fn select(&mut self, r: usize, c: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        if extend && self.sel.is_some() {
            self.sel_end = Some((r, c));
        } else {
            // A merged range selects as its first cell.
            let (r, c) = self.sheets.get(self.current).and_then(Sheet::paper).and_then(|p| p.merge(r, c)).map_or((r, c), |m| (m.0, m.1));
            self.sel = Some((r, c));
            self.sel_end = None;
        }
        self.dragging = true;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// A drag over cells: the range reaches this one.
    fn drag_over(&mut self, r: usize, c: usize, cx: &mut Context<Self>) {
        if self.dragging && self.sel.is_some() {
            let end = if self.sel == Some((r, c)) { None } else { Some((r, c)) };
            if self.sel_end != end {
                self.sel_end = end;
                cx.notify();
            }
        }
    }

    /// The selected rows and columns (first, last), both ways.
    fn range(&self) -> Option<((usize, usize), (usize, usize))> {
        let a = self.sel?;
        let b = self.sel_end.unwrap_or(a);
        Some(((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1))))
    }

    fn in_range(&self, r: usize, c: usize) -> bool {
        self.range().is_some_and(|((r0, c0), (r1, c1))| (r0..=r1).contains(&r) && (c0..=c1).contains(&c))
    }

    /// ⌘C: the selected cells as they read (cells by tabs, rows by lines), values whole.
    pub fn copy_text(&self) -> String {
        let (Some(s), Some(((r0, c0), (r1, c1)))) = (self.sheets.get(self.current), self.range()) else { return String::new() };
        let r1 = r1.min(s.rows().saturating_sub(1));
        (r0..=r1)
            .map(|r| {
                let row = s.row(r);
                (c0..=c1).map(|c| row.get(c).map(|t| t.to_string()).unwrap_or_default()).collect::<Vec<_>>().join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// ⌘A: every cell of the sheet (a CSV's first row included).
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.sheets.get(self.current) else { return };
        if s.rows() == 0 || s.cols == 0 {
            return;
        }
        self.sel = Some((0, 0));
        self.sel_end = Some((s.rows() - 1, s.cols - 1));
        cx.notify();
    }

    /// Arrow keys move the selection, the view follows it down.
    fn key(&mut self, ev: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.sel else { return };
        // With shift, the range's far corner moves.
        let extend = ev.keystroke.modifiers.shift && ev.keystroke.key != "tab";
        let (r, c) = if extend { self.sel_end.unwrap_or(at) } else { at };
        let Some(s) = self.sheets.get(self.current) else { return };
        let header = s.header as usize;
        let page = self.page_rows();
        let last_row = if s.paper().is_some() { s.rows().max(1) + 29 } else { s.rows().saturating_sub(1).max(header) };
        let (nr, nc) = match ev.keystroke.key.as_str() {
            "up" => (r.saturating_sub(1).max(header), c),
            "down" => ((r + 1).min(last_row), c),
            "pageup" => (r.saturating_sub(page).max(header), c),
            "pagedown" => ((r + page).min(last_row), c),
            "left" => (r, c.saturating_sub(1)),
            "right" | "tab" => (r, (c + 1).min(s.cols.saturating_sub(1))),
            "escape" => {
                self.sel = None;
                self.sel_end = None;
                cx.notify();
                return;
            }
            _ => return,
        };
        if extend {
            self.sel_end = Some((nr, nc));
            self.show_cell(nr, nc, header);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        self.sel_end = None;
        // Past a merged range it covers, to the next cell.
        let (nr, nc) = match s.paper().and_then(|p| p.merge(nr, nc)) {
            Some(m) if (m.0, m.1) != (r, c) => (m.0, m.1),
            Some(m) => match ev.keystroke.key.as_str() {
                "down" | "pagedown" => ((m.2 + 1).min(last_row), nc),
                "right" | "tab" => (nr, (m.3 + 1).min(s.cols.saturating_sub(1))),
                _ => (nr, nc),
            },
            None => (nr, nc),
        };
        self.sel = Some((nr, nc));
        self.show_cell(nr, nc, header);
        cx.stop_propagation();
        cx.notify();
    }

    fn show_cell(&mut self, r: usize, c: usize, header: usize) {
        if self.sheets.get(self.current).is_some_and(|s| s.paper().is_some()) {
            self.reveal(r, c);
        } else {
            self.list.scroll_to_item(r - header, gpui::ScrollStrategy::Top);
        }
    }

    /// Replaces the content (the file changed), keeping the sheet and the scroll.
    pub fn replace(&mut self, sheets: Vec<Sheet>, cx: &mut Context<Self>) {
        let mut old = std::mem::replace(&mut self.sheets, sheets);
        // Each sheet stays where it was scrolled to.
        for s in &mut self.sheets {
            if let (Some(o), Some(p)) = (old.iter_mut().find(|o| o.name == s.name).and_then(Sheet::paper_mut), s.paper_mut()) {
                p.keep_place(o);
            }
        }
        self.sums = None;
        self.current = self.current.min(self.sheets.len().saturating_sub(1));
        cx.notify();
    }

    /// Everything grows or shrinks `by` times (half to four times), the place at `at` staying there.
    pub fn zoom_at(&mut self, at: gpui::Point<Pixels>, by: f32, cx: &mut Context<Self>) {
        let old = self.zoom;
        let new = (old * by).clamp(0.5, 4.);
        if (new - old).abs() < 1e-4 {
            return;
        }
        let (k, area) = (new / old, self.area.get());
        let (x, y) = (f32::from(at.x - area.left()), f32::from(at.y - area.top()));
        if self.sheets.get(self.current).is_some_and(|s| s.paper().is_some()) {
            self.zoom_paper((x, y), new);
        } else {
            self.hx = ((self.hx + x) * k - x).max(0.);
            // The names over the rows stay at the top; the rows under them move.
            let head = f32::from(px(26. * old));
            let list = self.list.0.borrow().base_handle.clone();
            let down = (y - head).max(0.) - f32::from(list.offset().y);
            list.set_offset(gpui::point(list.offset().x, gpui::px(((y - head * k).max(0.) - down * k).min(0.))));
            self.zoom = new;
        }
        cx.notify();
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(s) = self.sheets.get(self.current) else { return div().into_any_element() };
        let z = self.zoom;
        let r = if s.header { ix + 1 } else { ix };
        let cells = s.row(r);
        div()
            .id(("tbl-row", ix))
            .flex()
            .h(px(22. * z))
            .border_b_1()
            .border_color(theme::border())
            .hover(|st| st.bg(theme::hover()))
            .child(number_cell(r + if s.header { 0 } else { 1 }, z))
            .children((0..s.cols).map(|c| {
                let text = cells.get(c).map(|t| cut(t)).unwrap_or_default();
                let numeric = !text.is_empty() && text.trim().parse::<f64>().is_ok();
                let on = self.in_range(r, c);
                let full = cells.get(c).cloned().unwrap_or_default();
                let cw = s.widths[c] * z;
                let long = self.sel == Some((r, c)) && self.sel_end.is_none() && (full.contains('\n') || full.chars().count() as f32 * 12.5 * z * 0.62 > cw - 14. * z);
                div()
                    .relative()
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |t, ev: &gpui::MouseDownEvent, w, cx| t.select(r, c, ev.modifiers.shift, w, cx)))
                    .on_mouse_move(cx.listener(move |t, ev: &gpui::MouseMoveEvent, _, cx| {
                        if ev.dragging() {
                            t.drag_over(r, c, cx);
                        }
                    }))
                    .when(on, |d| d.bg(theme::selected_focused()))
                    .when(long, |d| {
                        d.child(gpui::deferred(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .w(px(cw))
                                .min_h(px(22. * z))
                                .px(px(7. * z))
                                .py(px(3. * z))
                                .bg(theme::bg_popup())
                                .border_1()
                                .border_color(theme::focus_border())
                                .shadow_md()
                                .whitespace_normal()
                                .text_color(if self.rainbow { crate::highlight::column_color(c) } else { theme::fg() })
                                .child(full),
                        ).with_priority(1))
                    })
                    .w(px(s.widths[c] * z))
                    .flex_none()
                    .flex()
                    .items_center()
                    .when(numeric, |d| d.justify_end())
                    .px(px(7. * z))
                    .border_r_1()
                    .border_color(theme::border())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(if self.rainbow { crate::highlight::column_color(c) } else { theme::fg() })
                    .child(text)
            }))
            .into_any_element()
    }
}

impl TableView {
    /// Scrolling: each gesture goes one way, the way it mostly goes when it starts, so
    /// scrolling down never drifts sideways (Shift + wheel scrolls sideways).
    fn scroll(&mut self, ev: &gpui::ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(window.line_height());
        let (mut dx, dy) = (d.x / gpui::px(1.), d.y / gpui::px(1.));
        if ev.modifiers.shift && dx == 0. {
            dx = dy;
        }
        // A new gesture: the fingers went down, or (a mouse wheel) scrolling paused.
        let paused = self.last_scroll.is_none_or(|t| t.elapsed() > std::time::Duration::from_millis(150));
        self.last_scroll = Some(std::time::Instant::now());
        if matches!(ev.touch_phase, gpui::TouchPhase::Started) || paused {
            self.sideways = None;
        }
        let side = *self.sideways.get_or_insert(dx.abs() > dy.abs() || ev.modifiers.shift);
        if matches!(ev.touch_phase, gpui::TouchPhase::Ended) {
            self.sideways = None;
        }
        if self.sheets.get(self.current).is_some_and(|s| s.paper().is_some()) {
            cx.stop_propagation();
            if if side { self.scroll_paper(dx, 0.) } else { self.scroll_paper(0., dy) } {
                cx.notify();
            }
            return;
        }
        if side {
            // Sideways only: the rows don't move up or down meanwhile.
            cx.stop_propagation();
            let hx = (self.hx - dx).clamp(0., self.hx_max.max(0.));
            if hx != self.hx {
                self.hx = hx;
                cx.notify();
            }
        }
    }
}

fn cut(t: &str) -> String {
    if t.chars().count() <= CELL_MAX { t.replace(['\n', '\r'], " ") } else { format!("{}…", t.chars().take(CELL_MAX).collect::<String>().replace(['\n', '\r'], " ")) }
}

fn number_cell(n: usize, z: f32) -> gpui::Div {
    div().w(px(52. * z)).flex_none().flex().items_center().justify_end().pr(px(8. * z)).border_r_1().border_color(theme::border()).bg(theme::bg_side()).text_color(theme::fg_muted()).child(n.to_string())
}

impl Render for TableView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_paper = self.sheets.get(self.current).is_some_and(|s| s.paper().is_some());
        let paper = is_paper.then(|| self.render_paper(window, cx));
        let sums = is_paper.then(|| self.sums()).flatten();
        let Some(s) = self.sheets.get(self.current) else {
            return div().size_full().flex().items_center().justify_center().text_color(theme::fg_dim()).child("Empty");
        };
        let z = self.zoom;
        let total_w: f32 = (s.widths.iter().sum::<f32>() + 52.) * z;
        let head_cells: Vec<String> = if s.header { s.row(0) } else { (0..s.cols).map(column_name).collect() };
        let header = div()
            .flex()
            .flex_none()
            .h(px(26. * z))
            .border_b_1()
            .border_color(theme::border_input())
            .bg(theme::bg_side())
            .child(number_cell(if s.header { 0 } else { 0 }, z).text_color(gpui::transparent_black()))
            .children((0..s.cols).map(|c| {
                div()
                    .w(px(s.widths[c] * z))
                    .flex_none()
                    .flex()
                    .items_center()
                    .when(!s.header, |d| d.justify_center())
                    .px(px(7. * z))
                    .border_r_1()
                    .border_color(theme::border())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if s.header && self.rainbow { crate::highlight::column_color(c) } else if s.header { theme::fg_bright() } else { theme::fg_muted() })
                    .child(head_cells.get(c).map(|t| cut(t)).unwrap_or_default())
            }));
        let rows = s.rows().saturating_sub(s.header as usize);
        let body = uniform_list("tbl-rows", if is_paper { 0 } else { rows }, cx.processor(|t: &mut TableView, range: Range<usize>, _, cx| range.map(|ix| t.render_row(ix, cx)).collect::<Vec<_>>())).track_scroll(&self.list).flex_1();
        let tabs = (self.sheets.len() > 1).then(|| {
            div().flex().flex_none().gap(px(2.)).px(px(6.)).h(px(28.)).items_center().border_t_1().border_color(theme::border()).bg(theme::bg_side()).children(self.sheets.iter().enumerate().map(|(i, sh)| {
                let on = i == self.current;
                div()
                    .id(SharedString::from(format!("tbl-sheet-{i}")))
                    .debug_selector(move || format!("tbl-sheet-{i}"))
                    .px(px(10.))
                    .py(px(2.))
                    .rounded(px(3.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                    .when(!on, |d| d.text_color(theme::fg_dim()).hover(|st| st.bg(theme::hover())))
                    .on_click(cx.listener(move |t, _, _, cx| {
                        if t.current != i {
                            t.current = i;
                            t.sel = None;
                            t.sel_end = None;
                        }
                        cx.notify();
                    }))
                    .child(sh.name.clone())
            }))
        });
        let area = self.area.clone();
        let me = cx.entity().downgrade();
        // At least as wide as the pane; scrolled sideways no further than its edge.
        let pane_w = self.area.get().size.width / gpui::px(1.);
        let total_w = total_w.max(pane_w);
        self.hx_max = (total_w - pane_w).max(0.);
        self.hx = self.hx.min(self.hx_max);
        let hx = self.hx;
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|t, ev: &gpui::MouseMoveEvent, _, cx| {
                if let Some((c, x0, w0)) = t.resizing {
                    if !ev.dragging() {
                        t.resizing = None;
                        return;
                    }
                    let z = t.zoom;
                    if let Some(w) = t.sheets.get_mut(t.current).and_then(|s| s.widths.get_mut(c)) {
                        *w = (w0 + (ev.position.x - x0) / gpui::px(1.) / z).max(16.);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|t, _, _, _| {
                t.resizing = None;
                t.dragging = false;
            }))
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("tbl-hscroll")
                    .debug_selector(|| "table".into())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        gpui::canvas(
                            move |b, window, _| {
                                if area.get() != b {
                                    area.set(b);
                                    window.refresh();
                                }
                                b
                            },
                            // Scrolling is seen here first (before the rows' list), so each gesture
                            // goes only the way it's going: up and down, or sideways.
                            move |_, b, window, _| {
                                let me = me.clone();
                                window.on_mouse_event(move |ev: &gpui::ScrollEvent, phase, window, cx| {
                                    if phase == gpui::DispatchPhase::Capture && b.contains(&ev.position) {
                                        me.update(cx, |t, cx| t.scroll(ev, window, cx)).ok();
                                    }
                                });
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .map(|d| match paper {
                        Some(sheet) => d.child(sheet),
                        None => d.child(div().absolute().top_0().left(px(-hx)).min_w(px(total_w)).w(px(total_w)).h_full().flex().flex_col().font_family(theme::MONO_FONT).text_size(px(12.5 * z)).child(header).child(body)),
                    }),
            )
            .children(tabs)
            .child(
                div()
                    .flex_none()
                    .h(px(24.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .border_t_1()
                    .border_color(theme::border())
                    .text_size(px(11.))
                    .text_color(theme::fg_dim())
                    .child(format!("{} rows × {} columns", group(rows), s.cols))
                    .when(s.paper().is_some_and(|p| p.cut), |d| d.child("This sheet is very big: its last rows are left out"))
                    .children(sums.map(|t| div().flex_1().text_right().text_color(theme::fg()).child(t)))
                    .children(crate::ui::zoom_label(z).map(|l| l.on_click(cx.listener(|t, _, _, cx| t.zoom_at(t.area.get().center(), 1. / t.zoom, cx))))),
            )
    }
}

fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Where the cell starting at `from` ends: its separator, its newline, or the end of the text.
/// Quotes count only around a whole cell (and only when they're closed), so a stray one, as in
/// `a 5" pipe`, is just a character.
pub fn cell_end(b: &[u8], from: usize, sep: u8) -> usize {
    let mut i = quoted_cell(b, from, sep).map_or(from, |(_, close)| close + 1);
    while i < b.len() && b[i] != sep && b[i] != b'\n' {
        i += 1;
    }
    i
}

/// The opening and closing quotes of a quoted cell ("" inside is a quote in the text).
fn quoted_cell(b: &[u8], from: usize, sep: u8) -> Option<(usize, usize)> {
    let open = (from..b.len()).find(|&i| b[i] == sep || !matches!(b[i], b' ' | b'\t')).filter(|&i| b[i] == b'"')?;
    let mut i = open + 1;
    loop {
        i += b[i..].iter().position(|c| *c == b'"')?;
        if b.get(i + 1) != Some(&b'"') {
            return Some((open, i));
        }
        i += 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delimited_rows_and_fields() {
        assert_eq!(fields(b"a,\"b, c\",\"say \"\"hi\"\"\",\r\n", b','), ["a", "b, c", "say \"hi\"", ""]);
        let text = "name,note\nAda,\"two\nlines\"\nLinus,x\n";
        let starts = row_starts(text.as_bytes());
        assert_eq!(starts.len(), 3, "the quoted newline doesn't end the row");
        assert_eq!(fields(&text.as_bytes()[starts[1]..starts[2]], b','), ["Ada", "two\nlines"]);
        assert_eq!(separator(Path::new("x.csv"), "a;b;c"), b';');
        assert_eq!(separator(Path::new("x.tsv"), "a,b"), b'\t');
        assert_eq!((column_name(0), column_name(25), column_name(26), column_name(701)), ("A".into(), "Z".into(), "AA".into(), "ZZ".into()));
    }
}
