//! The editor's navigation helpers through the whole window: moving by the parts of a name,
//! sticky scroll, find in selection, the outline, the TODO list and comparing.

use super::ui_tests::setup_with;
use super::{Side, TabKind, Workspace};
use crate::settings::SpacesAt;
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

fn click_on(cx: &mut VisualTestContext, sel: &'static str) {
    let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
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
    crate::keybindings::press(cx, "ctrl-alt-right ctrl-alt-right");
    assert_eq!(at(cx), 10, "foo, Bar");
    crate::keybindings::press(cx, "ctrl-alt-left");
    assert_eq!(at(cx), 7);
    crate::keybindings::press(cx, "ctrl-alt-shift-right");
    assert_eq!(ed.read_with(cx, |e, _| e.buf.slice(e.buf.sel.range())), "Bar");
    // The other word-wise keys still jump over the whole name.
    crate::keybindings::press(cx, "alt-right");
    assert_eq!(at(cx), 13, "⌥→ moves by whole words");
    // ⌃⌥⌫ takes the part before the cursor: "Baz" goes.
    crate::keybindings::press(cx, "ctrl-alt-backspace");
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

#[gpui::test]
fn find_in_selection_limits_find_and_replace_all(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| std::fs::write(dir.join("f.txt"), "foo\nfoo\nfoo\nfoo\n").unwrap());
    let ed = open(&ws, "f.txt", cx);
    // The two middle lines selected, then ⌘F: it searches only those.
    ed.update(cx, |e, cx| e.select_range(4..12, cx));
    crate::keybindings::press(cx, "cmd-f");
    cx.run_until_parked();
    cx.simulate_input("foo");
    cx.run_until_parked();
    let count = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.find.read(cx).match_count().0);
    assert_eq!(count(cx), 2, "opened on several lines: in selection by itself");
    crate::keybindings::press(cx, "alt-cmd-s");
    cx.run_until_parked();
    assert_eq!(count(cx), 4, "turned off: the whole file");
    crate::keybindings::press(cx, "alt-cmd-s");
    cx.run_until_parked();
    assert_eq!(count(cx), 2, "and on again, for the same lines");
    // Replace all stays inside, and the range follows the change.
    crate::keybindings::press(cx, "alt-cmd-f");
    cx.run_until_parked();
    cx.simulate_input("x");
    crate::keybindings::press(cx, "alt-enter");
    cx.run_until_parked();
    assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "foo\nx\nx\nfoo\n");
    assert_eq!(count(cx), 0, "nothing left to find in those lines");
}

