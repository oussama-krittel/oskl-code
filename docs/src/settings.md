title: Settings and commands
order: 12
summary: Settings, the command line, and updates.

# Settings and commands

## Settings

⌘, opens Settings in the sidebar: theme, zoom, layout, sidebar side, editor, Markdown, updates and shortcuts. Many settings are also in the status bar (Format, Wrap, Minimap, Auto Save) and on the command line.

They're kept in `~/.config/oskl/settings` (in your user folder, on Windows too) as plain `key = value` lines: `sidebar`, `nav`, `spaces`, `theme`, `ui_zoom`, `font_size`, `autosave`, `formatonsave`, `blame`, `wrap`, `minimap`, `stickyscroll`, `mdopen`, `updates`. Each project's layout (splits, open files, terminals, database and API tabs, added folders, spaces, the repositories picked) is saved and comes back when you open it.

To have the same settings on all your devices, see [Sync your devices](sync.html).

## Shortcuts

**Settings › Shortcuts** (⌘K ⌘S) lists every shortcut, searchable. Click one to change it; pause after ⌘K to see what can follow. The [shortcuts page](shortcuts.html) has the full list.

### Shortcuts as a file

**Export…** saves every command with its keys, what it does and where it works as a JSON file. Edit it by hand, or give it to an AI assistant and ask for the keys you want: the file explains its own format and lists the keys your system keeps for itself.

**Import…** reads the file back and shows what would change before anything does: each command with its old and new keys, and what can't be used and why (a key that's already taken, a name it doesn't know). Only the commands in the file change, so a short file with three of them is fine:

```json
{ "shortcuts": [{ "command": "editor::FindUsages", "keys": "cmd-shift-u" }] }
```

After an import, **Undo import** puts the shortcuts from before it back.

## The command line

⌘⇧P or ⌘;. Type a command; Tab completes paths and branches.

| Command | What it does |
|---|---|
| `w`, `q`, `e <file>`, `new`, `mkdir`, `mv`, `cp`, `rm` | Files |
| `format`, `lint` | Your project's formatter or linter |
| `stage`, `unstage`, `discard`, `commit <msg>`, `push`, `pull`, `fetch`, `sync` | Git |
| `checkout <branch>`, `branch <name>`, `merge`, `rebase`, `stash`, `abort` | Branches |
| `git <anything>` | Any Git command, its output in the output panel (⌘J) |
| `!<command>` | A shell command in the project |
| `open <dir>`, `window <dir>`, `recent`, `add-folder <dir>` | Projects and workspaces |
| `theme`, `zen`, `pin`, `sticky`, `autosave`, `formatonsave`, `updates` | Settings |
| `today`, `note`, `notes` | Today's page, a new note, the list of notes |
| `docker` | [Docker](docker.html): containers, Compose projects, images, volumes |
| `present` | The document, slides or picture in front on the whole screen |
| `welcome` | Pick a theme and a layout, shown live |
| `syncnow` | [Sync](sync.html) with your other devices now |
| `update` | Look for a new version now |
| `keys` | The shortcuts |

## From a terminal

| Command | What it does |
|---|---|
| `oskl` | Opens the folder you're in |
| `oskl <folder>` | Opens it as a project. When a window has it already, on a Mac that window comes to the front |
| `oskl <file>` | Shows only that file: on a Mac as a tab in a window that's open (the one whose project it's in, else the one in front), otherwise in an empty window |

The installers on Windows and Linux add the `oskl` command. On a Mac, add it once, then open a new terminal:

```bash
echo 'oskl() { open -a "OSKL Code" "${@:-.}"; }' >> ~/.zshrc
```

Without it, `open -a "OSKL Code" .` opens the folder you're in, and any other path works in place of the dot.

On a Mac, opening a file or a folder from the Finder or on the Dock icon does the same.

## Updates

OSKL Code looks for a new version a little after it starts, then once a day. When one is out, **Update to …** shows at the end of the status bar. Click it for what's new and:

![The card of a new version, with what's new and Update, Later and Skip This Version](img/update.png)

- **Update:** downloads the new version, checks it against the checksum published with the release, puts it in place of the app, and opens it again with your windows as they were: every tab, split, space and pin, and new files you never saved. It asks first if a terminal is still running something, and waits until your changed files are saved.
- **Later** closes the card; the label stays.
- **Skip This Version** hides it until the next one.

**Check for Updates** in the app menu, `:update`, or **Check Now** in Settings › Updates looks right away. The bottom of Settings shows the version you have, and **Auto update** On or Off (`:updates off`), which stops the daily check.
