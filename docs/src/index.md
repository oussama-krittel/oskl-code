title: OSKL Code
nav: Start here
order: 1
summary: Install OSKL Code and find your way around in five minutes.

# OSKL Code

A fast, light code editor for macOS, Windows and Linux. Native, drawn by the GPU, about 130 MB of memory with a project open, and it opens instantly. VS Code's keys and layout, with Git, databases, an API client and a real terminal built in.

![OSKL Code with its views as tabs in the title bar, three repositories in Source Control and two files side by side](img/layout-title-bar.png)

## Install

| System | Download |
|---|---|
| macOS (Apple Silicon and Intel) | [OSKL-Code-macOS.dmg](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.dmg) |
| macOS (Apple Silicon and Intel), without the disk image | [OSKL-Code-macOS.zip](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.zip) |
| Windows (x64) | [OSKL-Code-Windows-x64.zip](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-Windows-x64.zip) |
| Linux on Intel or AMD (x64) | [OSKL-Code-Linux-x64.tar.gz](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-Linux-x64.tar.gz) |
| Linux on ARM (arm64) | [OSKL-Code-Linux-arm64.tar.gz](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-Linux-arm64.tar.gz) |

### macOS

macOS 13 or later, Apple Silicon or Intel.

1. Download [OSKL-Code-macOS.dmg](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.dmg) and open it, or [OSKL-Code-macOS.zip](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.zip) and extract it.
2. Drag **OSKL Code** to Applications.
3. The first time, macOS asks before opening it: the app isn't notarized by Apple yet. Open it once, then click **Open Anyway** in **System Settings › Privacy & Security**. Or run this once in Terminal:

```
xattr -dr com.apple.quarantine "/Applications/OSKL Code.app"
```

With Homebrew instead:

```
brew tap oussama-krittel/oskl-code https://github.com/oussama-krittel/oskl-code
brew install --cask oskl-code
```

### Windows

Windows 10 or 11, 64-bit. [Git for Windows](https://git-scm.com/download/win) is needed for Git.

1. Download [OSKL-Code-Windows-x64.zip](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-Windows-x64.zip) and extract it.
2. Double-click `install.cmd` in the folder. It installs the app for you alone (no administrator needed), with an entry in the Start menu and the `oskl` command.
3. If Windows says it doesn't know the app (it isn't signed yet), click **More info**, then **Run anyway**.

### Linux

A desktop with Wayland or X11, on Ubuntu 22.04, Debian 12 or Fedora 36 and newer, or Arch.

1. Download [OSKL-Code-Linux-x64.tar.gz](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-Linux-x64.tar.gz) for Intel or AMD, or [OSKL-Code-Linux-arm64.tar.gz](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-Linux-arm64.tar.gz) for ARM (`uname -m` says `x86_64` or `aarch64`).
2. Extract it and run the installer. It installs the app for you alone, with an entry in your desktop's menu and the `oskl` command:

```
tar -xzf OSKL-Code-Linux-*.tar.gz
./oskl-code/install.sh
```

If your system is missing a library the app needs (`libxkbcommon-x11`, which most desktops have), the installer shows the command that adds it.

`install.cmd -Remove` on Windows and `./oskl-code/install.sh --remove` on Linux take it away again.

### Updates

Once installed, the app tells you when a new version is out and installs it when you click Update: see [Updates](settings.html#updates).

## Keys on Windows and Linux

These pages show the macOS keys. On Windows and Linux the app shows its own everywhere (menus, tooltips, Settings › Shortcuts); they follow from these like this:

| macOS | Windows and Linux |
|---|---|
| ⌘ (⌘P, ⌘⇧F) | Ctrl (Ctrl+P, Ctrl+Shift+F) |
| ⌃ or ⌥ (⌃⇧G, ⌥↑) | Alt (Alt+Shift+G, Alt+↑) |
| ⌥← ⌥→, a word at a time | Ctrl+← Ctrl+→ |
| ⌘← ⌘→, the line's ends | Home, End |
| ⌘ and a letter in a terminal (⌘C, ⌘T) | Ctrl+Shift and the letter (plain Ctrl+C goes to the program) |

## First five minutes

- **Open a folder:** ⌘O, pick one on the welcome screen, or drop one on the app's Dock icon. ⌘⇧N opens another project in a new window, ⌘\` switches between them.
- **From a terminal:** `oskl` opens the folder you're in. On a Mac, [add the command first](settings.html#from-a-terminal).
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
| [Notes, diagrams and docs](notes.html) | To-dos, daily pages, diagrams, pictures and videos, and the project's own documents |
| [Docker](docker.html) | Containers, Compose projects, images, volumes and networks, with a live dashboard |
| [Settings and commands](settings.html) | Settings, the command line, updates |
| [Sync your devices](sync.html) | The same settings and notes on every device, through your own private repository |
| [Shortcuts](shortcuts.html) | Every shortcut |
