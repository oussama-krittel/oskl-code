//! A Compose project in a tab: its services beside everything they write together, and what
//! Compose does to it: start, build again, update, take down. What it says while it does is
//! where the log was, and the log comes back after.

use super::compose::{self, Do, Project};
use super::parts::{self, ask, dot};
use super::store::{State, Store, Want};
use super::{Act, Container, Open, Run};
use crate::request::Request;
use crate::terminal::{TerminalEvent, TerminalView};
use crate::theme;
use crate::ui::{self, PopMenu, px};
use gpui::prelude::*;
use gpui::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct ProjectView {
    pub name: String,
    /// The file it was opened from, when it has no containers that tell of one.
    pub file: Option<PathBuf>,
    store: Entity<Store>,
    focus: FocusHandle,
    font_size: f32,
    out: Option<Entity<TerminalView>>,
    /// What the output is of.
    doing: Do,
    ended: bool,
    /// The containers the log is of: with others, it's read again.
    log_of: Vec<String>,
    /// Its files and the services they name, as last read: not at every frame.
    known: Option<(Instant, Project, Vec<String>)>,
    /// How Compose is run, once looked for (None in it: it isn't installed), and what waits for that.
    tool: Option<Option<&'static compose::Tool>>,
    next: Option<Do>,
    /// Compose isn't installed.
    without: bool,
    menu: Option<PopMenu<Self>>,
    _sub: Subscription,
    _out: Option<Subscription>,
}

impl EventEmitter<Request> for ProjectView {}

impl ProjectView {
    pub fn new(name: String, file: Option<PathBuf>, font_size: f32, cx: &mut Context<Self>) -> Self {
        let store = Store::global(cx);
        let sub = cx.observe(&store, |v, _, cx| v.look(cx));
        Self { name, file, store, focus: cx.focus_handle(), font_size, out: None, doing: Do::Logs, ended: false, log_of: Vec::new(), known: None, tool: None, next: None, without: false, menu: None, _sub: sub, _out: None }
    }

    pub fn focus_target(&self, cx: &App) -> FocusHandle {
        self.out.as_ref().map_or_else(|| self.focus.clone(), |o| o.read(cx).focus_target(cx))
    }

    pub fn log(&self) -> Option<Entity<TerminalView>> {
        self.out.clone()
    }

