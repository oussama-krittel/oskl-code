//! The window's shell: the project and repository menu, the window color, the start screen
//! of an empty pane or split, zen mode and the hints that follow ⌘K. A child of `workspace`, so
//! it works on the same private state.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

/// Below this window width (interface pixels) the sidebar lies over the stage instead of beside it.
const OVERLAY_W: f32 = 600.;
/// Below this stage width side-by-side splits stack.
const STACK_W: f32 = 560.;
/// Below this stage width the toolbar drops its title and shortens the search field.
const COMPACT_W: f32 = 780.;
/// Below these the other modes show their icon only, then all of them.
const MODE_ICONS_W: f32 = 570.;
const ALL_ICONS_W: f32 = 440.;
/// How long ⌘K waits before listing what can follow it, so a quick chord stays quiet.
const CHORD_DELAY_MS: u64 = 450;

#[derive(Default)]
pub(super) struct Shell {
    /// Only the focused editor shows.
    pub zen: bool,
    /// The note that says how to leave zen mode, while it is up.
    zen_note: Option<Task<()>>,
    /// The window is narrow enough for the sidebar to lie over the editor / for splits to stack.
    pub overlay: bool,
    pub stack: bool,
    /// The stage is narrow: the toolbar keeps only its controls.
    pub compact: bool,
    /// Modes as icons: the ones not in use, and the one in use too.
    pub mode_icons: (bool, bool),
    /// The project switcher is open.
    pub project_menu: bool,
    /// The bottom panel shows the problems instead of a command's output.
    pub problems: bool,
    /// ⌘K has waited long enough for its hints to show.
    chord_ready: bool,
    chord_task: Option<Task<()>>,
    /// The window's tint (0xRRGGBB), saved with the project.
    pub color: Option<u32>,
    /// Custom… in the project menu: the hex field, and the color to go back to on Esc.
    pub color_input: Option<(Entity<Editor>, Option<u32>, Subscription)>,
    /// The tab each mode had in front last.
    pub mode_tabs: std::collections::HashMap<super::ws_chrome::Mode, usize>,
    /// The project's Markdown files, newest first, for the root and file list they were read for.
    pub documents: std::cell::RefCell<((PathBuf, usize), Vec<String>)>,
    /// Where Review's queue comes from.
    /// The branch picked to review changes against.
    pub review_base: Option<String>,
    pub review_source: super::ws_chrome::ReviewSource,
    /// Each split's row of tabs: how far it's scrolled, and the tab last brought into view.
    pub tab_rows: std::cell::RefCell<std::collections::HashMap<usize, (ScrollHandle, Option<usize>)>>,
}

/// Window colors to pick from: mid tones that stay soft once mixed into the window's surface.
pub(super) const WINDOW_COLORS: [(&str, u32); 8] = [
    ("blue", 0x5b7db1),
    ("teal", 0x3f8f8a),
    ("green", 0x5f8f4e),
    ("amber", 0xb08a3e),
    ("clay", 0xb5674d),
    ("rose", 0xa65d7a),
    ("violet", 0x7c6bb0),
    ("gray", 0x6b7280),
];

/// How strongly the color shows on the window's surface: enough to spot the window, not enough to tire the eye.
const TINT: f32 = 0.16;

/// "#3f8f8a", "3f8f8a", "#38a" or a preset's name → 0xRRGGBB.
pub(super) fn parse_window_color(text: &str) -> Option<u32> {
    let t = text.trim().to_ascii_lowercase();
    if let Some((_, c)) = WINDOW_COLORS.iter().find(|(n, _)| *n == t) {
        return Some(*c);
    }
    let hex = t.strip_prefix('#').unwrap_or(&t);
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => u32::from_str_radix(&hex.chars().flat_map(|c| [c, c]).collect::<String>(), 16).ok(),
        _ => None,
    }
}

pub(super) fn shortcut(name: &str, fallback: &str) -> String {
    crate::keybindings::shortcut_label(name).unwrap_or_else(|| fallback.to_string())
}

impl Workspace {
    pub(super) fn measure_shell(&mut self, window: &Window) {
        let w = window.viewport_size().width / gpui::px(1.) / ui::scale();
        self.shell.overlay = w < OVERLAY_W;
        let side = if self.side_visible && !self.shell.overlay && !self.shell.zen { self.side_w.min((w - 300.).max(200.)) } else { 0. };
        let stage = w - side;
        self.shell.stack = stage < STACK_W;
        self.shell.compact = stage < COMPACT_W;
        self.shell.mode_icons = (stage < MODE_ICONS_W, stage < ALL_ICONS_W);
    }

