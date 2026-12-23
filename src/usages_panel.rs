//! The Usages tab of the sidebar (next to Outline, once something was looked for): where the name
//! asked about is used, where it's imported, and what may be it, each by file. It stays as it is
//! until another name is asked about, or Refresh.

use crate::request::Request;
use crate::search::{CollapseFile, ExpandFile, OpenResult, ResultDown, ResultUp};
use crate::usages::{self, Ask, Kind, Usage, Usages};
use crate::{theme, ui};
use gpui::prelude::*;
use gpui::*;
// Sizes follow the interface zoom.
use crate::ui::px;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Row {
    Section(Kind),
    File(Kind, PathBuf),
    At(usize),
}

pub enum UsagesEvent {
    /// Refresh: ask again, from this place (the workspace has the files' current text).
    Again(crate::definition::Target),
}

pub struct UsagesPanel {
    pub focus: FocusHandle,
    pub found: Usages,
    /// Why there's nothing: a name that isn't one, a file of another language.
    error: Option<String>,
    pub searching: bool,
    /// Where it was asked from (what Refresh asks about when the definition isn't known).
    from: Option<crate::definition::Target>,
    roots: Vec<PathBuf>,
    rows: Vec<Row>,
    folded: HashSet<Row>,
    selected: Option<Row>,
    scroll: UniformListScrollHandle,
    stop: Arc<AtomicBool>,
    task: Option<Task<()>>,
}

impl EventEmitter<Request> for UsagesPanel {}
impl EventEmitter<UsagesEvent> for UsagesPanel {}

fn title(k: Kind) -> &'static str {
    match k {
        Kind::Use => "Used",
        Kind::Import => "Imported or declared",
        Kind::Possible => "Possible matches",
    }
}

/// "1 use", "3 imports".
fn many(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

/// The rows shown: each kind there is, its files, their lines.
fn rows_of(list: &[Usage], folded: &HashSet<Row>) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    let mut last: (Option<Kind>, Option<&Path>) = (None, None);
    for (ix, u) in list.iter().enumerate() {
        let section = Row::Section(u.kind);
        if last.0 != Some(u.kind) {
            out.push(section.clone());
            last = (Some(u.kind), None);
        }
        if folded.contains(&section) {
            continue;
        }
        let file = Row::File(u.kind, u.path.clone());
        if last.1 != Some(&u.path) {
            out.push(file.clone());
            last.1 = Some(&u.path);
        }
        if !folded.contains(&file) {
            out.push(Row::At(ix));
        }
    }
    out
}

