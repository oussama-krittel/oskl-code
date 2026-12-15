# Contributing to OSKL Code

Thanks for taking a look. OSKL Code is a small project and every fix, bug report or idea helps.

## Where to start

- Issues labelled [good first issue](https://github.com/oussama-krittel/oskl-code/labels/good%20first%20issue) are small and point at the file to change. Leave a comment if you pick one up so nobody does the same work twice.
- Found a bug? Open an issue with your macOS version, what you did, and what happened. A screenshot or a short recording helps a lot.
- Want to add something bigger? Open an issue first and describe it, so we can agree on the approach before you spend time on it.

## Building

You need a Mac (macOS 13 or later), Xcode Command Line Tools and Rust. `rust-toolchain.toml` pins the Rust version, so rustup picks the right one for you.

```bash
git clone https://github.com/oussama-krittel/oskl-code.git
cd oskl-code
cargo run -- .        # debug build, opens this repo in the editor
cargo test            # unit and UI tests
```

The first build takes a few minutes. The [Development](README.md#development) section of the README has a map of the source files.

## Pull requests

- Keep each pull request to one change. Small ones get reviewed faster.
- Run `cargo test` before you push.
- Match the style of the code around your change. The project isn't run through `cargo fmt`, so please don't reformat whole files.
- If you change how something looks, add a screenshot to the pull request.
- If you change a shortcut, a command or a setting, update the README too.
- Add a test when the change is easy to test. Most modules have a `#[cfg(test)]` section at the bottom you can copy from.

## Questions

Open an issue and ask. There are no silly questions here.

By contributing you agree that your work is released under the [MIT license](LICENSE).
