title: Compare and diffs
order: 8
summary: Compare your work with a branch, read and edit diffs, blame.

# Compare and diffs

## Compare my changes

Everything since you branched off, committed or not, against any branch: the arrows in Changes (one per repository), or Compare in the Git tab.

![My changes compared with main: the files beside an editable diff](img/compare.png)

- The changed files are beside the diff of the one picked. A search box looks in file names and changed lines.
- Check off the files you've reviewed (V); the checks are kept.
- **How far up the commits to look:** the commits menu ticks the uncommitted changes and each commit. Ticking one takes it and all below it; unticking one leaves out it and all above it.
- With the uncommitted changes ticked, the diff can be **edited**: what you type goes to the file, saved like any other.
- In the file tree, ↑ ↓ go through files and folders. → opens a folder and goes in, ← closes the one you're on or in, and Enter does both.
- Two branches compare the same way: the arrows in Pull requests, then pick both sides.

## Diffs

- Side by side or inline (⌘K I), with the changed words highlighted. F7 and ⇧F7 go from change to change, and the header says which one you're at.
- **Only the changes:** the fold button shows three lines around each change and folds the rest. It switches every diff, and is remembered.
- **Ignore spaces:** `w` (⌘K S in an editable diff) treats lines that differ only in spaces as the same.
- **Unstaged changes are editable:** edit the right side and ⌘S saves. + stages the change at the cursor, or only the selected lines; the discard button puts it back (⌘Z undoes). In a staged diff, − unstages.

## Peek at a change

Click a change mark in the editor's gutter: the old lines and the new ones, with Stage, Revert (⌘Z undoes) and Open diff. Esc closes it.

## Blame

The current line's author shows inline; ⌥⌘B shows a blame column, and `b` does in diffs. Click an entry to open its commit.