impl UsagesPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        UsagesPanel {
            focus: cx.focus_handle(),
            found: Usages::default(),
            error: None,
            searching: false,
            from: None,
            roots: Vec::new(),
            rows: Vec::new(),
            folded: HashSet::new(),
            selected: None,
            scroll: ui::list_handle("usages"),
            stop: Arc::new(AtomicBool::new(false)),
            task: None,
        }
    }

    /// Whether something was asked for (the tab is shown from then on).
    pub fn used(&self) -> bool {
        self.from.is_some()
    }

    /// Looks for `ask`'s name; the search under way, if any, ends.
    pub fn look(&mut self, ask: Ask, from: crate::definition::Target, cx: &mut Context<Self>) {
        self.stop.store(true, Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = stop.clone();
        self.from = Some(from);
        self.roots = ask.roots.clone();
        self.searching = true;
        self.error = None;
        self.task = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move { usages::find(&ask, &stop, &AtomicUsize::new(0)) }).await;
            this.update(cx, |p, cx| {
                p.searching = false;
                match found {
                    Ok(u) => {
                        // (Refresh keeps what was folded and picked.)
                        if u.name != p.found.name || u.definition.as_ref().map(|t| &t.path) != p.found.definition.as_ref().map(|t| &t.path) {
                            p.folded.clear();
                            p.selected = None;
                            p.scroll.scroll_to_item(0, ScrollStrategy::Top);
                        }
                        p.found = u;
                    }
                    Err(e) => {
                        p.found = Usages::default();
                        p.error = Some(e);
                    }
                }
                p.refresh_rows();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn refresh_rows(&mut self) {
        self.rows = rows_of(&self.found.list, &self.folded);
        if self.selected.as_ref().is_some_and(|s| !self.rows.contains(s)) {
            self.selected = None;
        }
    }

    fn rel(&self, path: &Path) -> String {
        let root = self.roots.iter().filter(|r| path.starts_with(r)).max_by_key(|r| r.components().count());
        root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path).to_string_lossy().to_string()
    }

    fn count(&self, k: Kind) -> usize {
        self.found.list.iter().filter(|u| u.kind == k).count()
    }

    fn summary(&self) -> String {
        if let Some(e) = &self.error {
            return e.clone();
        }
        let n = |k| self.count(k);
        let mut parts = Vec::new();
        if n(Kind::Use) > 0 {
            parts.push(many(n(Kind::Use), "use", "uses"));
        }
        if n(Kind::Import) > 0 {
            parts.push(many(n(Kind::Import), "import", "imports"));
        }
        if n(Kind::Possible) > 0 {
            parts.push(format!("{} possible", n(Kind::Possible)));
        }
        if parts.is_empty() {
            return "Not used anywhere in the project".into();
        }
        let files = self.found.list.iter().map(|u| &u.path).collect::<HashSet<_>>().len();
        format!("{} in {}{}", parts.join(", "), many(files, "file", "files"), if self.found.capped { " (the first ones; there are more)" } else { "" })
    }

    fn fold(&mut self, row: Row, on: Option<bool>) {
        let on = on.unwrap_or(!self.folded.contains(&row));
        if on { self.folded.insert(row) } else { self.folded.remove(&row) };
        self.refresh_rows();
    }

    /// ← and →: folds or unfolds what's picked, or the file it's in.
    fn fold_picked(&mut self, on: bool, cx: &mut Context<Self>) {
        let row = match self.selected.clone() {
            Some(Row::At(ix)) if on => Row::File(self.found.list[ix].kind, self.found.list[ix].path.clone()),
            Some(Row::At(_)) | None => return,
            Some(r) => r,
        };
        self.selected = Some(row.clone());
        self.fold(row, Some(on));
        cx.notify();
    }

    fn act(&mut self, row: Row, cx: &mut Context<Self>) {
        self.selected = Some(row.clone());
        match row {
            Row::At(ix) => {
                let u = &self.found.list[ix];
                cx.emit(Request::OpenAt { path: u.path.clone(), line: u.row, cols: u.cols.clone() });
            }
            r => self.fold(r, None),
        }
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let at = self.selected.as_ref().and_then(|s| self.rows.iter().position(|r| r == s));
        let next = at.map_or(0, |c| (c as isize + by).clamp(0, self.rows.len() as isize - 1) as usize);
        self.selected = Some(self.rows[next].clone());
        self.scroll.scroll_to_item(next, ScrollStrategy::Top);
        cx.notify();
    }

    fn render_row(&self, ix: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let row = self.rows[ix].clone();
        let selected = self.selected.as_ref() == Some(&row);
        let act = row.clone();
        let base = div()
            .id(("usage", ix))
            .debug_selector(move || format!("usage-{ix}"))
            .flex()
            .items_center()
            .h(theme::row_h())
            .pr(px(8.))
            .gap(px(4.))
            .cursor_pointer()
            .when(selected, |d| d.bg(if focused { theme::selected_focused() } else { theme::selected() }))
            .when(!selected, |d| d.hover(|s| s.bg(theme::hover())))
            .on_click(cx.listener(move |p, _, window, cx| {
                window.focus(&p.focus, cx);
                p.act(act.clone(), cx);
            }));
        let chevron = |r: &Row| ui::small_icon(if self.folded.contains(r) { "chevron-right" } else { "chevron-down" }, theme::fg_dim());
        match &row {
            Row::Section(k) => base
                .pl(px(6.))
                .child(chevron(&row))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).child(title(*k)))
                .when(*k == Kind::Possible, |d| d.tooltip(ui::tooltip("The same name on a value whose type can't be read from the code")))
                .child(ui::badge(self.count(*k).to_string(), theme::badge()))
                .into_any_element(),
            Row::File(k, path) => {
                let rel = self.rel(path);
                let n = self.found.list.iter().filter(|u| u.kind == *k && u.path == *path).count();
                base.pl(px(18.))
                    .child(chevron(&row))
                    .child(ui::file_icon(ui::file_name(&rel)))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(div().text_color(theme::fg_bright()).child(ui::file_name(&rel).to_string()))
                            .child(div().text_size(px(11.)).text_color(theme::fg_muted()).child(ui::file_dir(&rel).to_string())),
                    )
                    .child(ui::badge(n.to_string(), theme::badge()))
                    .into_any_element()
            }
            Row::At(i) => {
                let u = &self.found.list[*i];
                let byte = |c: usize| u.line.char_indices().nth(c).map_or(u.line.len(), |(b, _)| b);
                let mark = byte(u.at.start)..byte(u.at.end);
                let style = HighlightStyle { background_color: Some(theme::find_match()), color: Some(theme::fg_bright()), ..Default::default() };
                base.pl(px(46.))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(11.5)).child(StyledText::new(u.line.clone()).with_highlights([(mark, style)])))
                    .child(div().flex_none().text_size(px(10.5)).text_color(theme::fg_muted()).child(format!("{}", u.row + 1)))
                    .into_any_element()
            }
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let u = &self.found;
        let known = u.definition.clone();
        let place = known.as_ref().map(|t| format!("{}:{}", self.rel(&t.path), t.row + 1));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(2.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_none().max_w(relative(0.7)).overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(u.name.clone()))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(u.what.clone()))
                    .child(
                        ui::icon_button("usages-refresh", "refresh")
                            .debug_selector(|| "usages-refresh".into())
                            .tooltip(ui::tooltip("Look again"))
                            .on_click(cx.listener(|p, _, _, cx| {
                                if let Some(t) = p.found.definition.clone().or_else(|| p.from.clone()) {
                                    cx.emit(UsagesEvent::Again(t));
                                }
                            })),
                    ),
            )
            .children(place.zip(known).map(|(place, t)| {
                ui::link("usages-definition", place).debug_selector(|| "usages-definition".into()).text_size(theme::text_sm()).overflow_hidden().text_ellipsis().whitespace_nowrap().on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(Request::OpenAt { path: t.path.clone(), line: t.row, cols: t.col..t.col });
                }))
            }))
            .child(div().text_size(theme::text_sm()).text_color(theme::fg_dim()).child(if self.searching { "Looking through the project…".to_string() } else { self.summary() }))
    }

    /// The rows as text, and the summary under the name.
    #[cfg(test)]
    pub fn shown(&self) -> (String, Vec<String>) {
        let row = |r: &Row| match r {
            Row::Section(k) => title(*k).to_string(),
            Row::File(_, p) => self.rel(p),
            Row::At(i) => format!("{}: {}", self.found.list[*i].row + 1, self.found.list[*i].line),
        };
        (self.summary(), self.rows.iter().map(row).collect())
    }
}

impl Focusable for UsagesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for UsagesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let list = uniform_list("usages", self.rows.len(), cx.processor(move |p, range: Range<usize>, _, cx| range.map(|ix| p.render_row(ix, focused, cx)).collect::<Vec<_>>())).track_scroll(&self.scroll).size_full();
        div()
            // The same keys as Search's results.
            .key_context("SearchResults")
            .track_focus(&self.focus)
            .on_action(cx.listener(|p, _: &ResultDown, _, cx| p.step(1, cx)))
            .on_action(cx.listener(|p, _: &ResultUp, _, cx| p.step(-1, cx)))
            .on_action(cx.listener(|p, _: &CollapseFile, _, cx| p.fold_picked(true, cx)))
            .on_action(cx.listener(|p, _: &ExpandFile, _, cx| p.fold_picked(false, cx)))
            .on_action(cx.listener(|p, _: &OpenResult, _, cx| {
                if let Some(r) = p.selected.clone() {
                    p.act(r, cx);
                }
            }))
            .flex()
            .flex_col()
            .size_full()
            .text_size(theme::text_md())
            .child(self.header(cx))
            .child(div().flex_1().min_h_0().child(ui::scrolled(list, &self.scroll)))
    }
}
