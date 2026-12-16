use super::*;

// ---------------------------------------------------------------- drawing

pub(super) fn button(id: impl Into<SharedString>, label: &str, icon: Option<&str>, primary: bool) -> gpui::Stateful<gpui::Div> {
    let id: SharedString = id.into();
    let sel = id.to_string();
    ui::button(id, label.to_string(), icon, if primary { Btn::Primary } else { Btn::Secondary }).debug_selector(move || sel.clone())
}

pub(super) fn field(e: &Entity<Editor>) -> gpui::Div {
    ui::field(e.clone(), false)
}

pub(super) fn code_box(e: &Entity<Editor>) -> gpui::Div {
    div().flex_1().min_h(px(120.)).rounded(theme::r_md()).border_1().border_color(theme::border_input()).overflow_hidden().child(e.clone())
}


pub(super) fn check(id: impl Into<SharedString>, on: bool) -> gpui::Stateful<gpui::Div> {
    let id: SharedString = id.into();
    let sel = id.to_string();
    div().id(id).debug_selector(move || sel.clone()).flex_none().child(ui::check(on))
}

/// One of the two halves of a request tab (request, response). The tab is one card in the
/// stage; a hairline (the divider) separates the halves.
pub(super) fn pane_card() -> gpui::Div {
    div().flex().flex_col().min_w_0().min_h_0().overflow_hidden()
}

pub(super) fn icon_btn(id: impl Into<SharedString>, icon: &str, tip: &'static str) -> gpui::Stateful<gpui::Div> {
    let id: SharedString = id.into();
    let sel = id.to_string();
    ui::icon_button(id, icon).debug_selector(move || sel.clone()).when(!tip.is_empty(), |d| d.tooltip(ui::tooltip(tip)))
}

/// A picker: its label (in `color` and the code font for a method) and a 12-point chevron.
pub(super) fn dropdown(id: impl Into<SharedString>, label: impl Into<SharedString>, color: Option<gpui::Hsla>) -> gpui::Stateful<gpui::Div> {
    let id: SharedString = id.into();
    let sel = id.to_string();
    ui::button(id, "", None, Btn::Secondary)
        .debug_selector(move || sel.clone())
        .child(
            div()
                .max_w(px(200.))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(color.unwrap_or(theme::fg()))
                .when(color.is_some(), |d| d.font_family(theme::mono_font()).font_weight(FontWeight::SEMIBOLD))
                .child(label.into()),
        )
        .child(ui::small_icon("chevron-down", theme::fg_dim()).size(px(12.)))
}

/// A section of a card as a quiet button (the open one on a fill), with its count.
pub(super) fn sub_tab(id: impl Into<SharedString>, label: &str, count: Option<String>, active: bool) -> gpui::Stateful<gpui::Div> {
    let id: SharedString = id.into();
    let sel = id.to_string();
    div()
        .id(id)
        .debug_selector(move || sel.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(24.))
        .px(px(8.))
        .rounded(theme::r_md())
        .whitespace_nowrap()
        .text_size(theme::text_md())
        .when(active, |d| d.bg(theme::ghost_fill()).text_color(theme::fg()))
        .when(!active, |d| d.text_color(theme::fg_dim()).hover(|s| s.text_color(theme::fg())))
        .child(label.to_string())
        .when_some(count, |d, c| d.child(ui::count(c)))
}

pub(super) fn method_color(m: &str) -> gpui::Hsla {
    theme::c(api::method_color(m))
}

/// A request's method in a fixed 34-point column: code font, small, in its method color.
pub fn method_tag(m: &str) -> gpui::Div {
    let short = match m {
        "DELETE" => "DEL",
        "OPTIONS" => "OPT",
        m => m,
    };
    div().flex_none().w(px(34.)).font_family(theme::mono_font()).text_size(theme::text_xs()).font_weight(FontWeight::SEMIBOLD).text_color(method_color(m)).child(short.to_string())
}

pub fn status_color(s: u16) -> gpui::Hsla {
    match s {
        200..=299 => theme::success(),
        300..=399 => theme::fg_dim(),
        400..=499 => theme::warning(),
        _ => theme::danger(),
    }
}

pub fn human_size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.),
    }
}

pub(super) fn label(text: &str) -> gpui::Div {
    ui::label(text.to_string()).w(px(152.))
}

/// Menu items from labels; picking one calls `set` with it.
pub(super) fn pick(labels: &[&str], set: impl Fn(&mut ApiView, &str, &mut Context<ApiView>) + 'static) -> Vec<(String, Act)> {
    let set = Rc::new(set);
    labels
        .iter()
        .map(|l| {
            let (set, l2) = (set.clone(), l.to_string());
            (l.to_string(), Rc::new(move |v: &mut ApiView, _: &mut Window, cx: &mut Context<ApiView>| set(v, &l2, cx)) as Act)
        })
        .collect()
}

/// Opens `items` at the pointer when pressed.
pub(super) fn opens(el: gpui::Stateful<gpui::Div>, items: Vec<(String, Act)>, cx: &mut Context<ApiView>) -> gpui::Stateful<gpui::Div> {
    el.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            v.open_menu(ev.position, items.clone(), cx);
        }),
    )
}

/// Where a variable comes from, as a phrase ("the Dev environment").
pub(super) fn scope_text(scope: &str) -> String {
    match scope {
        "request" => "this request's scripts".into(),
        api::vars::REQUEST_VARS => "this request's variables".into(),
        "folder" => "a folder's variables".into(),
        "collection" => "the collection's variables".into(),
        "global" => "the Global environment".into(),
        ".env" => "the linked .env file".into(),
        "system" => "the system's environment".into(),
        "dynamic" => "a dynamic value".into(),
        env => format!("the {env} environment"),
    }
}

pub(super) fn format_ms(ms: u64) -> String {
    if ms < 1000 { format!("{ms} ms") } else if ms < 60_000 { format!("{:.1} s", ms as f64 / 1000.) } else { format!("{}m {}s", ms / 60_000, ms / 1000 % 60) }
}

/// A group's name inside a tab, with a short muted line on what it is for.
pub(super) fn section_title(name: &str, what: &str) -> gpui::Div {
    div()
        .flex()
        .items_baseline()
        .gap(px(8.))
        .pb(px(2.))
        .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme::fg()).child(name.to_string()))
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(what.to_string()))
}
