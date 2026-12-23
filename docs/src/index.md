title: OSKL Code
nav: Start here
order: 1
summary: Install OSKL Code and find your way around in five minutes.

# OSKL Code

A fast, light code editor for macOS. Native, drawn by the GPU, about 130 MB of memory with a project open, and it opens instantly. VS Code's keys and layout, with Git, databases, an API client and a real terminal built in.

![OSKL Code with its views as tabs in the title bar, three repositories in Source Control and two files side by side](img/layout-title-bar.png)

## Install

macOS 13 or later, Apple Silicon or Intel.

1. Download [OSKL-Code-macOS.dmg](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.dmg).
2. Open it and drag **OSKL Code** to Applications.
3. The first time, macOS asks before opening it: the app isn't notarized by Apple yet. Open it once, then click **Open Anyway** in **System Settings › Privacy & Security**. Or run this once in Terminal:

```
xattr -dr com.apple.quarantine "/Applications/OSKL Code.app"
```

With Homebrew instead:

```
brew tap oussama-krittel/oskl-code https://github.com/oussama-krittel/oskl-code
brew install --cask oskl-code
```

Once installed, the app tells you when a new version is out and installs it when you click Update: see [Updates](settings.html#updates).

## First five minutes

- **Open a folder:** ⌘O, drop a folder on the Dock icon, or pick one on the welcome screen. ⌘⇧N opens another project in a new window, ⌘\` switches between them.
- **Find a file:** ⌘P and a few letters. Add `:42` to go to a line (`app.ts:42`).
- **Split:** ⌘\\ splits right, ⌘⇧\\ down. ⌘⌥ and an arrow moves between splits.
- **Terminal:** ⌘T in the split you're in, or ⌃\` for one at the bottom.
- **Commit:** ⌃⇧G, write a message, ⌘Enter.
- **Every shortcut:** ⌘K ⌘S, or the [shortcuts page](shortcuts.html).
- **Commands:** ⌘⇧P (or ⌘;) for the command line. Tab completes.

## What's in it

| Page | What it covers |
|---|---|
| [Layout and spaces](layout.html) | Where the views go, spaces, pinning, themes, zoom, zen |
| [Files and search](files.html) | The explorer, finding files and symbols, search and replace, previews |
| [Editing](editing.html) | Keys, cursors, go to definition, find usages, formatting, Markdown |
| [Splits and terminals](terminal.html) | Tiling files and terminals, the terminal itself |
| [Source Control](source-control.html) | Changes, commits, several repositories, conflicts |
| [Git history](history.html) | The graph, the Git tab, branches, rebase, bisect, undo |
| [Compare and diffs](compare.html) | Compare your work with a branch, diffs, blame |
| [Pull requests](pull-requests.html) | Review GitHub pull requests in the app |
| [Databases](databases.html) | PostgreSQL, MySQL, SQLite, SQL Server, MongoDB, Redis, RabbitMQ |
| [API client](api.html) | HTTP, WebSocket and gRPC requests, Bruno collections |
| [Notes and diagrams](notes.html) | To-dos, daily pages, simple diagrams, per project or for everywhere |
| [Settings and commands](settings.html) | Settings, the command line, updates |
| [Shortcuts](shortcuts.html) | Every shortcut |
