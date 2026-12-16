//! The workspace's tests through the whole window: clicks, keys and what shows.

use super::{CmdMode, TabKind, Workspace};
use gpui::{TestAppContext, VisualTestContext};

fn setup(cx: &mut TestAppContext) -> (gpui::Entity<Workspace>, &mut VisualTestContext) {
    setup_with(cx, |_| {})
}

/// Like `setup`, letting the test fill the project folder before the window opens.
pub(super) fn setup_with(cx: &mut TestAppContext, prepare: impl FnOnce(&std::path::Path)) -> (gpui::Entity<Workspace>, &mut VisualTestContext) {
    let home = std::env::temp_dir().join(format!("oskl-ui-test-{}", std::process::id()));
    // Each test gets its own project so saved sessions don't clash between parallel tests.
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let project = home.join(format!("project-{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir_all(&project).unwrap();
    // Keep the test away from the real settings and shortcuts.
    unsafe { std::env::set_var("HOME", &home) };
    // Real folders: the file watcher and git wake tasks from their own threads.
    cx.executor().allow_parking();
    cx.update(|cx| {
        // As the app starts: the kit's widgets and text selection.
        crate::keybindings::init_kit(cx);
        crate::editor::bind_keys();
        crate::workspace::bind_keys();
        crate::list_keys::bind_keys();
        crate::file_tree::bind_keys();
        crate::git_panel::bind_keys();
        crate::db_view::bind_keys();
        crate::preview::bind_keys();
        crate::git_panel::pr::bind_keys();
        crate::api_view::bind_keys();
        crate::diff_view::bind_keys();
        crate::commit_view::bind_keys();
        crate::search::bind_keys();
        crate::findbar::bind_keys();
        crate::diff_edit::bind_keys();
        crate::dialog::bind_keys();
        crate::keybindings::apply(cx);
        crate::theme::sync_kit(cx);
    });
    prepare(&project);
    open_workspace(cx, project)
}

/// A project window as the app opens one: the workspace inside gpui-kit's Root.
pub(super) fn open_workspace(cx: &mut TestAppContext, project: std::path::PathBuf) -> (gpui::Entity<Workspace>, &mut VisualTestContext) {
    use gpui::AppContext as _;
    let window = cx.add_window(|window, cx| {
        let ws = cx.new(|cx| Workspace::new(project, window, cx));
        gpui_kit::base::Root::new(ws, window, cx)
    });
    let ws = window.read_with(cx, |root, _| root.view().clone().downcast::<Workspace>().unwrap()).unwrap();
    let cx = VisualTestContext::from_window(*window, cx).into_mut();
    cx.run_until_parked();
    (ws, cx)
}

/// `main` and `feature` both changed line 1 of a.txt, and `git merge feature` stopped on it.
pub(super) fn merge_in_conflict(dir: &std::path::Path) {
    let sh = |cmd: &str| {
        std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).env("GIT_EDITOR", "true").output().unwrap();
    };
    sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
    sh("printf 'base\\nkeep\\n' > a.txt && git add . && git commit -qm base");
    sh("git switch -qc feature && printf 'theirs\\nkeep\\n' > a.txt && git commit -qam feat");
    sh("git switch -q main && printf 'ours\\nkeep\\n' > a.txt && git commit -qam mine");
    sh("git merge feature");
}

pub(super) fn git_out(dir: &std::path::Path, args: &[&str]) -> String {
    String::from_utf8_lossy(&std::process::Command::new("git").args(args).current_dir(dir).output().unwrap().stdout).trim().to_string()
}

#[gpui::test]
fn pictures_and_documents_in_commits_open_as_previews(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        // Binary bytes (a NUL early on), as pictures and PDFs have.
        sh("printf '\\211PNG\\r\\n\\032\\n\\000\\000one' > pic.png && printf 'a,b\\n1,2\\n' > t.csv && git add . && git commit -qm add");
        sh("git rm -q pic.png && printf 'a,b\\n1,3\\n' > t.csv && git commit -qam change");
    });
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let (first, second) = (git_out(&root, &["rev-parse", "HEAD~1"]), git_out(&root, &["rev-parse", "HEAD"]));
    let active = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.panes[ws.focused_pane].active.and_then(|t| ws.tab_ix(t)).map(|ix| match &ws.tabs[ix].kind {
        TabKind::Preview(v) => format!("preview {} {}", v.read(cx).title(), std::fs::read(&v.read(cx).path).map(|b| b.len()).unwrap_or(0)),
        TabKind::Diff(d) => format!("diff {}", d.read(cx).spec.path),
        _ => "other".into(),
    }));
    use crate::{git::Rev, request::DiffSpec};
    let spec = |path: &str, left: Rev, right: Rev| DiffSpec { path: path.into(), old_path: None, left, right, back: None };
    let size = git_out(&root, &["cat-file", "-s", &format!("{first}:pic.png")]);
    // Added in the first commit: the picture as it is there, named with the commit.
    ws.update_in(cx, |ws, window, cx| ws.open_diff(spec("pic.png", Rev::Empty, Rev::Commit(first.clone())), true, window, cx));
    cx.run_until_parked();
    assert_eq!(active(cx).unwrap(), format!("preview pic.png ({}) {size}", &first[..7]));
    // Deleted in the second: its old side.
    ws.update_in(cx, |ws, window, cx| ws.open_diff(spec("pic.png", Rev::Commit(first.clone()), Rev::Empty), true, window, cx));
    cx.run_until_parked();
    assert_eq!(active(cx).unwrap(), format!("preview pic.png ({}) {size}", &first[..7]));
    // Text that renders (CSV, Markdown, SVG) keeps its line diff, and can be shown rendered.
    ws.update_in(cx, |ws, window, cx| ws.open_diff(spec("t.csv", Rev::Commit(first.clone()), Rev::Commit(second.clone())), true, window, cx));
    cx.run_until_parked();
    assert_eq!(active(cx).unwrap(), "diff t.csv");
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let b = cx.debug_bounds("diff-preview").expect("a preview button");
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(active(cx).unwrap(), format!("preview Table t.csv ({}) 8", &second[..7]));
}

#[gpui::test]
fn conflict_accept_both_save_stages_then_commit_merge(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, merge_in_conflict);
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let op = ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.op.clone()).expect("merge detected");
    assert_eq!(op.label, "Merging feature");
    let msg = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).commit_input.read(cx).text());
    assert!(msg.starts_with("Merge branch 'feature'"), "message prefilled: {msg}");
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    ed.update(cx, |e, cx| {
        e.refresh_conflicts();
        assert_eq!(e.conflicts.len(), 1);
        e.resolve_conflict(0, crate::editor::ConflictAction::Both, cx);
    });
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "ours\ntheirs\nkeep\n");
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.conflicts.is_empty()), "saved without markers → staged");
    ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.commit(None, false, false, window, cx)));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.op.is_none()), "merge finished");
    assert_eq!(git_out(&root, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "merge commit");
}

#[gpui::test]
fn long_changes_list_scrolls(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && mkdir -p src/a && for i in $(seq 1 120); do echo $i > src/a/f$i.txt; done");
    });
    ws.update(cx, |ws, cx| {
        ws.side = super::Side::Git;
        ws.side_visible = true;
        cx.notify();
    });
    cx.run_until_parked();
    let max = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).changes_scroll_max());
    assert!(max > 100., "the changes list overflows and can scroll (max offset {max})");
}

#[gpui::test]
fn discard_asks_and_can_keep_untracked_files(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("echo one > notes.md && git add . && git commit -qm base && echo changed > notes.md && echo new > a.txt && echo new > b.txt");
    });
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let all: Vec<String> = ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.unstaged.iter().map(|c| c.path.clone()).collect());
    assert_eq!(all.len(), 3);
    ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.ask_discard(all, window, cx)));
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asks first, in the app's own dialog");
    let at = cx.debug_bounds("dialog-button-Discard 1 Tracked File").expect("button on screen").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(root.join("notes.md")).unwrap(), "one\n", "tracked change discarded");
    assert!(root.join("a.txt").exists() && root.join("b.txt").exists(), "untracked files kept");
}

#[gpui::test]
fn merge_editor_checkboxes_and_accept(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, merge_in_conflict);
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    ws.update_in(cx, |ws, window, cx| ws.open_merge_editor(root.join("a.txt"), window, cx));
    cx.run_until_parked();
    let view = ws.read_with(cx, |ws, _| ws.merge_results.first().map(|(v, _)| v.clone())).expect("merge tab");
    view.update(cx, |v, cx| {
        v.toggle(0, true, cx);
        v.toggle(0, false, cx);
    });
    let result = view.read_with(cx, |v, _| v.result.clone());
    assert_eq!(result.read_with(cx, |e, _| e.text()), "theirs\nours\nkeep\n", "incoming ticked first goes first");
    view.update(cx, |v, cx| v.accept(cx));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "theirs\nours\nkeep\n");
    assert!(ws.read_with(cx, |ws, cx| ws.repo.read(cx).status.conflicts.is_empty()), "accepted → staged");
    assert!(ws.read_with(cx, |ws, _| ws.merge_results.is_empty()), "merge tab closed");
}

fn cursor(ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, cx| ws.cmd.read(cx).buf.sel.head)
}

#[gpui::test]
fn letter_arrows_move_the_cursor_in_inputs(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    ws.update_in(cx, |ws, window, cx| ws.open_cmd(CmdMode::Command, "abcd", window, cx));
    cx.run_until_parked();
    assert_eq!(cursor(&ws, cx), 4);
    cx.simulate_keystrokes("left");
    assert_eq!(cursor(&ws, cx), 3, "plain arrow");
    cx.simulate_keystrokes("ctrl-alt-j");
    assert_eq!(cursor(&ws, cx), 2, "⌃⌥J should act as ←");
    cx.simulate_keystrokes("ctrl-alt-l ctrl-alt-l");
    assert_eq!(cursor(&ws, cx), 4, "⌃⌥L should act as →");
}

#[gpui::test]
fn letter_arrows_in_finder_and_search(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    // File finder (⌘P)
    ws.update_in(cx, |ws, window, cx| ws.open_cmd(CmdMode::Files, "abcd", window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-alt-j");
    assert_eq!(cursor(&ws, cx), 3, "finder: ⌃⌥J should act as ←");
    cx.simulate_keystrokes("escape");
    // Project search box (⇧⌘F)
    cx.simulate_keystrokes("cmd-shift-f");
    cx.run_until_parked();
    let query = ws.read_with(cx, |ws, cx| ws.search.read(cx).query.clone());
    query.update(cx, |q, cx| q.set_text("abcd", cx));
    cx.run_until_parked();
    let pos = |cx: &mut VisualTestContext| query.read_with(cx, |q, _| q.buf.sel.head);
    assert_eq!(pos(cx), 4);
    cx.simulate_keystrokes("left");
    assert_eq!(pos(cx), 3, "search: plain arrow");
    cx.simulate_keystrokes("ctrl-alt-j");
    assert_eq!(pos(cx), 2, "search: ⌃⌥J should act as ←");
    cx.simulate_keystrokes("ctrl-alt-l");
    assert_eq!(pos(cx), 3, "search: ⌃⌥L should act as →");
}

#[gpui::test]
fn search_skips_what_git_ignores_and_shows_a_tree(cx: &mut TestAppContext) {
    // A folder of two projects (each its own repository) and a note beside them.
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        for p in ["api", "web"] {
            sh(&format!("mkdir -p {p}/src {p}/dist {p}/coverage && cd {p} && git init -q && printf 'dist/\\ncoverage/\\n' > .gitignore && echo 'login()' > src/auth.ts && echo 'login()' > dist/auth.js && echo 'login' > coverage/index.html"));
        }
        sh("echo 'login' > notes.md");
    });
    let search = ws.read_with(cx, |ws, _| ws.search.clone());
    wait_for(cx, "the project's files", |cx| ws.read_with(cx, |ws, cx| ws.repo.read(cx).files.len() >= 3));
    let found = |cx: &mut VisualTestContext| {
        // Typing waits a moment before searching.
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        wait_for(cx, "the results", |cx| search.read_with(cx, |s, _| s.result_paths()).is_some());
        search.read_with(cx, |s, _| s.result_paths()).unwrap()
    };
    search.update(cx, |s, cx| {
        s.set_query("login", cx);
        s.run_search(cx);
    });
    assert_eq!(found(cx), ["api/src/auth.ts", "notes.md", "web/src/auth.ts"], "build output and coverage are left out");
    search.update(cx, |s, cx| s.set_skip_ignored(false, cx));
    assert_eq!(found(cx).len(), 7, "switched off: every file");
    search.update(cx, |s, cx| s.set_skip_ignored(true, cx));
    assert_eq!(found(cx).len(), 3);
    // As a tree: folders, single-folder chains joined, files under them.
    search.update(cx, |s, cx| s.set_tree(true, cx));
    let rows = search.read_with(cx, |s, _| s.shown_rows());
    assert_eq!(rows, [(0, "api/src/".to_string()), (1, "api/src/auth.ts".into()), (0, "web/src/".into()), (1, "web/src/auth.ts".into()), (0, "notes.md".into())]);
}

#[gpui::test]
fn find_bar_moves_between_matches_and_replaces(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("find.txt");
    std::fs::write(&file, "foo one\nbar foo\nfoo end\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    let sel = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.buf.sel.range());
    cx.simulate_keystrokes("cmd-f");
    cx.run_until_parked();
    cx.simulate_input("foo");
    cx.run_until_parked();
    assert_eq!(sel(cx), 0..3, "typing jumps to the first match");
    cx.simulate_keystrokes("down");
    assert_eq!(sel(cx), 12..15, "↓ goes to the next match");
    cx.simulate_keystrokes("ctrl-alt-k");
    cx.run_until_parked();
    assert_eq!(sel(cx), 16..19, "⌃⌥K (mapped ↓) goes to the next match");
    cx.simulate_keystrokes("down");
    assert_eq!(sel(cx), 0..3, "wraps around");
    cx.simulate_keystrokes("up");
    assert_eq!(sel(cx), 16..19, "↑ goes back, wrapping");
    cx.simulate_keystrokes("ctrl-alt-i");
    cx.run_until_parked();
    assert_eq!(sel(cx), 12..15, "⌃⌥I (mapped ↑) goes back");
    cx.simulate_keystrokes("enter");
    assert_eq!(sel(cx), 16..19, "Enter goes to the next match");
    // Replace all, as one undo step.
    cx.simulate_keystrokes("alt-cmd-f");
    cx.run_until_parked();
    cx.simulate_input("baz");
    cx.simulate_keystrokes("alt-enter");
    cx.run_until_parked();
    assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "baz one\nbar baz\nbaz end\n");
    cx.simulate_keystrokes("escape");
    assert!(ws.read_with(cx, |ws, _| ws.find_on.is_none()), "Esc closes the bar");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "foo one\nbar foo\nfoo end\n", "one undo restores all");
}

#[gpui::test]
fn cmd_d_adds_cursors_and_typing_edits_all(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("multi.txt");
    std::fs::write(&file, "let a = a + a;\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(4));
    cx.simulate_keystrokes("cmd-d cmd-d cmd-d");
    assert_eq!(ed.read_with(cx, |e, _| e.buf.extra.len()), 2, "⌘D ×3 → three cursors");
    cx.simulate_input("bc");
    assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "let bc = bc + bc;\n");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(ed.read_with(cx, |e, _| e.buf.text()), "let a = a + a;\n");
    cx.simulate_keystrokes("cmd-d escape");
    assert!(ed.read_with(cx, |e, _| e.buf.extra.is_empty()), "Esc goes back to one cursor");
}

#[gpui::test]
fn cmd_d_wraps_to_the_top_then_stops(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("wrap.txt");
    std::fs::write(&file, "foo\nfoo\nfoo\nfoo\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(9));
    let sels = |cx: &mut gpui::VisualTestContext| ed.read_with(cx, |e, _| (e.buf.sel.range(), e.buf.extra.len()));
    cx.simulate_keystrokes("cmd-d cmd-d");
    assert_eq!(sels(cx), (12..15, 1), "goes down to the last one");
    cx.simulate_keystrokes("cmd-d");
    assert_eq!(sels(cx), (0..3, 2), "then wraps to the first");
    cx.simulate_keystrokes("cmd-d");
    assert_eq!(sels(cx), (4..7, 3), "all four picked, view stays on the last one added");
    cx.simulate_keystrokes("cmd-d");
    assert_eq!(sels(cx), (8..11, 3), "the next ⌘D goes back to the one the run started on");
    cx.simulate_keystrokes("cmd-d");
    assert_eq!(sels(cx), (8..11, 3), "and stays there");
}

#[gpui::test]
fn jsx_tags_close_and_suggestions_complete(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::create_dir_all(root.join("components")).unwrap();
    std::fs::write(root.join("components/Card.tsx"), "").unwrap();
    let file = root.join("app.tsx");
    std::fs::write(&file, "import { View } from \"react-native\";\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    let text = |cx: &mut gpui::VisualTestContext| ed.read_with(cx, |e, _| e.buf.text());
    let first = |cx: &mut gpui::VisualTestContext| ed.read_with(cx, |e, _| e.completion.as_ref().map(|c| c.items[c.shown[c.sel]].label.clone()));
    ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(e.buf.len()));

    cx.simulate_input("<Vi");
    assert_eq!(first(cx).as_deref(), Some("View"), "components from the file and React Native");
    cx.simulate_keystrokes("tab");
    cx.simulate_input(" sty");
    assert_eq!(first(cx).as_deref(), Some("style"));
    cx.simulate_keystrokes("enter");
    assert!(text(cx).ends_with("<View style={}"), "props that take code get braces: {:?}", text(cx));
    cx.simulate_input("s}>");
    assert!(text(cx).ends_with("<View style={s}></View>"), "> closes the tag: {:?}", text(cx));
    cx.simulate_keystrokes("enter");
    assert!(text(cx).ends_with("<View style={s}>\n  \n</View>"), "Enter opens the pair: {:?}", text(cx));
    cx.simulate_input("<Text>hi</");
    assert!(text(cx).ends_with("<Text>hi</Text>\n</View>"), "</ steps over the tag > added: {:?}", text(cx));
    cx.simulate_input("<Text>");
    cx.simulate_keystrokes("right right right right right right right");
    cx.simulate_input("x</");
    assert!(text(cx).ends_with("<Text>hi</Text><Text></Text>x</View>\n</View>"), "</ finishes the innermost open tag: {:?}", text(cx));
    cx.simulate_keystrokes("escape");

    ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(0));
    cx.simulate_input("import Card from './co");
    assert_eq!(first(cx).as_deref(), Some("components"));
    cx.simulate_keystrokes("enter");
    assert_eq!(first(cx).as_deref(), Some("Card"), "a folder opens straight into its files");
    cx.simulate_keystrokes("enter");
    assert!(text(cx).starts_with("import Card from './components/Cardimport"), "{:?}", text(cx));
}

#[gpui::test]
fn go_to_definition_follows_imports_and_searches(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::create_dir_all(root.join("ui")).unwrap();
    std::fs::write(root.join("ui/Button.tsx"), "// button\n\nexport function Button() {\n  return null;\n}\n").unwrap();
    std::fs::write(root.join("money.ts"), "export const formatMoney = (n: number) => n;\n").unwrap();
    let file = root.join("app.tsx");
    std::fs::write(&file, "import { Button } from './ui/Button';\nfunction local() {}\nlocal();\n<Button />;\nformatMoney(1);\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    let at = |cx: &mut gpui::VisualTestContext| {
        let e = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
        e.read_with(cx, |e, _| (e.path.as_ref().unwrap().file_name().unwrap().to_string_lossy().to_string(), e.buf.pos_to_rc(e.buf.sel.head)))
    };
    let put = |cx: &mut gpui::VisualTestContext, row: usize, col: usize| ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(e.buf.rc_to_pos(row, col)));

    put(cx, 2, 2);
    cx.simulate_keystrokes("f12");
    assert_eq!(at(cx), ("app.tsx".into(), (1, 9)), "same file");
    put(cx, 3, 3);
    cx.simulate_keystrokes("f12");
    cx.run_until_parked();
    assert_eq!(at(cx), ("Button.tsx".into(), (2, 16)), "imported component");
    cx.simulate_keystrokes("ctrl--");
    assert_eq!(at(cx), ("app.tsx".into(), (3, 3)), "back to where the jump started");
    cx.simulate_keystrokes("ctrl--");
    assert_eq!(at(cx), ("app.tsx".into(), (2, 2)), "back past a jump within the file");
    cx.simulate_keystrokes("ctrl-shift--");
    assert_eq!(at(cx), ("app.tsx".into(), (3, 3)));
    cx.simulate_keystrokes("ctrl-shift--");
    assert_eq!(at(cx), ("Button.tsx".into(), (2, 16)), "forward again");

    ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
    put(cx, 4, 3);
    cx.simulate_keystrokes("f12");
    cx.run_until_parked();
    assert_eq!(at(cx), ("money.ts".into(), (0, 13)), "not imported: found in the project");

    ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
    put(cx, 0, 27);
    cx.simulate_keystrokes("f12");
    cx.run_until_parked();
    assert_eq!(at(cx), ("Button.tsx".into(), (0, 0)), "import path opens the file");
}

#[gpui::test]
fn cmd_hover_underlines_only_what_leads_somewhere(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("money.ts"), "export const formatMoney = (n: number) => n;\n").unwrap();
    let file = root.join("app.ts");
    let src = "import { formatMoney } from './money';\n// formatMoney here\nconst label = 'formatMoney';\nfunction show(value: number) {\n  return formatMoney(value) + missing;\n}\n";
    std::fs::write(&file, src).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    let link = |cx: &mut gpui::VisualTestContext, needle: &str, nth: usize| {
        let byte = src.match_indices(needle).nth(nth).unwrap().0;
        let pos = src[..byte].chars().count() + 1;
        // TypeScript (or, without it, the guesser) answers in the background first.
        ed.update(cx, |e, cx| e.link_for_pos(pos, cx));
        cx.run_until_parked();
        let r = ed.update(cx, |e, cx| e.link_for_pos(pos, cx));
        cx.run_until_parked();
        r.map(|(r, c)| (src.chars().skip(r.start).take(r.end - r.start).collect::<String>(), c))
    };
    assert_eq!(link(cx, "./money", 0).map(|l| l.0).as_deref(), Some("./money"), "an import path that exists");
    assert_eq!(link(cx, "formatMoney", 0).map(|l| l.0).as_deref(), Some("formatMoney"));
    assert!(link(cx, "formatMoney", 1).is_none(), "not in a comment");
    assert!(link(cx, "formatMoney", 2).is_none(), "not in a string");
    assert!(link(cx, "function", 0).is_none(), "not a keyword");
    assert!(link(cx, "show", 0).is_some(), "a declaration leads to itself");
    let (_, color) = link(cx, "formatMoney", 3).expect("a call of an import");
    assert_eq!(color, crate::highlight::color(ed.read_with(cx, |e, _| e.capture_at(4, 9)).unwrap()), "underline in the text's own colour");
    assert!(link(cx, "missing", 0).is_none(), "nothing to go to");
    assert!(link(cx, "missing", 0).is_none(), "still nothing after the background search");
}

#[gpui::test]
fn tags_follow_renames_and_tab_expands_abbreviations(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let file = root.join("screen.tsx");
    std::fs::write(&file, "import { View, Text } from 'react-native';\nconst A = () => (\n  <View style={s.a}>\n    <View />\n    <Text>hi</Text>\n  </View>\n);\nconst B = () => (\n  \n);\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    let line = |cx: &mut VisualTestContext, r: usize| ed.read_with(cx, |e, _| e.buf.line(r));

    // Renaming the outer View renames its closing tag, not the self-closing one inside.
    ed.update(cx, |e, cx| e.go_to(2, 7, cx));
    cx.simulate_input("Box");
    assert_eq!(line(cx, 2), "  <ViewBox style={s.a}>");
    assert_eq!(line(cx, 5), "  </ViewBox>", "the closing tag follows");
    assert_eq!(line(cx, 3), "    <View />", "other tags stay");
    cx.simulate_keystrokes("backspace backspace backspace");
    assert_eq!(line(cx, 5), "  </View>", "deleting follows too");

    // From a closing tag back to its opening tag; one undo puts both back.
    ed.update(cx, |e, cx| e.go_to(4, 18, cx));
    cx.simulate_input("Line");
    assert_eq!(line(cx, 4), "    <TextLine>hi</TextLine>");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(line(cx, 4), "    <Text>hi</Text>", "undo restores both");

    // Tab after an abbreviation writes the markup (React Native: Views and styles).
    ed.update(cx, |e, cx| e.go_to(8, 2, cx));
    cx.simulate_input("View.card>Text*2");
    cx.simulate_keystrokes("tab");
    let text = ed.read_with(cx, |e, _| e.buf.text());
    assert!(text.contains("const B = () => (\n  <View style={styles.card}>\n    <Text></Text>\n    <Text></Text>\n  </View>\n);"), "{text}");
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_rc()), (9, 10), "the cursor waits in the first Text");

    // Code stays code: after `=` Tab indents instead.
    let end = ed.read_with(cx, |e, _| e.buf.line_count() - 1);
    ed.update(cx, |e, cx| e.go_to(end, 0, cx));
    cx.simulate_input("const y = a.b");
    cx.simulate_keystrokes("escape tab");
    assert!(ed.read_with(cx, |e, _| e.buf.text()).contains("const y = a.b"), "not expanded");

    // Deleting the rest of the line inside a tag name doesn't rename the partner.
    ed.update(cx, |e, cx| e.go_to(2, 5, cx));
    cx.simulate_keystrokes("ctrl-k");
    assert_eq!(line(cx, 2), "  <Vi");
    assert_eq!(line(cx, 5), "  </View>", "an unfinished tag doesn't drag its partner along");
}

#[gpui::test]
fn changes_tree_single_click_keeps_the_keyboard_like_the_explorer(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("echo a > a.txt && echo b > b.txt && git add . && git commit -qm one && echo A >> a.txt && echo B >> b.txt");
    });
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
    cx.run_until_parked();
    let panel_focused = |cx: &mut VisualTestContext| ws.update_in(cx, |ws, window, cx| gpui::Focusable::focus_handle(&ws.git_panel, cx).is_focused(window));
    let click = |cx: &mut VisualTestContext, sel: &'static str, count: usize| {
        cx.run_until_parked();
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
        for n in 1..=count {
            cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n, first_mouse: false });
            cx.simulate_event(gpui::MouseUpEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n });
        }
        cx.run_until_parked();
    };
    let shown = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active.and_then(|ix| match &ws.tabs[ix].kind {
        TabKind::DiffEdit(d) => Some(d.read(cx).spec.path.clone()),
        _ => None,
    }));
    click(cx, "change-row-a.txt", 1);
    assert_eq!(shown(cx).as_deref(), Some("a.txt"));
    assert!(panel_focused(cx), "one click shows the diff, the keyboard stays in the panel");
    click(cx, "change-row-b.txt", 1);
    assert_eq!(shown(cx).as_deref(), Some("b.txt"));
    assert!(panel_focused(cx), "switching files keeps it there too");
    click(cx, "change-row-b.txt", 2);
    assert!(!panel_focused(cx), "double-click goes into the diff");
}

#[gpui::test]
fn commit_diffs_blame_both_sides_and_remember_it(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config commit.gpgsign false");
        sh("printf 'keep\\nold\\n' > a.txt && git add . && git -c user.name=Ann -c user.email=ann@x commit -qm one");
        sh("printf 'keep\\nnew\\n' > a.txt && git -c user.name=Bob -c user.email=bob@x commit -qam two");
    });
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let (parent, head) = (git_out(&root, &["rev-parse", "HEAD~1"]), git_out(&root, &["rev-parse", "HEAD"]));
    let spec = |left: &str, right: &str| crate::request::DiffSpec {
        path: "a.txt".into(),
        old_path: None,
        left: crate::git::Rev::Commit(left.into()),
        right: crate::git::Rev::Commit(right.into()),
        back: None,
    };
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::OpenDiff { spec: spec(&parent, &head), preview: false }, window, cx));
    cx.run_until_parked();
    let diff = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.active.and_then(|ix| match &ws.tabs[ix].kind {
        TabKind::Diff(d) => Some(d.clone()),
        _ => None,
    })).expect("a diff tab");
    let d = diff(cx);
    assert!(!d.read_with(cx, |d, _| d.show_blame), "off by default");
    assert_eq!(d.read_with(cx, |d, _| d.blame_authors(false)), ["Ann", "Bob"], "read anyway, for the selected line's note");
    cx.simulate_keystrokes("b");
    cx.run_until_parked();
    assert!(d.read_with(cx, |d, _| d.show_blame));
    assert_eq!(d.read_with(cx, |d, _| d.blame_authors(true)), ["Ann", "Ann"], "old side: the removed line is Ann's");
    assert_eq!(d.read_with(cx, |d, _| d.blame_authors(false)), ["Ann", "Bob"], "new side: the unchanged line stays Ann's, the new one is Bob's");

    // The window's Blame switch (⌥⌘B) works on diffs too: off, a selected line still says who wrote it.
    ws.update_in(cx, |ws, window, cx| ws.toggle_blame(&crate::workspace::ToggleBlame, window, cx));
    cx.run_until_parked();
    assert!(!d.read_with(cx, |d, _| d.show_blame), "switched off");
    d.update_in(cx, |d, window, cx| window.focus(&d.focus_target(cx), cx));
    cx.simulate_keystrokes("down down");
    cx.run_until_parked();
    assert!(cx.debug_bounds("blame-note-new").is_some() && cx.debug_bounds("blame-note-old").is_some(), "the selected line shows its author on both sides");
    cx.simulate_keystrokes("b");
    cx.run_until_parked();

    // The next diff opens with blame on too.
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::OpenDiff { spec: spec(&head, &parent), preview: false }, window, cx));
    cx.run_until_parked();
    assert!(diff(cx).read_with(cx, |d, _| d.show_blame), "remembered");
}

