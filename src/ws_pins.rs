//! Pinned spaces: one view (Git, Pull requests, Data, API, Notes) or terminals as a space of its own.
//! (Code is what an ordinary space shows, so it isn't pinned.) What's pinned leaves the space it
//! was in, which goes back to the explorer. A pinned view shows its sidebar, its main area and the spaces, and nothing else: no title
//! bar, icon bar or settings, only Unpin; it can't go to another view until it's unpinned. Pinned
//! terminals have the window to themselves: their tabs and splits in a thin frame, and the
//! spaces. A child of `workspace`.

use super::shell::TITLE_H;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pin {
    Git,
    Prs,
    Data,
    Api,
    Notes,
    Docker,
    Terminal,
}

impl Pin {
    const ALL: [Pin; 7] = [Pin::Git, Pin::Prs, Pin::Data, Pin::Api, Pin::Notes, Pin::Docker, Pin::Terminal];

    pub(super) fn id(self) -> &'static str {
        match self {
            Pin::Git => "git",
            Pin::Prs => "prs",
            Pin::Data => "data",
            Pin::Api => "api",
            Pin::Notes => "notes",
            Pin::Docker => "docker",
            Pin::Terminal => "terminal",
        }
    }

    pub(super) fn from_id(s: &str) -> Option<Pin> {
        Pin::ALL.into_iter().find(|p| p.id() == s)
    }

    fn label(self) -> &'static str {
        match self {
            Pin::Git => "Git",
            Pin::Prs => "Pull requests",
            Pin::Data => "Data",
            Pin::Api => "API",
            Pin::Notes => "Notes",
            Pin::Docker => "Docker",
            Pin::Terminal => "Terminal",
        }
    }

    /// The view a sidebar section belongs to (None: the explorer's and Settings', which aren't pinned).
    pub(super) fn of(side: Side) -> Option<Pin> {
        match side {
            Side::Git => Some(Pin::Git),
            Side::Prs => Some(Pin::Prs),
            Side::Databases => Some(Pin::Data),
            Side::Api => Some(Pin::Api),
            Side::Notes | Side::Docs => Some(Pin::Notes),
            Side::Docker => Some(Pin::Docker),
            Side::Files | Side::Search | Side::Outline | Side::Usages | Side::Keys | Side::Sync | Side::Settings => None,
        }
    }

    fn side(self) -> Side {
        match self {
            Pin::Terminal => Side::Files,
            Pin::Git => Side::Git,
            Pin::Prs => Side::Prs,
            Pin::Data => Side::Databases,
            Pin::Api => Side::Api,
            Pin::Notes => Side::Notes,
            Pin::Docker => Side::Docker,
        }
    }

    /// The status bar is about files and git (branch, Format, Wrap, Minimap, Auto Save).
    pub(super) fn has_status(self) -> bool {
        matches!(self, Pin::Git | Pin::Prs)
    }

    /// Whether a tab is this view's: they go along when the view is pinned.
    fn has_tab(self, kind: &TabKind) -> bool {
        match self {
            Pin::Git => matches!(kind, TabKind::Git(_) | TabKind::GitPart(_) | TabKind::Diff(_) | TabKind::DiffEdit(_) | TabKind::Commit(_) | TabKind::Merge(_)),
            Pin::Prs => matches!(kind, TabKind::Pr(_)),
            Pin::Data => matches!(kind, TabKind::Db(_)),
            Pin::Api => matches!(kind, TabKind::Api(_)),
            Pin::Notes => matches!(kind, TabKind::Note(_)),
            Pin::Docker => matches!(kind, TabKind::Docker(_)),
            Pin::Terminal => matches!(kind, TabKind::Terminal(_)),
        }
    }
}

