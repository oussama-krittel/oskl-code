//! Small shared UI pieces.

use crate::assets::icon_path;
use crate::git::FileStatus;
use crate::theme;
use gpui::prelude::*;
use gpui::*;
use std::sync::atomic::{AtomicU32, Ordering};

/// Interface zoom (⌘⇧+ / ⌘⇧−), 1.0 = 100%: panels, tabs, bars and popups, not code text.
/// App-wide; in tests, per thread, so tests running side by side don't zoom each other.
#[cfg(not(test))]
static SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);
#[cfg(test)]
thread_local!(static SCALE: AtomicU32 = const { AtomicU32::new(0x3f80_0000) });

pub fn scale() -> f32 {
    #[cfg(not(test))]
    return f32::from_bits(SCALE.load(Ordering::Relaxed));
    #[cfg(test)]
    return SCALE.with(|s| f32::from_bits(s.load(Ordering::Relaxed)));
}

pub fn set_scale(s: f32) {
    #[cfg(not(test))]
    SCALE.store(s.to_bits(), Ordering::Relaxed);
    #[cfg(test)]
    SCALE.with(|x| x.store(s.to_bits(), Ordering::Relaxed));
}

/// Code text size (⌘+ / ⌘−), kept like `SCALE`.
#[cfg(not(test))]
static CODE: AtomicU32 = AtomicU32::new(0x4140_0000);
#[cfg(test)]
thread_local!(static CODE: AtomicU32 = const { AtomicU32::new(0x4140_0000) });

pub fn code_size() -> f32 {
    #[cfg(not(test))]
    return f32::from_bits(CODE.load(Ordering::Relaxed));
    #[cfg(test)]
    return CODE.with(|s| f32::from_bits(s.load(Ordering::Relaxed)));
}

pub fn set_code_size(s: f32) {
    #[cfg(not(test))]
    CODE.store(s.to_bits(), Ordering::Relaxed);
    #[cfg(test)]
    CODE.with(|x| x.store(s.to_bits(), Ordering::Relaxed));
}

/// `gpui::px` times the interface zoom. The interface's files use this one (it shadows gpui's);
/// editors, diffs and terminals keep gpui's, so code text follows only ⌘+ / ⌘−.
pub fn px(v: f32) -> Pixels {
    gpui::px(v * scale())
}

pub fn icon(name: &str, color: Hsla) -> Svg {
    svg().path(icon_path(name)).size(px(16.)).flex_none().text_color(color)
}

pub fn small_icon(name: &str, color: Hsla) -> Svg {
    svg().path(icon_path(name)).size(px(14.)).flex_none().text_color(color)
}

/// A square hover button with an icon: quiet until hovered.
pub fn icon_button(id: impl Into<ElementId>, name: &str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(theme::row_h())
        .rounded(theme::r_sm())
        .hover(|s| s.bg(theme::ghost_hover()))
        .child(small_icon(name, theme::fg_dim()))
}

/// An icon button that stays lit while what it switches is on.
pub fn icon_toggle(id: impl Into<ElementId>, name: &str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(theme::row_h())
        .rounded(theme::r_sm())
        .when(on, |d| d.bg(theme::accent_soft()))
        .when(!on, |d| d.hover(|s| s.bg(theme::ghost_hover())))
        .child(small_icon(name, if on { theme::accent_text() } else { theme::fg_dim() }))
}

/// How much a button asks for attention. One `Primary` per view at most.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    /// The one action the view is for: filled with the accent.
    Primary,
    /// Everything else: a faint fill, no border.
    Secondary,
    /// In a toolbar or beside text: no fill until hovered.
    Ghost,
    /// The confirming button of something that destroys work.
    Danger,
}

