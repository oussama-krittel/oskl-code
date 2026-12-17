//! Compare with clipboard (the file or the selection), and two files picked in the explorer:
//! both shown in the diff view, as files it reads from disk. A child of `workspace`.

use super::*;

/// Writes `text` where the diff view can read it: a file called `name` in a folder named by the
/// text's hash, so the same text is written once.
fn snapshot(name: &str, text: &str) -> Option<PathBuf> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    let file = std::env::temp_dir().join("oskl-compare").join(format!("{:x}", h.finish())).join(name);
    if !file.is_file() {
        std::fs::create_dir_all(file.parent()?).ok()?;
        std::fs::write(&file, text).ok()?;
    }
    Some(file)
}

impl Workspace {
    /// ":compare-clipboard", ⌘P, and the editor's right-click menu: the active file's text, or
    /// its selection, against the clipboard.
    pub(super) fn compare_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_editor() {
            Some(editor) => self.compare_clipboard_of(&editor, window, cx),
            None => self.flash("Open a file to compare it with the clipboard".into(), true, cx),
        }
    }

    pub(super) fn compare_clipboard_of(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return self.flash("The clipboard has no text to compare with".into(), true, cx);
        };
        let (path, selected, whole) = {
            let e = editor.read(cx);
            (e.path.clone(), e.buf.slice(e.buf.sel.range()), e.buf.text())
        };
        let selection = !selected.is_empty();
        let name = path.as_ref().and_then(|p| p.file_name()).map_or("Untitled".to_string(), |n| n.to_string_lossy().to_string());
        let shown = path.as_ref().map(|p| self.rel(p, cx)).unwrap_or_else(|| name.clone());
        let (left, right) = (snapshot("Clipboard", &clip), snapshot(if selection { "Selection" } else { &name }, if selection { &selected } else { &whole }));
        let (Some(left), Some(right)) = (left, right) else {
            return self.flash("Couldn't write the text to compare".into(), true, cx);
        };
        let spec = DiffSpec { path: shown, old_path: None, left: Rev::File(left), right: Rev::File(right), back: None };
        self.open_diff(spec, false, window, cx);
    }

    /// "Compare with Selected" in the explorer: the first file picked on the left, this one on the right.
    pub(super) fn compare_files(&mut self, a: PathBuf, b: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.rel(&b, cx);
        let spec = DiffSpec { path: shown, old_path: None, left: Rev::File(a), right: Rev::File(b), back: None };
        self.open_diff(spec, false, window, cx);
    }
}