#[gpui::test]
fn compare_with_clipboard_from_the_menu_and_two_files_from_the_explorer(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join("b.txt"), "one\n2\n").unwrap();
    });
    let ed = open(&ws, "a.txt", cx);
    let diff = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active.and_then(|ix| match &ws.tabs[ix].kind {
        TabKind::Diff(d) => Some(d.read(cx).spec.clone()),
        _ => None,
    }));
    // The whole file against the clipboard.
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\nthree\n".into())));
    ws.update_in(cx, |ws, window, cx| ws.run_command("compare-clipboard", window, cx));
    cx.run_until_parked();
    let spec = diff(cx).expect("the diff view opened");
    let text = |rev: &crate::git::Rev| match rev {
        crate::git::Rev::File(p) => std::fs::read_to_string(p).unwrap(),
        other => panic!("{other:?}"),
    };
    assert_eq!((text(&spec.left), text(&spec.right)), ("one\nthree\n".to_string(), "one\ntwo\n".to_string()));
    assert_eq!((spec.left.label(), spec.right.label()), ("Clipboard".to_string(), "a.txt".to_string()));
    // Only what's selected.
    ws.update_in(cx, |ws, window, cx| ws.open_file(ws.root(cx).join("a.txt"), None, false, window, cx));
    ed.update(cx, |e, cx| e.select_range(0..3, cx));
    ws.update_in(cx, |ws, window, cx| ws.compare_clipboard(window, cx));
    cx.run_until_parked();
    let spec = diff(cx).unwrap();
    assert_eq!((text(&spec.right), spec.right.label()), ("one".to_string(), "Selection".to_string()));

    // Two files: pick one in the explorer, then compare the other with it.
    let (tree, root) = ws.read_with(cx, |ws, cx| (ws.tree.clone(), ws.root(cx)));
    tree.update(cx, |t, cx| {
        t.invalidate(&std::collections::HashSet::from([root.clone()]), cx);
        t.reveal(&root.join("b.txt"), cx);
    });
    wait_for(cx, "the explorer rows", |cx| cx.debug_bounds("tree-row-b.txt").is_some());
    let click_menu = |cx: &mut VisualTestContext, row: &'static str, item: &'static str| {
        let at = cx.debug_bounds(row).expect(row).center();
        cx.simulate_event(gpui::MouseDownEvent { button: gpui::MouseButton::Right, position: at, modifiers: gpui::Modifiers::none(), click_count: 1, first_mouse: false });
        cx.run_until_parked();
        let at = cx.debug_bounds(item).unwrap_or_else(|| panic!("{item} in the menu")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click_menu(cx, "tree-row-a.txt", "menu-Select for Compare");
    click_menu(cx, "tree-row-b.txt", "menu-Compare with Selected");
    let spec = diff(cx).expect("the two files in the diff view");
    assert_eq!((text(&spec.left), text(&spec.right)), ("one\ntwo\n".to_string(), "one\n2\n".to_string()));
    assert_eq!(spec.path, "b.txt");
}

#[gpui::test]
fn a_new_file_stays_with_the_folder_until_saved_or_closed(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    crate::keybindings::press(cx, "cmd-n");
    cx.run_until_parked();
    let title = |ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active.map(|a| ws.tab_title(&ws.tabs[a], cx).0));
    assert_eq!(title(&ws, cx).as_deref(), Some("Untitled-1"));
    cx.simulate_input("notes for later");
    cx.run_until_parked();
    crate::keybindings::press(cx, "cmd-n");
    cx.run_until_parked();
    assert_eq!(title(&ws, cx).as_deref(), Some("Untitled-2"), "numbered");
    ws.update(cx, |ws, cx| ws.save_session(cx));

    // Quit and opened again: both are back, the text as it was.
    let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
    ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
    cx2.run_until_parked();
    let texts: Vec<(Option<usize>, String)> = ws2.read_with(cx2, |ws, cx| ws.tabs.iter().filter_map(|t| match &t.kind {
        TabKind::Editor(e) => Some((e.read(cx).untitled, e.read(cx).buf.text())),
        _ => None,
    }).collect());
    assert_eq!(texts, vec![(Some(1), "notes for later".to_string()), (Some(2), String::new())]);

    // An empty one closes without asking; one with text asks first.
    ws2.update_in(cx2, |ws, window, cx| {
        let ix = ws.active.unwrap();
        ws.close_tab(ix, false, window, cx);
    });
    cx2.run_until_parked();
    assert!(ws2.read_with(cx2, |ws, _| ws.ask.is_none()), "nothing to lose");
    ws2.update_in(cx2, |ws, window, cx| {
        let ix = ws.active.unwrap();
        ws.close_tab(ix, false, window, cx);
    });
    cx2.run_until_parked();
    assert!(ws2.read_with(cx2, |ws, _| ws.ask.is_some()), "Save or Don't Save");
}

#[gpui::test]
fn option_cmd_o_opens_the_file_in_its_default_app(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| std::fs::write(dir.join("notes.md"), "# Notes\n").unwrap());
    open(&ws, "notes.md", cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    crate::live_server::OPENED.with(|o| o.borrow_mut().clear());
    crate::keybindings::press(cx, "alt-cmd-o");
    // `open` runs off the main thread.
    wait_for(cx, "the file handed to macOS", |_| crate::live_server::OPENED.with(|o| !o.borrow().is_empty()));
    let opened = crate::live_server::OPENED.with(|o| o.borrow().clone());
    assert_eq!(opened, [root.join("notes.md").to_string_lossy().to_string()]);
}

