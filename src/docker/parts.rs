//! Pieces the Docker views share: a container's dot and menu, small charts, what shows when
//! Docker is off, and the questions before something is deleted.

use super::store::{Point, State, Store};
use super::{Act, Container, Down, Image, Network, Open, Run, Volume, board::Section};
use crate::dialog::Ask;
use crate::request::Request;
use crate::theme;
use crate::ui::{self, PopItem, pop_danger, pop_item, px};
use gpui::prelude::*;
use gpui::*;
use std::rc::Rc;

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

/// A question before something that can't be taken back.
pub fn ask(title: String, detail: String, button: &str, yes: impl Fn(&mut App) + 'static) -> Ask {
    Ask { title, detail, buttons: vec![button.into()], danger: true, cancel_default: true, cancel_label: None, output: None, on_answer: Rc::new(move |_, _, cx| yes(cx)) }
}

/// The question before containers are deleted.
pub fn ask_delete(store: &Entity<Store>, of: Vec<Container>) -> Ask {
    let (ids, names): (Vec<String>, Vec<String>) = of.into_iter().map(|c| (c.id, c.name)).unzip();
    let one = names.len() == 1;
    let store = store.clone();
    ask(
        if one { format!("Delete the container {}?", names[0]) } else { format!("Delete these {} containers?", names.len()) },
        format!("{}Running ones are stopped first. What was written inside {} is lost. Volumes and images stay.", if one { String::new() } else { names.join(", ") + "\n\n" }, if one { "it" } else { "them" }),
        "Delete",
        move |cx| store.update(cx, |s, cx| s.act(Act::Remove, ids.clone(), cx)),
    )
}

pub fn ask_volume(store: &Entity<Store>, name: String, users: usize) -> Ask {
    let (store, label) = (store.clone(), name.chars().take(40).collect::<String>());
    ask(format!("Delete the volume {label}?"), if users > 0 { "Its containers still use it, so Docker will refuse: delete them first.".into() } else { "Everything in it is lost for good: a database's data, for example.".into() }, "Delete", move |cx| store.update(cx, |s, cx| s.remove_volume(name.clone(), cx)))
}

/// Stops the engine: at once when nothing runs in it, else after saying what stops with it.
pub fn stop_engine<V: EventEmitter<Request> + 'static>(store: &Entity<Store>, cx: &mut Context<V>) {
    let s = store.read(cx);
    let Some(name) = s.stopper.as_ref().map(|w| w.name.clone()) else { return };
    let on: Vec<String> = s.containers.iter().filter(|c| c.on()).map(|c| c.name.clone()).collect();
    if on.is_empty() {
        return store.update(cx, |s, cx| s.stop_engine(cx));
    }
    let (n, more) = (on.len(), on.len().saturating_sub(10));
    let names = on.iter().take(10).cloned().collect::<Vec<_>>().join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() };
    let store = store.clone();
    cx.emit(Request::Ask(ask(
        format!("Stop {name}?"),
        format!("{} still running and will stop too:\n\n{names}\n\nNothing is deleted: they can be started again.", if n == 1 { "A container is".to_string() } else { format!("{n} containers are") }),
        "Stop",
        move |cx| store.update(cx, |s, cx| s.stop_engine(cx)),
    )));
}

/// What is wrong, and how to put it right.
pub fn why_not(down: &Down) -> (&'static str, String) {
    match down {
        Down::Missing => ("Docker isn't installed", "Install Docker Desktop, Colima, OrbStack or Docker Engine, then refresh.".into()),
        Down::Stopped(s) if s.is_empty() => ("Docker isn't running", if cfg!(target_os = "linux") { "Start it (sudo systemctl start docker), and everything shows here.".into() } else { "Start it, and everything shows here.".into() }),
        Down::Stopped(_) => ("Docker isn't running", "Start it, and everything shows here.".into()),
        Down::NotAllowed => ("Docker refused this user", "Add yourself to its group (sudo usermod -aG docker $USER), then sign out and in again.".into()),
        Down::Other(e) => ("Docker answered with an error", e.clone()),
    }
}