#[gpui::test]
fn interface_zoom_themes_and_the_settings_panel(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("a.txt"), "hello\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, false, window, cx));
    cx.run_until_parked();
    let code = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.font_size);
    let before = code(cx);
    let tree_row = |cx: &mut VisualTestContext| cx.debug_bounds("settings-nav-appearance").map(|b| b.size.height);

    // ⌘⇧+ (it arrives as ⌘+) zooms the interface only; ⌘= still zooms the code.
    cx.simulate_keystrokes("cmd-+ cmd-+");
    assert!((crate::ui::scale() - 1.2).abs() < 1e-4, "{}", crate::ui::scale());
    assert_eq!(code(cx), before, "code text keeps its size");
    cx.simulate_keystrokes("cmd-)");
    assert_eq!(crate::ui::scale(), 1.);
    cx.simulate_keystrokes("cmd-=");
    assert_eq!(code(cx), before + 1.);
    assert_eq!(crate::ui::scale(), 1., "and ⌘= leaves the interface alone");

    // ⌘, opens Settings; its buttons do the same, and the interface really grows.
    cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(1400.)));
    cx.simulate_keystrokes("cmd-,");
    cx.run_until_parked();
    let small = tree_row(cx).expect("Settings is shown");
    let click = |cx: &mut VisualTestContext, sel: &'static str| {
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "settings-nav-window");
    click(cx, "ui-zoom-plus");
    assert!((crate::ui::scale() - 1.1).abs() < 1e-4);
    let big = tree_row(cx).unwrap();
    assert!(big > small, "the tabs got bigger: {small:?} → {big:?}");
    click(cx, "ui-zoom-minus");
    assert_eq!(crate::ui::scale(), 1.);

    click(cx, "settings-nav-appearance");
    click(cx, "theme-light");
    assert_eq!(crate::theme::current(), crate::theme::Theme::Light);
    assert_eq!(crate::theme::bg_editor(), crate::theme::c(0xffffff));
    click(cx, "theme-default");
    assert_eq!(crate::theme::bg_editor(), crate::theme::c(0x111318), "Default is the original look");

    click(cx, "settings-nav-window");
    click(cx, "sidebar-right");
    assert!(ws.read_with(cx, |ws, _| ws.settings.sidebar_right));
    click(cx, "sidebar-left");
    assert!(!ws.read_with(cx, |ws, _| ws.settings.sidebar_right));

    click(cx, "settings-nav-shortcuts");
    assert!(ws.read_with(cx, |ws, _| ws.side == super::Side::Keys), "the shortcuts list is a page of Settings");

    // Saved for next time.
    let saved = std::fs::read_to_string(std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join(".config/oskl/settings")).unwrap();
    assert!(saved.contains("theme = default") && saved.contains("ui_zoom = 1.00"), "{saved}");
}

#[gpui::test]
fn the_sidebar_resizes_by_dragging_its_edge(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("a.txt"), "hello\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, false, window, cx));
    cx.run_until_parked();
    let width = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.side_w);
    let edge = cx.debug_bounds("side-resize").expect("the edge");
    let before = width(cx);
    let drag = |cx: &mut VisualTestContext, from: gpui::Point<gpui::Pixels>, by: f32| {
        let to = gpui::point(from.x + gpui::px(by), from.y);
        cx.simulate_event(gpui::MouseDownEvent { position: from, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1, first_mouse: false });
        for i in 1..=4 {
            let p = gpui::point(from.x + gpui::px(by * i as f32 / 4.), from.y);
            cx.simulate_event(gpui::MouseMoveEvent { position: p, modifiers: gpui::Modifiers::none(), pressed_button: Some(gpui::MouseButton::Left) });
        }
        cx.simulate_event(gpui::MouseUpEvent { position: to, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1 });
        cx.run_until_parked();
    };
    // Over the editor, which handles its own mouse moves.
    drag(cx, edge.center(), 100.);
    assert!((width(cx) - (before + 100.)).abs() < 2., "dragged 100px: {before} → {}", width(cx));
    // A few pixels off the line still grabs it.
    let b = width(cx);
    let edge = cx.debug_bounds("side-resize").expect("the edge, where it is now");
    drag(cx, gpui::point(edge.center().x + gpui::px(4.), edge.center().y), -60.);
    assert!((width(cx) - (b - 60.)).abs() < 2., "grabbed beside the line: {b} → {}", width(cx));

    // On the right, at 120% interface zoom: dragging left widens it, by the zoomed amount.
    crate::ui::set_scale(1.2);
    ws.update(cx, |ws, cx| {
        ws.settings.sidebar_right = true;
        cx.notify();
    });
    cx.run_until_parked();
    let b = width(cx);
    let edge = cx.debug_bounds("side-resize").expect("the edge on the right");
    drag(cx, edge.center(), -120.);
    assert!((width(cx) - (b + 100.)).abs() < 2., "120px at 120% is 100: {b} → {}", width(cx));
    crate::ui::set_scale(1.);

    // The output panel's top edge: grabbed a little above its line, dragged up 80px.
    cx.simulate_keystrokes("cmd-j");
    cx.run_until_parked();
    let height = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.output_h);
    let h = height(cx);
    let top = cx.debug_bounds("output-resize").expect("the output panel's edge");
    let from = gpui::point(top.center().x, top.center().y - gpui::px(4.));
    cx.simulate_event(gpui::MouseDownEvent { position: from, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1, first_mouse: false });
    cx.simulate_event(gpui::MouseMoveEvent { position: gpui::point(from.x, from.y - gpui::px(80.)), modifiers: gpui::Modifiers::none(), pressed_button: Some(gpui::MouseButton::Left) });
    cx.simulate_event(gpui::MouseUpEvent { position: gpui::point(from.x, from.y - gpui::px(80.)), modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1 });
    cx.run_until_parked();
    assert!((height(cx) - (h + 80.)).abs() < 2., "output {h} → {}", height(cx));
}

#[gpui::test]
fn output_keeps_a_history_you_can_browse_and_clear(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let run = |cx: &mut VisualTestContext, title: &str, text: &str, err: bool| {
        ws.update(cx, |ws, cx| ws.show_output(title.into(), text, err, cx));
        cx.run_until_parked();
    };
    let titles = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.outputs.iter().map(|e| e.title.clone()).collect::<Vec<_>>());
    let shown = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| (ws.outputs[ws.output_shown].title.clone(), ws.output()[0].text.to_string()));
    run(cx, "$ npm test", "1 failing", true);
    run(cx, "eslint", "clean", false);
    run(cx, "$ git push", "rejected", true);
    assert_eq!(titles(cx), ["$ npm test", "eslint", "$ git push"]);
    assert_eq!(shown(cx).0, "$ git push", "the newest is shown");
    run(cx, "$ git push", "rejected", true);
    assert_eq!(titles(cx).len(), 3, "the same result again doesn't pile up");

    let click = |cx: &mut VisualTestContext, sel: &'static str| {
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    // The list: pick an old one, it's shown again.
    click(cx, "output-history");
    click(cx, "output-entry-0");
    assert_eq!(shown(cx), ("$ npm test".to_string(), "1 failing".to_string()), "an old command's result");
    // Remove one from the list, then clear them all.
    click(cx, "output-history");
    click(cx, "output-remove-1");
    assert_eq!(titles(cx), ["$ npm test", "$ git push"]);
    assert_eq!(shown(cx).0, "$ npm test", "still showing the one picked");
    click(cx, "output-clear-all");
    assert!(titles(cx).is_empty());

    // It keeps the last 25.
    for i in 0..30 {
        run(cx, &format!("run {i}"), &format!("out {i}"), false);
    }
    let t = titles(cx);
    assert_eq!((t.len(), t[0].as_str(), t[24].as_str()), (25, "run 5", "run 29"));
}

#[gpui::test]
fn minimap_shows_beside_code_scrolls_on_click_and_turns_off(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("for i in $(seq 1 400); do echo \"let value_$i = $i;\"; done > long.rs && git add . && git commit -qm one && echo changed >> long.rs");
    });
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("long.rs"), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    let view = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.minimap_view());
    let (mini, top) = view(cx).expect("a minimap beside the code");
    assert_eq!(top, 0);

    // A click near its bottom brings that part of the file into view.
    let at = gpui::point(mini.center().x, mini.top() + gpui::px(300. * 2.));
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    let (_, top) = view(cx).unwrap();
    assert!(top > 200, "line 300 is on screen now (first line shown: {top})");
    // Dragging up follows the pointer.
    cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1, first_mouse: false });
    let up = gpui::point(at.x, mini.top() + gpui::px(10.));
    cx.simulate_event(gpui::MouseMoveEvent { position: up, modifiers: gpui::Modifiers::none(), pressed_button: Some(gpui::MouseButton::Left) });
    cx.simulate_event(gpui::MouseUpEvent { position: up, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1 });
    cx.run_until_parked();
    assert_eq!(view(cx).unwrap().1, 0, "dragged back to the top");

    // Off from Settings, saved; the code gets the room back.
    let flip = |cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| {
            ws.settings_page = super::ws_settings::SettingsPage::Editor;
            ws.open_settings(super::Side::Settings, window, cx);
        });
        cx.run_until_parked();
        let at = cx.debug_bounds("setting-minimap").expect("Minimap in Settings").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        // Back to the code.
        ws.update_in(cx, |ws, window, cx| ws.toggle_settings(window, cx));
        cx.run_until_parked();
    };
    flip(cx);
    assert!(view(cx).is_none(), "no minimap when it's off");
    let saved = std::fs::read_to_string(std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join(".config/oskl/settings")).unwrap();
    assert!(saved.contains("minimap = off"), "{saved}");
    flip(cx);
    assert!(view(cx).is_some(), "and back on");

    // Not in diffs.
    let spec = crate::request::DiffSpec { path: "long.rs".into(), old_path: None, left: crate::git::Rev::Index, right: crate::git::Rev::Working, back: None };
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::OpenDiff { spec, preview: false }, window, cx));
    cx.run_until_parked();
    let right = ws.read_with(cx, |ws, cx| ws.active.and_then(|ix| match &ws.tabs[ix].kind {
        TabKind::DiffEdit(d) => Some(d.read(cx).right.clone()),
        _ => None,
    })).expect("a diff");
    assert!(right.read_with(cx, |e, _| e.minimap_view()).is_none(), "diffs have no minimap");
}

#[gpui::test]
fn change_rows_keep_their_layout_when_hovered(cx: &mut TestAppContext) {
    let long = "sprint-new-features-and-mobile-screens-sync-with-backend-2026.md";
    let (ws, cx) = setup_with(cx, |dir| {
        std::process::Command::new("sh").arg("-c").arg(format!("git init -q -b main && echo x > {long} && echo y > b.md")).current_dir(dir).output().unwrap();
    });
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
    cx.run_until_parked();
    let name: &'static str = Box::leak(format!("change-name-{long}").into_boxed_str());
    let row: &'static str = Box::leak(format!("change-row-{long}").into_boxed_str());
    let (before, other) = (cx.debug_bounds(name).expect("the file's name"), cx.debug_bounds("change-name-b.md").expect("the other file's name"));
    assert_eq!(before.left(), other.left(), "the names start in one column");
    let at = cx.debug_bounds(row).expect("its row").center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds(name).unwrap(), before, "the buttons appear on top: the name doesn't move or shrink");
}

#[gpui::test]
fn explorer_menu_fits_what_was_clicked(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/index.ts"), "").unwrap();
    let labels = |cx: &mut VisualTestContext, p: std::path::PathBuf| ws.read_with(cx, |ws, cx| ws.tree.read(cx).menu_labels(&p));
    let file = labels(cx, root.join("src/index.ts"));
    assert!(!file.contains(&"Open in Integrated Terminal"), "files: {file:?}");
    assert!(!file.contains(&"Add Folder to Workspace…"), "files: {file:?}");
    assert!(file.contains(&"Rename…") && file.contains(&"Delete"));
    let folder = labels(cx, root.join("src"));
    assert!(folder.contains(&"Open in Integrated Terminal"), "folders: {folder:?}");
    assert!(!folder.contains(&"Add Folder to Workspace…"));
    let top = labels(cx, root.clone());
    assert!(top.contains(&"Add Folder to Workspace…") && top.contains(&"Open in Integrated Terminal"), "root: {top:?}");
}

#[gpui::test]
fn a_tab_has_its_files_menu(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::create_dir_all(root.join("src")).unwrap();
    for f in ["src/one.ts", "src/two.ts"] {
        std::fs::write(root.join(f), "x\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join(f), None, false, window, cx));
    }
    cx.run_until_parked();
    // The explorer learns of the new folder (no file watcher here).
    ws.update_in(cx, |ws, _, cx| ws.on_fs_change([root.join("src"), root.join("src/one.ts")].into_iter().collect(), cx));
    cx.run_until_parked();
    let sel = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    // The first tab, not the one in front.
    let (pane, tid) = ws.read_with(cx, |ws, _| (ws.focused_pane, ws.tabs[0].id));
    let pick = |cx: &mut VisualTestContext, label: &str| {
        let at = cx.debug_bounds(sel(format!("chip-{pane}-{tid}"))).expect("the tab").center();
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        cx.run_until_parked();
        click_on(cx, sel(format!("menu-{label}")));
        cx.run_until_parked();
    };
    pick(cx, "Copy Relative Path");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("src/one.ts"));
    assert!(ws.read_with(cx, |ws, _| ws.active == Some(1)), "the tab in front stays there");
    // Renaming types in the explorer, even when it was hidden.
    ws.update(cx, |ws, _| ws.side_visible = false);
    pick(cx, "Rename…");
    assert!(ws.read_with(cx, |ws, _| ws.side_visible && ws.side == super::Side::Files));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.tree.read(cx).name_typed(cx)).as_deref(), Some("one.ts"));
    // The frame after the box got the keyboard (no frame clock here).
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.simulate_input("first");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(root.join("src/first.ts").is_file() && !root.join("src/one.ts").exists(), "renamed, its extension kept");
    pick(cx, "Close");
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 1);
    // A file from elsewhere offers nothing that changes files.
    let outside = std::env::temp_dir().join(format!("oskl-outside-{}.txt", std::process::id()));
    std::fs::write(&outside, "x").unwrap();
    let labels = ws.read_with(cx, |ws, cx| ws.tree.read(cx).menu_elsewhere(&outside).into_iter().flatten().map(|i| i.0).collect::<Vec<_>>());
    std::fs::remove_file(&outside).ok();
    assert_eq!(labels, ["Reveal in Finder", "Open in Default App", "Copy Path"]);
}

#[gpui::test]
fn a_tab_with_changes_closes_after_asking_even_when_its_file_was_deleted(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("gone.txt"), "x\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("gone.txt"), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    ed.update_in(cx, |e, window, cx| window.focus(&e.focus_target(cx), cx));
    cx.simulate_input("edited ");
    std::fs::remove_file(root.join("gone.txt")).unwrap();
    ws.update_in(cx, |ws, _, cx| ws.on_fs_change([root.join("gone.txt")].into_iter().collect(), cx));
    // Closing asks; Don't Save closes it.
    ws.update_in(cx, |ws, window, cx| ws.close_active(&super::CloseTab, window, cx));
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, sel: &str| {
        cx.run_until_parked();
        let at = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} is on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 1, "asked first");
    click(cx, "dialog-button-Don't Save");
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 0, "Don't Save closed it");
    assert!(!root.join("gone.txt").exists());
    // Save writes it back, then closes.
    std::fs::write(root.join("gone.txt"), "x\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("gone.txt"), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    ed.update_in(cx, |e, window, cx| window.focus(&e.focus_target(cx), cx));
    cx.simulate_input("kept ");
    std::fs::remove_file(root.join("gone.txt")).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.close_active(&super::CloseTab, window, cx));
    click(cx, "dialog-button-Save");
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 0);
    assert_eq!(std::fs::read_to_string(root.join("gone.txt")).unwrap(), "kept x\n");
}

#[gpui::test]
fn the_split_with_the_keyboard_has_a_line_across_its_top(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    // One split: it has the line too, the same as with several.
    cx.run_until_parked();
    let first = ws.read_with(cx, |ws, _| ws.focused_pane);
    assert!(cx.debug_bounds(Box::leak(format!("pane-focus-line-{first}").into_boxed_str())).is_some());
    cx.simulate_keystrokes("cmd-\\");
    cx.run_until_parked();
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let second = ws.read_with(cx, |ws, _| ws.focused_pane);
    assert_ne!(first, second);
    let sel = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    assert!(cx.debug_bounds(sel(format!("pane-focus-line-{second}"))).is_some(), "the new split has the line");
    assert!(cx.debug_bounds(sel(format!("pane-focus-line-{first}"))).is_none(), "the other hasn't");
    // The empty split's page: what to do, not the recent projects (that's the no-project screen).
    assert!(cx.debug_bounds(sel(format!("start-screen-{second}"))).is_some());
    assert!(cx.debug_bounds("start-recent").is_none());
    // A click in the other one gives it the keyboard, and the line.
    let other = cx.debug_bounds(sel(format!("start-screen-{first}"))).unwrap().center();
    cx.simulate_click(other, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.focused_pane), first);
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds(sel(format!("pane-focus-line-{first}"))).is_some());
}

#[gpui::test]
fn live_server_serves_the_workspace_and_lives_in_the_status_bar(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::create_dir_all(root.join("pages")).unwrap();
    std::fs::create_dir_all(root.join("css")).unwrap();
    std::fs::write(root.join("pages/dashboard.html"), "<link rel=stylesheet href=../css/style.css><body>Hi</body>").unwrap();
    std::fs::write(root.join("css/style.css"), "body{}").unwrap();
    let labels = |cx: &mut VisualTestContext, p: std::path::PathBuf| ws.read_with(cx, |ws, cx| ws.tree.read(cx).menu_labels(&p));
    let page = labels(cx, root.join("pages/dashboard.html"));
    assert!(page.contains(&"Open in Browser") && page.contains(&"Open with Live Server") && page.contains(&"Rename…"), "{page:?}");
    assert!(labels(cx, root.join("pages")).contains(&"Start Live Server from Folder"));
    assert!(!labels(cx, root.join("css/style.css")).contains(&"Open with Live Server"));

    // An HTML file in front: Open in Browser and Go Live in the status bar.
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("pages/dashboard.html"), None, false, window, cx));
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, sel: &'static str| {
        cx.run_until_parked();
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} is on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    crate::live_server::OPENED.with(|o| o.borrow_mut().clear());
    click(cx, "status-open-browser");
    assert!(crate::live_server::OPENED.with(|o| o.borrow().is_empty()), "asks first: from disk its scripts would run");
    click(cx, "dialog-button-Open With Scripts");
    assert!(crate::live_server::OPENED.with(|o| o.borrow().last().is_some_and(|p| p.ends_with("pages/dashboard.html"))));
    click(cx, "status-go-live");
    // Served from the workspace folder: ../css/style.css still loads.
    let (port, served, entry) = ws.read_with(cx, |ws, _| ws.live.as_ref().map(|l| (l.port, l.root.clone(), l.entry.clone()))).expect("running");
    assert_eq!(served, root.canonicalize().unwrap());
    assert_eq!(entry, "/pages/dashboard.html");
    assert!(crate::live_server::OPENED.with(|o| o.borrow().last().cloned()) == Some(format!("http://127.0.0.1:{port}/pages/dashboard.html")));
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    use std::io::{Read, Write};
    write!(c, "GET /css/style.css HTTP/1.1\r\n\r\n").unwrap();
    let mut got = String::new();
    c.read_to_string(&mut got).unwrap();
    assert!(got.starts_with("HTTP/1.1 200") && got.ends_with("body{}"), "{got}");
    assert!(cx.debug_bounds("status-go-live").is_none(), "running: the bar shows its address instead");
    let scripts = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.live.as_ref().is_some_and(|l| l.scripts()));
    assert!(!scripts(cx), "off until turned on");
    click(cx, "status-live");
    click(cx, "live-scripts");
    assert!(scripts(cx));
    // Open in Browser, Without Scripts: served, and off again.
    click(cx, "status-open-browser");
    click(cx, "dialog-button-Open Without Scripts");
    assert!(!scripts(cx));
    assert!(crate::live_server::OPENED.with(|o| o.borrow().last().is_some_and(|p| p.starts_with("http://127.0.0.1"))));
    click(cx, "status-live");
    click(cx, "live-stop");
    assert!(ws.read_with(cx, |ws, _| ws.live.is_none()));
    // Or the × beside it.
    click(cx, "status-go-live");
    assert!(ws.read_with(cx, |ws, _| ws.live.is_some()));
    click(cx, "status-live-stop");
    assert!(ws.read_with(cx, |ws, _| ws.live.is_none()));
    // A folder with several pages and no index.html: the page picked opens.
    std::fs::write(root.join("pages/other.html"), "<body>Other</body>").unwrap();
    ws.update_in(cx, |ws, window, cx| {
        let front = ws.active.unwrap();
        ws.close_tab(front, true, window, cx);
        ws.go_live(root.join("pages"), window, cx);
    });
    click(cx, "dialog-button-other.html");
    assert_eq!(ws.read_with(cx, |ws, _| ws.live.as_ref().map(|l| l.entry.clone())).as_deref(), Some("/other.html"));
    ws.update(cx, |ws, cx| ws.stop_live(cx));
    assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() || port != crate::live_server::DEFAULT_PORT, "stopped");
}

#[gpui::test]
fn long_dialog_titles_wrap_inside_the_card(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let ask = crate::dialog::Ask {
        title: "Are you sure you want to DELETE the 6 untracked files? You can restore these files from the Trash.".into(),
        detail: "Are you sure you want to discard ALL changes in 28 files?\n\nThis is IRREVERSIBLE!".into(),
        buttons: vec!["Discard All 34 Files".into(), "Discard 28 Tracked Files".into()],
        danger: true,
        cancel_default: false,
        cancel_label: None,
        output: None,
        on_answer: std::rc::Rc::new(|_, _, _| {}),
    };
    ws.update_in(cx, |ws, window, cx| ws.open_ask(ask, window, cx));
    cx.run_until_parked();
    let card = cx.debug_bounds("dialog-card").expect("dialog shown");
    let title = cx.debug_bounds("dialog-title").expect("title shown");
    assert!(title.right() <= card.right(), "title stays inside: {title:?} vs {card:?}");
    assert!(title.size.height > gpui::px(24.), "and wraps onto more lines");
    let view = cx.update(|window, _| window.viewport_size());
    let (dx, dy) = ((card.center().x - view.width / 2.).abs(), (card.center().y - view.height / 2.).abs());
    assert!(dx < gpui::px(1.) && dy < gpui::px(1.), "centred in the window: {card:?} in {view:?}");
}

#[gpui::test]
fn find_works_in_diffs(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("printf 'alpha\\nbeta\\ngamma\\n' > a.txt && git add . && git commit -qm one");
        sh("printf 'alpha\\nbeta two\\ngamma\\nbeta three\\n' > a.txt && git add a.txt");
    });
    cx.run_until_parked();
    let count = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.find.read(cx).match_count());
    // Read-only diff (staged: HEAD ↔ index).
    let spec = crate::request::DiffSpec { path: "a.txt".into(), old_path: None, left: crate::git::Rev::Commit("HEAD".into()), right: crate::git::Rev::Index, back: None };
    ws.update_in(cx, |ws, window, cx| ws.open_diff(spec, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("beta");
    cx.run_until_parked();
    assert_eq!(count(cx), (3, Some(0)), "both sides searched: old beta, new beta two, beta three");
    assert!(ws.read_with(cx, |ws, cx| ws.find_target(cx).is_some()), "the bar shows on the diff");
    cx.simulate_keystrokes("enter");
    assert_eq!(count(cx).1, Some(1), "Enter goes to the next match");
    cx.simulate_keystrokes("escape");
    assert!(ws.read_with(cx, |ws, _| ws.find_on.is_none()));

    // Editable diff (working tree): the bar shows on its editor side.
    std::fs::write(ws.read_with(cx, |ws, cx| ws.root(cx)).join("a.txt"), "alpha\nbeta two\ngamma\nbeta three\nbeta four\n").unwrap();
    let spec = crate::request::DiffSpec { path: "a.txt".into(), old_path: None, left: crate::git::Rev::Index, right: crate::git::Rev::Working, back: None };
    ws.update_in(cx, |ws, window, cx| ws.open_diff(spec, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("four");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.find_target(cx).is_some()), "the bar shows on the editable diff too");
    assert_eq!(count(cx).0, 1);
}

#[gpui::test]
fn every_letter_types_in_the_commit_message(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        std::process::Command::new("sh").arg("-c").arg("git init -q -b main && echo a > a.txt").current_dir(dir).output().unwrap();
    });
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
    cx.run_until_parked();
    // A file selected in the list: its keys (s stages, d discards…) must not fire while typing.
    let click = |cx: &mut VisualTestContext, sel: &'static str| {
        cx.run_until_parked();
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "change-row-a.txt");
    ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.focus_commit_input(window, cx)));
    cx.run_until_parked();
    let letters = "abcdefghijklmnopqrstuvwxyz";
    for k in letters.chars() {
        cx.simulate_keystrokes(&k.to_string());
    }
    cx.simulate_keystrokes("space shift-g");
    cx.simulate_input(": /!");
    cx.run_until_parked();
    let msg = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).commit_input.read(cx).text());
    assert_eq!(msg, format!("{letters} G: /!"), "no shortcut fired, : / ! included");
    let staged = ws.read_with(cx, |ws, cx| ws.git.read(cx).status.staged.len());
    assert_eq!(staged, 0, "typing staged nothing");

    // The explorer's rename box: letters were already safe; : / ! are too now.
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Files, window, cx));
    let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("a.txt");
    ws.update(cx, |ws, cx| ws.tree.update(cx, |t, _| t.select(file)));
    cx.run_until_parked();
    cx.simulate_keystrokes("f2 cmd-a");
    cx.simulate_input("x: /!sdo");
    cx.run_until_parked();
    let name = ws.read_with(cx, |ws, cx| ws.tree.read(cx).naming_text(cx));
    assert_eq!(name.as_deref(), Some("x: /!sdo"));
}

