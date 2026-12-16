//! Git features from the UI, on real temporary repositories: the Review queue, partial staging,
//! the Git tab's branches tree (branches, remotes, tags, stashes, worktrees, submodules, LFS),
//! reset, interactive rebase, search, file history, comparing commits, patches, conflicts,
//! git-flow, templates and signatures.

use super::{Side, TabKind, Workspace};
use super::ui_tests::{git_out, merge_in_conflict, setup_with};
use crate::git::Rev;
use crate::request::{DiffSpec, Request};
use gpui::{Entity, Modifiers, MouseButton, VisualTestContext};
use std::path::{Path, PathBuf};

fn sh(dir: &Path, cmd: &str) -> String {
    let out = std::process::Command::new("sh").arg("-c").arg(cmd).current_dir(dir).env("GIT_EDITOR", "true").output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string() + &String::from_utf8_lossy(&out.stderr)
}

const INIT: &str = "git init -q -b main && git config user.email t@t && git config user.name t && git config commit.gpgsign false";

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

fn at(cx: &mut VisualTestContext, s: &str) -> gpui::Point<gpui::Pixels> {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.debug_bounds(sel(s)).unwrap_or_else(|| panic!("{s} is on screen")).center()
}

/// Rests the pointer on an element, for the buttons that show on hover.
fn hover(cx: &mut VisualTestContext, s: &str) {
    let p = at(cx, s);
    cx.simulate_mouse_move(p, None, gpui::Modifiers::none());
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let p = at(cx, s);
    cx.simulate_click(p, Modifiers::none());
    cx.run_until_parked();
}

fn right_click(cx: &mut VisualTestContext, s: &str) {
    let p = at(cx, s);
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

/// Right-clicks `row` and picks `item` in the menu that opens.
fn menu(cx: &mut VisualTestContext, row: &str, item: &str) {
    right_click(cx, row);
    click(cx, &format!("menu-{item}"));
}

fn show_git(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        ws.side = Side::Git;
        ws.side_visible = true;
        cx.notify();
    });
    cx.run_until_parked();
}

fn command(ws: &Entity<Workspace>, cx: &mut VisualTestContext, line: &str) {
    ws.update_in(cx, |ws, window, cx| ws.run_command(line, window, cx));
    cx.run_until_parked();
}

/// Background git work and the refreshes after it are done.
fn settle(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        ws.update(cx, |ws, cx| ws.git.update(cx, |r, cx| r.refresh_all(cx)));
        cx.run_until_parked();
    }
}

fn root(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> PathBuf {
    ws.read_with(cx, |ws, cx| ws.git.read(cx).root.clone())
}

fn subjects(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| ws.git.read(cx).commits.iter().map(|c| c.subject.clone()).collect())
}

fn short(dir: &Path, rev: &str) -> String {
    git_out(dir, &["rev-parse", "--short=7", rev])
}

/// History: the Git tab, with its branches tree and the commits.
fn open_repository(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    settle(ws, cx);
    command(ws, cx, "repo");
    settle(ws, cx);
}

#[gpui::test]
fn hunks_and_lines_are_staged_unstaged_and_discarded(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "seq 1 10 > a.txt && git add . && git commit -qm base");
        sh(dir, "printf '1\\ntwo\\n3\\n4\\n5\\n6\\n7\\n8\\nnine\\n10\\n' > a.txt");
    });
    cx.run_until_parked();
    let dir = root(&ws, cx);
    let diff_edit = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| {
            let spec = DiffSpec { path: "a.txt".into(), old_path: None, left: Rev::Index, right: Rev::Working, back: None };
            ws.handle_request(&Request::OpenDiff { spec, preview: false }, window, cx)
        });
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
            TabKind::DiffEdit(d) => d.clone(),
            _ => panic!("an editable diff"),
        })
    };
    let d = diff_edit(&ws, cx);
    // The change at the cursor (line 2) only.
    d.update(cx, |d, cx| d.right.update(cx, |r, cx| r.go_to(1, 0, cx)));
    click(cx, "de-stage");
    let staged = git_out(&dir, &["diff", "--cached"]);
    assert!(staged.contains("+two") && !staged.contains("+nine"), "{staged}");

    // Discarding line 9's change puts it back as staged, in the file too.
    d.update(cx, |d, cx| d.right.update(cx, |r, cx| r.go_to(8, 0, cx)));
    click(cx, "de-discard");
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "1\ntwo\n3\n4\n5\n6\n7\n8\n9\n10\n");

    // The staged diff takes it back out of the index.
    ws.update_in(cx, |ws, window, cx| {
        let spec = DiffSpec { path: "a.txt".into(), old_path: None, left: Rev::Commit("HEAD".into()), right: Rev::Index, back: None };
        ws.handle_request(&Request::OpenDiff { spec, preview: false }, window, cx)
    });
    cx.run_until_parked();
    click(cx, "unstage-hunk");
    assert_eq!(git_out(&dir, &["diff", "--cached"]), "", "nothing staged any more");

    // Selected lines: only the second of two added lines.
    sh(&dir, "git checkout -q a.txt && printf 'x\\ny\\n' >> a.txt");
    let d = diff_edit(&ws, cx);
    d.update(cx, |d, cx| {
        d.right.update(cx, |r, cx| {
            r.reload_if_clean(cx);
            let (a, b) = (r.buf.rc_to_pos(11, 0), r.buf.rc_to_pos(11, 1));
            r.select_range(a..b, cx);
        })
    });
    click(cx, "de-stage");
    let staged = git_out(&dir, &["diff", "--cached"]);
    assert!(staged.contains("+y") && !staged.contains("+x"), "{staged}");
}

#[gpui::test]
fn branches_are_renamed_pushed_merged_tracked_and_deleted(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git remote add origin ../$(basename $PWD)-remote.git && git push -q -u origin main");
        sh(dir, "git branch feature && git switch -qc topic && echo t > t.txt && git add . && git commit -qm topic && git switch -q main");
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    assert!(cx.debug_bounds("ref-local-feature").is_some(), "local branches listed");

    // Rename: the menu prefills the command line, the new name finishes it.
    menu(cx, "ref-local-feature", "Rename…");
    cx.simulate_input("renamed");
    cx.simulate_keystrokes("enter");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--list", "renamed"]), "renamed");

    menu(cx, "ref-local-renamed", "Push to origin and track it");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "--abbrev-ref", "renamed@{upstream}"]), "origin/renamed");

    menu(cx, "ref-local-topic", "Merge topic into main (always a merge commit)");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "a merge commit");

    menu(cx, "ref-local-topic", "Delete topic…");
    click(cx, "dialog-button-Delete");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--list", "topic"]), "", "merged, so deleted");

    menu(cx, "ref-local-renamed", "Stop tracking origin/renamed");
    settle(&ws, cx);
    assert!(git_out(&dir, &["config", "branch.renamed.remote"]).is_empty());

    // A remote branch, deleted on the server.
    click(cx, "refs-group-remotes");
    menu(cx, "ref-remote-branch-origin/renamed", "Delete renamed on origin…");
    click(cx, "dialog-button-Delete on Remote");
    settle(&ws, cx);
    assert!(!git_out(&dir, &["ls-remote", "--heads", "origin"]).contains("renamed"));

    // Upstream set again from the command line, with the remote branch completed.
    command(&ws, cx, "upstream renamed origin/main");
    assert_eq!(git_out(&dir, &["rev-parse", "--abbrev-ref", "renamed@{upstream}"]), "origin/main");
}

#[gpui::test]
fn tags_remotes_and_stashes(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git remote add origin ../$(basename $PWD)-remote.git && git push -q origin main");
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);

    command(&ws, cx, "tag v1 First release");
    assert_eq!(git_out(&dir, &["cat-file", "-t", "v1"]), "tag", "a message makes an annotated tag");
    settle(&ws, cx);
    click(cx, "refs-group-tags");
    menu(cx, "ref-tag-v1", "Push to origin");
    settle(&ws, cx);
    assert!(git_out(&dir, &["ls-remote", "--tags", "origin"]).contains("v1"));
    menu(cx, "ref-tag-v1", "Delete v1…");
    click(cx, "dialog-button-Delete Here and on origin");
    settle(&ws, cx);
    assert!(git_out(&dir, &["tag"]).is_empty() && !git_out(&dir, &["ls-remote", "--tags", "origin"]).contains("v1"));

    let other = format!("{}-remote.git", dir.display());
    command(&ws, cx, &format!("remote-add second {other}"));
    settle(&ws, cx);
    assert!(git_out(&dir, &["remote"]).contains("second"));
    click(cx, "refs-group-remotes");
    menu(cx, "ref-remote-second", "Remove second…");
    click(cx, "dialog-button-Remove");
    settle(&ws, cx);
    assert!(!git_out(&dir, &["remote"]).contains("second"));

    std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
    command(&ws, cx, "stash-save my work");
    settle(&ws, cx);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a\n", "stashed away");
    assert!(git_out(&dir, &["stash", "list"]).contains("my work"));
    menu(cx, "ref-stash-stash@{0}", "Apply");
    settle(&ws, cx);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "changed\n", "applied, and kept");
    menu(cx, "ref-stash-stash@{0}", "Drop stash@{0}…");
    click(cx, "dialog-button-Drop");
    settle(&ws, cx);
    assert!(git_out(&dir, &["stash", "list"]).is_empty());
}

#[gpui::test]
fn reset_and_interactive_rebase_from_the_graph(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        for i in 1..=5 {
            sh(dir, &format!("echo {i} > f{i}.txt && git add . && git commit -qm c{i}"));
        }
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    let row = |dir: &Path, rev: &str| format!("git-row-{}", short(dir, rev));

    // Soft: the commits after it come back as staged changes.
    menu(cx, &row(&dir, "HEAD~1"), "Reset main here, keeping changes staged");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%s"]), "c4");
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "f5.txt");
    sh(&dir, "git commit -qm c5");
    settle(&ws, cx);

    // Interactive: c3 kept but reworded, c4 squashed into it, c5 dropped.
    menu(cx, &row(&dir, "HEAD~2"), "Interactive rebase from here…");
    click(cx, "rebase-message-0");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("c3 and c4");
    for _ in 0..2 {
        click(cx, "rebase-action-1");
    }
    for _ in 0..4 {
        click(cx, "rebase-action-2");
    }
    click(cx, "rebase-start");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "--format=%s"]).lines().collect::<Vec<_>>(), ["c3 and c4", "c2", "c1"], "{}", git_out(&dir, &["log", "-3", "--format=%B--"]));
    assert!(dir.join("f4.txt").exists() && !dir.join("f5.txt").exists());

    // Hard asks first, then drops everything after it.
    std::fs::write(dir.join("f1.txt"), "dirty\n").unwrap();
    menu(cx, &row(&dir, "HEAD~1"), "Reset main here, discarding changes…");
    click(cx, "dialog-button-Reset");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%s"]), "c2");
    assert_eq!(git_out(&dir, &["status", "--porcelain"]), "", "clean");
}

#[gpui::test]
fn the_history_is_searched_and_shows_a_files_history(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo 1 > f.txt && git add . && git -c user.name=Ann commit -qm 'fix login'");
        sh(dir, "echo x > other.txt && git add . && git -c user.name=Bob commit -qm unrelated");
        sh(dir, "echo 2 > f.txt && git commit -qam 'edit f'");
        sh(dir, "git mv f.txt g.txt && git commit -qm rename && echo 3 > g.txt && git commit -qam 'edit g'");
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);

    click(cx, "git-search");
    cx.simulate_input("LOGIN");
    settle(&ws, cx);
    assert_eq!(subjects(&ws, cx), ["fix login"], "message, any case");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("bob");
    settle(&ws, cx);
    assert_eq!(subjects(&ws, cx), ["unrelated"], "author");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input(&short(&dir, "HEAD~1"));
    settle(&ws, cx);
    assert_eq!(subjects(&ws, cx), ["rename"], "hash");
    cx.simulate_keystrokes("escape");
    settle(&ws, cx);
    assert_eq!(subjects(&ws, cx).len(), 5, "everything again");

    // History of g.txt follows it back to f.txt.
    let view = git_tab(&ws, cx);
    view.update(cx, |v, cx| v.set_path_filter(Some("g.txt".into()), cx));
    settle(&ws, cx);
    assert_eq!(subjects(&ws, cx), ["edit g", "rename", "edit f", "fix login"]);
    click(cx, &format!("git-row-{}", short(&dir, "HEAD~2")));
    let spec = view.read_with(cx, |v, cx| v.diff.as_ref().map(|d| d.read(cx).spec.clone()));
    let spec = spec.expect("the file's diff in that commit, beside the details");
    assert_eq!(spec.path, "f.txt", "under the name it had then");
    click(cx, "history-close");
    settle(&ws, cx);
    assert_eq!(subjects(&ws, cx).len(), 5);
}

#[gpui::test]
fn commits_are_compared_and_saved_as_patches(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        for i in 1..=3 {
            sh(dir, &format!("echo {i} > f{i}.txt && git add . && git commit -qm c{i}"));
        }
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    let (c1, c3) = (short(&dir, "HEAD~2"), short(&dir, "HEAD"));

    // Mark the newer one, compare with the older: the older is the base either way.
    menu(cx, &format!("git-row-{c3}"), "Mark to compare with another commit");
    menu(cx, &format!("git-row-{c1}"), &format!("Compare with {c3}"));
    let page = ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Commit(c) => Some((c.read(cx).sha.clone(), c.read(cx).ahead_behind())),
        _ => None,
    });
    let full = |r: &str| git_out(&dir, &["rev-parse", r]);
    assert_eq!(page, Some((format!("{}...{}", full("HEAD~2"), full("HEAD")), Some((2, 0)))));

    command(&ws, cx, &format!("patch-save {c3} patches"));
    let patch = std::fs::read_dir(dir.join("patches")).unwrap().next().unwrap().unwrap().path();
    assert!(patch.to_string_lossy().ends_with("-c3.patch"));
    sh(&dir, "git reset -q --hard HEAD~1");
    let rel = patch.strip_prefix(&dir).unwrap().to_string_lossy().to_string();
    command(&ws, cx, &format!("patch-apply {rel}"));
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%s"]), "c3", "a mail patch comes back as its commit");
}

#[gpui::test]
fn a_conflicted_file_takes_a_whole_side(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, merge_in_conflict);
    settle(&ws, cx);
    let dir = root(&ws, cx);
    command(&ws, cx, "take theirs a.txt");
    settle(&ws, cx);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "theirs\nkeep\n");
    assert!(ws.read_with(cx, |ws, cx| ws.git.read(cx).status.conflicts.is_empty()), "resolved and staged");
}

