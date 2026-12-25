//! Markdown in the workspace: focus mode, exporting a page as HTML or PDF, pictures dropped on a
//! page. A child of `workspace`.

use super::*;

impl Workspace {
    /// The Markdown page in front, as a file: its path and its text as it is now (unsaved typing
    /// included), whether it's shown as text or rendered.
    pub(super) fn markdown_page(&self, cx: &App) -> Option<(PathBuf, String)> {
        match &self.tabs.get(self.active?)?.kind {
            TabKind::Editor(e) => {
                let e = e.read(cx);
                let path = e.path.clone().filter(|p| preview::is_markdown(p))?;
                Some((path, e.text()))
            }
            TabKind::Preview(v) => {
                let v = v.read(cx);
                (v.kind == preview::Kind::Markdown && v.rev.is_none()).then(|| (v.path.clone(), v.text(cx)))
            }
            _ => None,
        }
    }

    pub(super) fn toggle_focus_mode(&mut self, _: &ToggleFocusMode, window: &mut Window, cx: &mut Context<Self>) {
        let on = crate::editor::toggle_focus();
        self.flash(format!("Focus mode {}", if on { "on: the paragraph you write in stays lit" } else { "off" }), false, cx);
        window.refresh();
        cx.notify();
    }

    pub(super) fn export_html(&mut self, _: &ExportHtml, window: &mut Window, cx: &mut Context<Self>) {
        self.export_page(false, window, cx);
    }

    pub(super) fn export_pdf(&mut self, _: &ExportPdf, window: &mut Window, cx: &mut Context<Self>) {
        self.export_page(true, window, cx);
    }

    /// Asks where to save, then writes the page in front as HTML or PDF.
    fn export_page(&mut self, pdf: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((page, text)) = self.markdown_page(cx) else {
            return self.flash("Open a Markdown page to export it".into(), true, cx);
        };
        let stem = page.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "page".into());
        let ext = if pdf { "pdf" } else { "html" };
        let ask = cx.prompt_for_new_path(page.parent().unwrap_or(Path::new("/")), Some(&format!("{stem}.{ext}")));
        cx.spawn_in(window, async move |ws, cx| {
            let Ok(Ok(Some(target))) = ask.await else { return };
            ws.update(cx, |ws, cx| ws.flash(format!("Making {}…", target.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()), false, cx)).ok();
            let made = cx.background_executor().spawn({
                let target = target.clone();
                async move { crate::md_export::export(&page, &text, &target, pdf) }
            });
            let result = made.await;
            ws.update(cx, |ws, cx| match result {
                Ok(()) => ws.flash(format!("Exported {}", target.display()), false, cx),
                Err(e) => ws.flash(format!("Export failed: {e}"), true, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Picture files dropped on a Markdown page (shown as text, or rendered beside its text) go
    /// into its `assets/` folder and into the text; whatever else was dropped is handed back.
    pub(super) fn drop_pictures_on_page(&mut self, paths: Vec<PathBuf>, pane: usize, zone: DropZone, window: &mut Window, cx: &mut Context<Self>) -> Vec<PathBuf> {
        if zone != DropZone::Center || !paths.iter().any(|p| crate::md_write::is_picture(p)) {
            return paths;
        }
        // On a page alone in its tab: they go in its text, which shows where it was being read.
        if let Some(ix) = self.pane(pane).and_then(|p| p.active).and_then(|t| self.tab_ix(t))
            && self.md_page_alone(ix, cx)
        {
            self.md_text_instead(ix, window, cx);
        }
        let editor = self.pane(pane).and_then(|p| p.active).and_then(|t| self.tab_ix(t)).and_then(|ix| match &self.tabs[ix].kind {
            TabKind::Editor(e) => Some(e.clone()),
            TabKind::Preview(v) => v.read(cx).source.clone(),
            _ => None,
        });
        let Some(editor) = editor else { return paths };
        let (pictures, rest): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| crate::md_write::is_picture(p));
        if editor.update(cx, |ed, cx| ed.md_insert_pictures(&pictures, cx)) {
            return rest;
        }
        // Not a Markdown file: the pictures open as before.
        pictures.into_iter().chain(rest).collect()
    }
}
