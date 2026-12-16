//! The pull request's sidebar on the Conversation page: reviewers, assignees, labels, and
//! Ready for review / Convert to draft.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;
use crate::git::gh::Field;

/// One choice in a picker: what it's called, whether it's on the pull request, a label's color.
struct Choice {
    name: String,
    on: bool,
    color: Option<Hsla>,
    /// Typed by hand, not one of the suggestions.
    typed: bool,
}

fn field_title(f: Field) -> &'static str {
    match f {
        Field::Reviewers => "Reviewers",
        Field::Assignees => "Assignees",
        Field::Labels => "Labels",
    }
}

/// A label's color ("d73a4a") as drawn.
fn label_color(hex: &str) -> Hsla {
    theme::c(u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x888888))
}

/// What a picker offers for `q`: the suggestions that hold it (the ones on the pull request marked),
/// and what was typed when no suggestion is exactly that (not for labels: they must exist).
fn choices(field: Field, d: &PrDetail, people: &[String], labels: &[gh::Label], q: &str) -> Vec<Choice> {
    let q = q.trim().trim_start_matches('@');
    let has = |name: &str| name.to_lowercase().contains(&q.to_lowercase());
    let mut out: Vec<Choice> = match field {
        Field::Labels => labels.iter().filter(|l| has(&l.name)).map(|l| Choice { name: l.name.clone(), on: d.labels.iter().any(|x| x.name == l.name), color: Some(label_color(&l.color)), typed: false }).collect(),
        _ => {
            let on: Vec<&str> = if field == Field::Reviewers { d.review_requests.iter().map(|r| r.login.as_str()).collect() } else { d.assignees.iter().map(|a| a.login.as_str()).collect() };
            // Nobody reviews their own pull request.
            people.iter().filter(|p| has(p) && (field == Field::Assignees || **p != d.author.login)).map(|p| Choice { name: p.clone(), on: on.contains(&p.as_str()), color: None, typed: false }).collect()
        }
    };
    if field != Field::Labels && !q.is_empty() && !out.iter().any(|c| c.name.eq_ignore_ascii_case(q)) {
        out.push(Choice { name: q.to_string(), on: false, color: None, typed: true });
    }
    out.truncate(60);
    out
}

impl PrView {
    /// Adds or takes away reviewers, assignees or labels on GitHub.
    fn edit_list(&mut self, field: Field, add: Vec<String>, remove: Vec<String>, cx: &mut Context<Self>) {
        self.picker = None;
        let n = self.number;
        self.busy_target = Some("sidebar".into());
        self.act(field_title(field), move |root| gh::edit_list(root, n, field, &add, &remove), |_, _| {}, cx);
    }

    /// Ready for review, or back to a draft.
    pub fn set_ready(&mut self, ready: bool, cx: &mut Context<Self>) {
        let n = self.number;
        self.busy_target = Some("ready".into());
        self.act(if ready { "Ready for review" } else { "Convert to draft" }, move |root| gh::set_ready(root, n, ready), |_, _| {}, cx);
    }

