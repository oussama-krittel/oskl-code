//! A theme drawn without switching to it: code, a diff, a terminal and a file list in its
//! colors, for picking one in Settings.

use crate::theme::{self, Syntax, Theme};
use gpui::prelude::*;
use gpui::*;
use Syntax::*;

type Line = &'static [(&'static str, Syntax)];

const CODE: &[Line] = &[
    &[("// Adds up the open files.", Comment)],
    &[("fn ", Keyword), ("total", Function), ("(", Punct), ("files", Param), (": &[", Punct), ("File", Type), ("]) -> ", Punct), ("u64", Builtin), (" {", Punct)],
    &[("    let mut ", Keyword), ("sum", Plain), (" = ", Operator), ("0", Number), (";", Punct)],
    &[("    for ", Keyword), ("f", Plain), (" in ", Keyword), ("files", Param), (" {", Punct)],
    &[("        sum", Plain), (" += ", Operator), ("f", Plain), (".", Punct), ("size", Function), ("();", Punct)],
    &[("    }", Punct)],
    &[("    println!", FnBuiltin), ("(", Punct), ("\"{sum} bytes\"", String), (");", Punct)],
    &[("    sum", Plain)],
    &[("}", Punct)],
];

/// The line with the cursor, and the word selected (line, span).
const ACTIVE: usize = 2;
const SELECTED: (usize, usize) = (3, 3);

/// A diff's lines: the sign, then spans (the changed words flagged).
type DiffLine = (char, &'static [(&'static str, Syntax, bool)]);

const DIFF: &[DiffLine] = &[
    (' ', &[("fn ", Keyword, false), ("greet", Function, false), ("(", Punct, false), ("name", Param, false), (": &", Punct, false), ("str", Builtin, false), (") {", Punct, false)]),
    ('-', &[("    println!", FnBuiltin, false), ("(", Punct, false), ("\"Hello {}\", name", String, true), (");", Punct, false)]),
    ('+', &[("    println!", FnBuiltin, false), ("(", Punct, false), ("\"Hello, {name}!\"", String, true), (");", Punct, false)]),
    (' ', &[("}", Punct, false)]),
];

fn hl(color: Hsla, bg: Option<Hsla>) -> HighlightStyle {
    HighlightStyle { color: Some(color), background_color: bg, ..Default::default() }
}

fn code_text(spans: Line, select: Option<usize>) -> StyledText {
    let mut text = std::string::String::new();
    let mut marks = Vec::new();
    for (i, (s, k)) in spans.iter().enumerate() {
        let start = text.len();
        text.push_str(s);
        marks.push((start..text.len(), hl(theme::syntax(*k), (select == Some(i)).then(theme::selection))));
    }
    StyledText::new(text).with_highlights(marks)
}

fn diff_text(spans: &[(&str, Syntax, bool)], word_bg: Option<Hsla>) -> StyledText {
    let mut text = std::string::String::new();
    let mut marks = Vec::new();
    for (s, k, changed) in spans {
        let start = text.len();
        text.push_str(s);
        marks.push((start..text.len(), hl(theme::syntax(*k), word_bg.filter(|_| *changed))));
    }
    StyledText::new(text).with_highlights(marks)
}

/// A diff line's background, and its changed words' (none for context).
fn diff_bgs(sign: char) -> (Option<Hsla>, Option<Hsla>) {
    match sign {
        '-' => (Some(theme::diff_del_line()), Some(theme::diff_del_char())),
        '+' => (Some(theme::diff_ins_line()), Some(theme::diff_ins_char())),
        _ => (None, None),
    }
}

fn mono(size: f32, line: f32) -> Div {
    div().font_family(theme::mono_font()).text_size(px(size)).line_height(px(line)).text_color(theme::fg())
}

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

