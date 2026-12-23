//! Markdown in the text editor: ⌘B / ⌘I, Tab in tables, pictures pasted or dropped, `[[wikilinks]]`
//! and focus mode. A child of `editor` (the text edits themselves are in `md_write`).

use super::*;
use crate::{md_links, md_write};
use std::path::Path;
use std::cell::Cell as StdCell;

actions!(markdown, [MdBold, MdItalic]);

// Focus mode: every editor dims all but the paragraph with the cursor and keeps that line in
// the middle. One switch for all the editors (the interface lives on one thread).
thread_local! {
    static FOCUS: StdCell<bool> = const { StdCell::new(false) };
}

fn focus_on() -> bool {
    FOCUS.with(StdCell::get)
}

/// Flips focus mode; whether it's on now.
pub fn toggle_focus() -> bool {
    let on = !focus_on();
    FOCUS.with(|f| f.set(on));
    on
}

#[derive(Default)]
pub struct State {
    /// What the last frame knew of focus mode, to centre the cursor line when it changes.
    focus_seen: bool,
    /// The rows that stay lit in focus mode (the cursor's paragraph); None when it's off.
    lit: Option<Range<usize>>,
    /// How tall the text area was drawn (tests).
    height: f32,
}

/// The rows of the paragraph around `row`: the lines up to the blank ones. A blank row is its own.
fn paragraph(b: &Buffer, row: usize) -> Range<usize> {
    let blank = |r: usize| b.line(r).trim().is_empty();
    if blank(row) {
        return row..row + 1;
    }
    let (mut a, mut z) = (row, row);
    while a > 0 && !blank(a - 1) {
        a -= 1;
    }
    while z + 1 < b.line_count() && !blank(z + 1) {
        z += 1;
    }
    a..z + 1
}

/// What is typed after `[[` on a line (up to the cursor), when the cursor is inside one.
fn wiki_prefix(before: &str) -> Option<&str> {
    let at = before.rfind("[[")?;
    let typed = &before[at + 2..];
    (!typed.contains([']', '[', '|', '#'])).then_some(typed)
}

impl Editor {
    /// A Markdown file in a full editor: where the writing helpers work.
    pub(super) fn is_markdown(&self) -> bool {
        self.lang == Some(Lang::Markdown) && self.mode == EditorMode::Full
    }

