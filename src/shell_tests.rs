//! The window shell from the UI: title bar, breadcrumb, start screens, zen mode, the ⌘K hints
//! and narrow windows, on real temporary repositories.

use super::super::ui_tests::setup_with;
use super::super::ws_chrome::Mode;
use super::super::{CmdMode, Side, TabKind, Workspace};
use gpui::{Entity, Modifiers, ParentElement, Styled, TestAppContext, VisualTestContext};
use std::path::Path;

fn sh(dir: &Path, cmd: &str) {
    std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
}

/// A repository with two committed files, `src/a/b.rs` modified afterwards.
fn repo(dir: &Path) {
    sh(dir, "git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
    sh(dir, "mkdir -p src/a && echo 'fn main() {}' > src/a/b.rs && printf '# Title\\n' > notes.md && git add . && git commit -qm init && echo '// more' >> src/a/b.rs");
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

fn at(cx: &mut VisualTestContext, s: &str) -> gpui::Point<gpui::Pixels> {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.debug_bounds(sel(s)).unwrap_or_else(|| panic!("{s} is on screen")).center()
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let p = at(cx, s);
    cx.simulate_click(p, Modifiers::none());
    cx.run_until_parked();
}

fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.debug_bounds(sel(s)).is_some()
}

fn open(ws: &Entity<Workspace>, cx: &mut VisualTestContext, rel: &str) {
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join(rel), None, false, window, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn title_bar_opens_the_command_line_and_toggles_panels(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    assert!(shown(cx, "toolbar"));
    click(cx, "title-cmd");
    assert!(ws.read_with(cx, |ws, _| ws.cmd_mode == Some(CmdMode::Files)));
    // A ":" at the start makes it the command line.
    ws.update(cx, |ws, cx| ws.cmd.update(cx, |c, cx| c.set_text(":zen", cx)));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.cmd_mode == Some(CmdMode::Command)));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.cmd.read(cx).text()), "zen");
    ws.update_in(cx, |ws, window, cx| ws.cancel_cmd(window, cx));

    let side = ws.read_with(cx, |ws, _| ws.side_visible);
    click(cx, "title-sidebar");
    assert_eq!(ws.read_with(cx, |ws, _| ws.side_visible), !side);
    let out = ws.read_with(cx, |ws, _| ws.output_visible);
    click(cx, "title-panel");
    assert_eq!(ws.read_with(cx, |ws, _| ws.output_visible), !out);
    click(cx, "split-r-0");
    assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2);
}

#[gpui::test]
fn project_switcher_lists_recent_folders_and_closes_on_an_outside_click(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    // Not under the temp folder, which the lists leave out.
    let recent = Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
    ws.update(cx, |ws, _| ws.settings.recent_folders = vec![recent]);
    cx.run_until_parked();
    assert!(!shown(cx, "project-menu"));
    let pane = cx.debug_bounds("start-screen-0").unwrap();
    click(cx, "title-project");
    for id in ["project-menu", "project-recent-0", "project-open", "project-new-window"] {
        assert!(shown(cx, id), "{id}");
    }
    // It floats under its button: nothing in the window moves or shrinks for it.
    assert_eq!(cx.debug_bounds("start-screen-0").unwrap(), pane);
    let title = cx.debug_bounds("title-project").unwrap();
    assert!(cx.debug_bounds("project-menu").unwrap().top() < title.bottom() + gpui::px(60.));
    // Clicking the button again closes it (the press is not an outside click that reopens it).
    click(cx, "title-project");
    assert!(!shown(cx, "project-menu"));
    click(cx, "title-project");
    let pane = at(cx, "start-screen-0");
    cx.simulate_click(pane + gpui::point(gpui::px(0.), gpui::px(-200.)), Modifiers::none());
    cx.run_until_parked();
    assert!(!shown(cx, "project-menu"), "an outside click closes it");
}