#[gpui::test]
fn the_new_file_name_shows_while_typing(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    ws.update(cx, |ws, cx| {
        ws.tree.update(cx, |t, cx| {
            t.invalidate(&std::collections::HashSet::from([root.clone()]), cx);
            t.select(root.clone())
        })
    });
    ws.update_in(cx, |ws, window, cx| window.focus(&ws.tree.read(cx).focus_target(cx), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("a");
    cx.simulate_input("home");
    cx.run_until_parked();
    let input = ws.read_with(cx, |ws, cx| ws.tree.read(cx).naming_input()).expect("the name box");
    let (width, scrolled) = input.read_with(cx, |e, _| e.drawn_width());
    // An empty box used to get no width, so typing scrolled the name out of sight.
    assert!(width > 100., "the box spans the row: {width}");
    assert_eq!(scrolled, 0., "the name stays in view");
}

#[gpui::test]
fn a_comparison_is_searched_copied_from_and_acted_on(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("echo a > a.txt && git add . && git commit -qm one && git branch zeta && git branch alpha");
        sh("git switch -qc feature && mkdir -p lib/deep && printf 'first\\nNeedle here\\n' > lib/deep/b.txt && echo c > c.txt && echo top > top.txt && git add . && git commit -qm two && git switch -q main");
    });
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::Compare { base: None, other: "feature".into() }, window, cx));
    cx.run_until_parked();
    let page = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Commit(c) => c.clone(),
        _ => panic!("a comparison"),
    });
    let at = |cx: &mut VisualTestContext, sel: &str| {
        cx.run_until_parked();
        cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} is on screen")).center()
    };
    let click = |cx: &mut VisualTestContext, sel: &str| {
        let p = at(cx, sel);
        cx.simulate_click(p, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    let right_click = |cx: &mut VisualTestContext, p: gpui::Point<gpui::Pixels>| {
        cx.simulate_mouse_down(p, gpui::MouseButton::Right, gpui::Modifiers::none());
        cx.simulate_mouse_up(p, gpui::MouseButton::Right, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    let clipboard = |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    let shown = |cx: &mut VisualTestContext| page.read_with(cx, |p, cx| p.diff.as_ref().map(|d| d.read(cx).spec.path.clone()).unwrap_or_default());

    // The picker: the main branch first, narrowed as you type, picked with Enter.
    click(cx, "compare-base");
    let (main, alpha) = (at(cx, "compare-branch-main"), at(cx, "compare-branch-alpha"));
    assert!(main.y < alpha.y, "the main branch comes first");
    cx.simulate_input("zet");
    cx.run_until_parked();
    assert!(cx.debug_bounds("compare-branch-alpha").is_none(), "narrowed");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(page.read_with(cx, |p, _| p.compare.clone()), Some(("zeta".into(), "feature".into())));
    // Anything git knows can be typed; Esc leaves the comparison as it is.
    click(cx, "compare-base");
    cx.simulate_input("feature~1");
    let _ = at(cx, "compare-branch-feature~1");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("compare-picker").is_none());

    // ⌘F: the search finds changed lines in any file, shows the first, and Esc clears it.
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("needle");
    cx.run_until_parked();
    let found = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds("commit-file-b.txt").is_some() && cx.debug_bounds("commit-file-c.txt").is_none()
    };
    for _ in 0..100 {
        if found(cx) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(found(cx), "only the file with the line");
    assert_eq!(shown(cx), "lib/deep/b.txt");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let _ = at(cx, "commit-file-c.txt");

    // The right-click menus of the files.
    let c = at(cx, "commit-file-c.txt");
    right_click(cx, c);
    click(cx, "menu-Copy Relative Path");
    assert_eq!(clipboard(cx), "c.txt");
    right_click(cx, c);
    click(cx, "menu-Mark as Reviewed");
    assert!(cx.debug_bounds("menu-Copy Path").is_none(), "picking closes it");
    right_click(cx, c);
    click(cx, "menu-Mark as Not Reviewed");
    click(cx, "commit-file-b.txt");

    // The diff: a click gives it the keyboard, so ⌘C copies the line (not the commit's name).
    wait_for(cx, "the diff", |cx| cx.debug_bounds("diff-copy-path").is_some());
    click(cx, "diff-copy-path");
    assert_eq!(clipboard(cx), "lib/deep/b.txt");
    wait_for(cx, "its lines", |cx| cx.debug_bounds("diff-text-1-new").is_some());
    let text = at(cx, "diff-text-1-new");
    cx.simulate_click(text, gpui::Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(clipboard(cx), "Needle here");
    right_click(cx, text);
    click(cx, "menu-Copy Change");
    assert_eq!(clipboard(cx), "first\nNeedle here");
    right_click(cx, text);
    click(cx, "menu-Copy Path and Line");
    assert_eq!(clipboard(cx), "lib/deep/b.txt:2");
}

#[gpui::test]
fn compare_any_two_branches_and_come_back_from_a_diff(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("echo a > a.txt && git add . && git commit -qm one && git branch dev");
        sh("git switch -qc feature && echo b > b.txt && git add . && git commit -qm two && echo c > c.txt && git add . && git commit -qm three");
        sh("git switch -q main && echo m > m.txt && git add . && git commit -qm main-only");
    });
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, sel: &str| {
        cx.run_until_parked();
        let at = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} is on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    let page = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
            TabKind::Commit(c) => Some((c.read(cx).sha.clone(), c.read(cx).ahead_behind())),
            _ => None,
        })
    };
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::Compare { base: None, other: "feature".into() }, window, cx));
    cx.run_until_parked();
    assert_eq!(page(cx), Some(("main...feature".into(), Some((2, 1)))), "feature is 2 ahead, 1 behind main");

    // Either side can be any branch.
    click(cx, "compare-base");
    click(cx, "compare-branch-dev");
    assert_eq!(page(cx), Some(("dev...feature".into(), Some((2, 0)))));
    click(cx, "compare-swap");
    assert_eq!(page(cx), Some(("feature...dev".into(), Some((0, 2)))), "swapped: dev is 2 behind feature");
    click(cx, "compare-swap");

    // A file shows its diff beside the files; V checks it off and shows the next.
    let beside = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Commit(c) => c.read(cx).diff.as_ref().map(|d| d.read(cx).spec.path.clone()),
        _ => None,
    });
    assert_eq!(beside(cx).as_deref(), Some("b.txt"), "the first file shows at once");
    click(cx, "commit-file-c.txt");
    assert_eq!(beside(cx).as_deref(), Some("c.txt"));
    assert!(page(cx).is_some(), "still on the comparison");
    assert!(cx.debug_bounds("pr-mark-reviewed").is_some(), "Mark reviewed in the diff's header");
    cx.simulate_keystrokes("v");
    cx.run_until_parked();
    assert_eq!(beside(cx).as_deref(), Some("b.txt"), "on to the one left");
    let _ = cx.debug_bounds("compare-progress").expect("N of M reviewed");
    // Enter opens it in a tab of its own, which links back to this comparison.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(page(cx).is_none(), "the diff is showing");
    click(cx, "back-to-commit");
    assert_eq!(page(cx).map(|p| p.0), Some("dev...feature".into()), "back on the same comparison");
    let tabs = ws.read_with(cx, |ws, _| ws.tabs.iter().filter(|t| matches!(t.kind, TabKind::Commit(_))).count());
    assert_eq!(tabs, 1, "no second compare tab");

    // The list/tree switch is there (and switches back).
    click(cx, "files-as-tree");
    click(cx, "files-as-tree");
    click(cx, "commit-file-c.txt");
    assert_eq!(beside(cx).as_deref(), Some("c.txt"), "files still open in either view");

    // "Compare to…": pick the other branch in a popup, the current one listed first.
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::CompareTo("main".into()), window, cx));
    cx.run_until_parked();
    let listed = ws.read_with(cx, |ws, _| ws.cmd_items.iter().map(|i| i.label.clone()).collect::<Vec<_>>());
    assert_eq!(listed.first().map(String::as_str), Some("dev"), "after main itself is left out: {listed:?}");
    assert!(!listed.contains(&"main".to_string()), "no comparing a branch with itself");
    cx.simulate_input("feat");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(page(cx), Some(("feature...main".into(), Some((1, 2)))), "main compared to feature");
    // From the current branch too.
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::CompareTo("feature".into()), window, cx));
    cx.run_until_parked();
    let first = ws.read_with(cx, |ws, _| ws.cmd_items.first().map(|i| (i.label.clone(), i.detail.clone())));
    assert_eq!(first, Some(("main".into(), "current branch".into())));
    cx.simulate_keystrokes("escape");
    assert!(ws.read_with(cx, |ws, _| ws.cmd_mode.is_none()));
}

#[gpui::test]
fn ignored_env_files_are_found_by_go_to_file(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && printf '.env*\\n!.env.example\\n' > .gitignore && touch .env .env.example app.ts && mkdir -p api && touch api/.env.production");
    });
    cx.run_until_parked();
    let found = ws.read_with(cx, |ws, cx| ws.file_items(".env", cx).into_iter().map(|i| i.value).collect::<Vec<_>>());
    for f in [".env", ".env.example", "api/.env.production"] {
        assert!(found.contains(&f.to_string()), "{f} missing from {found:?}");
    }
}

#[gpui::test]
fn colours_get_swatches_and_env_values_stay_hidden(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("theme.ts"), "export const c = { bg: '#1e90ff', shadow: 'rgba(0,0,0,0.5)' };\nconst tag = '#notacolor';\n").unwrap();
    std::fs::write(root.join(".env"), "API_URL=https://example.com\nSECRET_KEY=abc123xyz\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("theme.ts"), None, false, window, cx));
    cx.run_until_parked();
    let theme_ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    let shown = |cx: &mut VisualTestContext, ed: &gpui::Entity<crate::editor::Editor>, r: usize| ed.read_with(cx, |e, _| e.shown_row(r).unwrap_or_default());
    assert_eq!(shown(cx, &theme_ed, 0), "export const c = { bg:   '#1e90ff', shadow:   'rgba(0,0,0,0.5)' };", "room for a swatch before each colour");
    assert_eq!(shown(cx, &theme_ed, 1), "const tag = '#notacolor';");

    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join(".env"), None, false, window, cx));
    cx.run_until_parked();
    let env = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    assert_eq!(shown(cx, &env, 0), "API_URL=https://example.com", "the cursor's line shows its value");
    assert_eq!(shown(cx, &env, 1), "SECRET_KEY=•••••••••");
    env.update(cx, |e, cx| e.go_to(1, 0, cx));
    cx.run_until_parked();
    assert_eq!(shown(cx, &env, 1), "SECRET_KEY=abc123xyz");
    assert_eq!(shown(cx, &env, 0), "API_URL=•••••••••••••••••••");
    assert_eq!(env.read_with(cx, |e, _| e.buf.text()), "API_URL=https://example.com\nSECRET_KEY=abc123xyz\n", "only the drawing changes");
}

#[gpui::test]
fn commits_with_secrets_ask_first(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("echo hi > a.txt && git add . && git commit -qm first");
        sh("printf \"const key = 'sk_live_51HxQabcdefghijklmnop';\\n\" > pay.ts && printf 'TOKEN=abc\\n' > .env.local && git add -A");
    });
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let commit = |cx: &mut VisualTestContext| ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.commit(Some("add payments".into()), false, false, window, cx)));
    commit(cx);
    cx.run_until_parked();
    let (title, detail, sel, n) = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| (a.ask.title.clone(), a.ask.detail.clone(), a.sel, a.ask.buttons.len()))).expect("asks before committing");
    assert_eq!(title, "This commit may include secrets");
    assert!(detail.contains(".env.local") && detail.contains("pay.ts:1") && detail.contains("Stripe"), "{detail}");
    assert!(!detail.contains("abcdefghijklmnop"), "the key itself isn't shown: {detail}");
    assert_eq!(sel, n, "Enter means Cancel here");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(git_out(&root, &["rev-list", "--count", "HEAD"]), "1", "cancelled: nothing committed");

    commit(cx);
    cx.run_until_parked();
    let at = cx.debug_bounds("dialog-button-Commit Anyway").expect("button on screen").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(git_out(&root, &["rev-list", "--count", "HEAD"]), "2", "Commit Anyway commits");
}

#[gpui::test]
fn markdown_tables_wrap_inside_their_cells(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let md = "| Service | Status | What was added |\n|---|---|---|\n\
| `acme-admin` | Updated | Stored KYC fields shown on the customer page, with the review history and who approved each change |\n\
| `acme-app`, `acme-banking`, `acme-custody`, `acme-infra`, `acme-ledger` | ✅ No change | — |\n\
| Tue 17 Nov | Done | Withdrawal fee and spread settings |\n";
    std::fs::write(root.join("README.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("README.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-shift-v");
    cx.run_until_parked();
    let b = |cx: &mut VisualTestContext, s: String| cx.debug_bounds(Box::leak(s.into_boxed_str())).unwrap_or_else(|| panic!("table cell on screen"));
    for r in 0..4 {
        for c in 0..3 {
            let cell = b(cx, format!("md-cell-1-{r}-{c}"));
            let text = b(cx, format!("md-cell-text-1-{r}-{c}"));
            assert!(text.right() <= cell.right() + gpui::px(0.5), "row {r} col {c}: text stays in its cell ({text:?} in {cell:?})");
            // Every row's columns line up.
            let first = b(cx, format!("md-cell-1-0-{c}"));
            assert!((cell.left() - first.left()).abs() < gpui::px(0.5), "row {r} col {c} lines up with the header");
        }
    }
    let row_h = |cx: &mut VisualTestContext, r: usize| b(cx, format!("md-cell-text-1-{r}-0")).size.height;
    assert!(row_h(cx, 2) > row_h(cx, 3) * 1.5, "the long list of names wraps onto more lines");
    let width = |cx: &mut VisualTestContext, c: usize| b(cx, format!("md-cell-1-0-{c}")).size.width;
    assert!(width(cx, 1) < width(cx, 2), "a short column takes less room than a long one");

    // Wide enough that the page stops at its readable width: the table still fills it.
    for w in [1100., 1600., 2400.] {
        cx.simulate_resize(gpui::size(gpui::px(w), gpui::px(900.)));
        cx.run_until_parked();
        let table: f32 = (0..3).map(|c| width(cx, c) / gpui::px(1.)).sum();
        let page = cx.debug_bounds("preview-page").unwrap().size.width / gpui::px(1.) - 80.;
        assert!(table > page - 6., "at {w}px the table spans the page ({table} of {page}px), not its narrowest");
        let last = b(cx, "md-cell-1-3-0".into());
        let page = cx.debug_bounds("preview-markdown").unwrap();
        assert!(last.bottom() < page.bottom(), "at {w}px every row is shown, none cut off");
    }
}

#[gpui::test]
fn markdown_tables_keep_their_width_beside_an_editor_at_any_width(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let md = "CHECKPOINT, (tracking starts here)\n\n# Sync Report\n\n**Pulled:** 2026-11-02 15:36:52 UTC (updated from the 09:30 pull) · all twelve `shop-*` repositories fast-forwarded to `origin` (nothing ahead).\n\n\
| Repository | Branch | Before → After | New commits |\n|---|---|---|---|\n\
| shop-retail | dev | d9a1f4d → f02532f | 1 (+ 1 merge) |\n| shop-shared | dev | 3f71b28 → fdbf457 | 1 (+ 1 merge) |\n\
| shop-banking | dev | a8e334d → 08d0e26 | 3 (+ 1 merge) |\n| shop-ledger | dev | 348c44f → 08c9f74 | 2 (+ 1 merge) |\n\n\
No change in `admin`, `app`, `custody`, `infra`, `trading`, and none in `pricing` on either `main` or `dev`.\n\nStill not merged:\n\n\
| Repository | Branch | What |\n|---|---|---|\n\
| shop-tracker | ETA-Completion | Target dates for the remaining scope (updated today, still a branch) |\n\
| shop-infra | chore/US-DEP-FIAT-001-dev-banking-zand-uat | Dev banking on the sandbox, webhook IP allowlist |\n\
| shop-ledger | feature/history-fee-rows | Fee recorded per trade and withdrawal, including zero fees (updated today, 1947634) |\n\n---\n\n## 1. Balances (`shop-retail`)\n\n* **Read from the ledger.** The web routes the balances request to the ledger.\n";
    std::fs::write(root.join("report.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("report.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-k v");
    cx.run_until_parked();
    let b = |cx: &mut VisualTestContext, s: String| cx.debug_bounds(Box::leak(s.into_boxed_str()));
    let mut w = 1300.;
    while w <= 2300. {
        cx.simulate_resize(gpui::size(gpui::px(w), gpui::px(1000.)));
        cx.run_until_parked();
        let page = b(cx, "preview-page".into()).expect("the preview").size.width / gpui::px(1.) - 80.;
        for (table, cols, rows) in [(1, 4, 5), (2, 3, 4)] {
            let width: f32 = (0..cols).map(|c| b(cx, format!("md-cell-{table}-0-{c}")).unwrap_or_else(|| panic!("table {table}")).size.width / gpui::px(1.)).sum();
            // As wide as the page, or as its own text needs when that is less.
            let needs = if table == 1 { 520. } else { page };
            assert!(width > page.min(needs) - 6. || width >= cols as f32 * 90. && page < cols as f32 * 90., "window {w}: table {table} is {width}px on a {page}px page");
            let last = b(cx, format!("md-cell-{table}-{}-0", rows - 1)).unwrap();
            let text = b(cx, format!("md-cell-text-{table}-{}-0", rows - 1)).unwrap();
            assert!(text.bottom() <= last.bottom() + gpui::px(0.5), "window {w}: table {table}'s last row isn't cut off");
        }
        w += 37.;
    }
}

#[gpui::test]
fn markdown_preview_draws_mermaid_diagrams(cx: &mut TestAppContext) {
    use crate::theme;
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("flow.md"), "```mermaid\nflowchart LR\n  A[Order] --> B{Paid?}\n  B -->|yes| C[Ship]\n```\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("flow.md"), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    cx.simulate_keystrokes("cmd-k v");
    cx.run_until_parked();
    let shown = cx.debug_bounds("md-mermaid-1").expect("the diagram is drawn");
    assert!(shown.size.width > gpui::px(100.) && shown.size.height > gpui::px(20.), "{shown:?}");
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    let file = preview.read_with(cx, |v, _| v.diagrams_shown())[0].clone();

    // Broken while typing: the error and the source show, and the old picture is freed.
    ed.update(cx, |e, cx| e.set_text("```mermaid\nflowchart LR\n  A[Order] -->\n```\n", cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    if cx.debug_bounds("md-mermaid-error-1").is_some() {
        assert!(!file.exists(), "the replaced diagram's file is gone");
    }
    // Fixed again: drawn again.
    ed.update(cx, |e, cx| e.set_text("```mermaid\nsequenceDiagram\n  Shop->>Bank: Pay\n```\n", cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert!(cx.debug_bounds("md-mermaid-1").is_some(), "a sequence diagram now");

    // Another theme while the preview is open: the diagram is drawn again in its colors.
    let old = preview.read_with(cx, |v, _| v.diagrams_shown());
    let old_bg = theme::bg_editor();
    let other = if theme::current() == theme::Theme::Light { theme::Theme::Default } else { theme::Theme::Light };
    ws.update(cx, |ws, cx| ws.set_theme(other, cx));
    cx.update(|window, cx| {
        window.refresh();
        let _ = cx;
    });
    preview.update_in(cx, |v, window, cx| v.refresh(window, cx));
    assert_eq!(preview.read_with(cx, |v, _| (v.diagrams_waiting(), v.diagrams_shown())), (0, old.clone()), "while the new one is drawn, the old one shows");
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    cx.run_until_parked();
    let new = preview.read_with(cx, |v, _| v.diagrams_shown());
    assert!(theme::bg_editor() != old_bg);
    assert_eq!(old.len(), 1);
    assert_ne!(new[0], old[0], "a new picture, in the new theme's colors");
    // Until it has loaded, the old one stays to cover for it (nothing moves meanwhile).
    assert!(new.len() == 1 || new[1] == old[0], "{new:?}");
    assert_eq!(preview.read_with(cx, |v, _| v.diagrams_waiting()), 0, "never the placeholder once a picture was shown");
    let line = theme::fg_dim().to_rgb();
    let hex = format!("#{:02x}{:02x}{:02x}", (line.r * 255.).round() as u8, (line.g * 255.).round() as u8, (line.b * 255.).round() as u8);
    assert!(std::fs::read_to_string(&new[0]).unwrap().contains(&hex), "its lines in the new theme's {hex}");
}

#[gpui::test]
fn csv_files_preview_as_a_table_that_follows_edits(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("people.csv"), "name,city,note\nAda,London,\"likes, commas\"\nGrace,NYC,\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("people.csv"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-k v");
    let preview = || ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    }));
    let preview = { cx.run_until_parked(); preview() }.expect("a table preview opens beside it");
    wait_for(cx, "the table", |cx| preview.read_with(cx, |v, cx| v.table_state(cx)).is_some());
    assert_eq!(preview.read_with(cx, |v, cx| v.table_state(cx)).map(|t| (t.0, t.1)), Some((3, 3)), "a header and two rows, three columns");
    // Typing in the file: the table follows.
    let ed = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Editor(e) => Some(e.clone()),
        _ => None,
    })).unwrap();
    ed.update(cx, |e, cx| e.replace_range(0..0, "a,b,c,d\n", cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    wait_for(cx, "the table to follow", |cx| preview.read_with(cx, |v, cx| v.table_state(cx)).is_some_and(|t| t.0 == 4 && t.1 == 4));
    let area = cx.debug_bounds("table").expect("the table on screen");
    ws.update_in(cx, |ws, window, cx| ws.pinch(crate::pinch::Pinch { magnify: 0.5, at: area.center() }, window, cx));
    cx.run_until_parked();
    assert_eq!(preview.read_with(cx, |v, cx| v.table_state(cx)).unwrap().2, 1.5, "pinch zooms it");

    // A column as wide as its longest cell, and the last one reached at any interface zoom.
    ed.update(cx, |e, cx| e.set_text(&format!("a,b,c,d\n1,2,3,{}\n", "long ".repeat(40)), cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    let table = preview.read_with(cx, |v, _| v.table()).unwrap();
    wait_for(cx, "the wide column", |cx| table.read_with(cx, |t, _| t.width(3)) > 1000.);
    crate::ui::set_scale(1.25);
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let area = cx.debug_bounds("table").unwrap();
    table.read_with(cx, |t, _| {
        let all = (52. + (0..4).map(|c| t.width(c)).sum::<f32>()) * t.zoom;
        let pane = area.size.width / gpui::px(1.) / 1.25;
        assert!((t.max_sideways() - (all - pane)).abs() < 1., "{} of {all} in {pane}", t.max_sideways());
    });
    crate::ui::set_scale(1.);
}

#[gpui::test]
fn pdfs_open_as_their_pages(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let page = |n: usize| format!("{} 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj\n", n);
    let pdf = format!("%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>endobj\n{}{}trailer<</Root 1 0 R>>\n%%EOF\n", page(3), page(4));
    std::fs::write(root.join("two.pdf"), pdf).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("two.pdf"), None, false, window, cx));
    cx.run_until_parked();
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("a PDF opens as a preview, not text");
    assert_eq!(preview.read_with(cx, |v, cx| v.pdf_pages(cx)), Some(2));
}

#[gpui::test]
fn database_items_open_in_one_preview_tab_until_kept(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    // A saved connection (nothing listens there: the tabs show their error, as offline).
    let mut conn = crate::db::Conn::new(crate::db::Kind::MongoDb);
    conn.port = 1;
    crate::db::save(&conn, None).unwrap();
    let id = conn.id.clone();
    let data = |c: &str| crate::db_view::Open::Data { conn: id.clone(), path: vec!["db".into(), c.into()] };
    let db_tabs = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.tabs.iter().filter(|t| matches!(t.kind, TabKind::Db(_))).map(|t| t.preview).collect::<Vec<_>>());
    ws.update_in(cx, |ws, window, cx| ws.open_db(data("a"), true, window, cx));
    ws.update_in(cx, |ws, window, cx| ws.open_db(data("b"), true, window, cx));
    cx.run_until_parked();
    assert_eq!(db_tabs(cx), [true], "one click each: the preview tab is replaced");
    ws.update_in(cx, |ws, window, cx| ws.open_db(data("b"), false, window, cx));
    assert_eq!(db_tabs(cx), [false], "a double click keeps it");
    ws.update_in(cx, |ws, window, cx| ws.open_db(data("c"), true, window, cx));
    ws.update_in(cx, |ws, window, cx| ws.open_db(data("d"), true, window, cx));
    cx.run_until_parked();
    assert_eq!(db_tabs(cx), [false, true], "the kept one stays; one preview beside it");
}

#[gpui::test]
fn previews_copy_what_is_selected(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let preview = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.tabs.iter().rev().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    }));
    let copied = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("cmd-c");
        cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default()
    };
    let drag = |cx: &mut VisualTestContext, from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>| {
        cx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };

    // Markdown: a drag over a paragraph; ⌘A the page (a table's cells by tabs, code by lines).
    std::fs::write(root.join("note.md"), "# Title\n\nFirst para with **bold** and [a link](https://example.com).\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\nlet x = 1;\nlet y = 2;\n```\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("note.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-k v");
    wait_for(cx, "the page", |cx| cx.debug_bounds("md-para-0").is_some());
    let para = cx.debug_bounds("md-para-0").unwrap();
    drag(cx, para.origin + gpui::point(gpui::px(1.), gpui::px(4.)), gpui::point(para.right() - gpui::px(1.), para.top() + gpui::px(4.)));
    assert_eq!(copied(cx), "First para with bold and a link.", "a drag over the paragraph");
    cx.simulate_keystrokes("cmd-a");
    assert_eq!(copied(cx), "Title\nFirst para with bold and a link.\na\tb\n1\t2\nlet x = 1;\nlet y = 2;", "⌘A: the whole page");
    // A click starts afresh: nothing selected.
    cx.simulate_click(para.center(), gpui::Modifiers::none());
    assert!(preview(cx).unwrap().read_with(cx, |v, cx| v.selected_text(cx)).is_empty());

    // CSV: a range of cells, by tabs and lines.
    std::fs::write(root.join("people.csv"), "name,city\nAda,London\nGrace,NYC\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("people.csv"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-k v");
    wait_for(cx, "the table", |cx| preview(cx).is_some_and(|p| p.read_with(cx, |v, _| v.table()).is_some()) && cx.debug_bounds("table").is_some());
    let table = preview(cx).unwrap().read_with(cx, |v, _| v.table()).unwrap();
    let c = cx.debug_bounds("table").unwrap().center();
    cx.simulate_click(c, gpui::Modifiers::none());
    table.update(cx, |t, cx| {
        t.sel = Some((1, 0));
        t.sel_end = Some((2, 1));
        cx.notify();
    });
    assert_eq!(copied(cx), "Ada\tLondon\nGrace\tNYC");
    cx.simulate_keystrokes("cmd-a");
    assert_eq!(copied(cx), "name\tcity\nAda\tLondon\nGrace\tNYC");

    // PDF: a drag along the first line of text, then a double click on a word.
    let content = "BT /F1 20 Tf 20 150 Td (Hello brave world) Tj 0 -40 Td (Second line here) Tj ET";
    let objs = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>".to_string(),
        format!("<</Length {}>>stream\n{content}\nendstream", content.len()),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string(),
    ];
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj{o}endobj\n", i + 1));
    }
    let xref = pdf.len();
    pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1));
    for o in offsets {
        pdf.push_str(&format!("{o:010} 00000 n \n"));
    }
    pdf.push_str(&format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1));
    std::fs::write(root.join("text.pdf"), pdf).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("text.pdf"), None, false, window, cx));
    wait_for(cx, "the page", |cx| cx.debug_bounds("pdf-page-0").is_some());
    let page = cx.debug_bounds("pdf-page-0").unwrap();
    let at = |u: f32, v: f32| page.origin + gpui::point(page.size.width * u, page.size.height * v);
    drag(cx, at(0.02, 0.22), at(0.98, 0.22));
    assert_eq!(copied(cx).trim(), "Hello brave world", "a drag along the line");
    cx.simulate_event(gpui::MouseDownEvent { position: at(0.26, 0.22), button: gpui::MouseButton::Left, click_count: 2, ..Default::default() });
    cx.simulate_event(gpui::MouseUpEvent { position: at(0.26, 0.22), button: gpui::MouseButton::Left, click_count: 2, ..Default::default() });
    assert_eq!(copied(cx), "brave", "a double click: the word");

    // Word: ⌘A copies the document (pages scrolled away too).
    crate::office::tests::zip(&root.join("memo.docx"), &[(
        "word/document.xml",
        r#"<w:document><w:body><w:p><w:r><w:t>Dear team</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>Name</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Qty</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>Thanks</w:t></w:r></w:p></w:body></w:document>"#,
    )]);
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("memo.docx"), None, false, window, cx));
    wait_for(cx, "the document", |cx| cx.debug_bounds("docx").is_some());
    let c = cx.debug_bounds("docx").unwrap().center();
    cx.simulate_click(c, gpui::Modifiers::none());
    cx.simulate_keystrokes("cmd-a");
    assert_eq!(copied(cx), "Dear team\nName\tQty\nThanks");
}