#[gpui::test]
fn saving_asks_when_another_program_changed_the_file(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("a.txt");
    std::fs::write(&file, "one\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    ed.update(cx, |e, cx| e.apply_format("mine\n", cx));
    std::fs::write(&file, "theirs\n").unwrap();
    crate::keybindings::press(cx, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n", "nothing written before the answer");
    cx.update(|window, _| window.refresh());
    click_on(cx, "dialog-button-Keep Mine");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
    ed.update(cx, |e, cx| e.apply_format("mine again\n", cx));
    std::fs::write(&file, "theirs again\n").unwrap();
    crate::keybindings::press(cx, "cmd-s");
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    click_on(cx, "dialog-button-Use Theirs");
    cx.run_until_parked();
    assert_eq!((ed.read_with(cx, |e, _| e.text()), std::fs::read_to_string(&file).unwrap()), ("theirs again\n".into(), "theirs again\n".into()));
}

#[gpui::test]
fn closed_tabs_are_saved_with_the_session_for_reopening_after_a_restart(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        std::fs::write(dir.join("a.txt"), "1\n2\n3\n").unwrap();
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    });
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    for f in ["a.txt", "b.txt"] {
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join(f), None, false, window, cx));
        cx.run_until_parked();
    }
    ws.update_in(cx, |ws, window, cx| {
        let ix = ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Editor(e) if e.read(cx).path.as_ref().is_some_and(|p| p.ends_with("a.txt")))).unwrap();
        ws.close_tab(ix, true, window, cx);
        ws.save_session(cx);
    });
    assert_eq!(crate::session::load(&root).unwrap().closed.len(), 1, "saved with the session");

    // A new window (a restart): ⌘⇧T brings it back.
    let (ws2, cx2) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
    ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
    cx2.run_until_parked();
    ws2.update_in(cx2, |ws, window, cx| ws.reopen_closed_tab(&super::ReopenClosedTab, window, cx));
    cx2.run_until_parked();
    assert!(ws2.read_with(cx2, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone()).is_some_and(|p| p.ends_with("a.txt"))));
}

#[gpui::test]
fn cmd_f_in_a_terminal_searches_the_terminal(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    crate::keybindings::press(cx, "cmd-t");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| matches!(ws.active.map(|a| &ws.tabs[a].kind), Some(TabKind::Terminal(_)))), "a terminal in front");
    crate::keybindings::press(cx, "cmd-f");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| matches!(ws.find_on, Some((_, super::FindOn::Terminal(_))))), "the find bar searches the terminal");
}

#[gpui::test]
fn files_search_and_outline_are_tabs_of_one_sidebar_item(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    let side = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.side);
    assert!(cx.debug_bounds("act-search").is_none() && cx.debug_bounds("act-outline").is_none(), "one sidebar item for the three");
    click_on(cx, "side-tab-search");
    assert!(side(cx) == Side::Search);
    click_on(cx, "side-tab-outline");
    assert!(side(cx) == Side::Outline);
    // Away and back: the item brings back the tab last shown.
    ws.update_in(cx, |ws, window, cx| ws.select_side(Side::Git, window, cx));
    cx.run_until_parked();
    click_on(cx, "act-files");
    assert!(side(cx) == Side::Outline);
    click_on(cx, "side-tab-files");
    assert!(side(cx) == Side::Files);
}

