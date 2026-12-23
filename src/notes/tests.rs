// `gpui::*` has a `test` of its own.
use core::prelude::v1::test;
use super::super::board::{End, Form};
use super::super::{base, day, day_of, everywhere, list, of_project, today, write};
use super::*;
use crate::workspace::notes_tests::{note, open, setup};

fn typed(cx: &mut VisualTestContext, t: &str) {
    for c in t.chars() {
        cx.simulate_input(&c.to_string());
    }
    cx.run_until_parked();
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn at(cx: &mut VisualTestContext, s: &'static str) -> Bounds<Pixels> {
    draw(cx);
    cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} is on screen"))
}

fn click(cx: &mut VisualTestContext, s: &'static str) {
    let p = at(cx, s).center();
    cx.simulate_click(p, Modifiers::none());
    draw(cx);
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_move(from, None, Modifiers::none());
    draw(cx);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    draw(cx);
    for i in 1..=4 {
        cx.simulate_mouse_move(from + (to - from) * (i as f32 / 4.), MouseButton::Left, Modifiers::none());
        draw(cx);
    }
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    draw(cx);
}

fn md(p: &Entity<NotePage>, cx: &mut VisualTestContext) -> String {
    p.read_with(cx, |p, _| p.doc.to_md())
}

#[gpui::test]
fn a_page_is_written_as_it_reads(cx: &mut TestAppContext) {
    let (ws, _, cx) = setup(cx);
    ws.update_in(cx, |ws, w, cx| ws.command("today", w, cx));
    draw(cx);
    let p = note(&ws, cx);
    assert_eq!(p.read_with(cx, |p, _| day_of(&p.path)), Some(today()));
    typed(cx, "# Plan");
    cx.simulate_keystrokes("enter");
    typed(cx, "[] buy **oak** boards");
    cx.simulate_keystrokes("enter");
    typed(cx, "paint");
    cx.simulate_keystrokes("tab enter enter enter");
    typed(cx, "1. first");
    cx.simulate_keystrokes("enter");
    typed(cx, "second");
    assert_eq!(md(&p, cx), "# Plan\n\n- [ ] buy **oak** boards\n    - [ ] paint\n\n1. first\n2. second\n");
    // Its order is its priority: up it goes.
    cx.simulate_keystrokes("alt-up");
    assert!(md(&p, cx).ends_with("1. second\n2. first\n"));
    cx.simulate_keystrokes("cmd-z");
    assert!(md(&p, cx).ends_with("1. first\n2. second\n"));
    // A tick, with the mouse; it's saved by itself.
    click(cx, "note-check-1");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let path = p.read_with(cx, |p, _| p.path.clone());
    assert!(std::fs::read_to_string(&path).unwrap().contains("- [x] buy **oak** boards"));
    // Bold over a selection, and off again.
    cx.simulate_keystrokes("cmd-shift-left cmd-b");
    assert!(md(&p, cx).ends_with("2. **second**\n"));
    cx.simulate_keystrokes("cmd-b");
    assert!(md(&p, cx).ends_with("2. second\n"));
    std::fs::remove_dir_all(base()).ok();
}

#[gpui::test]
fn a_diagram_is_drawn_with_the_mouse(cx: &mut TestAppContext) {
    let (ws, _, cx) = setup(cx);
    ws.update_in(cx, |ws, w, cx| ws.command("today", w, cx));
    draw(cx);
    let p = note(&ws, cx);
    typed(cx, "/dia");
    at(cx, "note-choice-Diagram");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let board = |p: &Entity<NotePage>, cx: &mut VisualTestContext| {
        p.read_with(cx, |p, _| match &p.doc.blocks[0].kind {
            Kind::Board(b) => b.clone(),
            k => panic!("a diagram, not {k:?}"),
        })
    };
    click(cx, "board-shape-box");
    typed(cx, "Orders");
    // Tab: the next one, joined.
    cx.simulate_keystrokes("tab");
    typed(cx, "Shelf");
    cx.simulate_keystrokes("enter");
    let b = board(&p, cx);
    assert_eq!(b.shapes.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["Orders", "Shelf"]);
    assert_eq!((b.arrows.len(), b.arrows[0].from, b.arrows[0].to), (1, End::On(b.shapes[0].id), End::On(b.shapes[1].id)));
    // Dragged, the arrow comes along; undo puts it back.
    let from = at(cx, "note-shape-2").center() + point(gpui::px(40.), gpui::px(14.));
    drag(cx, from, from + point(gpui::px(0.), gpui::px(96.)));
    let moved = board(&p, cx);
    assert!((moved.shapes[1].y - b.shapes[1].y - 96.).abs() < 9., "{} {}", moved.shapes[1].y, b.shapes[1].y);
    // An arrow pulled out of a side onto nothing makes a shape there.
    let r = at(cx, "note-shape-1");
    let side = point(r.center().x, r.bottom());
    drag(cx, side, side + point(gpui::px(0.), gpui::px(130.)));
    typed(cx, "Label");
    let b = board(&p, cx);
    assert_eq!((b.shapes.len(), b.arrows.len(), b.shapes[2].text.as_str()), (3, 2, "Label"));
    // Copied and pasted as shapes.
    cx.simulate_keystrokes("escape cmd-a cmd-c");
    assert!(cx.read_from_clipboard().is_some_and(|c| matches!(c.entries().first(), Some(ClipboardEntry::Image(_)))), "a picture for elsewhere");
    cx.simulate_keystrokes("cmd-v");
    let two = board(&p, cx);
    assert_eq!((two.shapes.len(), two.arrows.len()), (6, 4));
    cx.simulate_keystrokes("backspace");
    assert_eq!(board(&p, cx).shapes.len(), 3);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(board(&p, cx).shapes.len(), 6);
    assert_eq!(Doc::from_md(&md(&p, cx)).blocks[0].kind, Kind::Board(board(&p, cx)));
    assert!(board(&p, cx).shapes.iter().all(|s| s.form == Form::Box));
    std::fs::remove_dir_all(base()).ok();
}

