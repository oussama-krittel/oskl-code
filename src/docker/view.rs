//! A container in a tab: its log as it's written, what it uses over time, its files, and how it
//! was made. The log is in a terminal, so its colours, the search (⌘F) and copying work as there.
//! Nothing runs before the tab is first shown, and only while it's on screen.

use super::browse::{Files, Place};
use super::parts::{self, ask_delete, dot};
use super::store::{Point, State, Store, Usage, Want};
use super::{Container, Details, Open, Run};
use crate::request::Request;
use crate::terminal::{TerminalEvent, TerminalView};
use crate::theme;
use crate::ui::{self, px};
use gpui::prelude::*;
use gpui::*;
use std::collections::HashSet;

/// How much of the log written before is read.
const LINES: usize = 2000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Logs,
    Stats,
    Files,
    Details,
}

pub struct ContainerView {
    pub name: String,
    store: Entity<Store>,
    focus: FocusHandle,
    font_size: f32,
    part: Part,
    log: Option<Entity<TerminalView>>,
    /// The container the log is of (made again by Compose, it has another id), and whether it ran.
    log_of: (String, bool),
    files: Option<Entity<Files>>,
    details: Option<Result<Details, String>>,
    /// Hidden values clicked to be read.
    shown: HashSet<String>,
    scroll: ScrollHandle,
    _subs: Vec<Subscription>,
    _log: Option<Subscription>,
}

impl EventEmitter<Request> for ContainerView {}

impl ContainerView {
    pub fn new(name: String, font_size: f32, cx: &mut Context<Self>) -> Self {
        let store = Store::global(cx);
        let subs = vec![cx.observe(&store, |v, _, cx| v.look(cx))];
        Self { name, store, focus: cx.focus_handle(), font_size, part: Part::Logs, log: None, log_of: Default::default(), files: None, details: None, shown: HashSet::new(), scroll: ScrollHandle::new(), _subs: subs, _log: None }
    }

    pub fn focus_target(&self, cx: &App) -> FocusHandle {
        match (self.part, &self.log, &self.files) {
            (Part::Logs, Some(l), _) => l.read(cx).focus_target(cx),
            (Part::Files, _, Some(f)) => f.read(cx).focus_target(),
            _ => self.focus.clone(),
        }
    }

    /// What ⌘F searches.
    pub fn log(&self) -> Option<Entity<TerminalView>> {
        self.log.clone().filter(|_| self.part == Part::Logs)
    }

