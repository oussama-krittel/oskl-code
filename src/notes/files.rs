//! The pictures and videos beside a note: kept small, each once, and gone (to the Trash) when no
//! note shows them any more.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The longest side a picture is kept at: sharp on any screen at a page's width, and zoomed in twice.
const SIDE: u32 = 2560;
/// Pictures smaller than this (in bytes) are left as they are.
const SMALL: usize = 300_000;

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

pub fn is_video(p: &Path) -> bool {
    matches!(ext(p).as_str(), "mp4" | "mov" | "m4v" | "webm" | "mkv" | "avi")
}

/// Makes a picture beside a note smaller, when it can be: no bigger than any screen shows, and as a
/// JPEG when it's a photo. Its new file, which may be the same one. None: left as it was.
pub fn shrink(file: &Path) -> Option<PathBuf> {
    let kind = ext(file);
    // (Drawings, and what moves, stay what they are.)
    if matches!(kind.as_str(), "svg" | "gif" | "webp") {
        return None;
    }
    if kind == "heic" {
        return from_heic(file);
    }
    // What the clipboard gives raw.
    let raw = matches!(kind.as_str(), "tif" | "tiff" | "bmp");
    let bytes = std::fs::read(file).ok()?;
    if bytes.len() < SMALL && !raw {
        return None;
    }
    // A picture that can't be read must not take the app down.
    let (small, to) = std::panic::catch_unwind(|| smaller(&bytes)).ok()??;
    if small.len() >= bytes.len() && !raw {
        return None;
    }
    let same = to == kind || (to == "jpg" && kind == "jpeg");
    let new = if same { file.to_path_buf() } else { crate::md_write::free_name(file.parent()?, &file.file_stem()?.to_string_lossy(), to) };
    // Whole, or not at all.
    let part = new.with_extension("part");
    std::fs::write(&part, small).ok()?;
    std::fs::rename(&part, &new).ok()?;
    Some(new)
}

fn smaller(bytes: &[u8]) -> Option<(Vec<u8>, &'static str)> {
    use image::ImageDecoder;
    let mut read = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
    // A phone's photo says which way is up apart from its pixels: turned for good.
    let up = read.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut pic = image::DynamicImage::from_decoder(read).ok()?;
    pic.apply_orientation(up);
    if pic.width().max(pic.height()) > SIDE {
        pic = pic.resize(SIDE, SIDE, image::imageops::FilterType::CatmullRom);
    }
    let clear = pic.color().has_alpha() && pic.to_rgba8().pixels().any(|p| p.0[3] < 255);
    let mut png = Vec::new();
    let write = image::codecs::png::PngEncoder::new_with_quality(&mut png, image::codecs::png::CompressionType::Best, image::codecs::png::FilterType::Adaptive);
    if clear { pic.to_rgba8().write_with_encoder(write) } else { pic.to_rgb8().write_with_encoder(write) }.ok()?;
    // Text and drawings are smaller, and exact, as PNG. A photo is far bigger as one.
    if !clear && png.len() > SMALL {
        let mut jpg = Vec::new();
        pic.to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 86)).ok()?;
        if jpg.len() * 5 < png.len() * 2 {
            return Some((jpg, "jpg"));
        }
    }
    Some((png, "png"))
}

/// An iPhone's photo as a JPEG, which every system shows.
#[cfg(target_os = "macos")]
fn from_heic(file: &Path) -> Option<PathBuf> {
    let to = crate::md_write::free_name(file.parent()?, &file.file_stem()?.to_string_lossy(), "jpg");
    let sips = || std::process::Command::new("/usr/bin/sips");
    let about = sips().args(["-g", "pixelWidth", "-g", "pixelHeight"]).arg(file).output().ok()?;
    let side = String::from_utf8_lossy(&about.stdout).lines().filter_map(|l| l.rsplit(' ').next()?.parse::<u32>().ok()).max()?;
    let mut make = sips();
    make.args(["-s", "format", "jpeg", "-s", "formatOptions", "86"]);
    // (Told a size, it makes small ones bigger.)
    if side > SIDE {
        make.args(["-Z", &SIDE.to_string()]);
    }
    let ok = make.arg(file).arg("--out").arg(&to).output().is_ok_and(|o| o.status.success());
    (ok && to.is_file()).then_some(to)
}

