//! Pictures and videos on a note's page: added, made smaller in the background, decoded only near
//! the screen, and a video played in its place. A child of `page`.

use super::super::files;
use super::*;
use std::collections::HashSet;
use std::path::Path;

/// The tallest one is shown.
const TALL: f32 = 560.;

#[derive(Default)]
pub(super) struct Pics {
    /// Their own sizes, read once.
    sizes: HashMap<PathBuf, Option<(f32, f32)>>,
    /// Videos' first pictures. None: being made, or there can't be one.
    posters: HashMap<PathBuf, Option<PathBuf>>,
    /// What this frame shows.
    pub shown: HashSet<PathBuf>,
}

/// The video playing. (Only macOS plays them here.)
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) struct Film {
    src: String,
    #[cfg(target_os = "macos")]
    player: crate::video_mac::Player,
    /// Drawn in this frame: it stops when it's scrolled away.
    pub seen: bool,
    /// Moved a moment ago: its frame is on its way, though it doesn't play.
    moved: Option<Instant>,
    track: Rc<std::cell::Cell<Bounds<Pixels>>>,
}

#[cfg(all(test, target_os = "macos"))]
impl Film {
    pub fn goes(&self) -> bool {
        self.player.is_playing()
    }
}

/// The folder of the note last copied from: its pictures come along to another note.
static FROM: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

