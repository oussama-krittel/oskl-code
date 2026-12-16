<p align="center">
  <img src="packaging/wordmark.png" alt="OSKL Code" width="420">
</p>

<p align="center">
  <b>A fast, light VS Code alternative for macOS.</b><br>
  Native Rust on GPUI (the GPU UI framework behind Zed): about 130 MB of memory, opens instantly, no Electron.<br>
  VS Code's keys and layout, with splits, a real terminal and git built in.
</p>

<p align="center">
  <a href="https://github.com/oussama-krittel/oskl-code/releases/latest"><img src="https://img.shields.io/github/v/release/oussama-krittel/oskl-code?include_prereleases&label=release" alt="Latest release"></a>
  <a href="https://github.com/oussama-krittel/oskl-code/releases"><img src="https://img.shields.io/github/downloads/oussama-krittel/oskl-code/total" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/macOS-13%2B-black?logo=apple" alt="macOS 13+">
  <img src="https://img.shields.io/badge/built%20with-Rust-dea584?logo=rust" alt="Built with Rust">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/oussama-krittel/oskl-code" alt="MIT license"></a>
  <a href="https://github.com/oussama-krittel/oskl-code/stargazers"><img src="https://img.shields.io/github/stars/oussama-krittel/oskl-code?style=social" alt="GitHub stars"></a>
</p>

<p align="center">
  <a href="https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.dmg"><b>⬇ Download for macOS</b></a>
  &nbsp;·&nbsp; <a href="#homebrew">Homebrew</a>
  &nbsp;·&nbsp; <a href="#getting-started">Getting started</a>
</p>

<!-- Demo: save a 10–20 second recording as docs/demo.gif (commit graph → open a commit → resolve a
     conflict in the merge editor) and uncomment the next line.
<p align="center"><img src="docs/demo.gif" alt="OSKL Code: commit graph and merge editor" width="900"></p>
-->

<p align="center">
  <img src="docs/splits-light.png" alt="Light theme with three splits: a database connection, an API request and a pull request's changed files" width="900"><br>
  <sub>Splits in the light theme: a database, an API request and a pull request side by side.</sub>
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/pull-request.png" alt="A merged pull request open in the editor, with the list of pull requests on the left"></td>
    <td width="50%"><img src="docs/git.png" alt="A side-by-side diff of README.md next to Source Control and the commit graph"></td>
  </tr>
  <tr>
    <td><sub>Pull requests: read, review and comment without leaving the editor.</sub></td>
    <td><sub>A side-by-side diff, with Source Control and the commit graph beside it.</sub></td>
  </tr>
  <tr>
    <td><img src="docs/api-client.png" alt="The API client showing a GET request and its 200 response"></td>
    <td><img src="docs/database.png" alt="The Connect to server form for PostgreSQL, SQL Server, MongoDB, Redis and RabbitMQ"></td>
  </tr>
  <tr>
    <td><sub>A built-in API client with collections, history and environments.</sub></td>
    <td><sub>Connect to PostgreSQL, SQL Server, MongoDB, Redis or RabbitMQ.</sub></td>
  </tr>
</table>

## Why OSKL Code

| | OSKL Code | Typical Electron editor |
|---|---|---|
| Memory with a project open | ~130 MB | 500 MB – 1.5 GB |
| App size | ~55 MB | 300+ MB |
| Startup | instant (native, GPU-drawn) | seconds |
| Git tools | built in: graph, blame, editable diffs, merge editor | extensions |
| Terminal | real terminal (alacritty) in any split | panel at the bottom |

- **Light on your Mac.** One native process, no web runtime. Big repos and many splits stay smooth.
- **Feels like VS Code.** VS Code shortcuts and an Explorer that works like VS Code's, with ⌘⇧P for commands, plus readline/emacs keys and a `:` command line for people who like Vim.
- **Splits instead of tabs.** Tile files and terminals the way tmux / iTerm do, and move between them from the keyboard.
- **Git built in.** Commit, stage, discard, branch graph, blame, side-by-side and editable diffs, a 3-way merge editor, several repositories per workspace.
- **Works with your tools.** Formats and lints with the formatter your project already uses (Prettier, Biome, ESLint, rustfmt, gofmt, ruff…).

## Install

Runs on macOS 13 or later, Apple Silicon or Intel.

### Download