#[cfg(not(target_os = "macos"))]
fn from_heic(_: &Path) -> Option<PathBuf> {
    None
}

/// Another file of the same folder that's the very same: it's used instead of a second one.
pub fn twin(file: &Path) -> Option<PathBuf> {
    let size = std::fs::metadata(file).ok()?.len();
    let mine = std::cell::OnceCell::new();
    std::fs::read_dir(file.parent()?).ok()?.flatten().map(|e| e.path()).find(|p| {
        p != file && std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == size) && std::fs::read(p).is_ok_and(|b| *mine.get_or_init(|| std::fs::read(file).unwrap_or_default()) == b)
    })
}

/// The pictures and videos a note's text shows, those kept beside it.
pub fn beside(md: &str) -> HashSet<String> {
    super::doc::Doc::from_md(md)
        .blocks
        .into_iter()
        .filter_map(|b| match b.kind {
            super::doc::Kind::Picture(src) if src.starts_with("assets/") => Some(src),
            _ => None,
        })
        .collect()
}

/// To the Trash: those of `srcs`, from beside `note`, that no note there shows.
pub fn discard(note: &Path, srcs: &HashSet<String>) {
    let Some(dir) = note.parent().filter(|_| !srcs.is_empty()) else { return };
    // (Only the notes in that folder have their pictures there.)
    let mut used = HashSet::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "md")) {
        used.extend(std::fs::read_to_string(e.path()).map(|t| beside(&t)).unwrap_or_default());
    }
    for src in srcs.difference(&used) {
        let file = dir.join(src);
        if file.is_file() {
            _ = if cfg!(test) { std::fs::remove_file(&file).is_ok() } else { trash::delete(&file).is_ok() };
        }
    }
}

/// A video's first picture, kept with the caches (made again when the video is another one).
#[cfg(target_os = "macos")]
pub fn poster(video: &Path) -> Option<PathBuf> {
    let about = std::fs::metadata(video).ok()?;
    let id = crate::util::debug_hash(&(video, about.len(), about.modified().ok()));
    let dir = if cfg!(test) { std::env::temp_dir().join(format!("oskl-posters-{}", std::process::id())) } else { crate::system::caches("oskl/posters")? };
    let to = dir.join(format!("{id:016x}.png"));
    if to.is_file() {
        return Some(to);
    }
    // The system's own previews, in a folder of its own: it names the file itself.
    let work = dir.join(format!("{id:016x}"));
    std::fs::create_dir_all(&work).ok()?;
    let mut make = std::process::Command::new("/usr/bin/qlmanage");
    make.args(["-t", "-s", "1280", "-o"]).arg(&work).arg(video);
    // (With a video it can't read, it never ends.)
    crate::tools::done_within(make, std::time::Duration::from_secs(if cfg!(test) { 2 } else { 15 }));
    let made = std::fs::read_dir(&work).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "png"));
    let ok = made.is_some_and(|m| std::fs::rename(m, &to).is_ok());
    std::fs::remove_dir_all(&work).ok();
    ok.then_some(to)
}

#[cfg(not(target_os = "macos"))]
pub fn poster(_: &Path) -> Option<PathBuf> {
    None
}

/// Whether a video can be made smaller here.
pub fn can_convert(video: &Path) -> bool {
    cfg!(target_os = "macos") && matches!(ext(video).as_str(), "mp4" | "mov" | "m4v")
}

