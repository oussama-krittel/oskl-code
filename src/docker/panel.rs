//! The Docker sidebar: containers under their Compose projects, images, volumes and networks,
//! each group folded or not. What is done often is on a row's hover, the rest on its right-click,
//! and details open in a tab.

use super::board::Section;
use super::parts::{self, SECTIONS, dot};
use super::store::{State, Store, Want};
use super::{Container, Image, Network, Open, Run, Volume};
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::list_keys;
use crate::request::Request;
use crate::theme;
use crate::ui::{self, PopMenu, pop_item, px};
use gpui::prelude::*;
use gpui::*;
use std::collections::HashSet;
use std::path::PathBuf;

pub struct DockerPanel {
    focus: FocusHandle,
    store: Entity<Store>,
    filter: Entity<Editor>,
    /// The folders of the window: Compose projects are looked for in them.
    roots: Vec<PathBuf>,
    /// The sections that are open, and the projects that are folded.
    open: HashSet<Section>,
    folded: HashSet<String>,
    selected: Option<Row>,
    menu: Option<PopMenu<Self>>,
    scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Request> for DockerPanel {}

/// A row, by what it's of: it stays the chosen one when the list is read again.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Section(Section),
    /// A Compose project; None: the containers of none.
    Project(Option<String>),
    /// One that only its file tells of.
    New(String),
    Container(String),
    Image(String),
    Volume(String),
    Network(String),
}