#[gpui::test]
fn worktrees_submodules_flow_lfs_templates_and_signatures(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "mkdir -p ../$(basename $PWD)-sub && cd ../$(basename $PWD)-sub && git init -q -b main && git -c user.email=t@t -c user.name=t commit -q --allow-empty -m sub");
        sh(dir, INIT);
        sh(dir, "printf 'Subject here\\n\\n# a comment\\n' > .gitmessage && git config commit.template .gitmessage");
        sh(dir, "echo '*.bin filter=lfs diff=lfs merge=lfs -text' > .gitattributes && git add . && git commit -qm one");
        // Deinit keeps the clone in .git/modules, so setting it up again needs no transport.
        sh(dir, "git -c protocol.file.allow=always submodule -q add ../$(basename $PWD)-sub sub && git commit -qm sub && git submodule -q deinit -f sub");
    });
    let dir = root(&ws, cx);
    let name = dir.file_name().unwrap().to_string_lossy().to_string();
    open_repository(&ws, cx);

    // The commit box starts from commit.template (comments left out).
    let msg = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).commit_input.read(cx).text());
    assert_eq!(msg, "Subject here");

    // Worktrees: added from the command line, removed from the menu.
    command(&ws, cx, &format!("worktree-add ../{name}-wt wt"));
    settle(&ws, cx);
    assert!(dir.with_file_name(format!("{name}-wt")).join(".git").exists());
    // Opened beside the project, in this window.
    menu(cx, &format!("ref-worktree-{name}-wt"), "Add to workspace");
    let wt = dir.with_file_name(format!("{name}-wt")).canonicalize().unwrap();
    assert!(ws.read_with(cx, |ws, cx| ws.roots(cx).contains(&wt)));
    menu(cx, &format!("ref-worktree-{name}-wt"), "Remove…");
    click(cx, "dialog-button-Remove");
    settle(&ws, cx);
    assert!(!dir.with_file_name(format!("{name}-wt")).exists());

    // Submodules: set up again from its menu.
    assert!(git_out(&dir, &["submodule", "status"]).starts_with('-'), "not set up yet");
    menu(cx, "ref-submodule-sub", "Update to the recorded commit");
    settle(&ws, cx);
    let status = git_out(&dir, &["submodule", "status"]);
    assert!(!status.starts_with('-') && status.contains("sub"), "set up: {status}");

    // LFS: the group shows for a repository that tracks files with it.
    right_click(cx, "refs-group-lfs");
    assert!(cx.debug_bounds("menu-Pull LFS files").is_some());
    cx.simulate_keystrokes("escape");

    // git-flow, without the extension.
    command(&ws, cx, "flow init");
    command(&ws, cx, "flow feature start login");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "feature/login");
    sh(&dir, "echo l > login.txt && git add login.txt && git commit -qm login");
    settle(&ws, cx);
    menu(cx, "ref-local-feature/login", "Git Flow: finish this feature");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "develop");
    assert!(dir.join("login.txt").exists() && git_out(&dir, &["branch", "--list", "feature/login"]).is_empty());

    // Signing: `sign on` turns it on; a signed commit says so on its page.
    command(&ws, cx, "sign on");
    assert_eq!(git_out(&dir, &["config", "commit.gpgsign"]), "true");
    sh(&dir, "ssh-keygen -q -t ed25519 -N '' -f .key && echo \"t@t $(cat .key.pub)\" > .signers");
    sh(&dir, "git config gpg.format ssh && git config user.signingkey \"$PWD/.key\" && git config gpg.ssh.allowedSignersFile \"$PWD/.signers\"");
    sh(&dir, "git commit -q --allow-empty -m signed");
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%G?"]), "G", "signed with the ssh key");
    let sha = git_out(&dir, &["rev-parse", "HEAD"]);
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&Request::OpenCommit(sha), window, cx));
    settle(&ws, cx);
    let _ = at(cx, "commit-signature");
}

#[gpui::test]
fn the_branches_tree_fits_its_column(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "git commit -q --allow-empty -m one && git branch a-very-long-branch-name-that-cannot-fit-in-a-narrow-column-at-all");
    });
    open_repository(&ws, cx);
    let column = cx.debug_bounds("git-left").expect("the tree's column");
    let row = cx.debug_bounds("ref-local-a-very-long-branch-name-that-cannot-fit-in-a-narrow-column-at-all").expect("row");
    assert!(row.right() <= column.right() + gpui::px(1.), "the row ends inside the column: {row:?} vs {column:?}");
    assert_eq!(row.size.height, gpui::px(24.) * crate::ui::scale(), "one line");
}

fn git_tab(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<crate::git_panel::view::GitView> {
    ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Git(v) => v.clone(),
        _ => panic!("the Git tab is showing"),
    })
}

#[gpui::test]
fn the_git_tab_shows_history_details_diffs_and_asks_in_place(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && echo b > b.txt && git add . && git commit -qm 'add b'");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    command(&ws, cx, "repo");
    let view = git_tab(&ws, cx);
    let head = short(&dir, "HEAD");

    // A commit's details below the table, and a file's diff beside them.
    click(cx, &format!("git-row-{head}"));
    assert!(view.read_with(cx, |v, _| v.details.is_some()));
    click(cx, "commit-file-b.txt");
    assert!(view.read_with(cx, |v, _| v.diff.is_some()), "the diff opens in the tab");

    // A new branch, named right in the tree.
    click(cx, "git-branch");
    cx.simulate_input("topic");
    cx.simulate_keystrokes("enter");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "topic");

    // A branch from a commit, in a small dialog (checked out unless unticked).
    menu(cx, &format!("git-row-{}", short(&dir, "HEAD~1")), "New branch here…");
    cx.simulate_input("from-dialog");
    click(cx, "form-check-Check it out");
    click(cx, "form-submit");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--list", "from-dialog"]), "from-dialog");
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "topic", "not checked out");

    // A tag with a message is an annotated tag.
    menu(cx, &format!("git-row-{head}"), "Tag this commit…");
    cx.simulate_input("v1");
    click(cx, "form-field-Message");
    cx.simulate_input("First");
    click(cx, "form-submit");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["cat-file", "-t", "v1"]), "tag");

    // An empty field doesn't close the dialog: it says what's missing.
    click(cx, "refs-add-remotes");
    click(cx, "form-submit");
    assert!(cx.debug_bounds("form-submit").is_some(), "still asking");
    let url = format!("{}-remote.git", dir.display());
    click(cx, "form-field-URL");
    cx.simulate_input(&url);
    click(cx, "form-submit");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["remote"]), "origin", "the name starts as origin");

    // Stash from the toolbar: the message is typed in the tree.
    std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
    click(cx, "git-stash");
    cx.simulate_input("half done");
    cx.simulate_keystrokes("enter");
    settle(&ws, cx);
    assert!(git_out(&dir, &["stash", "list"]).contains("half done"));

    // Search filters the table.
    click(cx, "git-search");
    cx.simulate_input("add b");
    settle(&ws, cx);
    assert_eq!(subjects(&ws, cx), ["add b"]);
}

#[gpui::test]
fn the_git_tab_fits_a_narrow_window(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "git commit -q --allow-empty -m 'a commit with a long message that cannot fit on a narrow screen at all, really'");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    command(&ws, cx, "repo");
    ws.update(cx, |ws, cx| {
        ws.side_visible = false;
        cx.notify();
    });
    cx.simulate_resize(gpui::size(gpui::px(620.), gpui::px(700.)));
    settle(&ws, cx);
    let _ = at(cx, "git-view");
    let tab = cx.debug_bounds("git-view").unwrap();
    let inside = |cx: &mut VisualTestContext, s: &str| {
        let b = cx.debug_bounds(sel(s)).unwrap_or_else(|| panic!("{s} on screen"));
        assert!(b.right() <= tab.right() + gpui::px(1.), "{s} ends inside the tab: {b:?} vs {tab:?}");
    };
    inside(cx, &format!("git-row-{}", short(&dir, "HEAD")));
    inside(cx, "git-search");
    inside(cx, "git-refresh");
    assert!(cx.debug_bounds("git-author-0").is_none(), "no author column when narrow");
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    settle(&ws, cx);
    let _ = at(cx, "git-author-0");
    let _ = at(cx, "ref-local-main");
}

#[gpui::test]
fn the_git_tab_stages_commits_amends_and_moves_by_keyboard(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && echo b > a.txt && echo new > b.txt");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    command(&ws, cx, "repo");
    let view = git_tab(&ws, cx);

    click(cx, "git-local");
    assert!(view.read_with(cx, |v, _| v.local));
    click(cx, "unstaged-a.txt");
    assert!(view.read_with(cx, |v, _| v.edit.is_some()), "an unstaged change opens as an editable diff");
    click(cx, "unstaged-all");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "a.txt\nb.txt");
    click(cx, "staged-b.txt");
    assert!(view.read_with(cx, |v, _| v.diff.is_some()), "a staged change opens its diff");

    click(cx, "git-commit-msg");
    cx.simulate_input("Two files");
    click(cx, "git-commit");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%s"]), "Two files");
    assert_eq!(git_out(&dir, &["status", "--porcelain"]), "", "all committed");

    // Amend starts from the last message and folds the new change in.
    std::fs::write(dir.join("a.txt"), "c\n").unwrap();
    settle(&ws, cx);
    click(cx, "git-local");
    click(cx, "unstaged-all");
    settle(&ws, cx);
    click(cx, "git-amend");
    assert_eq!(view.read_with(cx, |v, cx| v.commit_msg.read(cx).text()), "Two files");
    click(cx, "git-commit");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-list", "--count", "HEAD"]), "2", "amended, not a new commit");
    assert_eq!(git_out(&dir, &["show", "HEAD:a.txt"]), "c");

    // ↓ / ↑ move through the history.
    let first = git_out(&dir, &["rev-parse", "HEAD"]);
    let second = git_out(&dir, &["rev-parse", "HEAD~1"]);
    click(cx, &format!("git-row-{}", short(&dir, "HEAD")));
    cx.simulate_keystrokes("down");
    let shown = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.details.as_ref().map(|d| d.read(cx).sha.clone()));
    assert_eq!(shown(cx), Some(second));
    cx.simulate_keystrokes("up");
    assert_eq!(shown(cx), Some(first));
}

#[gpui::test]
fn the_git_tab_finishes_or_aborts_a_merge(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, merge_in_conflict);
    let dir = root(&ws, cx);
    settle(&ws, cx);
    command(&ws, cx, "repo");
    // Continue is there but waits for the last conflict.
    let _ = at(cx, "git-op-continue");
    let _ = at(cx, "git-op-detail");
    click(cx, "git-op-continue");
    assert!(ws.read_with(cx, |ws, cx| ws.git.read(cx).status.op.is_some()), "not while a file is conflicted");
    click(cx, "git-local");
    let _ = at(cx, "conflicts-a.txt");

    // Resolved and staged: Commit Merge appears and finishes it.
    sh(&dir, "printf 'both\\nkeep\\n' > a.txt && git add a.txt");
    settle(&ws, cx);
    click(cx, "git-op-continue");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "a merge commit");
    assert!(cx.debug_bounds("git-op-abort").is_none(), "the banner is gone");

    // Another merge, aborted.
    sh(&dir, "git switch -qc other HEAD~1 && printf 'other\\nkeep\\n' > a.txt && git commit -qam other && git switch -q main && git merge other");
    settle(&ws, cx);
    click(cx, "git-op-abort");
    settle(&ws, cx);
    assert!(ws.read_with(cx, |ws, cx| ws.git.read(cx).status.op.is_none()));
}

#[gpui::test]
fn the_tree_selects_commits_and_changed_files_have_menus(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git -c tag.gpgSign=false tag v1");
        sh(dir, "git switch -qc side && echo s > s.txt && git add . && git commit -qm side && git switch -q main");
        sh(dir, "echo b > b.txt && git add . && git commit -qm two && echo changed > a.txt");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);

    // The table follows a click in the tree.
    open_repository(&ws, cx);
    let view = git_tab(&ws, cx);
    click(cx, "refs-group-tags");
    click(cx, "ref-tag-v1");
    let picked = view.read_with(cx, |v, cx| v.selected_commit().and_then(|ix| v.repo.read(cx).commits.get(ix).map(|c| c.sha.clone())));
    assert_eq!(picked, Some(git_out(&dir, &["rev-parse", "v1"])));

    let shown = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.details.as_ref().map(|d| d.read(cx).sha.clone()));
    // `side` isn't in the history shown: it shows every branch, then selects it.
    assert!(!ws.read_with(cx, |ws, cx| ws.git.read(cx).graph_all));
    click(cx, "ref-local-side");
    settle(&ws, cx);
    assert_eq!(shown(cx), Some(git_out(&dir, &["rev-parse", "side"])));
    assert!(ws.read_with(cx, |ws, cx| ws.git.read(cx).graph_all), "all branches on");
    click(cx, "git-all");
    settle(&ws, cx);
    assert!(!ws.read_with(cx, |ws, cx| ws.git.read(cx).graph_all), "and off again from the toolbar");

    // A changed file's menu stages and unstages it.
    click(cx, "git-local");
    menu(cx, "unstaged-a.txt", "Stage");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "a.txt");
    menu(cx, "staged-a.txt", "Unstage");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "");
}

#[gpui::test]
fn conflicted_files_open_the_merge_editor_or_take_a_side(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, merge_in_conflict);
    let dir = root(&ws, cx);
    settle(&ws, cx);
    command(&ws, cx, "repo");
    click(cx, "git-local");
    click(cx, "conflicts-a.txt");
    assert!(ws.read_with(cx, |ws, _| matches!(ws.tabs[ws.active.unwrap()].kind, TabKind::Merge(_))), "the merge editor opens");
    command(&ws, cx, "repo");
    menu(cx, "conflicts-a.txt", "Take theirs (the whole file)");
    settle(&ws, cx);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "theirs\nkeep\n");
    assert!(ws.read_with(cx, |ws, cx| ws.git.read(cx).status.conflicts.is_empty()));
}

#[gpui::test]
fn long_histories_load_more_as_you_scroll(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        // 900 commits at once (fast-import), more than one page of history.
        sh(dir, "(for i in $(seq 1 900); do printf 'commit refs/heads/main\\ncommitter t <t@t> %s +0000\\ndata <<END\\nc%s\\nEND\\n\\n' $((1700000000 + i)) $i; done) | git fast-import --quiet && git reset -q --hard main");
    });
    settle(&ws, cx);
    command(&ws, cx, "repo");
    let count = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.git.read(cx).commits.len());
    assert_eq!(count(cx), crate::repo::HISTORY_PAGE);
    let dir = root(&ws, cx);
    let table = at(cx, &format!("git-row-{}", short(&dir, "HEAD")));
    for _ in 0..60 {
        cx.simulate_event(gpui::ScrollEvent { position: table, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-2000.))), ..Default::default() });
        cx.run_until_parked();
    }
    settle(&ws, cx);
    assert_eq!(count(cx), 900, "the rest came in at the end of the list");
}

#[gpui::test]
fn the_git_tab_fetches_quietly_and_counts_the_subject(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "git commit -q --allow-empty -m one && git remote add origin ../$(basename $PWD)-remote.git && git push -q -u origin main");
        sh(dir, "git clone -q ../$(basename $PWD)-remote.git ../$(basename $PWD)-other && cd ../$(basename $PWD)-other && git -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'from elsewhere' && git push -q");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    command(&ws, cx, "repo");
    let view = git_tab(&ws, cx);
    view.update(cx, |v, cx| v.fetch_quietly(cx));
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%s", "origin/main"]), "from elsewhere");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.git.read(cx).status.behind), 1, "the counts know");
    let _ = at(cx, "git-pull");

    std::fs::write(dir.join("a.txt"), "x\n").unwrap();
    settle(&ws, cx);
    click(cx, "git-local");
    click(cx, "git-commit-msg");
    cx.simulate_input(&"a".repeat(80));
    let _ = at(cx, "git-subject-len");
}

