//! Trackpad pinch (macOS "magnify" gestures), which GPUI doesn't deliver: a native event
//! monitor passes each one on, with where it happened, to whoever listens. And its equal with a
//! mouse: the wheel turned with ⌘ held (Ctrl elsewhere).

use gpui::{ListOffset, Pixels, Point, ScrollDelta};

/// One step of a pinch: how much bigger (0.05 = 5% more, negative = smaller), and where the
/// fingers are in the window (top-left origin, like GPUI's).
#[derive(Clone, Copy, Debug)]
pub struct Pinch {
    pub magnify: f32,
    pub at: Point<Pixels>,
}

/// Starts listening (once); each pinch is sent down `tx`.
#[cfg(target_os = "macos")]
pub fn listen(tx: futures::channel::mpsc::UnboundedSender<Pinch>) {
    use block2::RcBlock;
    use gpui::{point, px};
    use std::ffi::c_void;
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSSize {
        w: f64,
        h: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        origin: NSPoint,
        size: NSSize,
    }
    // NSEventMaskMagnify (1 << NSEventTypeMagnify, which is 30).
    const MASK_MAGNIFY: u64 = 1 << 30;

    let handler = RcBlock::new(move |event: *mut c_void| -> *mut c_void {
        let event = event as *mut Object;
        unsafe {
            let magnify: f64 = msg_send![event, magnification];
            let loc: NSPoint = msg_send![event, locationInWindow];
            let window: *mut Object = msg_send![event, window];
            if !window.is_null() {
                let view: *mut Object = msg_send![window, contentView];
                let frame: NSRect = msg_send![view, frame];
                // AppKit counts from the bottom; GPUI from the top.
                let at = point(px(loc.x as f32), px((frame.size.h - loc.y) as f32));
                let _ = tx.unbounded_send(Pinch { magnify: magnify as f32, at });
            }
        }
        // Handed on as usual.
        event as *mut c_void
    });
    unsafe {
        let _: *mut Object = msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: MASK_MAGNIFY handler: &*handler];
    }
    // The monitor lives as long as the app.
    std::mem::forget(handler);
}

#[cfg(not(target_os = "macos"))]
pub fn listen(_tx: futures::channel::mpsc::UnboundedSender<Pinch>) {}

/// How many times bigger one turn of the wheel makes what's under the pointer.
pub fn wheel(delta: &ScrollDelta) -> f32 {
    match delta {
        ScrollDelta::Pixels(d) => (f32::from(d.y) / 200.).exp(),
        ScrollDelta::Lines(d) if d.y == 0. => 1.,
        // A mouse's notch: a step one can see however slowly it's turned, and no leap when it's quick.
        ScrollDelta::Lines(d) => (d.y.signum() * d.y.abs().clamp(1., 3.) * 0.06).exp(),
    }
}

/// Where a list of pages is scrolled to once they're `k` times bigger, for the place `y` down the
/// view to stay there. `was` and `now`: a page's room in the list, and the empty part over it.
pub fn stay(top: ListOffset, y: f32, pages: usize, k: f32, was: impl Fn(usize) -> (f32, f32), now: impl Fn(usize) -> (f32, f32)) -> ListOffset {
    let (mut ix, mut at) = (top.item_ix, f32::from(top.offset_in_item) + y);
    while ix + 1 < pages && at > was(ix).0 {
        at -= was(ix).0;
        ix += 1;
    }
    let (before, after) = (was(ix).1, now(ix).1);
    at = if at <= before { at.min(after) } else { after + (at - before) * k } - y;
    while at < 0. && ix > 0 {
        ix -= 1;
        at += now(ix).0;
    }
    while ix + 1 < pages && at > now(ix).0 {
        at -= now(ix).0;
        ix += 1;
    }
    ListOffset { item_ix: ix, offset_in_item: gpui::px(at.max(0.)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wheels_notch_is_a_small_step_and_undone_by_the_other_way() {
        let lines = |y: f32| wheel(&ScrollDelta::Lines(gpui::point(0., y)));
        assert_eq!((lines(0.), lines(0.1), lines(40.)), (1., lines(1.), lines(3.)));
        assert!(lines(1.) > 1.04 && lines(3.) < 1.25 && (lines(1.) * lines(-1.) - 1.).abs() < 1e-5);
    }

    #[test]
    fn the_place_under_the_pointer_stays_while_pages_grow() {
        // Pages 100 tall with 10 over each: 110 in the list, then 210.
        let (was, now) = (|_: usize| (110., 10.), |_: usize| (210., 10.));
        let at = |item_ix, y| ListOffset { item_ix, offset_in_item: gpui::px(y) };
        let got = |top, y, k: f32| {
            let to = if k > 1. { stay(top, y, 5, k, was, now) } else { stay(top, y, 5, k, now, was) };
            (to.item_ix, f32::from(to.offset_in_item))
        };
        // 60 down page 1 (50 of it): 110 down once it's double, 40 under the view's top.
        assert_eq!(got(at(1, 20.), 40., 2.), (1, 70.));
        assert_eq!(got(at(1, 70.), 40., 0.5), (1, 20.), "and back");
        // The place is on the next page, 50 down it: that one is what counts.
        assert_eq!(got(at(1, 90.), 80., 2.), (2, 30.));
        // The very top stays the top.
        assert_eq!(got(at(0, 0.), 60., 0.5), (0, 0.));
    }
}
