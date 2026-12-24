//! The dashboard: all that Docker has in a tab, with live numbers. Containers by project,
//! images, volumes, networks, and a clean-up that says what goes before anything does.

use super::parts::{self, SECTIONS, ask, dot};
use super::store::{State, Store, Want};
use super::{Container, Image, Network, NewContainer, Open, Rubbish, Run, Volume};
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::list_keys;
use crate::request::Request;
use crate::theme;
use crate::ui::{self, PopMenu, px};
use gpui::prelude::*;
use gpui::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Section {
    #[default]
    Containers,
    Images,
    Volumes,
    Networks,
    Clean,
}

impl Section {
    /// Its name in a saved session.
    pub fn key(self) -> &'static str {
        match self {
            Section::Containers => "containers",
            Section::Images => "images",
            Section::Volumes => "volumes",
            Section::Networks => "networks",
            Section::Clean => "clean",
        }
    }

    pub fn of(key: &str) -> Section {
        [Section::Images, Section::Volumes, Section::Networks, Section::Clean].into_iter().find(|s| s.key() == key).unwrap_or_default()
    }
}

/// A kind of thing a clean-up takes away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Junk {
    Containers,
    Images,
    Cache,
    Networks,
    Volumes,
}

const JUNK: [Junk; 5] = [Junk::Containers, Junk::Images, Junk::Cache, Junk::Networks, Junk::Volumes];

/// A line of the table.
#[derive(Clone)]
enum Line {
    /// A project (or the ones on their own), whether it's open, and its containers.
    Group(Option<String>, bool, Vec<Container>),
    /// A project only its file tells of.
    New(String),
    Container(Container, bool),
    Image(Image),
    Volume(Volume),
    Network(Network),
}

/// The form an image is run with.
struct Form {
    image: String,
    name: Entity<Editor>,
    ports: Entity<Editor>,
    env: Entity<Editor>,
    volumes: Entity<Editor>,
}

pub struct Board {
    pub section: Section,
    store: Entity<Store>,
    focus: FocusHandle,
    filter: Entity<Editor>,
    only_running: bool,
    folded: HashSet<String>,
    selected: usize,
    /// Whether the list has the keyboard: the chosen row shows then.
    focus_shown: bool,
    menu: Option<PopMenu<Self>>,
    scroll: UniformListScrollHandle,
    page: ScrollHandle,
    picked: HashSet<Junk>,
    form: Option<Form>,
    /// Just made by the form: opened when it's in the list.
    made: Option<String>,
    /// How wide it was drawn: a narrow one has fewer columns.
    width: Rc<Cell<f32>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Request> for Board {}

fn editor(mode: EditorMode, hint: &str, cx: &mut Context<Board>) -> Entity<Editor> {
    let hint = hint.to_string();
    cx.new(|cx| {
        let mut e = Editor::new(mode, cx);
        e.placeholder = hint.into();
        e.ui_size = Some(12.);
        e
    })
}

/// The port here for one in a container: the same, or a free-to-take one for those under 1024
/// (80 is 8080, 443 is 8443).
fn here(inside: &str) -> String {
    inside.parse::<u32>().map_or(inside.to_string(), |p| if p < 1024 { p + 8000 } else { p }.to_string())
}

impl Board {
    pub fn new(section: Section, cx: &mut Context<Self>) -> Self {
        let store = Store::global(cx);
        let filter = editor(EditorMode::SingleLine, "Search", cx);
        let subs = vec![
            cx.observe(&store, |b, _, cx| b.look(cx)),
            cx.subscribe(&filter, |b: &mut Self, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Changed => {
                    b.selected = 0;
                    cx.notify();
                }
                EditorEvent::Cancel => b.filter.update(cx, |e, cx| e.set_text("", cx)),
                _ => {}
            }),
        ];
        Self {
            section,
            store,
            focus: cx.focus_handle(),
            filter,
            only_running: false,
            folded: HashSet::new(),
            selected: 0,
            focus_shown: false,
            menu: None,
            scroll: UniformListScrollHandle::new(),
            page: ScrollHandle::new(),
            // Volumes only when asked: what was in them is gone for good.
            picked: HashSet::from([Junk::Containers, Junk::Images, Junk::Cache, Junk::Networks]),
            form: None,
            made: None,
            width: Rc::new(Cell::new(0.)),
            _subs: subs,
        }
    }

