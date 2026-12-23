//! The window's edges and its close, minimize and maximize buttons, outside macOS (which draws
//! its own). The buttons sit where a Mac's do: every layout keeps that place free.

use crate::theme;
use crate::ui;
use gpui::prelude::*;
use gpui::{AnyElement, App, MouseButton, Window, div, px};

/// Where the buttons start, as `traffic_light_position` puts a Mac's.
const LEFT: f32 = 8.;
const TOP: f32 = 5.;

/// The page in its frame: dragged at the edges, the window grows or shrinks.
pub fn around(page: AnyElement, window: &mut Window) -> AnyElement {
    // (No shadow around it: the page would start further in, and places on it are the window's.)
    gpui_kit::component::window_border()
        .shadow_size(px(0.))
        .child(div().relative().size_full().child(page).when(crate::workspace::shell::lights(window), |d| d.child(buttons(window))))
        .into_any_element()
}

fn buttons(window: &Window) -> impl IntoElement {
    // Not every desktop can do both (a tiling one does neither).
    let can = window.window_controls();
    let button = |id: &'static str, icon: &'static str, act: fn(&mut Window, &mut App)| {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded_full()
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()))
            // Not a press on the bar under it, which would move the window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| act(window, cx))
            .child(ui::small_icon(icon, theme::fg_dim()))
    };
    div()
        .absolute()
        .left(px(LEFT))
        .top(px(TOP))
        .flex()
        .gap(px(2.))
        .child(button("window-close", "close", |window, cx| close(window, cx)))
        .when(can.minimize, |d| d.child(button("window-minimize", "minus", |window, _| window.minimize_window())))
        .when(can.maximize, |d| d.child(button("window-maximize", "maximize", |window, _| zoom(window))))
}

/// Fills the screen, or goes back to the size before (GPUI's own only fills it, on Windows).
pub fn zoom(window: &mut Window) {
    #[cfg(windows)]
    crate::system::windows::maximize_or_restore(window);
    #[cfg(not(windows))]
    window.zoom_window();
}

/// Closing the last window quits, as is usual outside macOS: the open projects are noted first,
/// to come back at the next start.
fn close(window: &mut Window, cx: &mut App) {
    if cx.windows().len() <= 1 { cx.quit() } else { window.remove_window() }
}

/// The same when the desktop closes it (Alt+F4, its overview).
pub fn when_closed(window: &mut Window, cx: &mut App) {
    window.on_window_should_close(cx, |window, cx| {
        close(window, cx);
        false
    });
}
