//! The project's documents beside its notes (the Docs tab), and the path over a file, whose folders
//! open as lists to go to another. A child of `workspace`.

use super::*;
use std::time::Instant;

#[derive(Default)]
pub(super) struct Docs {
    /// Made when the tab is first shown.
    tree: Option<(Entity<FileTree>, Subscription)>,
    /// What this project lists, when it's not only Markdown.
    pub(super) rules: Option<String>,
    crumb: Option<Crumb>,
    /// The list just closed by pressing outside it: that press on its own folder doesn't open it again.
    closed: Option<(usize, usize, Instant)>,
}

/// The list open under a folder of the path.
struct Crumb {
    pane: usize,
    /// Which one, by its place in the path (0: the project).
    part: usize,
    /// Its folder, and the one listed now: that, or one gone into from there.
    top: PathBuf,
    dir: PathBuf,
    items: Vec<(PathBuf, bool)>,
    scroll: UniformListScrollHandle,
}

const ROW_H: f32 = 24.;
const ROWS: usize = 14;

impl Workspace {
    // ------------------------------------------------------------------ the Docs tab

    pub(super) fn docs_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<FileTree> {
        if let Some((t, _)) = &self.docs.tree {
            return t.clone();
        }
        let (repo, rules) = (self.repo.clone(), self.docs.rules.clone().unwrap_or_else(|| crate::docs::DEFAULT.into()));
        let tree = cx.new(|cx| FileTree::docs(repo, &rules, cx));
        let sub = cx.subscribe_in(&tree, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
        self.docs.tree = Some((tree.clone(), sub));
        self.push_docs(cx);
        tree
    }

    /// The project's folders and repositories, whose lists of files it's made from.
    pub(super) fn push_docs(&self, cx: &mut Context<Self>) {
        let Some((tree, _)) = &self.docs.tree else { return };
        let mut lists: Vec<Entity<Repo>> = std::iter::once(self.repo.clone()).chain(self.folders.iter().cloned()).collect();
        lists.extend(self.repos.iter().filter(|r| !lists.contains(r)).cloned().collect::<Vec<_>>());
        let extra = self.folders.iter().map(|f| f.read(cx).root.clone()).collect();
        let repos = self.repos.clone();
        tree.update(cx, |t, cx| {
            t.set_workspace(extra, repos, cx);
            t.set_lists(lists, cx);
        });
    }

    /// Whether anything needs the nested repositories' lists of files kept up to date.
    pub(super) fn docs_shown(&self) -> bool {
        self.docs.tree.is_some()
    }

    pub(super) fn focus_docs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.docs_tree(window, cx);
        window.focus(&tree.read(cx).focus_target(cx), cx);
    }

    pub(super) fn set_doc_rules(&mut self, rules: &str, cx: &mut Context<Self>) {
        self.docs.rules = (rules != crate::docs::DEFAULT).then(|| rules.to_string());
        self.save_session(cx);
    }

    /// A document, always as its page when it has one: a Markdown file whatever Settings say. `looking`:
    /// one click, in the tab the next one takes, the keyboard staying where it is.
    pub(super) fn open_doc(&mut self, path: PathBuf, looking: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_focus = looking;
        if !preview::has_preview(&path) {
            self.open_file(path, None, looking, window, cx);
        } else if !self.md_page_for(&path, window, cx) {
            self.open_preview(path, None, false, looking, window, cx);
        }
        self.keep_focus = false;
    }

    pub(super) fn show_in_explorer(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.show_files(&ShowFiles, window, cx);
        self.tree.update(cx, |t, cx| t.reveal(path, cx));
    }

    /// Notes | Docs over the list shown.
    pub(super) fn with_note_tabs(&self, panel: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let tabs = vec![("side-tab-notes", "Notes", Side::Notes), ("side-tab-docs", "Docs", Side::Docs)];
        self.with_side_tabs(tabs, panel, cx)
    }

    // ------------------------------------------------------------------ the path over a file

    /// What a folder has: in the Docs tab, documents and the folders with some.
    fn crumb_items(&mut self, dir: &Path, cx: &mut Context<Self>) -> Vec<(PathBuf, bool)> {
        match &self.docs.tree {
            Some((t, _)) if self.side == Side::Docs => t.clone().update(cx, |t, cx| t.docs_in(dir, cx)),
            _ => FileTree::listing(dir),
        }
    }

