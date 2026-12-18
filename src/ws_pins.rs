//! Pinned spaces: one view (Code, Git, Pull requests, Data, API) or one terminal as a space of its
//! own. A pinned view shows its sidebar and its main area and nothing else: no title bar, icon
//! bar, settings or spaces, only Unpin; it can't go to another view until it's unpinned. A pinned
//! terminal is the whole window. A child of `workspace`.

use super::shell::TITLE_H;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pin {
    Code,
    Git,
    Prs,
    Data,
    Api,
    Terminal,
}

impl Pin {
    const ALL: [Pin; 6] = [Pin::Code, Pin::Git, Pin::Prs, Pin::Data, Pin::Api, Pin::Terminal];

    pub(super) fn id(self) -> &'static str {
        match self {
            Pin::Code => "code",
            Pin::Git => "git",
            Pin::Prs => "prs",
            Pin::Data => "data",
            Pin::Api => "api",
            Pin::Terminal => "terminal",
        }
    }

    pub(super) fn from_id(s: &str) -> Option<Pin> {
        Pin::ALL.into_iter().find(|p| p.id() == s)
    }

    fn label(self) -> &'static str {
        match self {
            Pin::Code => "Code",
            Pin::Git => "Git",
            Pin::Prs => "Pull requests",
            Pin::Data => "Data",
            Pin::Api => "API",
            Pin::Terminal => "Terminal",
        }
    }

    /// The view a sidebar section belongs to (None: Settings and Shortcuts, which aren't pinned).
    pub(super) fn of(side: Side) -> Option<Pin> {
        match side {
            Side::Files | Side::Search | Side::Outline => Some(Pin::Code),
            Side::Git => Some(Pin::Git),
            Side::Prs => Some(Pin::Prs),
            Side::Databases => Some(Pin::Data),
            Side::Api => Some(Pin::Api),
            Side::Keys | Side::Settings => None,
        }
    }

    fn side(self) -> Side {
        match self {
            Pin::Code | Pin::Terminal => Side::Files,
            Pin::Git => Side::Git,
            Pin::Prs => Side::Prs,
            Pin::Data => Side::Databases,
            Pin::Api => Side::Api,
        }
    }

    /// The status bar is about files and git (branch, Format, Wrap, Minimap, Auto Save).
    pub(super) fn has_status(self) -> bool {
        matches!(self, Pin::Code | Pin::Git | Pin::Prs)
    }

    /// Whether a tab is this view's: the one in front goes along when the view is pinned.
    fn has_tab(self, kind: &TabKind) -> bool {
        match self {
            Pin::Code => matches!(kind, TabKind::Editor(_) | TabKind::Preview(_)),
            Pin::Git => matches!(kind, TabKind::Git(_) | TabKind::GitPart(_) | TabKind::Diff(_) | TabKind::DiffEdit(_) | TabKind::Commit(_) | TabKind::Merge(_)),
            Pin::Prs => matches!(kind, TabKind::Pr(_)),
            Pin::Data => matches!(kind, TabKind::Db(_)),
            Pin::Api => matches!(kind, TabKind::Api(_)),
            Pin::Terminal => matches!(kind, TabKind::Terminal(_)),
        }
    }
}

impl Workspace {
    /// What the shown space is pinned to.
    pub(super) fn pin(&self) -> Option<Pin> {
        self.spaces[self.space].pin
    }

    /// The terminal that fills the window: pinned, and nothing else open over it or beside it.
    pub(super) fn bare_terminal(&self) -> Option<Entity<TerminalView>> {
        if self.pin() != Some(Pin::Terminal) || self.panes.len() != 1 {
            return None;
        }
        match self.active.and_then(|ix| self.tabs.get(ix)).map(|t| &t.kind) {
            Some(TabKind::Terminal(t)) => Some(t.clone()),
            _ => None,
        }
    }

    /// The window buttons and Unpin on top of the sidebar of a pinned view.
    pub(super) fn pin_strip(&self) -> bool {
        self.pin().is_some() && self.side_visible && !self.settings.sidebar_right && !self.shell.zen
    }