/// A push button. Chain `.on_click`, `.tooltip`, `.debug_selector`; for the compact size in a
/// row or header chain `.h(theme::row_h()).px(px(8.))`; while it can't act, `.opacity(0.5)`.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, icon_name: Option<&str>, kind: Btn) -> Stateful<Div> {
    let label: SharedString = label.into();
    let (bg, hover, text) = match kind {
        Btn::Primary => (theme::accent(), theme::accent_hover(), theme::on(theme::accent())),
        Btn::Secondary => (theme::ghost_fill(), theme::fg().opacity(0.16), theme::fg()),
        Btn::Ghost => (gpui::transparent_black(), theme::ghost_hover(), theme::fg_dim()),
        Btn::Danger => (theme::danger(), theme::danger().opacity(0.88), theme::on(theme::danger())),
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(theme::h_ctl())
        .px(px(12.))
        .rounded(theme::r_md())
        .whitespace_nowrap()
        .text_size(theme::text_md())
        .when(matches!(kind, Btn::Primary | Btn::Danger), |d| d.font_weight(FontWeight::MEDIUM))
        .bg(bg)
        .text_color(text)
        .hover(move |s| s.bg(hover))
        .when_some(icon_name, |d, i| d.child(small_icon(i, text)))
        .when(!label.is_empty(), |d| d.child(label))
}

/// The box around a one-line text field (an `Editor` in single-line mode, usually): pass
/// whether the field has the keyboard, for the focus ring.
pub fn field(input: impl IntoElement, focused: bool) -> Div {
    div()
        .flex()
        .items_center()
        .min_w_0()
        .h(theme::h_ctl())
        .px(px(8.))
        .rounded(theme::r_md())
        .bg(theme::bg_input())
        .border_1()
        .border_color(if focused { theme::focus_border() } else { theme::border_input() })
        .text_size(theme::text_md())
        .child(div().flex_1().min_w_0().child(input))
}

/// A form field's caption.
pub fn label(text: impl Into<SharedString>) -> Div {
    div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_dim()).child(text.into())
}

/// A tab of a view's own tab row (Conversation / Commits / Files changed): the open one is
/// brighter, with a line under it.
pub fn tab(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(theme::h_bar())
        .px(px(8.))
        .whitespace_nowrap()
        .text_size(theme::text_md())
        .border_b_2()
        .border_color(if active { theme::accent() } else { gpui::transparent_black() })
        .text_color(if active { theme::fg_bright() } else { theme::fg_dim() })
        .when(!active, |d| d.hover(|s| s.text_color(theme::fg())))
        .child(label.into())
}

/// A segmented control (Open / Merged / Closed): put `segment`s in it. No track: the chosen one's
/// fill is enough.
pub fn segmented() -> Div {
    div().flex().flex_none().items_center().gap(px(2.))
}

/// One choice of a segmented control.
pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .h(theme::row_h())
        .px(px(8.))
        .rounded(theme::r_sm())
        .whitespace_nowrap()
        .text_size(theme::text_md())
        .font_weight(FontWeight::MEDIUM)
        .when(active, |d| d.bg(theme::ghost_fill()).text_color(theme::fg_bright()))
        .when(!active, |d| d.text_color(theme::fg_dim()).hover(|s| s.text_color(theme::fg())))
        .child(label.into())
}

/// A row of a list or tree: one height, no outline; the selection is a fill, stronger while
/// its list has the keyboard.
pub fn row(id: impl Into<ElementId>, selected: bool, focused: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(theme::row_h())
        .px(px(8.))
        .rounded(theme::r_sm())
        .when(selected, |d| d.bg(if focused { theme::selected_focused() } else { theme::selected() }))
        .when(!selected, |d| d.hover(|s| s.bg(theme::ghost_hover())))
}

/// The title row of a side panel: the title, then (chained by the caller) its buttons.
pub fn panel_header(title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .h(theme::h_lg())
        .pl(px(12.))
        .pr(px(6.))
        .text_size(theme::text_md())
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::fg())
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(title.into()))
}

/// Which sidebar sections are folded, by key ("review.queue", "history.refs"…). App-wide and kept
/// for the session; a section's caption folds it (`fold_caption`).
fn folds() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static FOLDS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    FOLDS.get_or_init(Default::default)
}

pub fn is_folded(key: &str) -> bool {
    folds().lock().map(|f| f.contains(key)).unwrap_or(false)
}

pub fn toggle_fold(key: &str) {
    if let Ok(mut f) = folds().lock() {
        if !f.remove(key) {
            f.insert(key.to_string());
        }
    }
}