    fn open_crumb(&mut self, pane: usize, part: usize, dir: PathBuf, cx: &mut Context<Self>) {
        let again = self.docs.closed.take().is_some_and(|(p, n, at)| (p, n) == (pane, part) && at.elapsed().as_millis() < 500);
        let open = self.docs.crumb.take().is_some_and(|c| (c.pane, c.part) == (pane, part));
        if !again && !open {
            let items = self.crumb_items(&dir, cx);
            self.docs.crumb = Some(Crumb { pane, part, top: dir.clone(), dir, items, scroll: UniformListScrollHandle::new() });
        }
        cx.notify();
    }

    /// Lists another folder in the same place.
    fn crumb_into(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let items = self.crumb_items(&dir, cx);
        if let Some(c) = &mut self.docs.crumb {
            (c.dir, c.items, c.scroll) = (dir, items, UniformListScrollHandle::new());
        }
        cx.notify();
    }

    pub(super) fn close_crumb(&mut self) -> bool {
        self.docs.crumb.take().is_some()
    }

    fn crumb_list(&self, c: &Crumb, here: &Path, cx: &mut Context<Self>) -> AnyElement {
        let up = (c.dir != c.top).then(|| {
            let to = c.dir.parent().map(Path::to_path_buf).unwrap_or_else(|| c.top.clone());
            let name = c.dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            ui::menu_item("crumb-up", true)
                .debug_selector(|| "crumb-up".into())
                .child(ui::small_icon("chevron-left", theme::fg_dim()))
                .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                .on_click(cx.listener(move |ws, _, _, cx| ws.crumb_into(to.clone(), cx)))
        });
        let here = here.to_path_buf();
        let rows = uniform_list("crumb-items", c.items.len(), cx.processor(move |ws: &mut Self, range: std::ops::Range<usize>, _, cx| {
            let Some(c) = &ws.docs.crumb else { return Vec::new() };
            range
                .filter_map(|i| {
                    let (path, is_dir) = c.items.get(i)?.clone();
                    let name = path.file_name()?.to_string_lossy().to_string();
                    let on = here.starts_with(&path);
                    let sel = format!("crumb-item-{name}");
                    Some(
                        div().h(px(ROW_H)).child(
                            ui::menu_item(("crumb-item", i), true)
                                .debug_selector(move || sel)
                                .when(on, |d| d.bg(theme::selected()))
                                .child(if is_dir { ui::folder_icon(&name, false) } else { ui::file_icon(&name) })
                                .child(div().flex_1().min_w_0().truncate().child(name))
                                .when(is_dir, |d| d.child(ui::small_icon("chevron-right", theme::fg_muted())))
                                .on_click(cx.listener(move |ws, _, w, cx| {
                                    if is_dir {
                                        return ws.crumb_into(path.clone(), cx);
                                    }
                                    let pane = ws.docs.crumb.take().map(|c| c.pane);
                                    if let Some(p) = pane {
                                        ws.set_focused_pane(p);
                                    }
                                    match ws.side == Side::Docs {
                                        true => ws.open_doc(path.clone(), true, w, cx),
                                        false => ws.open_file(path.clone(), None, true, w, cx),
                                    }
                                    cx.notify();
                                })),
                        ),
                    )
                })
                .collect::<Vec<_>>()
        }))
        .track_scroll(&c.scroll)
        .h(px(ROW_H * c.items.len().min(ROWS) as f32));
        let list = ui::menu()
            .debug_selector(|| "crumb-list".into())
            .occlude()
            .w(px(270.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|ws, _, _, cx| {
                if let Some(c) = ws.docs.crumb.take() {
                    ws.docs.closed = Some((c.pane, c.part, Instant::now()));
                    cx.notify();
                }
            }))
            .children(up)
            .child(rows)
            .when(c.items.is_empty(), |d| d.child(div().px(px(12.)).py(px(4.)).text_color(theme::fg_muted()).child("Nothing here")));
        div().absolute().top_full().left_0().child(deferred(anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(px(8.)).child(list)).with_priority(3)).into_any_element()
    }

