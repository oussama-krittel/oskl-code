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
  <img src="docs/layout-title-bar.png" alt="OSKL Code with its views as tabs in the title bar, three repositories in Source Control, each with its own commit box, and two files side by side" width="900"><br>
  <sub>The views as tabs in the title bar, three repositories in Source Control at once, and the spaces at the bottom of the sidebar.</sub>
</p>

### Make it yours

The layout isn't fixed. In **Settings › Layout** you choose where the views go (an icon bar on the window's edge, as in VS Code, or tabs in the title bar) and where the spaces go (beside the sidebar, on the window's edge, or at the bottom of the sidebar), with the sidebar on the left or the right. Pick from 61 themes; the theme picker (`:theme`) shows each one on the whole window as you move through the list.

<table>
  <tr>
    <td width="50%"><img src="docs/layout-icon-bar.png" alt="The same editor with the icon bar on the left, the Explorer and two files side by side, in the light theme"></td>
    <td width="50%"><img src="docs/settings-layout.png" alt="Settings with the Layout section: views in the icon bar or the title bar, spaces inner, outer or at the bottom, in the Tokyo Night theme"></td>
  </tr>
  <tr>
    <td><sub>The same app with the icon bar and the light theme.</sub></td>
    <td><sub>Settings › Layout, in Tokyo Night.</sub></td>
  </tr>
</table>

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
| App size | ~180 MB installed (Apple Silicon and Intel in one), ~80 MB download | 300+ MB |
| Startup | instant (native, GPU-drawn) | seconds |
| Git tools | built in: graph, blame, editable diffs, merge editor | extensions |
| Terminal | real terminal (alacritty) in any split | panel at the bottom |

- **Light on your Mac.** One native process, no web runtime. Big repos and many splits stay smooth.
- **Feels like VS Code.** VS Code shortcuts and an Explorer that works like VS Code's, with ⌘⇧P for commands, plus readline/emacs keys and a `:` command line for people who like Vim.
- **Splits instead of tabs.** Tile files and terminals the way tmux / iTerm do, and move between them from the keyboard.
- **Git built in.** Commit, stage, discard, branch graph, blame, side-by-side and editable diffs, a 3-way merge editor, several repositories at once, and GitHub pull request reviews.
- **Databases and APIs built in.** PostgreSQL, MySQL, SQLite, SQL Server, MongoDB, Redis and RabbitMQ, and an API client whose collections are Bruno files you keep in git.
- **Your layout.** Views in an icon bar or in the title bar, the sidebar left or right, spaces where you want them, 61 themes.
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

The script builds a release binary, makes the icon, wraps everything in `OSKL Code.app`, signs it for your Mac (ad-hoc) and copies it to `/Applications`. To install somewhere else, pass the folder: `./packaging/build-app.sh ~/Applications`. While working on the code, `PROFILE=local ./packaging/build-app.sh` is much faster: it skips the last optimizations and builds again only what changed.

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
2. **Find a file:** ⌘P, type a few letters (fuzzy). Add `:42` to jump to a line: `app.ts:42`. ⌘⇧O (or `@` first in ⌘P) lists the file's functions, classes and types to jump to (for CSS, HTML, YAML, TOML and JSON: selectors and @media, elements with an id and headings, keys); the breadcrumb shows the one the cursor is in.
3. **Split the screen:** ⌘\\ splits right, ⌘⇧\\ splits down. ⌘⌥ + arrows move between splits. Drag the gap to resize.
4. **Open a terminal:** ⌘T in the focused split, or ⌃\` for one at the bottom.
5. **Commit:** ⌃⇧G opens Source Control. Write a message, ⌘Enter commits.
6. **See every shortcut:** ⌘K ⌘S (the keyboard icon at the bottom of the activity bar). The list is searchable. Pause after ⌘K and the keys that can follow it are listed.
7. **Focus:** ⌘K Z (or `:zen`) hides everything but the editor; Esc or the same keys bring it back. In a narrow window the sidebar lies over the editor and splits stack.

## Usage guide

### Layout, themes and spaces

- **Views:** Settings › Layout › Views. *Icon bar* puts Files, Source Control, Pull requests, Databases and API as icons on the window's edge. *Title bar* puts them as tabs (Code, Git, Pull requests, Data, API) in a bar over the editors; the sidebar then goes up to the window's top, with the project's name on it, and shows only what the tab holds.
- **Spaces** (whole layouts you switch between, ⌃1–9, ⌃⌘O for the overview): a strip beside the sidebar on the editor's side, a strip on the window's edge (with the views in the title bar), or a row of pills at the bottom of the sidebar.
- **Pinned spaces:** pin Git, Pull requests, Data or API as a space of its own, with its open tabs (the pin beside the sidebar's button, `:pin git`, or ⌃⌘P for the view shown): only its sidebar and main area, with no title bar or settings and no way to another view until you unpin it. Pin a terminal (the pin in its bar, or ⌃⌘P in it) and terminals get the window to themselves: ⌘T adds more as tabs, and splits work. What you pin leaves the space it was in, which keeps the rest and goes back to the explorer. The spaces stay in view where Settings put them, and pins come back with the project.
- **Themes:** `:theme` or the theme row in Settings opens the picker: ↑↓ shows each theme on the whole window, Enter keeps it, Esc goes back. 20 of OSKL's own (dark, light, AMOLED black, calm ones for long reading, colour-blind friendly…) and 41 well-known ones (One Dark Pro, Dracula, Tokyo Night, Catppuccin, GitHub, Solarized, Rosé Pine…).
- **Zoom:** the interface (⌘⇧+ / ⌘⇧−) and the code text (⌘+ / ⌘−) are separate.

### Explorer (⇧⌘E)

Works like VS Code's:

- Single click previews a file and keeps the keyboard in the explorer; double-click or Enter opens it for editing.
- Right-click for New File / New Folder, Rename (F2), Delete (⌘⌫, moves to the Trash after asking), Cut / Copy / Paste (⌘X ⌘C ⌘V), Duplicate, Copy Path, Reveal in Finder, Open in Terminal.
- Files are colored by git status; ignored files are dimmed.
- **Add Folder to Workspace…** (right-click, the activity-bar button, or `:add-folder`) adds another root folder. Added folders are remembered with the project.
- Files, Search (⇧⌘F) and Outline (the file's symbols, or a page's headings) are tabs of one sidebar view.
- **Compare:** Select for Compare, then Compare with Selected, diffs two files; `:compare-clipboard` diffs the file (or its selection) with the clipboard. **Open in Default App** (⌥⌘O) opens a file the way Finder would.

### Source Control (⌃⇧G)

- Changes grouped by folder: stage / unstage / discard on hover or from the keyboard. Discard asks first.
- Commit box: ⌘Enter commits, with an amend toggle. If git has a `commit.template`, the empty box starts from it.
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
  - Right-click a changed file for open, file history, stage or unstage, discard, copy path. A conflicted one opens in the merge editor, or takes ours or theirs whole.
  - **Left:** the branches tree (described below).
  - **Middle:** the history as a table (graph, message, author, date, hash).
  - **Bottom:** the picked commit's details and files. A file you click opens its diff over the whole tab: Back (or Esc) returns to the history, Open in a new tab moves it to a tab of its own. ↑ / ↓ move through the history, Enter opens the commit.
  - **Local changes** (the first row, when there are any): conflicted, unstaged and staged files, each staged, unstaged or discarded on hover, or all at once. Click a file for its diff; an unstaged one is editable, with its hunks and lines staged from there. Below, a commit box (⌘Enter) with Amend, which starts from the last commit's message.
  - **A merge, rebase or cherry-pick that stopped** shows a banner: Continue once nothing is conflicted, Skip this commit, or Abort.
  - **Undo** (the toast, or `:undo-git`) takes back the last commit, amend, cherry-pick, revert, merge, pull, rebase, reset, discard, stash, pop or branch delete. A commit or amend goes back to staged changes (the first commit of a branch too), a pull or merge goes back to where the branch was (it asks first when you have uncommitted changes), and undoing a pop puts the stash back and takes its changes out of the files, as long as you haven't edited them since. It never drops newer commits: if the branch moved on, it stops.
  - Drag the edges to resize. On a narrow screen the table drops its author and date, the details stack, and the tree makes room.
- **Several files at once:** ⌘-click or ⇧-click files in Changes, then stage, stash or discard them together. A file's right-click menu stashes it alone or adds it to `.gitignore`.
- **Commit box:** `@` at the start of a line suggests co-authors. *Skip hooks (this commit)* is under the button's arrow. Committing straight to the main branch of a repository with a remote asks first, and can make a branch for it.
- **Bisect:** right-click a commit, *Start bisect: this is bad*, then mark commits in their menu or with the banner's Good, Bad and Skip until it names the first bad one. *Run test…* does it with a command.
- **Drag in the history:** a commit onto an older one squashes it in (⌥ fixes it up); a branch's label onto another merges it there (⌥ rebases); a commit onto a label cherry-picks it there. Each asks first.
- **Split a commit:** open its diff in a tab, select lines, right-click: move them to a new commit, or take them out of it.
- **Stacked branches** are indented under the one they're built on: right-click to restack them after it changes, or to open their pull requests. *Clean up branches…* (right-click Branches) deletes the merged ones and those whose upstream is gone. *Reflog* lists where HEAD has been.
- **History search:** `text:` finds commits that added or removed a text, `regex:` a pattern in the diff, `path:` a file.
- **When local changes block a branch switch,** Stash, Switch and Re-apply carries them along.
- **GitHub links** are in the menus of commits, branches and diffs, and as `:link` and `:github`. Blame skips the commits in `.git-blame-ignore-revs`.
- **⌥⌘1–5** go to Code, Review (the changes), History (the Git tab), Data and API, each back on the tab it had.
- **Compare my changes** (the arrows in Changes, one per repository, or Compare in the Git tab): everything since you split from a branch, committed or not. The files are beside the diff of the one you pick, with a search over names and changed lines, and a check for the ones you've reviewed (V). The commits menu says how far to look: ticking a commit takes it and all below it, unticking leaves out it and all above it. With the uncommitted changes ticked, the diff can be edited and is saved to the file. In the tree, ↑ ↓ go through files and closed folders, → opens a folder, ← closes the one you're in. Two branches compare the same way (the arrows in Pull requests).
- **In a diff:** ↑ ↓ go through the changes and say which one you're at; `w` (⌘K S in an editable one) ignores changes in spaces.
- **Pull request review** (GitHub, through the `gh` CLI and its sign-in): the Pull requests item of the sidebar (apart from Source Control) lists them with their checks (✓ ✗ •), filtered as Open, Merged, Closed or All; the current branch's shows as a chip in the Git tab's toolbar.
  - Click one to review it in its own tab: Conversation (the description and comments drawn as Markdown, with Mermaid diagrams), Commits, and Files changed.
  - While a review is in front, the sidebar is its files as a tree (like GitHub's), with a filter; a file picked shows its diff. Picking a commit narrows the tree to what it changed. The tree draws only what's on screen, so a pull request of 30 000 files lists at once.
  - The page shows as soon as gh answers; the commits are fetched after, with gh's sign-in (never a keychain or Git Credential Manager prompt nobody sees).
  - The review box comments, comments on the line selected in the diff, approves or requests changes. A line comment can be a **suggestion** the author applies with one click, and **saved replies** insert text you use often.
  - **Reviewers, assignees and labels** on the side of the review; **re-run failed checks**, and turn on **auto-merge**.
  - **Since your last review:** only what changed after you last looked. Mark reviewed checks a file off, and the checks are kept.
  - Check Out, Open on GitHub, and Merge (merge commit, squash or rebase, after asking). ← History goes back.
- Names are typed in place: renaming a branch or remote, a new branch, a stash message. Things that need more ask in a small dialog: a branch from a commit (check it out or not), a tag (a message makes it annotated, and it can be pushed), a remote, an upstream, a worktree, a submodule, a patch.
- **Repository** section (between Changes and Graph), like SourceGit's sidebar, and the left side of the Git tab. Right-click a row, or use its `…`, for its menu; double-click for the usual action; the + on a group adds to it.
  - **Branches:** checkout, pull or fast-forward, push (and track), merge (normal, always a merge commit, or squash), rebase, compare, set or stop the upstream, rename, delete. Each shows ↑ ahead / ↓ behind.
  - **Remotes:** fetch, prune, add, rename, change the URL, remove; their branches can be checked out, merged, compared, or deleted on the server.
  - **Tags:** create (`:tag v1 message` makes an annotated tag), push, delete here or on the remote too.
  - **Stashes:** stash with a message (or only the staged changes), see one, apply, pop, branch from it, drop, clear.
  - **Worktrees and submodules:** add, open in a new window, lock, remove; set up and update submodules.
  - **LFS** (when `.gitattributes` uses it): pull, fetch, push, prune, track files, locks. Needs `git-lfs` installed.
  - **Git Flow** (the Branches menu, or `:flow`): set up, start and finish features, releases and hotfixes, with plain git (no extension needed).
- **File history:** `:history` for the current file, the clock in a diff, or File History in the explorer's menu. The graph lists the commits that changed it, following renames; click one for that change. The ✕ goes back.
- **Patches:** `:patch-save <commit> [folder]` and `:patch-apply <file>` (a `git format-patch` file becomes its commit; a plain diff only changes files).
- **Signing:** `:sign on|off` signs commits and tags in this repository (gpg or ssh, as git is set up). A commit's page says whether its signature checks out.
- **Several repositories:** if your folder (or an added folder) holds more than one git repository, the picker at the top of Source Control chooses which ones you see, and Pull requests shows the same ones. Two or more show as cards in Changes, each with its own color, commit box and menu (`…`, or right-click its header); the header stays on top while you scroll through its files, and one button folds or opens them all.
  - Click a name to see only that repository; **Select several** gives the list checkboxes. A project starts with one, and the ones picked come back with the project.
  - With several picked, each is its own section in Changes, like VS Code: its own commit box, staged and unstaged lists, fold it or close it (×). Drag a section's header to reorder them. Working in one brings it to the front without moving it.
  - Repository and Graph show one repository at a time; the chip in their header switches it.
- **Sections in tabs:** Changes, Repository and Graph each open in a tab of their own for more room (the button at the end of their header, or drag the header to a split; at its edge it makes a new split).
- **Compare branches:** the button beside + in Pull requests opens the branch checked out against the default one; both sides are picked from lists.
- Merge conflicts open in a merge editor; files with no conflict markers left are staged when you save. `:take ours|theirs <file>` resolves a whole file with one side.
- **Secrets check:** committing asks first when an env file or something shaped like an API key, token or private key is staged (the key itself is never shown in full). Enter cancels; Commit Anyway goes ahead.
- Commands for the rest: `:branch-rename`, `:upstream`, `:tag-at`, `:remote-add`, `:remote-rename`, `:remote-url`, `:stash-save`, `:stash-branch`, `:rebase-i`, `:worktree-add`, `:submodule-add`, `:lfs-track`. The menus fill them in for you.

### Diffs and blame

- Side by side or inline (⌘K I), with word-level highlights. F7 / ⇧F7 jump between changes.
- Unstaged changes open as editable diffs: edit the right side and ⌘S saves. The fold button in its toolbar (and in every other diff: staged changes, commits, comparisons) shows only the changes, three lines around each; the rest folds into "⋯ N unchanged lines". Press it again for the whole file. It switches every open diff at once, and the choice is saved, so diffs open the same way after a restart.
- **Stage or discard part of a file:** in an unstaged diff, + stages the change at the cursor, or only the lines you selected; the discard button puts it back as it was (⌘Z undoes). In a staged diff, − unstages the selected change.
- **Peek at a change:** click a change mark in the gutter to see the old lines and the new ones, then Stage only that change, Revert it (⌘Z undoes) or Open diff. Esc closes it. The card floats under the change's last line, over the lines below it.
- Errors and warnings in the status bar (or `:problems`) open the Problems panel: click one to jump to it.
- Blame for the current line inline, a blame gutter with ⌥⌘B, and `b` in diffs. Click a blame entry to open that commit.

### Editing

- VS Code keys: ⌘D adds the next match, ⌥↑ ⌥↓ move lines, ⌘/ comments in the file's language, ⌘⇧K deletes a line, and more.
- **Go to definition:** ⌘-click or F12 on a name, an import, or an import path. ⌃- goes back, ⌃⇧- forward (or the ← → buttons in the split header). Hold ⌘ to see what's clickable.
- **HTML / JSX / React Native:** `>` closes the tag, `</` finishes it, and renaming a tag renames its closing tag too. Suggestions for tags, props, types and import paths (it reads `tsconfig` / `jsconfig` path aliases).
- **Emmet-style abbreviations:** type `View.card>Text*2` and press Tab. In React Native files `.card` becomes `style={styles.card}` and `#id` becomes `testID`; elsewhere `className` / `class`. Supports `>`, `+`, `^`, `*N` with `$` numbering, `[attr=value]`, `{text}` and `( )` groups.
- **Colour swatches** before `#hex`, `rgb()` and `hsl()` values, in styles, themes and stylesheets.
- **Readable TypeScript errors:** the label at the end of the line shortens long types and adds the innermost reason; hover the error (or ⌘K ⌘I) for the whole explanation, step by step, with long types laid out.
- Search in the file with ⌘F; search and replace across files with ⌘⇧F (match case, whole word, regex, include/exclude globs).
- **Previews:** ⇧⌘V shows the rendered Markdown or SVG in place, ⌘K V beside the editor (it follows as you type). Images (PNG, JPEG, GIF, WebP…) open as pictures with their size; click to switch between a dark and a light background.
- **`.env` files** show their values as dots except on the line with the cursor, in the editor, diffs and search results, so screen sharing is safe.
- **Sticky scroll:** the function, class or heading you're in stays at the top (up to three levels; a click goes there). `:sticky on|off`.
- **Find in selection** (⌥⌘S, on by itself when ⌘F opens on several lines); Replace All stays inside it.
- **More cursors and selections:** ⌃⇧↑ / ⌃⇧↓ add a cursor above or below, ⌃⇧I puts one at the end of each selected line, ⌃⇧→ / ⌃⇧← grow and shrink the selection by syntax, and word parts (`camelCase`, `snake_case`) can be moved through and deleted.
- **Text commands** on the selection or the file: sort, unique, reverse, upper / lower / title case, trim, join lines…
- **C and C++:** colours, symbols, `#include` and go to definition (through the SDK), and checks with your `compile_commands.json`.
- **Markdown:** opens as text, as its page, or both side by side (Settings › Markdown, or the Code | Preview | Beside switch in its bar for one file). The page draws tables, task lists, Mermaid diagrams and code, follows links between files, and exports to HTML or PDF.
- ⌘N opens a new untitled file (`:type` sets its language; ⌘S asks where to save it). ⌘⇧T reopens the file closed last, at its cursor and scroll.
- Auto save is on (1 second after you stop typing). Both auto save and ⌘S format first (Format in the status bar, `:formatonsave off`): Prettier or Biome from the project for web files, Markdown and YAML, rustfmt, gofmt, ruff or black, google-java-format, clang-format, swift-format, shfmt, taplo, stylua and terraform when installed; JSON and SQL need nothing. Saving never writes over a file another program changed since it was read: it asks Use Theirs or Keep Mine.

### Splits and terminals

- Each split keeps its own list of open files, numbered in its header: ⌘1…⌘9 shows one, ⌘E lists them, ⌘W closes the shown one, ⌘⇧W closes the split.
- ⌘⌥⇧ + arrows moves the shown file or terminal into the next split. You can also drag files between splits or from the explorer; dropping near an edge makes a new split.
- ⌘⌥Enter (or double-click a split header) maximizes a split and back.
- The terminal is a full terminal (vim, htop, less, mouse and scrolling work). ⌘-click a `file:line` or a web address it printed to open it (holding ⌘ underlines what's clickable). ⌘F searches its screen and history. Its tab follows the folder you `cd` to.
- **Programs get their keys first:** in zellij, tmux, vim and other full-screen programs, ⌃ and ⌥ keys go to the program before the app's shortcuts (yours included). ⌘ shortcuts, and keys a terminal can't send (⌃1–9, ⌃\`, ⌃Tab), stay the app's. Programs that use the Kitty keyboard protocol get it.
- **Pictures:** Kitty graphics, Sixel and iTerm2 inline images. Box lines and Powerline separators are drawn to the cell, so borders join. Nerd Font icons show with nothing to install: the app carries [Symbols Nerd Font](https://github.com/ryanoasis/nerd-fonts) (MIT).

### Databases

- PostgreSQL, MySQL, SQLite (open a `.db` file and it goes straight to it), SQL Server, MongoDB, Redis and RabbitMQ. Connect through an SSH tunnel, make a connection read-only, and give it a colour (a dot on its tabs).
- Tables: browse, edit cells, the cell viewer, copy rows as INSERT, CSV, Markdown or JSON, import CSV / JSON. Edit a table's structure, make new tables, see an ER diagram, compare two tables or schemas.
- Queries: `:name` parameters, the format shortcut formats the SQL, Explain / Analyze draws the plan. Backup and restore with the database's own tools.
- Server activity (sessions, cancel, terminate), and Redis tools (delete by pattern, biggest keys, Pub/Sub, Monitor).

### API client

- Collections are [Bruno](https://www.usebruno.com) folders (`.bru` files in `bruno/` in your project), so they're diffed and kept in git, and Bruno opens them too. Collections made with an older version move there by themselves, and a copy of the old files is kept.
- Collections from a URL (an OpenAPI or Postman file): refreshing updates what came from it and keeps what you added.
- HTTP, WebSocket and gRPC requests, environments and variables, what a request inherits (auth, headers, variables) and request-only variables, a mock server, and docs exported to Markdown or HTML.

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

Settings are stored in `~/.config/oskl/settings` as plain `key = value` lines (`sidebar`, `nav`, `spaces`, `theme`, `ui_zoom`, `font_size`, `autosave`, `formatonsave`, `blame`, `wrap`, `stickyscroll`, `mdopen`). Most of them can also be changed from the status bar or the command line. Each project's layout (splits, open files, terminals, database and API tabs, added folders, spaces, the repositories picked) is saved and restored when you reopen it.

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

OSKL Code is young and used daily by its author. It runs on macOS only. There's no extension system or language server support yet: suggestions and go to definition are built in and focus on JavaScript / TypeScript / JSX, with go to definition for C and C++ too. Issues and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md), and the [good first issues](https://github.com/oussama-krittel/oskl-code/labels/good%20first%20issue) if you want somewhere small to start.

## License

[MIT](LICENSE) © 2026 Oussama Krittel
