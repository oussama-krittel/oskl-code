//! Moving around code: go to a symbol of the file (⌘⇧O, or @ in the file finder), the problems
//! panel, and the editable diff the change peek opens. A child of `workspace`, so it works on
//! the same private state.

use super::*;
use crate::editor::{Diag, Severity};

impl Workspace {
    // ------------------------------------------------------------------ go to symbol

    pub(super) fn go_to_symbol(&mut self, _: &GoToSymbol, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_editor().is_none() && self.active_page(cx).is_none() {
            return self.flash("Open a file to list its symbols".into(), false, cx);
        }
        self.open_cmd(CmdMode::Symbols, "", window, cx);
    }

    /// The Markdown page in front (it lists its headings as symbols).
    fn active_page(&self, cx: &App) -> Option<Entity<PreviewView>> {
        match &self.tabs.get(self.active?)?.kind {
            TabKind::Preview(v) if v.read(cx).kind == preview::Kind::Markdown => Some(v.clone()),
            _ => None,
        }
    }

    /// The active file's symbols that match: in file order until something is typed, then best first.
    pub(super) fn symbol_items(&self, query: &str, cx: &App) -> Vec<CmdItem> {
        let symbols = match (self.active_editor(), self.active_page(cx)) {
            (Some(editor), _) => editor.read(cx).symbols(),
            (None, Some(page)) => page.read(cx).symbols(cx),
            _ => return Vec::new(),
        };
        let mut hits: Vec<(i64, usize, Vec<usize>)> = symbols.iter().enumerate().filter_map(|(i, s)| util::fuzzy(query, &s.name).map(|(score, pos)| (score, i, pos))).collect();
        if !query.is_empty() {
            hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        hits.into_iter()
            .take(300)
            .map(|(_, i, positions)| {
                let s = &symbols[i];
                CmdItem { label: s.name.clone(), detail: format!("{} · line {}", s.kind, s.row + 1), value: format!("{}:{}", s.row, s.col), positions, exec: true, ..Default::default() }
            })
            .collect()
    }

    pub(super) fn go_to_symbol_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.cmd_items.get(self.cmd_sel).and_then(|i| i.value.split_once(':')).and_then(|(r, c)| Some((r.parse::<usize>().ok()?, c.parse::<usize>().ok()?)));
        let page = self.active_page(cx);
        self.close_cmd(window, cx);
        if let (Some((row, col)), Some(ed)) = (at, self.active_editor()) {
            ed.update(cx, |e, cx| e.go_to(row, col, cx));
            window.focus(&ed.read(cx).focus_target(cx), cx);
        } else if let (Some((row, _)), Some(page)) = (at, page) {
            page.update(cx, |v, cx| v.show_line(row, cx));
            window.focus(&page.read(cx).focus_target(cx), cx);
        }
    }

    // ------------------------------------------------------------------ usages and rename (language servers)

    /// ⇧F12: every place the name at the cursor is used, in the command bar.
    pub(super) fn find_usages(&mut self, _: &FindUsages, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.active_editor() else { return self.flash("Open a file to find usages".into(), false, cx) };
        let pos = ed.read(cx).buf.sel.head;
        let Some(task) = ed.update(cx, |e, cx| crate::lsp::usages(e, pos, cx)) else {
            let why = crate::lsp::unavailable(ed.read(cx).path.as_deref(), cx);
            return self.flash(why, false, cx);
        };
        cx.spawn_in(window, async move |this, cx| {
            let found = task.await;
            this.update_in(cx, |ws, window, cx| match found {
                Ok(list) if list.is_empty() => ws.flash("No usages found".into(), false, cx),
                Ok(list) => {
                    ws.usages = list;
                    ws.open_cmd(CmdMode::Usages, "", window, cx);
                }
                Err(e) => ws.flash(e, true, cx),
            })
            .ok();
        })
        .detach();
    }

    /// The usages that match what's typed: file order.
    pub(super) fn usage_items(&self, query: &str, cx: &App) -> Vec<CmdItem> {
        let root = self.root(cx);
        self.usages
            .iter()
            .enumerate()
            .filter_map(|(i, u)| {
                let rel = u.path.strip_prefix(&root).unwrap_or(&u.path).to_string_lossy().to_string();
                let detail = format!("{rel}:{}", u.row + 1);
                let positions = util::fuzzy(query, &u.text).map(|(_, p)| p).or_else(|| util::fuzzy(query, &detail).map(|_| Vec::new()))?;
                Some(CmdItem { label: u.text.clone(), detail, value: i.to_string(), positions, exec: true, ..Default::default() })
            })
            .take(500)
            .collect()
    }

    /// F2: asks for the new name of the one at the cursor.
    pub(super) fn rename_symbol(&mut self, _: &RenameSymbol, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.active_editor() else { return self.flash("Open a file to rename in it".into(), false, cx) };
        let (pos, word) = {
            let e = ed.read(cx);
            let pos = e.buf.sel.head;
            (pos, e.buf.slice(e.buf.word_range_at(pos)))
        };
        if word.trim().is_empty() {
            return self.flash("Put the cursor on a name to rename it".into(), false, cx);
        }
        self.rename_at = Some((ed, pos));
        self.open_cmd(CmdMode::Rename, &word, window, cx);
    }

