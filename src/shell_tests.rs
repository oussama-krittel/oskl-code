//! The window shell from the UI: title bar, breadcrumb, start screens, zen mode, the ⌘K hints
//! and narrow windows, on real temporary repositories.

use super::super::ui_tests::setup_with;
use super::super::{CmdMode, Side, TabKind, Workspace};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use std::path::Path;

fn sh(dir: &Path, cmd: &str) {
    crate::tools::quick("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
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
    assert!(shown(cx, "title-bar"));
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
    click(cx, "title-split");
    assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2);
}

#[gpui::test]
fn project_switcher_lists_recent_folders_and_closes_on_an_outside_click(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    // Not under the temp folder, which the lists leave out.
    let recent = crate::tools::project();
    ws.update(cx, |ws, _| ws.settings.recent_folders = vec![recent]);
    cx.run_until_parked();
    assert!(!shown(cx, "project-menu"));
    click(cx, "title-project");
    for id in ["project-menu", "project-recent-0", "project-open", "project-new-window"] {
        assert!(shown(cx, id), "{id}");
    }
    // Clicking the button again closes it (the press is not an outside click that reopens it).
    click(cx, "title-project");
    assert!(!shown(cx, "project-menu"));
    click(cx, "title-project");
    let pane = at(cx, "start-screen-0");
    cx.simulate_click(pane + gpui::point(gpui::px(0.), gpui::px(-200.)), Modifiers::none());
    cx.run_until_parked();
    assert!(!shown(cx, "project-menu"), "an outside click closes it");
}

/// The whole way, from the click: the window shows the project picked.
#[gpui::test]
fn a_recent_project_clicked_in_the_menu_opens_in_the_window(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    // Not under the temp folder, which the lists leave out.
    let recent = crate::tools::project();
    ws.update(cx, |ws, _| ws.settings.recent_folders = vec![recent.clone()]);
    open_project_menu(cx);
    click(cx, "project-recent-0");
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1, "the same window");
    let now = cx.update(|window, _| window.root::<Workspace>()).flatten().expect("a workspace in the window");
    assert_eq!(now.read_with(cx, |ws, cx| ws.root(cx)), crate::system::canonical(&recent).unwrap());
}

#[gpui::test]
fn breadcrumb_shows_the_path_and_the_files_actions(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    cx.run_until_parked();
    assert!(!shown(cx, "crumb-0"), "nothing open: no breadcrumb");
    open(&ws, cx, "src/a/b.rs");
    assert!(shown(cx, "crumb-0") && shown(cx, "crumb-symbol-0"), "the path, and the slot for the symbol");
    assert!(!shown(cx, "crumb-preview-0"), "no preview for Rust");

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
    assert!(ws.read_with(cx, |ws, _| ws.side == Side::Git));

    // An unchanged Markdown file: no Changes, but a preview.
    open(&ws, cx, "notes.md");
    // Its switch, not the eye: Preview shows the page in place.
    assert!(!shown(cx, "crumb-changes-0") && !shown(cx, "crumb-preview-0") && shown(cx, "md-mode-preview-0"));
    click(cx, "md-mode-preview-0");
    assert!(ws.read_with(cx, |ws, _| matches!(ws.tabs[ws.active.unwrap()].kind, TabKind::Preview(_))));
    // A rendered Markdown page has its bar: the switch, whose Code goes back to the text.
    assert!(shown(cx, "crumb-0") && shown(cx, "md-mode-code-0") && !shown(cx, "crumb-blame-0"));
    click(cx, "md-mode-code-0");
    assert!(ws.read_with(cx, |ws, _| matches!(ws.tabs[ws.active.unwrap()].kind, TabKind::Editor(_))));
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
    for id in ["title-bar", "act-files", "side-panel", "status-branch"] {
        assert!(shown(cx, id), "{id} before");
    }
    crate::keybindings::press(cx, "cmd-k z");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.shell.zen));
    for id in ["title-bar", "act-files", "side-panel", "status-branch"] {
        assert!(!shown(cx, id), "{id} hidden");
    }
    assert!(shown(cx, "tab-row-0") && shown(cx, "zen-note"), "the editor's tabs stay, and a note says how to leave");
    // Esc in the editor leaves it.
    crate::keybindings::press(cx, "escape");
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.shell.zen));
    assert!(shown(cx, "title-bar") && shown(cx, "act-files"));

    // With the keyboard somewhere else, Esc still does; and the :zen command is the same switch.
    ws.update_in(cx, |ws, window, cx| ws.run_command("zen", window, cx));
    assert!(ws.read_with(cx, |ws, _| ws.shell.zen));
    ws.update_in(cx, |ws, window, cx| window.focus(&ws.focus, cx));
    crate::keybindings::press(cx, "escape");
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.shell.zen));
    crate::keybindings::press(cx, "cmd-k z cmd-k z");
    assert!(!ws.read_with(cx, |ws, _| ws.shell.zen), "the same keys bring it back");
}

