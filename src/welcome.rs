//! The first launch: the theme and where things go, picked beside a small window that shows them
//! at once. One page, and it never comes back by itself (`:welcome`, or the app's menu). A child of
//! `workspace`.

use super::*;
use crate::settings::SpacesAt;
use crate::theme::{Syntax, Theme};

pub(super) struct Welcome {
    pub(super) focus: FocusHandle,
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

    pub fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let list = ScrollHandle::new();
        list.scroll_to_item(Theme::all().iter().position(|t| *t == theme::current()).unwrap_or(0));
        self.welcome = Some(Welcome { focus, hover: None, list });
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
        let (focus, hover, list) = (w.focus.clone(), w.hover, w.list.clone());
        let vp = window.viewport_size();
        let current = theme::current();
        let shown = hover.unwrap_or(current);
        let title = |t: &'static str| div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_dim()).child(t);
        let track = || div().flex().gap(px(2.)).p(px(2.)).rounded(px(7.)).bg(theme::ghost_fill());
        let seg = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(px(26.))
                .rounded(px(5.))
                .cursor_pointer()
                .text_size(px(12.))
                .when(on, |d| d.bg(theme::bg_editor()).text_color(theme::fg_bright()).shadow_sm())
                .when(!on, |d| d.text_color(theme::fg_dim()).hover(|s| s.text_color(theme::fg_bright())))
                .child(label)
        };
        let (top, right, spaces) = (self.settings.nav_top, self.settings.sidebar_right, self.spaces_at());

        let themes = div().id("welcome-themes").debug_selector(|| "welcome-themes".into()).size_full().overflow_y_scroll().track_scroll(&list).flex().flex_col().p(px(4.)).children(Theme::all().into_iter().map(|t| {
            let id = SharedString::from(format!("welcome-theme-{}", t.id()));
            let on = t == current;
            div()
                .id(id.clone())
                .debug_selector(move || id.to_string())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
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

        let spaces_seg = |at: SpacesAt, id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            seg(id, label, spaces == at).on_click(cx.listener(move |ws, _, _, cx| {
                // The window's edge is free once the views are in the title bar.
                if at == SpacesAt::Outer {
                    ws.settings.nav_top = true;
                }
                ws.settings.spaces = at;
                ws.settings.save();
                cx.notify();
            }))
        };
        let choices = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(280.))
            .gap(px(8.))
            .child(title("Theme"))
            .child(div().flex_1().min_h(px(120.)).rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::bg_editor()).overflow_hidden().child(ui::scrolled(themes, &list)))
            .child(title("Views").mt(px(6.)))
            .child(
                track()
                    .child(seg("welcome-nav-side", "Icon bar", !top).on_click(cx.listener(|ws, _, _, cx| ws.set_nav_top(false, cx))))
                    .child(seg("welcome-nav-top", "Title bar", top).on_click(cx.listener(|ws, _, _, cx| ws.set_nav_top(true, cx)))),
            )
            .child(title("Sidebar").mt(px(6.)))
            .child(track().children([("welcome-left", "Left", false), ("welcome-right", "Right", true)].map(|(id, label, to)| {
                seg(id, label, right == to).on_click(cx.listener(move |ws, _, w, cx| {
                    if ws.settings.sidebar_right != to {
                        ws.toggle_sidebar_side(&ToggleSidebarSide, w, cx);
                    }
                }))
            })))
            .child(title("Spaces").mt(px(6.)))
            .child(
                track()
                    .child(spaces_seg(SpacesAt::Inner, "welcome-spaces-inner", "Beside", cx))
                    .child(spaces_seg(SpacesAt::Outer, "welcome-spaces-outer", "Edge", cx))
                    .child(spaces_seg(SpacesAt::Bottom, "welcome-spaces-bottom", "Bottom", cx)),
            );

        let (vw, vh) = (vp.width / gpui::px(1.) / ui::scale(), vp.height / gpui::px(1.) / ui::scale());
        let (w, h) = ((vw - 80.).clamp(520., 1080.), (vh - 200.).clamp(330., 560.));
        let open = self.has_project;
        Some(
            div()
                .key_context("Welcome")
                .debug_selector(|| "welcome".into())
                .track_focus(&focus)
                .on_key_down(cx.listener(|ws, ev: &KeyDownEvent, window, cx| {
                    match ev.keystroke.key.as_str() {
                        "escape" | "enter" => ws.end_welcome(window, cx),
                        "down" => ws.welcome_theme(1, cx),
                        "up" => ws.welcome_theme(-1, cx),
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
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(20.))
                // The window still moves by its top.
                .child(self.moves_window(div().absolute().top_0().left_0().right_0().h(px(shell::TITLE_H)), cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(4.))
                        .child(div().text_size(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child("Make it yours"))
                        .child(div().text_size(px(13.)).text_color(theme::fg_dim()).child("Pick a look and a layout. Settings (⌘,) has them any time.")),
                )
                .child(div().flex().gap(px(24.)).w(px(w)).h(px(h)).child(choices).child(theme::with(shown, || sample(top, right, spaces))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(!open, |d| {
                            d.child(ui::button("welcome-folder", "Open a folder…", Some("folder"), ui::Btn::Secondary).debug_selector(|| "welcome-folder".into()).on_click(cx.listener(|ws, _, window, cx| {
                                ws.end_welcome(window, cx);
                                ws.open_folder(&OpenFolder, window, cx);
                            })))
                        })
                        .child(ui::button("welcome-done", "Start", None, ui::Btn::Primary).debug_selector(|| "welcome-done".into()).on_click(cx.listener(|ws, _, window, cx| ws.end_welcome(window, cx)))),
                )
                .into_any_element(),
        )
    }
}

/// A small window of the app, as the choices make it, in the theme set around the call.
fn sample(top: bool, right: bool, spaces: SpacesAt) -> AnyElement {
    let line = theme::border();
    let views = ["files", "search", "git", "database", "api", "note"];
    let icon = |name: &str, on: bool| ui::small_icon(name, if on { theme::fg_bright() } else { theme::fg_muted() }).size(px(14.));
    let dot = |c: u32| div().size(px(9.)).rounded(px(5.)).bg(theme::c(c));
    let title = div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(30.))
        .px(px(10.))
        .bg(theme::bg_side())
        .border_b_1()
        .border_color(line)
        .children([0xff5f57, 0xfebc2e, 0x28c840].map(dot))
        .when(top, |d| d.child(div().flex().gap(px(4.)).ml(px(10.)).children(views.iter().enumerate().map(|(i, v)| div().flex().items_center().justify_center().size(px(20.)).rounded(px(4.)).when(i == 0, |d| d.bg(theme::ghost_fill())).child(icon(v, i == 0))))))
        .child(div().flex_1())
        .child(div().px(px(26.)).h(px(18.)).flex().items_center().rounded(px(5.)).border_1().border_color(line).bg(theme::bg_input()).text_size(px(10.)).text_color(theme::fg_dim()).child("bookshelf"))
        .child(div().flex_1());
    let bar = (!top).then(|| {
        div().flex().flex_col().flex_none().items_center().gap(px(13.)).w(px(34.)).py(px(11.)).bg(theme::bg_side()).border_color(line).map(|d| if right { d.border_l_1() } else { d.border_r_1() }).children(views.iter().enumerate().map(|(i, v)| icon(v, i == 0)))
    });
    let space = |i: usize| {
        let on = i == 0;
        div().flex().items_center().justify_center().size(px(18.)).rounded(px(5.)).text_size(px(10.)).when(on, |d| d.bg(theme::accent()).text_color(theme::on(theme::accent()))).when(!on, |d| d.bg(theme::ghost_fill()).text_color(theme::fg_dim())).child((i + 1).to_string())
    };
    let strip = |on_left: bool| div().flex().flex_col().flex_none().items_center().gap(px(5.)).w(px(28.)).py(px(8.)).bg(theme::bg_side()).border_color(line).map(|d| if on_left { d.border_r_1() } else { d.border_l_1() }).children((0..3).map(space));
    let row = |depth: f32, name: &'static str, folder: bool, on: bool| {
        div()
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(20.))
            .pl(px(8. + depth * 11.))
            .when(on, |d| d.bg(theme::selected_focused()))
            .child(if folder { ui::folder_icon(name, true).size(px(13.)) } else { ui::file_icon(name).size(px(13.)) })
            .child(div().text_size(px(11.)).text_color(if on { theme::fg_bright() } else { theme::fg() }).child(name))
    };
    let side = div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(142.))
        .bg(theme::bg_side())
        .child(div().px(px(10.)).pt(px(9.)).pb(px(5.)).text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_dim()).child("BOOKSHELF"))
        .child(row(0., "src", true, false))
        .child(row(1., "orders.ts", false, true))
        .child(row(1., "shelves.ts", false, false))
        .child(row(0., "styles.css", false, false))
        .child(row(0., "README.md", false, false))
        .child(div().flex_1())
        .when(spaces == SpacesAt::Bottom, |d| d.child(div().flex().justify_center().gap(px(5.)).py(px(7.)).border_t_1().border_color(line).children((0..3).map(space))));
    let code: &[&[(&str, Option<Syntax>)]] = &[
        &[("// What is still to be sent", Some(Syntax::Comment))],
        &[("import", Some(Syntax::Keyword)), (" { shelf } ", None), ("from", Some(Syntax::Keyword)), (" ", None), ("\"./shelves\"", Some(Syntax::String))],
        &[],
        &[("export function", Some(Syntax::Keyword)), (" ", None), ("waiting", Some(Syntax::Function)), ("(orders: ", None), ("Order", Some(Syntax::Type)), ("[]) {", None)],
        &[("  const", Some(Syntax::Keyword)), (" limit = ", None), ("30", Some(Syntax::Number))],
        &[("  return", Some(Syntax::Keyword)), (" orders", None)],
        &[("    .", None), ("filter", Some(Syntax::Function)), ("((o) => !o.sent)", None)],
        &[("    .", None), ("slice", Some(Syntax::Function)), ("(", None), ("0", Some(Syntax::Number)), (", limit)", None)],
        &[("}", None)],
    ];
    let editor = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .bg(theme::bg_editor())
        .child(
            div().flex().flex_none().h(px(26.)).bg(theme::bg_side()).border_b_1().border_color(line).child(
                div().flex().items_center().gap(px(5.)).px(px(10.)).h_full().bg(theme::bg_editor()).border_r_1().border_color(line).child(ui::file_icon("orders.ts").size(px(12.))).child(div().text_size(px(11.)).text_color(theme::fg_bright()).child("orders.ts")),
            ),
        )
        .child(div().flex().flex_col().pt(px(8.)).font_family(theme::mono_font()).text_size(px(11.5)).children(code.iter().enumerate().map(|(i, parts)| {
            div()
                .flex()
                .items_center()
                .h(px(19.))
                .when(i == 5, |d| d.bg(theme::hover()))
                .child(div().flex_none().w(px(30.)).pr(px(10.)).flex().justify_end().text_color(theme::fg_muted()).child((i + 1).to_string()))
                .children(parts.iter().map(|(t, s)| div().flex_none().whitespace_nowrap().text_color(s.map_or(theme::fg(), theme::syntax)).child(*t)))
        })));
    let outer = (spaces == SpacesAt::Outer).then(|| strip(!right));
    let inner = (spaces == SpacesAt::Inner).then(|| strip(!right));
    let side = side.border_color(line).when(!right, |d| d.border_r_1()).when(right, |d| d.border_l_1());
    let middle = div().flex().flex_1().min_h_0();
    let middle = if right { middle.child(editor).children(inner).child(side).children(outer).children(bar) } else { middle.children(bar).children(outer).child(side).children(inner).child(editor) };
    div()
        .debug_selector(|| "welcome-sample".into())
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .rounded(px(10.))
        .border_1()
        .border_color(line)
        .overflow_hidden()
        .shadow_lg()
        .bg(theme::bg_editor())
        .child(title)
        .child(middle)
        .child(div().flex().flex_none().items_center().gap(px(10.)).h(px(20.)).px(px(10.)).bg(theme::bg_side()).border_t_1().border_color(line).text_size(px(10.)).text_color(theme::fg_dim()).child("main").child(div().flex_1()).child("TypeScript"))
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
        click(cx, "welcome-nav-top");
        click(cx, "welcome-right");
        click(cx, "welcome-spaces-outer");
        let was = crate::theme::current();
        cx.simulate_keystrokes("down");
        assert_ne!(crate::theme::current(), was);
        ws.read_with(cx, |ws, _| {
            assert!(ws.settings.nav_top && ws.settings.sidebar_right);
            assert_eq!(ws.settings.spaces, crate::settings::SpacesAt::Outer);
        });
        cx.simulate_keystrokes("up");
        click(cx, "welcome-nav-side");
        click(cx, "welcome-left");
        click(cx, "welcome-spaces-inner");
        click(cx, "welcome-done");
        assert!(ws.read_with(cx, |ws, _| ws.welcome.is_none()));
        assert!(!super::first_launch(), "never again by itself");
    }
}