/// Instead of a list: Docker isn't asked yet, or is off. None: it's up.
pub fn instead(store: &Entity<Store>, cx: &App) -> Option<AnyElement> {
    let s = store.read(cx);
    if let Some(e) = &s.starting {
        return Some(ui::empty_state("docker", format!("Starting {}…", e.name()), "It can take a minute. Everything shows here once it answers.").into_any_element());
    }
    if let Some(name) = &s.stopping {
        return Some(ui::empty_state("docker", format!("Stopping {name}…"), "What runs in it is stopped first.").into_any_element());
    }
    let down = match &s.state {
        State::Up => return None,
        State::Asking => return Some(ui::empty_state("docker", "Asking Docker…", "").into_any_element()),
        State::Down(d) => d.clone(),
    };
    let (title, hint) = why_not(&down);
    let ways = if let Down::Stopped(s) = down { s } else { Vec::new() };
    Some(
        div()
            .flex_1()
            .flex()
            .flex_col()
            .debug_selector(|| "docker-down".into())
            .child(ui::empty_state("docker", title, hint).child(div().flex().flex_wrap().justify_center().gap(px(6.)).pt(px(6.)).children(ways.into_iter().enumerate().map(|(i, way)| {
                let (sel, store) = (format!("docker-engine-{i}"), store.clone());
                ui::button(("docker-engine", i), format!("Start {}", way.name()), None, if i == 0 { ui::Btn::Primary } else { ui::Btn::Secondary }).debug_selector(move || sel).on_click(move |_, _, cx| store.update(cx, |s, cx| s.start_engine(way.clone(), cx)))
            }))))
            .into_any_element(),
    )
}

/// What can be done to a container, for its right-click menu.
pub fn container_items<V: EventEmitter<Request> + 'static>(store: &Entity<Store>, c: &Container, cx: &App) -> Vec<Option<PopItem<V>>> {
    let ids = vec![c.id.clone()];
    let doing = |label: &'static str, what: Act| {
        let (store, ids) = (store.clone(), ids.clone());
        pop_item(label, "", move |_: &mut V, _, cx| store.update(cx, |s, cx| s.act(what, ids.clone(), cx)))
    };
    let open = |label: &'static str, what: Open| pop_item(label, "", move |_: &mut V, _, cx| cx.emit(Request::OpenDocker(what.clone())));
    let mut items = vec![open("Logs", Open::Container(c.name.clone()))];
    if let Some(line) = store.read(cx).engine.as_ref().filter(|_| c.run == Run::Running).map(|e| super::shell_line(e, c)) {
        items.push(pop_item("Terminal", "", move |_: &mut V, _, cx| cx.emit(Request::RunInTerminal(line.clone()))));
    }
    for p in &c.ports {
        if let Some(url) = p.url().filter(|_| c.on()) {
            items.push(pop_item(format!("Open localhost:{}", p.host), "", move |_: &mut V, _, cx| cx.open_url(&url)));
        }
    }
    if let Some(p) = &c.project {
        items.push(open("Its project", Open::Project(p.clone())));
    }
    items.push(None);
    match c.run {
        Run::Stopped => items.push(doing("Start", Act::Start)),
        Run::Paused => items.extend([doing("Resume", Act::Unpause), doing("Stop", Act::Stop)]),
        _ => items.extend([doing("Stop", Act::Stop), doing("Restart", Act::Restart), doing("Pause", Act::Pause)]),
    }
    items.push(None);
    let (name, id) = (c.name.clone(), super::short(&c.id).to_string());
    items.push(pop_item("Copy the name", "", move |_: &mut V, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(name.clone()))));
    items.push(pop_item("Copy the id", "", move |_: &mut V, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))));
    items.push(None);
    let (store, c) = (store.clone(), c.clone());
    items.push(pop_danger("Delete…", move |_: &mut V, _, cx| cx.emit(Request::Ask(ask_delete(&store, vec![c.clone()])))));
    items
}

/// Start, stop, restart: the ones that make sense now. `n` tells the rows apart.
pub fn container_buttons(store: &Entity<Store>, c: &Container, place: &'static str, n: usize) -> Vec<Stateful<Div>> {
    let button = |id: &'static str, icon: &'static str, tip: &'static str, what: Act| {
        let (sel, ids, store) = (format!("{place}-{id}-{}", c.name), vec![c.id.clone()], store.clone());
        ui::icon_button(SharedString::from(format!("{place}-{id}-{n}")), icon).debug_selector(move || sel).tooltip(ui::tooltip(tip)).on_click(move |_, _, cx| {
            store.update(cx, |s, cx| s.act(what, ids.clone(), cx));
            cx.stop_propagation();
        })
    };
    match c.run {
        Run::Stopped => vec![button("start", "play", "Start", Act::Start)],
        Run::Paused => vec![button("resume", "play", "Resume", Act::Unpause), button("stop", "stop", "Stop", Act::Stop)],
        _ => vec![button("restart", "refresh", "Restart", Act::Restart), button("stop", "stop", "Stop", Act::Stop)],
    }
}