#[gpui::test]
fn cmd_k_lists_what_can_follow_and_stops_when_done(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    open(&ws, cx, "src/a/b.rs");
    crate::keybindings::press(cx, "cmd-k");
    cx.run_until_parked();
    assert!(!shown(cx, "chord-hints"), "a quick chord stays quiet");
    cx.executor().advance_clock(std::time::Duration::from_millis(600));
    cx.run_until_parked();
    assert!(shown(cx, "chord-hints"));
    // Read from the real bindings.
    let rows = cx.update(|window, _| crate::keybindings::follow_ups(window));
    assert!(rows.iter().any(|(k, d)| k == "Z" && d.contains("Zen")), "{rows:?}");
    assert!(rows.iter().any(|(k, _)| k == "V"), "{rows:?}");
    crate::keybindings::press(cx, "escape");
    cx.run_until_parked();
    assert!(!shown(cx, "chord-hints"), "cancelled");
    crate::keybindings::press(cx, "cmd-k");
    cx.executor().advance_clock(std::time::Duration::from_millis(600));
    cx.run_until_parked();
    assert!(shown(cx, "chord-hints"));
    crate::keybindings::press(cx, "z");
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

    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(700.)));
    cx.run_until_parked();
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let (side, pane) = (cx.debug_bounds("side-panel").unwrap(), ws.read_with(cx, |ws, _| ws.pane_bounds.borrow()[&0]));
    assert!(pane.left() < side.right() && side.right() <= gpui::px(700.), "narrow: over the editor, inside the window");
    // A click outside closes it.
    cx.simulate_click(gpui::point(gpui::px(650.), gpui::px(300.)), Modifiers::none());
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.side_visible));

    // Splits stack when narrower still.
    cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(700.)));
    click(cx, "title-split");
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let sides = ws.read_with(cx, |ws, _| ws.pane_bounds.borrow().values().copied().collect::<Vec<_>>());
    assert_eq!(sides.len(), 2);
    assert!(sides[0].top() == sides[1].top(), "side by side while there is room");
    cx.simulate_resize(gpui::size(gpui::px(620.), gpui::px(700.)));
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
    open_project_menu(cx);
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
    open_project_menu(cx);
    click(cx, "window-color-other");
    input(&ws, cx).update(cx, |e, cx| e.set_text("#a1b2c3", cx));
    emit(&ws, cx, crate::editor::EditorEvent::Submit);
    assert_eq!(ws.read_with(cx, |ws, _| ws.shell.color), Some(0xa1b2c3));
    assert!(ws.read_with(cx, |ws, _| ws.shell.color_input.is_none()), "Enter keeps it and closes the field");
    assert_eq!(crate::session::load(&root).and_then(|s| s.window_color), Some(0xa1b2c3));
    open_project_menu(cx);
    assert!(shown(cx, "window-color-custom"), "a custom color gets its own swatch");
    ws.update_in(cx, |ws, window, cx| ws.run_command("window-color nope", window, cx));
    assert_eq!(ws.read_with(cx, |ws, _| ws.shell.color), Some(0xa1b2c3), "a bad color changes nothing");
    ws.update_in(cx, |ws, window, cx| ws.run_command("window-color off", window, cx));
    assert_eq!(ws.read_with(cx, |ws, _| ws.shell.color), None);
}

#[gpui::test]
fn a_double_click_on_the_top_bar_is_the_windows_only_where_nothing_is_clicked(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    ws.update(cx, |ws, cx| {
        ws.settings.nav_top = true;
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let twice = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>| {
        ws.update(cx, |ws, _| ws.shell.bar_doubled = false);
        for n in 1..=2 {
            cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n, first_mouse: false });
            cx.simulate_event(gpui::MouseUpEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n });
        }
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| ws.shell.bar_doubled)
    };
    let (api, cmd) = (cx.debug_bounds("nav-api").unwrap(), cx.debug_bounds("title-cmd").unwrap());
    let empty = gpui::point((api.right() + cmd.left()) / 2., api.center().y);
    let project = cx.debug_bounds("title-project").unwrap();
    if !project.contains(&empty) {
        assert!(twice(cx, empty), "the empty part");
    }
    assert!(!twice(cx, cmd.center()), "the file finder");
    assert!(!twice(cx, api.center()), "a view's tab");
}

