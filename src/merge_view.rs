//! 3-way merge editor: Incoming (theirs) and Current (ours) side by side with a checkbox per
//! conflict, and the editable Result underneath. "Accept Merge" saves and stages the file.

use crate::buffer::{Buffer, Conflict};
use crate::editor::Editor;
use crate::request::Request;
use crate::ui::px;
use crate::{theme, ui};
use gpui::prelude::*;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui::*;
use std::path::PathBuf;

/// One conflict as it was when the merge editor opened.
struct Block {
    conflict: Conflict,
    ours: String,
    theirs: String,
}

#[derive(Clone, Copy, Default)]
struct Choice {
    current: bool,
    incoming: bool,
    /// Incoming was ticked first, so it goes first when both are taken.
    incoming_first: bool,
}

pub struct MergeView {
    focus: FocusHandle,
    pub rel: String,
    snapshot: String,
    blocks: Vec<Block>,
    choices: Vec<Choice>,
    pub result: Entity<Editor>,
    /// What the checkboxes last produced; if the result differs, it was edited by hand.
    generated: String,
    current_label: String,
    incoming_label: String,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Request> for MergeView {}

impl MergeView {
    pub fn new(path: PathBuf, rel: String, root: PathBuf, cx: &mut Context<Self>) -> Self {
        let result = cx.new(|cx| {
            Editor::open(path.clone(), Some(root), cx)
        });
        let snapshot = result.read(cx).text();
        let buf = Buffer::new(&snapshot);
        let blocks: Vec<Block> = buf
            .conflicts()
            .into_iter()
            .map(|c| {
                let (ours, theirs) = buf.conflict_sides(&c);
                Block { conflict: c, ours, theirs }
            })
            .collect();
        let label = |row: Option<usize>, fallback: &str| {
            row.map(|r| buf.line(r).get(7..).unwrap_or("").trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fallback.to_string())
        };
        let current_label = label(blocks.first().map(|b| b.conflict.start), "HEAD");
        let incoming_label = label(blocks.first().map(|b| b.conflict.end), "incoming");
        let subs = vec![cx.observe(&result, |_, _, cx| cx.notify())];
        Self {
            focus: cx.focus_handle(),
            rel,
            choices: vec![Choice::default(); blocks.len()],
            generated: snapshot.clone(),
            snapshot,
            blocks,
            result,
            current_label,
            incoming_label,
            _subs: subs,
        }
    }

    pub fn title(&self) -> String {
        format!("Merging {}", ui::file_name(&self.rel))
    }

    pub fn focus_target(&self, cx: &App) -> FocusHandle {
        self.result.read(cx).focus_target(cx)
    }

    /// The snapshot with every ticked conflict replaced by its chosen side(s).
    fn build(&self) -> String {
        let lines: Vec<&str> = self.snapshot.split_inclusive('\n').collect();
        let mut out = String::with_capacity(self.snapshot.len());
        let mut row = 0;
        let mut next = 0;
        while row < lines.len() {
            if let Some(b) = self.blocks.get(next).filter(|b| b.conflict.start == row) {
                let ch = self.choices[next];
                next += 1;
                if ch.current || ch.incoming {
                    let parts = if ch.incoming_first { [(ch.incoming, &b.theirs), (ch.current, &b.ours)] } else { [(ch.current, &b.ours), (ch.incoming, &b.theirs)] };
                    for (take, text) in parts {
                        if take {
                            out.push_str(text);
                        }
                    }
                    row = b.conflict.end + 1;
                    if row >= lines.len() && !lines[b.conflict.end].ends_with('\n') && out.ends_with('\n') {
                        out.pop();
                    }
                    continue;
                }
            }
            out.push_str(lines[row]);
            row += 1;
        }
        out
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let text = self.build();
        self.generated = text.clone();
        self.result.update(cx, |e, cx| e.apply_format(&text, cx));
        cx.notify();
    }

    fn edited_by_hand(&self, cx: &App) -> bool {
        self.result.read(cx).text() != self.generated
    }

    pub(crate) fn toggle(&mut self, ix: usize, incoming: bool, cx: &mut Context<Self>) {
        if self.edited_by_hand(cx) {
            return cx.emit(Request::Error("The result was edited by hand — Reset to use the checkboxes again".into()));
        }
        let ch = &mut self.choices[ix];
        if incoming {
            ch.incoming = !ch.incoming;
            if ch.incoming && !ch.current {
                ch.incoming_first = true;
            }
        } else {
            ch.current = !ch.current;
            if ch.current && !ch.incoming {
                ch.incoming_first = false;
            }
        }
        self.apply(cx);
    }

    fn take_all(&mut self, incoming: bool, cx: &mut Context<Self>) {
        if self.edited_by_hand(cx) {
            return cx.emit(Request::Error("The result was edited by hand — Reset to use the checkboxes again".into()));
        }
        for ch in &mut self.choices {
            *ch = Choice { current: !incoming, incoming, incoming_first: incoming };
        }
        self.apply(cx);
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.choices = vec![Choice::default(); self.blocks.len()];
        self.apply(cx);
    }

