//! How a Markdown file shows: as its text (Code), rendered in its place (Preview), or rendered
//! beside its text (Beside). Settings choose how files open; the switch in a file's bar changes
//! it for that file, at any time, and the file keeps that choice. With Code, the eye (⇧⌘V)
//! shows the page in place or beside, as Settings say. A child of `workspace`.

use super::*;
use std::collections::HashMap;

pub use crate::settings::MdMode;

// ---------------------------------------------------------------- choices kept per file

#[cfg(not(test))]
fn store() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/oskl/markdown-open.json"))
}

#[cfg(test)]
fn store() -> Option<PathBuf> {
    // Per test thread: parallel tests don't see each other's choices.
    thread_local!(static FILE: PathBuf = std::env::temp_dir().join(format!("oskl-md-open-{}-{:?}.json", std::process::id(), std::thread::current().id())));
    Some(FILE.with(|f| f.clone()))
}

fn read_all() -> HashMap<String, String> {
    store().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The choice made for this file with the switch, if any.
pub fn chosen(path: &Path) -> Option<MdMode> {
    read_all().get(&path.to_string_lossy().to_string()).map(|s| MdMode::from_id(s))
}

/// Keeps (or forgets, with None) the choice for this file.
fn keep(path: &Path, mode: Option<MdMode>) {
    let Some(file) = store() else { return };
    let mut all = read_all();
    let key = path.to_string_lossy().to_string();
    match mode {
        Some(m) => all.insert(key, m.id().to_string()),
        None => all.remove(&key),
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    if let Ok(json) = serde_json::to_vec_pretty(&all) {
        std::fs::write(file, json).ok();
    }
}

impl Workspace {
    /// How this Markdown file shows: its own choice, else Settings'.
    pub(super) fn md_mode(&self, path: &Path) -> MdMode {
        chosen(path).unwrap_or(self.settings.md_open)
    }

    /// The text's editor tab of `path`, if it's open.
    fn md_editor_ix(&self, path: &Path, cx: &App) -> Option<usize> {
        self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Editor(e) if e.read(cx).path.as_deref() == Some(path)))
    }

    /// The rendered pages of `path` that follow `editor`.
    fn md_pages_of(&self, path: &Path, editor: &Entity<Editor>, cx: &App) -> Vec<usize> {
        let mine = |t: &Tab| matches!(&t.kind, TabKind::Preview(v) if v.read(cx).path == path && (v.read(cx).source.as_ref() == Some(editor) || (v.read(cx).source.is_none() && v.read(cx).rev.is_none())));
        self.tabs.iter().enumerate().filter(|(_, t)| mine(t)).map(|(i, _)| i).collect()
    }

    /// What the switch of the text's bar shows on: Beside when a page follows it in another split.
    pub(super) fn md_mode_shown(&self, editor: &Entity<Editor>, cx: &App) -> MdMode {
        let Some(path) = editor.read(cx).path.clone() else { return MdMode::Code };
        let here = self.pane_of_tab(self.tabs.iter().find(|t| matches!(&t.kind, TabKind::Editor(e) if e == editor)).map(|t| t.id).unwrap_or(usize::MAX));
        let beside = self.md_pages_of(&path, editor, cx).into_iter().any(|ix| self.pane_of_tab(self.tabs[ix].id) != here);
        if beside { MdMode::Beside } else { MdMode::Code }
    }

    /// Whether this tab is a Markdown file's page with no text open behind it.
    pub(super) fn md_page_alone(&self, ix: usize, cx: &App) -> bool {
        matches!(&self.tabs[ix].kind, TabKind::Preview(v) if { let v = v.read(cx); v.kind == preview::Kind::Markdown && v.source.is_none() && v.rev.is_none() })
    }

    /// The page a file shows as, alone in its tab (when that's how the file shows).
    pub(super) fn md_page_of(&self, path: &Path, cx: &App) -> Option<usize> {
        let of = |ix: &usize| self.md_page_alone(*ix, cx) && matches!(&self.tabs[*ix].kind, TabKind::Preview(v) if v.read(cx).path == path);
        self.active.filter(of).or_else(|| (0..self.tabs.len()).find(of)).filter(|_| self.md_mode(path) == MdMode::Preview)
    }

    /// A Markdown file that opens as its page: only the page, which reads the file by itself.
    /// False: it isn't one, or opens another way.
    pub(super) fn md_open_page(&mut self, path: &Path, preview_tab: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !preview::is_markdown(path) || self.md_mode(path) != MdMode::Preview {
            return false;
        }
        self.open_preview(path.to_path_buf(), None, false, preview_tab, window, cx);
        true
    }

    /// The page in place of the text's tab, for a file that shows as its page. Its editor is kept
    /// for the way back. With changes that aren't saved the text stays, and the page follows it.
    /// False: the file doesn't show as its page.
    pub(super) fn md_page_instead(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let TabKind::Editor(editor) = &self.tabs[ix].kind else { return false };
        let (editor, text) = (editor.clone(), self.tabs[ix].id);
        let Some(path) = editor.read(cx).path.clone().filter(|p| preview::is_markdown(p) && self.md_mode(p) == MdMode::Preview) else { return false };
        if editor.read(cx).buf.is_dirty() {
            self.tabs[ix].preview = false;
            self.open_preview(path, Some(editor), false, false, window, cx);
            return true;
        }
        let row = editor.read(cx).cursor_rc().0;
        self.activate(ix, window, cx);
        self.open_preview(path, None, false, false, window, cx);
        let Some(TabKind::Preview(page)) = self.active.map(|a| &self.tabs[a].kind) else { return true };
        let (page, id) = (page.clone(), self.active.map(|a| self.tabs[a].id));
        self.drop_tab(text);
        self.free_pages(cx);
        page.update(cx, |v, cx| {
            v.kept = Some(editor);
            v.show_line(row, cx);
        });
        if let Some(ix) = id.and_then(|id| self.tab_ix(id)) {
            self.activate(ix, window, cx);
        }
        true
    }

    /// The text in place of a page's tab, where the page was being read: the editor it had, with
    /// what it can undo, or a new one.
    pub(super) fn md_text_instead(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.md_page_alone(ix, cx) {
            return;
        }
        let TabKind::Preview(page) = &self.tabs[ix].kind else { return };
        let (page, id) = (page.clone(), self.tabs[ix].id);
        let (path, line, kept) = page.update(cx, |v, _| (v.path.clone(), v.top_line(), v.kept.take()));
        self.activate(ix, window, cx);
        match kept.filter(|_| self.md_editor_ix(&path, cx).is_none()) {
            Some(ed) => {
                // (It may have changed on disk since.)
                ed.update(cx, |ed, cx| {
                    ed.reload_if_clean(cx);
                    ed.go_to(line, 0, cx);
                });
                self.add_editor_tab(ed, path, false, window, cx);
            }
            None => {
                let ed = match self.md_editor_ix(&path, cx).map(|ix| (ix, &self.tabs[ix].kind)) {
                    Some((ix, TabKind::Editor(ed))) => {
                        let ed = ed.clone();
                        self.activate(ix, window, cx);
                        ed
                    }
                    _ if !path.is_file() => return self.flash(format!("No such file: {}", path.display()), true, cx),
                    _ => self.open_text(path, false, window, cx),
                };
                ed.update(cx, |ed, cx| ed.go_to(line, 0, cx));
            }
        }
        let Some(text) = self.active.map(|a| self.tabs[a].id).filter(|t| *t != id) else { return };
        page.update(cx, |v, cx| v.release(window, cx));
        self.drop_tab(id);
        if let Some(ix) = self.tab_ix(text) {
            self.activate(ix, window, cx);
        }
    }

    /// A page follows its text, when that is open.
    pub(super) fn md_follow_text(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(TabKind::Editor(editor)) = self.md_editor_ix(path, cx).map(|ix| &self.tabs[ix].kind) else { return };
        let editor = editor.clone();
        for ix in self.md_pages_of(path, &editor, cx) {
            if let TabKind::Preview(v) = &self.tabs[ix].kind {
                v.clone().update(cx, |v, cx| v.attach(editor.clone(), window, cx));
            }
        }
    }

    /// Pages that followed a text whose tab is gone follow the file from now on.
    pub(super) fn free_pages(&mut self, cx: &mut Context<Self>) {
        let texts: Vec<EntityId> = self.tabs.iter().filter_map(|t| if let TabKind::Editor(e) = &t.kind { Some(e.entity_id()) } else { None }).collect();
        for t in &self.tabs {
            if let TabKind::Preview(v) = &t.kind
                && v.read(cx).source.as_ref().is_some_and(|s| !texts.contains(&s.entity_id()))
            {
                v.clone().update(cx, |v, cx| v.detach(cx));
            }
        }
    }

    /// A Markdown file just opened as text: its page beside it, when it opens so.
    pub(super) fn md_open_as(&mut self, editor: Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path.clone().filter(|p| preview::is_markdown(p)) else { return };
        // (A session puts the page back by itself, in the split it was in.)
        if self.md_mode(&path) != MdMode::Beside || self.md_saved.contains(&path) {
            return;
        }
        if let Some(ix) = self.md_editor_ix(&path, cx) {
            self.tabs[ix].preview = false;
        }
        self.open_preview(path, Some(editor), true, false, window, cx);
    }

    /// A Markdown file opened again while its text is open: shows it the way it opens, the page
    /// it has or a new one. False: it's its text that shows.
    pub(super) fn md_show_again(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let TabKind::Editor(editor) = &self.tabs[ix].kind else { return false };
        let editor = editor.clone();
        let Some(path) = editor.read(cx).path.clone().filter(|p| preview::is_markdown(p)) else { return false };
        match self.md_mode(&path) {
            MdMode::Code => false,
            MdMode::Preview => self.md_page_instead(ix, window, cx),
            MdMode::Beside if !self.md_pages_of(&path, &editor, cx).is_empty() => false,
            MdMode::Beside => {
                self.activate(ix, window, cx);
                self.md_open_as(editor, window, cx);
                true
            }
        }
    }

    /// The switch: `path` shows as `mode` now, and opens that way from now on.
    pub(super) fn switch_md(&mut self, path: PathBuf, mode: MdMode, window: &mut Window, cx: &mut Context<Self>) {
        keep(&path, (mode != self.settings.md_open).then_some(mode));
        if self.md_editor_ix(&path, cx).is_none() {
            // Only its page is open: the one in front, else the first.
            let of = |ix: &usize| self.md_page_alone(*ix, cx) && matches!(&self.tabs[*ix].kind, TabKind::Preview(v) if v.read(cx).path == path);
            let Some(ix) = self.active.filter(of).or_else(|| (0..self.tabs.len()).find(of)) else { return self.open_file(path, None, false, window, cx) };
            if mode == MdMode::Preview {
                return self.activate(ix, window, cx);
            }
            self.md_text_instead(ix, window, cx);
        }
        let Some(ix) = self.md_editor_ix(&path, cx) else { return };
        let TabKind::Editor(editor) = &self.tabs[ix].kind else { return };
        let editor = editor.clone();
        // The pages that follow it go; the one asked for is made again where it belongs. Back to
        // the text, it opens where the page in front was being read.
        let pages = self.md_pages_of(&path, &editor, cx);
        let line = self.active.filter(|a| pages.contains(a)).and_then(|a| match &self.tabs[a].kind {
            TabKind::Preview(v) => Some(v.read(cx).top_line()),
            _ => None,
        });
        let mut ids: Vec<usize> = pages.iter().map(|ix| self.tabs[*ix].id).collect();
        while let Some(id) = ids.pop() {
            if let Some(ix) = self.tab_ix(id) {
                self.close_tab(ix, true, window, cx);
            }
        }
        if let Some(ix) = self.md_editor_ix(&path, cx) {
            self.tabs[ix].preview = false;
            self.activate(ix, window, cx);
            match mode {
                MdMode::Preview => {
                    self.md_page_instead(ix, window, cx);
                }
                MdMode::Beside => self.open_preview(path, Some(editor), true, false, window, cx),
                MdMode::Code => {
                    if let Some(line) = line {
                        editor.update(cx, |ed, cx| ed.go_to(line, 0, cx));
                    }
                }
            }
        }
        cx.notify();
    }

    /// The eye (⇧⌘V) on a Markdown file's text when Settings say beside: the page beside it,
    /// or closed again. Whether it handled it.
    pub(super) fn md_eye_beside(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(path) = editor.read(cx).path.clone().filter(|p| preview::is_markdown(p)) else { return false };
        if !self.settings.md_eye_beside {
            return false;
        }
        if self.md_mode_shown(editor, cx) == MdMode::Beside {
            let mut ids: Vec<usize> = self.md_pages_of(&path, editor, cx).into_iter().map(|ix| self.tabs[ix].id).collect();
            while let Some(id) = ids.pop() {
                if let Some(ix) = self.tab_ix(id) {
                    self.close_tab(ix, true, window, cx);
                }
            }
            if let Some(ix) = self.md_editor_ix(&path, cx) {
                self.activate(ix, window, cx);
            }
        } else {
            self.open_preview(path, Some(editor.clone()), true, false, window, cx);
        }
        true
    }

    /// The Code | Preview | Beside switch for a Markdown file's bar (`shown` is lit).
    pub(super) fn md_switch(&self, pane: usize, path: &Path, shown: MdMode, cx: &mut Context<Self>) -> AnyElement {
        let segs = MdMode::ALL.map(|mode| {
            let key = SharedString::from(format!("md-mode-{}-{pane}", mode.id()));
            let on = mode == shown;
            let path = path.to_path_buf();
            div()
                .id(key.clone())
                .debug_selector(move || key.to_string())
                .flex()
                .items_center()
                .h(px(18.))
                .px(px(7.))
                .rounded(px(3.))
                .cursor_pointer()
                .text_size(px(11.))
                .when(on, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                .when(!on, |d| d.text_color(theme::fg_muted()).hover(|s| s.bg(theme::hover()).text_color(theme::fg())))
                .tooltip(ui::tooltip(match mode {
                    MdMode::Code => "This file shows as its text",
                    MdMode::Preview => "This file shows rendered, in place of its text",
                    MdMode::Beside => "This file shows rendered beside its text",
                }))
                .child(mode.label())
                .on_click(cx.listener(move |ws, _, w, cx| {
                    ws.set_focused_pane(pane);
                    ws.switch_md(path.clone(), mode, w, cx);
                }))
        });
        div().flex().flex_none().items_center().gap(px(1.)).p(px(1.)).rounded(px(4.)).border_1().border_color(theme::border()).children(segs).into_any_element()
    }

    /// The bar over a rendered Markdown page: its name, and the switch (Code goes back to the text).
    pub(super) fn md_page_crumb(&self, pane: usize, path: &Path, cx: &mut Context<Self>) -> AnyElement {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        div()
            .id(SharedString::from(format!("crumb-{pane}")))
            .debug_selector(move || format!("crumb-{pane}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(24.))
            .pl(px(14.))
            .pr(px(6.))
            .overflow_hidden()
            .border_b_1()
            .border_color(theme::border())
            .text_size(px(12.))
            .text_color(theme::fg_muted())
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(theme::fg_bright()).child(name))
            .child(div().flex_1())
            .child(self.md_switch(pane, path, MdMode::Preview, cx))
            .into_any_element()
    }

    /// Settings' Markdown part: how files open, and (opening as Code) where the eye shows the page.
    pub(super) fn render_md_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let choice = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Workspace)| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_1()
                .py(px(3.))
                .text_center()
                .rounded(px(4.))
                .cursor_pointer()
                .when(on, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                .when(!on, |d| d.text_color(theme::fg_dim()).hover(|s| s.bg(theme::hover())))
                .on_click(cx.listener(move |ws, _, _, cx| {
                    set(ws);
                    ws.settings.save();
                    cx.notify();
                }))
                .child(label)
        };
        let row = |children: Vec<Stateful<Div>>| div().flex().gap(px(2.)).mx(px(14.)).p(px(2.)).rounded(px(5.)).border_1().border_color(theme::border_input()).children(children);
        let note = |text: &'static str| div().px(px(14.)).pt(px(3.)).pb(px(6.)).text_size(px(10.)).text_color(theme::fg_muted()).child(text);
        let open = self.settings.md_open;
        let beside = self.settings.md_eye_beside;
        div()
            .flex()
            .flex_col()
            .child(div().px(px(14.)).pb(px(4.)).text_size(px(11.)).text_color(theme::fg_dim()).child("Open files as"))
            .child(row(vec![
                choice("md-open-code", "Code", open == MdMode::Code, cx, |ws| ws.settings.md_open = MdMode::Code),
                choice("md-open-preview", "Preview", open == MdMode::Preview, cx, |ws| ws.settings.md_open = MdMode::Preview),
                choice("md-open-beside", "Beside", open == MdMode::Beside, cx, |ws| ws.settings.md_open = MdMode::Beside),
            ]))
            .child(note("A file's own switch (in its bar) changes it for that file"))
            .when(open == MdMode::Code, |d| {
                d.child(div().px(px(14.)).pb(px(4.)).text_size(px(11.)).text_color(theme::fg_dim()).child(crate::keybindings::shown("⇧⌘V shows the page")))
                    .child(row(vec![
                        choice("md-eye-place", "In place", !beside, cx, |ws| ws.settings.md_eye_beside = false),
                        choice("md-eye-beside", "Beside", beside, cx, |ws| ws.settings.md_eye_beside = true),
                    ]))
                    .child(note("Again goes back to the text"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use super::super::{ShowSettings, TabKind, Workspace};
    use super::{MdMode, chosen};
    use gpui::{Entity, TestAppContext, VisualTestContext};

    fn click(cx: &mut VisualTestContext, sel: &str) {
        let b = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} on screen"));
        cx.simulate_click(b.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    }

    /// What's in front: "code", "page", or something else.
    fn front(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> &'static str {
        ws.read_with(cx, |ws, _| match ws.active.and_then(|a| ws.tabs.get(a)).map(|t| &t.kind) {
            Some(TabKind::Editor(_)) => "code",
            Some(TabKind::Preview(_)) => "page",
            _ => "other",
        })
    }

    fn pages(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
        ws.read_with(cx, |ws, _| ws.tabs.iter().filter(|t| matches!(t.kind, TabKind::Preview(_))).count())
    }

    /// Every tab: what it shows, and of which file.
    fn tabs(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
        let name = |p: &std::path::Path| p.file_name().unwrap().to_string_lossy().into_owned();
        ws.read_with(cx, |ws, cx| ws.tabs.iter().map(|t| match &t.kind {
            TabKind::Editor(e) => format!("code {}", name(e.read(cx).path.as_ref().unwrap())),
            TabKind::Preview(v) => format!("page {}", name(&v.read(cx).path)),
            _ => "other".into(),
        }).collect())
    }

    fn open(ws: &Entity<Workspace>, cx: &mut VisualTestContext, name: &str) {
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join(name), None, false, window, cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn markdown_opens_as_its_text_with_a_switch_and_no_eye(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |p| std::fs::write(p.join("a.md"), "# A\n\ntext\n").unwrap());
        open(&ws, cx, "a.md");
        assert_eq!(front(&ws, cx), "code", "as main always did: the text");
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        assert!(cx.debug_bounds(Box::leak(format!("crumb-preview-{pane}").into_boxed_str())).is_none(), "no eye: the switch does it");
        // ⇧⌘V: the page in place, and the switch's Code the text again.
        crate::keybindings::press(cx, "cmd-shift-v");
        cx.run_until_parked();
        assert_eq!(front(&ws, cx), "page");
        click(cx, &format!("md-mode-code-{pane}"));
        assert_eq!(front(&ws, cx), "code", "Code on the page's bar goes back to the text");
    }

    #[gpui::test]
    fn settings_open_markdown_rendered_and_a_files_switch_wins(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |p| {
            std::fs::write(p.join("a.md"), "# A\n").unwrap();
            std::fs::write(p.join("b.md"), "# B\n").unwrap();
        });
        ws.update(cx, |ws, _| ws.settings.md_open = MdMode::Preview);
        open(&ws, cx, "a.md");
        assert_eq!(front(&ws, cx), "page", "Settings say Preview");
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        // This file, back to its text: it stays so, the other files don't.
        click(cx, &format!("md-mode-code-{pane}"));
        assert_eq!((front(&ws, cx), pages(&ws, cx)), ("code", 0));
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        assert_eq!(chosen(&root.join("a.md")), Some(MdMode::Code));
        ws.update_in(cx, |ws, window, cx| {
            let ix = ws.active.unwrap();
            ws.close_tab(ix, true, window, cx);
        });
        cx.run_until_parked();
        open(&ws, cx, "a.md");
        assert_eq!(front(&ws, cx), "code", "a.md remembers its choice");
        open(&ws, cx, "b.md");
        assert_eq!(front(&ws, cx), "page", "b.md still follows Settings");
    }

    #[gpui::test]
    fn clicked_again_in_the_explorer_it_still_opens_as_its_page(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |p| {
            std::fs::write(p.join("a.md"), "# A\n").unwrap();
            std::fs::write(p.join("b.md"), "# B\n").unwrap();
            std::fs::write(p.join("c.txt"), "c\n").unwrap();
        });
        ws.update(cx, |ws, _| ws.settings.md_open = MdMode::Preview);
        // A single click, as the explorer sends it.
        let show = |cx: &mut VisualTestContext, name: &str| {
            ws.update_in(cx, |ws, window, cx| {
                let path = ws.root(cx).join(name);
                ws.handle_request(&crate::request::Request::ShowFile(path), window, cx);
            });
            cx.run_until_parked();
        };
        for (name, what) in [("a.md", "page"), ("c.txt", "code"), ("a.md", "page"), ("b.md", "page"), ("a.md", "page"), ("a.md", "page")] {
            show(cx, name);
            assert_eq!(front(&ws, cx), what, "{name}");
        }
        assert_eq!(tabs(&ws, cx), ["page a.md"], "one tab for the file, only being looked at: the next one takes its place");
        // ⇧⌘V still goes to the text, in the same tab.
        crate::keybindings::press(cx, "cmd-shift-v");
        cx.run_until_parked();
        assert_eq!(tabs(&ws, cx), ["code a.md"], "the text in its place");
        show(cx, "c.txt");
        show(cx, "a.md");
        assert_eq!(front(&ws, cx), "page");
        // A line asked for (a search result) is in the text.
        ws.update_in(cx, |ws, window, cx| {
            let path = ws.root(cx).join("a.md");
            ws.open_file(path, Some(1), false, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(front(&ws, cx), "code");
        assert_eq!(tabs(&ws, cx).iter().filter(|t| t.ends_with("a.md")).count(), 1, "and still one tab for it");
    }

    #[gpui::test]
    fn beside_puts_the_page_in_the_next_split_and_code_takes_it_away(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |p| std::fs::write(p.join("a.md"), "# A\n").unwrap());
        open(&ws, cx, "a.md");
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        click(cx, &format!("md-mode-beside-{pane}"));
        assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2, "the page beside, in a split");
        assert_eq!((front(&ws, cx), pages(&ws, cx)), ("code", 1), "typing stays in the text");
        assert!(ws.read_with(cx, |ws, cx| {
            let TabKind::Editor(e) = &ws.tabs[ws.active.unwrap()].kind else { return false };
            ws.md_mode_shown(e, cx) == MdMode::Beside
        }));
        click(cx, &format!("md-mode-code-{pane}"));
        assert_eq!(pages(&ws, cx), 0, "Code closes the page beside");
        click(cx, &format!("md-mode-preview-{pane}"));
        assert_eq!((front(&ws, cx), pages(&ws, cx)), ("page", 1), "Preview: in its place");
    }

    #[gpui::test]
    fn the_eye_can_open_the_page_beside_and_close_it(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |p| std::fs::write(p.join("a.md"), "# A\n").unwrap());
        ws.update(cx, |ws, _| ws.settings.md_eye_beside = true);
        open(&ws, cx, "a.md");
        crate::keybindings::press(cx, "cmd-shift-v");
        cx.run_until_parked();
        assert_eq!((front(&ws, cx), pages(&ws, cx)), ("code", 1), "beside, typing stays here");
        crate::keybindings::press(cx, "cmd-shift-v");
        cx.run_until_parked();
        assert_eq!(pages(&ws, cx), 0, "again closes it");
    }

    #[gpui::test]
    fn settings_show_the_markdown_choices(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        ws.update_in(cx, |ws, window, cx| ws.show_settings(&ShowSettings, window, cx));
        cx.run_until_parked();
        click(cx, "md-open-beside");
        assert_eq!(ws.read_with(cx, |ws, _| ws.settings.md_open), MdMode::Beside);
        assert!(cx.debug_bounds("md-eye-beside").is_none(), "the eye's choice is for Code only");
        click(cx, "md-open-code");
        click(cx, "md-eye-beside");
        assert!(ws.read_with(cx, |ws, _| ws.settings.md_eye_beside));
    }

    /// How many blocks each page has, once it has settled.
    fn blocks(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<usize> {
        for _ in 0..4 {
            cx.executor().advance_clock(std::time::Duration::from_millis(200));
            cx.run_until_parked();
            cx.update(|w, _| w.refresh());
            cx.run_until_parked();
        }
        ws.read_with(cx, |ws, cx| ws.tabs.iter().filter_map(|t| if let TabKind::Preview(v) = &t.kind { Some(v.read(cx).block_count()) } else { None }).collect())
    }

    /// Another program (an agent, a `git pull`) writes the file: `n` paragraphs.
    fn written_outside(ws: &Entity<Workspace>, cx: &mut VisualTestContext, n: usize) {
        let path = ws.read_with(cx, |ws, cx| ws.root(cx)).join("README.md");
        std::fs::write(&path, (0..n).map(|i| format!("paragraph {i}\n\n")).collect::<String>()).unwrap();
        ws.update_in(cx, |ws, _, cx| ws.on_fs_change([path].into_iter().collect(), cx));
    }

    fn with_readme<'a>(cx: &'a mut TestAppContext, mode: MdMode) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let (ws, cx) = setup_with(cx, |p| {
            std::fs::write(p.join("README.md"), "# Shop\n").unwrap();
            std::fs::write(p.join("a.txt"), "a\n").unwrap();
        });
        ws.update(cx, |ws, _| ws.settings.md_open = mode);
        (ws, cx)
    }

    #[gpui::test]
    fn a_file_that_opens_as_its_page_has_one_tab(cx: &mut TestAppContext) {
        let (ws, cx) = with_readme(cx, MdMode::Preview);
        open(&ws, cx, "README.md");
        assert_eq!(tabs(&ws, cx), ["page README.md"]);
        written_outside(&ws, cx, 3);
        assert_eq!(blocks(&ws, cx), [3], "it follows the file");
        // To the text and back, in the same tab, with what was undone still there.
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        crate::keybindings::press(cx, "cmd-shift-v");
        cx.run_until_parked();
        assert_eq!(tabs(&ws, cx), ["code README.md"]);
        let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        ed.update(cx, |e, cx| {
            e.replace_range(0..0, "typed here\n\n", cx);
            e.save(cx).unwrap();
        });
        crate::keybindings::press(cx, "cmd-shift-v");
        assert_eq!((tabs(&ws, cx), blocks(&ws, cx)), (vec!["page README.md".to_string()], vec![4]));
        crate::keybindings::press(cx, "cmd-shift-v");
        cx.run_until_parked();
        let again = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        assert_eq!(again, ed, "the same text, with its undo");
        crate::keybindings::press(cx, "cmd-z");
        cx.run_until_parked();
        assert!(!ed.read_with(cx, |e, _| e.text()).contains("typed here"));
        // Not saved: the text stays, and the page shows what is typed.
        assert!(ed.read_with(cx, |e, _| e.buf.is_dirty()));
        crate::keybindings::press(cx, "cmd-shift-v");
        assert_eq!((tabs(&ws, cx), blocks(&ws, cx)), (vec!["code README.md".to_string(), "page README.md".into()], vec![3]));
        click(cx, &format!("md-mode-code-{pane}"));
        assert_eq!(tabs(&ws, cx), ["code README.md"]);
    }

    #[gpui::test]
    fn the_switch_keeps_one_tab(cx: &mut TestAppContext) {
        let (ws, cx) = with_readme(cx, MdMode::Preview);
        open(&ws, cx, "README.md");
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        for (mode, want) in [("code", vec!["code README.md"]), ("preview", vec!["page README.md"]), ("beside", vec!["code README.md", "page README.md"]), ("code", vec!["code README.md"]), ("preview", vec!["page README.md"])] {
            click(cx, &format!("md-mode-{mode}-{pane}"));
            assert_eq!(tabs(&ws, cx), want, "{mode}");
        }
    }

    #[gpui::test]
    fn a_page_follows_the_file_when_its_text_is_closed(cx: &mut TestAppContext) {
        // Opened as text, the page shown over it; the text's tab then goes, by itself or closed.
        for closed in [true, false] {
            let (ws, cx) = with_readme(cx, MdMode::Code);
            let root = ws.read_with(cx, |ws, cx| ws.root(cx));
            ws.update_in(cx, |ws, w, cx| ws.open_file(root.join("README.md"), None, true, w, cx));
            crate::keybindings::press(cx, "cmd-shift-v");
            assert_eq!(blocks(&ws, cx), [1]);
            written_outside(&ws, cx, 2);
            assert_eq!(blocks(&ws, cx), [2], "with its text open");
            ws.update_in(cx, |ws, w, cx| {
                if closed {
                    let ix = ws.tabs.iter().position(|t| matches!(t.kind, TabKind::Editor(_))).unwrap();
                    ws.close_tab(ix, false, w, cx);
                } else {
                    ws.open_file(root.join("a.txt"), None, true, w, cx);
                }
            });
            written_outside(&ws, cx, 5);
            ws.update_in(cx, |ws, w, cx| {
                let ix = ws.tabs.iter().position(|t| matches!(t.kind, TabKind::Preview(_))).unwrap();
                ws.activate(ix, w, cx);
            });
            assert_eq!(blocks(&ws, cx), [5], "text closed: {closed}");
        }
    }

    #[gpui::test]
    fn after_a_restart_a_file_has_the_tabs_it_had(cx: &mut TestAppContext) {
        for (mode, want) in [(MdMode::Preview, vec!["page README.md"]), (MdMode::Beside, vec!["code README.md", "page README.md"])] {
            let (ws, cx) = with_readme(cx, mode);
            let root = ws.read_with(cx, |ws, cx| ws.root(cx));
            open(&ws, cx, "README.md");
            assert_eq!(tabs(&ws, cx), want);
            let panes = ws.read_with(cx, |ws, _| ws.panes.len());
            ws.update(cx, |ws, cx| ws.save_session(cx));
            if mode == MdMode::Preview {
                // As 1.4.0 saved it: the text and its page, two tabs for one file.
                let mut s = crate::session::load(&root).unwrap();
                s.panes[0].items.insert(0, crate::session::ItemState::File { path: root.join("README.md"), row: 0, col: 0 });
                s.panes[0].active = Some(1);
                crate::session::save(&root, &s);
            }
            let (ws2, cx) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
            ws2.update_in(cx, |ws, w, cx| {
                ws.settings.md_open = mode;
                ws.restore_session(w, cx);
            });
            assert_eq!((tabs(&ws2, cx), ws2.read_with(cx, |ws, _| ws.panes.len())), (want.iter().map(|s| s.to_string()).collect(), panes), "{mode:?}");
            written_outside(&ws2, cx, 4);
            assert_eq!(blocks(&ws2, cx), [4]);
        }
    }
}