#[gpui::test]
fn breadcrumb_shows_the_path_and_the_files_actions(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    assert!(!shown(cx, "crumb-0"), "nothing open: no breadcrumb");
    open(&ws, cx, "src/a/b.rs");
    assert!(shown(cx, "crumb-0") && shown(cx, "crumb-symbol-0"), "the path, and the slot for the symbol");
    assert!(!shown(cx, "view-preview-0"), "no preview for Rust");

    // Changed against the index: Changes opens the diff.
    click(cx, "crumb-changes-0");
    assert!(ws.read_with(cx, |ws, _| matches!(ws.tabs[ws.active.unwrap()].kind, TabKind::DiffEdit(_) | TabKind::Diff(_))));
    open(&ws, cx, "src/a/b.rs");

    click(cx, "crumb-blame-0");
    assert!(ws.read_with(cx, |ws, cx| ws.active_editor().unwrap().read(cx).blame_gutter));
    // The choice is remembered across windows: put it back for the other tests.
    click(cx, "crumb-blame-0");
    assert!(!ws.read_with(cx, |ws, cx| ws.active_editor().unwrap().read(cx).blame_gutter));
    click(cx, "crumb-find-0");
    assert!(ws.read_with(cx, |ws, _| ws.find_on.is_some()));
    click(cx, "crumb-history-0");
    assert!(ws.read_with(cx, |ws, _| ws.side == Side::History), "a file's history is History, filtered to it");

    // An unchanged Markdown file: no Changes, but a preview.
    open(&ws, cx, "notes.md");
    assert!(!shown(cx, "crumb-changes-0") && shown(cx, "view-preview-0"));
    click(cx, "view-preview-0");
    assert!(ws.read_with(cx, |ws, _| matches!(ws.tabs[ws.active.unwrap()].kind, TabKind::Preview(_))));
    assert!(!shown(cx, "crumb-0"), "a preview has no breadcrumb");
    // The switch stays on the preview, and takes it back to the text.
    click(cx, "view-code-0");
    assert!(ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone()).is_some_and(|p| p.ends_with("notes.md"))));
    click(cx, "view-beside-0");
    assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2, "the preview opens in a split beside");
    assert!(ws.read_with(cx, |ws, cx| ws.active_editor().is_some_and(|e| e.read(cx).path.as_ref().is_some_and(|p| p.ends_with("notes.md")))), "typing stays in the text");
}

#[gpui::test]
fn empty_pane_and_split_say_what_to_do_next(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    assert!(shown(cx, "start-screen-0"));
    click(cx, "start-split-0");
    let panes: Vec<usize> = ws.read_with(cx, |ws, _| ws.panes.iter().map(|p| p.id).collect());
    assert_eq!(panes.len(), 2);
    for id in &panes {
        assert!(shown(cx, &format!("start-screen-{id}")), "an empty split offers the same ways to start");
    }
    click(cx, &format!("start-file-{}", panes[1]));
    assert!(ws.read_with(cx, |ws, _| ws.cmd_mode == Some(CmdMode::Files) && ws.focused_pane == panes[1]));
}

#[gpui::test]
fn search_and_source_control_say_so_when_empty(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        repo(dir);
        sh(dir, "git checkout -q -- src/a/b.rs");
    });
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.search_all(&super::super::SearchAll, window, cx));
    assert!(shown(cx, "search-empty"), "before a search: what to type");
    ws.update(cx, |ws, cx| {
        ws.search.update(cx, |s, cx| {
            s.set_query("zzzz-not-there", cx);
        })
    });
    for _ in 0..20 {
        cx.executor().advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert!(shown(cx, "search-empty"), "no results: what to try");

    ws.update_in(cx, |ws, window, cx| ws.show_git(&super::super::ShowGit, window, cx));
    cx.run_until_parked();
    assert!(shown(cx, "git-clean"), "a clean tree says nothing is to be committed");
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("new.txt"), "x").unwrap();
    ws.update(cx, |ws, cx| ws.repo.update(cx, |r, cx| r.refresh_all(cx)));
    for _ in 0..20 {
        cx.executor().advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert!(!shown(cx, "git-clean"));
}

#[gpui::test]
fn zen_mode_leaves_only_the_editor_and_esc_brings_it_back(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    open(&ws, cx, "src/a/b.rs");
    for id in ["toolbar", "act-files", "side-panel", "title-project"] {
        assert!(shown(cx, id), "{id} before");
    }
    cx.simulate_keystrokes("cmd-k z");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.shell.zen));
    for id in ["toolbar", "act-files", "side-panel", "title-project"] {
        assert!(!shown(cx, id), "{id} hidden");
    }
    assert!(shown(cx, "modeline-0") && shown(cx, "zen-note"), "the editor's mode line stays, and a note says how to leave");
    // Esc in the editor leaves it.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.shell.zen));
    assert!(shown(cx, "toolbar") && shown(cx, "act-files"));

    // With the keyboard somewhere else, Esc still does; and the :zen command is the same switch.
    ws.update_in(cx, |ws, window, cx| ws.run_command("zen", window, cx));
    assert!(ws.read_with(cx, |ws, _| ws.shell.zen));
    ws.update_in(cx, |ws, window, cx| window.focus(&ws.focus, cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.shell.zen));
    cx.simulate_keystrokes("cmd-k z cmd-k z");
    assert!(!ws.read_with(cx, |ws, _| ws.shell.zen), "the same keys bring it back");
}

