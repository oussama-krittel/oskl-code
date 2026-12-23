//! Colors and sizes. The default look is modelled on VS Code's "Dark Modern"; Settings can
//! switch to the other themes here, live.

use crate::ui::px;
use gpui::{Hsla, Pixels, rgb, rgba};

#[path = "theme_palettes.rs"]
mod palettes;
pub use palettes::PALETTES;
use palettes::contrast;

/// The palette theme in use (One Dark Pro, Dracula…), worked out; None for the classic ones.
fn palette_now() -> Option<&'static palettes::Derived> {
    theme_ix().checked_sub(CLASSIC_N).and_then(|i| PALETTES.get(i)).map(palettes::derived)
}

const CLASSIC_N: usize = 16;

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn ca(hex_rgba: u32) -> Hsla {
    rgba(hex_rgba).into()
}

/// The system sans-serif; code, hashes, refs, paths and commands use `MONO_FONT`.
#[cfg(target_os = "macos")]
pub const UI_FONT: &str = ".SystemUIFont";
/// (In the app, as desktops have no name for their own font that GPUI knows.)
#[cfg(not(target_os = "macos"))]
pub const UI_FONT: &str = "DejaVu Sans";
#[cfg(target_os = "macos")]
pub const MONO_FONT: &str = "Menlo";
/// (The font Menlo was made from.)
#[cfg(not(target_os = "macos"))]
pub const MONO_FONT: &str = "DejaVu Sans Mono";

/// Calm Night or Calm Day, made for long reading.
fn is_calm() -> bool {
    matches!(current(), Theme::Palette(i) if PALETTES[i as usize].is_calm())
}

/// Each theme's fonts: (UI, code, code weight, code line height as a multiple of the size).
/// Dark text on light looks thinner, so light themes' code is a step heavier.
fn fonts() -> (&'static str, &'static str, f32, f32) {
    const OLD: (&str, &str, f32, f32) = (UI_FONT, MONO_FONT, 400., 1.54);
    // Popular themes: the system's own code font; light ones a step heavier, as above.
    if is_calm() {
        return (UI_FONT, "SF Mono", 500., 1.7);
    }
    if let Some(p) = palette_now() {
        return (UI_FONT, "SF Mono", if p.dark { 400. } else { 500. }, 1.6);
    }
    pick([
        OLD, OLD, OLD, OLD, OLD, OLD, OLD, OLD, OLD,
        (UI_FONT, "SF Mono", 400., 1.6),             // AMOLED
        (UI_FONT, "SF Mono", 500., 1.6),             // Daylight
        (UI_FONT, "Hack Nerd Font Mono", 400., 1.6), // Matte
        (UI_FONT, "SF Mono", 400., 1.6),             // Dim
        (UI_FONT, "Menlo", 400., 1.65),              // Night
        (UI_FONT, "Hack Nerd Font Mono", 400., 1.6), // Clear Dark
        (UI_FONT, "Hack Nerd Font Mono", 500., 1.6), // Clear Light
    ])
}

/// Font families installed on this Mac, filled in at startup; unset means "don't check" (tests).
static INSTALLED: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();

/// Families installed on this Mac with these words in their name (all of them while not known).
pub fn installed_like(word: &str) -> Vec<String> {
    let mut found: Vec<String> = INSTALLED.get().map(|set| set.iter().filter(|n| n.contains(word) && !n.starts_with('.')).cloned().collect()).unwrap_or_default();
    found.sort();
    found
}

/// Whether this family is installed (yes while not known: tests).
pub fn is_installed(name: &str) -> bool {
    INSTALLED.get().is_none_or(|set| set.contains(name))
}

/// The Nerd Font icons terminals draw (Symbols Nerd Font Mono, MIT: assets/fonts), in the app so
/// they show with nothing installed.
pub const ICON_FONT: &str = "Symbols Nerd Font Mono";

static ICONS: &[u8] = include_bytes!("../assets/fonts/SymbolsNerdFontMono-Regular.ttf");

/// Registers it with macOS for this process, so it's found as a fallback like an installed font.
/// (GPUI's `add_fonts` turns away fonts without an "m", which an icon font doesn't have.)
#[cfg(target_os = "macos")]
pub fn load_icon_font(_: &gpui::App) -> bool {
    register_icon_font()
}

/// Elsewhere it joins GPUI's own fonts, where a missing letter is looked for.
#[cfg(not(target_os = "macos"))]
pub fn load_icon_font(cx: &gpui::App) -> bool {
    cx.text_system().add_fonts(own_fonts()).is_ok()
}

/// The fonts the app brings along outside macOS: not every system has the same ones.
#[cfg(not(target_os = "macos"))]
pub fn own_fonts() -> Vec<std::borrow::Cow<'static, [u8]>> {
    macro_rules! font {
        ($name:literal) => {
            include_bytes!(concat!("../assets/fonts/linux/", $name, ".ttf")).as_slice().into()
        };
    }
    vec![ICONS.into(), font!("DejaVuSans"), font!("DejaVuSans-Bold"), font!("DejaVuSansMono"), font!("DejaVuSansMono-Bold"), font!("DejaVuSansMono-Oblique"), font!("DejaVuSansMono-BoldOblique")]
}

#[cfg(target_os = "macos")]
fn register_icon_font() -> bool {
    use std::ffi::c_void;
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGDataProviderCreateWithData(info: *mut c_void, data: *const c_void, size: usize, release: *const c_void) -> *mut c_void;
        fn CGDataProviderRelease(provider: *mut c_void);
        fn CGFontCreateWithDataProvider(provider: *mut c_void) -> *mut c_void;
        fn CGFontRelease(font: *mut c_void);
    }
    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        fn CTFontManagerRegisterGraphicsFont(font: *mut c_void, error: *mut *mut c_void) -> bool;
    }
    // The bytes are static, so the provider needs no release callback; a null error isn't filled.
    unsafe {
        let provider = CGDataProviderCreateWithData(std::ptr::null_mut(), ICONS.as_ptr().cast(), ICONS.len(), std::ptr::null());
        if provider.is_null() {
            return false;
        }
        let font = CGFontCreateWithDataProvider(provider);
        CGDataProviderRelease(provider);
        if font.is_null() {
            return false;
        }
        let ok = CTFontManagerRegisterGraphicsFont(font, std::ptr::null_mut());
        CGFontRelease(font);
        ok
    }
}

pub fn init_fonts(names: Vec<String>) {
    let _ = INSTALLED.set(names.into_iter().collect());
}

/// Whether this Mac has a font (documents name their own).
pub fn has_font(name: &str) -> bool {
    INSTALLED.get().is_some_and(|set| set.contains(name))
}

/// `want` if this Mac has it, else Menlo (GPUI's own fallback isn't monospaced).
fn installed(want: &'static str) -> &'static str {
    match INSTALLED.get() {
        Some(set) if want != UI_FONT && !set.contains(want) => MONO_FONT,
        _ => want,
    }
}

pub fn ui_font() -> &'static str {
    installed(fonts().0)
}

pub fn mono_font() -> &'static str {
    installed(fonts().1)
}

/// The code font with the theme's weight, for shaping code.
pub fn mono() -> gpui::Font {
    let (_, family, weight, _) = fonts();
    let got = installed(family);
    // A fallback font keeps its regular weight.
    gpui::Font { weight: gpui::FontWeight(if got == family { weight } else { 400. }), ..gpui::font(got) }
}

