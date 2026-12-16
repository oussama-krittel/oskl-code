//! Popular editor themes (One Dark Pro, Dracula, Tokyo Night, Catppuccin, GitHub…), each from
//! its own palette: background, text, accent and its syntax colors. Everything else the
//! interface paints (surfaces, borders, selection, diff tints, the terminal's colors) is worked
//! out from those, once, and any color too faint to read is moved in lightness (keeping its hue)
//! until it reads, so all of them pass the same checks.

use super::{Syntax, c, on};
use gpui::Hsla;

/// A theme as its author wrote it: the colors that make it recognizable.
pub struct Palette {
    pub id: &'static str,
    pub label: &'static str,
    pub bg: u32,
    pub fg: u32,
    pub accent: u32,
    pub comment: u32,
    pub keyword: u32,
    pub string: u32,
    pub number: u32,
    pub function: u32,
    pub ty: u32,
    pub property: u32,
    pub builtin: u32,
    pub operator: u32,
    pub red: u32,
    pub green: u32,
    pub yellow: u32,
    pub blue: u32,
    pub magenta: u32,
    pub cyan: u32,
    pub orange: u32,
}

macro_rules! palettes {
    ($($id:literal $label:literal: bg $bg:literal fg $fg:literal accent $ac:literal comment $cm:literal keyword $kw:literal string $st:literal number $nu:literal function $fu:literal type $ty:literal property $pr:literal builtin $bu:literal operator $op:literal ansi $r:literal $g:literal $y:literal $b:literal $m:literal $cy:literal $o:literal;)*) => {
        pub static PALETTES: &[Palette] = &[$(Palette {
            id: $id, label: $label, bg: $bg, fg: $fg, accent: $ac, comment: $cm, keyword: $kw, string: $st, number: $nu, function: $fu,
            ty: $ty, property: $pr, builtin: $bu, operator: $op, red: $r, green: $g, yellow: $y, blue: $b, magenta: $m, cyan: $cy, orange: $o,
        }),*];
    };
}

