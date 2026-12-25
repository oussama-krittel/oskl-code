title: Files and search
order: 3
summary: The explorer, finding files and symbols, search and replace, and previews.

# Files and search

## Explorer

⇧⌘E. It works like VS Code's:

- A single click previews a file and keeps the keyboard in the explorer; a double click or Enter opens it to edit.
- ⌘-click adds a file or folder to the selection or takes it out, ⇧-click (or ⇧↑ and ⇧↓) selects a range, ⌘A selects everything shown and Esc goes back to one. Delete, cut, copy, paste, duplicate, open, copy path and dragging then act on all of them, and right-click has a menu for them (two files: **Compare Selected**).
- Drag files and folders onto a folder to move them there, after asking; hold ⌥ to copy. Dragged into a split, files open there.
- Right-click for New File, New Folder, Rename (F2), Delete (⌘⌫, to the Trash after asking), Cut, Copy, Paste, Duplicate, Copy Path, Reveal in Finder (Show in File Explorer on Windows, Show in File Manager on Linux) and Open in Terminal.
- Files are coloured by their Git status; ignored files are dimmed.
- **Add Folder to Workspace** (right-click, or `:add-folder`) adds another root folder, remembered with the project.
- **Compare:** Select for Compare, then Compare with Selected. `:compare-clipboard` compares the file, or its selection, with the clipboard.
- **Open in Default App** (⌥⌘O) opens a file with the app your system uses for it.

![The explorer with two files side by side](img/files.png)

## Find a file

⌘P, then a few letters of its name. `app.ts:42` goes to line 42. ⌘⇧N opens another project; ⌘⇧T reopens the file closed last.

## Symbols and outline

⌘⇧O (or `@` first in ⌘P) lists the functions, classes and types of the file to jump to. For CSS, HTML, YAML, TOML and JSON: selectors, elements with an id, headings and keys. The breadcrumb above the file shows where the cursor is, and each folder in it opens the list of what it has, to go to another file. The **Outline** tab of the sidebar lists the same, or a page's headings.

## Search and replace

⌘⇧F searches every file; selected text is the query. ⌥⌘C matches case, ⌥⌘W whole words, ⌥⌘R a regex. The … adds files to include or leave out (`*.ts`, `src/**`, `dist`).

- ↓ from the search box goes into the results; j and k move, Enter opens.
- x or ⌫ dismisses a result or a whole file, so it won't be replaced.
- r replaces one result or one file; Enter in the replace box replaces all.

In a file, ⌘F finds and ⌥⌘F replaces. With several lines selected, the search stays inside them (⌥⌘S).

## Previews

- **Pictures** (PNG, JPEG, GIF, WebP and more) open as pictures with their size; a click switches the background between dark and light.
- **Markdown and SVG:** ⇧⌘V shows the page in place, ⌃⌘V beside the text, following as you type. A page's headings are listed beside it, with the one you're reading marked; a click goes there. When there's no room, a small button at the top opens them over the page, until you click.
- **PDF** pages, with their text selectable.
- **Word** (.docx) shows as real pages: fonts, tables, pictures, headers, footers and page numbers. Its headings are listed the same way as a Markdown page's.
- **PowerPoint** (.pptx) shows its slides, with their shapes, charts, tables and pictures. **One at a time** fits a slide to the split; the arrow keys go through them.
- **Excel** (.xlsx, and the older .xls) shows a table per sheet, big files included; **CSV** a table.
- **Full screen:** ⌘Enter, `:present` or the button in the split's bar shows a document, a sheet, slides or a picture on the whole screen. It opens at the page you were on, each page as high as the screen; the arrows turn pages, and Esc comes back with the zoom you had.
- **`.env` files** show their values as dots except on the cursor's line, here and in diffs and search results, so sharing your screen is safe.