impl Workspace {
    /// What the shown space is pinned to.
    pub(super) fn pin(&self) -> Option<Pin> {
        self.spaces[self.space].pin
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
        // What goes along: the terminal in front, or every tab of the view in this space (the one
        // in front, if it's one of them, stays in front).
        let front = self.active.map(|ix| &self.tabs[ix]).filter(|t| pin.has_tab(&t.kind)).map(|t| t.id);
        let mut along: Vec<usize> = if pin == Pin::Terminal {
            front.into_iter().collect()
        } else {
            let here = self.panes.iter().flat_map(|p| p.items.iter().copied());
            here.filter(|id| self.tab_ix(*id).is_some_and(|ix| pin.has_tab(&self.tabs[ix].kind))).collect()
        };
        for id in &along {
            self.lift_tab(*id);
        }
        // The space it leaves keeps its other tabs and splits; a split left with nothing closes,
        // and the sidebar goes back to the explorer.
        if !along.is_empty() {
            let empty: Vec<usize> = self.panes.iter().filter(|p| p.items.is_empty()).map(|p| p.id).collect();
            for id in empty {
                if self.panes.len() > 1 {
                    self.close_pane(id, window, cx);
                }
            }
        }
        self.sync_active();
        if self.pin().is_none() && Pin::of(self.side) == Some(pin) {
            self.side = Side::Files;
        }
        let i = self.new_space(Some(pin.label().into()), window, cx);
        self.spaces[i].pin = Some(pin);
        self.side = pin.side();
        self.side_visible = pin != Pin::Terminal;
        if let Some(front) = front {
            along.retain(|id| *id != front);
            along.push(front);
        }
        for id in &along {
            self.bring_tab(*id);
        }
        if !along.is_empty() {
            self.focus_active(window, cx);
        } else if pin == Pin::Terminal {
            self.open_terminal_view(None, window, cx);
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
        match if in_terminal { Some(Pin::Terminal) } else { Pin::of(self.side) } {
            Some(pin) => self.pin_space(pin, window, cx),
            None => self.flash("Show Git, Pull requests, Data, API or Notes, or a terminal, to pin it".into(), false, cx),
        }
    }

    /// `:pin [view]`
    pub(super) fn pin_command(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        match what {
            "" if self.pin().is_some() => self.flash("Already pinned (:unpin)".into(), false, cx),
            "" => self.toggle_pin(&TogglePin, window, cx),
            "term" => self.pin_space(Pin::Terminal, window, cx),
            id => match Pin::from_id(id) {
                Some(p) => self.pin_space(p, window, cx),
                None => self.flash("pin git | prs | data | api | notes | terminal".into(), true, cx),
            },
        }
    }

    /// Back to an ordinary space: the tabs go where they came from, the view stays shown.
    pub(super) fn unpin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.space;
        let Some(pin) = self.spaces[here].pin.take() else { return };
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

    /// Takes a tab out of the split it's in, whatever space that's in; the one beside it shows there.
    fn lift_tab(&mut self, id: usize) {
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
    }

    /// A tab from wherever it is into the shown space's split.
    pub(super) fn bring_tab(&mut self, id: usize) {
        self.lift_tab(id);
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

    /// Before drawing: the pin held, and a pinned space whose last terminal ended unpinned.
    pub(super) fn settle_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hold_pin(cx);
        let ended = |ws: &Self| ws.pin() == Some(Pin::Terminal) && ws.panes.len() == 1 && ws.panes[0].items.is_empty();
        if ended(self) {
            let ws = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                ws.update(cx, |ws, cx| {
                    if ended(ws) {
                        ws.unpin(window, cx);
                    }
                })
                .ok();
            });
        }
    }

    /// The main area of a pinned view with nothing open.
    pub(super) fn render_pin_empty(&self) -> AnyElement {
        let what = match self.pin() {
            Some(Pin::Git) => "Pick a change or a commit to see it here.",
            Some(Pin::Prs) => "Pick a pull request to review it here.",
            Some(Pin::Data) => "Pick a table or a connection to open it here.",
            Some(Pin::Api) => "Pick a request to open it here.",
            Some(Pin::Notes) => "Pick a note to open it here, or start with Today.",
            Some(Pin::Docker) => "Pick a container to see its log here.",
            Some(Pin::Terminal) | None => "⌘T opens a terminal here.",
        };
        div().id("pin-empty").debug_selector(|| "pin-empty".into()).size_full().flex().child(ui::empty_state("pin", "Nothing open", what)).into_any_element()
    }

    /// The pin by the sidebar's button, where Unpin is once pinned: there while a view that can be
    /// pinned is shown.
    pub(super) fn pin_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let pin = Pin::of(self.side)?;
        Some(
            div()
                .id("pin-view")
                .debug_selector(|| "pin-view".into())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .tooltip(ui::tooltip_text(format!("Pin {} as a space of its own (⌃⌘P)", pin.label())))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |ws, _, w, cx| ws.pin_space(pin, w, cx)))
                .child(ui::small_icon("pin", theme::fg_muted())),
        )
    }

    pub(super) fn unpin_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("unpin")
            .debug_selector(|| "unpin".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .h(px(20.))
            .px(px(7.))
            .rounded(px(5.))
            .cursor_pointer()
            .text_size(px(11.))
            .text_color(theme::fg())
            .bg(theme::selected())
            .hover(|s| s.text_color(theme::fg_bright()).bg(theme::selected_focused()))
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
            self.moves_window(div(), cx)
                .flex()
                .flex_none()
                .items_center()
                .h(px(TITLE_H))
                .mx(px(-5.))
                .bg(self.chrome_bg())
                .border_b_1()
                .border_color(self.chrome_border())
                .pl(if shell::lights(window) { gpui::px(LIGHTS_W) + px(5.) } else { px(15.) })
                .pr(px(7.))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(pin.label()))
                .child(self.unpin_button(cx)),
        )
    }

    /// What floats over a pinned space: Unpin where no sidebar or terminal bar holds it, and
    /// messages where there's no status bar.
    pub(super) fn render_pin_over(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(pin) = self.pin() else { return Vec::new() };
        let mut out = Vec::new();
        let status = pin.has_status() && !self.shell.zen;
        if pin != Pin::Terminal && !self.pin_strip() {
            out.push(
                div()
                    .absolute()
                    .bottom(px(if status { STATUS_H + 8. } else { 10. }))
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
                    .bottom(px(48.))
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
}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use super::super::{ShowSettings, Side, TabKind, Workspace};
    use super::Pin;
    use crate::settings::SpacesAt;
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
            for (p, side, status) in [(Pin::Git, Side::Git, true), (Pin::Prs, Side::Prs, true), (Pin::Data, Side::Databases, false), (Pin::Api, Side::Api, false)] {
                pin(&ws, cx, p);
                assert!(ws.read_with(cx, |ws, _| ws.pin() == Some(p) && ws.side == side && ws.side_visible), "{p:?}");
                for gone in ["title-bar", "act-settings", "act-git", "nav-git"] {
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
    fn what_is_pinned_leaves_its_space_which_goes_back_to_the_explorer(cx: &mut TestAppContext) {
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
        // Per split: how many tabs, and whether a file is the one shown.
        let splits = |cx: &mut VisualTestContext| {
            ws.read_with(cx, |ws, _| {
                let file = |p: &super::super::Pane| p.active.and_then(|t| ws.tab_ix(t)).is_some_and(|ix| matches!(ws.tabs[ix].kind, TabKind::Editor(_)));
                (ws.space, ws.panes.iter().map(|p| (p.items.len(), file(p))).collect::<Vec<_>>())
            })
        };
        let go = |cx: &mut VisualTestContext, i: usize| {
            ws.update_in(cx, |ws, w, cx| ws.switch_space(i, w, cx));
            draw(cx);
        };
        // Two splits: a file and a terminal in front of it; another file.
        open(cx, "a.txt");
        crate::keybindings::press(cx, "cmd-t");
        draw(cx);
        ws.update_in(cx, |ws, w, cx| {
            let left = ws.focused_pane;
            ws.split_pane(true);
            let path = ws.root(cx).join("b.txt");
            ws.open_file(path, None, false, w, cx);
            ws.set_focused_pane(left);
        });
        draw(cx);
        assert_eq!(splits(cx), (0, vec![(2, false), (1, true)]));
        pin(&ws, cx, Pin::Terminal);
        assert_eq!(splits(cx), (1, vec![(1, false)]), "only the terminal");
        go(cx, 0);
        assert_eq!(splits(cx), (0, vec![(1, true), (1, true)]), "the file beside it shows; the other split as it was");

        // A view takes all of its tabs (both requests), and the space it leaves shows the explorer.
        ws.update_in(cx, |ws, w, cx| {
            ws.select_side(Side::Api, w, cx);
            for _ in 0..2 {
                let open = crate::api_view::ApiOpen::New { coll: None, folder: None, req: None };
                let before = ws.tabs.len();
                ws.open_api(open, w, cx);
                // New requests may share one tab: either way, all there are go along.
                let _ = before;
            }
        });
        draw(cx);
        let requests = ws.read_with(cx, |ws, _| ws.tabs.iter().filter(|t| matches!(t.kind, TabKind::Api(_))).count());
        pin(&ws, cx, Pin::Api);
        assert_eq!(splits(cx), (2, vec![(requests, false)]));
        go(cx, 0);
        assert!(ws.read_with(cx, |ws, _| ws.side == Side::Files && ws.side_visible), "back to the explorer");
        assert_eq!(splits(cx).1.iter().map(|s| s.0).sum::<usize>(), 2, "its files stay");

        // Nothing but the view open: nothing is left, no file selected. Code has no pin.
        crate::keybindings::press(cx, "ctrl-cmd-p");
        draw(cx);
        assert_eq!(ws.read_with(cx, |ws, _| (ws.space, ws.spaces.len())), (0, 3), "the explorer isn't pinned");
        // A file open in the other space comes to a pinned one: the pin doesn't send you away.
        go(cx, 2);
        open(cx, "b.txt");
        assert_eq!(splits(cx), (2, vec![(requests + 1, true)]));
    }

    #[gpui::test]
    fn pinned_terminals_have_their_tabs_and_the_window(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        crate::keybindings::press(cx, "cmd-t");
        draw(cx);
        let id = ws.read_with(cx, |ws, _| ws.tabs[ws.active.unwrap()].id);
        crate::keybindings::press(cx, "ctrl-cmd-p");
        draw(cx);
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs[ws.active.unwrap()].id), id, "the same terminal");
        for gone in ["side-panel", "title-bar", "status-branch", "act-git"] {
            assert!(cx.debug_bounds(gone).is_none(), "no {gone}");
        }
        // ⌘T: another one, a tab beside it; ⌘B has no sidebar to show.
        crate::keybindings::press(cx, "cmd-t cmd-b");
        draw(cx);
        let here = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.panes.iter().map(|p| p.items.len()).collect::<Vec<_>>());
        assert_eq!(here(cx), vec![2]);
        let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
        let tabs: &'static str = Box::leak(format!("tab-row-{pane}").into_boxed_str());
        assert!(cx.debug_bounds(tabs).is_some() && cx.debug_bounds("side-panel").is_none());
        // Closed one by one, the space goes with the last; until then it stays pinned.
        let close = |cx: &mut VisualTestContext| {
            ws.update_in(cx, |ws, w, cx| ws.close_tab(ws.active.unwrap(), true, w, cx));
            draw(cx);
        };
        close(cx);
        assert_eq!(ws.read_with(cx, |ws, _| ws.pin()), Some(Pin::Terminal));
        click(cx, "unpin");
        assert!(ws.read_with(cx, |ws, _| ws.pin().is_none() && ws.spaces.len() == 1 && ws.tabs[ws.active.unwrap()].id == id), "the terminal goes back, still running");
        pin(&ws, cx, Pin::Terminal);
        close(cx);
        assert!(ws.read_with(cx, |ws, _| ws.pin().is_none() && ws.spaces.len() == 1));
    }

    #[gpui::test]
    fn shortcuts_work_after_going_to_a_pinned_terminal_and_back(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |p| {
            std::fs::write(p.join("a.txt"), "a\n").unwrap();
            std::fs::write(p.join("a.md"), "# A\n").unwrap();
            crate::tools::quick("git").args(["init", "-q"]).current_dir(p).status().unwrap();
        });
        pin(&ws, cx, Pin::Terminal);
        let space = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.space);
        let mut stuck = Vec::new();
        for what in ["nothing", "file", "page", "terminal", "request", "environment", "connection", "git", "graph", "explorer", "search", "git sidebar", "api sidebar", "data sidebar", "settings"] {
            ws.update_in(cx, |ws, w, cx| {
                ws.switch_space(0, w, cx);
                while let Some(ix) = ws.active {
                    ws.close_tab(ix, true, w, cx);
                }
                let root = ws.root(cx);
                match what {
                    "file" => ws.open_file(root.join("a.txt"), None, false, w, cx),
                    "page" => ws.open_preview(root.join("a.md"), None, false, false, w, cx),
                    "terminal" => ws.open_terminal_view(None, w, cx),
                    "request" => ws.open_api(crate::api_view::ApiOpen::New { coll: None, folder: None, req: None }, w, cx),
                    "environment" => ws.open_api(crate::api_view::ApiOpen::Cookies, w, cx),
                    "connection" => ws.open_db(crate::db_view::Open::New, false, w, cx),
                    "git" => ws.open_git_tab(root, w, cx),
                    "graph" => ws.open_git_part(crate::git_panel::GitPart::Graph, None, w, cx),
                    "explorer" => ws.show_files(&super::super::ShowFiles, w, cx),
                    "search" => ws.search_all(&super::super::SearchAll, w, cx),
                    "git sidebar" => ws.show_git(&super::super::ShowGit, w, cx),
                    "api sidebar" => ws.select_side(Side::Api, w, cx),
                    "data sidebar" => ws.select_side(Side::Databases, w, cx),
                    "settings" => ws.show_settings(&ShowSettings, w, cx),
                    _ => {}
                }
            });
            draw(cx);
            for (keys, to) in [("ctrl-2", 1), ("ctrl-1", 0), ("ctrl-2", 1), ("ctrl-cmd-up", 0), ("ctrl-cmd-down", 1), ("ctrl-1", 0)] {
                crate::keybindings::press(cx, keys);
                draw(cx);
                if space(cx) != to {
                    stuck.push(format!("{what}: {keys}"));
                    ws.update_in(cx, |ws, w, cx| ws.switch_space(to, w, cx));
                    draw(cx);
                }
            }
        }
        assert!(stuck.is_empty(), "{stuck:#?}");
        // Even when what has the keyboard isn't on screen.
        ws.update_in(cx, |_, w, cx| {
            let gone = cx.focus_handle();
            w.focus(&gone, cx);
        });
        draw(cx);
        crate::keybindings::press(cx, "ctrl-2");
        draw(cx);
        assert_eq!(space(cx), 1);
    }

    #[gpui::test]
    fn the_spaces_show_in_pinned_spaces_where_settings_put_them(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        pin(&ws, cx, Pin::Git);
        ws.update_in(cx, |ws, w, cx| ws.switch_space(0, w, cx));
        pin(&ws, cx, Pin::Terminal);
        for space in [1, 2] {
            ws.update_in(cx, |ws, w, cx| ws.switch_space(space, w, cx));
            for at in [SpacesAt::Inner, SpacesAt::Outer, SpacesAt::Bottom] {
                ws.update(cx, |ws, cx| {
                    ws.settings.spaces = at;
                    cx.notify();
                });
                draw(cx);
                let bottom = at == SpacesAt::Bottom;
                assert_eq!((cx.debug_bounds("space-strip").is_some(), cx.debug_bounds("space-rail").is_some()), (bottom, !bottom), "space {space}, {at:?}");
            }
        }
        // The one shown is in view, though they don't all fit in the sidebar.
        for p in [Pin::Data, Pin::Api, Pin::Prs] {
            ws.update_in(cx, |ws, w, cx| ws.switch_space(0, w, cx));
            pin(&ws, cx, p);
        }
        let (pill, side) = (cx.debug_bounds("space-pill-5").unwrap(), cx.debug_bounds("side-panel").unwrap());
        assert!(pill.left() >= side.left() && pill.right() <= side.right(), "{pill:?} in {side:?}");
        ws.update_in(cx, |ws, w, cx| ws.switch_space(0, w, cx));
        draw(cx);
        // A click on one goes there.
        click(cx, "space-pill-1");
        assert_eq!(ws.read_with(cx, |ws, _| ws.space), 1);
    }

    #[gpui::test]
    fn the_pin_by_the_sidebars_button_pins_the_view_shown(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        for (top, right) in [(true, false), (true, true), (false, false)] {
            ws.update_in(cx, |ws, w, cx| {
                ws.settings.nav_top = top;
                ws.settings.sidebar_right = right;
                ws.select_side(Side::Files, w, cx);
            });
            draw(cx);
            assert!(cx.debug_bounds("pin-view").is_none(), "not for the explorer");
            ws.update_in(cx, |ws, w, cx| ws.select_side(Side::Databases, w, cx));
            draw(cx);
            click(cx, "pin-view");
            assert_eq!(ws.read_with(cx, |ws, _| ws.pin()), Some(Pin::Data), "top {top}, right {right}");
            click(cx, "unpin");
        }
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
        assert!(cx2.debug_bounds("side-panel").is_none() && cx2.debug_bounds("title-bar").is_none());
        // ⌃1–9 still go between spaces.
        crate::keybindings::press(cx2, "ctrl-2");
        draw(cx2);
        assert!(ws2.read_with(cx2, |ws, _| ws.pin() == Some(Pin::Data) && ws.side == Side::Databases));
    }
}