/// A video made smaller (no taller than 1080, a newer format), with the system's own converter.
/// None: it wouldn't be, or it can't be read.
pub fn smaller_video(video: &Path) -> Option<PathBuf> {
    let part = video.with_extension("part.mov");
    let ok = std::process::Command::new("/usr/bin/avconvert").args(["--preset", "PresetHEVC1920x1080", "--replace", "--source"]).arg(video).arg("--output").arg(&part).output().is_ok_and(|o| o.status.success());
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    if !ok || size(&part) == 0 || size(&part) * 10 > size(video) * 9 {
        std::fs::remove_file(&part).ok();
        return None;
    }
    let to = crate::md_write::free_name(video.parent()?, &format!("{} small", video.file_stem()?.to_string_lossy()), "mov");
    std::fs::rename(&part, &to).ok()?;
    Some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oskl-note-files-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(d.join("assets")).unwrap();
        d
    }

    /// Something like a photo: no two pixels alike.
    fn photo(w: u32, h: u32) -> image::RgbImage {
        let mut n = 7u32;
        image::RgbImage::from_fn(w, h, |x, y| {
            n = n.wrapping_mul(1664525).wrapping_add(1013904223);
            let grain = (n >> 28) as u8;
            image::Rgb([(x / 12) as u8 ^ grain, (y / 9) as u8 ^ grain, ((x + y) / 21) as u8])
        })
    }

    #[test]
    fn pictures_are_kept_no_bigger_than_needed() {
        let d = folder("shrink");
        let size = |p: &Path| std::fs::metadata(p).unwrap().len();
        // A raw screenshot from the clipboard, plain: a small PNG, every pixel as it was.
        let shot = image::RgbImage::from_fn(1200, 800, |x, y| if (x / 40 + y / 40) % 2 == 0 { image::Rgb([20, 30, 40]) } else { image::Rgb([240, 240, 240]) });
        let tiff = d.join("shot.tiff");
        shot.save(&tiff).unwrap();
        let png = shrink(&tiff).unwrap();
        assert!(png.ends_with("shot.png") && size(&png) * 50 < size(&tiff));
        assert_eq!(image::open(&png).unwrap().to_rgb8(), shot);
        // A big photo: a JPEG, at most as big as a screen.
        let big = d.join("trip.png");
        photo(4000, 3000).save(&big).unwrap();
        let jpg = shrink(&big).unwrap();
        assert!(jpg.ends_with("trip.jpg") && size(&jpg) * 3 < size(&big), "{} of {}", size(&jpg), size(&big));
        assert_eq!(crate::preview::image_size(&jpg), Some((2560, 1920)));
        // Small already, or a drawing: as it was.
        let small = d.join("dot.png");
        photo(20, 20).save(&small).unwrap();
        std::fs::write(d.join("a.svg"), "x".repeat(SMALL * 2)).unwrap();
        assert!(shrink(&small).is_none() && shrink(&d.join("a.svg")).is_none());
        // One that can't be read stays, too.
        std::fs::write(d.join("broken.png"), vec![1; SMALL * 2]).unwrap();
        assert!(shrink(&d.join("broken.png")).is_none() && d.join("broken.png").is_file());
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn a_file_no_note_shows_goes_and_the_same_one_is_kept_once() {
        let d = folder("unused");
        for f in ["a.png", "b.png", "c.png"] {
            std::fs::write(d.join("assets").join(f), f).unwrap();
        }
        std::fs::write(d.join("assets/again.png"), "a.png").unwrap();
        assert_eq!(twin(&d.join("assets/again.png")), Some(d.join("assets/a.png")));
        assert_eq!(twin(&d.join("assets/b.png")), None);
        std::fs::write(d.join("One.md"), "![](assets/a.png)\n").unwrap();
        std::fs::write(d.join("Two.md"), "text\n\n![](<assets/b.png>)\n").unwrap();
        let all = ["assets/a.png", "assets/b.png", "assets/c.png"].map(String::from).into_iter().collect();
        discard(&d.join("One.md"), &all);
        assert_eq!(["a.png", "b.png", "c.png"].map(|f| d.join("assets").join(f).is_file()), [true, true, false], "the one another note shows stays");
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn heic_photos_become_jpegs() {
        let d = folder("heic");
        photo(400, 300).save(d.join("p.png")).unwrap();
        let heic = d.join("p.heic");
        let ok = std::process::Command::new("/usr/bin/sips").args(["-s", "format", "heic"]).arg(d.join("p.png")).arg("--out").arg(&heic).output().is_ok_and(|o| o.status.success());
        if ok && heic.is_file() {
            let jpg = shrink(&heic).unwrap();
            assert_eq!(crate::preview::image_size(&jpg), Some((400, 300)));
        }
        std::fs::remove_dir_all(d).ok();
    }
}
