//! A PDF's pages, drawn by the app itself (no system library to rely on outside macOS).

use hayro::hayro_interpret::{InterpreterSettings, TransformExt};
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::Affine;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit, color::palette::css::WHITE};
use hayro::{RenderCache, RenderSettings, render_into};
use std::path::Path;
use std::sync::Arc;

/// An open PDF: the file is read from disk as needed, not copied into memory.
pub struct Doc(Pdf);

/// Opens the file for this module and for its text (`pdf_text_other.rs`).
pub fn load(path: &Path) -> Result<Pdf, String> {
    let file = std::fs::File::open(path).map_err(|_| "can't read the file")?;
    // SAFETY: as with big CSV files, a file cut short by another program while shown is the
    // one risk of reading it in place.
    let map = unsafe { memmap2::Mmap::map(&file) }.map_err(|_| "can't read the file")?;
    Pdf::new(Arc::new(map)).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => "this PDF is protected by a password".into(),
        _ => "not a PDF this app can read".into(),
    })
}

impl Doc {
    pub fn open(path: &Path) -> Result<(Doc, Vec<(f32, f32)>), String> {
        let pdf = load(path)?;
        let sizes = pdf.pages().iter().map(|p| p.render_dimensions()).collect();
        Ok((Doc(pdf), sizes))
    }

    /// Page `n` (from 0) drawn `width` pixels wide, as BGRA rows.
    pub fn draw(&self, n: usize, width: u32) -> Option<(u32, u32, Vec<u8>)> {
        let page = self.0.pages().get(n)?;
        let (pw, ph) = page.render_dimensions();
        if pw <= 0. || ph <= 0. {
            return None;
        }
        let scale = width as f64 / pw as f64;
        let w = u16::try_from(width).ok()?;
        let h = (ph as f64 * scale).round().clamp(1., u16::MAX as f64) as u16;
        let cache = RenderCache::new();
        let mut ctx = RenderContext::new(w, h);
        let place = Affine::scale(scale) * page.initial_transform(true).to_kurbo();
        render_into(page, &cache, &InterpreterSettings::default(), &RenderSettings::default(), &mut ctx, place);
        ctx.flush();
        let mut out = Pixmap::new(w, h);
        // Paper white, then the page.
        ctx.render_with(&mut out, &mut Resources::default(), RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() });
        let mut data = out.data_as_u8_slice().to_vec();
        for px in data.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Some((w as u32, h as u32, data))
    }
}
