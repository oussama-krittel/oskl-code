//! The first launch, in two steps: the theme, then where things go, beside a copy of the app's
//! window that shows each choice at once. It never comes back by itself (`:welcome`, or the app's
//! menu). A child of `workspace`.

use super::*;
use crate::settings::SpacesAt;
use crate::theme::Theme;

pub(super) struct Welcome {
    pub(super) focus: FocusHandle,
    /// The second step: the layout (the first is the theme).
    layout: bool,
    /// The theme under the pointer: shown in the small window only, until it's clicked.
    hover: Option<Theme>,
    list: ScrollHandle,
}

/// The first launch: nothing was ever saved.
pub fn first_launch() -> bool {
    crate::settings::path().is_some_and(|p| !p.exists())
}

impl Workspace {
    /// Runs a command (for the pictures drawn by tests).
    #[cfg(test)]
    pub fn command(&mut self, c: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command(c, window, cx);
    }

    #[cfg(test)]
    pub fn lay_out(&mut self, top: bool, right: bool, spaces: SpacesAt) {
        self.settings.nav_top = top;
        self.settings.sidebar_right = right;
        self.settings.spaces = spaces;
        if let Some(w) = &mut self.welcome {
            w.layout = true;
        }
    }

    pub fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let list = ScrollHandle::new();
        list.scroll_to_item(Theme::all().iter().position(|t| *t == theme::current()).unwrap_or(0));
        self.welcome = Some(Welcome { focus, layout: false, hover: None, list });
        cx.notify();
    }

    pub(super) fn end_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome.take().is_some() {
            // Saved even when nothing was changed: that is what makes it the first launch only.
            self.settings.save();
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn welcome_step(&mut self, layout: bool, cx: &mut Context<Self>) {
        if let Some(w) = &mut self.welcome {
            w.layout = layout;
            w.hover = None;
            cx.notify();
        }
    }

    fn welcome_theme(&mut self, by: isize, cx: &mut Context<Self>) {
        let all = Theme::all();
        let at = all.iter().position(|t| *t == theme::current()).unwrap_or(0) as isize;
        let to = (at + by).clamp(0, all.len() as isize - 1) as usize;
        if let Some(w) = &mut self.welcome {
            w.hover = None;
            w.list.scroll_to_item(to);
        }
        self.set_theme(all[to], cx);
    }

    pub(super) fn render_welcome_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let w = self.welcome.as_ref()?;
        let (focus, layout, hover, list) = (w.focus.clone(), w.layout, w.hover, w.list.clone());
        let vp = window.viewport_size();
        let (vw, vh) = (vp.width / gpui::px(1.) / ui::scale(), vp.height / gpui::px(1.) / ui::scale());
        let (top, right, spaces) = (self.settings.nav_top, self.settings.sidebar_right, self.spaces_at());
        let shown = hover.unwrap_or(theme::current());

        // The choices keep a column; the window shown takes all the rest, near the app's own shape.
        let edge = (vw * 0.025).clamp(18., 48.);
        let col = (vw * 0.23).clamp(212., 340.);
        let gap = (vw * 0.024).clamp(16., 44.);
        let w = vw - 2. * edge - col - gap;
        let room = (vh - (shell::TITLE_H + 8.) - edge).max(300.);
        let h = room.min(w * 0.9);
        // (In a small window the choices need more height than the window shown.)
        let tall = h.max(room.min(480.));
        let short = room < 480.;

        let (heading, about) = if layout { ("Pick a layout", "Where the views, the sidebar and your spaces go.") } else { ("Pick a theme", "Hover to try one, click to keep it.") };
        let step = |on: bool| div().h(px(4.)).w(px(if on { 22. } else { 10. })).rounded(px(2.)).bg(if on { theme::accent() } else { theme::ghost_fill() });
        let head = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(5.))
            .child(div().flex().items_center().gap(px(5.)).mb(px(9.)).child(step(!layout)).child(step(layout)).child(div().ml(px(5.)).text_size(px(11.)).text_color(theme::fg_dim()).child(if layout { "Step 2 of 2" } else { "Step 1 of 2" })))
            .child(div().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(heading))
            .when(!(short && layout), |d| d.child(div().text_size(px(12.)).text_color(theme::fg_dim()).child(about)));
        let choices = if layout { self.welcome_layout(short, cx) } else { self.welcome_themes(&list, cx) };
        let button = |id: &'static str, label: &'static str, icon: Option<&str>, kind: ui::Btn| ui::button(id, label, icon, kind).debug_selector(move || id.to_string());
        let buttons = div().flex().flex_none().flex_col().gap(px(8.));
        let buttons = if layout {
            buttons
                .when(!self.has_project, |d| {
                    d.child(button("welcome-folder", "Open a folder…", Some("folder"), ui::Btn::Secondary).on_click(cx.listener(|ws, _, window, cx| {
                        ws.end_welcome(window, cx);
                        ws.open_folder(&OpenFolder, window, cx);
                    })))
                })
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(button("welcome-back", "Back", None, ui::Btn::Secondary).on_click(cx.listener(|ws, _, _, cx| ws.welcome_step(false, cx))))
                        .child(button("welcome-done", "Start", None, ui::Btn::Primary).flex_1().on_click(cx.listener(|ws, _, window, cx| ws.end_welcome(window, cx)))),
                )
        } else {
            buttons.child(button("welcome-next", "Next", None, ui::Btn::Primary).on_click(cx.listener(|ws, _, _, cx| ws.welcome_step(true, cx))))
        };

        // The app at its own size where there's room for a window of it, else the whole made smaller.
        let real = w.max(if w < 560. { w / 0.47 } else { 1200. });
        let was = ui::scale();
        ui::set_scale(was * w / real);
        let window_shown = theme::with(shown, || sample(top, right, spaces, real, h * real / w));
        ui::set_scale(was);

        Some(
            div()
                .key_context("Welcome")
                .debug_selector(|| "welcome".into())
                .track_focus(&focus)
                .on_key_down(cx.listener(|ws, ev: &KeyDownEvent, window, cx| {
                    let layout = ws.welcome.as_ref().is_some_and(|w| w.layout);
                    match ev.keystroke.key.as_str() {
                        "escape" => ws.end_welcome(window, cx),
                        "enter" if layout => ws.end_welcome(window, cx),
                        "enter" => ws.welcome_step(true, cx),
                        "down" if !layout => ws.welcome_theme(1, cx),
                        "up" if !layout => ws.welcome_theme(-1, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .relative()
                .size_full()
                .font_family(theme::UI_FONT)
                .text_size(theme::ui_text())
                .bg(theme::bg_side())
                .text_color(theme::fg())
                .flex()
                .items_center()
                .justify_center()
                .pt(px(shell::TITLE_H + 8.))
                .pb(px(edge))
                // The window still moves by its top.
                .child(self.moves_window(div().absolute().top_0().left_0().right_0().h(px(shell::TITLE_H)), cx))
                .child(
                    div()
                        .flex()
                        .gap(px(gap))
                        .items_center()
                        .child(div().flex().flex_col().flex_none().w(px(col)).h(px(tall)).gap(px(if short { 14. } else { 18. })).child(head).child(choices).child(buttons))
                        .child(div().debug_selector(|| "welcome-sample".into()).flex_none().w(px(w)).h(px(h)).rounded(px(10. * w / real)).shadow_lg().child(window_shown)),
                )
                .into_any_element(),
        )
    }

    /// The first step's list of themes.
    fn welcome_themes(&self, list: &ScrollHandle, cx: &mut Context<Self>) -> AnyElement {
        let current = theme::current();
        let themes = div().id("welcome-themes").debug_selector(|| "welcome-themes".into()).size_full().overflow_y_scroll().track_scroll(list).flex().flex_col().p(px(4.)).children(Theme::all().into_iter().map(|t| {
            let id = SharedString::from(format!("welcome-theme-{}", t.id()));
            let on = t == current;
            div()
                .id(id.clone())
                .debug_selector(move || id.to_string())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(30.))
                .px(px(7.))
                .rounded(px(5.))
                .cursor_pointer()
                .when(on, |d| d.bg(theme::selected_focused()).text_color(theme::fg_bright()))
                .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
                .on_hover(cx.listener(move |ws, over: &bool, _, cx| {
                    if let Some(w) = &mut ws.welcome {
                        if *over {
                            w.hover = Some(t);
                        } else if w.hover == Some(t) {
                            w.hover = None;
                        }
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |ws, _, _, cx| ws.set_theme(t, cx)))
                .child(crate::theme_preview::chip(t))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.)).child(t.label()))
                .when(on, |d| d.child(ui::small_icon("check", theme::accent()).size(px(12.))))
        }));
        div().flex_1().min_h_0().rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::bg_editor()).overflow_hidden().child(ui::scrolled(themes, list)).into_any_element()
    }

    /// The second step's choices, the same as in Settings › Layout.
    fn welcome_layout(&self, short: bool, cx: &mut Context<Self>) -> AnyElement {
        let (top, right, spaces) = (self.settings.nav_top, self.settings.sidebar_right, self.spaces_at());
        let seg = |id: &'static str, label: &'static str, on: bool, enabled: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(px(28.))
                .rounded(px(5.))
                .text_size(px(12.))
                .when(on, |d| d.bg(theme::bg_editor()).text_color(theme::fg_bright()).shadow_sm())
                .when(!on && enabled, |d| d.cursor_pointer().text_color(theme::fg_dim()).hover(|s| s.text_color(theme::fg_bright())))
                .when(!enabled, |d| d.text_color(theme::fg_muted()).opacity(0.45).tooltip(ui::tooltip("On the window's edge: with the views in the title bar (the icon bar is there now)")))
                .child(label)
        };
        let group = |title: &'static str, about: &'static str, segs: Vec<Stateful<Div>>| {
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(title))
                .child(div().flex().gap(px(2.)).p(px(2.)).rounded(px(7.)).bg(theme::ghost_fill()).children(segs))
                .when(!short, |d| d.child(div().text_size(px(11.)).text_color(theme::fg_dim()).child(about)))
        };
        let spaces_seg = |at: SpacesAt, id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            let enabled = at != SpacesAt::Outer || top;
            seg(id, label, spaces == at, enabled).when(enabled, |d| {
                d.on_click(cx.listener(move |ws, _, _, cx| {
                    ws.settings.spaces = at;
                    ws.settings.save();
                    cx.notify();
                }))
            })
        };
        let views = vec![
            seg("welcome-nav-side", "Icon bar", !top, true).on_click(cx.listener(|ws, _, _, cx| ws.set_nav_top(false, cx))),
            seg("welcome-nav-top", "Title bar", top, true).on_click(cx.listener(|ws, _, _, cx| ws.set_nav_top(true, cx))),
        ];
        let sides = [("welcome-left", "Left", false), ("welcome-right", "Right", true)].map(|(id, label, to)| {
            seg(id, label, right == to, true).on_click(cx.listener(move |ws, _, w, cx| {
                if ws.settings.sidebar_right != to {
                    ws.toggle_sidebar_side(&ToggleSidebarSide, w, cx);
                }
            }))
        });
        let places = vec![
            spaces_seg(SpacesAt::Inner, "welcome-spaces-inner", "Inner", cx),
            spaces_seg(SpacesAt::Outer, "welcome-spaces-outer", "Outer", cx),
            spaces_seg(SpacesAt::Bottom, "welcome-spaces-bottom", "Bottom", cx),
        ];
        div()
            .id("welcome-layout")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(if short { 14. } else { 20. }))
            .child(group("Views", if top { "Code, Git, Data… as tabs along the top." } else { "Code, Git, Data… as icons on the window's edge." }, views))
            .child(group("Sidebar", if right { "Files on the right of your code." } else { "Files on the left of your code." }, sides.into()))
            .child(group(
                "Spaces",
                match spaces {
                    SpacesAt::Inner => "Marks between the sidebar and your code.",
                    SpacesAt::Outer => "Marks on the window's edge.",
                    SpacesAt::Bottom => "Named, at the bottom of the sidebar.",
                },
                places,
            ))
            .into_any_element()
    }
}

