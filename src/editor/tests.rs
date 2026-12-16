use super::{DRow, LineTint, compute_decors};
use std::sync::Arc;

#[test]
fn decors_align_both_sides() {
    let base = Arc::new("a\nb\nc\nd".to_string());
    let d = compute_decors(base, "a\nB\nB2\nc\nd");
    // b -> B,B2: left gets one filler so rows line up.
    assert_eq!(d.left.rows.len(), d.right.rows.len());
    assert!(matches!(d.left.rows[2], DRow::Filler));
    assert_eq!(d.right.tint[1], LineTint::Added);
    assert_eq!(d.left.tint[1], LineTint::Removed);
    assert_eq!((d.added, d.removed), (2, 1));
    // Inline: old "b" shown as a phantom before the new lines.
    assert!(matches!(d.inline.rows[1], DRow::Phantom(0)));
    assert_eq!(d.inline.disp_of_line[1], 2);
    assert_eq!(d.right.hunks, vec![1]);
    // "b" -> "B": the changed word is highlighted, not the whole line.
    let d = compute_decors(Arc::new("hello".into()), "hello in oskl code");
    assert_eq!(d.right.words.get(&0).unwrap(), &vec![5..18]);
    assert!(d.left.words.get(&0).unwrap().is_empty());
    // An added comma after a tab-indented value: only the comma, in char columns.
    let d = compute_decors(Arc::new("\t\t\"react-dom\": \"19.0.0\"".into()), "\t\t\"react-dom\": \"19.0.0\",");
    assert_eq!(d.right.words.get(&0).unwrap(), &vec![23..24]);
    assert!(d.left.words.get(&0).unwrap().is_empty());
    // A changed value: just the digits that differ, the same columns on both sides.
    let d = compute_decors(Arc::new("\t\"react\": \"19.0.0\",".into()), "\t\"react\": \"19.1.0\",");
    assert_eq!((d.left.words.get(&0).unwrap(), d.right.words.get(&0).unwrap()), (&vec![14..15], &vec![14..15]));
}

#[test]
fn changes_only_folds_unchanged_runs_and_keeps_context() {
    let base = (1..=20).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
    let now = base.replace("\n10\n", "\nten\n");
    let d = super::changes_only(super::compute_decors(Arc::new(base), &now), 2);
    let shape: Vec<String> = d.right.rows.iter().map(|r| match r { DRow::Line(l) => l.to_string(), DRow::Gap(n) => format!("gap{n}"), DRow::Filler => "-".into(), _ => "?".into() }).collect();
    // Row 9 changed: rows 7–11 (two around it) show, 0–6 and 12–19 fold.
    assert_eq!(shape, ["gap7", "7", "8", "9", "10", "11", "gap8"]);
    assert_eq!(d.right.disp_of_line[0], 0, "a folded line maps to its gap row");
    assert_eq!(d.left.rows.len(), d.right.rows.len());
    assert!(d.inline.rows.iter().any(|r| matches!(r, DRow::Phantom(_))), "the removed line stays in the inline view");
}

#[test]
fn wraps_after_spaces_and_indents_continuations() {
    let b = crate::buffer::Buffer::new("aaaa bbbb cccc\n    xxxxxxxx yyyyyyyy\nshort");
    assert_eq!(super::wrap_points(&b, 0, 10), (vec![0, 10], 0));
    assert_eq!(super::wrap_points(&b, 0, 7), (vec![0, 5, 10], 0));
    let (st, ind) = super::wrap_points(&b, 1, 14);
    assert_eq!(ind, 4, "continuation rows line up with the line's indent");
    assert_eq!(st, vec![0, 13]);
    assert_eq!(super::wrap_points(&b, 2, 10), (vec![0], 0));
    let b = crate::buffer::Buffer::new("abcdefghijklmnop");
    assert_eq!(super::wrap_points(&b, 0, 6).0, vec![0, 6, 12], "no space: cut mid-word");
}

/// The chat box: ⇧Enter adds a line and the box is one row taller in that same frame.
#[gpui::test]
fn chat_box_grows_with_its_lines(cx: &mut gpui::TestAppContext) {
    use super::{Editor, EditorMode};
    use gpui::{AppContext as _, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, div};
    struct Host(gpui::Entity<Editor>);
    impl Render for Host {
        fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().w(gpui::px(400.)).child(div().debug_selector(|| "chat-box".into()).child(self.0.clone()))
        }
    }
    cx.update(|cx| {
        crate::keybindings::init_kit(cx);
        super::bind_keys();
        crate::keybindings::apply(cx);
    });
    let ed = cx.new(|cx| {
        let mut ed = Editor::new(EditorMode::MultiLine, cx);
        ed.chat = true;
        ed
    });
    let (_, cx) = cx.add_window_view(|_, _| Host(ed.clone()));
    cx.update(|window, cx| window.focus(&ed.focus_handle(cx), cx));
    let height = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds("chat-box").expect("drawn").size.height
    };
    cx.simulate_input("one");
    let one = height(cx);
    // Shift held, as the keyboard reports it (Enter alone sends).
    cx.simulate_modifiers_change(gpui::Modifiers::shift());
    cx.simulate_keystrokes("shift-enter");
    cx.simulate_modifiers_change(gpui::Modifiers::none());
    // The new, still empty line shows at once (not after the next key).
    assert_eq!(ed.read_with(cx, |ed, _| ed.text()), "one\n");
    let two = height(cx);
    let lh = gpui::px(ed.read_with(cx, |ed, _| ed.line_height()));
    assert_eq!((one, two), (lh, lh * 2.), "one row, then two");
}
