//! The keys every list and tree shares. One set of actions, bound once to the `ListPanel` context (gpui-kit owns `List`):
//! a panel adds `ListPanel` to its key context (and `typing` while a box in it has the keyboard),
//! then handles the actions it supports. Rebinding one rebinds it in every list.

use gpui::actions;

actions!(list, [Down, Up, ExtendDown, ExtendUp, Top, Bottom, Expand, Collapse, Open, Preview, Rename, Delete, Refresh, SelectAll]);

/// The context these keys are bound in.
pub const CTX: &str = "ListPanel && !typing";

pub fn bind_keys() {
    use crate::keybindings::kb;
    let c = Some(CTX);
    crate::keybindings::collect([
        kb("{down}", Down, c),
        kb("down", Down, c),
        kb("{up}", Up, c),
        kb("up", Up, c),
        kb("shift-down", ExtendDown, c),
        kb("shift-up", ExtendUp, c),
        kb("g", Top, c),
        kb("home", Top, c),
        kb("shift-g", Bottom, c),
        kb("end", Bottom, c),
        kb("{right}", Expand, c),
        kb("right", Expand, c),
        kb("{left}", Collapse, c),
        kb("left", Collapse, c),
        kb("enter", Open, c),
        kb("space", Preview, c),
        kb("f2", Rename, c),
        kb("cmd-backspace", Delete, c),
        kb("delete", Delete, c),
        kb("r", Refresh, c),
        kb("cmd-a", SelectAll, c),
    ]);
}