#[gpui::test]
fn the_views_can_sit_in_the_title_bar_and_the_spaces_in_three_places(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    let set = |cx: &mut VisualTestContext, top: bool, at: SpacesAt| {
        // In memory only: saved settings would reach the other tests.
        ws.update(cx, |ws, cx| {
            ws.settings.nav_top = top;
            ws.settings.spaces = at;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    let x = |cx: &mut VisualTestContext, id: &'static str| cx.debug_bounds(id).map(|b| b.origin.x / gpui::px(1.));
    // As before: the icon bar, the spaces strip between the sidebar and the editor.
    ws.update(cx, |ws, cx| { ws.side = Side::Files; ws.side_visible = true; cx.notify(); });
    set(cx, false, SpacesAt::Inner);
    assert!(cx.debug_bounds("act-files").is_some() && cx.debug_bounds("nav-code").is_none());
    assert!(x(cx, "space-rail").unwrap() > x(cx, "side-panel").unwrap());

    // The views in the title bar: no icon bar, and its tabs open the same views.
    set(cx, true, SpacesAt::Inner);
    assert!(cx.debug_bounds("act-files").is_none() && cx.debug_bounds("nav-code").is_some());
    // The bar is over the main area only; the sidebar goes up to the window's top.
    let (bar, side) = (cx.debug_bounds("title-bar").unwrap(), cx.debug_bounds("side-panel").unwrap());
    assert!(bar.left() >= side.right() - gpui::px(1.), "beside the sidebar: {bar:?} {side:?}");
    assert!(side.top() < bar.bottom(), "the sidebar reaches the top");
    click_on(cx, "nav-data");
    assert!(ws.read_with(cx, |ws, _| ws.side == Side::Databases));
    click_on(cx, "nav-code");
    assert!(ws.read_with(cx, |ws, _| ws.side == Side::Files));

    // Spaces on the window's edge, where the icon bar was.
    set(cx, true, SpacesAt::Outer);
    assert!(x(cx, "space-rail").unwrap() < x(cx, "side-panel").unwrap());
    // With the icon bar back they go beside the sidebar on the editor's side, and Outer can't be picked.
    set(cx, false, SpacesAt::Outer);
    assert!(x(cx, "space-rail").unwrap() > x(cx, "side-panel").unwrap(), "not both on the edge");
    ws.update(cx, |ws, cx| { ws.side = Side::Settings; ws.side_visible = true; cx.notify(); });
    cx.run_until_parked();
    click_on(cx, "spaces-outer");
    assert!(ws.read_with(cx, |ws, _| ws.spaces_at() == SpacesAt::Inner));

    // At the bottom of the sidebar: a pill per space, and New.
    ws.update(cx, |ws, cx| { ws.side = Side::Files; ws.side_visible = true; cx.notify(); });
    set(cx, true, SpacesAt::Bottom);
    assert!(cx.debug_bounds("space-rail").is_none() && cx.debug_bounds("space-pill-0").is_some());
    click_on(cx, "space-new");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.spaces.len() == 2 && ws.space == 1));
    click_on(cx, "space-pill-0");
    assert!(ws.read_with(cx, |ws, _| ws.space == 0));
    // With the sidebar hidden, the strip beside it stands in.
    ws.update_in(cx, |ws, window, cx| ws.toggle_sidebar(&super::ToggleSidebar, window, cx));
    set(cx, true, SpacesAt::Bottom);
    assert!(cx.debug_bounds("space-rail").is_some());
}

#[gpui::test]
fn a_full_screen_program_gets_its_keys_before_the_apps_shortcuts(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    crate::keybindings::press(cx, "cmd-t");
    cx.run_until_parked();
    let term = ws.read_with(cx, |ws, _| match ws.active.map(|a| &ws.tabs[a].kind) {
        Some(TabKind::Terminal(t)) => t.clone(),
        _ => panic!("a terminal in front"),
    });
    let wait_for = |cx: &mut VisualTestContext, what: &str| {
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            cx.run_until_parked();
            if term.read_with(cx, |t, _| t.screen_text()).contains(what) {
                return;
            }
        }
        panic!("never showed {what:?}: {}", term.read_with(cx, |t, _| t.screen_text()));
    };
    // A full-screen program (as zellij, tmux or vim are) that shows the bytes it gets.
    term.read_with(cx, |t, _| t.run_sh("printf '\\033[?1049h'; echo re''ady; cat -v"));
    wait_for(cx, "ready");
    // zellij's ⌥j and ⌃⇧G go to it: not an arrow, not Source Control.
    crate::keybindings::press(cx, "alt-j ctrl-shift-g enter");
    wait_for(cx, if cfg!(target_os = "macos") { "^[j^G" } else { "^[j^[G" });
    assert!(ws.read_with(cx, |ws, _| ws.side != Side::Git || !ws.side_visible), "Source Control didn't open");
    // ⌘ shortcuts stay the app's: ⌘T opens another terminal.
    let tabs = ws.read_with(cx, |ws, _| ws.tabs.len());
    crate::keybindings::press(cx, "cmd-t");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), tabs + 1);
}