    pub fn focus_target(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn go(&mut self, to: Section, cx: &mut Context<Self>) {
        (self.section, self.selected, self.form) = (to, 0, None);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        // What the form made is there: its log.
        if let Some(name) = self.made.as_ref().and_then(|id| self.store.read(cx).containers.iter().find(|c| c.id == *id)).map(|c| c.name.clone()) {
            (self.made, self.form) = (None, None);
            cx.emit(Request::OpenDocker(Open::Container(name)));
        }
        cx.notify();
    }

    // ------------------------------------------------------------ running an image

    /// The form for an image, with the ports it says it listens on.
    pub fn run(&mut self, image: String, window: &mut Window, cx: &mut Context<Self>) {
        let one = editor(EditorMode::SingleLine, "A name (or none: Docker makes one up)", cx);
        let form = Form {
            name: one,
            ports: editor(EditorMode::MultiLine, "8080:80", cx),
            env: editor(EditorMode::MultiLine, "NAME=value", cx),
            volumes: editor(EditorMode::MultiLine, "data:/var/lib/data", cx),
            image: image.clone(),
        };
        self.section = Section::Images;
        window.focus(&form.name.read(cx).focus_handle(cx), cx);
        self._subs.push(cx.subscribe(&form.name, |b: &mut Self, _, ev: &EditorEvent, cx| match ev {
            EditorEvent::Submit => b.start(cx),
            EditorEvent::Cancel => b.close_form(cx),
            _ => {}
        }));
        let ports = form.ports.clone();
        self.form = Some(form);
        cx.notify();
        let Some(engine) = self.store.read(cx).engine.clone() else { return };
        cx.spawn(async move |_, cx| {
            let open = cx.background_spawn(async move { super::image_ports(&engine, &image) }).await;
            let text = open.iter().map(|p| p.trim_end_matches("/tcp")).map(|p| format!("{}:{p}", here(p.split('/').next().unwrap_or(p)))).collect::<Vec<_>>().join("\n");
            ports.update(cx, |e, cx| {
                if e.text().is_empty() && !text.is_empty() {
                    e.set_text(&text, cx);
                }
            });
        })
        .detach();
    }

    fn close_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.form else { return };
        let get = |e: &Entity<Editor>| e.read(cx).text();
        let new = NewContainer { image: f.image.clone(), name: get(&f.name), ports: get(&f.ports), env: get(&f.env), volumes: get(&f.volumes) };
        let me = cx.entity().downgrade();
        self.store.update(cx, |s, cx| {
            s.run_image(
                new,
                move |_, id, cx| {
                    // (The store is being changed: the board is told after.)
                    cx.defer(move |cx| {
                        me.update(cx, |b, cx| {
                            b.made = Some(id);
                            b.look(cx);
                        })
                        .ok();
                    });
                },
                cx,
            )
        });
    }