/// A stand-in for `gh`: pull request #7 (branch `login` into `main`) with one line comment;
/// every call is written to `gh.log` beside it.
const FAKE_GH: &str = r#"#!/bin/sh
echo "$*" >> "$(dirname "$0")/gh.log"
case "$1 $2" in
  "pr list") case "$*" in *"--head newwork"*) echo '[]' ; exit 0 ;; esac; echo '[{"number":7,"title":"Login page","author":{"login":"ann"},"headRefName":"login","baseRefName":"main","isDraft":false,"reviewDecision":"REVIEW_REQUIRED","reviewRequests":[{"login":"me"}],"statusCheckRollup":[{"name":"ci","conclusion":"SUCCESS"}],"updatedAt":"2026-11-14T10:00:00Z"}]' ;;
  "pr view") case "$*" in *"pr view 9 "*) echo '{"number":9,"title":"Feature","body":"","author":{"login":"ann"},"state":"MERGED","url":"https://example.invalid/pr/9","headRefName":"feat","baseRefName":"main","headRepositoryOwner":{"login":"ann"},"headRefOid":"'"$(git --git-dir=../$(basename $PWD)-remote.git rev-parse refs/pull/9/head)"'","baseRefOid":"'"$(git --git-dir=../$(basename $PWD)-remote.git rev-parse main^1)"'","additions":1,"deletions":0,"isDraft":false,"mergeable":"UNKNOWN","comments":[],"reviews":[],"statusCheckRollup":[],"commits":[{"oid":"'"$(git --git-dir=../$(basename $PWD)-remote.git rev-parse refs/pull/9/head)"'","messageHeadline":"Feature","authors":[{"login":"ann"}],"committedDate":"2026-11-14T10:00:00Z"}]}'; exit 0 ;; esac; echo '{"number":7,"title":"Login page","body":"Adds the login page.\\r\\n\\r\\n```mermaid\\r\\nflowchart LR\\r\\n  Form --> Session\\r\\n```","author":{"login":"ann"},"state":"OPEN","url":"https://example.invalid/pr/7","headRefName":"login","baseRefName":"main","headRepositoryOwner":{"login":"ann"},"headRefOid":"'"$(git rev-parse refs/oskl/pr/7 2>/dev/null)"'","additions":1,"deletions":0,"isDraft":false,"reviewDecision":"REVIEW_REQUIRED","mergeable":"MERGEABLE","reviewRequests":[{"login":"carol"}],"assignees":[{"login":"bob"}],"labels":[{"name":"bug","color":"d73a4a"}],"comments":[{"id":"IC_1","author":{"login":"bob"},"body":"Thanks!","createdAt":"2026-11-14T11:00:00Z"},{"id":"IC_2","author":{"login":"me"},"body":"Mine","createdAt":"2026-11-14T11:30:00Z"}],"reviews":[{"id":"R_1","author":{"login":"bob"},"state":"CHANGES_REQUESTED","body":"Needs work","submittedAt":"2026-11-14T12:00:00Z"},{"id":"R_2","author":{"login":"me"},"state":"COMMENTED","body":"","submittedAt":"2026-11-14T12:30:00Z"}],"statusCheckRollup":[{"name":"build","workflowName":"CI","conclusion":"SUCCESS","status":"COMPLETED","detailsUrl":"https://example.invalid/run/1"},{"name":"lint","workflowName":"CI","conclusion":"","status":"IN_PROGRESS","detailsUrl":"https://example.invalid/run/2"},{"name":"test","workflowName":"CI","conclusion":"FAILURE","status":"COMPLETED","detailsUrl":"https://github.com/o/r/actions/runs/55/job/66"}],"commits":[{"oid":"'"$(git --git-dir=../$(basename $PWD)-remote.git rev-parse refs/pull/7/head)"'","messageHeadline":"Login page","authors":[{"login":"ann"}],"committedDate":"2026-11-14T10:00:00Z"}]}' ;;
  "api repos/{owner}/{repo}/pulls/7/comments?per_page=100") echo '[{"id":101,"pull_request_review_id":55,"path":"login.txt","line":1,"body":"Nice","user":{"login":"bob"},"created_at":"2026-11-14T12:00:00Z","diff_hunk":"@@ -0,0 +1,3 @@\\n+login"},{"id":102,"pull_request_review_id":55,"path":"login.txt","line":2,"side":"RIGHT","body":"Try this:\\n```suggestion\\nFORM\\n```","user":{"login":"bob"},"created_at":"2026-11-14T12:01:00Z","diff_hunk":"@@ -0,0 +1,3 @@\\n+login\\n+form"}]' ;;
  "api repos/{owner}/{repo}/pulls/7/reviews?per_page=100") echo '[{"id":55,"node_id":"R_1"}][{"id":56,"node_id":"R_2","commit_id":"'"$(git rev-parse main)"'"}]' ;;
  "api graphql") case "$*" in *reviewThreads*) echo '{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[{"id":"T_1","isResolved":false,"comments":{"nodes":[{"databaseId":101}]}}]},"timelineItems":{"nodes":[{"actor":{"login":"ann"},"beforeCommit":{"abbreviatedOid":"aaaaaaa"},"afterCommit":{"abbreviatedOid":"bbbbbbb"},"createdAt":"2026-11-14T13:00:00Z"}]}}}}}' ;; *) echo '{}' ;; esac ;;
  "api user") echo me ;;
  "pr edit"|"pr ready"|"run rerun") echo ok ;;
  "run view") printf 'test\tRun tests\t2026-12-04T10:00:00.1Z /home/runner/work/app/app/login.txt:2:3 error boom\n' ;;
  "label list") echo '[{"name":"bug","color":"d73a4a","description":""},{"name":"docs","color":"0075ca","description":""}]' ;;
  "api repos/{owner}/{repo}/collaborators?per_page=100") printf 'bob\ncarol\ndee\n' ;;
  "pr close"|"pr reopen"|"pr merge") echo ok ;;
  "repo view") echo '{"mergeCommitAllowed":true,"squashMergeAllowed":true,"rebaseMergeAllowed":false}' ;;
  "api --method") case "$*" in *--input*) for a; do last=$a; done; cat "$last" >> "$(dirname "$0")/gh.log"; echo >> "$(dirname "$0")/gh.log" ;; esac; echo '{}' ;;
  "pr review"|"pr comment") echo ok ;;
  "pr create") echo "https://example.invalid/pr/8" ;;
  "pr checkout") git switch -q -c login refs/oskl/pr/7 ;;
  *) echo "unknown: $*" >&2; exit 1 ;;
esac
"#;

/// The fake gh, one for the whole run: `OSKL_GH` is process-wide, so tests running at the same
/// time share it (it answers any repository) and its log.
fn fake_gh() -> std::path::PathBuf {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let dir = std::env::temp_dir().join(format!("oskl-fake-gh-{}", std::process::id()));
    ONCE.call_once(|| {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("gh"), FAKE_GH).unwrap();
        sh(&dir, "chmod +x gh");
        unsafe { std::env::set_var("OSKL_GH", dir.join("gh")) };
    });
    dir.join("gh")
}

#[gpui::test]
fn the_history_filter_applies_at_once_and_labels_only_the_picked_branches(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm base && git tag v1 && git branch stale");
        sh(dir, "git switch -qc feature && echo f > f.txt && git add . && git commit -qm feat && git tag v2");
        sh(dir, "git switch -qc other main && echo o > o.txt && git add . && git commit -qm other-work");
        sh(dir, "git switch -q main && echo m > m.txt && git add . && git commit -qm main-work");
    });
    open_repository(&ws, cx);
    let shown = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.repo.read(cx).commits.iter().map(|c| (c.subject.clone(), c.refs.iter().map(|r| r.name.clone()).collect::<Vec<_>>())).collect::<Vec<_>>())
    };
    click(cx, "graph-scope");
    settle(&ws, cx);
    click(cx, "scope-local-feature");
    settle(&ws, cx);
    // Only feature's history, labelled with feature and its tags: not with stale, another
    // branch on the shared commit.
    let picked = shown(&ws, cx);
    let subjects: Vec<&str> = picked.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(subjects, ["feat", "base"], "{picked:?}");
    let labels: Vec<&String> = picked.iter().flat_map(|(_, r)| r).collect();
    assert_eq!(labels, ["feature", "v2", "v1"].map(String::from).iter().collect::<Vec<_>>(), "{picked:?}");
    // A second pick adds its branch at once.
    click(cx, "scope-local-other");
    settle(&ws, cx);
    let picked = shown(&ws, cx);
    assert!(picked.iter().any(|(s, _)| s == "other-work") && !picked.iter().any(|(s, _)| s == "main-work"), "{picked:?}");
    let mut labels: Vec<String> = picked.iter().flat_map(|(_, r)| r.clone()).collect();
    labels.sort();
    assert_eq!(labels, ["feature", "other", "v1", "v2"]);
}

#[gpui::test]
fn a_pull_request_is_opened_from_the_sidebar(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git remote add origin ../$(basename $PWD)-remote.git && git push -q -u origin main");
        sh(dir, "git switch -qc shared && echo s > s.txt && git add . && git commit -qm shared && git push -q -u origin shared && echo t > t.txt && git add . && git commit -qm later && git switch -q main");
        sh(dir, "git switch -qc newwork && echo b > b.txt && git add . && git commit -qm 'Add the b file' -m 'Because b matters.'");
        fake_gh();
    });
    let dir = root(&ws, cx);
    let log = || std::fs::read_to_string(fake_gh().with_file_name("gh.log")).unwrap_or_default();
    settle(&ws, cx);
    // Source Control, the work committed: no button there (the sidebar's + proposes it).
    show_git(&ws, cx);
    settle(&ws, cx);
    assert!(cx.debug_bounds("git-new-pr").is_none());
    let form = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| ws.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Commit(c) if c.read(cx).create.is_some() => Some(c.clone()),
            _ => None,
        }))
    };

    // Pull requests are a source of Review.
    click(cx, "act-git");
    settle(&ws, cx);
    click(cx, "act-prs");
    settle(&ws, cx);
    click(cx, "pr-new");
    settle(&ws, cx);
    let view = form(&ws, cx).expect("the form opens in a tab");
    assert_eq!(view.read_with(cx, |v, _| v.compare.clone()), Some(("main".into(), "newwork".into())), "from this branch into the default one");
    // One commit: its subject and body to start from.
    let title = cx.debug_bounds("pr-new-title").expect("the title box");
    let _ = title;
    // Preview shows the description as it will read on GitHub, Write the box again.
    click(cx, "md-tab-preview");
    let _ = at(cx, "md-preview");
    assert!(cx.debug_bounds("pr-new-body").is_none());
    click(cx, "md-tab-write");
    let _ = at(cx, "pr-new-body");
    assert_eq!(view.read_with(cx, |v, cx| v.form_text(cx)), Some(("Add the b file".into(), "Because b matters.".into())));
    // The pickers: origin's branches for the base (not the one compared), and for the compared
    // one those too and the ones only here; how far origin is behind each, and Push.
    click(cx, "compare-base");
    let _ = at(cx, "compare-branch-shared");
    let _ = at(cx, "compare-branch-main");
    assert!(cx.debug_bounds("compare-branch-newwork").is_none(), "not on origin, and it's the compared one");
    assert!(cx.debug_bounds("compare-branch-origin/main").is_none(), "named as on GitHub");
    click(cx, "compare-base");
    click(cx, "compare-other");
    let _ = at(cx, "compare-branch-newwork");
    let _ = at(cx, "compare-branch-shared");
    assert!(cx.debug_bounds("compare-branch-main").is_none(), "the base isn't offered again");
    let behind = view.read_with(cx, |v, _| v.pr_branch("shared"));
    assert_eq!(behind.map(|b| (b.on_remote, b.unpushed)), Some((true, 1)), "origin/shared is a commit behind");
    // Picking shared (origin a commit behind it): a banner says so, with Push.
    click(cx, "compare-branch-shared");
    settle(&ws, cx);
    let _ = at(cx, "compare-push-shared");
    click(cx, "compare-push-shared");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "origin/shared"]), git_out(&dir, &["rev-parse", "shared"]), "pushed");
    assert!(cx.debug_bounds("compare-push-shared").is_none(), "nothing left to push");
    // Back to newwork, not on GitHub yet: Push there too (Create pushes it anyway).
    click(cx, "compare-other");
    click(cx, "compare-branch-newwork");
    settle(&ws, cx);
    let _ = at(cx, "compare-push-newwork");
    // The sidebar's + opens the same form, not a second one.
    click(cx, "pr-new");
    settle(&ws, cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.tabs.iter().filter(|t| matches!(&t.kind, TabKind::Commit(c) if c.read(cx).create.is_some())).count()), 1);

    // Create: the branch is pushed, gh opens it, and its review takes the form's place.
    click(cx, "pr-new-create");
    settle(&ws, cx);
    assert!(log().contains("pr create --base main --head newwork --title Add the b file --body Because b matters."), "{}", log());
    assert!(git_out(&dir, &["ls-remote", "origin", "newwork"]).contains("refs/heads/newwork"), "pushed first");
    assert!(form(&ws, cx).is_none(), "the form closed");
    assert_eq!(ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Pr(v) => Some(v.read(cx).number),
        _ => None,
    }), Some(8));

    // On the default branch (here the only one of its own), + still opens the form: the branch
    // to propose is chosen there.
    sh(&dir, "git switch -q main");
    settle(&ws, cx);
    click(cx, "pr-new");
    settle(&ws, cx);
    let view = form(&ws, cx).expect("the form opens");
    assert_eq!(view.read_with(cx, |v, _| v.compare.clone()), Some(("main".into(), String::new())));
}

#[gpui::test]
fn a_merged_pull_request_still_lists_what_it_changed(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git remote add origin ../$(basename $PWD)-remote.git && git push -q -u origin main");
        sh(dir, "git switch -qc feat && echo f > f.txt && git add . && git commit -qm Feature && git push -q origin feat:refs/pull/9/head");
        // Merged: main now holds it.
        sh(dir, "git switch -q main && git merge -q --no-ff -m 'Merge feat' feat && git push -q origin main");
        // A stale remote branch where the base's would go (origin/main/old next to origin/main):
        // git can't update origin/main, which mustn't matter here.
        sh(dir, "git branch -q --unset-upstream && git update-ref -d refs/remotes/origin/main && git update-ref refs/remotes/origin/main/old HEAD");
        fake_gh();
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open_pr_tab(dir.clone(), 9, false, window, cx));
    settle(&ws, cx);
    let pr = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Pr(v) => Some(v.clone()),
        _ => None,
    });
    let files = pr.unwrap().read_with(cx, |p, _| match &p.files {
        Some(Ok(f)) => Ok(f.list.iter().map(|c| c.path.clone()).collect::<Vec<_>>()),
        Some(Err(e)) => Err(e.clone()),
        None => Err("not read".into()),
    });
    assert_eq!(files, Ok(vec!["f.txt".to_string()]), "what it changed, against main as it was");

    // The diff's own buttons work here too (no file history: it has no place in a pull request).
    let pr = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Pr(v) => v.clone(),
        _ => panic!("the pull request"),
    });
    pr.update(cx, |p, cx| {
        p.set_tab(crate::git_panel::pr::Tab::Files, cx);
        p.open_ix(0, cx);
    });
    settle(&ws, cx);
    assert!(cx.debug_bounds("open-file").is_some() && cx.debug_bounds("file-history").is_none());
    click(cx, "open-file");
    settle(&ws, cx);
    let opened = ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Editor(e) => e.read(cx).path.clone(),
        _ => None,
    });
    assert_eq!(opened, Some(dir.join("f.txt")));
}