    // ------------------------------------------------------------------ zen mode

    pub(super) fn toggle_zen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_zen(!self.shell.zen, window, cx);
    }

    pub(super) fn set_zen(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.shell.zen = on;
        self.shell.project_menu = false;
        self.shell.zen_note = on.then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                this.update(cx, |ws, cx| {
                    ws.shell.zen_note = None;
                    cx.notify();
                })
                .ok();
            })
        });
        // Whatever had the keyboard may have just gone from view.
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Esc in zen mode.
    pub(super) fn exit_zen(&mut self, _: &ExitZen, window: &mut Window, cx: &mut Context<Self>) {
        // A terminal's program may want its Esc.
        if self.active.and_then(|a| self.tabs.get(a)).is_some_and(|t| matches!(t.kind, TabKind::Terminal(_))) {
            return cx.propagate();
        }
        self.set_zen(false, window, cx);
    }

    pub(super) fn render_zen_note(&self) -> Option<AnyElement> {
        self.shell.zen_note.as_ref()?;
        Some(
            div()
                .absolute()
                .bottom(px(16.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("zen-note")
                        .debug_selector(|| "zen-note".into())
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(theme::r_lg())
                        .bg(theme::bg_popup())
                        .border_1()
                        .border_color(theme::border())
                        .shadow_lg()
                        .text_size(theme::text_md())
                        .text_color(theme::fg_bright())
                        .child("Zen mode. ⌘K Z or Esc brings everything back."),
                )
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------------ hints after ⌘K

    /// The keys typed so far changed: after ⌘K, the hints come up once it has waited a moment;
    /// when the chord is done or cancelled they go.
    pub(super) fn chord_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let after_cmd_k = window.pending_input_keystrokes().is_some_and(|keys| {
            matches!(keys, [k] if k.key == "k" && k.modifiers.platform && !k.modifiers.control && !k.modifiers.alt && !k.modifiers.shift)
        });
        if !after_cmd_k {
            self.shell.chord_task = None;
            if std::mem::take(&mut self.shell.chord_ready) {
                cx.notify();
            }
            return;
        }
        if self.shell.chord_ready || self.shell.chord_task.is_some() {
            return;
        }
        self.shell.chord_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(CHORD_DELAY_MS)).await;
            this.update_in(cx, |ws, window, cx| {
                ws.shell.chord_task = None;
                ws.shell.chord_ready = window.has_pending_keystrokes();
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn render_chord_hints(&self, window: &Window) -> Option<AnyElement> {
        if !self.shell.chord_ready {
            return None;
        }
        let typed = window.pending_input_keystrokes()?;
        let head = typed.iter().map(|k| crate::keybindings::label(&k.unparse(gpui::OperatingSystem::Mac))).collect::<Vec<_>>().join(" ");
        let rows = crate::keybindings::follow_ups(window);
        let row = |key: String, what: String| {
            div()
                .id(SharedString::from(format!("chord-{key}")))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().w(px(48.)).flex().child(ui::kbd(key)))
                .child(div().text_color(theme::fg()).whitespace_nowrap().child(what))
        };
        Some(
            div()
                .id("chord-hints")
                .debug_selector(|| "chord-hints".into())
                .absolute()
                .bottom(px(GAP * 2.))
                .left(px(GAP * 2.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(12.))
                .bg(theme::bg_popup())
                .border_1()
                .border_color(theme::border())
                .rounded(theme::r_lg())
                .shadow_lg()
                .text_size(theme::text_md())
                .child(div().flex().gap(px(6.)).items_center().text_color(theme::fg_bright()).child(ui::kbd(head)).child("then"))
                .children(rows.into_iter().map(|(k, d)| row(k, d)))
                .child(row("Esc".into(), "Cancel".into()))
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------------ project and repository menu

    /// Recent projects other than this one, as the switcher and the start screen list them.
    fn recent_projects(&self, cx: &App) -> Vec<PathBuf> {
        let current = self.root(cx);
        let is_temp = |f: &Path| f.starts_with(std::env::temp_dir()) || f.starts_with("/private/tmp") || f.starts_with("/tmp") || f.starts_with("/private/var/folders");
        self.settings.recent_folders.iter().filter(|f| f.is_dir() && !is_temp(f) && **f != current).cloned().collect()
    }


    /// The project switcher: this project, the recent ones, and the ways to open another.
    pub(super) fn render_project_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shell.project_menu || self.shell.zen {
            return None;
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let heading = |text: &str| div().px(px(12.)).pt(px(6.)).pb(px(2.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(text.to_string());
        let row = |id: SharedString, icon: &'static str, label: String, detail: String| {
            ui::menu_item(id.clone(), true)
                .debug_selector(move || id.to_string())
                .child(ui::small_icon(icon, theme::fg_dim()))
                .child(div().flex_none().max_w(px(150.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(detail))
        };
        let name = self.root(cx).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let recent: Vec<PathBuf> = self.recent_projects(cx).into_iter().take(8).collect();
        let (open, new_window) = (shortcut("OpenFolder", "⌘O"), shortcut("OpenFolderNewWindow", "⌘⇧N"));
        let tail = |label: &str, keys: String| (label.to_string(), keys);
        let (open_row, new_row) = (tail("Open folder…", open), tail("New window…", new_window));
        // Placed by an outer box: the kit's scrollbar wraps the menu in one that drops `absolute`,
        // which put the menu in the window's flow and squeezed everything above it.
        let menu = ui::menu()
                .id("project-menu")
                .debug_selector(|| "project-menu".into())
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .h_auto()
                .max_h(relative(1.))
                .id("project-menu-scroll")
                .overflow_y_scrollbar()
                .children(self.render_repo_section(cx))
                .when(self.has_project, |d| d.child(heading("This window")).child(row("project-current".into(), "folder", name, "open now".into())).child(self.render_color_row(cx)))
                .when(!recent.is_empty(), |d| d.child(heading("Recent projects")))
                .children(recent.into_iter().enumerate().map(|(i, dir)| {
                    let label = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let parent = dir.parent().map(|p| p.to_string_lossy().replacen(&home, "~", 1)).unwrap_or_default();
                    row(SharedString::from(format!("project-recent-{i}")), "folder", label, parent).on_click(cx.listener(move |ws, _, w, cx| {
                        ws.shell.project_menu = false;
                        ws.switch_project(dir.clone(), w, cx);
                    }))
                }))
                .child(ui::menu_separator())
                .child(row("project-open".into(), "open", open_row.0, open_row.1).on_click(cx.listener(|ws, _, w, cx| {
                    ws.shell.project_menu = false;
                    ws.open_folder(&OpenFolder, w, cx);
                })))
                .child(row("project-add-folder".into(), "new-folder", "Add Folder to Workspace…".into(), String::new()).on_click(cx.listener(|ws, _, w, cx| {
                    ws.shell.project_menu = false;
                    ws.add_folder_prompt(w, cx);
                })))
                .child(row("project-new-window".into(), "plus", new_row.0, new_row.1).on_click(cx.listener(|ws, _, w, cx| {
                    ws.shell.project_menu = false;
                    ws.pick_folder(true, w, cx);
                })));
        Some(
            div()
                .absolute()
                .top(px(TOOLBAR_H + 52.))
                .bottom(px(GAP * 4.))
                .when(!self.settings.sidebar_right, |d| d.left(px(GAP)))
                .when(self.settings.sidebar_right, |d| d.right(px(GAP)))
                .w(px(300.))
                .max_w(relative(0.96))
                .flex()
                .flex_col()
                .child(menu)
                .into_any_element(),
        )
    }

    /// The repository menu's part: every repository of the workspace (the one in use checked;
    /// picking one makes it the one Review, History, pull requests and the terminal use), then
    /// what the old status bar's branch and sync items did.
    fn render_repo_section(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.has_project {
            return Vec::new();
        }
        let heading = |text: &str| div().px(px(12.)).pt(px(6.)).pb(px(2.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(text.to_string()).into_any_element();
        let current = self.git.read(cx).root.clone();
        let mut out = Vec::new();
        if self.repos.len() > 1 {
            out.push(heading("Repositories"));
            for (i, repo) in self.repos.iter().enumerate() {
                let r = repo.read(cx);
                let (root, on) = (r.root.clone(), r.root == current);
                let sel = format!("repo-item-{}", r.name());
                out.push(
                    ui::menu_item(("repo-item", i), true)
                        .debug_selector(move || sel)
                        .child(div().flex_none().w(px(12.)).text_color(theme::fg_dim()).child(if on { "✓" } else { "" }))
                        .child(ui::small_icon("git", theme::fg_dim()))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(r.name()))
                        .child(div().flex_none().max_w(px(120.)).overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(r.branch_label()))
                        .on_click(cx.listener(move |ws, _, w, cx| {
                            ws.shell.project_menu = false;
                            ws.select_repo(&root, w, cx);
                            if ws.side == Side::History {
                                ws.show_history(w, cx);
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }
        let st = &self.git.read(cx).status;
        let sync = match (st.behind, st.ahead) {
            (0, 0) => String::new(),
            (b, a) => format!("↓{b} ↑{a}"),
        };
        let act = |id: &'static str, icon: &'static str, label: &'static str, detail: String, cmd: &'static str, cx: &mut Context<Self>| {
            ui::menu_item(id, true)
                .debug_selector(move || id.to_string())
                .child(ui::small_icon(icon, theme::fg_dim()))
                .child(div().flex_1().child(label))
                .child(div().flex_none().font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(detail))
                .on_click(cx.listener(move |ws, _, w, cx| {
                    ws.shell.project_menu = false;
                    if cmd.ends_with(' ') {
                        ws.open_cmd(CmdMode::Command, cmd, w, cx);
                    } else {
                        ws.run_command(cmd, w, cx);
                    }
                    cx.notify();
                }))
                .into_any_element()
        };
        out.push(heading(&format!("Git: {}", self.git.read(cx).name())));
        out.push(act("status-branch", "git", "Switch branch…", self.git.read(cx).branch_label(), "checkout ", cx));
        out.push(act("status-sync", "arrow-down", "Pull", sync, "pull", cx));
        out.push(act("repo-push", "arrow-up", "Push", String::new(), "push", cx));
        out.push(act("repo-fetch", "fetch", "Fetch", String::new(), "fetch", cx));
        out.push(ui::menu_separator().into_any_element());
        out
    }

    /// The window's own surface (sidebar, toolbar, the gaps between cards): the window color
    /// mixed in, if there is one.
    pub(super) fn chrome_bg(&self) -> Hsla {
        match self.shell.color {
            Some(c) => theme::bg_side().blend(Hsla::from(rgb(c)).opacity(TINT)),
            None => theme::bg_side(),
        }
    }

    /// Sets this window's color (None: the theme's) and saves it with the project.
    pub(super) fn set_window_color(&mut self, color: Option<u32>, cx: &mut Context<Self>) {
        self.shell.color = color;
        self.save_session(cx);
        cx.notify();
    }

    /// Custom…: a hex field under the swatches; the bars follow what's typed while it is valid.
    fn start_color_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.shell.color;
        let input = cx.new(|cx| {
            let mut ed = Editor::new(EditorMode::SingleLine, cx);
            ed.placeholder = "#rrggbb".into();
            ed.set_text(&before.map(|c| format!("#{c:06x}")).unwrap_or_else(|| "#".into()), cx);
            let len = ed.buf.len();
            ed.select_range(len..len, cx);
            ed
        });
        let sub = cx.subscribe_in(&input, window, |ws, input, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Changed => {
                if let Some(c) = parse_window_color(&input.read(cx).text()) {
                    ws.shell.color = Some(c);
                    cx.notify();
                }
            }
            EditorEvent::Submit => {
                let text = input.read(cx).text();
                match parse_window_color(&text) {
                    Some(c) => {
                        ws.shell.color_input = None;
                        ws.shell.project_menu = false;
                        ws.set_window_color(Some(c), cx);
                        ws.focus_active(window, cx);
                    }
                    None => ws.flash(format!("Not a color: {}. Use #rrggbb", text.trim()), true, cx),
                }
            }
            EditorEvent::Cancel => {
                ws.shell.project_menu = false;
                ws.cancel_color_input(cx);
                ws.focus_active(window, cx);
            }
            _ => {}
        });
        window.focus(&input.read(cx).focus_target(cx), cx);
        self.shell.color_input = Some((input, before, sub));
        cx.notify();
    }

    /// Leaves Custom… and puts back the color from before it.
    /// True when it was open (then the field that had focus is gone).
    pub(super) fn cancel_color_input(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((_, before, _)) = self.shell.color_input.take() else { return false };
        self.shell.color = before;
        cx.notify();
        true
    }

    /// `:window-color <#rrggbb | name | off>`.
    pub(super) fn set_window_color_from(&mut self, text: &str, cx: &mut Context<Self>) {
        match text.trim() {
            "off" | "none" | "" => self.set_window_color(None, cx),
            t => match parse_window_color(t) {
                Some(c) => self.set_window_color(Some(c), cx),
                None => self.flash(format!("Not a color: {t}. Use #rrggbb or one of: {}", WINDOW_COLORS.map(|(n, _)| n).join(", ")), true, cx),
            },
        }
    }

    /// The window color: none, the presets, and any other through the command line.
    fn render_color_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.shell.color;
        let swatch = |id: SharedString, fill: Option<u32>, tip: String| {
            let on = fill == current;
            div()
                .id(id.clone())
                .debug_selector(move || id.to_string())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(18.))
                .rounded_full()
                .border_2()
                .border_color(if on { theme::fg_bright() } else { gpui::transparent_black() })
                .tooltip(ui::tooltip_text(tip))
                .child(match fill {
                    Some(c) => div().size(px(12.)).rounded_full().bg(rgb(c)).into_any_element(),
                    None => div().size(px(12.)).rounded_full().border_1().border_color(theme::fg_muted()).into_any_element(),
                })
                .on_click(cx.listener(move |ws, _, _, cx| ws.set_window_color(fill, cx)))
        };
        let custom = current.filter(|c| !WINDOW_COLORS.iter().any(|(_, p)| p == c));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .px(px(12.))
            .py(px(4.))
            .child(div().flex_none().mr(px(4.)).text_color(theme::fg_muted()).text_size(theme::text_sm()).child("Color"))
            .child(swatch("window-color-none".into(), None, "No color".into()))
            .children(WINDOW_COLORS.iter().map(|(n, c)| swatch(format!("window-color-{n}").into(), Some(*c), format!("{}{}", n[..1].to_uppercase(), &n[1..]))))
            .children(custom.map(|c| swatch("window-color-custom".into(), Some(c), format!("#{c:06x}"))))
            .child(
                div()
                    .id("window-color-other")
                    .debug_selector(|| "window-color-other".into())
                    .flex_none()
                    .px(px(8.))
                    .h(theme::h_mini())
                    .rounded(theme::r_sm())
                    .text_size(theme::text_sm())
                    .text_color(theme::fg_dim())
                    .hover(|s| s.bg(theme::ghost_hover()))
                    .tooltip(ui::tooltip("Any color: type #rrggbb"))
                    .child("Custom…")
                    .on_click(cx.listener(|ws, _, w, cx| ws.start_color_input(w, cx))),
            )
            .children(self.shell.color_input.as_ref().map(|(input, _, _)| {
                div()
                    .id("window-color-input")
                    .debug_selector(|| "window-color-input".into())
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .mt(px(2.))
                    .child(ui::field(input.clone(), true).flex_1())
                    .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("↵ keep · esc cancel"))
            }))
            .into_any_element()
    }


    // ------------------------------------------------------------------ start screen

    fn start_row(&self, key: &'static str, pane: usize, label: &str, keys: &str, cx: &mut Context<Self>, act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Stateful<Div> {
        let sel = format!("start-{key}-{pane}");
        ui::row(SharedString::from(sel.clone()), false, false)
            .debug_selector(move || sel.clone())
            .h(theme::row_h() + px(4.))
            .text_color(theme::fg())
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(label.to_string()))
            .children(keys.split(" or ").filter(|k| !k.is_empty()).map(|k| ui::kbd(k.to_string())))
            .on_click(cx.listener(move |ws, _, w, cx| {
                ws.set_focused_pane(pane);
                act(ws, w, cx);
            }))
    }

    /// An empty pane or split: what the project is, and what to do next.
    pub(super) fn render_start(&self, pane: usize, cx: &mut Context<Self>) -> AnyElement {
        let name = self.root(cx).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let branch = self.git.read(cx).branch_label();
        let nothing = if self.panes.len() > 1 { "Nothing is open in this split yet." } else { "Nothing is open yet." };
        let heading = |text: &str| div().mb(px(6.)).text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_muted()).child(text.to_string());
        let command = format!("{} or :", shortcut("CommandPalette", "⌘;"));

        let start = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(220.))
            .child(heading("Start here"))
            .child(self.start_row("file", pane, "Go to file", &shortcut("FindFile", "⌘P"), cx, |ws, w, cx| ws.open_cmd(CmdMode::Files, "", w, cx)))
            .child(self.start_row("new-file", pane, "New file", &shortcut("NewUntitled", "⌘N"), cx, |ws, w, cx| ws.new_untitled(None, w, cx)))
            .child(self.start_row("command", pane, "Command line", &command, cx, |ws, w, cx| ws.open_cmd(CmdMode::Command, "", w, cx)))
            .child(self.start_row("search", pane, "Search in files", &shortcut("SearchAll", "⇧⌘F"), cx, |ws, w, cx| ws.search_all(&SearchAll, w, cx)))
            .child(self.start_row("git", pane, "Source control", &shortcut("ShowGit", "⌃⇧G"), cx, |ws, w, cx| ws.show_git(&ShowGit, w, cx)))
            .child(self.start_row("terminal", pane, "Terminal in this split", &shortcut("NewTerminal", "⌘T"), cx, |ws, w, cx| ws.open_terminal_view(None, w, cx)))
            .child(self.start_row("split", pane, "Split right", &shortcut("SplitRight", "⌘\\"), cx, |ws, w, cx| ws.split(true, w, cx)))
            .child(self.start_row("keys", pane, "Every shortcut", &shortcut("ShowKeysPanel", "⌘K ⌘S"), cx, |ws, w, cx| ws.show_keys_panel(&ShowKeysPanel, w, cx)));

        // What to carry on with: files left recently, then the documents changed last.
        let root = self.root(cx);
        let recent: Vec<String> = self.recent.iter().filter(|p| p.starts_with(&root) && p.is_file()).take(4).map(|p| self.rel(p, cx)).collect();
        let docs: Vec<String> = self.documents(cx).into_iter().filter(|d| !recent.contains(d)).take(5).collect();
        let list = |title: &str, key: &'static str, rels: Vec<String>, cx: &mut Context<Self>| {
            let rows: Vec<_> = rels
                .into_iter()
                .enumerate()
                .map(|(ix, rel)| {
                    let path = root.join(&rel);
                    ui::row(SharedString::from(format!("start-{key}-{pane}-{ix}")), false, false)
                        .debug_selector(move || format!("start-{key}-{pane}-{ix}"))
                        .h(theme::row_h() + px(4.))
                        .child(ui::file_icon(&rel))
                        .child(div().flex_none().max_w(relative(0.6)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(ui::file_name(&rel).to_string()))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(ui::file_dir(&rel).to_string()))
                        .on_click(cx.listener(move |ws, _, w, cx| {
                            ws.set_focused_pane(pane);
                            ws.open_file(path.clone(), None, false, w, cx);
                        }))
                })
                .collect();
            (!rows.is_empty()).then(|| div().flex().flex_col().w_full().child(heading(title)).children(rows))
        };
        let (recent, docs) = (list("Recent files", "recent", recent, cx), list("Documents", "doc", docs, cx));

        // Recent projects are on the screen shown before a project is open, not here.
        let sel = format!("start-screen-{pane}");
        div()
            .id(SharedString::from(sel.clone()))
            .debug_selector(move || sel.clone())
            .size_full()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .items_center()
            .bg(theme::bg_editor())
            .text_size(theme::text_lg())
            .text_color(theme::fg_dim())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_x(px(32.))
                    .gap_y(px(24.))
                    .w_full()
                    .max_w(px(360.))
                    .my_auto()
                    .flex_none()
                    .p(px(24.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().text_size(theme::text_2xl()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child("OSKL Code"))
                            .child(div().child(if branch.is_empty() { format!("{name}. {nothing}") } else { format!("{name}, on {branch}. {nothing}") })),
                    )
                    .children(recent)
                    .children(docs)
                    .child(start),
            )
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;

#[cfg(test)]
mod color_tests {
    use super::parse_window_color;

    #[test]
    fn window_colors_parse() {
        assert_eq!(parse_window_color("#3F8F8A"), Some(0x3f8f8a));
        assert_eq!(parse_window_color("3f8f8a"), Some(0x3f8f8a));
        assert_eq!(parse_window_color("#38a"), Some(0x3388aa));
        assert_eq!(parse_window_color("Teal"), Some(0x3f8f8a));
        assert_eq!(parse_window_color("#12345"), None);
        assert_eq!(parse_window_color("red-ish"), None);
    }
}