    pub(super) fn md_bold(&mut self, _: &MdBold, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |b| md_write::toggle_mark(b, "**"));
    }

    pub(super) fn md_italic(&mut self, _: &MdItalic, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |b| md_write::toggle_mark(b, "_"));
    }

    /// Tab / ⇧Tab in a Markdown table: the next / previous cell. False outside one.
    pub(super) fn md_table_tab(&mut self, back: bool, cx: &mut Context<Self>) -> bool {
        if !self.is_markdown() || self.read_only || !md_write::table_tab(&mut self.buf, back) {
            return false;
        }
        self.after_edit(cx);
        true
    }

    /// ⌘V with a picture on the clipboard (a screenshot, or a file copied in Finder): it's saved
    /// in `assets/` beside the page and its Markdown goes in. False: paste as usual.
    pub(super) fn md_paste_picture(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_markdown() || self.read_only || self.path.is_none() {
            return false;
        }
        let Some(clip) = cx.read_from_clipboard() else { return false };
        let has_text = clip.entries().iter().any(|e| matches!(e, ClipboardEntry::String(s) if !s.text().is_empty()));
        let files: Vec<PathBuf> = clip.entries().iter().filter_map(|e| if let ClipboardEntry::ExternalPaths(p) = e { Some(p.paths().to_vec()) } else { None }).flatten().collect();
        if !files.is_empty() {
            return files.iter().all(|f| md_write::is_picture(f)) && self.md_insert_pictures(&files, cx);
        }
        let picture = clip.entries().iter().find_map(|e| if let ClipboardEntry::Image(i) = e { Some(i.clone()) } else { None });
        // Text copied from a page has a picture of it too: the text is what's wanted.
        let Some(picture) = picture.filter(|_| !has_text) else { return false };
        let page = self.path.clone().unwrap_or_default();
        let (bytes, ext) = match picture.format {
            ImageFormat::Png => (picture.bytes, "png"),
            ImageFormat::Jpeg => (picture.bytes, "jpg"),
            ImageFormat::Gif => (picture.bytes, "gif"),
            ImageFormat::Webp => (picture.bytes, "webp"),
            ImageFormat::Svg => (picture.bytes, "svg"),
            // macOS puts screenshots and copied images on the clipboard as TIFF: pages show PNG.
            _ => match tiff_to_png(&picture.bytes) {
                Some(png) => (png, "png"),
                None => return false,
            },
        };
        match md_write::save_picture(&page, &bytes, ext) {
            Ok(md) => self.edit(cx, |b| b.insert(&md)),
            Err(e) => cx.emit(EditorEvent::Notice(format!("Can't save the picture: {e}"))),
        }
        true
    }

    /// Picture files (dropped in, or copied in Finder) copied into `assets/` beside the page, their
    /// Markdown (one per line) inserted at the cursor. False when this isn't a page to write in.
    pub fn md_insert_pictures(&mut self, files: &[PathBuf], cx: &mut Context<Self>) -> bool {
        let Some(page) = self.path.clone().filter(|_| self.is_markdown() && !self.read_only) else { return false };
        let mut lines = Vec::new();
        for f in files.iter().filter(|f| md_write::is_picture(f)) {
            match md_write::copy_picture(&page, f) {
                Ok(md) => lines.push(md),
                Err(e) => cx.emit(EditorEvent::Notice(format!("Can't copy {}: {e}", f.display()))),
            }
        }
        if lines.is_empty() {
            return false;
        }
        let md = lines.join("\n");
        self.buf.single_cursor();
        self.edit(cx, |b| b.insert(&md));
        true
    }

    /// The `[[…]]` under `pos`: its range in the buffer and the page it leads to, if there is one.
    pub fn md_wiki_range(&self, pos: usize) -> Option<(Range<usize>, Option<crate::definition::Target>)> {
        if !self.is_markdown() {
            return None;
        }
        let (row, col) = self.buf.pos_to_rc(pos);
        let (cols, name, heading) = md_links::wiki_at(&self.buf.line(row), col)?;
        let start = self.buf.line_start(row);
        let here = self.path.clone()?;
        let page = if name.is_empty() { Some(here.clone()) } else { md_links::resolve(here.parent()?, &name) };
        let target = page.map(|path| {
            let text = if path == here { self.buf.text() } else { std::fs::read_to_string(&path).unwrap_or_default() };
            let row = heading.as_deref().and_then(|h| md_links::heading_row(&text, h)).unwrap_or(0);
            crate::definition::Target { path, row, col: 0 }
        });
        Some((start + cols.start..start + cols.end, target))
    }

    /// ⌘-click / F12 on a wikilink. False when `pos` isn't on one.
    pub(super) fn md_wiki_go(&mut self, pos: usize, cx: &mut Context<Self>) -> bool {
        let Some((_, target)) = self.md_wiki_range(pos) else { return false };
        match target {
            Some(t) => self.land(t, cx),
            None => cx.emit(EditorEvent::Notice("No Markdown page of that name in the project".into())),
        }
        true
    }

    /// After a character typed: `[[` suggests the project's Markdown pages. False: carry on as usual.
    pub(super) fn md_after_type(&mut self) -> bool {
        if !self.is_markdown() || !self.buf.extra.is_empty() {
            return false;
        }
        let (row, col) = self.cursor_rc();
        let line = self.buf.line(row);
        let before: String = line.chars().take(col).collect();
        let Some(prefix) = wiki_prefix(&before).map(str::to_string) else {
            if self.completion.as_ref().is_some_and(|c| matches!(c.ctx, Ctx::Custom { .. })) {
                self.completion = None;
            }
            return false;
        };
        let Some(dir) = self.path.as_deref().and_then(Path::parent) else { return false };
        // `]]` typed ahead by the closing brackets stays; otherwise the choice brings its own.
        let suffix = if line.chars().skip(col).take(2).collect::<String>() == "]]" { "" } else { "]]" };
        let mut names: Vec<String> = md_links::notes(&md_links::project_root(dir)).iter().filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_string())).collect();
        names.sort();
        names.dedup();
        let items: Vec<Item> = names.into_iter().map(|label| Item { label, kind: Kind::File, suffix, back: 0 }).collect();
        let shown = complete::filter(&items, &prefix, 60);
        self.completion = (!shown.is_empty()).then_some(Completion { ctx: Ctx::Custom { prefix }, items, shown, sel: 0 });
        true
    }

    /// A page chosen from the `[[` list: the cursor goes past the `]]` that were there already.
    pub(super) fn md_after_accept(&mut self) {
        if !self.is_markdown() {
            return;
        }
        let (row, col) = self.cursor_rc();
        let line = self.buf.line(row);
        let before: String = line.chars().take(col).collect();
        if before.rfind("[[").is_some_and(|at| !before[at..].contains("]]")) && line.chars().skip(col).take(2).collect::<String>() == "]]" {
            self.buf.sel = Sel::at(self.buf.sel.head + 2);
        }
    }

    /// Each frame: which paragraph stays lit in focus mode, and the cursor line centred when it
    /// was just switched on.
    pub(super) fn md_focus_frame(&mut self, height: f32) {
        self.md.height = height;
        let on = focus_on() && self.mode == EditorMode::Full;
        if on != self.md.focus_seen {
            self.md.focus_seen = on;
            self.autoscroll = Some(false);
        }
        self.md.lit = on.then(|| paragraph(&self.buf, self.buf.pos_to_rc(self.buf.sel.head).0));
    }

    /// Whether focus mode dims this row.
    pub(super) fn md_dimmed(&self, row: usize) -> bool {
        self.md.lit.as_ref().is_some_and(|r| !r.contains(&row))
    }

    /// Whether focus mode dims a row, and how tall the text area is (tests).
    #[cfg(test)]
    pub fn is_dimmed(&self, row: usize) -> bool {
        self.md_dimmed(row)
    }

    #[cfg(test)]
    pub fn view_height(&self) -> f32 {
        self.md.height
    }

    /// Focus mode keeps the cursor's line in the middle (typewriter scrolling).
    pub(super) fn md_typewriter(&self) -> bool {
        self.md.lit.is_some()
    }
}