#[gpui::test]
fn pull_requests_have_their_own_sidebar_and_are_reviewed_in_a_tab(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git remote add origin ../$(basename $PWD)-remote.git && git push -q -u origin main");
        sh(dir, "git switch -qc login && printf 'login\\nform\\nbutton\\n' > login.txt && git add . && git commit -qm 'Login page' && git push -q origin login:refs/pull/7/head && git switch -q main && git branch -qD login");
        fake_gh();
    });
    let dir = root(&ws, cx);
    let log = || std::fs::read_to_string(fake_gh().with_file_name("gh.log")).unwrap_or_default();
    settle(&ws, cx);
    let pr_tab = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
            TabKind::Pr(v) => Some(v.clone()),
            _ => None,
        })
    };

    // A source of Review, beside the working tree's changes; a state filter asks gh for those.
    click(cx, "act-git");
    settle(&ws, cx);
    click(cx, "act-prs");
    settle(&ws, cx);
    assert!(ws.read_with(cx, |ws, _| ws.side == Side::Prs));
    assert!(log().contains("pr list --state open"), "{}", log());
    click(cx, "pr-filter-merged");
    settle(&ws, cx);
    assert!(log().contains("pr list --state merged"), "{}", log());
    click(cx, "pr-filter-open");
    click(cx, "pr-whose-ToReview");
    settle(&ws, cx);
    assert!(log().contains("--search review-requested:@me"), "{}", log());
    click(cx, "pr-whose-All");
    // Back to a state already read: its list shows at once while gh reads it again.
    cx.run_until_parked();
    let _ = at(cx, "pr-row-7");
    settle(&ws, cx);

    click(cx, "pr-row-7");
    settle(&ws, cx);
    let pr = pr_tab(&ws, cx).expect("the review opens in its own tab");
    assert!(pr.read_with(cx, |p, _| matches!(&p.detail, Some(Ok(_)))), "read with gh");
    let _ = at(cx, "pr-conversation");
    // A Mermaid diagram in the description is drawn (GitHub sends it with \r\n line ends).
    settle(&ws, cx);
    assert!(cx.debug_bounds("md-mermaid-tiles-1").is_some(), "the description's diagram is drawn");

    // Its files, from its commits fetched here, open their diff.
    click(cx, "pr-tab-files");
    settle(&ws, cx);
    click(cx, "pr-file-login.txt");
    settle(&ws, cx);
    assert!(pr.read_with(cx, |p, _| p.diff.is_some()));
    // The diff's own header checks the file off (no separate row above it).
    assert!(cx.debug_bounds("pr-mark-reviewed").is_some(), "Mark reviewed in the diff's header");
    click(cx, "pr-mark-reviewed");
    assert_eq!(pr.read_with(cx, |p, _| p.review_progress().0), 1, "checked off");

    // A commit picked in Commits opens there: its files and their diff, until Back.
    click(cx, "pr-tab-commits");
    let sha = git_out(&dir, &["rev-parse", "--short=7", "refs/oskl/pr/7"]);
    click(cx, &format!("pr-commit-{sha}"));
    settle(&ws, cx);
    assert!(pr.read_with(cx, |p, _| p.commit.is_some() && p.tab == crate::git_panel::pr::Tab::Commits && matches!(p.shown_files(), Some(Ok(f)) if f.list.len() == 1)));
    click(cx, "pr-file-login.txt");
    settle(&ws, cx);
    assert!(pr.read_with(cx, |p, _| p.diff.is_some()));
    click(cx, "pr-commit-back");
    assert!(pr.read_with(cx, |p, _| p.commit.is_none() && p.diff.is_none()));
    let _ = at(cx, &format!("pr-commit-{sha}"));
    click(cx, "pr-tab-files");

    // The filter lists matching files flat.
    click(cx, "pr-files-filter");
    cx.simulate_input("login");
    let _ = at(cx, "pr-file-login.txt");
    click(cx, "pr-file-login.txt");
    settle(&ws, cx);

    // Only what came after my last review, then all of it again.
    click(cx, "pr-since");
    settle(&ws, cx);
    let _ = at(cx, "pr-between");
    assert!(pr.read_with(cx, |p, _| matches!(p.shown_files(), Some(Ok(f)) if f.list.len() == 1) && p.diff.is_some()), "its first file is open");
    click(cx, "pr-show-all-files");
    click(cx, "pr-file-login.txt");
    settle(&ws, cx);

    // The + on a line opens a box under it, below the comment already there: a single
    // comment goes at once.
    let _ = at(cx, "pr-thread-login.txt-1");
    click(cx, "diff-comment-new-1");
    settle(&ws, cx);
    click(cx, "pr-line-input");
    cx.simulate_input("Looks right");
    click(cx, "pr-line-single");
    settle(&ws, cx);
    assert!(log().contains("path=login.txt") && log().contains("line=1") && log().contains("body=Looks right"), "{}", log());
    // C comments on the selected line, with its text to change as a suggestion; ⌘Enter keeps it
    // for the review, where it can be changed and taken out.
    let diff = pr.read_with(cx, |p, _| p.diff.clone().unwrap());
    cx.update(|window, cx| window.focus(&diff.read(cx).focus_target(cx), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("g c");
    settle(&ws, cx);
    assert_eq!(pr.read_with(cx, |p, _| p.line_box.as_ref().map(|b| (b.new_side, b.line))), Some((true, 1)));
    click(cx, "pr-line-suggest");
    click(cx, "pr-line-input");
    cx.simulate_keystrokes("cmd-enter");
    settle(&ws, cx);
    assert_eq!(pr.read_with(cx, |p, _| p.pending.iter().map(|d| d.body.clone()).collect::<Vec<_>>()), ["```suggestion\nlogin\n```"]);
    click(cx, "pr-pending-edit-0");
    settle(&ws, cx);
    click(cx, "pr-line-input");
    cx.simulate_input("Or: ");
    click(cx, "pr-line-review");
    settle(&ws, cx);
    let bodies = pr.read_with(cx, |p, _| p.pending.iter().map(|d| d.body.clone()).collect::<Vec<_>>());
    assert!(bodies.len() == 1 && bodies[0].contains("Or: "), "changed, not added: {bodies:?}");
    click(cx, "pr-pending-del-0");
    settle(&ws, cx);
    // Start a review on lines 1 to 3 (Shift-click a second +): the comment waits, shown under
    // them, and kept on disk ...
    click(cx, "diff-comment-new-1");
    settle(&ws, cx);
    // Shift-click a second + ...
    let third = at(cx, "diff-comment-new-3");
    cx.simulate_click(third, gpui::Modifiers::shift());
    settle(&ws, cx);
    assert_eq!(pr.read_with(cx, |p, _| p.line_box.as_ref().map(|b| (b.start, b.line))), Some((Some(1), 3)));
    // ... or press one + and drag down over the others.
    click(cx, "pr-line-cancel");
    let (first, third) = (at(cx, "diff-comment-new-1"), at(cx, "diff-comment-new-3"));
    cx.simulate_mouse_down(first, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(third, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    cx.simulate_mouse_up(third, gpui::MouseButton::Left, gpui::Modifiers::none());
    settle(&ws, cx);
    assert_eq!(pr.read_with(cx, |p, _| p.line_box.as_ref().map(|b| (b.start, b.line))), Some((Some(1), 3)));
    assert_eq!(pr.read_with(cx, |p, cx| p.diff.as_ref().and_then(|d| d.read(cx).marked)), Some((true, 1, 3)), "the lines are tinted");
    click(cx, "pr-line-input");
    cx.simulate_input("Rename this");
    click(cx, "pr-line-review");
    settle(&ws, cx);
    assert_eq!(pr.read_with(cx, |p, _| p.pending.len()), 1);
    let _ = at(cx, "pr-pending-del-0");
    let kept = git_out(&dir, &["rev-parse", "--git-path", "oskl/review-7.json"]);
    assert!(std::fs::read_to_string(dir.join(&kept)).unwrap().contains("Rename this"));
    // One left from before on a line GitHub wouldn't take: it goes into the review's text.
    pr.update(cx, |p, _| p.pending.push(crate::git::gh::DraftComment { path: "login.txt".into(), line: 50, new_side: true, body: "Far away".into(), start_line: None }));
    // ... until Finish your review sends it with the approval.
    click(cx, "pr-review");
    let _ = at(cx, "pr-pending-0");
    click(cx, "pr-kind-approve");
    click(cx, "pr-submit-review");
    settle(&ws, cx);
    assert!(log().contains("pulls/7/reviews --input"), "{}", log());
    assert!(log().contains(r#""event":"APPROVE""#) && log().contains(r#""body":"Rename this""#) && log().contains(r#""side":"RIGHT""#), "{}", log());
    assert!(log().contains(r#""start_line":1"#) && log().contains(r#""line":3"#), "{}", log());
    assert!(log().contains("`login.txt:50`: Far away") && !log().contains(r#""line":50"#), "{}", log());
    assert_eq!(pr.read_with(cx, |p, _| p.pending.len()), 0);
    assert!(!dir.join(&kept).exists(), "nothing pending left");

    // The description's text is selectable: dragged across, ⌘C copies it.
    click(cx, "pr-tab-conversation");
    settle(&ws, cx);
    let body = cx.debug_bounds("pr-md-0").expect("the description");
    // Across its first line (below it is the diagram, a picture).
    let (from, to) = (gpui::point(body.left() + gpui::px(1.), body.top() + gpui::px(4.)), gpui::point(body.right() - gpui::px(1.), body.top() + gpui::px(12.)));
    cx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(pr.read_with(cx, |p, _| p.sel.text()).contains("Adds the login page"), "{:?}", pr.read_with(cx, |p, _| p.sel.text()));
    cx.simulate_keystrokes("cmd-c");
    assert!(cx.read_from_clipboard().and_then(|c| c.text()).is_some_and(|t| t.contains("Adds the login page")), "⌘C copied it");
    // The conversation: its checks (each a link to its run), whether it merges, a comment box
    // with its preview.
    click(cx, "pr-tab-conversation");
    settle(&ws, cx);
    let _ = at(cx, "pr-check-CI / build");
    let _ = at(cx, "pr-check-CI / lint");
    let _ = at(cx, "pr-merge-state");
    // (scrolled down to the box first)
    let page = at(cx, "pr-conversation");
    cx.simulate_event(gpui::ScrollEvent { position: page, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-5000.))), ..Default::default() });
    cx.run_until_parked();
    click(cx, "pr-comment-input");
    cx.simulate_input("Ship it");
    click(cx, "md-tab-preview");
    let _ = at(cx, "md-preview");
    // ⌘Enter twice (or two clicks) sends it once.
    pr.update(cx, |p, cx| {
        p.post_comment(cx);
        p.post_comment(cx);
    });
    settle(&ws, cx);
    assert_eq!(log().matches("pr comment 7 --body Ship it").count(), 1, "{}", log());

    // Commits grouped, the force push, bob's review with his thread under it (back up top).
    cx.simulate_event(gpui::ScrollEvent { position: page, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(5000.))), ..Default::default() });
    cx.run_until_parked();
    let _ = at(cx, &format!("pr-timeline-commit-{sha}"));
    let _ = at(cx, "pr-force-push-0");
    // Resolve the thread; edit my own comment (Cancel leaves it, Update comment sends it).
    click(cx, "pr-resolve-101");
    // Shown resolved at once (folded), before GitHub answers ...
    let _ = at(cx, "pr-thread-toggle-101");
    settle(&ws, cx);
    assert!(log().contains("resolveReviewThread") && log().contains("id=T_1"), "{}", log());
    // ... and kept so though a read right after still says otherwise.
    let _ = at(cx, "pr-thread-toggle-101");
    // Reload reads it all again: GitHub's answer (here: not resolved) counts.
    click(cx, "pr-reload");
    settle(&ws, cx);
    let _ = at(cx, "pr-resolve-101");
    assert!(cx.debug_bounds("pr-edit-IC_1").is_none(), "not mine");
    click(cx, "pr-edit-IC_2");
    let _ = at(cx, "pr-edit-input");
    click(cx, "pr-edit-cancel");
    assert!(pr.read_with(cx, |p, _| p.editing.is_none()));
    click(cx, "pr-edit-IC_2");
    click(cx, "pr-edit-save");
    settle(&ws, cx);
    assert!(log().contains("updateIssueComment") && log().contains("id=IC_2"), "{}", log());

    // Merge: the arrow offers the ways the repository allows; Squash and merge asks for the
    // commit's message, as GitHub suggests it.
    let page = at(cx, "pr-conversation");
    cx.simulate_event(gpui::ScrollEvent { position: page, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-5000.))), ..Default::default() });
    cx.run_until_parked();
    click(cx, "pr-merge-choose");
    let _ = at(cx, "pr-merge-how-merge");
    assert!(cx.debug_bounds("pr-merge-how-rebase").is_none(), "not allowed here");
    click(cx, "pr-merge-how-squash");
    click(cx, "pr-merge");
    let _ = at(cx, "pr-merge-subject");
    click(cx, "pr-merge-cancel");
    assert!(pr.read_with(cx, |p, _| !p.merging && p.merge_how == "squash"));
    click(cx, "pr-merge");
    click(cx, "pr-merge-confirm");
    settle(&ws, cx);
    assert!(log().contains("pr merge 7 --squash --subject Login page (#7) --body * Login page"), "{}", log());
    cx.simulate_event(gpui::ScrollEvent { position: page, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-5000.))), ..Default::default() });
    cx.run_until_parked();

    // Close pull request, beside Comment.
    click(cx, "pr-close");
    settle(&ws, cx);
    assert!(log().contains("pr close 7"), "{}", log());

    // Checked out, the Git tab shows its chip, which comes back to this review's tab.
    click(cx, "pr-checkout");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "login");
    command(&ws, cx, "repo");
    settle(&ws, cx);
    let _ = git_tab(&ws, cx);
    click(cx, "git-pr-chip");
    settle(&ws, cx);
    assert_eq!(pr_tab(&ws, cx).map(|p| p.entity_id()), Some(pr.entity_id()), "the same tab, not a second one");

    // A commit on its branch here, not pushed: the pull request says GitHub doesn't have it.
    sh(&dir, "echo more >> login.txt && git commit -qam more");
    pr.update(cx, |p, cx| p.reload(cx));
    settle(&ws, cx);
    assert_eq!(pr.read_with(cx, |p, _| p.unpushed), 1);
    let _ = at(cx, "pr-push");
}