#[gpui::test]
fn a_new_version_shows_in_the_status_bar_and_can_be_skipped(cx: &mut TestAppContext) {
    use crate::update::{self, Release, State};
    let (ws, cx) = setup_with(cx, |_| {});
    let rel = Release { version: "9.9.9".into(), notes: "## New\n\n- **Faster** start".into(), page: "https://example.com".into() };
    update::set_state(State::Found(rel.clone()));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, sel: &'static str| {
        cx.run_until_parked();
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    };
    assert!(shown(cx, "status-update"));
    assert!(!shown(cx, "update-card"), "only asked for");
    click(cx, "status-update");
    assert!(shown(cx, "update-card") && shown(cx, "update-now"));
    let (card, now) = (cx.debug_bounds("update-card").unwrap(), cx.debug_bounds("update-now").unwrap());
    assert!(now.right() < card.right(), "the buttons fit in the card: {now:?} in {card:?}");
    click(cx, "update-later");
    assert!(!shown(cx, "update-card"), "later: closed, the label stays");
    assert!(shown(cx, "status-update"));
    // Nothing unsaved is lost: it asks to save first, whichever file it is.
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("a.txt"), "a\n").unwrap();
    ws.update_in(cx, |ws, w, cx| {
        ws.settings.autosave = false;
        ws.open_file(root.join("a.txt"), None, false, w, cx);
    });
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    ed.update(cx, |e, cx| e.apply_format("b\n", cx));
    click(cx, "status-update");
    click(cx, "update-now");
    assert!(ws.read_with(cx, |ws, _| ws.message.as_ref().is_some_and(|m| m.0.starts_with("Save your files first: 1 has"))));
    ed.update(cx, |e, cx| e.save(cx)).unwrap();
    // Run outside an app (as tests are), Update says where to get it instead.
    click(cx, "update-now");
    let said = ws.read_with(cx, |ws, _| ws.message.clone());
    assert!(said.as_ref().is_some_and(|m| m.0.contains("download the update from its page")), "{said:?} {:?}", crate::update::running_app());
    click(cx, "update-skip");
    assert!(!shown(cx, "status-update"), "skipped: gone");
    assert_eq!(ws.read_with(cx, |ws, _| ws.settings.skip_version.clone()), "9.9.9");
    // A later one shows again.
    update::set_state(State::Found(Release { version: "9.9.10".into(), ..rel }));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    assert!(shown(cx, "status-update"));
    update::set_state(State::Quiet);
}

#[gpui::test]
fn settings_always_show_the_version_and_the_auto_update_switch(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    crate::update::set_state(crate::update::State::Quiet);
    ws.update_in(cx, |ws, w, cx| ws.select_side(Side::Settings, w, cx));
    let click = |cx: &mut VisualTestContext, sel: &'static str| {
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "updates-off");
    assert!(!ws.read_with(cx, |ws, _| ws.settings.updates));
    click(cx, "updates-on");
    assert!(ws.read_with(cx, |ws, _| ws.settings.updates));
    assert!(shown(cx, "settings-version") && shown(cx, "update-check"), "nothing newer: still there");
}

