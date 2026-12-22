title: Source Control
order: 6
summary: Staging, committing, several repositories, merge conflicts and the secrets check.

# Source Control

⌃⇧G. Your changes, the commit box, the repository's branches and the graph, in one sidebar.

![Two repositories as cards in Changes, and an editable diff](img/source-control.png)

## Changes

- Changes are grouped by folder; stage, unstage or discard each on hover or from the keyboard. Discard asks first.
- ⌘-click or ⇧-click several files to stage, stash or discard them together. A file's right-click menu stashes it alone or adds it to `.gitignore`.
- A file's diff opens with a click; an unstaged one can be edited there (see [Compare and diffs](compare.html)).

## Committing

- Write a message and press ⌘Enter. Amend is in the commit box; a `commit.template` fills an empty box.
- `@` at the start of a line suggests co-authors. **Skip hooks** for one commit is under the button's arrow.
- Committing straight to the main branch of a repository with a remote asks first, and can make a branch for it.
- **Secrets check:** committing asks first when an env file, or something shaped like an API key, token or private key, is staged. Enter cancels.

## Several repositories

When your folder (or an added folder) holds more than one Git repository, the picker at the top of Source Control chooses which ones you see; Pull requests shows the same ones. With one repository, Source Control looks as usual. With several, each is a card in Changes with its own colour, commit box and menu (its `…`, or right-click its header); the header stays on top while you scroll its files.

- Click a name to see only that repository; **Select several** gives the list checkboxes.
- Repository and Graph show one repository at a time; the chip in their header switches it.

## Sections in tabs

Changes, Repository and Graph each open in a tab of their own for more room: the button at the end of their header, or drag the header to a split.

## Merge conflicts

Conflicted files open in a 3-way merge editor. A file with no conflict markers left is staged when you save. `:take ours|theirs <file>` resolves a whole file with one side. A merge, rebase or cherry-pick that stopped shows a banner: Continue, Skip this commit, or Abort.