    /// Where a file is: its folders, each opening the list of what it has. `fits`: about how many
    /// letters there's room for (the first folders give way).
    pub(super) fn path_crumbs(&self, pane: usize, path: &Path, fits: f32, cx: &mut Context<Self>) -> AnyElement {
        let home = std::env::var("HOME").unwrap_or_default();
        let shown = self.rel(path, cx).replacen(&home, "~", 1);
        let segs: Vec<String> = shown.split('/').filter(|s| !s.is_empty()).map(String::from).collect();
        let cost = |from: usize| segs[from..].iter().map(|s| s.chars().count() + 3).sum::<usize>() as f32;
        let mut from = 0;
        while from + 1 < segs.len() && cost(from) > fits {
            from += 1;
        }
        let last = segs.len().saturating_sub(1);
        let sep = || div().flex_none().text_color(theme::fg_muted()).child("›");
        let top = path.ancestors().nth(segs.len()).filter(|t| self.roots(cx).iter().any(|r| r == t)).map(Path::to_path_buf);
        // A folder of it: `part` counts from 1, the project being 0.
        let folder = |part: usize, dir: PathBuf, what: AnyElement, cx: &mut Context<Self>| {
            let open = self.docs.crumb.as_ref().filter(|c| (c.pane, c.part) == (pane, part));
            let key = SharedString::from(format!("crumb-part-{pane}-{part}"));
            let list = open.map(|c| self.crumb_list(c, path, cx));
            div()
                .id(key.clone())
                .debug_selector(move || key.to_string())
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(px(20.))
                .px(px(3.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()).text_color(theme::fg_bright()))
                .when(open.is_some(), |d| d.bg(theme::hover()).text_color(theme::fg_bright()))
                .child(what)
                .children(list)
                .on_click(cx.listener(move |ws, _, _, cx| ws.open_crumb(pane, part, dir.clone(), cx)))
        };
        let mut parts: Vec<AnyElement> = Vec::new();
        if let Some(top) = top {
            parts.push(folder(0, top, ui::small_icon("folder", theme::fg_muted()).size(px(12.)).into_any_element(), cx).into_any_element());
        }
        if from > 0 {
            parts.extend([div().child("…").into_any_element(), sep().into_any_element()]);
        }
        for (i, s) in segs.iter().enumerate().skip(from) {
            if i == last {
                parts.push(div().min_w_0().px(px(3.)).truncate().text_color(theme::fg_bright()).child(s.clone()).into_any_element());
            } else if let Some(dir) = path.ancestors().nth(last - i) {
                parts.push(folder(i + 1, dir.to_path_buf(), s.clone().into_any_element(), cx).into_any_element());
                parts.push(sep().into_any_element());
            }
        }
        div().flex().items_center().gap(px(1.)).ml(px(-3.)).min_w_0().overflow_hidden().whitespace_nowrap().children(parts).into_any_element()
    }