#[gpui::test]
fn notes_link_move_and_are_kept_apart(cx: &mut TestAppContext) {
    let (ws, project, cx) = setup(cx);
    let home = of_project(&project);
    write(&home.join("Ideas.md"), "Blue shelves\n").unwrap();
    write(&everywhere().join("Mine.md"), "x\n").unwrap();
    std::fs::write(project.join("orders.ts"), "let a = 1\n").unwrap();
    ws.update_in(cx, |ws, w, cx| ws.command("note", w, cx));
    draw(cx);
    // A new note: its title first.
    typed(cx, "Plan");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(home.join("Plan.md").exists() && !home.join("Untitled.md").exists());
    let p = note(&ws, cx);
    typed(cx, "see [[ide");
    at(cx, "note-choice-Ideas");
    cx.simulate_keystrokes("enter");
    typed(cx, "and [[orders");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(md(&p, cx).trim_end(), "see [[Ideas]] and [orders.ts](orders.ts)");
    // The other's new name is in the link.
    click(cx, "note-row-Ideas");
    let ideas = note(&ws, cx);
    ideas.update(cx, |_, cx| cx.emit(Request::Note(NoteEvent::Moved { from: home.join("Ideas.md"), to: home.join("Design/Colors.md") })));
    draw(cx);
    assert_eq!(ideas.read_with(cx, |p, _| p.path.clone()), home.join("Design/Colors.md"));
    assert!(md(&p, cx).starts_with("see [[Colors]]"), "{}", md(&p, cx));
    p.update(cx, |p, cx| p.follow("orders.ts", cx));
    draw(cx);
    assert!(ws.read_with(cx, |ws, cx| ws.front_file(cx)).is_some_and(|f| f.ends_with("orders.ts")));
    // Bookmarked, it's at the top; the notes for everywhere are apart.
    open(&ws, cx, &home.join("Plan.md"));
    click(cx, "note-bookmark");
    cx.executor().advance_clock(Duration::from_secs(1));
    draw(cx);
    assert!(list(&home, "").iter().any(|e| e.bookmarked));
    click(cx, "notes-of-1");
    at(cx, "note-row-Mine");
    assert!(cx.debug_bounds("note-row-Colors").is_none());
    assert!(!day(&home, today()).exists(), "a day nothing was written on has no file");
    std::fs::remove_dir_all(base()).ok();
}

#[gpui::test]
fn what_another_program_writes_is_never_lost(cx: &mut TestAppContext) {
    let (ws, project, cx) = setup(cx);
    let f = of_project(&project).join("Plan.md");
    write(&f, "one\n").unwrap();
    open(&ws, cx, &f);
    let p = note(&ws, cx);
    write(&f, "two\n").unwrap();
    cx.executor().advance_clock(Duration::from_secs(2));
    draw(cx);
    assert_eq!(md(&p, cx), "two\n", "read again when nothing was typed");
    typed(cx, "!");
    write(&f, "three\n").unwrap();
    p.update(cx, |p, _| p.save_now());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "two!\n");
    assert_eq!(std::fs::read_to_string(f.with_file_name("Plan (other copy).md")).unwrap(), "three\n");
    std::fs::remove_dir_all(base()).ok();
}
