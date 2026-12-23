//! Full screen for what a preview shows: a document, a sheet, a picture, slides one at a time.
//! Nothing else of the window is left. Esc goes back. A child of `workspace`.

use super::*;

pub(super) struct Shown {
    view: Entity<PreviewView>,
    /// The window went full screen for this (and goes back after).
    ours: bool,
    /// It got there: leaving it from macOS leaves this too.
    there: bool,
    /// Slides were being read down, not one at a time.
    single: bool,
    note: Option<Task<()>>,
}

impl Workspace {
    /// ⌘Enter in a preview, and back.
    pub(super) fn toggle_present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown.is_some() {
            return self.end_present(window, cx);
        }
        let Some(TabKind::Preview(view)) = self.active.and_then(|a| self.tabs.get(a)).map(|t| &t.kind) else {
            return self.flash("Full screen shows documents, sheets, slides, PDFs and pictures: open one first".into(), false, cx);
        };
        let view = view.clone();
        let single = view.update(cx, |v, cx| v.set_bare(true, false, cx));
        let ours = !window.is_fullscreen();
        if ours {
            window.toggle_fullscreen();
        }
        window.focus(&view.read(cx).focus_target(cx), cx);
        let note = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            this.update(cx, |ws, cx| {
                if let Some(s) = &mut ws.shown {
                    s.note = None;
                }
                cx.notify();
            })
            .ok();
        });
        self.shown = Some(Shown { view, ours, there: !ours, single, note: Some(note) });
        cx.notify();
    }

    pub(super) fn end_present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.shown.take() else { return };
        s.view.update(cx, |v, cx| v.set_bare(false, s.single, cx));
        if s.ours && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// The whole window, while something is shown full screen.
    pub(super) fn render_present(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let full = window.is_fullscreen();
        let s = self.shown.as_mut()?;
        let left = s.there && s.ours && !full;
        s.there |= full;
        if left {
            // Left with the green button, or macOS's own shortcut.
            cx.defer_in(window, |ws, window, cx| ws.end_present(window, cx));
        }
        let slides = s.view.read(cx).is_slides(cx);
        let note = s.note.is_some().then(|| {
            div().absolute().bottom(px(28.)).left_0().right_0().flex().justify_center().child(
                div()
                    .debug_selector(|| "present-note".into())
                    .px(px(14.))
                    .py(px(7.))
                    .rounded(px(9.))
                    .bg(gpui::black().opacity(0.72))
                    .text_size(px(13.))
                    .text_color(gpui::white())
                    .child(if slides { "→ and ← go through the slides. Esc leaves." } else { "Esc leaves full screen." }),
            )
        });
        let view = s.view.clone();
        Some(
            div()
                .key_context("Workspace present")
                .debug_selector(|| "present".into())
                .track_focus(&self.focus)
                .on_action(cx.listener(|ws, _: &Present, window, cx| ws.toggle_present(window, cx)))
                .on_action(cx.listener(|ws, _: &EndPresent, window, cx| ws.end_present(window, cx)))
                .relative()
                .size_full()
                .bg(if slides { gpui::black() } else { theme::bg_editor() })
                .text_color(theme::fg())
                .font_family(theme::UI_FONT)
                .text_size(theme::ui_text())
                .child(view)
                .children(note)
                .into_any_element(),
        )
    }
}