    /// The bar over a file shown as its page: its path, the way to it in the explorer, and for
    /// Markdown the switch back to its text.
    pub(super) fn page_crumb(&self, pane: usize, path: &Path, markdown: bool, cx: &mut Context<Self>) -> AnyElement {
        let pane_w = self.pane_bounds.borrow().get(&pane).map(|b| b.size.width / gpui::px(1.) / ui::scale()).unwrap_or(f32::MAX);
        let fits = ((pane_w - 80. - if markdown { 150. } else { 0. }) / 6.8).max(8.);
        let to = path.to_path_buf();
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
            .child(self.path_crumbs(pane, path, fits, cx))
            .child(div().flex_1())
            .child(
                ui::icon_button(SharedString::from(format!("crumb-go-{pane}")), "files")
                    .debug_selector(move || format!("crumb-go-{pane}"))
                    .tooltip(ui::tooltip("Go to this file in the explorer"))
                    .on_click(cx.listener(move |ws, _, w, cx| ws.show_in_explorer(&to, w, cx))),
            )
            .children(markdown.then(|| self.md_switch(pane, path, crate::settings::MdMode::Preview, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use super::super::{Side, TabKind, Workspace, ws_views};
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use std::time::Duration;

    fn draw(cx: &mut VisualTestContext) {
        for _ in 0..3 {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
            cx.update(|w, _| w.refresh());
        }
        cx.run_until_parked();
    }

    fn click(cx: &mut VisualTestContext, sel: &str) {
        draw(cx);
        let b = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} on screen"));
        cx.simulate_click(b.center(), gpui::Modifiers::none());
        draw(cx);
    }

    fn shown(cx: &mut VisualTestContext, sel: &str) -> bool {
        cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).is_some()
    }

    /// A bookshop's project: documents in folders, code, and a repository inside it.
    fn shop<'a>(cx: &'a mut TestAppContext) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let (ws, cx) = setup_with(cx, |p| {
            for (file, text) in [("README.md", "# Shop\n"), ("notes.txt", "a\n"), ("src/main.rs", "fn main() {}\n"), ("docs/start.md", "one\n\ntwo\n"), ("docs/api/orders.md", "# Orders\n"), ("till/guide.md", "# Till\n"), ("till/till.rs", "\n")] {
                std::fs::create_dir_all(p.join(file).parent().unwrap()).unwrap();
                std::fs::write(p.join(file), text).unwrap();
            }
            for dir in [p.to_path_buf(), p.join("till")] {
                crate::tools::quick("git").args(["init", "-q"]).current_dir(dir).output().unwrap();
            }
        });
        for _ in 0..200 {
            draw(cx);
            if ws.read_with(cx, |ws, cx| ws.repos.len() == 2 && ws.repos.iter().all(|r| !r.read(cx).files.is_empty())) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ws.update_in(cx, |ws, w, cx| ws.go_to_view(ws_views::View::Notes, w, cx));
        click(cx, "side-tab-docs");
        (ws, cx)
    }

    fn rows(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
        draw(cx);
        ws.read_with(cx, |ws, cx| ws.docs.tree.as_ref().unwrap().0.read(cx).row_names().into_iter().skip(1).map(|(d, n)| format!("{}{n}", " ".repeat(d - 1))).collect())
    }

    /// The tabs, each as what it shows.
    fn tabs(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
        let name = |p: &std::path::Path| p.file_name().unwrap().to_string_lossy().into_owned();
        ws.read_with(cx, |ws, cx| ws.tabs.iter().map(|t| match &t.kind {
            TabKind::Editor(e) => format!("code {}", name(e.read(cx).path.as_ref().unwrap())),
            TabKind::Preview(v) => format!("page {}", name(&v.read(cx).path)),
            _ => "other".into(),
        }).collect())
    }

    #[gpui::test]
    fn the_docs_tab_lists_the_projects_documents_and_opens_them_as_pages(cx: &mut TestAppContext) {
        let (ws, cx) = shop(cx);
        assert_eq!(rows(&ws, cx), ["docs", "till", "README.md"], "only Markdown, in its folders, the inner repository's too");
        click(cx, "tree-row-docs");
        assert_eq!(rows(&ws, cx), ["docs", " api", " start.md", "till", "README.md"]);
        // As its page, though Settings open Markdown as code; one tab for the ones looked at.
        assert_eq!(ws.read_with(cx, |ws, _| ws.settings.md_open), crate::settings::MdMode::Code);
        click(cx, "tree-row-README.md");
        click(cx, "tree-row-start.md");
        assert_eq!(tabs(&ws, cx), ["page start.md"]);
        // Changed by another program: the page is the new one.
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let blocks = |cx: &mut VisualTestContext| {
            draw(cx);
            ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
                TabKind::Preview(v) => v.read(cx).block_count(),
                _ => 0,
            })
        };
        assert_eq!(blocks(cx), 2);
        std::fs::write(root.join("docs/start.md"), "one\n\ntwo\n\nthree\n").unwrap();
        ws.update_in(cx, |ws, _, cx| ws.on_fs_change([root.join("docs/start.md")].into_iter().collect(), cx));
        assert_eq!(blocks(cx), 3);
        // Its text open already: the page takes that tab, never a second one.
        ws.update_in(cx, |ws, w, cx| ws.open_file(root.join("README.md"), None, false, w, cx));
        click(cx, "tree-row-README.md");
        assert_eq!(tabs(&ws, cx), ["page start.md", "page README.md"]);
        // And the way to it among all the files.
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        click(cx, &format!("crumb-go-{pane}"));
        assert!(ws.read_with(cx, |ws, _| ws.side == Side::Files) && shown(cx, "tree-row-notes.txt"));
        // Back in Notes, Docs is what it had.
        ws.update_in(cx, |ws, w, cx| ws.go_to_view(ws_views::View::Notes, w, cx));
        draw(cx);
        assert!(ws.read_with(cx, |ws, _| ws.side == Side::Docs));
    }

    #[gpui::test]
    fn a_project_says_what_its_documents_are(cx: &mut TestAppContext) {
        let (ws, cx) = shop(cx);
        assert!(!shown(cx, "docs-rules"));
        click(cx, "docs-filter");
        click(cx, "docs-kind-Text");
        assert_eq!(rows(&ws, cx), ["docs", "till", "notes.txt", "README.md"]);
        crate::keybindings::press(cx, "cmd-a");
        cx.simulate_input("md !till/ /main/");
        assert_eq!(rows(&ws, cx), ["docs", "src", "README.md"]);
        crate::keybindings::press(cx, "enter");
        draw(cx);
        assert!(!shown(cx, "docs-rules"));
        // A file with no page opens as its text.
        click(cx, "tree-row-src");
        click(cx, "tree-row-main.rs");
        assert_eq!(tabs(&ws, cx), ["code main.rs"]);
        // Kept with the project.
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        assert_eq!(crate::session::load(&root).unwrap().docs.as_deref(), Some("md !till/ /main/"));
        let (ws2, cx) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        ws2.update_in(cx, |ws, w, cx| ws.restore_session(w, cx));
        assert_eq!(ws2.read_with(cx, |ws, _| ws.docs.rules.clone()).as_deref(), Some("md !till/ /main/"));
    }

    #[gpui::test]
    fn the_folders_over_a_file_open_as_lists(cx: &mut TestAppContext) {
        let (ws, cx) = shop(cx);
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        ws.update_in(cx, |ws, w, cx| ws.open_doc(root.join("docs/api/orders.md"), false, w, cx));
        draw(cx);
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        // docs › api › orders.md, the project before them.
        let docs = format!("crumb-part-{pane}-1");
        click(cx, &docs);
        let (at, list) = (cx.debug_bounds(Box::leak(docs.clone().into_boxed_str())).unwrap(), cx.debug_bounds("crumb-list").unwrap());
        assert!((list.left() - at.left()).abs() < gpui::px(2.) && list.top() >= at.bottom(), "right under it: {list:?} {at:?}");
        assert!(shown(cx, "crumb-item-api") && shown(cx, "crumb-item-start.md"));
        // Into a folder, out again, and a file from there.
        click(cx, "crumb-item-api");
        assert!(shown(cx, "crumb-item-orders.md") && !shown(cx, "crumb-item-start.md"));
        click(cx, "crumb-up");
        click(cx, "crumb-item-start.md");
        assert!(!shown(cx, "crumb-list") && tabs(&ws, cx).contains(&"page start.md".to_string()));
        // A press elsewhere, on it again, and Esc close it.
        for close in 0..3 {
            click(cx, &docs);
            assert!(shown(cx, "crumb-list"), "{close}");
            match close {
                0 => click(cx, &docs),
                1 => click(cx, "side-tab-docs"),
                _ => crate::keybindings::press(cx, "escape"),
            }
            draw(cx);
            assert!(!shown(cx, "crumb-list"), "{close}");
            std::thread::sleep(Duration::from_millis(510));
        }
        // Over code, and among all the files, everything is listed.
        ws.update_in(cx, |ws, w, cx| {
            ws.show_files(&super::super::ShowFiles, w, cx);
            ws.open_file(root.join("src/main.rs"), None, false, w, cx);
        });
        click(cx, &format!("crumb-part-{pane}-0"));
        assert!(shown(cx, "crumb-item-src") && shown(cx, "crumb-item-notes.txt"));
        click(cx, "crumb-item-notes.txt");
        assert!(tabs(&ws, cx).contains(&"code notes.txt".to_string()));
    }
}