/// TIFF bytes as PNG.
#[cfg(not(target_os = "macos"))]
fn tiff_to_png(tiff: &[u8]) -> Option<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::load_from_memory_with_format(tiff, image::ImageFormat::Tiff).ok()?.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// TIFF bytes as PNG, through macOS's own `sips`.
#[cfg(target_os = "macos")]
fn tiff_to_png(tiff: &[u8]) -> Option<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("oskl-paste-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let (from, to) = (dir.join("in.tiff"), dir.join("out.png"));
    std::fs::write(&from, tiff).ok()?;
    let ok = std::process::Command::new("/usr/bin/sips").args(["-s", "format", "png"]).arg(&from).arg("--out").arg(&to).output().is_ok_and(|o| o.status.success());
    let png = ok.then(|| std::fs::read(&to).ok()).flatten();
    std::fs::remove_dir_all(&dir).ok();
    png
}

#[cfg(test)]
mod tests {
    use super::{paragraph, wiki_prefix};
    use crate::buffer::Buffer;

    #[test]
    fn focus_keeps_one_paragraph_lit() {
        let b = Buffer::new("a\nb\n\nc\nd\ne\n\nf");
        assert_eq!(paragraph(&b, 1), 0..2);
        assert_eq!(paragraph(&b, 4), 3..6);
        assert_eq!(paragraph(&b, 2), 2..3, "a blank line is its own");
        assert_eq!(paragraph(&b, 7), 7..8);
    }

    #[test]
    fn typing_after_double_brackets_finds_the_name() {
        assert_eq!(wiki_prefix("see [[pla"), Some("pla"));
        assert_eq!(wiki_prefix("see [["), Some(""));
        assert_eq!(wiki_prefix("see [[done]] and [x"), None);
        assert_eq!(wiki_prefix("see [[a#"), None);
    }
}
