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
    crate::keybindings::press(cx, "enter");
    typed(cx, "[] buy **oak** boards");
    crate::keybindings::press(cx, "enter");
    typed(cx, "paint");
    crate::keybindings::press(cx, "tab enter enter enter");
    typed(cx, "1. first");
    crate::keybindings::press(cx, "enter");
    typed(cx, "second");
    assert_eq!(md(&p, cx), "# Plan\n\n- [ ] buy **oak** boards\n    - [ ] paint\n\n1. first\n2. second\n");
    // Its order is its priority: up it goes.
    crate::keybindings::press(cx, "alt-up");
    assert!(md(&p, cx).ends_with("1. second\n2. first\n"));
    crate::keybindings::press(cx, "cmd-z");
    assert!(md(&p, cx).ends_with("1. first\n2. second\n"));
    // A tick, with the mouse; it's saved by itself.
    click(cx, "note-check-1");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let path = p.read_with(cx, |p, _| p.path.clone());
    assert!(std::fs::read_to_string(&path).unwrap().contains("- [x] buy **oak** boards"));
    // Bold over a selection, and off again.
    crate::keybindings::press(cx, "cmd-shift-left cmd-b");
    assert!(md(&p, cx).ends_with("2. **second**\n"));
    crate::keybindings::press(cx, "cmd-b");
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
    crate::keybindings::press(cx, "enter");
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
    crate::keybindings::press(cx, "tab");
    typed(cx, "Shelf");
    crate::keybindings::press(cx, "enter");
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
    crate::keybindings::press(cx, "escape cmd-a cmd-c");
    assert!(cx.read_from_clipboard().is_some_and(|c| matches!(c.entries().first(), Some(ClipboardEntry::Image(_)))), "a picture for elsewhere");
    crate::keybindings::press(cx, "cmd-v");
    let two = board(&p, cx);
    assert_eq!((two.shapes.len(), two.arrows.len()), (6, 4));
    crate::keybindings::press(cx, "backspace");
    assert_eq!(board(&p, cx).shapes.len(), 3);
    crate::keybindings::press(cx, "cmd-z");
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
    // Everywhere comes first; the project's are one click away.
    ws.update_in(cx, |ws, w, cx| ws.command("notes", w, cx));
    draw(cx);
    at(cx, "note-row-Mine");
    click(cx, "notes-of-1");
    ws.update_in(cx, |ws, w, cx| ws.command("note", w, cx));
    draw(cx);
    // A new note: its title first.
    typed(cx, "Plan");
    crate::keybindings::press(cx, "enter");
    draw(cx);
    assert!(home.join("Plan.md").exists() && !home.join("Untitled.md").exists());
    let p = note(&ws, cx);
    typed(cx, "see [[ide");
    at(cx, "note-choice-Ideas");
    crate::keybindings::press(cx, "enter");
    typed(cx, "and [[orders");
    crate::keybindings::press(cx, "enter");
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
    click(cx, "notes-of-0");
    at(cx, "note-row-Mine");
    assert!(cx.debug_bounds("note-row-Colors").is_none());
    assert!(!day(&home, today()).exists(), "a day nothing was written on has no file");
    std::fs::remove_dir_all(base()).ok();
}