1. Download [OSKL-Code-macOS.dmg](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.dmg) (or pick it from the [latest release](https://github.com/oussama-krittel/oskl-code/releases/latest)).
2. Open it and drag **OSKL Code** into Applications.
3. The first time: OSKL Code isn't notarized by Apple yet, so macOS asks before opening it. Open it once, then click **Open Anyway** in **System Settings → Privacy & Security**. Or run this once in Terminal:

   ```bash
   xattr -dr com.apple.quarantine "/Applications/OSKL Code.app"
   ```

### Homebrew

```bash
brew tap oussama-krittel/oskl-code https://github.com/oussama-krittel/oskl-code
brew install --cask oskl-code
```

To update later: `brew upgrade --cask --greedy oskl-code`.

### Build from source

**Requirements:** [Rust](https://rustup.rs) (stable), Xcode Command Line Tools, and `git`.

```bash
# 1. Tools (skip what you already have)
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 2. Get the code
git clone https://github.com/oussama-krittel/oskl-code.git
cd oskl-code

# 3. Build the app and install it to /Applications
./packaging/build-app.sh
```

The script builds a release binary, makes the icon, wraps everything in `OSKL Code.app`, signs it for your Mac (ad-hoc) and copies it to `/Applications`. To install somewhere else, pass the folder: `./packaging/build-app.sh ~/Applications`.

The first build takes a few minutes; later builds are quick. To update, `git pull` and run the script again.

### Open it from the terminal

```bash
open -a "OSKL Code" .                 # this folder
open -a "OSKL Code" ~/code/my-app     # any folder
```

Or add a shortcut to your `~/.zshrc`:

```bash
oskl() { open -a "OSKL Code" "${1:-.}"; }
```

### Run without installing

```bash
cargo run --release -- /path/to/project            # a folder
cargo run --release -- /path/to/project src/app.ts # a folder and a file
```

## Getting started

1. **Open a folder:** ⌘O, drag a folder onto the Dock icon, or pick one from the recent list on the welcome screen. ⌘⇧N opens another project in a new window and ⌘\` switches between them. To tell the windows apart, give each project a color for its title and status bars: click the project's name at the top left and pick one, or Custom… to type a hex color there (the bars follow as you type; Enter keeps it, Esc goes back). From the command line: `:window-color #rrggbb`, `:window-color off`. The project keeps it.
2. **Find anything:** ⌘P, type a few letters (fuzzy): files, commands, tables, API requests, environments, documents, themes; `>` first lists commands only. **Theme selector** (or `:theme`) lists every theme and shows the one you are on across the whole window: ↑ ↓ or the pointer to look, type to filter, Enter keeps it, Esc goes back. ⌥⌘1–5 switch between Code, Review, History, Data and API. For a file, add `:42` to jump to a line: `app.ts:42`. ⌘⇧O (or `@` first in ⌘P) lists the file's functions, classes and types to jump to (for CSS, HTML, YAML, TOML and JSON: selectors and @media, elements with an id and headings, keys); the breadcrumb shows the one the cursor is in.
3. **Split the screen:** ⌘\\ splits right, ⌘⇧\\ splits down. ⌘⌥ + arrows move between splits. Drag the gap to resize.
4. **Open a terminal:** ⌘T in the focused split, or ⌃\` for one at the bottom.
5. **Commit:** ⌃⇧G opens Source Control. Write a message, ⌘Enter commits.
6. **See every shortcut:** ⌘K ⌘S (the keyboard icon at the bottom of the activity bar). The list is searchable. Pause after ⌘K and the keys that can follow it are listed.
7. **Focus:** ⌘K Z (or `:zen`) hides everything but the editor; Esc or the same keys bring it back. In a narrow window the sidebar lies over the editor and splits stack.

## Usage guide

### Explorer (⇧⌘E)

Works like VS Code's:

- Single click previews a file and keeps the keyboard in the explorer; double-click or Enter opens it for editing.
- Right-click for New File / New Folder, Rename (F2), Delete (⌘⌫, moves to the Trash after asking), Cut / Copy / Paste (⌘X ⌘C ⌘V), Duplicate, Copy Path, Reveal in Finder, Open in Terminal. A file's tab has the same menu.
- **Open in Default App** (⌥⌘O, right-click, File menu or ⌘P) opens a file in the app macOS uses for it, as Finder does: the selected one in the explorer, the one in front elsewhere. It's also on changed files in Review. A web page asks about its scripts first.
- Files are colored by git status; ignored files are dimmed.
- **Add Folder to Workspace…** (right-click, the activity-bar button, or `:add-folder`) adds another root folder. Added folders are remembered with the project.

### Source Control (⌃⇧G)

- Changes grouped by folder: stage / unstage / discard on hover or from the keyboard. Discard asks first.
- Commit box: ⌘Enter commits. The arrow on its button picks Commit, Commit & Push, Commit (Amend) or Push. If git has a `commit.template`, the empty box starts from it.
  - Type `@` at the start of a line in the message for the people who wrote commits here: Enter or Tab adds their `Co-authored-by:` line (a blank line is put before the trailers).
  - **Skip hooks (this commit)** under the same arrow commits once with `--no-verify`.
  - In a repository with a remote, committing straight to `main`, `master` or the remote's default branch asks first: Create Branch… (your staged changes come along) or Commit Anyway.
- **Review my changes since a branch:** the strip at the top of the Review sidebar (or `:review [branch]`) opens everything you changed since you split from that branch, committed or not, as one review. The arrow beside it has the rest of Review's actions, whatever is open: start reviewing (or go to the next file), pick another branch (it's remembered), compare two branches.
  - ↓ and ↑ go through the folders and files of a review. On a folder the diff stays as it is, → or Enter opens it and ← closes it; the diff changes when you reach a file.
- A commit opens the same way: its files on the left, their changes beside them, and ticks for what you've looked at. The ticks are kept after a restart.
- Graph with branches, remotes and tags; filter which branches it shows. Fetch, pull and push buttons.
- **Search the graph** (the magnifier, or `:find <text>`): commits on any branch whose message or author contains the text, or whose hash starts with it. Esc shows everything again.
- Click a commit to see its files and diffs. Right-click it to:
  - check it out, branch from it, or tag it;
  - cherry-pick it (with or without committing) or revert it;
  - reset the current branch there: keep the changes staged, keep them unstaged, or discard them (that last one asks first);
  - start an **interactive rebase** from it: pick, reword (edit the message), squash, fix up, drop or move each commit;
  - save it as a `.patch`;
  - compare it with HEAD, or mark it and compare it with another commit.
- **The Git tab** (`:repo`, or the ⤢ on the Repository section): a full git client in the editor area.
  - **Toolbar:** fetch, pull and push (with how many commits each would bring), stash, pop, new branch, "All branches" for the history, apply a patch, and search.
  - The history reads 800 commits at a time and loads more as you scroll to its end (the sidebar's graph too).
  - While the tab is open it fetches every 10 minutes, quietly, so ahead/behind and remote branches stay current.
  - Under the commit box, the subject's length (orange past 72).
  - Click a branch, remote branch or tag in the tree to select its commit (the history widens to every branch if it has to). The sidebar's graph does the same.
  - Right-click a changed file (here, or in the Source Control list) for open, file history, stage or unstage, **Stash this file**, discard, **Add to .gitignore** (an untracked one), copy path. To stash several, tick them and use Stash in the bar. A conflicted one opens in the merge editor, or takes ours or theirs whole.
  - **Left:** the branches tree (described below).
  - **History search** looks at messages, authors and hashes; start with `text:` for commits that added or removed a text (`git log -S`), `regex:` for a pattern in their diff (`-G`), or `path:` for those that touched a file or folder. A chip in the box names the mode.
  - **Middle:** the history as a table (graph, message, author, date, hash).
  - **Bottom:** the picked commit's details and files, with the diff of the file you click beside them. ↑ / ↓ move through the history, Enter opens the commit.
  - **Local changes** (the first row, when there are any): conflicted, unstaged and staged files, each staged, unstaged or discarded on hover, or all at once. Click a file for its diff; an unstaged one is editable, with its hunks and lines staged from there. Below, a commit box (⌘Enter) with Amend, which starts from the last commit's message.
  - **A merge, rebase or cherry-pick that stopped** shows a banner: Continue once nothing is conflicted, Skip this commit, or Abort.
  - **Bisect:** right-click a commit, Start bisect: this is bad. Then mark commits good or bad in their menu, or with Good / Bad / Skip in the banner, which says about how many steps are left. It ends on "First bad commit: …" with Open; Stop bisect goes back. Run test… runs a command on each step (`git bisect run`), its output in the Output panel.
  - **Drag in the history:** a commit onto an older one of the branch squashes it in (⌥ fixes it up) through the rebase dialog; a branch label onto another label merges it there (⌥ rebases it onto it); a commit onto a branch label cherry-picks it there. The target lights up; the merge and cherry-pick ask first.
  - **Split a commit:** open a commit, pick lines of a changed file, right-click: Move These Lines to a New Commit (two commits, the picked lines first) or Remove These Lines from the Commit (they come back as unstaged changes). Needs a clean working tree; merge commits are refused; if later commits depend on those lines nothing is changed.
  - **Switching branches over local changes:** when git refuses, Stash, Switch and Re-apply carries them along (if they don't fit, they stay in the stash).
  - **Undo** (the toast, or `:undo-git`) takes back the last commit, amend, cherry-pick, revert, merge, pull, rebase, reset, discard, stash, pop or branch delete. A commit or amend goes back to staged changes (the first commit of a branch too), a pull or merge goes back to where the branch was (it asks first when you have uncommitted changes), and undoing a pop puts the stash back and takes its changes out of the files, as long as you haven't edited them since. It never drops newer commits: if the branch moved on, it stops.
  - Drag the edges to resize. On a narrow screen the table drops its author and date, the details stack, and the tree makes room.
- **Pull request review** (GitHub, through the `gh` CLI and its sign-in): the Pull requests item of the sidebar (apart from Source Control) lists them with their checks (✓ ✗ •), filtered as Open, Merged, Closed or All, and as everyone's, waiting for your review, or yours. Search them with the box, or type a number in ⌘P to open that one. The list is read again every 2 minutes while it's on screen; the current branch's shows as a chip in the Git tab's toolbar.
  - Click one to review it in its own tab: Conversation (the description and comments drawn as Markdown, with Mermaid diagrams), Commits, and Files changed.
  - While a review is in front, the sidebar is its files as a tree (like GitHub's), with a filter; a file picked shows its diff. Picking a commit narrows the tree to what it changed. The tree draws only what's on screen, so a pull request of 30 000 files lists at once.
  - The page shows as soon as gh answers; the commits are fetched after, with gh's sign-in (never a keychain or Git Credential Manager prompt nobody sees).
  - Press C on a line of the diff to comment on it (⇧C for several lines). ⌘Enter keeps the comment for your review; "Add single comment" sends it at once. "Suggest a change" puts the lines in the comment, for you to edit. Comments not sent yet can be changed or deleted.
  - Since your last review shows only what changed after it. Click the commits of a force push to see what it changed.
  - The review box comments, approves or requests changes.
  - Check Out, Open on GitHub, and Merge (merge commit, squash or rebase, after asking). ← History goes back.
  - **Inbox:** the open list is grouped (each group folds and counts): Needs your review, Returned to you (yours with changes requested, or comments since your last push), Waiting on others, Ready to merge (yours, approved, checks green) and Checks failing (yours). The filters work as before. A macOS notification (Settings → Pull requests, on by default) tells when a review is asked of you, checks finish on your pull request, or someone comments on it; it reads about every 2 minutes, and the first read only remembers what's there.
  - **Sidebar** of the Conversation page: reviewers (ask or take back, suggested from the repository's collaborators or recent reviewers; type a login to add one not listed), assignees, labels from the repository's, and Ready for review / Convert to draft. The New pull request form has a Reviewers box (logins, comma separated).
  - **Checks:** a failed check's row shows its failed log in the Output panel (files in it open at their line); Re-run failed jobs runs those again. The merge menu's Merge when checks pass turns on auto-merge with the chosen method (Cancel auto-merge is there, and in the note shown while it's on).
  - **Suggestions:** a comment with a suggestion has Apply suggestion and Add to batch (a bar above the page applies the batch). It writes the lines on the pull request's branch here and commits ("Apply suggestion from @user", "Apply N suggestions"), then the Push banner shows and the thread is marked resolved if GitHub allows. Only with that branch checked out and nothing uncommitted (else it offers to check it out), and only while the lines still read as the comment saw them.
  - **Saved replies:** each comment box (a line, Finish your review, the conversation's) has a Saved replies menu to insert a reply, Save as reply… for what's written, and Edit and Delete per reply; typing `/` in an empty box suggests them (click one). Kept in `~/.config/oskl/saved-replies.json`.
- Names are typed in place: renaming a branch or remote, a new branch, a stash message. Things that need more ask in a small dialog: a branch from a commit (check it out or not), a tag (a message makes it annotated, and it can be pushed), a remote, an upstream, a worktree, a submodule, a patch.
- **Repository** section (between Changes and Graph), like SourceGit's sidebar, and the left side of the Git tab. Right-click a row, or use its `…`, for its menu; double-click for the usual action; the + on a group adds to it.
  - **Branches:** checkout, pull or fast-forward, push (and track), merge (normal, always a merge commit, or squash), rebase, compare, set or stop the upstream, rename, delete. Each shows ↑ ahead / ↓ behind. **Clean up branches…** (the group's menu) lists the ones merged into the default branch or whose upstream is gone, all ticked; Delete removes them (an unmerged one asks first).
  - **Stacked branches** (one built on another, neither merged yet) are indented under their parent. Right-click: Restack onto the parent (and what's on it, with `git rebase --onto` from the parent's reflog), and, with `gh` signed in, Create pull requests for the stack (each based on the branch below).
  - **Remotes:** fetch, prune, add, rename, change the URL, remove; their branches can be checked out, merged, compared, or deleted on the server.
  - **Tags:** create (`:tag v1 message` makes an annotated tag), push, delete here or on the remote too.
  - **Stashes:** stash with a message (or only the staged changes), see one, apply, pop, branch from it, drop, clear.
  - **Reflog** (folded until opened): where HEAD has been, newest first, with what happened ("reset: moving to…", "rebase (finish)", "checkout"). Click a line to open its commit; right-click for the commit menu (reset soft, mixed or hard, new branch here, cherry-pick, copy hash). Finds a commit after a bad reset or rebase.
  - **Worktrees and submodules:** add, open in a new window, lock, remove; set up and update submodules.
  - **LFS** (when `.gitattributes` uses it): pull, fetch, push, prune, track files, locks. Needs `git-lfs` installed.
  - **Git Flow** (the Branches menu, or `:flow`): set up, start and finish features, releases and hotfixes, with plain git (no extension needed).
- **File history:** `:history` for the current file, the clock in a diff, or File History in the explorer's menu. The graph lists the commits that changed it, following renames; click one for that change. The ✕ goes back.
- **Patches:** `:patch-save <commit> [folder]` and `:patch-apply <file>` (a `git format-patch` file becomes its commit; a plain diff only changes files).
- **Signing:** `:sign on|off` signs commits and tags in this repository (gpg or ssh, as git is set up). A commit's page says whether its signature checks out.
- **Several repositories:** if your folder (or an added folder) contains more than one git repository, a select at the top of the panel picks which one you see. Changes, graph, commit box and git commands follow it.
- Merge conflicts open in a merge editor; files with no conflict markers left are staged when you save. `:take ours|theirs <file>` resolves a whole file with one side.
- **Secrets check:** committing asks first when an env file or something shaped like an API key, token or private key is staged (the key itself is never shown in full). Enter cancels; Commit Anyway goes ahead.
- Commands for the rest: `:branch-rename`, `:upstream`, `:tag-at`, `:remote-add`, `:remote-rename`, `:remote-url`, `:stash-save`, `:stash-branch`, `:rebase-i`, `:worktree-add`, `:submodule-add`, `:lfs-track`. The menus fill them in for you.

### Diffs and blame

- Side by side or inline (⌘K I), with word-level highlights. F7 / ⇧F7 jump between changes.
- Unstaged changes open as editable diffs: edit the right side and ⌘S saves. The fold button in its toolbar (and in every other diff: staged changes, commits, comparisons) shows only the changes, three lines around each; the rest folds into "⋯ N unchanged lines" (click it, or press Enter on it, to read those). Press it again for the whole file, as one piece, on the line you were at. It switches every open diff at once, and the choice is saved, so diffs open the same way after a restart.
- `w` in a diff ignores changes in spaces, until you press it again or quit. In an editable diff (where `w` types) it's ⌘K S or the spaces button; staging and discarding still use the real text, so a change beside a spaces-only one takes it along.
- **Links:** Copy GitHub Link and Open on GitHub are in a diff's right-click menu, in the menus of commits and branches, and as `:link` and `:github` for the file and line you're on.
- **Stage or discard part of a file:** in an unstaged diff, + (⌥⌘Y) stages the change at the cursor, or only the lines you selected, and goes to the next one; the discard button (⌥⌘Z) puts it back as it was (⌘Z undoes). In a staged diff, − (U) unstages the selected change.
- **Peek at a change:** click a change mark in the gutter to see the old lines and the new ones, then Stage only that change, Revert it (⌘Z undoes) or Open diff. Esc closes it. The card floats under the change's last line, over the lines below it.
- Errors and warnings in the status bar (or `:problems`) open the Problems panel: click one to jump to it.
- Blame for the current line inline, a blame gutter with ⌥⌘B, and `b` in diffs. Click a blame entry to open that commit. Blame skips the commits listed in `.git-blame-ignore-revs` (a reformat), ignores whitespace and follows lines moved or copied between files.

### Editing

- VS Code keys: ⌘D adds the next match, ⌥↑ ⌥↓ move lines, ⌘/ comments in the file's language, ⌘⇧K deletes a line, and more.
- **Text commands** (`:` line and ⌘P): `:sort`, `:uniq`, `:reverse`, `:join`, `:trim` work on the lines the selection touches (the whole file with no selection); `:upper`, `:lower`, `:title`, `:camel`, `:snake`, `:kebab`, `:pascal` on each selection, or the word under each cursor. One ⌘Z undoes one command.
- **Move by the parts of a name:** ⌃⌥← / ⌃⌥→ jump over the parts of `camelCase`, `PascalCase` and `snake_case` names, with ⇧ to select them; ⌃⌥⌫ deletes the part before the cursor.
- **Sticky scroll:** the function, class, `impl` or heading you're inside stays pinned at the top (up to three levels) while you scroll through it; click a pinned line to go to it. Settings → Sticky scroll, or `:sticky on|off`.
- **Outline:** the Outline tab next to Files and Search (or `:outline`) lists the file's symbols, or a Markdown page's headings, as a tree. The one at the cursor is marked, the list follows the cursor, a click goes there.
- **TODOs:** `:todos` (or "Show TODOs" in ⌘P) fills Search with the TODO, FIXME, HACK and XXX comments of the project, grouped by file.
- **Compare:** right-click in a file (or `:compare-clipboard`, ⌘P) to compare the file, or its selection, with the clipboard. In the explorer, "Select for Compare" on one file, then "Compare with Selected" on another, opens the two in the diff view.
- **More cursors:** ⌃⇧↑ / ⌃⇧↓ add a cursor on the line above / below in the same column; ⌃⇧I turns a selection into a cursor at the end of each of its lines (⌥⌘↑↓ and ⌥⇧I are taken by moving between splits and duplicating a line).
- **Grow the selection:** ⌃⇧⌘→ selects the word, then the string, the brackets' insides, the brackets, the block, the function… up to the file (from the syntax tree; brackets only in files without a grammar), for every cursor. ⌃⇧⌘← steps back.
- **Reopen a closed tab:** ⌘⇧T (or File → Reopen Closed Tab, or ⌘P) brings back the file closed last at its cursor and scroll; press it again for the one before. The last 30 are kept over a restart.
- **Go to definition:** ⌘-click or F12 on a name, an import, or an import path. ⌃- goes back, ⌃⇧- forward (or the ← → buttons in the split header). Hold ⌘ to see what's clickable.
- **HTML / JSX / React Native:** `>` closes the tag, `</` finishes it, and renaming a tag renames its closing tag too. Suggestions for tags, props, types and import paths (it reads `tsconfig` / `jsconfig` path aliases).
- **HTML pages in the browser:** Go Live in the status bar (or `:golive`) serves the page and reloads it as files change. Its scripts are off until you pick Turn On Scripts in the `live :5500` menu (or `:golive scripts on`), and off again the next time the server starts. Open in Browser asks first: without scripts (through Live Server) or with them (straight from disk).
- **Emmet-style abbreviations:** type `View.card>Text*2` and press Tab. In React Native files `.card` becomes `style={styles.card}` and `#id` becomes `testID`; elsewhere `className` / `class`. Supports `>`, `+`, `^`, `*N` with `$` numbering, `[attr=value]`, `{text}` and `( )` groups.
- **Colour swatches** before `#hex`, `rgb()` and `hsl()` values, in styles, themes and stylesheets.
- **Readable TypeScript errors:** the label at the end of the line shortens long types and adds the innermost reason; hover the error (or ⌘K ⌘I) for the whole explanation, step by step, with long types laid out.
- Search in the file with ⌘F, and only inside some lines with ⌥⌘S (find in selection; it turns on by itself when ⌘F opens on several selected lines, and Replace All stays inside); search and replace across files with ⌘⇧F (match case, whole word, regex, include/exclude globs; added folders too). Right-click a folder for Find in Folder.
- **Previews:** ⇧⌘V shows the rendered Markdown or SVG in place, ⌘K V beside the editor (it follows as you type). Images (PNG, JPEG, GIF, WebP…) open as pictures with their size; click to switch between a dark and a light background. Pinch, ⌘ scroll or `+` / `-` zoom a picture, drag to move it, `0` fits it again.
- **Mermaid diagrams** are drawn on the page with Mermaid's own layout. The button in its corner opens it in a tab, which zooms and moves like a picture and stays sharp.
- **`.env` files** show their values as dots except on the line with the cursor, in the editor, diffs and search results, so screen sharing is safe.
- **Markdown:** headings, bold and code are colored; headings fold; Enter continues a list, a number or a checkbox. Click a checkbox on the page to tick it in the file. ⇧⌘V keeps your place, ⌘⇧O lists the headings on the page too. Format on save leaves Markdown alone.
- **Writing Markdown:**
  - ⌘B / ⌘I wrap the selection or the word in `**` / `_` (again takes it off; ⌘B is still the sidebar in other files). In a table Tab / ⇧Tab move between cells and line the pipes up, and Tab in the last cell adds a row. Enter in a `>` quote continues it.
  - Paste a picture (⌘V, or a file copied in Finder) or drop one from Finder on the text or the page: it is saved in `assets/` beside the file (named from the date and time, or its own name for a drop) and `![](assets/…)` goes in at the cursor.
  - `[[name]]` and `[[name#heading]]` link to name.md anywhere in the project (the nearest one wins): links on the page, ⌘-click in the text, and typing `[[` lists the pages. A page ends with "Linked from": the other pages that link to it, by `[[name]]` or a relative link.
  - **Focus mode** (`:focus`, View → Focus Mode): dims all but the paragraph you write in and keeps its line in the middle, in any file.
  - **Export:** File → Export as HTML… or Export as PDF… (also in ⌘P) for the page in front. The HTML is one file, with its styles, pictures and Mermaid diagrams inside it; the PDF is made from it by macOS's WebKit (through `osascript`) on A4 pages, broken between blocks.
- Auto save is on (1 second after you stop typing). If another program changed the file meanwhile, saving asks first. ⌘S formats with your project's formatter first.

### Splits and terminals

- Each split keeps its own list of open files, numbered in its header: ⌘1…⌘9 shows one, ⌘E lists them, ⌘W closes the shown one, ⌘⇧W closes the split.
- ⌘⌥⇧ + arrows moves the shown file or terminal into the next split. You can also drag files between splits or from the explorer; dropping near an edge makes a new split.
- ⌘⌥Enter (or double-click a split header) maximizes a split and back.
- The terminal is a full terminal (vim, htop, less, mouse and scrolling work). ⌘-click a `file:line` or web address it printed to open it (holding ⌘ underlines what's clickable); ⌘F searches it. It follows the folder you `cd` to.

### API client (⌥⌘5)

- Collections are [Bruno](https://www.usebruno.com) files, so they live in your repository. Drag requests and folders to reorder them.
- `{{variables}}`: hover for the value, type `{{` for suggestions; unknown ones are marked. `{{process.env.X}}` and Bruno's `bru`, `req` and `res` work in scripts.
- Responses: filter with JSONPath, compare with the previous one or with a saved example, or save a value as a variable for the next request.
- The runner can stop at the first failure; click a failed row to see what was sent and what came back.
- Open requests come back after a restart, saved or not.
- **Collections from a URL:** the cloud button in the Collections header makes one (name it, then give the URL of an OpenAPI or Postman file), or right-click any collection → Link to a URL…. Its settings' Remote tab holds the URL, the headers and the cookies sent to fetch it (kept in the Keychain, not in the folder). Right-click → Refresh from remote fetches it again: requests that came from it are updated in place or removed when it no longer has them, new ones are added, and requests you added stay. The URL is kept in the collection's `bruno.json`.
- **Mock server:** right-click a collection, Start mock server (or ⌘P, "mock"). Its requests' saved examples (Save as example on a response) are served on a local port, matched by method and path (`/users/:id`, `{{baseUrl}}` in front is ignored): the example's status, headers and body come back; a request with several examples answers with the first, or the one named in an `X-Mock-Example` header. Anything else gets a 404 listing the routes. The last requests show under Mock server in the sidebar; Copy URL and Stop are there and in the menu.
- **Docs:** right-click a collection or folder, Export as Markdown… or Export as HTML… (also in ⌘P): every request with its address, notes, parameters, headers, auth type, body and saved examples; the HTML is one self-contained page with a table of contents. Secrets are left out: variables stay as `{{names}}`, literal auth values, tokens, passwords and cookies show as "hidden".
- **gRPC:** pick gRPC in a request's method menu. The address is `host:port` (TLS switches it to `grpcs://`); Service reads the methods from a `.proto` file (with import folders) or, with no file, asks the server (reflection). The message is JSON ("Fill from method" writes a template), Metadata is the headers. Unary and server-streaming calls; each message shows as it arrives. Client and bidirectional streaming aren't supported. In the `.bru` file it is Bruno's `grpc` block.

### Databases (⌥⌘4)

- PostgreSQL, MySQL, SQLite, SQL Server and MongoDB, also through an SSH tunnel (with host and port, or with a connection string: its host and port are pointed at the tunnel; not `mongodb+srv://`, and one host only) and with your own CA file. A connection can have a color and be read-only.
- **SQLite files:** opening a `.db`, `.sqlite`, `.sqlite3` or `.db3` file (explorer, ⌘P) whose first bytes say it is SQLite opens its connection in the Databases panel (the one that points at it, or a new one named after the file) instead of as text.
- **Query:** ⌘↵ runs the selection or the statement at the cursor, ⇧⌘↵ runs all. Earlier and saved queries are kept.
- **Tables:** filter with a WHERE box or from a cell's right-click menu, follow a foreign key, see the structure. Double-click a cell to edit it, add or delete rows, preview the SQL, then Save (one transaction). Tables without a primary key can't be edited.
- Export a table or a result as CSV or JSON. ⌘P finds tables.
- **Copy rows:** ⌘-click or ⇧-click rows in a result or table (⌘A picks all), then ⌘C copies them as TSV. Right-click for INSERT statements (quoted for the engine; numbers and booleans without quotes), CSV, TSV, Markdown or JSON.
- **Cell viewer:** open a row (click it) and click a field: JSON (and text that is JSON) shows indented and foldable, binary as a hex dump or base64 (a PNG, JPEG, GIF or WebP as a picture), long text wrapped, and a timestamp also in UTC and local time.
- **Query parameters:** `:name` in a query asks for a value in a small form when you run it (remembered per tab); the value is written into the query quoted for the engine. `::casts`, strings, comments, `$1` and `?` are left alone.
- **Import:** the Import button of a table (or right-click it in the panel → Import CSV or JSON…) reads a CSV, TSV or JSON file (an array of objects, or one a line), shows its columns matched to the table's by name (change or skip any) and the first rows, then adds the rows as new rows. Preview SQL shows the batched INSERTs; Save inserts them in one transaction, 500 rows to a statement, and a failure adds none. Up to 200,000 rows.
- **Server activity:** right-click a PostgreSQL, MySQL or SQL Server connection → Server activity: its sessions with user, database, state, how long, and the query, refreshed every 2 s while you look. Cancel query (not on SQL Server) and Terminate (both ask first) per row.
- **Back up and restore:** right-click a connection or database → Back up… or Restore…, with PostgreSQL's pg_dump / pg_restore (or psql for a `.sql` file), mysqldump / mysql, mongodump / mongorestore found on your shell's PATH (a missing one is named), or for SQLite a copy by the driver and a copy back. Passwords are not on the command line; the tool's words go to the Output panel. Restore asks first and isn't offered on read-only connections.
- **Edit structure** (PostgreSQL, MySQL, SQLite, SQL Server): a table's Structure tab adds, renames and drops columns, changes a column's type, NOT NULL and default, adds and drops indexes (unique or not, columns ticked from a list) and foreign keys (a table and its columns picked from lists). Changes wait like row edits: Preview SQL shows the exact DDL of the engine, Save runs it in one transaction (PostgreSQL, SQL Server, SQLite) or, on MySQL, one statement at a time (it says so, and how many ran if one fails). Dropping a column asks first. SQLite changes what `ALTER TABLE` can (add, rename, drop a column; indexes) and says which change needs the table rebuilt (a new type, NOT NULL, default, or a foreign key): that isn't done. Not on read-only connections or views.
- **New table:** right-click a schema (a database, for MySQL and SQLite) → New table…: a name, columns (one or more marked Primary key), foreign keys and indexes in the same editor; Preview SQL, then Create table.
- **Diagram:** right-click a schema → Show diagram: its tables as boxes (columns, PK and FK marks) with a line for each foreign key, laid out so a table sits right of the ones it points to. Drag or scroll to move, ⌘-scroll or the buttons to zoom, Fit; hover a table to light its lines, click it to open it. Up to 150 tables, up to 14 columns each.
- **Compare:** right-click a table → Compare with…: pick another table (same connection or another connected one of the same type); both need the same primary key. It lists the rows only on the left, only on the right, and changed (the cells that differ marked). Up to 20,000 rows of each are read, in key order, and a message says when that cut it short. Right-click a schema → Compare structure with…: the tables, columns, indexes and foreign keys that are only on one side or differ, and SQL that makes the right like the left (or the left like the right) to copy; read it first, it drops what the other side doesn't have.
- **Redis tools:** right-click a Redis connection or database (Delete keys matching… also on a key folder): **Delete keys matching…** finds a pattern's keys with SCAN, shows the count and a sample, asks, then removes them with UNLINK a thousand at a time (Stop ends it); **Biggest keys** reads sizes with MEMORY USAGE (the top 50 with type and time to live, click one to open it; past 200,000 keys it is a sample, and says so); **Pub/Sub** subscribes to channels and patterns, shows messages as they come and publishes one; **Monitor** shows every command the server runs, after a warning that it slows the server. Delete and Publish aren't available on read-only connections.
- **Format SQL:** ⇧⌥F or ⌃⇧F (or `format` in the command line) lays out the query editor's text, or the selection; `{{variables}}`, strings and comments stay as written.
- **Explain:** the Explain button (⌥⌘E) shows the plan of the selection or statement at the cursor as a tree, without running it: step, table and index, estimated rows and cost. PostgreSQL's Analyze button runs the query (plain SELECTs only) and adds actual rows, loops and time with a bar for each step's share, the slowest marked. MySQL's Analyze (8.0.18 and later, `EXPLAIN ANALYZE`) does the same with its own times. SQLite shows estimates, and SQL Server its estimated plan (rows and cost per step).

### Command line (⌘⇧P or ⌘;)

Type commands; Tab completes paths and branches:

| Command | What it does |
|---|---|
| `w`, `q`, `e <file>`, `new`, `mkdir`, `mv`, `cp`, `rm` | Files |
| `format`, `lint` | Run your project's formatter / linter |
| `stage`, `unstage`, `discard`, `commit <msg>`, `push`, `pull`, `fetch`, `sync` | Git |
| `checkout <branch>`, `branch <name>`, `merge`, `rebase`, `stash`, `abort` | Branches |
| `git <anything>` | Any git command; output in the output panel (⌘J) |
| `!<shell command>` | Run a shell command in the project |
| `open <dir>`, `window <dir>`, `recent`, `add-folder <dir>` | Projects and workspaces |
| `sidebar left\|right`, `autosave on\|off`, `keys` | Settings |

### Settings

Settings are stored in `~/.config/oskl/settings` as plain `key = value` lines (`sidebar`, `font_size`, `autosave`, `formatonsave`, `blame`, `wrap`). Most of them can also be changed from the status bar or the command line. Each project's layout (splits, open files, terminals, added folders) is saved and restored when you reopen it.

## Development

```bash
cargo run -- .        # debug build, opens this repo
cargo test            # unit and UI tests (the UI tests use real clicks and keystrokes)
```

| Path | What's there |
|---|---|
| `src/workspace.rs` | Window: splits, tabs, command line, status bar, sessions |
| `src/shell.rs` | Title bar and project switcher, breadcrumb, start screens, zen mode, ⌘K hints, narrow windows |
| `src/editor.rs`, `src/buffer.rs` | Text editor (rope buffer, multi-cursor, completion, go to definition) |
| `src/file_tree.rs` | Explorer |
| `src/git.rs`, `src/repo.rs`, `src/git_panel.rs`, `src/graph.rs` | Git commands, repository state, Source Control panel, commit graph |
| `src/diff_view.rs`, `src/diff_edit.rs`, `src/merge_view.rs`, `src/commit_view.rs` | Diffs, merge editor, commit pages |
| `src/terminal.rs` | Terminal (alacritty_terminal) |
| `src/search.rs`, `src/findbar.rs` | Search across files, find in file |
| `src/complete.rs`, `src/definition.rs` | Suggestions, tag closing, go to definition |
| `packaging/build-app.sh` | Builds and installs the `.app` |
| `.github/workflows/release.yml`, `Casks/oskl-code.rb` | Release builds (`.dmg`, `.zip`) and the Homebrew cask |

**Releasing:** set `version` in `Cargo.toml`, then push a matching tag (`git tag v0.1.0 && git push origin v0.1.0`). The Release workflow builds a universal app (Apple Silicon and Intel) and attaches the `.dmg` and `.zip` to a draft release; publish the draft on GitHub. The download link and Homebrew always point at the latest release, so nothing else needs updating.

GPUI compiles its Metal shaders when the app starts (the `runtime_shaders` feature), so you don't need to download the Metal toolchain. To precompile them instead, run `xcodebuild -downloadComponent MetalToolchain` and remove that feature in `Cargo.toml`.

## Status

OSKL Code is young and used daily by its author. It runs on macOS only. There's no extension system or language server support yet: suggestions and go to definition are built in and focus on JavaScript / TypeScript / JSX. Issues and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md), and the [good first issues](https://github.com/oussama-krittel/oskl-code/labels/good%20first%20issue) if you want somewhere small to start.

## License

[MIT](LICENSE) © 2026 Oussama Krittel