// (On Windows the console between them answers these itself.)
#[cfg(not(windows))]
#[gpui::test]
fn programs_find_the_keyboard_protocol_and_pictures(cx: &mut TestAppContext) {
    // As zellij and others ask: the keyboard protocol, then the device attributes. The second
    // answer has to come last, or they decide the first isn't there.
    let (ws, cx) = setup_with(cx, |dir| {
        std::fs::write(dir.join("ask.py"), "import sys,termios,tty\nfd=sys.stdin.fileno();old=termios.tcgetattr(fd);tty.setraw(fd)\nsys.stdout.write('\\x1b[?u\\x1b[c');sys.stdout.flush()\nr=b''\nwhile not r.endswith(b'c'): r+=sys.stdin.buffer.read(1)\ntermios.tcsetattr(fd,termios.TCSADRAIN,old)\nprint('GOT'+r.decode().replace('\\x1b','^'))\n").unwrap();
    });
    crate::keybindings::press(cx, "cmd-t");
    cx.run_until_parked();
    let term = ws.read_with(cx, |ws, _| match ws.active.map(|a| &ws.tabs[a].kind) {
        Some(TabKind::Terminal(t)) => t.clone(),
        _ => panic!("a terminal in front"),
    });
    term.read_with(cx, |t, _| t.run("python3 ask.py"));
    let mut text = String::new();
    for _ in 0..160 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        cx.run_until_parked();
        text = term.read_with(cx, |t, _| t.screen_text());
        if text.contains("GOT") {
            break;
        }
    }
    assert!(text.contains("GOT^[?0u^[?62;4;22c"), "{text}");
}

#[gpui::test]
fn the_spaces_strip_stays_put_when_the_sidebar_closes_or_a_space_is_pinned(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    for (at, right) in [(SpacesAt::Outer, false), (SpacesAt::Inner, false), (SpacesAt::Outer, true), (SpacesAt::Inner, true)] {
        let tops: Vec<_> = [(true, None), (false, None), (true, Some(super::ws_pins::Pin::Git)), (false, Some(super::ws_pins::Pin::Terminal))]
            .into_iter()
            .map(|(open, pin)| {
                // In memory only: saved settings would reach the other tests.
                ws.update(cx, |ws, cx| {
                    (ws.settings.nav_top, ws.settings.spaces, ws.settings.sidebar_right) = (true, at, right);
                    ws.side_visible = open;
                    let space = ws.space;
                    ws.spaces[space].pin = pin;
                    cx.notify();
                });
                cx.run_until_parked();
                cx.update(|window, _| window.refresh());
                cx.run_until_parked();
                (cx.debug_bounds("space-toggle").unwrap().top(), cx.debug_bounds("space-mark-0").unwrap().top())
            })
            .collect();
        assert!(tops.iter().all(|t| *t == tops[0]), "{at:?} {right}: {tops:?}");
    }
}

/// Past the second auto save waits, and what it runs.
fn autosaved(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(std::time::Duration::from_millis(1100));
    cx.run_until_parked();
}