// ansi: red green yellow blue magenta cyan orange.
palettes! {
    // OSKL's own pair, for long reading: no pure black or white, few blues, code colors of one
    // lightness (told apart by hue), and names nearly plain, so color marks structure only. Night for a dark room, Day for a lit one.
    "calm-night" "Calm Night": bg 0x23201c fg 0xcec6b8 accent 0x6fbab9 comment 0x989186 keyword 0xe3a2a3 string 0x9cc393 number 0xd6ae7f function 0x77c5cd type 0xbdb97e property 0xccbacf builtin 0xbdb97e operator 0xb5ada0 ansi 0xe49690 0x88be89 0xc7ab65 0x65bbdb 0xd796c1 0x5bc1c0 0xdd9e73;
    "calm-day" "Calm Day": bg 0xeae6dd fg 0x352f2a accent 0x196467 comment 0x665f57 keyword 0x7f3439 string 0x2c5d21 number 0x704500 function 0x005b63 type 0x585200 property 0x4c3750 builtin 0x585200 operator 0x4d463f ansi 0x8b3b38 0x29672e 0x6e5400 0x00627d 0x7f3c6b 0x006666 0x854408;
    "graphite" "Graphite": bg 0x1e1f22 fg 0xced0d6 accent 0x3d7af5 comment 0x7a7e85 keyword 0xcf8e6d string 0x6aab73 number 0x2aacb8 function 0x56a8f5 type 0xd5b778 property 0xc77dbb builtin 0xcf8e6d operator 0xbcbec4 ansi 0xe5736b 0x73bd79 0xe5b567 0x6ca6f5 0xc77dbb 0x2aacb8 0xe0955a;
    "graphite-light" "Graphite Light": bg 0xffffff fg 0x1f2329 accent 0x3574f0 comment 0x8c8c8c keyword 0x0033b3 string 0x067d17 number 0x1750eb function 0x00627a type 0x7a5c00 property 0x871094 builtin 0x0033b3 operator 0x3b3f47 ansi 0xc7392f 0x1e8a34 0x9a7300 0x1f5fd0 0x9a3fa6 0x17858a 0xb3602e;
    "one-dark-pro" "One Dark Pro": bg 0x282c34 fg 0xabb2bf accent 0x61afef comment 0x7f848e keyword 0xc678dd string 0x98c379 number 0xd19a66 function 0x61afef type 0xe5c07b property 0xe06c75 builtin 0x56b6c2 operator 0x56b6c2 ansi 0xe06c75 0x98c379 0xe5c07b 0x61afef 0xc678dd 0x56b6c2 0xd19a66;
    "one-dark-pro-darker" "One Dark Pro Darker": bg 0x23272e fg 0xabb2bf accent 0x61afef comment 0x7f848e keyword 0xc678dd string 0x98c379 number 0xd19a66 function 0x61afef type 0xe5c07b property 0xe06c75 builtin 0x56b6c2 operator 0x56b6c2 ansi 0xe06c75 0x98c379 0xe5c07b 0x61afef 0xc678dd 0x56b6c2 0xd19a66;
    "dracula" "Dracula": bg 0x282a36 fg 0xf8f8f2 accent 0xbd93f9 comment 0x6272a4 keyword 0xff79c6 string 0xf1fa8c number 0xbd93f9 function 0x50fa7b type 0x8be9fd property 0x66d9ef builtin 0xbd93f9 operator 0xff79c6 ansi 0xff5555 0x50fa7b 0xf1fa8c 0xbd93f9 0xff79c6 0x8be9fd 0xffb86c;
    "monokai" "Monokai": bg 0x272822 fg 0xf8f8f2 accent 0xa6e22e comment 0x88846f keyword 0xf92672 string 0xe6db74 number 0xae81ff function 0xa6e22e type 0x66d9ef property 0xf8f8f2 builtin 0x66d9ef operator 0xf92672 ansi 0xf92672 0xa6e22e 0xe6db74 0x66d9ef 0xae81ff 0xa1efe4 0xfd971f;
    "monokai-pro" "Monokai Pro": bg 0x2d2a2e fg 0xfcfcfa accent 0xffd866 comment 0x727072 keyword 0xff6188 string 0xffd866 number 0xab9df2 function 0xa9dc76 type 0x78dce8 property 0xfcfcfa builtin 0xab9df2 operator 0xff6188 ansi 0xff6188 0xa9dc76 0xffd866 0x78dce8 0xab9df2 0x78dce8 0xfc9867;
    "nord" "Nord": bg 0x2e3440 fg 0xd8dee9 accent 0x88c0d0 comment 0x7b88a1 keyword 0x81a1c1 string 0xa3be8c number 0xb48ead function 0x88c0d0 type 0x8fbcbb property 0xd8dee9 builtin 0x81a1c1 operator 0x81a1c1 ansi 0xbf616a 0xa3be8c 0xebcb8b 0x81a1c1 0xb48ead 0x88c0d0 0xd08770;
    "tokyo-night" "Tokyo Night": bg 0x1a1b26 fg 0xa9b1d6 accent 0x7aa2f7 comment 0x565f89 keyword 0xbb9af7 string 0x9ece6a number 0xff9e64 function 0x7aa2f7 type 0x2ac3de property 0x73daca builtin 0x2ac3de operator 0x89ddff ansi 0xf7768e 0x9ece6a 0xe0af68 0x7aa2f7 0xbb9af7 0x7dcfff 0xff9e64;
    "tokyo-night-storm" "Tokyo Night Storm": bg 0x24283b fg 0xa9b1d6 accent 0x7aa2f7 comment 0x565f89 keyword 0xbb9af7 string 0x9ece6a number 0xff9e64 function 0x7aa2f7 type 0x2ac3de property 0x73daca builtin 0x2ac3de operator 0x89ddff ansi 0xf7768e 0x9ece6a 0xe0af68 0x7aa2f7 0xbb9af7 0x7dcfff 0xff9e64;
    "catppuccin-mocha" "Catppuccin Mocha": bg 0x1e1e2e fg 0xcdd6f4 accent 0xcba6f7 comment 0x9399b2 keyword 0xcba6f7 string 0xa6e3a1 number 0xfab387 function 0x89b4fa type 0xf9e2af property 0xb4befe builtin 0xfab387 operator 0x89dceb ansi 0xf38ba8 0xa6e3a1 0xf9e2af 0x89b4fa 0xf5c2e7 0x94e2d5 0xfab387;
    "catppuccin-macchiato" "Catppuccin Macchiato": bg 0x24273a fg 0xcad3f5 accent 0xc6a0f6 comment 0x939ab7 keyword 0xc6a0f6 string 0xa6da95 number 0xf5a97f function 0x8aadf4 type 0xeed49f property 0xb7bdf8 builtin 0xf5a97f operator 0x91d7e3 ansi 0xed8796 0xa6da95 0xeed49f 0x8aadf4 0xf5bde6 0x8bd5ca 0xf5a97f;
    "catppuccin-frappe" "Catppuccin Frappé": bg 0x303446 fg 0xc6d0f5 accent 0xca9ee6 comment 0x949cbb keyword 0xca9ee6 string 0xa6d189 number 0xef9f76 function 0x8caaee type 0xe5c890 property 0xbabbf1 builtin 0xef9f76 operator 0x99d1db ansi 0xe78284 0xa6d189 0xe5c890 0x8caaee 0xf4b8e4 0x81c8be 0xef9f76;
    "gruvbox-dark" "Gruvbox Dark": bg 0x282828 fg 0xebdbb2 accent 0xfabd2f comment 0x928374 keyword 0xfb4934 string 0xb8bb26 number 0xd3869b function 0xb8bb26 type 0xfabd2f property 0x83a598 builtin 0xfe8019 operator 0xfe8019 ansi 0xfb4934 0xb8bb26 0xfabd2f 0x83a598 0xd3869b 0x8ec07c 0xfe8019;
    "night-owl" "Night Owl": bg 0x011627 fg 0xd6deeb accent 0x82aaff comment 0x637777 keyword 0xc792ea string 0xecc48d number 0xf78c6c function 0x82aaff type 0xffcb8b property 0x7fdbca builtin 0x7fdbca operator 0xc792ea ansi 0xef5350 0x22da6e 0xaddb67 0x82aaff 0xc792ea 0x21c7a8 0xf78c6c;
    "ayu-dark" "Ayu Dark": bg 0x0d1017 fg 0xbfbdb6 accent 0xe6b450 comment 0x6c7380 keyword 0xff8f40 string 0xaad94c number 0xd2a6ff function 0xffb454 type 0x59c2ff property 0xf07178 builtin 0x95e6cb operator 0xf29668 ansi 0xf07178 0xaad94c 0xe6b450 0x59c2ff 0xd2a6ff 0x95e6cb 0xff8f40;
    "ayu-mirage" "Ayu Mirage": bg 0x1f2430 fg 0xcccac2 accent 0xffcc66 comment 0x6c7a8b keyword 0xffad66 string 0xd5ff80 number 0xdfbfff function 0xffd173 type 0x73d0ff property 0xf28779 builtin 0x95e6cb operator 0xf29e74 ansi 0xf28779 0xd5ff80 0xffcc66 0x73d0ff 0xdfbfff 0x95e6cb 0xffad66;
    "palenight" "Material Palenight": bg 0x292d3e fg 0xa6accd accent 0x82aaff comment 0x676e95 keyword 0xc792ea string 0xc3e88d number 0xf78c6c function 0x82aaff type 0xffcb6b property 0xf07178 builtin 0x89ddff operator 0x89ddff ansi 0xf07178 0xc3e88d 0xffcb6b 0x82aaff 0xc792ea 0x89ddff 0xf78c6c;
    "material-ocean" "Material Ocean": bg 0x0f111a fg 0x8f93a2 accent 0x80cbc4 comment 0x464b5d keyword 0xc792ea string 0xc3e88d number 0xf78c6c function 0x82aaff type 0xffcb6b property 0xf07178 builtin 0x89ddff operator 0x89ddff ansi 0xf07178 0xc3e88d 0xffcb6b 0x82aaff 0xc792ea 0x89ddff 0xf78c6c;
    "github-dark" "GitHub Dark": bg 0x0d1117 fg 0xe6edf3 accent 0x2f81f7 comment 0x8b949e keyword 0xff7b72 string 0xa5d6ff number 0x79c0ff function 0xd2a8ff type 0xffa657 property 0x79c0ff builtin 0x79c0ff operator 0xff7b72 ansi 0xff7b72 0x3fb950 0xd29922 0x58a6ff 0xbc8cff 0x39c5cf 0xffa657;
    "github-dark-dimmed" "GitHub Dark Dimmed": bg 0x22272e fg 0xadbac7 accent 0x539bf5 comment 0x768390 keyword 0xf47067 string 0x96d0ff number 0x6cb6ff function 0xdcbdfb type 0xf69d50 property 0x6cb6ff builtin 0x6cb6ff operator 0xf47067 ansi 0xf47067 0x57ab5a 0xc69026 0x539bf5 0xb083f0 0x39c5cf 0xf69d50;
    "solarized-dark" "Solarized Dark": bg 0x002b36 fg 0x839496 accent 0x268bd2 comment 0x586e75 keyword 0x859900 string 0x2aa198 number 0xd33682 function 0x268bd2 type 0xb58900 property 0x93a1a1 builtin 0xcb4b16 operator 0x859900 ansi 0xdc322f 0x859900 0xb58900 0x268bd2 0xd33682 0x2aa198 0xcb4b16;
    "rose-pine" "Rosé Pine": bg 0x191724 fg 0xe0def4 accent 0xc4a7e7 comment 0x6e6a86 keyword 0x31748f string 0xf6c177 number 0xebbcba function 0xebbcba type 0x9ccfd8 property 0xc4a7e7 builtin 0xeb6f92 operator 0x908caa ansi 0xeb6f92 0x31748f 0xf6c177 0x9ccfd8 0xc4a7e7 0xebbcba 0xf6c177;
    "rose-pine-moon" "Rosé Pine Moon": bg 0x232136 fg 0xe0def4 accent 0xc4a7e7 comment 0x6e6a86 keyword 0x3e8fb0 string 0xf6c177 number 0xea9a97 function 0xea9a97 type 0x9ccfd8 property 0xc4a7e7 builtin 0xeb6f92 operator 0x908caa ansi 0xeb6f92 0x3e8fb0 0xf6c177 0x9ccfd8 0xc4a7e7 0xea9a97 0xf6c177;
    "everforest-dark" "Everforest Dark": bg 0x2d353b fg 0xd3c6aa accent 0xa7c080 comment 0x859289 keyword 0xe67e80 string 0xa7c080 number 0xd699b6 function 0xa7c080 type 0xdbbc7f property 0x7fbbb3 builtin 0xd699b6 operator 0xe69875 ansi 0xe67e80 0xa7c080 0xdbbc7f 0x7fbbb3 0xd699b6 0x83c092 0xe69875;
    "kanagawa" "Kanagawa": bg 0x1f1f28 fg 0xdcd7ba accent 0x7e9cd8 comment 0x727169 keyword 0x957fb8 string 0x98bb6c number 0xd27e99 function 0x7e9cd8 type 0x7aa89f property 0xe6c384 builtin 0xffa066 operator 0xc0a36e ansi 0xe46876 0x98bb6c 0xe6c384 0x7e9cd8 0x957fb8 0x6a9589 0xffa066;
    "synthwave-84" "SynthWave '84": bg 0x262335 fg 0xf0eff1 accent 0xff7edb comment 0x848bbd keyword 0xfede5d string 0xff8b39 number 0xf97e72 function 0x36f9f6 type 0xfe4450 property 0xff7edb builtin 0xf97e72 operator 0xfede5d ansi 0xfe4450 0x72f1b8 0xfede5d 0x36f9f6 0xff7edb 0x03edf9 0xff8b39;
    "cobalt2" "Cobalt2": bg 0x193549 fg 0xffffff accent 0xffc600 comment 0x0088ff keyword 0xff9d00 string 0x3ad900 number 0xff628c function 0xffc600 type 0x80ffbb property 0x9effff builtin 0xff628c operator 0xff9d00 ansi 0xff628c 0x3ad900 0xffc600 0x0088ff 0xfb94ff 0x80fcff 0xff9d00;
    "horizon" "Horizon": bg 0x1c1e26 fg 0xcbced0 accent 0xe95378 comment 0x6c6f93 keyword 0xb877db string 0xfab795 number 0xf09483 function 0x25b0bc type 0xfac29a property 0xe95678 builtin 0xf09483 operator 0xb877db ansi 0xe95678 0x29d398 0xfab795 0x26bbd9 0xee64ac 0x59e1e3 0xf09483;
    "shades-of-purple" "Shades of Purple": bg 0x2d2b55 fg 0xffffff accent 0xfad000 comment 0xb362ff keyword 0xff9d00 string 0xa5ff90 number 0xff628c function 0xfad000 type 0x9effff property 0x9effff builtin 0xff628c operator 0xff9d00 ansi 0xec3a37 0x3ad900 0xfad000 0x6943ff 0xfb94ff 0x80fcff 0xff9d00;
    "andromeda" "Andromeda": bg 0x23262e fg 0xd5ced9 accent 0x00e8c6 comment 0xa0a1a7 keyword 0xc74ded string 0x96e072 number 0xf39c12 function 0xffe66d type 0xffe66d property 0x00e8c6 builtin 0xee5d43 operator 0xee5d43 ansi 0xee5d43 0x96e072 0xffe66d 0x7cb7ff 0xc74ded 0x00e8c6 0xf39c12;
    "panda" "Panda": bg 0x292a2b fg 0xe6e6e6 accent 0x19f9d8 comment 0x676b79 keyword 0xff75b5 string 0x19f9d8 number 0xffb86c function 0x6fc1ff type 0xffcc95 property 0xe6e6e6 builtin 0xff9ac1 operator 0xf3f3f3 ansi 0xff2c6d 0x19f9d8 0xffcc95 0x45a9f9 0xb084eb 0x6fc1ff 0xffb86c;
    "github-light" "GitHub Light": bg 0xffffff fg 0x1f2328 accent 0x0969da comment 0x6e7781 keyword 0xcf222e string 0x0a3069 number 0x0550ae function 0x8250df type 0x953800 property 0x0550ae builtin 0x0550ae operator 0xcf222e ansi 0xcf222e 0x1a7f37 0x9a6700 0x0969da 0x8250df 0x1b7c83 0xbc4c00;
    "one-light" "One Light": bg 0xfafafa fg 0x383a42 accent 0x4078f2 comment 0xa0a1a7 keyword 0xa626a4 string 0x50a14f number 0x986801 function 0x4078f2 type 0xc18401 property 0xe45649 builtin 0x0184bc operator 0x0184bc ansi 0xe45649 0x50a14f 0xc18401 0x4078f2 0xa626a4 0x0184bc 0x986801;
    "solarized-light" "Solarized Light": bg 0xfdf6e3 fg 0x657b83 accent 0x268bd2 comment 0x93a1a1 keyword 0x859900 string 0x2aa198 number 0xd33682 function 0x268bd2 type 0xb58900 property 0x586e75 builtin 0xcb4b16 operator 0x859900 ansi 0xdc322f 0x859900 0xb58900 0x268bd2 0xd33682 0x2aa198 0xcb4b16;
    "catppuccin-latte" "Catppuccin Latte": bg 0xeff1f5 fg 0x4c4f69 accent 0x8839ef comment 0x7c7f93 keyword 0x8839ef string 0x40a02b number 0xfe640b function 0x1e66f5 type 0xdf8e1d property 0x7287fd builtin 0xfe640b operator 0x04a5e5 ansi 0xd20f39 0x40a02b 0xdf8e1d 0x1e66f5 0xea76cb 0x179299 0xfe640b;
    "gruvbox-light" "Gruvbox Light": bg 0xfbf1c7 fg 0x3c3836 accent 0x076678 comment 0x928374 keyword 0x9d0006 string 0x79740e number 0x8f3f71 function 0x79740e type 0xb57614 property 0x076678 builtin 0xaf3a03 operator 0xaf3a03 ansi 0x9d0006 0x79740e 0xb57614 0x076678 0x8f3f71 0x427b58 0xaf3a03;
    "ayu-light" "Ayu Light": bg 0xf8f9fa fg 0x5c6166 accent 0xfa8d3e comment 0x8a9199 keyword 0xfa8d3e string 0x86b300 number 0xa37acc function 0xf2ae49 type 0x399ee6 property 0xf07171 builtin 0x4cbf99 operator 0xed9366 ansi 0xf07171 0x86b300 0xf2ae49 0x399ee6 0xa37acc 0x4cbf99 0xfa8d3e;
    "rose-pine-dawn" "Rosé Pine Dawn": bg 0xfaf4ed fg 0x575279 accent 0x907aa9 comment 0x9893a5 keyword 0x286983 string 0xea9d34 number 0xd7827e function 0xd7827e type 0x56949f property 0x907aa9 builtin 0xb4637a operator 0x797593 ansi 0xb4637a 0x286983 0xea9d34 0x56949f 0x907aa9 0xd7827e 0xea9d34;
    "everforest-light" "Everforest Light": bg 0xfdf6e3 fg 0x5c6a72 accent 0x8da101 comment 0x939f91 keyword 0xf85552 string 0x8da101 number 0xdf69ba function 0x8da101 type 0xdfa000 property 0x3a94c5 builtin 0xdf69ba operator 0xf57d26 ansi 0xf85552 0x8da101 0xdfa000 0x3a94c5 0xdf69ba 0x35a77c 0xf57d26;
    "tokyo-night-day" "Tokyo Night Day": bg 0xe1e2e7 fg 0x3760bf accent 0x2e7de9 comment 0x848cb5 keyword 0x9854f1 string 0x587539 number 0xb15c00 function 0x2e7de9 type 0x007197 property 0x387068 builtin 0x006a83 operator 0x006a83 ansi 0xf52a65 0x587539 0x8c6c3e 0x2e7de9 0x9854f1 0x007197 0xb15c00;
    "light-owl" "Light Owl": bg 0xfbfbfb fg 0x403f53 accent 0x2aa298 comment 0x989fb1 keyword 0x994cc3 string 0x4876d6 number 0xaa0982 function 0x4876d6 type 0x111111 property 0x0c969b builtin 0x0c969b operator 0x994cc3 ansi 0xde3d3b 0x08916a 0xdaaa01 0x288ed7 0xd6438a 0x2aa298 0xaa0982;
    "quiet-light" "Quiet Light": bg 0xf5f5f5 fg 0x333333 accent 0x705697 comment 0xaaaaaa keyword 0x4b69c6 string 0x448c27 number 0xab6526 function 0xaa3731 type 0x7a3e9d property 0x7a3e9d builtin 0x9c5d27 operator 0x777777 ansi 0xaa3731 0x448c27 0x9c5d27 0x4b69c6 0x7a3e9d 0x0184bc 0xab6526;
}