/// "in use by web, db", for an image or a volume.
pub fn users(all: &[&Container]) -> String {
    match all {
        [] => "Not used".into(),
        [one] => one.name.clone(),
        [one, two] => format!("{}, {}", one.name, two.name),
        [one, rest @ ..] => format!("{} and {} more", one.name, rest.len()),
    }
}

/// A line of the last minutes (what the store keeps: five), filled under. `top`: what the height stands for (None: a
/// little over the highest there is).
pub fn chart(values: Vec<f64>, top: Option<f64>, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            // A minute at first, and up to all that is kept as it comes in.
            let n = values.len().max(30);
            let highest = values.iter().copied().fold(0., f64::max);
            let most = top.unwrap_or(highest * 1.3).max(highest).max(1e-9);
            let (w, h) = (b.size.width / gpui::px(1.), b.size.height / gpui::px(1.) - 2.);
            // The newest at the right: it grows in from there.
            let at = |i: usize, v: f64| point(b.left() + gpui::px(w * (1. - (values.len() - 1 - i) as f32 / (n - 1) as f32)), b.top() + gpui::px(1. + h * (1. - (v / most) as f32)));
            if values.len() < 2 {
                return;
            }
            let mut fill = PathBuilder::fill();
            fill.move_to(point(at(0, 0.).x, b.bottom()));
            let mut line = PathBuilder::stroke(gpui::px(1.5));
            line.move_to(at(0, values[0]));
            for (i, v) in values.iter().enumerate() {
                let p = at(i, *v);
                fill.line_to(p);
                if i > 0 {
                    line.line_to(p);
                }
            }
            fill.line_to(point(b.right(), b.bottom()));
            fill.close();
            if let Ok(p) = fill.build() {
                window.paint_path(p, color.opacity(0.14));
            }
            if let Ok(p) = line.build() {
                window.paint_path(p, color);
            }
        },
    )
    .size_full()
}

/// `1.2 MB/s`.
pub fn speed(n: f64) -> String {
    format!("{}/s", super::size(n as u64))
}

/// `3.4%`: of one core, as Docker says it.
pub fn percent(p: f64) -> String {
    if p < 10. { format!("{p:.1}%") } else { format!("{p:.0}%") }
}

/// What a container uses now, in a few letters; nothing before it's counted twice.
pub fn use_now(store: &Store, c: &Container) -> Option<Point> {
    store.usage.get(&c.id).filter(|_| c.on()).and_then(|u| u.now())
}

/// The sections' names, wherever they're listed.
pub const SECTIONS: [(Section, &str, &str); 4] = [(Section::Containers, "Containers", "docker"), (Section::Images, "Images", "box"), (Section::Volumes, "Volumes", "database"), (Section::Networks, "Networks", "globe")];

/// What can be done to an image.
pub fn image_items<V: EventEmitter<Request> + 'static>(store: &Entity<Store>, i: &Image, used: usize) -> Vec<Option<PopItem<V>>> {
    let (name, name2, id) = (i.name(), i.name(), super::short(&i.id).to_string());
    let (store, i) = (store.clone(), i.clone());
    vec![
        pop_item("Run…", "", move |_: &mut V, _, cx| cx.emit(Request::OpenDocker(Open::Run(name.clone())))),
        None,
        pop_item("Copy the name", "", move |_: &mut V, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(name2.clone()))),
        pop_item("Copy the id", "", move |_: &mut V, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))),
        None,
        pop_danger("Delete…", move |_: &mut V, _, cx| cx.emit(Request::Ask(ask_image(&store, i.clone(), used)))),
    ]
}

pub fn ask_image(store: &Entity<Store>, i: Image, users: usize) -> Ask {
    let store = store.clone();
    ask(format!("Delete the image {}?", i.name()), if users > 0 { "Containers are made from it, so Docker will refuse: delete them first.".into() } else { "It's downloaded or built again when it's needed.".into() }, "Delete", move |cx| store.update(cx, |s, cx| s.remove_images(vec![i.clone()], cx)))
}

