//! Settings and notes the same on every device, in the window: the Sync tab of Settings, a label
//! in the status bar when something waits for an answer, and when a sync runs. What a sync does
//! is in `sync`. A child of `workspace`.

use super::*;
use crate::git::gh::{self, NotReady};
use crate::sync::{self, Choice, Clash, Config, Device, EVERY, Fail, State, items};
use std::collections::BTreeSet;

/// Connecting this device.
pub struct Connecting {
    /// The address of a repository that isn't the GitHub CLI's.
    address: Entity<Editor>,
    busy: bool,
    /// Why it didn't work.
    why: Option<Why>,
    task: Option<Task<()>>,
    _sub: Subscription,
}

enum Why {
    GitHub(NotReady),
    Said(String),
}

impl Connecting {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Connecting {
        let address = cx.new(|cx| {
            let mut ed = Editor::new(EditorMode::SingleLine, cx);
            ed.placeholder = "git@example.com:me/settings.git".into();
            ed.ui_size = Some(12.);
            ed
        });
        let _sub = cx.subscribe_in(&address, window, |ws, _, ev: &EditorEvent, _, cx| {
            if let EditorEvent::Submit = ev {
                ws.sync_connect_address(cx);
            }
        });
        Connecting { address, busy: false, why: None, task: None, _sub }
    }
}

/// Every window's.
fn windows(cx: &mut App, f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)) {
    let all: Vec<Entity<Workspace>> = ws_windows::WORKSPACES.with(|w| w.borrow().iter().filter_map(|w| w.upgrade()).collect());
    for ws in all {
        let handle = ws.read(cx).window_handle;
        handle.update(cx, |_, window, cx| ws.update(cx, |ws, cx| f(ws, window, cx))).ok();
    }
}

/// Syncs a little after launch, then as often as chosen, while it's connected and switched on.
pub fn watch(cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(10)).await;
        let mut last: Option<std::time::SystemTime> = None;
        loop {
            cx.update(|cx| {
                let now = sync::shown();
                // Out of reach: tried again sooner than an hour or a day from now.
                let every = if matches!(now.state, State::Failed(Fail::Offline)) { now.cfg.every.min(5) } else { now.cfg.every }.max(1);
                let due = last.is_none_or(|t| t.elapsed().map_or(true, |d| d.as_secs() >= every as u64 * 60));
                if now.cfg.connected() && now.cfg.auto && due {
                    last = Some(std::time::SystemTime::now());
                    start(false, cx);
                }
            });
            // (The clock of the day: a laptop that slept is behind.)
            cx.background_executor().timer(Duration::from_secs(30)).await;
        }
    })
    .detach();
}