/// Every color the interface asks a theme for, worked out from a palette.
pub struct Derived {
    pub frame_focused: Hsla,
    pub bg_editor: Hsla,
    pub bg_input: Hsla,
    pub bg_popup: Hsla,
    pub border: Hsla,
    pub border_input: Hsla,
    pub focus_border: Hsla,
    pub fg: Hsla,
    pub fg_bright: Hsla,
    pub fg_dim: Hsla,
    pub fg_muted: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_text: Hsla,
    pub hover: Hsla,
    pub selected_focused: Hsla,
    pub selected: Hsla,
    pub badge: Hsla,
    pub selection: Hsla,
    pub selection_inactive: Hsla,
    pub cursor: Hsla,
    pub line_number: Hsla,
    pub indent_guide: Hsla,
    pub bracket_match_border: Hsla,
    pub line_number_active: Hsla,
    pub git_modified: Hsla,
    pub git_added: Hsla,
    pub git_deleted: Hsla,
    pub git_conflict: Hsla,
    pub git_ignored: Hsla,
    pub gutter_added: Hsla,
    pub gutter_modified: Hsla,
    pub gutter_deleted: Hsla,
    pub line_highlight: Hsla,
    pub bracket_match: Hsla,
    pub find_match: Hsla,
    pub scrollbar: Hsla,
    pub ins_tint: Hsla,
    pub del_tint: Hsla,
    pub diff_filler: Hsla,
    pub syntax: [Hsla; 16],
    pub ansi: [u32; 16],
    pub dark: bool,
}