#[gpui::test]
fn cmd_k_lists_what_can_follow_and_stops_when_done(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    open(&ws, cx, "src/a/b.rs");
    cx.simulate_keystrokes("cmd-k");
    cx.run_until_parked();
    assert!(!shown(cx, "chord-hints"), "a quick chord stays quiet");
    cx.executor().advance_clock(std::time::Duration::from_millis(600));
    cx.run_until_parked();
    assert!(shown(cx, "chord-hints"));
    // Read from the real bindings.
    let rows = cx.update(|window, _| crate::keybindings::follow_ups(window));
    assert!(rows.iter().any(|(k, d)| k == "Z" && d.contains("Zen")), "{rows:?}");
    assert!(rows.iter().any(|(k, _)| k == "V"), "{rows:?}");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown(cx, "chord-hints"), "cancelled");
    cx.simulate_keystrokes("cmd-k");
    cx.executor().advance_clock(std::time::Duration::from_millis(600));
    cx.run_until_parked();
    assert!(shown(cx, "chord-hints"));
    cx.simulate_keystrokes("z");
    cx.run_until_parked();
    assert!(!shown(cx, "chord-hints"), "completed");
    assert!(ws.read_with(cx, |ws, _| ws.shell.zen));
}

#[gpui::test]
fn narrow_window_lays_the_sidebar_over_the_editor_and_stacks_splits(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    open(&ws, cx, "src/a/b.rs");
    ws.update(cx, |ws, _| ws.side_visible = true);
    cx.simulate_resize(gpui::size(gpui::px(1100.), gpui::px(700.)));
    cx.run_until_parked();
    let (side, pane) = (cx.debug_bounds("side-panel").unwrap(), ws.read_with(cx, |ws, _| ws.pane_bounds.borrow()[&0]));
    assert!(pane.left() >= side.right(), "wide: beside the editor");

    // Half a laptop screen: still beside it.
    cx.simulate_resize(gpui::size(gpui::px(800.), gpui::px(700.)));
    cx.run_until_parked();
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let (side, pane) = (cx.debug_bounds("side-panel").unwrap(), ws.read_with(cx, |ws, _| ws.pane_bounds.borrow()[&0]));
    assert!(pane.left() >= side.right(), "half a screen: beside the editor");
    cx.simulate_resize(gpui::size(gpui::px(560.), gpui::px(700.)));
    cx.run_until_parked();
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let (side, pane) = (cx.debug_bounds("side-panel").unwrap(), ws.read_with(cx, |ws, _| ws.pane_bounds.borrow()[&0]));
    assert!(pane.left() < side.right() && side.right() <= gpui::px(560.), "narrow: over the editor, inside the window");
    // A click outside closes it.
    cx.simulate_click(gpui::point(gpui::px(540.), gpui::px(300.)), Modifiers::none());
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.side_visible));

    // Splits stack when narrower still.
    cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(700.)));
    click(cx, "split-r-0");
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let sides = ws.read_with(cx, |ws, _| ws.pane_bounds.borrow().values().copied().collect::<Vec<_>>());
    assert_eq!(sides.len(), 2);
    assert!(sides[0].top() == sides[1].top(), "side by side while there is room");
    cx.simulate_resize(gpui::size(gpui::px(520.), gpui::px(700.)));
    cx.run_until_parked();
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let b = ws.read_with(cx, |ws, _| ws.pane_bounds.borrow().values().copied().collect::<Vec<_>>());
    assert!((b[0].left() - b[1].left()).abs() < gpui::px(1.) && (b[0].top() - b[1].top()).abs() > gpui::px(50.), "stacked: {b:?}");
}

