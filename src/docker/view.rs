//! A container in a tab: its log as it's written, what it uses, and how it was made. The log is
//! in a terminal, so its colours, the search (⌘F) and copying work as there. Nothing runs before
//! the tab is first shown, and Docker is asked about the container only while it's on screen.

use super::panel::{AGAIN, ask_delete, dot, why_not};
use super::{Act, Container, Details, Down, Run, Usage};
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
    Details,
}

pub struct ContainerView {
    pub name: String,
    focus: FocusHandle,
    font_size: f32,
    /// As last read: gone (None), or Docker can't be read.
    now: Option<Result<Option<Container>, Down>>,
    part: Part,
    log: Option<Entity<TerminalView>>,
    /// The container the log is of: made again (compose up), it has another id.
    log_of: String,
    usage: Option<Usage>,
    details: Option<Result<Details, String>>,
    /// Hidden values clicked to be read.
    shown: HashSet<String>,
    busy: Option<Act>,
    seen: bool,
    scroll: ScrollHandle,
    _load: Option<Task<()>>,
    _usage: Option<Task<()>>,
    _tick: Option<Task<()>>,
    _log: Option<Subscription>,
}

impl EventEmitter<Request> for ContainerView {}

impl ContainerView {
    pub fn new(name: String, font_size: f32, cx: &mut Context<Self>) -> Self {
        Self { name, focus: cx.focus_handle(), font_size, now: None, part: Part::Logs, log: None, log_of: String::new(), usage: None, details: None, shown: HashSet::new(), busy: None, seen: false, scroll: ScrollHandle::new(), _load: None, _usage: None, _tick: None, _log: None }
    }