#[gpui::test]
fn the_rebase_dialog_counts_reorders_by_dragging_and_refuses_a_first_squash(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        for i in 1..=4 {
            sh(dir, &format!("echo {i} > f{i}.txt && git add . && git commit -qm c{i}"));
        }
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    menu(cx, &format!("git-row-{}", short(&dir, "HEAD~2")), "Interactive rebase from here…");
    let refs = git_tab(&ws, cx).read_with(cx, |v, _| v.refs.clone());
    let state = |cx: &mut VisualTestContext| refs.read_with(cx, |t, cx| t.rebase_state(cx)).expect("the dialog is open");
    let dialog = at(cx, "rebase-plan");
    let window = cx.debug_bounds("rebase-plan").unwrap();
    assert!((dialog.x - cx.update(|w, _| w.viewport_size().width / 2.)).abs() < gpui::px(2.), "centered in the window");
    assert_eq!(state(cx), ("3 commits become 3".to_string(), vec!["c2".into(), "c3".into(), "c4".into()]));
    assert!(window.size.width <= gpui::px(640.) + gpui::px(1.));

    // Squashing the second row folds it into the first.
    for _ in 0..2 {
        click(cx, "rebase-action-1");
    }
    assert_eq!(state(cx).0, "3 commits become 2");

    // Dragging the second row's handle onto the first puts it first: a squash with nothing before it.
    let (grip, target) = (at(cx, "rebase-grip-1"), at(cx, "rebase-row-0"));
    cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::none());
    for step in 1..=4 {
        let t = step as f32 / 4.;
        cx.simulate_mouse_move(gpui::point(grip.x + (target.x - grip.x) * t, grip.y + (target.y - grip.y) * t), MouseButton::Left, Modifiers::none());
    }
    cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(state(cx).1, ["c3", "c2", "c4"]);
    let _ = at(cx, "rebase-bad");
    click(cx, "rebase-start");
    assert!(cx.debug_bounds("rebase-plan").is_some(), "Start waits until the first commit kept can stand alone");
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%s"]), "c4", "nothing was rebased");

    // The arrows still move rows.
    click(cx, "rebase-down-0");
    assert_eq!(state(cx).1, ["c2", "c3", "c4"]);
    assert!(cx.debug_bounds("rebase-bad").is_none());
    click(cx, "rebase-cancel");
    assert!(cx.debug_bounds("rebase-plan").is_none());
}

#[gpui::test]
fn the_git_tab_explains_empty_histories_searches_and_clean_trees(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    command(&ws, cx, "repo");
    let _ = at(cx, "git-no-commits");

    sh(&dir, "echo 1 > a.txt && git add . && git commit -qm one && echo 2 >> a.txt");
    settle(&ws, cx);
    let _ = at(cx, "git-nothing-picked");
    assert!((0..40).any(|i| cx.debug_bounds(sel(&format!("ref-note-{i}"))).is_some()), "no remote: the tree says so");
    click(cx, "git-search");
    cx.simulate_input("zzzzzz");
    settle(&ws, cx);
    let _ = at(cx, "git-no-commits");
    click(cx, "git-clear-search");
    settle(&ws, cx);
    assert!(cx.debug_bounds("git-no-commits").is_none(), "the history is back");

    // Local changes, then committed: the pane says there is nothing left.
    click(cx, "git-local");
    sh(&dir, "git commit -qam two");
    settle(&ws, cx);
    let _ = at(cx, "git-tab-clean");
}

fn toast(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.debug_bounds("undo-toast").is_some()
}

fn flashed(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, _| ws.message.clone().map(|m| m.0).unwrap_or_default())
}

#[gpui::test]
fn undo_takes_back_a_commit_an_amend_and_a_hard_reset(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && echo b > a.txt && echo new > b.txt");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    assert!(!toast(cx), "nothing done yet");
    command(&ws, cx, "undo-git");
    assert!(flashed(&ws, cx).starts_with("Nothing to undo"), "{}", flashed(&ws, cx));
    command(&ws, cx, "repo");
    click(cx, "git-local");
    click(cx, "unstaged-all");
    settle(&ws, cx);
    click(cx, "git-commit-msg");
    cx.simulate_input("Two files");
    click(cx, "git-commit");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-list", "--count", "HEAD"]), "2");

    // The toast offers Undo: the commit goes, its changes stay staged.
    assert!(toast(cx), "a toast with Undo");
    click(cx, "undo-button");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "a.txt\nb.txt");
    assert!(!toast(cx), "the toast goes");
    assert!(ws.read_with(cx, |ws, cx| ws.git.read(cx).undo.is_none()), "undone once");
    command(&ws, cx, "undo-git");
    assert!(flashed(&ws, cx).starts_with("Nothing to undo"), "not twice");

    // An amend, taken back by the command: the amended changes are staged again.
    sh(&dir, "git commit -qm two");
    settle(&ws, cx);
    let two = git_out(&dir, &["rev-parse", "HEAD"]);
    std::fs::write(dir.join("a.txt"), "c\n").unwrap();
    settle(&ws, cx);
    click(cx, "git-local");
    click(cx, "unstaged-all");
    settle(&ws, cx);
    click(cx, "git-amend");
    click(cx, "git-commit");
    settle(&ws, cx);
    assert_ne!(git_out(&dir, &["rev-parse", "HEAD"]), two);
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), two, "the old commit is back");
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "a.txt");

    // A hard reset throws the changes away; Undo brings the commit and the changes back.
    sh(&dir, "git commit -qm three && echo dirty > b.txt");
    settle(&ws, cx);
    let (three, target) = (git_out(&dir, &["rev-parse", "HEAD"]), git_out(&dir, &["rev-parse", "HEAD~1"]));
    show_git(&ws, cx);
    menu(cx, &format!("git-row-{}", short(&dir, "HEAD~1")), "Reset main here, discarding changes…");
    click(cx, "dialog-button-Reset");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), target, "reset");
    assert_eq!(git_out(&dir, &["status", "--porcelain"]), "");
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), three);
    assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "dirty\n", "the discarded change is back");
}

#[gpui::test]
fn undo_of_a_merge_asks_before_it_replaces_changed_files_and_stops_when_the_branch_moved(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && echo s > s.txt && git add . && git commit -qm one && git switch -qc feature && echo f > f.txt && git add . && git commit -qm feat && git switch -q main");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    let before = git_out(&dir, &["rev-parse", "HEAD"]);
    command(&ws, cx, "merge feature");
    settle(&ws, cx);
    assert!(dir.join("f.txt").exists());
    assert!(toast(cx));

    // Uncommitted changes: it asks, and keeps them in a stash.
    std::fs::write(dir.join("s.txt"), "mine\n").unwrap();
    settle(&ws, cx);
    command(&ws, cx, "undo-git");
    let title = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| a.ask.title.clone())).expect("asks first");
    assert!(title.contains("Merged"), "{title}");
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), git_out(&dir, &["rev-parse", "feature"]), "nothing happened yet");
    click(cx, "dialog-button-Stash and Undo");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), before);
    assert!(!dir.join("f.txt").exists());
    assert!(git_out(&dir, &["stash", "list"]).contains("Before undoing"), "the changes are kept");
    assert_eq!(git_out(&dir, &["stash", "show", "-p", "stash@{0}"]).matches("+mine").count(), 1);

    // A newer commit on the branch: undoing the old action would drop it, so it stops.
    command(&ws, cx, "merge feature");
    settle(&ws, cx);
    sh(&dir, "echo n > n.txt && git add . && git commit -qm newer");
    settle(&ws, cx);
    let head = git_out(&dir, &["rev-parse", "HEAD"]);
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), head, "left alone");
    assert!(flashed(&ws, cx).contains("moved on"), "{}", flashed(&ws, cx));
}

#[gpui::test]
fn undo_takes_back_the_first_commit_a_pull_a_cherry_pick_and_a_revert(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "git remote add origin ../$(basename $PWD)-remote.git && echo a > a.txt && git add .");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);

    // The first commit of a branch: the branch goes back to not existing, the files stay staged.
    command(&ws, cx, "git commit -qm first");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-list", "--count", "HEAD"]), "1");
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--list"]), "", "no commits again");
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "a.txt");
    sh(&dir, "git commit -qm first && git push -q -u origin main && echo s > s.txt && git switch -qc side && git add . && git commit -qm side && git switch -q main");
    settle(&ws, cx);

    // A pull: the branch is where it was, and the files with it.
    let before = git_out(&dir, &["rev-parse", "HEAD"]);
    sh(&dir, "b=$(basename $PWD) && git clone -q ../$b-remote.git ../$b-other && cd ../$b-other && git config user.email t@t && git config user.name t && echo n > n.txt && git add . && git commit -qm remote && git push -q origin main");
    command(&ws, cx, "pull");
    settle(&ws, cx);
    assert!(dir.join("n.txt").exists(), "pulled");
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), before);
    assert!(!dir.join("n.txt").exists());

    // A cherry-pick and a revert: their commit goes, the changes stay staged.
    command(&ws, cx, "git cherry-pick side");
    settle(&ws, cx);
    assert!(dir.join("s.txt").exists());
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), before);
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "s.txt");
    sh(&dir, "git commit -qm picked");
    let picked = git_out(&dir, &["rev-parse", "HEAD"]);
    command(&ws, cx, "git revert --no-edit HEAD");
    settle(&ws, cx);
    assert!(!dir.join("s.txt").exists(), "reverted");
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), picked);
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "s.txt", "the revert's changes are staged");
}

#[gpui::test]
fn undo_puts_back_stashes_deleted_branches_and_discarded_files(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git switch -qc topic && echo t > t.txt && git add . && git commit -qm topic && git switch -q main");
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();

    // Stash, then Undo: the changes come back and the stash entry goes.
    std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
    command(&ws, cx, "stash-save my work");
    settle(&ws, cx);
    assert_eq!(read("a.txt"), "a\n");
    assert!(toast(cx));
    click(cx, "undo-button");
    settle(&ws, cx);
    assert_eq!(read("a.txt"), "changed\n");
    assert_eq!(git_out(&dir, &["stash", "list"]), "");

    // Pop, then Undo: the stash is back in the list.
    command(&ws, cx, "stash-save again");
    settle(&ws, cx);
    command(&ws, cx, "stash pop");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["stash", "list"]), "");
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert!(git_out(&dir, &["stash", "list"]).contains("again"), "the popped stash is listed again");
    assert_eq!(read("a.txt"), "a\n", "and its changes are out of the files");

    // A pop whose files were edited since keeps them, and says so.
    command(&ws, cx, "stash pop");
    settle(&ws, cx);
    std::fs::write(dir.join("a.txt"), "edited since\n").unwrap();
    settle(&ws, cx);
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert!(git_out(&dir, &["stash", "list"]).contains("again"));
    assert_eq!(read("a.txt"), "edited since\n");
    assert!(flashed(&ws, cx).contains("changed since"), "{}", flashed(&ws, cx));
    sh(&dir, "git checkout -q -- . && git stash drop -q");

    // A branch deleted with Delete Anyway comes back at the same commit.
    let topic = git_out(&dir, &["rev-parse", "topic"]);
    settle(&ws, cx);
    menu(cx, "ref-local-topic", "Delete topic…");
    click(cx, "dialog-button-Delete Anyway");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--list", "topic"]), "");
    assert!(toast(cx));
    click(cx, "undo-button");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "topic"]), topic);

    // A discard comes back too; a file edited since is left as it is.
    std::fs::write(dir.join("a.txt"), "precious\n").unwrap();
    settle(&ws, cx);
    command(&ws, cx, "discard a.txt");
    settle(&ws, cx);
    assert_eq!(read("a.txt"), "a\n");
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert_eq!(read("a.txt"), "precious\n");
    command(&ws, cx, "discard a.txt");
    settle(&ws, cx);
    std::fs::write(dir.join("a.txt"), "newer\n").unwrap();
    command(&ws, cx, "undo-git");
    settle(&ws, cx);
    assert_eq!(read("a.txt"), "newer\n", "not overwritten");
    assert!(flashed(&ws, cx).contains("changed those files"), "{}", flashed(&ws, cx));
}

#[gpui::test]
fn a_commit_is_fixed_up_with_the_staged_changes_and_undone(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm c1 && echo b > b.txt && git add . && git commit -qm c2 && git remote add origin ../$(basename $PWD)-remote.git && git push -q origin main");
        sh(dir, "echo c > c.txt && git add . && git commit -qm c3 && git switch -qc side HEAD~1 && echo s > s.txt && git add . && git commit -qm side && git switch -q main && git merge -q --no-ff -m merged side");
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    let row = |rev: &str| format!("git-row-{}", short(&dir, rev));
    let item = "menu-Fix up this commit with the staged changes";
    let on_menu = |cx: &mut VisualTestContext, rev: &str| {
        right_click(cx, &row(rev));
        cx.debug_bounds(sel(item)).is_some()
    };

    assert!(!on_menu(cx, "HEAD"), "not for a merge commit");
    cx.simulate_keystrokes("escape");
    assert!(on_menu(cx, "HEAD^1"));
    click(cx, item);
    assert!(flashed(&ws, cx).starts_with("Stage the changes"), "{}", flashed(&ws, cx));

    // Staged changes go into c3 (not pushed): no question.
    std::fs::write(dir.join("a.txt"), "a2\n").unwrap();
    sh(&dir, "git add a.txt");
    settle(&ws, cx);
    let before = git_out(&dir, &["rev-parse", "HEAD"]);
    menu(cx, &row("HEAD^1"), "Fix up this commit with the staged changes");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "--format=%s", "--first-parent"]).lines().collect::<Vec<_>>(), ["merged", "c3", "c2", "c1"], "no fixup! commit is left");
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "");
    assert_eq!(git_out(&dir, &["show", "HEAD^1:a.txt"]), "a2", "folded into c3");
    assert_eq!(git_out(&dir, &["show", "HEAD^1~2:a.txt"]), "a", "c1 is as it was");
    assert!(toast(cx));
    click(cx, "undo-button");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), before, "the history is as it was");
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]), "a.txt", "and the changes are staged again");

    // c2 is on the remote: it asks, and does nothing until told to.
    menu(cx, &row("HEAD^1~1"), "Fix up this commit with the staged changes");
    let title = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| a.ask.title.clone())).expect("asks about a pushed commit");
    assert!(title.contains("already on a remote"), "{title}");
    assert_eq!(git_out(&dir, &["rev-parse", "HEAD"]), before);
    click(cx, "dialog-button-Fold In Anyway");
    settle(&ws, cx);
    assert_ne!(git_out(&dir, &["rev-parse", "HEAD"]), before, "rewritten");
    assert_eq!(git_out(&dir, &["show", "HEAD^1~1:a.txt"]), "a2");
}

#[gpui::test]
fn the_commit_message_box_grows_down_and_uses_the_whole_width(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one");
    });
    let dir = root(&ws, cx);
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    settle(&ws, cx);
    show_git(&ws, cx);
    settle(&ws, cx);
    // A narrow sidebar: the box fits in it.
    ws.update(cx, |ws, cx| {
        ws.side_w = 180.;
        cx.notify();
    });
    settle(&ws, cx);
    let bx = cx.debug_bounds("commit-box").expect("the message box");
    assert!(bx.right() <= gpui::px(180. * crate::ui::scale()), "{bx:?} inside the sidebar");
    // A long message wraps onto more lines (the box grows down, never sideways).
    ws.update(cx, |ws, cx| ws.git_panel.update(cx, |p, cx| p.commit_input.update(cx, |e, cx| e.set_text(&"word ".repeat(60), cx))));
    settle(&ws, cx);
    cx.update(|window, _| window.refresh());
    settle(&ws, cx);
    let tall = cx.debug_bounds("commit-box").expect("the message box");
    assert!(tall.size.height > bx.size.height * 2., "grew: {tall:?} from {bx:?}");
    assert_eq!(tall.right(), bx.right(), "same width");
    // The whole width is used: as many letters as fit stay on one line, one more wraps.
    ws.update(cx, |ws, _| ws.side_w = 320.);
    let set = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, n: usize| {
        ws.update(cx, |ws, cx| ws.git_panel.update(cx, |p, cx| p.commit_input.update(cx, |e, cx| e.set_text(&"x".repeat(n), cx))));
        settle(ws, cx);
        cx.update(|window, _| window.refresh());
        settle(ws, cx);
        cx.debug_bounds("commit-box").expect("the message box").size.height
    };
    let one = set(&ws, cx, 1);
    let text_w = cx.debug_bounds("commit-text").expect("the text").size.width / gpui::px(1.);
    let cw = ws.read_with(cx, |ws, cx| ws.git_panel.read(cx).commit_input.read(cx).char_width()).expect("measured") * crate::ui::scale();
    let fit = ((text_w - 4. * crate::ui::scale()) / cw).floor() as usize;
    assert!(fit > 25, "{fit} letters in {text_w}");
    assert_eq!(set(&ws, cx, fit), one, "{fit} letters fit on one line");
    assert!(set(&ws, cx, fit + 1) > one, "one more wraps");
}

