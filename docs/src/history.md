title: Git history
order: 7
summary: The graph, the Git tab, branches, tags, rebase, bisect, undo and more.

# Git history

## The graph

The sidebar's Graph shows branches, remotes and tags; filter which branches it shows. Fetch, pull and push are its buttons. The magnifier (or `:find <text>`) finds commits on any branch by message, author or hash. History search also takes `text:` (commits that added or removed a text), `regex:` and `path:`.

Click a commit to see its files: a file shows its diff beside them, on the same page. Right-click a commit to:

- check it out, branch from it, or tag it;
- cherry-pick it (with or without committing) or revert it;
- reset the current branch there: keep the changes staged, keep them unstaged, or discard them (that asks first);
- start an **interactive rebase** from it: pick, reword, squash, fix up, drop or move each commit;
- save it as a `.patch`, compare it with HEAD, or mark it and compare it with another commit.

![A side-by-side diff next to Source Control and the commit graph](img/git.png)

## The Git tab

`:repo`, ⌥⌘3, or the ⤢ on the Repository section: a full Git client in the editor area.

![The Git tab: branches, the history and a commit's details](img/git-tab.png)

- **Toolbar:** fetch, pull and push (with how many commits each would bring), stash, pop, new branch, All branches, apply a patch, search.
- **Left:** branches, remotes, tags, stashes, worktrees and submodules. **Middle:** the history as a table. **Bottom:** the picked commit's details and files.
- **Local changes**, the first row when there are any: stage, unstage or discard each file, edit unstaged ones in their diff, and commit.
- While the tab is open it fetches quietly every 10 minutes.

## Branches, remotes and tags

The Repository section (and the Git tab's left side). Right-click a row, or use its `…`; double-click for the usual action; + on a group adds to it.

- **Branches:** checkout, pull, push, merge (normal, always a merge commit, or squash), rebase, compare, set or stop the upstream, rename, delete. Each shows how far ahead and behind it is.
- **Remotes:** fetch, prune, add, rename, change the URL, remove.
- **Tags:** create (a message makes it annotated), push, delete here or on the remote too.
- **Stashes:** stash with a message (or only what's staged), apply, pop, branch from one, drop. When local changes block a branch switch, **Stash, Switch and Re-apply** carries them along.
- **Worktrees and submodules**, **LFS** (with `git-lfs` installed) and **Git Flow** (`:flow`).
- **Clean up branches** deletes the merged ones and those whose upstream is gone. **Reflog** lists where HEAD has been.
- **Stacked branches** sit under the one they're built on; right-click to restack them after it changes.

## Drag in the history

A commit onto an older one squashes it in (⌥ fixes it up). A branch's label onto another merges it there (⌥ rebases). A commit onto a label cherry-picks it there. Each asks first.

## Split a commit

Open a commit's file in its own tab, select lines, right-click: move them to a new commit, or take them out of it.

## Bisect

Right-click a commit, **Start bisect: this is bad**, then mark commits Good, Bad or Skip until it names the first bad one. **Run test** does it with a command.

## Undo

The toast, or `:undo-git`, takes back the last commit, amend, cherry-pick, revert, merge, pull, rebase, reset, discard, stash, pop or branch delete. It never drops newer commits: if the branch moved on, it stops.

## More

- **File history:** `:history`, the clock in a diff, or File History in the explorer: the commits that changed a file, following renames.
- **Patches:** `:patch-save <commit> [folder]` and `:patch-apply <file>`.
- **Signing:** `:sign on|off` signs commits and tags in this repository, as Git is set up.
- **GitHub links** in the menus of commits, branches and diffs, and `:link`, `:github`. Blame skips the commits in `.git-blame-ignore-revs`.