pub fn volume_items<V: EventEmitter<Request> + 'static>(store: &Entity<Store>, v: &Volume, used: usize) -> Vec<Option<PopItem<V>>> {
    let (name, name2, name3) = (v.name.clone(), v.name.clone(), v.name.clone());
    let store = store.clone();
    vec![
        pop_item("Look into it", "", move |_: &mut V, _, cx| cx.emit(Request::OpenDocker(Open::Volume(name.clone())))),
        pop_item("Copy the name", "", move |_: &mut V, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(name2.clone()))),
        None,
        pop_danger("Delete…", move |_: &mut V, _, cx| cx.emit(Request::Ask(ask_volume(&store, name3.clone(), used)))),
    ]
}

pub fn network_items<V: EventEmitter<Request> + 'static>(store: &Entity<Store>, n: &Network) -> Vec<Option<PopItem<V>>> {
    let name = n.name.clone();
    let mut items = vec![pop_item("Copy the name", "", move |_: &mut V, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(name.clone())))];
    if !n.built_in() {
        let (store, n) = (store.clone(), n.clone());
        items.push(None);
        items.push(pop_danger("Delete…", move |_: &mut V, _, cx| cx.emit(Request::Ask(ask_network(&store, n.clone())))));
    }
    items
}

pub fn ask_network(store: &Entity<Store>, n: Network) -> Ask {
    let store = store.clone();
    ask(format!("Delete the network {}?", n.name), "Containers that are on it keep Docker from deleting it. Compose makes its own again.".into(), "Delete", move |cx| store.update(cx, |s, cx| s.remove_network(n.id.clone(), cx)))
}

/// All of a project at once.
pub fn project_items<V: EventEmitter<Request> + 'static>(store: &Entity<Store>, name: &str, all: &[Container]) -> Vec<Option<PopItem<V>>> {
    let ids: Vec<String> = all.iter().map(|c| c.id.clone()).collect();
    let doing = |label: &'static str, what: Act| {
        let (store, ids) = (store.clone(), ids.clone());
        pop_item(label, "", move |_: &mut V, _, cx| store.update(cx, |s, cx| s.act(what, ids.clone(), cx)))
    };
    let (open, all, store2) = (Open::Project(name.to_string()), all.to_vec(), store.clone());
    vec![
        pop_item("Open", "", move |_: &mut V, _, cx| cx.emit(Request::OpenDocker(open.clone()))),
        None,
        doing("Start all", Act::Start),
        doing("Stop all", Act::Stop),
        doing("Restart all", Act::Restart),
        None,
        pop_danger("Delete all…", move |_: &mut V, _, cx| cx.emit(Request::Ask(ask_delete(&store2, all.clone())))),
    ]
}

/// The same as buttons on its row.
pub fn project_buttons(store: &Entity<Store>, name: &str, all: &[Container], place: &'static str, n: usize) -> Vec<Stateful<Div>> {
    let up = all.iter().filter(|c| c.on()).count();
    let ids: Vec<String> = all.iter().map(|c| c.id.clone()).collect();
    let button = |id: &'static str, icon: &'static str, tip: &'static str, what: Act| {
        let (sel, ids, store) = (format!("{place}-{id}-all-{name}"), ids.clone(), store.clone());
        ui::icon_button(SharedString::from(format!("{place}-{id}-all-{n}")), icon).debug_selector(move || sel).tooltip(ui::tooltip(tip)).on_click(move |_, _, cx| {
            store.update(cx, |s, cx| s.act(what, ids.clone(), cx));
            cx.stop_propagation();
        })
    };
    let mut out = Vec::new();
    if up < all.len() {
        out.push(button("start", "play", "Start all", Act::Start));
    }
    if up > 0 {
        out.push(button("restart", "refresh", "Restart all", Act::Restart));
        out.push(button("stop", "stop", "Stop all", Act::Stop));
    }
    out
}

/// The words typed in a filter, small.
pub fn words(filter: &Entity<crate::editor::Editor>, cx: &App) -> Vec<String> {
    filter.read(cx).text().to_lowercase().split_whitespace().map(String::from).collect()
}

/// Whether a container has all the words, in its project, name, image or ports.
pub fn has(c: &Container, words: &[String]) -> bool {
    let hay = format!("{} {} {} {}", c.project.as_deref().unwrap_or_default(), c.name, c.image, c.ports.iter().map(|p| p.host.as_str()).collect::<Vec<_>>().join(" ")).to_lowercase();
    words.iter().all(|w| hay.contains(w))
}