/// A row and what it shows.
enum Item {
    Section(Section, Option<usize>),
    Project(Option<String>, Vec<Container>),
    New(String),
    Container(Container, bool),
    Image(Image),
    Volume(Volume),
    Network(Network),
    /// Nothing in this section, or not read yet.
    Note(&'static str),
}

impl Item {
    fn row(&self) -> Option<Row> {
        Some(match self {
            Item::Section(s, _) => Row::Section(*s),
            Item::Project(p, _) => Row::Project(p.clone()),
            Item::New(p) => Row::New(p.clone()),
            Item::Container(c, _) => Row::Container(c.name.clone()),
            Item::Image(i) => Row::Image(i.id.clone()),
            Item::Volume(v) => Row::Volume(v.name.clone()),
            Item::Network(n) => Row::Network(n.id.clone()),
            Item::Note(_) => return None,
        })
    }
}

impl DockerPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let store = Store::global(cx);
        let filter = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.placeholder = "Filter".into();
            e.ui_size = Some(12.);
            e
        });
        let subs = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe(&filter, |p: &mut Self, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Changed => cx.notify(),
                EditorEvent::Cancel => p.filter.update(cx, |e, cx| e.set_text("", cx)),
                _ => {}
            }),
        ];
        Self { focus: cx.focus_handle(), store, filter, roots: Vec::new(), open: HashSet::from([Section::Containers]), folded: HashSet::new(), selected: None, menu: None, scroll: ScrollHandle::new(), _subs: subs }
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn set_roots(&mut self, roots: Vec<PathBuf>) {
        self.roots = roots;
    }

    /// The rows, top to bottom. With words in the filter every section that has some is open.
    fn items(&self, cx: &App) -> Vec<Item> {
        let s = self.store.read(cx);
        let words = parts::words(&self.filter, cx);
        let has = |hay: String| words.iter().all(|w| hay.to_lowercase().contains(w));
        let mut out = Vec::new();
        for (section, ..) in SECTIONS {
            let mut rows = Vec::new();
            let mut n = None;
            match section {
                Section::Containers => {
                    let all: Vec<Container> = s.containers.iter().filter(|c| parts::has(c, &words)).cloned().collect();
                    n = Some(all.len());
                    let new: Vec<Item> = s.not_started(&words).into_iter().filter(|p| p.folder.as_ref().is_some_and(|f| self.roots.iter().any(|r| f.starts_with(r)))).map(|p| Item::New(p.name)).collect();
                    let groups = super::groups(&all);
                    let only = groups.len() == 1 && groups[0].0.is_none() && new.is_empty();
                    for (name, all) in groups {
                        let open = !self.folded.contains(name.as_deref().unwrap_or_default());
                        if !only {
                            rows.push(Item::Project(name, all.clone()));
                        }
                        if open || only {
                            rows.extend(all.into_iter().map(|c| Item::Container(c, !only)));
                        }
                    }
                    rows.extend(new);
                }
                Section::Images => {
                    rows.extend(s.images.iter().flatten().filter(|i| has(i.tags.join(" "))).cloned().map(Item::Image));
                    n = s.images.is_some().then_some(rows.len());
                }
                Section::Volumes => {
                    rows.extend(s.volumes.iter().flatten().filter(|v| has(format!("{} {}", v.name, v.project.as_deref().unwrap_or_default()))).cloned().map(Item::Volume));
                    n = s.volumes.is_some().then_some(rows.len());
                }
                Section::Networks => {
                    rows.extend(s.networks.iter().flatten().filter(|n| has(n.name.clone())).cloned().map(Item::Network));
                    n = s.networks.is_some().then_some(rows.len());
                }
                Section::Clean => {}
            }
            if !words.is_empty() && rows.is_empty() {
                continue;
            }
            out.push(Item::Section(section, n));
            if self.open.contains(&section) || !words.is_empty() {
                if rows.is_empty() {
                    out.push(Item::Note(if n.is_none() { "Reading…" } else if section == Section::Containers { "None. Start one (docker run, docker compose up) and it shows here." } else { "None" }));
                }
                out.extend(rows);
            }
        }
        out
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows: Vec<Row> = self.items(cx).iter().filter_map(Item::row).collect();
        let at = self.selected.as_ref().and_then(|s| rows.iter().position(|r| r == s));
        self.selected = rows.get(at.map_or(0, |a| (a as isize + by).clamp(0, rows.len().max(1) as isize - 1) as usize)).cloned();
        cx.notify();
    }

    /// Opens or folds what the row is over. False: it isn't over anything.
    fn fold(&mut self, row: &Row, cx: &mut Context<Self>) -> bool {
        match row {
            Row::Section(s) => {
                if !self.open.remove(s) {
                    self.open.insert(*s);
                }
            }
            Row::Project(p) => {
                let key = p.clone().unwrap_or_default();
                if !self.folded.remove(&key) {
                    self.folded.insert(key);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn open(&mut self, row: Row, cx: &mut Context<Self>) {
        self.selected = Some(row.clone());
        cx.notify();
        let what = match row {
            Row::Section(_) | Row::Project(None) => {
                self.fold(&row, cx);
                return;
            }
            Row::Project(Some(p)) | Row::New(p) => Open::Project(p),
            Row::Container(c) => Open::Container(c),
            Row::Image(_) => Open::Board(Section::Images),
            Row::Volume(v) => Open::Volume(v),
            Row::Network(_) => Open::Board(Section::Networks),
        };
        cx.emit(Request::OpenDocker(what));
    }

    fn selected_item(&self, cx: &App) -> Option<Item> {
        self.items(cx).into_iter().find(|i| i.row() == self.selected && self.selected.is_some())
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        let ask = match self.selected_item(cx) {
            Some(Item::Container(c, _)) => parts::ask_delete(&self.store, vec![c]),
            Some(Item::Image(i)) => {
                let n = i.used_by(&s.containers).len();
                parts::ask_image(&self.store, i, n)
            }
            Some(Item::Volume(v)) => parts::ask_volume(&self.store, v.name.clone(), v.used_by(&s.containers).len()),
            Some(Item::Network(n)) if !n.built_in() => parts::ask_network(&self.store, n),
            _ => return,
        };
        cx.emit(Request::Ask(ask));
    }

    fn open_menu(&mut self, item: &Item, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        let items = match item {
            Item::Container(c, _) => parts::container_items(&self.store, c, cx),
            Item::Project(name, all) => {
                let mut items = parts::project_items(&self.store, name.as_deref().unwrap_or_default(), all);
                if name.is_none() {
                    items.drain(..2);
                }
                items
            }
            Item::Image(i) => parts::image_items(&self.store, i, i.used_by(&s.containers).len()),
            Item::Volume(v) => parts::volume_items(&self.store, v, v.used_by(&s.containers).len()),
            Item::Network(n) => parts::network_items(&self.store, n),
            _ => return,
        };
        self.selected = item.row();
        self.menu = Some(PopMenu::new(at, items));
        cx.notify();
    }

    fn engine_menu(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        let used = s.engine.as_ref().map(|e| e.host.clone());
        let items = s
            .engines
            .iter()
            .map(|e| {
                let one = e.clone();
                pop_item(e.name.clone(), if Some(&e.host) == used.as_ref() { "in use" } else { "" }, move |p: &mut Self, _, cx| p.store.update(cx, |s, cx| s.pick(one.clone(), cx)))
            })
            .collect();
        self.menu = Some(PopMenu::new(at, items));
        cx.notify();
    }

    /// A row of two lines (one when nothing is under it), with its buttons on hover.
    fn line(&self, ix: usize, item: Item, lead: AnyElement, text: (String, bool), under: (String, Hsla), deep: bool, actions: Vec<Stateful<Div>>, sel: String, cx: &mut Context<Self>) -> AnyElement {
        let row = item.row();
        let on = self.selected.is_some() && self.selected == row;
        let bg = if on { theme::selected_focused() } else { theme::hover() };
        let (tip, long) = (text.0.clone(), text.0.len() > 34);
        div()
            .id(("docker-row", ix))
            .group("docker-row")
            .debug_selector(move || sel.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .mx(px(6.))
            .pl(px(if deep { 34. } else { 20. }))
            .pr(px(6.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(on, |d| d.bg(bg))
            .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
            .when(long, |d| d.tooltip(ui::tooltip_text(tip.clone())))
            .child(div().flex_none().child(lead))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(if text.1 { theme::fg_bright() } else { theme::fg_dim() }).child(text.0))
                    .when(!under.0.is_empty(), |d| d.child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(10.5)).text_color(under.1).child(under.0))),
            )
            .when(!actions.is_empty(), |d| d.child(ui::hover_actions("docker-row", false, if on { bg } else { theme::bg_side() }).children(actions)))
            .on_click(cx.listener(move |p, _, w, cx| {
                w.focus(&p.focus, cx);
                if let Some(row) = row.clone() {
                    p.open(row, cx);
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                p.open_menu(&item, ev.position, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn render_item(&self, ix: usize, item: Item, cx: &mut Context<Self>) -> AnyElement {
        let s = self.store.read(cx);
        let small = |name: &'static str| ui::small_icon(name, theme::fg_muted()).size(px(12.)).into_any_element();
        match &item {
            Item::Section(section, n) => self.render_section(*section, *n, cx),
            Item::Note(t) => div().pl(px(26.)).pr(px(12.)).py(px(4.)).text_color(theme::fg_muted()).child(*t).into_any_element(),
            Item::Project(name, all) => self.render_project(ix, name.clone(), all.clone(), cx),
            Item::New(p) => {
                let (sel, name) = (format!("docker-new-{p}"), p.clone());
                self.line(ix, item, small("stack"), (name, false), ("Not started".into(), theme::fg_muted()), false, Vec::new(), sel, cx)
            }
            Item::Container(c, deep) => {
                let busy = s.busy.get(&c.id).copied();
                let under = match busy {
                    Some(a) => (a.doing().to_string(), theme::fg_muted()),
                    None if c.ill() => (c.status.clone(), theme::danger()),
                    None if c.on() && !c.ports.is_empty() => (format!("{}  ·  {}", c.ports.iter().map(|p| format!(":{}", p.host)).collect::<Vec<_>>().join(" "), c.image), theme::fg_muted()),
                    None => (c.image.clone(), theme::fg_muted()),
                };
                let mut actions = Vec::new();
                if busy.is_none() {
                    if let Some(line) = s.engine.as_ref().filter(|_| c.run == Run::Running).map(|e| super::shell_line(e, c)) {
                        actions.push(ui::icon_button(("docker-shell", ix), "terminal").tooltip(ui::tooltip("A terminal in it")).on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(Request::RunInTerminal(line.clone()));
                            cx.stop_propagation();
                        })));
                    }
                    actions.extend(parts::container_buttons(&self.store, c, "docker", ix));
                }
                let (lead, text, sel, deep) = (dot(c, busy.is_some()).into_any_element(), (c.label().to_string(), c.on()), format!("docker-row-{}", c.name), *deep);
                self.line(ix, item, lead, text, under, deep, actions, sel, cx)
            }
            Item::Image(i) => {
                let used = i.used_by(&s.containers);
                let going = s.going.contains(&i.id);
                let under = if going { "Deleting…".into() } else { format!("{}  ·  {}", super::size(i.size), parts::users(&used).replace("Not used", "not used")) };
                let run = Open::Run(i.name());
                let actions = vec![ui::icon_button(("docker-run", ix), "play").tooltip(ui::tooltip("Run it…")).on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(Request::OpenDocker(run.clone()));
                    cx.stop_propagation();
                }))];
                let (text, sel) = ((i.name(), !used.is_empty()), format!("docker-image-{}", i.name()));
                self.line(ix, item, small("box"), text, (under, theme::fg_muted()), false, actions, sel, cx)
            }
            Item::Volume(v) => {
                let used = v.used_by(&s.containers);
                let under = if s.going.contains(&v.name) { "Deleting…".into() } else { parts::users(&used) };
                let (text, sel) = ((v.label(), !used.is_empty()), format!("docker-volume-{}", v.name));
                self.line(ix, item, small("database"), text, (under, theme::fg_muted()), false, Vec::new(), sel, cx)
            }
            Item::Network(n) => {
                let used = n.used_by(&s.containers).len();
                let under = format!("{}{}", n.driver, if used > 0 { format!("  ·  {used} container{}", if used == 1 { "" } else { "s" }) } else { String::new() });
                let (text, sel) = ((n.name.clone(), used > 0), format!("docker-network-{}", n.name));
                self.line(ix, item, small("globe"), text, (under, theme::fg_muted()), false, Vec::new(), sel, cx)
            }
        }
    }

    fn render_section(&self, section: Section, n: Option<usize>, cx: &mut Context<Self>) -> AnyElement {
        let name = SECTIONS.iter().find(|s| s.0 == section).map_or("", |s| s.1);
        let open = self.open.contains(&section) || !self.filter.read(cx).text().trim().is_empty();
        let on = self.selected == Some(Row::Section(section));
        div()
            .id(SharedString::from(format!("docker-section-{}", section.key())))
            .debug_selector(move || format!("docker-section-{}", section.key()))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .h(px(28.))
            .mx(px(6.))
            .px(px(6.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(on, |d| d.bg(theme::selected()))
            .hover(|s| s.bg(theme::hover()))
            .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(11.)))
            .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_dim()).child(name))
            .children(n.map(|n| ui::count(n.to_string())))
            .on_click(cx.listener(move |p, _, w, cx| {
                w.focus(&p.focus, cx);
                p.open(Row::Section(section), cx);
            }))
            .into_any_element()
    }

    fn render_project(&self, ix: usize, project: Option<String>, all: Vec<Container>, cx: &mut Context<Self>) -> AnyElement {
        let up = all.iter().filter(|c| c.on()).count();
        let busy = all.iter().any(|c| self.store.read(cx).busy.contains_key(&c.id));
        let name = project.clone().unwrap_or_else(|| "Not in a project".into());
        let open = !self.folded.contains(project.as_deref().unwrap_or_default());
        let row = Row::Project(project.clone());
        let on = self.selected.as_ref() == Some(&row);
        let bg = if on { theme::selected_focused() } else { theme::hover() };
        let (n, sel, fold, sel2) = (all.len(), name.clone(), row.clone(), name.clone());
        let actions = if busy { Vec::new() } else { parts::project_buttons(&self.store, &name, &all, "docker", ix) };
        div()
            .id(("docker-group", ix))
            .group("docker-group")
            .debug_selector(move || format!("docker-group-{sel}"))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(26.))
            .mx(px(6.))
            .pl(px(16.))
            .pr(px(6.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(on, |d| d.bg(bg))
            .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
            .when(project.is_some(), |d| d.tooltip(ui::tooltip("Open the project: its services and their logs together")))
            .child(
                div()
                    .id(("docker-fold", ix))
                    .debug_selector(move || format!("docker-fold-{sel2}"))
                    .flex_none()
                    .p(px(3.))
                    .rounded(px(3.))
                    .hover(|s| s.bg(theme::hover()))
                    .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(11.)))
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.fold(&fold, cx);
                        cx.stop_propagation();
                    })),
            )
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(name))
            .child(ui::count(if up == n { format!("{n}") } else { format!("{up} of {n}") }))
            .when(!actions.is_empty(), |d| d.child(ui::hover_actions("docker-group", false, if on { bg } else { theme::bg_side() }).children(actions)))
            .on_click(cx.listener(move |p, _, w, cx| {
                w.focus(&p.focus, cx);
                p.open(row.clone(), cx);
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                p.open_menu(&Item::Project(project.clone(), all.clone()), ev.position, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }
}

impl Render for DockerPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = window.is_window_active();
        let typing = self.filter.read(cx).focus_handle(cx).contains_focused(window, cx);
        let searching = !self.filter.read(cx).text().trim().is_empty();
        let (open, roots) = (self.open.clone(), self.roots.clone());
        self.store.update(cx, |s, cx| {
            s.want(Want::Containers, active, cx);
            for (section, want) in [(Section::Images, Want::Images), (Section::Volumes, Want::Volumes), (Section::Networks, Want::Networks)] {
                if open.contains(&section) || searching {
                    s.want(want, active, cx);
                }
            }
            s.look_for(&roots, cx);
        });
        let menu = self.menu.as_ref().map(|m| ui::pop_menu(m, |p| &mut p.menu, window, cx));
        let s = self.store.read(cx);
        let (several, up) = (s.engines.len() > 1, s.state == State::Up);
        let engine = s.engine.as_ref().map(|e| e.name.clone());
        let stop = s.stopper.as_ref().filter(|_| up && s.stopping.is_none()).map(|w| w.name.clone());
        let body = match parts::instead(&self.store, cx) {
            Some(off) => off,
            None => {
                let rows: Vec<AnyElement> = self.items(cx).into_iter().enumerate().map(|(ix, i)| self.render_item(ix, i, cx)).collect();
                if rows.is_empty() {
                    ui::empty_state("search", "Nothing found", "Nothing in Docker has these words.").into_any_element()
                } else {
                    ui::scrolled(div().id("docker-list").flex().flex_col().gap(px(1.)).size_full().pb(px(24.)).overflow_y_scroll().track_scroll(&self.scroll).children(rows), &self.scroll).into_any_element()
                }
            }
        };
        div()
            .key_context(if typing { "DockerPanel ListPanel typing" } else { "DockerPanel ListPanel" })
            .track_focus(&self.focus)
            .on_action(cx.listener(|p, _: &list_keys::Down, _, cx| p.step(1, cx)))
            .on_action(cx.listener(|p, _: &list_keys::Up, _, cx| p.step(-1, cx)))
            .on_action(cx.listener(|p, _: &list_keys::Open, _, cx| {
                if let Some(s) = p.selected.clone() {
                    p.open(s, cx);
                }
            }))
            .on_action(cx.listener(|p, _: &list_keys::Expand, _, cx| p.turn(true, cx)))
            .on_action(cx.listener(|p, _: &list_keys::Collapse, _, cx| p.turn(false, cx)))
            .on_action(cx.listener(|p, _: &list_keys::Delete, _, cx| p.delete(cx)))
            .on_action(cx.listener(|p, _: &list_keys::Refresh, _, cx| p.store.update(cx, |s, cx| s.refresh(cx))))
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
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child("Docker"))
                    .when(several, |d| {
                        d.child(
                            div()
                                .id("docker-engines")
                                .debug_selector(|| "docker-engines".into())
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .max_w(px(130.))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .text_color(theme::fg_dim())
                                .hover(|s| s.bg(theme::hover()))
                                .tooltip(ui::tooltip("Which Docker: every one the docker command knows"))
                                .on_mouse_down(MouseButton::Left, cx.listener(|p, ev: &MouseDownEvent, _, cx| p.engine_menu(ev.position, cx)))
                                .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(engine.unwrap_or_else(|| "default".into())))
                                .child(ui::small_icon("chevron-down", theme::fg_muted()).size(px(11.))),
                        )
                    })
                    .child(ui::icon_button("docker-board", "dashboard").debug_selector(|| "docker-board".into()).tooltip(ui::tooltip("Dashboard: everything in a tab, with live numbers")).on_click(cx.listener(|_, _, _, cx| cx.emit(Request::OpenDocker(Open::Board(Section::Containers))))))
                    .children(stop.map(|name| {
                        ui::icon_button("docker-stop-engine", "power").debug_selector(|| "docker-stop-engine".into()).tooltip(ui::tooltip_text(format!("Stop {name}"))).on_click(cx.listener(|p, _, _, cx| parts::stop_engine(&p.store, cx)))
                    }))
                    .child(ui::icon_button("docker-refresh", "refresh").debug_selector(|| "docker-refresh".into()).tooltip(ui::tooltip("Refresh (r)")).on_click(cx.listener(|p, _, _, cx| p.store.update(cx, |s, cx| s.refresh(cx))))),
            )
            .when(up, |d| d.child(div().flex().flex_none().mx(px(12.)).mb(px(6.)).child(ui::field(self.filter.clone(), typing).flex_1())))
            .child(body)
            .children(menu)
    }
}

impl DockerPanel {
    /// The arrow keys: opens or folds the section or project chosen.
    fn turn(&mut self, open: bool, cx: &mut Context<Self>) {
        let Some(row) = self.selected.clone() else { return };
        let is = match &row {
            Row::Section(s) => self.open.contains(s),
            Row::Project(p) => !self.folded.contains(p.as_deref().unwrap_or_default()),
            _ => return,
        };
        if is != open {
            self.fold(&row, cx);
        }
    }
}