#[gpui::test]
fn files_are_formatted_when_saved_by_hand_and_by_themselves(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        std::fs::write(dir.join("a.sql"), "select 1;\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "a\n").unwrap();
    });
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let disk = |f: &str| std::fs::read_to_string(root.join(f)).unwrap();
    let open = |cx: &mut VisualTestContext, f: &str| {
        ws.update_in(cx, |ws, w, cx| ws.open_file(root.join(f), None, false, w, cx));
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.active_editor()).unwrap()
    };
    let formatted = "SELECT\n  a,\n  b\nFROM\n  t;\n";
    let ed = open(cx, "a.sql");
    ed.update(cx, |e, cx| e.apply_format("select a,b from t;\n", cx));
    ed.update(cx, |e, cx| e.go_to(0, 18, cx));
    autosaved(cx);
    assert_eq!(disk("a.sql"), formatted, "by itself");
    ed.read_with(cx, |e, _| {
        assert_eq!((e.text().as_str(), e.buf.is_dirty(), e.cursor_rc()), (formatted, false, (4, 4)), "shown too, the cursor after the same ;");
    });

    // Undone, it isn't done again behind your back.
    ed.update(cx, |e, _| e.buf.undo());
    ed.update(cx, |_, cx| cx.emit(crate::editor::EditorEvent::Changed));
    autosaved(cx);
    assert_eq!(disk("a.sql"), "select a,b from t;\n");
    crate::keybindings::press(cx, "cmd-s");
    cx.run_until_parked();
    assert_eq!(disk("a.sql"), formatted, "by hand");

    // Switched off: as typed, both ways.
    ws.update(cx, |ws, _| ws.settings.format_on_save = false);
    ed.update(cx, |e, cx| e.apply_format("select 2;\n", cx));
    autosaved(cx);
    assert_eq!(disk("a.sql"), "select 2;\n");
    crate::keybindings::press(cx, "cmd-s");
    cx.run_until_parked();
    assert_eq!(disk("a.sql"), "select 2;\n");
    ws.update(cx, |ws, _| ws.settings.format_on_save = true);

    // A kind of file nothing formats is just saved, with nothing to say about it.
    ws.update(cx, |ws, _| ws.message = None);
    let ed = open(cx, "notes.txt");
    ed.update(cx, |e, cx| e.apply_format("a   b\n", cx));
    autosaved(cx);
    assert_eq!(disk("notes.txt"), "a   b\n");
    assert!(ws.read_with(cx, |ws, _| ws.message.is_none()));

    // One that can't be formatted is saved all the same, and ⌘S says why.
    let ed = open(cx, "a.sql");
    ed.update(cx, |e, cx| e.apply_format("<<<<<<< ours\nselect 1;\n=======\nselect 2;\n>>>>>>> theirs\n", cx));
    crate::keybindings::press(cx, "cmd-s");
    cx.run_until_parked();
    assert!(disk("a.sql").starts_with("<<<<<<< ours\nselect 1;"));
    assert!(ws.read_with(cx, |ws, _| ws.message.as_ref().is_some_and(|m| m.0.contains("not formatted. Resolve the merge conflicts first"))));
}

#[gpui::test]
fn a_sqlite_file_opens_as_its_database_not_as_text(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let db = rusqlite::Connection::open(dir.join("shelf.db")).unwrap();
        db.execute_batch("create table shelf_books(id integer primary key, title text);").unwrap();
        std::fs::write(dir.join("notes.db"), "just some notes, not a database\n").unwrap();
    });
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let state = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| (ws.side, ws.tabs.len()));
    ws.update(cx, |ws, _| ws.side = Side::Files);
    // Only looked at: the explorer stays, nothing opens.
    ws.update_in(cx, |ws, w, cx| ws.handle_request(&crate::request::Request::ShowFile(root.join("shelf.db")), w, cx));
    cx.run_until_parked();
    assert_eq!(state(cx), (Side::Files, 0));
    assert!(ws.read_with(cx, |ws, _| ws.message.as_ref().is_some_and(|m| m.0.starts_with("shelf.db is a database"))));
    // Opened: connected, its tables in the Data view, no tab of text.
    ws.update_in(cx, |ws, w, cx| ws.open_file(root.join("shelf.db"), None, false, w, cx));
    assert_eq!(state(cx), (Side::Databases, 0));
    wait_for(cx, "its table in the Data view", |cx| {
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        cx.debug_bounds("db-node-shelf_books").is_some()
    });
    // A .db that isn't one is a file like any other.
    ws.update_in(cx, |ws, w, cx| ws.open_file(root.join("notes.db"), None, false, w, cx));
    assert_eq!(state(cx).1, 1);
}