#[gpui::test]
fn updating_asks_about_a_terminal_running_something_then_goes_on(cx: &mut TestAppContext) {
    use crate::update::{self, Release, State};
    let (ws, cx) = setup_with(cx, |_| {});
    update::TEST_APP.with(|a| *a.borrow_mut() = Some("/nowhere/OSKL Code.app".into()));
    ws.update_in(cx, |ws, w, cx| ws.new_terminal(w, cx));
    let term = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| if let TabKind::Terminal(t) = &t.kind { Some(t.clone()) } else { None })).unwrap();
    term.read_with(cx, |t, _| t.run_sh("sleep 60"));
    // (The shell runs things of its own while it starts: busy for a second on end is `sleep`.)
    let mut on_end = 0;
    for _ in 0..400 {
        cx.run_until_parked();
        on_end = if term.read_with(cx, |t, _| t.busy()) { on_end + 1 } else { 0 };
        if on_end > 20 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(term.read_with(cx, |t, _| t.busy()), "sleep is running");
    // (Not the version the test above skips: they share their settings.)
    update::set_state(State::Found(Release { version: "9.9.8".into(), notes: String::new(), page: String::new() }));
    ws.update(cx, |ws, cx| {
        ws.update_open = true;
        cx.notify();
    });
    let click = |cx: &mut VisualTestContext, sel: &'static str| {
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "update-now");
    assert!(matches!(update::state(), State::Found(_)), "asked first");
    click(cx, "dialog-button-Update Anyway");
    // It went on to the download (which tests don't do), and says so rather than going quiet.
    assert!(matches!(update::state(), State::Failed(_, e) if e == "tests download nothing"), "{:?}", update::state());
    assert!(shown(cx, "status-update"));
    update::set_state(State::Quiet);
    update::TEST_APP.with(|a| *a.borrow_mut() = None);
}

#[gpui::test]
fn picking_the_page_live_server_opens_starts_it(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        for f in ["one.html", "two.html"] {
            std::fs::write(dir.join(f), "<p>hi</p>").unwrap();
        }
    });
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    ws.update_in(cx, |ws, w, cx| ws.pick_live_entry(root.clone(), vec![root.join("one.html"), root.join("two.html")], w, cx));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let at = cx.debug_bounds("dialog-button-two.html").expect("a button for each page").center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.live.as_ref().is_some_and(|l| l.entry_url().ends_with("two.html"))));
}

#[gpui::test]
fn shortcuts_are_imported_from_a_file_after_a_look_and_can_be_undone(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    ws.update_in(cx, |ws, w, cx| ws.select_side(Side::Keys, w, cx));
    let panel = ws.read_with(cx, |ws, _| ws.keys.clone());
    let click = |cx: &mut VisualTestContext, sel: &'static str| {
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
        cx.simulate_click(at, Modifiers::none());
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
    };
    let works = |cx: &mut VisualTestContext, keys: &str| {
        crate::keybindings::press(cx, keys);
        cx.run_until_parked();
        let on = ws.read_with(cx, |ws, _| ws.overview);
        ws.update(cx, |ws, cx| {
            ws.overview = false;
            cx.notify();
        });
        cx.run_until_parked();
        on
    };
    let new_works = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "ctrl-alt-cmd-f16" } else { "ctrl-shift-f16" });
        works(cx, "")
    };
    // (A command no other test presses: they share the shortcuts' file.)
    let new = if cfg!(target_os = "macos") { "ctrl-alt-cmd-f16" } else { "ctrl-shift-f16" };
    let file = &format!(r#"{{"shortcuts": [{{"command": "global:workspace::SpaceOverview", "keys": ["{new}"]}}, {{"command": "global:none::Such", "keys": []}}]}}"#);
    panel.update(cx, |p, cx| p.review("mine.json".into(), file, cx));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    assert!(shown(cx, "keys-import") && shown(cx, "keys-import-apply"));
    assert!(!new_works(cx), "only looked at: nothing changed");
    // Cancelled, then applied.
    click(cx, "keys-import-cancel");
    assert!(!shown(cx, "keys-import"));
    panel.update(cx, |p, cx| p.review("mine.json".into(), file, cx));
    click(cx, "keys-import-apply");
    assert!(new_works(cx), "works at once");
    ws.update_in(cx, |ws, w, cx| if !(ws.side == Side::Keys && ws.side_visible) { ws.select_side(Side::Keys, w, cx) });
    click(cx, "keys-import-undo");
    assert!(!new_works(cx) && works(cx, "ctrl-cmd-o"), "as before");
    assert!(crate::keybindings::Config::before_import().is_none());
}