#[gpui::test]
fn amend_in_the_commit_box_changes_the_last_commit(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && echo b > b.txt && git add b.txt");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    show_git(&ws, cx);
    settle(&ws, cx);
    click(cx, "commit-amend");
    ws.update(cx, |ws, cx| ws.git_panel.update(cx, |p, cx| p.commit_input.update(cx, |e, cx| e.set_text("both", cx))));
    click(cx, "commit-button");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "--format=%s"]), "both", "still one commit, reworded");
    assert_eq!(git_out(&dir, &["show", "HEAD:b.txt"]), "b", "with the new file in it");
}

#[gpui::test]
fn the_editable_diff_can_show_only_the_changes(cx: &mut gpui::TestAppContext) {
    use crate::editor::DRow;
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "seq 1 40 > a.txt && git add . && git commit -qm base");
        sh(dir, "seq 1 40 | sed -e 's/^2$/two/' -e 's/^30$/thirty/' > a.txt");
    });
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| {
        let spec = DiffSpec { path: "a.txt".into(), old_path: None, left: Rev::Index, right: Rev::Working, back: None };
        ws.handle_request(&Request::OpenDiff { spec, preview: false }, window, cx)
    });
    cx.run_until_parked();
    let d = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::DiffEdit(d) => d.clone(),
        _ => panic!("an editable diff"),
    });
    let gaps = |cx: &mut VisualTestContext| {
        d.read_with(cx, |d, cx| {
            let side = |e: &Entity<crate::editor::Editor>| e.read(cx).decor.as_ref().map(|x| x.rows.iter().filter_map(|r| if let DRow::Gap(n) = r { Some(*n) } else { None }).collect::<Vec<_>>()).unwrap_or_default();
            let rows = |e: &Entity<crate::editor::Editor>| e.read(cx).decor.as_ref().map_or(0, |x| x.rows.len());
            (side(&d.left), side(&d.right), rows(&d.left), rows(&d.right))
        })
    };
    assert_eq!(gaps(cx).1, Vec::<usize>::new(), "the whole file at first");
    click(cx, "de-changes-only");
    let (left, right, lrows, rrows) = gaps(cx);
    // Lines 1–5 stay (2 changed, 3 around it); 6–26 and 34–40 fold away.
    assert_eq!(right, vec![21, 7]);
    assert_eq!(left, right, "both sides fold the same lines, so they stay aligned");
    assert_eq!(lrows, rrows);
    click(cx, "de-changes-only");
    assert_eq!(gaps(cx).1, Vec::<usize>::new(), "the whole file again");
}

#[gpui::test]
fn every_diff_can_show_only_the_changes_open_ones_follow_and_it_is_saved(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "seq 1 40 > a.txt && seq 1 40 > b.txt && git add . && git commit -qm base");
        sh(dir, "seq 1 40 | sed -e 's/^2$/two/' -e 's/^30$/thirty/' > a.txt && git add a.txt");
        sh(dir, "seq 1 40 | sed -e 's/^20$/twenty/' > b.txt");
    });
    cx.run_until_parked();
    let open = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, path: &str, left: Rev, right: Rev| {
        ws.update_in(cx, |ws, window, cx| {
            let spec = DiffSpec { path: path.into(), old_path: None, left, right, back: None };
            ws.handle_request(&Request::OpenDiff { spec, preview: false }, window, cx)
        });
        cx.run_until_parked();
    };
    let diff = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Diff(d) => (Some(d.clone()), None),
        TabKind::DiffEdit(d) => (None, Some(d.clone())),
        _ => panic!("a diff"),
    });
    // An editable diff stays open while a staged (read-only) one is switched.
    open(&ws, cx, "b.txt", Rev::Index, Rev::Working);
    let edit = diff(&ws, cx).1.unwrap();
    open(&ws, cx, "a.txt", Rev::Commit("HEAD".into()), Rev::Index);
    let staged = diff(&ws, cx).0.unwrap();
    assert!(staged.read_with(cx, |d, _| d.gap_rows()).is_empty(), "the whole file at first");
    click(cx, "toggle-changes-only");
    assert_eq!(staged.read_with(cx, |d, _| d.gap_rows()), vec![21, 7], "lines 6–26 and 34–40 fold away");
    assert!(edit.read_with(cx, |d, cx| d.right.read(cx).changes_only), "the diff already open follows");
    let saved = || std::fs::read_to_string(std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join(".config/oskl/settings")).unwrap();
    assert!(saved().contains("changesonly = on"), "kept for the next launch");
    // Switched back from the other diff: both show the whole file again.
    ws.update_in(cx, |ws, window, cx| {
        let ix = ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::DiffEdit(_))).unwrap();
        ws.activate(ix, window, cx);
    });
    click(cx, "de-changes-only");
    assert!(staged.read_with(cx, |d, _| d.gap_rows()).is_empty());
    assert!(!crate::editor::diff_changes_only() && saved().contains("changesonly = off"));

    // One column instead of side by side: the same, everywhere and for the next launch.
    assert!(!edit.read_with(cx, |d, _| d.is_inline()) && !staged.read_with(cx, |d, _| d.is_inline()));
    click(cx, "de-inline");
    assert!(edit.read_with(cx, |d, _| d.is_inline()) && staged.read_with(cx, |d, _| d.is_inline()), "the other diff follows");
    assert!(saved().contains("diffinline = on"));
    sh(&root(&ws, cx), "git add b.txt");
    open(&ws, cx, "b.txt", Rev::Commit("HEAD".into()), Rev::Index);
    let fresh = diff(&ws, cx).0.unwrap();
    assert!(fresh.read_with(cx, |d, _| d.is_inline()), "a diff opened later starts in one column");
    click(cx, "toggle-inline");
    assert!(!edit.read_with(cx, |d, _| d.is_inline()) && !fresh.read_with(cx, |d, _| d.is_inline()));
    assert!(!crate::editor::diff_inline() && saved().contains("diffinline = off"));
}

#[gpui::test]
fn the_whole_file_in_a_comparison_is_one_piece_and_keeps_your_place(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "git branch -M main && seq 1 300 > a.txt && git add . && git commit -qm base");
        sh(dir, "git switch -qc dev && sed -i.bak -e 's/^40$/x/' -e 's/^120$/y/' -e 's/^280$/z/' a.txt && rm a.txt.bak && git commit -qam change");
    });
    cx.run_until_parked();
    crate::editor::set_diff_changes_only(true);
    ws.update_in(cx, |ws, window, cx| ws.handle_request(&Request::Compare { base: Some("main".into()), other: "dev".into() }, window, cx));
    cx.run_until_parked();
    let diff = ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Commit(c) => c.read(cx).diff.clone().unwrap(),
        _ => panic!("a comparison"),
    });
    let place = |cx: &mut VisualTestContext| diff.read_with(cx, |d, _| d.place());
    assert_eq!(place(cx).0, Some(40), "folded, it still opens at the first change");
    assert!(cx.debug_bounds("diff-hunk-1").is_some(), "each change has its bar");

    click(cx, "toggle-changes-only");
    assert!(diff.read_with(cx, |d, _| d.gap_rows()).is_empty());
    assert_eq!(place(cx), (Some(40), 34), "the same line, with the five before it");
    assert!(cx.debug_bounds("diff-hunk-1").is_none(), "no bars between the lines of a whole file");

    // Another diff's button switches this one too.
    ws.update(cx, |ws, cx| ws.set_diffs_changes_only(true, cx));
    cx.run_until_parked();
    assert_eq!(diff.read_with(cx, |d, _| d.gap_rows().len()), 4);
    assert_eq!(place(cx).0, Some(40));
    ws.update(cx, |ws, cx| ws.set_diffs_inline(true, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("diff-hunk-1").is_some());
    crate::editor::set_diff_changes_only(false);
}

#[gpui::test]
fn a_commit_hook_that_finds_problems_shows_them_and_one_that_passes_commits(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo hi > a.txt && git add . && git commit -qm first");
        // Like husky: hooks in a folder of the repository, through core.hooksPath.
        sh(dir, "mkdir -p .hooks && printf '#!/bin/sh\\nif grep -q console src.ts; then echo \"src.ts:1:1  error  Unexpected console statement\"; echo \"1 problem\" >&2; exit 1; fi\\n' > .hooks/pre-commit && chmod +x .hooks/pre-commit && git config core.hooksPath .hooks");
        sh(dir, "echo 'console.log(1)' > src.ts && git add src.ts");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    let count = || sh(&dir, "git rev-list --count HEAD").trim().to_string();
    let commit = |cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.commit(Some("add src".into()), false, false, window, cx)));
        cx.run_until_parked();
    };
    commit(cx);
    let ask = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| (a.ask.title.clone(), a.ask.output.clone().unwrap_or_default())));
    let (title, output) = ask.expect("a dialog says why");
    assert_eq!(title, "A Git hook stopped the commit");
    assert!(output.contains("src.ts:1:1  error  Unexpected console statement") && output.contains("1 problem"), "what it printed, stdout and stderr: {output}");
    assert!(cx.debug_bounds("dialog-output").is_some(), "shown in the dialog");
    click(cx, "dialog-copy");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert!(copied.contains("Unexpected console statement"), "{copied}");
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_some()), "copying leaves the dialog open");
    assert_eq!(count(), "1", "nothing committed");
    click(cx, "dialog-button-Show in Output");
    settle(&ws, cx);
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_none()));

    // Fixed: the hook passes and the commit goes through.
    sh(&dir, "echo 'export const x = 1' > src.ts && git add src.ts");
    commit(cx);
    settle(&ws, cx);
    assert!(ws.read_with(cx, |ws, _| ws.ask.is_none()), "no dialog");
    assert_eq!(count(), "2");
}

#[gpui::test]
fn push_sets_the_upstream_when_the_branch_has_none_and_is_in_the_commit_menu(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git remote add origin ../$(basename $PWD)-remote.git && git push -q -u origin main");
        sh(dir, "git switch -qc topic && echo b > b.txt && git add . && git commit -qm two");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    show_git(&ws, cx);
    click(cx, "commit-menu");
    click(cx, "commit-menu-push");
    settle(&ws, cx);
    assert!(sh(&dir, "git rev-parse --abbrev-ref topic@{u} 2>&1").contains("no upstream"), "picking it only changes the button");
    click(cx, "commit-button");
    cx.run_until_parked();
    settle(&ws, cx);
    assert_eq!(sh(&dir, "git rev-parse --abbrev-ref topic@{u}").trim(), "origin/topic", "pushed and tracked");
    assert_eq!(sh(&dir, "git rev-parse origin/topic").trim(), sh(&dir, "git rev-parse topic").trim());
    // Tracked now: a plain push of a new commit goes to the same branch.
    sh(&dir, "echo c > c.txt && git add . && git commit -qm three");
    command(&ws, cx, "push");
    settle(&ws, cx);
    assert_eq!(sh(&dir, "git rev-parse origin/topic").trim(), sh(&dir, "git rev-parse topic").trim(), "the next push goes to the same place");
    // Commit & Push, in one press.
    sh(&dir, "echo c2 >> c.txt && git add c.txt");
    settle(&ws, cx);
    click(cx, "commit-menu");
    click(cx, "commit-menu-both");
    click(cx, "commit-text");
    cx.simulate_input("three");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    settle(&ws, cx);
    assert_eq!(sh(&dir, "git log -1 --format=%s").trim(), "three");
    assert_eq!(sh(&dir, "git rev-parse origin/topic").trim(), sh(&dir, "git rev-parse topic").trim(), "pushed too");
    // Amend from the same menu, keeping the message.
    sh(&dir, "echo d >> c.txt && git add c.txt");
    click(cx, "commit-menu");
    click(cx, "commit-menu-amend");
    settle(&ws, cx);
    assert_eq!(sh(&dir, "git status --porcelain").trim(), "M  c.txt", "not yet");
    click(cx, "commit-button");
    settle(&ws, cx);
    assert_eq!(sh(&dir, "git log -1 --format=%s").trim(), "three");
    assert_eq!(sh(&dir, "git rev-list --count HEAD").trim(), "4", "amended, not a new commit");
    assert_eq!(sh(&dir, "git status --porcelain").trim(), "");

    // Rejected (someone else pushed): Force Push right under the output, no sync prompt.
    sh(&dir, "git push -q --force origin topic && git reset -q --hard HEAD~1 && echo e > e.txt && git add . && git commit -qm other");
    click(cx, "commit-menu");
    click(cx, "commit-menu-push");
    click(cx, "commit-button");
    settle(&ws, cx);
    assert!(sh(&dir, "git rev-parse origin/topic").trim() != sh(&dir, "git rev-parse topic").trim(), "rejected");
    assert!(ws.read_with(cx, |ws, _| ws.cmd_mode.is_none()), "no command line opened");
    click(cx, "force-push");
    settle(&ws, cx);
    assert_eq!(sh(&dir, "git rev-parse origin/topic").trim(), sh(&dir, "git rev-parse topic").trim(), "forced");
    assert!(cx.debug_bounds("force-push").is_none(), "done: the button goes");
}

#[gpui::test]
fn the_review_queue_checks_files_goes_to_the_next_and_unchecks_what_changed(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "for f in a b c; do echo 1 > $f.txt; done && git add . && git commit -qm base");
        sh(dir, "for f in a b c; do echo 2 > $f.txt; done");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    let panel = ws.read_with(cx, |ws, _| ws.git_panel.clone());
    let progress = |cx: &mut VisualTestContext| panel.read_with(cx, |p, cx| p.review_progress(cx));
    let selected = |cx: &mut VisualTestContext| panel.read_with(cx, |p, _| p.selected_path());
    assert_eq!(progress(cx), (0, 3));

    // Checking a file shows the next one that isn't checked yet.
    panel.update(cx, |p, cx| p.mark_reviewed(&dir, "a.txt", cx));
    cx.run_until_parked();
    assert_eq!((progress(cx), selected(cx)), ((1, 3), Some("b.txt".into())));
    panel.update(cx, |p, cx| p.mark_reviewed(&dir, "c.txt", cx));
    cx.run_until_parked();
    assert_eq!((progress(cx), selected(cx)), ((2, 3), Some("b.txt".into())), "from the start again");
    panel.update(cx, |p, cx| p.mark_reviewed(&dir, "b.txt", cx));
    cx.run_until_parked();
    assert_eq!(progress(cx), (3, 3));
    assert!(flashed(&ws, cx).contains("All 3 files reviewed"), "{}", flashed(&ws, cx));

    // A file that changes after it was checked is unchecked again.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.join("a.txt"), "3\n").unwrap();
    assert_eq!(progress(cx), (2, 3));

}