#[gpui::test]
fn usages_fill_their_tab_stay_and_open_what_is_picked(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        std::fs::write(dir.join("money.ts"), "export function format(n: number) {\n  return n;\n}\n").unwrap();
        std::fs::write(dir.join("shop.ts"), "import { format } from './money';\n\nformat(1);\nany.format(2);\n").unwrap();
    });
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("side-tab-usages").is_none(), "no tab until something is looked for");
    let ed = open(&ws, "money.ts", cx);
    let wait = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        ws.read_with(cx, |ws, cx| ws.usages.read(cx).shown())
    };
    // F12 on the definition itself: there's nowhere to go, so it's where it's used.
    ed.update_in(cx, |e, w, cx| {
        w.focus(&e.focus_target(cx), cx);
        e.go_to(0, 18, cx);
    });
    crate::keybindings::press(cx, "f12");
    let (summary, rows) = wait(cx);
    assert_eq!(summary, "1 use, 1 import in 1 file");
    assert_eq!(rows, ["Used", "shop.ts", "3: format(1);", "Imported or declared", "shop.ts", "1: import { format } from './money';"]);
    assert!(ws.read_with(cx, |ws, _| ws.side == Side::Usages && ws.side_visible));
    assert!(cx.debug_bounds("side-tab-usages").is_some());
    // Down to the first use, Enter opens it with the name selected; the list stays.
    crate::keybindings::press(cx, "down down down enter");
    cx.run_until_parked();
    let at = ws.read_with(cx, |ws, cx| {
        let e = ws.active_editor().unwrap();
        let e = e.read(cx);
        (e.path.clone().unwrap().file_name().unwrap().to_string_lossy().to_string(), e.cursor_rc().0)
    });
    assert_eq!(at, ("shop.ts".to_string(), 2));
    assert_eq!(wait(cx).1.len(), 6);
    // Lines typed and not saved count when it's asked again, here from a use with ⇧F12.
    let shop = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    shop.update_in(cx, |e, w, cx| {
        e.go_to(4, 0, cx);
        w.focus(&e.focus_target(cx), cx);
    });
    cx.simulate_input("format(3);");
    shop.update(cx, |e, cx| e.go_to(2, 1, cx));
    crate::keybindings::press(cx, "shift-f12");
    let (summary, rows) = wait(cx);
    assert!(rows.contains(&"5: format(3);".to_string()), "{summary} {rows:?}");
    // Folding a file, and Refresh keeping it so.
    let file = cx.debug_bounds("usage-1").unwrap().center();
    cx.simulate_click(file, gpui::Modifiers::none());
    assert_eq!(wait(cx).1.len(), 5);
    let refresh = cx.debug_bounds("usages-refresh").unwrap().center();
    cx.simulate_click(refresh, gpui::Modifiers::none());
    let (summary, rows) = wait(cx);
    assert_eq!((summary.as_str(), rows.len()), ("2 uses, 1 import in 1 file", 5));
    // The command does the same.
    ws.update_in(cx, |ws, w, cx| ws.run_command("usages", w, cx));
    assert_eq!(wait(cx).1.len(), 5);
}