/// WCAG contrast ratio of two colors (1 to 21).
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let lum = |c: Hsla| {
        let c = c.to_rgb();
        let f = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `col`, moved away from `bg` in lightness (same hue) until it reaches `min` contrast on it
/// and on `bg2` too: the palette's own color whenever it already reads.
fn readable(col: Hsla, bg: Hsla, bg2: Hsla, min: f32) -> Hsla {
    let mut x = col;
    let up = bg.l < 0.5;
    for _ in 0..100 {
        if contrast(x, bg) >= min && contrast(x, bg2) >= min {
            break;
        }
        x.l = if up { (x.l + 0.01).min(1.) } else { (x.l - 0.01).max(0.) };
    }
    x
}

/// `col` as a fill (a primary button, a badge): moved in lightness until the text `on` puts on
/// it reads (white on darker fills, near-black on lighter ones).
fn filled(col: Hsla) -> Hsla {
    let mut x = col;
    for _ in 0..100 {
        let t = on(x);
        if contrast(t, x) >= 4.5 {
            break;
        }
        // White text: a darker fill; dark text: a lighter one.
        x.l = if t.l > 0.5 { (x.l - 0.01).max(0.) } else { (x.l + 0.01).min(1.) };
    }
    x
}

/// `a` mixed toward `b` by `t` (in RGB, as a painter would).
fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (x, y) = (a.to_rgb(), b.to_rgb());
    gpui::Rgba { r: x.r + (y.r - x.r) * t, g: x.g + (y.g - x.g) * t, b: x.b + (y.b - x.b) * t, a: 1. }.into()
}

