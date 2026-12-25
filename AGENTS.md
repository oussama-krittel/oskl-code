# Working on OSKL Code with an AI agent

These rules are for agents (Claude Code, Codex, Cursor and others), and they're good habits for people too. How the code is laid out, how the docs are built and how to send a change are in [CONTRIBUTING.md](CONTRIBUTING.md).

## While a change is being tried: this machine only

```bash
./dev                 # builds the app and the tests, runs the tests, installs the app here
./dev --no-install    # the same without installing
./dev --all           # every test (without it, Git's slow ones are left out when the change can't touch them)
./dev test docker     # only the tests with "docker" in their name
```

- Build, test and install **only for the machine you're on**. No other system, no virtual machine, no container, no push, no GitHub workflow. The person will try the change and may ask for another one: everything built for other systems would be thrown away.
- Install the app so they can try it. If you're not allowed to install, use `--no-install` and say so.
- Say what you ran and what it said. If a test fails, say which, with its message.

## When you're asked to push: every test, still this machine only

```bash
./dev --all
```

If a test fails, fix it and run it again; push only when all of them pass, and only what was asked for. A push that changes nothing but the docs needs no tests. A push builds and tests nothing on GitHub: the docs site updates by itself, and that's all.

## When you're asked for a release: every system, while GitHub builds

```bash
packaging/release.sh start      # GitHub builds, not public, while every system is tested here
```

It pushes the release's commit to a branch named `release`, which GitHub builds into a draft nobody sees, and runs `./dev everywhere` meanwhile: the tests and the app, for real, on each system this machine can reach (on a Mac: Apple Silicon, Intel through Rosetta, Linux in containers, Windows over ssh). It ends with what passed, what failed and what couldn't be tried.

1. If anything fails, GitHub is stopped and `main` stays as it was: fix it and start again.
2. Tell the person what couldn't be tried, in plain words. Don't call it tested.
3. The rest is in [CONTRIBUTING.md](CONTRIBUTING.md). Publish only when asked to.

## Always

- **Nothing private goes in the repository:** no real project, company or customer names, no paths of someone's computer, no keys. Tests, pictures and examples use made-up ones (a bookshop, "Sam Lee").
- **Leave the person's own settings alone.** They're in `~/.config/oskl`. Tests have their own, and to try the app by hand start it with another `HOME`.
- **No warnings** in a build.
- A change in what people see changes its page in `docs/src/` too, and comes with a test when it can be tested.
- The app stays light: nothing runs, and nothing is kept in memory, for a feature that isn't being used.