#[gpui::test]
fn with_several_folders_the_projects_are_a_list_to_open(cx: &mut TestAppContext) {
    let (ws, project, cx) = setup(cx);
    // (Under their full names, as the workspace has them.)
    let more = ["books-of-the-shop", "shelves"].map(|n| {
        std::fs::create_dir_all(project.join(n)).unwrap();
        crate::system::canonical(&project.join(n)).unwrap()
    });
    for (d, note) in more.iter().zip(["Covers", "Sizes"]) {
        write(&of_project(d).join(format!("{note}.md")), "x\n").unwrap();
    }
    ws.update_in(cx, |ws, w, cx| ws.command("notes", w, cx));
    draw(cx);
    // Two to choose from: both are there to click.
    at(cx, "notes-of-1");
    assert!(cx.debug_bounds("notes-places").is_none());
    for d in &more {
        ws.update_in(cx, |ws, w, cx| ws.add_folder(d.clone(), w, cx));
    }
    ws.update_in(cx, |ws, w, cx| ws.command("notes", w, cx));
    let button = at(cx, "notes-places");
    assert!(cx.debug_bounds("notes-of-1").is_none(), "closed");
    // It opens under its button, no wider and no narrower.
    click(cx, "notes-places");
    let (first, last) = (at(cx, "notes-of-0"), at(cx, "notes-of-3"));
    assert!(first.top() >= button.bottom() && last.top() > first.top());
    assert!(first.left() >= button.left() && first.right() <= button.right(), "{first:?} {button:?}");
    click(cx, "notes-of-2");
    at(cx, "note-row-Covers");
    assert!(cx.debug_bounds("notes-of-2").is_none(), "picked: closed");
    // With the keyboard too; and pressed again, it closes.
    click(cx, "notes-places");
    for k in ["down", "enter"] {
        crate::keybindings::press(cx, k);
    }
    draw(cx);
    assert!(cx.debug_bounds("notes-of-2").is_none());
    click(cx, "notes-places");
    at(cx, "notes-of-3");
    click(cx, "notes-places");
    assert!(cx.debug_bounds("notes-of-3").is_none(), "pressed again");
    click(cx, "notes-places");
    click(cx, "notes-of-3");
    at(cx, "note-row-Sizes");
    std::fs::remove_dir_all(base()).ok();
}

#[gpui::test]
fn a_box_picks_whole_shapes_and_the_tools_go_when_clicked_away(cx: &mut TestAppContext) {
    let (ws, _, cx) = setup(cx);
    let f = everywhere().join("Plan.md");
    let mut b = super::super::board::Board::default();
    let ids = [(100., 60.), (400., 60.), (250., 260.)].map(|(x, y)| b.add(Form::Box, x, y, 1));
    for (i, j) in [(0, 1), (2, 0), (2, 1)] {
        b.join(End::On(ids[i]), End::On(ids[j]), 0);
    }
    let mut doc = Doc::from_md("above\n");
    doc.blocks.push(Block::new(Kind::Board(b), Default::default()));
    write(&f, &doc.to_md()).unwrap();
    open(&ws, cx, &f);
    draw(cx);
    let p = note(&ws, cx);
    let picked = |p: &Entity<NotePage>, cx: &mut VisualTestContext| p.read_with(cx, |p, _| p.picked.clone().map(|x| x.1));
    assert!(cx.debug_bounds("board-bar-2").is_none(), "only the drawing until it's clicked");
    let ground = at(cx, "board-ground-2");
    let (one, two, low) = (at(cx, "note-shape-1"), at(cx, "note-shape-2"), at(cx, "note-shape-3"));
    // Around the two at the top, and over a part of the third.
    let (from, to) = (one.origin - point(gpui::px(12.), gpui::px(12.)), point(two.right() + gpui::px(12.), low.center().y));
    drag(cx, from, to);
    assert_eq!(picked(&p, cx), Some(vec![ids[0], ids[1]]));
    at(cx, "note-picked-1");
    at(cx, "note-picked-2");
    assert!(cx.debug_bounds("note-picked-3").is_none());
    at(cx, "board-bar-2");
    assert_eq!(at(cx, "board-ground-2"), ground, "nothing moves when the tools come");
    // Both move, their arrows with them; the third stays.
    let grab = one.center();
    drag(cx, grab, grab + point(gpui::px(48.), gpui::px(40.)));
    assert!(at(cx, "note-shape-1").left() > one.left() && at(cx, "note-shape-2").left() > two.left());
    assert_eq!(at(cx, "note-shape-3"), low);
    p.read_with(cx, |p, _| {
        let Kind::Board(b) = &p.doc.blocks[2].kind else { panic!() };
        let (start, end) = b.line(&b.arrows[1]);
        let (a, z) = (b.shape(ids[2]).unwrap(), b.shape(ids[0]).unwrap());
        assert!((start.1 - a.y).abs() < 8. && (end.1 - z.y - z.h).abs() < 8., "{start:?} {end:?}");
    });
    // Away: in the text, or anywhere else in the window.
    let away = ground.origin - point(gpui::px(-20.), gpui::px(60.));
    cx.simulate_click(away, Modifiers::none());
    draw(cx);
    assert!(cx.debug_bounds("board-bar-2").is_none() && cx.debug_bounds("note-picked-1").is_none());
    click(cx, "note-shape-3");
    at(cx, "board-bar-2");
    click(cx, "notes-month-next");
    click(cx, "note-row-Plan");
    std::fs::remove_dir_all(base()).ok();
}