#[gpui::test]
fn spreadsheet_cells_select_and_columns_resize(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    crate::office::tests::zip(&root.join("book.xlsx"), &[
        ("xl/workbook.xml", r#"<workbook><sheets><sheet name="S" r:id="rId1"/></sheets></workbook>"#),
        ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>short</t></is></c><c r="B1" t="inlineStr"><is><t>a long piece of text that does not fit in its cell at all</t></is></c></row></sheetData></worksheet>"#),
    ]);
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("book.xlsx"), None, false, window, cx));
    let preview = || ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    }));
    let preview = { cx.run_until_parked(); preview() }.expect("opens");
    wait_for(cx, "the sheet", |cx| preview.read_with(cx, |v, _| v.table()).is_some());
    let table = preview.read_with(cx, |v, _| v.table()).unwrap();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    // Dragging B's right edge 100 points makes it 100 points wider.
    let before = table.read_with(cx, |t, _| t.width(1));
    let edge = cx.debug_bounds("tbl-resize-1").expect("B's edge").center();
    cx.simulate_mouse_down(edge, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(edge + gpui::point(gpui::px(50.), gpui::px(0.)), Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    cx.simulate_mouse_move(edge + gpui::point(gpui::px(100.), gpui::px(0.)), Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    cx.simulate_mouse_up(edge + gpui::point(gpui::px(100.), gpui::px(0.)), gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    let after = table.read_with(cx, |t, _| t.width(1));
    assert!((after - before - 100.).abs() < 1., "{before} → {after}");
    // A click selects the cell; arrows move it.
    let below = edge + gpui::point(gpui::px(-20.), gpui::px(24.));
    cx.simulate_click(below, gpui::Modifiers::none());
    assert_eq!(table.read_with(cx, |t, _| t.sel), Some((0, 1)));
    assert_eq!(table.read_with(cx, |t, _| t.cell_text(0, 1)), "a long piece of text that does not fit in its cell at all");
    cx.simulate_keystrokes("down right");
    assert_eq!(table.read_with(cx, |t, _| t.sel), Some((1, 2)));
}

#[gpui::test]
fn pictures_fit_the_pane_and_pinch_to_zoom(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    // A 40×10 PNG.
    let hex = "89504e470d0a1a0a0000000d49484452000000280000000a080200000049f88b070000001a49444154789c635068681810c4306af1a8c5a3168f5a4c2e02002703c210a404bfbc0000000049454e44ae426082";
    let png: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
    std::fs::write(root.join("wide.png"), png).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("wide.png"), None, false, window, cx));
    cx.run_until_parked();
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("a picture opens in a preview");
    let area = cx.debug_bounds("preview-image").expect("the picture's pane");
    let zoom = |cx: &mut VisualTestContext| preview.read_with(cx, |v, _| v.page_zoom());
    let pinch = |cx: &mut VisualTestContext, magnify: f32| {
        ws.update_in(cx, |ws, window, cx| ws.pinch(crate::pinch::Pinch { magnify, at: area.center() }, window, cx));
        cx.run_until_parked();
    };
    pinch(cx, -0.5);
    assert_eq!(zoom(cx), 1., "fitted is as small as it gets");
    for _ in 0..20 {
        pinch(cx, 0.035);
    }
    assert!((1.9..2.1).contains(&zoom(cx)), "zoomed to {}", zoom(cx));
    assert!(cx.debug_bounds("image-zoom").is_some(), "the zoom is shown");
    click_on(cx, "image-zoom");
    assert_eq!(zoom(cx), 1., "a click fits it again");
}

#[gpui::test]
fn a_diagram_opens_in_its_own_tab_to_zoom_and_move_around(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    // Tall: it fills the pane's height and leaves room beside it.
    let steps: String = (0..12).map(|i| format!("  S{i} --> S{}\n", i + 1)).collect();
    std::fs::write(root.join("doc.md"), format!("# Title\n\n```mermaid\nflowchart TD\n{steps}```\n")).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_preview(root.join("doc.md"), None, false, false, window, cx));
    cx.run_until_parked();
    let previews = |cx: &mut VisualTestContext| -> Vec<gpui::Entity<crate::preview::PreviewView>> {
        ws.read_with(cx, |ws, _| ws.tabs.iter().filter_map(|t| match &t.kind { TabKind::Preview(v) => Some(v.clone()), _ => None }).collect())
    };
    let page = previews(cx)[0].clone();
    let open = (0..20).map(|i| &*Box::leak(format!("md-mermaid-open-{i}").into_boxed_str())).find(|id| cx.debug_bounds(id).is_some()).expect("the diagram's button");
    click_on(cx, open);
    cx.run_until_parked();
    let tab = previews(cx).get(1).expect("it opened in a tab").clone();
    assert_eq!(tab.read_with(cx, |v, _| (v.kind, v.title())), (crate::preview::Kind::Diagram, "Diagram doc.md".to_string()));
    // The frame after the pane was measured (no frame clock here).
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let (pane, fitted) = (cx.debug_bounds("preview-image").unwrap(), cx.debug_bounds("picture").expect("drawn"));
    assert!(fitted.size.height <= pane.size.height && fitted.size.width < pane.size.width, "fitted: {fitted:?} in {pane:?}");

    // The button zooms around the middle; dragging moves it, no further than its edges.
    for _ in 0..4 {
        click_on(cx, "image-zoom-in");
    }
    let big = cx.debug_bounds("picture").unwrap();
    assert!((big.size.height / fitted.size.height - 1.25f32.powi(4)).abs() < 0.01);
    assert!((big.center().y - fitted.center().y).abs() < gpui::px(2.), "{big:?} from {fitted:?}");
    let at = pane.center();
    let to = at + gpui::point(gpui::px(0.), gpui::px(40.));
    cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!((cx.debug_bounds("picture").unwrap().origin.y - big.origin.y - gpui::px(40.)).abs() < gpui::px(1.), "it followed the pointer");
    cx.simulate_keystrokes("0");
    assert_eq!(cx.debug_bounds("picture").unwrap(), fitted, "0 fits it again");
    cx.simulate_keystrokes("+ +");
    assert!(tab.read_with(cx, |v, _| v.page_zoom()) > 1.5);

    // Asked for again: the tab it has. The page closes without taking the tab's drawing with it.
    ws.update_in(cx, |ws, window, cx| ws.open_diagram(root.join("doc.md"), tab.read(cx).diagram.clone(), window, cx));
    assert_eq!(previews(cx).len(), 2);
    ws.update_in(cx, |ws, window, cx| {
        let ix = ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Preview(v) if *v == page)).unwrap();
        ws.close_tab(ix, true, window, cx);
    });
    cx.run_until_parked();
    assert!(tab.read_with(cx, |v, _| v.diagrams_shown().iter().all(|f| f.is_file()) && !v.diagrams_shown().is_empty()));
}

#[gpui::test]
fn pinching_the_preview_magnifies_it_without_rewrapping(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let mut md = String::from("# Title\n\n");
    md.push_str(&"A long paragraph that wraps over several lines in the preview, so we can see it keeps its line breaks. ".repeat(6));
    md.push_str("\n\n");
    for i in 0..20 {
        md.push_str(&format!("Paragraph {i} with some words to read.\n\n"));
    }
    md.push_str("```mermaid\nflowchart LR\n  A[Basket] --> B{Paid?}\n  B -->|yes| C[Ship]\n```\n");
    std::fs::write(root.join("doc.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("doc.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-k v");
    cx.run_until_parked();
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    let zoom = |cx: &mut VisualTestContext| preview.read_with(cx, |v, _| v.page_zoom());
    let pinch = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, magnify: f32| {
        ws.update_in(cx, |ws, window, cx| ws.pinch(crate::pinch::Pinch { magnify, at }, window, cx));
        cx.run_until_parked();
    };
    let page = cx.debug_bounds("preview-markdown").expect("the page");
    let para = cx.debug_bounds("md-para-0").expect("the long paragraph");
    let diagram = cx.debug_bounds("md-mermaid-1").expect("the diagram");

    // Over the editor beside it: nothing. Pinching in at 100%: nothing (it's the least).
    pinch(cx, gpui::point(page.left() - gpui::px(100.), page.center().y), 0.5);
    pinch(cx, page.center(), -0.3);
    assert_eq!(zoom(cx), 1., "100% is as small as it gets");

    // Out, in small steps like a real pinch, over the long paragraph.
    let at = para.center();
    for _ in 0..20 {
        pinch(cx, at, 0.035);
    }
    let z = zoom(cx);
    assert!((1.9..2.1).contains(&z), "zoomed to {z}");
    // Pure magnification: the paragraph is just bigger, with the same lines (same height ratio).
    let big = cx.debug_bounds("md-para-0").unwrap();
    let (wr, hr) = (big.size.width / para.size.width, big.size.height / para.size.height);
    assert!((wr - z).abs() < 0.03 && (hr - z).abs() < 0.03, "{z}x: width {wr:.3}x, height {hr:.3}x (lines kept)");
    let dbig = cx.debug_bounds("md-mermaid-1").unwrap();
    assert!((dbig.size.width / diagram.size.width - z).abs() < 0.05, "the diagram too");
    // The spot under the fingers is still under them.
    let rel_before = (at.y - para.top()) / para.size.height;
    let rel_now = (at.y - big.top()) / big.size.height;
    assert!((rel_before - rel_now).abs() < 0.05, "{rel_before:.2} → {rel_now:.2}");
    // Scrolls both ways, as far as the zoomed page goes.
    let (_, max) = preview.read_with(cx, |v, _| v.page_scroll());
    assert!(max.x > gpui::px(100.) && max.y > gpui::px(100.), "{max:?}");

    // Pinching back stops at 100%, the page exactly as it was.
    for _ in 0..40 {
        pinch(cx, at, -0.05);
    }
    assert_eq!(zoom(cx), 1.);
    let back = cx.debug_bounds("md-para-0").unwrap();
    assert!((back.size.width - para.size.width).abs() < gpui::px(1.) && (back.size.height - para.size.height).abs() < gpui::px(1.), "{para:?} → {back:?}");
    let (off, _) = preview.read_with(cx, |v, _| v.page_scroll());
    assert_eq!(off.x, gpui::px(0.), "no sideways scroll left over");

    // The label resets it in one click.
    for _ in 0..10 {
        pinch(cx, at, 0.05);
    }
    let label = cx.debug_bounds("preview-zoom").expect("shows how much").center();
    cx.simulate_click(label, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(zoom(cx), 1.);
}

#[gpui::test]
fn zoomed_diagrams_never_disappear(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    // A big diagram (small text once fitted to the page) and a small one.
    let mut big = String::from("```mermaid\nflowchart TD\n");
    for i in 0..40 {
        big.push_str(&format!("  N{i}[Step number {i} of the long flow] --> N{}[Step number {} of the long flow]\n", i + 1, i + 1));
    }
    big.push_str("```\n\n```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n");
    std::fs::write(root.join("d.md"), big).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("d.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-shift-v");
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
    };
    settle(cx);
    let page = cx.debug_bounds("preview-markdown").expect("the page");
    let at = gpui::point(page.center().x, page.top() + gpui::px(200.));
    // Something is drawn for each diagram near the screen: never blank, never failed.
    let check = |cx: &mut VisualTestContext, when: &str| {
        for id in [1, 2] {
            let blank: &'static str = Box::leak(format!("md-mermaid-blank-{id}").into_boxed_str());
            let failed: &'static str = Box::leak(format!("md-mermaid-failed-{id}").into_boxed_str());
            let shown: &'static str = Box::leak(format!("md-mermaid-{id}").into_boxed_str());
            if cx.debug_bounds(shown).is_some() {
                assert!(cx.debug_bounds(failed).is_none(), "{when}: diagram {id} failed to draw");
            }
            let _ = blank;
        }
    };
    let blank_now = |cx: &mut VisualTestContext| cx.debug_bounds("md-mermaid-blank-1").is_some();
    assert!(!blank_now(cx), "drawn once loaded");
    // Pinch out to 4x and back, pausing now and then (when a sharper picture is drawn).
    let mut z = 1.;
    for step in 0..60 {
        let magnify = if step < 30 { 0.05 } else { -0.05 };
        ws.update_in(cx, |ws, window, cx| ws.pinch(crate::pinch::Pinch { magnify, at }, window, cx));
        z = (z * (1. + magnify)).clamp(1., 4.);
        // Mid-pinch: only stretched, so the picture on screen stays.
        cx.run_until_parked();
        assert!(!blank_now(cx), "pinching at {z:.2}x: blank");
        if step % 7 == 6 {
            // A pause: a sharper picture is drawn; the old one shows until it's ready.
            cx.executor().advance_clock(std::time::Duration::from_millis(250));
            cx.run_until_parked();
            assert!(!blank_now(cx), "paused at {z:.2}x: blank while the sharper picture loads");
            settle(cx);
            assert!(!blank_now(cx), "paused at {z:.2}x: blank after it loaded");
        }
        check(cx, &format!("{z:.2}x"));
    }
}

#[gpui::test]
fn only_diagrams_near_the_screen_are_drawn(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let mut md = String::new();
    for i in 0..12 {
        md.push_str(&format!("## Part {i}\n\n"));
        md.push_str(&"Some words to read before the diagram.\n\n".repeat(12));
        md.push_str(&format!("```mermaid\nflowchart TD\n  A{i}[Start] --> B{i}[Step]\n  B{i} --> C{i}[End]\n```\n\n"));
    }
    std::fs::write(root.join("long.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("long.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-shift-v");
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
    };
    settle(cx);
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    let decoded = |cx: &mut VisualTestContext| preview.read_with(cx, |v, _| v.pictures_decoded());
    let top = decoded(cx);
    assert!((1..12).contains(&top), "the ones near the top are drawn, not all 12 ({top})");
    // A couple of screens down and back: nothing near the top was freed on the way, so
    // nothing has to be drawn again (it would be blank meanwhile).
    let screen = cx.debug_bounds("preview-markdown").expect("the page").size.height / gpui::px(1.);
    preview.update(cx, |v, cx| v.scroll_page_to(screen * 2., cx));
    settle(cx);
    let down = decoded(cx);
    assert!(down >= top, "the top ones are kept a while ({down} after {top})");
    preview.update(cx, |v, cx| v.scroll_page_to(0., cx));
    settle(cx);
    assert_eq!(decoded(cx), down, "back at the top: the same pictures, none freed or redrawn");
    // Scrolled to the end: those are drawn, the top ones freed.
    let max = preview.read_with(cx, |v, _| v.page_scroll().1.y / gpui::px(1.));
    preview.update(cx, |v, cx| v.scroll_page_to(max, cx));
    settle(cx);
    let end = decoded(cx);
    assert!((1..12).contains(&end), "only those near the end now ({end})");
    // Read with the keyboard: the arrows a line at a time, Page Down a screen, Home the top.
    preview.update(cx, |v, cx| v.scroll_page_to(0., cx));
    settle(cx);
    let page = cx.debug_bounds("preview-markdown").unwrap().center();
    cx.simulate_click(page, gpui::Modifiers::none());
    let y = |cx: &mut VisualTestContext| -(preview.read_with(cx, |v, _| v.page_scroll().0.y) / gpui::px(1.));
    cx.simulate_keystrokes("down down");
    settle(cx);
    assert_eq!(y(cx), 80., "two lines down");
    cx.simulate_keystrokes("up");
    settle(cx);
    assert_eq!(y(cx), 40.);
    cx.simulate_keystrokes("pagedown");
    settle(cx);
    assert!(y(cx) > 200., "a screen down: {}", y(cx));
    cx.simulate_keystrokes("end");
    settle(cx);
    assert_eq!(y(cx), max, "the end");
    cx.simulate_keystrokes("home");
    settle(cx);
    assert_eq!(y(cx), 0.);
}

#[gpui::test]
fn previews_follow_markdown_and_show_pictures(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("README.md"), "# Hello\n\nSome **bold** text.\n").unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(64u32.to_be_bytes());
    png.extend(32u32.to_be_bytes());
    std::fs::write(root.join("icon.png"), &png).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("README.md"), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    let previews = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.tabs.iter().filter_map(|t| match &t.kind {
            TabKind::Preview(v) => Some((v.read(cx).title(), v.read(cx).block_count())),
            _ => None,
        }).collect::<Vec<_>>())
    };
    cx.simulate_keystrokes("cmd-k v");
    cx.run_until_parked();
    assert_eq!(previews(cx), vec![("Preview README.md".to_string(), 2)]);
    assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2, "beside, in a new split");
    assert!(ws.read_with(cx, |ws, _| ws.active_editor()) == Some(ed.clone()), "typing stays in the editor");
    assert!(cx.debug_bounds("preview-markdown").is_some(), "drawn");

    ed.update(cx, |e, cx| e.go_to(2, 19, cx));
    cx.simulate_input("\n\n## More");
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(previews(cx)[0].1, 3, "follows the editor as you type");

    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("icon.png"), None, false, window, cx));
    cx.run_until_parked();
    assert!(previews(cx).iter().any(|(t, _)| t == "icon.png"), "pictures open as pictures: {:?}", previews(cx));
    assert!(cx.debug_bounds("preview-image").is_some());
}

#[gpui::test]
fn hovering_a_function_shows_its_signature_and_docs(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::create_dir_all(root.join("lib")).unwrap();
    std::fs::write(root.join("lib/money.ts"), "/**\n * Formats cents as money.\n * @param cents - the amount\n */\nexport function formatMoney(cents: number, currency = 'EUR'): string {\n  return '';\n}\n").unwrap();
    std::fs::write(root.join("util.ts"), "export const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));\n").unwrap();
    let src = "import { formatMoney } from './lib/money';\n\n// Shows a label.\nfunction show(v: number) {\n  return formatMoney(v) + clamp(v, 0, 1) + nothing;\n}\nshow(1);\n";
    let file = root.join("app.ts");
    std::fs::write(&file, src).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    let card = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.hover_card());
    let pos = |needle: &str, nth: usize| {
        let byte = src.match_indices(needle).nth(nth).unwrap().0;
        src[..byte].chars().count() + 1
    };
    let key = |cx: &mut VisualTestContext, at: usize| {
        ed.update(cx, |e, cx| {
            let (r, c) = e.buf.pos_to_rc(at);
            e.go_to(r, c, cx)
        });
        cx.simulate_keystrokes("cmd-k cmd-i");
        cx.run_until_parked();
    };

    // ⌘K ⌘I on a call of an imported function: its declaration and docs from the other file.
    key(cx, pos("formatMoney", 1));
    assert_eq!(card(cx), Some(("function formatMoney(cents: number, currency = 'EUR'): string".into(), "Formats cents as money.".into())));
    assert!(cx.debug_bounds("hover-card").is_some());
    cx.simulate_keystrokes("right");
    assert_eq!(card(cx), None, "moving the cursor closes it");

    // Not imported: found across the project in the background.
    key(cx, pos("clamp", 0));
    assert_eq!(card(cx).map(|c| c.0).as_deref(), Some("const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n))"));
    cx.simulate_keystrokes("escape");
    assert_eq!(card(cx), None, "Esc closes it");
    key(cx, pos("nothing", 0));
    assert_eq!(card(cx), None, "nothing to show for an unknown name");

    // The mouse resting on a name opens it; moving off closes it.
    let rest = |cx: &mut VisualTestContext, p: gpui::Point<gpui::Pixels>| {
        cx.simulate_mouse_move(p, None, gpui::Modifiers::none());
        cx.executor().advance_clock(std::time::Duration::from_millis(400));
        cx.run_until_parked();
    };
    let show = ed.read_with(cx, |e, _| e.point_of(pos("show", 1))).expect("on screen");
    rest(cx, show);
    assert_eq!(card(cx), Some(("function show(v: number)".into(), "Shows a label.".into())), "a function in this file");
    rest(cx, gpui::point(show.x, show.y + gpui::px(300.)));
    assert_eq!(card(cx), None, "off the name closes it");
    let keyword = ed.read_with(cx, |e, _| e.point_of(pos("function", 0))).unwrap();
    rest(cx, keyword);
    assert_eq!(card(cx), None, "keywords have no card");

    // The place under the docs goes to the declaration.
    key(cx, pos("formatMoney", 1));
    let place = cx.debug_bounds("hover-card-place").expect("where it's declared");
    cx.simulate_click(place.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    let at = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap().read_with(cx, |e, _| (e.path.clone(), e.cursor_rc()));
    assert_eq!(at, (Some(root.join("lib/money.ts")), (4, 16)));
}

#[gpui::test]
fn typescript_problems_open_a_readable_card(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("a.tsx"), "const b = <Button title=\"x\" />;\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.tsx"), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    let diag = crate::editor::Diag {
        row: 0,
        col: 11,
        end_row: 0,
        end_col: 17,
        severity: crate::editor::Severity::Error,
        message: "Type '{ title: string; }' is not assignable to type 'IntrinsicAttributes & ButtonProps'. [TS2322]\n  Property 'onPress' is missing in type '{ title: string; }' but required in type 'ButtonProps'.".into(),
        source: "ts".into(),
    };
    ed.update(cx, |e, cx| e.set_diagnostics(vec![diag], cx));
    cx.run_until_parked();
    // The mouse on the underline opens the card; moving away closes it. (This gpui keeps
    // old debug bounds between frames, so "closed" is checked on the editor.)
    let open = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.problem_card_open());
    let spot = ed.read_with(cx, |e, _| e.problem_spots()).first().copied().expect("problem drawn");
    cx.simulate_mouse_move(spot.center(), None, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(open(cx) && cx.debug_bounds("problem-card").is_some(), "hover opens the card");
    cx.simulate_mouse_move(gpui::point(spot.left() + gpui::px(4.), spot.top() + gpui::px(200.)), None, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(!open(cx), "and moving away closes it");
    // ⌘K ⌘I opens it from the keyboard; Esc closes it.
    ed.update(cx, |e, cx| e.go_to(0, 12, cx));
    cx.simulate_keystrokes("cmd-k cmd-i");
    cx.run_until_parked();
    assert!(open(cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!open(cx));
}

#[gpui::test]
fn a_file_opens_in_its_default_app_and_a_web_page_asks_first(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    for f in ["a.pdf", "b.txt", "page.html"] {
        std::fs::write(root.join(f), "x").unwrap();
    }
    std::fs::create_dir_all(root.join("dir")).unwrap();
    let opened = || crate::live_server::OPENED.with(|o| std::mem::take(&mut *o.borrow_mut()));
    let labels = |cx: &mut VisualTestContext, f: &str| ws.read_with(cx, |ws, cx| ws.tree.read(cx).menu_labels(&root.join(f)));
    assert!(labels(cx, "a.pdf").contains(&"Open in Default App"));
    assert!(!labels(cx, "dir").contains(&"Open in Default App") && !labels(cx, "page.html").contains(&"Open in Default App"));

    // In the explorer: the selected file. Elsewhere: the one in front.
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("b.txt"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("alt-cmd-o");
    cx.run_until_parked();
    assert_eq!(opened(), [root.join("b.txt").to_string_lossy()]);
    ws.update_in(cx, |ws, window, cx| {
        ws.tree.update(cx, |t, _| t.select(root.join("a.pdf")));
        window.focus(&ws.tree.read(cx).focus_target(cx), cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("alt-cmd-o");
    cx.run_until_parked();
    assert_eq!(opened(), [root.join("a.pdf").to_string_lossy()]);

    ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::OpenDefault(root.join("page.html")), window, cx));
    cx.run_until_parked();
    assert!(opened().is_empty() && cx.debug_bounds("dialog-button-Open Without Scripts").is_some(), "its scripts would run in the browser");
}

#[gpui::test]
fn explorer_creates_renames_copies_moves_and_asks_before_deleting(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("a.ts"), "a").unwrap();
    std::fs::write(root.join("b.ts"), "b").unwrap();
    let tree = ws.read_with(cx, |ws, _| ws.tree.clone());
    tree.update(cx, |t, cx| {
        t.invalidate(&std::collections::HashSet::from([root.clone()]), cx);
        t.reveal(&root.join("a.ts"), cx);
    });
    let rows = tree.read_with(cx, |t, _| t.row_names());
    let project = root.file_name().unwrap().to_string_lossy().to_string();
    assert_eq!(rows.first(), Some(&(0, project)), "the project folder is its own row");
    assert!(rows.contains(&(1, "src".to_string())), "files sit under it");
    ws.update_in(cx, |ws, window, cx| window.focus(&ws.tree.read(cx).focus_target(cx), cx));
    let select = |cx: &mut gpui::VisualTestContext, p: std::path::PathBuf| tree.update(cx, |t, _| t.select(p));

    // New file at the root (root row selected), typed into the name box.
    select(cx, root.clone());
    cx.simulate_keystrokes("a");
    cx.simulate_input("new.ts");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(root.join("new.ts").is_file(), "created");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone())), Some(root.join("new.ts")), "and opened");

    // Rename: the name box selects the name without the extension.
    ws.update_in(cx, |ws, window, cx| window.focus(&ws.tree.read(cx).focus_target(cx), cx));
    select(cx, root.join("new.ts"));
    cx.simulate_keystrokes("f2");
    cx.simulate_input("renamed");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(root.join("renamed.ts").is_file() && !root.join("new.ts").exists());
    assert_eq!(ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone())), Some(root.join("renamed.ts")), "the open tab follows");

    // Copy a.ts into src, then again (gets a Finder-style name).
    select(cx, root.join("a.ts"));
    cx.simulate_keystrokes("cmd-c");
    select(cx, root.join("src"));
    cx.simulate_keystrokes("cmd-v");
    select(cx, root.join("src"));
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(std::fs::read_to_string(root.join("src/a.ts")).unwrap(), "a");
    assert!(root.join("src/a copy.ts").is_file() && root.join("a.ts").is_file());

    // Cut renamed.ts into src: moved, and its tab follows.
    select(cx, root.join("renamed.ts"));
    cx.simulate_keystrokes("cmd-x");
    select(cx, root.join("src"));
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    assert!(root.join("src/renamed.ts").is_file() && !root.join("renamed.ts").exists());
    assert_eq!(ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone())), Some(root.join("src/renamed.ts")));

    // Delete asks first; Cancel leaves the file alone.
    ws.update_in(cx, |ws, window, cx| window.focus(&ws.tree.read(cx).focus_target(cx), cx));
    select(cx, root.join("b.ts"));
    cx.simulate_keystrokes("cmd-backspace");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asks before moving to the Trash");
    cx.simulate_keystrokes("escape");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_none()), "Esc cancels");
    cx.run_until_parked();
    assert!(root.join("b.ts").is_file());
}