    /// Pins a view, or the terminal in front (a new one when there's none), as a space of its own.
    /// A view already pinned: goes to it.
    pub(super) fn pin_space(&mut self, pin: Pin, window: &mut Window, cx: &mut Context<Self>) {
        if pin != Pin::Terminal
            && let Some(i) = self.spaces.iter().position(|s| s.pin == Some(pin))
        {
            return self.switch_space(i, window, cx);
        }
        if self.spaces.len() >= MAX_SPACES {
            return self.flash(format!("{MAX_SPACES} spaces at most (⌃1–9): close one to pin this"), true, cx);
        }
        let along = self.active.map(|ix| &self.tabs[ix]).filter(|t| pin.has_tab(&t.kind)).map(|t| t.id);
        let i = self.new_space(Some(pin.label().into()), window, cx);
        self.spaces[i].pin = Some(pin);
        self.side = pin.side();
        self.side_visible = pin != Pin::Terminal;
        if let Some(id) = along {
            self.bring_tab(id);
        }
        if pin == Pin::Terminal {
            if along.is_none() {
                self.open_terminal_view(None, window, cx);
            }
            self.focus_active(window, cx);
            self.flash("Pinned. To unpin: ⌃⌘P, or the mouse at the top edge".into(), false, cx);
        } else if along.is_some() {
            self.focus_active(window, cx);
        } else {
            self.focus_sidebar(window, cx);
        }
        cx.notify();
    }

    /// ⌃⌘P: unpins; else pins the terminal the keyboard is in, or the view shown.
    pub(super) fn toggle_pin(&mut self, _: &TogglePin, window: &mut Window, cx: &mut Context<Self>) {
        if self.pin().is_some() {
            return self.unpin(window, cx);
        }
        let in_terminal = match self.active.and_then(|ix| self.tabs.get(ix)).map(|t| &t.kind) {
            Some(TabKind::Terminal(t)) => t.read(cx).focus_target(cx).contains_focused(window, cx),
            _ => false,
        };
        let pin = if in_terminal { Pin::Terminal } else { Pin::of(self.side).unwrap_or(Pin::Code) };
        self.pin_space(pin, window, cx);
    }

    /// `:pin [view]`
    pub(super) fn pin_command(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        match what {
            "" if self.pin().is_some() => self.flash("Already pinned (:unpin)".into(), false, cx),
            "" => self.toggle_pin(&TogglePin, window, cx),
            "term" => self.pin_space(Pin::Terminal, window, cx),
            id => match Pin::from_id(id) {
                Some(p) => self.pin_space(p, window, cx),
                None => self.flash("pin code | git | prs | data | api | terminal".into(), true, cx),
            },
        }
    }

