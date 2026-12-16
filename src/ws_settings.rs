//! Settings: theme, zoom, editor switches, and the Settings page with its Shortcuts. A child of `workspace`.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::ws_chrome::Mode;
use super::*;

/// A page of Settings (the shortcuts are `Side::Keys`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsPage {
    Appearance,
    Editor,
    PullRequests,
    Window,
}

/// The themes as listed: OSKL's own, then the popular ones, dark then light.
pub(super) fn theme_groups() -> [(&'static str, Vec<theme::Theme>); 3] {
    let (calm, popular): (Vec<_>, Vec<_>) = theme::Theme::all().into_iter().filter(|t| matches!(t, theme::Theme::Palette(_))).partition(|t| t.id().starts_with("calm"));
    [
        ("OSKL", calm.into_iter().chain(theme::Theme::CLASSIC).collect()),
        ("Popular dark", popular.iter().copied().filter(|t| t.is_dark()).collect()),
        ("Popular light", popular.into_iter().filter(|t| !t.is_dark()).collect()),
    ]
}

/// A group's name over it.
fn caption_text(title: &str) -> Div {
    div().text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_muted()).child(title.to_string())
}

/// A named group of settings: its rows in one card, a line between them.
fn group(title: &str, rows: Vec<AnyElement>) -> AnyElement {
    let n = rows.len();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(caption_text(title))
        .child(ui::card().children(rows.into_iter().enumerate().map(|(i, r)| div().when(i + 1 < n, |d| d.border_b_1().border_color(theme::border())).child(r))))
        .into_any_element()
}

/// A setting: what it is and a line about it, then its control on the right.
fn setting_line(label: &str, detail: &str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(16.))
        .px(px(14.))
        .py(px(10.))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().text_color(theme::fg()).child(label.to_string())).child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(detail.to_string())))
        .child(control)
}

