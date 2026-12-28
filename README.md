<p align="center">
  <img src="packaging/wordmark.png" alt="OSKL Code" width="420">
</p>

<p align="center">
  <b>A fast, light code editor for macOS, Windows and Linux.</b><br>
  Native, drawn by the GPU: about 130 MB of memory with a project open, and it opens instantly. No Electron.
</p>

<p align="center">
  <a href="https://github.com/oussama-krittel/oskl-code/releases/latest"><img src="https://img.shields.io/github/v/release/oussama-krittel/oskl-code?label=release" alt="Latest release"></a>
  <a href="https://github.com/oussama-krittel/oskl-code/releases"><img src="https://img.shields.io/github/downloads/oussama-krittel/oskl-code/total" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-black" alt="macOS, Windows and Linux">
  <img src="https://img.shields.io/badge/built%20with-Rust-dea584?logo=rust" alt="Built with Rust">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/oussama-krittel/oskl-code" alt="MIT license"></a>
</p>

<p align="center">
  <b>⬇ Download</b><br>
  <b>macOS</b> <a href="https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.dmg">.dmg</a>, <a href="https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.zip">.zip</a>
  &nbsp;·&nbsp; <b>Windows</b> <a href="https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-Windows-x64.zip">x64</a>
  &nbsp;·&nbsp; <b>Linux</b> <a href="https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-Linux-x64.tar.gz">x64</a>, <a href="https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-Linux-arm64.tar.gz">arm64</a>
</p>

<p align="center">
  <a href="https://oussama-krittel.github.io/oskl-code/"><b>Docs</b></a>
  &nbsp;·&nbsp; <a href="#install">Install</a>
</p>

<p align="center">
  <img src="docs/img/layout-title-bar.png" alt="OSKL Code with its views as tabs in the title bar, three repositories in Source Control and two files side by side" width="900">
</p>

## Why it's fast and light

| | OSKL Code | Typical Electron editor |
|---|---|---|
| Memory with a project open | ~130 MB | 500 MB – 1.5 GB |
| Startup | instant | seconds |
| Download | 50 to 90 MB | 300+ MB |

One native process written in Rust, drawn on the GPU with GPUI (the framework behind Zed). Big repositories and many splits stay smooth.

## What's built in

- **An editor that feels like VS Code:** its keys and layout, splits for files and terminals, formatting on save with your project's tools.
- **Git:** commit, stage parts of files, the graph, blame, editable diffs, a merge editor, rebase, bisect, undo, several repositories at once.
- **Pull requests:** review, comment and merge GitHub pull requests without leaving the app.
- **Databases:** PostgreSQL, MySQL, SQLite, SQL Server, MongoDB, Redis and RabbitMQ.
- **An API client:** HTTP, WebSocket and gRPC, with collections kept as Bruno files in your project.
- **Notes:** to-dos, daily pages and simple diagrams together on one page, per project or for everywhere.
- **Docker:** a live dashboard, Compose projects with all their logs together, images, volumes, networks, files inside containers, and a clean-up. Docker Desktop, Colima, OrbStack or any other.
- **Sync:** settings, shortcuts, notes, connections and API collections the same on every device, through a private repository of yours. Passwords never leave the device.
- **Documents:** Word, PowerPoint, Excel, PDF and pictures open in the app, full screen too.
- **A real terminal**, in any split.

**How to use all of it: [the docs](https://oussama-krittel.github.io/oskl-code/).**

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
3. The first time, macOS asks before opening it (it isn't notarized by Apple yet): open it once, then click **Open Anyway** in **System Settings › Privacy & Security**.

Or with Homebrew:

```bash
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

```bash
tar -xzf OSKL-Code-Linux-*.tar.gz
./oskl-code/install.sh
```

If your system is missing a library the app needs (`libxkbcommon-x11`, which most desktops have), the installer shows the command that adds it.

`install.cmd -Remove` on Windows and `./oskl-code/install.sh --remove` on Linux take it away again.

### Open it from the terminal

```bash
oskl                # the folder you're in
oskl ~/code/shop    # another folder, or a file
```

The installers on Windows and Linux add this command. On a Mac, add it once, then open a new terminal:

```bash
echo 'oskl() { open -a "OSKL Code" "${@:-.}"; }' >> ~/.zshrc
```

Without it, `open -a "OSKL Code" .` does the same.

### Updates

The app tells you when a new version is out and installs it when you click **Update**.

### Build from source

With Rust and your system's build tools ([what each system needs](CONTRIBUTING.md#building)):

```bash
git clone https://github.com/oussama-krittel/oskl-code.git
cd oskl-code
```

- **macOS:** `./packaging/build-app.sh` builds the app and installs it in Applications.
- **Windows:** `./packaging/windows/build.ps1` makes the `.zip`, in `target\windows`.
- **Linux:** `./packaging/linux/build.sh` makes the `.tar.gz`, in `target/linux`.

## Contributing

Issues and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to build, test, find your way in the code and update the docs.

## License

[MIT](LICENSE) © 2026 Oussama Krittel