    /// Back to an ordinary space: the tabs go where they came from, the view stays shown.
    pub(super) fn unpin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.space;
        let Some(pin) = self.spaces[here].pin.take() else { return };
        self.pin_reveal = false;
        let front = self.active.map(|ix| self.tabs[ix].id);
        let side = self.side;
        // The space before it, or any that isn't pinned; with none, this one stays, unpinned.
        let back = Some(self.last_space)
            .filter(|i| *i != here && self.spaces.get(*i).is_some_and(|s| s.pin.is_none()))
            .or_else(|| self.spaces.iter().enumerate().position(|(i, s)| i != here && s.pin.is_none()));
        if let Some(back) = back {
            self.last_space = back;
            self.close_space(window, cx);
            if let Some(ix) = front.and_then(|id| self.tab_ix(id)) {
                self.activate(ix, window, cx);
            }
        }
        if pin != Pin::Terminal {
            self.side = side;
            self.side_visible = true;
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// A tab from wherever it is into the shown space's split.
    pub(super) fn bring_tab(&mut self, id: usize) {
        let stored = self.spaces.iter_mut().filter_map(|s| s.saved.as_mut()).flat_map(|st| st.panes.iter_mut());
        for pane in self.panes.iter_mut().chain(stored) {
            if let Some(pos) = pane.items.iter().position(|x| *x == id) {
                pane.items.remove(pos);
                pane.back.retain(|n| n.tab != id);
                pane.fwd.retain(|n| n.tab != id);
                if pane.active == Some(id) {
                    pane.active = pane.items.get(pos.min(pane.items.len().saturating_sub(1))).copied();
                }
            }
        }
        let fp = self.focused_pane;
        if let Some(p) = self.pane_mut(fp) {
            p.items.push(id);
            p.active = Some(id);
        }
        self.sync_active();
    }

    /// Holds a pinned space to its view: a shortcut or command for another one changes nothing.
    /// True when it was about to.
    pub(super) fn hold_pin(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(pin) = self.pin() else { return false };
        if pin == Pin::Terminal {
            return std::mem::take(&mut self.side_visible);
        }
        if Pin::of(self.side) == Some(pin) {
            return false;
        }
        self.side = pin.side();
        self.flash(format!("Pinned to {}: unpin it (⌃⌘P) to go elsewhere", pin.label()), false, cx);
        true
    }

    /// Before drawing: the pin held, a pinned terminal that ended unpinned, and the window buttons
    /// hidden over a terminal that fills the window (until the mouse is at its top edge).
    pub(super) fn settle_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hold_pin(cx);
        if self.pin() == Some(Pin::Terminal) && self.panes.iter().all(|p| p.items.is_empty()) {
            let ws = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                ws.update(cx, |ws, cx| {
                    if ws.pin() == Some(Pin::Terminal) && ws.panes.iter().all(|p| p.items.is_empty()) {
                        ws.unpin(window, cx);
                    }
                })
                .ok();
            });
        }
        let bare = self.bare_terminal();
        if bare.is_none() {
            self.pin_reveal = false;
        }
        for t in &self.tabs {
            if let TabKind::Terminal(t) = &t.kind {
                let on = bare.as_ref() == Some(t);
                if t.read(cx).bare != on {
                    t.update(cx, |t, _| t.bare = on);
                }
            }
        }
        let hide = bare.is_some() && !self.pin_reveal && !window.is_fullscreen();
        if hide != self.lights_hidden {
            self.lights_hidden = hide;
            hide_window_buttons(window, hide);
        }
    }

    /// The mouse at the window's top edge shows the window buttons and Unpin over a pinned
    /// terminal, until it leaves them.
    pub(super) fn pin_mouse(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let show = if y <= gpui::px(6.) {
            self.bare_terminal().is_some()
        } else if y > px(TITLE_H) {
            false
        } else {
            return;
        };
        if show != self.pin_reveal {
            self.pin_reveal = show;
            cx.notify();
        }
    }

    /// The main area of a pinned view with nothing open.
    pub(super) fn render_pin_empty(&self) -> AnyElement {
        let what = match self.pin() {
            Some(Pin::Git) => "Pick a change or a commit to see it here.",
            Some(Pin::Prs) => "Pick a pull request to review it here.",
            Some(Pin::Data) => "Pick a table or a connection to open it here.",
            Some(Pin::Api) => "Pick a request to open it here.",
            _ => "Pick a file to open it here.",
        };
        div().id("pin-empty").debug_selector(|| "pin-empty".into()).size_full().flex().child(ui::empty_state("pin", "Nothing open", what)).into_any_element()
    }

    fn unpin_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("unpin")
            .debug_selector(|| "unpin".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .h(px(22.))
            .px(px(8.))
            .rounded(px(5.))
            .cursor_pointer()
            .text_size(px(11.))
            .text_color(theme::fg_dim())
            .hover(|s| s.bg(theme::hover()).text_color(theme::fg_bright()))
            .tooltip(ui::tooltip("Unpin: back to an ordinary space (⌃⌘P) · ⌃1–9 go to the others"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|ws, _, w, cx| ws.unpin(w, cx)))
            .child(ui::small_icon("pin", theme::accent()))
            .child("Unpin")
    }

    /// On top of a pinned view's sidebar: room for the window buttons, its name and Unpin.
    pub(super) fn render_pin_strip(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let pin = self.pin()?;
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(TITLE_H))
                .pl(if window.is_fullscreen() { px(10.) } else { gpui::px(LIGHTS_W) })
                .pr(px(2.))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(pin.label()))
                .child(self.unpin_button(cx)),
        )
    }

    /// A pinned terminal: the window, nothing else (⌘F's bar when it's open).
    pub(super) fn render_bare_terminal(&self, terminal: Entity<TerminalView>, cx: &App) -> AnyElement {
        div()
            .id("bare-terminal")
            .debug_selector(|| "bare-terminal".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(terminal)
            .when(self.find_target(cx).is_some(), |d| d.child(div().absolute().top(px(4.)).left(px(6.)).right(px(14.)).flex().justify_end().child(self.find.clone())))
            .into_any_element()
    }

    /// What floats over a pinned space: the bar at the top edge of a terminal, Unpin where there's
    /// no sidebar to hold it, and messages where there's no status bar.
    pub(super) fn render_pin_over(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(pin) = self.pin() else { return Vec::new() };
        let mut out = Vec::new();
        let bare = self.bare_terminal().is_some();
        let status = pin.has_status() && !self.shell.zen;
        let bottom = px(if status { STATUS_H + 8. } else { 10. });
        if bare && self.pin_reveal {
            out.push(
                div()
                    .id("pin-bar")
                    .debug_selector(|| "pin-bar".into())
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .h(px(TITLE_H))
                    .pl(if window.is_fullscreen() { px(8.) } else { gpui::px(LIGHTS_W) })
                    .pr(px(6.))
                    .bg(theme::bg_side())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(self.unpin_button(cx))
                    .into_any_element(),
            );
        } else if !bare && !self.pin_strip() {
            out.push(
                div()
                    .absolute()
                    .bottom(bottom)
                    .right(px(14.))
                    .occlude()
                    .rounded(px(6.))
                    .bg(theme::bg_popup())
                    .border_1()
                    .border_color(theme::border_input())
                    .shadow_md()
                    .child(self.unpin_button(cx))
                    .into_any_element(),
            );
        }
        if !status && self.cmd_mode.is_none() && let Some((msg, err)) = self.message.clone() {
            out.push(
                div()
                    .absolute()
                    .bottom(px(12.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .debug_selector(|| "pin-message".into())
                            .max_w(relative(0.8))
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(theme::bg_popup())
                            .border_1()
                            .border_color(theme::border_input())
                            .shadow_lg()
                            .text_size(px(12.))
                            .text_color(if err { theme::git_deleted() } else { theme::fg_bright() })
                            .child(msg),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    /// Right-click on a view (title bar or icon bar): pin it.
    pub(super) fn open_pin_menu(&mut self, pin: Pin, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.pin_menu = Some(ui::PopMenu::new(at, vec![ui::pop_item(format!("Pin {} as a space", pin.label()), "", move |ws: &mut Workspace, w, cx| ws.pin_space(pin, w, cx))]));
        cx.notify();
    }
}

/// Shows or hides the window's close, minimize and zoom buttons.
#[cfg(not(test))]
fn hide_window_buttons(window: &Window, hide: bool) {
    use objc::runtime::{BOOL, NO, Object, YES};
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return };
    let hidden: BOOL = if hide { YES } else { NO };
    // Messages to nil do nothing, so a window without buttons is fine.
    unsafe {
        let ns_window: *mut Object = msg_send![h.ns_view.as_ptr() as *mut Object, window];
        for kind in 0usize..3 {
            let button: *mut Object = msg_send![ns_window, standardWindowButton: kind];
            let _: () = msg_send![button, setHidden: hidden];
        }
    }
}

#[cfg(test)]
fn hide_window_buttons(_: &Window, _: bool) {}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use super::super::{ShowSettings, Side, Workspace};
    use super::Pin;
    use gpui::{Entity, TestAppContext, VisualTestContext};

    fn draw(cx: &mut VisualTestContext) {
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
        }
        cx.run_until_parked();
    }

    fn click(cx: &mut VisualTestContext, sel: &'static str) {
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} is on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        draw(cx);
    }

    fn pin(ws: &Entity<Workspace>, cx: &mut VisualTestContext, p: Pin) {
        ws.update_in(cx, |ws, w, cx| ws.pin_space(p, w, cx));
        draw(cx);
    }

    #[gpui::test]
    fn a_pinned_view_shows_only_itself_until_it_is_unpinned(cx: &mut TestAppContext) {
        for top in [true, false] {
            let (ws, cx) = setup_with(cx, |p| std::fs::write(p.join("a.txt"), "a\n").unwrap());
            ws.update(cx, |ws, _| ws.settings.nav_top = top);
            for (p, side, status) in [(Pin::Code, Side::Files, true), (Pin::Git, Side::Git, true), (Pin::Prs, Side::Prs, true), (Pin::Data, Side::Databases, false), (Pin::Api, Side::Api, false)] {
                pin(&ws, cx, p);
                assert!(ws.read_with(cx, |ws, _| ws.pin() == Some(p) && ws.side == side && ws.side_visible), "{p:?}");
                for gone in ["title-bar", "act-settings", "act-git", "nav-git", "space-rail", "space-strip"] {
                    assert!(cx.debug_bounds(gone).is_none(), "{p:?}: no {gone}");
                }
                assert!(cx.debug_bounds("side-panel").is_some() && cx.debug_bounds("unpin").is_some());
                assert!(cx.debug_bounds("pin-empty").is_some(), "no start menu to go elsewhere from");
                assert_eq!(cx.debug_bounds("status-branch").is_some(), status, "{p:?}'s bottom options");
                // No way to another view from here: shortcuts and commands stay put.
                ws.update_in(cx, |ws, w, cx| {
                    ws.select_side(if p == Pin::Git { Side::Databases } else { Side::Git }, w, cx);
                    ws.show_settings(&ShowSettings, w, cx);
                });
                draw(cx);
                assert!(ws.read_with(cx, |ws, _| ws.side == side && ws.side_visible), "{p:?} holds");
                click(cx, "unpin");
                assert!(ws.read_with(cx, |ws, _| ws.pin().is_none() && ws.spaces.len() == 1 && ws.side == side), "back where it was, the view shown");
                assert!(cx.debug_bounds("title-bar").is_some());
            }
        }
    }

    #[gpui::test]
    fn pins_take_the_tab_in_front_and_give_it_back(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |p| {
            std::fs::write(p.join("a.txt"), "a\n").unwrap();
            std::fs::write(p.join("b.txt"), "b\n").unwrap();
        });
        let open = |cx: &mut VisualTestContext, name: &str| {
            ws.update_in(cx, |ws, w, cx| {
                let path = ws.root(cx).join(name);
                ws.open_file(path, None, false, w, cx);
            });
            draw(cx);
        };
        open(cx, "b.txt");
        open(cx, "a.txt");
        cx.simulate_keystrokes("ctrl-cmd-p");
        draw(cx);
        let here = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| (ws.space, ws.panes.iter().map(|p| p.items.len()).sum::<usize>()));
        assert_eq!(here(cx), (1, 1), "a.txt came along");
        // A file open in the other space comes here: the pin doesn't send you away.
        open(cx, "b.txt");
        assert_eq!(here(cx), (1, 2));
        // Pinned once: pinning it again from elsewhere goes to it.
        ws.update_in(cx, |ws, w, cx| ws.switch_space(0, w, cx));
        pin(&ws, cx, Pin::Code);
        assert_eq!(ws.read_with(cx, |ws, _| (ws.space, ws.spaces.len())), (1, 2));
        cx.simulate_keystrokes("ctrl-cmd-p");
        draw(cx);
        assert_eq!(here(cx), (0, 2), "both back");
        assert!(ws.read_with(cx, |ws, _| ws.spaces.len() == 1 && ws.active.is_some()));
    }

    #[gpui::test]
    fn a_pinned_terminal_is_the_whole_window(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        cx.simulate_keystrokes("cmd-t");
        draw(cx);
        let id = ws.read_with(cx, |ws, _| ws.tabs[ws.active.unwrap()].id);
        cx.simulate_keystrokes("ctrl-cmd-p");
        draw(cx);
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs[ws.active.unwrap()].id), id, "the same terminal");
        let window = cx.update(|w, _| w.viewport_size());
        assert_eq!(cx.debug_bounds("bare-terminal").unwrap().size, window, "all of it");
        for gone in ["side-panel", "title-bar", "status-branch", "unpin", "space-rail", "act-git"] {
            assert!(cx.debug_bounds(gone).is_none(), "no {gone}");
        }
        // ⌘B has no sidebar to show here.
        cx.simulate_keystrokes("cmd-b");
        draw(cx);
        assert_eq!(cx.debug_bounds("bare-terminal").unwrap().size, window);
        // The mouse at the top edge shows Unpin; away from it, it goes.
        let mouse = |cx: &mut VisualTestContext, y: f32| {
            cx.simulate_mouse_move(gpui::point(gpui::px(300.), gpui::px(y)), None, gpui::Modifiers::none());
            draw(cx);
        };
        mouse(cx, 2.);
        assert!(cx.debug_bounds("unpin").is_some());
        mouse(cx, 200.);
        assert!(cx.debug_bounds("unpin").is_none());
        mouse(cx, 2.);
        click(cx, "unpin");
        assert!(ws.read_with(cx, |ws, _| ws.pin().is_none() && ws.spaces.len() == 1 && ws.tabs[ws.active.unwrap()].id == id), "the terminal goes back, still running");
        assert!(cx.debug_bounds("bare-terminal").is_none());
        // Closed while pinned: the space goes with it.
        pin(&ws, cx, Pin::Terminal);
        ws.update_in(cx, |ws, w, cx| ws.close_tab(ws.active.unwrap(), true, w, cx));
        draw(cx);
        assert!(ws.read_with(cx, |ws, _| ws.pin().is_none() && ws.spaces.len() == 1));
    }

    #[gpui::test]
    fn a_tabs_pin_and_its_right_click_menu_pin_it(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        ws.update(cx, |ws, _| ws.settings.nav_top = true);
        draw(cx);
        // The pin is on the tab while the mouse is.
        let tab = cx.debug_bounds("nav-data").unwrap();
        cx.simulate_mouse_move(tab.center(), None, gpui::Modifiers::none());
        draw(cx);
        assert_eq!(cx.debug_bounds("nav-data").unwrap().size, tab.size, "it takes no room");
        click(cx, "nav-data-pin");
        assert_eq!(ws.read_with(cx, |ws, _| ws.pin()), Some(Pin::Data));
        click(cx, "unpin");
        let at = cx.debug_bounds("nav-api").unwrap().center();
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        draw(cx);
        assert!(ws.read_with(cx, |ws, _| ws.pin_menu.is_some()));
    }

    #[gpui::test]
    fn pins_come_back_with_the_session(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        pin(&ws, cx, Pin::Data);
        ws.update_in(cx, |ws, w, cx| ws.switch_space(0, w, cx));
        pin(&ws, cx, Pin::Terminal);
        let root = ws.update(cx, |ws, cx| {
            ws.save_session(cx);
            ws.root(cx)
        });
        let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
        draw(cx2);
        assert_eq!(ws2.read_with(cx2, |ws, _| (ws.spaces.iter().map(|s| s.pin).collect::<Vec<_>>(), ws.space)), (vec![None, Some(Pin::Data), Some(Pin::Terminal)], 2));
        assert!(cx2.debug_bounds("bare-terminal").is_some());
        // ⌃1–9 still go between spaces.
        cx2.simulate_keystrokes("ctrl-2");
        draw(cx2);
        assert!(ws2.read_with(cx2, |ws, _| ws.pin() == Some(Pin::Data) && ws.side == Side::Databases));
    }
}
