<p align="center">
  <img src="packaging/wordmark.png" alt="OSKL Code" width="420">
</p>

<p align="center">
  <b>A fast, light code editor for macOS.</b><br>
  Native, drawn by the GPU: about 130 MB of memory with a project open, and it opens instantly. No Electron.
</p>

<p align="center">
  <a href="https://github.com/oussama-krittel/oskl-code/releases/latest"><img src="https://img.shields.io/github/v/release/oussama-krittel/oskl-code?label=release" alt="Latest release"></a>
  <a href="https://github.com/oussama-krittel/oskl-code/releases"><img src="https://img.shields.io/github/downloads/oussama-krittel/oskl-code/total" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/macOS-13%2B-black?logo=apple" alt="macOS 13+">
  <img src="https://img.shields.io/badge/built%20with-Rust-dea584?logo=rust" alt="Built with Rust">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/oussama-krittel/oskl-code" alt="MIT license"></a>
</p>

<p align="center">
  <a href="https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.dmg"><b>⬇ Download for macOS</b></a>
  &nbsp;·&nbsp; <a href="https://oussama-krittel.github.io/oskl-code/"><b>Docs</b></a>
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
| Download | ~80 MB, Apple Silicon and Intel | 300+ MB |

One native process written in Rust, drawn on the GPU with GPUI (the framework behind Zed). Big repositories and many splits stay smooth.

## What's built in

- **An editor that feels like VS Code:** its keys and layout, splits for files and terminals, formatting on save with your project's tools.
- **Git:** commit, stage parts of files, the graph, blame, editable diffs, a merge editor, rebase, bisect, undo, several repositories at once.
- **Pull requests:** review, comment and merge GitHub pull requests without leaving the app.
- **Databases:** PostgreSQL, MySQL, SQLite, SQL Server, MongoDB, Redis and RabbitMQ.
- **An API client:** HTTP, WebSocket and gRPC, with collections kept as Bruno files in your project.
- **Notes:** to-dos, daily pages and simple diagrams together on one page, per project or for everywhere.
- **Documents:** Word, PowerPoint, Excel, PDF and pictures open in the app, full screen too.
- **A real terminal**, in any split.

**How to use all of it: [the docs](https://oussama-krittel.github.io/oskl-code/).**

## Install

macOS 13 or later, Apple Silicon or Intel.

1. Download [OSKL-Code-macOS.dmg](https://github.com/oussama-krittel/oskl-code/releases/latest/download/OSKL-Code-macOS.dmg).
2. Open it and drag **OSKL Code** to Applications.
3. The first time, macOS asks before opening it (it isn't notarized by Apple yet): open it once, then click **Open Anyway** in **System Settings › Privacy & Security**.

Or with Homebrew:

```bash
brew tap oussama-krittel/oskl-code https://github.com/oussama-krittel/oskl-code
brew install --cask oskl-code
```

The app tells you when a new version is out and installs it when you click **Update**.

### Build from source

With Rust and Xcode Command Line Tools installed:

```bash
git clone https://github.com/oussama-krittel/oskl-code.git
cd oskl-code
./packaging/build-app.sh      # builds OSKL Code.app and installs it in /Applications
```

## Contributing

Issues and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to build, test, find your way in the code and update the docs.

## License

[MIT](LICENSE) © 2026 Oussama Krittel
