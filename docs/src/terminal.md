title: Splits and terminals
order: 5
summary: Tiling files and terminals, and the terminal itself.

# Splits and terminals

## Splits

Instead of one row of tabs, tile files and terminals the way tmux and iTerm do.

- ⌘\\ splits right, ⌘⇧\\ down. Drag the gap to resize.
- Each split keeps its own list of open files, numbered in its header: ⌘1 to ⌘9 shows one, ⌘E lists them, ⌘W closes the one shown, ⌘⇧W closes the split.
- ⌘⌥ and an arrow moves between splits; ⌘⌥⇧ and an arrow moves the file or terminal shown into the next split.
- Drag a file between splits or from the explorer; dropping near an edge makes a new split.
- ⌘⌥Enter, or a double click on a split's header, makes it fill the window and back.

![Three splits in the light theme: a database, an API request and a pull request](img/splits-light.png)

## The terminal

A full terminal: vim, htop, less, the mouse and scrolling work. ⌘T opens one in the split you're in, ⌃\` one at the bottom.

- ⌘-click a `file:line` or a web address it printed to open it; holding ⌘ underlines what's clickable.
- Drag to select, double click for a word, triple for a line, ⌘A for everything, ⌘C to copy. A program that takes the mouse (Claude Code, vim, htop) gets the drag and selects its own way; hold ⇧ to select in the terminal instead.
- ⌘F searches its screen and history.
- It runs your own shell on macOS and Linux, and PowerShell on Windows (PowerShell 7 if you have it).
- Its tab follows the folder you `cd` to.
- **Programs get their keys first:** in zellij, tmux, vim and other full-screen programs, ⌃ and ⌥ keys go to the program before the app's own shortcuts. ⌘ shortcuts, and keys a terminal can't send (⌃1 to ⌃9, ⌃\`, ⌃Tab), stay the app's. Programs that use the Kitty keyboard protocol get it.
- **Pictures:** Kitty graphics, Sixel and iTerm2 inline images. Box lines and Powerline separators join, and Nerd Font icons show with nothing to install.
- **Pin terminals** to give them the whole window: see [pinned spaces](layout.html#pinned-spaces).