/// A foldable section's caption: a chevron, the title, then (chained by the caller) a count and
/// buttons. Clicking the chevron or title folds or opens the section `key` (the caller's
/// buttons don't: a click on them would bubble to a handler on the whole row); the caller only
/// needs to skip its content while `is_folded(key)` and redraw (`on_toggle` runs after the switch).
pub fn fold_caption(key: &'static str, title: impl Into<SharedString>, on_toggle: impl Fn(&mut Window, &mut App) + 'static) -> Stateful<Div> {
    let open = !is_folded(key);
    div()
        .id(SharedString::from(format!("fold-row-{key}")))
        .group(SharedString::from(format!("fold-{key}")))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(28.))
        .pt(px(6.))
        .pl(px(2.))
        .pr(px(4.))
        .text_size(theme::text_sm())
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::fg_muted())
        .child(
            div()
                .id(SharedString::from(format!("fold-{key}")))
                .debug_selector(move || format!("fold-{key}"))
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .gap(px(4.))
                .rounded(theme::r_sm())
                .hover(|s| s.text_color(theme::fg_dim()))
                .on_click(move |_, window, cx| {
                    toggle_fold(key);
                    on_toggle(window, cx);
                    window.refresh();
                })
                .child(small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(10.)))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(title.into())),
        )
}

/// A repository's mark: its initial on a small tile in a color of its own (from its name), so
/// repositories tell apart at a glance in lists of several.
pub fn repo_badge(name: &str) -> Div {
    repo_tile(name, 18.)
}

/// `repo_badge`, `size` points wide.
pub fn repo_tile(name: &str, size: f32) -> Div {
    // Dark enough for a white letter, whatever the theme.
    const HUES: [u32; 8] = [0x3f78e0, 0x2b8a70, 0xb06a1c, 0xd0457a, 0x8757d6, 0x2a83a3, 0x75801f, 0xcc4f3c];
    let h = name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    let color = theme::c(HUES[(h % HUES.len() as u32) as usize]);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(size * 0.28))
        .bg(color)
        .text_size(px(size * 0.56))
        .font_weight(FontWeight::BOLD)
        .text_color(gpui::white())
        .child(name.chars().find(|c| c.is_alphanumeric()).unwrap_or('•').to_uppercase().to_string())
}

/// A check box: reviewed, enabled, picked. Filled with the accent while on.
pub fn check(on: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded(px(3.5))
        .when(on, |d| d.bg(theme::accent()).child(small_icon("check", theme::on(theme::accent())).size(px(11.))))
        .when(!on, |d| d.border_1().border_color(theme::fg_muted()))
}

/// "Reviewed": the same mark in Review, a commit or comparison, and a pull request's files.
/// A green check when reviewed; a faint one to click when not.
pub fn reviewed_mark(on: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.))
        .rounded(theme::r_sm())
        .cursor_pointer()
        .hover(|s| s.bg(theme::ghost_hover()))
        .child(small_icon("check", if on { theme::success() } else { theme::fg_muted().opacity(0.45) }).size(px(12.)))
}

/// A toolbar or header strip inside a view: one height, a hairline under it.
pub fn bar() -> Div {
    div().flex().flex_none().items_center().gap(px(4.)).h(theme::h_bar()).px(px(8.)).border_b_1().border_color(theme::border()).text_size(theme::text_md())
}

/// A drag edge between two areas: a one-pixel line in a 5-point grab strip, lit while hovered
/// or dragged. `vertical`: the line runs top to bottom (the areas sit side by side). The caller
/// chains `on_mouse_down` to start its drag.
pub fn splitter(id: impl Into<ElementId>, vertical: bool, dragging: bool) -> Stateful<Div> {
    edge(id, vertical, dragging, 5., true)
}

/// A drag edge in a gap between cards (split panes, the sidebar's edge): `size` points to grab,
/// no line until hovered or dragged, then the same line as `splitter`.
pub fn gap_splitter(id: impl Into<ElementId>, vertical: bool, dragging: bool, size: f32) -> Stateful<Div> {
    edge(id, vertical, dragging, size, false)
}

