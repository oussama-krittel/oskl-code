//! A note as a page to write on: what's typed looks as it reads (no Markdown signs), `/` or the
//! bar at the top adds to-dos, lists, code, pictures and diagrams, and everything can be dragged
//! into another order. Saved by itself.

use super::board::Board;
use super::doc::{Block, Doc, Kind};
use super::rich::{Look, Rich, Style, is_web, note_name};
use super::{NoteEvent, home_of};
use crate::editor::{self as ed, Editor, EditorEvent, EditorMode};
use crate::request::Request;
use crate::ui::{self, PopMenu, pop_danger, pop_item, px};
use crate::{highlight, md_write, theme};
use gpui::prelude::*;
use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[path = "media.rs"]
mod media;
#[path = "mermaid.rs"]
mod mermaid;

actions!(notes, [Strike, Highlight, InlineCode, AddLink, Bookmark]);

pub fn bind_keys() {
    let c = Some("Editor && note");
    crate::keybindings::collect([
        crate::keybindings::kb("cmd-b", ed::MdBold, c),
        crate::keybindings::kb("cmd-i", ed::MdItalic, c),
        crate::keybindings::kb("cmd-shift-x", Strike, c),
        crate::keybindings::kb("cmd-shift-h", Highlight, c),
        crate::keybindings::kb("cmd-e", InlineCode, c),
        crate::keybindings::kb("cmd-u", AddLink, c),
        crate::keybindings::kb("cmd-shift-b", Bookmark, c),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub(super) struct Pos {
    pub b: usize,
    /// In bytes.
    pub at: usize,
}

#[derive(Clone)]
struct Snap {
    blocks: Vec<Block>,
    anchor: Pos,
    head: Pos,
    shape: Option<u32>,
}

/// What an edit is, for undo: letters typed one after the other are one step.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Step {
    Type,
    Erase,
    Other,
}

/// What the mouse is doing.
#[derive(Clone, Debug)]
pub(super) enum Drag {
    Text,
    /// A block (and what's under it) going before the block at `to`.
    Block { ix: usize, to: usize },
    Shapes { b: usize, from: (f32, f32), start: Vec<(u32, f32, f32)>, moved: bool },
    Size { b: usize, id: u32, from: (f32, f32), start: (f32, f32), moved: bool },
    Arrow { b: usize, id: u32, at: (f32, f32) },
    Area { b: usize, from: (f32, f32), at: (f32, f32) },
    Height { b: usize, from: f32, start: f32, moved: bool },
}

#[derive(Clone, PartialEq)]
enum PickKind {
    /// `/`: what to add.
    Add,
    /// `[[`: a note or a file.
    Link,
}

/// The list open at the cursor; what's typed after `from` narrows it.
struct Pick {
    kind: PickKind,
    from: usize,
    sel: usize,
}

#[derive(Clone, PartialEq)]
enum Act {
    Turn(Kind),
    Board,
    Mermaid,
    Picture,
    ToLink,
    Note(String),
    NewNote(String),
    File(String),
}

struct Choice {
    icon: &'static str,
    label: String,
    detail: String,
    act: Act,
}

pub struct NotePage {
    pub path: PathBuf,
    /// The project the note belongs to: its files can be linked.
    root: Option<PathBuf>,
    focus: FocusHandle,
    pub(super) doc: Doc,
    pub(super) anchor: Pos,
    pub(super) head: Pos,
    /// Typing in a shape of the diagram at `head.b`.
    pub(super) shape: Option<u32>,
    /// What's picked in a diagram: its block, the shapes and arrows.
    pub(super) picked: Option<(usize, Vec<u32>)>,
    /// How what's typed next looks, after ⌘B with nothing selected.
    look: Option<Style>,
    goal: Option<Pixels>,
    marked: Option<Range<usize>>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    last: Option<(Step, Pos, Instant)>,
    pub(super) layouts: Rc<RefCell<HashMap<(usize, Option<u32>), TextLayout>>>,
    pub(super) rects: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    /// The same in the frame before, how wide what's on the page can be, and how many blocks there were.
    before: RefCell<HashMap<usize, Bounds<Pixels>>>,
    wide: Rc<std::cell::Cell<f32>>,
    count: usize,
    /// Mermaid diagrams, pictures and the video playing.
    art: RefCell<crate::preview::Drawings>,
    pics: RefCell<media::Pics>,
    film: RefCell<Option<media::Film>>,
    /// The files beside the note it has shown since it was opened.
    had: RefCell<std::collections::HashSet<String>>,
    /// Where each diagram is drawn, and how much smaller.
    pub(super) boards: Rc<RefCell<HashMap<usize, (Bounds<Pixels>, f32)>>>,
    pub(super) drag: Option<Drag>,
    /// The page has the keyboard: a diagram's tools go when it doesn't.
    pub(super) focused: bool,
    /// The pointer over a diagram: the shape under it.
    pub(super) over: Option<(usize, Option<u32>)>,
    /// The next shape's color.
    pub(super) color: u8,
    pick: Option<Pick>,
    link_box: Option<(Entity<Editor>, Range<usize>, Subscription)>,
    pub(super) menu: Option<PopMenu<Self>>,
    /// Notes and the project's files, for links.
    names: Vec<String>,
    files: Vec<String>,
    scroll: ScrollHandle,
    reveal: Rc<RefCell<bool>>,
    /// The file as last read or written.
    saved: String,
    dirty: bool,
    _save: Option<Task<()>>,
    _watch: Task<()>,
    _names: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Request> for NotePage {}

/// The letter's place nearest to a point.
fn index_near(l: &TextLayout, p: Point<Pixels>) -> usize {
    let text = l.text();
    let mut i = match l.index_for_position(p) {
        Ok(i) | Err(i) => i.min(text.len()),
    };
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    if let Some(c) = text[i..].chars().next().filter(|c| *c != '\n')
        && let (Some(a), Some(b)) = (l.position_for_index(i), l.position_for_index(i + c.len_utf8()))
        && a.y == b.y
        && p.x - a.x > b.x - p.x
    {
        i += c.len_utf8();
    }
    i
}

/// The next place a word starts or ends, going `by`.
fn word_from(t: &str, at: usize, by: isize) -> usize {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut seen = false;
    if by > 0 {
        for (i, c) in t[at..].char_indices() {
            if seen && !word(c) {
                return at + i;
            }
            seen |= word(c);
        }
        t.len()
    } else {
        for (i, c) in t[..at].char_indices().rev() {
            if seen && !word(c) {
                return i + c.len_utf8();
            }
            seen |= word(c);
        }
        0
    }
}

impl NotePage {
    pub fn new(path: PathBuf, root: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = std::fs::read_to_string(&path).unwrap_or_default();
        let focus = cx.focus_handle();
        let mut subs = vec![cx.on_blur(&focus, window, |p, _, cx| p.rename(cx))];
        subs.push(cx.on_release(|p, _| {
            p.save_now();
            p.drop_unused();
        }));
        subs.push(cx.on_app_quit(|p, _| {
            p.save_now();
            p.drop_unused();
            async {}
        }));
        // Changed by another window or program.
        let watch = cx.spawn(async move |p, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(1500)).await;
                if p.update(cx, |p, cx| p.check_disk(cx)).is_err() {
                    break;
                }
            }
        });
        let mut page = Self {
            doc: Doc::default(),
            path,
            root,
            focus,
            anchor: Pos::default(),
            head: Pos::default(),
            shape: None,
            picked: None,
            focused: false,
            look: None,
            goal: None,
            marked: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
            layouts: Default::default(),
            rects: Default::default(),
            before: Default::default(),
            wide: Rc::new(std::cell::Cell::new(760.)),
            count: 0,
            art: RefCell::new(crate::preview::Drawings::new(cx)),
            pics: Default::default(),
            film: Default::default(),
            had: RefCell::new(super::files::beside(&saved)),
            boards: Default::default(),
            drag: None,
            over: None,
            color: 1,
            pick: None,
            link_box: None,
            menu: None,
            names: Vec::new(),
            files: Vec::new(),
            scroll: ScrollHandle::new(),
            reveal: Default::default(),
            saved,
            dirty: false,
            _save: None,
            _watch: watch,
            _names: None,
            _subs: subs,
        };
        page.read(&page.saved.clone());
        // After what's written, ready to go on; a new one starts with its name.
        let last = page.doc.blocks.len() - 1;
        // (Not in a diagram's text: it opens as its drawing.)
        if page.doc.blocks[last].kind.has_text() && !page.is_mermaid(last) {
            page.head = Pos { b: last, at: page.doc.blocks[last].text.len() };
        }
        if page.saved.trim().is_empty() && page.doc.first() == 1 && page.doc.blocks[0].text.is_empty() {
            page.head = Pos::default();
        }
        page.anchor = page.head;
        page
    }

    /// The page from its file; the days have their date for title.
    fn read(&mut self, md: &str) {
        self.doc = Doc::from_md(md);
        if super::day_of(&self.path).is_none() {
            let name = super::name(&self.path);
            self.doc.blocks.insert(0, Block::new(Kind::Title, Rich::plain(if fresh(&name) { String::new() } else { name })));
        }
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn label(&self) -> String {
        super::day_of(&self.path).map_or_else(|| super::name(&self.path), |d| super::day_label(d, true))
    }

    pub(super) fn send(&self, ev: NoteEvent, cx: &mut Context<Self>) {
        cx.emit(Request::Note(ev));
    }

    /// Its file has moved.
    pub fn moved(&mut self, to: PathBuf, cx: &mut Context<Self>) {
        self.path = to;
        let name = super::name(&self.path);
        if self.doc.first() == 1 && !fresh(&name) && self.doc.blocks[0].text.text != name {
            self.doc.blocks[0].text = Rich::plain(name);
            self.head = self.clamp(self.head);
            self.anchor = self.clamp(self.anchor);
        }
        // Links in it may follow another's new name.
        self.check_disk(cx);
        cx.notify();
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        if self.doc.first() == 0 {
            return;
        }
        let name = super::clean_name(&self.doc.blocks[0].text.text);
        if name.is_empty() || name == super::name(&self.path) {
            return;
        }
        self.save_now();
        let dir = self.path.parent().unwrap_or(&self.path).to_path_buf();
        let same = name.to_lowercase() == super::name(&self.path).to_lowercase();
        let to = if same { dir.join(format!("{name}.md")) } else { super::free(&dir, &name, ".md") };
        self.send(NoteEvent::Moved { from: self.path.clone(), to }, cx);
    }

    // ------------------------------------------------------------ the file

    /// Written now, when there's something new in it.
    pub fn save_now(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let text = self.doc.to_md();
        // Someone else wrote it meanwhile: theirs is kept beside.
        if let Ok(disk) = std::fs::read_to_string(&self.path)
            && disk != self.saved
            && disk != text
        {
            let dir = self.path.parent().unwrap_or(&self.path);
            super::write(&super::free(dir, &format!("{} (other copy)", super::name(&self.path)), ".md"), &disk).ok();
        }
        if super::write(&self.path, &text).is_ok() {
            self.had.get_mut().extend(super::files::beside(&text));
            self.saved = text;
        } else {
            self.dirty = true;
        }
    }

    /// The note was deleted: nothing more is written.
    pub fn forget(&mut self) {
        self.dirty = false;
        self._save = None;
    }

    fn check_disk(&mut self, cx: &mut Context<Self>) {
        if self.dirty || self.drag.is_some() {
            return;
        }
        if let Ok(disk) = std::fs::read_to_string(&self.path)
            && disk != self.saved
        {
            self.read(&disk);
            self.saved = disk;
            (self.shape, self.picked, self.pick) = (None, None, None);
            self.undo.clear();
            self.redo.clear();
            self.head = self.clamp(self.head);
            self.anchor = self.head;
            cx.notify();
        }
    }

    pub(super) fn changed(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        *self.reveal.borrow_mut() = true;
        self._save = Some(cx.spawn(async move |p, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            p.update(cx, |p, cx| {
                p.save_now();
                p.send(NoteEvent::Changed, cx);
            })
            .ok();
        }));
        cx.notify();
    }

    fn snap(&self) -> Snap {
        Snap { blocks: self.doc.blocks.clone(), anchor: self.anchor, head: self.head, shape: self.shape }
    }

    /// Before an edit: what undo goes back to.
    pub(super) fn step(&mut self, step: Step) {
        let goes_on = self.last.is_some_and(|(s, p, t)| s == step && step != Step::Other && p == self.head && t.elapsed() < Duration::from_secs(2));
        if !goes_on {
            let s = self.snap();
            self.undo.push(s);
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = None;
    }

    /// The last undo step was for nothing.
    pub(super) fn unstep(&mut self) {
        self.undo.pop();
    }

    fn go_back(&mut self, back: bool, cx: &mut Context<Self>) {
        let now = self.snap();
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(s) = from.pop() else { return };
        to.push(now);
        self.doc.blocks = s.blocks;
        (self.anchor, self.head, self.shape) = (s.anchor, s.head, s.shape);
        (self.picked, self.pick, self.last, self.look) = (None, None, None, None);
        self.changed(cx);
    }

    // ------------------------------------------------------------ text and cursor

    /// The text the cursor is in: a block's, or a shape's.
    fn text(&self, b: usize) -> &str {
        let Some(block) = self.doc.blocks.get(b) else { return "" };
        match (&block.kind, self.shape) {
            (Kind::Board(board), Some(id)) => board.shape(id).map(|s| &s.text).or_else(|| board.arrows.iter().find(|a| a.id == id).map(|a| &a.text)).map_or("", |t| t),
            (Kind::Board(_), None) => "",
            _ => &block.text.text,
        }
    }

    fn clamp(&self, p: Pos) -> Pos {
        let b = p.b.min(self.doc.blocks.len() - 1);
        let t = self.text(b);
        let mut at = p.at.min(t.len());
        while !t.is_char_boundary(at) {
            at -= 1;
        }
        Pos { b, at }
    }

    pub(super) fn range(&self) -> (Pos, Pos) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// Whether there's a place for typed text.
    fn typing(&self) -> bool {
        self.shape.is_some() || self.picked.is_none() && self.doc.blocks.get(self.head.b).is_some_and(|b| b.kind.has_text())
    }

    pub(super) fn set_cursor(&mut self, p: Pos, extend: bool, cx: &mut Context<Self>) {
        let named = self.doc.first() == 1 && self.head.b == 0;
        self.head = self.clamp(p);
        if named && self.head.b > 0 {
            self.rename(cx);
        }
        if !extend {
            self.anchor = self.head;
        }
        (self.picked, self.look, self.goal, self.last) = (None, None, None, None);
        if self.shape.is_some() && self.anchor.b != self.head.b {
            self.shape = None;
        }
        self.keep_pick();
        *self.reveal.borrow_mut() = true;
        cx.notify();
    }

    /// Closes the list at the cursor when the cursor left it.
    fn keep_pick(&mut self) {
        if let Some(p) = &self.pick
            && (self.head.at < p.from || self.anchor != self.head || self.text(self.head.b).get(p.from..self.head.at).is_none_or(|q| q.contains('\n') || q.len() > 60))
        {
            self.pick = None;
        }
    }

    /// Puts `new` in place of a part of the current text.
    fn put(&mut self, b: usize, r: Range<usize>, new: Rich) {
        let id = self.shape;
        let Some(block) = self.doc.blocks.get_mut(b) else { return };
        if let (Kind::Board(board), Some(id)) = (&mut block.kind, id) {
            let t = match board.shapes.iter_mut().find(|s| s.id == id) {
                Some(s) => &mut s.text,
                None => match board.arrows.iter_mut().find(|a| a.id == id) {
                    Some(a) => &mut a.text,
                    None => return,
                },
            };
            t.replace_range(r, &new.text);
        } else {
            block.text.splice(r, new);
        }
    }

    /// Takes the selection out; the cursor is where it was.
    fn cut_out(&mut self) {
        let (mut a, z) = self.range();
        // Taken out together with the text under it, the title stays.
        if a.b < self.doc.first() && z.b > a.b {
            a = Pos { b: 1, at: 0 };
        }
        if a.b == z.b {
            if a.at < z.at {
                self.put(a.b, a.at..z.at, Rich::default());
            }
        } else {
            let tail = if self.doc.blocks[z.b].kind.has_text() { self.doc.blocks[z.b].text.slice(z.at..self.doc.blocks[z.b].text.len()) } else { Rich::default() };
            if !self.doc.blocks[a.b].kind.has_text() {
                self.doc.blocks[a.b] = Block::empty();
            }
            let first = &mut self.doc.blocks[a.b].text;
            let n = first.len();
            first.splice(a.at..n, tail);
            self.doc.blocks.drain(a.b + 1..=z.b);
        }
        self.head = a;
        self.anchor = a;
    }

    pub(super) fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        if !self.typing() {
            return;
        }
        let one = text.chars().count() == 1;
        self.step(if one && self.anchor == self.head { Step::Type } else { Step::Other });
        let look = self.look.clone();
        self.cut_out();
        let p = self.head;
        let style = look.clone().unwrap_or_else(|| if self.shape.is_some() || self.is_plain(p.b) { Style::default() } else { self.doc.blocks[p.b].text.style_at(p.at) });
        self.put(p.b, p.at..p.at, Rich::styled(text, style));
        self.head = Pos { b: p.b, at: p.at + text.len() };
        self.anchor = self.head;
        self.look = None;
        if self.shape.is_none() && !self.is_plain(p.b) {
            self.as_typed(text);
        }
        // (Letters go on as one step; what came in at once is one of its own.)
        self.last = one.then(|| (Step::Type, self.head, Instant::now()));
        self.keep_pick();
        self.changed(cx);
    }

    /// No looks in it: code, and the title.
    fn is_plain(&self, b: usize) -> bool {
        self.doc.blocks[b].kind.is_code() || self.doc.blocks[b].kind == Kind::Title
    }

    /// Signs that become what they mean: `# `, `- `, `[] `, `**bold**`, `/`, `[[`.
    fn as_typed(&mut self, typed: &str) {
        let Pos { b, at } = self.head;
        let block = &self.doc.blocks[b];
        let before = block.text.text[..at].to_string();
        let turn = match (&block.kind, before.as_str()) {
            (Kind::Text, "# ") => Some(Kind::Heading(1)),
            (Kind::Text, "## ") => Some(Kind::Heading(2)),
            (Kind::Text, "### ") => Some(Kind::Heading(3)),
            (Kind::Text, "- " | "* ") => Some(Kind::Bullet),
            (Kind::Text | Kind::Bullet, "[] " | "[ ] ") => Some(Kind::Todo(false)),
            (Kind::Text | Kind::Bullet, "[x] ") => Some(Kind::Todo(true)),
            (Kind::Text, "1. " | "1) ") => Some(Kind::Number),
            (Kind::Text, "> ") => Some(Kind::Quote),
            (Kind::Text, "---") if block.text.len() == 3 => Some(Kind::Rule),
            _ => None,
        };
        if let Some(kind) = turn {
            let rule = kind == Kind::Rule;
            let block = &mut self.doc.blocks[b];
            block.text.splice(0..at, Rich::default());
            block.kind = kind;
            self.head = Pos { b, at: 0 };
            if rule {
                self.doc.blocks.insert(b + 1, Block::empty());
                self.head.b += 1;
            }
            self.anchor = self.head;
            return;
        }
        let text = &mut self.doc.blocks[b].text;
        match typed {
            "/" if before.len() == 1 || before[..at - 1].ends_with([' ', '\n']) => self.pick = Some(Pick { kind: PickKind::Add, from: at, sel: 0 }),
            "[" if before.ends_with("[[") => {
                // Notes and files made since are there too.
                self._names = None;
                self.pick = Some(Pick { kind: PickKind::Link, from: at, sel: 0 });
            }
            " " => {
                // An address becomes a link.
                let from = before[..at - 1].rfind(char::is_whitespace).map_or(0, |i| i + 1);
                let word = before[from..at - 1].to_string();
                if is_web(&word) && text.link_at(from).is_none() {
                    text.restyle(from..at - 1, |s| s.link = Some(word.clone()));
                }
            }
            "*" | "_" | "`" | "~" | "=" => {
                for (sign, look) in [("**", Look::Bold), ("__", Look::Bold), ("~~", Look::Strike), ("==", Look::Mark), ("`", Look::Code), ("*", Look::Italic), ("_", Look::Italic)] {
                    let Some(body) = before.strip_suffix(sign) else { continue };
                    let Some(open) = body.rfind(sign) else { continue };
                    let inside = &body[open + sign.len()..];
                    let outside = &body[..open];
                    let c = sign.chars().next().unwrap();
                    if inside.is_empty() || inside.starts_with(char::is_whitespace) || inside.ends_with(char::is_whitespace) || inside.starts_with(c) || outside.ends_with(c) || outside.ends_with(char::is_alphanumeric) || text.style_at(at).code {
                        continue;
                    }
                    let (n, end) = (sign.len(), open + sign.len() + inside.len());
                    text.restyle(open + n..end, |s| s.set(look, true));
                    text.splice(end..end + n, Rich::default());
                    text.splice(open..open + n, Rich::default());
                    self.head.at = end - n;
                    self.anchor = self.head;
                    let mut plain = text.style_at(self.head.at);
                    plain.set(look, false);
                    self.look = Some(plain);
                    return;
                }
            }
            _ => {}
        }
    }

    fn enter(&mut self, _: &ed::Newline, window: &mut Window, cx: &mut Context<Self>) {
        if self.pick.is_some() && self.accept(cx) {
            return;
        }
        let soft = window.modifiers().shift;
        if self.shape.is_some() {
            if soft {
                return self.insert("\n", cx);
            }
            return self.end_shape(cx);
        }
        if let Some((b, ids)) = self.picked.clone() {
            // Enter on a picked shape writes in it.
            if let [id] = ids[..] {
                self.write_in(b, id, cx);
            }
            return;
        }
        if self.head.b < self.doc.first() {
            // From the title to the first line.
            if self.doc.blocks.len() == 1 || !(self.doc.blocks[1].kind.has_text() && self.doc.blocks[1].text.is_empty()) {
                self.step(Step::Other);
                self.doc.blocks.insert(1, Block::empty());
                self.changed(cx);
            }
            return self.set_cursor(Pos { b: 1, at: 0 }, false, cx);
        }
        if !self.typing() {
            let b = self.head.b + 1;
            self.step(Step::Other);
            self.doc.blocks.insert(b, Block::empty());
            self.set_cursor(Pos { b, at: 0 }, false, cx);
            return self.changed(cx);
        }
        let (block, code) = (&self.doc.blocks[self.head.b], self.doc.blocks[self.head.b].kind.is_code());
        if code {
            let (t, at) = (block.text.text.clone(), self.head.at);
            // Enter on an empty last line leaves the code.
            if at == t.len() && t.ends_with('\n') && self.anchor == self.head {
                self.step(Step::Other);
                let n = t.len();
                self.doc.blocks[self.head.b].text.splice(n - 1..n, Rich::default());
                self.doc.blocks.insert(self.head.b + 1, Block::empty());
                self.set_cursor(Pos { b: self.head.b + 1, at: 0 }, false, cx);
                return self.changed(cx);
            }
            let line = &t[t[..at].rfind('\n').map_or(0, |i| i + 1)..at];
            let pad: String = line.chars().take_while(|c| *c == ' ').collect();
            return self.insert(&format!("\n{pad}"), cx);
        }
        if soft {
            return self.insert("\n", cx);
        }
        self.step(Step::Other);
        self.cut_out();
        let Pos { b, at } = self.head;
        let block = &mut self.doc.blocks[b];
        if let (Kind::Text, Some(lang)) = (&block.kind, block.text.text.strip_prefix("```")) {
            let lang = lang.trim().to_string();
            *block = Block::new(Kind::Code(lang), Rich::default());
            self.set_cursor(Pos { b, at: 0 }, false, cx);
            return self.changed(cx);
        }
        // Enter on an empty item goes out of the list.
        if block.text.is_empty() && (block.kind.is_list() || block.kind == Kind::Quote) {
            if block.indent > 0 {
                block.indent -= 1;
            } else {
                block.kind = Kind::Text;
            }
            return self.changed(cx);
        }
        let n = block.text.len();
        let tail = block.text.slice(at..n);
        let (kind, indent) = (block.kind.clone(), block.indent);
        block.text.splice(at..n, Rich::default());
        let next = match kind {
            Kind::Todo(_) => Kind::Todo(false),
            Kind::Bullet | Kind::Number | Kind::Quote => kind,
            // Before a heading's first letter: an empty line above it.
            Kind::Heading(_) if at == 0 && n > 0 => {
                block.kind = Kind::Text;
                kind
            }
            _ => Kind::Text,
        };
        let mut new = Block::new(next, tail);
        new.indent = indent;
        self.doc.blocks.insert(b + 1, new);
        self.set_cursor(Pos { b: b + 1, at: 0 }, false, cx);
        self.changed(cx);
    }

    fn backspace(&mut self, word: bool, cx: &mut Context<Self>) {
        if let Some((b, ids)) = self.picked.clone() {
            return self.remove_picked(b, &ids, cx);
        }
        if self.anchor != self.head {
            self.step(Step::Other);
            self.cut_out();
            return self.changed(cx);
        }
        let Pos { b, at } = self.head;
        if at > 0 {
            let t = self.text(b);
            let from = if word { word_from(t, at, -1) } else { t[..at].char_indices().next_back().map_or(0, |(i, _)| i) };
            self.step(if word { Step::Other } else { Step::Erase });
            self.put(b, from..at, Rich::default());
            self.head.at = from;
            self.anchor = self.head;
            self.last = Some((Step::Erase, self.head, Instant::now()));
            // The sign that opened the list is gone.
            if self.pick.as_ref().is_some_and(|p| from < p.from) {
                self.pick = None;
            }
            return self.changed(cx);
        }
        if self.shape.is_some() || b < self.doc.first() {
            return;
        }
        // Under the title: back to it.
        if b == 1 && self.doc.first() == 1 && self.doc.blocks[1].kind == Kind::Text {
            if self.doc.blocks[1].text.is_empty() && self.doc.blocks.len() > 2 {
                self.step(Step::Other);
                self.doc.blocks.remove(1);
                self.changed(cx);
            }
            return self.set_cursor(Pos { b: 0, at: usize::MAX }, false, cx);
        }
        self.step(Step::Other);
        let block = &mut self.doc.blocks[b];
        if block.indent > 0 {
            block.indent -= 1;
        } else if block.kind != Kind::Text {
            if block.kind.is_code() || block.kind.has_text() {
                block.kind = Kind::Text;
            } else {
                *block = Block::empty();
            }
        } else if b > 0 {
            if !self.doc.blocks[b - 1].kind.has_text() {
                // What's above goes when it's only a line; a picture or a diagram is picked first.
                if self.doc.blocks[b - 1].kind == Kind::Rule {
                    self.doc.blocks.remove(b - 1);
                    self.head.b -= 1;
                } else if self.doc.blocks[b].text.is_empty() {
                    self.doc.blocks.remove(b);
                    self.head = Pos { b: b - 1, at: 0 };
                }
            } else {
                let me = self.doc.blocks.remove(b);
                let up = &mut self.doc.blocks[b - 1];
                self.head = Pos { b: b - 1, at: up.text.len() };
                up.text.push(if up.kind.is_code() { Rich::plain(me.text.text) } else { me.text });
            }
            self.anchor = self.head;
        }
        self.changed(cx);
    }

    fn delete(&mut self, word: bool, cx: &mut Context<Self>) {
        if self.picked.is_some() || self.anchor != self.head {
            return self.backspace(false, cx);
        }
        let Pos { b, at } = self.head;
        let t = self.text(b);
        if at < t.len() {
            let to = if word { word_from(t, at, 1) } else { at + t[at..].chars().next().map_or(0, char::len_utf8) };
            self.step(Step::Other);
            self.put(b, at..to, Rich::default());
            self.changed(cx);
        } else if self.shape.is_none() && b >= self.doc.first() && self.doc.blocks.get(b + 1).is_some_and(|n| n.kind.has_text()) {
            self.step(Step::Other);
            let next = self.doc.blocks.remove(b + 1);
            self.doc.blocks[b].text.push(next.text);
            self.changed(cx);
        }
    }

    /// Tab: deeper in the list; in a diagram, the next box.
    fn tab(&mut self, back: bool, cx: &mut Context<Self>) {
        if self.pick.is_some() && self.accept(cx) {
            return;
        }
        if !back && let Some((b, id)) = self.one_shape() {
            return self.next_shape(b, id, cx);
        }
        if self.shape.is_some() || self.picked.is_some() {
            return;
        }
        if self.doc.blocks[self.head.b].kind.is_code() && !back {
            return self.insert("    ", cx);
        }
        let (a, z) = self.range();
        self.step(Step::Other);
        let end = self.doc.family(z.b).end;
        // The first may go one deeper than the one above it; the others keep their place under it.
        if !back && a.b > 0 && self.doc.blocks[a.b].kind.is_list() && self.doc.blocks[a.b].indent > if self.doc.blocks[a.b - 1].kind.is_list() { self.doc.blocks[a.b - 1].indent } else { 0 } || !back && a.b == 0 {
            return self.unstep();
        }
        for b in &mut self.doc.blocks[a.b..end] {
            if b.kind.is_list() {
                b.indent = if back { b.indent.saturating_sub(1) } else { (b.indent + 1).min(5) };
            }
        }
        self.changed(cx);
    }

    // ------------------------------------------------------------ moving

    /// The next block with text, going `by`.
    fn beside(&self, b: usize, by: isize) -> Option<usize> {
        let mut i = b as isize + by;
        while i >= 0 && (i as usize) < self.doc.blocks.len() {
            if self.doc.blocks[i as usize].kind.has_text() {
                return Some(i as usize);
            }
            i += by;
        }
        None
    }

    fn sideways(&mut self, by: isize, word: bool, extend: bool, cx: &mut Context<Self>) {
        if self.nudge(by as f32, 0., cx) {
            return;
        }
        if !extend && !word && self.anchor != self.head {
            let (a, z) = self.range();
            return self.set_cursor(if by < 0 { a } else { z }, false, cx);
        }
        let Pos { b, at } = self.head;
        let t = self.text(b);
        let to = if by < 0 && at == 0 {
            self.beside(b, -1).filter(|_| self.shape.is_none()).map(|b| Pos { b, at: usize::MAX })
        } else if by > 0 && at == t.len() {
            self.beside(b, 1).filter(|_| self.shape.is_none()).map(|b| Pos { b, at: 0 })
        } else if word {
            Some(Pos { b, at: word_from(t, at, by) })
        } else if by < 0 {
            Some(Pos { b, at: t[..at].char_indices().next_back().map_or(0, |(i, _)| i) })
        } else {
            Some(Pos { b, at: at + t[at..].chars().next().map_or(0, char::len_utf8) })
        };
        if let Some(p) = to {
            self.set_cursor(p, extend, cx);
        }
    }

    fn layout(&self, b: usize) -> Option<TextLayout> {
        self.layouts.borrow().get(&(b, self.shape)).cloned()
    }

    fn vertical(&mut self, by: isize, extend: bool, cx: &mut Context<Self>) {
        if let Some(n) = self.pick.as_ref().map(|_| self.choices().len()) {
            if let Some(p) = &mut self.pick {
                p.sel = (p.sel as isize + by).clamp(0, n.max(1) as isize - 1) as usize;
            }
            return cx.notify();
        }
        if self.nudge(0., by as f32, cx) {
            return;
        }
        let b = self.head.b;
        let Some(l) = self.layout(b) else { return };
        let Some(p) = l.position_for_index(self.head.at) else { return };
        let x = self.goal.unwrap_or(p.x);
        let y = p.y + l.line_height() * (by as f32 + 0.5);
        let to = if y > l.bounds().top() && y < l.bounds().bottom() {
            Some(Pos { b, at: index_near(&l, point(x, y)) })
        } else if self.shape.is_some() {
            None
        } else {
            self.beside(b, by).and_then(|n| {
                // (A diagram's text isn't on the page until the cursor is in it.)
                let Some(l) = self.layout(n) else { return Some(Pos { b: n, at: if by > 0 { 0 } else { usize::MAX } }) };
                let half = l.line_height() / 2.;
                Some(Pos { b: n, at: index_near(&l, point(x, if by > 0 { l.bounds().top() + half } else { l.bounds().bottom() - half })) })
            })
        };
        let to = to.unwrap_or(Pos { b, at: if by < 0 { 0 } else { usize::MAX } });
        self.set_cursor(to, extend, cx);
        self.goal = Some(x);
    }

    fn line_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let b = self.head.b;
        let at = self.layout(b).and_then(|l| {
            let y = l.position_for_index(self.head.at)?.y + l.line_height() / 2.;
            Some(index_near(&l, point(if end { l.bounds().right() + px(400.) } else { l.bounds().left() - px(1.) }, y)))
        });
        self.set_cursor(Pos { b, at: at.unwrap_or(if end { usize::MAX } else { 0 }) }, extend, cx);
    }

    fn doc_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        self.shape = None;
        let b = if end { self.beside(self.doc.blocks.len(), -1) } else { self.beside(0, 1).filter(|_| !self.doc.blocks[0].kind.has_text()).or(Some(0)) };
        self.set_cursor(Pos { b: b.unwrap_or(0), at: if end { usize::MAX } else { 0 } }, extend, cx);
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some((b, _)) = self.picked
            && let Kind::Board(board) = &self.doc.blocks[b].kind
        {
            self.picked = Some((b, board.shapes.iter().map(|s| s.id).chain(board.arrows.iter().map(|a| a.id)).collect()));
            return cx.notify();
        }
        if self.shape.is_some() {
            (self.anchor.at, self.head.at) = (0, self.text(self.head.b).len());
            return cx.notify();
        }
        let b = if self.head.b < self.doc.first() { 0 } else { self.doc.blocks.len() - 1 };
        self.anchor = Pos { b: self.doc.first().min(b), at: 0 };
        self.head = Pos { b, at: if self.doc.blocks[b].kind.has_text() { self.doc.blocks[b].text.len() } else { 0 } };
        self.pick = None;
        cx.notify();
    }

    /// Puts the block at `ix` (and what's under it) before the one at `to`.
    fn move_block(&mut self, ix: usize, to: usize, cx: &mut Context<Self>) {
        let r = self.doc.family(ix);
        let to = to.max(self.doc.first());
        if to >= r.start && to <= r.end || ix < self.doc.first() {
            return;
        }
        self.step(Step::Other);
        let part: Vec<Block> = self.doc.blocks.drain(r.clone()).collect();
        let at = if to > r.start { to - part.len() } else { to };
        for (i, b) in part.into_iter().enumerate() {
            self.doc.blocks.insert(at + i, b);
        }
        // Deeper than what's above it, it belongs to nothing.
        let above = if at > 0 && self.doc.blocks[at - 1].kind.is_list() { self.doc.blocks[at - 1].indent + 1 } else { 0 };
        let over = self.doc.blocks[at].indent.saturating_sub(above);
        for b in &mut self.doc.blocks[at..at + r.len()] {
            b.indent = b.indent.saturating_sub(over);
        }
        let shift = |p: Pos| if r.contains(&p.b) { Pos { b: at + p.b - r.start, ..p } } else { p };
        (self.anchor, self.head) = (shift(self.anchor), shift(self.head));
        if self.anchor.b != self.head.b || !r.contains(&ix) {
            self.anchor = self.head;
        }
        self.picked = None;
        self.changed(cx);
    }

    /// ⌥↑ / ⌥↓: past the one beside it (its whole family).
    fn shift_block(&mut self, by: isize, cx: &mut Context<Self>) {
        let ix = self.head.b;
        let r = self.doc.family(ix);
        if by < 0 && ix > 0 {
            let me = self.doc.blocks[ix].indent;
            let mut to = ix - 1;
            while to > 0 && self.doc.blocks[to].kind.is_list() && self.doc.blocks[to].indent > me {
                to -= 1;
            }
            self.move_block(ix, to, cx);
        } else if by > 0 && r.end < self.doc.blocks.len() {
            self.move_block(ix, self.doc.family(r.end).end, cx);
        }
    }

    // ------------------------------------------------------------ looks and kinds

    fn toggle(&mut self, l: Look, cx: &mut Context<Self>) {
        if self.shape.is_some() || !self.typing() {
            return;
        }
        let (a, z) = self.range();
        if a == z {
            if self.is_plain(a.b) {
                return;
            }
            let mut s = self.look.clone().unwrap_or_else(|| self.doc.blocks[a.b].text.style_at(a.at));
            s.set(l, !s.has(l));
            self.look = Some(s);
            return cx.notify();
        }
        let parts: Vec<(usize, Range<usize>)> = self.selected_parts().into_iter().filter(|(b, _)| !self.is_plain(*b)).collect();
        let on = !parts.iter().all(|(b, r)| self.doc.blocks[*b].text.all(r.clone(), l));
        self.step(Step::Other);
        for (b, r) in parts {
            self.doc.blocks[b].text.restyle(r, |s| s.set(l, on));
        }
        self.changed(cx);
    }

    fn selected_parts(&self) -> Vec<(usize, Range<usize>)> {
        let (a, z) = self.range();
        (a.b..=z.b)
            .filter(|b| self.doc.blocks[*b].kind.has_text())
            .map(|b| (b, if b == a.b { a.at } else { 0 }..if b == z.b { z.at } else { self.doc.blocks[b].text.len() }))
            .filter(|(_, r)| r.start < r.end)
            .collect()
    }

    fn turn(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self.shape.is_some() || self.picked.is_some() {
            self.end_shape(cx);
            self.picked = None;
        }
        let (mut a, z) = self.range();
        if a.b < self.doc.first() && z.b > a.b {
            a.b += 1;
        }
        if !self.doc.blocks[a.b].kind.has_text() || self.doc.blocks[a.b].kind == Kind::Title {
            return self.add_block(Block::new(kind, Rich::default()), cx);
        }
        self.step(Step::Other);
        let same = self.doc.blocks[a.b..=z.b].iter().all(|b| std::mem::discriminant(&b.kind) == std::mem::discriminant(&kind) && !matches!((&b.kind, &kind), (Kind::Heading(x), Kind::Heading(y)) if x != y));
        for b in &mut self.doc.blocks[a.b..=z.b] {
            if b.kind.has_text() {
                b.kind = if same { Kind::Text } else { kind.clone() };
                if b.kind.is_code() {
                    b.text = Rich::plain(std::mem::take(&mut b.text.text));
                }
                if !b.kind.is_list() {
                    b.indent = 0;
                }
            }
        }
        self.changed(cx);
    }

    /// A new block at the cursor: in place of an empty line, else below.
    fn add_block(&mut self, block: Block, cx: &mut Context<Self>) {
        self.step(Step::Other);
        (self.shape, self.picked) = (None, None);
        let mut b = self.head.b;
        let text = block.kind.has_text();
        if self.doc.blocks[b].kind == Kind::Text && self.doc.blocks[b].text.is_empty() {
            self.doc.blocks[b] = block;
        } else {
            b = self.doc.family(b).end;
            self.doc.blocks.insert(b, block);
        }
        // There's always somewhere to go on writing.
        if !text && self.doc.blocks.get(b + 1).is_none_or(|n| !n.kind.has_text()) {
            self.doc.blocks.insert(b + 1, Block::empty());
        }
        let to = if text { b } else { b + 1 };
        self.set_cursor(Pos { b: to, at: 0 }, false, cx);
        if matches!(self.doc.blocks[b].kind, Kind::Board(_)) {
            self.picked = Some((b, Vec::new()));
        }
        self.changed(cx);
    }

    pub fn add_board(&mut self, cx: &mut Context<Self>) {
        self.add_block(Block::new(Kind::Board(Board::default()), Rich::default()), cx);
    }

    fn add_picture(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Add".into()) });
        cx.spawn(async move |p, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                p.update(cx, |p, cx| p.add_pictures(&paths, cx)).ok();
            }
        })
        .detach();
    }

    pub fn bookmark(&mut self, cx: &mut Context<Self>) {
        self.doc.bookmarked = !self.doc.bookmarked;
        self.changed(cx);
    }

    // ------------------------------------------------------------ the list at the cursor

    fn choices(&self) -> Vec<Choice> {
        let Some(pick) = &self.pick else { return Vec::new() };
        let q = self.text(self.head.b).get(pick.from..self.head.at).unwrap_or("").to_lowercase();
        let c = |icon, label: &str, detail: &str, act| Choice { icon, label: label.into(), detail: detail.into(), act };
        match pick.kind {
            PickKind::Add => {
                let all = vec![
                    c("todo", "To-do", "[]", Act::Turn(Kind::Todo(false))),
                    c("board", "Diagram", "boxes and arrows", Act::Board),
                    c("graph", "Mermaid diagram", "from text", Act::Mermaid),
                    c("numbers", "Numbered list", "1.", Act::Turn(Kind::Number)),
                    c("list-flat", "Bulleted list", "-", Act::Turn(Kind::Bullet)),
                    c("heading", "Heading 1", "#", Act::Turn(Kind::Heading(1))),
                    c("heading", "Heading 2", "##", Act::Turn(Kind::Heading(2))),
                    c("heading", "Heading 3", "###", Act::Turn(Kind::Heading(3))),
                    c("shape-text", "Text", "", Act::Turn(Kind::Text)),
                    c("quote", "Quote", ">", Act::Turn(Kind::Quote)),
                    c("braces", "Code", "```", Act::Turn(Kind::Code(String::new()))),
                    c("minus", "Line", "---", Act::Turn(Kind::Rule)),
                    c("picture", "Picture or video", "", Act::Picture),
                    c("link", "Link to a note or a file", "[[", Act::ToLink),
                ];
                all.into_iter().filter(|c| q.split(' ').all(|w| c.label.to_lowercase().contains(w))).collect()
            }
            PickKind::Link => {
                let q = q.trim();
                let mut out: Vec<Choice> = self.names.iter().filter(|n| n.to_lowercase().contains(q)).take(8).map(|n| c("note", n, "", Act::Note(n.clone()))).collect();
                if !q.is_empty() {
                    let named = |f: &&String| f.rsplit('/').next().unwrap_or(f).to_lowercase().contains(q);
                    out.extend(self.files.iter().filter(named).take(8).map(|f| {
                        let (dir, name) = f.rsplit_once('/').unwrap_or(("", f));
                        c("file", name, dir, Act::File(f.clone()))
                    }));
                    let typed = self.text(self.head.b)[pick.from..self.head.at].trim().to_string();
                    if !self.names.iter().any(|n| n.to_lowercase() == q) {
                        out.push(c("plus", &format!("New note “{typed}”"), "", Act::NewNote(typed)));
                    }
                }
                out
            }
        }
    }

    /// Takes the picked choice; false when there's none (the list closes, the key does its own thing).
    fn accept(&mut self, cx: &mut Context<Self>) -> bool {
        let choices = self.choices();
        let Some(pick) = self.pick.take() else { return false };
        let Some(c) = choices.into_iter().nth(pick.sel) else { return false };
        self.step(Step::Other);
        let sign = if pick.kind == PickKind::Add { 1 } else { 2 };
        let b = self.head.b;
        self.put(b, pick.from - sign..self.head.at, Rich::default());
        self.head.at = pick.from - sign;
        self.anchor = self.head;
        match c.act {
            Act::Turn(Kind::Rule) => self.add_block(Block::new(Kind::Rule, Rich::default()), cx),
            Act::Turn(kind) => {
                if self.doc.blocks[b].text.is_empty() {
                    if self.doc.blocks[b].kind != kind {
                        self.turn(kind, cx);
                    }
                } else {
                    self.add_block(Block::new(kind, Rich::default()), cx);
                }
            }
            Act::Board => self.add_board(cx),
            Act::Mermaid => self.add_mermaid("", cx),
            Act::Picture => self.add_picture(cx),
            Act::ToLink => {
                self.insert("[", cx);
                self.insert("[", cx);
            }
            Act::Note(n) => self.put_link(&n, &format!("[[{n}]]")),
            Act::File(f) => {
                let name = f.rsplit('/').next().unwrap_or(&f).to_string();
                self.put_link(&name, &f);
            }
            Act::NewNote(n) => {
                let n = super::clean_name(&n);
                let p = self.path.parent().unwrap_or(&self.path).join(format!("{n}.md"));
                if !p.exists() {
                    super::write(&p, "\n").ok();
                }
                self.put_link(&n, &format!("[[{n}]]"));
            }
        }
        self.changed(cx);
        true
    }

    fn put_link(&mut self, text: &str, link: &str) {
        let Pos { b, at } = self.head;
        let mut r = Rich::styled(text, Style { link: Some(link.into()), ..Style::default() });
        r.push(Rich::plain(" "));
        let n = r.len();
        self.put(b, at..at, r);
        self.head.at += n;
        self.anchor = self.head;
    }

    /// The notes and files a link can go to, read again.
    fn read_names(&mut self, cx: &mut Context<Self>) {
        let (home, root, me) = (home_of(&self.path), self.root.clone(), self.path.clone());
        self._names = Some(cx.spawn(async move |p, cx| {
            let (names, files) = cx
                .background_spawn(async move {
                    let mut names: Vec<String> = Vec::new();
                    let homes = if home == super::everywhere() { vec![home] } else { vec![home, super::everywhere()] };
                    for e in homes.iter().flat_map(|h| super::list(h, "")).filter(|e| !e.folder && e.path != me) {
                        let n = super::name(&e.path);
                        if !names.contains(&n) {
                            names.push(n);
                        }
                    }
                    (names, root.map(|r| crate::repo::walk_files(&r, 20_000)).unwrap_or_default())
                })
                .await;
            p.update(cx, |p, cx| {
                (p.names, p.files) = (names, files);
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn follow(&mut self, link: &str, cx: &mut Context<Self>) {
        if let Some(n) = note_name(link) {
            let p = super::find(&self.path, n).unwrap_or_else(|| self.path.parent().unwrap_or(&self.path).join(format!("{}.md", super::clean_name(n))));
            self.send(NoteEvent::Open(p), cx);
        } else if is_web(link) || link.starts_with("mailto:") {
            cx.open_url(link);
        } else {
            let beside = self.path.parent().unwrap_or(&self.path).join(link);
            match self.root.as_ref().map(|r| r.join(link)).filter(|p| p.exists()).or_else(|| Some(beside).filter(|p| p.exists())) {
                Some(p) if super::is_note(&p) => self.send(NoteEvent::Open(p), cx),
                Some(p) => self.send(NoteEvent::OpenFile(p), cx),
                None => self.send(NoteEvent::Say(format!("{link} isn't there any more"), true), cx),
            }
        }
    }

    /// Asks for an address for the selection (or the link the cursor is in).
    fn ask_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shape.is_some() || !self.typing() || self.is_plain(self.head.b) {
            return;
        }
        let (a, z) = self.range();
        let text = &self.doc.blocks[a.b].text;
        let had = text.link_at(a.at);
        let r = if a.b == z.b && a.at < z.at { a.at..z.at } else { had.as_ref().map_or(a.at..a.at, |h| h.0.clone()) };
        let input = cx.new(|cx| {
            let mut e = Editor::new(EditorMode::SingleLine, cx);
            e.ui_size = Some(12.5);
            e.placeholder = "https://… (empty: no link)".into();
            e.set_text(had.as_ref().map_or("", |h| &h.1), cx);
            e
        });
        window.focus(&input.focus_handle(cx), cx);
        let sub = cx.subscribe_in(&input, window, |p, _, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Submit => p.end_link(true, window, cx),
            EditorEvent::Cancel => p.end_link(false, window, cx),
            _ => {}
        });
        self.link_box = Some((input, r, sub));
        cx.notify();
    }

    fn end_link(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, r, _)) = self.link_box.take() else { return };
        window.focus(&self.focus, cx);
        if keep {
            let mut url = input.read(cx).text().trim().to_string();
            if !url.is_empty() && !url.contains("://") && !url.starts_with("[[") && !url.starts_with("mailto:") && !self.files.contains(&url) && url.contains('.') && !url.contains('/') {
                url = format!("https://{url}");
            }
            let link = Some(url.clone()).filter(|u| !u.is_empty());
            self.step(Step::Other);
            let b = self.head.b;
            if r.is_empty() && link.is_some() {
                self.put_link(&url, &url);
            } else {
                self.doc.blocks[b].text.restyle(r, |s| s.link = link.clone());
            }
            self.changed(cx);
        }
        cx.notify();
    }

    // ------------------------------------------------------------ copy and paste

    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some((b, ids)) = self.picked.clone() {
            return self.copy_shapes(b, &ids, cx);
        }
        let (a, z) = self.range();
        if a == z {
            return self.copy_picture(a.b, cx);
        }
        self.note_copied();
        let text = if a.b == z.b {
            match self.shape.is_some() || self.is_plain(a.b) {
                true => self.text(a.b)[a.at..z.at].to_string(),
                false => self.doc.blocks[a.b].text.slice(a.at..z.at).to_md(),
            }
        } else {
            let mut d = Doc::default();
            d.blocks = self.doc.blocks[a.b..=z.b].to_vec();
            if let Some(l) = d.blocks.last_mut().filter(|l| l.kind.has_text()) {
                l.text = l.text.slice(0..z.at);
            }
            if d.blocks[0].kind.has_text() {
                let t = &d.blocks[0].text;
                d.blocks[0].text = t.slice(a.at..t.len());
            }
            d.to_md().trim_end().to_string()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if self.copy(cx) {
            self.backspace(false, cx);
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = cx.read_from_clipboard() else { return };
        for e in clip.entries() {
            match e {
                ClipboardEntry::Image(i) => {
                    if self.paste_shapes(i.id, cx) {
                        return;
                    }
                    let ext = match i.format {
                        ImageFormat::Jpeg => "jpg",
                        ImageFormat::Gif => "gif",
                        ImageFormat::Webp => "webp",
                        ImageFormat::Svg => "svg",
                        ImageFormat::Bmp => "bmp",
                        ImageFormat::Tiff => "tiff",
                        _ => "png",
                    };
                    return self.keep_picture(&i.bytes, ext, cx);
                }
                ClipboardEntry::ExternalPaths(p) => {
                    if self.add_pictures(p.paths(), cx) {
                        return;
                    }
                }
                _ => {}
            }
        }
        if let Some(t) = clip.text().filter(|t| !t.is_empty()) {
            // Looks only matter where there can be some.
            let html = if self.typing() && self.shape.is_none() && !self.doc.blocks[self.head.b].kind.is_code() { super::clip::formatted() } else { None };
            self.paste_text(&t.replace("\r\n", "\n"), html.as_deref(), cx);
        }
    }

    fn paste_text(&mut self, t: &str, html: Option<&str>, cx: &mut Context<Self>) {
        self.picked = None;
        if !self.typing() {
            return;
        }
        let (a, z) = self.range();
        if self.shape.is_some() || self.doc.blocks[a.b].kind.is_code() {
            return self.insert(t, cx);
        }
        if a.b < self.doc.first() && t.trim().lines().count() < 2 {
            return self.insert(t.trim(), cx);
        }
        // Mermaid's own text, from a page or a chat: its diagram.
        if a == z && crate::preview::is_mermaid(t) {
            return self.add_mermaid(t.trim_end(), cx);
        }
        // An address over a word makes it a link.
        if a.b == z.b && a.at < z.at && is_web(t.trim()) {
            self.step(Step::Other);
            self.doc.blocks[a.b].text.restyle(a.at..z.at, |s| s.link = Some(t.trim().into()));
            return self.changed(cx);
        }
        let mut blocks = html.and_then(super::clip::from_html).unwrap_or_else(|| super::clip::from_text(t));
        self.bring_files(&mut blocks);
        self.step(Step::Other);
        if a.b < self.doc.first() {
            // On the title: its first line names a note with no name yet, the rest goes under it.
            let named = !(a.at == 0 && (z.b > a.b || z.at == self.doc.blocks[a.b].text.len()));
            let first = &blocks[0];
            if !named && blocks.len() > 1 && matches!(first.kind, Kind::Text | Kind::Heading(_)) && first.text.len() <= 100 && !first.text.text.contains('\n') {
                self.cut_out();
                self.doc.blocks[a.b].text = Rich::plain(blocks.remove(0).text.text);
            }
            let under = self.doc.first();
            if self.doc.blocks.get(under).is_none_or(|b| b.kind != Kind::Text || !b.text.is_empty()) {
                self.doc.blocks.insert(under, Block::empty());
            }
            self.head = Pos { b: under, at: 0 };
            self.anchor = self.head;
        }
        self.cut_out();
        let Pos { b, at } = self.head;
        if let [one] = &blocks[..]
            && one.kind == Kind::Text
        {
            let mut r = one.text.clone();
            // The spaces around a word copied from a line.
            if t.starts_with(' ') {
                let mut s = Rich::plain(" ");
                s.push(r);
                r = s;
            }
            if t.ends_with(' ') && t.len() > 1 {
                r.push(Rich::plain(" "));
            }
            let n = r.len();
            self.put(b, at..at, r);
            self.head.at += n;
            self.anchor = self.head;
            return self.changed(cx);
        }
        // Into a list: a list goes under its item's depth, and plain lines are items too.
        let (kind, depth) = (self.doc.blocks[b].kind.clone(), self.doc.blocks[b].indent);
        let joins = blocks[0].kind == Kind::Text;
        if kind.is_list() {
            let lines = blocks.iter().all(|x| x.kind == Kind::Text);
            for x in &mut blocks {
                if lines {
                    x.kind = if matches!(kind, Kind::Todo(_)) { Kind::Todo(false) } else { kind.clone() };
                }
                if x.kind.is_list() {
                    x.indent = (x.indent + depth).min(5);
                }
            }
        }
        let n = self.doc.blocks[b].text.len();
        let tail = self.doc.blocks[b].text.slice(at..n);
        self.doc.blocks[b].text.splice(at..n, Rich::default());
        if self.doc.blocks[b].text.is_empty() {
            self.doc.blocks.remove(b);
        } else if joins {
            let first = blocks.remove(0);
            self.doc.blocks[b].text.push(first.text);
        }
        let from = (b + 1).min(self.doc.blocks.len()).min(if self.doc.blocks.get(b).is_some_and(|x| x.text.len() == at && at > 0) { b + 1 } else { b });
        let count = blocks.len();
        for (i, x) in blocks.into_iter().enumerate() {
            self.doc.blocks.insert(from + i, x);
        }
        let mut last = from + count - 1;
        if !self.doc.blocks[last].kind.has_text() {
            last += 1;
            self.doc.blocks.insert(last, Block::empty());
        }
        let end = self.doc.blocks[last].text.len();
        self.doc.blocks[last].text.push(tail);
        self.set_cursor(Pos { b: last, at: end }, false, cx);
        self.changed(cx);
    }

    // ------------------------------------------------------------ the mouse

    fn pos_at(&self, p: Point<Pixels>) -> Option<Pos> {
        let layouts = self.layouts.borrow();
        let mut best: Option<(Pixels, usize)> = None;
        for ((b, shape), l) in layouts.iter() {
            if shape.is_some() || *b >= self.doc.blocks.len() {
                continue;
            }
            let r = l.bounds();
            let off = (r.top() - p.y).max(p.y - r.bottom()).max(gpui::px(0.));
            if best.is_none_or(|(o, i)| off < o || off == o && *b > i) {
                best = Some((off, *b));
            }
        }
        let b = best?.1;
        let l = &layouts[&(b, None)];
        let y = p.y.clamp(l.bounds().top() + gpui::px(1.), l.bounds().bottom() - gpui::px(1.));
        Some(Pos { b, at: index_near(l, point(p.x, y)) })
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.leave_shape();
        // Under everything: a line to write on.
        let below = self.rects.borrow().values().map(|r| r.bottom()).fold(gpui::px(0.), Pixels::max);
        let last = self.doc.blocks.len() - 1;
        if ev.position.y > below + px(6.) && !(self.doc.blocks[last].kind == Kind::Text && self.doc.blocks[last].text.is_empty()) && !self.doc.blocks[last].kind.is_list() {
            self.doc.blocks.push(Block::empty());
            return self.set_cursor(Pos { b: last + 1, at: 0 }, false, cx);
        }
        let Some(p) = self.pos_at(ev.position) else { return };
        self.pick = None;
        self.set_cursor(p, ev.modifiers.shift, cx);
        *self.reveal.borrow_mut() = false;
        let t = self.text(p.b);
        match ev.click_count {
            2 => {
                let word = |c: char| c.is_alphanumeric() || c == '_';
                let from = t[..p.at].rfind(|c| !word(c)).map_or(0, |i| i + t[i..].chars().next().map_or(1, char::len_utf8));
                let to = t[p.at..].find(|c| !word(c)).map_or(t.len(), |i| p.at + i);
                (self.anchor.at, self.head.at) = (from, to);
            }
            3.. => (self.anchor.at, self.head.at) = (0, t.len()),
            _ => self.drag = Some(Drag::Text),
        }
    }

    fn drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        match &mut self.drag {
            Some(Drag::Text) => {
                if let Some(to) = self.pos_at(p) {
                    self.head = to;
                    cx.notify();
                }
            }
            Some(Drag::Block { ix, to }) => {
                let ix = *ix;
                let rects = self.rects.borrow();
                let n = self.doc.blocks.len();
                *to = (self.doc.first()..n).find(|i| rects.get(i).is_some_and(|r| p.y < r.center().y)).unwrap_or(n);
                let family = self.doc.family(ix);
                if family.contains(to) {
                    *to = ix;
                }
                drop(rects);
                cx.notify();
            }
            Some(_) => self.drag_on_board(p, cx),
            None => {}
        }
    }

    fn mouse_up(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        match self.drag.take() {
            Some(Drag::Text) if self.anchor == self.head => {
                // A click on a link goes there.
                let inside = self.layouts.borrow().get(&(self.head.b, None)).is_some_and(|l| l.bounds().contains(&p));
                let near = |at: usize| self.doc.blocks[self.head.b].text.link_at(at).map(|l| l.1);
                let at = self.layouts.borrow().get(&(self.head.b, None)).and_then(|l| l.index_for_position(p).ok());
                if let Some(link) = at.filter(|_| inside).and_then(near) {
                    self.follow(&link, cx);
                }
            }
            Some(Drag::Text) => {}
            Some(Drag::Block { ix, to }) => {
                if to == ix {
                    self.block_menu(ix, p, cx);
                } else {
                    self.move_block(ix, to, cx);
                }
            }
            Some(d) => self.end_on_board(d, p, cx),
            None => {}
        }
        cx.notify();
    }

    fn block_menu(&mut self, ix: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let mut items = self.media_items(ix);
        let here = move |p: &mut Self, cx: &mut Context<Self>| p.set_cursor(Pos { b: ix, at: 0 }, false, cx);
        if self.doc.blocks[ix].kind.has_text() {
            for (label, kind) in [("Text", Kind::Text), ("To-do", Kind::Todo(false)), ("Numbered list", Kind::Number), ("Bulleted list", Kind::Bullet), ("Heading 1", Kind::Heading(1)), ("Heading 2", Kind::Heading(2)), ("Quote", Kind::Quote), ("Code", Kind::Code(String::new()))] {
                let on = std::mem::discriminant(&kind) == std::mem::discriminant(&self.doc.blocks[ix].kind) && !matches!((&kind, &self.doc.blocks[ix].kind), (Kind::Heading(a), Kind::Heading(b)) if a != b);
                items.push(pop_item(label, "", move |p: &mut Self, _, cx| {
                    here(p, cx);
                    if !on {
                        p.turn(kind.clone(), cx);
                    }
                }).map(|i| i.checked(on)));
            }
            items.push(None);
        }
        items.push(pop_item("Duplicate", "", move |p: &mut Self, _, cx| {
            p.step(Step::Other);
            let r = p.doc.family(ix);
            let part = p.doc.blocks[r.clone()].to_vec();
            p.doc.blocks.splice(r.end..r.end, part);
            p.changed(cx);
        }));
        items.push(pop_item("Move up", "⌥↑", move |p: &mut Self, _, cx| {
            here(p, cx);
            p.shift_block(-1, cx);
        }));
        items.push(pop_item("Move down", "⌥↓", move |p: &mut Self, _, cx| {
            here(p, cx);
            p.shift_block(1, cx);
        }));
        items.push(None);
        items.push(pop_danger("Delete", move |p: &mut Self, _, cx| p.remove_block(ix, cx)));
        self.menu = Some(PopMenu::new(at, items));
        cx.notify();
    }

    fn remove_block(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.doc.first() {
            return;
        }
        self.step(Step::Other);
        let r = self.doc.family(ix);
        self.doc.blocks.drain(r);
        self.doc.fill();
        (self.shape, self.picked) = (None, None);
        self.set_cursor(Pos { b: ix.min(self.doc.blocks.len() - 1), at: usize::MAX }, false, cx);
        self.changed(cx);
    }

    fn page_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some(PopMenu::new(at, vec![
            pop_item("Copy as Markdown", "", |p: &mut Self, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(p.doc.to_md()))),
            pop_item("Clear finished to-dos", "", |p: &mut Self, _, cx| {
                p.step(Step::Other);
                p.doc.blocks.retain(|b| b.kind != Kind::Todo(true));
                p.doc.fill();
                p.set_cursor(p.head, false, cx);
                p.changed(cx);
            }),
            None,
            pop_item("Reveal in Finder", "", |p: &mut Self, _, cx| {
                p.save_now();
                cx.reveal_path(&p.path);
            }),
        ]));
        cx.notify();
    }

    // ------------------------------------------------------------ drawing

    /// A block's (or a shape's) text, with the selection behind it. Its layout is kept for the cursor.
    pub(super) fn styled(&self, b: usize, shape: Option<u32>, text: &Rich, base: impl Fn(&Style) -> HighlightStyle, spans: Vec<(Range<usize>, HighlightStyle)>) -> StyledText {
        let parts: Vec<(Range<usize>, HighlightStyle)> = if spans.is_empty() { text.runs().map(|(r, s)| (r, base(s))).collect() } else { spans };
        let mine = self.shape == shape && self.picked.is_none();
        let (a, z) = self.range();
        let sel = (mine && a.b <= b && b <= z.b && a != z).then(|| if a.b == b { a.at } else { 0 }..if z.b == b { z.at } else { text.len() });
        let marked = self.marked.clone().filter(|_| mine && self.head.b == b);
        let mut cuts: Vec<usize> = vec![0, text.len()];
        cuts.extend(parts.iter().flat_map(|(r, _)| [r.start, r.end]));
        cuts.extend(sel.iter().chain(&marked).flat_map(|r| [r.start.min(text.len()), r.end.min(text.len())]));
        cuts.sort_unstable();
        cuts.dedup();
        let mut out = Vec::new();
        let mut i = 0;
        for w in cuts.windows(2) {
            while i < parts.len() && parts[i].0.end <= w[0] {
                i += 1;
            }
            let mut h = parts.get(i).filter(|(r, _)| r.start <= w[0]).map(|p| p.1).unwrap_or_default();
            if sel.as_ref().is_some_and(|s| s.start <= w[0] && w[1] <= s.end) {
                h.background_color = Some(theme::selection());
            }
            if marked.as_ref().is_some_and(|s| s.start <= w[0] && w[1] <= s.end) {
                h.underline = Some(UnderlineStyle { thickness: gpui::px(1.), color: None, wavy: false });
            }
            out.push((w[0]..w[1], h));
        }
        let t = StyledText::new(SharedString::from(text.text.clone())).with_highlights(out);
        self.layouts.borrow_mut().insert((b, shape), t.layout().clone());
        t
    }

    fn render_block(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let block = &self.doc.blocks[ix];
        let done = block.kind == Kind::Todo(true);
        let look = move |s: &Style| HighlightStyle {
            color: match &s.link {
                Some(_) => Some(theme::accent_text()),
                None if done => Some(theme::fg_muted()),
                None => s.code.then(|| theme::syntax(theme::Syntax::String)),
            },
            font_weight: s.bold.then_some(FontWeight::BOLD),
            font_style: s.italic.then_some(FontStyle::Italic),
            strikethrough: (s.strike || done).then(|| StrikethroughStyle { thickness: gpui::px(1.), color: None }),
            underline: s.link.as_ref().map(|_| UnderlineStyle { thickness: gpui::px(1.), color: Some(theme::accent_text().opacity(0.4)), wavy: false }),
            background_color: if s.mark { Some(hsla(48. / 360., 0.95, 0.55, if theme::current().is_dark() { 0.32 } else { 0.5 })) } else { s.code.then(theme::ghost_fill) },
            ..Default::default()
        };
        let here = self.head.b == ix && self.anchor == self.head && self.shape.is_none() && self.picked.is_none();
        let hint = |t: &'static str, d: Div| d.relative().when(block.text.is_empty(), |d| d.child(div().absolute().left_0().top_0().text_color(theme::fg_muted()).child(t)));
        let text = || self.styled(ix, None, &block.text, look, Vec::new());
        let line = |mark: AnyElement, cx: &mut Context<Self>| {
            let _ = cx;
            div().flex().gap(px(8.)).pl(px(block.indent as f32 * 24.)).py(px(2.)).child(div().flex().flex_none().justify_center().w(px(20.)).child(mark)).child(hint(if here { "To write in this item" } else { "" }, div().flex_1().min_w_0()).child(text()))
        };
        let body: AnyElement = match &block.kind {
            Kind::Title => hint("Untitled", div()).mb(px(12.)).text_size(px(27.)).line_height(relative(1.3)).font_weight(FontWeight::BOLD).text_color(theme::fg_bright()).child(text()).into_any_element(),
            Kind::Text => hint(if self.doc.blocks.len() == 1 + self.doc.first() || here { "Write, or type / for to-dos, lists and diagrams" } else { "" }, div().py(px(2.))).child(text()).into_any_element(),
            Kind::Heading(n) => {
                let (size, top) = [(23., 14.), (18.5, 12.), (15.5, 8.)][(*n as usize).clamp(1, 3) - 1];
                hint("Heading", div()).mt(px(if ix == 0 { 0. } else { top })).mb(px(2.)).text_size(px(size)).line_height(relative(1.35)).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(text()).into_any_element()
            }
            Kind::Todo(on) => {
                let on = *on;
                line(
                    div()
                        .id(("note-check", ix))
                        .debug_selector(move || format!("note-check-{ix}"))
                        .mt(px(3.))
                        .cursor_pointer()
                        .child(ui::check(on).size(px(16.)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |p, _, _, cx| p.check(ix, cx)))
                        .into_any_element(),
                    cx,
                )
                .into_any_element()
            }
            Kind::Bullet => line(div().mt(px(9.)).size(px(5.)).rounded(px(3.)).when(block.indent % 2 == 0, |d| d.bg(theme::fg_dim())).when(block.indent % 2 == 1, |d| d.border_1().border_color(theme::fg_dim())).into_any_element(), cx).into_any_element(),
            Kind::Number => line(div().text_color(theme::fg_dim()).child(format!("{}.", self.doc.number(ix))).into_any_element(), cx).into_any_element(),
            Kind::Quote => hint("Quote", div()).my(px(4.)).pl(px(14.)).border_l_2().border_color(theme::accent()).text_color(theme::fg_dim()).child(text()).into_any_element(),
            Kind::Code(_) | Kind::Raw => {
                let lang = if let Kind::Code(l) = &block.kind { l.clone() } else { String::new() };
                let t = &block.text.text;
                let mut spans = Vec::new();
                if let Some(lines) = crate::preview::code_lang(&lang).and_then(|l| highlight::highlight(l, t)) {
                    let mut at = 0;
                    for (row, l) in t.split('\n').enumerate() {
                        let byte = |c: usize| at + l.char_indices().nth(c).map_or(l.len(), |(i, _)| i);
                        for (cols, h) in lines.get(row).into_iter().flatten() {
                            let r = byte(cols.start)..byte(cols.end);
                            if r.start < r.end && spans.last().is_none_or(|(p, _): &(Range<usize>, HighlightStyle)| p.end <= r.start) {
                                spans.push((r, HighlightStyle { color: Some(highlight::color(*h)), ..Default::default() }));
                            }
                        }
                        at += l.len() + 1;
                    }
                }
                let plain = |_: &Style| HighlightStyle::default();
                let art = self.is_mermaid(ix);
                let code = || hint(if art { "A Mermaid diagram: type it, or paste it" } else { "Code" }, div())
                    .my(px(6.))
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(7.))
                    .bg(theme::bg_side())
                    .border_1()
                    .border_color(theme::border())
                    .font_family(theme::mono_font())
                    .text_size(px(12.5))
                    .line_height(relative(1.55))
                    .child(self.styled(ix, None, &block.text, plain, spans))
                    .when(!lang.is_empty() && !art, |d| d.child(div().absolute().top(px(6.)).right(px(10.)).font_family(theme::ui_font()).text_size(px(10.5)).text_color(theme::fg_muted()).child(lang)))
                    .into_any_element();
                if art { self.render_mermaid(ix, code, cx) } else { code() }
            }
            Kind::Rule => div().py(px(12.)).child(ui::hairline()).into_any_element(),
            Kind::Picture(src) => self.render_picture(ix, src, here, cx),
            Kind::Board(board) => self.render_board(ix, board, cx),
        };
        let rects = self.rects.clone();
        let group = SharedString::from(format!("note-block-{ix}"));
        let lifted = matches!(self.drag, Some(Drag::Block { ix: d, to }) if self.doc.family(d).contains(&ix) && to != d);
        let line_here = matches!(self.drag, Some(Drag::Block { ix: d, to }) if to == ix && to != d);
        let line_after = matches!(self.drag, Some(Drag::Block { ix: d, to }) if to == ix + 1 && to == self.doc.blocks.len() && to != d);
        let top = match &block.kind {
            Kind::Heading(n) => if ix == 0 { 4. } else { [17., 13., 7.][(*n as usize).clamp(1, 3) - 1] },
            Kind::Board(_) | Kind::Picture(_) | Kind::Code(_) | Kind::Raw => 10.,
            _ => 2.,
        };
        div()
            .group(group.clone())
            .relative()
            .w_full()
            .pl(px(48.))
            .when(lifted, |d| d.opacity(0.4))
            .child(canvas(move |b, _, _| _ = rects.borrow_mut().insert(ix, b), |_, _, _, _| {}).absolute().size_full().left_0().top_0())
            .when(block.kind != Kind::Title, |d| d.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(top))
                    .flex()
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .child(ui::icon_button(("note-add", ix), "plus").debug_selector(move || format!("note-add-{ix}")).tooltip(ui::tooltip("Add below")).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(move |p, _, w, cx| {
                        w.focus(&p.focus, cx);
                        p.leave_shape();
                        p.step(Step::Other);
                        let text = p.doc.blocks[ix].kind.has_text();
                        let b = if text && p.doc.blocks[ix].text.is_empty() { ix } else { p.doc.family(ix).end };
                        if b != ix {
                            p.doc.blocks.insert(b, Block::empty());
                        }
                        p.set_cursor(Pos { b, at: 0 }, false, cx);
                        p.insert("/", cx);
                        p.pick = Some(Pick { kind: PickKind::Add, from: 1, sel: 0 });
                    })))
                    .child(ui::icon_button(("note-grip", ix), "grip").debug_selector(move || format!("note-grip-{ix}")).tooltip(ui::tooltip("Drag to move it; click for more")).cursor(CursorStyle::OpenHand).on_mouse_down(MouseButton::Left, cx.listener(move |p, _, w, cx| {
                        w.focus(&p.focus, cx);
                        p.leave_shape();
                        p.drag = Some(Drag::Block { ix, to: ix });
                        cx.stop_propagation();
                    }))),
            ))
            .child(body)
            .when(line_here, |d| d.child(div().absolute().top(px(-1.)).left(px(48.)).right_0().h(px(2.)).rounded(px(1.)).bg(theme::accent())))
            .when(line_after, |d| d.child(div().absolute().bottom(px(-1.)).left(px(48.)).right_0().h(px(2.)).rounded(px(1.)).bg(theme::accent())))
            .into_any_element()
    }

    /// Ticks or unticks a to-do.
    pub fn check(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(Kind::Todo(on)) = self.doc.blocks.get(ix).map(|b| b.kind.clone()) {
            self.step(Step::Other);
            self.doc.blocks[ix].kind = Kind::Todo(!on);
            self.changed(cx);
            *self.reveal.borrow_mut() = false;
        }
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cur = &self.doc.blocks[self.head.b];
        let in_text = self.typing() && self.shape.is_none();
        let (a, z) = self.range();
        let on = |l: Look| {
            in_text && if a == z { self.look.clone().unwrap_or_else(|| cur.text.style_at(a.at)).has(l) } else { self.selected_parts().iter().all(|(b, r)| self.doc.blocks[*b].text.all(r.clone(), l)) }
        };
        let keep = |d: Stateful<Div>| d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let look = |id: &'static str, icon, tip: &'static str, l: Look, cx: &mut Context<Self>| {
            keep(ui::icon_toggle(id, icon, on(l))).debug_selector(move || id.into()).tooltip(ui::tooltip(tip)).on_click(cx.listener(move |p, _, w, cx| {
                w.focus(&p.focus, cx);
                p.toggle(l, cx);
            }))
        };
        let kind = |id: &'static str, icon, tip: &'static str, k: Kind, cx: &mut Context<Self>| {
            let lit = in_text && std::mem::discriminant(&cur.kind) == std::mem::discriminant(&k);
            keep(ui::icon_toggle(id, icon, lit)).debug_selector(move || id.into()).tooltip(ui::tooltip(tip)).on_click(cx.listener(move |p, _, w, cx| {
                w.focus(&p.focus, cx);
                // The heading button goes through its sizes.
                let next = match (&k, &p.doc.blocks[p.head.b].kind) {
                    (Kind::Heading(_), Kind::Heading(n)) if *n < 3 => Kind::Heading(n + 1),
                    _ => k.clone(),
                };
                p.turn(next, cx);
            }))
        };
        let gap = || div().flex_none().w(gpui::px(1.)).h(px(14.)).mx(px(5.)).bg(theme::border());
        let (done, all) = self.doc.todos();
        let marked = self.doc.bookmarked;
        // In a narrow split their icons alone, so the last buttons stay in sight.
        let tight = self.wide.get() < 560.;
        let named = |id: &'static str, name: &'static str, icon: &'static str, tip: &'static str| {
            let b = if tight { ui::icon_toggle(id, icon, false) } else { ui::button(id, name, Some(icon), ui::Btn::Ghost).h(theme::row_h()).px(px(7.)) };
            keep(b).debug_selector(move || id.into()).tooltip(ui::tooltip(tip))
        };
        ui::bar()
            .debug_selector(|| "note-bar".into())
            .child(kind("note-todo", "todo", "To-do ([] then space)", Kind::Todo(false), cx))
            .child(kind("note-numbers", "numbers", "Numbered list, in order of priority: drag or ⌥↑ ⌥↓ (1. then space)", Kind::Number, cx))
            .child(kind("note-bullets", "list-flat", "Bulleted list (- then space)", Kind::Bullet, cx))
            .child(kind("note-heading", "heading", "Heading; again for a smaller one (# then space)", Kind::Heading(1), cx))
            .child(gap())
            .child(look("note-bold", "bold", "Bold (⌘B)", Look::Bold, cx))
            .child(look("note-italic", "italic", "Italic (⌘I)", Look::Italic, cx))
            .child(look("note-strike", "strike", "Struck through (⇧⌘X)", Look::Strike, cx))
            .child(look("note-mark", "marker", "Highlight (⇧⌘H)", Look::Mark, cx))
            .child(look("note-code", "braces", "Code in the line (⌘E)", Look::Code, cx))
            .child(keep(ui::icon_toggle("note-link", "link", false)).tooltip(ui::tooltip("Link (⌘U); [[ for a note or a file")).on_click(cx.listener(|p, _, w, cx| p.ask_link(w, cx))))
            .child(gap())
            .child(named("note-board", "Diagram", "board", "Diagram: boxes, circles and arrows, here in the page").on_click(cx.listener(|p, _, w, cx| {
                w.focus(&p.focus, cx);
                p.leave_shape();
                p.add_board(cx);
            })))
            .child(named("note-mermaid-new", "Mermaid", "graph", "Mermaid: a diagram from its text (pasting one works too)").on_click(cx.listener(|p, _, w, cx| {
                w.focus(&p.focus, cx);
                p.leave_shape();
                p.add_mermaid("", cx);
            })))
            .child(keep(ui::icon_toggle("note-picture", "picture", false)).tooltip(ui::tooltip("Picture or video (or paste one)")).on_click(cx.listener(|p, _, _, cx| p.add_picture(cx))))
            .child(div().flex_1())
            .when(all > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(6.))
                        .child(div().w(px(56.)).h(px(4.)).rounded(px(2.)).bg(theme::ghost_fill()).child(div().h_full().rounded(px(2.)).w(relative(done as f32 / all as f32)).bg(theme::success())))
                        .child(div().text_size(px(11.)).text_color(theme::fg_dim()).child(format!("{done} of {all}"))),
                )
            })
            .child(keep(ui::icon_toggle("note-bookmark", "bookmark", marked)).debug_selector(|| "note-bookmark".into()).tooltip(ui::tooltip(if marked { "Remove the bookmark (⇧⌘B)" } else { "Bookmark: at the top of the list (⇧⌘B)" })).on_click(cx.listener(|p, _, _, cx| p.bookmark(cx))))
            .child(keep(ui::icon_toggle("note-more", "ellipsis", false)).on_click(cx.listener(|p, ev: &ClickEvent, _, cx| p.page_menu(ev.position(), cx))))
    }

    fn render_day(&self, d: chrono::NaiveDate, cx: &mut Context<Self>) -> impl IntoElement {
        let home = home_of(&self.path);
        let go = |id: &'static str, icon: &str, tip: &'static str, to: Option<chrono::NaiveDate>, cx: &mut Context<Self>| {
            let p = to.map(|t| super::day(&home, t));
            ui::icon_button(id, icon).debug_selector(move || id.into()).tooltip(ui::tooltip(tip)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(move |me, _, _, cx| {
                if let Some(p) = &p {
                    me.send(NoteEvent::Open(p.clone()), cx);
                }
            }))
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).text_color(theme::fg_bright()).child(super::day_label(d, false)))
            .child(div().w(px(6.)))
            .child(go("note-day-back", "chevron-left", "The day before", d.pred_opt(), cx))
            .child(go("note-day-next", "chevron-right", "The day after", d.succ_opt(), cx))
            .when(d != super::today(), |e| {
                let p = super::day(&home, super::today());
                e.child(ui::button("note-day-today", "Today", None, ui::Btn::Ghost).h(theme::row_h()).px(px(7.)).on_click(cx.listener(move |me, _, _, cx| me.send(NoteEvent::Open(p.clone()), cx))))
            })
    }

    fn render_pick(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pick = self.pick.as_ref()?;
        let choices = self.choices();
        let l = self.layouts.borrow().get(&(self.head.b, self.shape)).cloned()?;
        let sel = pick.sel.min(choices.len().max(1) - 1);
        let link = pick.kind == PickKind::Link;
        let list = ui::menu().w(px(290.)).occlude().debug_selector(|| "note-pick".into()).children(choices.into_iter().enumerate().map(|(i, c)| {
            let label = c.label.clone();
            ui::menu_item(("note-choice", i), true)
                .debug_selector(move || format!("note-choice-{label}"))
                .when(i == sel, |d| d.bg(theme::selected_focused()))
                .child(ui::small_icon(c.icon, theme::fg_dim()))
                .child(div().flex_none().max_w(px(200.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(c.label))
                .child(ui::ellipsis().text_size(px(11.)).text_color(theme::fg_muted()).flex().justify_end().child(c.detail))
                .on_mouse_down(MouseButton::Left, cx.listener(move |p, _, _, cx| {
                    if let Some(k) = &mut p.pick {
                        k.sel = i;
                    }
                    p.accept(cx);
                    cx.stop_propagation();
                }))
        }))
        .when(link && self.names.is_empty(), |d| d.child(div().px(px(12.)).py(px(4.)).text_size(px(11.)).text_color(theme::fg_muted()).child("Type a note's or a file's name")));
        Some(at_text(l, pick.from, list.into_any_element()))
    }

    /// The cursor, the shortcuts for typing, and the mouse while it drags.
    fn overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let (layouts, reveal, scroll, focus) = (self.layouts.clone(), self.reveal.clone(), self.scroll.clone(), self.focus.clone());
        let (head, shape) = (self.head, self.shape);
        let show = self.typing();
        let dragging = self.drag.is_some();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| if show && let Some(l) = layouts.borrow().get(&(head.b, shape)) && let Some(p) = l.position_for_index(head.at.min(l.len())) {
                    let h = l.line_height();
                    if focus.is_focused(window) {
                        window.paint_quad(fill(Bounds::new(point(p.x - gpui::px(0.5), p.y + h * 0.1), size(gpui::px(1.75), h * 0.8)), theme::accent()));
                    }
                    // In sight after typing or moving.
                    if std::mem::take(&mut *reveal.borrow_mut()) {
                        let view = scroll.bounds();
                        let (top, bottom) = (p.y - h, p.y + h * 2.);
                        let by = if top < view.top() { view.top() - top } else if bottom > view.bottom() { view.bottom() - bottom } else { gpui::px(0.) };
                        if by != gpui::px(0.) {
                            let o = scroll.offset();
                            scroll.set_offset(point(o.x, (o.y + by).min(gpui::px(0.))));
                            window.refresh();
                        }
                    }
                });
                window.handle_input(&focus, ElementInputHandler::new(bounds, me.clone()), cx);
                if dragging {
                    let m = me.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            m.update(cx, |p, cx| if ev.pressed_button.is_some() { p.drag_to(ev.position, cx) } else { p.mouse_up(ev.position, cx) });
                        }
                    });
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            me.update(cx, |p, cx| p.mouse_up(ev.position, cx));
                        }
                    });
                }
            },
        )
        .absolute()
        .size_full()
        .left_0()
        .top_0()
    }

    pub(super) fn escape(&mut self, cx: &mut Context<Self>) {
        if self.pick.take().is_some() {
        } else if self.shape.is_some() {
            self.end_shape(cx);
        } else if self.picked.take().is_none() && !(self.anchor == self.head && self.leave_mermaid(cx)) {
            self.anchor = self.head;
        }
        cx.notify();
    }
}