#[gpui::test]
fn documents_and_pictures_go_full_screen(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        repo(dir);
        std::fs::write(dir.join("dot.svg"), "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><rect width='20' height='10'/></svg>").unwrap();
        let body = "<w:document><w:body><w:p><w:r><w:t>Dear team</w:t></w:r></w:p><w:p><w:r><w:br w:type=\"page\"/></w:r><w:r><w:t>Thanks</w:t></w:r></w:p></w:body></w:document>";
        crate::office::tests::zip(&dir.join("letter.docx"), &[("word/document.xml", body)]);
    });
    open(&ws, cx, "letter.docx");
    for _ in 0..200 {
        if shown(cx, "page-0") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(shown(cx, "title-bar") && shown(cx, "page-0"));
    click(cx, "present");
    assert!(shown(cx, "present") && shown(cx, "present-note") && shown(cx, "page-0"));
    assert!(ws.read_with(cx, |ws, _| ws.shown.is_some()));
    // Only the page: the bars around it are gone, and the arrows go through its pages.
    let page = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
            TabKind::Preview(v) => v.read(cx).page_shown(cx),
            _ => panic!(),
        })
    };
    assert_eq!(page(&ws, cx), 0);
    crate::keybindings::press(cx, "right");
    assert_eq!(page(&ws, cx), 1);
    crate::keybindings::press(cx, "escape");
    assert!(shown(cx, "title-bar") && ws.read_with(cx, |ws, _| ws.shown.is_none()));
    // The keys do the same, and the keyboard is back in the document after.
    crate::keybindings::press(cx, "cmd-enter");
    assert!(ws.read_with(cx, |ws, _| ws.shown.is_some()));
    crate::keybindings::press(cx, "cmd-enter");
    assert!(ws.read_with(cx, |ws, _| ws.shown.is_none()));
    // Nothing to show: nothing happens.
    open(&ws, cx, "notes.md");
    ws.update_in(cx, |ws, window, cx| ws.run_command("fullscreen", window, cx));
    assert!(ws.read_with(cx, |ws, _| ws.shown.is_none()));
}

/// Only the project's name opens its menu: the rest of the bar over the sidebar is the window's.
/// The menu is under the name, and as wide.
#[gpui::test]
fn the_project_menu_opens_from_its_name_and_right_under_it(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, repo);
    let draw = |cx: &mut VisualTestContext| {
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update(|w, _| w.refresh());
        }
        cx.run_until_parked();
    };
    for (nav_top, over_main) in [(true, true), (true, false), (false, false)] {
        ws.update(cx, |ws, cx| {
            ws.settings.nav_top = nav_top;
            ws.settings.sidebar_right = nav_top && !over_main;
            ws.side_w = 440.;
            cx.notify();
        });
        draw(cx);
        let name = cx.debug_bounds("title-project").unwrap();
        if over_main {
            let (bar, end) = (cx.debug_bounds("side-top").unwrap(), cx.debug_bounds("title-sidebar").unwrap());
            assert!(end.left() - name.right() > gpui::px(60.), "room to take the window by: {name:?} in {bar:?}");
            let empty = gpui::point((name.right() + end.left()) / 2., bar.center().y);
            ws.update(cx, |ws, _| ws.shell.bar_doubled = false);
            for n in 1..=2 {
                cx.simulate_event(gpui::MouseDownEvent { position: empty, modifiers: Modifiers::none(), button: gpui::MouseButton::Left, click_count: n, first_mouse: false });
                cx.simulate_event(gpui::MouseUpEvent { position: empty, modifiers: Modifiers::none(), button: gpui::MouseButton::Left, click_count: n });
            }
            draw(cx);
            assert!(!shown(cx, "project-menu") && ws.read_with(cx, |ws, _| ws.shell.bar_doubled), "the window's");
        }
        // (With a hand that shakes a little.)
        let at = name.center();
        cx.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(at + gpui::point(gpui::px(2.), gpui::px(1.)), gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at + gpui::point(gpui::px(2.), gpui::px(1.)), gpui::MouseButton::Left, Modifiers::none());
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        draw(cx);
        let (menu, now) = (cx.debug_bounds("project-menu").unwrap(), cx.debug_bounds("title-project").unwrap());
        assert!((menu.left() - name.left()).abs() < gpui::px(1.) && menu.top() >= name.bottom(), "under it: {menu:?} {name:?}");
        assert_eq!(now.left(), name.left(), "the name stays where it was");
        assert!(cx.debug_bounds("project-new-window").unwrap().bottom() <= menu.bottom(), "all of it");
        if over_main {
            assert!((now.size.width - menu.size.width).abs() < gpui::px(1.), "as wide: {now:?} {menu:?}");
        }
        click(cx, "title-project");
        draw(cx);
        assert!(!shown(cx, "project-menu"));
        assert_eq!(cx.debug_bounds("title-project").unwrap(), name);
    }
}

/// Opens the project menu, and lets it come down.
fn open_project_menu(cx: &mut VisualTestContext) {
    click(cx, "title-project");
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
}
