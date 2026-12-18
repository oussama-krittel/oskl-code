//! Saved replies: texts kept for the comment boxes. A "Saved replies" menu beside each box
//! inserts one; typing `/` at the start of an empty box suggests them. Kept in
//! `~/.config/oskl/saved-replies.json`.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Reply {
    pub name: String,
    pub text: String,
}

/// The comment boxes that have the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Under a line of the diff.
    Line,
    /// Finish your review.
    Review,
    /// The conversation's own box.
    Comment,
}

fn file() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/oskl/saved-replies.json"))
}

pub fn read() -> Vec<Reply> {
    file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn write(all: &[Reply]) {
    let Some(p) = file() else { return };
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(p, serde_json::to_string_pretty(all).unwrap_or_default()).ok();
}

/// What a reply is called in the menu: its first line, short.
pub fn name_of(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or("").trim();
    match line.char_indices().nth(48) {
        Some((i, _)) => format!("{}…", line[..i].trim_end()),
        None => line.to_string(),
    }
}

/// The replies (with their places in `all`) whose name or text holds `q`, in any case.
pub fn matching<'a>(all: &'a [Reply], q: &str) -> Vec<(usize, &'a Reply)> {
    let q = q.to_lowercase();
    all.iter().enumerate().filter(|(_, r)| q.is_empty() || r.name.to_lowercase().contains(&q) || r.text.to_lowercase().contains(&q)).collect()
}

/// Keeps `text` as a reply (or, with `at`, replaces that one); false when it's already kept.
pub fn keep(all: &mut Vec<Reply>, text: &str, at: Option<usize>) -> bool {
    let text = text.trim();
    let reply = Reply { name: name_of(text), text: text.to_string() };
    match at.filter(|i| *i < all.len()) {
        Some(i) => all[i] = reply,
        None if all.iter().any(|r| r.text == text) => return false,
        None => all.push(reply),
    }
    true
}

impl PrView {
    fn reply_editor(&self, t: Target) -> &Entity<Editor> {
        match t {
            Target::Line => &self.line_input,
            Target::Review => &self.input,
            Target::Comment => &self.comment_input,
        }
    }