/// The color themes. Default is the original look; the others are picked in Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    Default,
    Dark,
    Light,
    Blue,
    SoftGray,
    /// A darker gray than Soft Gray, still with dark text.
    Stone,
    Arctic,
    Ember,
    Grape,
    /// True black for OLED screens.
    Amoled,
    /// Dark text on near-white, for lit rooms.
    Daylight,
    /// Dark text on light gray: less glare in long sessions.
    Matte,
    /// Dark gray with desaturated colors, for dim rooms.
    Dim,
    /// No blue, for evenings.
    Night,
    /// Okabe–Ito colors, readable with color blindness.
    ClearDark,
    ClearLight,
    /// A popular theme, from its palette (`PALETTES`).
    Palette(u8),
}

impl Theme {
    /// The hand-tuned themes, in the order of their values below.
    pub const CLASSIC: [Theme; CLASSIC_N] = [
        Theme::Default, Theme::Dark, Theme::Light, Theme::Blue, Theme::SoftGray, Theme::Stone, Theme::Arctic, Theme::Ember, Theme::Grape,
        Theme::Amoled, Theme::Daylight, Theme::Matte, Theme::Dim, Theme::Night, Theme::ClearDark, Theme::ClearLight,
    ];

    /// Every theme: the hand-tuned ones, then the popular ones by name.
    pub fn all() -> Vec<Theme> {
        Theme::CLASSIC.into_iter().chain((0..PALETTES.len()).map(|i| Theme::Palette(i as u8))).collect()
    }

    /// Light text on dark?
    pub fn is_dark(self) -> bool {
        let [bg, ..] = preview(self);
        let c = c(bg).to_rgb();
        0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b < 0.5
    }

    /// Its name in the settings file.
    pub fn id(self) -> &'static str {
        match self {
            Theme::Palette(i) => PALETTES[i as usize].id,
            Theme::Default => "default",
            Theme::Dark => "dark",
            Theme::Light => "light",
            Theme::Blue => "blue",
            Theme::SoftGray => "softgray",
            Theme::Stone => "stone",
            Theme::Arctic => "arctic",
            Theme::Ember => "ember",
            Theme::Grape => "grape",
            Theme::Amoled => "amoled",
            Theme::Daylight => "daylight",
            Theme::Matte => "matte",
            Theme::Dim => "dim",
            Theme::Night => "night",
            Theme::ClearDark => "clear-dark",
            Theme::ClearLight => "clear-light",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::Palette(i) => PALETTES[i as usize].label,
            Theme::Default => "Default",
            Theme::Dark => "Dark Modern",
            Theme::Light => "Light",
            Theme::Blue => "Blue Night",
            Theme::SoftGray => "Soft Gray",
            Theme::Stone => "Stone Gray",
            Theme::Arctic => "Arctic",
            Theme::Ember => "Ember",
            Theme::Grape => "Grape",
            Theme::Amoled => "AMOLED Black",
            Theme::Daylight => "Daylight",
            Theme::Matte => "Matte",
            Theme::Dim => "Dim",
            Theme::Night => "Night (low blue)",
            Theme::ClearDark => "Clear Dark (color-blind safe)",
            Theme::ClearLight => "Clear Light (color-blind safe)",
        }
    }

    pub fn from_id(id: &str) -> Theme {
        Theme::all().into_iter().find(|t| t.id() == id).unwrap_or(Theme::Default)
    }
}

/// App-wide; in tests, per thread (like the interface zoom).
#[cfg(not(test))]
static THEME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
#[cfg(test)]
thread_local!(static THEME: std::sync::atomic::AtomicU8 = const { std::sync::atomic::AtomicU8::new(0) });

fn theme_ix() -> usize {
    #[cfg(not(test))]
    return THEME.load(std::sync::atomic::Ordering::Relaxed) as usize;
    #[cfg(test)]
    return THEME.with(|t| t.load(std::sync::atomic::Ordering::Relaxed)) as usize;
}

pub fn current() -> Theme {
    let ix = theme_ix();
    if ix < CLASSIC_N { Theme::CLASSIC[ix] } else { Theme::Palette((ix - CLASSIC_N) as u8) }
}