#[gpui::test]
fn window_color_is_picked_in_the_switcher_typed_as_hex_and_kept_with_the_project(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    click(cx, "title-project");
    assert!(shown(cx, "window-color-none") && shown(cx, "window-color-other"));
    click(cx, "window-color-teal");
    assert_eq!(ws.read_with(cx, |ws, _| ws.shell.color), Some(0x3f8f8a));
    assert_ne!(ws.read_with(cx, |ws, _| ws.chrome_bg()), crate::theme::bg_side(), "the title and status bars take the tint");
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    assert_eq!(crate::session::load(&root).and_then(|s| s.window_color), Some(0x3f8f8a), "saved with the project");
    // Custom… opens a hex field in the menu: the bars follow it, Esc puts the old color back.
    let input = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.shell.color_input.as_ref().map(|(i, _, _)| i.clone())).expect("the hex field is open");
    let emit = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, ev: crate::editor::EditorEvent| {
        let i = input(ws, cx);
        i.update(cx, |_, cx| cx.emit(ev));
        cx.run_until_parked();
    };
    click(cx, "window-color-other");
    assert!(shown(cx, "window-color-input"));
    assert_eq!(input(&ws, cx).read_with(cx, |e, _| e.text()), "#3f8f8a");
    input(&ws, cx).update(cx, |e, cx| e.set_text("#123456", cx));
    emit(&ws, cx, crate::editor::EditorEvent::Changed);
    assert_eq!(ws.read_with(cx, |ws, _| ws.shell.color), Some(0x123456), "the bars preview it while typing");
    emit(&ws, cx, crate::editor::EditorEvent::Cancel);
    assert_eq!(ws.read_with(cx, |ws, _| ws.shell.color), Some(0x3f8f8a), "Esc puts the old color back");
    click(cx, "title-project");
    click(cx, "window-color-other");
    input(&ws, cx).update(cx, |e, cx| e.set_text("#a1b2c3", cx));
    emit(&ws, cx, crate::editor::EditorEvent::Submit);
    assert_eq!(ws.read_with(cx, |ws, _| ws.shell.color), Some(0xa1b2c3));
    assert!(ws.read_with(cx, |ws, _| ws.shell.color_input.is_none()), "Enter keeps it and closes the field");
    assert_eq!(crate::session::load(&root).and_then(|s| s.window_color), Some(0xa1b2c3));
    click(cx, "title-project");
    assert!(shown(cx, "window-color-custom"), "a custom color gets its own swatch");
    ws.update_in(cx, |ws, window, cx| ws.run_command("window-color nope", window, cx));
    assert_eq!(ws.read_with(cx, |ws, _| ws.shell.color), Some(0xa1b2c3), "a bad color changes nothing");
    ws.update_in(cx, |ws, window, cx| ws.run_command("window-color off", window, cx));
    assert_eq!(ws.read_with(cx, |ws, _| ws.shell.color), None);
}

#[gpui::test]
fn each_mode_comes_back_to_its_own_tab_or_its_home(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    let go = |cx: &mut VisualTestContext, m: Mode| {
        ws.update_in(cx, |ws, w, cx| ws.set_mode(m, w, cx));
        cx.run_until_parked();
    };
    let in_front = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active.map(|a| ws.tab_title(&ws.tabs[a], cx).0));
    open(&ws, cx, "notes.md");
    go(cx, Mode::Data);
    assert!(shown(cx, "home-data"));
    assert_eq!(in_front(cx), None);
    go(cx, Mode::Api);
    assert!(shown(cx, "home-api"));
    // Review has a change waiting: straight to its diff, in a tab of its own.
    go(cx, Mode::Review);
    assert!(ws.read_with(cx, |ws, _| ws.active.is_some_and(|a| Workspace::tab_mode(&ws.tabs[a].kind) == Mode::Review)));
    go(cx, Mode::Code);
    assert_eq!(in_front(cx).as_deref(), Some("notes.md"));
    go(cx, Mode::Review);
    assert!(ws.read_with(cx, |ws, _| ws.active.is_some_and(|a| Workspace::tab_mode(&ws.tabs[a].kind) == Mode::Review)));
}