/// The big picture of a theme: a file list, an editor, a diff and a terminal.
pub fn big(t: Theme) -> AnyElement {
    theme::with(t, || {
        let files: [(&str, Hsla, bool); 6] = [
            ("src", theme::fg(), false),
            ("  main.rs", theme::git_modified(), true),
            ("  lib.rs", theme::git_added(), false),
            ("  old.rs", theme::git_deleted(), false),
            ("README.md", theme::fg(), false),
            ("target", theme::git_ignored(), false),
        ];
        let sidebar = div()
            .w(px(170.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(1.))
            .p(px(6.))
            .bg(theme::bg_side())
            .text_size(px(12.))
            .child(div().px(px(6.)).pb(px(4.)).text_color(theme::fg_muted()).child("Files"))
            .children(files.into_iter().map(|(name, color, on)| {
                div().h(px(24.)).flex().items_center().px(px(6.)).rounded(theme::r_sm()).whitespace_nowrap().text_color(color).when(on, |d| d.bg(theme::selected_focused())).child(name)
            }))
            .child(div().flex_1())
            .child(div().h(px(22.)).flex().items_center().justify_center().rounded(theme::r_md()).bg(theme::accent()).text_color(theme::on(theme::accent())).child("Commit"));

        let tab = |name: &'static str, on: bool| {
            div()
                .h_full()
                .flex()
                .items_center()
                .px(px(10.))
                .text_size(px(11.))
                .text_color(if on { theme::fg_bright() } else { theme::fg_dim() })
                .when(on, |d| d.bg(theme::bg_editor()).border_b_2().border_color(theme::accent()))
                .child(name)
        };
        let code = CODE.iter().enumerate().map(|(i, l)| {
            let active = i == ACTIVE;
            div()
                .flex()
                .items_center()
                .whitespace_nowrap()
                .when(active, |d| d.bg(theme::line_highlight()))
                .child(div().w(px(26.)).flex_none().pr(px(8.)).text_right().text_color(if active { theme::line_number_active() } else { theme::line_number() }).child(format!("{}", i + 1)))
                .child(code_text(l, (i == SELECTED.0).then_some(SELECTED.1)))
                .when(active, |d| d.child(div().w(px(2.)).h(px(13.)).bg(theme::cursor())))
        });
        let editor = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .rounded(theme::r_md())
            .border_1()
            .border_color(theme::border())
            .overflow_hidden()
            .bg(theme::bg_editor())
            .child(div().h(px(24.)).flex_none().flex().bg(theme::bg_card_head()).child(tab("main.rs", true)).child(tab("lib.rs", false)))
            .child(mono(12., 18.).py(px(4.)).flex().flex_col().children(code));

        let diff_rows = DIFF.iter().map(|(sign, spans)| {
            let (line, word) = diff_bgs(*sign);
            let sign_color = match sign {
                '-' => theme::git_deleted(),
                '+' => theme::git_added(),
                _ => theme::fg_muted(),
            };
            div()
                .flex()
                .whitespace_nowrap()
                .when_some(line, |d, c| d.bg(c))
                .child(div().w(px(16.)).flex_none().text_center().text_color(sign_color).child(sign.to_string()))
                .child(diff_text(spans, word))
        });
        let diff = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .rounded(theme::r_md())
            .border_1()
            .border_color(theme::border())
            .overflow_hidden()
            .bg(theme::bg_editor())
            .child(
                div()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .bg(theme::bg_card_head())
                    .text_size(px(11.))
                    .child(div().flex_1().text_color(theme::fg()).child("greet.rs"))
                    .child(div().text_color(theme::git_added()).child("+1"))
                    .child(div().text_color(theme::git_deleted()).child("−1")),
            )
            .child(mono(12., 18.).py(px(4.)).flex().flex_col().children(diff_rows));

        let ansi = |i: usize| theme::c(theme::ansi(i));
        let term_fg = theme::c(theme::term_fg());
        let term_lines: [Vec<(&str, Hsla)>; 4] = [
            vec![("$ ", ansi(2)), ("cargo test", term_fg)],
            vec![("warning", ansi(3)), (": unused variable `x`", term_fg)],
            vec![("error[E0425]", ansi(1)), (": cannot find `y`", term_fg)],
            vec![("test result: ", term_fg), ("ok", ansi(2)), (". 12 passed", term_fg)],
        ];
        let term = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .rounded(theme::r_md())
            .border_1()
            .border_color(theme::border())
            .overflow_hidden()
            .p(px(8.))
            .bg(theme::c(theme::term_bg()))
            .child(mono(12., 18.).flex().flex_col().children(term_lines.into_iter().map(|spans| {
                let mut text = std::string::String::new();
                let mut marks = Vec::new();
                for (s, color) in spans {
                    let start = text.len();
                    text.push_str(s);
                    marks.push((start..text.len(), hl(color, None)));
                }
                div().whitespace_nowrap().overflow_hidden().child(StyledText::new(text).with_highlights(marks))
            })));

        div()
            .id("theme-preview")
            .debug_selector(|| "theme-preview".into())
            .flex()
            .flex_1()
            .min_h(px(380.))
            .max_h(px(640.))
            .rounded(theme::r_lg())
            .border_1()
            .border_color(theme::border())
            .overflow_hidden()
            .bg(theme::bg_side())
            .text_color(theme::fg())
            .child(sidebar)
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).p(px(6.)).child(editor).child(div().h(px(150.)).flex_none().flex().gap(px(6.)).child(diff).child(term)))
            .into_any_element()
    })
}