fn edge(id: impl Into<ElementId>, vertical: bool, dragging: bool, size: f32, line: bool) -> Stateful<Div> {
    div()
        .id(id)
        .group("splitter")
        .flex()
        .flex_none()
        .justify_center()
        .items_center()
        .when(vertical, |d| d.w(px(size)).h_full().cursor(CursorStyle::ResizeLeftRight))
        .when(!vertical, |d| d.flex_col().h(px(size)).w_full().cursor(CursorStyle::ResizeUpDown))
        .child(
            div()
                .flex_none()
                .when(line, |d| d.bg(theme::border()))
                .when(vertical, |d| d.w(gpui::px(1.)).h_full())
                .when(!vertical, |d| d.h(gpui::px(1.)).w_full())
                .group_hover("splitter", |s| s.bg(theme::focus_border()))
                .when(dragging, |d| d.bg(theme::focus_border())),
        )
}

/// A one-pixel line between two regions.
pub fn hairline() -> Div {
    div().flex_none().h(gpui::px(1.)).bg(theme::border())
}

/// An on/off switch; the caller adds `on_click`.
pub fn switch(id: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let id: SharedString = id.into();
    let sel = id.to_string();
    div()
        .id(id)
        .debug_selector(move || sel.clone())
        .flex()
        .flex_none()
        .items_center()
        .w(px(30.))
        .h(theme::h_mini())
        .px(px(2.))
        .rounded(px(9.))
        .bg(if on { theme::accent() } else { theme::ghost_fill() })
        .when(on, |d| d.justify_end())
        .child(div().size(px(14.)).rounded(px(7.)).bg(if on { theme::on(theme::accent()) } else { theme::fg_dim() }))
}

/// A key or chord, as on the key cap.
pub fn kbd(text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(theme::h_mini())
        .min_w(theme::h_mini())
        .px(px(4.))
        .rounded(px(4.))
        .bg(theme::ghost_fill())
        .text_color(theme::fg_dim())
        .text_size(theme::text_sm())
        .child(text.into())
}

/// A hyperlink (a URL, a file and line, a commit): the only thing with the pointing-hand cursor.
pub fn link(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).flex_none().cursor_pointer().text_color(theme::accent_text()).hover(|s| s.underline()).child(text.into())
}

/// A state in words (Merged, Draft, editable): its color as text on a faint fill of the same.
pub fn pill(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(theme::h_mini())
        .px(px(7.))
        .rounded(px(9.))
        .bg(theme::soft(color))
        .text_color(color)
        .text_size(theme::text_sm())
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(text.into())
}

/// A count beside a title: a plain dim number, not a colored badge.
pub fn count(n: impl Into<SharedString>) -> Div {
    div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(n.into())
}

/// A popup menu's surface: put `menu_item`s and `menu_separator`s in it. The caller anchors
/// it and closes it on a click outside.
pub fn menu() -> Div {
    div().flex().flex_col().min_w(px(180.)).py(px(4.)).bg(theme::bg_popup()).border_1().border_color(theme::border()).rounded(theme::r_lg()).shadow_lg().text_size(theme::text_md()).text_color(theme::fg())
}

/// One command of a menu: chain its label, then (dim, at the right) its shortcut.
pub fn menu_item(id: impl Into<ElementId>, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(24.))
        .px(px(8.))
        .mx(px(4.))
        .rounded(theme::r_sm())
        .when(enabled, |d| d.hover(|s| s.bg(theme::selected_focused())))
        .when(!enabled, |d| d.text_color(theme::fg_muted()))
}

/// One command of a right-click menu; a separator is None.
pub struct PopItem<V> {
    label: SharedString,
    keys: SharedString,
    act: std::rc::Rc<dyn Fn(&mut V, &mut Window, &mut Context<V>)>,
    kind: PopKind,
    checked: bool,
    sel: Option<SharedString>,
}

