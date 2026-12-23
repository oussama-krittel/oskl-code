//! Markdown in the window: ticking a task on the page, writing helpers, pictures, wikilinks, focus
//! mode, on real files.

use super::ui_tests::setup_with;
use super::{TabKind, Workspace};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

fn open(ws: &Entity<Workspace>, cx: &mut VisualTestContext, name: &str) -> Entity<crate::editor::Editor> {
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join(name), None, false, window, cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| ws.active_editor()).expect("the file opens in an editor")
}

#[gpui::test]
fn ticking_a_task_on_the_page_changes_the_page_at_once(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |p| std::fs::write(p.join("todo.md"), "# Todo\n\n- [ ] one\n- [x] two\n").unwrap());
    open(&ws, cx, "todo.md");
    crate::keybindings::press(cx, "cmd-k v");
    cx.run_until_parked();
    let tasks = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.tabs.iter().find_map(|t| if let TabKind::Preview(v) = &t.kind { Some(v.read(cx).tasks()) } else { None }).expect("the page"));
    assert_eq!(tasks(cx), [false, true]);
    let at = cx.debug_bounds("md-task-2").expect("the first box").center();
    cx.simulate_click(at, Modifiers::none());
    // No waiting for the pause the page takes before reading typed text.
    cx.run_until_parked();
    assert_eq!(tasks(cx), [true, true], "the page shows the tick right away");
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    assert_eq!(std::fs::read_to_string(root.join("todo.md")).unwrap(), "# Todo\n\n- [x] one\n- [x] two\n");
}

#[gpui::test]
fn bold_and_italic_keys_only_in_markdown_files(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |p| {
        std::fs::write(p.join("a.md"), "one two\n").unwrap();
        std::fs::write(p.join("a.txt"), "one two\n").unwrap();
    });
    let ed = open(&ws, cx, "a.md");
    ed.update(cx, |e, cx| e.select_range(0..3, cx));
    crate::keybindings::press(cx, "cmd-b");
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "**one** two\n");
    crate::keybindings::press(cx, "cmd-i");
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "**_one_** two\n");
    // In a text file ⌘B is still the sidebar's.
    let side = ws.read_with(cx, |ws, _| ws.side_visible);
    let txt = open(&ws, cx, "a.txt");
    txt.update(cx, |e, cx| e.select_range(0..3, cx));
    crate::keybindings::press(cx, "cmd-b");
    assert_eq!(txt.read_with(cx, |e, _| e.text()), "one two\n");
    assert_ne!(ws.read_with(cx, |ws, _| ws.side_visible), side, "the sidebar toggled");
}

#[gpui::test]
fn tab_moves_between_table_cells_in_markdown(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |p| std::fs::write(p.join("t.md"), "| a | b |\n|---|---|\n| 1 | 2 |\n").unwrap());
    let ed = open(&ws, cx, "t.md");
    ed.update(cx, |e, cx| e.go_to(0, 2, cx));
    crate::keybindings::press(cx, "tab");
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_rc()), (0, 9), "the next cell, the pipes lined up");
    crate::keybindings::press(cx, "shift-tab");
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_rc()), (0, 3), "back to the end of the first cell's text");
    // Enter in a quote continues it.
    ed.update(cx, |e, cx| {
        e.buf.set_text("> quoted", true);
        e.go_to(0, 8, cx)
    });
    crate::keybindings::press(cx, "enter");
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "> quoted\n> ");
}

