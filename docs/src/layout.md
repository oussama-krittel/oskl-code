title: Layout and spaces
order: 2
summary: Where the views go, spaces, pinned spaces, themes, zoom and zen mode.

# Layout and spaces

The window is yours to arrange: where the views sit, where the sidebar goes, and whole layouts you switch between.

## The first launch

The first time it opens, OSKL Code asks how it should look, in two steps: a theme, then the layout (where the views go, the sidebar's side and where spaces show). Beside the choices is the app's own window, as each one makes it. **Show Welcome** in the app menu (or `:welcome`) brings it back.

## Views

The views are Code (files, search, outline), Git, Pull requests, Data, API, Docker and Notes. **Settings › Layout › Views** puts them:

- in an **icon bar** on the window's edge, as in VS Code, or
- as **tabs in the title bar**. The sidebar then goes up to the window's top, with the project's name on it.

⌥⌘1 to ⌥⌘7 go to Code, Review (your changes), History (the Git tab), Data, API, Notes and Docker, each back on the tab it showed. ⌘B hides the sidebar, ⌘K ⌘B moves it left or right.

![The icon bar on the left, the explorer and two files side by side, in the light theme](img/layout-icon-bar.png)

## Spaces

A space is a whole layout: its splits, its open files and terminals. Switch with ⌃1 to ⌃9, ⌃⌘↑ and ⌃⌘↓, or see them all with ⌃⌘O. ⌃⌘N makes a new one, ⌃⌥1 to ⌃⌥9 moves the file in front to another.

<video src="img/spaces.mp4" autoplay loop muted playsinline controls aria-label="Switching between two spaces, then the overview of all of them"></video>

Settings › Layout › Spaces shows them as a strip beside the sidebar, a strip on the window's edge, or pills at the bottom of the sidebar. The strip stays in the same place from space to space.

## Pinned spaces

Pin Git, Pull requests, Data, API, Docker or Notes as a space of its own: the pin beside the sidebar's button, ⌃⌘P, or `:pin git`. A pinned space shows only that view, with no title bar and no way to the other views, until you unpin it.

Pin a terminal (the pin in its bar, or ⌃⌘P in it) and terminals get the window: ⌘T adds more as tabs, and splits work. What you pin leaves the space it came from.

## The top bar

The bar at the top behaves like any window's: double-click an empty part of it to fill the screen (or do what your system's settings say a double click does), and drag it to a screen edge to put the window on that half.

## Themes

`:theme`, or the theme row in Settings, opens the picker: ↑ ↓ shows each theme on the whole window, Enter keeps it, Esc goes back. 61 themes: 20 of OSKL's own (dark, light, AMOLED black, calm ones, colour-blind friendly) and 41 well-known ones (One Dark Pro, Dracula, Tokyo Night, Catppuccin, GitHub, Solarized, Rosé Pine).

![Settings › Layout in Tokyo Night](img/settings-layout.png)

## Zoom

The interface (⌘⇧+ and ⌘⇧−) and the code text (⌘+ and ⌘−) zoom separately.

A document, a sheet, slides, a picture or a rendered Markdown page zooms by itself, and nothing else changes:

- **⌘ and the mouse wheel** over it, around the pointer. Shift and the wheel goes sideways.
- **⌘+ and ⌘−** when it's what the active split shows.
- **A trackpad pinch** on a Mac.

How much shows at its edge: click it to go back to 100%. A Markdown page's 100% is its smallest; its text follows the code text's size (`:zoom in`, `:zoom out`).

## Window colours

To tell project windows apart, give each a colour for its top and bottom bars: click the project's name at the top (the rest of the bar moves the window) and pick one, or type a hex colour. `:window-color #rrggbb` does it from the command line. The project keeps it.

## Zen and narrow windows

⌘K Z (or `:zen`) hides everything but the editor; Esc brings it back. In a narrow window the sidebar lies over the editor and splits stack.