impl<V> PopItem<V> {
    /// Shows a check before it (the picked one of a choice).
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }

    /// A test selector of its own, besides `menu-{label}` and `menu-item-{ix}`.
    pub fn sel(mut self, sel: impl Into<SharedString>) -> Self {
        self.sel = Some(sel.into());
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PopKind {
    Normal,
    /// Destroys something: in the danger colour.
    Danger,
    /// A caption over the items below it; not clickable.
    Title,
}

/// `keys`: its shortcut, or a dim detail, shown at the right.
pub fn pop_item<V>(label: impl Into<SharedString>, keys: impl Into<SharedString>, act: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static) -> Option<PopItem<V>> {
    Some(PopItem { label: label.into(), keys: keys.into(), act: std::rc::Rc::new(act), kind: PopKind::Normal, checked: false, sel: None })
}

pub fn pop_danger<V>(label: impl Into<SharedString>, act: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static) -> Option<PopItem<V>> {
    Some(PopItem { kind: PopKind::Danger, ..pop_item(label, "", act)? })
}

pub fn pop_title<V: 'static>(label: impl Into<SharedString>) -> Option<PopItem<V>> {
    Some(PopItem { kind: PopKind::Title, ..pop_item(label, "", |_: &mut V, _, _| {})? })
}

/// An open menu (right-click, or a button's dropdown): where, and its commands. Drawn by
/// gpui-kit's popup menu (↑↓, Enter and Esc work; the keyboard goes back where it was when it closes).
pub struct PopMenu<V> {
    pub at: Point<Pixels>,
    pub items: Vec<Option<PopItem<V>>>,
    /// Opens under the button it's drawn beside, by this corner, instead of at `at`.
    below: Option<Anchor>,
    kit: std::cell::RefCell<Option<(Entity<gpui_kit::component::menu::PopupMenu>, Subscription)>>,
}

impl<V> PopMenu<V> {
    /// At a point (where the right click was).
    pub fn new(at: Point<Pixels>, items: Vec<Option<PopItem<V>>>) -> Self {
        Self { at, items, below: None, kit: Default::default() }
    }

    /// Under a button: draw it as a child of the button's `relative()` box. `right`: its right
    /// edge lines up with the button's (for buttons at the right of a bar).
    pub fn below(items: Vec<Option<PopItem<V>>>, right: bool) -> Self {
        Self { at: Point::default(), items, below: Some(if right { Anchor::TopRight } else { Anchor::TopLeft }), kit: Default::default() }
    }

    /// Over a button at the foot of a panel; otherwise as `below`.
    pub fn above(items: Vec<Option<PopItem<V>>>, right: bool) -> Self {
        Self { at: Point::default(), items, below: Some(if right { Anchor::BottomRight } else { Anchor::BottomLeft }), kit: Default::default() }
    }
}

