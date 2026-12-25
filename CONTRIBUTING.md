# Contributing to OSKL Code

Thanks for taking a look. OSKL Code is a small project and every fix, bug report or idea helps.

## Where to start

- Issues labelled [good first issue](https://github.com/oussama-krittel/oskl-code/labels/good%20first%20issue) are small and point at the file to change. Leave a comment if you pick one up so nobody does the same work twice.
- Found a bug? Open an issue with your system and its version, what you did, and what happened. A screenshot or a short recording helps a lot.
- Want to add something bigger? Open an issue first and describe it, so we can agree on the approach before you spend time on it.

## Building

You need Rust, and:

- **macOS** 13 or later: Xcode Command Line Tools.
- **Linux:** the packages in [`.github/actions/linux/action.yml`](.github/actions/linux/action.yml).
- **Windows:** Visual Studio's C++ build tools with the Windows SDK, and Git for Windows (the tests use its `sh`, and expect `git config --global core.autocrlf false`).

`rust-toolchain.toml` pins the Rust version, so rustup picks the right one for you.

```bash
git clone https://github.com/oussama-krittel/oskl-code.git
cd oskl-code
./dev                 # builds the app and its tests, runs the tests, installs the app on this machine
```

(On Windows, in Git Bash.) The first build takes several minutes; after that, only what changed is built again. `./dev --no-install` leaves your installed app alone, `./dev test docker` runs only the tests with "docker" in their name, and `cargo run -- .` opens this repo in a debug build.

That's all you need, also before a push (then `./dev --all`, for every test): your own machine. The other systems are for releases. Before one, `./dev everywhere` runs the tests and the app on every system your machine can reach: on a Mac also Intel (through Rosetta), Linux in Docker, and a Windows you point it to. (GitHub then starts the release's own Linux download on Ubuntu, Debian, Fedora and Arch: `packaging/linux/try.sh`.) It ends with what passed and what couldn't be tried. No GitHub workflow runs the tests. AI agents follow the same rules, in [AGENTS.md](AGENTS.md).

What a system does its own way is in `src/system.rs` and the files named after a system beside it (`_windows`, `_mac`, `_other`).

## Pull requests

- Keep each pull request to one change. Small ones get reviewed faster.
- Run `./dev --all` before you push.
- Match the style of the code around your change. The project isn't run through `cargo fmt`, so please don't reformat whole files.
- If you change how something looks, add a screenshot to the pull request.
- If you change what a feature does, a shortcut, a command or a setting, update its page in the docs (below).
- Add a test when the change is easy to test. Most modules have a `#[cfg(test)]` section at the bottom you can copy from.

## Finding your way in the code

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
| `dev`, `packaging/everywhere.sh` | Build, test and install here; test on every system before a release |
| `packaging/build-app.sh`, `packaging/linux/`, `packaging/windows/` | The `.app`, and the downloads for Linux and Windows |
| `packaging/render-icon.sh` | Draws the icon again after a change to `packaging/logo-art.svg` |
| `packaging/release.sh`, `.github/workflows/release.yml`, `Casks/oskl-code.rb` | Releases, and the Homebrew cask |

**Releasing:** set `version` in `Cargo.toml`, rebuild the docs (they show the version), and commit that titled `OSKL Code X.Y.Z`, with what changed as its description. Then `packaging/release.sh start` pushes it to a branch named `release`, where the Release workflow builds Linux (x64, arm64) and Windows (x64), tries each download, and puts them in a draft release nobody sees. Meanwhile it tests on every system here. If nothing failed the commit goes to `main`; if something did, GitHub's build is stopped: fix it and start again. On a Mac, `packaging/release.sh finish notes.md` builds the Mac app for both kinds of Mac, waits for GitHub's files, checks every one and completes the draft; `packaging/release.sh publish` makes it public. The download links, Homebrew and the app's own update check always take the newest release. Without a Mac at hand, start the workflow from the Actions tab with "mac".

GPUI compiles its Metal shaders when the app starts (the `runtime_shaders` feature), so you don't need to download the Metal toolchain. To precompile them instead, run `xcodebuild -downloadComponent MetalToolchain` and remove that feature in `Cargo.toml`.

## The docs

The docs site ([oussama-krittel.github.io/oskl-code](https://oussama-krittel.github.io/oskl-code/)) is built from the Markdown pages in `docs/src/`, one per area of the app. After editing one:

```bash
python3 docs/build.py      # writes docs/*.html and the search index, nothing to install
```

Commit the `.md` and the generated `.html` together; GitHub Pages serves `docs/` as it is. The shortcuts page comes from the app's own list: `OSKL_DOCS=1 cargo test write_shortcuts_for_the_docs`, then build. Pictures go in `docs/img/`, taken from a demo project, never a real one.

## Release notes

Short, for people who use the app: what it does, then the 3 to 5 changes they'll notice, one line each, and a link to the docs for the rest. No file names or internals.

## Questions

Open an issue and ask. There are no silly questions here.

By contributing you agree that your work is released under the [MIT license](LICENSE).
