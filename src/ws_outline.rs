//! The Outline in the sidebar (next to Files and Search): the open file's symbols, or a Markdown
//! page's headings, as an indented tree. The one at the cursor is marked and the list follows
//! the cursor; a click goes there. The same list ⌘⇧O shows. A child of `workspace`.

use super::*;
use crate::symbols::Symbol;

/// The symbol the cursor is in: the innermost declaration around its row.
fn at_cursor(symbols: &[Symbol], row: usize) -> Option<usize> {
    symbols.iter().rposition(|s| s.row <= row && row <= s.end_row)
}

impl Workspace {
    pub(super) fn show_outline(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.side = Side::Outline;
        self.side_visible = true;
        cx.notify();
    }

    /// What's listed: the symbols of the file in front, or of the Markdown page, and the cursor's row.
    fn outline_of(&self, cx: &App) -> Option<(Arc<Vec<Symbol>>, Option<usize>)> {
        if let Some(ed) = self.active_editor() {
            let ed = ed.read(cx);
            return Some((ed.symbols(), Some(ed.cursor_rc().0)));
        }
        match &self.tabs.get(self.active?)?.kind {
            TabKind::Preview(v) if v.read(cx).kind == preview::Kind::Markdown => Some((v.read(cx).symbols(cx), None)),
            _ => None,
        }
    }

    fn outline_go(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ed) = self.active_editor() {
            ed.update(cx, |e, cx| e.go_to(row, col, cx));
            window.focus(&ed.read(cx).focus_target(cx), cx);
        } else if let Some(TabKind::Preview(v)) = self.active.and_then(|a| self.tabs.get(a)).map(|t| &t.kind) {
            v.clone().update(cx, |v, cx| v.show_line(row, cx));
        }
    }

    pub(super) fn render_outline(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: &'static str| div().id("outline-empty").px(px(12.)).py(px(8.)).text_size(theme::text_md()).text_color(theme::fg_muted()).child(text).into_any_element();
        let Some((symbols, cursor)) = self.outline_of(cx) else { return note("Open a file to see its outline") };
        if symbols.is_empty() {
            return note("Nothing to list in this file");
        }
        let current = cursor.and_then(|row| at_cursor(&symbols, row));
        if current != self.outline_at {
            self.outline_at = current;
            if let Some(ix) = current {
                self.outline_scroll.scroll_to_item(ix, ScrollStrategy::Center);
            }
        }
        crate::ui::scrolled(uniform_list(
            "outline",
            symbols.len(),
            cx.processor(move |_, range: Range<usize>, _, cx| {
                range
                    .map(|ix| {
                        let s = &symbols[ix];
                        let (row, col) = (s.row, s.col);
                        div()
                            .id(("outline", ix))
                            .debug_selector(move || format!("outline-{ix}"))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(22.))
                            .mx(px(4.))
                            .pl(px(8. + s.depth as f32 * 12.))
                            .pr(px(8.))
                            .rounded(theme::r_sm())
                            .text_size(theme::text_md())
                            .when(current == Some(ix), |d| d.bg(theme::selected()))
                            .hover(|d| d.bg(theme::ghost_hover()))
                            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(s.name.clone()))
                            .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(s.kind))
                            .on_click(cx.listener(move |ws, _, window, cx| ws.outline_go(row, col, window, cx)))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.outline_scroll)
        .size_full(), &self.outline_scroll)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::at_cursor;
    use crate::symbols;
    use std::path::Path;

    #[test]
    fn the_item_at_the_cursor_is_the_innermost_declaration() {
        let s = symbols::of(Path::new("a.rs"), "impl Cart {\n    fn add(&self) {\n        1\n    }\n    fn total(&self) {}\n}\nfn after() {}\n");
        let name = |row| at_cursor(&s, row).map(|i| s[i].name.clone());
        assert_eq!(name(0).as_deref(), Some("Cart"));
        assert_eq!(name(2).as_deref(), Some("add"));
        assert_eq!(name(4).as_deref(), Some("total"));
        assert_eq!(name(5).as_deref(), Some("Cart"), "the closing brace is still the impl's");
        assert_eq!(name(6).as_deref(), Some("after"));
        assert_eq!(at_cursor(&s, 20), None);
    }
}
