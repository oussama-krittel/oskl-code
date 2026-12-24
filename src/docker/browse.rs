//! The files of a container or a volume, folder by folder. Opening one opens a copy; saving puts
//! one anywhere on this computer. A volume's are read through a container of this app's own,
//! taken away when this view closes.

use super::files::{self, Entry, Kind};
use super::store::Store;
use super::{Engine, Fail};
use crate::list_keys;
use crate::request::Request;
use crate::theme;
use crate::ui::{self, PopMenu, pop_item, px};
use gpui::prelude::*;
use gpui::*;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Its id, its name, and whether it runs.
    Container(String, String, bool),
    Volume(String),
}

pub struct Files {
    place: Place,
    store: Entity<Store>,
    engine: Option<Engine>,
    /// The container a volume is read through.
    helper: Option<String>,
    /// An image has to be downloaded for that first.
    needs: bool,
    /// The folder shown (a volume's starts at `/`).
    at: String,
    list: Option<Result<Vec<Entry>, String>>,
    selected: usize,
    busy: Option<String>,
    menu: Option<PopMenu<Self>>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _load: Option<Task<()>>,
}

impl EventEmitter<Request> for Files {}

impl Files {
    pub fn new(place: Place, store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        // The helper goes with the view, and with the app: waited for then, or it would stay.
        cx.on_release(|f, _| {
            f.close();
        })
        .detach();
        cx.on_app_quit(|f, _| {
            if let Some(going) = f.close() {
                going.join().ok();
            }
            async {}
        })
        .detach();
        Self { place, store, engine: None, helper: None, needs: false, at: "/".into(), list: None, selected: 0, busy: None, menu: None, focus: cx.focus_handle(), scroll: UniformListScrollHandle::new(), _load: None }
    }