#[gpui::test]
fn a_pasted_picture_goes_into_assets_and_the_text(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |p| {
        std::fs::write(p.join("a.md"), "x\n").unwrap();
        std::fs::write(p.join("a.txt"), "x\n").unwrap();
    });
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let png = gpui::Image { format: gpui::ImageFormat::Png, bytes: b"\x89PNG-bytes".to_vec(), id: 1 };
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&png));
    let ed = open(&ws, cx, "a.md");
    ed.update(cx, |e, cx| e.go_to(0, 1, cx));
    crate::keybindings::press(cx, "cmd-v");
    let text = ed.read_with(cx, |e, _| e.text());
    assert!(text.starts_with("x![](assets/20") && text.contains(".png)"), "{text}");
    let saved: Vec<_> = std::fs::read_dir(root.join("assets")).unwrap().flatten().collect();
    assert_eq!(saved.len(), 1);
    assert_eq!(std::fs::read(saved[0].path()).unwrap(), png.bytes);
    // Other files paste as before: nothing (a picture has no text).
    let txt = open(&ws, cx, "a.txt");
    crate::keybindings::press(cx, "cmd-v");
    assert_eq!(txt.read_with(cx, |e, _| e.text()), "x\n");
    assert_eq!(std::fs::read_dir(root.join("assets")).unwrap().count(), 1);
    // Dropped files keep their names.
    let pic = root.join("My shot.png");
    std::fs::write(&pic, b"p").unwrap();
    let ed = open(&ws, cx, "a.md");
    assert!(ed.update(cx, |e, cx| e.md_insert_pictures(&[pic], cx)));
    assert!(ed.read_with(cx, |e, _| e.text()).contains("![](<assets/My shot.png>)"));
}

#[gpui::test]
fn wikilinks_open_the_nearest_page_and_double_brackets_suggest_pages(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |p| {
        std::fs::create_dir_all(p.join("docs/deep")).unwrap();
        std::process::Command::new("git").args(["init", "-q"]).current_dir(p).output().unwrap();
        std::fs::write(p.join("docs/index.md"), "See [[plan]] and [[nothing-here]].\n").unwrap();
        std::fs::write(p.join("docs/deep/plan.md"), "# Plan\n\n## Next steps\n").unwrap();
        std::fs::write(p.join("plan.md"), "# Far plan\n").unwrap();
    });
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let ed = open(&ws, cx, "docs/index.md");
    // ⌘-click lands on docs/deep/plan.md (below this page), not plan.md (above it).
    let target = ed.update(cx, |e, _| e.md_wiki_range(7).and_then(|(_, t)| t));
    assert_eq!(target.map(|t| t.path), Some(root.join("docs/deep/plan.md")));
    assert!(ed.update(cx, |e, _| e.md_wiki_range(26).is_some_and(|(_, t)| t.is_none())), "unknown names lead nowhere");
    // Typing [[ lists the project's pages.
    ed.update(cx, |e, cx| {
        e.go_to(0, 0, cx);
    });
    cx.simulate_input("[[pl");
    let labels = ed.read_with(cx, |e, _| e.completion_labels());
    assert_eq!(labels, ["plan"], "pages, once each");
}

#[gpui::test]
fn focus_mode_lights_one_paragraph_and_centres_the_cursor_line(cx: &mut TestAppContext) {
    let text: String = (0..60).map(|i| format!("paragraph {i}\nmore of {i}\n\n")).collect();
    let (ws, cx) = setup_with(cx, |p| std::fs::write(p.join("f.md"), &text).unwrap());
    let ed = open(&ws, cx, "f.md");
    assert!(!ed.read_with(cx, |e, _| e.is_dimmed(10)));
    ws.update_in(cx, |ws, window, cx| ws.run_command("focus", window, cx));
    // The first frames find the window's size; the cursor moves in the settled one.
    for row in [30, 90] {
        ed.update(cx, |e, cx| e.go_to(row, 0, cx));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    assert!(ed.read_with(cx, |e, _| e.is_dimmed(10) && !e.is_dimmed(90) && !e.is_dimmed(91) && e.is_dimmed(93)), "only the cursor's paragraph is lit");
    let (top, lh, height) = ed.read_with(cx, |e, _| (e.scroll_top(), e.line_height(), e.view_height()));
    let y = 90. * lh - top;
    assert!(height > 0. && y > height * 0.4 && y < height * 0.6, "line 90 is in the middle: {y} down a {height} tall view");
    ws.update_in(cx, |ws, window, cx| ws.run_command("focus", window, cx));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(!ed.read_with(cx, |e, _| e.is_dimmed(10)), "off again");
}
