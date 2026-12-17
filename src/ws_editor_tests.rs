//! The editor's navigation helpers through the whole window: moving by the parts of a name,
//! sticky scroll, find in selection, the outline, the TODO list and comparing.

use super::ui_tests::setup_with;
use super::{Side, Workspace};
use gpui::{TestAppContext, VisualTestContext};

/// Runs the executor until `done`, sleeping between rounds (searches run on real threads).
fn wait_for(cx: &mut VisualTestContext, what: &str, done: impl Fn(&mut VisualTestContext) -> bool) {
    for _ in 0..400 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

fn open(ws: &gpui::Entity<Workspace>, name: &str, cx: &mut VisualTestContext) -> gpui::Entity<crate::editor::Editor> {
    let path = ws.read_with(cx, |ws, cx| ws.root(cx)).join(name);
    ws.update_in(cx, |ws, window, cx| ws.open_file(path, None, false, window, cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| ws.active_editor()).expect("the file opened")
}

#[gpui::test]
fn ctrl_option_arrows_move_select_and_delete_by_the_parts_of_a_name(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| std::fs::write(dir.join("a.ts"), "let fooBarBaz = snake_case_name;\n").unwrap());
    let ed = open(&ws, "a.ts", cx);
    ed.update(cx, |e, cx| e.go_to(0, 4, cx));
    let at = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.cursor_rc().1);
    cx.simulate_keystrokes("ctrl-alt-right ctrl-alt-right");
    assert_eq!(at(cx), 10, "foo, Bar");
    cx.simulate_keystrokes("ctrl-alt-left");
    assert_eq!(at(cx), 7);
    cx.simulate_keystrokes("ctrl-alt-shift-right");
    assert_eq!(ed.read_with(cx, |e, _| e.buf.slice(e.buf.sel.range())), "Bar");
    // The other word-wise keys still jump over the whole name.
    cx.simulate_keystrokes("alt-right");
    assert_eq!(at(cx), 13, "⌥→ moves by whole words");
    // ⌃⌥⌫ takes the part before the cursor: "Baz" goes.
    cx.simulate_keystrokes("ctrl-alt-backspace");
    assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "let fooBar = snake_case_name;\n");
}

#[gpui::test]
fn sticky_scroll_pins_what_you_are_inside_and_a_click_goes_there(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let body: String = (0..80).map(|i| format!("        let v{i} = {i};\n")).collect();
        std::fs::write(dir.join("long.rs"), format!("impl Cart {{\n    fn add(&self) {{\n{body}    }}\n}}\n")).unwrap();
    });
    let ed = open(&ws, "long.rs", cx);
    let pinned = |cx: &mut VisualTestContext| {
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        ed.read_with(cx, |e, _| e.sticky_view())
    };
    assert!(pinned(cx).is_empty(), "nothing scrolled off yet");
    let lh = ed.read_with(cx, |e, _| e.line_height());
    ed.update(cx, |e, cx| e.restore_view((50, 0, lh * 40.), cx));
    let lines = pinned(cx);
    assert_eq!(lines.iter().map(|l| l.1).collect::<Vec<_>>(), [0, 1], "the impl and the method, outermost first");
    // A click on the second goes to its line, and the pinned lines are just the ones above it then.
    cx.simulate_click(lines[1].0.center(), gpui::Modifiers::none());
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_rc().0), 1);
    // Off: nothing pinned.
    ed.update(cx, |e, cx| e.restore_view((50, 0, lh * 40.), cx));
    assert!(!pinned(cx).is_empty());
    crate::editor::set_sticky_scroll(false);
    assert!(pinned(cx).is_empty(), "Settings → Sticky scroll turns it off");
    crate::editor::set_sticky_scroll(true);
}

#[gpui::test]
fn outline_lists_the_symbols_marks_the_cursor_and_jumps(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| std::fs::write(dir.join("o.rs"), "fn first() {\n    1;\n}\n\nfn second() {\n    2;\n}\n").unwrap());
    let ed = open(&ws, "o.rs", cx);
    ws.update_in(cx, |ws, window, cx| ws.show_outline(window, cx));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.side == Side::Outline));
    assert_eq!(ws.read_with(cx, |ws, _| ws.outline_at), Some(0), "the cursor is in `first`");
    // Moving the cursor moves the mark.
    ed.update(cx, |e, cx| e.go_to(5, 0, cx));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.outline_at), Some(1));
    // A click goes there.
    let first = cx.debug_bounds("outline-0").expect("the first symbol is listed").center();
    cx.simulate_click(first, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_rc().0), 0);
}

#[gpui::test]
fn todos_fill_the_search_sidebar_with_comments_only(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        std::fs::write(dir.join("a.rs"), "// TODO: one\nfn x() {}\n    # FIXME later\n").unwrap();
        std::fs::write(dir.join("b.py"), "x = 1  # HACK around it\n").unwrap();
        std::fs::write(dir.join("c.txt"), "the word TODO in a sentence\n").unwrap();
        sh("git init -q -b main && git add .");
    });
    wait_for(cx, "the project's files", |cx| ws.read_with(cx, |ws, cx| ws.repo.read(cx).files.len() >= 3));
    ws.update_in(cx, |ws, window, cx| ws.run_command("todos", window, cx));
    let search = ws.read_with(cx, |ws, _| ws.search.clone());
    // Typing waits a moment before searching.
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    wait_for(cx, "the results", |cx| search.read_with(cx, |s, _| s.result_paths()).is_some());
    assert_eq!(search.read_with(cx, |s, _| s.result_paths()).unwrap(), ["a.rs", "b.py"], "comments, grouped by file");
    assert!(ws.read_with(cx, |ws, _| ws.side == Side::Search));
}