#[gpui::test]
fn pasted_lists_and_looks_come_as_they_were(cx: &mut TestAppContext) {
    let (ws, _, cx) = setup(cx);
    let paste = |cx: &mut VisualTestContext, t: &str, html: Option<&str>| {
        super::super::clip::HTML.with(|h| *h.borrow_mut() = html.map(String::from));
        cx.write_to_clipboard(ClipboardItem::new_string(t.into()));
        crate::keybindings::press(cx, "cmd-v");
        draw(cx);
    };
    // Into a new note, still on its title: the list goes under it, all of it.
    ws.update_in(cx, |ws, w, cx| ws.command("note", w, cx));
    draw(cx);
    let p = note(&ws, cx);
    paste(cx, "1. Sync\n2. Docker\n3. Linux", None);
    assert_eq!(md(&p, cx), "1. Sync\n2. Docker\n3. Linux\n");
    crate::keybindings::press(cx, "cmd-z");
    assert_eq!(md(&p, cx).trim(), "");
    // With a first line, that's the name.
    ws.update_in(cx, |ws, w, cx| ws.command("note", w, cx));
    draw(cx);
    let p = note(&ws, cx);
    paste(cx, "What is left\n\n• Sync\n• Docker", None);
    assert_eq!(p.read_with(cx, |p, _| p.doc.blocks[0].text.text.clone()), "What is left");
    assert_eq!(md(&p, cx), "- Sync\n- Docker\n");
    // Under the last item: more items, with their looks.
    crate::keybindings::press(cx, "enter");
    paste(cx, "Linux\nWindows", Some("<ul><li><b>Linux</b></li><li><i>Windows</i></li></ul>"));
    assert_eq!(md(&p, cx), "- Sync\n- Docker\n- **Linux**\n- *Windows*\n");
    // Plain lines in a list are items; one word goes in the line.
    crate::keybindings::press(cx, "enter");
    paste(cx, "Mac\nBrowser", None);
    paste(cx, " view", None);
    assert_eq!(md(&p, cx), "- Sync\n- Docker\n- **Linux**\n- *Windows*\n- Mac\n- Browser view\n");
    super::super::clip::HTML.with(|h| *h.borrow_mut() = None);
    std::fs::remove_dir_all(base()).ok();
}

#[gpui::test]
fn what_is_new_goes_in_the_selected_folder(cx: &mut TestAppContext) {
    let (ws, _, cx) = setup(cx);
    let home = everywhere();
    write(&home.join("Design/Colors.md"), "x\n").unwrap();
    ws.update_in(cx, |ws, w, cx| ws.command("notes", w, cx));
    draw(cx);
    // Selected by a click (which folds it too).
    click(cx, "note-row-Design");
    click(cx, "notes-new");
    assert_eq!(note(&ws, cx).read_with(cx, |p, _| p.path.clone()), home.join("Design/Untitled.md"));
    at(cx, "note-row-Untitled");
    // Beside the note selected.
    click(cx, "note-row-Colors");
    click(cx, "notes-new-folder");
    typed(cx, "Icons");
    crate::keybindings::press(cx, "enter");
    draw(cx);
    assert!(home.join("Design/Icons").is_dir());
    // The new folder is the one selected.
    click(cx, "notes-new");
    assert!(home.join("Design/Icons/Untitled.md").exists());
    // Nothing selected: at the top.
    click(cx, "notes-under");
    click(cx, "notes-new");
    assert!(home.join("Untitled.md").exists());
    std::fs::remove_dir_all(base()).ok();
}

