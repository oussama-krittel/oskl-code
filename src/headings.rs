//! A page's headings at its side, for a Markdown page and a Word document alike: in the empty space
//! beside the page when there's room, else over it, from a small button that floats there.

use crate::theme;
use crate::ui::{self, px};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Hsla, Pixels, ScrollStrategy, SharedString, UniformListScrollHandle, div, relative, uniform_list};
use std::cell::Cell;
use std::rc::Rc;

/// How wide the list is, before the app's zoom.
const W: f32 = 232.;
/// One heading's height.
const ROW: f32 = 23.;
/// With fewer headings than this there's nothing to find.
const FEW: usize = 3;

/// The width the list takes beside a page.
pub fn width() -> Pixels {
    px(W)
}

/// Which page it is: the name of what's in it (and of its closed state, which is remembered), what
/// it's called, and its colors.
pub struct Kind {
    pub name: &'static str,
    pub title: &'static str,
    pub ink: Ink,
}

/// Colors that are read on what's behind the page.
#[derive(Clone, Copy)]
pub struct Ink {
    here: Hsla,
    text: Hsla,
    title: Hsla,
    line: Hsla,
    mark: Hsla,
    back: Hsla,
}

impl Ink {
    /// On the app's own background.
    pub fn theme() -> Ink {
        Ink { here: theme::fg_bright(), text: theme::fg_muted(), title: theme::fg_dim(), line: theme::border().opacity(0.6), mark: theme::accent(), back: theme::bg_popup() }
    }

    /// On the light gray around paper, whatever the theme.
    pub fn paper() -> Ink {
        let mut mark = theme::accent();
        mark.l = mark.l.min(0.4);
        Ink { here: theme::c(0x202124), text: theme::c(0x5F6368), title: theme::c(0x70757A), line: theme::c(0xC6C9CE), mark, back: theme::c(0xFFFFFF) }
    }
}

/// What a page keeps about its list.
#[derive(Default)]
pub struct Headings {
    /// Opened over the page, where there's no room beside it.
    over: bool,
    /// The heading marked last: the list scrolls along when another one is.
    at: Cell<usize>,
    scroll: UniformListScrollHandle,
}

impl Headings {
    /// Whether the list takes its room beside the page.
    pub fn beside(kind: &Kind, count: usize, room: bool) -> bool {
        count >= FEW && room && !ui::is_folded(kind.name)
    }

    /// Closes the list that's over the page. True when it was open.
    pub fn close(&mut self) -> bool {
        std::mem::take(&mut self.over)
    }

    /// The list, or its button. `mine` finds this in the view, `go` goes to a heading.
    pub fn render<V: Render>(
        &mut self,
        kind: Kind,
        heads: Vec<(u8, SharedString)>,
        here: usize,
        room: bool,
        mine: fn(&mut V) -> &mut Headings,
        go: impl Fn(&mut V, usize, &mut Context<V>) + 'static,
        cx: &mut Context<V>,
    ) -> Option<AnyElement> {
        self.over &= !room;
        if heads.len() < FEW {
            return None;
        }
        let Kind { name, title, ink } = kind;
        let beside = Self::beside(&kind, heads.len(), room);
        let id = |what: &str| SharedString::from(format!("{name}-{what}"));
        let named = |what: &'static str| move || format!("{name}-{what}");
        let button = |what: &'static str, icon: &str, tip: &'static str| {
            div()
                .id(id(what))
                .debug_selector(named(what))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(ink.text.opacity(0.18)))
                .tooltip(ui::tooltip(tip))
                .child(ui::icon(icon, ink.here))
        };
        if !beside && !self.over {
            // Over the page's corner: with a background of its own, since text may be under it.
            return Some(
                gpui::deferred(
                    div().absolute().top(px(8.)).right(px(14.)).occlude().rounded(theme::r_sm()).bg(ink.back).border_1().border_color(ink.line).shadow_md().child(
                        button("show", "outline", "Show the headings").on_click(cx.listener(move |v, _, _, cx| {
                            match room {
                                true => ui::toggle_fold(name),
                                false => mine(v).over = true,
                            }
                            cx.notify();
                        })),
                    ),
                )
                .into_any_element(),
            );
        }
        if self.at.replace(here) != here {
            self.scroll.scroll_to_item(here, ScrollStrategy::Center);
        }
        let count = heads.len();
        let least = heads.iter().map(|h| h.0).min().unwrap_or(1);
        let (view, go) = (cx.entity().downgrade(), Rc::new(go));
        let row = move |i: usize| {
            let (level, text) = heads[i].clone();
            let (on, view, go) = (i == here, view.clone(), go.clone());
            div()
                .id((name, i))
                .debug_selector(move || format!("{name}-{i}"))
                .w_full()
                .h(px(ROW))
                .flex()
                .items_center()
                .pl(px(12. + 12. * (level - least).min(4) as f32))
                .pr(px(8.))
                .border_l(gpui::px(2.))
                .border_color(if on { ink.mark } else { ink.line })
                .text_color(if on { ink.here } else { ink.text })
                .hover(|s| s.text_color(ink.here))
                .cursor_pointer()
                .child(div().min_w_0().truncate().child(text))
                .on_click(move |_, _, cx| {
                    view.update(cx, |v, cx| {
                        mine(v).close();
                        go(v, i, cx);
                        cx.notify();
                    })
                    .ok();
                })
        };
        let list = uniform_list(id("list"), count, move |range, _, _| range.map(&row).collect::<Vec<_>>()).track_scroll(&self.scroll).min_h_0();
        let head = div().flex().flex_none().items_center().justify_between().text_color(ink.title).child(title).child(button("hide", "close", "Hide the headings").on_click(cx.listener(move |v, _, _, cx| {
            if !mine(v).close() {
                ui::toggle_fold(name);
            }
            cx.notify();
        })));
        let inside = div().debug_selector(move || name.into()).flex().flex_col().gap(px(8.)).font_family(theme::UI_FONT).text_size(theme::text_sm()).line_height(relative(1.4));
        Some(if beside {
            inside.relative().flex_none().w(width()).h_full().pt(px(28.)).pr(px(16.)).child(head).child(list.flex_1().mb(px(16.))).child(ui::scrollbar(&self.scroll)).into_any_element()
        } else {
            // As high as its headings, or as the page; a click anywhere else closes it.
            let card = inside
                .relative()
                .w_full()
                .max_h_full()
                .occlude()
                .pl(px(12.))
                .pr(px(8.))
                .py(px(8.))
                .rounded(theme::r_lg())
                .bg(ink.back)
                .border_1()
                .border_color(ink.line)
                .shadow_lg()
                .on_mouse_down_out(cx.listener(move |v, _, _, cx| {
                    mine(v).close();
                    cx.notify();
                }))
                .child(head)
                .child(list.h(px(ROW * count as f32)).flex_shrink(1.))
                .child(ui::scrollbar(&self.scroll));
            gpui::deferred(div().absolute().top(px(8.)).bottom(px(12.)).right(px(14.)).w(px(W + 28.)).max_w(relative(0.9)).child(card)).with_priority(1).into_any_element()
        })
    }
}
