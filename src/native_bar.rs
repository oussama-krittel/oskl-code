//! macOS's own title bar, over the one the app draws: it stays clear except in full screen, where
//! the system makes it solid (it slides in with the menu bar). Leaving full screen clears it
//! again, but not always (a full screen that fails to open, or is left another way): solid, it
//! would hide the app's bar and take its clicks.

use objc::runtime::{BOOL, Class, NO, Object, YES};
use objc::{class, msg_send, sel, sel_impl};

const FULL_SCREEN: u64 = 1 << 14;

/// Every window of the app that isn't in full screen.
fn windows() -> Vec<*mut Object> {
    let Some(kind) = Class::get("GPUIWindow") else { return Vec::new() };
    // SAFETY: called on the main thread (from a window's own update); the windows are only read
    // and used here, while the array that holds them is alive.
    unsafe {
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let all: *mut Object = msg_send![app, windows];
        let n: usize = msg_send![all, count];
        (0..n)
            .map(|i| -> *mut Object { msg_send![all, objectAtIndex: i] })
            // (By kind, not by name: macOS puts a class of its own over one it observes.)
            .filter(|w| {
                let ours: BOOL = msg_send![*w, isKindOfClass: kind];
                let mask: u64 = msg_send![*w, styleMask];
                ours == YES && mask & FULL_SCREEN == 0
            })
            .collect()
    }
}

/// Clears the bar of every window where it was left solid.
pub fn clear() {
    for w in windows() {
        // SAFETY: a live NSWindow (see `windows`), on the main thread.
        unsafe {
            let is: BOOL = msg_send![w, titlebarAppearsTransparent];
            if is == NO {
                let _: () = msg_send![w, setTitlebarAppearsTransparent: YES];
            }
        }
    }
}
