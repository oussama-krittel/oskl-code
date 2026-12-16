//! Spaces: switching, creating, closing, moving tabs between them, and the overview. A child of `workspace`.

use super::*;

impl Workspace {
    /// The space (not the current one) a tab is in.
    pub(super) fn stored_space_of_tab(&self, tab: usize) -> Option<usize> {
        self.spaces.iter().position(|s| s.saved.as_ref().is_some_and(|st| st.panes.iter().any(|p| p.items.contains(&tab))))
    }

    pub(super) fn take_space_state(&mut self) -> SpaceState {
        SpaceState {
            panes: std::mem::take(&mut self.panes),
            layout: std::mem::replace(&mut self.layout, Layout::Pane(0)),
            focused_pane: self.focused_pane,
            prev_pane: self.prev_pane,
            zoomed: self.zoomed,
            side: self.side,
            side_visible: self.side_visible,
        }
    }

    pub(super) fn put_space_state(&mut self, st: SpaceState) {
        self.panes = st.panes;
        self.layout = st.layout;
        self.focused_pane = st.focused_pane;
        self.prev_pane = st.prev_pane;
        self.zoomed = st.zoomed;
        self.side = st.side;
        self.side_visible = st.side_visible;
    }

    /// Shows space `i`: its splits and tabs, and the sidebar section it had.
    pub(super) fn switch_space(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.spaces.len() || i == self.space {
            return;
        }
        let cur = self.take_space_state();
        self.spaces[self.space].saved = Some(cur);
        let Some(next) = self.spaces[i].saved.take() else { return };
        self.put_space_state(next);
        self.last_space = self.space;
        self.space = i;
        self.drop_hint = None;
        self.find_on = None;
        self.overview = false;
        self.sync_active();
        self.focus_active(window, cx);
        if self.active.is_none() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// A new, empty space, shown (its sidebar as this one's).
    pub(super) fn new_space(&mut self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> usize {
        if self.spaces.len() >= MAX_SPACES {
            self.flash(format!("{MAX_SPACES} spaces at most (⌃1–9)"), true, cx);
            return self.space;
        }
        let id = self.next_id;
        self.next_id += 1;
        let n = self.spaces.len();
        let st = SpaceState {
            panes: vec![Pane { id, items: Vec::new(), active: None, back: Vec::new(), fwd: Vec::new() }],
            layout: Layout::Pane(id),
            focused_pane: id,
            prev_pane: id,
            zoomed: false,
            side: self.side,
            side_visible: self.side_visible,
        };
        // The first color not in use (they repeat past seven).
        let color = (0..SPACE_COLORS.len()).find(|c| !self.spaces.iter().any(|s| s.color == *c)).unwrap_or(n % SPACE_COLORS.len());
        self.spaces.push(SpaceSlot { name: name.unwrap_or_else(|| format!("Space {}", n + 1)), color, saved: Some(st) });
        self.switch_space(n, window, cx);
        n
    }

    /// Moves the shown tab to space `i` (a new one past the last), and goes there.
    pub(super) fn move_tab_to_space(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.active else { return self.flash("No tab to move".into(), true, cx) };
        let tid = self.tabs[a].id;
        if i == self.space {
            return;
        }
        if i >= self.spaces.len() && self.spaces.len() >= MAX_SPACES {
            return self.flash(format!("{MAX_SPACES} spaces at most (⌃1–9)"), true, cx);
        }
        let from = self.space;
        let target = if i >= self.spaces.len() { self.new_space(None, window, cx) } else { i };
        // Out of where it was (now stored, if a new space was just made and shown)…
        let stored = self.spaces.iter_mut().filter_map(|s| s.saved.as_mut()).flat_map(|st| st.panes.iter_mut());
        for pane in self.panes.iter_mut().chain(stored) {
            if let Some(pos) = pane.items.iter().position(|x| *x == tid) {
                pane.items.remove(pos);
                pane.back.retain(|n| n.tab != tid);
                pane.fwd.retain(|n| n.tab != tid);
                if pane.active == Some(tid) {
                    pane.active = pane.items.get(pos.min(pane.items.len().saturating_sub(1))).copied();
                }
            }
        }
        let _ = from;
        // …into the target's focused split.
        if target == self.space {
            let fp = self.focused_pane;
            if let Some(p) = self.pane_mut(fp) {
                p.items.push(tid);
                p.active = Some(tid);
            }
            self.sync_active();
            self.focus_active(window, cx);
        } else {
            if let Some(st) = self.spaces[target].saved.as_mut() {
                let fp = st.focused_pane;
                if let Some(p) = st.panes.iter_mut().find(|p| p.id == fp) {
                    p.items.push(tid);
                    p.active = Some(tid);
                }
            }
            self.switch_space(target, window, cx);
        }
        let name = self.spaces[self.space].name.clone();
        self.flash(format!("Moved to {name}"), false, cx);
        cx.notify();
    }

    /// Asks first, in the dialog: close space `i`? Its tabs aren't closed, they move.
    pub(super) fn ask_close_space(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.spaces.len() < 2 {
            return self.flash("This is the only space".into(), true, cx);
        }
        let Some(name) = self.spaces.get(i).map(|s| s.name.clone()) else { return };
        let ws = cx.entity().downgrade();
        self.open_ask(
            crate::dialog::Ask {
                title: format!("Close the space “{name}”?"),
                detail: "Its tabs stay open: they move to another space.".into(),
                buttons: vec!["Close Space".into()],
                danger: false,
                cancel_default: false,
                cancel_label: None,
                output: None,
                on_answer: Rc::new(move |_, window, cx| {
                    let ws = ws.clone();
                    // Deferred: the dialog's answer runs inside a workspace update.
                    window.defer(cx, move |window, cx| {
                        ws.update(cx, |ws, cx| ws.close_space_at(i, window, cx)).ok();
                    });
                }),
            },
            window,
            cx,
        );
    }

    /// Closes space `i` (going back where you were if it wasn't the shown one); its tabs go to
    /// the space shown before it.
    pub(super) fn close_space_at(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.spaces.len() {
            return;
        }
        let back = self.space;
        if i != back {
            self.switch_space(i, window, cx);
            self.last_space = back;
        }
        self.close_space(window, cx);
    }

    pub(super) fn close_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.spaces.len() < 2 {
            return self.flash("This is the only space".into(), true, cx);
        }
        let closing = self.space;
        let to = if self.last_space != closing && self.last_space < self.spaces.len() { self.last_space } else if closing > 0 { closing - 1 } else { 1 };
        let tabs: Vec<usize> = self.panes.iter().flat_map(|p| p.items.iter().copied()).collect();
        self.switch_space(to, window, cx);
        self.spaces.remove(closing);
        if self.space > closing {
            self.space -= 1;
        }
        self.last_space = self.space;
        let fp = self.focused_pane;
        if let Some(p) = self.pane_mut(fp) {
            for t in tabs {
                if !p.items.contains(&t) {
                    p.items.push(t);
                }
            }
        }
        self.sync_active();
        cx.notify();
    }

    pub(super) fn rename_space(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if !name.is_empty() {
            self.spaces[self.space].name = name.to_string();
        }
        cx.notify();
    }

    pub(super) fn cycle_space(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.spaces.len() as isize;
        if n < 2 {
            return;
        }
        let i = (self.space as isize + step).rem_euclid(n) as usize;
        self.switch_space(i, window, cx);
    }

    /// ⌃N: that space (making one if it's the next number).
    pub(super) fn go_space(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i < self.spaces.len() {
            self.switch_space(i, window, cx);
        } else if i == self.spaces.len() {
            self.new_space(None, window, cx);
        }
    }

    /// What a space's split shows (its tab's title), for the spaces' tooltips and the overview.
    pub(super) fn space_panes(&self, i: usize, cx: &App) -> (Vec<String>, usize) {
        let (panes, n_tabs): (Vec<&Pane>, usize) = if i == self.space {
            (self.panes.iter().collect(), self.panes.iter().map(|p| p.items.len()).sum())
        } else {
            let st = self.spaces[i].saved.as_ref();
            (st.map(|st| st.panes.iter().collect()).unwrap_or_default(), st.map(|st| st.panes.iter().map(|p| p.items.len()).sum()).unwrap_or(0))
        };
        let titles = panes.iter().map(|p| p.active.and_then(|t| self.tab_ix(t)).map(|ix| self.tab_name(&self.tabs[ix], cx)).unwrap_or_default()).collect();
        (titles, n_tabs)
    }

    pub(super) fn toggle_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overview = !self.overview;
        if self.overview {
            window.focus(&self.overview_focus, cx);
        } else {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// A space's splits, drawn small (the overview).
    pub(super) fn mini_layout(&self, node: &Layout, panes: &[Pane], color: Hsla, cx: &App) -> AnyElement {
        match node {
            Layout::Pane(id) => {
                let title = panes.iter().find(|p| p.id == *id).and_then(|p| p.active).and_then(|t| self.tab_ix(t)).map(|ix| self.tab_name(&self.tabs[ix], cx)).unwrap_or_default();
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .m(px(2.))
                    .p(px(4.))
                    .rounded(theme::r_sm())
                    .border_1()
                    .border_color(color.opacity(0.5))
                    .bg(theme::bg_editor())
                    .overflow_hidden()
                    .text_size(theme::text_sm())
                    .text_color(theme::fg_dim())
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(title))
                    .into_any_element()
            }
            Layout::Split { vertical, ratio, a, b } => div()
                .flex()
                .when(!*vertical, |d| d.flex_col())
                .size_full()
                .child(div().flex().min_w_0().min_h_0().when(*vertical, |d| d.w(relative(*ratio)).h_full()).when(!*vertical, |d| d.h(relative(*ratio)).w_full()).child(self.mini_layout(a, panes, color, cx)))
                .child(div().flex().flex_1().min_w_0().min_h_0().child(self.mini_layout(b, panes, color, cx)))
                .into_any_element(),
        }
    }

    /// Every space at a glance: click one (or press its number) to go there.
    pub(super) fn render_overview(&self, cx: &mut Context<Self>) -> AnyElement {
        let cards = self.spaces.iter().enumerate().map(|(i, sp)| {
            let on = i == self.space;
            let color = space_color(sp.color);
            let (layout, panes): (&Layout, &[Pane]) = if on { (&self.layout, &self.panes) } else { sp.saved.as_ref().map(|st| (&st.layout, st.panes.as_slice())).unwrap_or((&self.layout, &self.panes)) };
            div()
                .id(("space-card", i))
                .debug_selector(move || format!("space-card-{i}"))
                .w(px(300.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .rounded(theme::r_lg())
                .bg(theme::bg_popup())
                .border_1()
                .border_color(if on { color } else { theme::border() })
                .hover(|s| s.border_color(color))
                .on_click(cx.listener(move |ws, _, w, cx| ws.switch_space(i, w, cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().size(px(9.)).rounded(theme::r_sm()).bg(color))
                        .child(div().flex_1().text_color(theme::fg_bright()).font_weight(FontWeight::MEDIUM).child(sp.name.clone()))
                        .when(i < 9, |d| d.child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("⌃{}", i + 1)))),
                )
                .child(div().h(px(170.)).flex().child(self.mini_layout(layout, panes, color, cx)))
        });
        let new_card = div()
            .id("space-card-new")
            .debug_selector(|| "space-card-new".into())
            .w(px(300.))
            .h(px(214.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::r_lg())
            .border_1()
            .border_dashed()
            .border_color(theme::border())
            .text_color(theme::fg_dim())
            .hover(|s| s.bg(theme::ghost_hover()).text_color(theme::fg_bright()))
            .on_click(cx.listener(|ws, _, w, cx| {
                ws.new_space(None, w, cx);
            }))
            .child("+  New space");
        div()
            .id("space-overview")
            .debug_selector(|| "space-overview".into())
            .track_focus(&self.overview_focus)
            .on_key_down(cx.listener(|ws, ev: &KeyDownEvent, w, cx| {
                let k = ev.keystroke.key.as_str();
                if k == "escape" {
                    ws.toggle_overview(w, cx);
                } else if let Ok(n) = k.parse::<usize>()
                    && (1..=9).contains(&n)
                {
                    ws.go_space(n - 1, w, cx);
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, w, cx| ws.toggle_overview(w, cx)))
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .bg(theme::scrim())
            .child(div().text_size(theme::text_lg()).text_color(theme::fg_dim()).child("Spaces — click one, or press its number · Esc"))
            .child(div().max_w(px(960.)).flex().flex_wrap().justify_center().gap(px(16.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).children(cards).child(new_card))
            .into_any_element()
    }
}