const CODE: &str = "// What is still to be sent
import { shelf } from \"./shelves\"

export function waiting(orders: Order[]) {
  const limit = 30
  return orders
    .filter((o) => !o.sent)
    .slice(0, limit)
}
";

/// The code of the window shown, colored as the editor does it: each line, and its minimap's bars
/// (start, length, color).
fn sample_code() -> Vec<(StyledText, Vec<(usize, usize, Hsla)>)> {
    let spans = crate::highlight::detect(std::path::Path::new("orders.ts")).and_then(|l| crate::highlight::highlight(l, CODE)).unwrap_or_default();
    CODE.split('\n')
        .enumerate()
        .map(|(row, line)| {
            // (The code is all ASCII: a column is a byte.)
            let mut colored: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
            for (cols, h) in spans.get(row).into_iter().flatten() {
                let r = cols.start..cols.end.min(line.len());
                if r.start < r.end && colored.last().is_none_or(|(p, _)| p.end <= r.start) {
                    colored.push((r, HighlightStyle { color: Some(crate::highlight::color(*h)), font_style: crate::highlight::is_comment(*h).then_some(FontStyle::Italic), ..Default::default() }));
                }
            }
            let color = |i: usize| colored.iter().find(|(r, _)| r.contains(&i)).and_then(|(_, s)| s.color).unwrap_or(theme::fg());
            let mut bars: Vec<(usize, usize, Hsla)> = Vec::new();
            for (i, _) in line.bytes().enumerate().filter(|(_, b)| *b != b' ') {
                match bars.last_mut() {
                    Some((at, len, c)) if *at + *len == i && *c == color(i) => *len += 1,
                    _ => bars.push((i, 1, color(i))),
                }
            }
            (StyledText::new(SharedString::from(line)).with_highlights(colored), bars)
        })
        .collect()
}