/// Draws a view's open menu; `slot` is where the view keeps it (cleared by a pick, Esc or a click outside).
pub fn pop_menu<V: Render>(open: &PopMenu<V>, slot: fn(&mut V) -> &mut Option<PopMenu<V>>, window: &mut Window, cx: &mut Context<V>) -> AnyElement {
    use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
    let mut kit = open.kit.borrow_mut();
    let (menu, _) = kit.get_or_insert_with(|| {
        let view = cx.entity().downgrade();
        type Act<V> = std::rc::Rc<dyn Fn(&mut V, &mut Window, &mut Context<V>)>;
        type Row<V> = (SharedString, SharedString, Act<V>, PopKind, bool, Option<SharedString>);
        let items: Vec<Option<Row<V>>> =
            open.items.iter().map(|i| i.as_ref().map(|it| (it.label.clone(), it.keys.clone(), it.act.clone(), it.kind, it.checked, it.sel.clone()))).collect();
        // Long lists (branches, columns) scroll inside the window.
        let max_h = window.viewport_size().height * 0.85;
        let menu = PopupMenu::build(window, cx, move |mut m, _, _| {
            m = m.max_h(max_h).scrollable(true);
            for (ix, item) in items.into_iter().enumerate() {
                let Some((label, keys, act, kind, checked, own)) = item else {
                    m = m.separator();
                    continue;
                };
                if kind == PopKind::Title {
                    m = m.label(label);
                    continue;
                }
                let view = view.clone();
                let sel = format!("menu-{label}");
                let row = move |_: &mut Window, _: &mut App| {
                    let (sel, own) = (sel.clone(), own.clone());
                    // Found by label (`menu-Copy Path`), by place (`menu-item-0`) or by its own selector.
                    div().w_full().debug_selector(move || format!("menu-item-{ix}")).child(div().w_full().when_some(own, |d, own| d.debug_selector(move || own.to_string())).child(div()
                        .flex()
                        .w_full()
                        .items_center()
                        .gap(px(16.))
                        .debug_selector(move || sel)
                        .when(kind == PopKind::Danger, |d| d.text_color(theme::danger()))
                        .child(div().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label.clone()))
                        .child(div().flex_none().text_color(theme::fg_muted()).child(keys.clone()))))
                };
                m = m.item(PopupMenuItem::element(row).checked(checked).on_click(move |_, w, cx| {
                    view.update(cx, |v, cx| {
                        *slot(v) = None;
                        act(v, w, cx);
                        cx.notify();
                    })
                    .ok();
                }));
            }
            m
        });
        let sub = cx.subscribe(&menu, move |v, _, _: &DismissEvent, cx| {
            *slot(v) = None;
            cx.notify();
        });
        window.focus(&menu.focus_handle(cx), cx);
        (menu, sub)
    });
    match open.below {
        None => deferred(anchored().position(open.at).snap_to_window().child(menu.clone())).with_priority(3).into_any_element(),
        Some(corner) => div()
            .absolute()
            .map(|d| if matches!(corner, Anchor::TopLeft | Anchor::TopRight) { d.top_full() } else { d.bottom_full() })
            .map(|d| if matches!(corner, Anchor::TopRight | Anchor::BottomRight) { d.right_0() } else { d.left_0() })
            .child(deferred(anchored().anchor(corner).snap_to_window().child(menu.clone())).with_priority(3))
            .into_any_element(),
    }
}

pub fn menu_separator() -> Div {
    div().flex_none().my(px(4.)).h(gpui::px(1.)).bg(theme::border())
}

/// A card on the editor's background (a comment, a tool call, a form group).
pub fn card() -> Div {
    div().flex().flex_col().rounded(theme::r_lg()).border_1().border_color(theme::border()).bg(theme::bg_card()).overflow_hidden()
}

/// A dialog's surface, `w` wide: the caller puts it in `dialog_scrim` (or its own centered layer).
pub fn dialog(w: f32) -> Div {
    div().w(px(w)).max_w(relative(0.9)).flex().flex_col().gap(px(12.)).p(px(16.)).bg(theme::bg_popup()).border_1().border_color(theme::border()).rounded(theme::r_xl()).shadow_lg().text_size(theme::text_lg()).text_color(theme::fg())
}

/// A changed file in the flat list, in Source Control and the Git tab: the status letter (in
/// the status color) in a fixed column, then the name, in that color too, with its folder dimmed
/// beside it. `name_sel` is the name's test selector.
pub fn change_cells(status: FileStatus, path: &str, name_sel: Option<String>) -> Div {
    let color = status_color(status);
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(6.))
        .overflow_hidden()
        .whitespace_nowrap()
        .child(div().flex_none().w(px(14.)).text_center().text_size(theme::text_sm()).font_family(theme::mono_font()).font_weight(FontWeight::SEMIBOLD).text_color(color).child(status.letter()))
        .child(
            div()
                .when_some(name_sel, |d, s| d.debug_selector(move || s))
                .flex_none()
                .max_w(relative(0.7))
                .overflow_hidden()
                .text_ellipsis()
                .text_color(if status == FileStatus::Deleted { theme::fg_muted() } else { color })
                .when(status == FileStatus::Deleted, |d| d.line_through())
                .child(file_name(path).to_string()),
        )
        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(file_dir(path).to_string()))
}