    pub(crate) fn accept(&mut self, cx: &mut Context<Self>) {
        let left = self.result.update(cx, |e, _| {
            e.refresh_conflicts();
            e.conflicts.len()
        });
        if left > 0 {
            return cx.emit(Request::Error(format!("{left} conflict{} left in the result", if left == 1 { "" } else { "s" })));
        }
        match self.result.update(cx, |e, cx| e.save(cx)) {
            Ok(()) => cx.emit(Request::MarkResolved(self.rel.clone())),
            Err(e) => cx.emit(Request::Error(format!("Couldn't save: {e}"))),
        }
    }

    fn side(&self, incoming: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, label) = if incoming { ("Incoming", self.incoming_label.clone()) } else { ("Current", self.current_label.clone()) };
        let cards = self.blocks.iter().enumerate().map(|(ix, b)| {
            let ch = self.choices[ix];
            let on = if incoming { ch.incoming } else { ch.current };
            let text = if incoming { &b.theirs } else { &b.ours };
            ui::card()
                .mb(px(8.))
                .child(
                    div()
                        .id(SharedString::from(format!("merge-{incoming}-{ix}")))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .h(theme::h_bar())
                        .bg(theme::bg_card_head())
                        .on_click(cx.listener(move |v, _, _, cx| v.toggle(ix, incoming, cx)))
                        .child(ui::check(on))
                        .child(if incoming { "Accept Incoming" } else { "Accept Current" })
                        .child(div().flex_1())
                        .child(ui::count(format!("conflict {}", ix + 1))),
                )
                .child(
                    div()
                        .p(px(8.))
                        .font_family(theme::mono_font())
                        .text_size(gpui::px(11.5))
                        .children(text.trim_end_matches('\n').split('\n').map(|l| div().min_h(gpui::px(17.)).whitespace_nowrap().child(l.replace('\t', "    ")))),
                )
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                ui::bar()
                    .gap(px(6.))
                    .child(div().text_color(theme::fg_bright()).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_color(theme::fg_muted()).overflow_hidden().whitespace_nowrap().child(label)),
            )
            .child(
                div()
                    .id(if incoming { "merge-incoming" } else { "merge-current" })
                    .flex_1()
                    .min_h_0()
                    .overflow_scrollbar()
                    .p(px(8.))
                    .children(cards),
            )
    }
}

impl Focusable for MergeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MergeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let resolved = self.choices.iter().filter(|c| c.current || c.incoming).count();
        let left = {
            let e = self.result.read(cx);
            e.buf.text().lines().filter(|l| l.starts_with("<<<<<<<")).count()
        };
        let button = |id: &'static str, label: &'static str, primary: bool| {
            ui::button(id, label, None, if primary { ui::Btn::Primary } else { ui::Btn::Secondary }).h(theme::row_h()).px(px(8.))
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_editor())
            .text_size(theme::text_md())
            .child(
                ui::bar()
                    .h(crate::theme::h_header())
                    .gap(px(8.))
                    .child(ui::file_icon(ui::file_name(&self.rel)))
                    .child(div().font_family(theme::mono_font()).text_color(theme::fg()).child(self.rel.clone()))
                    .child(if left == 0 {
                        ui::pill("No conflicts left", theme::success()).into_any_element()
                    } else {
                        ui::pill(format!("{resolved} of {} ticked · {left} left in result", self.blocks.len()), theme::warning()).into_any_element()
                    })
                    .child(div().flex_1())
                    .child(button("merge-all-incoming", "Take all Incoming", false).tooltip(ui::tooltip("Use the incoming side for every conflict")).on_click(cx.listener(|v, _, _, cx| v.take_all(true, cx))))
                    .child(button("merge-all-current", "Take all Current", false).tooltip(ui::tooltip("Use the current side for every conflict")).on_click(cx.listener(|v, _, _, cx| v.take_all(false, cx))))
                    .child(button("merge-reset", "Reset", false).tooltip(ui::tooltip("Start over: nothing ticked, and your edits to the result are dropped")).on_click(cx.listener(|v, _, _, cx| v.reset(cx))))
                    .child(button("merge-accept", "Accept merge", true).tooltip(ui::tooltip("Save the result and mark the file resolved")).on_click(cx.listener(|v, _, _, cx| v.accept(cx)))),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.side(true, cx))
                    .child(div().w(gpui::px(1.)).bg(theme::border()))
                    .child(self.side(false, cx)),
            )
            .child(
                ui::bar()
                    .gap(px(8.))
                    .border_t_1()
                    .child(div().text_color(theme::fg_bright()).font_weight(FontWeight::SEMIBOLD).child("Result"))
                    .child(div().text_color(theme::fg_muted()).child("editable · F7 next conflict")),
            )
            .child(div().flex_1().min_h_0().child(self.result.clone()))
    }
}

