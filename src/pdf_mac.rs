//! A PDF's pages, drawn by macOS (CoreGraphics).

use std::ffi::{CString, c_void};
use std::path::Path;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CGPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CGSize {
    width: f64,
    height: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CGAffineTransform {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

type Ref = *mut c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDataProviderCreateWithFilename(name: *const std::ffi::c_char) -> Ref;
    fn CGDataProviderRelease(p: Ref);
    fn CGPDFDocumentCreateWithProvider(p: Ref) -> Ref;
    fn CGPDFDocumentRelease(d: Ref);
    fn CGPDFDocumentGetNumberOfPages(d: Ref) -> usize;
    fn CGPDFDocumentGetPage(d: Ref, n: usize) -> Ref;
    fn CGPDFDocumentIsUnlocked(d: Ref) -> bool;
    fn CGPDFPageGetBoxRect(p: Ref, b: i32) -> CGRect;
    fn CGPDFPageGetRotationAngle(p: Ref) -> i32;
    fn CGPDFPageGetDrawingTransform(p: Ref, b: i32, rect: CGRect, rotate: i32, preserve: bool) -> CGAffineTransform;
    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGColorSpaceRelease(c: Ref);
    fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bpc: usize, bpr: usize, space: Ref, info: u32) -> Ref;
    fn CGContextRelease(c: Ref);
    fn CGContextSetRGBFillColor(c: Ref, r: f64, g: f64, b: f64, a: f64);
    fn CGContextFillRect(c: Ref, r: CGRect);
    fn CGContextScaleCTM(c: Ref, sx: f64, sy: f64);
    fn CGContextConcatCTM(c: Ref, t: CGAffineTransform);
    fn CGContextDrawPDFPage(c: Ref, p: Ref);
}

const CROP_BOX: i32 = 1;
/// Premultiplied alpha first, 32-bit little endian: BGRA in memory, what GPUI draws.
const BGRA: u32 = 2 | (2 << 12);

/// An open PDF (CoreGraphics' document), usable from the drawing thread.
pub struct Doc(Ref);
unsafe impl Send for Doc {}

impl Drop for Doc {
    fn drop(&mut self) {
        unsafe { CGPDFDocumentRelease(self.0) }
    }
}

impl Doc {
    pub fn open(path: &Path) -> Result<(Doc, Vec<(f32, f32)>), String> {
        let c = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "bad path")?;
        unsafe {
            let provider = CGDataProviderCreateWithFilename(c.as_ptr());
            if provider.is_null() {
                return Err("can't read the file".into());
            }
            let doc = CGPDFDocumentCreateWithProvider(provider);
            CGDataProviderRelease(provider);
            if doc.is_null() {
                return Err("not a PDF macOS can read".into());
            }
            let doc = Doc(doc);
            if !CGPDFDocumentIsUnlocked(doc.0) {
                return Err("this PDF is protected by a password".into());
            }
            let n = CGPDFDocumentGetNumberOfPages(doc.0);
            let sizes = (1..=n)
                .map(|i| {
                    let page = CGPDFDocumentGetPage(doc.0, i);
                    let r = CGPDFPageGetBoxRect(page, CROP_BOX);
                    let (w, h) = (r.size.width as f32, r.size.height as f32);
                    if CGPDFPageGetRotationAngle(page).rem_euclid(180) == 90 { (h, w) } else { (w, h) }
                })
                .collect();
            Ok((doc, sizes))
        }
    }

    /// Page `n` (from 0) drawn `width` pixels wide, as BGRA rows.
    pub fn draw(&self, n: usize, width: u32) -> Option<(u32, u32, Vec<u8>)> {
        unsafe {
            let page = CGPDFDocumentGetPage(self.0, n + 1);
            if page.is_null() {
                return None;
            }
            let r = CGPDFPageGetBoxRect(page, CROP_BOX);
            let rot = CGPDFPageGetRotationAngle(page).rem_euclid(360);
            let (pw, ph) = if rot % 180 == 90 { (r.size.height, r.size.width) } else { (r.size.width, r.size.height) };
            if pw <= 0. || ph <= 0. {
                return None;
            }
            let scale = width as f64 / pw;
            let (w, h) = (width as usize, (ph * scale).round().max(1.) as usize);
            let mut data = vec![0u8; w * h * 4];
            let space = CGColorSpaceCreateDeviceRGB();
            let ctx = CGBitmapContextCreate(data.as_mut_ptr() as *mut c_void, w, h, 8, w * 4, space, BGRA);
            CGColorSpaceRelease(space);
            if ctx.is_null() {
                return None;
            }
            // Paper white, then the page, scaled (the transform turns and places it at 100%).
            CGContextSetRGBFillColor(ctx, 1., 1., 1., 1.);
            CGContextFillRect(ctx, CGRect { origin: CGPoint::default(), size: CGSize { width: w as f64, height: h as f64 } });
            CGContextScaleCTM(ctx, scale, scale);
            let t = CGPDFPageGetDrawingTransform(page, CROP_BOX, CGRect { origin: CGPoint::default(), size: CGSize { width: pw, height: ph } }, 0, true);
            CGContextConcatCTM(ctx, t);
            CGContextDrawPDFPage(ctx, page);
            CGContextRelease(ctx);
            Some((w as u32, h as u32, data))
        }
    }
}