#[gpui::test]
fn the_queue_is_a_folder_tree_that_folds_and_stages_or_discards_folders_and_everything(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "mkdir -p src lib && for f in src/a.ts src/b.ts lib/c.ts d.ts; do echo 1 > $f; done && git add . && git commit -qm base");
        sh(dir, "for f in src/a.ts src/b.ts lib/c.ts d.ts; do echo 2 > $f; done");
    });
    let dir = root(&ws, cx);
    let panel = ws.read_with(cx, |ws, _| ws.git_panel.clone());
    let name = panel.read_with(cx, |p, cx| p.repo_name(cx));
    let staged = |dir: &Path| git_out(dir, &["diff", "--cached", "--name-only"]).lines().map(String::from).collect::<Vec<_>>();
    settle(&ws, cx);
    show_git(&ws, cx);

    // The list is the default: no folders until the switch is clicked.
    assert!(cx.debug_bounds("folder-row-src").is_none(), "a list has no folders");
    click(cx, "changes-view");
    assert!(cx.debug_bounds("folder-row-src").is_some() && cx.debug_bounds("folder-row-lib").is_some());
    assert!(cx.debug_bounds("change-row-src/a.ts").is_some());
    assert_eq!(panel.read_with(cx, |p, cx| p.review_progress(cx)), (0, 4), "folders are not files");

    // Folding hides the files (and keeps them in the review count); it stays folded across redraws.
    click(cx, "folder-row-src");
    assert!(cx.debug_bounds("change-row-src/a.ts").is_none(), "folded");
    assert_eq!(panel.read_with(cx, |p, cx| p.review_progress(cx)), (0, 4));
    click(cx, "folder-row-src");
    assert!(cx.debug_bounds("change-row-src/a.ts").is_some(), "opened again");

    // Stage a folder, then unstage it.
    hover(cx, "folder-row-src");
    click(cx, "folder-stage-src");
    settle(&ws, cx);
    assert_eq!(staged(&dir), ["src/a.ts", "src/b.ts"]);
    hover(cx, "folder-row-src");
    click(cx, "folder-unstage-src");
    settle(&ws, cx);
    assert!(staged(&dir).is_empty());

    // Discarding a folder asks first and only touches that folder.
    hover(cx, "folder-row-src");
    click(cx, "folder-discard-src");
    assert!(cx.debug_bounds("dialog-button-Discard 2 Files").is_some(), "asks first");
    assert_eq!(std::fs::read_to_string(dir.join("src/a.ts")).unwrap(), "2\n");
    click(cx, "dialog-button-Discard 2 Files");
    settle(&ws, cx);
    assert_eq!(std::fs::read_to_string(dir.join("src/a.ts")).unwrap(), "1\n");
    assert_eq!(std::fs::read_to_string(dir.join("lib/c.ts")).unwrap(), "2\n", "outside the folder: untouched");

    // The repository's row: stage all, unstage all, discard all (asks first).
    hover(cx, &format!("repo-row-{name}"));
    click(cx, &format!("stage-all-{name}"));
    settle(&ws, cx);
    assert_eq!(staged(&dir), ["d.ts", "lib/c.ts"]);
    hover(cx, &format!("repo-row-{name}"));
    click(cx, &format!("unstage-all-{name}"));
    settle(&ws, cx);
    assert!(staged(&dir).is_empty());
    hover(cx, &format!("repo-row-{name}"));
    click(cx, &format!("discard-all-{name}"));
    click(cx, "dialog-button-Discard 2 Files");
    settle(&ws, cx);
    assert!(git_out(&dir, &["status", "--porcelain"]).is_empty(), "clean again");
}

#[gpui::test]
fn a_long_commit_message_stays_inside_its_hover_card_in_history(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        let long = "word ".repeat(40);
        sh(dir, &format!("echo a > a.txt && git add . && git commit -qm 'A subject long enough to need more than one line in the card, {long}' -m 'And a body: {long}'"));
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    let at = at(cx, &format!("git-row-{}", short(&dir, "HEAD")));
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let card = cx.debug_bounds("commit-card").expect("the hover card");
    for part in ["commit-card-subject", "commit-card-body"] {
        let b = cx.debug_bounds(part).expect(part);
        assert!(b.right() <= card.right() && b.bottom() <= card.bottom(), "{part} {b:?} inside {card:?}");
    }
    assert!(cx.debug_bounds("commit-card-body").unwrap().size.height > gpui::px(30.), "the body wraps onto lines of its own");
}

#[gpui::test]
fn every_repository_has_a_card_or_a_line_and_a_branch_tab(cx: &mut gpui::TestAppContext) {
    let init = |dir: &Path, file: &str, change: bool| {
        std::fs::create_dir_all(dir).unwrap();
        sh(dir, INIT);
        sh(dir, &format!("echo 1 > {file} && git add . && git commit -qm base && git branch feature"));
        if change {
            sh(dir, &format!("echo 2 > {file}"));
        }
    };
    let topic = std::cell::RefCell::new(PathBuf::new());
    let (ws, cx) = setup_with(cx, |root| {
        init(&root.join("zeta"), "z.txt", true);
        init(&root.join("omega"), "o.txt", true);
        init(&root.join("quiet"), "q.txt", false);
        // Nothing uncommitted, but its branch has a commit main doesn't.
        init(&root.join("topic"), "a.txt", false);
        sh(&root.join("topic"), "git checkout -qb topic && echo t > t.txt && git add . && git commit -qm t");
        *topic.borrow_mut() = root.join("topic");
        // A clone inside a repository is not one of the workspace's.
        init(&root.join("zeta/tmp/inner"), "i.txt", true);
        sh(&root.join("zeta"), "echo tmp >> .git/info/exclude");
    });
    let topic = topic.into_inner();
    cx.run_until_parked();
    let panel = ws.read_with(cx, |ws, _| ws.git_panel.clone());
    let progress = |cx: &mut VisualTestContext| panel.read_with(cx, |p, cx| p.review_progress(cx));
    show_git(&ws, cx);
    settle(&ws, cx);
    assert_eq!(progress(cx), (0, 2));
    // Something to review: a card; nothing: a line at the end, to compare its branches from.
    for name in ["zeta", "omega", "topic"] {
        assert!(cx.debug_bounds(sel(&format!("repo-row-{name}"))).is_some(), "{name}");
    }
    assert!(cx.debug_bounds("project-row-quiet").is_some() && cx.debug_bounds("repo-row-quiet").is_none());
    assert!(cx.debug_bounds("project-row-inner").is_none() && cx.debug_bounds("repo-row-inner").is_none());
    assert!(cx.debug_bounds("review-against").is_none(), "with several, each card has its own");

    // A quiet project's buttons: review its branch in a tab, compare two of its branches.
    hover(cx, "project-row-quiet");
    click(cx, "project-review-quiet");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.git.read(cx).name()), "quiet");
    let front = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Commit(c) => (c.read(cx).root.file_name().unwrap().to_string_lossy().to_string(), c.read(cx).title()),
        _ => Default::default(),
    });
    assert_eq!(front(cx).0, "quiet");
    hover(cx, "project-row-quiet");
    click(cx, "project-compare-quiet");
    assert_eq!(ws.read_with(cx, |ws, cx| ws.cmd.read(cx).text()), "compare ");
    ws.update_in(cx, |ws, window, cx| ws.cancel_cmd(window, cx));
    // A card's: the same review of another project is a tab of its own.
    hover(cx, "repo-row-zeta");
    click(cx, "queue-review-zeta");
    assert_eq!(front(cx).0, "zeta");
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 2);
    hover(cx, "repo-row-omega");
    click(cx, "queue-more-omega");
    click(cx, "repo-menu-compare");
    assert_eq!(ws.read_with(cx, |ws, cx| (ws.git.read(cx).name(), ws.cmd.read(cx).text())), ("omega".to_string(), "compare ".to_string()));
    ws.update_in(cx, |ws, window, cx| ws.cancel_cmd(window, cx));

    // The Branch tab lists what the branch changed since main, committed or not.
    assert!(cx.debug_bounds("change-row-t.txt").is_none());
    click(cx, "scope-branch-topic");
    assert!(cx.debug_bounds("change-row-t.txt").is_some());
    assert_eq!(progress(cx), (0, 3));
    click(cx, "change-row-t.txt");
    assert_eq!(front_diff(&ws, cx).as_deref(), Some("t.txt"));
    panel.update(cx, |p, cx| p.mark_reviewed(&topic, "t.txt", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("reviewed-t.txt").is_some());
    assert_eq!(progress(cx), (1, 3));
    // Checked in the Branch tab only: Uncommitted keeps its own checks.
    click(cx, "scope-work-topic");
    assert!(cx.debug_bounds("change-row-t.txt").is_none());
    assert_eq!(progress(cx), (0, 2));

    // A card folds (its files stay in the review count).
    assert!(cx.debug_bounds("change-row-z.txt").is_some());
    click(cx, "repo-fold-zeta");
    assert!(cx.debug_bounds("change-row-z.txt").is_none() && cx.debug_bounds("change-row-o.txt").is_some());
    assert_eq!(progress(cx), (0, 2));
    click(cx, "repo-fold-zeta");
    assert!(cx.debug_bounds("change-row-z.txt").is_some());

    // The filter keeps the files and projects with that in their names.
    ws.update_in(cx, |ws, window, cx| ws.git_panel.update(cx, |p, cx| p.set_filter("o.t", window, cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("change-row-o.txt").is_some() && cx.debug_bounds("change-row-z.txt").is_none());
    assert!(cx.debug_bounds("project-row-quiet").is_none());
}

#[gpui::test]
fn each_changed_file_is_one_row_and_a_dot_says_it_is_staged(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo 1 > a.txt && echo 1 > b.txt && git add . && git commit -qm base && echo 2 > a.txt && echo 2 > b.txt && git add a.txt");
    });
    cx.run_until_parked();
    show_git(&ws, cx);
    settle(&ws, cx);
    let name = ws.read_with(cx, |ws, cx| ws.git.read(cx).name());
    let y = |cx: &mut VisualTestContext, s: &str| at(cx, s).y;
    assert!(y(cx, "change-row-a.txt") < y(cx, "change-row-b.txt"), "by name, staged or not");
    assert!(cx.debug_bounds("staged-dot-a.txt").is_some() && cx.debug_bounds("staged-dot-b.txt").is_none());

    // The card's button stages everything: each file keeps its one row, with a dot.
    hover(cx, &format!("repo-row-{name}"));
    click(cx, &format!("stage-all-{name}"));
    settle(&ws, cx);
    assert!(cx.debug_bounds("staged-dot-b.txt").is_some());
    assert!(cx.debug_bounds("change-row-b.txt").is_some());
}

/// The path of the diff in front, if a diff is in front.
fn front_diff(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| match &ws.tabs[ws.active?].kind {
        TabKind::DiffEdit(d) => Some(d.read(cx).spec.path.clone()),
        TabKind::Diff(d) => Some(d.read(cx).spec.path.clone()),
        _ => None,
    })
}

#[gpui::test]
fn staging_the_file_in_front_closes_its_diff_and_opens_the_next(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo 1 > a.txt && echo 1 > b.txt && echo 1 > c.txt && git add . && git commit -qm base && echo 2 > a.txt && echo 2 > b.txt && echo 2 > c.txt");
    });
    cx.run_until_parked();
    show_git(&ws, cx);
    settle(&ws, cx);
    click(cx, "change-row-b.txt");
    settle(&ws, cx);
    assert_eq!(front_diff(&ws, cx).as_deref(), Some("b.txt"));

    // Staged from the queue: its diff (now empty) closes and the next file to stage opens.
    let panel = ws.read_with(cx, |ws, _| ws.git_panel.clone());
    panel.update(cx, |p, cx| p.stage(vec!["b.txt".into()], cx));
    settle(&ws, cx);
    assert_eq!(front_diff(&ws, cx).as_deref(), Some("c.txt"), "the next one");
    let open: Vec<String> = ws.read_with(cx, |ws, cx| ws.tabs.iter().filter_map(|t| match &t.kind {
        TabKind::DiffEdit(d) => Some(d.read(cx).spec.path.clone()),
        TabKind::Diff(d) => Some(d.read(cx).spec.path.clone()),
        _ => None,
    }).collect());
    assert!(!open.contains(&"b.txt".to_string()), "b.txt's empty diff is closed: {open:?}");

    // The last one: it wraps around to what's left before it.
    panel.update(cx, |p, cx| p.stage(vec!["c.txt".into()], cx));
    settle(&ws, cx);
    assert_eq!(front_diff(&ws, cx).as_deref(), Some("a.txt"));
}

#[gpui::test]
fn checked_files_are_staged_or_stashed_together(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo 1 > a.txt && echo 1 > b.txt && echo 1 > c.txt && git add . && git commit -qm base && echo 2 > a.txt && echo 2 > b.txt && echo 2 > c.txt");
    });
    let dir = root(&ws, cx);
    cx.run_until_parked();
    show_git(&ws, cx);
    settle(&ws, cx);
    assert!(cx.debug_bounds("bulk-bar").is_none(), "nothing selected: no bar");
    // As in Finder: a click picks one file, ⌘-click adds another.
    click(cx, "change-row-a.txt");
    assert!(cx.debug_bounds("bulk-bar").is_none(), "one file: no bar");
    // ⇧↓ adds the next file; a plain arrow drops back to one.
    cx.simulate_keystrokes("shift-down");
    assert!(cx.debug_bounds("bulk-bar").is_some(), "⇧↓ selects two");
    cx.simulate_keystrokes("up");
    assert!(cx.debug_bounds("bulk-bar").is_none(), "↑ leaves one");
    click(cx, "change-row-a.txt");
    let p = at(cx, "change-row-b.txt");
    cx.simulate_click(p, Modifiers::command());
    cx.run_until_parked();
    assert!(cx.debug_bounds("bulk-bar").is_some());
    click(cx, "bulk-stage");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["diff", "--cached", "--name-only"]).trim(), "a.txt\nb.txt");
    assert!(cx.debug_bounds("bulk-bar").is_none(), "done: the selection clears");

    // ⇧-click: the range from the file picked to this one (the whole Staged group), then stashed.
    click(cx, "change-row-a.txt");
    let p = at(cx, "change-row-b.txt");
    cx.simulate_click(p, Modifiers::shift());
    cx.run_until_parked();
    click(cx, "bulk-stash");
    settle(&ws, cx);
    assert!(git_out(&dir, &["stash", "list"]).contains("2 selected files"));
    assert_eq!(git_out(&dir, &["status", "--porcelain"]).trim(), "M c.txt");
}

