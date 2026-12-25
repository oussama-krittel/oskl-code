//! The explorer as the Docs tab beside Notes: only the project's documents (what its rules keep, see
//! `docs`) in their folders, from the lists of files the project has already. A child of `file_tree`.

use super::{Entry, FileTree, sort};
use crate::docs::{KINDS, Rules};
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::repo::Repo;
use crate::request::Request;
use crate::theme;
use crate::ui::{self, px};
use gpui::prelude::*;
use gpui::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) struct Docs {
    rules: Rules,
    /// The project, its other folders and the repositories in them: their lists of files.
    lists: Vec<Entity<Repo>>,
    /// The lists as last read (None: to read).
    seen: Option<Vec<Arc<Vec<String>>>>,
    count: usize,
    /// The box under the title: kinds to click, and the rules to type.
    open: bool,
    input: Entity<Editor>,
    _sub: Subscription,
    _lists: Vec<Subscription>,
}

impl FileTree {
    /// The tree of a project's documents.
    pub fn docs(repo: Entity<Repo>, rules: &str, cx: &mut Context<Self>) -> Self {
        let mut tree = Self::new(repo, cx);
        let input = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.placeholder = "md docx docs/**/*.txt !vendor/ /regex/".into();
            e.ui_size = Some(12.);
            e.set_text(rules, cx);
            e
        });
        let sub = cx.subscribe(&input, |t, input, ev: &EditorEvent, cx| match ev {
            EditorEvent::Changed => {
                let text = input.read(cx).text();
                t.set_rules(&text, cx);
            }
            EditorEvent::Submit | EditorEvent::Cancel => {
                if let Some(d) = &mut t.docs {
                    d.open = false;
                }
                cx.notify();
            }
            _ => {}
        });
        tree.docs = Some(Docs { rules: Rules::new(rules), lists: Vec::new(), seen: None, count: 0, open: false, input, _sub: sub, _lists: Vec::new() });
        tree
    }

    /// Where the lists of files are (the project's, its added folders' and the repositories').
    pub fn set_lists(&mut self, lists: Vec<Entity<Repo>>, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.docs {
            d._lists = lists.iter().map(|r| cx.observe(r, |_, _, cx| cx.notify())).collect();
            (d.lists, d.seen) = (lists, None);
            cx.notify();
        }
    }

    fn set_rules(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(d) = self.docs.as_mut().filter(|d| d.rules.text() != text.trim()) else { return };
        d.rules = Rules::new(text);
        d.seen = None;
        cx.emit(Request::DocRules(d.rules.text().to_string()));
        cx.notify();
    }

    /// The Refresh button: the project's files are listed again.
    pub(super) fn docs_again(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.docs else { return };
        d.seen = None;
        for r in d.lists.clone() {
            r.update(cx, |r, cx| r.refresh_files(cx));
        }
        cx.notify();
    }

    /// The documents, when the lists or the rules changed since they were last read.
    pub(super) fn read_docs(&mut self, cx: &App) {
        let roots = self.roots();
        let Some(d) = &mut self.docs else { return };
        let now: Vec<Arc<Vec<String>>> = d.lists.iter().map(|r| r.read(cx).files.clone()).collect();
        if d.seen.as_ref().is_some_and(|s| s.len() == now.len() && s.iter().zip(&now).all(|(a, b)| Arc::ptr_eq(a, b))) {
            return;
        }
        let mut children: HashMap<PathBuf, Vec<Entry>> = HashMap::new();
        let mut known: HashSet<PathBuf> = HashSet::new();
        d.count = 0;
        for (list, repo) in now.iter().zip(&d.lists) {
            let at = &repo.read(cx).root;
            // Rules are about the path from the project's folder, or the added one.
            let Some(root) = roots.iter().filter(|r| at.starts_with(r)).max_by_key(|r| r.components().count()) else { continue };
            let above = at.strip_prefix(root).map(crate::system::slashed).unwrap_or_default();
            for file in list.iter() {
                let rel = if above.is_empty() { file.clone() } else { format!("{above}/{file}") };
                if rel.ends_with('/') || !d.rules.keeps(&rel) {
                    continue;
                }
                let path = root.join(&rel);
                if !known.insert(path.clone()) {
                    continue;
                }
                d.count += 1;
                let (mut child, mut is_dir) = (path.as_path(), false);
                while let Some(dir) = child.parent() {
                    let name = child.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    children.entry(dir.to_path_buf()).or_default().push(Entry { path: child.to_path_buf(), name, is_dir });
                    if dir == root || !known.insert(dir.to_path_buf()) {
                        break;
                    }
                    (child, is_dir) = (dir, true);
                }
            }
        }
        children.values_mut().for_each(|c| sort(c));
        d.seen = Some(now);
        self.children = children;
        self.rebuild();
    }

    /// A folder's documents and the folders that have some, for the breadcrumb.
    pub fn docs_in(&mut self, dir: &Path, cx: &App) -> Vec<(PathBuf, bool)> {
        self.read_docs(cx);
        self.children.get(dir).map(|c| c.iter().map(|e| (e.path.clone(), e.is_dir)).collect()).unwrap_or_default()
    }

    /// The rules have the keyboard: the tree's own keys wait.
    pub(super) fn typing_rules(&self, window: &Window, cx: &App) -> bool {
        self.docs.as_ref().is_some_and(|d| d.open && d.input.read(cx).focus_handle(cx).contains_focused(window, cx))
    }

    pub(super) fn docs_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.docs.as_ref()?;
        // (Lit while the project lists more, or less, than Markdown.)
        let on = d.open || d.rules.text() != crate::docs::DEFAULT;
        Some(
            ui::icon_toggle("docs-filter", "filter", on)
                .debug_selector(|| "docs-filter".into())
                .tooltip(ui::tooltip("What's listed: kinds of files, folders, patterns"))
                .on_click(cx.listener(|t, _, w, cx| {
                    if let Some(d) = &mut t.docs {
                        d.open = !d.open;
                        if d.open {
                            w.focus(&d.input.read(cx).focus_target(cx), cx);
                        }
                    }
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(super) fn docs_filter(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.docs.as_ref().filter(|d| d.open)?;
        let chips = KINDS.iter().map(|(name, exts)| {
            let on = d.rules.has(exts);
            div()
                .id(*name)
                .debug_selector(move || format!("docs-kind-{name}"))
                .h(px(20.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .cursor_pointer()
                .text_size(px(11.))
                .when(on, |d| d.bg(theme::selected_focused()).border_color(theme::accent()).text_color(theme::fg_bright()))
                .when(!on, |d| d.border_color(theme::border()).text_color(theme::fg_dim()).hover(|s| s.text_color(theme::fg_bright())))
                .child(*name)
                .on_click(cx.listener(move |t, _, w, cx| {
                    let Some(d) = &t.docs else { return };
                    let (text, input) = (d.rules.toggled(exts), d.input.clone());
                    input.update(cx, |e, cx| e.set_text(&text, cx));
                    // (The keyboard stays with the rules.)
                    w.focus(&input.read(cx).focus_target(cx), cx);
                    t.set_rules(&text, cx);
                }))
        });
        let typing = d.input.read(cx).focus_handle(cx).contains_focused(window, cx);
        let said = match &d.rules.wrong {
            Some(w) => div().text_color(theme::git_deleted()).child(format!("Can't read {w}")),
            None => div().text_color(theme::fg_muted()).child(format!("{} {}. Also: docs/  guide*.txt  /regex/  !old/", d.count, if d.count == 1 { "file" } else { "files" })),
        };
        Some(
            div()
                .debug_selector(|| "docs-rules".into())
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(6.))
                .px(px(12.))
                .pb(px(8.))
                .mb(px(4.))
                .border_b_1()
                .border_color(theme::border())
                .child(div().flex().flex_wrap().gap(px(4.)).children(chips))
                .child(ui::field(d.input.clone(), typing))
                .child(said.text_size(px(10.5)))
                .into_any_element(),
        )
    }
}
