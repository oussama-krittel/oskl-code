use super::*;

impl PreviewView {
    pub(super) fn source_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (version, row) = self.source.as_ref().map(|e| (e.read(cx).buf.version(), e.read(cx).cursor_rc().0)).unzip();
        // The cursor went to another line: the page follows (once it has been read, if the text changed too).
        if self.kind == Kind::Markdown && row.is_some() && self.followed != row {
            self.followed = row;
            self.follow = row;
            if version == self.version {
                self.follow_line(row.unwrap_or(0), cx);
                self.follow = None;
            }
        }
        if version == self.version {
            return;
        }
        // Once typing pauses for a moment.
        self.refresh_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            this.update_in(cx, |view, window, cx| view.refresh(window, cx)).ok();
        }));
    }

    /// The text is open in an editor now: the page follows what's typed there.
    pub fn attach(&mut self, editor: Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        if self.source.as_ref() == Some(&editor) {
            return;
        }
        self._sub = Some(cx.observe_in(&editor, window, |view, _, window, cx| view.source_changed(window, cx)));
        self.followed = Some(editor.read(cx).cursor_rc().0);
        self.source = Some(editor);
        self.kept = None;
        self.rebuild(cx);
    }

    /// The text's tab is gone: from now on the page shows the file, and follows it on disk.
    pub fn detach(&mut self, cx: &mut Context<Self>) {
        (self.source, self._sub, self.refresh_task) = (None, None, None);
        (self.followed, self.follow) = (None, None);
        self.rebuild(cx);
    }

    /// Re-reads the text (or picture) and redraws.
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.version = self.source.as_ref().map(|e| e.read(cx).buf.version());
        match self.kind {
            Kind::Diagram => self.draw_diagram(window, cx),
            Kind::Markdown => {
                self.theme = theme::current();
                // Each diagram's stand-in is kept until the diagram itself has loaded.
                let ready = self.ready.borrow();
                let prev = diagram_order(&self.blocks)
                    .into_iter()
                    .map(|d| d.map(|mut d| {
                        if ready.contains_key(&d.path) {
                            d.stand_in = None;
                        }
                        d
                    }))
                    .collect();
                drop(ready);
                PREVIOUS.with(|p| *p.borrow_mut() = prev);
                let (blocks, lines) = parse_page(&self.text(cx));
                (self.blocks, self.lines) = (Rc::new(blocks), lines);
                let index = Index::of(&self.blocks);
                self.heights.borrow_mut().follow(&self.index, &index);
                self.index = Rc::new(index);
                self.collect_hits();
                PREVIOUS.with(|p| p.borrow_mut().clear());
                self.draw_pending_diagrams(cx);
                let now = diagram_files(&self.blocks);
                for old in self.diagrams.iter().filter(|p| !now.contains(p)) {
                    forget_diagram(old, window, cx);
                    self.ready.borrow_mut().remove(old);
                    self.boxes.borrow_mut().remove(old);
                }
                self.diagrams = now;
                // The cursor moved while the text was changing: its place is known now.
                if let Some(row) = self.follow.take() {
                    self.follow_line(row, cx);
                }
            }
            // Drawn from a snapshot while it's edited, or when it's a fragment without its <svg>.
            Kind::Svg if self.source.is_some() || std::fs::read_to_string(&self.path).is_ok_and(|t| !has_svg_root(&t)) => {
                let raw = self.text(cx);
                let fragment = !has_svg_root(&raw);
                let text = if fragment { wrap_svg_fragment(&raw) } else { raw.clone() };
                let file = std::env::temp_dir().join(format!("oskl-svg-{}-{:x}.svg", std::process::id(), hash(&text)));
                if Some(&file) != self.snapshot.as_ref() && std::fs::write(&file, &text).is_ok() {
                    if let Some(old) = self.snapshot.replace(file.clone()) {
                        release(&old, window, cx);
                        std::fs::remove_file(old).ok();
                    }
                    self.shown = file;
                }
                self.info = format!("SVG{} · {}", if fragment { " fragment (no <svg> element: drawn in one sized to it)" } else { "" }, human_size(raw.len() as u64));
            }
            Kind::Table => {
                // Read (and split into rows) off the main thread: a big file takes a moment.
                let (path, text) = (self.path.clone(), self.source.as_ref().map(|e| e.read(cx).text()));
                let read = cx.background_executor().spawn(async move { crate::table::Sheet::delimited(&path, text) });
                self.table_task = Some(cx.spawn(async move |this, cx| {
                    let sheet = read.await;
                    this.update(cx, |v, cx| {
                        match sheet {
                            Ok(sheet) => match &v.table {
                                Some(t) => t.update(cx, |t, cx| t.replace(vec![sheet], cx)),
                                None => v.table = Some(cx.new(|cx| crate::table::TableView::new(vec![sheet], true, cx))),
                            },
                            Err(e) => v.info = e.to_string(),
                        }
                        cx.notify();
                    })
                    .ok();
                }));
            }
            Kind::Sheet => {
                let path = self.path.clone();
                let read = cx.background_executor().spawn(async move { crate::xlsx::read(&path).map(|sheets| sheets.into_iter().map(crate::table::Sheet::spreadsheet).collect::<Vec<_>>()) });
                self.table_task = Some(cx.spawn(async move |this, cx| {
                    let book = read.await;
                    this.update(cx, |v, cx| {
                        match book {
                            Ok(sheets) => match &v.table {
                                Some(t) => t.update(cx, |t, cx| t.replace(sheets, cx)),
                                None => v.table = Some(cx.new(|cx| crate::table::TableView::new(sheets, false, cx))),
                            },
                            Err(e) => v.info = format!("Can't show this workbook: {e}."),
                        }
                        cx.notify();
                    })
                    .ok();
                }));
            }
            Kind::Doc => {
                // Read off the main thread (its pictures are unzipped to a temporary folder).
                let (path, text) = (self.path.clone(), cx.text_system().clone());
                let read = cx.background_executor().spawn(async move {
                    let slides = path.extension().is_some_and(|e| e.to_ascii_lowercase().to_string_lossy().starts_with('p'));
                    if slides { crate::pptx::read(&path, text) } else { crate::docx::read(&path, text) }
                });
                self.table_task = Some(cx.spawn(async move |this, cx| {
                    let doc = read.await;
                    this.update(cx, |v, cx| {
                        match &v.doc {
                            Some(d) => d.update(cx, |d, cx| d.replace(doc, cx)),
                            None => v.doc = Some(cx.new(|_| crate::pages::PagesView::new(doc))),
                        }
                        cx.notify();
                    })
                    .ok();
                }));
            }
            Kind::Pdf => match &self.pdf {
                Some(p) => p.update(cx, |p, cx| p.reload(cx)),
                None => {
                    let path = self.path.clone();
                    self.pdf = Some(cx.new(|cx| crate::pdf::PdfView::new(path, cx)));
                }
            },
            Kind::Svg | Kind::Image => {
                // The file changed on disk: drop the picture decoded from the old one.
                release(&self.shown, window, cx);
                self.info = file_info(&self.path);
            }
        }
        cx.notify();
    }

    /// The wheel turned with ⌘ held (Ctrl elsewhere): a mouse's pinch.
    pub(super) fn wheel(&mut self, ev: &gpui::ScrollEvent, cx: &mut Context<Self>) -> bool {
        self.pinch(crate::pinch::Pinch { magnify: crate::pinch::wheel(&ev.delta) - 1., at: ev.position }, cx)
    }

    /// ⌘= and ⌘−: a step bigger or smaller, around the middle. Whether anything changed.
    pub fn zoom_step(&mut self, bigger: bool, cx: &mut Context<Self>) -> bool {
        let area = match self.kind {
            Kind::Doc => self.doc.as_ref().map(|d| d.read(cx).area.get()),
            Kind::Pdf => self.pdf.as_ref().map(|p| p.read(cx).area.get()),
            Kind::Table | Kind::Sheet => self.table.as_ref().map(|t| t.read(cx).area.get()),
            _ => Some(self.area.get()),
        };
        let Some(area) = area else { return false };
        let step = if matches!(self.kind, Kind::Image | Kind::Svg | Kind::Diagram) { ZOOM_STEP } else { PAGE_ZOOM_STEP };
        let was = self.shown_zoom(cx);
        self.pinch(crate::pinch::Pinch { magnify: if bigger { step } else { 1. / step } - 1., at: area.center() }, cx);
        self.shown_zoom(cx) != was
    }

    /// A rendered Markdown page.
    pub fn is_page(&self) -> bool {
        self.kind == Kind::Markdown
    }

    /// How much what's shown is zoomed.
    pub fn shown_zoom(&self, cx: &App) -> f32 {
        match self.kind {
            Kind::Doc => self.doc.as_ref().map_or(1., |d| d.read(cx).zoom),
            Kind::Pdf => self.pdf.as_ref().map_or(1., |p| p.read(cx).zoom),
            Kind::Table | Kind::Sheet => self.table.as_ref().map_or(1., |t| t.read(cx).zoom),
            _ => self.zoom,
        }
    }

    /// A trackpad pinch over the page: zooms all of it (text, tables, code, diagrams), keeping
    /// the spot under the fingers where it is. Returns whether this preview took it.
    pub fn pinch(&mut self, p: crate::pinch::Pinch, cx: &mut Context<Self>) -> bool {
        if self.kind == Kind::Doc {
            let Some(v) = self.doc.clone().filter(|v| v.read(cx).area.get().contains(&p.at)) else { return false };
            v.update(cx, |v, cx| v.zoom_at(p.at, 1. + p.magnify, cx));
            return true;
        }
        if self.kind == Kind::Pdf {
            let Some(v) = self.pdf.clone().filter(|v| v.read(cx).area.get().contains(&p.at)) else { return false };
            v.update(cx, |v, cx| v.zoom_at(p.at, 1. + p.magnify, cx));
            return true;
        }
        if matches!(self.kind, Kind::Table | Kind::Sheet) {
            let Some(t) = self.table.clone().filter(|t| t.read(cx).area.get().contains(&p.at)) else { return false };
            t.update(cx, |t, cx| t.zoom_at(p.at, 1. + p.magnify, cx));
            return true;
        }
        let area = self.area.get();
        if !area.contains(&p.at) {
            return false;
        }
        if self.kind != Kind::Markdown {
            self.zoom_at(p.at, 1. + p.magnify, cx);
            return true;
        }
        let old = self.zoom;
        // 100% is as small as it gets: it's a magnifier, the page itself never changes.
        let new = (old * (1. + p.magnify)).clamp(1., PAGE_ZOOM_MAX);
        if (new - old).abs() < 1e-4 {
            return true;
        }
        if self.locked_w.is_none() {
            self.locked_w = Some(self.page_w.get() / old);
        }
        // The page is laid out centered at 100%: where it starts then, to scroll from there.
        let lead = if old <= 1. { ((area.size.width / gpui::px(1.) - self.page_w.get()) / 2.).max(0.) } else { 0. };
        self.zoom = new;
        // Sharp pictures for this zoom once the fingers pause.
        self.sharpen_soon(cx);
        // The spot under the fingers stays there: it moves out by the zoom, the scroll follows.
        let off = self.scroll.offset();
        let k = new / old;
        let rel = p.at - area.origin;
        let x = (rel.x - off.x - gpui::px(lead)) * k;
        let y = (rel.y - off.y) * k;
        let to = point((rel.x - x).min(gpui::px(0.)), (rel.y - y).min(gpui::px(0.)));
        self.scroll.set_offset(to);
        if new <= 1. {
            // Back to the page as it was.
            self.locked_w = None;
            self.scroll.set_offset(point(gpui::px(0.), to.y));
        }
        cx.notify();
        true
    }

    /// What it shows has been read (tests).
    #[cfg(test)]
    pub fn is_loaded(&self) -> bool {
        match self.kind {
            Kind::Table | Kind::Sheet => self.table.is_some(),
            Kind::Doc => self.doc.is_some(),
            _ => true,
        }
    }

    /// Shows a sheet by its number, or a page (tests).
    #[cfg(test)]
    pub fn go_to(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some(d) = &self.doc {
            d.update(cx, |d, cx| d.show(n, cx));
        }
        if let Some(t) = &self.table {
            t.update(cx, |t, cx| {
                t.current = n % 100;
                t.scroll_paper(0., -((n / 100) as f32) * 100.);
                t.sel = Some((2, 1));
                cx.notify();
            });
        }
    }

    /// The table view (tests).
    #[cfg(test)]
    pub fn table(&self) -> Option<Entity<crate::table::TableView>> {
        self.table.clone()
    }

    /// A PDF's page count (tests).
    #[cfg(test)]
    pub fn pdf_pages(&self, cx: &App) -> Option<usize> {
        self.pdf.as_ref().map(|p| p.read(cx).pages())
    }

    /// The table's rows and zoom (tests).
    #[cfg(test)]
    pub fn table_state(&self, cx: &App) -> Option<(usize, usize, f32)> {
        self.table.as_ref().map(|t| {
            let t = t.read(cx);
            (t.sheets[0].rows(), t.sheets[0].cols(), t.zoom)
        })
    }

    /// The page's zoom (tests).
    #[cfg(test)]
    pub fn page_zoom(&self) -> f32 {
        self.zoom
    }

    /// How many diagram pictures are decoded now (tests).
    #[cfg(test)]
    /// Diagrams shown as a placeholder, waiting to be drawn (tests).
    #[cfg(test)]
    pub fn diagrams_waiting(&self) -> usize {
        diagram_order(&self.blocks).iter().filter(|d| d.is_none()).count()
    }

    /// The diagram files on the page (tests).
    #[cfg(test)]
    pub fn diagrams_shown(&self) -> Vec<PathBuf> {
        self.diagrams.clone()
    }

    #[cfg(test)]
    pub fn pictures_decoded(&self) -> usize {
        self.decoded.len()
    }

    /// Scrolls the page to `y` from the top (tests).
    #[cfg(test)]
    pub fn scroll_page_to(&mut self, y: f32, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(gpui::px(0.), gpui::px(-y)));
        cx.notify();
    }

    /// How far the page scrolls each way, and how far it can (tests).
    #[cfg(test)]
    pub fn page_scroll(&self) -> (Point<Pixels>, Point<Pixels>) {
        (self.scroll.offset(), self.scroll.max_offset())
    }

    pub(super) fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        // Same place in the text, at its normal size.
        let off = self.scroll.offset();
        self.scroll.set_offset(point(gpui::px(0.), off.y / self.zoom));
        self.zoom = 1.;
        self.sharp_zoom = 1.;
        self.locked_w = None;
        cx.notify();
    }

    /// Draws the diagrams the page is waiting for off the main thread, from the top, a few at
    /// once (the rest of the app needs the processor too); the page is rebuilt as each is ready.
    pub(super) fn draw_pending_diagrams(&mut self, cx: &mut Context<Self>) {
        let jobs: std::collections::VecDeque<DiagramJob> = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut())).into();
        let workers = jobs.len().min(4);
        let jobs = Arc::new(std::sync::Mutex::new(jobs));
        for _ in 0..workers {
            let jobs = jobs.clone();
            cx.spawn(async move |this, cx| {
                loop {
                    let Some(job) = jobs.lock().unwrap().pop_front() else { break };
                    let _ = cx.background_executor().spawn(async move { job.draw() }).await;
                    if this.update(cx, |v, cx| v.rebuild(cx)).is_err() {
                        // The page was closed: the ones left can be asked for again.
                        for left in jobs.lock().unwrap().drain(..) {
                            DRAWING.lock().unwrap().remove(&left.key);
                        }
                    }
                }
            })
            .detach();
        }
    }

    /// Pictures on the web the page shows (README badges, screenshots): downloaded once, off the
    /// main thread, into a cache; the page is drawn again with them.
    pub(super) fn fetch_remote_images(&mut self, cx: &mut Context<Self>) {
        for url in REMOTE_WANTED.with(|w| std::mem::take(&mut *w.borrow_mut())) {
            if !REMOTE_BUSY.lock().unwrap().insert(url.clone()) {
                continue;
            }
            let file = remote_image_file(&url);
            let get = cx.background_executor().spawn(async move {
                // A panic in a background task aborts the app: a picture that can't be fetched just isn't shown.
                let ok = std::panic::catch_unwind(|| download_image(&url, &file)).unwrap_or(false);
                REMOTE_BUSY.lock().unwrap().remove(&url);
                if !ok {
                    REMOTE_FAILED.lock().unwrap().insert(url);
                }
                ok
            });
            cx.spawn(async move |this, cx| {
                if get.await {
                    this.update(cx, |v, cx| v.rebuild(cx)).ok();
                }
            })
            .detach();
        }
    }

    /// Files changed: the page is built again, and the links to it looked for again.
    pub fn mark_stale(&mut self, cx: &mut Context<Self>) {
        self.load_links(cx);
        self.rebuild(cx);
    }

    /// Builds the page again, with a picture that is ready now.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.stale = true;
        cx.notify();
    }

    /// Looks for the pages that link to this one (off the UI thread); the page lists them at its end.
    pub(super) fn load_links(&mut self, cx: &mut Context<Self>) {
        if self.kind != Kind::Markdown || self.rev.is_some() {
            return;
        }
        let page = self.path.clone();
        let work = cx.background_executor().spawn(async move { crate::md_links::linked_from(&page) });
        self.linked_task = Some(cx.spawn(async move |this, cx| {
            let found = work.await;
            this.update(cx, |v, cx| {
                if v.linked != found {
                    v.linked = found;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Frees the decoded picture (the tab is closing).
    pub fn release(&mut self, window: &mut Window, cx: &mut App) {
        release(&self.shown, window, cx);
        for d in std::mem::take(&mut self.diagrams) {
            forget_diagram(&d, window, cx);
        }
        self.decoded.clear();
        self.images.update(cx, |c, cx| c.clear(window, cx));
        give_memory_back();

    }
}
