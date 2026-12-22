title: Pull requests
order: 9
summary: List, review, comment on and merge GitHub pull requests.

# Pull requests

Reviews GitHub pull requests through GitHub's own `gh` tool and its sign-in. Install it with `brew install gh`, then `gh auth login`.

![A merged pull request open in the editor, with the list on the left](img/pull-request.png)

## The list

The Pull requests view lists them with their checks (✓ ✗ •). Filter Open, Merged, Closed or All, by whose they are (yours, to review, everyone's), and search them. The current branch's pull request is a chip in the Git tab's toolbar.

## Reviewing

Click one to review it in its own tab: Conversation (the description and comments as Markdown, with Mermaid diagrams), Commits, and Files changed.

- The sidebar becomes its files as a tree, like GitHub's, with a filter. Picking a commit narrows the tree to what it changed.
- **Since your last review** shows only what changed after you last looked. **Mark reviewed** checks a file off; the checks are kept.
- The review box comments, comments on the line selected in a diff, approves or requests changes. A line comment can be a **suggestion** the author applies with one click; **saved replies** insert text you use often.
- Reviewers, assignees and labels on the side; re-run failed checks; turn on auto-merge.
- Check Out, Open on GitHub, and Merge (merge commit, squash or rebase, after asking).

## Opening one

The + in Pull requests opens a form for a pull request from the current branch: its title and description (with a preview), and what it would change. It offers to push a branch that isn't on GitHub yet.
