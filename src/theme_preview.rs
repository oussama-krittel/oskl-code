//! A theme's chip: its background with its keyword, string and function colors and its accent,
//! beside its name in the theme picker and in Settings.

use crate::theme::{self, Syntax, Theme};
use gpui::prelude::*;
use gpui::*;
use crate::ui::px;
use Syntax::*;

/// A theme's chip in the list: its background with its keyword, string and function colors
/// and its accent.
pub fn chip(t: Theme) -> Div {
    theme::with(t, || {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(3.))
            .px(px(5.))
            .h(px(16.))
            .rounded(theme::r_sm())
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg_editor())
            .children([theme::syntax(Keyword), theme::syntax(String), theme::syntax(Function), theme::accent()].map(|c| div().size(px(6.)).rounded(px(3.)).bg(c)))
    })
}
