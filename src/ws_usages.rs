//! Find usages, from the editor to the sidebar's Usages tab. A child of `workspace`.

use super::*;
use crate::definition::Target;
use crate::usages::{self, Ask};
use crate::usages_panel::UsagesEvent;

/// Where `name` is now in `text`, from where it was: there still, or the nearest line that has it.
fn moved(text: &str, name: &str, row: usize, col: usize) -> Option<(usize, usize)> {
    let word = regex::Regex::new(&format!(r"(?:^|[^\w$])({})(?:[^\w$]|$)", regex::escape(name))).ok()?;
    let near = |line: usize| {
        let l = text.lines().nth(line)?;
        let cols = word.captures_iter(l).filter_map(|c| c.get(1)).map(|m| l[..m.start()].chars().count());
        cols.min_by_key(|c| c.abs_diff(col)).map(|c| (line, c))
    };
    let lines = text.lines().count();
    (0..=lines.max(row)).find_map(|d| near(row + d).or_else(|| row.checked_sub(d).and_then(near)))
}

impl Workspace {
    pub(super) fn usages_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_editor() {
            Some(ed) => {
                let pos = ed.read(cx).buf.sel.head;
                self.find_usages(&ed, pos, window, cx);
            }
            None => self.flash("Open a file and put the cursor on a name first".into(), false, cx),
        }
    }

    pub(super) fn find_usages(&mut self, editor: &Entity<Editor>, pos: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ed = editor.read(cx);
        let Some(file) = ed.path.clone().filter(|p| usages::knows(p)) else {
            return self.flash("Find usages works in JavaScript, TypeScript, Java, Rust, C and C++ files".into(), false, cx);
        };
        if !matches!(crate::definition::hit_at(&ed.buf, pos), Some(crate::definition::Hit::Name(..))) {
            return self.flash("Put the cursor on a name first".into(), false, cx);
        }
        let (text, (row, col)) = (ed.buf.text(), ed.buf.pos_to_rc(pos));
        self.look_for_usages(text, pos, Target { path: file, row, col }, window, cx);
    }

    /// Refresh: from where the definition is now.
    pub(super) fn usages_again(&mut self, ev: &UsagesEvent, window: &mut Window, cx: &mut Context<Self>) {
        let UsagesEvent::Again(t) = ev;
        let Some(text) = self.unsaved(cx).remove(&t.path).or_else(|| std::fs::read_to_string(&t.path).ok().map(|t| t.replace("\r\n", "\n"))) else {
            return self.flash(format!("{} isn't there any more", ui::file_name(&t.path.to_string_lossy())), true, cx);
        };
        let name = self.usages.read(cx).found.name.clone();
        let (row, col) = if name.is_empty() { (t.row, t.col) } else {
            match moved(&text, &name, t.row, t.col) {
                Some(at) => at,
                None => return self.flash(format!("{name} isn't in {} any more", ui::file_name(&t.path.to_string_lossy())), true, cx),
            }
        };
        let pos = crate::buffer::Buffer::new(&text).rc_to_pos(row, col);
        self.look_for_usages(text, pos, Target { path: t.path.clone(), row, col }, window, cx);
    }

    fn look_for_usages(&mut self, text: String, pos: usize, from: Target, window: &mut Window, cx: &mut Context<Self>) {
        let ask = Ask { text, pos, file: from.path.clone(), roots: self.roots(cx), unsaved: self.unsaved(cx) };
        self.usages.update(cx, |p, cx| p.look(ask, from, cx));
        self.side = Side::Usages;
        self.focus_sidebar(window, cx);
    }

    /// The files open with changes not saved, as they are in the editor.
    fn unsaved(&self, cx: &App) -> std::collections::HashMap<PathBuf, String> {
        self.tabs
            .iter()
            .filter_map(|t| match &t.kind {
                TabKind::Editor(e) => Some(e.clone()),
                TabKind::DiffEdit(d) => Some(d.read(cx).right.clone()),
                _ => None,
            })
            .filter_map(|e| {
                let e = e.read(cx);
                e.buf.is_dirty().then(|| Some((e.path.clone()?, e.buf.text()))).flatten()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::moved;

    #[test]
    fn a_name_is_followed_to_the_nearest_line_that_has_it() {
        let text = "// go\n\nfn gone() {}\nfn go() {}\n";
        assert_eq!(moved(text, "go", 3, 3), Some((3, 3)));
        assert_eq!(moved(text, "go", 2, 3), Some((3, 3)), "a line was added above it");
        assert_eq!(moved(text, "go", 40, 0), Some((3, 3)));
        assert_eq!(moved(text, "nothing", 0, 0), None);
    }
}