impl Workspace {
    pub(super) fn set_diffs_changes_only(&mut self, on: bool, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            match &tab.kind {
                TabKind::Diff(d) => d.update(cx, |d, cx| d.set_changes_only(on, cx)),
                TabKind::DiffEdit(d) => d.update(cx, |d, cx| d.right.update(cx, |r, cx| r.set_changes_only(on, cx))),
                TabKind::Pr(p) => p.update(cx, |p, cx| p.diff_changes_only(on, cx)),
                TabKind::Commit(c) => {
                    if let Some(d) = c.read(cx).diff.clone() {
                        d.update(cx, |d, cx| d.set_changes_only(on, cx));
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn set_diffs_inline(&mut self, on: bool, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            match &tab.kind {
                TabKind::Diff(d) => d.update(cx, |d, cx| d.set_inline(on, cx)),
                TabKind::DiffEdit(d) => d.update(cx, |d, cx| d.set_inline(on, cx)),
                TabKind::Pr(p) => p.update(cx, |p, cx| p.diff_inline(on, cx)),
                TabKind::Commit(c) => {
                    if let Some(d) = c.read(cx).diff.clone() {
                        d.update(cx, |d, cx| d.set_inline(on, cx));
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn toggle_blame(&mut self, _: &ToggleBlame, _: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active.and_then(|a| self.tabs.get(a)) else { return };
        match &tab.kind {
            TabKind::Editor(e) => {
                let on = e.update(cx, |e, cx| {
                    e.blame_gutter = !e.blame_gutter;
                    cx.notify();
                    e.blame_gutter
                });
                self.blame_default = on;
            }
            TabKind::Diff(d) => {
                let on = d.update(cx, |d, cx| {
                    d.toggle_blame(cx);
                    d.show_blame
                });
                self.blame_default = on;
            }
            TabKind::DiffEdit(d) => {
                let on = !d.read(cx).right.read(cx).blame_gutter;
                d.update(cx, |d, cx| d.set_blame(on, cx));
                self.blame_default = on;
            }
            TabKind::Commit(_) | TabKind::Terminal(_) | TabKind::Merge(_) | TabKind::Preview(_) | TabKind::Db(_) | TabKind::Api(_) | TabKind::Git(_) | TabKind::Pr(_) => {}
        }
        self.settings.blame_default = self.blame_default;
        self.settings.save();
    }

    pub(super) fn zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.font_size = if delta == 0. { 12. } else { (self.font_size + delta).clamp(8., 32.) };
        let size = self.font_size;
        ui::set_code_size(size);
        // Editors read it as they draw, wherever they are (a request's body, a query).
        cx.refresh_windows();
        for tab in &self.tabs {
            match &tab.kind {
                TabKind::Diff(d) => {
                    d.update(cx, |d, cx| {
                        d.font_size = size;
                        cx.notify();
                    });
                }
                TabKind::Pr(v) => {
                    let diff = v.update(cx, |v, _| {
                        v.font_size = size;
                        v.diff.clone()
                    });
                    if let Some(d) = diff {
                        d.update(cx, |d, cx| {
                            d.font_size = size;
                            cx.notify();
                        });
                    }
                }
                // The Git page's diff beside its lists, staged (read-only) or not (editable).
                TabKind::Git(g) => {
                    let diff = g.update(cx, |g, _| {
                        g.font_size = size;
                        g.diff.clone()
                    });
                    if let Some(d) = diff {
                        d.update(cx, |d, cx| {
                            d.font_size = size;
                            cx.notify();
                        });
                    }
                }
                // A branch comparison's diff, beside its files.
                TabKind::Commit(v) => {
                    let diff = v.update(cx, |v, _| {
                        v.font_size = size;
                        v.diff.clone()
                    });
                    if let Some(d) = diff {
                        d.update(cx, |d, cx| {
                            d.font_size = size;
                            cx.notify();
                        });
                    }
                }
                TabKind::Terminal(t) => {
                    t.update(cx, |t, cx| {
                        t.font_size = size;
                        cx.notify();
                    });
                }
                TabKind::Preview(v) => {
                    v.update(cx, |v, cx| v.set_font_size(size, cx));
                }
                _ => {}
            }
        }
        self.settings.font_size = size;
        self.settings.save();
        self.flash(format!("Font size {size}"), false, cx);
    }

    pub(super) fn show_keys(&mut self, cx: &mut Context<Self>) {
        self.show_output("Key bindings (also in the ⌨ sidebar tab)".into(), &keymap::as_text(), false, cx);
    }

    pub(super) fn show_keys_panel(&mut self, _: &ShowKeysPanel, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Side::Keys, window, cx);
    }

    /// ⌘⇧+ / ⌘⇧− / ⌘⇧0: zoom the interface (panels, tabs, bars), leaving code text as it is.
    pub(super) fn ui_zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        use crate::settings::{UI_ZOOM_MAX, UI_ZOOM_MIN, UI_ZOOM_STEP};
        let next = if delta == 0. { 1. } else { ((ui::scale() + delta * UI_ZOOM_STEP) * 10.).round() / 10. };
        ui::set_scale(next.clamp(UI_ZOOM_MIN, UI_ZOOM_MAX));
        theme::sync_kit(cx);
        self.settings.save();
        self.flash(format!("Interface {}%", (ui::scale() * 100.).round()), false, cx);
        cx.refresh_windows();
    }

    pub(super) fn set_theme(&mut self, t: theme::Theme, cx: &mut Context<Self>) {
        theme::set(t);
        theme::sync_kit(cx);
        self.settings.save();
        cx.refresh_windows();
    }

    /// ⌘, and the gear: Settings in the stage, or back to what was there.
    pub(super) fn show_settings(&mut self, _: &ShowSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_settings(window, cx);
    }

    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_shown() {
            (self.side, self.side_visible) = self.settings_back;
            self.theme_hover = None;
            self.focus_active(window, cx);
            return cx.notify();
        }
        self.open_settings(Side::Settings, window, cx);
    }

    /// Settings fills the stage while its sidebar (the list of its pages) is out.
    pub(super) fn settings_shown(&self) -> bool {
        self.side_visible && !self.shell.zen && matches!(self.side, Side::Settings | Side::Keys)
    }

    /// Opens a page of Settings (`Side::Keys` for the shortcuts), remembering the sidebar to go
    /// back to.
    pub(super) fn open_settings(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_shown() {
            self.settings_back = (if matches!(self.side, Side::Settings | Side::Keys) { Side::Files } else { self.side }, self.side_visible);
        }
        self.shell.zen = false;
        self.side_visible = true;
        self.side = side;
        self.focus_sidebar(window, cx);
    }

    /// A tab brought to the front leaves Settings for the sidebar of the tab's mode.
    pub(super) fn leave_settings_for(&mut self, mode: Mode) {
        if matches!(self.side, Side::Settings | Side::Keys) {
            self.theme_hover = None;
            self.side = match mode {
                Mode::Code => Side::Files,
                Mode::Review => Side::Git,
                Mode::History => Side::History,
                Mode::Data => Side::Databases,
                Mode::Api => Side::Api,
            };
        }
    }

    /// Settings' sidebar: its pages.
    pub(super) fn render_settings_nav(&self, cx: &mut Context<Self>) -> AnyElement {
        let item = |id: &'static str, icon: &'static str, label: &'static str, page: Option<SettingsPage>, cx: &mut Context<Self>| {
            let on = match page {
                Some(p) => self.side == Side::Settings && self.settings_page == p,
                None => self.side == Side::Keys,
            };
            ui::row(id, on, true)
                .debug_selector(move || id.to_string())
                .mx(px(8.))
                .child(ui::small_icon(icon, if on { theme::fg_bright() } else { theme::fg_dim() }))
                .child(div().flex_1().text_color(if on { theme::fg_bright() } else { theme::fg() }).child(label))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    let side = match page {
                        Some(p) => {
                            ws.settings_page = p;
                            Side::Settings
                        }
                        None => Side::Keys,
                    };
                    ws.open_settings(side, window, cx);
                }))
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(ui::panel_header("Settings"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .pt(px(2.))
                    .child(item("settings-nav-appearance", "eye", "Appearance", Some(SettingsPage::Appearance), cx))
                    .child(item("settings-nav-editor", "pencil", "Editor", Some(SettingsPage::Editor), cx))
                    .child(item("settings-nav-prs", "pull-request", "Pull requests", Some(SettingsPage::PullRequests), cx))
                    .child(item("settings-nav-window", "sidebar", "Window", Some(SettingsPage::Window), cx))
                    .child(item("settings-nav-shortcuts", "keyboard", "Shortcuts", None, cx)),
            )
            .into_any_element()
    }

    /// The Settings page in the stage: the one picked in its sidebar.
    pub(super) fn render_settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let (title, detail) = match (self.side, self.settings_page) {
            (Side::Keys, _) => ("Shortcuts", "Every key, and the letters for directions. Click a key to change it."),
            (_, SettingsPage::Appearance) => ("Appearance", "Point at a theme to see it on code, a diff and a terminal. Click it to use it."),
            (_, SettingsPage::Editor) => ("Editor", "How files open, save and show."),
            (_, SettingsPage::PullRequests) => ("Pull requests", "What OSKL tells you about yours."),
            (_, SettingsPage::Window) => ("Window", "How big things are, and where they sit."),
        };
        let head = div()
            .flex()
            .items_start()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(theme::text_2xl()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(title))
                    .child(div().text_color(theme::fg_muted()).child(detail)),
            )
            .child(
                ui::icon_button("settings-close", "close")
                    .debug_selector(|| "settings-close".into())
                    .tooltip(ui::tooltip("Close Settings (⌘,)"))
                    .on_click(cx.listener(|ws, _, window, cx| ws.toggle_settings(window, cx))),
            );
        if self.side == Side::Keys {
            return self
                .card()
                .child(div().flex_none().px(px(32.)).pt(px(24.)).pb(px(12.)).child(head))
                .child(div().flex_1().min_h_0().child(self.keys.clone()))
                .into_any_element();
        }
        let body: Vec<AnyElement> = match self.settings_page {
            // The themes and their preview fill the page, each part scrolling on its own.
            SettingsPage::Appearance => {
                return self
                    .card()
                    .child(div().id("settings-page").debug_selector(|| "settings-page".into()).size_full().flex().flex_col().gap(px(16.)).px(px(32.)).py(px(24.)).child(head).child(self.render_themes(cx)))
                    .into_any_element();
            }
            SettingsPage::Editor => vec![self.render_editor_settings(cx)],
            SettingsPage::PullRequests => vec![group(
                "Notifications",
                vec![self.switch_row("setting-pr-notify", "Notify me", "When a review is asked of you, checks finish on your pull request, or someone comments on it", self.settings.pr_notify, cx, |ws, cx| {
                    ws.settings.pr_notify = !ws.settings.pr_notify;
                    ws.settings.save();
                    crate::pr_inbox::set_notify(ws.settings.pr_notify);
                    cx.notify();
                })],
            )],
            SettingsPage::Window => {
                let right = self.settings.sidebar_right;
                let side_choice = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
                    ui::segment(id, label, on).debug_selector(move || id.to_string()).on_click(cx.listener(move |ws, _, w, cx| {
                        if ws.settings.sidebar_right != (id == "sidebar-right") {
                            ws.toggle_sidebar_side(&ToggleSidebarSide, w, cx);
                        }
                    }))
                };
                // − value + (clicking the value resets it).
                let stepper = |id: &'static str, value: String, cx: &mut Context<Self>, f: fn(&mut Self, f32, &mut Context<Self>)| {
                    let button = |sub: &'static str, icon: &'static str, delta: f32, cx: &mut Context<Self>| {
                        let bid = format!("{id}-{sub}");
                        ui::icon_button(SharedString::from(bid.clone()), icon)
                            .debug_selector(move || bid)
                            .on_click(cx.listener(move |ws, _, _, cx| f(ws, delta, cx)))
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(button("minus", "minus", -1., cx))
                        .child(
                            div()
                                .id(id)
                                .w(px(46.))
                                .text_center()
                                .text_color(theme::fg_bright())
                                .tooltip(ui::tooltip("Click to reset"))
                                .on_click(cx.listener(move |ws, _, _, cx| f(ws, 0., cx)))
                                .child(value),
                        )
                        .child(button("plus", "plus", 1., cx))
                };
                vec![
                    group(
                        "Zoom",
                        vec![
                            setting_line("Interface", "Panels, tabs and bars · ⌘⇧+  ⌘⇧−  ⌘⇧0", stepper("ui-zoom", format!("{}%", (ui::scale() * 100.).round()), cx, Self::ui_zoom)).into_any_element(),
                            setting_line("Code text", "Editors, diffs and terminals · ⌘+  ⌘−", stepper("code-zoom", format!("{}", self.font_size), cx, Self::zoom)).into_any_element(),
                        ],
                    ),
                    group(
                        "Sidebar",
                        vec![setting_line("Side", "⌘K ⌘B", ui::segmented().child(side_choice("sidebar-left", "Left", !right, cx)).child(side_choice("sidebar-right", "Right", right, cx))).into_any_element()],
                    ),
                ]
            }
        };
        self.card()
            .child(
                div()
                    .id("settings-page")
                    .debug_selector(|| "settings-page".into())
                    .size_full()
                    .overflow_y_scrollbar()
                    .child(div().w_full().max_w(px(920.)).mx_auto().px(px(32.)).py(px(24.)).flex().flex_col().gap(px(24.)).child(head).children(body)),
            )
            .into_any_element()
    }

    /// ↑ ↓ (and Home, End) in the theme list: the next theme is put to use, and kept in view.
    fn step_theme(&mut self, delta: i32, cx: &mut Context<Self>) {
        let order: Vec<theme::Theme> = theme_groups().into_iter().flat_map(|(_, list)| list).collect();
        let at = order.iter().position(|t| *t == theme::current()).unwrap_or(0) as i64;
        let next = (at + delta as i64).clamp(0, order.len() as i64 - 1) as usize;
        self.theme_hover = None;
        self.set_theme(order[next], cx);
        // The list's children: each group's caption, then its themes.
        let mut child = next;
        let mut seen = 0;
        for (_, list) in theme_groups() {
            child += 1;
            seen += list.len();
            if next < seen {
                break;
            }
        }
        self.theme_scroll.scroll_to_item(child);
    }

    /// The themes in a list, and the one the pointer was last on (or the one in use) drawn
    /// big beside it. Pointing previews; a click, or Use, switches to it.
    fn render_themes(&self, cx: &mut Context<Self>) -> Div {
        let current = theme::current();
        let shown = self.theme_hover.unwrap_or(current);
        let mut list = div()
            .id("theme-list")
            .debug_selector(|| "theme-list".into())
            .track_focus(&self.theme_focus)
            .key_context("ListPanel")
            .track_scroll(&self.theme_scroll).child(crate::ui::scrollbar(&self.theme_scroll))
            .on_action(cx.listener(|ws, _: &crate::list_keys::Down, _, cx| ws.step_theme(1, cx)))
            .on_action(cx.listener(|ws, _: &crate::list_keys::Up, _, cx| ws.step_theme(-1, cx)))
            .on_action(cx.listener(|ws, _: &crate::list_keys::Top, _, cx| ws.step_theme(i32::MIN, cx)))
            .on_action(cx.listener(|ws, _: &crate::list_keys::Bottom, _, cx| ws.step_theme(i32::MAX, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| window.focus(&ws.theme_focus, cx)))
            .w(px(264.))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.))
            .pr(px(6.));
        for (heading, themes) in theme_groups() {
            list = list.child(caption_text(heading).px(px(8.)).pt(px(10.)).pb(px(4.)));
            for t in themes {
                let on = t == current;
                let sel = format!("theme-{}", t.id());
                list = list.child(
                    // In use: the strong fill; being previewed: the quiet one.
                    ui::row(SharedString::from(sel.clone()), on || t == shown, on)
                        .debug_selector(move || sel)
                        .gap(px(8.))
                        .on_hover(cx.listener(move |ws, hovered: &bool, _, cx| {
                            if *hovered && ws.theme_hover != Some(t) {
                                ws.theme_hover = Some(t);
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |ws, _, _, cx| ws.set_theme(t, cx)))
                        .child(crate::theme_preview::chip(t))
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(if on { theme::fg_bright() } else { theme::fg() }).child(t.label()))
                        .when(on, |d| d.child(ui::small_icon("check", theme::fg_bright()).size(px(12.)))),
                );
            }
        }
        let caption = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .flex_none()
            .child(div().text_size(theme::text_lg()).text_color(theme::fg_bright()).font_weight(FontWeight::MEDIUM).child(shown.label()))
            .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(if shown == current { "In use" } else { "Preview" }))
            .child(div().flex_1())
            .when(shown != current, |d| {
                d.child(ui::button("theme-use", format!("Use {}", shown.label()), None, ui::Btn::Primary).debug_selector(|| "theme-use".into()).on_click(cx.listener(move |ws, _, _, cx| ws.set_theme(shown, cx))))
            });
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(24.))
            .child(list)
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(10.)).child(caption).child(crate::theme_preview::big(shown)))
    }

    fn render_editor_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        group(
            "Files",
            vec![
                self.switch_row("setting-format", "Format on save", "With the project's formatter, on ⌘S (:formatonsave)", self.settings.format_on_save, cx, |ws, cx| {
                    ws.settings.format_on_save = !ws.settings.format_on_save;
                    ws.settings.save();
                    cx.notify();
                }),
                self.switch_row("setting-autosave", "Auto save", "A second after you stop typing (:autosave)", self.settings.autosave, cx, |ws, cx| {
                    let on = !ws.settings.autosave;
                    ws.set_autosave(on, cx);
                }),
                self.switch_row("setting-mdpages", "Markdown opens as a page", "Read it first; Code in the line under it shows the text", self.settings.markdown_pages, cx, |ws, cx| {
                    ws.settings.markdown_pages = !ws.settings.markdown_pages;
                    ws.settings.save();
                    cx.notify();
                }),
                self.switch_row("setting-wrap", "Word wrap", "Long lines continue on the next row (⌥Z)", crate::editor::word_wrap(), cx, |ws, cx| {
                    let on = !crate::editor::word_wrap();
                    ws.set_word_wrap(on, cx);
                }),
                self.switch_row("setting-minimap", "Minimap", "Beside code files; click or drag it to scroll (:minimap)", crate::editor::minimap(), cx, |ws, cx| {
                    let on = !crate::editor::minimap();
                    ws.set_minimap(on, cx);
                }),
                self.switch_row("setting-sticky", "Sticky scroll", "The function, class or heading you're in stays pinned at the top (:sticky)", crate::editor::sticky_scroll(), cx, |ws, cx| {
                    let on = !crate::editor::sticky_scroll();
                    ws.set_sticky_scroll(on, cx);
                }),
            ],
        )
    }

    /// A setting that is on or off: the whole row switches it.
    fn switch_row(&self, id: &'static str, label: &'static str, detail: &'static str, on: bool, cx: &mut Context<Self>, f: fn(&mut Self, &mut Context<Self>)) -> AnyElement {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .cursor_pointer()
            .hover(|s| s.bg(theme::ghost_hover()))
            .on_click(cx.listener(move |ws, _, _, cx| f(ws, cx)))
            .child(setting_line(label, detail, ui::switch(format!("{id}-switch"), on)))
            .into_any_element()
    }

    /// Word wrap for every code editor (all windows).
    pub(super) fn set_word_wrap(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.word_wrap = on;
        self.settings.save();
        crate::editor::set_word_wrap(on);
        self.flash(format!("Word wrap {}", if on { "on — long lines continue on the next row" } else { "off" }), false, cx);
        cx.refresh_windows();
    }

    /// The minimap beside code files (all windows).
    pub(super) fn set_minimap(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.minimap = on;
        self.settings.save();
        crate::editor::set_minimap(on);
        self.flash(format!("Minimap {}", if on { "on" } else { "off" }), false, cx);
        cx.refresh_windows();
    }

    /// Sticky scroll in every code editor (all windows).
    pub(super) fn set_sticky_scroll(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.sticky_scroll = on;
        self.settings.save();
        crate::editor::set_sticky_scroll(on);
        self.flash(format!("Sticky scroll {}", if on { "on" } else { "off" }), false, cx);
        cx.refresh_windows();
    }

    pub(super) fn toggle_word_wrap(&mut self, _: &ToggleWordWrap, _: &mut Window, cx: &mut Context<Self>) {
        let on = !crate::editor::word_wrap();
        self.set_word_wrap(on, cx);
    }

    pub(super) fn set_autosave(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.autosave = on;
        self.settings.save();
        if !on {
            self.autosave_tasks.clear();
        }
        self.flash(format!("Auto save {}", if on { "on" } else { "off" }), false, cx);
    }
}
