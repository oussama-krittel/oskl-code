use super::*;

thread_local! {
    /// Web pictures a page wanted while it was drawn (fetched after).
    pub(super) static REMOTE_WANTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}
/// Being downloaded, and those that couldn't be (not tried again this run).
pub(super) static REMOTE_BUSY: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);
pub(super) static REMOTE_FAILED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);

/// Where a web picture is kept once downloaded.
pub(super) fn remote_image_file(url: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Caches/oskl/images").join(format!("{:016x}", hash(url)))
}

/// Downloads a picture (at most 5 MB, 15 s) to `file`; whether it worked.
/// GitHub's own hosts, where pictures of private repositories (pull request attachments,
/// raw files) need the user's sign-in. Only these ever get the token, over https.
pub(super) fn github_host(url: &str) -> bool {
    let host = url.strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or("");
    matches!(host, "github.com" | "raw.githubusercontent.com" | "api.github.com")
}

/// A picture's bytes (a format GPUI draws, or SVG), not a web page or an error message.
pub(super) fn is_picture(b: &[u8]) -> bool {
    const MAGIC: [&[u8]; 6] = [b"\x89PNG", b"GIF8", b"\xff\xd8", b"BM", b"RIFF", b"\0\0\x01\0"];
    if MAGIC.iter().any(|m| b.starts_with(m)) {
        return true;
    }
    let head = String::from_utf8_lossy(&b[..b.len().min(1024)]).to_ascii_lowercase();
    head.contains("<svg")
}

pub(super) fn download_image(url: &str, file: &Path) -> bool {
    use std::io::Read;
    // ureq is built with native-tls only: without saying so it picks rustls and panics on https.
    // A redirect (GitHub sends attachments on to its storage) never carries the token along.
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build();
    let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(std::time::Duration::from_secs(15))).build().into();
    let get = |token: Option<&str>| -> Option<Vec<u8>> {
        let mut req = agent.get(url);
        if let Some(t) = token {
            req = req.header("Authorization", &format!("token {t}"));
        }
        let mut resp = req.call().ok()?;
        let mut bytes = Vec::new();
        resp.body_mut().as_reader().take(5 * 1024 * 1024 + 1).read_to_end(&mut bytes).ok()?;
        (!bytes.is_empty() && bytes.len() <= 5 * 1024 * 1024 && is_picture(&bytes)).then_some(bytes)
    };
    // GitHub's: signed in first (private repositories), then without (the token may not reach it).
    let token = github_host(url).then(crate::git::gh::auth_token).flatten();
    let Some(bytes) = token.as_deref().and_then(|t| get(Some(t))).or_else(|| get(None)) else { return false };
    let Some(dir) = file.parent() else { return false };
    std::fs::create_dir_all(dir).ok();
    let tmp = file.with_extension("part");
    std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, file).is_ok()
}

pub(super) fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

pub(super) fn human_size(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.),
        b => format!("{:.1} MB", b as f64 / 1024. / 1024.),
    }
}

/// `PNG · 512 × 512 · 18.4 KB`.
pub(super) fn file_info(path: &Path) -> String {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_uppercase()).unwrap_or_default();
    let size = std::fs::metadata(path).map(|m| human_size(m.len())).unwrap_or_default();
    match image_size(path) {
        Some((w, h)) => format!("{ext} · {w} × {h} · {size}"),
        None => format!("{ext} · {size}"),
    }
}

/// A picture's own size: from a raster file's header, or an SVG's width and height (or viewBox).
pub(super) fn natural_size(path: &Path) -> Option<(f32, f32)> {
    let is_svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    let (w, h) = if is_svg {
        let data = std::fs::read(path).ok()?;
        let t = usvg::Tree::from_data(&data, &usvg::Options::default()).ok()?;
        (t.size().width(), t.size().height())
    } else {
        let (w, h) = image_size(path)?;
        (w as f32, h as f32)
    };
    (w > 0. && h > 0.).then_some((w, h))
}

/// Width and height from the file's header (PNG, GIF, BMP, JPEG, WebP), without decoding it.
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(256 * 1024).read_to_end(&mut head).ok()?;
    let b = &head;
    let be16 = |i: usize| Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32);
    let le16 = |i: usize| Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32);
    let be32 = |i: usize| Some(u32::from_be_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, *b.get(i + 3)?]));
    let le32 = |i: usize| Some(u32::from_le_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, *b.get(i + 3)?]));
    let le24 = |i: usize| Some(u32::from_le_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, 0]));
    if b.starts_with(b"\x89PNG") {
        return Some((be32(16)?, be32(20)?));
    }
    if b.starts_with(b"GIF8") {
        return Some((le16(6)?, le16(8)?));
    }
    if b.starts_with(b"BM") {
        return Some((le32(18)?, (le32(22)? as i32).unsigned_abs()));
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        return match b.get(12..16)? {
            b"VP8 " => Some((le16(26)? & 0x3fff, le16(28)? & 0x3fff)),
            b"VP8L" => {
                let (b1, b2, b3, b4) = (*b.get(21)? as u32, *b.get(22)? as u32, *b.get(23)? as u32, *b.get(24)? as u32);
                Some((1 + (((b2 & 0x3f) << 8) | b1), 1 + (((b4 & 0xf) << 10) | (b3 << 2) | ((b2 & 0xc0) >> 6))))
            }
            b"VP8X" => Some((1 + le24(24)?, 1 + le24(27)?)),
            _ => None,
        };
    }
    if b.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = b[i + 1];
            if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                return Some((be16(i + 7)?, be16(i + 5)?));
            }
            i += 2 + be16(i + 2)? as usize;
        }
    }
    None
}