#[gpui::test]
fn the_calendar_marks_the_days_written_on(cx: &mut TestAppContext) {
    let (ws, _, cx) = setup(cx);
    let first = chrono::Datelike::with_day(&today(), 1).unwrap();
    let [a, b, c] = [0, 1, 2].map(|n| first + chrono::Duration::days(n));
    write(&day(&everywhere(), a), "- [ ] shelves\n").unwrap();
    write(&day(&everywhere(), b), "\n").unwrap();
    ws.update_in(cx, |ws, w, cx| ws.command("notes", w, cx));
    draw(cx);
    let sel = |d: chrono::NaiveDate, on: bool| -> &'static str { format!("notes-day-{d}{}", if on { "-written" } else { "" }).leak() };
    at(cx, sel(a, true));
    at(cx, sel(b, false));
    // A click opens that day, made once something is written.
    click(cx, sel(c, false));
    let p = note(&ws, cx);
    assert_eq!(p.read_with(cx, |p, _| p.path.clone()), day(&everywhere(), c));
    typed(cx, "labels");
    p.update(cx, |p, cx| {
        p.save_now();
        cx.emit(Request::Note(NoteEvent::Changed));
    });
    draw(cx);
    at(cx, sel(c, true));
    // Another month, and folded away.
    click(cx, "notes-month-back");
    assert!(cx.debug_bounds(sel(a, true)).is_none());
    click(cx, "notes-calendar");
    assert!(cx.debug_bounds("notes-month").is_none());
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

/// Draws until something is so (work in the background ends when it ends).
fn until(cx: &mut VisualTestContext, what: &str, done: impl Fn(&mut VisualTestContext) -> bool) {
    for _ in 0..300 {
        draw(cx);
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    panic!("never: {what}");
}

#[gpui::test]
fn mermaid_is_drawn_where_it_is_typed(cx: &mut TestAppContext) {
    let (ws, root, cx) = setup(cx);
    let path = of_project(&root).join("Flow.md");
    write(&path, "Before\n").unwrap();
    open(&ws, cx, &path);
    let p = note(&ws, cx);
    crate::keybindings::press(cx, "enter");
    typed(cx, "/mermaid");
    crate::keybindings::press(cx, "enter");
    draw(cx);
    // Empty: examples to start from. Its text, and the drawing under it.
    click(cx, "mermaid-start-Flowchart");
    until(cx, "drawn", |cx| cx.debug_bounds("note-drawing-2").is_some());
    assert!(md(&p, cx).starts_with("Before\n\n```mermaid\nflowchart TD\n    A[Order] --> B{In stock?}"), "{}", md(&p, cx));
    assert!(cx.debug_bounds("mermaid-done-2").is_some());
    // Typed further: drawn again, the drawing before it staying meanwhile, and its file gone after.
    let files = |p: &Entity<NotePage>, cx: &mut VisualTestContext| p.read_with(cx, |p, _| p.art.borrow().made());
    let first = files(&p, cx);
    typed(cx, "\n    D --> A");
    assert!(cx.debug_bounds("note-drawing-2").is_some());
    until(cx, "drawn again", |cx| files(&p, cx) != first);
    assert!(files(&p, cx).len() == 1 && !first[0].exists());
    // A mistake says so; the last good drawing stays.
    typed(cx, "\n    D --> [[[");
    until(cx, "what's wrong", |cx| cx.debug_bounds("mermaid-wrong-2").is_some());
    assert!(cx.debug_bounds("note-drawing-2").is_some());
    crate::keybindings::press(cx, "cmd-z");
    // Esc: only the drawing; a click on it, or the arrows, its text again.
    crate::keybindings::press(cx, "escape");
    draw(cx);
    let text = |cx: &mut VisualTestContext| p.read_with(cx, |p, _| p.layouts.borrow().contains_key(&(2, None)));
    assert!(!text(cx));
    let on = at(cx, "note-drawing-2").center();
    cx.simulate_mouse_move(on, None, Modifiers::none());
    draw(cx);
    assert!(cx.debug_bounds("mermaid-edit-2").is_some(), "its tools, with the pointer on it");
    click(cx, "note-drawing-2");
    assert!(text(cx));
    crate::keybindings::press(cx, "escape");
    draw(cx);
    crate::keybindings::press(cx, "up");
    draw(cx);
    assert!(text(cx) && p.read_with(cx, |p, _| p.head.b) == 2);
    // Its text copied, and pasted in another note, as it would be from a chat.
    click(cx, "mermaid-copy-2");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert!(copied.starts_with("flowchart TD\n"));
    let other = of_project(&root).join("Other.md");
    write(&other, "Look:\n").unwrap();
    open(&ws, cx, &other);
    let q = note(&ws, cx);
    crate::keybindings::press(cx, "enter cmd-v");
    until(cx, "the pasted one", |cx| files(&q, cx).len() == 1);
    assert_eq!(md(&q, cx), format!("Look:\n\n```mermaid\n{copied}\n```\n"));
    // Closed: nothing of it is left behind. Opened again: its drawing, not its text.
    let mine = files(&q, cx);
    drop(q);
    ws.update_in(cx, |ws, w, cx| ws.command("q", w, cx));
    draw(cx);
    assert!(!mine[0].exists(), "{mine:?}");
    open(&ws, cx, &other);
    let q = note(&ws, cx);
    until(cx, "drawn", |cx| files(&q, cx).len() == 1);
    assert!(q.read_with(cx, |q, _| q.layouts.borrow().keys().all(|k| k.0 < 2)));
}

#[gpui::test]
fn pictures_are_kept_small_once_and_only_while_shown(cx: &mut TestAppContext) {
    let (ws, root, cx) = setup(cx);
    let path = of_project(&root).join("Shelf.md");
    write(&path, "A shelf\n").unwrap();
    open(&ws, cx, &path);
    let p = note(&ws, cx);
    let assets = of_project(&root).join("assets");
    let kept = || -> Vec<PathBuf> { std::fs::read_dir(&assets).into_iter().flatten().flatten().map(|e| e.path()).collect() };
    // A screenshot as the clipboard has it: raw.
    let shot = image::RgbImage::from_fn(900, 600, |x, y| if (x / 30 + y / 30) % 2 == 0 { image::Rgb([20, 30, 40]) } else { image::Rgb([240, 240, 240]) });
    let mut raw = std::io::Cursor::new(Vec::new());
    shot.write_to(&mut raw, image::ImageFormat::Tiff).unwrap();
    let raw = raw.into_inner();
    crate::keybindings::press(cx, "enter");
    for _ in 0..2 {
        cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Tiff, raw.clone())));
        crate::keybindings::press(cx, "cmd-v");
        draw(cx);
    }
    until(cx, "one small file for both", |_| kept().len() == 1 && kept()[0].extension().is_some_and(|e| e == "png"));
    assert!(std::fs::metadata(&kept()[0]).unwrap().len() * 20 < raw.len() as u64);
    let name = format!("![](assets/{})", kept()[0].file_name().unwrap().to_string_lossy());
    assert_eq!(md(&p, cx), format!("A shelf\n\n{name}\n\n{name}\n"));
    let at = at(cx, "note-media-2");
    assert!((at.size.width / at.size.height - 1.5).abs() < 0.05, "as it is: {at:?}");
    // Copied from the page, into a note in another folder: its file comes along.
    click(cx, "note-media-2");
    crate::keybindings::press(cx, "cmd-c");
    assert!(matches!(cx.read_from_clipboard().unwrap().entries().first(), Some(ClipboardEntry::Image(_))));
    crate::keybindings::press(cx, "cmd-a cmd-c");
    let far = of_project(&root).join("Plans/Next.md");
    write(&far, "").unwrap();
    open(&ws, cx, &far);
    click(cx, "note-page");
    crate::keybindings::press(cx, "cmd-v");
    draw(cx);
    assert!(std::fs::read_dir(of_project(&root).join("Plans/assets")).unwrap().count() >= 1);
    // One taken away: the file stays for the other. Both: it goes when the note closes.
    open(&ws, cx, &path);
    for (left, files) in [(1, 1), (0, 0)] {
        p.update(cx, |p, cx| {
            let b = p.doc.blocks.iter().rposition(|b| matches!(b.kind, Kind::Picture(_))).unwrap();
            p.remove_block(b, cx);
            p.save_now();
            p.drop_unused();
        });
        assert_eq!((md(&p, cx).matches("![]").count(), kept().len()), (left, files));
    }
}