/// A name nobody chose yet.
fn fresh(name: &str) -> bool {
    name == "Untitled" || name.strip_prefix("Untitled ").is_some_and(|n| n.parse::<u32>().is_ok())
}

/// Something shown under a letter of a text.
fn at_text(l: TextLayout, at: usize, what: AnyElement) -> AnyElement {
    let p = l.position_for_index(at.min(l.len())).unwrap_or_default();
    deferred(anchored().position(point(p.x - px(8.), p.y + l.line_height() + px(4.))).snap_to_window_with_margin(px(8.)).child(what)).with_priority(2).into_any_element()
}

impl Focusable for NotePage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NotePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._names.is_none() {
            self.read_names(cx);
        }
        self.focused = self.focus.is_focused(window);
        // Where last time's texts were is enough for the lists drawn at the cursor.
        let pick = self.render_pick(cx);
        let link_box = self.link_box.as_ref().and_then(|(input, r, _)| {
            let l = self.layouts.borrow().get(&(self.head.b, None)).cloned()?;
            Some(at_text(l, r.start, ui::menu().occlude().w(px(340.)).p(px(6.)).child(ui::field(input.clone(), true)).into_any_element()))
        });
        self.layouts.borrow_mut().clear();
        self.before = RefCell::new(std::mem::take(&mut *self.rects.borrow_mut()));
        self.art.get_mut().begin();
        if std::mem::replace(&mut self.count, self.doc.blocks.len()) != self.doc.blocks.len() {
            self.art.get_mut().moved();
        }
        self.pics.get_mut().shown.clear();
        if let Some(f) = self.film.get_mut() {
            f.seen = false;
        }
        self.boards.borrow_mut().clear();
        let blocks: Vec<AnyElement> = (0..self.doc.blocks.len()).map(|i| self.render_block(i, cx)).collect();
        self.after_frame(window, cx);
        let wide = self.wide.clone();
        let title = super::day_of(&self.path).map(|d| div().pl(px(48.)).mb(px(14.)).child(self.render_day(d, cx)));
        let menu = self.menu.as_ref().map(|m| ui::pop_menu(m, |p| &mut p.menu, window, cx));
        let page = cx.entity().downgrade();
        macro_rules! on {
            ($d:expr, $($a:ident => $f:expr),* $(,)?) => { $d$(.on_action(cx.listener(|p: &mut Self, _: &ed::$a, _w: &mut Window, cx| { let f: fn(&mut Self, &mut Context<Self>) = $f; f(p, cx) })))* };
        }
        let root = div()
            .key_context("Editor markdown note")
            .debug_selector(|| "note-page".into())
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::enter));
        let root = on!(root,
            MoveLeft => |p, cx| p.sideways(-1, false, false, cx),
            MoveRight => |p, cx| p.sideways(1, false, false, cx),
            SelectLeft => |p, cx| p.sideways(-1, false, true, cx),
            SelectRight => |p, cx| p.sideways(1, false, true, cx),
            MoveWordLeft => |p, cx| p.sideways(-1, true, false, cx),
            MoveWordRight => |p, cx| p.sideways(1, true, false, cx),
            SelectWordLeft => |p, cx| p.sideways(-1, true, true, cx),
            SelectWordRight => |p, cx| p.sideways(1, true, true, cx),
            MoveUp => |p, cx| p.vertical(-1, false, cx),
            MoveDown => |p, cx| p.vertical(1, false, cx),
            SelectUp => |p, cx| p.vertical(-1, true, cx),
            SelectDown => |p, cx| p.vertical(1, true, cx),
            MoveLineStart => |p, cx| p.line_edge(false, false, cx),
            MoveLineEnd => |p, cx| p.line_edge(true, false, cx),
            SelectLineStart => |p, cx| p.line_edge(false, true, cx),
            SelectLineEnd => |p, cx| p.line_edge(true, true, cx),
            MoveDocStart => |p, cx| p.doc_edge(false, false, cx),
            MoveDocEnd => |p, cx| p.doc_edge(true, false, cx),
            SelectDocStart => |p, cx| p.doc_edge(false, true, cx),
            SelectDocEnd => |p, cx| p.doc_edge(true, true, cx),
            Backspace => |p, cx| p.backspace(false, cx),
            DeleteWordLeft => |p, cx| p.backspace(true, cx),
            Delete => |p, cx| p.delete(false, cx),
            DeleteWordRight => |p, cx| p.delete(true, cx),
            DeleteToLineStart => |p, cx| {
                if p.typing() && p.anchor == p.head && p.head.at > 0 {
                    p.line_edge(false, true, cx);
                }
                p.backspace(false, cx)
            },
            KillLine => |p, cx| {
                p.line_edge(true, true, cx);
                p.delete(false, cx)
            },
            Indent => |p, cx| p.tab(false, cx),
            Outdent => |p, cx| p.tab(true, cx),
            SelectAll => |p, cx| p.select_all(cx),
            Copy => |p, cx| _ = p.copy(cx),
            Cut => |p, cx| p.cut(cx),
            Paste => |p, cx| p.paste(cx),
            Undo => |p, cx| p.go_back(true, cx),
            Redo => |p, cx| p.go_back(false, cx),
            MoveLineUp => |p, cx| p.shift_block(-1, cx),
            MoveLineDown => |p, cx| p.shift_block(1, cx),
            DeleteLine => |p, cx| p.remove_block(p.head.b, cx),
            SelectNextOccurrence => |p, cx| p.double_shapes(cx),
            Submit => |p, cx| p.check(p.head.b, cx),
            Escape => |p, cx| p.escape(cx),
            MdBold => |p, cx| p.toggle(Look::Bold, cx),
            MdItalic => |p, cx| p.toggle(Look::Italic, cx),
        );
        root.on_action(cx.listener(|p, _: &Strike, _, cx| p.toggle(Look::Strike, cx)))
            .on_action(cx.listener(|p, _: &Highlight, _, cx| p.toggle(Look::Mark, cx)))
            .on_action(cx.listener(|p, _: &InlineCode, _, cx| p.toggle(Look::Code, cx)))
            .on_action(cx.listener(|p, _: &AddLink, w, cx| p.ask_link(w, cx)))
            .on_action(cx.listener(|p, _: &Bookmark, _, cx| p.bookmark(cx)))
            .on_action(cx.listener(|_, _: &ed::ShowCharacterPalette, w, _| w.show_character_palette()))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_editor())
            .font_family(theme::ui_font())
            .text_color(theme::fg())
            .child(self.render_bar(cx))
            .child(
                div().relative().flex_1().min_h_0().child(
                    div()
                        .id("note-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .cursor(CursorStyle::IBeam)
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                        .on_drop(cx.listener(|p, f: &ExternalPaths, _, cx| _ = p.add_pictures(f.paths(), cx)))
                        .child(
                            div()
                                .relative()
                                .flex()
                                .flex_col()
                                .w_full()
                                .max_w(px(900.))
                                .mx_auto()
                                .pl(px(12.))
                                .pr(px(60.))
                                .pt(px(26.))
                                .pb(px(160.))
                                .min_h_full()
                                .text_size(px(14.5))
                                .line_height(relative(1.6))
                                .children(title)
                                // What a picture or a diagram has: the page, past the handles at the left.
                                .child(
                                    canvas(
                                        move |b, window, _| {
                                            let now = (b.size.width / gpui::px(1.) / ui::scale() - 48.).max(80.);
                                            if (wide.replace(now) - now).abs() > 1. {
                                                window.refresh();
                                            }
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .w_full()
                                    .h(gpui::px(0.)),
                                )
                                .children(blocks),
                        ),
                )
                .child(ui::scrollbar(&self.scroll))
                .child(self.overlay(cx)),
            )
            .children(pick)
            .children(link_box)
            .children(menu)
            .on_drag_move(move |_: &DragMoveEvent<ExternalPaths>, _, cx| _ = page.update(cx, |_, cx| cx.notify()))
    }
}

impl EntityInputHandler for NotePage {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let r = self.from_16(&r);
        actual.replace(self.to_16(&r));
        Some(self.text(self.head.b)[r].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let from = if self.anchor.b == self.head.b { self.anchor.at } else { self.head.at };
        let r = from.min(self.head.at)..from.max(self.head.at);
        Some(UTF16Selection { range: self.to_16(&r), reversed: self.head.at < from })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.to_16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        // Typing with one shape picked writes in it.
        if !self.typing() {
            match self.one_shape() {
                Some((b, id)) if !text.trim().is_empty() => {
                    self.write_in(b, id, cx);
                    self.anchor.at = 0;
                }
                _ => return,
            }
        }
        if let Some(r) = r.map(|r| self.from_16(&r)).or(self.marked.take()) {
            self.anchor = Pos { b: self.head.b, at: r.start };
            self.head = Pos { b: self.head.b, at: r.end };
        }
        self.marked = None;
        if text.is_empty() {
            if self.anchor != self.head {
                self.backspace(false, cx);
            }
        } else {
            self.insert(text, cx);
        }
    }

    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, sel: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        if !self.typing() {
            return;
        }
        if let Some(r) = r.map(|r| self.from_16(&r)).or(self.marked.take()) {
            self.anchor = Pos { b: self.head.b, at: r.start };
            self.head = Pos { b: self.head.b, at: r.end };
        }
        self.step(Step::Type);
        self.cut_out();
        let Pos { b, at } = self.head;
        self.put(b, at..at, Rich::plain(text));
        self.marked = (!text.is_empty()).then(|| at..at + text.len());
        let caret = sel.map_or(text.len(), |s| {
            let mut n = 0;
            text.char_indices().find(|(_, c)| {
                let here = n >= s.end;
                n += c.len_utf16();
                here
            }).map_or(text.len(), |(i, _)| i)
        });
        self.head.at = at + caret;
        self.anchor = self.head;
        self.last = Some((Step::Type, self.head, Instant::now()));
        self.changed(cx);
    }

    fn bounds_for_range(&mut self, r: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let l = self.layout(self.head.b)?;
        let p = l.position_for_index(self.from_16(&r).start)?;
        Some(Bounds::new(p, size(gpui::px(2.), l.line_height())))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let p = self.pos_at(p)?;
        Some(self.text(p.b)[..p.at].encode_utf16().count())
    }
}

impl NotePage {
    fn from_16(&self, r: &Range<usize>) -> Range<usize> {
        let t = self.text(self.head.b);
        let byte = |u: usize| {
            let mut n = 0;
            t.char_indices().find(|(_, c)| {
                let here = n >= u;
                n += c.len_utf16();
                here
            }).map_or(t.len(), |(i, _)| i)
        };
        let a = byte(r.start);
        a..byte(r.end).max(a)
    }

    fn to_16(&self, r: &Range<usize>) -> Range<usize> {
        let t = self.text(self.head.b);
        let n = |b: usize| t[..b.min(t.len())].encode_utf16().count();
        n(r.start)..n(r.end)
    }

    /// How wide the page is, in window pixels.
    pub(super) fn scroll_width(&self) -> f32 {
        let w = self.scroll.bounds().size.width / gpui::px(1.);
        if w > 0. { w } else { 800. }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
