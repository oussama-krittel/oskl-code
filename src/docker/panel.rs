//! The Docker sidebar: every container, under its Compose project, with what can be done to it.
//! Docker is asked every few seconds, and only while the list is on screen.

use super::{Act, Container, Down, Engine, Run, Starter};
use crate::dialog::Ask;
use crate::editor::{Editor, EditorEvent, EditorMode};
use crate::list_keys;
use crate::request::Request;
use crate::theme;
use crate::ui::{self, PopMenu, pop_danger, pop_item, px};
use gpui::prelude::*;
use gpui::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How often the list is read again.
pub const AGAIN: Duration = Duration::from_secs(3);

pub struct DockerPanel {
    focus: FocusHandle,
    filter: Entity<Editor>,
    /// As last read; None before the first time.
    all: Option<Result<Vec<Container>, Down>>,
    engines: Vec<Engine>,
    folded: HashSet<String>,
    selected: Option<String>,
    /// Being started, stopped… by id.
    busy: HashMap<String, Act>,
    /// An engine being started.
    starting: Option<Starter>,
    /// Drawn since the last time Docker was asked: somebody sees it.
    seen: bool,
    read: Option<Instant>,
    menu: Option<PopMenu<Self>>,
    scroll: ScrollHandle,
    _load: Option<Task<()>>,
    _tick: Option<Task<()>>,
    _sub: Subscription,
}

impl EventEmitter<Request> for DockerPanel {}

/// A container's state, as the dot before its name.
pub fn dot(c: &Container, busy: bool) -> Div {
    let color = if busy || c.run == Run::Paused {
        theme::warning()
    } else if c.ill() {
        theme::danger()
    } else if c.on() {
        theme::success()
    } else {
        theme::fg_muted().opacity(0.5)
    };
    div().flex_none().size(px(7.)).rounded_full().bg(color)
}

/// The question before containers are deleted.
pub fn ask_delete(names: &[String], yes: impl Fn(&mut App) + 'static) -> Ask {
    let one = names.len() == 1;
    Ask {
        title: if one { format!("Delete the container {}?", names[0]) } else { format!("Delete these {} containers?", names.len()) },
        detail: format!("{}Running ones are stopped first. What was written inside {} is lost. Volumes and images stay.", if one { String::new() } else { names.join(", ") + "\n\n" }, if one { "it" } else { "them" }),
        buttons: vec!["Delete".into()],
        danger: true,
        cancel_default: true,
        cancel_label: None,
        output: None,
        on_answer: Rc::new(move |_, _, cx| yes(cx)),
    }
}

/// What shows when Docker can't be read: what is wrong, and how to put it right.
pub fn why_not(down: &Down) -> (&'static str, String) {
    match down {
        Down::Missing => ("Docker isn't installed", "Install Docker Desktop, Colima, OrbStack or Docker Engine, then refresh.".into()),
        Down::Stopped(s) if s.is_empty() => ("Docker isn't running", if cfg!(target_os = "linux") { "Start it (sudo systemctl start docker), and the containers show here.".into() } else { "Start it, and the containers show here.".into() }),
        Down::Stopped(_) => ("Docker isn't running", "Start it, and the containers show here.".into()),
        Down::NotAllowed => ("Docker refused this user", "Add yourself to its group (sudo usermod -aG docker $USER), then sign out and in again.".into()),
        Down::Other(e) => ("Docker answered with an error", e.clone()),
    }
}

