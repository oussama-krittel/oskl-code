//! The in-app dialog (questions with buttons) and refused commits. A child of `workspace`.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

impl Workspace {
    /// A refused commit, as VS Code shows it: a dialog with what the hook (or git) printed,
    /// and Show in Output to keep it, where file:line references open the file.
    pub(super) fn commit_failed(&mut self, failed: git::CommitFailed, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.entity().downgrade();
        let text = failed.output.clone();
        let (title, detail) = if failed.hook {
            ("A Git hook stopped the commit", "Nothing was committed. Fix what it found, stage the fixes and commit again.")
        } else {
            ("Commit failed", "Nothing was committed.")
        };
        self.open_ask(
            crate::dialog::Ask {
                title: title.into(),
                detail: detail.into(),
                buttons: vec!["Show in Output".into()],
                danger: false,
                cancel_default: true,
                cancel_label: Some("Close"),
                output: Some(if failed.output.is_empty() { "(git printed nothing)".into() } else { failed.output }),
                on_answer: Rc::new(move |_, window, cx| {
                    let text = text.clone();
                    // Deferred: the dialog's answer runs inside a workspace update.
                    let ws = ws.clone();
                    window.defer(cx, move |_, cx| {
                        ws.update(cx, |ws, cx| ws.show_output("git commit".into(), &text, true, cx)).ok();
                    });
                }),
            },
            window,
            cx,
        );
    }

    pub(super) fn open_ask(&mut self, ask: crate::dialog::Ask, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        let restore = window.focused(cx);
        window.focus(&focus, cx);
        let sel = if ask.cancel_default { ask.buttons.len() } else { 0 };
        self.ask = Some(AskState { ask, sel, focus, restore });
        cx.notify();
    }

    /// Closes the dialog: `Some(i)` runs button i, `None` is Cancel. The keyboard goes back
    /// to where it was.
    pub(crate) fn answer_ask(&mut self, choice: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(st) = self.ask.take() else { return };
        match &st.restore {
            Some(f) => window.focus(f, cx),
            None => self.focus_active(window, cx),
        }
        cx.notify();
        if let Some(ix) = choice.filter(|ix| *ix < st.ask.buttons.len()) {
            (st.ask.on_answer)(ix, window, cx);
        }
    }

    /// Buttons left to right: Cancel, then the actions with the main one last.
    pub(super) fn ask_order(n: usize) -> Vec<usize> {
        std::iter::once(n).chain((0..n).rev()).collect()
    }

    pub(super) fn ask_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(st) = &mut self.ask else { return };
        let order = Self::ask_order(st.ask.buttons.len());
        let pos = order.iter().position(|i| *i == st.sel).unwrap_or(0) as isize;
        let next = (pos + by).rem_euclid(order.len() as isize) as usize;
        st.sel = order[next];
        cx.notify();
    }

    pub(super) fn render_ask(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::dialog::{DialogCancel, DialogConfirm, DialogNext, DialogPrev};
        let st = self.ask.as_ref()?;
        let n = st.ask.buttons.len();
        let buttons = Self::ask_order(n).into_iter().map(|ix| {
            let main = ix == 0;
            let label = if ix == n { st.ask.cancel_label.unwrap_or("Cancel").to_string() } else { st.ask.buttons[ix].clone() };
            let selected = ix == st.sel;
            let selector = format!("dialog-button-{label}");
            let kind = match (main, st.ask.danger) {
                (true, true) => ui::Btn::Danger,
                (true, false) => ui::Btn::Primary,
                _ => ui::Btn::Secondary,
            };
            ui::button(("dialog-button", ix), label, None, kind)
                .debug_selector(move || selector)
                .border_1()
                .border_color(if selected { theme::focus_border() } else { gpui::transparent_black() })
                .on_click(cx.listener(move |ws, _, window, cx| ws.answer_ask(Some(ix).filter(|i| *i < n), window, cx)))
        });
        let detail = st.ask.detail.lines().map(|l| if l.is_empty() { div().h(px(8.)) } else { div().min_w_0().child(l.to_string()) });
        let icon_color = if st.ask.danger { theme::danger() } else { theme::warning() };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(theme::scrim())
                .flex()
                .justify_center()
                .items_center()
                .child(
                    ui::dialog(if st.ask.output.is_some() { 680. } else { 480. })
                        .id("dialog")
                        .debug_selector(|| "dialog-card".into())
                        .track_focus(&st.focus)
                        .key_context("Dialog")
                        .on_action(cx.listener(|ws, _: &DialogConfirm, window, cx| {
                            let sel = ws.ask.as_ref().map(|s| s.sel);
                            ws.answer_ask(sel, window, cx);
                        }))
                        .on_action(cx.listener(|ws, _: &DialogCancel, window, cx| ws.answer_ask(None, window, cx)))
                        .on_action(cx.listener(|ws, _: &DialogNext, _, cx| ws.ask_step(1, cx)))
                        .on_action(cx.listener(|ws, _: &DialogPrev, _, cx| ws.ask_step(-1, cx)))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(8.))
                                .child(ui::small_icon("warning", icon_color).size(px(16.)).flex_none())
                                // min_w_0: a long title wraps inside the card instead of running out of it.
                                .child(div().debug_selector(|| "dialog-title".into()).flex_1().min_w_0().text_size(theme::text_lg()).line_height(relative(1.4)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(st.ask.title.clone())),
                        )
                        .child(div().pl(px(24.)).min_w_0().flex().flex_col().text_size(theme::text_md()).line_height(relative(1.45)).text_color(theme::fg_dim()).children(detail))
                        .when_some(st.ask.output.clone(), |d, out| {
                            let text = out.clone();
                            d.child(
                                div()
                                    .relative()
                                    .ml(px(24.))
                                    .child(
                                div()
                                    .id("dialog-output")
                                    .debug_selector(|| "dialog-output".into())
                                    .max_h(px(320.))
                                    .pr(px(32.))
                                    .overflow_y_scrollbar()
                                    .p(px(8.))
                                    .rounded(theme::r_sm())
                                    .bg(theme::bg_card())
                                    .border_1()
                                    .border_color(theme::border())
                                    .font_family(theme::mono_font())
                                    .text_size(theme::text_sm())
                                    .line_height(relative(1.45))
                                    .text_color(theme::fg())
                                    .children(out.lines().take(2000).map(|l| div().min_w_0().min_h(px(16.)).child(l.to_string())).collect::<Vec<_>>()),
                                    )
                                    // Copies all of it, and the dialog stays.
                                    .child(
                                        ui::icon_button("dialog-copy", "copy")
                                            .debug_selector(|| "dialog-copy".into())
                                            .tooltip(ui::tooltip("Copy the output"))
                                            .absolute()
                                            .top(px(4.))
                                            .right(px(4.))
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                                ws.flash("Copied".into(), false, cx);
                                            })),
                                    ),
                            )
                        })
                        .child(div().flex().flex_wrap().justify_end().gap(px(8.)).pt(px(4.)).children(buttons)),
                )
                .into_any_element(),
        )
    }
}
