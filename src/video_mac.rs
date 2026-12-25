//! A video playing in the window: macOS decodes it (and plays its sound), and each frame is drawn as
//! any picture. Nothing is kept once it's dropped.

use objc::runtime::{BOOL, NO, Object, YES};
use objc::{class, msg_send, sel, sel_impl};
use objc2_core_foundation::CFRetained;
use objc2_core_video::CVPixelBuffer;
use std::path::Path;
use std::ptr::NonNull;

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}
#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {}
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    fn CACurrentMediaTime() -> f64;
}

/// CoreMedia's CMTime.
#[repr(C)]
#[derive(Clone, Copy)]
struct Time {
    value: i64,
    scale: i32,
    flags: u32,
    epoch: i64,
}

impl Time {
    fn secs(self) -> Option<f64> {
        // (Bit 0: it's a time; 2 to 4: endless, or not known.)
        (self.flags & 1 == 1 && self.flags & 0b11100 == 0 && self.scale != 0).then(|| self.value as f64 / self.scale as f64)
    }

    fn at(secs: f64) -> Time {
        Time { value: (secs * 600.) as i64, scale: 600, flags: 1, epoch: 0 }
    }
}

pub struct Player {
    player: *mut Object,
    item: *mut Object,
    output: *mut Object,
    frame: Option<CFRetained<CVPixelBuffer>>,
}

fn string(s: &str) -> *mut Object {
    unsafe {
        let s: *mut Object = msg_send![{ let a: *mut Object = msg_send![class!(NSString), alloc]; a }, initWithBytes: s.as_ptr() length: s.len() encoding: 4usize];
        msg_send![s, autorelease]
    }
}

impl Player {
    /// Opens a video and starts it.
    pub fn new(file: &Path) -> Option<Player> {
        unsafe {
            let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: string(&file.to_string_lossy())];
            let item: *mut Object = msg_send![class!(AVPlayerItem), playerItemWithURL: url];
            // Frames as the GPU takes them, without a copy: two planes, 8 bits ('420f').
            let keys = [string("PixelFormatType"), string("MetalCompatibility"), string("IOSurfaceProperties")];
            let kind: *mut Object = msg_send![class!(NSNumber), numberWithUnsignedInt: u32::from_be_bytes(*b"420f")];
            let yes: *mut Object = msg_send![class!(NSNumber), numberWithBool: YES];
            let none: *mut Object = msg_send![class!(NSDictionary), dictionary];
            let values = [kind, yes, none];
            let how: *mut Object = msg_send![class!(NSDictionary), dictionaryWithObjects: values.as_ptr() forKeys: keys.as_ptr() count: 3usize];
            let output: *mut Object = msg_send![{ let a: *mut Object = msg_send![class!(AVPlayerItemVideoOutput), alloc]; a }, initWithPixelBufferAttributes: how];
            if item.is_null() || output.is_null() {
                return None;
            }
            let _: () = msg_send![item, addOutput: output];
            let player: *mut Object = msg_send![{ let a: *mut Object = msg_send![class!(AVPlayer), alloc]; a }, initWithPlayerItem: item];
            if player.is_null() {
                let _: () = msg_send![output, release];
                return None;
            }
            let item: *mut Object = msg_send![item, retain];
            let _: () = msg_send![player, play];
            Some(Player { player, item, output, frame: None })
        }
    }

    /// The frame for now (the last one, until there's another).
    pub fn frame(&mut self) -> Option<CFRetained<CVPixelBuffer>> {
        unsafe {
            let now: Time = msg_send![self.output, itemTimeForHostTime: CACurrentMediaTime()];
            let new: BOOL = msg_send![self.output, hasNewPixelBufferForItemTime: now];
            if new != NO {
                let buffer: *mut CVPixelBuffer = msg_send![self.output, copyPixelBufferForItemTime: now itemTimeForDisplay: std::ptr::null_mut::<Time>()];
                // (A copy is ours to let go of, which this does.)
                if let Some(b) = NonNull::new(buffer) {
                    self.frame = Some(CFRetained::from_raw(b));
                }
            }
        }
        self.frame.clone()
    }

    /// How far it is, and how long.
    pub fn time(&self) -> (f64, f64) {
        unsafe {
            let (at, long): (Time, Time) = (msg_send![self.player, currentTime], msg_send![self.item, duration]);
            (at.secs().unwrap_or(0.), long.secs().unwrap_or(0.))
        }
    }

    pub fn seek(&mut self, secs: f64) {
        let exact = Time::at(0.);
        unsafe {
            let _: () = msg_send![self.player, seekToTime: Time::at(secs) toleranceBefore: exact toleranceAfter: exact];
        }
    }

    pub fn is_playing(&self) -> bool {
        let rate: f32 = unsafe { msg_send![self.player, rate] };
        rate != 0.
    }

    pub fn toggle(&mut self) {
        let (at, long) = self.time();
        unsafe {
            if self.is_playing() {
                let _: () = msg_send![self.player, pause];
            } else {
                // From the start again, once it's over.
                if long > 0. && at >= long - 0.05 {
                    self.seek(0.);
                }
                let _: () = msg_send![self.player, play];
            }
        }
    }

    /// It can't be played (-1, macOS says why it failed).
    pub fn failed(&self) -> bool {
        let status: isize = unsafe { msg_send![self.item, status] };
        status == 2
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            let _: () = msg_send![self.player, pause];
            let _: () = msg_send![self.player, release];
            let _: () = msg_send![self.item, release];
            let _: () = msg_send![self.output, release];
        }
    }
}