    pub fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.font_size = size;
        if let Some(l) = &self.out {
            l.update(cx, |l, cx| {
                l.font_size = size;
                cx.notify();
            });
        }
        cx.notify();
    }

    fn containers(&self, cx: &App) -> Vec<Container> {
        self.store.read(cx).of_project(&self.name)
    }

    /// Its files: those its containers were made from, else the ones found in the workspace.
    fn project(&self, cx: &App) -> Project {
        let s = self.store.read(cx);
        let of = Project::of_containers(&self.name, &s.containers);
        if !of.files.is_empty() {
            return of;
        }
        self.file.as_deref().map(Project::of_file).or_else(|| s.projects.iter().find(|p| p.name == self.name).cloned()).unwrap_or(of)
    }

    /// The same with its services, read again after two seconds.
    fn known(&mut self, cx: &App) -> (Project, Vec<String>) {
        if let Some((at, p, services)) = &self.known
            && at.elapsed() < Duration::from_secs(2)
        {
            return (p.clone(), services.clone());
        }
        let p = self.project(cx);
        let services = p.services();
        self.known = Some((Instant::now(), p.clone(), services.clone()));
        (p, services)
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let on: Vec<String> = self.containers(cx).into_iter().filter(|c| c.on()).map(|c| c.id).collect();
        // The log ended (all stopped), or doesn't have those started since.
        if self.doing == Do::Logs && self.out.is_some() && !on.is_empty() && (self.ended || on.iter().any(|id| !self.log_of.contains(id))) {
            self.out = None;
        }
        cx.notify();
    }

    /// Compose does something; its words show here.
    pub fn go(&mut self, what: Do, cx: &mut Context<Self>) {
        let Some(engine) = self.store.read(cx).engine.clone() else { return };
        // Compose is looked for on the side: it's a program that has to answer.
        let tool = match self.tool {
            _ if super::off_stage() => None,
            Some(t) => t,
            None => {
                // (The log is what shows anyway: it doesn't take the place of something asked for.)
                let first = self.next.is_none();
                if first || what != Do::Logs {
                    self.next = Some(what);
                }
                if first {
                    cx.spawn(async move |v, cx| {
                        let found = cx.background_spawn(async { compose::tool() }).await;
                        v.update(cx, |v, cx| {
                            v.tool = Some(found);
                            if let Some(what) = v.next.take() {
                                v.go(what, cx);
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                return;
            }
        };
        let Some(tool) = tool else {
            self.without = true;
            return cx.notify();
        };
        let project = self.project(cx);
        let (program, args) = compose::command(tool, &engine, &project, what);
        let dir = project.folder.clone().filter(|d| d.is_dir()).or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_else(std::env::temp_dir);
        let started = match crate::terminal::start_program(&program, args, Vec::new(), &dir) {
            Ok(s) => s,
            Err(e) => return cx.emit(Request::Say(format!("Compose didn't start: {e}"), true)),
        };
        let font = self.font_size;
        let out = cx.new(|cx| {
            let mut t = TerminalView::new(started, dir, font, cx);
            t.read_only = true;
            t
        });
        (self.without, self.doing, self.ended) = (false, what, false);
        self.log_of = self.containers(cx).into_iter().map(|c| c.id).collect();
        self._out = Some(cx.subscribe(&out, |v, _, ev: &TerminalEvent, cx| {
            if let TerminalEvent::Exited = ev {
                v.over(cx);
            }
        }));
        self.out = Some(out);
        cx.notify();
    }

    /// What ran has ended: back to the log, when something runs. What went wrong stays to be read.
    fn over(&mut self, cx: &mut Context<Self>) {
        self.ended = true;
        self.store.update(cx, |s, cx| s.refresh(cx));
        cx.notify();
        if self.doing == Do::Logs {
            return;
        }
        let was = self.doing;
        cx.spawn(async move |v, cx| {
            cx.background_executor().timer(Duration::from_millis(1800)).await;
            v.update(cx, |v, cx| {
                let failed = v.out.as_ref().is_some_and(|o| o.read(cx).failed);
                if v.ended && v.doing == was && !failed && v.containers(cx).iter().any(|c| c.on()) {
                    (v.out, v.doing) = (None, Do::Logs);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn all(&self, what: Act, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.containers(cx).into_iter().map(|c| c.id).collect();
        self.store.update(cx, |s, cx| s.act(what, ids, cx));
    }

    fn down(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        cx.emit(Request::Ask(ask(format!("Take {} down?", self.name), "Its containers and networks are stopped and deleted. Its volumes, and so its data, stay. Start makes it all again.".into(), "Take Down", move |cx| {
            let me = me.clone();
            cx.defer(move |cx| {
                me.update(cx, |v, cx| v.go(Do::Down, cx)).ok();
            });
        })));
    }

    fn render_head(&self, all: &[Container], p: &Project, cx: &mut Context<Self>) -> impl IntoElement {
        let on = all.iter().filter(|c| c.on()).count();
        let running = self.doing != Do::Logs && !self.ended;
        let files = !p.files.is_empty();
        let button = |id: &'static str, label: &'static str, tip: &'static str, kind: ui::Btn| ui::button(id, label, None, kind).debug_selector(move || id.into()).tooltip(ui::tooltip(tip));
        let said = if running {
            self.doing.doing().to_string()
        } else if all.is_empty() {
            "Not started".into()
        } else if on == all.len() {
            format!("{on} running")
        } else {
            format!("{on} of {} running", all.len())
        };
        let file = p.files.first().cloned();
        div()
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme::border())
            .child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(self.name.clone()))
            .child(div().debug_selector(|| "project-said".into()).flex_none().text_color(if running { theme::warning() } else { theme::fg_dim() }).child(said))
            .children(file.map(|f| {
                let shown = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                ui::link("project-file", shown).tooltip(ui::tooltip("Open its Compose file")).on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::OpenFile { path: f.clone(), line: None, preview: false })))
            }))
            .child(div().flex_1())
            .when(!running, |d| {
                d.when(files, |d| d.child(button("project-up", if on == 0 { "Start" } else { "Apply Changes" }, "Makes what isn't there or has changed in the file, and starts it all (compose up)", if on == 0 { ui::Btn::Primary } else { ui::Btn::Secondary }).on_click(cx.listener(|v, _, _, cx| v.go(Do::Up, cx)))))
                    .when(!files && on == 0 && !all.is_empty(), |d| d.child(button("project-start", "Start", "Starts its containers", ui::Btn::Primary).on_click(cx.listener(|v, _, _, cx| v.all(Act::Start, cx)))))
                    .when(files, |d| d.child(button("project-build", "Rebuild", "Builds its images again, then starts it (compose up --build)", ui::Btn::Secondary).on_click(cx.listener(|v, _, _, cx| v.go(Do::Rebuild, cx)))))
                    .when(on > 0, |d| d.child(button("project-restart", "Restart", "Restarts all of it", ui::Btn::Secondary).on_click(cx.listener(|v, _, _, cx| v.all(Act::Restart, cx)))).child(button("project-stop", "Stop", "Stops all of it", ui::Btn::Secondary).on_click(cx.listener(|v, _, _, cx| v.all(Act::Stop, cx)))))
                    .when(files, |d| d.child(ui::icon_button("project-pull", "download").debug_selector(|| "project-pull".into()).tooltip(ui::tooltip("Newer images, then starts it (compose up --pull)")).on_click(cx.listener(|v, _, _, cx| v.go(Do::Pull, cx)))))
                    .when(!all.is_empty(), |d| d.child(ui::icon_button("project-down", "trash").debug_selector(|| "project-down".into()).tooltip(ui::tooltip("Take it down… (compose down)")).on_click(cx.listener(|v, _, _, cx| v.down(cx)))))
            })
    }

    fn render_services(&self, all: &[Container], services: Vec<String>, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        // Those of the file that have no container yet, too.
        let missing: Vec<String> = services.into_iter().filter(|n| !all.iter().any(|c| c.service.as_ref() == Some(n))).collect();
        let rows: Vec<AnyElement> = all
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let busy = s.busy.get(&c.id).copied();
                let under = match (busy, parts::use_now(s, c)) {
                    (Some(b), _) => b.doing().to_string(),
                    (_, Some(u)) => format!("{}  ·  {}", parts::percent(u.cpu), super::memory(u.memory)),
                    _ => c.status.clone(),
                };
                let (open, menu, sel) = (Open::Container(c.name.clone()), c.clone(), c.label().to_string());
                div()
                    .id(("project-service", i))
                    .group("project-service")
                    .debug_selector(move || format!("project-service-{sel}"))
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(38.))
                    .mx(px(6.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .child(dot(c, busy.is_some()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(if c.on() { theme::fg_bright() } else { theme::fg_dim() }).child(c.label().to_string()))
                            .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(10.5)).text_color(if c.ill() { theme::danger() } else { theme::fg_muted() }).child(under)),
                    )
                    .when(busy.is_none(), |d| d.child(ui::hover_actions("project-service", false, theme::bg_editor()).children(parts::container_buttons(&self.store, c, "service", i))))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::OpenDocker(open.clone()))))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                        let items = parts::container_items(&v.store, &menu, cx);
                        v.menu = Some(PopMenu::new(ev.position, items));
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .chain(missing.into_iter().map(|n| div().flex().flex_none().items_center().gap(px(8.)).h(px(28.)).mx(px(6.)).px(px(8.)).text_color(theme::fg_muted()).child(div().flex_none().size(px(7.)).rounded_full().border_1().border_color(theme::fg_muted())).child(n).into_any_element()))
            .collect();
        div().id("project-services").flex().flex_col().flex_none().w(px(210.)).gap(px(1.)).py(px(6.)).border_r_1().border_color(theme::border()).overflow_y_scroll().children(rows)
    }
}

impl Render for ProjectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = window.is_window_active();
        let all = self.containers(cx);
        self.store.update(cx, |s, cx| {
            s.want(Want::Containers, active, cx);
            all.iter().filter(|c| c.run == Run::Running).for_each(|c| s.want_usage(&c.id, active));
        });
        let menu = self.menu.as_ref().map(|m| ui::pop_menu(m, |v| &mut v.menu, window, cx));
        let body = if self.store.read(cx).state != State::Up {
            parts::instead(&self.store, cx).unwrap_or_else(|| div().into_any_element())
        } else {
            let (p, services) = self.known(cx);
            if self.out.is_none() && !self.without && all.iter().any(|c| c.on()) {
                self.go(Do::Logs, cx);
            }
            let right = match &self.out {
                _ if self.without => ui::empty_state("docker", "Docker Compose is needed for this", compose::missing())
                    .child(div().pt(px(6.)).child(ui::button("project-again", "Look Again", None, ui::Btn::Secondary).on_click(cx.listener(|v, _, _, cx| {
                        (v.without, v.tool) = (false, None);
                        cx.notify();
                    }))))
                    .into_any_element(),
                Some(o) => div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .when(self.ended && self.doing != Do::Logs, |d| {
                        d.child(div().flex().flex_none().items_center().gap(px(8.)).px(px(12.)).py(px(4.)).border_b_1().border_color(theme::border()).child(div().flex_1().text_color(theme::fg_dim()).child(if o.read(cx).failed { "It stopped with an error: this is what Compose said" } else { "It has ended: this is what Compose said" })).child(ui::button("project-logs", "Show the Log", None, ui::Btn::Ghost).debug_selector(|| "project-logs".into()).on_click(cx.listener(|v, _, _, cx| {
                            (v.out, v.doing) = (None, Do::Logs);
                            cx.notify();
                        }))))
                    })
                    .child(div().flex_1().min_h_0().child(o.clone()))
                    .into_any_element(),
                None if all.is_empty() && p.files.is_empty() => ui::empty_state("docker", format!("{} isn't there any more", self.name), "It has no containers, and its Compose file wasn't found.").into_any_element(),
                None => ui::empty_state("docker", if all.is_empty() { "Not started yet" } else { "Nothing is running" }, "Everything its services write shows here together.").into_any_element(),
            };
            div().flex().flex_col().size_full().child(self.render_head(&all, &p, cx)).child(div().flex().flex_1().min_h_0().child(self.render_services(&all, services, cx)).child(div().flex().flex_col().flex_1().min_w_0().min_h_0().child(right))).into_any_element()
        };
        div().key_context("DockerProject").track_focus(&self.focus).relative().flex().flex_col().size_full().text_size(px(12.)).child(body).children(menu)
    }
}