impl DockerPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.placeholder = "Filter".into();
            e.ui_size = Some(12.);
            e
        });
        let sub = cx.subscribe(&filter, |p: &mut Self, _, ev: &EditorEvent, cx| match ev {
            EditorEvent::Changed => cx.notify(),
            EditorEvent::Cancel => p.filter.update(cx, |e, cx| e.set_text("", cx)),
            _ => {}
        });
        Self { focus: cx.focus_handle(), filter, all: None, engines: Vec::new(), folded: HashSet::new(), selected: None, busy: HashMap::new(), starting: None, seen: false, read: None, menu: None, scroll: ScrollHandle::new(), _load: None, _tick: None, _sub: sub }
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.read = Some(Instant::now());
        let first = self.engines.is_empty();
        self._load = Some(cx.spawn(async move |p, cx| {
            let (all, engines) = cx.background_spawn(async move { (super::list(), if first { super::engines() } else { Vec::new() }) }).await;
            p.update(cx, |p, cx| {
                if first {
                    p.engines = engines;
                }
                if all.is_ok() {
                    p.starting = None;
                }
                if p.all.as_ref() != Some(&all) {
                    p.all = Some(all);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// On screen: read now if what shows is old, and again every few seconds while it stays.
    fn look(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.seen = window.is_window_active() || self.read.is_none();
        if self.seen && self.read.is_none_or(|r| r.elapsed() > AGAIN) && !cfg!(test) {
            self.reload(cx);
        }
        if self._tick.is_none() && !cfg!(test) {
            self._tick = Some(cx.spawn(async move |p, cx| {
                loop {
                    cx.background_executor().timer(AGAIN).await;
                    let alive = p.update(cx, |p, cx| {
                        if std::mem::take(&mut p.seen) {
                            p.reload(cx);
                        }
                        // Drawn again, if it's still there to be: that's what says it's seen.
                        cx.notify();
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            }));
        }
    }

    fn say(&self, what: Request, cx: &mut Context<Self>) {
        cx.emit(what);
    }

    pub fn act(&mut self, what: Act, ids: Vec<String>, cx: &mut Context<Self>) {
        for id in &ids {
            self.busy.insert(id.clone(), what);
        }
        cx.notify();
        cx.spawn(async move |p, cx| {
            let of = ids.clone();
            let how = cx.background_spawn(async move { super::act(what, &of) }).await;
            p.update(cx, |p, cx| {
                for id in &ids {
                    p.busy.remove(id);
                }
                if let Err(e) = how {
                    p.say(Request::Say(e, true), cx);
                }
                p.reload(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn delete(&mut self, of: Vec<Container>, cx: &mut Context<Self>) {
        let (ids, names): (Vec<String>, Vec<String>) = of.into_iter().map(|c| (c.id, c.name)).unzip();
        let me = cx.entity().downgrade();
        let ask = ask_delete(&names, move |cx| {
            me.update(cx, |p, cx| p.act(Act::Remove, ids.clone(), cx)).ok();
        });
        self.say(Request::Ask(ask), cx);
    }

    fn start_engine(&mut self, with: Starter, cx: &mut Context<Self>) {
        self.starting = Some(with.clone());
        cx.notify();
        cx.spawn(async move |p, cx| {
            let s = with.clone();
            let how = cx.background_spawn(async move { s.start() }).await;
            p.update(cx, |p, cx| {
                if let Err(e) = how {
                    p.starting = None;
                    p.say(Request::Say(format!("{} didn't start: {e}", with.name()), true), cx);
                }
                // (An app goes on starting after it's opened: the list is asked until it answers.)
                p.reload(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The groups shown: those of the filter's words, in the project, the name, the image or a port.
    fn groups(&self, cx: &App) -> Vec<(Option<String>, Vec<Container>)> {
        let words: Vec<String> = self.filter.read(cx).text().to_lowercase().split_whitespace().map(String::from).collect();
        let Some(Ok(all)) = &self.all else { return Vec::new() };
        let all: Vec<Container> = all
            .iter()
            .filter(|c| {
                let hay = format!("{} {} {} {}", c.project.as_deref().unwrap_or_default(), c.name, c.image, c.ports.iter().map(|p| p.host.as_str()).collect::<Vec<_>>().join(" ")).to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .cloned()
            .collect();
        super::groups(&all)
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.groups(cx).into_iter().filter(|(n, _)| !self.folded.contains(n.as_deref().unwrap_or_default())).flat_map(|(_, c)| c).map(|c| c.name).collect();
        let at = self.selected.as_ref().and_then(|s| ids.iter().position(|p| p == s));
        self.selected = ids.get(at.map_or(0, |a| (a as isize + by).clamp(0, ids.len().max(1) as isize - 1) as usize)).cloned();
        cx.notify();
    }

    fn one(&self, name: &str) -> Option<Container> {
        self.all.as_ref()?.as_ref().ok()?.iter().find(|c| c.name == name).cloned()
    }

    fn open(&mut self, name: String, cx: &mut Context<Self>) {
        self.selected = Some(name.clone());
        self.say(Request::OpenContainer(name), cx);
        cx.notify();
    }

    fn open_menu(&mut self, c: Container, at: Point<Pixels>, cx: &mut Context<Self>) {
        let ids = vec![c.id.clone()];
        let doing = |label: &'static str, what: Act, ids: Vec<String>| pop_item(label, "", move |p: &mut Self, _, cx| p.act(what, ids.clone(), cx));
        let (name, line) = (c.name.clone(), super::shell_line(&c));
        let mut items = vec![pop_item("Logs", "", move |p: &mut Self, _, cx| p.open(name.clone(), cx))];
        if c.run == Run::Running {
            items.push(pop_item("Terminal", "", move |p: &mut Self, _, cx| p.say(Request::RunInTerminal(line.clone()), cx)));
        }
        for p in &c.ports {
            if let Some(url) = p.url().filter(|_| c.on()) {
                items.push(pop_item(format!("Open localhost:{}", p.host), "", move |_: &mut Self, _, cx| cx.open_url(&url)));
            }
        }
        items.push(None);
        match c.run {
            Run::Stopped => items.push(doing("Start", Act::Start, ids)),
            Run::Paused => items.extend([doing("Resume", Act::Unpause, ids.clone()), doing("Stop", Act::Stop, ids)]),
            _ => items.extend([doing("Stop", Act::Stop, ids.clone()), doing("Restart", Act::Restart, ids.clone()), doing("Pause", Act::Pause, ids)]),
        }
        items.push(None);
        let (name, id) = (c.name.clone(), c.id[..c.id.len().min(12)].to_string());
        items.push(pop_item("Copy the name", "", move |_: &mut Self, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(name.clone()))));
        items.push(pop_item("Copy the id", "", move |_: &mut Self, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))));
        items.push(None);
        items.push(pop_danger("Delete…", move |p: &mut Self, _, cx| p.delete(vec![c.clone()], cx)));
        self.menu = Some(PopMenu::new(at, items));
        cx.notify();
    }

    fn group_menu(&mut self, all: Vec<Container>, at: Point<Pixels>, cx: &mut Context<Self>) {
        let ids: Vec<String> = all.iter().map(|c| c.id.clone()).collect();
        let doing = |label: &'static str, what: Act, ids: Vec<String>| pop_item(label, "", move |p: &mut Self, _, cx| p.act(what, ids.clone(), cx));
        self.menu = Some(PopMenu::new(at, vec![
            doing("Start all", Act::Start, ids.clone()),
            doing("Stop all", Act::Stop, ids.clone()),
            doing("Restart all", Act::Restart, ids),
            None,
            pop_danger("Delete all…", move |p: &mut Self, _, cx| p.delete(all.clone(), cx)),
        ]));
        cx.notify();
    }

    fn engine_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let used = self.engine();
        let items = self.engines.iter().map(|e| {
            let name = e.name.clone();
            pop_item(e.name.clone(), if Some(&e.name) == used.as_ref() { "in use" } else { "" }, move |p: &mut Self, _, cx| {
                super::choose(Some(name.clone()));
                p.all = None;
                p.reload(cx);
                cx.notify();
            })
        });
        self.menu = Some(PopMenu::new(at, items.collect()));
        cx.notify();
    }

    /// The engine whose containers show.
    fn engine(&self) -> Option<String> {
        super::used().or_else(|| self.engines.iter().find(|e| e.current).map(|e| e.name.clone()))
    }

    fn render_row(&self, ix: usize, c: Container, inside: bool, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.busy.get(&c.id).copied();
        let on = self.selected.as_ref() == Some(&c.name);
        let under = match busy {
            Some(a) => a.doing().to_string(),
            None if c.on() && !c.ports.is_empty() => format!("{}  ·  {}", c.ports.iter().map(|p| format!(":{}", p.host)).collect::<Vec<_>>().join(" "), c.image),
            None => c.image.clone(),
        };
        let sel = c.name.clone();
        let button = |id: &'static str, icon: &'static str, tip: &'static str| {
            let sel = format!("{id}-{}", c.name);
            ui::icon_button((id, ix), icon).debug_selector(move || sel).tooltip(ui::tooltip(tip))
        };
        let act = |what: Act| {
            let ids = vec![c.id.clone()];
            cx.listener(move |p: &mut Self, _: &ClickEvent, _, cx| {
                p.act(what, ids.clone(), cx);
                cx.stop_propagation();
            })
        };
        let line = super::shell_line(&c);
        let bg = if on { theme::selected_focused() } else { theme::hover() };
        let actions = ui::hover_actions("docker-row", false, if on { bg } else { theme::bg_side() })
            .when(c.run == Run::Stopped, |d| d.child(button("docker-start", "play", "Start").on_click(act(Act::Start))))
            .when(c.run == Run::Paused, |d| d.child(button("docker-resume", "play", "Resume").on_click(act(Act::Unpause))))
            .when(c.run == Run::Running, |d| {
                d.child(button("docker-shell", "terminal", "A terminal in it").on_click(cx.listener(move |p, _, _, cx| {
                    p.say(Request::RunInTerminal(line.clone()), cx);
                    cx.stop_propagation();
                })))
            })
            .when(c.on(), |d| d.child(button("docker-restart", "refresh", "Restart").on_click(act(Act::Restart))).child(button("docker-stop", "stop", "Stop").on_click(act(Act::Stop))));
        let (name, for_menu) = (c.name.clone(), c.clone());
        div()
            .id(("docker-row", ix))
            .group("docker-row")
            .debug_selector(move || format!("docker-row-{sel}"))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .mx(px(6.))
            .pl(px(if inside { 20. } else { 8. }))
            .pr(px(6.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(on, |d| d.bg(bg))
            .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
            .child(dot(&c, busy.is_some()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(if c.on() { theme::fg_bright() } else { theme::fg_dim() }).child(c.label().to_string()))
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(10.5)).text_color(if c.ill() { theme::danger() } else { theme::fg_muted() }).child(if c.ill() && busy.is_none() { c.status.clone() } else { under })),
            )
            .when(busy.is_none(), |d| d.child(actions))
            .on_click(cx.listener(move |p, _, w, cx| {
                w.focus(&p.focus, cx);
                p.open(name.clone(), cx);
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                p.selected = Some(for_menu.name.clone());
                p.open_menu(for_menu.clone(), ev.position, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn render_group(&self, ix: usize, name: &str, all: Vec<Container>, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let up = all.iter().filter(|c| c.on()).count();
        let ids: Vec<String> = all.iter().map(|c| c.id.clone()).collect();
        let busy = all.iter().any(|c| self.busy.contains_key(&c.id));
        let act = |what: Act| {
            let ids = ids.clone();
            cx.listener(move |p: &mut Self, _: &ClickEvent, _, cx| {
                p.act(what, ids.clone(), cx);
                cx.stop_propagation();
            })
        };
        let (key, sel) = (name.to_string(), name.to_string());
        let button = |id: &'static str, icon: &'static str, tip: &'static str| {
            let sel = format!("{id}-{name}");
            ui::icon_button((id, ix), icon).debug_selector(move || sel).tooltip(ui::tooltip(tip))
        };
        let n = all.len();
        div()
            .id(("docker-group", ix))
            .group("docker-group")
            .debug_selector(move || format!("docker-group-{sel}"))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .h(px(26.))
            .mx(px(6.))
            .px(px(6.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()))
            .child(ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(11.)))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(name.to_string()))
            .child(div().flex_none().text_size(px(10.5)).text_color(theme::fg_muted()).child(if up == n { format!("{n}") } else { format!("{up} of {n} running") }))
            .when(!busy, |d| {
                d.child(
                    ui::hover_actions("docker-group", false, theme::bg_side())
                        .when(up < n, |d| d.child(button("docker-start-all", "play", "Start all").on_click(act(Act::Start))))
                        .when(up > 0, |d| d.child(button("docker-restart-all", "refresh", "Restart all").on_click(act(Act::Restart))).child(button("docker-stop-all", "stop", "Stop all").on_click(act(Act::Stop)))),
                )
            })
            .on_click(cx.listener(move |p, _, _, cx| {
                if !p.folded.remove(&key) {
                    p.folded.insert(key.clone());
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                p.group_menu(all.clone(), ev.position, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn render_down(&self, down: &Down, cx: &mut Context<Self>) -> AnyElement {
        if let Some(s) = &self.starting {
            return ui::empty_state("docker", format!("Starting {}…", s.name()), "It can take a minute. The containers show here once it answers.").into_any_element();
        }
        let (title, hint) = why_not(down);
        let ways = if let Down::Stopped(s) = down { s.clone() } else { Vec::new() };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .debug_selector(|| "docker-down".into())
            .child(
                ui::empty_state("docker", title, hint).child(div().flex().flex_wrap().justify_center().gap(px(6.)).pt(px(6.)).children(ways.into_iter().enumerate().map(|(i, s)| {
                    let sel = format!("docker-engine-{i}");
                    ui::button(("docker-engine", i), format!("Start {}", s.name()), None, if i == 0 { ui::Btn::Primary } else { ui::Btn::Secondary }).debug_selector(move || sel).on_click(cx.listener(move |p, _, _, cx| p.start_engine(s.clone(), cx)))
                }))),
            )
            .into_any_element()
    }
}

impl Render for DockerPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.look(window, cx);
        let typing = self.filter.read(cx).focus_handle(cx).contains_focused(window, cx);
        let menu = self.menu.as_ref().map(|m| ui::pop_menu(m, |p| &mut p.menu, window, cx));
        let several = self.engines.len() > 1;
        let engine = self.engine();
        let body = match &self.all {
            None => ui::empty_state("docker", "Asking Docker…", "").into_any_element(),
            Some(Err(down)) => self.render_down(&down.clone(), cx),
            Some(Ok(all)) if all.is_empty() => ui::empty_state("docker", "No containers", "Start one (docker run, docker compose up) and it shows here.").into_any_element(),
            Some(Ok(_)) => {
                let groups = self.groups(cx);
                let only = groups.len() == 1 && groups[0].0.is_none();
                let mut rows: Vec<AnyElement> = Vec::new();
                for (g, (name, all)) in groups.into_iter().enumerate() {
                    let open = !self.folded.contains(name.as_deref().unwrap_or_default());
                    if !only {
                        rows.push(self.render_group(g, name.as_deref().unwrap_or("Not in a project"), all.clone(), open, cx));
                    }
                    if open || only {
                        for c in all {
                            let ix = rows.len();
                            rows.push(self.render_row(ix, c, !only, cx));
                        }
                    }
                }
                if rows.is_empty() {
                    ui::empty_state("search", "Nothing found", "No container has these words.").into_any_element()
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
            .on_action(cx.listener(|p, _: &list_keys::Delete, _, cx| {
                if let Some(c) = p.selected.clone().and_then(|s| p.one(&s)) {
                    p.delete(vec![c], cx);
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
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child("Docker"))
                    .when(several, |d| {
                        d.child(
                            div()
                                .id("docker-engines")
                                .debug_selector(|| "docker-engines".into())
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .max_w(px(150.))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .text_color(theme::fg_dim())
                                .hover(|s| s.bg(theme::hover()))
                                .tooltip(ui::tooltip("Which Docker: every context the docker command knows"))
                                .on_mouse_down(MouseButton::Left, cx.listener(|p, ev: &MouseDownEvent, _, cx| p.engine_menu(ev.position, cx)))
                                .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(engine.unwrap_or_else(|| "default".into())))
                                .child(ui::small_icon("chevron-down", theme::fg_muted()).size(px(11.))),
                        )
                    })
                    .child(ui::icon_button("docker-refresh", "refresh").debug_selector(|| "docker-refresh".into()).tooltip(ui::tooltip("Refresh (r)")).on_click(cx.listener(|p, _, _, cx| {
                        p.engines.clear();
                        p.reload(cx);
                    }))),
            )
            .when(matches!(&self.all, Some(Ok(a)) if !a.is_empty()), |d| d.child(div().flex().flex_none().mx(px(12.)).mb(px(6.)).child(ui::field(self.filter.clone(), typing).flex_1())))
            .child(body)
            .children(menu)
    }
}

#[cfg(test)]
impl DockerPanel {
    pub fn show(&mut self, all: Result<Vec<Container>, Down>, cx: &mut Context<Self>) {
        self.all = Some(all);
        cx.notify();
    }
}