fn to_hex(c: Hsla) -> u32 {
    let c = c.to_rgb();
    let v = |x: f32| (x.clamp(0., 1.) * 255.).round() as u32;
    (v(c.r) << 16) | (v(c.g) << 8) | v(c.b)
}

impl Palette {
    /// Calm Night and Calm Day: small and secondary text stays strong.
    pub fn is_calm(&self) -> bool {
        self.id.starts_with("calm")
    }

    pub fn derive(&self) -> Derived {
        let bg = c(self.bg);
        let dark = bg.l < 0.5;
        // The window surface (sidebar, toolbar) as `bg_side` makes it: checks hold on both.
        let mut side = bg;
        side.l = if dark { (side.l + if side.l < 0.02 { 0.07 } else { 0.05 }).min(1.) } else { (side.l - 0.065).max(0.) };
        let toward = |step: f32| {
            let mut b = bg;
            b.l = if dark { (b.l + step).min(1.) } else { (b.l - step).max(0.) };
            b
        };
        let rd = |hex: u32, min: f32| readable(c(hex), bg, side, min);
        // A selected row is tinted with the accent: text keeps reading on it too.
        let selected_focused = mix(bg, c(self.accent), 0.22);
        let on_rows = |x: Hsla, min: f32, row_min: f32| readable(readable(x, bg, side, min), selected_focused, selected_focused, row_min);
        let fg = on_rows(c(self.fg), 4.5, 4.);
        let fg_bright = readable(mix(fg, if dark { c(0xffffff) } else { c(0x000000) }, 0.45), bg, side, 7.);
        let calm = self.is_calm();
        let (dim, muted) = if calm { ((0.14, 6.), (0.28, 4.5)) } else { ((0.25, 3.), (0.42, 3.)) };
        let fg_dim = on_rows(mix(fg, bg, dim.0), dim.1, 3.5);
        let fg_muted = on_rows(mix(fg, bg, muted.0), muted.1, 2.);
        let accent = filled(rd(self.accent, 3.));
        // The fill is dark enough for white text on it; as text itself, the accent is lighter.
        let accent_text = rd(self.accent, 4.5);
        let mut accent_hover = accent;
        accent_hover.l = if accent.l > 0.5 { accent.l - 0.06 } else { accent.l + 0.06 };
        let accent_hover = filled(accent_hover);
        let (red, green, yellow, orange) = (rd(self.red, 3.), rd(self.green, 3.), rd(self.yellow, 3.), rd(self.orange, 3.));
        let comment = rd(self.comment, if calm { 4.5 } else { 3. });
        let syn = |hex: u32| rd(hex, 3.);
        // In the order of `Syntax`.
        let syntax = [
            comment, syn(self.builtin), syn(self.number), syn(self.builtin), syn(self.keyword), syn(self.builtin), syn(self.keyword), syn(self.string),
            syn(self.number), syn(self.function), syn(self.ty), syn(self.property), syn(self.number), syn(self.operator), fg_dim, fg,
        ];
        let a = |c: Hsla, alpha: f32| Hsla { a: alpha, ..c };
        let term = |hex: u32| to_hex(readable(c(hex), bg, bg, 3.05)); // a hair over: stored as hex, it rounds
        let ansi = [
            to_hex(toward(0.12)), term(self.red), term(self.green), term(self.yellow), term(self.blue), term(self.magenta), term(self.cyan), to_hex(fg),
            to_hex(comment), term(self.red), term(self.green), term(self.yellow), term(self.blue), term(self.magenta), term(self.cyan), to_hex(fg_bright),
        ];
        let cursor = if contrast(accent, bg) >= 4.5 { accent } else { fg_bright };
        Derived {
            frame_focused: accent,
            bg_editor: bg,
            bg_input: toward(0.04),
            bg_popup: toward(0.03),
            border: mix(bg, fg, 0.14),
            border_input: mix(bg, fg, 0.24),
            focus_border: accent,
            fg,
            fg_bright,
            fg_dim,
            fg_muted,
            accent,
            accent_hover,
            accent_text,
            hover: mix(bg, fg, 0.07),
            selected_focused,
            selected: mix(bg, fg, 0.11),
            badge: mix(bg, fg, 0.28),
            selection: mix(bg, c(self.accent), 0.3),
            selection_inactive: mix(bg, fg, 0.12),
            cursor,
            line_number: readable(mix(fg, bg, 0.55), bg, bg, if calm { 3.5 } else { 2. }),
            indent_guide: mix(bg, fg, 0.09),
            bracket_match_border: mix(bg, fg, 0.4),
            line_number_active: fg,
            // Graphite marks modified files blue, and keeps yellow for warnings.
            git_modified: if self.id.starts_with("graphite") { rd(self.blue, 3.) } else { yellow },
            git_added: green,
            git_deleted: red,
            git_conflict: orange,
            git_ignored: comment,
            gutter_added: c(self.green),
            gutter_modified: c(self.blue),
            gutter_deleted: c(self.red),
            line_highlight: a(fg, 0.04),
            bracket_match: a(fg, 0.14),
            find_match: a(c(self.yellow), 0.32),
            scrollbar: a(fg, 0.32),
            ins_tint: c(self.green),
            del_tint: c(self.red),
            diff_filler: a(fg, 0.045),
            syntax,
            ansi,
            dark,
        }
    }

    /// Background, sidebar and accent, for the swatches beside its name.
    pub fn preview(&self) -> [u32; 3] {
        let d = derived(self);
        let mut side = d.bg_editor;
        side.l = if d.dark { (side.l + 0.05).min(1.) } else { (side.l - 0.065).max(0.) };
        [self.bg, to_hex(side), to_hex(d.accent)]
    }
}

/// Each palette worked out once.
pub fn derived(p: &Palette) -> &'static Derived {
    static ALL: std::sync::OnceLock<Vec<Derived>> = std::sync::OnceLock::new();
    let all = ALL.get_or_init(|| PALETTES.iter().map(Palette::derive).collect());
    let ix = PALETTES.iter().position(|q| std::ptr::eq(q, p)).unwrap_or(0);
    &all[ix]
}

pub fn syntax_of(d: &Derived, s: Syntax) -> Hsla {
    use Syntax::*;
    d.syntax[match s {
        Comment => 0, Builtin => 1, Param => 2, FnBuiltin => 3, PunctSpecial => 4, StringSpecial => 5, Keyword => 6, String => 7,
        Number => 8, Function => 9, Type => 10, Property => 11, Attribute => 12, Operator => 13, Punct => 14, Plain => 15,
    }]
}