    /// The picker of `field` opens (its suggestions read the first time), or closes.
    fn toggle_picker(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker == Some(field) {
            self.picker = None;
            return cx.notify();
        }
        self.picker = Some(field);
        self.picker_filter.update(cx, |e, cx| e.set_text("", cx));
        window.focus(&self.picker_filter.focus_handle(cx), cx);
        if self.people.is_none() || self.repo_labels.is_none() {
            let root = self.repo.read(cx).root.clone();
            let task = cx.background_executor().spawn(async move { (gh::people(&root), gh::labels(&root)) });
            self._lists = Some(cx.spawn(async move |v, cx| {
                let (people, labels) = task.await;
                v.update(cx, |v, cx| {
                    (v.people, v.repo_labels) = (Some(people), Some(labels));
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    /// Picks `name` in the open picker: off the pull request when it's on, else onto it.
    fn pick(&mut self, field: Field, name: String, on: bool, cx: &mut Context<Self>) {
        let (add, remove) = if on { (Vec::new(), vec![name]) } else { (vec![name], Vec::new()) };
        self.edit_list(field, add, remove, cx);
    }

    /// Enter in the picker's box: its first choice.
    pub(super) fn pick_first(&mut self, cx: &mut Context<Self>) {
        let (Some(field), Some(Ok((d, _)))) = (self.picker, &self.detail) else { return };
        let q = self.picker_filter.read(cx).text();
        let first = choices(field, d, self.people.as_deref().unwrap_or(&[]), self.repo_labels.as_deref().unwrap_or(&[]), &q).into_iter().next();
        if let Some(c) = first {
            self.pick(field, c.name, c.on, cx);
        }
    }

    fn picker_menu(&self, field: Field, d: &PrDetail, cx: &mut Context<Self>) -> AnyElement {
        let loading = self.people.is_none() || self.repo_labels.is_none();
        let q = self.picker_filter.read(cx).text();
        let list = choices(field, d, self.people.as_deref().unwrap_or(&[]), self.repo_labels.as_deref().unwrap_or(&[]), &q);
        let items = list.into_iter().enumerate().map(|(i, c)| {
            let (name, on) = (c.name.clone(), c.on);
            let sel = format!("pr-side-pick-{}", c.name);
            ui::menu_item(("pr-side-pick", i), true)
                .debug_selector(move || sel)
                .on_click(cx.listener(move |v, _, _, cx| v.pick(field, name.clone(), on, cx)))
                .child(div().flex_none().w(px(12.)).text_color(theme::accent_text()).child(if on { "✓" } else { "" }))
                .when_some(c.color, |d, col| d.child(div().flex_none().size(px(10.)).rounded(px(5.)).bg(col)))
                .child(div().min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().child(if c.typed { format!("Add @{}", c.name) } else { c.name }))
        });
        deferred(
            anchored().snap_to_window().child(
                ui::menu()
                    .id("pr-side-menu")
                    .debug_selector(|| "pr-side-menu".into())
                    .occlude()
                    .mt(px(4.))
                    .w(px(240.))
                    .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                        v.picker = None;
                        cx.notify();
                    }))
                    .child(ui::field(self.picker_filter.clone(), true).id("pr-side-filter").debug_selector(|| "pr-side-filter".into()).mx(px(6.)).mb(px(4.)))
                    .child(div().id("pr-side-list").flex().flex_col().max_h(px(240.)).overflow_y_scrollbar().children(items))
                    .when(loading, |d| d.child(div().px(px(12.)).py(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child("Reading the suggestions…"))),
            ),
        )
        .with_priority(2)
        .into_any_element()
    }

    /// Reviewers, Assignees, Labels, and the draft switch, in a column beside the conversation.
    pub(super) fn render_sidebar(&self, d: &PrDetail, cx: &mut Context<Self>) -> AnyElement {
        let editable = d.state == "OPEN";
        // A line: a mark, a name, and × (to take it away).
        let row = |key: String, mark: AnyElement, name: String, color: Hsla, remove: Option<(Field, String)>, cx: &mut Context<Self>| {
            let sel = format!("pr-side-row-{key}");
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(theme::row_h())
                .debug_selector(move || sel)
                .child(div().flex_none().w(px(14.)).flex().justify_center().child(mark))
                .child(div().min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(color).child(name))
                .when_some(remove.filter(|_| editable), |d, (field, name)| {
                    let id = format!("pr-side-remove-{key}");
                    d.child(
                        div()
                            .id(SharedString::from(id.clone()))
                            .debug_selector(move || id)
                            .flex_none()
                            .px(px(4.))
                            .text_color(theme::fg_muted())
                            .hover(|s| s.text_color(theme::danger()))
                            .tooltip(ui::tooltip("Take it away"))
                            .on_click(cx.listener(move |v, _, _, cx| v.edit_list(field, Vec::new(), vec![name.clone()], cx)))
                            .child("×"),
                    )
                })
        };
        let section = |field: Field, rows: Vec<AnyElement>, none: &'static str, cx: &mut Context<Self>| {
            let key = field_title(field).to_lowercase();
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .py(px(10.))
                .border_b_1()
                .border_color(theme::border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(theme::row_h())
                        .child(div().flex_1().text_size(theme::text_sm()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_dim()).child(field_title(field)))
                        .when(editable, |h| {
                            let sel = format!("pr-side-add-{key}");
                            h.child(
                                ui::icon_button(SharedString::from(sel.clone()), "plus")
                                    .debug_selector(move || sel)
                                    .tooltip(ui::tooltip(match field {
                                        Field::Reviewers => "Ask for a review",
                                        Field::Assignees => "Assign someone",
                                        Field::Labels => "Add or take away labels",
                                    }))
                                    .on_click(cx.listener(move |v, _, window, cx| v.toggle_picker(field, window, cx))),
                            )
                        }),
                )
                .when(rows.is_empty(), |s| s.child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(none)))
                .children(rows)
                .when(self.picker == Some(field), |s| s.child(self.picker_menu(field, d, cx)))
        };

        // Reviewers: who was asked (can be taken back), then those who answered.
        let mut reviewers: Vec<AnyElement> = d
            .review_requests
            .iter()
            .map(|r| {
                let (mark, remove) = (div().text_color(theme::warning()).child("●").into_any_element(), Some(r.login.clone()).filter(|l| !l.is_empty()).map(|l| (Field::Reviewers, l)));
                row(format!("reviewer-{}", r.name()), mark, r.name().to_string(), theme::fg(), remove, cx).into_any_element()
            })
            .collect();
        for r in d.latest_reviews.iter().filter(|r| !r.author.login.is_empty() && !d.review_requests.iter().any(|q| q.login == r.author.login)) {
            let (mark, color) = match r.state.as_str() {
                "APPROVED" => ("✓", theme::success()),
                "CHANGES_REQUESTED" => ("✗", theme::warning()),
                "COMMENTED" => ("○", theme::fg_muted()),
                _ => continue,
            };
            reviewers.push(row(format!("reviewer-{}", r.author.login), div().text_color(color).child(mark).into_any_element(), r.author.login.clone(), theme::fg(), None, cx).into_any_element());
        }
        let assignees: Vec<AnyElement> = d.assignees.iter().map(|a| row(format!("assignee-{}", a.login), div().text_color(theme::fg_muted()).child("@").into_any_element(), a.login.clone(), theme::fg(), Some((Field::Assignees, a.login.clone())), cx).into_any_element()).collect();
        let labels: Vec<AnyElement> = d
            .labels
            .iter()
            .map(|l| row(format!("label-{}", l.name), div().size(px(10.)).rounded(px(5.)).bg(label_color(&l.color)).into_any_element(), l.name.clone(), theme::fg(), Some((Field::Labels, l.name.clone())), cx).into_any_element())
            .collect();

        let draft_button = (editable).then(|| {
            if d.is_draft {
                self.send_button("pr-ready", "Ready for review", "Updating…", "ready", Btn::Primary).justify_center().on_click(cx.listener(|v, _, _, cx| v.set_ready(true, cx)))
            } else {
                self.send_button("pr-draft", "Convert to draft", "Updating…", "ready", Btn::Ghost).justify_center().on_click(cx.listener(|v, _, _, cx| v.set_ready(false, cx)))
            }
        });
        div()
            .id("pr-sidebar")
            .debug_selector(|| "pr-sidebar".into())
            .flex()
            .flex_col()
            .flex_none()
            .w(px(240.))
            .children(draft_button.map(|b| div().flex().flex_col().pb(px(10.)).border_b_1().border_color(theme::border()).child(b)))
            .child(section(Field::Reviewers, reviewers, "No reviewers", cx))
            .child(section(Field::Assignees, assignees, "No one assigned", cx))
            .child(section(Field::Labels, labels, "No labels", cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's own `test` attribute, which would shadow this one.
    use std::prelude::v1::test;

    #[test]
    fn pickers_offer_suggestions_mark_whats_on_and_take_typed_names() {
        let d = PrDetail {
            author: gh::Author { login: "ann".into() },
            review_requests: vec![gh::Requested { login: "bob".into(), ..Default::default() }],
            assignees: vec![gh::Author { login: "cy".into() }],
            labels: vec![gh::Label { name: "bug".into(), color: "d73a4a".into(), ..Default::default() }],
            ..Default::default()
        };
        let people: Vec<String> = ["ann", "bob", "cy", "Dee"].map(String::from).into();
        let labels = vec![gh::Label { name: "bug".into(), ..Default::default() }, gh::Label { name: "docs".into(), ..Default::default() }];
        let names = |f: Field, q: &str| choices(f, &d, &people, &labels, q).into_iter().map(|c| (c.name, c.on, c.typed)).collect::<Vec<_>>();
        // The author can't review their own; the one asked is marked.
        assert_eq!(names(Field::Reviewers, ""), [("bob".to_string(), true, false), ("cy".to_string(), false, false), ("Dee".to_string(), false, false)]);
        // Assignees may be the author; a name no one has is offered as typed.
        assert_eq!(names(Field::Assignees, "an"), [("ann".to_string(), false, false), ("an".to_string(), false, true)]);
        assert_eq!(names(Field::Assignees, "@dee"), [("Dee".to_string(), false, false)]);
        // Labels must exist.
        assert_eq!(names(Field::Labels, "o"), [("docs".to_string(), false, false)]);
        assert_eq!(names(Field::Labels, ""), [("bug".to_string(), true, false), ("docs".to_string(), false, false)]);
        assert_eq!(names(Field::Labels, "zzz"), []);
        assert_eq!(label_color("d73a4a"), theme::c(0xd73a4a));
    }
}