    pub(super) fn rename_to(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ed, pos)) = self.rename_at.take() else { return };
        if name.is_empty() {
            return;
        }
        let Some(task) = ed.update(cx, |e, cx| crate::lsp::rename(e, pos, &name, cx)) else {
            let why = crate::lsp::unavailable(ed.read(cx).path.as_deref(), cx);
            return self.flash(why, false, cx);
        };
        cx.spawn_in(window, async move |this, cx| {
            let edits = task.await;
            this.update_in(cx, |ws, _, cx| match edits {
                Ok(files) => ws.apply_rename(&name, files, cx),
                Err(e) => ws.flash(e, true, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Open files change in their editors (one undo step each); the others on disk.
    fn apply_rename(&mut self, name: &str, files: Vec<(PathBuf, Vec<crate::lsp::Edit>)>, cx: &mut Context<Self>) {
        let editors: Vec<Entity<Editor>> = self.tabs.iter().filter_map(|t| if let TabKind::Editor(e) = &t.kind { Some(e.clone()) } else { None }).collect();
        let same = |a: &Path, b: &Path| a == b || a.canonicalize().ok().is_some_and(|a| b.canonicalize().ok() == Some(a));
        let (mut places, mut failed) = (0, Vec::new());
        for (path, edits) in &files {
            places += edits.len();
            if let Some(ed) = editors.iter().find(|e| e.read(cx).path.as_deref().is_some_and(|p| same(p, path))) {
                ed.update(cx, |e, cx| {
                    let text = crate::lsp::apply_edits(&e.buf.text(), edits);
                    e.apply_format(&text, cx);
                });
            } else if let Err(e) = std::fs::read_to_string(path).and_then(|t| std::fs::write(path, crate::lsp::apply_edits(&t, edits))) {
                failed.push(format!("{}: {e}", path.display()));
            }
        }
        if failed.is_empty() {
            let n = files.len();
            self.flash(format!("Renamed to {name}: {places} place{} in {n} file{}", if places == 1 { "" } else { "s" }, if n == 1 { "" } else { "s" }), false, cx);
        } else {
            self.flash(format!("Not renamed in {}", failed.join(", ")), true, cx);
        }
    }

    // ------------------------------------------------------------------ problems

    /// Every problem the linters, the type checker and the data-file checks found: errors first,
    /// then by file and line.
    pub(super) fn problem_rows(&self) -> Vec<(PathBuf, Diag)> {
        let mut rows: Vec<(PathBuf, Diag)> = self.all_diags().flat_map(|(p, ds)| ds.iter().map(move |d| (p.clone(), d.clone()))).collect();
        rows.sort_by(|a, b| (a.1.severity, &a.0, a.1.row, a.1.col).cmp(&(b.1.severity, &b.0, b.1.row, b.1.col)));
        rows
    }

    /// The mode line's counts and `:problems` both come here: the bottom panel, on its Problems tab.
    pub(super) fn show_problems(&mut self, cx: &mut Context<Self>) {
        self.shell.problems = true;
        self.output_visible = true;
        self.output_sel = 0;
        self.output_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// The mode line's counts: open the panel, or close it when it already shows the problems.
    pub(super) fn toggle_problems(&mut self, cx: &mut Context<Self>) {
        if self.shell.problems && self.output_visible {
            self.output_visible = false;
            cx.notify();
        } else {
            self.show_problems(cx);
        }
    }

    pub(super) fn open_problem(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, d)) = self.problem_rows().into_iter().nth(ix) else { return };
        self.output_sel = ix;
        self.open_file(path, Some(d.row + 1), false, window, cx);
        if let Some(ed) = self.active_editor() {
            ed.update(cx, |e, cx| e.go_to(d.row, d.col, cx));
        }
    }

    /// The panel's rows: severity, message, and where it is.
    pub(super) fn render_problems(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = Rc::new(self.problem_rows());
        if rows.is_empty() {
            return div()
                .id("problems-empty")
                .debug_selector(|| "problems-empty".into())
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px(px(16.))
                .text_size(theme::text_md())
                .text_color(theme::fg_muted())
                .child("No problems found. Lint runs when a file opens or saves; TypeScript is checked when a .ts or .tsx file saves.")
                .into_any_element();
        }
        let root = self.root(cx);
        crate::ui::scrolled(uniform_list(
            "problems",
            rows.len(),
            cx.processor(move |ws, range: Range<usize>, window, cx| {
                range
                    .filter_map(|ix| {
                        let (path, d) = rows.get(ix)?;
                        let selected = ix == ws.output_sel && ws.output_focus.is_focused(window);
                        let place = format!("{}:{}", path.strip_prefix(&root).unwrap_or(path).to_string_lossy(), d.row + 1);
                        let sel = format!("problem-{ix}");
                        Some(
                            ui::row(("problem", ix), selected, true)
                                .debug_selector(move || sel)
                                .gap(px(8.))
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .px(px(12.))
                                .text_size(theme::text_md())
                                .text_color(theme::fg())
                                .on_click(cx.listener(move |ws, _, window, cx| ws.open_problem(ix, window, cx)))
                                .child(ui::small_icon(if d.severity == Severity::Error { "error" } else { "warning" }, d.severity.color()))
                                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(crate::tserror::label(&d.message, d.source == "ts")))
                                .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(d.source.clone()))
                                .child(div().flex_none().max_w(relative(0.5)).overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::fg_dim()).child(place))
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.output_scroll)
        .flex_1(), &self.output_scroll)
        .into_any_element()
    }

    // ------------------------------------------------------------------ the editable diff of a file

    /// The change peek's "Open diff": the file's changes against the index, editable.
    pub(super) fn open_changes_of(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path.clone() else { return };
        let repo = self.repo_for(&path, cx);
        let root = repo.read(cx).root.clone();
        let Some(rel) = path.strip_prefix(&root).ok().map(|p| p.to_string_lossy().to_string()) else { return };
        if self.git_root(cx) != root {
            self.select_repo(&root, window, cx);
        }
        self.open_diff(DiffSpec { path: rel, old_path: None, left: Rev::Index, right: Rev::Working, back: None }, false, window, cx);
    }
}

#[cfg(test)]
#[path = "code_nav_tests.rs"]
mod tests;
