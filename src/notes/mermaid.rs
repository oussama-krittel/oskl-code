//! Mermaid in a note: its text where the cursor is, with the drawing under it as it's typed; only the
//! drawing everywhere else. A child of `page`.

use super::*;

/// What a new one can start from.
const STARTS: &[(&str, &str)] = &[
    ("Flowchart", "flowchart TD\n    A[Order] --> B{In stock?}\n    B -->|yes| C[Send it]\n    B -->|no| D[Ask for more]"),
    ("Sequence", "sequenceDiagram\n    Reader->>Shop: Any atlases?\n    Shop->>Store: How many left?\n    Store-->>Shop: Two\n    Shop-->>Reader: Yes, two"),
    ("States", "stateDiagram-v2\n    [*] --> Ordered\n    Ordered --> Paid\n    Paid --> Sent\n    Ordered --> Cancelled\n    Sent --> [*]"),
    ("Tables", "erDiagram\n    READER ||--o{ ORDER : places\n    ORDER ||--|{ BOOK : has\n    BOOK {\n        int id\n        string title\n    }"),
    ("Classes", "classDiagram\n    class Shelf {\n        +int books\n        +add(book)\n    }\n    Shelf <|-- AtlasShelf"),
    ("Plan", "gantt\n    title New shelves\n    dateFormat YYYY-MM-DD\n    section Work\n    Measure :a, 2026-01-05, 2d\n    Build :after a, 5d"),
    ("Mind map", "mindmap\n  root((Shop))\n    Books\n      Atlases\n      Novels\n    People"),
    ("Pie", "pie title Books sold\n    \"Atlases\" : 40\n    \"Novels\" : 35\n    \"Other\" : 25"),
];

impl NotePage {
    pub(super) fn is_mermaid(&self, ix: usize) -> bool {
        matches!(&self.doc.blocks[ix].kind, Kind::Code(l) if l.eq_ignore_ascii_case("mermaid"))
    }

    pub(super) fn add_mermaid(&mut self, src: &str, cx: &mut Context<Self>) {
        self.add_block(Block::new(Kind::Code("mermaid".into()), Rich::plain(src)), cx);
    }

    /// Whether its text shows: the cursor is in it.
    fn text_shown(&self, ix: usize) -> bool {
        self.head.b == ix && self.picked.is_none() && self.shape.is_none()
    }

    /// Esc: out of its text, to the drawing. False: it isn't in one.
    pub(super) fn leave_mermaid(&mut self, cx: &mut Context<Self>) -> bool {
        let b = self.head.b;
        if !self.text_shown(b) || !self.is_mermaid(b) || self.text(b).trim().is_empty() {
            return false;
        }
        if self.doc.blocks.get(b + 1).is_none_or(|n| !n.kind.has_text()) {
            self.doc.blocks.insert(b + 1, Block::empty());
        }
        self.set_cursor(Pos { b: b + 1, at: 0 }, false, cx);
        true
    }

    /// The drawing as a picture, on a light page, for other apps.
    fn mermaid_png(&self, ix: usize, cx: &App) -> Option<Vec<u8>> {
        let svg = crate::preview::mermaid_svg(self.text(ix))?;
        // (Twice its size: sharp where it's pasted.)
        Self::png_of(&svg, 2., cx)
    }