#[gpui::test]
fn the_palette_finds_more_than_files(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    let found = |cx: &mut VisualTestContext, q: &str| ws.read_with(cx, |ws, cx| ws.file_items(q, cx).into_iter().map(|i| (i.group, i.label)).collect::<Vec<_>>());
    let has = |rows: &[(&str, String)], group: &str, label: &str| rows.iter().any(|(g, l)| *g == group && l.contains(label));
    let start = found(cx, "");
    assert!(has(&start, "Documents, newest first", "notes.md"), "{start:?}");
    assert!(start.iter().any(|(_, l)| l.contains("Data")), "the modes are offered: {start:?}");
    let files = found(cx, "notes");
    assert_eq!((files[0].0, files[0].1.as_str()), ("Files", "notes.md"));
    let commands = found(cx, ">split");
    assert!(!commands.is_empty() && commands.iter().all(|(g, _)| *g == "Commands"), "{commands:?}");
    assert!(has(&found(cx, "light"), "Themes", "Light"));
}

#[gpui::test]
fn the_start_screen_offers_the_documents(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    click(cx, "start-doc-0-0");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.active.map(|a| ws.tab_title(&ws.tabs[a], cx).0)).as_deref(), Some("notes.md"));
}

#[gpui::test]
fn every_code_field_takes_the_code_size_of_settings(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    let heights = |cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, _, cx| {
            cx.notify();
            ws.active_editor().map(|e| e.read(cx).text_px())
        })
    };
    open(&ws, cx, "src/a/b.rs");
    let before = heights(cx).unwrap();
    crate::ui::set_code_size(20.);
    assert!(heights(cx).unwrap() > before);
    crate::ui::set_code_size(12.);
}

#[gpui::test]
fn short_text_stays_in_view_in_a_narrow_field(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    let cmd = ws.read_with(cx, |ws, _| ws.cmd.clone());
    cmd.update(cx, |e, cx| e.set_text("page", cx));
    let window = cx.add_empty_window();
    for w in [10., 100.] {
        let cmd = cmd.clone();
        window.draw(gpui::point(gpui::px(0.), gpui::px(0.)), gpui::size(gpui::px(w), gpui::px(30.)), move |_, _| gpui::div().w(gpui::px(w)).h(gpui::px(30.)).child(cmd));
    }
    assert_eq!(cmd.read_with(window, |e, _| e.drawn_width().1), 0.);
}

#[gpui::test]
fn code_on_a_preview_tab_switches_that_tab_instead_of_opening_another(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    let tabs = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.tabs.len());
    let is_notes_text = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone()).is_some_and(|p| p.ends_with("notes.md")));
    // A preview with no text open (like one restored from the last session): it becomes the text.
    let path = ws.read_with(cx, |ws, cx| ws.root(cx)).join("notes.md");
    ws.update_in(cx, |ws, window, cx| ws.open_preview(path.clone(), None, false, false, window, cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| matches!(ws.tabs[ws.active.unwrap()].kind, TabKind::Preview(_))));
    let before = tabs(&ws, cx);
    click(cx, "view-code-0");
    assert_eq!(tabs(&ws, cx), before, "the preview tab turned into the text, no second tab");
    assert!(is_notes_text(&ws, cx));
    assert!(!ws.read_with(cx, |ws, _| ws.tabs.iter().any(|t| matches!(t.kind, TabKind::Preview(_)))));

    // Text and its preview both open: Code goes back to the text that is there.
    click(cx, "view-preview-0");
    assert_eq!(tabs(&ws, cx), before + 1);
    click(cx, "view-code-0");
    assert_eq!(tabs(&ws, cx), before + 1, "the open text is switched to");
    assert!(is_notes_text(&ws, cx));
}

#[gpui::test]
fn reviews_actions_stay_within_reach_when_a_tab_is_open(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    open(&ws, cx, "notes.md");
    ws.update(cx, |ws, cx| {
        ws.side = Side::Git;
        ws.side_visible = true;
        cx.notify();
    });
    assert!(!shown(cx, "home-review"), "a tab covers the start page");
    assert!(!shown(cx, "side-files"), "Review shows the changes, not the files too");
    click(cx, "review-base");
    assert!(shown(cx, "review-work") && shown(cx, "review-other-base"));
    click(cx, "review-next");
    assert!(ws.read_with(cx, |ws, _| ws.active.is_some_and(|a| Workspace::tab_mode(&ws.tabs[a].kind) == Mode::Review)), "the change opened");
    click(cx, "review-base");
    click(cx, "review-compare");
    assert!(ws.read_with(cx, |ws, cx| ws.cmd_mode == Some(CmdMode::Command) && ws.cmd.read(cx).text().contains("compare ")));
}