/// A terminal in front with a real shell, and a wait for something on its screen.
fn terminal_showing(ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) -> gpui::Entity<crate::terminal::TerminalView> {
    crate::keybindings::press(cx, "cmd-t");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| match ws.active.map(|a| &ws.tabs[a].kind) {
        Some(TabKind::Terminal(t)) => t.clone(),
        _ => panic!("a terminal in front"),
    })
}

fn shown_within(term: &gpui::Entity<crate::terminal::TerminalView>, what: &str, cx: &mut VisualTestContext) -> bool {
    for _ in 0..100 {
        if term.read_with(cx, |t, _| t.screen_text().contains(what)) {
            cx.update(|w, _| w.refresh());
            cx.run_until_parked();
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

#[gpui::test]
fn cmd_a_selects_the_whole_terminal(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    let term = terminal_showing(&ws, cx);
    // More than a screen: the history counts.
    term.read_with(cx, |t, _| t.run_sh("for i in $(seq 1 200); do echo line-$i-; done; echo the-$((1+1))nd-end"));
    assert!(shown_within(&term, "the-2nd-end", cx));
    crate::keybindings::press(cx, "cmd-a cmd-c");
    let text = cx.read_from_clipboard().and_then(|c| c.text()).expect("copied");
    assert!(text.contains("line-1-") && text.contains("line-200-") && text.contains("the-2nd-end"), "{} characters", text.len());
    assert!(!text.ends_with("\n\n"), "without the empty lines under it");
}

#[gpui::test]
fn a_drag_goes_to_a_program_that_asks_for_every_movement(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    let term = terminal_showing(&ws, cx);
    // As Claude Code asks: clicks, drags, then all movement (which the engine keeps alone). What it
    // is sent shows on the screen, echoed.
    let program = if cfg!(windows) {
        crate::terminal::windows_program(
            r#"[Console]::Write("${e}[2J${e}[H${e}[?1000h${e}[?1002h${e}[?1003h${e}[?1006hready")
$in = [Console]::OpenStandardInput(); $b = New-Object byte[] 256
while (($n = $in.Read($b, 0, 256)) -gt 0) { [Console]::Write([Text.Encoding]::ASCII.GetString($b, 0, $n).Replace("$e", "^[")) }"#,
        )
    } else {
        "clear; printf '\\033[?1000h\\033[?1002h\\033[?1003h\\033[?1006hrea''dy'; cat -v".to_string()
    };
    term.read_with(cx, |t, _| t.run(&program));
    assert!(shown_within(&term, "ready", cx));
    let (a, b) = term.read_with(cx, |t, _| (t.cell_center(4, 3), t.cell_center(9, 5)));
    let none = gpui::Modifiers::none();
    cx.simulate_mouse_down(a, gpui::MouseButton::Left, none);
    cx.simulate_mouse_move(b, gpui::MouseButton::Left, none);
    cx.simulate_mouse_up(b, gpui::MouseButton::Left, none);
    assert!(shown_within(&term, "[<0;5;4M", cx), "pressed: {}", term.read_with(cx, |t, _| t.screen_text()));
    assert!(shown_within(&term, "[<32;10;6M", cx), "dragged: {}", term.read_with(cx, |t, _| t.screen_text()));
    assert!(shown_within(&term, "[<0;10;6m", cx), "let go");
    // With ⇧ the text is selected here, and the program hears nothing of it.
    let shift = gpui::Modifiers::shift();
    let (a, b) = term.read_with(cx, |t, _| (t.cell_center(0, 0), t.cell_center(4, 0)));
    cx.simulate_mouse_down(a, gpui::MouseButton::Left, shift);
    cx.simulate_mouse_move(b, gpui::MouseButton::Left, shift);
    cx.simulate_mouse_up(b, gpui::MouseButton::Left, shift);
    crate::keybindings::press(cx, "cmd-c");
    let first: String = term.read_with(cx, |t, _| t.screen_text()).chars().take(5).collect();
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(first));
    assert!(!term.read_with(cx, |t, _| t.screen_text().contains("[<0;1;1M")));
}
