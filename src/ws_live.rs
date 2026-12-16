//! Live Server: serving an HTML file or folder, and its menu. A child of `workspace`.

use super::*;

impl Workspace {
    /// An HTML file in the default browser. From disk nothing can hold its scripts back, so it
    /// asks: without them (Live Server serves it), or as it is.
    pub(super) fn open_in_browser(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !path.is_file() {
            return self.flash(format!("{} isn't a file", path.display()), true, cx);
        }
        let me = cx.entity().downgrade();
        let ask = crate::dialog::Ask {
            title: format!("Let {} run scripts?", ui::file_name(&path.to_string_lossy())),
            detail: "Scripts in a page you don't trust can send what they find to others. Without them, the page opens through Live Server, where you can turn them on later.".into(),
            buttons: vec!["Open Without Scripts".into(), "Open With Scripts".into()],
            danger: false,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |ix, window, cx| {
                let (me, path) = (me.clone(), path.clone());
                // Deferred: the dialog's answer runs inside a workspace update.
                window.defer(cx, move |window, cx| {
                    me.update(cx, |ws, cx| match ix {
                        0 => {
                            // Already serving with scripts on: off again for this page.
                            if let Some(live) = &ws.live {
                                live.set_scripts(false);
                            }
                            ws.go_live(path, window, cx)
                        }
                        _ => ws.open_from_disk(path, cx),
                    })
                    .ok();
                });
            }),
        };
        self.open_ask(ask, window, cx);
    }

    /// The file in front, in the app macOS uses for it.
    pub(super) fn open_in_default_app(&mut self, _: &crate::file_tree::OpenInDefaultApp, window: &mut Window, cx: &mut Context<Self>) {
        match self.active.and_then(|a| self.tabs.get(a)).and_then(|t| t.file(cx)) {
            Some(p) => self.open_default(p, window, cx),
            None => self.flash("Open a file first".into(), true, cx),
        }
    }

    pub(super) fn open_default(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // A web page's app is the browser, where its scripts would run: that asks first.
        if !path.is_file() || crate::live_server::is_html(&path) {
            return self.open_in_browser(path, window, cx);
        }
        let opening = cx.background_executor().spawn({
            let path = path.clone();
            async move { crate::live_server::open_default(&path) }
        });
        cx.spawn(async move |ws, cx| {
            if let Err(e) = opening.await {
                ws.update(cx, |ws, cx| ws.flash(format!("Couldn't open {}: {e}", ui::file_name(&path.to_string_lossy())), true, cx)).ok();
            }
        })
        .detach();
    }

    fn open_from_disk(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match crate::live_server::open_external(&path.to_string_lossy()) {
            Ok(_) => self.flash(format!("Opened {} in the browser", ui::file_name(&path.to_string_lossy())), false, cx),
            Err(e) => self.flash(format!("Couldn't open the browser: {e}"), true, cx),
        }
    }

    /// Live Server for `target`: an HTML file (served from the workspace folder it's in, so
    /// links up out of its own folder still work; else from its folder) or a folder (its
    /// open HTML file, else index.html, else one to pick). One server at a time: another root
    /// moves it there.
    pub(super) fn go_live(&mut self, target: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        use crate::live_server::{html_files, is_html};
        let roots = self.roots(cx);
        let (root, entry) = if target.is_file() {
            if !is_html(&target) {
                return self.flash("Live Server serves web pages: pick an HTML file or a folder".into(), true, cx);
            }
            let root = roots.iter().filter(|r| target.starts_with(r)).max_by_key(|r| r.components().count()).cloned().or_else(|| target.parent().map(Path::to_path_buf));
            let Some(root) = root else { return };
            (root, Some(target))
        } else if target.is_dir() {
            let active = self.active_editor().and_then(|e| e.read(cx).path.clone()).filter(|p| is_html(p) && p.starts_with(&target));
            let entry = active.or_else(|| Some(target.join("index.html")).filter(|p| p.is_file()));
            match entry {
                Some(e) => (target, Some(e)),
                None => {
                    let found = html_files(&target, 8);
                    match found.len() {
                        0 => return self.flash(format!("No HTML file in {}: Live Server needs a page to open (an index.html, or any .html)", target.display()), true, cx),
                        1 => (target, found.into_iter().next()),
                        _ => return self.pick_live_entry(target, found, window, cx),
                    }
                }
            }
        } else {
            return self.flash("Open a folder or pick an HTML file for Live Server".into(), true, cx);
        };
        let root = root.canonicalize().unwrap_or(root);
        // Running already on this root: just open the page.
        if let Some(live) = &self.live
            && live.root == root
        {
            let url = entry.as_deref().and_then(|e| live.url_of(e)).unwrap_or_else(|| live.entry_url());
            let _ = crate::live_server::open_external(&url);
            return self.flash(format!("Live Server: {url}"), false, cx);
        }
        let moved = self.live.take().is_some();
        match crate::live_server::LiveServer::start(root, entry.as_deref()) {
            Ok(live) => {
                let url = live.entry_url();
                let _ = crate::live_server::open_external(&url);
                let root = live.root.display().to_string();
                self.live = Some(live);
                self.flash(format!("{} {url} (serving {root})", if moved { "Live Server moved:" } else { "Live Server on" }), false, cx);
            }
            Err(e) => self.flash(format!("Live Server couldn't start: {e}"), true, cx),
        }
        cx.notify();
    }

    /// Several pages and none to go by: which one opens first.
    pub(super) fn pick_live_entry(&mut self, root: PathBuf, found: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let names: Vec<String> = found.iter().map(|p| p.strip_prefix(&root).unwrap_or(p).to_string_lossy().into_owned()).collect();
        let files = found.clone();
        let ask = crate::dialog::Ask {
            title: "Which page should Live Server open?".into(),
            detail: format!("{} has no index.html.", root.display()),
            buttons: names,
            danger: false,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |ix, window, cx| {
                let (me, root, Some(file)) = (me.clone(), root.clone(), files.get(ix).cloned()) else { return };
                // Deferred: the dialog's answer runs inside a workspace update.
                window.defer(cx, move |_, cx| {
                    me.update(cx, |ws, cx| ws.start_live_at(root, file, cx)).ok();
                });
            }),
        };
        self.open_ask(ask, window, cx);
    }

    pub(super) fn start_live_at(&mut self, root: PathBuf, entry: PathBuf, cx: &mut Context<Self>) {
        self.live = None;
        match crate::live_server::LiveServer::start(root, Some(&entry)) {
            Ok(live) => {
                let url = live.entry_url();
                let _ = crate::live_server::open_external(&url);
                self.live = Some(live);
                self.flash(format!("Live Server on {url}"), false, cx);
            }
            Err(e) => self.flash(format!("Live Server couldn't start: {e}"), true, cx),
        }
    }

    pub(super) fn stop_live(&mut self, cx: &mut Context<Self>) {
        self.live_menu = None;
        match self.live.take() {
            Some(live) => {
                let port = live.port;
                drop(live);
                self.flash(format!("Live Server stopped (port {port} free again)"), false, cx);
            }
            None => self.flash("Live Server isn't running".into(), true, cx),
        }
    }

    pub(super) fn open_live(&mut self, cx: &mut Context<Self>) {
        self.live_menu = None;
        match &self.live {
            Some(live) => {
                let _ = crate::live_server::open_external(&live.entry_url());
                cx.notify();
            }
            None => self.flash("Live Server isn't running".into(), true, cx),
        }
    }

    pub(super) fn copy_live_url(&mut self, cx: &mut Context<Self>) {
        self.live_menu = None;
        match self.live.as_ref().map(|l| l.entry_url()) {
            Some(url) => {
                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                self.flash(format!("Copied {url}"), false, cx);
            }
            None => self.flash("Live Server isn't running".into(), true, cx),
        }
    }

    /// The served pages' scripts on or off (off when the server starts).
    pub(super) fn set_live_scripts(&mut self, on: bool, cx: &mut Context<Self>) {
        self.live_menu = None;
        match &self.live {
            Some(live) => {
                live.set_scripts(on);
                self.flash(if on { "Live Server: the pages' scripts run" } else { "Live Server: the pages' scripts are off" }.into(), false, cx);
            }
            None => self.flash("Live Server isn't running".into(), true, cx),
        }
    }

    /// Opens the Live Server menu at `at`: where it serves, and Open, Copy URL, Turn On Scripts, Stop.
    pub(super) fn open_live_menu(&mut self, at: Point<Pixels>) {
        let Some(live) = self.live.as_ref() else { return };
        let on = live.scripts();
        self.live_menu = Some(ui::PopMenu::new(
            at,
            vec![
                ui::pop_title("Live Server"),
                ui::pop_title(format!("URL  {}", live.url())),
                ui::pop_title(format!("Root  {}", live.root.display())),
                ui::pop_title(format!("Opens  {}", live.entry)),
                None,
                ui::pop_item("Open in Browser", "", |ws: &mut Self, _, cx| ws.open_live(cx)).map(|i| i.sel("live-open")),
                ui::pop_item("Copy URL", "", |ws: &mut Self, _, cx| ws.copy_live_url(cx)).map(|i| i.sel("live-copy")),
                ui::pop_item(if on { "Turn Off Scripts" } else { "Turn On Scripts" }, "", move |ws: &mut Self, _, cx| ws.set_live_scripts(!on, cx)).map(|i| i.sel("live-scripts")),
                ui::pop_danger("Stop Live Server", |ws: &mut Self, _, cx| ws.stop_live(cx)).map(|i| i.sel("live-stop")),
            ],
        ));
    }
}