#[gpui::test]
fn several_repos_pick_one_in_source_control_and_folders_join_the_workspace(cx: &mut TestAppContext) {
    let init = |dir: &std::path::Path, file: &str| {
        std::fs::create_dir_all(dir).unwrap();
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh(&format!("echo one > {file} && git add . && git commit -qm first"));
        sh(&format!("echo two > {file}"));
    };
    // A plain folder holding two projects, each its own repository.
    let (ws, cx) = setup_with(cx, |root| {
        init(&root.join("api"), "server.ts");
        init(&root.join("apps/web"), "page.tsx");
    });
    cx.run_until_parked();
    let names = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.repos.iter().map(|r| r.read(cx).name()).collect::<Vec<_>>());
    let shown = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.git.read(cx).name());
    assert_eq!(names(cx), vec!["api", "web"], "both found, nested ones too");
    assert_eq!(shown(cx), "api");
    let changed = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.git.read(cx).status.unstaged.iter().map(|c| c.path.clone()).collect::<Vec<_>>());
    assert_eq!(changed(cx), vec!["server.ts"]);

    // The Review queue lists both; a repository's row makes it the one in use.
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, sel: &str| {
        cx.run_until_parked();
        let at = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel} is on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    assert!(cx.debug_bounds("repo-row-api").is_some(), "api in the queue");
    click(cx, "repo-row-web");
    assert_eq!(shown(cx), "web");
    assert_eq!(changed(cx), vec!["page.tsx"], "web's changes");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).repo_name(cx)), "web", "commits go to web");
    // So does the workspace button's menu, in every mode.
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Databases, window, cx));
    click(cx, "title-project");
    click(cx, "repo-item-api");
    assert_eq!(shown(cx), "api");
    click(cx, "title-project");
    click(cx, "repo-item-web");
    assert_eq!(shown(cx), "web");
    // History has the same choice.
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::History, window, cx));
    click(cx, "history-repo-0");
    assert_eq!(shown(cx), "api");
    click(cx, "history-repo-1");
    assert_eq!(shown(cx), "web");
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Git, window, cx));
    cx.run_until_parked();

    // Add a folder from elsewhere: a second root in the explorer, its repo in the picker.
    let other = std::env::temp_dir().join(format!("oskl-added-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&other);
    init(&other, "lib.rs");
    ws.update_in(cx, |ws, window, cx| ws.add_folder(other.clone(), window, cx));
    cx.run_until_parked();
    let other = other.canonicalize().unwrap();
    assert_eq!(names(cx).len(), 3);
    assert_eq!(shown(cx), "web", "adding keeps the picked repo");
    let roots = ws.read_with(cx, |ws, cx| ws.tree.read(cx).row_names().into_iter().filter(|(d, _)| *d == 0).map(|(_, n)| n).collect::<Vec<_>>());
    assert_eq!(roots.len(), 2, "two roots in the explorer: {roots:?}");
    assert!(ws.read_with(cx, |ws, cx| ws.snapshot(cx).folders == vec![other.clone()]), "remembered in the session");
    ws.update_in(cx, |ws, window, cx| ws.remove_folder(&other, window, cx));
    cx.run_until_parked();
    assert_eq!(names(cx), vec!["api", "web"]);
    std::fs::remove_dir_all(&other).ok();
}

#[gpui::test]
fn arrows_in_a_review_stop_on_folders_and_the_diff_waits_for_a_file(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("echo r > root.txt && git add . && git commit -qm one && git switch -qc feature");
        sh("mkdir lib src && echo a > lib/a.txt && echo b > src/b.txt && echo c > src/c.txt && echo z > z.txt && git add . && git commit -qm two");
    });
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&crate::request::Request::Compare { base: Some("main".into()), other: "feature".into() }, window, cx));
    cx.run_until_parked();
    let page = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Commit(c) => c.clone(),
        _ => panic!("the comparison is in front"),
    });
    let click = |cx: &mut VisualTestContext, sel: &'static str| {
        cx.run_until_parked();
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} is on screen")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    let press = |cx: &mut VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };
    // The folder the keyboard is on, and the file whose diff shows.
    let now = |cx: &mut VisualTestContext| page.read_with(cx, |p, cx| (p.on_folder().map(|f| f.0).unwrap_or_default(), p.diff.as_ref().map(|d| d.read(cx).spec.path.clone()).unwrap_or_default()));
    let is = |folder: &str, file: &str| (folder.to_string(), file.to_string());
    if cx.debug_bounds("commit-folder-src").is_none() {
        click(cx, "files-as-tree");
    }

    // lib / a.txt, src / b.txt c.txt, z.txt. Closing src leaves the keyboard on it.
    click(cx, "commit-file-a.txt");
    click(cx, "commit-folder-src");
    assert!(cx.debug_bounds("commit-file-b.txt").is_none(), "closed");
    click(cx, "commit-file-a.txt");
    press(cx, "down");
    assert_eq!(now(cx), is("src", "lib/a.txt"), "on the closed folder, a.txt's diff still there");
    press(cx, "v");
    assert!(page.read_with(cx, |p, _| p.reviewed.is_empty()), "V checks no file from a folder");
    press(cx, "down");
    assert_eq!(now(cx), is("", "z.txt"), "past it: the next file shows");
    // Back up, → opens it, ↓ goes inside, ← climbs out then closes it, Enter opens it again.
    press(cx, "up right down");
    assert_eq!(now(cx), is("", "src/b.txt"));
    press(cx, "left");
    assert_eq!(now(cx), is("src", "src/b.txt"));
    press(cx, "left");
    assert!(cx.debug_bounds("commit-file-b.txt").is_none(), "closed with ←");
    press(cx, "enter");
    assert!(cx.debug_bounds("commit-file-b.txt").is_some(), "opened with Enter");
    press(cx, "up up up up");
    assert_eq!(now(cx), is("lib", "lib/a.txt"), "the top row is a folder too");
    click(cx, "files-as-tree");
}

#[gpui::test]
fn a_repositorys_row_is_taller_than_a_files_and_counts_its_changes(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        std::process::Command::new("sh").arg("-c").arg("git init -q -b main && for i in $(seq 100 180); do echo a > f$i.txt; done").current_dir(dir).output().unwrap();
    });
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    ws.update(cx, |ws, cx| {
        (ws.side, ws.side_visible) = (super::Side::Files, true);
        cx.notify();
    });
    cx.run_until_parked();
    let name = root.file_name().unwrap().to_string_lossy().to_string();
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let repo = leak(format!("tree-row-{name}"));
    wait_for(cx, "the changed files' count", |cx| cx.debug_bounds(leak(format!("tree-changed-{name}"))).is_some());
    let (top, file) = (cx.debug_bounds(repo).unwrap(), cx.debug_bounds("tree-row-f100.txt").expect("the first file"));
    assert!(top.size.height > file.size.height * 1.5, "{top:?} {file:?}");
    assert!(file.top() >= top.bottom(), "the files start under it");
    // The last file, far below, is scrolled to; then the top again.
    ws.update_in(cx, |ws, window, cx| window.focus(&ws.tree.read(cx).focus_target(cx), cx));
    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    let last = cx.debug_bounds("tree-row-f180.txt").expect("scrolled to the last file");
    assert!(last.bottom() <= cx.update(|w, _| w.viewport_size().height), "{last:?}");
    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert!(cx.debug_bounds("tree-row-f100.txt").is_some(), "back at the top");
}

#[gpui::test]
fn explorer_keeps_the_keyboard_after_real_clicks(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("a.ts"), "const a = 1;\n").unwrap();
    std::fs::write(root.join("b.ts"), "b\n").unwrap();
    ws.update_in(cx, |ws, window, cx| {
        ws.side = super::Side::Files;
        ws.side_visible = true;
        ws.tree.update(cx, |t, cx| t.invalidate(&std::collections::HashSet::from([root.clone()]), cx));
        cx.notify();
        let _ = window;
    });
    cx.run_until_parked();
    let click = |cx: &mut gpui::VisualTestContext, sel: &'static str, count: usize| {
        cx.run_until_parked();
        let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} is on screen")).center();
        for n in 1..=count {
            cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n, first_mouse: false });
            cx.simulate_event(gpui::MouseUpEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: n });
        }
        cx.run_until_parked();
    };
    let tree_focused = |cx: &mut gpui::VisualTestContext| ws.update_in(cx, |ws, window, cx| gpui::Focusable::focus_handle(&ws.tree, cx).is_focused(window));
    let active = |cx: &mut gpui::VisualTestContext| ws.read_with(cx, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone()));

    // One click: the file shows, the keyboard stays in the explorer.
    click(cx, "tree-row-a.ts", 1);
    assert_eq!(active(cx), Some(root.join("a.ts")), "previewed");
    assert!(tree_focused(cx), "single click keeps the keyboard in the explorer");
    cx.simulate_keystrokes("cmd-c");
    click(cx, "tree-row-src", 1);
    cx.simulate_keystrokes("cmd-v");
    assert!(root.join("src/a.ts").is_file(), "⌘C ⌘V copied the file, not text");
    assert_eq!(std::fs::read_to_string(root.join("a.ts")).unwrap(), "const a = 1;\n");

    // The + button: the name box gets the typing.
    click(cx, "tree-row-a.ts", 1);
    click(cx, "tree-new-file", 1);
    cx.simulate_input("fresh.ts");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(root.join("fresh.ts").is_file(), "typed into the name box");
    click(cx, "tree-new-folder", 1);
    cx.simulate_input("lib");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(root.join("lib").is_dir());

    // Delete from a clicked row asks, and never touches the open file's text.
    click(cx, "tree-row-b.ts", 1);
    cx.simulate_keystrokes("cmd-backspace");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "⌘⌫ asks to move b.ts to the Trash");
    let at = cx.debug_bounds("dialog-button-Cancel").expect("Cancel on screen").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(tree_focused(cx), "the keyboard goes back to the explorer");

    // Double click: the cursor goes into the file.
    click(cx, "tree-row-b.ts", 2);
    assert_eq!(active(cx), Some(root.join("b.ts")));
    assert!(!tree_focused(cx));
    assert!(ws.update_in(cx, |ws, window, cx| gpui::Focusable::focus_handle(&ws.active_editor().unwrap(), cx).is_focused(window)), "double click puts the cursor in the file");
}

#[gpui::test]
fn folding_skips_hidden_lines_and_brackets_autoclose(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("fold.rs");
    std::fs::write(&file, "fn a() {\n    one();\n    two();\n}\nfn b() {}\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    let row = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.cursor_rc().0);
    ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(0));
    cx.simulate_keystrokes("alt-cmd-[");
    assert!(ed.read_with(cx, |e, _| e.is_folded(0)));
    cx.simulate_keystrokes("down");
    assert_eq!(row(cx), 3, "↓ jumps over the folded body");
    cx.simulate_keystrokes("up");
    assert_eq!(row(cx), 0);
    cx.simulate_keystrokes("alt-cmd-]");
    assert!(!ed.read_with(cx, |e, _| e.is_folded(0)));
    cx.simulate_keystrokes("down cmd-right");
    cx.simulate_input("(");
    assert!(ed.read_with(cx, |e, _| e.buf.line(1)).ends_with("one();()"), "( auto-closes");
}

#[gpui::test]
fn word_wrap_moves_by_screen_rows_and_toggles(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("long.txt");
    let long = (0..400).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" ");
    std::fs::write(&file, format!("{long}\nnext\n")).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    let rc = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.cursor_rc());
    ed.update(cx, |e, _| e.buf.sel = crate::buffer::Sel::at(0));
    cx.simulate_keystrokes("down");
    assert_eq!(rc(cx).0, 1, "no wrap: ↓ goes to the next line");
    cx.simulate_keystrokes("up alt-z");
    cx.run_until_parked();
    assert!(crate::editor::word_wrap());
    let segs = ed.read_with(cx, |e, _| e.seg_starts(0).len());
    assert!(segs > 2, "the long line wraps into several rows ({segs})");
    cx.simulate_keystrokes("down");
    let (row, col) = rc(cx);
    assert_eq!(row, 0, "wrapped: ↓ stays in the same line, one screen row down");
    assert!(col > 0);
    cx.simulate_keystrokes("alt-z");
    cx.run_until_parked();
    assert!(!crate::editor::word_wrap());
    assert_eq!(ed.read_with(cx, |e, _| e.seg_starts(0).len()), 1);
}

#[gpui::test]
fn ctrl_cmd_letters_scroll_without_moving_cursor(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("long.txt");
    std::fs::write(&file, (0..300).map(|i| format!("line {i}\n")).collect::<String>()).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file, None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).expect("editor open");
    let head = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.buf.sel.head);
    let start = head(cx);
    let top = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.scroll_top());
    cx.simulate_keystrokes("ctrl-cmd-k ctrl-cmd-k ctrl-cmd-k");
    assert!(top(cx) > 0., "⌃⌘K scrolls the view down");
    let scrolled = top(cx);
    cx.simulate_keystrokes("ctrl-cmd-i");
    assert!(top(cx) < scrolled, "⌃⌘I scrolls back up");
    assert_eq!(head(cx), start, "⌃⌘K/I leave the cursor where it is");
    cx.simulate_keystrokes("ctrl-alt-k");
    assert_ne!(head(cx), start, "⌃⌥K is ↓ and moves the cursor");
}

#[gpui::test]
fn cmd_backslash_splits(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let panes = |ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.panes.len());
    assert_eq!(panes(&ws, cx), 1);
    cx.simulate_keystrokes("cmd-\\ escape");
    assert_eq!(panes(&ws, cx), 2, "⌘\\ splits right");
    cx.simulate_keystrokes("cmd-shift-\\ escape");
    assert_eq!(panes(&ws, cx), 3, "⌘⇧\\ splits down");
}

#[gpui::test]
fn focus_wraps_like_reading_past_the_edges(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    // A 2×2 grid: left | right, each cut top / bottom.
    cx.simulate_keystrokes("cmd-\\ escape");
    let tr = ws.read_with(cx, |ws, _| ws.focused_pane);
    let tl = ws.read_with(cx, |ws, _| ws.panes.iter().map(|p| p.id).find(|id| *id != tr).unwrap());
    ws.update_in(cx, |ws, window, cx| {
        ws.set_focused_pane(tl);
        ws.split(false, window, cx);
    });
    let bl = ws.read_with(cx, |ws, _| ws.focused_pane);
    ws.update_in(cx, |ws, window, cx| {
        ws.set_focused_pane(tr);
        ws.split(false, window, cx);
    });
    let br = ws.read_with(cx, |ws, _| ws.focused_pane);
    cx.run_until_parked();
    let go = |cx: &mut gpui::VisualTestContext, from: usize, keys: &str| {
        ws.update(cx, |ws, _| ws.set_focused_pane(from));
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        ws.read_with(cx, |ws, _| ws.focused_pane)
    };
    assert_eq!(go(cx, tr, "cmd-alt-right"), bl, "→ at the right edge: next row, leftmost");
    assert_eq!(go(cx, br, "cmd-alt-right"), tl, "→ past the last row: back to the first");
    assert_eq!(go(cx, bl, "cmd-alt-left"), tr, "← at the left edge: row above, rightmost");
    assert_eq!(go(cx, tl, "cmd-alt-left"), br, "← past the first row: the last one");
    assert_eq!(go(cx, bl, "cmd-alt-down"), tr, "↓ at the bottom: next column, top");
    assert_eq!(go(cx, br, "cmd-alt-down"), tl, "↓ past the last column: the first");
    assert_eq!(go(cx, tr, "cmd-alt-up"), bl, "↑ at the top: column before, bottom");
    assert_eq!(go(cx, tl, "cmd-alt-up"), br);
    assert_eq!(go(cx, tl, "cmd-alt-right"), tr, "inside the grid nothing changes");
    assert_eq!(go(cx, tl, "cmd-alt-down"), bl);

    // Uneven: the right column cut once more (three rows on the right, two on the left).
    ws.update_in(cx, |ws, window, cx| {
        ws.set_focused_pane(br);
        ws.split(false, window, cx);
    });
    let br2 = ws.read_with(cx, |ws, _| ws.focused_pane);
    cx.run_until_parked();
    assert_eq!(go(cx, tr, "cmd-alt-right"), bl, "the split under the right edge's bottom is the next row");
    assert_eq!(go(cx, br2, "cmd-alt-right"), tl);
    assert_eq!(go(cx, bl, "cmd-alt-down"), tr);
}

#[gpui::test]
fn moving_a_file_only_goes_to_a_split_really_on_that_side(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("a.txt"), "a\n").unwrap();
    // Left split cut in two (top / bottom), right split full height — like the screenshot.
    cx.simulate_keystrokes("cmd-\\ escape");
    let right = ws.read_with(cx, |ws, _| ws.focused_pane);
    let left = ws.read_with(cx, |ws, _| ws.panes.iter().map(|p| p.id).find(|id| *id != right).unwrap());
    ws.update_in(cx, |ws, window, cx| {
        ws.set_focused_pane(left);
        ws.split(false, window, cx);
        ws.set_focused_pane(right);
        ws.open_file(root.join("a.txt"), None, false, window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-alt-shift-down");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.len(), 4, "nothing below the right split: it splits down");
        let holder = ws.panes.iter().find(|p| !p.items.is_empty()).unwrap().id;
        assert!(holder != left && holder != right, "file went to the new split, not bottom-left");
    });
    // Now there's a split right below: moving up goes back into it, no new split.
    cx.simulate_keystrokes("cmd-alt-shift-up");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.panes.len(), 4);
        assert_eq!(ws.pane(right).unwrap().items.len(), 1, "back in the right split");
    });
}

#[gpui::test]
fn the_graphs_branch_choice_is_remembered_per_project(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false");
        sh("echo a > a.txt && git add . && git commit -qm one && git branch java && git branch auth");
    });
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    // Pick two branches, as the filter does.
    ws.update(cx, |ws, cx| ws.repo.update(cx, |r, cx| {
        r.graph_only = vec!["main".into(), "java".into()];
        r.refresh_log(cx);
    }));
    ws.update(cx, |ws, cx| ws.save_session(cx));

    // Closed and opened again: the same pick.
    let (ws2, cx2) = open_workspace(cx, root.clone());
    ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
    cx2.run_until_parked();
    let scope = ws2.read_with(cx2, |ws, cx| (ws.repo.read(cx).graph_all, ws.repo.read(cx).graph_only.clone()));
    assert_eq!(scope, (false, vec!["main".to_string(), "java".to_string()]));

    // "All branches" too; back to Auto saves nothing.
    ws2.update(cx2, |ws, cx| ws.repo.update(cx, |r, _| {
        r.graph_all = true;
        r.graph_only.clear();
    }));
    ws2.update(cx2, |ws, cx| ws.save_session(cx));
    let saved = crate::session::load(&root).unwrap().graph;
    assert_eq!((saved.len(), saved[0].all), (1, true));
    ws2.update(cx2, |ws, cx| ws.repo.update(cx, |r, _| r.graph_all = false));
    ws2.update(cx2, |ws, cx| ws.save_session(cx));
    assert!(crate::session::load(&root).unwrap().graph.is_empty(), "Auto is the default");
}

#[gpui::test]
fn session_restores_splits_and_files(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(root.join("b.txt"), "bee\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), Some(3), false, window, cx));
    cx.simulate_keystrokes("cmd-\\ escape");
    ws.update_in(cx, |ws, window, cx| {
        ws.open_file(root.join("b.txt"), None, false, window, cx);
        ws.save_session(cx);
    });
    // A brand-new window for the same project comes back the same.
    let (ws2, cx2) = open_workspace(cx, root.clone());
    ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
    cx2.run_until_parked();
    ws2.read_with(cx2, |ws, cx| {
        assert_eq!(ws.panes.len(), 2, "both splits restored");
        let files: Vec<String> = ws
            .tabs
            .iter()
            .filter_map(|t| match &t.kind {
                super::TabKind::Editor(e) => e.read(cx).path.as_ref().map(|p| p.file_name().unwrap().to_string_lossy().to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(files.len(), 2);
        assert!(files.contains(&"a.txt".into()) && files.contains(&"b.txt".into()));
        let a = ws.tabs.iter().find_map(|t| match &t.kind {
            super::TabKind::Editor(e) if e.read(cx).path.as_ref().is_some_and(|p| p.ends_with("a.txt")) => Some(e.read(cx).cursor_rc()),
            _ => None,
        });
        assert_eq!(a, Some((2, 0)), "cursor line restored");
    });
}

#[gpui::test]
fn saving_asks_when_another_program_changed_the_file(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("a.txt");
    std::fs::write(&file, "one\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(file.clone(), None, false, window, cx));
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    ed.update(cx, |e, cx| e.apply_format("mine\n", cx));
    std::fs::write(&file, "theirs\n").unwrap();
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n", "nothing written before the answer");
    cx.update(|window, _| window.refresh());
    click_on(cx, "dialog-button-Keep Mine");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
    ed.update(cx, |e, cx| e.apply_format("mine again\n", cx));
    std::fs::write(&file, "theirs again\n").unwrap();
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    click_on(cx, "dialog-button-Use Theirs");
    cx.run_until_parked();
    assert_eq!((ed.read_with(cx, |e, _| e.text()), std::fs::read_to_string(&file).unwrap()), ("theirs again\n".into(), "theirs again\n".into()));
}

#[gpui::test]
fn a_query_and_an_unsent_request_come_back(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("plan.md"), "# Plan\n").unwrap();
    ws.update_in(cx, |ws, window, cx| {
        ws.open_preview(root.join("plan.md"), None, false, false, window, cx);
        ws.open_api(crate::api_view::ApiOpen::New { coll: None, folder: None, req: None }, false, window, cx);
    });
    cx.run_until_parked();
    ws.update(cx, |ws, cx| {
        let Some(super::TabKind::Api(v)) = ws.active.map(|a| &ws.tabs[a].kind) else { panic!("a request tab") };
        v.clone().update(cx, |v, cx| v.set_url("http://localhost:1/kept", cx));
        ws.save_session(cx);
    });
    let (ws2, cx2) = open_workspace(cx, root.clone());
    ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
    cx2.run_until_parked();
    ws2.read_with(cx2, |ws, cx| {
        assert!(ws.tabs.iter().any(|t| matches!(&t.kind, super::TabKind::Preview(_))), "the page");
        assert!(ws.tabs.iter().any(|t| matches!(&t.kind, super::TabKind::Api(v) if v.read(cx).url_text(cx) == "http://localhost:1/kept")), "the request, as typed");
    });
}

#[gpui::test]
fn the_selected_tab_is_always_in_view(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    for i in 0..40 {
        let p = root.join(format!("a-rather-long-file-name-number-{i:02}.txt"));
        std::fs::write(&p, "x").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.open_file(p, None, false, window, cx));
    }
    cx.run_until_parked();
    let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
    let inside = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let list = cx.debug_bounds(Box::leak(format!("tab-row-{pane}").into_boxed_str())).expect("the tabs");
        let tid = ws.read_with(cx, |ws, _| ws.pane(pane).unwrap().active.unwrap());
        let row = cx.debug_bounds(Box::leak(format!("chip-sel-{pane}-{tid}").into_boxed_str())).expect("the selected tab");
        (list, row)
    };
    let (list, row) = inside(cx);
    assert!(row.right() <= list.right() + gpui::px(1.) && row.left() >= list.left() - gpui::px(1.), "the last opened is in view: {row:?} in {list:?}");
    // The first: scrolled back to it.
    cx.simulate_keystrokes("cmd-1");
    let (list, row) = inside(cx);
    assert!(row.left() >= list.left() - gpui::px(1.) && row.right() <= list.right() + gpui::px(1.), "the first is in view: {row:?} in {list:?}");
}

/// The open database tab.
/// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
#[gpui::test]
fn a_mongodb_document_is_edited_in_place(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    let (ws, cx) = setup(cx);
    let id = live_mongo_docs("edit_docs", 1, cx);
    let conn = crate::db::load().into_iter().find(|c| c.id == id).unwrap();
    let read_back = |conn: &crate::db::Conn| {
        let q = crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, "db.edit_docs.findOne({})".into()));
        futures::executor::block_on(q).unwrap()[0].trees.clone().unwrap()[0].text(crate::db::TextStyle::Shell)
    };
    ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "edit_docs".into()] }, false, window, cx));
    let tab = db_tab(&ws, cx).expect("a data tab");
    wait_for(cx, "the document", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
    let dbl = |cx: &mut VisualTestContext, sel: &str| {
        let at = cx.debug_bounds(Box::leak(sel.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{sel}")).center();
        cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        for n in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
            cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        }
        cx.run_until_parked();
    };
    let type_in = |cx: &mut VisualTestContext, text: &str| {
        let ed = tab.read_with(cx, |t, _| t.editor_in_card()).expect("typing in the card");
        ed.update(cx, |e, cx| e.set_text(text, cx));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    // Lines: _id 1, n 2, name 3, tags 4, addr 5, note 6.
    // A double-click alone (or a value put back as it was) isn't a change: not "modified", Update waits.
    dbl(cx, "db-value-0-3");
    assert!(!tab.read_with(cx, |t, _| t.card_modified(0)), "just selected");
    type_in(cx, "Other");
    assert!(tab.read_with(cx, |t, _| t.card_modified(0)));
    dbl(cx, "db-value-0-3");
    type_in(cx, "person 0");
    assert!(!tab.read_with(cx, |t, _| t.card_modified(0)), "put back as it was");
    let before = read_back(&conn);
    if cx.debug_bounds("db-doc-update-0").is_some() {
        click_on(cx, "db-doc-update-0");
    }
    assert_eq!(read_back(&conn), before, "nothing to save");
    dbl(cx, "db-value-0-3");
    type_in(cx, "Ann");
    assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "Document modified, with Cancel and Update");
    // A field added after n: its name, then its value.
    let line = cx.debug_bounds("db-value-0-2").unwrap();
    cx.simulate_mouse_move(line.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-add-0-2");
    type_in(cx, "extra");
    type_in(cx, "42");
    // The note removed.
    let line = cx.debug_bounds("db-value-0-7").unwrap();
    cx.simulate_mouse_move(line.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-remove-0-7");
    // Still shown, in red, with its undo: until Update or Cancel.
    assert!(cx.debug_bounds("db-removed-0-7").is_some(), "the removed field stays, marked");
    click_on(cx, "db-undo-0-7");
    assert!(cx.debug_bounds("db-removed-0-7").is_none(), "undo: it stays");
    let line = cx.debug_bounds("db-value-0-7").unwrap();
    cx.simulate_mouse_move(line.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-remove-0-7");
    click_on(cx, "db-doc-update-0");
    wait_for(cx, "saved", |cx| cx.debug_bounds("db-doc-bar-0").is_none());
    let saved = read_back(&conn);
    assert!(saved.contains("n: 0,\n  extra: 42,\n  name: 'Ann'"), "{saved}");
    assert!(!saved.contains("note:"), "{saved}");

    // Cancel drops the changes.
    wait_for(cx, "the saved document shown", |cx| cx.debug_bounds("db-value-0-3").is_some());
    dbl(cx, "db-value-0-4");
    type_in(cx, "Bob");
    click_on(cx, "db-doc-cancel-0");
    assert!(cx.debug_bounds("db-doc-bar-0").is_none());
    assert_eq!(read_back(&conn), saved, "nothing saved");

    // An object opened stays open while a field in it is edited, and after the save.
    click_on(cx, "db-value-0-6");
    assert!(cx.debug_bounds("db-value-0-7").is_some(), "addr opened: city");
    dbl(cx, "db-value-0-7");
    assert!(cx.debug_bounds("db-value-0-8").is_some(), "still open while typing");
    type_in(cx, "Bergen");
    click_on(cx, "db-doc-update-0");
    wait_for(cx, "saved", |cx| cx.debug_bounds("db-doc-bar-0").is_none());
    assert!(read_back(&conn).contains("city: 'Bergen'"), "{}", read_back(&conn));
    wait_for(cx, "shown again", |cx| cx.debug_bounds("db-value-0-3").is_some());
    assert!(cx.debug_bounds("db-value-0-7").is_some(), "addr still open after saving");

    // Not a value of its type (an ObjectId here): the bar says why, nothing is saved.
    let before = read_back(&conn);
    dbl(cx, "db-value-0-4");
    tab.update(cx, |t, _| t.choose_type("ObjectId"));
    let ed = tab.read_with(cx, |t, _| t.editor_in_card()).unwrap();
    ed.update(cx, |e, cx| e.set_text("not-an-id", cx));
    click_on(cx, "db-doc-update-0");
    assert!(tab.read_with(cx, |t, _| t.card_error(0)).is_some_and(|e| e.contains("ObjectId")), "{:?}", tab.read_with(cx, |t, _| t.card_error(0)));
    assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "shown in the bar");
    assert!(tab.read_with(cx, |t, _| t.editor_in_card()).is_some(), "the box stays to fix it");
    cx.simulate_keystrokes("enter");
    assert!(tab.read_with(cx, |t, _| t.card_error(0)).is_some(), "Enter says so too");
    assert_eq!(read_back(&conn), before, "nothing saved");
    click_on(cx, "db-doc-cancel-0");

    // JSON and a table's opened row are to look at: a double-click selects, it doesn't edit.
    click_on(cx, "db-mode-json");
    wait_for(cx, "json", |cx| cx.debug_bounds("db-value-0-4").is_some());
    dbl(cx, "db-value-0-4");
    assert!(tab.read_with(cx, |t, _| t.editor_in_card()).is_none(), "no edit box in JSON");
    assert!(cx.debug_bounds("db-doc-bar-0").is_none());
    click_on(cx, "db-mode-table");
    let head = cx.debug_bounds("db-col-4").unwrap(); // tags: an array
    let at = gpui::point(head.left() + gpui::px(20.), head.bottom() + gpui::px(13.));
    for n in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
    }
    cx.run_until_parked();
    assert!(cx.debug_bounds("db-cell-editor").is_none(), "an array cell isn't typed into");
    assert!(cx.debug_bounds("db-fields").is_some(), "the row opened to look at");
    dbl(cx, "db-value-0-4");
    assert!(tab.read_with(cx, |t, _| t.editor_in_card()).is_none(), "the opened row isn't edited");
    click_on(cx, "db-mode-list");

    // Changed on the server meanwhile: Update says so and saves nothing.
    dbl(cx, "db-value-0-4");
    type_in(cx, "Cy");
    futures::executor::block_on(crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, "db.edit_docs.updateOne({}, {$set: {n: 99}})".into()))).unwrap();
    click_on(cx, "db-doc-update-0");
    wait_for(cx, "the refusal", |cx| tab.read_with(cx, |t, _| t.card_error(0)).is_some());
    assert!(tab.read_with(cx, |t, _| t.card_error(0)).unwrap().contains("changed since"));
    assert!(read_back(&conn).contains("name: 'Ann'"), "not overwritten");
}

/// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
#[gpui::test]
fn mongodb_tables_handle_clicks_scrolls_and_selection(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    let (ws, cx) = setup(cx);
    let id = live_mongo_docs("table_ux", 40, cx);
    let conn = crate::db::load().into_iter().find(|c| c.id == id).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id.clone(), path: vec!["oskl_test".into(), "table_ux".into()] }, false, window, cx));
    let tab = db_tab(&ws, cx).expect("a data tab");
    wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
    let dbl = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>| {
        for n in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
            cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        }
        cx.run_until_parked();
    };

    // Switching the view keeps the documents in view.
    tab.update(cx, |t, _| t.scroll_docs_to(10));
    cx.run_until_parked();
    click_on(cx, "db-mode-json");
    assert_eq!(tab.read_with(cx, |t, _| t.docs_scroll_top()), 10, "still at the 11th document");
    tab.update(cx, |t, _| t.scroll_docs_to(0));

    // Table: a double-click edits the cell without opening the row.
    click_on(cx, "db-mode-table");
    let name_col = cx.debug_bounds("db-col-2").unwrap();
    let cell = gpui::point(name_col.left() + gpui::px(20.), name_col.bottom() + gpui::px(13.));
    dbl(cx, cell);
    assert!(cx.debug_bounds("db-cell-editor").is_some(), "typing in the cell");
    assert!(cx.debug_bounds("db-fields").is_none(), "the row didn't open");
    // + adds a field: its name asked for (said so), then its value; the bar names it.
    click_on(cx, "db-cell-add");
    assert!(cx.debug_bounds("db-cell-label").is_some(), "New field name");
    let ed = tab.read_with(cx, |t, _| t.editor_in_card()).unwrap();
    ed.update(cx, |e, cx| e.set_text("extra", cx));
    cx.simulate_keystrokes("enter");
    let ed = tab.read_with(cx, |t, _| t.editor_in_card()).unwrap();
    ed.update(cx, |e, cx| e.set_text("1", cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.added_fields(0)), ["extra"]);
    click_on(cx, "db-doc-cancel-0");

    // ⌘A, ⌘C: every row of the page, tab-separated, with the column names.
    let grid = cx.debug_bounds("db-grid").unwrap();
    cx.simulate_click(gpui::point(grid.right() - gpui::px(5.), grid.bottom() - gpui::px(5.)), gpui::Modifiers::none());
    tab.update_in(cx, |t, window, cx| window.focus(&gpui::Focusable::focus_handle(t, cx), cx));
    cx.simulate_keystrokes("cmd-a cmd-c");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert_eq!(copied.lines().count(), 26, "the header and 25 rows");
    assert!(copied.starts_with("_id\tn\tname"), "{}", &copied[..60.min(copied.len())]);

    // A column's edge dragged: wider; double-clicked: as it was.
    let w0 = tab.read_with(cx, |t, _| t.col_width(1));
    let edge = cx.debug_bounds("db-col-resize-1").unwrap().center();
    cx.simulate_mouse_down(edge, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(gpui::point(edge.x + gpui::px(60.), edge.y), Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    cx.simulate_mouse_up(gpui::point(edge.x + gpui::px(60.), edge.y), gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!((tab.read_with(cx, |t, _| t.col_width(1)) - (w0 + 60.)).abs() < 1., "dragged wider");
    let edge = cx.debug_bounds("db-col-resize-1").unwrap().center();
    dbl(cx, edge);
    assert!((tab.read_with(cx, |t, _| t.col_width(1)) - w0).abs() < 1., "back as it was");

    // Scrolled sideways: the numbers and _id stay on the left.
    assert!(cx.debug_bounds("db-pinned-0").is_none());
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(700.)));
    tab.update(cx, |t, _| t.set_table_scroll_x(200.));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    // Narrow: the view switch wraps under, never off the edge.
    let (switch, area) = (cx.debug_bounds("db-mode-table").unwrap(), cx.debug_bounds("db-grid").unwrap());
    assert!(switch.right() <= area.right() + gpui::px(1.), "in view: {switch:?} in {area:?}");
    for b in ["db-find", "db-options", "db-export"] {
        let r = cx.debug_bounds(b).unwrap();
        assert!(r.right() <= area.right() + gpui::px(1.), "{b} in view: {r:?} in {area:?}");
    }
    let pinned = cx.debug_bounds("db-pinned-0").expect("pinned when scrolled");
    let grid = cx.debug_bounds("db-grid").unwrap();
    assert!((pinned.left() - grid.left()).abs() < gpui::px(2.), "at the left edge");
    cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
    tab.update(cx, |t, _| t.set_table_scroll_x(0.));
    cx.run_until_parked();

    // The query bar: Enter finds, even with suggestions shown.
    let (filter, shell) = tab.read_with(cx, |t, _| t.editors());
    tab.update_in(cx, |_, window, cx| window.focus(&filter.read(cx).focus_target(cx), cx));
    filter.update(cx, |e, cx| e.set_text("", cx));
    cx.simulate_input("{ na");
    assert!(!filter.read_with(cx, |e, _| e.completion_labels()).is_empty());
    cx.simulate_keystrokes("enter");
    assert_eq!(filter.read_with(cx, |e, _| e.text()), "{ na}", "not completed");
    assert!(tab.read_with(cx, |t, _| t.bar_error()).is_some(), "Find ran (and said what's wrong)");
    filter.update(cx, |e, cx| e.set_text("", cx));

    // Stop: a slow query stopped.
    click_on(cx, "db-tab-query");
    // (One document, half a second: the server finishes it alone after Stop, briefly.)
    shell.update(cx, |e, cx| e.set_text("db.table_ux.find({$where: 'sleep(500) || true'}).limit(1)", cx));
    tab.update(cx, |t, cx| t.run_shell_for_test(cx));
    assert!(tab.read_with(cx, |t, _| t.query_status()).0, "running");
    click_on(cx, "db-run");
    assert_eq!(tab.read_with(cx, |t, _| t.query_status()), (false, Some("Stopped".into())));
    // A collection made in the Shell: suggested after db. right away.
    futures::executor::block_on(crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, "db.fresh_one.drop()".into()))).ok();
    shell.update(cx, |e, cx| e.set_text("db.createCollection('fresh_one')", cx));
    tab.update(cx, |t, cx| t.run_shell_for_test(cx));
    wait_for(cx, "made", |cx| !tab.read_with(cx, |t, _| t.query_status()).0);
    for _ in 0..40 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    shell.update(cx, |e, cx| e.set_text("", cx));
    tab.update_in(cx, |_, window, cx| window.focus(&shell.read(cx).focus_target(cx), cx));
    cx.simulate_input("db.fresh");
    assert!(shell.read_with(cx, |e, _| e.completion_labels()).contains(&"fresh_one".to_string()), "{:?}", shell.read_with(cx, |e, _| e.completion_labels()));
    futures::executor::block_on(crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, "db.fresh_one.drop()".into()))).ok();

    // The side panel: folding a database away doesn't open its page again.
    ws.update_in(cx, |ws, window, cx| {
        ws.db_panel.update(cx, |p, cx| p.reload_and_expand(None, cx));
        ws.select_side(super::Side::Databases, window, cx)
    });
    cx.run_until_parked();
    click_on(cx, "db-conn-Mongo");
    wait_for(cx, "the databases", |cx| cx.debug_bounds("db-node-oskl_test").is_some());
    click_on(cx, "db-node-oskl_test");
    let open_db_tabs = |ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.tabs.iter().filter(|t| matches!(&t.kind, TabKind::Db(v) if v.read(cx).title().0 == "oskl_test")).count());
    assert_eq!(open_db_tabs(&ws, cx), 1, "opened, its page shown");
    let ix = ws.read_with(cx, |ws, _| ws.active.unwrap());
    ws.update_in(cx, |ws, window, cx| ws.close_tab(ix, true, window, cx));
    click_on(cx, "db-node-oskl_test");
    assert_eq!(open_db_tabs(&ws, cx), 0, "folded away: no page opened");
}

/// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
#[gpui::test]
fn mongodb_edits_keep_data_safe(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    use mongodb::bson::{Binary, Regex, Timestamp, doc, spec::BinarySubtype};
    let (ws, cx) = setup(cx);
    let id = live_mongo_docs("safe_docs", 0, cx);
    let conn = crate::db::load().into_iter().find(|c| c.id == id).unwrap();
    let long = "x".repeat(150_000);
    let (c2, l2) = (conn.clone(), long.clone());
    futures::executor::block_on(crate::db::engine::run(crate::db::engine::mongo(c2, move |cl| async move {
        let coll = cl.database("oskl_test").collection::<mongodb::bson::Document>("safe_docs");
        coll.insert_one(doc! { "_id": 1, "fee": 3.0f64, "ts": Timestamp { time: 5, increment: 1 }, "bin": Binary { subtype: BinarySubtype::Generic, bytes: b"hi".to_vec() }, "re": Regex { pattern: "^a".into(), options: "i".into() }, "long": l2, "name": "one" }).await?;
        coll.insert_one(doc! { "_id": { "a": 1, "b": "x" }, "name": "two" }).await?;
        Ok(())
    })))
    .unwrap();
    let shell = |conn: &crate::db::Conn, q: &str| futures::executor::block_on(crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, q.into()))).unwrap();
    let count = |conn: &crate::db::Conn, filter: &str| shell(conn, &format!("db.safe_docs.countDocuments({filter})"))[0].rows[0][0].clone().unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "safe_docs".into()] }, false, window, cx));
    let tab = db_tab(&ws, cx).expect("a data tab");
    wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 2));

    // Edited as JSON: the document as it is (types, the whole long string); saved, nothing else changes.
    click_on(cx, "db-mode-json");
    let card = cx.debug_bounds("db-card-0").unwrap();
    cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-doc-edit-0");
    wait_for(cx, "the JSON", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_some());
    let (json, _) = tab.read_with(cx, |t, _| t.json_editor(0)).unwrap();
    let text = json.read_with(cx, |e, _| e.text());
    assert!(text.contains("\"fee\": 3.0") && text.contains("$timestamp") && text.contains(&long), "exact: {}", &text[..300.min(text.len())]);
    json.update(cx, |e, cx| e.set_text(&text.replace("\"one\"", "\"uno\""), cx));
    cx.run_until_parked();
    click_on(cx, "db-json-update-0");
    wait_for(cx, "saved", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_none());
    assert_eq!(count(&conn, "{name: 'uno', fee: {$type: 'double'}, ts: {$type: 'timestamp'}, bin: {$type: 'binData'}, re: {$type: 'regex'}}"), "1", "types kept");
    let (c3, l3) = (conn.clone(), long.clone());
    let kept = futures::executor::block_on(crate::db::engine::run(crate::db::engine::mongo(c3, move |cl| async move {
        Ok(cl.database("oskl_test").collection::<mongodb::bson::Document>("safe_docs").find_one(doc! { "_id": 1 }).await?.unwrap().get_str("long")? == l3)
    })))
    .unwrap();
    assert!(kept, "the long string saved whole");

    // Opened as JSON and left untouched: switching view isn't a change.
    let card = cx.debug_bounds("db-card-0").unwrap();
    cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-doc-edit-0");
    wait_for(cx, "the JSON", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_some());
    click_on(cx, "db-mode-list");
    assert!(!tab.read_with(cx, |t, _| t.card_modified(0)), "nothing changed");

    // An _id that's an object: edited like any other.
    let row = (0..2).find(|r| tab.read_with(cx, |t, _| t.doc_text(*r, crate::db::TextStyle::Shell)).is_some_and(|t| t.contains("two"))).unwrap();
    let sel: &'static str = Box::leak(format!("db-value-{row}-2").into_boxed_str());
    let at = cx.debug_bounds(sel).unwrap().center();
    for n in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
    }
    cx.run_until_parked();
    let ed = tab.read_with(cx, |t, _| t.editor_in_card()).expect("editing a document with an object _id");
    ed.update(cx, |e, cx| e.set_text("deux", cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    // Unsaved, then a sort asked for: asked first; kept, nothing is read again.
    click_on(cx, "db-mode-table");
    click_on(cx, "db-col-0");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asked before losing the change");
    click_on(cx, "dialog-button-Keep editing");
    assert!(tab.read_with(cx, |t, _| t.card_modified(row)), "the change is still there");
    assert!(tab.read_with(cx, |t, _| t.data_summary()).is_some());
    let upd: &'static str = Box::leak(format!("db-doc-update-{row}").into_boxed_str());
    click_on(cx, upd);
    wait_for(cx, "saved", |cx| !tab.read_with(cx, |t, _| t.card_modified(row)));
    assert_eq!(count(&conn, "{_id: {a: 1, b: 'x'}, name: 'deux'}"), "1");

    // A header sort shows in the bar's Sort.
    click_on(cx, "db-col-0");
    wait_for(cx, "sorted", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
    assert_eq!(tab.read_with(cx, |t, cx| t.bar_sort(cx)), "{ _id: 1 }");

    // Delete: the document clicked, even if the rows are read again meanwhile.
    click_on(cx, "db-mode-json");
    let card = cx.debug_bounds("db-card-0").unwrap();
    let first = tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Shell)).unwrap();
    cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-doc-delete-0");
    tab.update(cx, |t, cx| t.sort_for_test("_id", true, cx));
    wait_for(cx, "re-sorted", |cx| tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Shell)).is_some_and(|t| t != first));
    click_on(cx, "dialog-button-Delete");
    wait_for(cx, "deleted", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 1));
    let left = tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Shell)).unwrap();
    assert_ne!(left, first, "the one clicked was deleted");

    // The Shell asks before deleting.
    click_on(cx, "db-tab-query");
    let (_, shell_ed) = tab.read_with(cx, |t, _| t.editors());
    shell_ed.update(cx, |e, cx| e.set_text("db.safe_docs.deleteMany({})", cx));
    tab.update(cx, |t, cx| t.run_shell_for_test(cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asked first");
    click_on(cx, "dialog-button-Cancel");
    assert_eq!(count(&conn, "{}"), "1", "nothing deleted");
}

/// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
#[gpui::test]
fn mongodb_table_cells_and_json_cards_are_edited(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    let (ws, cx) = setup(cx);
    let id = live_mongo_docs("edit_more", 1, cx);
    let conn = crate::db::load().into_iter().find(|c| c.id == id).unwrap();
    let shell = |conn: &crate::db::Conn, q: &str| {
        let q = crate::db::engine::run(crate::db::engine::query(conn.clone(), crate::db::Scope { database: Some("oskl_test".into()), collection: None }, q.into()));
        futures::executor::block_on(q).unwrap()
    };
    let first = |conn: &crate::db::Conn| shell(conn, "db.edit_more.findOne({})")[0].trees.clone().unwrap()[0].text(crate::db::TextStyle::Shell);
    ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "edit_more".into()] }, false, window, cx));
    let tab = db_tab(&ws, cx).expect("a data tab");
    wait_for(cx, "the document", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());

    // Table: a cell double-clicked, given a number of type Int32.
    click_on(cx, "db-mode-table");
    let head = cx.debug_bounds("db-col-2").unwrap();
    let at = gpui::point(head.left() + gpui::px(20.), head.bottom() + gpui::px(13.));
    for n in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        cx.simulate_event(gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
    }
    cx.run_until_parked();
    assert!(cx.debug_bounds("db-cell-editor").is_some(), "an edit box over the cell");
    click_on(cx, "db-type-button");
    assert!(cx.debug_bounds("db-type-LegacyPythonUUID").is_some() || cx.debug_bounds("db-type-Array").is_some(), "the types listed");
    click_on(cx, "db-type-Int32");
    let ed = tab.read_with(cx, |t, _| t.editor_in_card()).unwrap();
    ed.update(cx, |e, cx| e.set_text("77", cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    click_on(cx, "db-doc-update-0");
    wait_for(cx, "saved", |cx| cx.debug_bounds("db-doc-bar-0").is_none());
    assert!(first(&conn).contains("name: 77,"), "{}", first(&conn));

    // JSON: the pencil makes the card text; not a document yet: said, not saved.
    click_on(cx, "db-mode-json");
    wait_for(cx, "the card", |cx| cx.debug_bounds("db-card-0").is_some());
    let card = cx.debug_bounds("db-card-0").unwrap();
    cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-doc-edit-0");
    wait_for(cx, "the JSON", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_some());
    let (json, _) = tab.read_with(cx, |t, _| t.json_editor(0)).expect("the JSON editor");
    let text = json.read_with(cx, |e, _| e.text());
    assert!(text.contains("\"$oid\""), "{text}");
    json.update(cx, |e, cx| e.set_text("{\"name\": ", cx));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.json_editor(0)).unwrap().1.is_some(), "invalid, said why");
    click_on(cx, "db-json-update-0");
    assert!(first(&conn).contains("name: 77"), "nothing saved while invalid");
    json.update(cx, |e, cx| e.set_text(&text.replace("\"name\": 77", "\"name\": \"Zed\""), cx));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.json_editor(0)).unwrap().1.is_none());
    click_on(cx, "db-json-update-0");
    wait_for(cx, "saved", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_none());
    assert!(first(&conn).contains("name: 'Zed'"), "{}", first(&conn));

    // Typed as JSON, then the view switched: the change stays, in every view, until saved.
    wait_for(cx, "the card", |cx| cx.debug_bounds("db-card-0").is_some());
    let card = cx.debug_bounds("db-card-0").unwrap();
    cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-doc-edit-0");
    wait_for(cx, "the JSON", |cx| tab.read_with(cx, |t, _| t.json_editor(0)).is_some());
    let (json, _) = tab.read_with(cx, |t, _| t.json_editor(0)).unwrap();
    let text = json.read_with(cx, |e, _| e.text());
    json.update(cx, |e, cx| e.set_text(&text.replace("\"Zed\"", "\"Kept\""), cx));
    cx.run_until_parked();
    click_on(cx, "db-mode-list");
    assert!(tab.read_with(cx, |t, _| t.json_editor(0)).is_none(), "now a change of the document");
    assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "Cancel and Update in List");
    click_on(cx, "db-mode-table");
    assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "and in Table");
    click_on(cx, "db-doc-update-0");
    wait_for(cx, "saved", |cx| cx.debug_bounds("db-doc-bar-0").is_none());
    assert!(first(&conn).contains("name: 'Kept'"), "{}", first(&conn));

    // A key being typed: Cancel and Update show at once.
    click_on(cx, "db-mode-list");
    wait_for(cx, "the card", |cx| cx.debug_bounds("db-key-0-3").is_some());
    let key = cx.debug_bounds("db-key-0-3").unwrap().center();
    for n in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent { position: key, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
        cx.simulate_event(gpui::MouseUpEvent { position: key, button: gpui::MouseButton::Left, click_count: n, ..Default::default() });
    }
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.editor_in_card()).unwrap().read_with(cx, |e, _| e.text()), "name", "the whole name, as it is");
    assert!(cx.debug_bounds("db-doc-bar-0").is_some(), "the bar while typing");
    click_on(cx, "db-doc-cancel-0");

    // Table: sorting keeps the columns in view; the wheel up and down doesn't move them.
    click_on(cx, "db-mode-table");
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(700.)));
    cx.run_until_parked();
    tab.update(cx, |t, _| t.set_table_scroll_x(60.));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let x = tab.read_with(cx, |t, _| t.table_scroll_x());
    assert!(x > 0., "the table scrolls sideways in a narrow window");
    // A second document whose fields come in another order: sorting changes the columns' order.
    shell(&conn, "db.edit_more.insertOne({zzz: 1, n: -5, name: 'first'})");
    tab.update(cx, |t, cx| t.reload(cx));
    wait_for(cx, "two", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 2));
    tab.update(cx, |t, _| t.set_table_scroll_x(60.));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let x = tab.read_with(cx, |t, _| t.table_scroll_x());
    click_on(cx, "db-col-1");
    wait_for(cx, "sorted", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
    assert_eq!(tab.read_with(cx, |t, _| t.table_scroll_x()), x, "still where it was");
    let (cols, _, _) = tab.read_with(cx, |t, _| t.data_summary()).unwrap();
    assert_eq!(&cols[..3], ["_id", "n", "name"], "the columns kept their order: {cols:?}");
    let grid = cx.debug_bounds("db-grid").unwrap();
    cx.simulate_event(gpui::ScrollEvent { position: grid.center(), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-120.))), ..Default::default() });
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.table_scroll_x()), x, "not sideways");
    shell(&conn, "db.edit_more.deleteOne({zzz: 1})");
    tab.update(cx, |t, cx| t.reload(cx));
    wait_for(cx, "one again", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 1));
    // A row opened while scrolled sideways: its fields are where the table is in view, not off to the left.
    tab.update(cx, |t, _| t.set_table_scroll_x(80.));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let grid = cx.debug_bounds("db-grid").unwrap();
    let col = (1..8).find_map(|i| cx.debug_bounds(Box::leak(format!("db-col-{i}").into_boxed_str())).filter(|b| b.left() > grid.left() + gpui::px(50.))).unwrap();
    let first_row = gpui::point(col.left() + gpui::px(10.), col.bottom() + gpui::px(13.));
    cx.simulate_click(first_row, gpui::Modifiers::none());
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let fields = cx.debug_bounds("db-fields").expect("the row opened");
    assert!((fields.left() - grid.left()).abs() < gpui::px(2.), "fields at the visible left edge: {fields:?} in {grid:?}");
    click_on(cx, "db-fields-close-0");
    assert!(cx.debug_bounds("db-fields").is_none(), "Collapse closed it");
    cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
    cx.run_until_parked();
    click_on(cx, "db-mode-json");

    // Clone, then delete (asked first).
    wait_for(cx, "the card again", |cx| cx.debug_bounds("db-card-0").is_some());
    let card = cx.debug_bounds("db-card-0").unwrap();
    cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-doc-clone-0");
    wait_for(cx, "two documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 2));
    let card = cx.debug_bounds("db-card-0").unwrap();
    cx.simulate_mouse_move(card.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-doc-delete-0");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asked first");
    click_on(cx, "dialog-button-Delete");
    wait_for(cx, "one left", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 1));
}

/// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
#[gpui::test]
fn document_text_is_selected_by_dragging_and_copied(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    let (ws, cx) = setup(cx);
    let id = live_mongo_docs("select_docs", 3, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "select_docs".into()] }, false, window, cx));
    let tab = db_tab(&ws, cx).expect("a data tab");
    wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
    for (mode, want) in [("db-mode-table", ""), ("db-mode-list", "name: 'person 0'"), ("db-mode-json", "\"name\": \"person 0\"")] {
        click_on(cx, mode);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
        let (from, to) = if mode == "db-mode-table" {
            let a = cx.debug_bounds("db-col-0").unwrap();
            (gpui::point(a.left() + gpui::px(12.), a.bottom() + gpui::px(13.)), gpui::point(a.left() + gpui::px(400.), a.bottom() + gpui::px(13.)))
        } else {
            let card = cx.debug_bounds("db-card-0").unwrap();
            (gpui::point(card.left() + gpui::px(32.), card.top() + gpui::px(20.)), gpui::point(card.left() + gpui::px(300.), card.top() + gpui::px(20. + 21. * 3.)))
        };
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        cx.simulate_mouse_move(from, None, gpui::Modifiers::none());
        cx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.run_until_parked();
        tab.update_in(cx, |t, window, cx| window.focus(&gpui::Focusable::focus_handle(t, cx), cx));
        cx.simulate_keystrokes("cmd-c");
        let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        assert_ne!(copied, "before", "{mode}: dragging selected something");
        assert!(copied.lines().count() > 1 || mode == "db-mode-table", "{mode}: over several lines: {copied:?}");
        assert!(want.is_empty() || copied.contains(want), "{mode}: {copied:?}");
    }
}

/// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
#[gpui::test]
fn a_mongodb_collection_has_compass_tabs(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    use crate::db_view::CTab;
    let (ws, cx) = setup(cx);
    let id = live_mongo_docs("compass_ui", 40, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "compass_ui".into()] }, false, window, cx));
    let tab = db_tab(&ws, cx).expect("a data tab");
    wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
    for t in ["db-tab-data", "db-tab-aggregations", "db-tab-schema", "db-tab-indexes", "db-tab-validation", "db-tab-query", "db-filter", "db-find", "db-explain", "db-reset", "db-options", "db-history-button", "db-range"] {
        assert!(cx.debug_bounds(t).is_some(), "{t} on screen");
    }
    assert!(cx.debug_bounds("db-range").is_some());

    // Find with a filter and the options: skip and limit.
    tab.update(cx, |t, cx| t.type_in_bar("filter", "{n: {$gte: 10}}", cx));
    click_on(cx, "db-find");
    wait_for(cx, "the filtered documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.2 == Some(30)));
    click_on(cx, "db-options");
    assert!(cx.debug_bounds("db-options-panel").is_some(), "Project, Sort, Collation, Index Hint, Max Time, Skip, Limit");
    tab.update(cx, |t, cx| {
        t.type_in_bar("sort", "{n: -1}", cx);
        t.type_in_bar("skip", "1", cx);
        t.type_in_bar("limit", "3", cx);
        t.type_in_bar("project", "{n: 1, _id: 0}", cx);
    });
    click_on(cx, "db-find");
    wait_for(cx, "skip and limit", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.2 == Some(3)));
    let (cols, rows, _) = tab.read_with(cx, |t, _| t.data_summary()).unwrap();
    assert_eq!((cols, rows), (vec!["n".to_string()], 3), "projected");
    // A typo says where, and runs nothing.
    tab.update(cx, |t, cx| t.type_in_bar("filter", "{n: }", cx));
    click_on(cx, "db-find");
    assert!(tab.read_with(cx, |t, _| t.compass_state().0).is_some_and(|e| e.starts_with("Filter")), "the error names the field");
    assert!(cx.debug_bounds("db-bar-error").is_some());
    // Explain.
    tab.update(cx, |t, cx| t.type_in_bar("filter", "{n: 5}", cx));
    click_on(cx, "db-explain");
    wait_for(cx, "the plan", |cx| tab.read_with(cx, |t, _| t.compass_state().4.is_some()));
    assert!(cx.debug_bounds("db-explain-panel").is_some() && cx.debug_bounds("db-explain-verdict").is_some());
    click_on(cx, "db-explain-close");
    // History: the queries found.
    click_on(cx, "db-history-button");
    assert!(cx.debug_bounds("db-recent-0").is_some(), "recent queries");
    click_on(cx, "db-recent-0");
    // Reset: every document again.
    click_on(cx, "db-reset");
    wait_for(cx, "all of them", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.2 == Some(40)));

    // The bar colors, closes brackets and suggests field names (Enter takes one).
    let (filter, shell) = tab.read_with(cx, |t, _| t.editors());
    filter.update(cx, |e, cx| e.set_text("", cx));
    tab.update_in(cx, |_, window, cx| window.focus(&filter.read(cx).focus_target(cx), cx));
    cx.simulate_input("{");
    assert_eq!(filter.read_with(cx, |e, _| e.text()), "{}", "closed");
    cx.simulate_input(" na");
    assert_eq!(filter.read_with(cx, |e, _| e.completion_labels()).first().map(String::as_str), Some("name"));
    cx.simulate_keystrokes("tab");
    assert_eq!(filter.read_with(cx, |e, _| e.text()), "{ name}", "Tab takes the suggestion");
    filter.update(cx, |e, cx| e.set_text("", cx));
    // The shell suggests the database's collections after db.
    click_on(cx, "db-tab-query");
    shell.update(cx, |e, cx| e.set_text("", cx));
    tab.update_in(cx, |_, window, cx| window.focus(&shell.read(cx).focus_target(cx), cx));
    cx.simulate_input("db.compass_u");
    assert_eq!(shell.read_with(cx, |e, _| e.completion_labels()).first().map(String::as_str), Some("compass_ui"));
    cx.simulate_keystrokes("enter");
    cx.simulate_input(".fin");
    cx.simulate_keystrokes("enter");
    assert_eq!(shell.read_with(cx, |e, _| e.text()), "db.compass_ui.find({})");
    click_on(cx, "db-tab-data");

    // Aggregations.
    click_on(cx, "db-tab-aggregations");
    assert_eq!(tab.read_with(cx, |t, _| t.compass_tab()), Some(CTab::Aggregations));
    tab.update(cx, |t, cx| t.type_in_bar("pipeline", "[{$group: {_id: null, total: {$sum: '$n'}}}]", cx));
    click_on(cx, "db-agg-run");
    wait_for(cx, "the pipeline's result", |cx| tab.read_with(cx, |t, _| t.compass_state().3) == Some(1));

    // Schema.
    click_on(cx, "db-tab-schema");
    wait_for(cx, "the schema", |cx| tab.read_with(cx, |t, _| t.compass_state().2.is_some()));
    assert_eq!(tab.read_with(cx, |t, _| t.compass_state().2), Some(Ok(8)), "_id addr addr.city addr.zip n name note tags");
    assert!(cx.debug_bounds("db-schema-field-0").is_some());

    // Indexes: create one, drop it.
    click_on(cx, "db-tab-indexes");
    wait_for(cx, "the indexes", |cx| tab.read_with(cx, |t, _| t.compass_state().1.is_some()));
    click_on(cx, "db-index-new");
    tab.update(cx, |t, cx| t.type_in_bar("indexKeys", "{name: 1}", cx));
    click_on(cx, "db-index-create");
    wait_for(cx, "the new index", |cx| tab.read_with(cx, |t, _| t.compass_state().1).is_some_and(|r| r.is_ok_and(|l| l.contains(&"name_1".to_string()))));
    let row = cx.debug_bounds("db-index-1").unwrap();
    cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
    click_on(cx, "db-index-drop-1");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asks before dropping");
    click_on(cx, "dialog-button-Drop Index");
    wait_for(cx, "the index gone", |cx| tab.read_with(cx, |t, _| t.compass_state().1).is_some_and(|r| r.is_ok_and(|l| l == ["_id_"])));

    // Validation.
    click_on(cx, "db-tab-validation");
    click_on(cx, "db-val-warn");
    click_on(cx, "db-val-update");
    wait_for(cx, "the rules saved", |cx| cx.debug_bounds("db-val-status").is_some() && tab.read_with(cx, |t, _| t.compass_tab()) == Some(CTab::Validation));
}

/// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
#[gpui::test]
fn a_mongodb_database_lists_its_collections(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    let (ws, cx) = setup(cx);
    let id = live_mongo_docs("overview_big", 30, cx);
    live_mongo_docs("overview_small", 2, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Database { conn: id.clone(), db: "oskl_test".into() }, false, window, cx));
    let tab = db_tab(&ws, cx).expect("a database tab");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "oskl_test");
    wait_for(cx, "the collections", |cx| tab.read_with(cx, |t, _| t.overview_names()).is_some());
    let names = tab.read_with(cx, |t, _| t.overview_names()).unwrap().unwrap();
    assert!(names.contains(&"overview_big".to_string()) && names.contains(&"overview_small".to_string()), "{names:?}");
    // A narrow window: names stay on one line (rows keep their height), the table scrolls sideways.
    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(700.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("db-overview-x").is_some());
    // The buttons go under the name rather than over it.
    let (title, buttons) = (cx.debug_bounds("db-overview-title").unwrap(), cx.debug_bounds("db-overview-buttons").unwrap());
    assert!(!title.intersects(&buttons), "{title:?} {buttons:?}");
    let h = cx.debug_bounds("db-coll-0").unwrap().size.height;
    assert!(h < gpui::px(42.), "one line: {h:?}");
    cx.simulate_resize(gpui::size(gpui::px(1800.), gpui::px(900.)));
    cx.run_until_parked();
    wait_for(cx, "the sizes", |cx| tab.read_with(cx, |t, _| t.overview_sized(&["overview_big", "overview_small"])));
    // Sorted by documents, most first.
    click_on(cx, "db-sort-docs");
    let names = tab.read_with(cx, |t, _| t.overview_names()).unwrap().unwrap();
    let (big, small) = (names.iter().position(|n| n == "overview_big").unwrap(), names.iter().position(|n| n == "overview_small").unwrap());
    assert!(big < small, "{names:?}");
    // Create one.
    click_on(cx, "db-coll-new");
    tab.update(cx, |t, cx| t.type_collection_name("overview_new", cx));
    click_on(cx, "db-coll-create");
    wait_for(cx, "the new collection", |cx| tab.read_with(cx, |t, _| t.overview_names()).is_some_and(|r| r.is_ok_and(|l| l.contains(&"overview_new".to_string()))));
    // Drop it (asked first).
    let row = tab.read_with(cx, |t, _| t.overview_names()).unwrap().unwrap().iter().position(|n| n == "overview_new").unwrap();
    let sel: &'static str = Box::leak(format!("db-coll-{row}").into_boxed_str());
    let drop: &'static str = Box::leak(format!("db-coll-drop-{row}").into_boxed_str());
    let at = cx.debug_bounds(sel).unwrap().center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    click_on(cx, drop);
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "asks first");
    click_on(cx, "dialog-button-Drop Collection");
    wait_for(cx, "it gone", |cx| tab.read_with(cx, |t, _| t.overview_names()).is_some_and(|r| r.is_ok_and(|l| !l.contains(&"overview_new".to_string()))));
    // A collection clicked opens it.
    let row = tab.read_with(cx, |t, _| t.overview_names()).unwrap().unwrap().iter().position(|n| n == "overview_small").unwrap();
    let sel: &'static str = Box::leak(format!("db-coll-{row}").into_boxed_str());
    click_on(cx, sel);
    let data = db_tab(&ws, cx).expect("the collection's tab");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "MongoDB: overview_small");
    wait_for(cx, "its documents", |cx| data.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 2));
}

/// The test MongoDB, connected: a collection of `n` documents in oskl_test. Its connection id.
fn live_mongo_docs(coll: &str, n: usize, _cx: &mut VisualTestContext) -> String {
    let mut c = crate::db::Conn::new(crate::db::Kind::MongoDb);
    c.name = "Mongo".into();
    c.port = 57017;
    c.user = "root".into();
    crate::db::save(&c, Some("mongopw")).unwrap();
    crate::db::engine::open(&c.id);
    let docs: Vec<String> = (0..n).map(|i| format!("{{n: {i}, name: 'person {i}', tags: ['a', 'b'], addr: {{city: 'Oslo', zip: '{:04}'}}, note: 'a fairly long note that runs on past the edge of the card for document {i}'}}", i * 7)).collect();
    let seed = crate::db::engine::run(crate::db::engine::query(
        c.clone(),
        crate::db::Scope { database: Some("oskl_test".into()), collection: None },
        if n == 0 { format!("db.{coll}.drop()") } else { format!("db.{coll}.drop()\ndb.{coll}.insertMany([{}])", docs.join(", ")) },
    ));
    futures::executor::block_on(seed).unwrap();
    c.id
}

fn db_tab(ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) -> Option<gpui::Entity<crate::db_view::DbView>> {
    ws.read_with(cx, |ws, _| ws.active.and_then(|a| match &ws.tabs[a].kind {
        TabKind::Db(v) => Some(v.clone()),
        _ => None,
    }))
}

fn click_on(cx: &mut VisualTestContext, sel: &'static str) {
    let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel} on screen")).center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
}

/// Waits (for real: the database thread is real) until `done`.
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

#[gpui::test]
fn database_connections_are_made_saved_and_deleted(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Databases, window, cx));
    cx.run_until_parked();
    click_on(cx, "db-empty-new");
    let form = db_tab(&ws, cx).expect("the connect form opens as a tab");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "Connect");
    assert_eq!(form.read_with(cx, |f, cx| (f.form_text("port", cx), f.form_text("user", cx))), ("5432".into(), "postgres".into()));
    click_on(cx, "db-type-redis");
    assert_eq!(
        form.read_with(cx, |f, cx| (f.form_text("port", cx), f.form_text("user", cx), f.form_text("database", cx))),
        ("6379".into(), String::new(), "0".into()),
        "defaults follow the type"
    );
    form.update(cx, |f, cx| {
        f.fill("name", "Cache", cx);
        f.fill("password", "pw", cx);
        f.fill("port", "notaport", cx);
    });
    click_on(cx, "db-save");
    assert!(form.read_with(cx, |f, _| f.form_status()).is_some_and(|s| s.is_err()), "a bad port is said, not saved");
    assert!(crate::db::load().is_empty());
    form.update(cx, |f, cx| f.fill("port", "6390", cx));
    click_on(cx, "db-scope-workspace");
    click_on(cx, "db-save");
    let saved = crate::db::load();
    assert_eq!(saved.len(), 1);
    let c = &saved[0];
    assert_eq!((c.name.as_str(), c.kind, c.port, c.project.as_deref()), ("Cache", crate::db::Kind::Redis, 6390, Some(root.as_path())));
    assert_eq!(crate::db::secret(&c.id), "pw", "the password goes to the Keychain");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "Edit: Cache");
    assert!(cx.debug_bounds("db-conn-Cache").is_some(), "shown in the panel");
    click_on(cx, "db-connect");
    assert!(db_tab(&ws, cx).is_none(), "Connect closes the form");
    // Nothing runs on that port: the popup says so.
    wait_for(cx, "the failure popup", |cx| ws.read_with(cx, |ws, _| ws.ask.is_some()));
    click_on(cx, "dialog-button-Close");
    // Deleting asks first.
    let row = cx.debug_bounds("db-conn-Cache").unwrap();
    cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
    cx.run_until_parked();
    click_on(cx, "db-delete-0");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()));
    click_on(cx, "dialog-button-Delete");
    assert!(crate::db::load().is_empty(), "deleted");
    assert_eq!(crate::db::secret(&c.id), "", "with its password");
}

fn api_tab(ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) -> Option<gpui::Entity<crate::api_view::ApiView>> {
    ws.read_with(cx, |ws, _| ws.active.and_then(|a| match &ws.tabs[a].kind {
        TabKind::Api(v) => Some(v.clone()),
        _ => None,
    }))
}

#[gpui::test]
fn api_requests_are_sent_saved_and_use_environments(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let port = crate::api::send::tests::server();
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
    cx.run_until_parked();
    click_on(cx, "api-empty-new");
    let tab = api_tab(&ws, cx).expect("a request tab opens");
    // The URL and the Params table follow each other.
    tab.update(cx, |t, cx| t.set_url(&format!("http://127.0.0.1:{port}/echo/:id?a=1&b=two"), cx));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, cx| t.params(cx)), (vec![("a".into(), "1".into()), ("b".into(), "two".into())], vec!["id".to_string()]));
    tab.update(cx, |t, cx| t.set_param(1, "three", cx));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, cx| t.url_text(cx)), format!("http://127.0.0.1:{port}/echo/:id?a=1&b=three"));
    tab.update(cx, |t, cx| {
        t.set_url(&format!("http://127.0.0.1:{port}/echo?a=1"), cx);
        t.add_test("status", "equal", "200", cx);
        t.set_name("Echo", cx);
    });
    cx.run_until_parked();
    click_on(cx, "api-send");
    wait_for(cx, "the response", |cx| tab.read_with(cx, |t, cx| t.response(cx).is_some() || t.error().is_some()));
    let (status, body, passed) = tab.read_with(cx, |t, cx| t.response(cx)).unwrap_or_else(|| panic!("{:?}", tab.read_with(cx, |t, _| t.error())));
    assert_eq!((status, passed), (200, 1));
    assert!(body.contains("\"path\": \"/echo?a=1\""), "JSON shown indented: {body}");
    assert_eq!(crate::api::history().len(), 1, "kept in history");
    // Saving with no collection yet makes one.
    click_on(cx, "api-save");
    let colls = crate::api::collections(&[]);
    let saved: Vec<_> = ws.read_with(cx, |ws, cx| crate::api::collections(&ws.api_roots(cx)));
    assert!(colls.is_empty(), "a workspace collection, not a global one");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].root.requests[0].name, "Echo");
    click_on(cx, "api-coll-My Requests");
    assert!(cx.debug_bounds("api-req-Echo").is_some(), "shown in the panel");
    // An environment's variable fills {{base}}.
    let env = crate::api::Environment { id: crate::api::new_id(), name: "Local".into(), vars: vec![crate::api::Row::new("base", &format!("http://127.0.0.1:{port}"))], ..Default::default() };
    crate::api::save_environment(&env).unwrap();
    let project = ws.read_with(cx, |ws, cx| ws.api_roots(cx).first().cloned());
    crate::api::set_active_env(project.as_deref(), Some(&env.id));
    tab.update(cx, |t, cx| t.set_url("{{base}}/echo?from=env", cx));
    cx.run_until_parked();
    click_on(cx, "api-send");
    wait_for(cx, "the second response", |cx| tab.read_with(cx, |t, cx| t.response(cx).is_some_and(|r| r.1.contains("from=env"))));
    // Its own history: the clock lists its sends; one opens as it was, read-only.
    cx.run_until_parked();
    click_on(cx, "api-history");
    assert!(cx.debug_bounds("menu-item-1").is_some() && cx.debug_bounds("menu-item-2").is_none(), "this request's two sends");
    click_on(cx, "menu-item-0");
    cx.run_until_parked();
    let visit = api_tab(&ws, cx).expect("the send opens");
    assert_ne!(visit.entity_id(), tab.entity_id(), "in a tab of its own");
    let (title, _, dirty) = visit.read_with(cx, |t, cx| t.title(cx));
    assert!(title.starts_with("Echo · Today ") && !dirty, "{title}");
    assert!(visit.read_with(cx, |t, cx| t.response(cx)).is_some_and(|r| r.0 == 200 && r.1.contains("from=env")), "the answer as it came");
    let used = visit.read_with(cx, |t, _| t.visit_vars());
    assert_eq!(used, [("base".to_string(), format!("http://127.0.0.1:{port}"), "Local".to_string())], "the variables it used");
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("api-visit-open").is_some(), "it opens the saved request");
}

#[gpui::test]
fn the_request_and_response_sides_resize_by_dragging(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
    cx.run_until_parked();
    click_on(cx, "api-empty-new");
    let tab = api_tab(&ws, cx).expect("a request tab");
    assert_eq!(tab.read_with(cx, |t, _| t.split()), 0.5, "halves to start");
    let d = cx.debug_bounds("api-split").expect("a divider");
    let to = d.center() + gpui::point(gpui::px(-150.), gpui::px(0.));
    cx.simulate_event(gpui::MouseDownEvent { button: gpui::MouseButton::Left, position: d.center(), modifiers: gpui::Modifiers::none(), click_count: 1, first_mouse: false });
    cx.simulate_event(gpui::MouseMoveEvent { position: to, pressed_button: Some(gpui::MouseButton::Left), modifiers: gpui::Modifiers::none() });
    cx.simulate_event(gpui::MouseUpEvent { button: gpui::MouseButton::Left, position: to, modifiers: gpui::Modifiers::none(), click_count: 1 });
    cx.run_until_parked();
    let f = tab.read_with(cx, |t, _| t.split());
    assert!(f < 0.45 && f > 0.15, "dragged left: a bigger response ({f})");
    // A new request tab starts where the last drag left it.
    click_on(cx, "api-new");
    let tab2 = api_tab(&ws, cx).unwrap();
    assert!(tab2.entity_id() != tab.entity_id() && (tab2.read_with(cx, |t, _| t.split()) - f).abs() < 0.001);
}

#[gpui::test]
fn saving_a_new_request_asks_where_in_a_searchable_list(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let roots = ws.read_with(cx, |ws, cx| ws.api_roots(cx));
    // Plenty of collections; one has an "Orders" folder.
    let mut target = None;
    for i in 0..30 {
        let mut c = crate::api::Collection::new(&format!("Service {i:02}"), roots.first().cloned());
        if i == 17 {
            let f = crate::api::Folder { name: "Orders".into(), auth: crate::api::Auth::Inherit, ..Default::default() };
            target = Some((c.id.clone(), f.id.clone()));
            c.root.folders.push(f);
        }
        crate::api::save_collection(&c).unwrap();
    }
    let (cid, fid) = target.unwrap();
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
    cx.run_until_parked();
    click_on(cx, "api-new");
    let tab = api_tab(&ws, cx).unwrap();
    click_on(cx, "api-save");
    let dialog = cx.debug_bounds("api-save-dialog").expect("a dialog asks where");
    let side = cx.debug_bounds("api-new").unwrap();
    let send = cx.debug_bounds("api-send").unwrap();
    assert!(dialog.left() > side.right() && dialog.top() > send.top(), "centered over the tab, not the side panel or its corner");
    click_on(cx, "api-save-in");
    tab.update(cx, |t, cx| t.save_dialog_search("service 17 / ord", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("api-save-place-1").is_none(), "the search leaves one match");
    click_on(cx, "api-save-place-0");
    click_on(cx, "api-save-ok");
    cx.run_until_parked();
    assert!(!tab.read_with(cx, |t, _| t.save_dialog_open()), "closed");
    assert!(!tab.read_with(cx, |t, _| t.is_dirty()), "saved: no unsaved dot");
    assert_eq!(tab.read_with(cx, |t, _| t.saved_in()), Some((Some(cid), Some(fid))), "saved in that folder");
}

#[gpui::test]
fn new_collections_are_named_in_the_tree_and_renamed_there(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let roots = ws.read_with(cx, |ws, cx| ws.api_roots(cx));
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
    cx.run_until_parked();
    click_on(cx, "api-new-coll");
    // The name box has the cursor: typing names it, Enter keeps it.
    cx.simulate_input("Payments");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let names = |roots: &[std::path::PathBuf]| crate::api::collections(roots).iter().map(|c| c.name().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&roots), ["Payments"]);
    // Esc on a new one makes nothing.
    click_on(cx, "api-new-coll");
    cx.simulate_input("Nope");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(names(&roots), ["Payments"]);
    // Rename, from the collection's menu.
    let row = cx.debug_bounds("api-coll-Payments").expect("shown");
    cx.simulate_event(gpui::MouseDownEvent { button: gpui::MouseButton::Right, position: row.center(), modifiers: gpui::Modifiers::none(), click_count: 1, first_mouse: false });
    cx.simulate_event(gpui::MouseUpEvent { button: gpui::MouseButton::Right, position: row.center(), modifiers: gpui::Modifiers::none(), click_count: 1 });
    cx.run_until_parked();
    assert!(cx.debug_bounds("menu-Rename").is_some(), "Rename in the menu");
    click_on(cx, "menu-Rename");
    cx.simulate_input("Billing");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(names(&roots), ["Billing"], "typing replaces the selected old name");
}

#[gpui::test]
fn files_dropped_from_finder_open_where_dropped(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    // A file outside the workspace.
    let outside = std::env::temp_dir().join(format!("oskl-drop-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("notes.txt"), "hello").unwrap();
    std::fs::write(outside.join("todo.txt"), "later").unwrap();
    let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
    ws.update_in(cx, |ws, window, cx| ws.drop_paths(vec![outside.join("notes.txt")], pane, super::DropZone::Center, window, cx));
    cx.run_until_parked();
    let open = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.tabs.iter().filter_map(|t| match &t.kind {
        TabKind::Editor(e) => e.read(cx).path.clone(),
        _ => None,
    }).collect::<Vec<_>>());
    assert_eq!(open(cx), [outside.join("notes.txt")], "opened, though it's not in the workspace");
    // Dropped on a pane's right half: a new pane beside it.
    ws.update_in(cx, |ws, window, cx| ws.drop_paths(vec![outside.join("todo.txt")], pane, super::DropZone::Right, window, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2, "split");
    assert_ne!(ws.read_with(cx, |ws, _| ws.focused_pane), pane, "in the new pane");
    std::fs::remove_dir_all(outside).ok();
}

#[gpui::test]
fn a_new_collection_made_while_saving_is_named_there(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let roots = ws.read_with(cx, |ws, cx| ws.api_roots(cx));
    crate::api::save_collection(&crate::api::Collection::new("Existing", roots.first().cloned())).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.select_side(super::Side::Api, window, cx));
    cx.run_until_parked();
    click_on(cx, "api-new");
    let tab = api_tab(&ws, cx).unwrap();
    click_on(cx, "api-save");
    click_on(cx, "api-save-in");
    click_on(cx, "api-save-new-coll");
    // The cursor is in the name box: typing names it, Enter makes it.
    cx.simulate_input("Payments");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    click_on(cx, "api-save-ok");
    let colls = crate::api::collections(&roots);
    let made = colls.iter().find(|c| c.name() == "Payments").expect("made with the typed name");
    assert_eq!(tab.read_with(cx, |t, _| t.saved_in()), Some((Some(made.id.clone()), None)), "and the request is saved in it");
}

#[gpui::test]
fn spaces_keep_their_own_splits_and_tabs(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    for f in ["a.rs", "b.rs", "c.rs"] {
        std::fs::write(root.join(f), "x").unwrap();
    }
    let open = |cx: &mut VisualTestContext, f: &str| ws.update_in(cx, |ws, w, cx| ws.open_file(root.join(f), None, false, w, cx));
    let shown = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active.and_then(|a| match &ws.tabs[a].kind {
        TabKind::Editor(e) => e.read(cx).path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()),
        _ => None,
    }));
    open(cx, "a.rs");
    // A second space: empty, split in two, its own files.
    cx.simulate_keystrokes("cmd-k n");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| (ws.spaces.len(), ws.space, ws.active)), (2, 1, None), "a new, empty space");
    open(cx, "b.rs");
    cx.simulate_keystrokes("cmd-\\");
    open(cx, "c.rs");
    assert_eq!(ws.read_with(cx, |ws, _| ws.panes.len()), 2);
    // ⌃1 back: one pane, a.rs.
    cx.simulate_keystrokes("ctrl-1");
    assert_eq!(ws.read_with(cx, |ws, _| (ws.space, ws.panes.len())), (0, 1));
    assert_eq!(shown(cx).as_deref(), Some("a.rs"));
    // A file open in another space: opening it goes there (one tab per file).
    open(cx, "b.rs");
    assert_eq!(ws.read_with(cx, |ws, _| ws.space), 1);
    assert_eq!(shown(cx).as_deref(), Some("b.rs"));
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 3, "not opened twice");
    // ⌃0: the last space.
    cx.simulate_keystrokes("ctrl-0");
    assert_eq!(ws.read_with(cx, |ws, _| ws.space), 0);
    // Saved and restored: both spaces, their splits and files.
    let snap = ws.read_with(cx, |ws, cx| ws.snapshot(cx));
    assert_eq!(snap.spaces.len(), 1);
    assert_eq!(snap.spaces[0].panes.len(), 2);
    ws.update(cx, |ws, cx| ws.save_session(cx));
    // ⌃⌥2: a.rs moves to space 2, and we follow it.
    cx.simulate_keystrokes("ctrl-alt-2");
    assert_eq!(ws.read_with(cx, |ws, _| ws.space), 1);
    assert_eq!(shown(cx).as_deref(), Some("a.rs"));
    // Closing space 2: its tabs go to space 1.
    cx.simulate_keystrokes("ctrl-cmd-w");
    assert_eq!(ws.read_with(cx, |ws, _| ws.spaces.len()), 2, "asks first");
    let title = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| a.ask.title.clone()));
    assert!(title.is_some_and(|t| t.starts_with("Close the space")));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| (ws.spaces.len(), ws.space)), (1, 0));
    let in_main: usize = ws.read_with(cx, |ws, _| ws.panes.iter().map(|p| p.items.len()).sum());
    assert_eq!(in_main, 3, "nothing lost");
    // The session saved with two spaces comes back as two spaces, the same splits and files.
    let (ws2, cx2) = open_workspace(cx, root.clone());
    ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
    cx2.run_until_parked();
    assert_eq!(ws2.read_with(cx2, |ws, _| (ws.spaces.len(), ws.space)), (2, 0));
    ws2.update_in(cx2, |ws, w, cx| ws.switch_space(1, w, cx));
    assert_eq!(ws2.read_with(cx2, |ws, _| ws.panes.len()), 2, "space 2's split");
}

#[gpui::test]
fn spaces_stop_at_nine(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    for _ in 0..12 {
        cx.simulate_keystrokes("cmd-k n");
    }
    cx.run_until_parked();
    let colors = ws.read_with(cx, |ws, _| ws.spaces.iter().map(|s| s.color).collect::<Vec<_>>());
    assert_eq!(colors.len(), super::MAX_SPACES, "one per ⌃1–9");
    assert!(colors.iter().all(|c| *c < super::SPACE_COLORS.len()));
    cx.simulate_keystrokes("ctrl-cmd-up");
    assert_eq!(ws.read_with(cx, |ws, _| ws.space), 7, "⌃⌘↑: the one before");
    cx.simulate_keystrokes("ctrl-cmd-down");
    assert_eq!(ws.read_with(cx, |ws, _| ws.space), 8, "⌃⌘↓: the one after");
}

#[gpui::test]
fn the_spaces_are_pills_at_the_foot_of_the_sidebar(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    cx.simulate_keystrokes("cmd-k n");
    cx.simulate_keystrokes("cmd-k n");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| (ws.spaces.len(), ws.space)), (3, 2));
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let strip = cx.debug_bounds("space-rail").expect("the spaces' strip");
    let side = cx.debug_bounds("side-panel").expect("the sidebar's content");
    assert!(strip.top() >= side.bottom(), "under the sidebar's content: {strip:?} {side:?}");
    let pill = cx.debug_bounds("space-mark-0").expect("a pill per space");
    cx.simulate_click(pill.center(), gpui::Modifiers::none());
    assert_eq!(ws.read_with(cx, |ws, _| ws.space), 0, "a click goes there");
    // Each pill's close button closes that space (after asking), not the shown one.
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let x = cx.debug_bounds("space-close-2").expect("its close button");
    cx.simulate_click(x.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.spaces.len()), 3, "asks first");
    let yes = cx.debug_bounds("dialog-button-Close Space").expect("the dialog's button").center();
    cx.simulate_click(yes, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| (ws.spaces.len(), ws.space)), (2, 0), "closed; still in the first");
    // The plus makes another.
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let new = cx.debug_bounds("space-new").expect("the new-space button").center();
    cx.simulate_click(new, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.spaces.len()), 3);
    // The overview: a card per space and one to make a new one.
    cx.simulate_keystrokes("cmd-k o");
    cx.run_until_parked();
    assert!(cx.debug_bounds("space-card-1").is_some() && cx.debug_bounds("space-card-new").is_some());
    cx.simulate_keystrokes("2");
    assert_eq!(ws.read_with(cx, |ws, _| (ws.space, ws.overview)), (1, false), "its number goes there");
}

#[gpui::test]
fn closing_the_folder_leaves_an_empty_window(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("a.txt"), "x").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-k f");
    cx.run_until_parked();
    let now = cx.update(|window, cx| window.root::<Workspace>().flatten().map(|w| w.read(cx).root(cx)));
    assert_eq!(now, Some(super::no_project_dir()), "the window shows no folder");
}

#[gpui::test]
fn a_failed_connection_says_so_in_a_popup(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let mut c = crate::db::Conn::new(crate::db::Kind::Redis);
    c.name = "Nowhere".into();
    c.port = 1; // nothing listens there
    crate::db::save(&c, Some("x")).unwrap();
    ws.update_in(cx, |ws, window, cx| {
        ws.db_panel.update(cx, |p, cx| p.reload_and_expand(None, cx));
        ws.select_side(super::Side::Databases, window, cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("db-connect-0").is_some(), "not connected: Connect shows");
    let row = cx.debug_bounds("db-conn-Nowhere").expect("its row").center();
    cx.simulate_mouse_move(row, None, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("db-edit-0").is_some() && cx.debug_bounds("db-delete-0").is_some(), "with Edit and Remove, on hover");
    assert!(cx.debug_bounds("db-query-0").is_none(), "queries only once it's connected");
    click_on(cx, "db-connect-0");
    wait_for(cx, "the popup", |cx| ws.read_with(cx, |ws, _| ws.ask.is_some()));
    assert!(cx.debug_bounds("dialog-button-Retry").is_some() && cx.debug_bounds("dialog-button-Close").is_some(), "Retry and Close");
    assert!(!crate::db::engine::connected(&c.id), "left disconnected");
    // Edit connection: its form, to fix what's wrong.
    click_on(cx, "dialog-button-Edit connection");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_none()));
    let form = db_tab(&ws, cx).expect("the connection's form");
    assert_eq!(form.read_with(cx, |f, cx| f.form_text("name", cx)), "Nowhere");
}

#[gpui::test]
fn connecting_shows_cancel_and_nothing_else(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let mut c = crate::db::Conn::new(crate::db::Kind::Redis);
    c.name = "Far".into();
    c.host = "10.255.255.1".into(); // never answers
    crate::db::save(&c, Some("x")).unwrap();
    ws.update_in(cx, |ws, window, cx| {
        ws.db_panel.update(cx, |p, cx| p.reload_and_expand(None, cx));
        ws.select_side(super::Side::Databases, window, cx)
    });
    cx.run_until_parked();
    click_on(cx, "db-connect-0");
    let row = cx.debug_bounds("db-conn-Far").unwrap();
    cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("db-cancel-0").is_some(), "Cancel, without hovering");
    assert!(cx.debug_bounds("db-query-0").is_none() && cx.debug_bounds("db-disconnect-0").is_none(), "no connected buttons while connecting");
    click_on(cx, "db-cancel-0");
    assert!(!crate::db::engine::connected(&c.id), "cancelled: not connected");
    assert!(cx.debug_bounds("db-connect-0").is_some(), "Connect again");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_none()), "no failure popup for a cancel");
}

/// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
#[gpui::test]
fn a_mongodb_document_shows_as_json(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    let (ws, cx) = setup(cx);
    let mut c = crate::db::Conn::new(crate::db::Kind::MongoDb);
    c.name = "Mongo".into();
    c.port = 57017;
    c.user = "root".into();
    crate::db::save(&c, Some("mongopw")).unwrap();
    let id = c.id.clone();
    crate::db::engine::open(&c.id);
    // Its own documents, in its own database.
    let seed = crate::db::engine::run(crate::db::engine::query(
        c.clone(),
        crate::db::Scope { database: Some("oskl_test".into()), collection: None },
        "db.ui_users.drop()\ndb.ui_users.insertMany([{name: 'Ann', age: 34, tags: ['a'], addr: {city: 'Oslo'}}, {name: 'Bob', age: 25}])".into(),
    ));
    futures::executor::block_on(seed).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "ui_users".into()] }, false, window, cx));
    let tab = db_tab(&ws, cx).expect("a data tab");
    wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
    // Like Compass: cards of fields at first; JSON and Table a click away.
    assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).2, Some(crate::db_view::DocMode::List));
    assert!(cx.debug_bounds("db-card-0").is_some(), "documents as cards");
    click_on(cx, "db-mode-json");
    assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).2, Some(crate::db_view::DocMode::Json));
    let json = tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Json)).expect("a document");
    assert!(json.starts_with("{\n  \"_id\": {\"$oid\": \""), "{json}");
    let shell = tab.read_with(cx, |t, _| t.doc_text(0, crate::db::TextStyle::Shell)).unwrap();
    assert!(shell.starts_with("{\n  _id: ObjectId('"), "{shell}");
    click_on(cx, "db-mode-table");
    assert!(cx.debug_bounds("db-col-0").is_some(), "a table, with its columns");
}

/// With the test MongoDB server running (OSKL_DB_LIVE=1, port 57017).
#[gpui::test]
fn mongodb_documents_scroll_with_the_pointer_on_their_values(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    let (ws, cx) = setup(cx);
    let id = live_mongo_docs("scroll_docs", 40, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_db(crate::db_view::Open::Data { conn: id, path: vec!["oskl_test".into(), "scroll_docs".into()] }, false, window, cx));
    let tab = db_tab(&ws, cx).expect("a data tab");
    wait_for(cx, "the documents", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
    for mode in ["db-mode-json", "db-mode-list"] {
        click_on(cx, mode);
        tab.update(cx, |t, _| t.scroll_docs_to_top());
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        // The wheel over a value (not between the cards) scrolls the documents.
        let card = cx.debug_bounds("db-card-0").expect("the first card");
        let at = gpui::point(card.left() + gpui::px(120.), card.top() + gpui::px(40.));
        for _ in 0..5 {
            cx.simulate_event(gpui::ScrollEvent { position: at, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-200.))), ..Default::default() });
            cx.run_until_parked();
        }
        assert!(tab.read_with(cx, |t, _| t.docs_scroll_top()) > 0, "{mode}: scrolled down");
    }
}

/// With the test PostgreSQL server running (OSKL_DB_LIVE=1, port 55432).
#[gpui::test]
fn a_postgres_table_is_browsed_searched_and_queried(cx: &mut TestAppContext) {
    if std::env::var_os("OSKL_DB_LIVE").is_none() {
        return;
    }
    let (ws, cx) = setup(cx);
    let mut c = crate::db::Conn::new(crate::db::Kind::Postgres);
    c.name = "Local".into();
    c.port = 55432;
    crate::db::save(&c, Some("testpw")).unwrap();
    ws.update_in(cx, |ws, window, cx| {
        ws.db_panel.update(cx, |p, cx| p.reload_and_expand(None, cx));
        ws.select_side(super::Side::Databases, window, cx)
    });
    cx.run_until_parked();
    click_on(cx, "db-conn-Local");
    wait_for(cx, "the databases", |cx| cx.debug_bounds("db-node-crm").is_some());
    click_on(cx, "db-node-crm");
    wait_for(cx, "the schemas", |cx| cx.debug_bounds("db-node-public").is_some());
    click_on(cx, "db-node-public");
    wait_for(cx, "the tables", |cx| cx.debug_bounds("db-node-fruit_order").is_some());
    click_on(cx, "db-node-fruit_order");
    let tab = db_tab(&ws, cx).expect("a data tab");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.tab_title(&ws.tabs[ws.active.unwrap()], cx).0), "PostgreSQL: fruit_order");
    wait_for(cx, "the rows", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some());
    let (cols, rows, total) = tab.read_with(cx, |t, _| t.data_summary()).unwrap();
    assert_eq!((cols[0].as_str(), rows, total), ("name", 11, Some(11)));
    assert!(cx.debug_bounds("db-grid").is_some());
    tab.update(cx, |t, cx| t.search_for("an", cx));
    wait_for(cx, "the search", |cx| tab.read_with(cx, |t, _| t.data_summary()).is_some_and(|s| s.1 == 3));
    // A row clicked: its fields, one under another, beside the grid; ↓ the next; Esc closes.
    let cell = cx.debug_bounds("db-grid").unwrap();
    cx.simulate_click(gpui::point(cell.left() + gpui::px(80.), cell.top() + gpui::px(28. + 13.)), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)), (true, Some(0), None));
    assert!(cx.debug_bounds("db-fields").is_some(), "the fields are listed");
    cx.simulate_keystrokes("down");
    assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).1, Some(1));
    cx.simulate_keystrokes("escape");
    assert!(!tab.read_with(cx, |t, cx| t.detail_state(cx)).0, "closed");
    click_on(cx, "db-col-1");
    click_on(cx, "db-tab-query");
    cx.simulate_keystrokes("cmd-enter");
    wait_for(cx, "the query", |cx| tab.read_with(cx, |t, _| t.query_result()).is_some());
    assert_eq!(tab.read_with(cx, |t, _| t.query_result()), Some(Ok((vec!["name".into(), "qty".into(), "note".into(), "at".into()], 11))));
    // A long result: moving between rows with ↓ keeps the open section in place on screen.
    tab.update(cx, |t, cx| t.set_query("SELECT * FROM sales.big LIMIT 300", cx));
    cx.simulate_keystrokes("cmd-enter");
    wait_for(cx, "the long result", |cx| tab.read_with(cx, |t, _| t.query_result()) == Some(Ok((vec!["id".into(), "h".into()], 300))));
    let grid = cx.debug_bounds("db-grid").unwrap();
    cx.simulate_click(gpui::point(grid.left() + gpui::px(80.), grid.top() + gpui::px(28. + 26. * 5. + 13.)), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).1, Some(5));
    let at = cx.debug_bounds("db-fields").unwrap().top();
    for _ in 0..3 {
        cx.simulate_keystrokes("down");
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    assert_eq!(tab.read_with(cx, |t, cx| t.detail_state(cx)).1, Some(8));
    let moved = (cx.debug_bounds("db-fields").unwrap().top() - at).abs();
    assert!(moved < gpui::px(2.), "the open section stays in place ({moved:?}); the rows move through it");
    // Clicking it again shows the same tab.
    click_on(cx, "db-node-fruit_order");
    assert_eq!(db_tab(&ws, cx), Some(tab));
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.iter().filter(|t| matches!(t.kind, TabKind::Db(_))).count()), 1);
    // Its last tab closed: still connected (only Disconnect, or closing the window, ends it).
    assert!(crate::db::engine::connected(&c.id));
    cx.simulate_keystrokes("cmd-w");
    cx.run_until_parked();
    assert!(crate::db::engine::connected(&c.id), "closing the last tab keeps it connected");
    assert!(cx.debug_bounds("db-connect-0").is_none(), "Connect isn't shown");
}

#[gpui::test]
fn a_page_numbers_its_text_as_it_draws_it(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let md = "---\ntitle: T\n---\n\n# Title\n\nText with `code`.\n\n- one\n- [x] two\n  > quoted\n\n> [!NOTE]\n> Careful.\n\n![gone](gone.png)\n\n[![badge](gone2.png)](https://x.dev) [![b](gone3.png)](https://y.dev)\n\n| a | b |\n|---|---|\n| 1 | |\n\n```rust\nlet x = 1;\n\nlet y = 2;\n```\n\n<p align=\"center\">middle</p>\n\n## Title\n\nNote[^1].\n\n[^1]: The note.\n\nLast.\n";
    std::fs::write(root.join("all.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("all.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-shift-v");
    cx.run_until_parked();
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    let (indexed, drawn) = preview.read_with(cx, |v, _| v.texts());
    let drawn: Vec<_> = drawn.into_iter().filter(|(_, t)| !t.starts_with("Picture not")).collect();
    assert_eq!(indexed, drawn);
    assert!(cx.debug_bounds("md-front").is_some(), "the front matter shows");
}

#[gpui::test]
fn a_very_long_page_draws_what_is_near_and_still_copies_searches_and_jumps(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let mut md = String::new();
    for i in 0..400 {
        md.push_str(&format!("## Part {i}\n\nSome words of part {i} to read.\n\n```rust\nlet part = {i};\n```\n\n"));
    }
    std::fs::write(root.join("long.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("long.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    cx.simulate_keystrokes("cmd-shift-v");
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..20 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
        }
        cx.run_until_parked();
    };
    settle(cx);
    assert!(preview.read_with(cx, |v, _| v.all_measured()), "every block measured");
    assert!(cx.debug_bounds("md-para-0").is_some() && cx.debug_bounds("md-para-300").is_none(), "only what's near is drawn");
    // Everything measured: the page's length doesn't move as it's scrolled through.
    let max = preview.read_with(cx, |v, _| v.page_scroll().1.y);
    for y in [0.3, 0.7, 1.] {
        preview.update(cx, |v, cx| v.scroll_page_to(max / gpui::px(1.) * y, cx));
        settle(cx);
        assert!((preview.read_with(cx, |v, _| v.page_scroll().1.y) - max).abs() < gpui::px(1.), "at {y}");
    }
    assert!(cx.debug_bounds("md-para-399").is_some() && cx.debug_bounds("md-para-0").is_none());

    // ⌘A copies all of it, drawn or not.
    let page = cx.debug_bounds("preview-markdown").unwrap();
    cx.simulate_click(page.center(), gpui::Modifiers::none());
    cx.simulate_keystrokes("cmd-a cmd-c");
    let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert!(text.starts_with("Part 0\nSome words of part 0 to read.\nlet part = 0;\nPart 1\n") && text.ends_with("let part = 399;"), "{}", text.len());

    // ⌘F: goes to a match far up the page, counts them all, steps on and around.
    cx.simulate_keystrokes("cmd-f");
    cx.run_until_parked();
    cx.simulate_input("part = 20");
    settle(cx);
    let on_screen = |cx: &mut VisualTestContext, n: usize| {
        let b = cx.debug_bounds(Box::leak(format!("md-code-{n}").into_boxed_str()));
        b.is_some_and(|b| b.top() > page.top() && b.bottom() < page.bottom())
    };
    assert_eq!(ws.read_with(cx, |ws, cx| ws.find.read(cx).match_count()), (11, Some(0)), "20 and 200 to 209");
    assert!(on_screen(cx, 21), "the first match is shown");
    cx.simulate_keystrokes("enter enter");
    settle(cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.find.read(cx).match_count()).1, Some(2));
    assert!(on_screen(cx, 202), "the third one too");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.find_on.is_none()));

    // The outline goes to a heading; closing it gives its room back.
    assert!(cx.debug_bounds("md-outline").is_some(), "there's room for it");
    preview.update(cx, |v, cx| v.scroll_page_to(0., cx));
    settle(cx);
    click_on(cx, "md-outline-9");
    settle(cx);
    let para = cx.debug_bounds("md-para-9").expect("part 9");
    assert!(para.top() > page.top() && para.top() < page.top() + gpui::px(140.), "part 9 at the top: {para:?} in {page:?}");
    click_on(cx, "md-outline-hide");
    settle(cx);
    assert!(cx.debug_bounds("md-outline").is_none());
    click_on(cx, "md-outline-show");
    settle(cx);
    assert!(cx.debug_bounds("md-outline").is_some());
}

#[gpui::test]
fn a_page_follows_the_code_text_size_and_uses_the_width(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("p.md"), "One line.\n\n```\nlet x = 1;\n```\n\n".repeat(40)).unwrap();
    cx.simulate_resize(gpui::size(gpui::px(2400.), gpui::px(1000.)));
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("p.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-shift-v");
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..6 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
        }
        cx.run_until_parked();
    };
    settle(cx);
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    let sizes = |cx: &mut VisualTestContext| {
        let (line, page) = (cx.debug_bounds("md-para-0").unwrap().size, cx.debug_bounds("preview-page").unwrap().size);
        (line.height / gpui::px(1.), page.width / gpui::px(1.) - 80., preview.read_with(cx, |v, _| v.page_scroll().1.y / gpui::px(1.)))
    };
    let (line, width, long) = sizes(cx);
    assert!((width - 864. * 12. / 13.).abs() < 2., "{width}");
    ws.update(cx, |ws, cx| ws.zoom(12., cx));
    settle(cx);
    let (big, wide, longer) = sizes(cx);
    assert!((big / line - 2.).abs() < 0.1 && longer > long * 1.8, "twice the text: {line} → {big}, {long} → {longer}");
    assert!(wide > width * 1.5, "the column grows with it: {width} → {wide}");
    assert!(preview.read_with(cx, |v, _| v.all_measured()));
    // Back to normal, as it was.
    ws.update(cx, |ws, cx| ws.zoom(0., cx));
    settle(cx);
    assert!((sizes(cx).0 - line).abs() < 0.5);
}

#[gpui::test]
fn a_section_link_in_the_preview_scrolls_to_its_heading(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let mut md = String::from("[Jump to the end](#the-end)\n\n");
    for i in 0..80 {
        md.push_str(&format!("Paragraph {i} with some words to read.\n\n"));
    }
    md.push_str("## The end\n\nDone.\n");
    std::fs::write(root.join("toc.md"), md).unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("toc.md"), None, false, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-shift-v");
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    cx.run_until_parked();
    let preview = ws.read_with(cx, |ws, _| ws.tabs.iter().find_map(|t| match &t.kind {
        TabKind::Preview(v) => Some(v.clone()),
        _ => None,
    })).expect("the preview");
    assert_eq!(preview.read_with(cx, |v, _| v.page_scroll().0.y), gpui::px(0.));
    let link = cx.debug_bounds("md-para-0").expect("the link's line");
    cx.simulate_click(gpui::point(link.left() + gpui::px(20.), link.center().y), gpui::Modifiers::none());
    cx.run_until_parked();
    let (offset, max) = preview.read_with(cx, |v, _| v.page_scroll());
    assert!(offset.y < gpui::px(-200.), "scrolled down to the heading: {offset:?} of {max:?}");
}

#[gpui::test]
fn a_new_file_stays_with_the_folder_until_saved_or_closed(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    cx.simulate_keystrokes("cmd-n");
    cx.run_until_parked();
    let title = |ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.active.map(|a| ws.tab_title(&ws.tabs[a], cx).0));
    assert_eq!(title(&ws, cx).as_deref(), Some("Untitled-1"));
    cx.simulate_input("notes for later");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-n");
    cx.run_until_parked();
    assert_eq!(title(&ws, cx).as_deref(), Some("Untitled-2"), "numbered");
    ws.update(cx, |ws, cx| ws.save_session(cx));

    // Quit and opened again: both are back, the text as it was.
    let (ws2, cx2) = open_workspace(cx, root.clone());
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
fn a_new_file_can_be_markdown_and_keeps_its_type(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("# Plan\n\nShip it.");
    cx.run_until_parked();
    let pane = ws.read_with(cx, |ws, _| ws.focused_pane);
    assert!(cx.debug_bounds(Box::leak(format!("view-preview-{pane}").into_boxed_str())).is_none(), "plain text: no preview");

    // Picked in the mode line: Markdown, with its preview.
    let kind = Box::leak(format!("status-kind-{pane}").into_boxed_str());
    let at = cx.debug_bounds(kind).expect("the file type").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    let md = cx.debug_bounds("kind-md").expect("the menu").center();
    cx.simulate_click(md, gpui::Modifiers::none());
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.active_editor()).unwrap();
    assert_eq!(ed.read_with(cx, |e, _| (e.type_ext(), e.type_label())), ("md".to_string(), "Markdown".to_string()));
    let preview = Box::leak(format!("view-preview-{pane}").into_boxed_str());
    let at = cx.debug_bounds(preview).expect("Markdown has a preview").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("preview-markdown").is_some(), "rendered");

    // Remembered through quitting.
    ws.update(cx, |ws, cx| ws.save_session(cx));
    let (ws2, cx2) = open_workspace(cx, root.clone());
    ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
    cx2.run_until_parked();
    let kinds: Vec<String> = ws2.read_with(cx2, |ws, cx| ws.tabs.iter().filter_map(|t| match &t.kind {
        TabKind::Editor(e) => Some(e.read(cx).type_ext()),
        _ => None,
    }).collect());
    assert_eq!(kinds, vec!["md".to_string()]);
}

#[gpui::test]
fn the_theme_picker_shows_each_theme_until_one_is_kept(cx: &mut TestAppContext) {
    use crate::theme::{self, Theme};
    let (ws, cx) = setup(cx);
    theme::set(Theme::Default);
    cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
    let mode = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.cmd_mode);
    let open = |cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| ws.open_cmd(CmdMode::Themes, "", window, cx));
        cx.run_until_parked();
    };
    // ⌘P "theme": one item, first, that opens the picker on the theme in use.
    ws.update_in(cx, |ws, window, cx| ws.open_cmd(CmdMode::Files, "theme", window, cx));
    assert_eq!(ws.read_with(cx, |ws, _| ws.cmd_items.iter().position(|i| i.label == "Theme selector")), Some(0));
    assert!(ws.read_with(cx, |ws, _| ws.cmd_items.iter().all(|i| i.group != "Themes")));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(mode(cx) == Some(CmdMode::Themes));
    assert_eq!(theme::current(), Theme::Default);
    // The arrows put each one on; Esc puts the old one back.
    cx.simulate_keystrokes("down down");
    assert_eq!(theme::current(), Theme::Light);
    cx.simulate_keystrokes("escape");
    assert!(mode(cx).is_none());
    assert_eq!(theme::current(), Theme::Default, "Esc goes back");
    // So does a click outside, or opening something else over it.
    open(cx);
    cx.simulate_keystrokes("down");
    cx.simulate_click(gpui::point(gpui::px(500.), gpui::px(600.)), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(mode(cx).is_none());
    assert_eq!(theme::current(), Theme::Default, "a click outside goes back");
    open(cx);
    cx.simulate_keystrokes("down");
    ws.update_in(cx, |ws, window, cx| ws.open_cmd(CmdMode::Files, "", window, cx));
    assert_eq!(theme::current(), Theme::Default, "⌘P over it goes back");
    // Pointing shows one too, and the last in the list is scrolled into view.
    open(cx);
    cx.run_until_parked();
    let row = ws.read_with(cx, |ws, _| ws.cmd_sel) + 2;
    let sel: &'static str = Box::leak(format!("cmd-item-{row}").into_boxed_str());
    let at = cx.debug_bounds(sel).unwrap().center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(theme::current(), Theme::Light, "pointed at");
    ws.update_in(cx, |ws, window, cx| ws.cancel_cmd(window, cx));
    open(cx);
    for _ in 0..3 {
        cx.simulate_keystrokes("up");
        cx.run_until_parked();
    }
    let (n, at) = ws.read_with(cx, |ws, _| (ws.cmd_items.len(), ws.cmd_sel));
    assert_eq!(at, n - 1, "up from the first goes round to the last");
    let sel: &'static str = Box::leak(format!("cmd-item-{at}").into_boxed_str());
    let (last, sheet) = (cx.debug_bounds(sel).unwrap(), cx.debug_bounds("palette").unwrap());
    assert!(last.bottom() <= sheet.bottom() && last.top() >= sheet.top(), "{last:?} in {sheet:?}");
    // Typed for and kept with Enter.
    cx.simulate_input("calm ni");
    cx.run_until_parked();
    assert_eq!(theme::current().id(), "calm-night");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(mode(cx).is_none());
    assert_eq!(theme::current().id(), "calm-night", "kept");
    theme::set(Theme::Default);
}

#[gpui::test]
fn settings_is_a_page_and_themes_preview_before_use(cx: &mut TestAppContext) {
    let (ws, cx) = setup(cx);
    // The theme is per test thread; start from the default whatever ran here before.
    crate::theme::set(crate::theme::Theme::Default);
    cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(1400.)));
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext, s: &'static str| cx.debug_bounds(s).is_some_and(|b| b.size.height > gpui::px(4.));
    cx.simulate_keystrokes("cmd-,");
    cx.run_until_parked();
    assert!(shown(cx, "settings-page") && shown(cx, "theme-preview") && shown(cx, "theme-one-dark-pro"), "the page, its preview and the popular themes");

    // Pointing at a theme previews it; nothing changes until it's clicked.
    let card = cx.debug_bounds("theme-dracula").expect("Dracula's card").center();
    cx.simulate_mouse_move(card, None, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.theme_hover), Some(crate::theme::Theme::from_id("dracula")));
    assert_eq!(crate::theme::current(), crate::theme::Theme::Default, "only previewed");
    cx.simulate_click(card, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(crate::theme::current(), crate::theme::Theme::from_id("dracula"));
    // ↓ and ↑ in the list switch to the next theme and back.
    cx.simulate_keystrokes("down");
    assert_eq!(crate::theme::current(), crate::theme::Theme::from_id("monokai"));
    cx.simulate_keystrokes("up");
    assert_eq!(crate::theme::current(), crate::theme::Theme::from_id("dracula"));

    // ⌘, again goes back to the sidebar it came from; opening a file leaves Settings too.
    cx.simulate_keystrokes("cmd-,");
    cx.run_until_parked();
    assert!(!shown(cx, "settings-page"));
    assert!(ws.read_with(cx, |ws, _| ws.side == super::Side::Files));
    cx.simulate_keystrokes("cmd-,");
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    std::fs::write(root.join("a.txt"), "hello\n").unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, false, window, cx));
    cx.run_until_parked();
    assert!(!shown(cx, "settings-page"), "the file is in front");
    crate::theme::set(crate::theme::Theme::Default);
}

#[gpui::test]
fn shift_option_f_formats_the_file(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |p| std::fs::write(p.join("a.txt"), "x\n").unwrap());
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("a.txt"), None, true, window, cx));
    cx.run_until_parked();
    // As macOS sends it on a US layout: ⇧⌥F types "Ï".
    let ks = gpui::Keystroke { modifiers: gpui::Modifiers { alt: true, shift: true, ..Default::default() }, key: "f".into(), key_char: Some("Ï".into()) };
    cx.update(|window, cx| window.dispatch_keystroke(ks, cx));
    cx.run_until_parked();
    let msg = ws.read_with(cx, |ws, _| ws.message.clone());
    // A .txt file has no formatter; the answer shows the key reached Format.
    assert_eq!(msg.map(|(m, _)| m), Some("No formatter configured for .txt files".into()));
    // ⌃⇧F too, for Macs where a window manager takes ⌥⇧F.
    ws.update(cx, |ws, _| ws.message = None);
    cx.simulate_keystrokes("ctrl-shift-f");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.message.is_some()), "⌃⇧F formats");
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
    let (ws2, cx2) = open_workspace(cx, root.clone());
    ws2.update_in(cx2, |ws, window, cx| ws.restore_session(window, cx));
    cx2.run_until_parked();
    ws2.update_in(cx2, |ws, window, cx| ws.reopen_closed_tab(&super::ReopenClosedTab, window, cx));
    cx2.run_until_parked();
    assert!(ws2.read_with(cx2, |ws, cx| ws.active_editor().and_then(|e| e.read(cx).path.clone()).is_some_and(|p| p.ends_with("a.txt"))));
}

#[gpui::test]
fn find_in_folder_works_for_a_folder_named_with_glob_characters(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        let sh = |cmd: &str| {
            std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        };
        sh("git init -q && mkdir -p 'a[1]' a1 'b{x,y}' && echo needle > 'a[1]/x.txt' && echo needle > a1/x.txt && echo needle > 'b{x,y}/x.txt' && echo needle > 'b{x,y}/y.txt'");
    });
    let search = ws.read_with(cx, |ws, _| ws.search.clone());
    wait_for(cx, "the project's files", |cx| ws.read_with(cx, |ws, cx| ws.repo.read(cx).files.len() >= 4));
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    for (folder, want) in [("a[1]", vec!["a[1]/x.txt"]), ("b{x,y}", vec!["b{x,y}/x.txt", "b{x,y}/y.txt"])] {
        search.update(cx, |s, cx| {
            s.find_in_folder(&root.join(folder), cx);
            s.set_query("needle", cx);
            s.run_search(cx);
        });
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        wait_for(cx, "the results", |cx| search.read_with(cx, |s, _| s.result_paths()).is_some_and(|p| p == want));
    }
}

#[gpui::test]
fn files_opened_from_finder_go_to_the_window_already_open(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |p| std::fs::write(p.join("a.txt"), "x\n").unwrap());
    let root = ws.read_with(cx, |ws, cx| ws.root(cx)).canonicalize().unwrap();
    let outside = std::env::temp_dir().join(format!("oskl-finder-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("b.txt"), "y\n").unwrap();
    let outside = outside.canonicalize().unwrap();
    // App level, as the Finder handler runs: inside the window's own update it can't read itself.
    cx.cx.update(|cx| {
        // A file in the project, and one outside every project: both go to the open window.
        assert!(crate::window_for(&root.join("a.txt"), cx).is_some(), "file in the project");
        assert!(crate::window_holding(&root.join("a.txt"), cx).is_some(), "matched by its project, not just the front window");
        assert!(crate::window_holding(&outside.join("b.txt"), cx).is_none(), "no project holds it");
        assert!(crate::window_for(&outside.join("b.txt"), cx).is_some(), "file elsewhere: the front window");
        // The project's own folder reuses it; another folder gets a window of its own.
        assert!(crate::window_for(&root, cx).is_some(), "same folder");
        assert!(crate::window_for(&outside, cx).is_none(), "another folder");
    });
    std::fs::remove_dir_all(&outside).ok();
}

/// With several repositories open, a tab says which one it's in where it could be taken for
/// another's: review tabs always, a file only when another repository's file has its name.
#[gpui::test]
fn tabs_name_their_repository_when_they_could_be_mixed_up(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        for r in ["api", "web"] {
            let d = dir.join(r);
            std::fs::create_dir_all(&d).unwrap();
            std::process::Command::new("sh").arg("-c").arg("git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false && echo x > README.md && echo y > only.md && git add . && git commit -qm one").current_dir(&d).output().unwrap();
        }
    });
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let names = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.tabs.iter().map(|t| ws.tab_name(t, cx)).collect::<Vec<_>>());
    for f in ["api/README.md", "api/only.md"] {
        ws.update_in(cx, |ws, window, cx| ws.open_file(root.join(f), None, false, window, cx));
    }
    cx.run_until_parked();
    assert_eq!(names(cx), ["README.md", "only.md"], "nothing to mix up yet");
    ws.update_in(cx, |ws, window, cx| ws.open_file(root.join("web/README.md"), None, false, window, cx));
    ws.update_in(cx, |ws, window, cx| ws.review_against(window, cx));
    cx.run_until_parked();
    let names = names(cx);
    assert_eq!(names[..3], ["api · README.md", "only.md", "web · README.md"]);
    assert!(names[3].contains(" · My changes since"), "{names:?}");
}

/// Opened by name (`oskl <folder>`), a project comes alone; the folders added to it are kept
/// for when the app reopens it by itself.
#[gpui::test]
fn a_project_opened_by_name_leaves_its_added_folders_for_next_time(cx: &mut TestAppContext) {
    let (ws, cx) = setup_with(cx, |_| {});
    cx.run_until_parked();
    let root = ws.read_with(cx, |ws, cx| ws.root(cx));
    let extra = root.parent().unwrap().join(format!("{}-extra", root.file_name().unwrap().to_string_lossy()));
    std::fs::create_dir_all(&extra).unwrap();
    let extra = extra.canonicalize().unwrap();
    ws.update_in(cx, |ws, window, cx| ws.add_folder(extra.clone(), window, cx));
    ws.update(cx, |ws, cx| ws.save_session(cx));
    let roots = |ws: &gpui::Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.roots(cx).len());

    let (ws2, cx2) = open_workspace(cx, root.clone());
    ws2.update_in(cx2, |ws, window, cx| ws.restore_session_with(false, window, cx));
    cx2.run_until_parked();
    assert_eq!(roots(&ws2, cx2), 1, "only the folder asked for");
    ws2.update(cx2, |ws, cx| ws.save_session(cx));

    let (ws3, cx3) = open_workspace(cx2, root.clone());
    ws3.update_in(cx3, |ws, window, cx| ws.restore_session(window, cx));
    cx3.run_until_parked();
    assert_eq!(roots(&ws3, cx3), 2, "reopened by the app: the added folder is back");
}