/// Syncs now. By hand, it says how it went.
pub fn start(by_hand: bool, cx: &mut App) {
    let Some(dev) = Device::here() else { return };
    if sync::shown().state == State::Busy || !sync::shown().cfg.connected() {
        return;
    }
    sync::show(|s| s.state = State::Busy);
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let mut changed: Vec<(String, bool)> = Vec::new();
        let mut how = Err(Fail::Again);
        // Another device may be first, more than once.
        for _ in 0..4 {
            let d = dev.clone();
            let mut plan = match cx.background_spawn(async move { sync::look(&d) }).await {
                Ok(p) => p,
                Err(e) => {
                    how = Err(e);
                    break;
                }
            };
            cx.update(|cx| {
                let values = plan.values();
                take_values(&values, cx);
            });
            how = cx.background_spawn(async move { plan.finish() }).await;
            if let Ok(r) = &how {
                changed.extend(r.changed.iter().cloned());
            }
            if how != Err(Fail::Again) {
                break;
            }
        }
        cx.update(|cx| {
            take_files(&dev, &changed, cx);
            let was = sync::shown().report.asks();
            sync::show(|s| match &how {
                Ok(r) => {
                    s.state = State::Quiet;
                    s.report = r.clone();
                }
                Err(e) => s.state = State::Failed(e.clone()),
            });
            let gh = sync::shown().cfg.gh;
            let said = match &how {
                Ok(r) if r.asks() > was || (by_hand && r.asks() > 0) => Some((format!("Synced. {} in Settings › Sync", waits(r.asks())), false)),
                Ok(r) if by_hand && r.sent + r.changed.len() == 0 => Some(("Already the same everywhere".to_string(), false)),
                Ok(r) if by_hand => Some((format!("Synced: {} sent, {} received", r.sent, r.changed.len()), false)),
                Err(e) if by_hand => Some((e.say(gh), true)),
                _ => None,
            };
            if let (Some((t, err)), Some(w)) = (said, cx.active_window().and_then(|w| w.downcast::<Workspace>())) {
                w.update(cx, |ws, _, cx| ws.flash(t, err, cx)).ok();
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

fn waits(n: usize) -> String {
    if n == 1 { "1 thing waits for your answer".into() } else { format!("{n} things wait for your answer") }
}

/// Settings, shortcuts, connections and environments that came from another device: every window
/// has them at once, and writes them back as they are now.
fn take_values(paths: &BTreeSet<String>, cx: &mut App) {
    let of = |part: &str| paths.iter().any(|p| items::part(p) == Some(part));
    let (keys, conns, envs) = (of("shortcuts"), of("connections"), of("api"));
    let settings = paths.iter().any(|p| p.starts_with("settings/"));
    if keys {
        crate::keybindings::apply(cx);
    }
    for p in paths.iter().filter(|p| items::part(p) == Some("connections")) {
        crate::db::engine::forget(p.rsplit('/').next().unwrap_or_default().trim_end_matches(".json"));
    }
    windows(cx, |ws, _, cx| {
        if settings {
            ws.take_settings(cx);
        }
        if keys {
            ws.keys.update(cx, |k, cx| k.reload(cx));
        }
        if conns {
            ws.db_panel.update(cx, |p, cx| p.reload(cx));
        }
        if envs {
            ws.api_panel.update(cx, |p, cx| p.reload(cx));
        }
    });
}

/// Notes and collections that came.
fn take_files(dev: &Device, changed: &[(String, bool)], cx: &mut App) {
    let cfg = Config::load(dev);
    let mut colls = false;
    for (path, new) in changed.iter().filter(|(p, _)| p.starts_with("api/collections/")) {
        colls = true;
        if *new
            && path.ends_with("/bruno.json")
            && let Some(dir) = dev.file(&cfg, path).as_deref().and_then(Path::parent)
        {
            crate::api::store::open_collection(dir, None).ok();
        }
    }
    let notes: Vec<PathBuf> = changed.iter().filter(|(p, _)| items::is_note(p)).filter_map(|(p, _)| dev.file(&cfg, p)).collect();
    // A note deleted on another device closes here (and isn't written again by closing).
    let gone: Vec<PathBuf> = notes.iter().filter(|p| !p.exists()).cloned().collect();
    windows(cx, |ws, window, cx| {
        for p in &gone {
            ws.note_event(crate::notes::NoteEvent::Gone(p.clone()), window, cx);
        }
        if !notes.is_empty() {
            ws.notes_panel.update(cx, |p, cx| p.reload(cx));
        }
        if colls {
            ws.api_panel.update(cx, |p, cx| p.reload(cx));
        }
    });
}

/// What a value is called where it's chosen.
fn value(path: &str, body: &[u8]) -> String {
    let v = String::from_utf8_lossy(body).trim().to_string();
    match path {
        "settings/theme" => theme::Theme::from_id(&v).label().to_string(),
        "settings/ui_zoom" => v.parse::<f32>().map(|z| format!("{}%", (z * 100.).round())).unwrap_or(v),
        p if p.starts_with("shortcuts/") => v.split(", ").map(crate::keybindings::label).collect::<Vec<_>>().join(", "),
        _ => v,
    }
}

impl Workspace {
    /// The settings as they are on disk now.
    fn take_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = Settings::load();
        let s = &self.settings;
        crate::editor::set_word_wrap(s.word_wrap);
        crate::editor::set_minimap(s.minimap);
        crate::editor::set_sticky_scroll(s.sticky_scroll);
        crate::editor::set_diff_changes_only(s.diff_changes_only);
        crate::editor::set_diff_inline(s.diff_inline);
        self.blame_default = s.blame_default;
        if !s.autosave {
            self.autosave_tasks.clear();
        }
        let by = s.font_size - self.font_size;
        if by != 0. {
            self.zoom(by, cx);
        }
        theme::sync_kit(cx);
        cx.notify();
    }

    pub(super) fn sync_by_hand(&mut self, cx: &mut Context<Self>) {
        if !sync::shown().cfg.connected() {
            self.side = Side::Sync;
            self.side_visible = true;
            return cx.notify();
        }
        cx.defer(|cx| start(true, cx));
    }

    /// Changes how this device syncs, and syncs when that brings something.
    fn sync_set(&mut self, again: bool, cx: &mut Context<Self>, f: impl FnOnce(&mut Config)) {
        let Some(dev) = Device::here() else { return };
        Config::edit(&dev, f);
        sync::show(|_| {});
        cx.refresh_windows();
        if again {
            cx.defer(|cx| start(false, cx));
        }
    }

    // ------------------------------------------------------------ connecting

    fn sync_connect_github(&mut self, cx: &mut Context<Self>) {
        self.sync.busy = true;
        self.sync.why = None;
        cx.notify();
        let ask = cx.background_spawn(async { gh::sync_repo() });
        self.sync.task = Some(cx.spawn(async move |this, cx| {
            let found = ask.await;
            this.update(cx, |ws, cx| {
                ws.sync.busy = false;
                match found {
                    Err(e) => ws.sync.why = Some(Why::GitHub(e)),
                    Ok((login, Some(true))) => ws.sync_connect(format!("https://github.com/{login}/{}.git", gh::SYNC_REPO), true, cx),
                    Ok((login, Some(false))) => ws.sync.why = Some(Why::Said(format!("{login}/{} is there but isn't private. Make it private on GitHub, then try again.", gh::SYNC_REPO))),
                    Ok((login, None)) => ws.sync_ask_to_make(login, cx),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn sync_ask_to_make(&mut self, login: String, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        self.pending_ask = Some(crate::dialog::Ask {
            title: format!("Create {login}/{} on GitHub?", gh::SYNC_REPO),
            detail: "A private repository in your account that only you can see. Your settings, shortcuts, notes, connections and API collections are kept in it. Passwords stay on this device.".into(),
            buttons: vec!["Create and Sync".into()],
            danger: false,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |_, _, cx| {
                let (login, me) = (login.clone(), me.clone());
                // The window is still at the click that answered: once it's done.
                cx.defer(move |cx| {
                    me.update(cx, |ws, cx| ws.sync_make(login, cx)).ok();
                });
            }),
        });
        cx.notify();
    }

    fn sync_make(&mut self, login: String, cx: &mut Context<Self>) {
        self.sync.busy = true;
        let who = login.clone();
        let make = cx.background_spawn(async move { gh::make_sync_repo(&who) });
        self.sync.task = Some(cx.spawn(async move |this, cx| {
            let made = make.await;
            this.update(cx, |ws, cx| {
                ws.sync.busy = false;
                match made {
                    Ok(()) => ws.sync_connect(format!("https://github.com/{login}/{}.git", gh::SYNC_REPO), true, cx),
                    Err(e) => ws.sync.why = Some(Why::GitHub(e)),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn sync_connect_address(&mut self, cx: &mut Context<Self>) {
        let url = self.sync.address.read(cx).text().trim().to_string();
        if !url.is_empty() && !self.sync.busy {
            self.sync_connect(url, false, cx);
        }
    }

    fn sync_connect(&mut self, url: String, gh: bool, cx: &mut Context<Self>) {
        let Some(dev) = Device::here() else { return };
        self.sync.busy = true;
        self.sync.why = None;
        let connect = cx.background_spawn(async move { sync::connect(&dev, &url, gh) });
        self.sync.task = Some(cx.spawn(async move |this, cx| {
            let how = connect.await;
            this.update(cx, |ws, cx| {
                ws.sync.busy = false;
                match how {
                    Ok(()) => {
                        sync::show(|s| {
                            s.state = State::Quiet;
                            s.report = Default::default();
                        });
                        cx.defer(|cx| start(true, cx));
                    }
                    Err(Fail::SignedOut) if gh => ws.sync.why = Some(Why::GitHub(NotReady::SignedOut)),
                    Err(e) => ws.sync.why = Some(Why::Said(e.say(gh))),
                }
                cx.refresh_windows();
            })
            .ok();
        }));
        cx.notify();
    }

    fn sync_disconnect(&mut self, cx: &mut Context<Self>) {
        self.pending_ask = Some(crate::dialog::Ask {
            title: "Stop syncing on this device?".into(),
            detail: "Everything stays here as it is, and in the repository. Your other devices go on syncing.".into(),
            buttons: vec!["Disconnect".into()],
            danger: false,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(|_, _, cx| {
                if let Some(dev) = Device::here() {
                    sync::disconnect(&dev);
                }
                sync::show(|s| {
                    s.state = State::Quiet;
                    s.report = Default::default();
                });
                cx.refresh_windows();
            }),
        });
        cx.notify();
    }

    // ------------------------------------------------------------ answers

    /// Changed on two devices: both shown, and which one stays.
    fn sync_choose(&mut self, clash: Clash, cx: &mut Context<Self>) {
        let note = items::is_note(&clash.path);
        let text = |b: &[u8]| std::str::from_utf8(b).ok().filter(|t| !t.contains('\0')).map(str::to_string);
        let (detail, output) = if items::is_single(&clash.path) {
            (format!("This device: {}\nOther device: {}", value(&clash.path, &clash.mine), value(&clash.path, &clash.theirs)), None)
        } else {
            let both = text(&clash.mine).zip(text(&clash.theirs)).map(|(m, t)| {
                let diff = similar::TextDiff::from_lines(&t, &m);
                let lines: Vec<String> = diff
                    .grouped_ops(2)
                    .iter()
                    .flatten()
                    .flat_map(|op| diff.iter_changes(op).collect::<Vec<_>>())
                    .map(|c| {
                        let who = match c.tag() {
                            similar::ChangeTag::Delete => "other │ ",
                            similar::ChangeTag::Insert => "this  │ ",
                            similar::ChangeTag::Equal => "      │ ",
                        };
                        format!("{who}{}", c.value().trim_end_matches('\n'))
                    })
                    .take(200)
                    .collect();
                lines.join("\n")
            });
            ("It was changed here and on another device in the same place. The one you don't pick stays in the repository's history.".to_string(), both)
        };
        let mut buttons = vec!["Keep This Device's".to_string(), "Use the Other".to_string()];
        if note {
            buttons.push("Keep Both".into());
        }
        let me = cx.entity().downgrade();
        self.pending_ask = Some(crate::dialog::Ask {
            title: format!("{} changed on two devices", clash.title),
            detail,
            buttons,
            danger: false,
            cancel_default: true,
            cancel_label: Some("Later"),
            output,
            on_answer: Rc::new(move |n, _, cx| {
                let choice = [Choice::Mine, Choice::Theirs, Choice::Both][n.min(2)];
                let (clash, me) = (clash.clone(), me.clone());
                // The window is still at the click that answered: once it's done.
                cx.defer(move |cx| {
                    me.update(cx, |ws, cx| ws.sync_answer(move |dev| sync::settle(dev, &clash, choice), cx)).ok();
                });
            }),
        });
        cx.notify();
    }

    /// Keeps an answer, then syncs to carry it out.
    fn sync_answer(&mut self, f: impl FnOnce(&Device) -> Result<(), String> + Send + 'static, cx: &mut Context<Self>) {
        let Some(dev) = Device::here() else { return };
        let answer = cx.background_spawn(async move { f(&dev) });
        self.sync.task = Some(cx.spawn(async move |this, cx| {
            let how = answer.await;
            this.update(cx, |ws, cx| match how {
                Ok(()) => cx.defer(|cx| start(true, cx)),
                Err(e) => ws.flash(e, true, cx),
            })
            .ok();
        }));
    }

    /// Where a project is on this device.
    fn sync_pick_folder(&mut self, key: String, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Use This Folder".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(root) = paths.into_iter().next()
            {
                let root = crate::system::canonical(&root).unwrap_or(root);
                this.update(cx, |ws, cx| {
                    ws.sync_answer(
                        move |dev| {
                            sync::link(dev, &key, &root);
                            Ok(())
                        },
                        cx,
                    )
                })
                .ok();
            }
        })
        .detach();
    }

    // ------------------------------------------------------------ what shows

    /// In the status bar, only when a sync needs a person.
    pub(super) fn render_sync_item(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = sync::shown();
        if !now.cfg.connected() {
            return None;
        }
        let label = match &now.state {
            State::Failed(Fail::Offline | Fail::Again | Fail::Busy) => return None,
            State::Failed(_) => "Sync stopped".to_string(),
            _ if now.report.asks() > 0 => format!("Sync: {} to answer", now.report.asks()),
            _ => return None,
        };
        Some(
            div()
                .id("status-sync")
                .debug_selector(|| "status-sync".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .h_full()
                .cursor_pointer()
                .whitespace_nowrap()
                .text_color(theme::warning())
                .hover(|s| s.bg(theme::hover()))
                .tooltip(ui::tooltip("Open Settings › Sync"))
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.side = Side::Sync;
                    ws.focus_sidebar(window, cx);
                }))
                .child(ui::small_icon("refresh", theme::warning()))
                .child(label)
                .into_any_element(),
        )
    }

    /// Settings › Sync.
    pub(super) fn render_sync(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = sync::shown();
        let body = if now.cfg.connected() { self.render_synced(now, cx) } else { self.render_not_synced(cx) };
        div().flex().flex_col().size_full().child(self.render_settings_tabs(cx)).child(div().id("sync-panel").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().pb(px(16.)).child(body))
    }

    fn render_not_synced(&self, cx: &mut Context<Self>) -> AnyElement {
        let words = |t: &'static str| div().px(px(14.)).text_color(theme::fg_dim()).child(t);
        let busy = self.sync.busy;
        let why = self.sync.why.as_ref().map(|w| {
            let (text, sign_in) = match w {
                Why::GitHub(NotReady::NoCli) => (format!("OSKL Code signs in to GitHub with the GitHub CLI, and it isn't installed here. Install it ({}), then connect again. Or use a repository's address below.", if cfg!(target_os = "macos") { "brew install gh" } else { "cli.github.com" }), false),
                Why::GitHub(NotReady::SignedOut) => ("GitHub isn't signed in on this device yet. Sign in, then connect again.".into(), true),
                Why::GitHub(NotReady::Other(e)) | Why::Said(e) => (e.clone(), false),
            };
            div()
                .debug_selector(|| "sync-why".into())
                .flex()
                .flex_col()
                .gap(px(8.))
                .mx(px(14.))
                .p(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme::border_input())
                .child(div().text_color(theme::fg()).child(text))
                .when(sign_in, |d| d.child(div().flex().child(ui::button("sync-sign-in", "Sign In…", None, ui::Btn::Secondary).on_click(cx.listener(|ws, _, window, cx| ws.open_terminal_view(Some("gh auth login --web --git-protocol https --hostname github.com".into()), window, cx))))))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .pt(px(14.))
            .child(words("Your settings, shortcuts, notes, connections and API collections, the same on every device."))
            .child(words("They're kept in a private repository of your own. Passwords stay on each device."))
            .child(div().flex().px(px(14.)).child(ui::button("sync-github", if busy { "Connecting…" } else { "Connect to GitHub" }, None, ui::Btn::Primary).debug_selector(|| "sync-github".into()).when(!busy, |d| d.on_click(cx.listener(|ws, _, _, cx| ws.sync_connect_github(cx))))))
            .children(why)
            .child(self.sync_section("Another Git repository"))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .px(px(14.))
                    .child(ui::field(self.sync.address.clone(), false).debug_selector(|| "sync-address".into()).flex_1().min_w_0())
                    .child(ui::button("sync-address-go", "Connect", None, ui::Btn::Secondary).debug_selector(|| "sync-address-go".into()).when(!busy, |d| d.on_click(cx.listener(|ws, _, _, cx| ws.sync_connect_address(cx))))),
            )
            .child(div().px(px(14.)).text_size(px(11.)).text_color(theme::fg_muted()).child("An empty private one, on any server. Git's own sign-in is used: its saved password or your SSH key."))
            .into_any_element()
    }

    fn sync_section(&self, title: &'static str) -> Div {
        div().px(px(14.)).pt(px(10.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_muted()).child(title)
    }

    fn render_synced(&self, now: sync::Shown, cx: &mut Context<Self>) -> AnyElement {
        let sync::Shown { state, report, cfg } = now;
        let busy = state == State::Busy;
        let (line, color) = match &state {
            State::Busy => ("Syncing…".to_string(), theme::fg_bright()),
            State::Failed(e) => (e.say(cfg.gh), if matches!(e, Fail::Offline | Fail::Again | Fail::Busy) { theme::fg_dim() } else { theme::warning() }),
            State::Quiet if cfg.last == 0 => ("Not synced yet".into(), theme::fg_dim()),
            State::Quiet if report.asks() > 0 => (waits(report.asks()), theme::warning()),
            State::Quiet => ("The same on every device".into(), theme::fg_bright()),
        };
        let small = |t: String| div().px(px(14.)).text_size(px(11.)).text_color(theme::fg_muted()).child(t);
        let when = (cfg.last > 0).then(|| {
            let mins = (chrono::Utc::now().timestamp() - cfg.last) / 60;
            match mins {
                ..1 => "Last sync: just now".to_string(),
                1..60 => format!("Last sync: {mins} min ago"),
                60..1440 => format!("Last sync: {} h ago", mins / 60),
                _ => format!("Last sync: {} days ago", mins / 1440),
            }
        });
        let page = cfg.page();
        let mut out = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(14.))
            .child(div().debug_selector(|| "sync-state".into()).px(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(color).child(line))
            .children(when.map(small))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .pt(px(4.))
                    .child(ui::button("sync-now", "Sync Now", Some("refresh"), ui::Btn::Primary).debug_selector(|| "sync-now".into()).when(busy, |d| d.opacity(0.5)).when(!busy, |d| d.on_click(cx.listener(|ws, _, _, cx| ws.sync_by_hand(cx)))))
                    .children(page.map(|p| ui::button("sync-page", "Open Repository", None, ui::Btn::Ghost).on_click(cx.listener(move |_, _, _, cx| cx.open_url(&p))))),
            );

        // What waits for a person, first.
        let row = |id: String, title: String, detail: String| {
            div()
                .debug_selector(move || id)
                .flex()
                .flex_col()
                .gap(px(6.))
                .mx(px(14.))
                .p(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme::border_input())
                .child(div().text_color(theme::fg_bright()).child(title))
                .when(!detail.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(theme::fg_dim()).child(detail)))
        };
        let buttons = || div().flex().flex_wrap().gap(px(6.));
        let small_button = |id: String, label: &'static str, kind: ui::Btn| ui::button(SharedString::from(id.clone()), label, None, kind).debug_selector(move || id);
        if report.asks() > 0 {
            out = out.child(self.sync_section("Waiting for you"));
        }
        for (i, c) in report.clashes.iter().cloned().enumerate() {
            let r = row(format!("sync-clash-{i}"), c.title.clone(), "Changed on two devices. Each keeps its own until you choose.".into());
            out = out.child(r.child(buttons().child(small_button(format!("sync-choose-{i}"), "Choose…", ui::Btn::Secondary).on_click(cx.listener(move |ws, _, _, cx| ws.sync_choose(c.clone(), cx))))));
        }
        if report.many_gone > 0 {
            let r = row("sync-gone".into(), format!("{} things were deleted here at once", report.many_gone), "They're still on your other devices.".into());
            out = out.child(
                r.child(
                    buttons()
                        .child(small_button("sync-gone-back".into(), "Bring Them Back", ui::Btn::Secondary).on_click(cx.listener(|ws, _, _, cx| ws.sync_answer(|d| sync::settle_gone(d, false), cx))))
                        .child(small_button("sync-gone-all".into(), "Delete Everywhere", ui::Btn::Ghost).on_click(cx.listener(|ws, _, _, cx| ws.sync_answer(|d| sync::settle_gone(d, true), cx)))),
                ),
            );
        }
        for (i, (path, title, what)) in report.held.iter().cloned().enumerate() {
            let r = row(format!("sync-held-{i}"), title, format!("Not sent: {what}. Passwords belong in a secret variable or a password manager."));
            out = out.child(r.child(buttons().child(small_button(format!("sync-allow-{i}"), "Send It Anyway", ui::Btn::Ghost).on_click(cx.listener(move |ws, _, _, cx| {
                let path = path.clone();
                ws.sync_set(true, cx, move |c| {
                    c.allowed.insert(path);
                });
            })))));
        }
        if !report.waiting.is_empty() {
            out = out.child(self.sync_section("Projects from your other devices")).child(small("Open the project here and its notes come by themselves, or say which folder it is.".into()));
        }
        for (i, (key, name)) in report.waiting.iter().cloned().enumerate() {
            let k = key.clone();
            out = out.child(
                row(format!("sync-waiting-{i}"), name, String::new()).child(
                    buttons()
                        .child(small_button(format!("sync-folder-{i}"), "Choose Folder…", ui::Btn::Secondary).on_click(cx.listener(move |ws, _, _, cx| ws.sync_pick_folder(key.clone(), cx))))
                        .child(small_button(format!("sync-not-here-{i}"), "Not on This Device", ui::Btn::Ghost).on_click(cx.listener(move |ws, _, _, cx| {
                            let k = k.clone();
                            ws.sync_set(true, cx, move |c| {
                                c.off_projects.insert(k);
                            });
                        }))),
                ),
            );
        }
        for p in &report.twins {
            out = out.child(small(format!("{} isn't synced: another folder here is the same project.", p.display())));
        }
        for (name, why) in report.left.iter().take(20) {
            out = out.child(small(format!("{name} isn't synced: {why}.")));
        }
        if let Some(p) = report.put_aside.clone() {
            out = out.child(small("This device's own settings were replaced by the synced ones. The old ones are kept.".into())).child(div().flex().px(px(14.)).child(ui::button("sync-aside", "Show Them", None, ui::Btn::Ghost).on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&p)))));
        }

        // When.
        let pick = |id: String, label: &'static str, on: bool| {
            let sel = id.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel)
                .flex_1()
                .py(px(3.))
                .text_center()
                .whitespace_nowrap()
                .rounded(px(4.))
                .cursor_pointer()
                .when(on, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                .when(!on, |d| d.text_color(theme::fg_dim()).hover(|s| s.bg(theme::hover())))
                .child(label)
        };
        let group = || div().flex().gap(px(2.)).mx(px(14.)).p(px(2.)).rounded(px(5.)).border_1().border_color(theme::border_input());
        let auto = cfg.auto;
        out = out
            .child(self.sync_section("Auto sync"))
            .child(group().children([("sync-auto-on", "On", true), ("sync-auto-off", "Off", false)].map(|(id, label, to)| pick(id.into(), label, auto == to).on_click(cx.listener(move |ws, _, _, cx| ws.sync_set(to, cx, |c| c.auto = to))))))
            .when(auto, |d| d.child(group().children(EVERY.map(|(mins, label)| pick(format!("sync-every-{mins}"), label, cfg.every == mins).on_click(cx.listener(move |ws, _, _, cx| ws.sync_set(false, cx, |c| c.every = mins)))))))
            .child(small(if auto { "Also a little after OSKL Code opens. Sync Now works at any time.".into() } else { "Only when you press Sync Now (:syncnow).".into() }));

        // What.
        let tick = |id: String, on: bool, label: String, detail: &'static str| {
            let sel = id.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel)
                .flex()
                .items_start()
                .gap(px(8.))
                .px(px(14.))
                .py(px(3.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .child(div().pt(px(1.)).child(ui::check(on)))
                .child(div().flex().flex_col().flex_1().min_w_0().child(div().text_color(theme::fg()).child(label)).when(!detail.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(theme::fg_muted()).child(detail))))
        };
        let turn = |set: &mut BTreeSet<String>, id: &str, on: bool| {
            if on { set.insert(id.to_string()) } else { set.remove(id) };
        };
        out = out.child(self.sync_section("Synced on this device")).child(div().flex().flex_col().children(items::PARTS.map(|(id, label, detail)| {
            let on = !cfg.off.contains(id);
            tick(format!("sync-part-{id}"), on, label.into(), detail).on_click(cx.listener(move |ws, _, _, cx| ws.sync_set(!on, cx, |c| turn(&mut c.off, id, on))))
        })));
        let projects: BTreeSet<&String> = cfg.projects.keys().chain(&cfg.off_projects).collect();
        if !projects.is_empty() {
            out = out.child(self.sync_section("Projects")).child(div().flex().flex_col().children(projects.into_iter().map(|k| {
                let (on, key) = (!cfg.off_projects.contains(k), k.clone());
                tick(format!("sync-project-{k}"), on, items::project_name(k), "").on_click(cx.listener(move |ws, _, _, cx| {
                    let key = key.clone();
                    ws.sync_set(!on, cx, move |c| turn(&mut c.off_projects, &key, on));
                }))
            })));
        }
        out.child(div().flex().px(px(14.)).pt(px(12.)).child(ui::button("sync-off", "Disconnect…", None, ui::Btn::Ghost).debug_selector(|| "sync-off".into()).on_click(cx.listener(|ws, _, _, cx| ws.sync_disconnect(cx))))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use super::super::{Side, theme};
    use crate::sync::{self, Device, State};
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use std::time::Duration;

    fn sel(s: &str) -> &'static str {
        Box::leak(s.to_string().into_boxed_str())
    }

    fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
        cx.run_until_parked();
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        cx.debug_bounds(sel(s)).is_some()
    }

    fn click(cx: &mut VisualTestContext, s: &str) {
        assert!(shown(cx, s), "{s} is on screen");
        let at = cx.debug_bounds(sel(s)).unwrap().center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    /// Waits for what runs beside the window (git).
    fn until(cx: &mut VisualTestContext, what: &str, f: impl Fn(&mut VisualTestContext) -> bool) {
        for _ in 0..200 {
            cx.run_until_parked();
            if f(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("still not: {what} ({:?})", sync::shown());
    }

    fn synced(cx: &mut VisualTestContext) {
        until(cx, "synced", |_| sync::shown().state == State::Quiet && sync::shown().cfg.last > 0);
    }

    #[gpui::test]
    fn settings_come_from_another_device_and_a_clash_is_answered(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        let dir = std::env::temp_dir().join(format!("oskl-sync-ui-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("other/.config/oskl/notes/everywhere")).unwrap();
        let hub = dir.join("hub.git");
        assert!(crate::tools::quick("git").args(["init", "-q", "--bare"]).arg(&hub).status().unwrap().success());
        let other = Device { dir: dir.join("other/.config/oskl"), home: dir.join("other") };
        let theirs = |theme: &str| std::fs::write(other.dir.join("settings"), format!("theme = {theme}\nminimap = off\nfont_size = 15\n")).unwrap();
        theirs("nord");
        std::fs::write(other.dir.join("notes/everywhere/Plan.md"), "red\n").unwrap();
        sync::connect(&other, &hub.to_string_lossy(), false).unwrap();
        sync::run(&other).unwrap();

        ws.update_in(cx, |ws, w, cx| ws.select_side(Side::Settings, w, cx));
        click(cx, "settings-tab-sync");
        assert!(shown(cx, "sync-github") && !shown(cx, "sync-now"));
        // An address that isn't one says so.
        let type_in = |cx: &mut VisualTestContext, t: &str| {
            let t = t.to_string();
            ws.update(cx, |ws, cx| ws.sync.address.update(cx, |e, cx| e.set_text(&t, cx)));
            click(cx, "sync-address-go");
        };
        type_in(cx, "--upload-pack=x");
        until(cx, "refused", |cx| shown(cx, "sync-why"));
        type_in(cx, &hub.to_string_lossy());
        synced(cx);
        // Pulled by itself: this window has the other device's settings, and writes them back.
        assert_eq!(theme::current().id(), "nord");
        ws.read_with(cx, |ws, _| assert!(!ws.settings.minimap && ws.font_size == 15. && ws.settings.font_size == 15.));
        ws.read_with(cx, |ws, _| ws.settings.save());
        assert!(shown(cx, "sync-now") && !shown(cx, "status-sync"));
        let here = Device::here().unwrap();
        assert_eq!(std::fs::read_to_string(here.dir.join("notes/everywhere/Plan.md")).unwrap(), "red\n");

        // Both change the theme.
        theirs("light");
        sync::run(&other).unwrap();
        ws.update(cx, |ws, cx| ws.set_theme(theme::Theme::from_id("dracula"), cx));
        click(cx, "sync-now");
        until(cx, "asked", |_| sync::shown().report.clashes.len() == 1);
        assert_eq!(theme::current().id(), "dracula", "until it's answered nothing changes");
        assert!(shown(cx, "status-sync"));
        click(cx, "sync-choose-0");
        until(cx, "the question", |cx| shown(cx, "dialog-card"));
        assert!(!shown(cx, "dialog-button-Keep Both"), "only for notes");
        click(cx, "dialog-button-Use the Other");
        until(cx, "answered", |_| sync::shown().report.asks() == 0 && theme::current().id() == "light");
        assert!(!shown(cx, "status-sync"));

        // Left out here, and how often.
        click(cx, "sync-every-60");
        assert_eq!(sync::shown().cfg.every, 60);
        click(cx, "sync-auto-off");
        assert!(!sync::shown().cfg.auto && !shown(cx, "sync-every-60"));
        click(cx, "sync-part-look");
        assert!(sync::shown().cfg.off.contains("look"));
        sync::disconnect(&here);
        sync::show(|_| {});
        assert!(shown(cx, "sync-github"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