    fn mermaid_tools(&self, ix: usize, open: bool, drawn: bool, cx: &mut Context<Self>) -> Div {
        let tool = |id: &'static str, icon: &'static str, tip: &'static str| {
            ui::icon_button((id, ix), icon).debug_selector(move || format!("{id}-{ix}")).tooltip(ui::tooltip(tip)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        div()
            .flex()
            .gap(px(1.))
            .p(px(2.))
            .rounded(theme::r_md())
            .bg(theme::bg_popup())
            .border_1()
            .border_color(theme::border())
            .child(match open {
                true => tool("mermaid-done", "check", "Only the drawing (Esc)").on_click(cx.listener(move |p, _, _, cx| _ = p.leave_mermaid(cx))),
                false => tool("mermaid-edit", "pencil", "Change its text").on_click(cx.listener(move |p, _, w, cx| {
                    w.focus(&p.focus, cx);
                    p.set_cursor(Pos { b: ix, at: usize::MAX }, false, cx);
                })),
            })
            .child(tool("mermaid-copy", "copy", "Copy its text").on_click(cx.listener(move |p, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(p.text(ix).to_string()));
                p.send(NoteEvent::Say("Copied the diagram's text".into(), false), cx);
            })))
            .when(drawn, |d| {
                d.child(tool("mermaid-picture", "picture", "Copy it as a picture").on_click(cx.listener(move |p, _, _, cx| {
                    let Some(png) = p.mermaid_png(ix, cx) else { return };
                    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png)));
                    p.send(NoteEvent::Say("Copied the diagram as a picture".into(), false), cx);
                })))
                .child(tool("mermaid-save", "download", "Save it as a picture…").on_click(cx.listener(move |p, _, _, cx| {
                    if let Some(png) = p.mermaid_png(ix, cx) {
                        p.save_png(png, cx);
                    }
                })))
                .child(tool("mermaid-open", "maximize", "Open in a tab, to zoom and move around").on_click(cx.listener(move |p, _, _, cx| cx.emit(Request::OpenDiagram(p.path.clone(), p.text(ix).to_string())))))
            })
    }

    /// `code`: the block's text, as any code.
    pub(super) fn render_mermaid(&self, ix: usize, code: impl FnOnce() -> AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let src = &self.doc.blocks[ix].text.text;
        let blank = src.trim().is_empty();
        let (drawing, wrong) = self.art.borrow_mut().draw(ix, src, self.wide.get(), |p: &mut Self| p.art.get_mut(), cx);
        let waiting = drawing.is_none() && wrong.is_none() && !blank;
        let open = self.text_shown(ix) || blank || (drawing.is_none() && wrong.is_some());
        let (a, z) = self.range();
        let picked = !open && a != z && a.b <= ix && ix <= z.b;
        let group = SharedString::from(format!("note-mermaid-{ix}"));
        let drawn = drawing.is_some();
        let tools = self.mermaid_tools(ix, open, drawn, cx);
        div()
            .group(group.clone())
            .debug_selector(move || format!("note-mermaid-{ix}"))
            .relative()
            .my(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(open, |d| d.child(code()))
            .when(blank, |d| {
                d.child(div().flex().flex_wrap().items_center().gap(px(4.)).text_size(px(11.5)).text_color(theme::fg_muted()).child("Start from").children(STARTS.iter().map(|(name, text)| {
                    ui::button(*name, *name, None, ui::Btn::Ghost).debug_selector(move || format!("mermaid-start-{name}")).h(px(22.)).px(px(7.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(move |p, _, w, cx| {
                        w.focus(&p.focus, cx);
                        p.set_cursor(Pos { b: ix, at: 0 }, false, cx);
                        p.insert(text, cx);
                    }))
                })))
            })
            .children(wrong.filter(|_| open).map(|e| {
                div().debug_selector(move || format!("mermaid-wrong-{ix}")).flex().items_center().gap(px(6.)).text_size(px(11.5)).text_color(theme::git_deleted()).child(ui::small_icon("warning", theme::git_deleted())).child(div().min_w_0().truncate().child(e))
            }))
            .when(waiting, |d| d.child(div().h(px(90.)).flex().items_center().justify_center().rounded(px(7.)).border_1().border_color(theme::border()).text_size(px(12.)).text_color(theme::fg_muted()).child("Drawing diagram…")))
            .children(drawing.map(|el| {
                div()
                    .id(("note-drawing", ix))
                    .debug_selector(move || format!("note-drawing-{ix}"))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if picked { theme::accent() } else { transparent_black() })
                    .cursor_pointer()
                    .overflow_hidden()
                    .child(el)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |p, _, w, cx| {
                        w.focus(&p.focus, cx);
                        p.leave_shape();
                        p.set_cursor(Pos { b: ix, at: usize::MAX }, false, cx);
                        cx.stop_propagation();
                    }))
            }))
            // At the text's corner while it shows, else at the drawing's when the pointer is on it.
            .when(!blank, |d| d.child(tools.absolute().top(px(5.)).right(px(5.)).when(!open, |d| d.invisible().group_hover(group, |s| s.visible()))))
            .into_any_element()
    }
}