pub fn set(t: Theme) {
    let ix = match t {
        Theme::Palette(i) => CLASSIC_N as u8 + i,
        t => Theme::CLASSIC.iter().position(|x| *x == t).unwrap_or(0) as u8,
    };
    #[cfg(not(test))]
    THEME.store(ix, std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    THEME.with(|x| x.store(ix, std::sync::atomic::Ordering::Relaxed));
}

/// Builds with `t`'s colors, then puts the current theme back: what `f` makes is painted in `t`
/// (elements take their colors as they are built), for previews of a theme not in use.
pub fn with<R>(t: Theme, f: impl FnOnce() -> R) -> R {
    let was = current();
    set(t);
    let out = f();
    set(was);
    out
}

/// Text that reads on `bg`: near-black on a bright fill, white on a dark one (whatever the theme).
pub fn on(bg: Hsla) -> Hsla {
    let c = bg.to_rgb();
    let luminance = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    if luminance > 0.5 { self::c(0x15171c) } else { self::c(0xffffff) }
}

/// The editor's background moved by `step` in lightness, away from its own side: lighter on a
/// dark theme, darker on a light one. Works for every theme, none written out.
fn off_editor(step: f32) -> Hsla {
    let mut b = bg_editor();
    b.l = if b.l > 0.5 { (b.l - step).max(0.) } else { (b.l + step).min(1.) };
    b
}

/// The sidebar's surface: a step lighter than the content on a dark theme, darker on a light
/// one, like a macOS sidebar.
pub fn bg_side() -> Hsla {
    let mut b = bg_editor();
    // Pure black (AMOLED) gets a little more, or the step can't be seen.
    b.l = if b.l > 0.5 { (b.l - 0.065).max(0.) } else { (b.l + if b.l < 0.02 { 0.07 } else { 0.05 }).min(1.) };
    b
}

/// A card on the editor's background (a comment, a review): just enough apart to pick out.
pub fn bg_card() -> Hsla {
    off_editor(0.03)
}

/// A card's header row: a step further than its body.
pub fn bg_card_head() -> Hsla {
    off_editor(0.06)
}

/// Three colors that show what a theme looks like: background, sidebar, accent.
pub fn preview(t: Theme) -> [u32; 3] {
    match t {
        Theme::Palette(i) => PALETTES[i as usize].preview(),
        Theme::Default => [0x111318, 0x0c0e11, 0x98c379],
        Theme::Dark => [0x1f1f1f, 0x181818, 0x0078d4],
        Theme::Light => [0xffffff, 0xf0f0f0, 0x005fb8],
        Theme::Blue => [0x0f1b2d, 0x0b1524, 0x5ccfe6],
        Theme::SoftGray => [0xdcdde0, 0xc9cacf, 0x3f67a8],
        Theme::Stone => [0xc8cacf, 0xb4b6bc, 0x345a96],
        Theme::Arctic => [0x2e3440, 0x242933, 0x88c0d0],
        Theme::Ember => [0x282828, 0x1d2021, 0xd79921],
        Theme::Grape => [0x282a36, 0x1e1f29, 0xbd93f9],
        Theme::Amoled => [0x000000, 0x000000, 0x71b7ff],
        Theme::Daylight => [0xf8fafd, 0xfdfdff, 0x2769b7],
        Theme::Matte => [0xe3e7ea, 0xe8ebef, 0x02629c],
        Theme::Dim => [0x1c1e22, 0x181b1e, 0x67aaed],
        Theme::Night => [0x1d1915, 0x191511, 0xde9a60],
        Theme::ClearDark => [0x1c1e22, 0x181b1e, 0x5cb4ef],
        Theme::ClearLight => [0xf8fafd, 0xfdfdff, 0x0568a4],
    }
}

/// One value per classic theme, in the order of `Theme::CLASSIC` (a palette theme's come from
/// its palette, before this is asked).
fn pick<T: Copy>(values: [T; CLASSIC_N]) -> T {
    values[theme_ix() % values.len()]
}

macro_rules! themed {
    ($($(#[$m:meta])* $name:ident: $($v:expr),+;)*) => {
        $($(#[$m])* pub fn $name() -> Hsla {
            if let Some(p) = palette_now() {
                return p.$name;
            }
            c(pick([$($v),+]))
        })*
    };
}
macro_rules! themed_a {
    ($($(#[$m:meta])* $name:ident: $($v:expr),+;)*) => {
        $($(#[$m])* pub fn $name() -> Hsla {
            if let Some(p) = palette_now() {
                return p.$name;
            }
            ca(pick([$($v),+]))
        })*
    };
}

pub fn term_bg() -> u32 {
    if let Some(p) = palette_now() {
        return to_hex(p.bg_editor);
    }
    term_bg_classic()
}
pub fn term_fg() -> u32 {
    if let Some(p) = palette_now() {
        return to_hex(p.fg);
    }
    term_fg_classic()
}

fn to_hex(c: Hsla) -> u32 {
    let c = c.to_rgb();
    let v = |x: f32| (x.clamp(0., 1.) * 255.).round() as u32;
    (v(c.r) << 16) | (v(c.g) << 8) | v(c.b)
}

fn term_bg_classic() -> u32 { pick([0x111318, 0x1f1f1f, 0xffffff, 0x0f1b2d, 0xdcdde0, 0xc8cacf, 0x2e3440, 0x282828, 0x282a36, 0x000000, 0xf8fafd, 0xe3e7ea, 0x1c1e22, 0x1d1915, 0x1c1e22, 0xf8fafd]) }
fn term_fg_classic() -> u32 { pick([0xc8ccd4, 0xcccccc, 0x383a42, 0xc6d4e8, 0x2e3138, 0x23262c, 0xd8dee9, 0xebdbb2, 0xf8f8f2, 0xd9dee4, 0x2e3034, 0x22272c, 0xd5dbe6, 0xd8d0c3, 0xd5dbe6, 0x2e3034]) }

/// The terminal's 16 colors.
pub fn ansi(ix: usize) -> u32 {
    if let Some(p) = palette_now() {
        return p.ansi[ix % 16];
    }
    const DARK: [u32; 16] = [
        0x1d1f21, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xd7dae0,
        0x5c6370, 0xff7a85, 0xb5e890, 0xffd68a, 0x82c4ff, 0xde9bf0, 0x7fd4dd, 0xffffff,
    ];
    const LIGHT: [u32; 16] = [
        0x383a42, 0xe45649, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0x8e9097,
        0x696c77, 0xca1243, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0x383a42,
    ];
    const ARCTIC: [u32; 16] = [
        0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
        0x4c566a, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
    ];
    const EMBER: [u32; 16] = [
        0x282828, 0xdc271f, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984,
        0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
    ];
    const GRAPE: [u32; 16] = [
        0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
        0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
    ];
    // Light colors, a shade darker for Soft Gray's gray background.
    const SOFT: [u32; 16] = [
        0x383a42, 0xe14637, 0x468c45, 0xa87301, 0x3e76f2, 0xa626a4, 0x0184bc, 0x6a6d75,
        0x55585f, 0xca1243, 0x468c45, 0xa87301, 0x3e76f2, 0xa626a4, 0x0184bc, 0x2e3138,
    ];
    // Darker still for Stone Gray.
    const STONE: [u32; 16] = [
        0x23262c, 0xa8281c, 0x2f6a2e, 0x7a5400, 0x2b55b5, 0x86208a, 0x006487, 0x4f525a,
        0x3f424a, 0x9e1035, 0x2f6a2e, 0x7a5400, 0x2b55b5, 0x86208a, 0x006487, 0x15171c,
    ];
    const AMOLED_A: [u32; 16] = [0x1d1f21, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xd7dae0, 0x5c6370, 0xff7a85, 0xb5e890, 0xffd68a, 0x82c4ff, 0xde9bf0, 0x7fd4dd, 0xffffff];
    const DAYLIGHT: [u32; 16] = [0xe5e6e9, 0xa03f3c, 0x27762f, 0x7a6001, 0x2863ab, 0x7a4b9a, 0x057176, 0x53555a, 0x6f7276, 0x933331, 0x186a23, 0x6c5500, 0x1b589e, 0x6e3f8d, 0x016569, 0x14161a];
    const MATTE: [u32; 16] = [0xd0d3d6, 0xa03f3c, 0x27762f, 0x7a6001, 0x2863ab, 0x7a4b9a, 0x057176, 0x43484e, 0x595e64, 0x933331, 0x186a23, 0x6c5500, 0x1b589e, 0x6e3f8d, 0x016569, 0x0e1217];
    const DIM: [u32; 16] = [0x2a2d31, 0xe88f87, 0x7dbd7f, 0xc6a853, 0x7aaeef, 0xc097df, 0x3ebfc6, 0xa5abb5, 0x818790, 0xfda19a, 0x90d192, 0xd9bb66, 0x91c1ff, 0xd3aaf3, 0x56d3da, 0xecf2fd];
    const NIGHT: [u32; 16] = [0x2b2723, 0xe88f87, 0x8cbb73, 0xc6a853, 0xde9a60, 0xe48da8, 0x5fc199, 0xaba397, 0x877f73, 0xfda19a, 0x9fce85, 0xd9bb66, 0xf2ad73, 0xf89fbb, 0x73d4ac, 0xefe7d9];
    const CLEAR_DARK: [u32; 16] = [0x2a2d31, 0xe09865, 0x65b4e9, 0xbbac55, 0x7aaeef, 0xd98fc1, 0x51c1a7, 0xa5abb5, 0x818790, 0xf5ab77, 0x78c7fd, 0xcec068, 0x91c1ff, 0xeea2d4, 0x66d5ba, 0xecf2fd];
    const CLEAR_LIGHT: [u32; 16] = [0xe5e6e9, 0x964c04, 0x026a9d, 0x716406, 0x2863ab, 0x92417a, 0x017460, 0x53555a, 0x6f7276, 0x864404, 0x045e8c, 0x655904, 0x1b589e, 0x85356e, 0x036755, 0x14161a];
    pick([DARK, DARK, LIGHT, DARK, SOFT, STONE, ARCTIC, EMBER, GRAPE, AMOLED_A, DAYLIGHT, MATTE, DIM, NIGHT, CLEAR_DARK, CLEAR_LIGHT])[ix % 16]
}

themed! {
    /// The focused pane: the line on its active tab.
    frame_focused: 0x98c379, 0x0078d4, 0x005fb8, 0x5ccfe6, 0x3f67a8, 0x345a96, 0x88c0d0, 0xd79921, 0xbd93f9, 0x71b7ff, 0x2769b7, 0x02629c, 0x67aaed, 0xde9a60, 0x5cb4ef, 0x0568a4;
}

pub fn ui_text() -> Pixels {
    text_md()
}

/// A list or tree row.
pub fn row_h() -> Pixels {
    px(24.)
}

// ── Design tokens (design/DESIGN_SYSTEM.md). Every size follows the interface zoom. ──

// Type: six sizes, no others. Lists, tabs and bars use `text_md`; prose, fields and buttons in
// dialogs `text_lg`; secondary detail `text_sm`; counts and key caps `text_xs`.
pub fn text_sm() -> Pixels { px(11.) }
pub fn text_md() -> Pixels { px(13.) }

// Corners: rows, chips and icon buttons; buttons and fields; cards and menus; dialogs.
pub fn r_sm() -> Pixels { px(6.) }
pub fn r_md() -> Pixels { px(6.) }
pub fn r_lg() -> Pixels { px(8.) }

// Heights: badges and key caps; (rows are `row_h`); buttons and fields; tab rows, toolbars and
// panel headers; the one large field of a dialog or palette.
pub fn h_bar() -> Pixels { px(28.) }

/// Hover on any surface: the text color, faint, so it needs no value per theme or background.
pub fn ghost_hover() -> Hsla { fg().opacity(0.07) }
/// A pressed or resting-filled control (secondary button, key cap, segmented track).
pub fn ghost_fill() -> Hsla { fg().opacity(0.10) }
/// The accent as a fill behind accent-colored content: a control that is on, a soft primary.
pub fn accent_soft() -> Hsla { accent().opacity(0.16) }
pub fn success() -> Hsla { git_added() }
/// Yellow on every theme, also where modified files are blue.
pub fn warning() -> Hsla { palette_now().map_or_else(git_modified, |p| c(p.ansi[3])) }
pub fn danger() -> Hsla { git_deleted() }
/// The accent as text or an icon (links, what is on): `accent()` is made for fills.
pub fn accent_text() -> Hsla { palette_now().map_or_else(accent, |p| p.accent_text) }
/// What dims the window behind a dialog: light, like a macOS sheet.
pub fn scrim() -> Hsla { ca(0x00000052) }

themed! {
    // Surfaces
    bg_editor: 0x111318, 0x1f1f1f, 0xffffff, 0x0f1b2d, 0xdcdde0, 0xc8cacf, 0x2e3440, 0x282828, 0x282a36, 0x000000, 0xf8fafd, 0xe3e7ea, 0x1c1e22, 0x1d1915, 0x1c1e22, 0xf8fafd;
    bg_input: 0x171a20, 0x313131, 0xffffff, 0x13233a, 0xe4e5e8, 0xd0d2d6, 0x3b4252, 0x32302f, 0x343746, 0x0d0d0d, 0xfdfdff, 0xe7eaed, 0x282a2e, 0x292420, 0x282a2e, 0xfdfdff;
    bg_popup: 0x15181e, 0x202020, 0xffffff, 0x122036, 0xe6e7ea, 0xd2d4d8, 0x343a46, 0x32302f, 0x2d2f3d, 0x0d0d0d, 0xfdfdff, 0xe8ebef, 0x25282c, 0x26221e, 0x25282c, 0xfdfdff;
    border: 0x262a33, 0x2b2b2b, 0xe5e5e5, 0x1e3150, 0xbfc1c7, 0xaeb1b8, 0x3b4252, 0x3c3836, 0x343746, 0x222222, 0xe1e3e6, 0xccd0d3, 0x2d2f33, 0x2e2925, 0x2d2f33, 0xe1e3e6;
    border_input: 0x343a46, 0x3c3c3c, 0xcecece, 0x2a4266, 0xa9acb4, 0x989ba4, 0x4c566a, 0x504945, 0x44475a, 0x3a3a3a, 0xcacccf, 0xb6b9bd, 0x3f4145, 0x403b36, 0x3f4145, 0xcacccf;
    focus_border: 0x98c379, 0x0078d4, 0x005fb8, 0x5ccfe6, 0x3f67a8, 0x345a96, 0x88c0d0, 0xd79921, 0xbd93f9, 0x71b7ff, 0x2769b7, 0x02629c, 0x67aaed, 0xde9a60, 0x5cb4ef, 0x0568a4;

    // Text
    fg: 0xc8ccd4, 0xcccccc, 0x3b3b3b, 0xc6d4e8, 0x2e3138, 0x23262c, 0xd8dee9, 0xebdbb2, 0xf8f8f2, 0xd9dee4, 0x2e3034, 0x22272c, 0xd5dbe6, 0xd8d0c3, 0xd5dbe6, 0x2e3034;
    fg_bright: 0xeceff4, 0xffffff, 0x1f1f1f, 0xeef4fc, 0x16181d, 0x0f1115, 0xeceff4, 0xfbf1c7, 0xffffff, 0xf0f3f6, 0x14161a, 0x0e1217, 0xecf2fd, 0xefe7d9, 0xecf2fd, 0x14161a;
    fg_dim: 0x8b919c, 0x9d9d9d, 0x616161, 0x8aa0bf, 0x51555f, 0x43474f, 0xa3abbc, 0xbdae93, 0xb8bacb, 0x9ea7b3, 0x53555a, 0x43484e, 0xa5abb5, 0xaba397, 0xa5abb5, 0x53555a;
    fg_muted: 0x6a7180, 0x6e7681, 0x828282, 0x667c9d, 0x696d78, 0x5f636c, 0x8592a8, 0x928374, 0x7a7fa0, 0x767e89, 0x6f7276, 0x595e64, 0x818790, 0x877f73, 0x818790, 0x6f7276;

    // Accents
    accent: 0x98c379, 0x0078d4, 0x005fb8, 0x5ccfe6, 0x3f67a8, 0x345a96, 0x88c0d0, 0xd79921, 0xbd93f9, 0x71b7ff, 0x2769b7, 0x02629c, 0x67aaed, 0xde9a60, 0x5cb4ef, 0x0568a4;
    accent_hover: 0xa9d08c, 0x026ec1, 0x0258a8, 0x7fd9ee, 0x35599a, 0x2c4e85, 0x9ccfdc, 0xe2a93a, 0xcaa9fa, 0x91cbff, 0x155aa7, 0x005486, 0x7cbdff, 0xf2ad73, 0x76c7ff, 0x03598f;
    hover: 0x1b1f27, 0x2a2d2e, 0xebebeb, 0x15253d, 0xcdced3, 0xbcbec4, 0x353b49, 0x32302f, 0x30323f, 0x141414, 0xedeef1, 0xd8dbdf, 0x24272a, 0x25211d, 0x24272a, 0xedeef1;
    selected_focused: 0x253447, 0x04395e, 0xd6ebff, 0x1d3a63, 0xb9c8e0, 0xa8b7d0, 0x3f4d66, 0x45403a, 0x44475a, 0x0d2645, 0xcee3ff, 0xb3d2ed, 0x223850, 0x442b16, 0x1c3a4e, 0xc9e5ff;
    selected: 0x20242c, 0x37373d, 0xe4e6f1, 0x172a45, 0xc6c9d1, 0xb4b8c0, 0x3b4252, 0x3c3836, 0x383a4a, 0x1a1a1a, 0xe5e6e9, 0xd0d3d6, 0x2a2d31, 0x2b2723, 0x2a2d31, 0xe5e6e9;
    badge: 0x3a404c, 0x616161, 0xcccccc, 0x2a4266, 0xaeb1b9, 0x9a9ea7, 0x4c566a, 0x504945, 0x44475a, 0x333333, 0xc7c9cb, 0xb3b6b9, 0x44464b, 0x45403c, 0x44464b, 0xc7c9cb;

    // Editor
    selection: 0x2d4b6e, 0x264f78, 0xadd6ff, 0x1f4a7a, 0xb3c6e6, 0xa0b4d6, 0x434c5e, 0x504945, 0x44475a, 0x1c3a61, 0xc1dcfe, 0xa6cbeb, 0x274360, 0x533419, 0x20455e, 0xb9deff;
    selection_inactive: 0x2a2f38, 0x3a3d41, 0xe5ebf1, 0x1a3150, 0xc8ccd4, 0xb4b8c0, 0x3b4252, 0x3c3836, 0x3a3c4e, 0x222222, 0xdee0e2, 0xc9ccd0, 0x2f3236, 0x302c27, 0x2f3236, 0xdee0e2;
    cursor: 0xaeafad, 0xaeafad, 0x000000, 0x80cbff, 0x1f2329, 0x15171c, 0xd8dee9, 0xebdbb2, 0xf8f8f2, 0x71b7ff, 0x02468b, 0x014b79, 0x96c9fe, 0xf9b379, 0x86cdff, 0x014b79;
    line_number: 0x4b515c, 0x6e7681, 0x9e9e9e, 0x3e5577, 0x8a8e98, 0x6f737c, 0x566177, 0x7c6f64, 0x6272a4, 0x4d535b, 0x9b9fa3, 0x81878d, 0x585e67, 0x5e574c, 0x585e67, 0x9b9fa3;
    indent_guide: 0x262a32, 0x404040, 0xe0e0e0, 0x1a2c47, 0xc6c8cd, 0xb4b6bc, 0x3b4252, 0x3c3836, 0x343746, 0x1c1c1c, 0xe8e9ec, 0xd3d6da, 0x282a2e, 0x292420, 0x282a2e, 0xe8e9ec;
    bracket_match_border: 0x6b7280, 0x888888, 0xb9b9b9, 0x4d6a92, 0x9a9ea8, 0x878b94, 0x616e88, 0x7c6f64, 0x6272a4, 0x6e7681, 0x83868b, 0x6a6f76, 0x757b84, 0x7b7368, 0x757b84, 0x83868b;
    line_number_active: 0xcccccc, 0xcccccc, 0x171184, 0xc6d4e8, 0x2e3138, 0x23262c, 0xd8dee9, 0xfabd2f, 0xf8f8f2, 0xf0f3f6, 0x2e3034, 0x22272c, 0xd5dbe6, 0xd8d0c3, 0xd5dbe6, 0x2e3034;

    // Git
    git_modified: 0xe2c08d, 0xe2c08d, 0x895503, 0xe2c08d, 0x8a5d00, 0x7a5200, 0xebcb8b, 0xfabd2f, 0xf1fa8c, 0xf0b72f, 0x7a6001, 0x695200, 0xd9bb66, 0xd3b86d, 0xf0e442, 0x7a6d00;
    git_added: 0x73c991, 0x73c991, 0x587c0c, 0x73c991, 0x3f7a1c, 0x336a14, 0xa3be8c, 0xb8bb26, 0x50fa7b, 0x26cd4d, 0x27762f, 0x1e6626, 0x90d192, 0x9fc988, 0x56b4e9, 0x1f6fa8;
    git_deleted: 0xc74e39, 0xc74e39, 0xad0707, 0xf07178, 0xb3261e, 0x9e1f18, 0xd27a82, 0xfb4934, 0xff5555, 0xff6a69, 0xa03f3c, 0x8c3432, 0xfda19a, 0xf4a19a, 0xe8803a, 0xb4480a;
    git_conflict: 0xe4676b, 0xe4676b, 0xad0707, 0xe4676b, 0xb3261e, 0x9e1f18, 0xd08770, 0xfe8019, 0xffb86c, 0xff9492, 0x964c04, 0x824103, 0xf5ab77, 0xf1a685, 0xd98fbc, 0x9c4a7c;
    git_ignored: 0x8c8c8c, 0x8c8c8c, 0x8e8e90, 0x6a7f9e, 0x80838c, 0x6a6d76, 0x616e88, 0x7c6f64, 0x6272a4, 0x767e89, 0x7e8083, 0x7e8083, 0x787a7d, 0x7c7a77, 0x787a7d, 0x7e8083;
    gutter_added: 0x2ea043, 0x2ea043, 0x2ea043, 0x2ea043, 0x2ea043, 0x2a8a3c, 0xa3be8c, 0xb8bb26, 0x50fa7b, 0x26a148, 0x4aa651, 0x419547, 0x54a859, 0x71a255, 0x56b4e9, 0x3a8fd0;
    gutter_modified: 0x0078d4, 0x0078d4, 0x0078d4, 0x4fa8ff, 0x0078d4, 0x0067b8, 0x81a1c1, 0x83a598, 0x8be9fd, 0x409eff, 0x4990e8, 0x4081d2, 0x5294e6, 0xaf8e2a, 0xf0e442, 0xc7b400;
    gutter_deleted: 0xf85149, 0xf85149, 0xf85149, 0xf85149, 0xf85149, 0xd63c34, 0xbf616a, 0xfb4934, 0xff5555, 0xff6a69, 0xdc655f, 0xc65954, 0xdb6c66, 0xd2736c, 0xe69f00, 0xe08a00;
}

themed_a! {
    line_highlight: 0xffffff0a, 0xffffff0a, 0x0000000a, 0xffffff0a, 0x0000000a, 0x0000000d, 0xffffff0a, 0xffffff0a, 0xffffff0a, 0xffffff0c, 0x00000008, 0x00000008, 0xffffff08, 0xffffff08, 0xffffff08, 0x00000008;
    bracket_match: 0x5c637033, 0x5c637033, 0x0064001a, 0x5c637033, 0x0064001a, 0x0064001a, 0x616e8844, 0x7c6f6444, 0x6272a444, 0x6e768144, 0x83868b33, 0x6a6f7633, 0x757b8433, 0x7b736833, 0x757b8433, 0x83868b33;
    find_match: 0xea5c0055, 0xea5c0055, 0xf8c84466, 0xea5c0055, 0xf8c84466, 0xe0b03466, 0xebcb8b44, 0xfabd2f44, 0xf1fa8c44, 0xf0b72f50, 0xf1c95566, 0xf1c95566, 0xe1b94244, 0xe1b94244, 0xe1b94244, 0xf1c95566;
    scrollbar: 0x79797966, 0x79797966, 0x64646466, 0x4d6a9266, 0x5a5e6866, 0x50545e66, 0x616e8866, 0x7c6f6466, 0x6272a466, 0x6e768166, 0x6f727666, 0x595e6466, 0x81879066, 0x877f7366, 0x81879066, 0x6f727666;

    // Diff (the hues; `diff_colors` makes them strong enough for the theme)
    ins_tint: 0x2ea04326, 0x2ea04326, 0x2ea04322, 0x2ea04326, 0x2ea04322, 0x2ea04326, 0xa3be8c22, 0xb8bb2622, 0x50fa7b1f, 0x26a14826, 0x4aa65126, 0x41954726, 0x54a85926, 0x71a25526, 0x56b4e926, 0x3a8fd026;
    del_tint: 0xf8514926, 0xf8514926, 0xf8514922, 0xf8514926, 0xf8514922, 0xf8514926, 0xbf616a26, 0xfb493422, 0xff55551f, 0xff6a6926, 0xdc655f26, 0xc6595426, 0xdb6c6626, 0xd2736c26, 0xe69f0026, 0xe08a0026;
    diff_filler: 0xffffff06, 0xffffff06, 0x00000008, 0xffffff06, 0x00000008, 0x0000000a, 0xffffff06, 0xffffff06, 0xffffff06, 0xffffff08, 0x00000006, 0x00000006, 0xffffff06, 0xffffff06, 0xffffff06, 0x00000006;
}

/// `top` (see-through) over `under`, as one opaque color.
fn over(under: Hsla, top: Hsla) -> Hsla {
    let (u, t) = (under.to_rgb(), top.to_rgb());
    let m = |u: f32, t: f32| u + (t - u) * top.a;
    gpui::Rgba { r: m(u.r, t.r), g: m(u.g, t.g), b: m(u.b, t.b), a: 1. }.into()
}

/// The least of `tint` over `bg` that stands out from it by `want`, while `text` still reads on it.
fn stand_out(tint: Hsla, bg: Hsla, text: Hsla, want: f32) -> Hsla {
    // A theme whose own text is faint gives up a fifth of that at most.
    let floor = (contrast(text, bg) * 0.8).min(5.2);
    let mut out = tint.opacity(0.);
    for i in 10..=75 {
        let next = Hsla { a: i as f32 / 100., ..tint };
        let shown = over(bg, next);
        if contrast(text, shown) < floor && i > 10 {
            break;
        }
        out = next;
        if contrast(shown, bg) >= want {
            break;
        }
    }
    out
}

#[derive(Clone, Copy)]
struct DiffColors {
    ins_line: Hsla,
    del_line: Hsla,
    ins_char: Hsla,
    del_char: Hsla,
}

/// A changed line, and the changed words in it, on this theme: the same steps apart on every
/// theme, whatever its green and red are.
fn diff_colors() -> DiffColors {
    thread_local!(static MADE: std::cell::Cell<Option<(usize, DiffColors)>> = const { std::cell::Cell::new(None) });
    let ix = theme_ix();
    if let Some((at, made)) = MADE.get()
        && at == ix
    {
        return made;
    }
    let bg = bg_editor();
    let light = bg.l > 0.5;
    // The calm pair: quiet bands to read whole changed blocks on, the changed words marked.
    let calm = is_calm();
    let (line, word) = match (calm, light) {
        (true, true) => (1.18, 1.26),
        (true, false) => (1.22, 1.45),
        (false, true) => (1.24, 1.32),
        (false, false) => (1.36, 1.5),
    };
    let both = |tint: Hsla| {
        // A clear green or red: pale ones only grey the line.
        let hue = Hsla { s: if calm { 0.38 } else { tint.s.max(0.6) }, l: if light { 0.42 } else { 0.5 }, a: 1., ..tint };
        let l = stand_out(hue, bg, fg(), line);
        let w = stand_out(hue, over(bg, l), fg_bright(), word);
        (l, w)
    };
    let ((ins_line, ins_char), (del_line, del_char)) = (both(ins_tint()), both(del_tint()));
    let made = DiffColors { ins_line, del_line, ins_char, del_char };
    MADE.set(Some((ix, made)));
    made
}

pub fn diff_ins_line() -> Hsla { diff_colors().ins_line }
pub fn diff_del_line() -> Hsla { diff_colors().del_line }
pub fn diff_ins_char() -> Hsla { diff_colors().ins_char }
pub fn diff_del_char() -> Hsla { diff_colors().del_char }

/// What a syntax-highlighting capture is, for picking its color.
#[derive(Clone, Copy, Debug)]
pub enum Syntax {
    Comment, Builtin, Param, FnBuiltin, PunctSpecial, StringSpecial, Keyword, String, Number,
    Function, Type, Property, Attribute, Operator, Punct, Plain,
}

pub fn syntax(s: Syntax) -> Hsla {
    use Syntax::*;
    if let Some(p) = palette_now() {
        return palettes::syntax_of(p, s);
    }
    // One row per theme (in the order of `Theme::CLASSIC`), each in the order of `Syntax`.
    let row: [u32; 16] = pick([
        [0x5c6370, 0xe5c07b, 0xd19a66, 0x56b6c2, 0xc678dd, 0x56b6c2, 0xc678dd, 0x98c379, 0xd19a66, 0x61afef, 0xe5c07b, 0xe06c75, 0xd19a66, 0x56b6c2, 0x8b919c, 0xc8ccd4],
        [0x6a9955, 0x4fc1ff, 0x9cdcfe, 0xdcdcaa, 0xc586c0, 0xd7ba7d, 0xc586c0, 0xce9178, 0xb5cea8, 0xdcdcaa, 0x4ec9b0, 0x9cdcfe, 0x9cdcfe, 0xd4d4d4, 0xd4d4d4, 0xd4d4d4],
        [0x93949b, 0x9d6c01, 0x986801, 0x017db2, 0xa626a4, 0x017db2, 0xa626a4, 0x428441, 0x986801, 0x326ef1, 0x9d6c01, 0xde3323, 0x986801, 0x017db2, 0x383a42, 0x383a42],
        [0x5f7a9e, 0x2ac3de, 0xe0af68, 0x2ac3de, 0xbb9af7, 0x89ddff, 0xbb9af7, 0x9ece6a, 0xff9e64, 0x7aa2f7, 0x2ac3de, 0x73daca, 0xe0af68, 0x89ddff, 0x9aa5ce, 0xc0caf5],
        // Soft Gray: One Light's hues, a shade darker for the gray background.
        [0x797d87, 0x8a5509, 0x825800, 0x0e6a88, 0x8b3d9a, 0x0e6a88, 0x8b3d9a, 0x386c33, 0x8d5300, 0x2f5fb3, 0x835a00, 0xac3846, 0x825800, 0x0e6a88, 0x3a3d45, 0x2e3138],
        // Stone Gray: darker again, for the darker gray.
        [0x5f636c, 0x6d4304, 0x684600, 0x08566f, 0x6f2d79, 0x08566f, 0x6f2d79, 0x2c582a, 0x704200, 0x244c93, 0x684700, 0x8b2d39, 0x684600, 0x08566f, 0x2e3137, 0x23262c],
        // Arctic (Nord-style)
        [0x6f7d98, 0x81a1c1, 0xd8dee9, 0x88c0d0, 0x81a1c1, 0xebcb8b, 0x81a1c1, 0xa3be8c, 0xb691af, 0x88c0d0, 0x8fbcbb, 0xd8dee9, 0x8fbcbb, 0x81a1c1, 0xa3abbc, 0xd8dee9],
        // Ember (Gruvbox-style)
        [0x928374, 0xd3869b, 0x83a598, 0x8ec07c, 0xfe8019, 0xfe8019, 0xfb5441, 0xb8bb26, 0xd3869b, 0xfabd2f, 0x8ec07c, 0x83a598, 0x8ec07c, 0xfe8019, 0xa89984, 0xebdbb2],
        // Grape (Dracula-style)
        [0x6272a4, 0xbd93f9, 0xffb86c, 0x8be9fd, 0xff79c6, 0xff79c6, 0xff79c6, 0xf1fa8c, 0xbd93f9, 0x50fa7b, 0x8be9fd, 0x8be9fd, 0x50fa7b, 0xff79c6, 0xb8bacb, 0xf8f8f2],
        // AMOLED Black
        [0x8b949e, 0x91cbff, 0xffb757, 0xdbb7ff, 0xff9492, 0x91cbff, 0xff9492, 0xaddcff, 0x91cbff, 0xdbb7ff, 0xffb757, 0x91cbff, 0x72f088, 0xff9492, 0xbdc4cc, 0xe6edf3],
        // Daylight
        [0x6e7581, 0x057176, 0x8a5601, 0x057176, 0x7a4b9a, 0x057176, 0x7a4b9a, 0x27762f, 0x964c04, 0x2863ab, 0x815b04, 0xa03f3c, 0x815b04, 0x057176, 0x52555b, 0x2e3034],
        // Matte
        [0x5e6771, 0x026266, 0x774a03, 0x026266, 0x6a3f86, 0x026266, 0x6a3f86, 0x1e6626, 0x824103, 0x1f5596, 0x704e03, 0x8c3432, 0x704e03, 0x026266, 0x44484d, 0x22272c],
        // Dim
        [0x828a96, 0x71d0d5, 0xe3b47d, 0x71d0d5, 0xd0aeea, 0x71d0d5, 0xd0aeea, 0x99ce9a, 0xebaf86, 0x97c1f7, 0xd8ba79, 0xf2a7a1, 0xd8ba79, 0x71d0d5, 0xa1a5ab, 0xd5dbe6],
        // Night
        [0x897e74, 0x8ccaaf, 0xdab386, 0x8ccaaf, 0xe7a8a2, 0x8ccaaf, 0xe7a8a2, 0xa6c695, 0xe3ad90, 0xc9bb83, 0xb9c189, 0xdab386, 0xb9c189, 0xe7a8a2, 0xa29e98, 0xd8d0c3],
        // Clear Dark
        [0x828a96, 0x2fb88f, 0xe69f00, 0x2fb88f, 0xd98fbc, 0x2fb88f, 0xd98fbc, 0x56b4e9, 0xe69f00, 0x6aa6e0, 0xf0e442, 0xe8803a, 0xf0e442, 0x2fb88f, 0xa1a5ab, 0xd5dbe6],
        // Clear Light
        [0x6e7581, 0x00775a, 0x9a6400, 0x00775a, 0x9c4a7c, 0x00775a, 0x9c4a7c, 0x1f6fa8, 0x9a6400, 0x0062a0, 0x7a6d00, 0xb4480a, 0x7a6d00, 0x00775a, 0x52555b, 0x2e3034],
    ]);
    let ix = match s {
        Comment => 0, Builtin => 1, Param => 2, FnBuiltin => 3, PunctSpecial => 4, StringSpecial => 5, Keyword => 6, String => 7,
        Number => 8, Function => 9, Type => 10, Property => 11, Attribute => 12, Operator => 13, Punct => 14, Plain => 15,
    };
    c(row[ix])
}

// Graph
pub fn ref_local() -> Hsla { c(0x3794ff) }
pub fn ref_remote() -> Hsla { c(0xe5613d) }
pub fn ref_tag() -> Hsla { git_modified() }

pub fn lane_colors() -> [Hsla; 6] {
    [
        c(0x4daafc), // current branch
        c(0xffb000),
        c(0xdc267f),
        c(0xb66dff),
        c(0x40b0a6),
        c(0x994f00),
    ]
}

/// Heat color for blame: newer commits are brighter.
pub fn blame_age(age_days: f64) -> Hsla {
    let t = (1.0 - (age_days.max(0.0) / 365.0).min(1.0)) as f32;
    Hsla { h: 0.08, s: 0.75, l: 0.25 + 0.35 * t, a: 0.35 + 0.65 * t }
}

pub fn h_ctl() -> Pixels { px(26.) }

/// A view's own header (a table's, a response's, a pull request's): taller than a toolbar.
pub fn h_header() -> Pixels { px(36.) }

pub fn h_lg() -> Pixels { px(32.) }

// Heights: badges and key caps; (rows are `row_h`); buttons and fields; tab rows, toolbars and
// panel headers; the one large field of a dialog or palette.
pub fn h_mini() -> Pixels { px(18.) }

/// `c` as a quiet fill behind content of the same color (status pills, notices).
pub fn soft(c: Hsla) -> Hsla { c.opacity(0.14) }

pub fn text_lg() -> Pixels { px(14.) }

pub fn text_xl() -> Pixels { px(15.) }

// Type: six sizes, no others. Lists, tabs and bars use `text_md`; prose, fields and buttons in
// dialogs `text_lg`; secondary detail `text_sm`; counts and key caps `text_xs`.
pub fn text_xs() -> Pixels { px(10.) }

pub fn r_xl() -> Pixels { px(12.) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popular_themes_load_by_name_with_their_own_colors() {
        let t = Theme::from_id("one-dark-pro");
        assert_eq!(t.label(), "One Dark Pro");
        set(t);
        assert_eq!(current(), t);
        assert_eq!(bg_editor(), c(0x282c34), "its own background");
        assert_eq!(syntax(Syntax::Keyword), c(0xc678dd), "and its own keyword color, already readable");
        set(Theme::from_id("github-light"));
        assert!(!current().is_dark() && Theme::from_id("dracula").is_dark());
        assert!(Theme::all().len() > 50);
        set(Theme::Default);
    }

    #[test]
    fn changed_lines_stand_out_on_every_theme() {
        let mut bad = Vec::new();
        for t in Theme::all() {
            set(t);
            let bg = bg_editor();
            let min = if bg.l > 0.5 { (1.17, 1.15) } else { (1.2, 1.25) };
            for (name, line, word) in [("added", diff_ins_line(), diff_ins_char()), ("removed", diff_del_line(), diff_del_char())] {
                let (l, w) = (over(bg, line), over(over(bg, line), word));
                let (a, b, text) = (contrast(l, bg), contrast(w, l), contrast(fg(), l));
                if a < min.0 || b < min.1 || text < 4.5f32.min(contrast(fg(), bg) * 0.78) {
                    bad.push(format!("{}: {name} line {a:.2}, words {b:.2}, text {text:.2}", t.label()));
                }
            }
        }
        set(Theme::Default);
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn the_calm_pair_is_easy_on_the_eyes() {
        for id in ["calm-night", "calm-day"] {
            set(Theme::from_id(id));
            assert_eq!(current().id(), id);
            for bg in [bg_editor(), bg_side()] {
                assert!((8.0..13.).contains(&contrast(fg(), bg)), "{id}: text clear, not glaring: {}", contrast(fg(), bg));
                assert!(contrast(fg_bright(), bg) < 16., "{id}: titles don't glare: {}", contrast(fg_bright(), bg));
                for (what, c, min) in [("dim", fg_dim(), 6.), ("muted", fg_muted(), 4.5), ("comments", syntax(Syntax::Comment), 4.5)] {
                    assert!(contrast(c, bg) >= min, "{id}: {what} text {}", contrast(c, bg));
                }
            }
            assert!(contrast(line_number(), bg_editor()) >= 3.5);
            // Code colors differ in hue, not in strength.
            let code: Vec<f32> = [Syntax::Keyword, Syntax::String, Syntax::Number, Syntax::Function, Syntax::Type, Syntax::Builtin].into_iter().map(|s| contrast(syntax(s), bg_editor())).collect();
            // Code on a changed line, and on its changed words, still reads.
            for (line, word) in [(diff_ins_line(), diff_ins_char()), (diff_del_line(), diff_del_char())] {
                let line = over(bg_editor(), line);
                for s in [Syntax::Keyword, Syntax::String, Syntax::Number, Syntax::Function, Syntax::Type, Syntax::Property, Syntax::Plain] {
                    let (l, w) = (contrast(syntax(s), line), contrast(syntax(s), over(line, word)));
                    assert!(l >= 4.5 && w >= 3.5, "{id}: {s:?} on a changed line {l:.2}, on changed words {w:.2}");
                }
                assert!(contrast(syntax(Syntax::Comment), line) >= 4., "{id}: comments on a changed line {:.2}", contrast(syntax(Syntax::Comment), line));
            }
            let (low, high) = code.iter().fold((f32::MAX, 0f32), |(l, h), c| (l.min(*c), h.max(*c)));
            assert!(low >= 6. && high / low < 1.2, "{id}: {code:?}");
        }
        set(Theme::Default);
    }

    #[test]
    fn every_theme_stays_readable() {
        let mut bad = Vec::new();
        for t in Theme::all() {
            set(t);
            // Popular themes keep their authors' look: plain text at WCAG AA, not AAA.
            let classic = !matches!(t, Theme::Palette(_));
            let (text, dim, row, code) = if classic { (7., 4.5, 6., 4.5) } else { (4.5, 3., 4., 3.) };
            let mut need = |what: &str, fg: Hsla, bg: Hsla, min: f32| {
                let r = contrast(fg, bg);
                if r < min {
                    bad.push(format!("{}: {what} {r:.2} < {min}", t.label()));
                }
            };
            for (name, bg) in [("sidebar", bg_side()), ("editor", bg_editor()), ("popup", bg_popup())] {
                need(&format!("text on {name}"), fg(), bg, text);
                need(&format!("bright text on {name}"), fg_bright(), bg, 7.);
                need(&format!("dim text on {name}"), fg_dim(), bg, dim);
                need(&format!("muted text on {name}"), fg_muted(), bg, 3.);
            }
            // Selected and hovered rows: a tint over the above, secondary text a little lower.
            for (name, bg) in [("selected row", selected_focused()), ("hovered row", hover())] {
                need(&format!("text on {name}"), fg(), bg, row);
                need(&format!("dim text on {name}"), fg_dim(), bg, 3.5);
                need(&format!("muted text on {name}"), fg_muted(), bg, 2.);
            }
            for (name, c) in [("modified", git_modified()), ("added", git_added()), ("deleted", git_deleted()), ("conflict", git_conflict())] {
                need(&format!("git {name} on sidebar"), c, bg_side(), 3.);
            }
            need("accent text on editor", accent(), bg_editor(), 3.);
            need("text on accent", on(accent()), accent(), 4.5);
            need("text on accent hover", on(accent_hover()), accent_hover(), 4.5);
            need("text on badge", on(badge()), badge(), 4.5);
            need("line numbers", line_number(), bg_editor(), 2.);
            need("current line number", line_number_active(), bg_editor(), 4.5);
            need("cursor", cursor(), bg_editor(), 4.5);
            for s in [Syntax::Comment, Syntax::Keyword, Syntax::String, Syntax::Number, Syntax::Function, Syntax::Type, Syntax::Property, Syntax::Operator, Syntax::Punct, Syntax::Plain, Syntax::Builtin, Syntax::Param] {
                need(&format!("code {s:?}"), syntax(s), bg_editor(), if matches!(s, Syntax::Comment | Syntax::Punct) { 3. } else { code });
            }
            for i in [1, 2, 3, 4, 5, 6] {
                need(&format!("terminal color {i}"), c(ansi(i)), c(term_bg()), 3.);
            }
            need("terminal text", c(term_fg()), c(term_bg()), text);
        }
        set(Theme::Default);
        assert!(bad.is_empty(), "{} too faint:\n{}", bad.len(), bad.join("\n"));
    }
}

/// gpui-kit's widgets in OSKL's colours, fonts and radii: called at start and on every theme
/// or zoom change, so the kit's buttons, menus, inputs and lists match the rest of the app.
pub fn sync_kit(cx: &mut gpui::App) {
    use gpui_kit::component::{Theme as Kit, ThemeMode};
    let dark = current().is_dark();
    let on_accent = on(accent());
    let on_danger = on(danger());
    Kit::update(cx, |k| {
        k.mode = if dark { ThemeMode::Dark } else { ThemeMode::Light };
        k.font_family = ui_font().into();
        k.font_size = crate::ui::px(13.);
        k.mono_font_family = mono_font().into();
        k.mono_font_size = crate::ui::px(12.);
        k.radius = r_md();
        k.radius_lg = r_lg();
        k.shadow = true;
        let c = &mut k.colors;
        c.background = bg_editor();
        c.foreground = fg();
        c.border = border();
        c.input = border_input();
        c.ring = focus_border();
        c.caret = cursor();
        c.selection = selection();
        c.link = accent();
        c.link_hover = accent_hover();
        c.link_active = accent();
        c.primary = accent();
        c.primary_hover = accent_hover();
        c.primary_active = accent();
        c.primary_foreground = on_accent;
        c.secondary = ghost_fill();
        c.secondary_hover = hover();
        c.secondary_active = selected();
        c.secondary_foreground = fg();
        c.muted = ghost_fill();
        c.muted_foreground = fg_muted();
        c.accent = hover();
        c.accent_foreground = fg();
        c.popover = bg_popup();
        c.popover_foreground = fg();
        c.overlay = scrim();
        c.window_border = border();
        c.danger = danger();
        c.danger_hover = danger().opacity(0.85);
        c.danger_active = danger();
        c.danger_foreground = on_danger;
        c.success = success();
        c.success_hover = success().opacity(0.85);
        c.success_active = success();
        c.success_foreground = on(success());
        c.warning = warning();
        c.warning_hover = warning().opacity(0.85);
        c.warning_active = warning();
        c.warning_foreground = on(warning());
        c.info = accent();
        c.info_hover = accent_hover();
        c.info_active = accent();
        c.info_foreground = on_accent;
        c.button = gpui::transparent_black();
        c.button_hover = ghost_hover();
        c.button_active = ghost_fill();
        c.button_foreground = fg();
        c.button_primary = accent();
        c.button_primary_hover = accent_hover();
        c.button_primary_active = accent();
        c.button_primary_foreground = on_accent;
        c.button_secondary = ghost_fill();
        c.button_secondary_hover = hover();
        c.button_secondary_active = selected();
        c.button_secondary_foreground = fg();
        c.button_danger = danger();
        c.button_danger_hover = danger().opacity(0.85);
        c.button_danger_active = danger();
        c.button_danger_foreground = on_danger;
        c.list = gpui::transparent_black();
        c.list_hover = hover();
        c.list_active = selected_focused();
        c.list_active_border = gpui::transparent_black();
        c.list_even = gpui::transparent_black();
        c.list_head = bg_side();
        c.sidebar = bg_side();
        c.sidebar_foreground = fg();
        c.sidebar_border = border();
        c.sidebar_accent = hover();
        c.sidebar_accent_foreground = fg();
        c.sidebar_primary = accent();
        c.sidebar_primary_foreground = on_accent;
        c.tab_bar = bg_side();
        c.tab_bar_segmented = ghost_fill();
        c.tab = gpui::transparent_black();
        c.tab_active = bg_editor();
        c.tab_foreground = fg_dim();
        c.tab_active_foreground = fg();
        c.table = bg_editor();
        c.table_hover = hover();
        c.table_active = selected();
        c.table_active_border = focus_border();
        c.table_even = bg_card();
        c.table_head = bg_card_head();
        c.table_head_foreground = fg_dim();
        c.table_row_border = border();
        c.scrollbar = gpui::transparent_black();
        c.scrollbar_thumb = scrollbar();
        c.scrollbar_thumb_hover = fg_muted();
        c.switch = border_input();
        c.switch_thumb = c_white();
        c.slider_bar = accent();
        c.slider_thumb = c_white();
        c.progress_bar = accent();
        c.skeleton = ghost_fill();
        c.title_bar = bg_side();
        c.title_bar_border = border();
        c.status_bar = bg_side();
        c.status_bar_border = border();
        c.group_box = bg_card();
        c.group_box_foreground = fg();
        c.accordion = bg_editor();
        c.drop_target = accent_soft();
        c.drag_border = accent();
    });
}

fn c_white() -> Hsla {
    c(0xffffff)
}

#[cfg(test)]
mod icon_font {
    #[cfg(target_os = "macos")]
    #[test]
    fn the_icon_font_registers_with_macos() {
        assert!(super::register_icon_font());
    }
}