    pub fn focus_target(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn close(&mut self) -> Option<std::thread::JoinHandle<()>> {
        let (e, h) = (self.engine.clone()?, self.helper.take()?);
        Some(std::thread::spawn(move || files::close_volume(&e, &h)))
    }

    /// The same container, started or stopped, or made again: read afresh.
    pub fn moved(&mut self, place: Place, cx: &mut Context<Self>) {
        if self.place != place {
            self.place = place;
            (self.list, self._load) = (None, None);
            cx.notify();
        }
    }

    /// The container to ask, whether it runs, and the folder as it's called in it.
    fn target(&self) -> Option<(String, bool, String)> {
        match &self.place {
            Place::Container(id, _, on) => Some((id.clone(), *on, self.at.clone())),
            Place::Volume(_) => Some((self.helper.clone()?, true, files::join(files::MOUNTED, &self.at))),
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.store.read(cx).engine.clone() else { return };
        if super::off_stage() {
            return;
        }
        self.engine = Some(engine.clone());
        let (place, helper, at) = (self.place.clone(), self.helper.clone(), self.at.clone());
        self._load = Some(cx.spawn(async move |f, cx| {
            let read = cx.background_spawn(async move {
                match place {
                    Place::Container(id, _, on) => (None, false, files::list(&engine, &id, on, &at)),
                    Place::Volume(v) => {
                        let helper = match helper {
                            Some(h) => h,
                            None => match files::open_volume(&engine, &v) {
                                Ok(Some(h)) => h,
                                Ok(None) => return (None, true, Ok(Vec::new())),
                                Err(e) => return (None, false, Err(e)),
                            },
                        };
                        let dir = files::join(files::MOUNTED, &at);
                        let l = files::list(&engine, &helper, true, &dir);
                        (Some(helper), false, l)
                    }
                }
            });
            let (helper, needs, list) = read.await;
            f.update(cx, |f, cx| {
                // The helper went by itself (two hours), or with Docker: another one, once.
                let gone = f.helper.is_some() && matches!(&list, Err(Fail::Said(404 | 409, _)));
                f.helper = helper;
                f.needs = needs;
                if gone {
                    f.helper = None;
                    return f.load(cx);
                }
                f.list = (!needs).then(|| list.map_err(|e| e.say()));
                f.selected = 0;
                cx.notify();
            })
            .ok();
        }));
    }

    fn go(&mut self, to: String, cx: &mut Context<Self>) {
        self.at = to;
        self.list = None;
        self.load(cx);
        cx.notify();
    }

    fn download_helper(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        self.busy = Some(format!("Downloading {}…", files::TINY));
        cx.notify();
        cx.spawn(async move |f, cx| {
            let how = cx.background_spawn(async move { files::download(&engine, files::TINY) }).await;
            f.update(cx, |f, cx| {
                f.busy = None;
                match how {
                    Ok(()) => f.load(cx),
                    Err(e) => f.list = Some(Err(format!("The image couldn't be downloaded: {}", e.say()))),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn entry(&self, ix: usize) -> Option<&Entry> {
        self.list.as_ref()?.as_ref().ok()?.get(ix)
    }

    fn open(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(e) = self.entry(ix).cloned() else { return };
        self.selected = ix;
        match e.kind {
            Kind::Folder => self.go(files::join(&self.at, &e.name), cx),
            Kind::Other => cx.emit(Request::Say("That isn't a file that can be opened".into(), true)),
            _ => self.open_file(e, cx),
        }
    }

    /// A copy, in the editor: nothing goes back by saving it.
    fn open_file(&mut self, e: Entry, cx: &mut Context<Self>) {
        let (Some(engine), Some((id, _, dir))) = (self.engine.clone(), self.target()) else { return };
        let from = match &self.place {
            Place::Container(_, name, _) => name.clone(),
            Place::Volume(v) => v.clone(),
        };
        let path = files::join(&dir, &e.name);
        // Its folders too: two files called `index.js` are two tabs.
        let shown = files::join(&self.at, &e.name);
        let to = shown.trim_start_matches('/').split('/').fold(std::env::temp_dir().join("oskl-docker").join(clean(&from)), |d, p| d.join(clean(p)));
        self.busy = Some(format!("Opening {}…", e.name));
        cx.notify();
        cx.spawn(async move |f, cx| {
            let how = cx
                .background_spawn(async move {
                    let Some(body) = files::get(&engine, &id, &path, files::OPENED)? else { return Err(Fail::Broken("It's bigger than 20 MB: save it instead (right-click)".into())) };
                    if let Some(d) = to.parent() {
                        std::fs::create_dir_all(d)?;
                    }
                    std::fs::write(&to, body)?;
                    Ok(to)
                })
                .await;
            f.update(cx, |f, cx| {
                f.busy = None;
                match how {
                    Ok(p) => cx.emit(Request::OpenCopy(p)),
                    // A link to a folder: into it.
                    Err(Fail::Broken(e2)) if e.kind == Kind::Link && e2.contains("isn't a file") => f.go(files::join(&f.at, &e.name), cx),
                    Err(e) => cx.emit(Request::Say(e.say(), true)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn save(&mut self, e: Entry, cx: &mut Context<Self>) {
        let (Some(engine), Some((id, _, dir))) = (self.engine.clone(), self.target()) else { return };
        let folder = e.kind == Kind::Folder;
        let name = if folder { format!("{}.tar", e.name) } else { e.name.clone() };
        let downloads = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
        let asked = cx.prompt_for_new_path(&downloads, Some(&name));
        let path = files::join(&dir, &e.name);
        cx.spawn(async move |f, cx| {
            let Ok(Ok(Some(to))) = asked.await else { return };
            f.update(cx, |f, cx| {
                f.busy = Some(format!("Saving {name}…"));
                cx.notify();
            })
            .ok();
            let at = to.clone();
            let how = cx.background_spawn(async move { files::save(&engine, &id, &path, folder, &to) }).await;
            f.update(cx, |f, cx| {
                f.busy = None;
                cx.emit(match how {
                    Ok(()) => Request::Say(format!("Saved {}", at.display()), false),
                    Err(e) => Request::Say(e.say(), true),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Files of this computer into the folder shown (a container's).
    fn copy_in(&mut self, cx: &mut Context<Self>) {
        let (Some(engine), Some((id, _, dir))) = (self.engine.clone(), self.target()) else { return };
        let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Copy In".into()) });
        cx.spawn(async move |f, cx| {
            let Ok(Ok(Some(paths))) = asked.await else { return };
            let n = paths.len();
            let how = cx
                .background_spawn(async move {
                    paths.iter().try_for_each(|p| {
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        files::put(&engine, &id, &dir, &name, &std::fs::read(p)?)
                    })
                })
                .await;
            f.update(cx, |f, cx| {
                cx.emit(match how {
                    Ok(()) => Request::Say(format!("Copied {n} file{} in", if n == 1 { "" } else { "s" }), false),
                    Err(e) => Request::Say(e.say(), true),
                });
                f.load(cx);
            })
            .ok();
        })
        .detach();
    }

    fn open_menu(&mut self, ix: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(e) = self.entry(ix).cloned() else { return };
        self.selected = ix;
        let (path, e2) = (files::join(&self.at, &e.name), e.clone());
        self.menu = Some(PopMenu::new(
            at,
            vec![
                pop_item("Open", "", move |f: &mut Self, _, cx| f.open(ix, cx)),
                pop_item(if e.kind == Kind::Folder { "Save as .tar…" } else { "Save…" }, "", move |f: &mut Self, _, cx| f.save(e2.clone(), cx)),
                None,
                pop_item("Copy the path", "", move |_: &mut Self, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(path.clone()))),
            ],
        ));
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.list.as_ref().and_then(|l| l.as_ref().ok()).map_or(0, Vec::len);
        self.selected = (self.selected as isize + by).clamp(0, n.max(1) as isize - 1) as usize;
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn render_path(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let parts: Vec<String> = self.at.split('/').filter(|p| !p.is_empty()).map(str::to_string).collect();
        let top = match &self.place {
            Place::Container(..) => "/".to_string(),
            Place::Volume(_) => "Volume".into(),
        };
        let crumb = |i: usize, label: String, to: String, last: bool, cx: &mut Context<Self>| {
            div()
                .id(("file-crumb", i))
                .debug_selector(move || format!("file-crumb-{i}"))
                .flex_none()
                .px(px(4.))
                .py(px(1.))
                .rounded(px(4.))
                .text_color(if last { theme::fg_bright() } else { theme::fg_dim() })
                .when(!last, |d| d.cursor_pointer().hover(|s| s.bg(theme::hover())).on_click(cx.listener(move |f, _, _, cx| f.go(to.clone(), cx))))
                .child(label)
        };
        let n = parts.len();
        let mut row = div().flex().flex_1().min_w_0().overflow_hidden().items_center().child(crumb(0, top, "/".into(), n == 0, cx));
        for (i, p) in parts.iter().enumerate() {
            row = row.child(ui::small_icon("chevron-right", theme::fg_muted()).size(px(10.))).child(crumb(i + 1, p.clone(), format!("/{}", parts[..=i].join("/")), i + 1 == n, cx));
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(32.))
            .px(px(10.))
            .border_b_1()
            .border_color(theme::border())
            .child(ui::icon_button("files-up", "chevron-left").debug_selector(|| "files-up".into()).tooltip(ui::tooltip("The folder above (⌫)")).on_click(cx.listener(|f, _, _, cx| f.up(cx))))
            .child(row)
            .children(self.busy.clone().map(|b| div().flex_none().text_color(theme::fg_dim()).child(b)))
            .when(matches!(self.place, Place::Container(..)), |d| d.child(ui::button("files-in", "Copy In…", None, ui::Btn::Ghost).tooltip(ui::tooltip("Files of this computer into this folder")).on_click(cx.listener(|f, _, _, cx| f.copy_in(cx)))))
            .when(matches!(self.place, Place::Volume(_)), |d| d.child(div().flex_none().text_size(px(11.)).text_color(theme::fg_muted()).child("Only to read")))
            .child(ui::icon_button("files-refresh", "refresh").tooltip(ui::tooltip("Refresh (r)")).on_click(cx.listener(|f, _, _, cx| f.load(cx))))
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        if self.at != "/" {
            self.go(files::join(&self.at, ".."), cx);
        }
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(e) = self.entry(ix) else { return div().into_any_element() };
        let on = ix == self.selected;
        let icon = match e.kind {
            Kind::Folder => ui::folder_icon(&e.name, false).into_any_element(),
            _ => ui::file_icon(&e.name).into_any_element(),
        };
        let sel = e.name.clone();
        div()
            .id(("docker-file", ix))
            .debug_selector(move || format!("docker-file-{sel}"))
            .flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .h(px(26.))
            .px(px(12.))
            .cursor_pointer()
            .when(on, |d| d.bg(theme::selected_focused()))
            .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
            .child(icon)
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(if e.kind == Kind::Link { format!("{} →", e.name) } else { e.name.clone() }))
            .child(div().flex_none().w(px(90.)).text_right().text_size(px(11.)).text_color(theme::fg_muted()).when(e.kind == Kind::File, |d| d.child(super::size(e.size))))
            .child(div().flex_none().w(px(110.)).text_right().text_size(px(11.)).text_color(theme::fg_muted()).when(e.modified > 0, |d| d.child(super::ago(e.modified))))
            .on_click(cx.listener(move |f, _, w, cx| {
                w.focus(&f.focus, cx);
                f.open(ix, cx);
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |f, ev: &MouseDownEvent, _, cx| {
                f.open_menu(ix, ev.position, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }
}

/// A name a file can have on every system.
fn clean(s: &str) -> String {
    let s: String = s.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    if s.trim_matches('.').is_empty() { "_".into() } else { s }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.list.is_none() && self._load.is_none() && !self.needs {
            self.load(cx);
        }
        let menu = self.menu.as_ref().map(|m| ui::pop_menu(m, |f| &mut f.menu, window, cx));
        let body = match &self.list {
            _ if self.needs => ui::empty_state("database", "One small download first", format!("A volume is read through a small container that only looks into it. It needs an image ({}, about 4 MB), and none like it is here yet.", files::TINY))
                .child(div().pt(px(8.)).child(match &self.busy {
                    Some(b) => div().text_color(theme::fg_dim()).child(b.clone()).into_any_element(),
                    None => ui::button("files-download", "Download and Look", None, ui::Btn::Primary).debug_selector(|| "files-download".into()).on_click(cx.listener(|f, _, _, cx| f.download_helper(cx))).into_any_element(),
                }))
                .into_any_element(),
            None => ui::empty_state("folder", "Reading…", "").into_any_element(),
            Some(Err(e)) => ui::empty_state("folder", "This folder can't be read", e.clone()).into_any_element(),
            Some(Ok(l)) if l.is_empty() => ui::empty_state("folder", "Nothing in here", "").into_any_element(),
            Some(Ok(l)) => {
                let rows = l.len();
                ui::scrolled(uniform_list("docker-files", rows, cx.processor(move |f: &mut Self, range: std::ops::Range<usize>, _, cx| range.map(|ix| f.render_row(ix, cx)).collect::<Vec<_>>())).size_full().track_scroll(&self.scroll), &self.scroll).into_any_element()
            }
        };
        div()
            .key_context("DockerFiles ListPanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(|f, _: &list_keys::Down, _, cx| f.step(1, cx)))
            .on_action(cx.listener(|f, _: &list_keys::Up, _, cx| f.step(-1, cx)))
            .on_action(cx.listener(|f, _: &list_keys::Open, _, cx| f.open(f.selected, cx)))
            .on_action(cx.listener(|f, _: &list_keys::Expand, _, cx| f.open(f.selected, cx)))
            .on_action(cx.listener(|f, _: &list_keys::Collapse, _, cx| f.up(cx)))
            .on_action(cx.listener(|f, _: &list_keys::Refresh, _, cx| f.load(cx)))
            .on_key_down(cx.listener(|f, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "backspace" && !ev.keystroke.modifiers.modified() {
                    f.up(cx);
                    cx.stop_propagation();
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .text_size(px(12.))
            .child(self.render_path(cx))
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .children(menu)
    }
}

#[cfg(test)]
impl Files {
    pub fn show(&mut self, at: &str, list: Vec<Entry>, cx: &mut Context<Self>) {
        (self.at, self.list) = (at.into(), Some(Ok(list)));
        cx.notify();
    }
}