    /// A box's text changed: `/` and letters at the start of an empty box open the menu,
    /// narrowed by what follows.
    pub(super) fn slash(&mut self, t: Target, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.skip_slash) {
            return;
        }
        let text = self.reply_editor(t).read(cx).text();
        let typed = text.strip_prefix('/').filter(|q| !q.contains(char::is_whitespace));
        match typed {
            Some(q) if !self.replies.is_empty() => {
                self.reply_filter = q.to_string();
                self.reply_menu = Some((t, true));
            }
            _ if self.reply_menu.is_some_and(|(x, by_slash)| x == t && by_slash) => self.reply_menu = None,
            _ => return,
        }
        cx.notify();
    }

    /// Puts reply `ix` in the box: in place of a `/…` or nothing, else after what's written.
    fn use_reply(&mut self, t: Target, ix: usize, cx: &mut Context<Self>) {
        let Some(r) = self.replies.get(ix).cloned() else { return };
        let ed = self.reply_editor(t).clone();
        let now = ed.read(cx).text();
        let text = if now.trim().is_empty() || (now.starts_with('/') && !now.contains(char::is_whitespace)) { r.text } else { format!("{}\n\n{}", now.trim_end(), r.text) };
        self.skip_slash = true;
        self.reply_menu = None;
        ed.update(cx, |e, cx| e.set_text(&text, cx));
        cx.notify();
    }

    /// Save as reply…: the box's text, or (after Edit) in place of the reply being changed.
    fn save_reply(&mut self, t: Target, cx: &mut Context<Self>) {
        let text = self.reply_editor(t).read(cx).text();
        self.reply_menu = None;
        if text.trim().is_empty() {
            cx.emit(Request::Error("Write the text first, then save it as a reply".into()));
        } else if keep(&mut self.replies, &text, self.editing_reply.take()) {
            write(&self.replies);
            cx.emit(Request::Message("Saved as a reply".into()));
        } else {
            cx.emit(Request::Message("It's saved already".into()));
        }
        cx.notify();
    }

    /// Edit: the reply goes into the box, and Save as reply… changes it there.
    fn edit_reply(&mut self, t: Target, ix: usize, cx: &mut Context<Self>) {
        let Some(r) = self.replies.get(ix).cloned() else { return };
        self.editing_reply = Some(ix);
        self.skip_slash = true;
        self.reply_menu = None;
        self.reply_editor(t).update(cx, |e, cx| e.set_text(&r.text, cx));
        cx.emit(Request::Message("Change the text, then choose Update reply".into()));
        cx.notify();
    }

    fn delete_reply(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.replies.len() {
            self.replies.remove(ix);
            write(&self.replies);
            // The numbers after it moved.
            self.editing_reply = None;
        }
        cx.notify();
    }

    /// The "Saved replies" button of a comment box, and its menu while open.
    pub(super) fn render_replies(&self, t: Target, cx: &mut Context<Self>) -> AnyElement {
        let open = self.reply_menu.filter(|(x, _)| *x == t);
        let tag = format!("{t:?}").to_lowercase();
        let menu = open.map(|(_, by_slash)| {
            let q = if by_slash { self.reply_filter.as_str() } else { "" };
            let shown = matching(&self.replies, q);
            let items: Vec<AnyElement> = shown
                .iter()
                .map(|(ix, r)| {
                    let ix = *ix;
                    let small = |id: String, label: &'static str, color: Hsla| ui::link(SharedString::from(id.clone()), label).debug_selector(move || id).text_size(theme::text_sm()).text_color(color);
                    ui::menu_item(SharedString::from(format!("pr-reply-{tag}-{ix}")), true)
                        .debug_selector({
                            let s = format!("pr-reply-{tag}-{ix}");
                            move || s
                        })
                        .tooltip(ui::tooltip_text(r.text.clone()))
                        .on_click(cx.listener(move |v, _, _, cx| v.use_reply(t, ix, cx)))
                        .child(div().min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().child(r.name.clone()))
                        .child(small(format!("pr-reply-edit-{tag}-{ix}"), "Edit", theme::fg_dim()).on_click(cx.listener(move |v, _, _, cx| {
                            cx.stop_propagation();
                            v.edit_reply(t, ix, cx);
                        })))
                        .child(small(format!("pr-reply-delete-{tag}-{ix}"), "Delete", theme::danger()).on_click(cx.listener(move |v, _, _, cx| {
                            cx.stop_propagation();
                            v.delete_reply(ix, cx);
                        })))
                        .into_any_element()
                })
                .collect();
            let typed = !self.reply_editor(t).read(cx).text().trim().is_empty();
            let editing = self.editing_reply.is_some();
            deferred(
                anchored().snap_to_window().child(
                    ui::menu()
                        .id(SharedString::from(format!("pr-replies-menu-{tag}")))
                        .debug_selector({
                            let s = format!("pr-replies-menu-{tag}");
                            move || s
                        })
                        .occlude()
                        .mt(px(4.))
                        .w(px(320.))
                        .max_h(px(320.))
                        .overflow_y_scrollbar()
                        .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                            v.reply_menu = None;
                            cx.notify();
                        }))
                        .children(items)
                        .when(shown.is_empty(), |d| d.child(div().px(px(12.)).py(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(if self.replies.is_empty() { "None yet: write one in the box, then Save as reply…" } else { "No saved reply matches" })))
                        .child(ui::menu_separator())
                        .child(
                            ui::menu_item(SharedString::from(format!("pr-reply-save-{tag}")), typed)
                                .debug_selector({
                                    let s = format!("pr-reply-save-{tag}");
                                    move || s
                                })
                                .when(typed, |d| d.on_click(cx.listener(move |v, _, _, cx| v.save_reply(t, cx))))
                                .child(if editing { "Update reply" } else { "Save as reply…" }),
                        ),
                ),
            )
            .with_priority(2)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(
                action_button(
                    match t {
                        Target::Line => "pr-replies-line",
                        Target::Review => "pr-replies-review",
                        Target::Comment => "pr-replies-comment",
                    },
                    "Saved replies",
                    Btn::Ghost,
                )
                .h(theme::row_h())
                .px(px(8.))
                .tooltip(ui::tooltip("Insert a saved reply (or type / in an empty box); save what's written as one"))
                .on_click(cx.listener(move |v, _, _, cx| {
                    // Another pull request's tab may have saved some since.
                    v.replies = read();
                    v.reply_menu = if v.reply_menu.is_some_and(|(x, _)| x == t) { None } else { Some((t, false)) };
                    cx.notify();
                })),
            )
            .children(menu)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's own `test` attribute, which would shadow this one.
    use std::prelude::v1::test;

    #[test]
    fn replies_are_kept_found_changed_and_named_by_their_first_line() {
        assert_eq!(name_of("  Thanks, merged!\nSee you"), "Thanks, merged!");
        assert_eq!(name_of(&"x".repeat(80)), format!("{}…", "x".repeat(48)));
        let mut all = Vec::new();
        assert!(keep(&mut all, "Please add a test\nfor this", None));
        assert!(!keep(&mut all, "Please add a test\nfor this", None), "the same text twice");
        assert!(keep(&mut all, "LGTM", None));
        assert_eq!(all.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Please add a test", "LGTM"]);
        // The menu narrows by what follows the slash, in name or text.
        assert_eq!(matching(&all, "lg").iter().map(|(i, _)| *i).collect::<Vec<_>>(), [1]);
        assert_eq!(matching(&all, "FOR this").iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0]);
        assert_eq!(matching(&all, "").len(), 2);
        // Edit: the same place, new text.
        assert!(keep(&mut all, "LGTM, thanks", Some(1)));
        assert_eq!((all.len(), all[1].name.as_str()), (2, "LGTM, thanks"));
    }
}