    pub fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.font_size = size;
        if let Some(l) = &self.log {
            l.update(cx, |l, cx| {
                l.font_size = size;
                cx.notify();
            });
        }
        cx.notify();
    }

    fn container(&self, cx: &App) -> Option<Container> {
        self.store.read(cx).one(&self.name).cloned()
    }

    /// The store was read: the container may be another, or have started or stopped.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.container(cx) else { return cx.notify() };
        let now = (c.id.clone(), c.on());
        if self.log.is_some() && self.log_of != now {
            self.details = None;
            // Its log goes on by itself while it runs; ended, it's read again once it has started.
            if self.log_of.0 != now.0 || now.1 {
                self.log = None;
            }
            self.log_of = now;
            if let Some(f) = &self.files {
                f.update(cx, |f, cx| f.moved(Place::Container(c.id.clone(), c.name.clone(), c.run == Run::Running), cx));
            }
        }
        cx.notify();
    }

    fn follow(&mut self, c: &Container, cx: &mut Context<Self>) {
        let Some((program, args)) = self.store.read(cx).engine.as_ref().and_then(|e| super::log_program(e, &c.id, LINES)) else { return };
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let started = match crate::terminal::start_program(&program, args, Vec::new(), &home) {
            Ok(s) => s,
            Err(e) => return cx.emit(Request::Say(format!("The log couldn't be read: {e}"), true)),
        };
        let font = self.font_size;
        let log = cx.new(|cx| {
            let mut t = TerminalView::new(started, home, font, cx);
            t.read_only = true;
            t
        });
        self._log = Some(cx.subscribe(&log, |v, _, ev: &TerminalEvent, cx| {
            if let TerminalEvent::Exited = ev {
                v.store.update(cx, |s, cx| s.refresh(cx));
            }
        }));
        self.log = Some(log);
        self.log_of = (c.id.clone(), c.on());
    }

    fn read_details(&mut self, c: &Container, cx: &mut Context<Self>) {
        let Some(engine) = self.store.read(cx).engine.clone() else { return };
        let id = c.id.clone();
        self.details = None;
        cx.spawn(async move |v, cx| {
            let d = cx.background_spawn(async move { super::details(&engine, &id) }).await;
            v.update(cx, |v, cx| {
                v.details = Some(d.map_err(|e| e.say()));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn show_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        self.part = part;
        if let Some(c) = self.container(cx) {
            if part == Part::Details && self.details.is_none() {
                self.read_details(&c, cx);
            }
            if part == Part::Files && self.files.is_none() {
                let store = self.store.clone();
                let f = cx.new(|cx| Files::new(Place::Container(c.id.clone(), c.name.clone(), c.run == Run::Running), store, cx));
                self._subs.push(cx.subscribe(&f, |_, _, r: &Request, cx| match r {
                    Request::OpenCopy(p) => cx.emit(Request::OpenCopy(p.clone())),
                    Request::Say(t, err) => cx.emit(Request::Say(t.clone(), *err)),
                    _ => {}
                }));
                self.files = Some(f);
            }
        }
        window.focus(&self.focus_target(cx), cx);
        cx.notify();
    }

    fn render_head(&self, c: &Container, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let busy = s.busy.get(&c.id).copied();
        let used = parts::use_now(s, c);
        let limit = s.usage.get(&c.id).map_or(0, |u| u.limit);
        let line = s.engine.as_ref().map(|e| super::shell_line(e, c));
        let small = |t: String| div().flex_none().whitespace_nowrap().text_size(px(11.)).text_color(theme::fg_dim()).child(t);
        let ports: Vec<_> = c
            .ports
            .iter()
            .enumerate()
            .map(|(i, p)| match p.url().filter(|_| c.on()) {
                Some(url) => ui::link(("container-port", i), format!("localhost:{}", p.host)).text_size(px(11.)).on_click(move |_, _, cx| cx.open_url(&url)).into_any_element(),
                None => small(format!(":{} → {}", p.host, p.inside)).into_any_element(),
            })
            .collect();
        let (store, one) = (self.store.clone(), c.clone());
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .px(px(14.))
            .pt(px(9.))
            .pb(px(7.))
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(dot(c, busy.is_some()))
                    .child(div().flex_none().whitespace_nowrap().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(c.name.clone()))
                    .child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg_muted()).child(c.image.clone()))
                    .when(busy.is_none(), |d| {
                        d.when_some(line.filter(|_| c.run == Run::Running), |d, line| d.child(ui::icon_button("container-shell", "terminal").debug_selector(|| "container-shell".into()).tooltip(ui::tooltip("A terminal in it")).on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::RunInTerminal(line.clone()))))))
                            .children(parts::container_buttons(&self.store, c, "container", 0))
                            .child(ui::icon_button("container-delete", "trash").debug_selector(|| "container-delete".into()).tooltip(ui::tooltip("Delete…")).on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::Ask(ask_delete(&store, vec![one.clone()]))))))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(14.))
                    .gap_y(px(2.))
                    .child(small(busy.map_or_else(|| c.status.clone(), |b| b.doing().into())).when(c.ill(), |d| d.text_color(theme::danger())))
                    .children(ports)
                    .children(c.project.clone().map(|p| {
                        let open = Open::Project(p.clone());
                        ui::link("container-project", p).text_size(px(11.)).tooltip(ui::tooltip("Its Compose project")).on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::OpenDocker(open.clone()))))
                    }))
                    .children(used.map(|p| small(format!("CPU {}", parts::percent(p.cpu)))))
                    .children(used.map(|p| small(format!("Memory {}{}", super::memory(p.memory), if limit > 0 { format!(" of {}", super::memory(limit)) } else { String::new() })))),
            )
            .child(
                ui::segmented().pt(px(3.)).children([(Part::Logs, "container-logs", "Logs"), (Part::Stats, "container-stats", "Stats"), (Part::Files, "container-files", "Files"), (Part::Details, "container-details", "Details")].map(|(p, id, label)| {
                    div().w(px(76.)).child(ui::segment(id, label, self.part == p).debug_selector(move || id.into()).on_click(cx.listener(move |v, _, w, cx| v.show_part(p, w, cx))))
                })),
            )
    }

    fn render_stats(&self, c: &Container, cx: &App) -> AnyElement {
        let s = self.store.read(cx);
        if !c.on() {
            return ui::empty_state("graph", "It isn't running", "Its CPU, memory, network and disk show here while it does.").into_any_element();
        }
        let Some(u) = s.usage.get(&c.id).filter(|u| !u.points.is_empty()) else { return ui::empty_state("graph", "Counting…", "").into_any_element() };
        let now = u.now().unwrap_or_default();
        let get = |f: fn(&Point) -> f64, u: &Usage| u.points.iter().map(f).collect::<Vec<_>>();
        let card = |title: &'static str, said: Vec<(String, Hsla)>, lines: Vec<AnyElement>| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .flex_1()
                .min_w(px(260.))
                .h(px(168.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme::border())
                .bg(theme::bg_card())
                .child(div().flex().items_center().gap(px(10.)).child(div().flex_1().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(title)).children(said.into_iter().map(|(t, c)| div().flex_none().text_color(c).child(t))))
                .child(div().relative().flex_1().min_h_0().children(lines.into_iter().map(|l| div().absolute().inset_0().child(l))))
        };
        let (one, two) = (theme::accent_text(), theme::warning());
        let cores = s.info.cores.max(1) as f64;
        let row = || div().flex().flex_wrap().gap(px(12.));
        div()
            .id("container-stats-page")
            .debug_selector(|| "container-stats-page".into())
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .gap(px(12.))
            .p(px(14.))
            .child(
                row()
                    .child(card("CPU", vec![(format!("{} of {} cores", parts::percent(now.cpu), s.info.cores.max(1)), one)], vec![parts::chart(get(|p| p.cpu, u), Some((cores * 100.).min(100.)), one).into_any_element()]))
                    .child(card("Memory", vec![(super::memory(now.memory), one)], vec![parts::chart(get(|p| p.memory as f64, u), None, one).into_any_element()])),
            )
            .child(
                row()
                    .child(card("Network", vec![(format!("↓ {}", parts::speed(now.received)), one), (format!("↑ {}", parts::speed(now.sent)), two)], vec![parts::chart(get(|p| p.received, u), Some(top(u, |p| p.received.max(p.sent))), one).into_any_element(), parts::chart(get(|p| p.sent, u), Some(top(u, |p| p.received.max(p.sent))), two).into_any_element()]))
                    .child(card("Disk", vec![(format!("read {}", parts::speed(now.read)), one), (format!("written {}", parts::speed(now.written)), two)], vec![parts::chart(get(|p| p.read, u), Some(top(u, |p| p.read.max(p.written))), one).into_any_element(), parts::chart(get(|p| p.written, u), Some(top(u, |p| p.read.max(p.written))), two).into_any_element()])),
            )
            .child(div().text_size(px(11.)).text_color(theme::fg_muted()).child("The last five minutes, while this is on screen. 100% of CPU is one core."))
            .into_any_element()
    }

    fn render_details(&self, c: &Container, cx: &mut Context<Self>) -> AnyElement {
        let d = match &self.details {
            None => return ui::empty_state("docker", "Reading…", "").into_any_element(),
            Some(Err(e)) => return ui::empty_state("docker", "Its details couldn't be read", e.clone()).into_any_element(),
            Some(Ok(d)) => d,
        };
        let title = |t: &'static str| div().pt(px(14.)).pb(px(4.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_muted()).child(t);
        let row = |k: String, v: AnyElement| div().flex().gap(px(12.)).py(px(2.)).child(div().flex_none().w(px(190.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg_dim()).child(k)).child(div().flex_1().min_w_0().text_color(theme::fg()).child(v));
        let text = |v: &str| div().child(v.to_string()).into_any_element();
        let mut out = div().flex().flex_col().px(px(14.)).pb(px(30.));
        if let Some(h) = &d.health {
            out = out.child(title("Health check")).child(div().text_color(theme::danger()).child(if h.is_empty() { "It fails, and says nothing.".to_string() } else { h.clone() }));
        }
        out = out.child(title("Container"));
        for (k, v) in [("Command", &d.command), ("Created", &d.created), ("Started", &d.started), ("Restarts by itself", &d.restart)] {
            if !v.is_empty() {
                out = out.child(row(k.into(), text(v)));
            }
        }
        out = out.child(row("Id".into(), text(super::short(&c.id))));
        if !c.networks.is_empty() {
            out = out.child(title("Networks")).children(c.networks.iter().map(|(n, ip)| row(n.clone(), text(if ip.is_empty() { "no address while it's stopped" } else { ip }))));
        }
        if !c.ports.is_empty() {
            out = out.child(title("Ports")).children(c.ports.iter().map(|p| row(format!("localhost:{}", p.host), text(&p.inside))));
        }
        if !d.mounts.is_empty() {
            let volumes = &c.volumes;
            out = out.child(title("Volumes and folders")).children(d.mounts.iter().enumerate().map(|(i, (from, to))| {
                if !volumes.contains(from) {
                    return row(to.clone(), text(from));
                }
                let open = Open::Volume(from.clone());
                row(to.clone(), div().flex().child(ui::link(("container-volume", i), from.clone()).tooltip(ui::tooltip("Look into this volume")).on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::OpenDocker(open.clone()))))).into_any_element())
            }));
        }
        if !d.env.is_empty() {
            out = out.child(title("Variables")).children(d.env.iter().enumerate().map(|(i, (k, v))| {
                if !super::is_secret(k) || v.is_empty() || self.shown.contains(k) {
                    return row(k.clone(), text(v));
                }
                let key = k.clone();
                row(k.clone(), div().id(("container-env", i)).debug_selector(move || format!("container-env-{i}")).cursor_pointer().text_color(theme::fg_muted()).tooltip(ui::tooltip("Hidden: click to read it")).child("••••••••").on_click(cx.listener(move |v, _, _, cx| {
                    v.shown.insert(key.clone());
                    cx.notify();
                })).into_any_element())
            }));
        }
        ui::scrolled(div().id("container-details-list").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(out), &self.scroll).into_any_element()
    }
}