    fn render_form(&self, f: &Form, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.store.read(cx).going.contains("run");
        let field = |label: &'static str, help: &'static str, e: &Entity<Editor>, tall: bool| {
            let on = e.read(cx).focus_handle(cx).is_focused(window);
            let inner = ui::field(e.clone(), on).when(tall, |d| d.h(px(58.)).items_start().py(px(5.)));
            div().flex().flex_col().gap(px(4.)).child(div().flex().gap(px(8.)).child(div().text_color(theme::fg()).child(label)).child(div().text_color(theme::fg_muted()).child(help))).child(inner)
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(40.))
            .bg(theme::ca(0x00000066))
            .child(
                div()
                    .debug_selector(|| "docker-run-form".into())
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .w(px(440.))
                    .p(px(16.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::bg_card())
                    .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(format!("Run {}", f.image)))
                    .child(field("Name", "", &f.name, false))
                    .child(field("Ports", "here:in the container, one to a line", &f.ports, true))
                    .child(field("Variables", "one to a line", &f.env, true))
                    .child(field("Volumes and folders", "volume or folder:in the container", &f.volumes, true))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(ui::button("docker-run-cancel", "Cancel", None, ui::Btn::Secondary).on_click(cx.listener(|b, _, _, cx| b.close_form(cx))))
                            .child(ui::button("docker-run-go", if busy { "Starting…" } else { "Run" }, None, ui::Btn::Primary).debug_selector(|| "docker-run-go".into()).on_click(cx.listener(move |b, _, _, cx| {
                                if !busy {
                                    b.start(cx);
                                }
                            }))),
                    ),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------ the tables

    fn lines(&self, cx: &App) -> Vec<Line> {
        let s = self.store.read(cx);
        let words = parts::words(&self.filter, cx);
        let has = |hay: String| words.iter().all(|w| hay.to_lowercase().contains(w));
        match self.section {
            Section::Containers => {
                let all: Vec<Container> = s.containers.iter().filter(|c| (!self.only_running || c.on()) && parts::has(c, &words)).cloned().collect();
                let mut out = Vec::new();
                let groups = super::groups(&all);
                let only = groups.len() == 1 && groups[0].0.is_none();
                for (name, all) in groups {
                    let open = !self.folded.contains(name.as_deref().unwrap_or_default());
                    if !only {
                        out.push(Line::Group(name, open, all.clone()));
                    }
                    if open || only {
                        out.extend(all.into_iter().map(|c| Line::Container(c, !only)));
                    }
                }
                if !self.only_running {
                    out.extend(s.not_started(&words).into_iter().map(|p| Line::New(p.name)));
                }
                out
            }
            Section::Images => s.images.iter().flatten().filter(|i| has(format!("{} {}", i.tags.join(" "), i.id))).cloned().map(Line::Image).collect(),
            Section::Volumes => s.volumes.iter().flatten().filter(|v| has(format!("{} {}", v.name, v.project.as_deref().unwrap_or_default()))).cloned().map(Line::Volume).collect(),
            Section::Networks => s.networks.iter().flatten().filter(|n| has(format!("{} {} {}", n.name, n.subnet, n.driver))).cloned().map(Line::Network).collect(),
            Section::Clean => Vec::new(),
        }
    }

    fn open(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix;
        let what = match self.lines(cx).get(ix) {
            Some(Line::Container(c, _)) => Open::Container(c.name.clone()),
            Some(Line::Group(Some(p), ..) | Line::New(p)) => Open::Project(p.clone()),
            Some(Line::Volume(v)) => Open::Volume(v.name.clone()),
            Some(Line::Group(None, ..)) => return self.fold(String::new(), cx),
            _ => return cx.notify(),
        };
        cx.emit(Request::OpenDocker(what));
        cx.notify();
    }

    fn fold(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.folded.remove(&key) {
            self.folded.insert(key);
        }
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.lines(cx).len();
        self.selected = (self.selected as isize + by).clamp(0, n.max(1) as isize - 1) as usize;
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn delete(&mut self, ix: usize, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        let ask = match self.lines(cx).get(ix) {
            Some(Line::Container(c, _)) => parts::ask_delete(&self.store, vec![c.clone()]),
            Some(Line::Image(i)) => parts::ask_image(&self.store, i.clone(), i.used_by(&s.containers).len()),
            Some(Line::Volume(v)) => parts::ask_volume(&self.store, v.name.clone(), v.used_by(&s.containers).len()),
            Some(Line::Network(n)) if !n.built_in() => parts::ask_network(&self.store, n.clone()),
            _ => return,
        };
        cx.emit(Request::Ask(ask));
    }

    fn open_menu(&mut self, ix: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.selected = ix;
        let s = self.store.read(cx);
        let items = match self.lines(cx).get(ix) {
            Some(Line::Container(c, _)) => parts::container_items(&self.store, c, cx),
            Some(Line::Group(name, _, all)) => {
                let mut items = parts::project_items(&self.store, name.as_deref().unwrap_or_default(), all);
                if name.is_none() {
                    items.drain(..2);
                }
                items
            }
            Some(Line::Image(i)) => parts::image_items(&self.store, i, i.used_by(&s.containers).len()),
            Some(Line::Volume(v)) => parts::volume_items(&self.store, v, v.used_by(&s.containers).len()),
            Some(Line::Network(n)) => parts::network_items(&self.store, n),
            _ => return,
        };
        self.menu = Some(PopMenu::new(at, items));
        cx.notify();
    }

    /// The columns there's room for, after the name: their titles and widths.
    fn columns(&self) -> Vec<(&'static str, f32, bool)> {
        let w = self.width.get();
        let wide = |c: (&'static str, f32, bool), from: f32| (w == 0. || w >= from).then_some(c);
        let all = match self.section {
            Section::Containers => vec![wide(("Image", 220., false), 860.), wide(("State", 150., false), 720.), wide(("Ports", 120., false), 560.), Some(("CPU", 64., true)), Some(("Memory", 78., true))],
            Section::Images => vec![wide(("Used by", 220., false), 640.), wide(("Made", 110., false), 520.), Some(("Size", 84., true))],
            Section::Volumes => vec![wide(("Used by", 220., false), 560.), wide(("Project", 140., false), 760.), Some(("Size", 84., true))],
            Section::Networks => vec![wide(("Containers", 260., false), 620.), wide(("Driver", 84., false), 720.), Some(("Subnet", 130., false))],
            Section::Clean => Vec::new(),
        };
        all.into_iter().flatten().collect()
    }

    fn cell(width: f32, right: bool) -> Div {
        div().flex_none().w(px(width)).overflow_hidden().text_ellipsis().whitespace_nowrap().when(right, |d| d.text_right())
    }

    fn render_line(&self, ix: usize, line: &Line, cols: &[(&'static str, f32, bool)], cx: &mut Context<Self>) -> AnyElement {
        let s = self.store.read(cx);
        let on = ix == self.selected && self.focus_shown;
        let muted = theme::fg_dim();
        // What each column says, by its title.
        let (lead, name, under, actions): (AnyElement, String, Box<dyn Fn(&str) -> (String, Hsla)>, Vec<Stateful<Div>>);
        let (mut strong, mut inside, mut fold) = (false, false, None);
        let blank = || (String::new(), muted);
        let sel;
        match line {
            Line::Group(p, open, all) => {
                let up = all.iter().filter(|c| c.on()).count();
                let used: Vec<_> = all.iter().filter_map(|c| parts::use_now(s, c)).collect();
                let (cpu, mem) = used.iter().fold((0., 0), |t, u| (t.0 + u.cpu, t.1 + u.memory));
                let (n, any) = (all.len(), !used.is_empty());
                fold = Some((p.clone().unwrap_or_default(), *open));
                lead = ui::small_icon("stack", theme::fg_muted()).size(px(12.)).into_any_element();
                name = p.clone().unwrap_or_else(|| "Not in a project".into());
                sel = format!("board-group-{name}");
                strong = true;
                under = Box::new(move |c| match c {
                    "State" => (if up == n { format!("{n} running") } else { format!("{up} of {n} running") }, muted),
                    "CPU" if any => (parts::percent(cpu), theme::fg()),
                    "Memory" if any => (super::memory(mem), theme::fg()),
                    _ => blank(),
                });
                actions = if all.iter().any(|c| s.busy.contains_key(&c.id)) { Vec::new() } else { parts::project_buttons(&self.store, &name, all, "board", ix) };
            }
            Line::New(p) => {
                lead = ui::small_icon("stack", theme::fg_muted()).size(px(12.)).into_any_element();
                name = p.clone();
                sel = format!("board-new-{p}");
                under = Box::new(move |c| if c == "State" { ("Not started".into(), muted) } else { blank() });
                let open = Open::Project(p.clone());
                actions = vec![ui::icon_button(("board-open", ix), "play").tooltip(ui::tooltip("Open it, to start it")).on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(Request::OpenDocker(open.clone()));
                    cx.stop_propagation();
                }))];
            }
            Line::Container(c, deep) => {
                let busy = s.busy.get(&c.id).copied();
                inside = *deep;
                lead = dot(c, busy.is_some()).into_any_element();
                name = c.label().to_string();
                sel = format!("board-row-{}", c.name);
                let used = parts::use_now(s, c);
                let c2 = c.clone();
                under = Box::new(move |col| match col {
                    "Image" => (c2.image.clone(), muted),
                    "State" => (busy.map_or_else(|| c2.status.clone(), |b| b.doing().into()), if c2.ill() { theme::danger() } else { muted }),
                    "Ports" => (c2.ports.iter().filter(|_| c2.on()).map(|p| format!(":{}", p.host)).collect::<Vec<_>>().join(" "), theme::accent_text()),
                    "CPU" => used.map_or_else(blank, |u| (parts::percent(u.cpu), theme::fg())),
                    "Memory" => used.map_or_else(blank, |u| (super::memory(u.memory), theme::fg())),
                    _ => blank(),
                });
                let mut b = Vec::new();
                if busy.is_none() {
                    if let Some(url) = c.ports.iter().find_map(|p| p.url()).filter(|_| c.on()) {
                        b.push(ui::icon_button(("board-web", ix), "globe").tooltip(ui::tooltip("Open its first port in the browser")).on_click(move |_, _, cx| {
                            cx.open_url(&url);
                            cx.stop_propagation();
                        }));
                    }
                    if let Some(line) = s.engine.as_ref().filter(|_| c.run == Run::Running).map(|e| super::shell_line(e, c)) {
                        b.push(ui::icon_button(("board-shell", ix), "terminal").tooltip(ui::tooltip("A terminal in it")).on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(Request::RunInTerminal(line.clone()));
                            cx.stop_propagation();
                        })));
                    }
                    b.extend(parts::container_buttons(&self.store, c, "board", ix));
                }
                actions = b;
            }
            Line::Image(i) => {
                let users = parts::users(&i.used_by(&s.containers));
                let (used, going) = (users != "Not used", s.going.contains(&i.id));
                lead = ui::small_icon("box", theme::fg_muted()).size(px(12.)).into_any_element();
                name = if i.tags.is_empty() { format!("{} (no name)", super::short(&i.id)) } else { i.tags.join(", ") };
                sel = format!("board-image-{}", i.name());
                let i2 = i.clone();
                under = Box::new(move |c| match c {
                    "Used by" if going => ("Deleting…".into(), muted),
                    "Used by" => (users.clone(), if used { theme::fg() } else { theme::fg_muted() }),
                    "Made" => (super::ago(i2.created), muted),
                    "Size" => (super::size(i2.size), theme::fg()),
                    _ => blank(),
                });
                let run = Open::Run(i.name());
                actions = vec![
                    ui::icon_button(("board-run", ix), "play").debug_selector({
                        let n = i.name();
                        move || format!("board-run-{n}")
                    }).tooltip(ui::tooltip("Run it…")).on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(Request::OpenDocker(run.clone()));
                        cx.stop_propagation();
                    })),
                    self.delete_button(ix, cx),
                ];
            }
            Line::Volume(v) => {
                let users = parts::users(&v.used_by(&s.containers));
                let (used, going) = (users != "Not used", s.going.contains(&v.name));
                let size = s.disk.as_ref().and_then(|d| d.each.get(&v.name)).copied();
                lead = ui::small_icon("database", theme::fg_muted()).size(px(12.)).into_any_element();
                name = v.label();
                sel = format!("board-volume-{}", v.name);
                let project = v.project.clone().unwrap_or_default();
                under = Box::new(move |c| match c {
                    "Used by" if going => ("Deleting…".into(), muted),
                    "Used by" => (users.clone(), if used { theme::fg() } else { theme::fg_muted() }),
                    "Project" => (project.clone(), muted),
                    "Size" => (size.map(super::size).unwrap_or_default(), theme::fg()),
                    _ => blank(),
                });
                actions = vec![self.delete_button(ix, cx)];
            }
            Line::Network(n) => {
                let on_it = n.used_by(&s.containers).into_iter().map(|(c, ip)| if ip.is_empty() { c.name.clone() } else { format!("{} {}", c.name, ip) }).collect::<Vec<_>>().join(", ");
                lead = ui::small_icon("globe", theme::fg_muted()).size(px(12.)).into_any_element();
                name = n.name.clone();
                sel = format!("board-network-{}", n.name);
                let n2 = n.clone();
                under = Box::new(move |c| match c {
                    "Containers" => (on_it.clone(), muted),
                    "Driver" => (n2.driver.clone(), muted),
                    "Subnet" => (n2.subnet.clone(), theme::fg()),
                    _ => blank(),
                });
                actions = if n.built_in() { Vec::new() } else { vec![self.delete_button(ix, cx)] };
            }
        }
        let bg = if on { theme::selected_focused() } else { theme::hover() };
        let tip = name.clone();
        div()
            .id(("board-line", ix))
            .group("board-line")
            .debug_selector(move || sel.clone())
            .relative()
            .flex()
            .w_full()
            .items_center()
            .gap(px(12.))
            .h(px(32.))
            .pl(px(if inside { 38. } else { 14. }))
            .pr(px(14.))
            .cursor_pointer()
            .when(on, |d| d.bg(bg))
            .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
            .children(fold.map(|(key, open)| {
                div()
                    .id(("board-fold", ix))
                    .flex_none()
                    .mr(px(-6.))
                    .p(px(3.))
                    .rounded(px(3.))
                    .hover(|s| s.bg(theme::hover()))
                    .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(11.)))
                    .on_click(cx.listener(move |b, _, _, cx| {
                        b.fold(key.clone(), cx);
                        cx.stop_propagation();
                    }))
            }))
            .child(div().flex_none().child(lead))
            .child(
                div()
                    .id(("board-name", ix))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme::fg_bright())
                    .when(strong, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(tip.len() > 40, |d| d.tooltip(ui::tooltip_text(tip.clone())))
                    .child(name),
            )
            .children(cols.iter().map(|(title, w, right)| {
                let (text, color) = under(title);
                Self::cell(*w, *right).text_color(color).child(text)
            }))
            .when(!actions.is_empty(), |d| d.child(ui::hover_actions("board-line", false, if on { bg } else { theme::bg_editor() }).pl(px(46.)).children(actions)))
            .on_click(cx.listener(move |b, _, w, cx| {
                w.focus(&b.focus, cx);
                b.open(ix, cx);
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |b, ev: &MouseDownEvent, _, cx| {
                b.open_menu(ix, ev.position, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn delete_button(&self, ix: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        ui::icon_button(("board-delete", ix), "trash").debug_selector(move || format!("board-delete-{ix}")).tooltip(ui::tooltip("Delete…")).on_click(cx.listener(move |b, _, _, cx| {
            b.delete(ix, cx);
            cx.stop_propagation();
        }))
    }

    /// What all of it uses, over the table of containers.
    fn render_totals(&self, cx: &App) -> impl IntoElement {
        let s = self.store.read(cx);
        let (cpu, memory) = s.totals.back().copied().unwrap_or_default();
        let on = s.containers.iter().filter(|c| c.on()).count();
        let cores = s.info.cores.max(1);
        let known = !s.totals.is_empty();
        let card = |title: &'static str, said: String, of: String, line: Option<AnyElement>| {
            div()
                .flex()
                .flex_1()
                .min_w(px(150.))
                .h(px(62.))
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme::border())
                .bg(theme::bg_card())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(3.))
                        .child(div().text_size(px(11.)).text_color(theme::fg_dim()).child(title))
                        .child(div().flex().items_baseline().gap(px(5.)).child(div().whitespace_nowrap().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(said)).child(div().whitespace_nowrap().text_size(px(11.)).text_color(theme::fg_muted()).child(of))),
                )
                .children(line.map(|l| div().flex_1().min_w_0().child(l)))
        };
        let color = theme::accent_text();
        let line = |f: fn(&(f64, u64)) -> f64| Some(parts::chart(s.totals.iter().map(f).collect(), None, color).into_any_element()).filter(|_| known);
        div()
            .flex()
            .flex_none()
            .gap(px(10.))
            .px(px(14.))
            .pt(px(12.))
            .pb(px(4.))
            .child(card("Running", on.to_string(), format!("of {}", s.containers.len()), None))
            .child(card("CPU", if known { parts::percent(cpu) } else { "–".into() }, format!("of {}%", cores * 100), line(|t| t.0)))
            .child(card("Memory", if known { super::memory(memory) } else { "–".into() }, if s.info.memory > 0 { format!("of {}", super::memory(s.info.memory)) } else { String::new() }, line(|t| t.1 as f64)))
    }

    // ------------------------------------------------------------ the clean-up

    /// Of a kind: its name, what it is, the names of what goes, and the space it takes when measured.
    fn junk(&self, j: Junk, all: &Rubbish, cx: &App) -> (&'static str, &'static str, Vec<String>, Option<u64>) {
        let d = self.store.read(cx).disk.as_ref();
        match j {
            Junk::Containers => ("Stopped containers", "What was written inside them is lost", all.containers.iter().map(|c| c.name.clone()).collect(), d.map(|d| d.containers.free)),
            Junk::Images => ("Unused images", "No container is made from them. Downloaded or built again when needed", all.images.iter().map(Image::name).collect(), d.map(|d| d.images.free)),
            Junk::Cache => ("Build cache", "Kept to build faster: the next build takes longer", Vec::new(), d.map(|d| d.cache.free)),
            Junk::Networks => ("Unused networks", "No container is on them", all.networks.iter().map(|n| n.name.clone()).collect(), Some(0)),
            Junk::Volumes => ("Unused volumes", "Their data is lost for good: a database's, for example", all.volumes.iter().map(Volume::label).collect(), d.map(|d| d.volumes.free)),
        }
    }

    fn render_clean(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.store.read(cx);
        let (measuring, cleaning, known) = (s.measuring, s.going.contains("clean"), s.disk.is_some());
        let all = s.unused();
        let space = s.disk.clone().unwrap_or_default();
        let nothing = |j: Junk, names: &[String], size: Option<u64>| if j == Junk::Cache { size == Some(0) } else { names.is_empty() };
        let mut total = 0;
        let mut any = false;
        let rows: Vec<AnyElement> = JUNK
            .into_iter()
            .map(|j| {
                let (title, what, names, size) = self.junk(j, &all, cx);
                let none = nothing(j, &names, size);
                let on = self.picked.contains(&j) && !none;
                if on {
                    total += size.unwrap_or(0);
                    any = true;
                }
                let n = names.len();
                let mut shown = names.iter().take(12).cloned().collect::<Vec<_>>().join(", ");
                if n > 12 {
                    shown += &format!(" and {} more", n - 12);
                }
                div()
                    .id(SharedString::from(format!("junk-{j:?}")))
                    .debug_selector(move || format!("junk-{j:?}"))
                    .flex()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(theme::border())
                    .when(none, |d| d.opacity(0.5))
                    .when(!none, |d| {
                        d.cursor_pointer().hover(|s| s.bg(theme::hover())).on_click(cx.listener(move |b, _, _, cx| {
                            if !b.picked.remove(&j) {
                                b.picked.insert(j);
                            }
                            cx.notify();
                        }))
                    })
                    .child(div().pt(px(1.)).child(ui::check(on)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(div().flex().gap(px(6.)).child(div().text_color(theme::fg_bright()).child(title)).when(n > 0, |d| d.child(ui::count(n.to_string()))))
                            .child(div().text_color(if j == Junk::Volumes && on { theme::danger() } else { theme::fg_dim() }).child(if none && j != Junk::Cache { "None".to_string() } else { what.to_string() }))
                            .when(!shown.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(theme::fg_muted()).child(shown))),
                    )
                    .child(div().flex_none().text_color(theme::fg()).child(match size {
                        Some(0) if j == Junk::Networks || none => String::new(),
                        Some(b) => super::size(b),
                        None if measuring => "Measuring…".into(),
                        None => String::new(),
                    }))
                    .into_any_element()
            })
            .collect();
        let taken = [("Images", space.images.total), ("Volumes", space.volumes.total), ("Build cache", space.cache.total), ("Containers", space.containers.total)];
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .flex_wrap()
            .gap(px(18.))
            .px(px(14.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme::border())
            .children(taken.into_iter().filter(|_| known).map(|(t, n)| div().flex().flex_col().gap(px(2.)).child(div().text_size(px(11.)).text_color(theme::fg_dim()).child(t)).child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(super::size(n)))))
            .when(!known, |d| d.child(div().text_color(theme::fg_dim()).child(if measuring { "Measuring what everything takes: it can take a minute…" } else { "What everything takes on disk isn't measured yet." })))
            .child(div().flex_1())
            .child(ui::button("clean-measure", if measuring { "Measuring…" } else if known { "Measure Again" } else { "Measure" }, None, ui::Btn::Ghost).debug_selector(|| "clean-measure".into()).on_click(cx.listener(|b, _, _, cx| b.store.update(cx, |s, cx| s.measure(cx)))))
            .child(ui::button("clean-go", if cleaning { "Cleaning up…".to_string() } else if total > 0 { format!("Clean Up ({})", super::size(total)) } else { "Clean Up".into() }, None, if any && !cleaning { ui::Btn::Primary } else { ui::Btn::Secondary }).debug_selector(|| "clean-go".into()).on_click(cx.listener(move |b, _, _, cx| {
                if any && !cleaning {
                    b.ask_clean(cx);
                }
            })));
        div().flex().flex_col().size_full().child(head).child(div().id("clean-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.page).children(rows)).into_any_element()
    }

    /// What goes, said once more before it does.
    fn ask_clean(&mut self, cx: &mut Context<Self>) {
        let mut what = self.store.read(cx).unused();
        let mut said = Vec::new();
        let mut total = 0;
        for j in JUNK {
            let on = self.picked.contains(&j);
            let (title, _, names, size) = self.junk(j, &what, cx);
            if on && (j == Junk::Cache || !names.is_empty()) {
                total += size.unwrap_or(0);
                said.push(match j {
                    Junk::Cache => title.to_string(),
                    _ => format!("{title}: {}", names.join(", ")),
                });
            }
        }
        for j in JUNK.into_iter().filter(|j| !self.picked.contains(j)) {
            match j {
                Junk::Containers => what.containers.clear(),
                Junk::Images => what.images.clear(),
                Junk::Cache => what.cache = false,
                Junk::Networks => what.networks.clear(),
                Junk::Volumes => what.volumes.clear(),
            }
        }
        if !what.volumes.is_empty() {
            said.push("The data in these volumes is lost for good.".into());
        }
        let store = self.store.clone();
        let title = if total > 0 { format!("Delete all of this, about {}?", super::size(total)) } else { "Delete all of this?".into() };
        cx.emit(Request::Ask(ask(title, said.join("\n\n"), "Delete", move |cx| store.update(cx, |s, cx| s.clean(what.clone(), cx)))));
    }

    // ------------------------------------------------------------ the head

    fn render_head(&self, typing: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let n = |x: Section| match x {
            Section::Containers => Some(s.containers.len()),
            Section::Images => s.images.as_ref().map(Vec::len),
            Section::Volumes => s.volumes.as_ref().map(Vec::len),
            Section::Networks => s.networks.as_ref().map(Vec::len),
            Section::Clean => None,
        };
        let mut all: Vec<(Section, &'static str, Option<usize>)> = SECTIONS.iter().map(|(x, name, _)| (*x, *name, n(*x))).collect();
        all.push((Section::Clean, "Clean Up", None));
        let small = self.width.get() > 0. && self.width.get() < 760.;
        let list = self.section != Section::Clean;
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(7.))
            .border_b_1()
            .border_color(theme::border())
            .child(ui::segmented().children(all.into_iter().map(|(x, name, n)| {
                let label = match n.filter(|_| !small) {
                    Some(n) => format!("{name}  {n}"),
                    None => name.to_string(),
                };
                div().child(ui::segment(SharedString::from(format!("board-{}", x.key())), label, self.section == x).debug_selector(move || format!("board-{}", x.key())).on_click(cx.listener(move |b, _, w, cx| {
                    w.focus(&b.focus, cx);
                    b.go(x, cx);
                })))
            })))
            .child(div().flex_1())
            .when(self.section == Section::Containers, |d| {
                d.child(
                    div()
                        .id("board-running")
                        .debug_selector(|| "board-running".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .text_color(theme::fg_dim())
                        .child(ui::check(self.only_running))
                        .child("Only running")
                        .on_click(cx.listener(|b, _, _, cx| {
                            b.only_running = !b.only_running;
                            b.selected = 0;
                            cx.notify();
                        })),
                )
            })
            .when(self.section == Section::Volumes, |d| {
                let measuring = s.measuring;
                d.child(ui::button("board-measure", if measuring { "Measuring…" } else { "Measure" }, None, ui::Btn::Ghost).tooltip(ui::tooltip("How much each takes: it can take a minute")).on_click(cx.listener(|b, _, _, cx| b.store.update(cx, |s, cx| s.measure(cx)))))
            })
            .when(list, |d| d.child(ui::field(self.filter.clone(), typing).w(px(if small { 110. } else { 190. }))))
            .when(!small, |d| d.child(ui::icon_button("board-refresh", "refresh").tooltip(ui::tooltip("Refresh (r)")).on_click(cx.listener(|b, _, _, cx| b.store.update(cx, |s, cx| s.refresh(cx))))))
    }
}

impl Render for Board {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = window.is_window_active();
        let section = self.section;
        self.store.update(cx, |s, cx| {
            s.want(Want::Containers, active, cx);
            // (All of it: the sections say how many they have.)
            [Want::Images, Want::Volumes, Want::Networks].into_iter().for_each(|w| s.want(w, active, cx));
            if section == Section::Containers {
                // Every one that runs, for what they use together.
                let ids: Vec<String> = s.containers.iter().filter(|c| c.run == Run::Running).map(|c| c.id.clone()).collect();
                ids.iter().for_each(|id| s.want_usage(id, active));
            }
            // Opening the clean-up is asking for the sizes.
            if section == Section::Clean && s.disk.is_none() && !s.measuring && s.state == State::Up && !super::off_stage() {
                s.measure(cx);
            }
        });
        let typing = self.filter.read(cx).focus_handle(cx).contains_focused(window, cx);
        self.focus_shown = self.focus.contains_focused(window, cx) && !typing;
        let menu = self.menu.as_ref().map(|m| ui::pop_menu(m, |b| &mut b.menu, window, cx));
        let form = self.form.as_ref().map(|f| self.render_form(f, window, cx));
        let body = if let Some(off) = parts::instead(&self.store, cx) {
            off
        } else if section == Section::Clean {
            self.render_clean(cx)
        } else {
            let lines = Rc::new(self.lines(cx));
            let cols = self.columns();
            let s = self.store.read(cx);
            let unread = match section {
                Section::Images => s.images.is_none(),
                Section::Volumes => s.volumes.is_none(),
                Section::Networks => s.networks.is_none(),
                _ => false,
            };
            let searched = !self.filter.read(cx).text().trim().is_empty() || self.only_running;
            let table = if unread {
                ui::empty_state("docker", "Reading…", "").into_any_element()
            } else if lines.is_empty() {
                match section {
                    _ if searched => ui::empty_state("search", "Nothing found", ""),
                    Section::Containers => ui::empty_state("docker", "No containers", "Start one (docker run, docker compose up) and it shows here."),
                    Section::Images => ui::empty_state("box", "No images", "What you download and build shows here."),
                    _ => ui::empty_state("docker", "Nothing here", ""),
                }
                .into_any_element()
            } else {
                let (n, cols2) = (lines.len(), cols.clone());
                let title = |t: &'static str| div().text_size(px(11.)).text_color(theme::fg_muted()).child(t);
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(div().flex().flex_none().items_center().gap(px(12.)).h(px(26.)).px(px(14.)).border_b_1().border_color(theme::border()).child(div().flex_1().child(title("Name"))).children(cols.iter().map(|(t, w, right)| Self::cell(*w, *right).child(title(t)))))
                    .child(ui::scrolled(uniform_list("board-list", n, cx.processor(move |b: &mut Self, range: Range<usize>, _, cx| range.filter_map(|ix| Some(b.render_line(ix, lines.get(ix)?, &cols2, cx))).collect::<Vec<_>>())).size_full().track_scroll(&self.scroll), &self.scroll))
                    .into_any_element()
            };
            div().flex().flex_col().size_full().when(section == Section::Containers, |d| d.child(self.render_totals(cx))).child(table).into_any_element()
        };
        let width = self.width.clone();
        div()
            .key_context(if typing || self.form.is_some() { "DockerBoard ListPanel typing" } else { "DockerBoard ListPanel" })
            .track_focus(&self.focus)
            .on_action(cx.listener(|b, _: &list_keys::Down, _, cx| b.step(1, cx)))
            .on_action(cx.listener(|b, _: &list_keys::Up, _, cx| b.step(-1, cx)))
            .on_action(cx.listener(|b, _: &list_keys::Open, _, cx| b.open(b.selected, cx)))
            .on_action(cx.listener(|b, _: &list_keys::Delete, _, cx| b.delete(b.selected, cx)))
            .on_action(cx.listener(|b, _: &list_keys::Refresh, _, cx| b.store.update(cx, |s, cx| s.refresh(cx))))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .text_size(px(12.))
            .child(
                canvas(
                    move |b, window, _| {
                        let now = b.size.width / px(1.);
                        if (width.replace(now) - now).abs() > 0.5 {
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(self.render_head(typing, cx))
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .children(form)
            .children(menu)
    }
}
