//! Persistent user settings in ~/.config/oskl/settings (simple `key = value` lines).

use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Settings {
    pub sidebar_right: bool,
    pub font_size: f32,
    pub blame_default: bool,
    pub autosave: bool,
    pub checks: bool,
    pub format_on_save: bool,
    /// Soft-wrap long lines in code editors (⌥Z).
    pub word_wrap: bool,
    /// The minimap beside code files.
    pub minimap: bool,
    /// Diffs show only the changes and a few lines around them.
    pub diff_changes_only: bool,
    /// Diffs show both versions in one column instead of side by side.
    pub diff_inline: bool,
    pub recent_folders: Vec<PathBuf>,
    /// How Markdown files open (a file's own choice, made with its switch, comes first).
    pub md_open: MdMode,
    /// With Markdown opening as Code, the eye (⇧⌘V) shows the page beside the text instead of in its place.
    pub md_eye_beside: bool,
    /// The function, class or heading you're in stays pinned at the top of the editor.
    pub sticky_scroll: bool,
    /// The sidebar's views as tabs in the title bar instead of the icon bar at the window's edge.
    pub nav_top: bool,
    /// Look for new versions at launch and once a day; and the version the user skipped.
    pub updates: bool,
    pub skip_version: String,
    /// Where the spaces are.
    pub spaces: SpacesAt,
}

/// Where the spaces are: a strip beside the sidebar on the editor's side, a strip on the
/// window's edge (where the icon bar is, so only with the views in the title bar), or a row at
/// the bottom of the sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SpacesAt {
    #[default]
    Inner,
    Outer,
    Bottom,
}

impl SpacesAt {
    pub fn id(self) -> &'static str {
        match self {
            SpacesAt::Inner => "inner",
            SpacesAt::Outer => "outer",
            SpacesAt::Bottom => "bottom",
        }
    }

    pub fn from_id(s: &str) -> SpacesAt {
        match s {
            "outer" => SpacesAt::Outer,
            "bottom" => SpacesAt::Bottom,
            _ => SpacesAt::Inner,
        }
    }
}

/// How a Markdown file shows: its text, rendered in its place, or rendered beside its text.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MdMode {
    #[default]
    Code,
    Preview,
    Beside,
}

impl MdMode {
    pub const ALL: [MdMode; 3] = [MdMode::Code, MdMode::Preview, MdMode::Beside];

    pub fn id(self) -> &'static str {
        match self {
            MdMode::Code => "code",
            MdMode::Preview => "preview",
            MdMode::Beside => "beside",
        }
    }

    pub fn from_id(s: &str) -> MdMode {
        match s {
            "preview" => MdMode::Preview,
            "beside" => MdMode::Beside,
            _ => MdMode::Code,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MdMode::Code => "Code",
            MdMode::Preview => "Preview",
            MdMode::Beside => "Beside",
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self { sidebar_right: false, font_size: 12., blame_default: false, autosave: true, checks: true, format_on_save: true, word_wrap: false, minimap: true, diff_changes_only: false, diff_inline: false, recent_folders: Vec::new(), md_open: MdMode::Code, md_eye_beside: false, sticky_scroll: true, nav_top: false, spaces: SpacesAt::Inner, updates: true, skip_version: String::new() }
    }
}

/// Interface zoom range and step (⌘⇧+ / ⌘⇧−).
pub const UI_ZOOM_MIN: f32 = 0.7;
pub const UI_ZOOM_MAX: f32 = 1.6;
pub const UI_ZOOM_STEP: f32 = 0.1;

pub fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    // Tests run side by side, each on a thread of its own: what one saves isn't another's start.
    #[cfg(test)]
    let home = home.join(format!("{:?}", std::thread::current().id()));
    Some(home.join(".config/oskl/settings"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Self::default();
        let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else { return s };
        let mut version = 1;
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "sidebar" => s.sidebar_right = v == "right",
                "font_size" => s.font_size = v.parse().unwrap_or(12.),
                "v" => version = v.parse().unwrap_or(1),
                "blame" => s.blame_default = v == "on",
                "autosave" => s.autosave = v != "off",
                "checks" => s.checks = v != "off",
                "formatonsave" => s.format_on_save = v != "off",
                "wrap" => s.word_wrap = v == "on",
                "minimap" => s.minimap = v != "off",
                "changesonly" => s.diff_changes_only = v == "on",
                "diffinline" => s.diff_inline = v == "on",
                // App-wide, so kept where every window reads them (not per window).
                "theme" => crate::theme::set(crate::theme::Theme::from_id(v)),
                "ui_zoom" => crate::ui::set_scale(v.parse::<f32>().unwrap_or(1.).clamp(UI_ZOOM_MIN, UI_ZOOM_MAX)),
                "recent" => s.recent_folders.push(PathBuf::from(v)),
                "mdopen" => s.md_open = MdMode::from_id(v),
                "mdeye" => s.md_eye_beside = v == "beside",
                "stickyscroll" => s.sticky_scroll = v != "off",
                "nav" => s.nav_top = v == "top",
                "updates" => s.updates = v != "off",
                "skipversion" => s.skip_version = v.to_string(),
                "spaces" => s.spaces = SpacesAt::from_id(v),
                _ => {}
            }
        }
        // v1 stored 13 as the default editor size; the new default is smaller.
        if version < 2 && s.font_size == 13. {
            s.font_size = 12.;
        }
        s
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let mut out = format!(
            "v = 2\nsidebar = {}\nfont_size = {}\nblame = {}\nautosave = {}\nchecks = {}\nformatonsave = {}\nwrap = {}\nminimap = {}\nchangesonly = {}\ndiffinline = {}\nmdopen = {}\nmdeye = {}\nstickyscroll = {}\nnav = {}\nspaces = {}\ntheme = {}\nui_zoom = {:.2}\n",
            if self.sidebar_right { "right" } else { "left" },
            self.font_size,
            if self.blame_default { "on" } else { "off" },
            if self.autosave { "on" } else { "off" },
            if self.checks { "on" } else { "off" },
            if self.format_on_save { "on" } else { "off" },
            if self.word_wrap { "on" } else { "off" },
            if self.minimap { "on" } else { "off" },
            if self.diff_changes_only { "on" } else { "off" },
            if self.diff_inline { "on" } else { "off" },
            self.md_open.id(),
            if self.md_eye_beside { "beside" } else { "place" },
            if self.sticky_scroll { "on" } else { "off" },
            if self.nav_top { "top" } else { "side" },
            self.spaces.id(),
            crate::theme::current().id(),
            crate::ui::scale(),
        );
        out.push_str(&format!("updates = {}\n", if self.updates { "on" } else { "off" }));
        if !self.skip_version.is_empty() {
            out.push_str(&format!("skipversion = {}\n", self.skip_version));
        }
        for r in &self.recent_folders {
            out.push_str(&format!("recent = {}\n", r.display()));
        }
        std::fs::write(p, out).ok();
    }

    pub fn add_recent(&mut self, folder: PathBuf) {
        self.recent_folders.retain(|f| f != &folder);
        self.recent_folders.insert(0, folder);
        self.recent_folders.truncate(15);
    }
}