/// A copy of the app's window, `w` by `h` before the interface's scale, laid out as the choices
/// make it: the sizes are the ones the title bar, the sidebar, the splits and the status bar are
/// drawn with, so it is the app as it will be, in the theme and at the scale set around the call.
fn sample(top: bool, right: bool, spaces: SpacesAt, w: f32, h: f32) -> AnyElement {
    let line = theme::border();
    let round = px(10.);
    let compact = w < shell::STACK_W;
    let docked = top && !right;
    let small = |name: &str, color: Hsla| ui::small_icon(name, color);
    let lights = div().absolute().left(px(12.)).top(px(9.)).flex().gap(px(8.)).children([0xff5f57, 0xfebc2e, 0x28c840].map(|c| div().size(px(12.)).rounded_full().bg(theme::c(c))));
    let button = |icon: &str, on: bool| div().flex().flex_none().items_center().justify_center().size(px(24.)).child(small(icon, if on { theme::accent() } else { theme::fg_muted() }));
    let finder = |label: &'static str| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(24.))
            .px(px(8.))
            .rounded(px(7.))
            .border_1()
            .border_color(line)
            .bg(theme::bg_editor())
            .text_color(theme::fg_muted())
            .child(small("search", theme::fg_muted()).size(px(12.)))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
            .when(!compact, |d| d.child(shell::kbd(crate::keybindings::text("⌘P").into_owned())))
    };
    let project = || div().flex().items_center().h(px(24.)).min_w_0().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright());
    let name = || div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child("bookshelf");
    let down = || small("chevron-down", theme::fg_muted()).size(px(10.));
    let bar = || div().relative().flex().flex_none().items_center().h(px(shell::TITLE_H)).pr(px(8.)).bg(theme::bg_side()).border_b_1().border_color(line).text_size(px(12.)).overflow_hidden();

    let title = if top {
        let tab = |label: &'static str, on: bool| div().flex().flex_none().items_center().h(px(24.)).px(px(10.)).rounded(px(6.)).text_color(if on { theme::fg_bright() } else { theme::fg_dim() }).when(on, |d| d.bg(theme::selected())).child(label);
        bar()
            .gap(px(2.))
            .pl(px(if docked { 8. } else { LIGHTS_W }))
            .rounded_tr(if docked { round } else { px(0.) })
            .rounded_tl(if docked { px(0.) } else { round })
            .when(!docked, |d| d.child(button("sidebar", true)).child(div().w(px(4.))))
            .child(tab("Code", true))
            .child(tab("Git", false))
            .child(tab("Pull requests", false))
            .child(div().flex_none().w(gpui::px(1.)).h(px(14.)).mx(px(4.)).bg(line))
            .child(tab("Data", false))
            .child(tab("API", false))
            .child(tab("Notes", false))
            .when(docked, |d| d.child(div().flex_1()))
            .when(!docked, |d| d.child(div().flex().flex_grow(1.).min_w_0().justify_center().child(project().gap(px(5.)).px(px(8.)).child(name()).child(down()))))
            .child(finder("Open file").flex_shrink(1000.).min_w(px(110.)).w(px(if compact { 120. } else { 240. })))
            .child(div().w(px(6.)))
            .child(button("folder", false))
            .child(button("new-folder", false))
            .child(button("plus", false))
            .when(!compact, |d| d.child(button("split", false)))
            .child(button("panel", false))
            .child(button("settings", false))
    } else {
        bar()
            .gap(px(6.))
            .pl(px(LIGHTS_W))
            .rounded_t(round)
            .child(button("sidebar", true))
            .child(project().gap(px(6.)).px(px(8.)).child(small("folder", theme::fg_muted())).child(name()).child(down()))
            .child(div().flex().flex_1().min_w_0().justify_center().child(finder("Go to file or command").w_full().max_w(px(440.)).min_w_0()))
            .when(!compact, |d| d.child(button("split", false)))
            .child(button("panel", false))
    };

    let icons = (!top).then(|| {
        let tool = |icon: &str| div().flex().flex_none().items_center().justify_center().w(px(ACTIVITY_W)).h(px(34.)).child(ui::icon(icon, theme::fg_muted()));
        let item = |icon: &str, on: bool| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(ACTIVITY_W))
                .h(px(40.))
                .when(on && !right, |d| d.border_l_2())
                .when(on && right, |d| d.border_r_2())
                .border_color(theme::fg_bright())
                .child(ui::icon(icon, if on { theme::fg_bright() } else { theme::fg_muted() }).size(px(19.)))
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(ACTIVITY_W))
            .h_full()
            .overflow_hidden()
            .bg(theme::bg_side())
            .when(!right, |d| d.border_r_1())
            .when(right, |d| d.border_l_1())
            .border_color(line)
            .child(item("files", true))
            .children(["git", "pull-request", "database", "api", "note"].map(|i| item(i, false)))
            .child(div().flex_1())
            .children(["folder", "new-folder", "plus", "inline"].map(tool))
            .child(div().flex_none().mx(px(10.)).my(px(2.)).h(px(1.)).bg(line))
            .child(item("settings", false))
    });

    let outer = spaces == SpacesAt::Outer;
    let rail = (spaces != SpacesAt::Bottom).then(|| {
        let start = if top { shell::TITLE_H } else { 0. };
        div()
            .relative()
            .flex_none()
            .w(px(12.))
            .h_full()
            .pt(px(start))
            .flex()
            .flex_col()
            .items_center()
            .bg(theme::bg_side())
            .when(outer && !right, |d| d.rounded_tl(round))
            .when(outer && right, |d| d.rounded_tr(round))
            .when(!top && !right, |d| d.border_r_1())
            .when(!top && right, |d| d.border_l_1())
            .when(top, |d| d.child(edge_under_bar(right)))
            .border_color(line)
            .child(div().flex().flex_col().items_center().gap(px(5.)).pt(px(38.)).children((0..3).map(|i| {
                let on = i == 0;
                div().w(px(if on { 4. } else { 3. })).h(px(if on { 26. } else { 18. })).rounded(px(2.)).bg(space_color(i).opacity(if on { 1. } else { 0.4 }))
            })))
            .when(top, |d| {
                let strip = div().absolute().top_0().left_0().w_full().h(px(shell::TITLE_H)).bg(theme::bg_side()).border_b_1().border_color(line);
                d.child(strip.when(outer && !right, |d| d.rounded_tl(round)).when(outer && right, |d| d.rounded_tr(round)))
            })
            // Over the sidebar beside it.
            .child(deferred(
                div()
                    .absolute()
                    .top(px(start + 8.))
                    .when(right == outer, |d| d.right(px(1.)))
                    .when(right != outer, |d| d.left(px(1.)))
                    .w(px(17.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(theme::bg_side())
                    .border_1()
                    .border_color(theme::border_input())
                    .shadow_sm()
                    .child(ui::icon(if right { "chevron-left" } else { "chevron-right" }, theme::fg()).size(px(11.))),
            ))
    });

    let side = {
        let tab = |label: &'static str, on: bool| div().px(px(10.)).py(px(4.)).border_b_2().border_color(if on { theme::accent() } else { transparent_black() }).text_color(if on { theme::fg_bright() } else { theme::fg_dim() }).child(label);
        let tool = |icon: &str| div().flex().flex_none().items_center().justify_center().size(px(22.)).child(ui::icon(icon, theme::fg()));
        let row = |depth: usize, name: &'static str, folder: bool, on: bool| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .w_full()
                .h(theme::row_h())
                .pl(px(if depth == 0 { 4. } else { 8. + (depth - 1) as f32 * 12. }))
                .pr(px(10.))
                .gap(px(4.))
                .when(on, |d| d.bg(theme::selected()))
                .child(if folder { small("chevron-down", theme::fg()) } else { small("dot", transparent_black()) })
                .when(depth > 0, |d| d.child(if folder { ui::folder_icon(name, true) } else { ui::file_icon(name) }))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_color(theme::fg()).when(depth == 0, |d| d.font_weight(FontWeight::SEMIBOLD)).child(name))
        };
        let pill = |i: usize, name: &'static str| {
            let color = space_color(i);
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(9.))
                .rounded(px(12.))
                .border_1()
                .when(i == 0, |d| d.bg(color.opacity(0.14)).border_color(color.opacity(0.7)).text_color(theme::fg_bright()))
                .when(i > 0, |d| d.border_color(line).text_color(theme::fg_dim()))
                .child(div().flex_none().size(px(7.)).rounded_full().bg(color))
                .child(div().whitespace_nowrap().child(name))
        };
        let strip_tool = |icon: &str| div().flex().flex_none().items_center().justify_center().size(px(24.)).child(ui::icon(icon, theme::fg_muted()).size(px(13.)));
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(300f32.min((w - if top { 0. } else { ACTIVITY_W } - 260.).max(170.))))
            .h_full()
            .overflow_hidden()
            .px(px(5.))
            .border_color(line)
            .when(!right && !top, |d| d.border_r_1())
            .when(!right && top, |d| d.child(edge_under_bar(false)))
            .when(right, |d| d.border_l_1())
            .when(docked && !outer, |d| d.rounded_tl(round))
            .when(top && right && !outer, |d| d.rounded_tr(round))
            .text_size(px(11.))
            .bg(theme::bg_side())
            .when(docked, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .h(px(shell::TITLE_H))
                        .mx(px(-5.))
                        .pl(px(LIGHTS_W))
                        .pr(px(5.))
                        .when(!outer, |d| d.rounded_tl(round))
                        .border_b_1()
                        .border_color(line)
                        .child(project().flex_1().gap(px(5.)).px(px(6.)).child(name()).child(down()))
                        .child(button("sidebar", true)),
                )
            })
            .child(div().flex().flex_none().gap(px(4.)).px(px(8.)).pt(px(6.)).text_size(px(12.)).border_b_1().border_color(line).child(tab("Files", true)).child(tab("Search", false)).child(tab("Outline", false)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(35.))
                    .pl(px(20.))
                    .pr(px(6.))
                    .gap(px(1.))
                    .text_size(px(12.))
                    .text_color(theme::fg_bright())
                    .child(div().flex_1().font_weight(FontWeight::BOLD).child("Explorer"))
                    .children(["new-file", "new-folder", "refresh", "collapse-all"].map(tool)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(row(0, "bookshelf", true, false))
                    .child(row(1, "src", true, false))
                    .child(row(2, "orders.ts", false, true))
                    .child(row(2, "shelves.ts", false, false))
                    .child(row(1, "README.md", false, false))
                    .child(row(1, "styles.css", false, false)),
            )
            .when(spaces == SpacesAt::Bottom, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .h(px(38.))
                        .px(px(4.))
                        .border_t_1()
                        .border_color(line)
                        .text_size(px(12.))
                        .child(div().flex().flex_1().min_w_0().items_center().gap(px(5.)).overflow_hidden().child(pill(0, "Main")).child(pill(1, "Space 2")).child(pill(2, "Space 3")))
                        .child(strip_tool("plus"))
                        .child(strip_tool("maximize")),
                )
            })
    };

    let pane = {
        let glyph = |icon: &str| div().flex().flex_none().items_center().justify_center().size(px(18.)).child(small(icon, theme::fg_dim()).size(px(12.)));
        let action = |icon: &str| div().flex().flex_none().items_center().justify_center().size(px(22.)).child(small(icon, theme::fg_muted()));
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(24.))
            .pl(px(8.))
            .pr(px(4.))
            .gap(px(6.))
            .text_size(px(12.))
            .bg(theme::bg_side())
            .border_b_1()
            .border_color(line)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h_full()
                    .gap(px(4.))
                    .px(px(8.))
                    .bg(theme::bg_editor())
                    .text_color(theme::fg_bright())
                    .child(div().text_color(theme::frame_focused()).child("1"))
                    .child(ui::file_icon("orders.ts").size(px(12.)))
                    .child("orders.ts")
                    .child(div().flex().items_center().justify_center().size(px(14.)).child(small("close", theme::fg_dim()).size(px(10.)))),
            )
            .child(div().flex_1())
            .children(["wrap", "split", "inline", "terminal", "close"].map(glyph));
        let crumb = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(24.))
            .pl(px(14.))
            .pr(px(6.))
            .border_b_1()
            .border_color(line)
            .text_size(px(12.))
            .text_color(theme::fg_muted())
            .child("src")
            .child("›")
            .child(div().text_color(theme::fg_bright()).child("orders.ts"))
            .child(div().flex_1())
            .children(["history", "blame", "search"].map(action));
        let lines = sample_code();
        const LINE: f32 = 18.;
        const TEXT: f32 = 66.;
        const CHAR: f32 = 7.224;
        let count = lines.len();
        let mut bars = Vec::new();
        let mut code = Vec::new();
        for (i, (text, line_bars)) in lines.into_iter().enumerate() {
            bars.extend(line_bars.into_iter().map(|(at, len, c)| {
                let one = 0.85;
                div().absolute().left(px(4. + at as f32 * one)).top(px(i as f32 * 2.)).w(px(len as f32 * one)).h(px(1.5)).bg(c.opacity(0.75))
            }));
            let guides = [(4..8, 0.), (6..8, 2.)].into_iter().filter(|(rows, _)| rows.contains(&i)).map(|(_, col)| div().absolute().top_0().h_full().left(px(TEXT + (col * CHAR).round())).w(gpui::px(1.)).bg(theme::indent_guide()));
            code.push(
                div()
                    .relative()
                    .flex_none()
                    .h(px(LINE))
                    .when(i == 0, |d| d.child(div().absolute().top_0().h_full().left(px(TEXT - 9.)).right_0().bg(theme::line_highlight())))
                    .children(guides)
                    .child(div().absolute().left_0().w(px(TEXT - 31.5)).flex().justify_end().text_color(if i == 0 { theme::line_number_active() } else { theme::line_number() }).child((i + 1).to_string()))
                    .when(i == 3 || i == 5, |d| d.child(div().absolute().left(px(TEXT - 17.)).text_color(theme::line_number()).child("▾")))
                    .child(div().absolute().left(px(TEXT)).whitespace_nowrap().child(text))
                    .when(i == 0, |d| d.child(div().absolute().top_0().h_full().left(px(TEXT)).w(px(2.)).bg(theme::cursor()))),
            );
        }
        let minimap = div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(12.))
            .w(px(96.))
            .bg(theme::bg_editor())
            .child(div().absolute().left_0().top_0().bottom_0().w(gpui::px(1.)).bg(line.opacity(0.6)))
            .children(bars)
            .child(div().absolute().left(gpui::px(1.)).right_0().top_0().h(px(count as f32 * 2.)).bg(theme::fg().opacity(0.09)));
        // As tall as the part of the file on screen (it scrolls until its last line is at the top).
        let tall = h - shell::TITLE_H - STATUS_H - 52.;
        let scrollbar = div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(12.))
            .child(div().absolute().top_0().left(px(1.)).w(px(10.)).h(px(tall * tall / (tall + (count - 1) as f32 * LINE))).bg(theme::scrollbar()))
            .child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(theme::cursor().opacity(0.6)));
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg_editor())
            .child(header)
            .child(crumb)
            .child(div().relative().flex_1().min_h_0().overflow_hidden().font(theme::mono()).text_size(px(12.)).line_height(px(LINE)).text_color(theme::fg()).child(div().flex().flex_col().children(code)).child(minimap).child(scrollbar))
            .child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(theme::accent()))
    };

    let status = {
        let item = || div().flex().flex_none().whitespace_nowrap().items_center().gap(px(4.)).px(px(8.)).h_full();
        let toggle = |label: &'static str, on: bool| item().child(small(if on { "check" } else { "close" }, if on { theme::git_added() } else { theme::fg_muted() })).child(label);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(STATUS_H))
            .rounded_b(round)
            .overflow_hidden()
            .bg(theme::bg_side())
            .border_t_1()
            .border_color(line)
            .text_size(px(11.))
            .child(div().flex().flex_none().px(px(8.)).child(div().size(px(8.)).rounded(px(2.)).bg(theme::accent())))
            .child(item().child(small("git", theme::fg())).child("main"))
            .child(div().flex_1())
            .child(item().child(small("error", theme::fg_muted())).child("0").child(small("warning", theme::fg_muted())).child("0"))
            .child(item().child("Ln 1, Col 1"))
            .when(w >= 780., |d| d.child(item().child("Spaces: 2")).child(item().child("UTF-8")).child(item().child("LF")))
            .child(item().child("TS"))
            .when(w >= 780., |d| d.child(item().child(small("blame", theme::fg())).child("Blame")))
            .when(w >= 1040., |d| d.child(toggle("Format", true)).child(toggle("Wrap", false)).child(toggle("Minimap", true)).child(toggle("Auto Save", true)))
            .child(item().child(small("terminal", theme::fg())))
    };

    let editor = div().flex().flex_1().min_h_0().p(px(2.)).child(pane);
    let main = div().flex().flex_col().flex_1().min_w_0().h_full();
    let (above, main) = if top { (None, main.child(title).child(editor)) } else { (Some(title), main.child(editor)) };
    let (inner_rail, outer_rail) = if outer { (None, rail) } else { (rail, None) };
    let middle = div().flex().flex_1().min_h_0();
    let middle = if right { middle.child(main).children(inner_rail).child(side).children(outer_rail).children(icons) } else { middle.children(icons).children(outer_rail).child(side).children(inner_rail).child(main) };
    div()
        .relative()
        .flex()
        .flex_col()
        .w(px(w))
        .h(px(h))
        .rounded(round)
        .overflow_hidden()
        .bg(theme::bg_editor())
        .font_family(theme::UI_FONT)
        .text_size(theme::ui_text())
        .text_color(theme::fg())
        .children(above)
        .child(middle)
        .child(status)
        // Over whatever is in the corner, as the system draws them.
        .child(lights)
        // The window's own thin edge.
        .child(div().absolute().inset_0().rounded(round).border_1().border_color(line))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    #[gpui::test]
    fn the_welcome_sets_theme_and_layout_and_goes(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        assert!(cx.debug_bounds("welcome").is_none(), "not by itself: only on the first launch");
        ws.update_in(cx, |ws, window, cx| ws.run_command("welcome", window, cx));
        let click = |cx: &mut VisualTestContext, s: &'static str| {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            let at = cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} is on screen")).center();
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
        };
        // The theme first.
        let was = crate::theme::current();
        crate::keybindings::press(cx, "down");
        assert_ne!(crate::theme::current(), was);
        crate::keybindings::press(cx, "up");
        assert_eq!(crate::theme::current(), was);
        assert!(cx.debug_bounds("welcome-nav-top").is_none(), "the layout is the second step");
        click(cx, "welcome-next");
        // Then the layout. The window's edge is taken while the icon bar is on it.
        click(cx, "welcome-spaces-outer");
        ws.read_with(cx, |ws, _| assert_eq!(ws.settings.spaces, crate::settings::SpacesAt::Inner));
        click(cx, "welcome-nav-top");
        click(cx, "welcome-right");
        click(cx, "welcome-spaces-outer");
        ws.read_with(cx, |ws, _| {
            assert!(ws.settings.nav_top && ws.settings.sidebar_right);
            assert_eq!(ws.settings.spaces, crate::settings::SpacesAt::Outer);
        });
        click(cx, "welcome-back");
        crate::keybindings::press(cx, "enter");
        click(cx, "welcome-nav-side");
        click(cx, "welcome-left");
        click(cx, "welcome-spaces-inner");
        click(cx, "welcome-done");
        assert!(ws.read_with(cx, |ws, _| ws.welcome.is_none()));
        assert!(!super::first_launch(), "never again by itself");
    }
}
