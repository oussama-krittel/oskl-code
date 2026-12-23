//! The Notes sidebar: today's page, what's bookmarked, the days, and notes in folders; for the
//! project or for everywhere, with a search over all their text.

use super::{Entry, NoteEvent};
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::request::Request;
use crate::ui::{self, PopMenu, pop_danger, pop_item, px};
use crate::{list_keys, theme};
use gpui::prelude::*;
use gpui::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A note or folder held by the mouse.
#[derive(Clone)]
struct Held(PathBuf);

/// One line of the list.
#[derive(Clone)]
enum Row {
    Title(&'static str),
    Item { e: Entry, depth: usize, day: bool },
}

pub struct NotesPanel {
    focus: FocusHandle,
    /// Each project folder's name and place; the notes for everywhere are always there too.
    projects: Vec<(String, PathBuf)>,
    /// The set shown: an index in `projects`, or past them all: everywhere.
    shown: usize,
    entries: Vec<Entry>,
    search: Entity<Editor>,
    folded: HashSet<PathBuf>,
    all_days: bool,
    /// The note in front.
    current: Option<PathBuf>,
    selected: Option<PathBuf>,
    renaming: Option<(PathBuf, Entity<Editor>, Subscription)>,
    menu: Option<PopMenu<Self>>,
    scroll: ScrollHandle,
    _load: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Request> for NotesPanel {}

impl NotesPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.placeholder = "Search notes".into();
            e.ui_size = Some(12.);
            e
        });
        let subs = vec![cx.subscribe(&search, |p, _, ev: &EditorEvent, cx| match ev {
            EditorEvent::Changed => p.reload(cx),
            EditorEvent::Cancel => {
                p.search.update(cx, |e, cx| e.set_text("", cx));
                p.reload(cx);
            }
            EditorEvent::Submit => {
                if let Some(e) = p.entries.first().filter(|e| !e.folder).map(|e| e.path.clone()) {
                    p.open(&e, cx);
                }
            }
            _ => {}
        })];
        Self {
            focus: cx.focus_handle(),
            projects: Vec::new(),
            shown: 0,
            entries: Vec::new(),
            search,
            folded: HashSet::new(),
            all_days: false,
            current: None,
            selected: None,
            renaming: None,
            menu: None,
            scroll: ScrollHandle::new(),
            _load: None,
            _subs: subs,
        }
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn set_projects(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let projects: Vec<(String, PathBuf)> = roots.iter().map(|r| (r.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), super::of_project(r))).collect();
        if projects != self.projects || self.entries.is_empty() && self._load.is_none() {
            let home = self.home();
            self.projects = projects;
            self.shown = self.projects.iter().position(|(_, p)| *p == home).unwrap_or(0);
            self.reload(cx);
        }
    }

    pub fn set_current(&mut self, note: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.current != note {
            // Its set of notes is the one listed.
            if let Some(n) = &note {
                let home = super::home_of(n);
                let ix = self.projects.iter().position(|(_, p)| *p == home).or_else(|| (home == super::everywhere()).then_some(self.projects.len()));
                if let Some(ix) = ix.filter(|ix| *ix != self.shown) {
                    self.shown = ix;
                    self.reload(cx);
                }
                self.selected = note.clone();
            }
            self.current = note;
            cx.notify();
        }
    }

    /// The folder of the notes shown.
    pub fn home(&self) -> PathBuf {
        self.projects.get(self.shown).map_or_else(super::everywhere, |p| p.1.clone())
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let (home, words) = (self.home(), self.search.read(cx).text());
        self._load = Some(cx.spawn(async move |p, cx| {
            let entries = cx.background_spawn(async move { super::list(&home, &words) }).await;
            p.update(cx, |p, cx| {
                p.entries = entries;
                cx.notify();
            })
            .ok();
        }));
    }

    fn say(&self, ev: NoteEvent, cx: &mut Context<Self>) {
        cx.emit(Request::Note(ev));
    }

    fn open(&mut self, p: &Path, cx: &mut Context<Self>) {
        self.selected = Some(p.to_path_buf());
        self.say(NoteEvent::Open(p.to_path_buf()), cx);
    }

    pub fn open_today(&mut self, cx: &mut Context<Self>) {
        let p = super::day(&self.home(), super::today());
        self.open(&p, cx);
    }

    /// A new empty note in `dir`, opened with its title ready to type.
    pub fn new_note(&mut self, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        let p = super::free(&dir.unwrap_or_else(|| self.home()), "Untitled", ".md");
        match super::write(&p, "\n") {
            Ok(()) => {
                self.open(&p, cx);
                self.reload(cx);
            }
            Err(e) => self.say(NoteEvent::Say(format!("Couldn't make the note: {e}"), true), cx),
        }
    }

    fn new_folder(&mut self, dir: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let p = super::free(&dir.unwrap_or_else(|| self.home()), "New folder", "");
        if let Err(e) = std::fs::create_dir_all(&p) {
            return self.say(NoteEvent::Say(format!("Couldn't make the folder: {e}"), true), cx);
        }
        self.entries = super::list(&self.home(), "");
        self.rename(p, window, cx);
    }

    fn rename(&mut self, p: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let ed = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.ui_size = Some(12.);
            e.set_text(&if p.is_dir() { p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() } else { super::name(&p) }, cx);
            let n = e.text().chars().count();
            e.select_range(0..n, cx);
            e
        });
        window.focus(&ed.read(cx).focus_handle(cx), cx);
        let sub = cx.subscribe_in(&ed, window, |p, _, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Submit => p.end_rename(true, window, cx),
            EditorEvent::Cancel => p.end_rename(false, window, cx),
            _ => {}
        });
        cx.on_blur(&ed.focus_handle(cx), window, |p, window, cx| p.end_rename(true, window, cx)).detach();
        self.renaming = Some((p, ed, sub));
        cx.notify();
    }

    fn end_rename(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, ed, _)) = self.renaming.take() else { return };
        let name = super::clean_name(&ed.read(cx).text());
        if ed.read(cx).focus_handle(cx).contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        if keep && !name.is_empty() {
            let to = from.with_file_name(if from.is_dir() { name } else { format!("{name}.md") });
            self.move_to(&from, to, cx);
        }
        cx.notify();
    }

    fn move_to(&mut self, from: &Path, to: PathBuf, cx: &mut Context<Self>) {
        if from == to || to.starts_with(from) {
            return;
        }
        // What's typed in it a moment ago is on disk before it moves.
        self.say(NoteEvent::Moved { from: from.to_path_buf(), to }, cx);
    }

    fn drop_in(&mut self, held: &Held, dir: PathBuf, cx: &mut Context<Self>) {
        if let Some(n) = held.0.file_name() {
            self.move_to(&held.0, dir.join(n), cx);
        }
    }

    fn bookmark(&mut self, p: &Path, on: bool, cx: &mut Context<Self>) {
        if let Ok(t) = std::fs::read_to_string(p) {
            let mut d = super::doc::Doc::from_md(&t);
            d.bookmarked = on;
            super::write(p, &d.to_md()).ok();
            self.say(NoteEvent::Changed, cx);
        }
    }

    fn delete(&mut self, p: &Path, cx: &mut Context<Self>) {
        match trash::delete(p).map_err(|e| e.to_string()) {
            Ok(()) => {
                self.say(NoteEvent::Gone(p.to_path_buf()), cx);
                self.reload(cx);
            }
            Err(e) => self.say(NoteEvent::Say(e, true), cx),
        }
    }

    fn open_menu(&mut self, e: Option<Entry>, at: Point<Pixels>, cx: &mut Context<Self>) {
        let dir = e.as_ref().map(|e| if e.folder { e.path.clone() } else { e.path.parent().unwrap_or(&e.path).to_path_buf() });
        let (d1, d2) = (dir.clone(), dir);
        let mut items = vec![
            pop_item("New note", "", move |p: &mut Self, _, cx| p.new_note(d1.clone(), cx)),
            pop_item("New folder", "", move |p: &mut Self, w, cx| p.new_folder(d2.clone(), w, cx)),
        ];
        if let Some(e) = e {
            let [a, b, c, d] = [(); 4].map(|_| e.path.clone());
            items.push(None);
            if !e.folder {
                let on = !e.bookmarked;
                items.push(pop_item(if on { "Bookmark" } else { "Remove the bookmark" }, "", move |p: &mut Self, _, cx| p.bookmark(&a, on, cx)));
            }
            if super::day_of(&e.path).is_none() {
                items.push(pop_item("Rename", "F2", move |p: &mut Self, w, cx| p.rename(b.clone(), w, cx)));
            }
            items.push(pop_item("Reveal in Finder", "", move |_: &mut Self, _, cx| cx.reveal_path(&c)));
            items.push(None);
            items.push(pop_danger("Move to Trash", move |p: &mut Self, _, cx| p.delete(&d, cx)));
        }
        self.menu = Some(PopMenu::new(at, items));
        cx.notify();
    }

    fn rows(&self, searching: bool) -> Vec<Row> {
        let item = |e: &Entry, depth, day| Row::Item { e: e.clone(), depth, day };
        if searching {
            return self.entries.iter().map(|e| item(e, 0, super::day_of(&e.path).is_some())).collect();
        }
        let mut out = Vec::new();
        let marked: Vec<&Entry> = self.entries.iter().filter(|e| e.bookmarked).collect();
        if !marked.is_empty() {
            out.push(Row::Title("Bookmarks"));
            out.extend(marked.into_iter().map(|e| item(e, 0, super::day_of(&e.path).is_some())));
        }
        let mut days: Vec<&Entry> = self.entries.iter().filter(|e| super::day_of(&e.path).is_some()).collect();
        days.sort_by(|a, b| b.path.cmp(&a.path));
        if !days.is_empty() {
            out.push(Row::Title("Days"));
            let n = if self.all_days { days.len() } else { 5 };
            out.extend(days.into_iter().take(n).map(|e| item(e, 0, true)));
        }
        let days = self.home().join(super::DAYS);
        let rest: Vec<&Entry> = self.entries.iter().filter(|e| !e.path.starts_with(&days)).collect();
        if !rest.is_empty() {
            out.push(Row::Title("Notes"));
            out.extend(rest.into_iter().filter(|e| !self.folded.iter().any(|f| e.path != *f && e.path.starts_with(f))).map(|e| item(e, e.depth, false)));
        }
        out
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let searching = !self.search.read(cx).text().trim().is_empty();
        let paths: Vec<PathBuf> = self.rows(searching).into_iter().filter_map(|r| if let Row::Item { e, .. } = r { Some(e.path) } else { None }).collect();
        let at = self.selected.as_ref().and_then(|s| paths.iter().position(|p| p == s));
        let to = at.map_or(0, |a| (a as isize + by).clamp(0, paths.len() as isize - 1) as usize);
        self.selected = paths.get(to).cloned();
        cx.notify();
    }

    fn act(&mut self, open: bool, cx: &mut Context<Self>) {
        let Some(p) = self.selected.clone() else { return };
        if p.is_dir() {
            if !self.folded.remove(&p) && open {
                self.folded.insert(p);
            }
            cx.notify();
        } else {
            self.open(&p, cx);
        }
    }

    fn render_item(&self, ix: usize, e: Entry, depth: usize, day: bool, cx: &mut Context<Self>) -> AnyElement {
        let (current, selected) = (self.current.as_ref() == Some(&e.path), self.selected.as_ref() == Some(&e.path));
        let label = match super::day_of(&e.path) {
            Some(d) if day => super::day_label(d, true),
            _ => if e.folder { e.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() } else { super::name(&e.path) },
        };
        let icon = if e.folder { "folder" } else if day { "calendar" } else { "note" };
        let sel = label.clone();
        let (p1, e2, held) = (e.path.clone(), e.clone(), Held(e.path.clone()));
        let chip = label.clone();
        let input = self.renaming.as_ref().filter(|(p, ..)| *p == e.path).map(|r| r.1.clone());
        let open = !self.folded.contains(&e.path);
        let row = div()
            .id(("note-row", ix))
            .debug_selector(move || format!("note-row-{sel}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .min_h(px(24.))
            .mx(px(6.))
            .pl(px(6. + depth as f32 * 14.))
            .pr(px(6.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(current || selected, |d| d.bg(if current { theme::selected_focused() } else { theme::hover() }))
            .when(!current, |d| d.hover(|s| s.bg(theme::hover())))
            .child(ui::small_icon(if e.folder && open { "folder-open" } else { icon }, if current { theme::accent_text() } else { theme::fg_muted() }))
            .child(match input {
                Some(ed) => div().flex_1().min_w_0().h(px(20.)).px(px(4.)).rounded(px(3.)).border_1().border_color(theme::focus_border()).bg(theme::bg_input()).child(ed).into_any_element(),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(if current { theme::fg_bright() } else { theme::fg() }).child(label))
                    .when(!e.line.is_empty(), |d| d.pb(px(3.)).child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(11.)).text_color(theme::fg_muted()).child(e.line.clone())))
                    .into_any_element(),
            })
            .when(e.todos > 0, |d| {
                let done = e.done == e.todos;
                d.child(div().flex_none().text_size(px(10.5)).text_color(if done { theme::success() } else { theme::fg_muted() }).child(format!("{}/{}", e.done, e.todos)))
            })
            .when(e.bookmarked, |d| d.child(ui::small_icon("bookmark", theme::accent_text()).size(px(11.))))
            .on_click(cx.listener(move |p, _, w, cx| {
                w.focus(&p.focus, cx);
                p.selected = Some(p1.clone());
                p.act(true, cx);
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                p.selected = Some(e2.path.clone());
                p.open_menu(Some(e2.clone()), ev.position, cx);
                cx.stop_propagation();
            }));
        if day {
            return row.into_any_element();
        }
        let dir = e.folder.then(|| e.path.clone());
        row.on_drag(held, move |_, _, _, cx| cx.new(|_| ui::DragChip(chip.clone())))
            .when_some(dir, |d, dir| {
                d.drag_over::<Held>(|s, _, _, _| s.bg(theme::selected_focused())).on_drop(cx.listener(move |p, h: &Held, _, cx| {
                    p.drop_in(h, dir.clone(), cx);
                    cx.stop_propagation();
                }))
            })
            .into_any_element()
    }
}

