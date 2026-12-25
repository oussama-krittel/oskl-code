//! Pictures much bigger than they're shown (a logo of 2,000 pixels, a centimetre wide). The GPU
//! only looks at a few pixels when it shrinks a picture, and the rest is lost: jagged edges, lines
//! that vanish. So a copy of about the right size is made, every pixel counted, and shown instead.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The copies of each picture: by how many times smaller (2, 4, 8…). None: being made, or it can't be.
#[derive(Default)]
pub struct Smaller {
    sizes: HashMap<PathBuf, Option<(u32, u32)>>,
    made: HashMap<(PathBuf, u32), Option<PathBuf>>,
}

impl Smaller {
    /// What to show for a picture drawn `wide` pixels wide, and the copy to make first, if any.
    pub fn best(&mut self, path: &Path, wide: f32) -> (PathBuf, Option<u32>) {
        let size = *self.sizes.entry(path.to_path_buf()).or_insert_with(|| crate::preview::image_size(path));
        let Some((w, _)) = size.filter(|_| wide >= 1.) else { return (path.to_path_buf(), None) };
        let mut by = 1;
        // (Never smaller than it's shown.)
        while by < 64 && w as f32 / (by * 2) as f32 >= wide {
            by *= 2;
        }
        if by == 1 {
            return (path.to_path_buf(), None);
        }
        match self.made.get(&(path.to_path_buf(), by)) {
            Some(Some(p)) => (p.clone(), None),
            Some(None) => (path.to_path_buf(), None),
            None => {
                self.made.insert((path.to_path_buf(), by), None);
                (path.to_path_buf(), Some(by))
            }
        }
    }

    pub fn done(&mut self, path: PathBuf, by: u32, copy: Option<PathBuf>) {
        self.made.insert((path, by), copy);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Makes a copy `by` times smaller beside the picture.
pub fn make(path: &Path, by: u32) -> Option<PathBuf> {
    let big = image::load_from_memory(&std::fs::read(path).ok()?).ok()?.to_rgba8();
    let small = shrink(&big, by);
    let to = path.with_extension(format!("{by}.png"));
    small.save_with_format(&to, image::ImageFormat::Png).ok()?;
    Some(to)
}

/// Each pixel is all of those it stands for, together. (Seen through, a pixel counts less: else a
/// logo gets the color of the nothing around it at its edges.)
fn shrink(big: &image::RgbaImage, by: u32) -> image::RgbaImage {
    let (w, h) = big.dimensions();
    let (sw, sh) = (w.div_ceil(by), h.div_ceil(by));
    image::RgbaImage::from_fn(sw, sh, |x, y| {
        let (mut c, mut a, mut n) = ([0u32; 3], 0u32, 0u32);
        for by_y in y * by..((y + 1) * by).min(h) {
            for by_x in x * by..((x + 1) * by).min(w) {
                let p = big.get_pixel(by_x, by_y).0;
                (0..3).for_each(|i| c[i] += p[i] as u32 * p[3] as u32);
                a += p[3] as u32;
                n += 1;
            }
        }
        let part = |v: u32| ((v + a / 2) / a.max(1)) as u8;
        image::Rgba([part(c[0]), part(c[1]), part(c[2]), ((a + n / 2) / n.max(1)) as u8])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_shown_small_is_made_small_whole() {
        // Lines one pixel wide, black and seen through in turn: half of each, not one or the other.
        let big = image::RgbaImage::from_fn(64, 16, |x, _| if x % 2 == 0 { image::Rgba([10, 20, 30, 255]) } else { image::Rgba([255, 0, 0, 0]) });
        let s = shrink(&big, 4);
        assert_eq!((s.dimensions(), s.get_pixel(3, 1).0), ((16, 4), [10, 20, 30, 128]), "the color of what's there, half seen through");
        let dir = std::env::temp_dir().join(format!("oskl-small-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("logo.png");
        big.save_with_format(&file, image::ImageFormat::Png).unwrap();
        let mut all = Smaller::default();
        assert_eq!(all.best(&file, 40.), (file.clone(), None), "not twice as big: as it is");
        assert_eq!(all.best(&file, 10.), (file.clone(), Some(4)), "made once");
        assert_eq!(all.best(&file, 10.), (file.clone(), None), "being made");
        let copy = make(&file, 4).unwrap();
        all.done(file.clone(), 4, Some(copy.clone()));
        assert_eq!(all.best(&file, 10.), (copy.clone(), None));
        assert_eq!(crate::preview::image_size(&copy), Some((16, 4)));
        assert_eq!(all.best(&dir.join("gone.png"), 10.).1, None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