/// Buttons over the right end of a row: they show with the row's hover (or `show`) and sit on
/// top of the folder text, so nothing in the row moves when they appear. `group` is the row's
/// group name and `bg` the color under them.
pub fn hover_actions(group: &'static str, show: bool, bg: Hsla) -> Div {
    div()
        .absolute()
        .right(px(4.))
        .top(px(1.))
        .bottom(px(1.))
        .flex()
        .items_center()
        .gap(px(1.))
        .pl(px(6.))
        .rounded(theme::r_sm())
        .bg(bg)
        // Hidden (not just faded) at rest: they sit over the row's right end, and must not
        // take a click meant for the row or for what is under them.
        .when(!show, |d| d.invisible().group_hover(group, |s| s.visible()))
}

/// What a pane shows when it has nothing to list: an icon, a title and a line of help.
pub fn empty_state(name: &str, title: impl Into<SharedString>, hint: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .p(px(24.))
        .text_center()
        .text_size(theme::text_md())
        .text_color(theme::fg_muted())
        .child(icon(name, theme::fg_muted()).size(px(20.)))
        .child(div().text_size(theme::text_lg()).font_weight(FontWeight::MEDIUM).text_color(theme::fg()).child(title.into()))
        .child(div().max_w(px(380.)).min_w_0().w_full().child(hint.into()))
}

/// A dialog centered near the top of the window, over a dimmed backdrop as big as the window.
pub fn dialog_scrim(vp: Size<Pixels>, dialog: impl IntoElement) -> Stateful<Div> {
    div().id("dialog-scrim").occlude().w(vp.width).h(vp.height).flex().items_start().justify_center().pt(vp.height * 0.1).bg(theme::scrim()).child(dialog)
}

pub fn status_color(s: FileStatus) -> Hsla {
    match s {
        FileStatus::Modified | FileStatus::TypeChanged => theme::git_modified(),
        FileStatus::Added | FileStatus::Untracked | FileStatus::Renamed | FileStatus::Copied => theme::git_added(),
        FileStatus::Deleted => theme::git_deleted(),
        FileStatus::Conflicted => theme::git_conflict(),
    }
}

/// Material-style icon for a file name.
pub fn file_icon(name: &str) -> Svg {
    let (key, color) = crate::icons::file_icon(name);
    icon(&key, theme::c(color))
}

/// Material-style folder icon, colored by folder name.
pub fn folder_icon(name: &str, open: bool) -> Svg {
    icon(if open { "fd-open" } else { "fd-closed" }, theme::c(crate::icons::folder_color(name)))
}

pub fn badge(text: impl Into<SharedString>, bg: Hsla) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .h(px(16.))
        .min_w(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(bg)
        .text_color(theme::on(bg))
        .text_size(theme::text_xs())
        .child(text.into())
}


pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn file_dir(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

/// A hover tip: gpui-kit's tooltip, in the OSKL colours (`theme::sync_kit`).
/// The kit's scrollbar for a scroll area that keeps its own handle (a list, a page that scrolls to a
/// place). It draws over the area wherever it sits, so it goes in the area or beside it.
pub fn scrollbar(handle: &(impl gpui_kit::component::scroll::ScrollbarHandle + Clone)) -> gpui_kit::component::scroll::Scrollbar {
    gpui_kit::component::scroll::Scrollbar::new(handle)
}

/// A list (or another area that scrolls by a handle) with the kit's scrollbar over it. The box
/// takes the list's place: it fills a flex parent along its axis, or the whole of any other.
pub fn scrolled(list: impl IntoElement, handle: &(impl gpui_kit::component::scroll::ScrollbarHandle + Clone)) -> Div {
    div().relative().flex().flex_col().flex_1().min_w_0().min_h_0().size_full().child(list).child(scrollbar(handle))
}

/// A scroll handle kept by name, for a list whose view keeps none.
/// shortcut: two views showing the same list at once share its handle; give the view a field if that matters.
pub fn list_handle(name: &'static str) -> UniformListScrollHandle {
    thread_local! {
        static KEPT: std::cell::RefCell<std::collections::HashMap<&'static str, UniformListScrollHandle>> = Default::default();
    }
    KEPT.with(|k| k.borrow_mut().entry(name).or_default().clone())
}

pub fn tooltip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |w, cx| gpui_kit::component::tooltip::Tooltip::new(text).build(w, cx)
}

