title: Notes and diagrams
order: 11.5
summary: To-dos, pages and simple diagrams beside your code, per project or for everywhere.

# Notes and diagrams

⌥⌘6, or the page icon in the icon bar. Text, to-dos, pictures and diagrams go together on one page, and what you type looks the way it will read.

![A note with a list of priorities, to-dos and a diagram on one page](img/notes.png)

## Start one

- **Today** (or `:today`) opens the page for the day. The arrows beside its date go to the day before and after.
- **Calendar** shows a month at a time: a day with a dot has something written on it. Click a day to open its page, the arrows for another month, or **Calendar** itself to fold it away.
- **+** (or `:note`) makes a new note: type its name, press Enter, write.
- The folder button makes a folder. What's new goes in the folder you've selected, or beside the note you've selected; click under the list to select nothing. Drag notes into it; right-click for a new note in it, rename and delete (to the Trash).

The tabs at the top choose whose notes you see: **Everywhere**, the ones that follow you in every project, or the **project's** own. The box under them searches names and text.

## Write

Everything has a button in the bar above the page, or type:

| Type | You get |
|---|---|
| `[]` and a space | A to-do. Click its box to tick it |
| `1.` and a space | A numbered list, for what comes first |
| `-` and a space | A bullet |
| `#`, `##` or `###` and a space | A heading |
| `>` and a space | A quote |
| ```` ``` ```` | Code, in colour |
| `/` | A list of all of these, with diagrams and pictures |
| `[[` | A link to another note, or to a file of the project |

- ⌘B is bold, ⌘I italic, ⇧⌘X struck through, ⇧⌘H highlighted, ⌘E code and ⌘U a link. Typing `**bold**` works too.
- Tab puts a to-do under the one above it, ⇧Tab brings it back. ⌥↑ and ⌥↓, or the handle on the left, move a line up or down: the order is the priority.
- The bar shows how many to-dos are done, and so does each note in the list.
- Paste a list, whatever its signs (`1.`, `•`, `-`, `☐`), and it's a list here too. From a web page, a chat, Word or Google Docs, bold, italic, links, headings, quotes and code come along.
- Paste or drop pictures onto the page.
- ⌘-click a link to open it. Rename a note and the links to it follow.
- The bookmark at the top right (⇧⌘B) keeps a note at the top of the list.

## Diagrams

**Diagram** in the bar puts one on the page. Click it for its tools; click away and only the drawing is left.

- Click a shape to add it, and type what it says. A double click on an empty place adds one there.
- **Tab** adds the next shape, joined with an arrow. Or pull an arrow from the dot on a shape's side: onto another shape to join them, onto nothing to make a new one there.
- Arrows stay attached when shapes move. Double-click an arrow to write on it.
- Drag a box around several to pick them: the ones wholly inside it get a frame. Then move, colour, double (⌘D) or delete them together. The arrow keys nudge.
- ⌘C and ⌘V copy shapes, with their arrows, within a diagram and between notes. In other apps the same copy pastes as a picture.
- The buttons at the right of the diagram's tools copy or save all of it as a picture.

## Where they're kept

Notes are ordinary Markdown files in `~/.config/oskl/notes`, saved as you type. A project's notes are kept there too, outside the project's folder, so they never end up in a commit. If another program changes a note while you're writing in it, both versions are kept.

They can be the same on all your devices: see [Sync your devices](sync.html).

[Pin](layout.html#pinned-spaces) Notes to give them a space of their own.