/// The highest of both lines of a chart, so that they stand for the same.
fn top(u: &Usage, f: fn(&Point) -> f64) -> f64 {
    u.points.iter().map(f).fold(1000., f64::max)
}

impl Render for ContainerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = window.is_window_active();
        let c = self.container(cx);
        self.store.update(cx, |s, cx| {
            s.want(Want::Containers, active, cx);
            if let Some(c) = &c {
                s.want_usage(&c.id, active);
            }
        });
        let body = match c {
            _ if self.store.read(cx).state != State::Up => parts::instead(&self.store, cx).unwrap_or_else(|| div().into_any_element()),
            None => ui::empty_state("docker", format!("{} isn't there any more", self.name), "When a container by this name is made again, its log shows here.").into_any_element(),
            Some(c) => {
                if self.part == Part::Logs && self.log.is_none() {
                    self.follow(&c, cx);
                }
                if self.part == Part::Details && self.details.is_none() && !super::off_stage() {
                    self.read_details(&c, cx);
                }
                let part = match self.part {
                    Part::Details => self.render_details(&c, cx),
                    Part::Stats => self.render_stats(&c, cx),
                    Part::Files => self.files.clone().map_or_else(|| div().into_any_element(), |f| f.into_any_element()),
                    Part::Logs => match &self.log {
                        Some(l) => div().flex_1().min_h_0().size_full().child(l.clone()).into_any_element(),
                        None => ui::empty_state("docker", "The docker command isn't here", "The log is read with it. Install it, then open this again.").into_any_element(),
                    },
                };
                div().flex().flex_col().size_full().child(self.render_head(&c, cx)).child(div().flex().flex_col().flex_1().min_h_0().child(part)).into_any_element()
            }
        };
        div().key_context("Container").track_focus(&self.focus).flex().flex_col().size_full().text_size(px(12.)).child(body)
    }
}