pub fn tooltip_text(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |w, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(w, cx)
}

/// A pane item (file, diff, terminal…) being dragged by its title-bar chip.
#[derive(Clone)]
pub struct DraggedItem {
    pub tab_id: usize,
    pub label: String,
}

/// A file being dragged from the explorer.
#[derive(Clone)]
pub struct DraggedFile {
    pub path: std::path::PathBuf,
    pub label: String,
}

/// What follows the cursor while dragging.
pub struct DragChip(pub String);

impl Render for DragChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(theme::r_md())
            .bg(theme::bg_popup())
            .border_1()
            .border_color(theme::border())
            .shadow_md()
            .text_size(theme::text_sm())
            .font_family(theme::mono_font())
            .text_color(theme::fg_bright())
            .child(self.0.clone())
    }
}

/// Branch and tag labels for one commit: a local branch whose remote twin (`origin/main`)
/// points at the same commit shows once, with a cloud mark. Each item is the ref to act on,
/// whether it carries the mark, and its place in `refs` (for element ids).
pub fn ref_labels(refs: &[crate::git::Ref]) -> Vec<(&crate::git::Ref, bool, usize)> {
    use crate::git::RefKind;
    let twin = |r: &crate::git::Ref| refs.iter().position(|l| l.kind == RefKind::Local && r.name.split_once('/').is_some_and(|(_, n)| n == l.name));
    // shortcut: the twin is found by name (origin/<branch>), not by the branch's configured upstream.
    refs.iter()
        .enumerate()
        .filter(|(_, r)| r.kind != RefKind::Remote || twin(r).is_none())
        .map(|(i, r)| {
            let cloud = r.kind == RefKind::Local && refs.iter().any(|o| o.kind == RefKind::Remote && twin(o) == Some(i));
            (r, cloud, i)
        })
        .collect()
}

/// A branch or tag chip: its color as text on a faint fill of the same; the checked-out branch
/// is the one in the accent, a step heavier.
pub fn ref_chip(r: &crate::git::Ref, cloud: bool, h: f32) -> Div {
    use crate::git::RefKind;
    let (color, icon) = match r.kind {
        RefKind::Local => (theme::ref_local(), if r.is_head { "target" } else { "git" }),
        RefKind::Remote => (theme::ref_remote(), "cloud"),
        RefKind::Tag => (theme::ref_tag(), "tag"),
    };
    let color = if r.is_head { theme::accent_text() } else { color };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .pl(px(5.))
        .pr(px(7.))
        .h(px(h))
        .rounded(px(h / 2.))
        .bg(color.opacity(if r.is_head { 0.2 } else { 0.12 }))
        .font_family(theme::mono_font())
        .text_size(theme::text_xs())
        .text_color(color)
        .when(r.is_head, |d| d.font_weight(FontWeight::SEMIBOLD))
        .child(small_icon(icon, color).size(px(h - 7.)))
        .child(r.name.clone())
        .when(cloud, |d| d.child(small_icon("cloud", color).size(px(10.))))
}

#[cfg(test)]
mod ref_label_tests {
    use super::ref_labels;
    use crate::git::{Ref, RefKind};

    #[test]
    fn a_branch_and_its_remote_twin_show_once_with_a_cloud() {
        let r = |name: &str, kind| Ref { name: name.into(), kind, is_head: false };
        let refs = [r("main", RefKind::Local), r("origin/main", RefKind::Remote), r("origin/dev", RefKind::Remote), r("v1", RefKind::Tag)];
        let shown: Vec<_> = ref_labels(&refs).into_iter().map(|(r, cloud, _)| (r.name.as_str(), cloud)).collect();
        assert_eq!(shown, [("main", true), ("origin/dev", false), ("v1", false)]);
    }
}

/// A line of help or detail: small, dim; it wraps.
pub fn hint(text: impl Into<SharedString>) -> Div {
    div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(text.into())
}

/// A single line that takes the room left in its row and ends in "…" instead of wrapping.
pub fn ellipsis() -> Div {
    div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap()
}