    pub fn focus_target(&self, cx: &App) -> FocusHandle {
        match &self.log {
            Some(l) if self.part == Part::Logs => l.read(cx).focus_target(cx),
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

    fn container(&self) -> Option<&Container> {
        self.now.as_ref()?.as_ref().ok()?.as_ref()
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let name = self.name.clone();
        self._load = Some(cx.spawn(async move |v, cx| {
            let now = cx.background_spawn(async move { super::list().map(|l| l.into_iter().find(|c| c.name == name)) }).await;
            v.update(cx, |v, cx| v.take(now, cx)).ok();
        }));
    }

    fn take(&mut self, now: Result<Option<Container>, Down>, cx: &mut Context<Self>) {
        let was = self.container().map(|c| (c.id.clone(), c.on()));
        self.now = Some(now);
        let Some(c) = self.container().cloned() else { return cx.notify() };
        if was != Some((c.id.clone(), c.on())) {
            self.details = None;
        }
        if !c.on() {
            self.usage = None;
        }
        let ended = self.log.as_ref().is_none_or(|l| l.read(cx).exited);
        // The first time; made again; or started again after its log had ended.
        if self.log_of != c.id || (ended && c.on() && was.is_some_and(|w| !w.1)) || self.log.is_none() {
            self.follow(&c.id, cx);
        }
        if self.part == Part::Details && self.details.is_none() {
            self.read_details(cx);
        }
        if c.on() && self._usage.is_none() && !cfg!(test) {
            let id = c.id.clone();
            self._usage = Some(cx.spawn(async move |v, cx| {
                let u = cx.background_spawn(async move { super::usage(&id) }).await;
                v.update(cx, |v, cx| {
                    v._usage = None;
                    v.usage = u.ok();
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    fn follow(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((program, args, env)) = super::log_program(id, LINES) else { return };
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let started = match crate::terminal::start_program(&program, args, env, &home) {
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
                v.reload(cx);
            }
        }));
        self.log = Some(log);
        self.log_of = id.to_string();
    }

    fn read_details(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.container().map(|c| c.id.clone()) else { return };
        cx.spawn(async move |v, cx| {
            let d = cx.background_spawn(async move { super::details(&id) }).await;
            v.update(cx, |v, cx| {
                v.details = Some(d);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// As the list does: asked again only while it's drawn.
    fn look(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.seen = window.is_window_active();
        if self._tick.is_some() || cfg!(test) {
            return;
        }
        self.reload(cx);
        self._tick = Some(cx.spawn(async move |v, cx| {
            loop {
                cx.background_executor().timer(AGAIN).await;
                let alive = v.update(cx, |v, cx| {
                    if std::mem::take(&mut v.seen) {
                        v.reload(cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    fn act(&mut self, what: Act, cx: &mut Context<Self>) {
        let Some(id) = self.container().map(|c| c.id.clone()) else { return };
        self.busy = Some(what);
        cx.notify();
        cx.spawn(async move |v, cx| {
            let how = cx.background_spawn(async move { super::act(what, &[id]) }).await;
            v.update(cx, |v, cx| {
                v.busy = None;
                if let Err(e) = how {
                    cx.emit(Request::Say(e, true));
                }
                v.reload(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let ask = ask_delete(std::slice::from_ref(&self.name), move |cx| {
            me.update(cx, |v, cx| v.act(Act::Remove, cx)).ok();
        });
        cx.emit(Request::Ask(ask));
    }

    fn show_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        self.part = part;
        if part == Part::Details && self.details.is_none() {
            self.read_details(cx);
        }
        window.focus(&self.focus_target(cx), cx);
        cx.notify();
    }

    fn render_head(&self, c: &Container, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy;
        let button = |id: &'static str, icon: &'static str, tip: &'static str| ui::icon_button(id, icon).debug_selector(move || id.into()).tooltip(ui::tooltip(tip));
        let line = super::shell_line(c);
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
                        d.when(c.run == Run::Running, |d| d.child(button("container-shell", "terminal", "A terminal in it").on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::RunInTerminal(line.clone()))))))
                            .when(c.run == Run::Stopped, |d| d.child(button("container-start", "play", "Start").on_click(cx.listener(|v, _, _, cx| v.act(Act::Start, cx)))))
                            .when(c.run == Run::Paused, |d| d.child(button("container-resume", "play", "Resume").on_click(cx.listener(|v, _, _, cx| v.act(Act::Unpause, cx)))))
                            .when(c.on(), |d| d.child(button("container-restart", "refresh", "Restart").on_click(cx.listener(|v, _, _, cx| v.act(Act::Restart, cx)))).child(button("container-stop", "stop", "Stop").on_click(cx.listener(|v, _, _, cx| v.act(Act::Stop, cx)))))
                            .child(button("container-delete", "trash", "Delete…").on_click(cx.listener(|v, _, _, cx| v.delete(cx))))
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
                    .children(self.usage.as_ref().filter(|_| c.on()).map(|u| small(format!("CPU {}", u.cpu)).tooltip_text("Of one core")))
                    .children(self.usage.as_ref().filter(|_| c.on()).map(|u| small(format!("Memory {}", u.memory)))),
            )
            .child(
                ui::segmented().pt(px(3.)).children([(Part::Logs, "container-logs", "Logs"), (Part::Details, "container-details", "Details")].map(|(p, id, label)| {
                    div().w(px(76.)).child(ui::segment(id, label, self.part == p).debug_selector(move || id.into()).on_click(cx.listener(move |v, _, w, cx| v.show_part(p, w, cx))))
                })),
            )
    }

    fn render_details(&self, cx: &mut Context<Self>) -> AnyElement {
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
        if !d.networks.is_empty() {
            out = out.child(row("Networks".into(), text(&d.networks.join(", "))));
        }
        if let Some(c) = self.container() {
            out = out.child(row("Id".into(), text(&c.id[..c.id.len().min(12)])));
            if !c.ports.is_empty() {
                out = out.child(title("Ports")).children(c.ports.iter().map(|p| row(format!("localhost:{}", p.host), text(&p.inside))));
            }
        }
        if !d.mounts.is_empty() {
            out = out.child(title("Volumes and folders")).children(d.mounts.iter().map(|(from, to)| row(to.clone(), text(from))));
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

/// A tooltip on what isn't a button.
trait Tip {
    fn tooltip_text(self, text: &'static str) -> Stateful<Div>;
}

impl Tip for Div {
    fn tooltip_text(self, text: &'static str) -> Stateful<Div> {
        self.id(text).tooltip(ui::tooltip(text))
    }
}

impl Render for ContainerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.look(window, cx);
        let body = match &self.now {
            None => ui::empty_state("docker", "Asking Docker…", "").into_any_element(),
            Some(Err(d)) => {
                let (title, hint) = why_not(d);
                ui::empty_state("docker", title, hint).into_any_element()
            }
            Some(Ok(None)) => ui::empty_state("docker", format!("{} isn't there any more", self.name), "When a container by this name is made again, its log shows here.").into_any_element(),
            Some(Ok(Some(c))) => {
                let c = c.clone();
                let part = match (self.part, &self.log) {
                    (Part::Details, _) => self.render_details(cx),
                    (Part::Logs, Some(l)) => div().flex_1().min_h_0().size_full().child(l.clone()).into_any_element(),
                    (Part::Logs, None) => ui::empty_state("docker", "Reading the log…", "").into_any_element(),
                };
                div().flex().flex_col().size_full().child(self.render_head(&c, cx)).child(div().flex().flex_col().flex_1().min_h_0().child(part)).into_any_element()
            }
        };
        div().key_context("Container").track_focus(&self.focus).flex().flex_col().size_full().text_size(px(12.)).child(body)
    }
}

// (By the test with a `docker` of its own, a shell script: not on Windows.)
#[cfg(all(test, unix))]
impl ContainerView {
    pub fn show(&mut self, now: Result<Option<Container>, Down>, cx: &mut Context<Self>) {
        self.take(now, cx);
    }
}
