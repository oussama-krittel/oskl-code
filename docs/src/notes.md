title: Notes, diagrams and docs
order: 11.5
summary: To-dos, pages, diagrams, pictures and videos beside your code, and the project's own documents.

# Notes, diagrams and docs

⌥⌘6, or the page icon in the icon bar. Text, to-dos, pictures, videos and diagrams go together on one page, and what you type looks the way it will read. The **Docs** tab beside them has the [project's documents](#the-projects-documents).

![A note with a list of priorities, to-dos and a diagram on one page](img/notes.png)

## Start one

- **Today** (or `:today`) opens the page for the day. The arrows beside its date go to the day before and after.
- **Calendar** shows a month at a time: a day with a dot has something written on it. Click a day to open its page, the arrows for another month, or **Calendar** itself to fold it away.
- **+** (or `:note`) makes a new note: type its name, press Enter, write.
- The folder button makes a folder. What's new goes in the folder you've selected, or beside the note you've selected; click under the list to select nothing. Drag notes into it; right-click for a new note in it, rename and delete (to the Trash).

The switch at the top chooses whose notes you see: **Everywhere**, the ones that follow you in every project, or the **project's** own. With several folders in the workspace it's a list to open, with each one's name. The box under them searches names and text.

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
| `/` | A list of all of these, with diagrams, pictures and videos |
| `[[` | A link to another note, or to a file of the project |

- ⌘B is bold, ⌘I italic, ⇧⌘X struck through, ⇧⌘H highlighted, ⌘E code and ⌘U a link. Typing `**bold**` works too.
- Tab puts a to-do under the one above it, ⇧Tab brings it back. ⌥↑ and ⌥↓, or the handle on the left, move a line up or down: the order is the priority.
- The bar shows how many to-dos are done, and so does each note in the list.
- Paste a list, whatever its signs (`1.`, `•`, `-`, `☐`), and it's a list here too. From a web page, a chat, Word or Google Docs, bold, italic, links, headings, quotes and code come along.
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

## Mermaid

**Mermaid** in the bar, or `/mermaid`, makes a diagram from its text. Start from an example (flowchart, sequence, states, tables, classes, a plan, a mind map, a pie) or type your own: it's drawn under the text as you go. A mistake says what's wrong and the last good drawing stays.

- Esc, or a click elsewhere, leaves only the drawing. Click it to change its text.
- Paste Mermaid text from a page or a chat and it's a diagram right away.
- With the pointer on it: copy its text, copy or save it as a picture, or open it in a tab to zoom and move around.

## Pictures and videos

Paste or drop them on the page, or pick them with the picture button. Double-click a picture to open it in a tab; right-click for more.

- **Videos** play in the note on a Mac (.mov, .mp4, .m4v), with their sound; the others, and other systems, open them in their own player.
- **They're kept small.** A big or raw picture is saved no larger than a screen shows, photos as JPEG; the file you took it from isn't touched. The same picture twice is one file. **Make it smaller**, in a video's menu, converts it to a newer format.
- **They go when nothing shows them.** A picture you took off its note goes to the Trash when the note closes.
- Copy part of a note to another and its pictures come along.

## Where they're kept

Notes are ordinary Markdown files in `~/.config/oskl/notes`, saved as you type. A project's notes are kept there too, outside the project's folder, so they never end up in a commit. If another program changes a note while you're writing in it, both versions are kept.

They can be the same on all your devices: see [Sync your devices](sync.html). Videos stay on the device they were added on.

[Pin](layout.html#pinned-spaces) Notes to give them a space of their own.

## The project's documents

**Docs**, beside Notes, is the explorer with only the project's documents in it: every `.md` file, in its folders, those of the repositories inside the project too. A click opens one as its page, whatever Settings say about Markdown, and it follows the file when something else changes it.

![The Docs tab, a document open as its page, and the list of a folder in its path](img/docs-tab.png)

The funnel says what's listed, for this project. Click kinds (Markdown, Word, PDF, sheets, pictures…) or type:

| Type | You get |
|---|---|
| `md`, `docx`, `adoc` | Files that end so |
| `docs/` | Everything in a folder |
| `docs/**/*.txt`, `CHANGELOG*` | A pattern: `*` in one folder, `**` through all of them |
| `/^guide-\d+/` | A regular expression, on the path |
| `!vendor/` | Never this |

The path over a document, and over any file, is clickable: a folder lists what it has, folders go deeper, a file opens. The button at the right shows the file in the explorer, and **Code** its text.