impl Render for NotesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = !self.search.read(cx).text().trim().is_empty();
        let rows = self.rows(searching);
        let days = self.entries.iter().filter(|e| super::day_of(&e.path).is_some()).count();
        let mut list: Vec<AnyElement> = Vec::new();
        for (ix, r) in rows.into_iter().enumerate() {
            list.push(match r {
                Row::Title(t) => div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .pt(px(6.))
                    .px(px(14.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::fg_muted())
                    .child(div().flex_1().child(t))
                    .when(t == "Days" && days > 5, |d| {
                        d.child(ui::link("notes-all-days", if self.all_days { "Fewer" } else { "All" }).font_weight(FontWeight::NORMAL).on_click(cx.listener(|p, _, _, cx| {
                            p.all_days = !p.all_days;
                            cx.notify();
                        })))
                    })
                    .into_any_element(),
                Row::Item { e, depth, day } => self.render_item(ix, e, depth, day, cx),
            });
        }
        let nothing = list.is_empty();
        let tabs: Vec<(usize, String)> = self.projects.iter().map(|p| p.0.clone()).chain(["Everywhere".to_string()]).enumerate().collect();
        let menu = self.menu.as_ref().map(|m| ui::pop_menu(m, |p| &mut p.menu, window, cx));
        let typing = self.renaming.is_some() || self.search.read(cx).focus_handle(cx).contains_focused(window, cx);
        div()
            .key_context(if typing { "NotesPanel ListPanel typing" } else { "NotesPanel ListPanel" })
            .track_focus(&self.focus)
            .on_action(cx.listener(|p, _: &list_keys::Down, _, cx| p.step(1, cx)))
            .on_action(cx.listener(|p, _: &list_keys::Up, _, cx| p.step(-1, cx)))
            .on_action(cx.listener(|p, _: &list_keys::Open, _, cx| p.act(true, cx)))
            .on_action(cx.listener(|p, _: &list_keys::Rename, w, cx| {
                if let Some(s) = p.selected.clone().filter(|s| super::day_of(s).is_none()) {
                    p.rename(s, w, cx);
                }
            }))
            .on_action(cx.listener(|p, _: &list_keys::Delete, _, cx| {
                if let Some(s) = p.selected.clone() {
                    p.delete(&s, cx);
                }
            }))
            .on_action(cx.listener(|p, _: &list_keys::Refresh, _, cx| p.reload(cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(12.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .h(px(35.))
                    .pl(px(14.))
                    .pr(px(8.))
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child("Notes"))
                    .child(ui::icon_button("notes-new-folder", "new-folder").debug_selector(|| "notes-new-folder".into()).tooltip(ui::tooltip("New folder")).on_click(cx.listener(|p, _, w, cx| p.new_folder(None, w, cx))))
                    .child(ui::icon_button("notes-new", "plus").debug_selector(|| "notes-new".into()).tooltip(ui::tooltip("New note")).on_click(cx.listener(|p, _, _, cx| p.new_note(None, cx)))),
            )
            .child(div().flex().flex_none().flex_wrap().mx(px(12.)).mb(px(6.)).p(px(2.)).gap(px(2.)).rounded(px(6.)).bg(theme::hover()).children(tabs.into_iter().map(|(i, label)| {
                let on = i == self.shown.min(self.projects.len());
                div()
                    .id(("notes-of", i))
                    .debug_selector(move || format!("notes-of-{i}"))
                    .flex_1()
                    .min_w_0()
                    .h(px(20.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_size(px(11.))
                    .when(on, |d| d.bg(theme::bg_popup()).text_color(theme::fg_bright()).shadow_sm())
                    .when(!on, |d| d.text_color(theme::fg_dim()).hover(|s| s.text_color(theme::fg_bright())))
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.shown = i;
                        p.reload(cx);
                    }))
            })))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(6.))
                    .mx(px(12.))
                    .mb(px(4.))
                    .child(ui::field(self.search.clone(), self.search.read(cx).focus_handle(cx).contains_focused(window, cx)).flex_1())
                    .child(ui::button("notes-today", "Today", Some("calendar"), ui::Btn::Secondary).debug_selector(|| "notes-today".into()).px(px(8.)).tooltip(ui::tooltip("Today's page (:today)")).on_click(cx.listener(|p, _, _, cx| p.open_today(cx)))),
            )
            .child(match nothing {
                true if searching => ui::empty_state("search", "Nothing found", "No note has these words.").into_any_element(),
                true => ui::empty_state("note", "No notes yet", "Start with today's page, or + for a note of its own.").into_any_element(),
                false => div()
                    .id("notes-list")
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .flex_1()
                    .min_h_0()
                    .pb(px(24.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    // Dropped beside the folders: out of them.
                    .on_drop(cx.listener(|p, h: &Held, _, cx| {
                        let home = p.home();
                        p.drop_in(h, home, cx);
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|p, ev: &MouseDownEvent, _, cx| p.open_menu(None, ev.position, cx)))
                    .children(list)
                    .into_any_element(),
            })
            .children(menu)
    }
}