#[gpui::test]
fn a_video_is_kept_beside_the_note_and_shows_to_be_played(cx: &mut TestAppContext) {
    let (ws, root, cx) = setup(cx);
    let path = of_project(&root).join("Trip.md");
    write(&path, "The trip\n").unwrap();
    open(&ws, cx, &path);
    let p = note(&ws, cx);
    let clip = root.join("clip.mov");
    std::fs::write(&clip, "not really one").unwrap();
    p.update(cx, |p, cx| assert!(p.add_pictures(&[clip.clone(), root.join("a.txt")], cx)));
    until(cx, "it's there", |cx| cx.debug_bounds("note-play-2").is_some() || cx.debug_bounds("note-play-1").is_some() || cx.debug_bounds("note-play-3").is_some());
    assert!(md(&p, cx).contains("![](assets/clip.mov)") && of_project(&root).join("assets/clip.mov").is_file());
    // One click plays it (and doesn't stop it again); another tab in front, or its ×, ends it.
    #[cfg(target_os = "macos")]
    {
        let ix = (1..4).find(|i| cx.debug_bounds(Box::leak(format!("note-play-{i}").into_boxed_str())).is_some()).unwrap();
        let play: &'static str = Box::leak(format!("note-play-{ix}").into_boxed_str());
        click(cx, play);
        assert_eq!(p.read_with(cx, |p, _| p.film.borrow().as_ref().map(|f| f.goes())), Some(true));
        // The second press of a double click on play isn't a pause.
        let on = at(cx, "note-film").center();
        cx.simulate_event(MouseDownEvent { position: on, button: MouseButton::Left, click_count: 2, modifiers: Modifiers::none(), first_mouse: false });
        cx.simulate_event(MouseUpEvent { position: on, button: MouseButton::Left, click_count: 2, modifiers: Modifiers::none() });
        assert_eq!(p.read_with(cx, |p, _| p.film.borrow().as_ref().map(|f| f.goes())), Some(true));
        click(cx, "note-film");
        assert_eq!(p.read_with(cx, |p, _| p.film.borrow().as_ref().map(|f| f.goes())), Some(false), "a click on it: paused");
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        ws.update_in(cx, |ws, w, cx| ws.command("e a.txt", w, cx));
        draw(cx);
        assert!(!p.read_with(cx, |p, _| p.is_playing()), "the tab isn't shown");
        open(&ws, cx, &path);
    }
    // Not on this device: it says so, and nothing breaks.
    std::fs::remove_file(of_project(&root).join("assets/clip.mov")).unwrap();
    draw(cx);
    assert!((1..4).all(|i| cx.debug_bounds(Box::leak(format!("note-play-{i}").into_boxed_str())).is_none()));
    assert!(p.read_with(cx, |p, _| !p.is_playing()));
}