#[cfg(target_os = "macos")]
fn clock(secs: f64) -> String {
    let s = secs.max(0.) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl NotePage {
    fn dir(&self) -> PathBuf {
        self.path.parent().unwrap_or(&self.path).to_path_buf()
    }

    pub(super) fn note_copied(&self) {
        *FROM.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.dir());
    }

    /// Pictures of another note, pasted here: their files come too.
    pub(super) fn bring_files(&self, blocks: &mut [Block]) {
        let Some(from) = FROM.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|f| *f != self.dir()) else { return };
        for b in blocks {
            if let Kind::Picture(src) = &mut b.kind
                && src.starts_with("assets/")
                && !self.dir().join(&*src).exists()
                && from.join(&*src).is_file()
                && let Some(new) = md_write::copy_picture(&self.path, &from.join(&*src)).ok().and_then(|md| files::beside(&md).into_iter().next())
            {
                *src = new;
            }
        }
    }

    /// The picture the cursor is on, as a picture for other apps. False: it isn't on one.
    pub(super) fn copy_picture(&self, ix: usize, cx: &mut Context<Self>) -> bool {
        let Some(Kind::Picture(src)) = self.doc.blocks.get(ix).map(|b| &b.kind) else { return false };
        let file = self.dir().join(src);
        let format = match file.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
            Some("png") => ImageFormat::Png,
            Some("jpg" | "jpeg") => ImageFormat::Jpeg,
            Some("gif") => ImageFormat::Gif,
            Some("webp") => ImageFormat::Webp,
            Some("svg") => ImageFormat::Svg,
            _ => return false,
        };
        let Ok(bytes) = std::fs::read(file) else { return false };
        cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(format, bytes)));
        true
    }

    // ------------------------------------------------------------ adding

    /// Pictures and videos from files, copied beside the note. False: none of them is one.
    pub fn add_pictures(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) -> bool {
        let mut any = false;
        for f in paths {
            let film = files::is_video(f);
            if !film && !md_write::is_picture(f) {
                continue;
            }
            any = true;
            let ours = f.parent() == Some(self.dir().join("assets").as_path());
            if film && !ours {
                self.add_video(f.clone(), cx);
            } else if let Some(src) = md_write::copy_picture(&self.path, f).ok().and_then(|md| files::beside(&md).into_iter().next()) {
                self.put_picture(src, !film && !ours, cx);
            }
        }
        any
    }

    /// A picture from the clipboard.
    pub(super) fn keep_picture(&mut self, bytes: &[u8], ext: &str, cx: &mut Context<Self>) {
        match md_write::save_picture(&self.path, bytes, ext) {
            Ok(md) => {
                if let Some(src) = files::beside(&md).into_iter().next() {
                    self.put_picture(src, true, cx);
                }
            }
            Err(e) => self.send(NoteEvent::Say(format!("Couldn't keep the picture: {e}"), true), cx),
        }
    }

    fn put_picture(&mut self, src: String, new: bool, cx: &mut Context<Self>) {
        self.add_block(Block::new(Kind::Picture(src.clone()), Rich::default()), cx);
        if new {
            self.make_small(src, cx);
        }
    }

    /// A video can be big: copied in the background (on a Mac's own disk a copy takes no room).
    fn add_video(&mut self, from: PathBuf, cx: &mut Context<Self>) {
        let note = self.path.clone();
        let copy = cx.background_spawn(async move { md_write::copy_picture(&note, &from) });
        cx.spawn(async move |p, cx| {
            let done = copy.await;
            p.update(cx, |p, cx| match done.map(|md| files::beside(&md).into_iter().next()) {
                Ok(Some(src)) => p.put_picture(src, false, cx),
                Ok(None) => {}
                Err(e) => p.send(NoteEvent::Say(format!("Couldn't copy the video: {e}"), true), cx),
            })
            .ok();
        })
        .detach();
    }

    /// In the background: the picture just added made smaller, or let go of when the same one is
    /// here already. The page shows it meanwhile.
    fn make_small(&mut self, src: String, cx: &mut Context<Self>) {
        let (dir, file) = (self.dir(), self.dir().join(&src));
        let work = cx.background_spawn(async move {
            let small = files::shrink(&file).unwrap_or_else(|| file.clone());
            let kept = files::twin(&small).unwrap_or_else(|| small.clone());
            (file, small, kept)
        });
        cx.spawn(async move |p, cx| {
            let (file, small, kept) = work.await;
            p.update(cx, |p, cx| {
                let name = kept.strip_prefix(&dir).map(crate::system::slashed).unwrap_or_default();
                if kept != file && !name.is_empty() {
                    p.show_instead(&src, &name, cx);
                    p.save_now();
                }
                p.pics.get_mut().sizes.remove(&file);
                // Ours, made a moment ago: only the one kept stays.
                for old in [&file, &small].into_iter().filter(|f| **f != kept) {
                    std::fs::remove_file(old).ok();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Another file in place of one, on the page and in what undo goes back to.
    fn show_instead(&mut self, old: &str, new: &str, cx: &mut Context<Self>) {
        let snaps = self.undo.iter_mut().chain(&mut self.redo).map(|s| &mut s.blocks);
        for b in snaps.chain([&mut self.doc.blocks]).flatten() {
            if let Kind::Picture(s) = &mut b.kind
                && s == old
            {
                *s = new.to_string();
            }
        }
        self.changed(cx);
        *self.reveal.borrow_mut() = false;
    }

    /// Closing: pictures this page had and doesn't show any more go to the Trash, unless another
    /// note has them.
    pub(super) fn drop_unused(&mut self) {
        let now: HashSet<String> = files::beside(&self.doc.to_md());
        files::discard(&self.path, &self.had.get_mut().difference(&now).cloned().collect());
    }

    // ------------------------------------------------------------ videos

    fn play(&mut self, src: &str, cx: &mut Context<Self>) {
        let file = self.dir().join(src);
        #[cfg(target_os = "macos")]
        if files::can_convert(&file)
            && let Some(player) = crate::video_mac::Player::new(&file)
        {
            self.film = RefCell::new(Some(Film { src: src.to_string(), player, seen: true, moved: None, track: Default::default() }));
            return cx.notify();
        }
        cx.emit(Request::OpenDefault(file));
    }

    pub fn is_playing(&self) -> bool {
        self.film.borrow().is_some()
    }

    /// The note isn't shown any more, or the video is scrolled away.
    pub fn stop_video(&mut self, cx: &mut Context<Self>) {
        if self.film.get_mut().take().is_some() {
            cx.notify();
        }
    }

    fn shrink_video(&mut self, src: String, cx: &mut Context<Self>) {
        self.stop_video(cx);
        let (dir, file) = (self.dir(), self.dir().join(&src));
        let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let before = size(&file);
        self.send(NoteEvent::Say("Making the video smaller… You can go on writing".into(), false), cx);
        let work = cx.background_spawn(async move { files::smaller_video(&file) });
        cx.spawn(async move |p, cx| {
            let done = work.await;
            p.update(cx, |p, cx| {
                let Some(new) = done else { return p.send(NoteEvent::Say("The video is as small as it gets".into(), false), cx) };
                let name = new.strip_prefix(&dir).map(crate::system::slashed).unwrap_or_default();
                let after = size(&new);
                p.show_instead(&src, &name, cx);
                p.save_now();
                // The big one goes to the Trash when no note shows it.
                files::discard(&p.path, &HashSet::from([src.clone()]));
                p.send(NoteEvent::Say(format!("The video takes {} now, not {}", crate::docker::memory(after), crate::docker::memory(before)), false), cx);
            })
            .ok();
        })
        .detach();
    }

    /// What the menu of a picture or a video has, besides what every block has.
    pub(super) fn media_items(&self, ix: usize) -> Vec<Option<ui::PopItem<Self>>> {
        let Kind::Picture(src) = &self.doc.blocks[ix].kind else { return Vec::new() };
        let file = self.dir().join(src);
        if !file.is_file() {
            return Vec::new();
        }
        let film = files::is_video(&file);
        let (open, finder, small) = (file.clone(), file.clone(), src.clone());
        let mut items = vec![pop_item(if film { "Open in its app" } else { "Open in a tab" }, "", move |_: &mut Self, _, cx| {
            cx.emit(if film { Request::OpenDefault(open.clone()) } else { Request::ShowFile(open.clone()) });
        })];
        if !film {
            items.push(pop_item("Copy the picture", "⌘C", move |p: &mut Self, _, cx| _ = p.copy_picture(ix, cx)));
        } else if files::can_convert(&file) {
            items.push(pop_item("Make it smaller", "", move |p: &mut Self, _, cx| p.shrink_video(small.clone(), cx)));
        }
        items.push(pop_item("Reveal in Finder", "", move |_: &mut Self, _, cx| cx.reveal_path(&finder)));
        items.push(None);
        items
    }

    // ------------------------------------------------------------ drawing

    /// Whether a block is on the screen or about to be (as of the last frame).
    fn near(&self, ix: usize) -> bool {
        let view = self.scroll.bounds();
        if view.size.height <= gpui::px(0.) {
            return true;
        }
        let reach = view.size.height;
        self.before.borrow().get(&ix).is_none_or(|b| b.bottom() > view.top() - reach && b.top() < view.bottom() + reach)
    }

    /// As big as it is, no wider than the page and not taller than it can be seen at once.
    fn fitted(&self, (w, h): (f32, f32)) -> (Pixels, Pixels) {
        let k = (self.wide.get() / w).min(TALL / h).min(1.);
        (px(w * k), px(h * k))
    }

    fn poster(&self, video: &Path, cx: &mut Context<Self>) -> Option<PathBuf> {
        if let Some(p) = self.pics.borrow().posters.get(video) {
            return p.clone();
        }
        self.pics.borrow_mut().posters.insert(video.to_path_buf(), None);
        let v = video.to_path_buf();
        let make = cx.background_spawn(async move { files::poster(&v).map(|p| (v, p)) });
        cx.spawn(async move |p, cx| {
            if let Some((v, poster)) = make.await {
                p.update(cx, |p, cx| {
                    p.pics.get_mut().posters.insert(v, Some(poster));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        None
    }

    pub(super) fn render_picture(&self, ix: usize, src: &str, picked: bool, cx: &mut Context<Self>) -> AnyElement {
        let file = self.dir().join(src);
        if is_web(src) {
            let s = src.to_string();
            return div().py(px(4.)).child(ui::link(("note-pic", ix), src.to_string()).on_click(cx.listener(move |p, _, _, cx| p.follow(&s, cx)))).into_any_element();
        }
        let film = files::is_video(&file);
        if !file.is_file() {
            // (Videos aren't synced: they'd fill the repository.)
            let what = format!("{} isn't on this device", file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
            return div().my(px(6.)).px(px(12.)).py(px(10.)).rounded(px(8.)).border_1().border_color(theme::border()).flex().items_center().gap(px(8.)).text_size(px(12.)).text_color(theme::fg_muted()).child(ui::small_icon(if film { "play" } else { "picture" }, theme::fg_muted())).child(what).into_any_element();
        }
        let shown = if film { self.poster(&file, cx) } else { Some(file.clone()) };
        let size = shown.as_ref().and_then(|f| *self.pics.borrow_mut().sizes.entry(f.clone()).or_insert_with(|| crate::preview::image_size(f).map(|(w, h)| (w as f32, h as f32))));
        let (w, h) = self.fitted(size.filter(|s| s.0 > 0. && s.1 > 0.).unwrap_or((640., 360.)));
        let images = self.art.borrow().images().clone();
        // Far from the screen: its room, and nothing decoded.
        let still: AnyElement = match shown.filter(|_| self.near(ix)) {
            Some(f) => {
                self.pics.borrow_mut().shown.insert(f.clone());
                let pic = img(f).image_cache(&images).object_fit(ObjectFit::Contain).rounded(px(7.));
                // (A drawing's size isn't known here: it says itself.)
                if size.is_some() { pic.w(w).h(h).into_any_element() } else { pic.max_w_full().max_h(px(TALL)).into_any_element() }
            }
            None => div().w(w).h(h).into_any_element(),
        };
        let inside = if film { self.render_video(ix, src, (w, h), still, cx) } else { still };
        div()
            .my(px(6.))
            .flex()
            .child(
                div()
                    .id(("note-media", ix))
                    .debug_selector(move || format!("note-media-{ix}"))
                    .relative()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(if picked { theme::accent() } else { theme::border() })
                    .child(inside),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(move |p, ev: &MouseDownEvent, w, cx| {
                w.focus(&p.focus, cx);
                p.shape = None;
                p.set_cursor(Pos { b: ix, at: 0 }, false, cx);
                // Twice: in a tab, to zoom.
                if ev.click_count == 2 && !film {
                    cx.emit(Request::ShowFile(file.clone()));
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                p.block_menu(ix, ev.position, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn render_video(&self, ix: usize, src: &str, (w, h): (Pixels, Pixels), still: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let base = div().relative().w(w).h(h).bg(theme::c(0x101114)).flex().items_center().justify_center();
        #[cfg(target_os = "macos")]
        if let Some(film) = self.film.borrow_mut().as_mut().filter(|f| f.src == src) {
            film.seen = true;
            return self.render_film(film, base, still, cx);
        }
        let s = src.to_string();
        let name = src.rsplit('/').next().unwrap_or(src).to_string();
        base.child(div().absolute().top_0().left_0().child(still))
            .child(
                div()
                    .id(("note-play", ix))
                    .debug_selector(move || format!("note-play-{ix}"))
                    .size(px(52.))
                    .rounded_full()
                    .bg(black().opacity(0.55))
                    .border_1()
                    .border_color(white().opacity(0.35))
                    .hover(|s| s.bg(black().opacity(0.75)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(ui::icon("play", white()).size(px(20.)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |p, _, _, cx| p.play(&s, cx))),
            )
            .child(div().absolute().bottom(px(6.)).left(px(8.)).px(px(6.)).py(px(1.)).rounded(px(4.)).bg(black().opacity(0.5)).text_size(px(11.)).text_color(white().opacity(0.9)).child(name))
            .into_any_element()
    }

    #[cfg(target_os = "macos")]
    fn render_film(&self, film: &mut Film, base: Div, still: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let (at, long) = film.player.time();
        let (on, part) = (film.player.is_playing(), if long > 0. { (at / long).clamp(0., 1.) as f32 } else { 0. });
        let picture = match film.player.frame() {
            Some(f) => surface(f).object_fit(ObjectFit::Contain).size_full().into_any_element(),
            None => still,
        };
        let track = film.track.clone();
        let toggle = |p: &mut Self, cx: &mut Context<Self>| {
            if let Some(f) = p.film.get_mut() {
                f.player.toggle();
            }
            cx.notify();
        };
        let bar = div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(34.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .bg(black().opacity(0.55))
            .text_size(px(11.))
            .text_color(white())
            .when(on, |d| d.invisible().group_hover("note-film", |s| s.visible()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().id("film-toggle").cursor_pointer().child(ui::icon(if on { "stop" } else { "play" }, white()).size(px(14.))).on_click(cx.listener(move |p, _, _, cx| toggle(p, cx))))
            .child(
                div()
                    .id("film-track")
                    .relative()
                    .flex_1()
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(canvas(move |b, _, _| track.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(div().relative().w_full().h(px(4.)).rounded(px(2.)).bg(white().opacity(0.3)).child(div().h_full().rounded(px(2.)).w(relative(part)).bg(theme::accent())))
                    .on_mouse_down(MouseButton::Left, cx.listener(|p, ev: &MouseDownEvent, _, cx| {
                        if let Some(f) = p.film.get_mut() {
                            let b = f.track.get();
                            let k = ((ev.position.x - b.left()) / b.size.width.max(gpui::px(1.))).clamp(0., 1.);
                            let long = f.player.time().1;
                            f.player.seek(k as f64 * long);
                            f.moved = Some(Instant::now());
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(format!("{} / {}", clock(at), clock(long)))
            .child(div().id("film-close").cursor_pointer().child(ui::icon("close", white()).size(px(13.))).on_click(cx.listener(|p, _, _, cx| p.stop_video(cx))));
        base.group("note-film")
            .child(picture)
            .child(div().id("film").debug_selector(|| "note-film".into()).absolute().size_full().top_0().left_0().cursor_pointer().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(move |p, ev: &ClickEvent, _, cx| {
                // (Play clicked twice, as people do, isn't play and pause.)
                if ev.click_count() < 2 {
                    toggle(p, cx);
                }
            })))
            .child(bar)
            .into_any_element()
    }

    /// After a frame: the next one, while a video plays; or it stops, when it isn't on the page.
    pub(super) fn after_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let film = self.film.get_mut();
        let gone = film.as_ref().is_some_and(|f| !f.seen);
        #[cfg(target_os = "macos")]
        if let Some(f) = film.as_ref().filter(|f| f.seen) {
            if f.player.failed() {
                let file = self.path.parent().unwrap_or(&self.path).join(&f.src);
                *film = None;
                cx.emit(Request::OpenDefault(file));
            } else if f.player.is_playing() || f.moved.is_some_and(|m| m.elapsed().as_millis() < 500) {
                window.request_animation_frame();
            }
        }
        if gone {
            *film = None;
        }
        let shown = self.pics.get_mut().shown.clone();
        self.art.get_mut().settle(shown, window, cx);
    }
}
