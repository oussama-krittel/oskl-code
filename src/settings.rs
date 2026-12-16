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
    /// The enclosing function, class or heading lines stay pinned at the top of the editor.
    pub sticky_scroll: bool,
    /// Markdown files open as pages to read (the text is a switch away).
    pub markdown_pages: bool,
    /// Diffs show only the changes and a few lines around them.
    pub diff_changes_only: bool,
    /// Diffs show both versions in one column instead of side by side.
    pub diff_inline: bool,
    /// A macOS notification when a review is asked of you, checks finish on your pull request or
    /// someone comments on it.
    pub pr_notify: bool,
    /// The window's surface (sidebar, toolbar, gaps) lets the desktop show through, blurred.
    pub recent_folders: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { sidebar_right: false, font_size: 12., blame_default: false, autosave: true, checks: true, format_on_save: true, word_wrap: false, minimap: true, sticky_scroll: true, markdown_pages: !cfg!(test), diff_changes_only: false, diff_inline: false, pr_notify: true, recent_folders: Vec::new() }
    }
}

/// Interface zoom range and step (⌘⇧+ / ⌘⇧−).
pub const UI_ZOOM_MIN: f32 = 0.7;
pub const UI_ZOOM_MAX: f32 = 1.6;
pub const UI_ZOOM_STEP: f32 = 0.1;

fn path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/oskl/settings"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Self::default();
        let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else {
            // A first start: the look the app is designed in.
            #[cfg(not(test))]
            crate::theme::set(crate::theme::Theme::from_id("graphite"));
            return s;
        };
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
                "stickyscroll" => s.sticky_scroll = v != "off",
                "mdpages" => s.markdown_pages = v != "off",
                "changesonly" => s.diff_changes_only = v == "on",
                "diffinline" => s.diff_inline = v == "on",
                "prnotify" => s.pr_notify = v != "off",
                // App-wide, so kept where every window reads them (not per window).
                "theme" => crate::theme::set(crate::theme::Theme::from_id(v)),
                "ui_zoom" => crate::ui::set_scale(v.parse::<f32>().unwrap_or(1.).clamp(UI_ZOOM_MIN, UI_ZOOM_MAX)),
                "recent" => s.recent_folders.push(PathBuf::from(v)),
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
            "v = 2\nsidebar = {}\nfont_size = {}\nblame = {}\nautosave = {}\nchecks = {}\nformatonsave = {}\nwrap = {}\nminimap = {}\nstickyscroll = {}\nmdpages = {}\nchangesonly = {}\ndiffinline = {}\nprnotify = {}\ntheme = {}\nui_zoom = {:.2}\n",
            if self.sidebar_right { "right" } else { "left" },
            self.font_size,
            if self.blame_default { "on" } else { "off" },
            if self.autosave { "on" } else { "off" },
            if self.checks { "on" } else { "off" },
            if self.format_on_save { "on" } else { "off" },
            if self.word_wrap { "on" } else { "off" },
            if self.minimap { "on" } else { "off" },
            if self.sticky_scroll { "on" } else { "off" },
            if self.markdown_pages { "on" } else { "off" },
            if self.diff_changes_only { "on" } else { "off" },
            if self.diff_inline { "on" } else { "off" },
            if self.pr_notify { "on" } else { "off" },
            crate::theme::current().id(),
            crate::ui::scale(),
        );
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