#[gpui::test]
fn the_inbox_sidebar_checks_and_suggestions_talk_to_gh(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git remote add origin ../$(basename $PWD)-remote.git && git push -q -u origin main");
        sh(dir, "git switch -qc login && printf 'login\\nform\\nbutton\\n' > login.txt && git add . && git commit -qm 'Login page' && git push -q origin login:refs/pull/7/head && git switch -q main && git branch -qD login");
        fake_gh();
    });
    let dir = root(&ws, cx);
    let log = || std::fs::read_to_string(fake_gh().with_file_name("gh.log")).unwrap_or_default();
    settle(&ws, cx);
    click(cx, "act-git");
    settle(&ws, cx);
    click(cx, "act-prs");
    settle(&ws, cx);
    // The inbox: its review is asked of me (the fake's viewer), so it sits under that heading.
    let _ = at(cx, "pr-group-prs.group.review");
    click(cx, "pr-row-7");
    settle(&ws, cx);
    let pr = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::Pr(v) => v.clone(),
        _ => panic!("the pull request"),
    });

    // The sidebar shows who was asked, who is assigned and the labels; the pickers suggest
    // from the repository's collaborators and labels, and a pick goes to gh.
    let _ = at(cx, "pr-side-row-reviewer-carol");
    let _ = at(cx, "pr-side-row-assignee-bob");
    let _ = at(cx, "pr-side-row-label-bug");
    click(cx, "pr-side-add-reviewers");
    settle(&ws, cx);
    click(cx, "pr-side-pick-dee");
    settle(&ws, cx);
    assert!(log().contains("pr edit 7 --add-reviewer dee"), "{}", log());
    click(cx, "pr-side-remove-reviewer-carol");
    settle(&ws, cx);
    assert!(log().contains("pr edit 7 --remove-reviewer carol"), "{}", log());
    pr.update(cx, |p, cx| p.set_ready(false, cx));
    settle(&ws, cx);
    assert!(log().contains("pr ready 7 --undo"), "{}", log());
    pr.update(cx, |p, cx| p.enable_auto_merge(cx));
    settle(&ws, cx);
    assert!(log().contains("pr merge 7 --auto --merge"), "{}", log());

    // A failed check: its log (the failed steps) goes to the Output panel with file:line links,
    // and its failed jobs can run again.
    let failed = pr.read_with(cx, |p, _| match &p.detail {
        Some(Ok((d, _))) => d.status_check_rollup.iter().find(|c| c.name == "test").cloned(),
        _ => None,
    });
    pr.update(cx, |p, cx| p.show_check_log(failed.expect("the failing check"), cx));
    settle(&ws, cx);
    assert!(log().contains("run view --job 66 --log-failed"), "{}", log());
    let out = ws.read_with(cx, |ws, _| ws.outputs.last().map(|e| (e.title.clone(), e.lines.first().map(|l| (l.text.to_string(), l.loc.clone())))));
    assert_eq!(out, Some(("CI / test (failed log)".into(), Some(("test | Run tests | login.txt:2:3 error boom".into(), Some(("login.txt".into(), 2, 3)))))));
    pr.update(cx, |p, cx| p.rerun_failed(cx));
    settle(&ws, cx);
    assert!(log().contains("run rerun 55 --failed"), "{}", log());

    // A suggestion in a comment: the branch has to be checked out here first.
    let _ = at(cx, "pr-apply-102");
    pr.update(cx, |p, cx| p.apply_suggestions(vec![102], cx));
    settle(&ws, cx);
    assert_eq!(ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| a.ask.title.clone())), Some("Check out login first?".to_string()));
    sh(&dir, "git switch -q -c login refs/oskl/pr/7");
    pr.update(cx, |p, cx| p.apply_suggestions(vec![102], cx));
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%s"]), "Apply suggestion from @bob");
    assert_eq!(std::fs::read_to_string(dir.join("login.txt")).unwrap(), "login\nFORM\nbutton\n");
    // The branch is ahead of GitHub's now: Push is offered.
    let _ = at(cx, "pr-unpushed");
}

#[gpui::test]
fn stale_branches_are_ticked_and_deleted_and_an_unmerged_one_asks_first(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git remote add origin ../$(basename $PWD)-remote.git && git push -q -u origin main");
        sh(dir, "git switch -qc merged && echo m > m.txt && git add . && git commit -qm m && git switch -q main && git merge -q --ff-only merged && echo x > x.txt && git add . && git commit -qm x && git push -q origin main");
        sh(dir, "git switch -qc gone && echo g > g.txt && git add . && git commit -qm g && git push -q -u origin gone && git switch -q main && git push -q origin --delete gone && git fetch -q --prune");
        sh(dir, "git switch -qc open2 && echo o > o.txt && git add . && git commit -qm o && git switch -q main");
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    menu(cx, "refs-group-local", "Clean up branches…");
    assert!(cx.debug_bounds("form-check-merged (merged into main)").is_some() && cx.debug_bounds("form-check-gone (upstream gone, not merged)").is_some());
    assert!(cx.debug_bounds("form-check-open2 (merged into main)").is_none(), "open work isn't offered");
    // Only the merged one: no questions.
    click(cx, "form-check-gone (upstream gone, not merged)");
    click(cx, "form-submit");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--format=%(refname:short)"]).lines().filter(|b| *b != "main").collect::<Vec<_>>(), ["gone", "open2"]);
    // The unmerged one needs the second yes.
    menu(cx, "refs-group-local", "Clean up branches…");
    click(cx, "form-submit");
    settle(&ws, cx);
    assert!(git_out(&dir, &["branch", "--list", "gone"]).contains("gone"), "waiting for the answer");
    click(cx, "dialog-button-Delete Anyway");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--list", "gone"]), "");
}

#[gpui::test]
fn a_file_is_stashed_alone_or_ignored_from_its_menu(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo 1 > a.txt && echo 1 > b.txt && git add . && git commit -qm base && echo 2 > a.txt && echo 2 > b.txt && echo n > notes.log");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    open_repository(&ws, cx);
    click(cx, "git-local");
    menu(cx, "unstaged-a.txt", "Stash this file");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["status", "--porcelain"]).lines().map(|l| l.trim().to_string()).collect::<Vec<_>>(), ["M b.txt", "?? notes.log"], "only a.txt went");
    assert!(git_out(&dir, &["stash", "list"]).contains("a.txt"));
    menu(cx, "unstaged-notes.log", "Add to .gitignore");
    settle(&ws, cx);
    assert_eq!(std::fs::read_to_string(dir.join(".gitignore")).unwrap(), "/notes.log\n");
}

#[gpui::test]
fn switching_over_local_changes_offers_to_stash_switch_and_reapply(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git switch -qc other && echo o > a.txt && git commit -qam other && git switch -q main && echo mine > a.txt");
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    menu(cx, "ref-local-other", "Checkout other");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "main", "git refused");
    click(cx, "dialog-button-Stash, Switch and Re-apply");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "other");
    assert!(git_out(&dir, &["stash", "list"]).contains("Before switching to other"), "it clashes with other's a.txt, so it stays stashed");
    assert!(flashed(&ws, cx).contains("didn't apply cleanly"), "{}", flashed(&ws, cx));
}

#[gpui::test]
fn committing_on_the_default_branch_warns_when_there_is_a_remote_and_skip_hooks_skips_them(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, "git init -q --bare ../$(basename $PWD)-remote.git");
        sh(dir, INIT);
        sh(dir, "echo a > a.txt && git add . && git commit -qm one && git remote add origin ../$(basename $PWD)-remote.git && git push -q -u origin main");
        sh(dir, "printf '#!/bin/sh\\necho no >&2\\nexit 1\\n' > .git/hooks/pre-commit && chmod +x .git/hooks/pre-commit && echo b > b.txt && git add b.txt");
    });
    let dir = root(&ws, cx);
    settle(&ws, cx);
    show_git(&ws, cx);
    click(cx, "commit-text");
    cx.simulate_input("add b");
    cx.simulate_keystrokes("cmd-enter");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-list", "--count", "HEAD"]), "1", "asked first");
    click(cx, "dialog-button-Commit Anyway");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["rev-list", "--count", "HEAD"]), "1", "the hook refused");
    click(cx, "dialog-button-Show in Output");
    // Skip hooks, once.
    click(cx, "commit-menu");
    click(cx, "commit-menu-skip-hooks");
    click(cx, "commit-text");
    cx.simulate_keystrokes("cmd-enter");
    settle(&ws, cx);
    click(cx, "dialog-button-Commit Anyway");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%s"]), "add b");
}

#[gpui::test]
fn bisect_is_started_from_a_commit_marked_in_the_banner_and_ends_on_the_first_bad_one(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo 0 > f.txt && git add . && git commit -qm c0 && for i in 1 2 3 4; do echo $i > f.txt && git commit -qam c$i; done");
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    assert!(cx.debug_bounds("bisect-banner").is_none());
    let head = short(&dir, "HEAD");
    menu(cx, &format!("git-row-{head}"), "Start bisect: this is bad");
    settle(&ws, cx);
    assert!(cx.debug_bounds("bisect-banner").is_some(), "bisecting");
    let first = short(&dir, "HEAD~4");
    menu(cx, &format!("git-row-{first}"), "Bisect: this is good");
    settle(&ws, cx);
    // c3 is where it broke: the file says which commit is checked out.
    for _ in 0..4 {
        if cx.debug_bounds("bisect-open").is_some() {
            break;
        }
        let n: u32 = std::fs::read_to_string(dir.join("f.txt")).unwrap().trim().parse().unwrap();
        click(cx, if n >= 3 { "bisect-bad" } else { "bisect-good" });
        settle(&ws, cx);
    }
    assert!(cx.debug_bounds("bisect-open").is_some(), "the answer is in the banner");
    click(cx, "bisect-stop");
    settle(&ws, cx);
    assert!(cx.debug_bounds("bisect-banner").is_none());
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "main");
}

/// Presses on `from`, drags over `to` and lets go there, holding `mods`.
fn drag(cx: &mut VisualTestContext, from: &str, to: &str, mods: Modifiers) {
    let (grip, target) = (at(cx, from), at(cx, to));
    cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::none());
    for step in 1..=4 {
        let t = step as f32 / 4.;
        cx.simulate_mouse_move(gpui::point(grip.x + (target.x - grip.x) * t, grip.y + (target.y - grip.y) * t), MouseButton::Left, Modifiers::none());
    }
    cx.simulate_mouse_up(target, MouseButton::Left, mods);
    cx.run_until_parked();
}

#[gpui::test]
fn a_commit_dragged_onto_an_older_one_is_squashed_in_through_the_rebase_dialog(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        for i in 1..=4 {
            sh(dir, &format!("echo {i} > f{i}.txt && git add . && git commit -qm c{i}"));
        }
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    let refs = git_tab(&ws, cx).read_with(cx, |v, _| v.refs.clone());
    let (c1, c3) = (format!("git-row-{}", short(&dir, "HEAD~3")), format!("git-row-{}", short(&dir, "HEAD~1")));
    drag(cx, &c3, &c1, Modifiers::none());
    assert_eq!(refs.read_with(cx, |t, cx| t.rebase_state(cx)), Some(("4 commits become 3".to_string(), vec!["c1".into(), "c3".into(), "c2".into(), "c4".into()])), "c3 moved right after c1");
    assert_eq!(refs.read_with(cx, |t, _| t.rebase_actions()), ["pick", "squash", "pick", "pick"]);
    click(cx, "rebase-cancel");
    // With ⌥ it is a fixup.
    drag(cx, &c3, &c1, Modifiers::alt());
    assert_eq!(refs.read_with(cx, |t, _| t.rebase_actions()), ["pick", "fixup", "pick", "pick"]);
    click(cx, "rebase-start");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "--format=%s"]).lines().collect::<Vec<_>>(), ["c4", "c2", "c1"], "c3 is folded into c1");
    // Onto a newer commit: refused.
    let (c2, c4) = (format!("git-row-{}", short(&dir, "HEAD~1")), format!("git-row-{}", short(&dir, "HEAD")));
    drag(cx, &c2, &c4, Modifiers::none());
    assert!(refs.read_with(cx, |t, _| t.rebase_actions()).is_empty());
    assert!(flashed(&ws, cx).contains("older commit"), "{}", flashed(&ws, cx));
}

#[gpui::test]
fn a_branch_label_dragged_onto_another_merges_and_a_commit_dropped_on_one_cherry_picks(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "echo 1 > a.txt && git add . && git commit -qm one && git branch other && git switch -qc topic && echo t > t.txt && git add . && git commit -qm topic && git switch -q main && echo m > m.txt && git add . && git commit -qm main-two");
    });
    let dir = root(&ws, cx);
    open_repository(&ws, cx);
    click(cx, "git-all");
    settle(&ws, cx);
    let view = git_tab(&ws, cx);
    let chip = |cx: &mut VisualTestContext, name: &str| -> String {
        view.read_with(cx, |v, cx| {
            let commits = v.repo.read(cx).commits.clone();
            let (ix, c) = commits.iter().enumerate().find(|(_, c)| c.refs.iter().any(|r| r.name == name)).expect("a commit has the label");
            let ri = crate::ui::ref_labels(&c.refs).into_iter().find(|(r, ..)| r.name == name).map(|(_, _, ri)| ri).unwrap();
            format!("git-ref-{ix}-{ri}")
        })
    };
    // topic onto other: merge topic into other (other is checked out first), after asking.
    let (from, to) = (chip(cx, "topic"), chip(cx, "other"));
    drag(cx, &from, &to, Modifiers::none());
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "main", "it asks first");
    click(cx, "dialog-button-Merge");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["branch", "--show-current"]), "other");
    assert_eq!(git_out(&dir, &["rev-parse", "other"]), git_out(&dir, &["rev-parse", "topic"]), "fast-forwarded to topic");
    // The commit of main's second row dropped on the label `topic`: cherry-picked there.
    let (row, to) = (format!("git-row-{}", short(&dir, "main")), chip(cx, "topic"));
    drag(cx, &row, &to, Modifiers::none());
    click(cx, "dialog-button-Cherry-pick");
    settle(&ws, cx);
    assert_eq!(git_out(&dir, &["log", "-1", "--format=%s", "topic"]), "main-two");
}

#[gpui::test]
fn ignoring_spaces_in_the_editable_diff_hides_spaces_only_changes_and_stages_real_text(cx: &mut gpui::TestAppContext) {
    let (ws, cx) = setup_with(cx, |dir| {
        sh(dir, INIT);
        sh(dir, "seq 1 10 > a.txt && git add . && git commit -qm base");
        sh(dir, "seq 1 10 | sed -e 's/^3$/   3 /' -e 's/^8$/eight/' > a.txt");
    });
    cx.run_until_parked();
    let dir = root(&ws, cx);
    ws.update_in(cx, |ws, window, cx| {
        let spec = DiffSpec { path: "a.txt".into(), old_path: None, left: Rev::Index, right: Rev::Working, back: None };
        ws.handle_request(&Request::OpenDiff { spec, preview: false }, window, cx)
    });
    cx.run_until_parked();
    let d = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
        TabKind::DiffEdit(d) => d.clone(),
        _ => panic!("an editable diff"),
    });
    let hunks = |cx: &mut VisualTestContext| d.read_with(cx, |d, cx| d.right.read(cx).decors.as_ref().unwrap().right.hunks.clone());
    assert_eq!(hunks(cx), vec![2, 7], "both changes at first");
    click(cx, "de-spaces");
    assert_eq!(hunks(cx), vec![7], "the spaces-only change is no change now");
    d.update(cx, |d, cx| d.right.update(cx, |r, cx| r.go_to(7, 0, cx)));
    click(cx, "de-stage");
    let staged = git_out(&dir, &["diff", "--cached"]);
    assert!(staged.contains("+eight") && !staged.contains("3 "), "only the real change is staged, as typed: {staged}");
    assert!(std::fs::read_to_string(dir.join("a.txt")).unwrap().contains("   3 \n"), "the file itself is untouched");
    click(cx, "de-spaces");
    assert_eq!(hunks(cx), vec![2], "off again: the spaces-only change shows (the other one is staged)");
    crate::diff_view::set_ignoring_spaces(false);
}
