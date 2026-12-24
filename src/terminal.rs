//! A real terminal (PTY + VT emulation via alacritty_terminal), rendered with GPUI.

use crate::request::Request;
use crate::term_gfx;
use crate::{theme, util};
use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as TPoint, Side as TSide};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color as AColor, CursorShape, NamedColor, Rgb};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::prelude::*;
use gpui::*;
use std::borrow::Cow;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Once};
use std::time::Duration;

#[derive(Clone)]
struct Listener(UnboundedSender<TermEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.unbounded_send(event);
    }
}

#[derive(Clone, Copy)]
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub enum TerminalEvent {
    Exited,
    Title,
}

impl EventEmitter<TerminalEvent> for TerminalView {}
impl EventEmitter<Request> for TerminalView {}

struct Geometry {
    origin: Point<Pixels>,
    cell_w: f32,
    line_h: f32,
}

pub struct TerminalView {
    focus: FocusHandle,
    term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    size: Size,
    pub title: String,
    pub cwd: PathBuf,
    pub exited: bool,
    /// It ended with an error of its own.
    pub failed: bool,
    /// Only shows (a log): what's typed goes nowhere.
    pub read_only: bool,
    pub font_size: f32,
    /// The shell's process, to ask which folder it is in; and whether it set the title itself.
    pid: u32,
    named: bool,
    cwd_task: Option<Task<()>>,
    /// ⌘F: what's looked for, where it's found (a grid line, the columns) and the match shown.
    find: Option<regex::Regex>,
    hits: Vec<(i32, Range<usize>)>,
    hit: Option<usize>,
    scroll_acc: f32,
    selecting: bool,
    /// The button is down on a program that takes the mouse: the drag and the release are its too.
    reporting: bool,
    /// The cell last reported to it: moving within one says nothing new.
    reported: Option<(usize, usize)>,
    geometry: Option<Geometry>,
    /// ⌘ held and where the pointer is, and the link under it (display row, columns): underlined.
    cmd_held: bool,
    mouse: Option<Point<Pixels>>,
    link: Option<(usize, Range<usize>)>,
    /// Pictures the program drew (Kitty graphics, Sixel, iTerm2), shared with the PTY's filter.
    gfx: Arc<std::sync::Mutex<term_gfx::Shared>>,
    /// The screen's pixels per point, for the cell size programs ask for.
    scale: f32,
    /// Keys the program in the terminal takes before the app's shortcuts (`takes_first`).
    _keys_first: Subscription,
    _events: Task<()>,
}

thread_local! {
    /// The last key a terminal took before the app's shortcuts: the window's own key handling
    /// (direction letters as arrows) leaves it alone.
    static TAKEN: std::cell::RefCell<Option<Keystroke>> = const { std::cell::RefCell::new(None) };
}

/// Whether a terminal took this key for its program (asked once per key).
pub fn took(ks: &Keystroke) -> bool {
    TAKEN.with(|t| t.borrow_mut().take().is_some_and(|k| k == *ks))
}

static ENV: Once = Once::new();

/// A started shell: emulator state, the PTY writer and the event stream.
pub struct Started {
    term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    events: futures::channel::mpsc::UnboundedReceiver<TermEvent>,
    size: Size,
    pid: u32,
    gfx: Arc<std::sync::Mutex<term_gfx::Shared>>,
}

/// The PTY with its output read through the picture filter (`term_gfx`).
struct GfxPty {
    pty: tty::Pty,
    reader: term_gfx::Filter,
}

/// On Windows the PTY's own reader can't be taken out of it: this reads through it.
#[cfg(windows)]
impl std::io::Read for GfxPty {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use tty::EventedReadWrite as _;
        use std::io::Write as _;
        let Self { pty, reader } = self;
        let read = reader.read_from(buf, |filter, chunk| {
            let answers = filter.answers();
            if !answers.is_empty() {
                pty.writer().write_all(&answers)?;
            }
            pty.reader().read(chunk)
        });
        let answers = reader.answers();
        if !answers.is_empty() {
            pty.writer().write_all(&answers)?;
        }
        read
    }
}

impl tty::EventedReadWrite for GfxPty {
    #[cfg(unix)]
    type Reader = term_gfx::Filter;
    #[cfg(windows)]
    type Reader = Self;
    type Writer = <tty::Pty as tty::EventedReadWrite>::Writer;

    unsafe fn register(&mut self, poll: &Arc<polling::Poller>, interest: polling::Event, mode: polling::PollMode) -> std::io::Result<()> {
        unsafe { self.pty.register(poll, interest, mode) }
    }

    fn reregister(&mut self, poll: &Arc<polling::Poller>, interest: polling::Event, mode: polling::PollMode) -> std::io::Result<()> {
        self.pty.reregister(poll, interest, mode)
    }

    fn deregister(&mut self, poll: &Arc<polling::Poller>) -> std::io::Result<()> {
        self.pty.deregister(poll)
    }

    #[cfg(unix)]
    fn reader(&mut self) -> &mut term_gfx::Filter {
        &mut self.reader
    }

    #[cfg(windows)]
    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut Self::Writer {
        self.pty.writer()
    }
}

impl tty::EventedPty for GfxPty {
    fn next_child_event(&mut self) -> Option<tty::ChildEvent> {
        self.pty.next_child_event()
    }
}

impl alacritty_terminal::event::OnResize for GfxPty {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size)
    }
}

/// Starts the user's login shell in `cwd`.
pub fn start(cwd: &std::path::Path) -> anyhow::Result<Started> {
    #[cfg(unix)]
    let shell = None;
    #[cfg(windows)]
    let shell = Some({
        let (program, args) = crate::system::windows::shell();
        tty::Shell::new(program, args)
    });
    begin(cwd, shell, Vec::new(), false)
}

/// Starts one program instead of a shell; what it printed stays once it ends.
pub fn start_program(program: &std::path::Path, args: Vec<String>, env: Vec<(String, String)>, cwd: &std::path::Path) -> anyhow::Result<Started> {
    begin(cwd, Some(tty::Shell::new(program.to_string_lossy().into_owned(), args)), env, true)
}

fn begin(cwd: &std::path::Path, shell: Option<tty::Shell>, env: Vec<(String, String)>, drain: bool) -> anyhow::Result<Started> {
    ENV.call_once(tty::setup_env);
    let size = Size { cols: 100, rows: 30 };
    let (tx, rx) = unbounded();
    let listener = Listener(tx);
    let config = Config { scrolling_history: 10_000, kitty_keyboard: true, ..Default::default() };
    let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
    let options = tty::Options {
        shell,
        #[cfg(windows)]
        escape_args: true,
        working_directory: Some(cwd.to_path_buf()),
        drain_on_exit: drain,
        env: [("TERM_PROGRAM".to_string(), "oskl".to_string())].into_iter().chain(env).collect(),
    };
    let window_size = WindowSize { num_lines: size.rows as u16, num_cols: size.cols as u16, cell_width: 8, cell_height: 16 };
    let pty = tty::new(&options, window_size, 0)?;
    #[cfg(unix)]
    let pid = pty.child().id();
    #[cfg(windows)]
    let pid = pty.child_watcher().pid().map_or(0, |p| p.get());
    let gfx = Arc::new(std::sync::Mutex::new(term_gfx::Shared::default()));
    #[cfg(unix)]
    let answers = pty.file().try_clone()?;
    #[cfg(windows)]
    let answers = Vec::new();
    let reader = term_gfx::Filter::new(answers, gfx.clone());
    let event_loop = EventLoop::new(term.clone(), listener, GfxPty { pty, reader }, drain, false)?;
    let sender = event_loop.channel();
    let _io = event_loop.spawn();
    Ok(Started { term, sender, events: rx, size, pid, gfx })
}

impl TerminalView {
    pub fn new(started: Started, cwd: PathBuf, font_size: f32, cx: &mut Context<Self>) -> Self {
        let Started { term, sender, events: mut rx, size, pid, gfx } = started;
        // Before the app's shortcuts: a key the program in the terminal uses goes to it.
        let weak = cx.entity().downgrade();
        let keys_first = cx.intercept_keystrokes(move |ev, window, cx| {
            let Some(view) = weak.upgrade() else { return };
            if window.has_pending_keystrokes() || !view.read(cx).focus.is_focused(window) {
                return;
            }
            if view.update(cx, |v, cx| v.take_key(&ev.keystroke, cx)) {
                TAKEN.with(|t| *t.borrow_mut() = Some(ev.keystroke.clone()));
                cx.stop_propagation();
            }
        });
        let events = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                // Coalesce bursts of output into one repaint.
                let mut batch = vec![ev];
                while let Ok(more) = rx.try_recv() {
                    batch.push(more);
                }
                let alive = this
                    .update(cx, |view, cx| {
                        for ev in batch {
                            view.handle_event(ev, cx);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });
        #[cfg(windows)]
        let shell = String::from("powershell");
        #[cfg(not(windows))]
        let shell = std::env::var("SHELL").unwrap_or_else(|_| if cfg!(target_os = "macos") { "zsh" } else { crate::system::SHELL }.into());
        let title = shell.rsplit(crate::system::SEPARATORS).next().unwrap_or("shell").to_string();
        Self {
            focus: cx.focus_handle(),
            term,
            sender,
            size,
            title,
            cwd,
            exited: false,
            failed: false,
            read_only: false,
            font_size,
            pid,
            named: false,
            cwd_task: None,
            find: None,
            hits: Vec::new(),
            hit: None,
            scroll_acc: 0.,
            selecting: false,
            reporting: false,
            reported: None,
            geometry: None,
            cmd_held: false,
            mouse: None,
            link: None,
            gfx,
            scale: 2.,
            _keys_first: keys_first,
            _events: events,
        }
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        if self.read_only {
            return;
        }
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.sender.send(Msg::Input(bytes));
        }
    }

    /// What the screen shows, line by line (tests).
    #[cfg(test)]
    pub fn screen_text(&self) -> String {
        use alacritty_terminal::grid::Dimensions;
        let term = self.term.lock();
        (0..term.grid().screen_lines())
            .map(|l| (0..term.grid().columns()).map(|c| term.grid()[Line(l as i32)][Column(c)].c).collect::<String>().trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[cfg(test)]
    pub fn cell_center(&self, col: usize, row: usize) -> Point<Pixels> {
        let g = self.geometry.as_ref().expect("drawn");
        point(g.origin.x + px((col as f32 + 0.5) * g.cell_w), g.origin.y + px((row as f32 + 0.5) * g.line_h))
    }

    pub fn run(&self, command: &str) {
        self.write(format!("{command}\r").into_bytes());
    }

    /// The same for a line of `sh`, for tests: on Windows the shell in the terminal is another one.
    #[cfg(test)]
    pub fn run_sh(&self, line: &str) {
        self.run(&for_shell(line));
    }

    fn handle_event(&mut self, ev: TermEvent, cx: &mut Context<Self>) {
        match ev {
            // Windows names a console after the program in it: the tab says that better.
            TermEvent::Title(t) if cfg!(windows) && t.to_lowercase().ends_with(".exe") => {}
            TermEvent::Title(t) => {
                self.title = t;
                self.named = true;
                cx.emit(TerminalEvent::Title);
            }
            TermEvent::Wakeup => self.watch_cwd(cx),
            TermEvent::ResetTitle => {}
            // The device attributes: a VT220 that draws Sixel (4) in colour (22).
            TermEvent::PtyWrite(s) if s == "\x1b[?6c" => self.write(&b"\x1b[?62;4;22c"[..]),
            TermEvent::PtyWrite(s) => self.write(s.into_bytes()),
            TermEvent::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            TermEvent::ClipboardLoad(_, f) => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                self.write(f(&text).into_bytes());
            }
            TermEvent::ColorRequest(ix, f) => {
                let c = palette(ix);
                self.write(f(c).into_bytes());
            }
            TermEvent::TextAreaSizeRequest(f) => {
                let ws = self.window_size();
                self.write(f(ws).into_bytes());
            }
            ev @ (TermEvent::Exit | TermEvent::ChildExit(_)) => {
                if let TermEvent::ChildExit(how) = ev {
                    self.failed = !how.success();
                }
                if !self.exited {
                    self.exited = true;
                    cx.emit(TerminalEvent::Exited);
                }
            }
            _ => {}
        }
    }

    /// The shell is running a program (anything started from it that hasn't ended).
    pub fn busy(&self) -> bool {
        !self.exited && crate::system::has_children(self.pid)
    }

    /// The tab's name: what the shell titled itself, else the shell and the folder it's in.
    pub fn label(&self) -> String {
        match self.cwd.file_name() {
            Some(dir) if !self.named => format!("{} · {}", self.title, dir.to_string_lossy()),
            _ => self.title.clone(),
        }
    }

    /// The shell may have gone to another folder (`cd`): its process is asked once its output has
    /// stopped for a moment (an escape sequence for it, OSC 7, isn't passed on by the emulator).
    fn watch_cwd(&mut self, cx: &mut Context<Self>) {
        let pid = self.pid;
        self.cwd_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let Some(now) = crate::system::folder_of(pid) else { return };
            this.update(cx, |view, cx| {
                if view.cwd != now {
                    view.cwd = now;
                    cx.emit(TerminalEvent::Title);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// ⌘F: marks what matches in the screen and its history, shows the last one. How many, and which.
    pub fn set_find(&mut self, re: Option<regex::Regex>, cx: &mut Context<Self>) -> (usize, Option<usize>) {
        self.find = re;
        self.collect_hits();
        self.hit = self.hits.len().checked_sub(1);
        if let Some(h) = self.hit {
            self.show_hit(h);
        }
        cx.notify();
        (self.hits.len(), self.hit)
    }

    /// The next match down (the one above when not `forward`), wrapping around.
    pub fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) -> Option<usize> {
        // New output may have come since.
        self.collect_hits();
        let n = self.hits.len();
        if n == 0 {
            return None;
        }
        let next = match self.hit.filter(|h| *h < n) {
            Some(h) if forward => (h + 1) % n,
            Some(h) => (h + n - 1) % n,
            None => n - 1,
        };
        self.hit = Some(next);
        self.show_hit(next);
        cx.notify();
        self.hit
    }

    fn collect_hits(&mut self) {
        self.hits.clear();
        let Some(re) = &self.find else { return };
        let term = self.term.lock();
        let grid = term.grid();
        for line in grid.topmost_line().0..=grid.bottommost_line().0 {
            // One char per cell, so a char's place in the text is its column.
            let text: String = (0..grid.columns()).map(|c| if grid[Line(line)][Column(c)].c == '\0' { ' ' } else { grid[Line(line)][Column(c)].c }).collect();
            for m in re.find_iter(&text).filter(|m| !m.is_empty()) {
                self.hits.push((line, text[..m.start()].chars().count()..text[..m.end()].chars().count()));
            }
            if self.hits.len() >= 10_000 {
                break;
            }
        }
        self.hit = self.hit.filter(|h| *h < self.hits.len());
    }

    /// Scrolls so the match is on screen, in the middle when it wasn't.
    fn show_hit(&mut self, hit: usize) {
        let Some((line, _)) = self.hits.get(hit) else { return };
        let mut term = self.term.lock();
        let (offset, rows) = (term.grid().display_offset() as i32, self.size.rows as i32);
        if !(0..rows).contains(&(line + offset)) {
            term.scroll_display(Scroll::Delta((rows / 2 - line).max(0) - offset));
        }
    }

    /// The grid, and a cell in device pixels (programs that draw pictures size them with it).
    fn window_size(&self) -> WindowSize {
        let (cw, lh) = self.geometry.as_ref().map(|g| (g.cell_w * self.scale, g.line_h * self.scale)).unwrap_or((16., 32.));
        WindowSize { num_lines: self.size.rows as u16, num_cols: self.size.cols as u16, cell_width: cw.round() as u16, cell_height: lh.round() as u16 }
    }

    fn resize(&mut self, cols: usize, rows: usize) {
        if cols == self.size.cols && rows == self.size.rows {
            return;
        }
        self.size = Size { cols, rows };
        self.term.lock().resize(self.size);
        let _ = self.sender.send(Msg::Resize(self.window_size()));
    }

    // ------------------------------------------------------------ keyboard

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let ours = ours(ks);
        // Keyboard scrollback (like iTerm): ⇧PgUp/⇧PgDn a page, ⇧⌘↑/⇧⌘↓ top/bottom.
        // Full-screen apps (vim, less, htop) get these keys themselves.
        if m.shift && !self.term.lock().mode().contains(TermMode::ALT_SCREEN) {
            let scroll = match (ks.key.as_str(), ours) {
                ("pageup", _) => Some(Scroll::PageUp),
                ("pagedown", _) => Some(Scroll::PageDown),
                ("up", true) | ("home", _) => Some(Scroll::Top),
                ("down", true) | ("end", _) => Some(Scroll::Bottom),
                _ => None,
            };
            if let Some(scroll) = scroll {
                self.term.lock().scroll_display(scroll);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if ours {
            match ks.key.as_str() {
                "c" => {
                    // Without the cells that hold pictures.
                    let text = self.term.lock().selection_to_string().map(|s| s.replace(|c| c as u32 >= term_gfx::PLACEHOLDER, ""));
                    if let Some(text) = text.filter(|s| !s.is_empty()) {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        cx.stop_propagation();
                    } else {
                        // Nothing selected here: a program with its own selection copies it, when
                        // it can be told of ⌘ keys (the Kitty keyboard protocol).
                        let mode = *self.term.lock().mode();
                        if mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL)
                            && let Some(bytes) = key_bytes(ks, mode, KeyEvent::Press)
                        {
                            self.write(bytes);
                            cx.stop_propagation();
                        }
                    }
                }
                "a" if !m.alt && (!cfg!(target_os = "macos") || !m.shift && !m.control) => {
                    self.select_all();
                    cx.stop_propagation();
                    cx.notify();
                }
                "v" => {
                    self.paste(cx);
                    cx.stop_propagation();
                }
                "k" if !cfg!(target_os = "macos") || !m.shift => {
                    let mut term = self.term.lock();
                    term.grid_mut().clear_history();
                    drop(term);
                    self.write(&b"\x0c"[..]);
                    cx.stop_propagation();
                }
                _ => {} // let app shortcuts (⌘P, ⌘\\, ⌘W …) through
            }
            return;
        }
        // Keys the app keeps even inside the terminal.
        if m.control && matches!(ks.key.as_str(), "`" | "tab") {
            return;
        }
        let mode = *self.term.lock().mode();
        if let Some(bytes) = key_bytes(ks, mode, if ev.is_held { KeyEvent::Repeat } else { KeyEvent::Press }) {
            {
                let mut term = self.term.lock();
                term.scroll_display(Scroll::Bottom);
                term.selection = None;
            }
            self.write(bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// A key, before the app's shortcuts: sent to the program when it takes it first.
    fn take_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let mode = *self.term.lock().mode();
        if !takes_first(ks, mode) {
            return false;
        }
        let Some(bytes) = key_bytes(ks, mode, KeyEvent::Press) else { return false };
        {
            let mut term = self.term.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
        }
        self.write(bytes);
        cx.notify();
        true
    }

    /// A key let go: reported only to programs that asked (the Kitty keyboard protocol's events).
    fn key_up(&mut self, ev: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mode = *self.term.lock().mode();
        if !mode.contains(TermMode::REPORT_EVENT_TYPES) || ev.keystroke.modifiers.platform {
            return;
        }
        if let Some(bytes) = key_bytes(&ev.keystroke, mode, KeyEvent::Release) {
            self.write(bytes);
            cx.stop_propagation();
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.term.lock().mode().contains(TermMode::BRACKETED_PASTE) {
            self.write(format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes());
        } else {
            self.write(text.into_bytes());
        }
    }

    /// ⌘A: the history and the screen, down to the last line with something on it.
    fn select_all(&mut self) {
        use alacritty_terminal::grid::Dimensions;
        let mut term = self.term.lock();
        let (top, bottom, cols) = (term.topmost_line().0, term.bottommost_line().0, term.columns());
        let blank = |l: i32| (0..cols).all(|c| term.grid()[Line(l)][Column(c)].c == ' ');
        let Some(last) = (top..=bottom).rev().find(|l| !blank(*l)) else { return };
        let mut all = Selection::new(SelectionType::Simple, TPoint::new(Line(top), Column(0)), TSide::Left);
        all.update(TPoint::new(Line(last), Column(cols - 1)), TSide::Right);
        term.selection = Some(all);
    }

    // ------------------------------------------------------------ mouse

    fn grid_point(&self, p: Point<Pixels>) -> Option<(usize, usize)> {
        let g = self.geometry.as_ref()?;
        let x = ((p.x - g.origin.x) / px(1.)).max(0.);
        let y = ((p.y - g.origin.y) / px(1.)).max(0.);
        let col = ((x / g.cell_w) as usize).min(self.size.cols.saturating_sub(1));
        let row = ((y / g.line_h) as usize).min(self.size.rows.saturating_sub(1));
        Some((col, row))
    }

    fn term_point(&self, col: usize, row: usize) -> TPoint {
        let offset = self.term.lock().grid().display_offset() as i32;
        TPoint::new(Line(row as i32 - offset), Column(col))
    }

    /// Whether the program takes the mouse. (⇧ keeps it for selecting text here.)
    fn takes_mouse(&self, keys: &Modifiers) -> bool {
        let mode = *self.term.lock().mode();
        mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE) && !keys.shift
    }

    fn mouse_report(&self, button: u8, col: usize, row: usize, pressed: bool) {
        let suffix = if pressed { 'M' } else { 'm' };
        self.write(format!("\x1b[<{button};{};{}{suffix}", col + 1, row + 1).into_bytes());
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some((col, row)) = self.grid_point(ev.position) else { return };
        if crate::keybindings::cmd(&ev.modifiers) {
            // ⌘-click opens web addresses and file:line references printed in the terminal.
            match self.link_at(col, row).map(|(l, _)| l) {
                Some(Link::Url(url)) => cx.open_url(&url),
                Some(Link::File(path, line)) => {
                    let path = if PathBuf::from(&path).is_absolute() { PathBuf::from(path) } else { self.cwd.join(path) };
                    cx.emit(Request::OpenFile { path, line: Some(line), preview: false });
                }
                Some(Link::Commit(sha)) => {
                    let known = crate::system::command(crate::git::program()).arg("-C").arg(&self.cwd).args(["cat-file", "-e", &format!("{sha}^{{commit}}")]).status().is_ok_and(|s| s.success());
                    if known {
                        cx.emit(Request::OpenCommit(sha));
                    }
                }
                None => {}
            }
            return;
        }
        if self.takes_mouse(&ev.modifiers) {
            self.term.lock().selection = None;
            self.mouse_report(held(&ev.modifiers), col, row, true);
            (self.reporting, self.reported) = (true, Some((col, row)));
            cx.notify();
            return;
        }
        let point = self.term_point(col, row);
        let ty = match ev.click_count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        self.term.lock().selection = Some(Selection::new(ty, point, TSide::Left));
        self.selecting = true;
        cx.notify();
    }

    /// Finds the link under the pointer while ⌘ is held (it's what a ⌘-click would open).
    fn update_link(&mut self, cx: &mut Context<Self>) {
        let link = self.mouse.filter(|_| self.cmd_held).and_then(|p| self.grid_point(p)).and_then(|(col, row)| self.link_at(col, row).map(|(_, cols)| (row, cols)));
        if link != self.link {
            self.link = link;
            cx.notify();
        }
    }

    fn modifiers_changed(&mut self, ev: &ModifiersChangedEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.cmd_held = crate::keybindings::cmd(&ev.modifiers);
        self.update_link(cx);
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.mouse = Some(ev.position);
        self.cmd_held = crate::keybindings::cmd(&ev.modifiers);
        self.update_link(cx);
        if !ev.dragging() {
            self.selecting = false;
        }
        let Some((col, row)) = self.grid_point(ev.position) else { return };
        // The program's: a drag that started on it, and any movement if it asked for all of it.
        // (Asking for all movement replaces asking for drags, in the terminal's modes.)
        let mode = *self.term.lock().mode();
        let wanted = if ev.dragging() { self.reporting && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) } else { mode.contains(TermMode::MOUSE_MOTION) && self.takes_mouse(&ev.modifiers) };
        if wanted {
            if self.reported != Some((col, row)) {
                self.reported = Some((col, row));
                self.mouse_report(if ev.dragging() { 32 } else { 35 } + held(&ev.modifiers), col, row, true);
            }
            return;
        }
        if self.selecting {
            let point = self.term_point(col, row);
            if let Some(sel) = self.term.lock().selection.as_mut() {
                sel.update(point, TSide::Right);
            }
            cx.notify();
        }
    }

    fn mouse_up(&mut self, ev: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        if std::mem::take(&mut self.reporting)
            && self.term.lock().mode().intersects(TermMode::MOUSE_MODE)
            && let Some((col, row)) = self.grid_point(ev.position)
        {
            self.mouse_report(held(&ev.modifiers), col, row, false);
        }
        // A click without a drag clears the selection.
        let mut term = self.term.lock();
        if term.selection.as_ref().is_some_and(|s| s.is_empty()) {
            term.selection = None;
        }
        drop(term);
        cx.notify();
    }

    fn scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lh = self.geometry.as_ref().map(|g| g.line_h).unwrap_or(16.);
        self.scroll_acc += ev.delta.pixel_delta(px(lh)).y / px(1.);
        let lines = (self.scroll_acc / lh) as i32;
        if lines == 0 {
            return;
        }
        self.scroll_acc -= lines as f32 * lh;
        let mode = *self.term.lock().mode();
        if mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE) {
            let (col, row) = self.grid_point(ev.position).unwrap_or((0, 0));
            let button = if lines > 0 { 64 } else { 65 };
            for _ in 0..lines.abs().min(10) {
                self.mouse_report(button, col, row, true);
            }
        } else if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            // less, man, vim without mouse: scroll with arrow keys.
            let seq: &[u8] = if lines > 0 { b"\x1bOA" } else { b"\x1bOB" };
            let mut bytes = Vec::new();
            for _ in 0..lines.abs().min(10) {
                bytes.extend_from_slice(seq);
            }
            self.write(bytes);
        } else {
            self.term.lock().scroll_display(Scroll::Delta(lines));
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The link under a cell and the columns it spans.
    fn link_at(&self, col: usize, row: usize) -> Option<(Link, Range<usize>)> {
        let term = self.term.lock();
        let offset = term.grid().display_offset() as i32;
        let line = Line(row as i32 - offset);
        let text: String = (0..self.size.cols).map(|c| term.grid()[line][Column(c)].c).collect();
        link_in_line(&text, col, &self.cwd)
    }
}

/// The ⌥ and ⌃ held, as a mouse report adds them to its button.
fn held(m: &Modifiers) -> u8 {
    8 * m.alt as u8 + 16 * m.control as u8
}

/// The link at column `col` of a printed line, and the columns of the word it is in (the
/// whitespace-separated token under the pointer). A bare existing file name counts, relative to `cwd`.
fn link_in_line(text: &str, col: usize, cwd: &std::path::Path) -> Option<(Link, Range<usize>)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.get(col).is_none_or(|c| c.is_whitespace()) {
        return None;
    }
    let mut start = col;
    while start > 0 && !chars[start - 1].is_whitespace() {
        start -= 1;
    }
    let mut end = col;
    while end < chars.len() && !chars[end].is_whitespace() {
        end += 1;
    }
    let token: String = chars[start..end].iter().collect();
    link_in(&token)
        .or_else(|| {
            let t = token.trim_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '.' && c != '_' && c != '-');
            cwd.join(t).is_file().then(|| Link::File(t.to_string(), 1))
        })
        .map(|l| (l, start..end))
}

/// What a click on printed text opens.
#[derive(Debug, PartialEq)]
enum Link {
    Url(String),
    File(String, usize),
    /// A word shaped like a commit hash (checked against the repository on click).
    Commit(String),
}

/// What a word of terminal output points to: a web address (http or https only), or a file
/// with the line it names (`src/a.rs:12:5`).
fn link_in(token: &str) -> Option<Link> {
    // Punctuation around a word isn't part of it: (https://x.dev/a), <https://x.dev>, "…".
    let url = token.trim_matches(|c: char| matches!(c, '(' | ')' | '<' | '>' | '[' | ']' | '"' | '\'' | ',' | ';' | '.' | ':' | '!' | '?'));
    if url.starts_with("http://") || url.starts_with("https://") {
        return (url.len() > "https://".len()).then(|| Link::Url(url.to_string()));
    }
    util::parse_location(token).map(|(path, line, _)| Link::File(path, line)).or_else(|| {
        let word = token.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        util::sha_like(word).then(|| Link::Commit(word.to_string()))
    })
}

impl Drop for TerminalView {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

/// Bytes a key press sends to the shell (xterm conventions; ⌥ acts as Meta).
/// Pressed, held down (repeating) or let go: the Kitty keyboard protocol tells them apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum KeyEvent {
    Press,
    Repeat,
    Release,
}

/// Keys that are the app's in a terminal: ⌘ ones; elsewhere Ctrl+Shift, as in every terminal there
/// (Ctrl alone is the shell's: Ctrl+C stops a program), Ctrl+Alt, and Ctrl+Page Up and Down.
fn ours(ks: &Keystroke) -> bool {
    let m = &ks.modifiers;
    m.platform || !cfg!(target_os = "macos") && m.control && (m.shift || m.alt || matches!(ks.key.as_str(), "pageup" | "pagedown"))
}

/// Whether the program in the terminal gets this key before the app's shortcuts. ⌘ keys stay the
/// app's (no terminal sends them). ⌃ and ⌥ keys go to the program when it can receive them: a
/// full-screen program (zellij, tmux, vim, htop…) or one that turned on the Kitty keyboard
/// protocol takes all of them, the shell at its prompt all but the direction letters (⌥ or ⌃⌥ +
/// h j k l…), which stay arrow keys there, and ⌃⇧ letters. A key with no terminal encoding (⌃1–9, ⌃`, ⌃Tab…)
/// stays the app's unless the program asked for every key.
fn takes_first(ks: &Keystroke, mode: TermMode) -> bool {
    let m = &ks.modifiers;
    if ours(ks) || !(m.control || m.alt) {
        return false;
    }
    // Alt+1–9 go to the spaces, Alt+← → back and forward (⌃ keys on a Mac, which terminals don't send).
    if !cfg!(target_os = "macos") && m.alt && !m.control && (ks.key.chars().all(|c| c.is_ascii_digit()) || matches!(ks.key.as_str(), "left" | "right")) {
        return false;
    }
    let every_key = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    // ⌃Tab is just Tab to a terminal.
    if !every_key && (legacy_bytes(ks, mode).is_none() || (m.control && ks.key == "tab")) {
        return false;
    }
    // ⌃⇧ + a letter is the same as ⌃ + it to a shell, so the app's shortcut (⌃⇧G) holds there.
    let shifted_letter = m.control && m.shift && ks.key.chars().count() == 1;
    let program = mode.intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE | TermMode::KITTY_KEYBOARD_PROTOCOL);
    program || (!shifted_letter && crate::keybindings::translate_arrow(ks).is_none())
}

/// What a key sends to the program.
fn key_bytes(ks: &Keystroke, mode: TermMode, event: KeyEvent) -> Option<Vec<u8>> {
    if mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL) {
        return kitty_bytes(ks, mode, event);
    }
    if event == KeyEvent::Release {
        return None;
    }
    legacy_bytes(ks, mode)
}

/// The Kitty keyboard protocol (https://sw.kovidgoyal.net/kitty/keyboard-protocol/): keys as
/// `CSI code[:shifted];modifiers[:event];text u`, so programs tell ⌃I from Tab, ⌃⇧A from ⌃A,
/// and see keys held and let go.
fn kitty_bytes(ks: &Keystroke, mode: TermMode, event: KeyEvent) -> Option<Vec<u8>> {
    let m = &ks.modifiers;
    let all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let events = mode.contains(TermMode::REPORT_EVENT_TYPES);
    if event != KeyEvent::Press && !events {
        return if event == KeyEvent::Repeat { legacy_bytes(ks, mode) } else { None };
    }
    let mods = 1 + m.shift as u32 + 2 * (m.alt as u32) + 4 * (m.control as u32) + 8 * (m.platform as u32);
    let key = ks.key.as_str();
    // Code and final byte: keys with their own legacy CSI keep its form, the rest are `u`.
    let (code, fin): (u32, char) = match key {
        "escape" => (27, 'u'),
        "enter" => (13, 'u'),
        "tab" => (9, 'u'),
        "backspace" => (127, 'u'),
        "space" => (32, 'u'),
        "insert" => (2, '~'),
        "delete" => (3, '~'),
        "pageup" => (5, '~'),
        "pagedown" => (6, '~'),
        "up" => (1, 'A'),
        "down" => (1, 'B'),
        "right" => (1, 'C'),
        "left" => (1, 'D'),
        "home" => (1, 'H'),
        "end" => (1, 'F'),
        "f1" => (1, 'P'),
        "f2" => (1, 'Q'),
        "f3" => (13, '~'),
        "f4" => (1, 'S'),
        "f5" => (15, '~'),
        "f6" => (17, '~'),
        "f7" => (18, '~'),
        "f8" => (19, '~'),
        "f9" => (20, '~'),
        "f10" => (21, '~'),
        "f11" => (23, '~'),
        "f12" => (24, '~'),
        _ => {
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else { return None };
            (c.to_lowercase().next().unwrap_or(c) as u32, 'u')
        }
    };
    let text = ks.key_char.clone().filter(|t| !t.chars().any(char::is_control));
    // Without "every key": typed text stays text, and Enter, Tab and Backspace stay as they were
    // unless ⌃ or ⌥ is held.
    let plain = !m.control && !m.alt && !m.platform;
    // ⇧Enter, ⇧Tab and ⇧Backspace are told apart from the plain ones.
    let shifted_control = m.shift && matches!(code, 9 | 13 | 127) && fin == 'u';
    if !all && plain && code != 27 && !shifted_control {
        // Releases of text keys are only for programs that asked for every key.
        return if event == KeyEvent::Release { None } else { legacy_bytes(ks, mode) };
    }
    let ev = match event {
        KeyEvent::Press => 1,
        KeyEvent::Repeat => 2,
        KeyEvent::Release => 3,
    };
    let mut s = String::from("\x1b[");
    let legacy_letter = fin != 'u' && fin != '~';
    if !(legacy_letter && mods == 1 && ev == 1) {
        s.push_str(&code.to_string());
    }
    if fin == 'u' && mode.contains(TermMode::REPORT_ALTERNATE_KEYS) && m.shift {
        if let Some(shifted) = text.as_ref().and_then(|t| t.chars().next()).filter(|c| *c as u32 != code) {
            s.push_str(&format!(":{}", shifted as u32));
        }
    }
    let with_text = all && mode.contains(TermMode::REPORT_ASSOCIATED_TEXT) && event != KeyEvent::Release && !m.control && text.is_some();
    if mods > 1 || ev > 1 || with_text {
        s.push_str(&format!(";{mods}"));
        if ev > 1 {
            s.push_str(&format!(":{ev}"));
        }
    }
    if with_text && let Some(t) = &text {
        s.push(';');
        s.push_str(&t.chars().map(|c| (c as u32).to_string()).collect::<Vec<_>>().join(":"));
    }
    s.push(fin);
    Some(s.into_bytes())
}

/// The legacy (xterm) encoding.
fn legacy_bytes(ks: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = &ks.modifiers;
    let key = ks.key.as_str();
    let modp = 1 + m.shift as u8 + 2 * (m.alt as u8) + 4 * (m.control as u8);
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let csi_letter = |c: char| -> Vec<u8> {
        if modp > 1 {
            format!("\x1b[1;{modp}{c}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{c}").into_bytes()
        } else {
            format!("\x1b[{c}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if modp > 1 { format!("\x1b[{n};{modp}~").into_bytes() } else { format!("\x1b[{n}~").into_bytes() }
    };
    let esc = |mut v: Vec<u8>| -> Vec<u8> {
        if m.alt {
            v.insert(0, 0x1b);
        }
        v
    };
    Some(match key {
        "enter" => esc(b"\r".to_vec()),
        "backspace" => esc(if m.control { vec![0x08] } else { vec![0x7f] }),
        "tab" => if m.shift { b"\x1b[Z".to_vec() } else { b"\t".to_vec() },
        "escape" => b"\x1b".to_vec(),
        "space" => if m.control { vec![0] } else { esc(b" ".to_vec()) },
        "up" => csi_letter('A'),
        "down" => csi_letter('B'),
        "right" => csi_letter('C'),
        "left" => csi_letter('D'),
        "home" => csi_letter('H'),
        "end" => csi_letter('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => b"\x1bOP".to_vec(),
        "f2" => b"\x1bOQ".to_vec(),
        "f3" => b"\x1bOR".to_vec(),
        "f4" => b"\x1bOS".to_vec(),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        _ => {
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.clone().next()) else {
                // Multi-char key names we don't map; fall back to typed text.
                return ks.key_char.as_ref().map(|s| s.as_bytes().to_vec());
            };
            if m.control {
                let code = match c {
                    'a'..='z' => c as u8 - b'a' + 1,
                    '@' => 0,
                    '[' => 0x1b,
                    '\\' => 0x1c,
                    ']' => 0x1d,
                    '^' => 0x1e,
                    '_' | '-' | '/' => 0x1f,
                    _ => return None,
                };
                return Some(esc(vec![code]));
            }
            if m.alt {
                // Option as Meta: send ESC + the unmodified key.
                let s = if m.shift { c.to_uppercase().to_string() } else { c.to_string() };
                return Some(esc(s.into_bytes()));
            }
            ks.key_char.clone().unwrap_or_else(|| c.to_string()).into_bytes()
        }
    })
}

// ---------------------------------------------------------------- fonts and shapes

/// The fonts a terminal cell falls back to: the app's own icon font (`theme::load_icon_font`),
/// then the system's symbols and emoji, and any Nerd Font installed.
fn fallback_fonts() -> Vec<String> {
    let mut fonts = vec![theme::ICON_FONT.to_string()];
    fonts.extend((if cfg!(target_os = "macos") { ["Apple Color Emoji", "Apple Symbols", "Menlo"] } else if cfg!(windows) { ["Segoe UI Emoji", "DejaVu Sans Mono", "Segoe UI Symbol"] } else { ["Noto Color Emoji", "DejaVu Sans Mono", "DejaVu Sans"] }).into_iter().filter(|f| theme::is_installed(f)).map(String::from));
    fonts.extend(theme::installed_like("Nerd Font").into_iter().filter(|f| f.contains("Mono")).take(2));
    fonts
}

/// Nerd Font icons and other symbols from the Private Use Areas, drawn at most two cells wide.
fn is_icon(c: char) -> bool {
    matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..=0xFFFFD)
}

enum Shape {
    Rect(Bounds<Pixels>),
    Path(Path<Pixels>),
}

/// Box-drawing lines (U+2500–257F) and Powerline's separators (U+E0B0–E0BF) as shapes filling the
/// cell exactly, so borders and status bars join with no gaps whatever the font.
fn sprite(c: char, x: Pixels, y: Pixels, w: Pixels, h: Pixels, t: Pixels) -> Option<Vec<Shape>> {
    let code = c as u32;
    let (cx, cy) = (x + w / 2., y + h / 2.);
    let mut out = Vec::new();
    let path = |pts: &[(Pixels, Pixels)], stroke: Option<Pixels>| -> Option<Shape> {
        let mut b = match stroke {
            Some(width) => PathBuilder::stroke(width),
            None => PathBuilder::fill(),
        };
        b.move_to(point(pts[0].0, pts[0].1));
        for p in &pts[1..] {
            b.line_to(point(p.0, p.1));
        }
        if stroke.is_none() {
            b.close();
        }
        b.build().ok().map(Shape::Path)
    };
    match code {
        // Powerline: solid and thin arrows, half circles, triangles and slants.
        0xE0B0 => out.extend(path(&[(x, y), (x + w, cy), (x, y + h)], None)),
        0xE0B2 => out.extend(path(&[(x + w, y), (x, cy), (x + w, y + h)], None)),
        0xE0B1 => out.extend(path(&[(x, y), (x + w, cy), (x, y + h)], Some(t))),
        0xE0B3 => out.extend(path(&[(x + w, y), (x, cy), (x + w, y + h)], Some(t))),
        0xE0B4 | 0xE0B5 | 0xE0B6 | 0xE0B7 => {
            let right = code <= 0xE0B5;
            let (from, edge) = if right { (x, x + w) } else { (x + w, x) };
            let mut b = if code % 2 == 0 { PathBuilder::fill() } else { PathBuilder::stroke(t) };
            b.move_to(point(from, y));
            b.curve_to(point(edge, cy), point(edge, y));
            b.curve_to(point(from, y + h), point(edge, y + h));
            if code % 2 == 0 {
                b.close();
            }
            out.extend(b.build().ok().map(Shape::Path));
        }
        0xE0B8 => out.extend(path(&[(x, y), (x + w, y + h), (x, y + h)], None)),
        0xE0BA => out.extend(path(&[(x + w, y), (x + w, y + h), (x, y + h)], None)),
        0xE0BC => out.extend(path(&[(x, y), (x + w, y), (x, y + h)], None)),
        0xE0BE => out.extend(path(&[(x, y), (x + w, y), (x + w, y + h)], None)),
        0xE0B9 | 0xE0BF => out.extend(path(&[(x, y), (x + w, y + h)], Some(t))),
        0xE0BB | 0xE0BD => out.extend(path(&[(x + w, y), (x, y + h)], Some(t))),
        // Diagonals.
        0x2571 => out.extend(path(&[(x + w, y), (x, y + h)], Some(t))),
        0x2572 => out.extend(path(&[(x, y), (x + w, y + h)], Some(t))),
        0x2573 => {
            out.extend(path(&[(x + w, y), (x, y + h)], Some(t)));
            out.extend(path(&[(x, y), (x + w, y + h)], Some(t)));
        }
        // Rounded corners.
        0x256D..=0x2570 => {
            let r = (w.min(h)) / 2.;
            let (vy, hx) = match code {
                0x256D => (y + h, x + w),
                0x256E => (y + h, x),
                0x256F => (y, x),
                _ => (y, x + w),
            };
            let dir_y = if vy > cy { 1. } else { -1. };
            let dir_x = if hx > cx { 1. } else { -1. };
            let mut b = PathBuilder::stroke(t);
            b.move_to(point(cx, vy));
            b.line_to(point(cx, cy + r * dir_y));
            b.curve_to(point(cx + r * dir_x, cy), point(cx, cy));
            b.line_to(point(hx, cy));
            out.extend(b.build().ok().map(Shape::Path));
        }
        // Dashed lines: 2, 3 or 4 dashes.
        0x2504..=0x250B | 0x254C..=0x254F => {
            let (n, heavy, vertical) = match code {
                0x2504 => (3, false, false),
                0x2505 => (3, true, false),
                0x2506 => (3, false, true),
                0x2507 => (3, true, true),
                0x2508 => (4, false, false),
                0x2509 => (4, true, false),
                0x250A => (4, false, true),
                0x250B => (4, true, true),
                0x254C => (2, false, false),
                0x254D => (2, true, false),
                0x254E => (2, false, true),
                _ => (2, true, true),
            };
            let th = if heavy { t * 2. } else { t };
            for i in 0..n {
                if vertical {
                    let seg = h / n as f32;
                    out.push(Shape::Rect(Bounds::new(point(cx - th / 2., y + seg * i as f32 + seg / 4.), size(th, seg / 2.))));
                } else {
                    let seg = w / n as f32;
                    out.push(Shape::Rect(Bounds::new(point(x + seg * i as f32 + seg / 4., cy - th / 2.), size(seg / 2., th))));
                }
            }
        }
        // Straight lines, corners, tees and crosses: each arm light, heavy or double.
        0x2500..=0x257F => {
            let [up, right, down, left] = box_arms(code)?;
            let thick = |weight: u8| match weight {
                2 => t * 2.,
                3 => t * 3.,
                _ => t,
            };
            let across_v = thick(up.max(down));
            let across_h = thick(left.max(right));
            let arm = |out: &mut Vec<Shape>, weight: u8, horizontal: bool, toward_end: bool| {
                if weight == 0 {
                    return;
                }
                // Where it starts: past the middle by half the crossing line, so joins fill.
                let (from, to) = if horizontal {
                    if toward_end { (cx - across_v / 2., x + w) } else { (x, cx + across_v / 2.) }
                } else if toward_end {
                    (cy - across_h / 2., y + h)
                } else {
                    (y, cy + across_h / 2.)
                };
                let lanes: Vec<(Pixels, Pixels)> = if weight == 3 { vec![(-t * 1.5, t), (t * 0.5, t)] } else { vec![(-thick(weight) / 2., thick(weight))] };
                for (off, th) in lanes {
                    out.push(Shape::Rect(if horizontal {
                        Bounds::new(point(from, cy + off), size(to - from, th))
                    } else {
                        Bounds::new(point(cx + off, from), size(th, to - from))
                    }));
                }
            };
            arm(&mut out, up, false, false);
            arm(&mut out, down, false, true);
            arm(&mut out, left, true, false);
            arm(&mut out, right, true, true);
        }
        _ => return None,
    }
    Some(out)
}

/// A box-drawing character's arms (up, right, down, left): 0 none, 1 light, 2 heavy, 3 double.
fn box_arms(code: u32) -> Option<[u8; 4]> {
    const ARMS: &[[u8; 4]] = &[
        [0, 1, 0, 1], [0, 2, 0, 2], [1, 0, 1, 0], [2, 0, 2, 0], // ─ ━ │ ┃
        [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], // dashes (drawn apart)
        [0, 1, 1, 0], [0, 2, 1, 0], [0, 1, 2, 0], [0, 2, 2, 0], // ┌ ┍ ┎ ┏
        [0, 0, 1, 1], [0, 0, 1, 2], [0, 0, 2, 1], [0, 0, 2, 2], // ┐ ┑ ┒ ┓
        [1, 1, 0, 0], [1, 2, 0, 0], [2, 1, 0, 0], [2, 2, 0, 0], // └ ┕ ┖ ┗
        [1, 0, 0, 1], [1, 0, 0, 2], [2, 0, 0, 1], [2, 0, 0, 2], // ┘ ┙ ┚ ┛
        [1, 1, 1, 0], [1, 2, 1, 0], [2, 1, 1, 0], [1, 1, 2, 0], [2, 1, 2, 0], [2, 2, 1, 0], [1, 2, 2, 0], [2, 2, 2, 0], // ├…┣
        [1, 0, 1, 1], [1, 0, 1, 2], [2, 0, 1, 1], [1, 0, 2, 1], [2, 0, 2, 1], [2, 0, 1, 2], [1, 0, 2, 2], [2, 0, 2, 2], // ┤…┫
        [0, 1, 1, 1], [0, 1, 1, 2], [0, 2, 1, 1], [0, 2, 1, 2], [0, 1, 2, 1], [0, 1, 2, 2], [0, 2, 2, 1], [0, 2, 2, 2], // ┬…┳
        [1, 1, 0, 1], [1, 1, 0, 2], [1, 2, 0, 1], [1, 2, 0, 2], [2, 1, 0, 1], [2, 1, 0, 2], [2, 2, 0, 1], [2, 2, 0, 2], // ┴…┻
        [1, 1, 1, 1], [1, 1, 1, 2], [1, 2, 1, 1], [1, 2, 1, 2], [2, 1, 1, 1], [1, 1, 2, 1], [2, 1, 2, 1], [2, 1, 1, 2], // ┼…╃
        [2, 2, 1, 1], [1, 1, 2, 2], [1, 2, 2, 1], [2, 2, 1, 2], [1, 2, 2, 2], [2, 1, 2, 2], [2, 2, 2, 1], [2, 2, 2, 2], // ╄…╋
        [0; 4], [0; 4], [0; 4], [0; 4], // dashes (drawn apart)
        [0, 3, 0, 3], [3, 0, 3, 0], // ═ ║
        [0, 3, 1, 0], [0, 1, 3, 0], [0, 3, 3, 0], // ╒ ╓ ╔
        [0, 0, 1, 3], [0, 0, 3, 1], [0, 0, 3, 3], // ╕ ╖ ╗
        [1, 3, 0, 0], [3, 1, 0, 0], [3, 3, 0, 0], // ╘ ╙ ╚
        [1, 0, 0, 3], [3, 0, 0, 1], [3, 0, 0, 3], // ╛ ╜ ╝
        [1, 3, 1, 0], [3, 1, 3, 0], [3, 3, 3, 0], // ╞ ╟ ╠
        [1, 0, 1, 3], [3, 0, 3, 1], [3, 0, 3, 3], // ╡ ╢ ╣
        [0, 3, 1, 3], [0, 1, 3, 1], [0, 3, 3, 3], // ╤ ╥ ╦
        [1, 3, 0, 3], [3, 1, 0, 1], [3, 3, 0, 3], // ╧ ╨ ╩
        [1, 3, 1, 3], [3, 1, 3, 1], [3, 3, 3, 3], // ╪ ╫ ╬
        [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], // rounded and diagonals (drawn apart)
        [0, 0, 0, 1], [1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], // ╴ ╵ ╶ ╷
        [0, 0, 0, 2], [2, 0, 0, 0], [0, 2, 0, 0], [0, 0, 2, 0], // ╸ ╹ ╺ ╻
        [0, 2, 0, 1], [1, 0, 2, 0], [0, 1, 0, 2], [2, 0, 1, 0], // ╼ ╽ ╾ ╿
    ];
    let arms = *ARMS.get(code.checked_sub(0x2500)? as usize)?;
    (arms != [0; 4]).then_some(arms)
}

// ---------------------------------------------------------------- block shapes

/// Filled parts of a cell for block elements (U+2580–259F) and sextants (U+1FB00–1FB3B),
/// as (x0, y0, x1, y1, alpha) fractions of the cell.
fn block_shape(c: char) -> Option<Vec<(f32, f32, f32, f32, f32)>> {
    let full = (0., 0., 1., 1., 1.);
    let quad = |q: &[u8]| -> Vec<(f32, f32, f32, f32, f32)> {
        // 0 = upper-left, 1 = upper-right, 2 = lower-left, 3 = lower-right
        q.iter().map(|i| {
            let (x, y) = ((i % 2) as f32 * 0.5, (i / 2) as f32 * 0.5);
            (x, y, x + 0.5, y + 0.5, 1.)
        }).collect()
    };
    let cp = c as u32;
    Some(match c {
        '█' => vec![full],
        '▀' => vec![(0., 0., 1., 0.5, 1.)],
        '▌' => vec![(0., 0., 0.5, 1., 1.)],
        '▐' => vec![(0.5, 0., 1., 1., 1.)],
        '▔' => vec![(0., 0., 1., 0.125, 1.)],
        '▕' => vec![(0.875, 0., 1., 1., 1.)],
        '░' => vec![(0., 0., 1., 1., 0.25)],
        '▒' => vec![(0., 0., 1., 1., 0.5)],
        '▓' => vec![(0., 0., 1., 1., 0.75)],
        '▖' => quad(&[2]),
        '▗' => quad(&[3]),
        '▘' => quad(&[0]),
        '▙' => quad(&[0, 2, 3]),
        '▚' => quad(&[0, 3]),
        '▛' => quad(&[0, 1, 2]),
        '▜' => quad(&[0, 1, 3]),
        '▝' => quad(&[1]),
        '▞' => quad(&[1, 2]),
        '▟' => quad(&[1, 2, 3]),
        // ▁▂▃▄▅▆▇: lower eighths
        '\u{2581}'..='\u{2587}' => {
            let n = (cp - 0x2580) as f32 / 8.;
            vec![(0., 1. - n, 1., 1., 1.)]
        }
        // ▉▊▋▌▍▎▏: left eighths (7/8 down to 1/8)
        '\u{2589}'..='\u{258F}' => {
            let n = (0x2590 - cp) as f32 / 8.;
            vec![(0., 0., n, 1., 1.)]
        }
        // Sextants: a 2×3 grid; codes skip the patterns that exist elsewhere (▌ and ▐).
        '\u{1FB00}'..='\u{1FB3B}' => {
            let mut v = cp - 0x1FB00 + 1;
            if v >= 21 {
                v += 1;
            }
            if v >= 42 {
                v += 1;
            }
            (0..6)
                .filter(|bit| v & (1 << bit) != 0)
                .map(|bit| {
                    let (x, y) = ((bit % 2) as f32 * 0.5, (bit / 2) as f32 / 3.);
                    (x, y, x + 0.5, y + 1. / 3., 1.)
                })
                .collect()
        }
        _ => return None,
    })
}

// ---------------------------------------------------------------- colors

fn palette(ix: usize) -> Rgb {
    let hex = match ix {
        0..16 => theme::ansi(ix),
        16..232 => {
            let i = ix - 16;
            let level = |v: usize| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            (level(i / 36) << 16) | (level((i / 6) % 6) << 8) | level(i % 6)
        }
        232..256 => {
            let v = 8 + (ix as u32 - 232) * 10;
            (v << 16) | (v << 8) | v
        }
        256 => theme::term_fg(),
        257 => theme::term_bg(),
        258 => 0xaeafad,
        _ => theme::term_fg(),
    };
    Rgb { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8 }
}

fn resolve(color: AColor, term_colors: &alacritty_terminal::term::color::Colors, dim: bool) -> Hsla {
    let rgb = match color {
        AColor::Spec(rgb) => rgb,
        AColor::Indexed(i) => term_colors[i as usize].unwrap_or_else(|| palette(i as usize)),
        AColor::Named(n) => {
            let ix = n as usize;
            let base = match n {
                NamedColor::DimBlack | NamedColor::DimRed | NamedColor::DimGreen | NamedColor::DimYellow | NamedColor::DimBlue
                | NamedColor::DimMagenta | NamedColor::DimCyan | NamedColor::DimWhite => {
                    let normal = ix - NamedColor::DimBlack as usize;
                    let c = term_colors[normal].unwrap_or_else(|| palette(normal));
                    return Hsla::from(rgb_color(c)).opacity(0.7);
                }
                NamedColor::BrightForeground => palette(15),
                NamedColor::DimForeground => palette(7),
                _ => term_colors[ix].unwrap_or_else(|| palette(ix)),
            };
            base
        }
    };
    let c: Hsla = rgb_color(rgb).into();
    if dim { c.opacity(0.65) } else { c }
}

fn rgb_color(c: Rgb) -> Rgba {
    rgb(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32)
}

// ---------------------------------------------------------------- element

struct Run {
    col: usize,
    text: String,
    fg: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
}

pub struct TermPaint {
    quads: Vec<PaintQuad>,
    /// Pictures (Kitty graphics, Sixel, iTerm2) where their cells are, clipped to the grid.
    images: Vec<(Bounds<Pixels>, Arc<RenderImage>)>,
    /// Box-drawing and Powerline characters drawn as shapes.
    paths: Vec<(Path<Pixels>, Hsla)>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    cursor: Option<PaintQuad>,
    line_h: Pixels,
}

struct TerminalElement {
    view: Entity<TerminalView>,
}

impl IntoElement for TerminalElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TermPaint;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> TermPaint {
        self.view.update(cx, |view, cx| view.layout(bounds, window, cx))
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), p: &mut TermPaint, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for q in p.quads.drain(..) {
                window.paint_quad(q);
            }
            for (at, image) in p.images.drain(..) {
                window.paint_image(bounds, at, Corners::default(), image, 0, false).ok();
            }
            for (path, color) in p.paths.drain(..) {
                window.paint_path(path, color);
            }
            if let Some(c) = p.cursor.take() {
                window.paint_quad(c);
            }
            for (origin, line) in &p.lines {
                line.paint(*origin, p.line_h, gpui::TextAlign::Left, None, window, cx).ok();
            }
        });
    }
}

impl TerminalView {
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> TermPaint {
        let font_size = px(self.font_size);
        // Icons, symbols and emoji the code font doesn't have come from these.
        let mut mono = theme::mono();
        mono.fallbacks = Some(FontFallbacks::from_fonts(fallback_fonts()));
        let probe = window.text_system().shape_line(
            "0".repeat(20).into(),
            font_size,
            &[TextRun { len: 20, font: mono.clone(), color: theme::fg(), background_color: None, underline: None, strikethrough: None }],
            None,
        );
        let cell_w = probe.width / px(1.) / 20.;
        let line_h = (self.font_size * 1.35).round();
        let pad = 6.;
        let origin = point(bounds.left() + px(pad), bounds.top() + px(pad / 2.));
        let cols = (((bounds.size.width / px(1.)) - pad * 2.) / cell_w).floor().max(2.) as usize;
        let rows = (((bounds.size.height / px(1.)) - pad) / line_h).floor().max(1.) as usize;
        self.scale = window.scale_factor();
        {
            let mut g = self.gfx.lock().unwrap();
            g.cell_px = (cell_w * self.scale, line_h * self.scale);
            g.grid = (cols as u32, rows as u32);
        }
        let was = self.geometry.as_ref().map(|g| (g.cell_w, g.line_h));
        self.geometry = Some(Geometry { origin, cell_w, line_h });
        if was.is_some_and(|w| w != (cell_w, line_h)) {
            // A new cell size in pixels for programs that draw pictures.
            let _ = self.sender.send(Msg::Resize(self.window_size()));
        }
        self.resize(cols, rows);
        let focused = self.focus.is_focused(window);

        let term = self.term.lock();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let colors = content.colors;
        let default_bg = theme::c(theme::term_bg());
        let mut quads = vec![fill(bounds, default_bg)];
        let mut rows_runs: Vec<Vec<Run>> = (0..rows).map(|_| Vec::new()).collect();
        let selection = content.selection;
        let cursor = content.cursor;
        let show_cursor = !self.read_only && content.mode.contains(TermMode::SHOW_CURSOR);

        // The cells first: a symbol looks at the cell after it to know how wide it may be.
        struct CellPaint {
            row: usize,
            col: usize,
            c: char,
            flags: Flags,
            fg: Hsla,
            raw_fg: AColor,
        }
        let mut cells: Vec<CellPaint> = Vec::new();
        let mut chars = vec![vec![' '; cols]; rows];
        for cell in content.display_iter {
            let row = cell.point.line.0 + offset;
            if row < 0 || row as usize >= rows {
                continue;
            }
            let (row, col) = (row as usize, cell.point.column.0);
            if col >= cols || cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let dim = cell.flags.contains(Flags::DIM);
            let mut fg = resolve(cell.fg, colors, dim);
            let mut bg = match cell.bg {
                AColor::Named(NamedColor::Background) => None,
                c => Some(resolve(c, colors, false)),
            };
            if cell.flags.contains(Flags::INVERSE) {
                let new_bg = fg;
                fg = bg.unwrap_or(default_bg);
                bg = Some(new_bg);
            }
            if selection.is_some_and(|s| s.contains(cell.point)) {
                bg = Some(theme::selection());
            }
            let x = origin.x + px(col as f32 * cell_w);
            let y = origin.y + px(row as f32 * line_h);
            let width = if cell.flags.contains(Flags::WIDE_CHAR) { 2. } else { 1. };
            if let Some(bg) = bg {
                quads.push(fill(Bounds::new(point(x, y), size(px(cell_w * width), px(line_h))), bg));
            }
            chars[row][col] = cell.c;
            cells.push(CellPaint { row, col, c: cell.c, flags: cell.flags, fg, raw_fg: cell.fg });
        }

        // A character drawn by itself at its cell (symbols, icons, wide characters…), how many
        // cells it may take, and its style.
        struct Single {
            at: Point<Pixels>,
            text: String,
            span: f32,
            fg: Hsla,
            bold: bool,
            italic: bool,
            underline: bool,
        }
        let mut singles: Vec<Single> = Vec::new();
        let mut paths: Vec<(Path<Pixels>, Hsla)> = Vec::new();
        // Each picture's top-left corner, from any of its cells on screen.
        let mut pic_at: std::collections::HashMap<u32, Point<Pixels>> = Default::default();
        let thin = (cell_w / 7.).clamp(1., 3.).round();
        for cell in &cells {
            let (row, col, c) = (cell.row, cell.col, cell.c);
            if c == ' ' || c == '\0' || cell.flags.contains(Flags::HIDDEN) {
                continue;
            }
            let x = origin.x + px(col as f32 * cell_w);
            let y = origin.y + px(row as f32 * line_h);
            let fg = cell.fg;
            let code = c as u32;
            // A picture's placeholder: the picture is drawn over all of its cells.
            if code >= term_gfx::PLACEHOLDER {
                if let AColor::Spec(rgb) = cell.raw_fg {
                    let id = (rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32;
                    let (pr, pc) = ((code - term_gfx::PLACEHOLDER) >> 8, (code - term_gfx::PLACEHOLDER) & 255);
                    pic_at.entry(id).or_insert(point(x - px(pc as f32 * cell_w), y - px(pr as f32 * line_h)));
                }
                continue;
            }
            // Block and sextant characters (QR codes, progress bars) are drawn as exact
            // shapes filling the cell, like real terminals do; fonts can't align them.
            if let Some(parts) = block_shape(c) {
                for (x0, y0, x1, y1, alpha) in parts {
                    // Overlap neighbours by a hair so no seams show between cells.
                    let bx = x + px(x0 * cell_w);
                    let by = y + px(y0 * line_h);
                    let w = (x1 - x0) * cell_w + if x1 >= 1. { 0.5 } else { 0. };
                    let h = (y1 - y0) * line_h + if y1 >= 1. { 0.5 } else { 0. };
                    quads.push(fill(Bounds::new(point(bx, by), size(px(w), px(h))), fg.opacity(fg.a * alpha)));
                }
                continue;
            }
            // Lines and corners (borders of zellij, tmux, htop…) and Powerline's arrows meet
            // their neighbours exactly, as in Ghostty.
            if let Some(shapes) = sprite(c, x, y, px(cell_w), px(line_h), px(thin)) {
                for s in shapes {
                    match s {
                        Shape::Rect(b) => quads.push(fill(b, fg)),
                        Shape::Path(path) => paths.push((path, fg)),
                    }
                }
                continue;
            }
            let bold = cell.flags.contains(Flags::BOLD);
            let italic = cell.flags.contains(Flags::ITALIC);
            let underline = cell.flags.intersects(Flags::ALL_UNDERLINES) || self.link.as_ref().is_some_and(|(r, cols)| *r == row && cols.contains(&col));
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            if c.is_ascii() && !wide {
                let runs = &mut rows_runs[row];
                match runs.last_mut() {
                    Some(r) if r.fg == fg && r.bold == bold && r.italic == italic && r.underline == underline && r.col + r.text.chars().count() == col => {
                        r.text.push(c);
                    }
                    _ => runs.push(Run { col, text: c.to_string(), fg, bold, italic, underline }),
                }
                continue;
            }
            // Anything else at its own cell, so a glyph from another font can't push the rest of
            // the line. An icon followed by a space may use both cells (Nerd Font icons are
            // drawn that wide); wide characters take their two.
            let next_free = chars[row].get(col + 1).is_some_and(|n| *n == ' ');
            // (An icon stops a little short of the text after its space.)
            let span = if wide { 2. } else if is_icon(c) && next_free { 1.7 } else { 1. };
            singles.push(Single { at: point(x, y), text: c.to_string(), span, fg, bold, italic, underline });
        }
        // ⌘F matches (the one shown stronger).
        for (i, (line, cols)) in self.hits.iter().enumerate() {
            let row = line + offset;
            if row < 0 || row as usize >= rows {
                continue;
            }
            let b = Bounds::new(point(origin.x + px(cols.start as f32 * cell_w), origin.y + px(row as f32 * line_h)), size(px(cols.len() as f32 * cell_w), px(line_h)));
            quads.push(if self.hit == Some(i) { fill(b, theme::warning().opacity(0.4)).border_widths(px(1.)).border_color(theme::warning()) } else { fill(b, theme::find_match()) });
        }
        let mut cursor_quad = None;
        let cursor_row = cursor.point.line.0 + offset;
        if show_cursor && cursor_row >= 0 && (cursor_row as usize) < rows && cursor.shape != CursorShape::Hidden {
            let x = origin.x + px(cursor.point.column.0 as f32 * cell_w);
            let y = origin.y + px(cursor_row as f32 * line_h);
            let color = theme::cursor();
            cursor_quad = Some(match (focused, cursor.shape) {
                (true, CursorShape::Beam) => fill(Bounds::new(point(x, y), size(px(2.), px(line_h))), color),
                (true, CursorShape::Underline) => fill(Bounds::new(point(x, y + px(line_h - 2.)), size(px(cell_w), px(2.))), color),
                (true, _) => fill(Bounds::new(point(x, y), size(px(cell_w), px(line_h))), color.opacity(0.75)),
                (false, _) => outline(Bounds::new(point(x, y), size(px(cell_w), px(line_h))), color, BorderStyle::default()),
            });
        }
        drop(term);
        let images: Vec<(Bounds<Pixels>, Arc<RenderImage>)> = {
            let g = self.gfx.lock().unwrap();
            pic_at
                .into_iter()
                .filter_map(|(id, at)| {
                    let pic = g.pics.get(&id).filter(|p| !p.deleted)?;
                    Some((Bounds::new(at, size(px(pic.cols as f32 * cell_w), px(pic.rows as f32 * line_h))), pic.image.clone()))
                })
                .collect()
        };

        let mut lines = Vec::new();
        for (row, runs) in rows_runs.into_iter().enumerate() {
            for r in runs {
                let mut f = mono.clone();
                if r.bold {
                    f.weight = FontWeight::BOLD;
                }
                if r.italic {
                    f.style = FontStyle::Italic;
                }
                let len = r.text.len();
                let underline = r.underline.then(|| UnderlineStyle { color: Some(r.fg), thickness: px(1.), wavy: false });
                let shaped = window.text_system().shape_line(
                    r.text.into(),
                    font_size,
                    &[TextRun { len, font: f, color: r.fg, background_color: None, underline, strikethrough: None }],
                    None,
                );
                lines.push((point(origin.x + px(r.col as f32 * cell_w), origin.y + px(row as f32 * line_h)), shaped));
            }
        }
        for s in singles {
            let mut f = mono.clone();
            if s.bold {
                f.weight = FontWeight::BOLD;
            }
            if s.italic {
                f.style = FontStyle::Italic;
            }
            let underline = s.underline.then(|| UnderlineStyle { color: Some(s.fg), thickness: px(1.), wavy: false });
            let text: SharedString = s.text.into();
            let shape = |window: &mut Window, size: Pixels| {
                window.text_system().shape_line(text.clone(), size, &[TextRun { len: text.len(), font: f.clone(), color: s.fg, background_color: None, underline: underline.clone(), strikethrough: None }], None)
            };
            let room = cell_w * s.span;
            let mut shaped = shape(window, font_size);
            let wide = shaped.width / px(1.);
            // Too wide for its cells: smaller, like Ghostty's constraint on icons.
            if wide > room + 0.5 {
                shaped = shape(window, font_size * (room / wide).max(0.4));
            }
            let dx = ((room - shaped.width / px(1.)) / 2.).max(0.);
            lines.push((point(s.at.x + px(dx), s.at.y), shaped));
        }
        let _ = cx;
        TermPaint { quads, images, paths, lines, cursor: cursor_quad, line_h: px(line_h) }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .cursor(if self.link.is_some() { CursorStyle::PointingHand } else { CursorStyle::IBeam })
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .child(TerminalElement { view: cx.entity() })
    }
}

/// What to type in the terminal's shell to run a Windows program: here a script of PowerShell's
/// that reads its keys and mouse as they are sent, as `vim` and others do. `$e` is Escape.
#[cfg(test)]
pub fn windows_program(script: &str) -> String {
    static FILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let file = std::env::temp_dir().join(format!("oskl-program-{}-{}.ps1", std::process::id(), FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let raw = r#"$e = [char]27
Add-Type -Name K -Namespace W -MemberDefinition '[DllImport("kernel32.dll")] public static extern System.IntPtr GetStdHandle(int n); [DllImport("kernel32.dll")] public static extern bool SetConsoleMode(System.IntPtr h, uint m);'
[W.K]::SetConsoleMode([W.K]::GetStdHandle(-10), 0x200) | Out-Null
[W.K]::SetConsoleMode([W.K]::GetStdHandle(-11), 7) | Out-Null
"#;
    std::fs::write(&file, format!("{raw}{script}\n")).unwrap();
    format!("powershell.exe -NoProfile -ExecutionPolicy Bypass -File '{}'", file.display())
}

/// What to type in the terminal's shell to run a line of `sh`.
#[cfg(test)]
fn for_shell(line: &str) -> String {
    if !cfg!(windows) {
        return line.to_string();
    }
    static FILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let file = std::env::temp_dir().join(format!("oskl-line-{}-{}.sh", std::process::id(), FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::write(&file, line).unwrap();
    format!("sh '{}'", crate::system::slashed(&file))
}

#[cfg(test)]
mod tests {
    use super::{KeyEvent, Link, TermMode, key_bytes, link_in, link_in_line, takes_first};
    use gpui::{Keystroke, Modifiers};

    #[test]
    fn printed_addresses_and_locations_are_links() {
        let url = |s: &str| Some(Link::Url(s.to_string()));
        assert_eq!(link_in("https://x.dev/a?b=1"), url("https://x.dev/a?b=1"));
        assert_eq!(link_in("(http://localhost:3000/)."), url("http://localhost:3000/"));
        assert_eq!(link_in("<https://x.dev>,"), url("https://x.dev"));
        assert_eq!(link_in("ftp://x.dev"), None, "only http and https open");
        assert_eq!(link_in("javascript:alert(1)"), None);
        assert_eq!(link_in("https://"), None);
        assert_eq!(link_in("src/main.rs:12:5"), Some(Link::File("src/main.rs".into(), 12)));
        assert_eq!(link_in("(./a.ts:7)"), Some(Link::File("./a.ts".into(), 7)));
        assert_eq!(link_in("a6f5d9f:"), Some(Link::Commit("a6f5d9f".into())));
        assert_eq!(link_in("release"), None);
        assert_eq!(link_in("plain"), None);
    }

    #[test]
    fn the_link_under_a_column_is_found_with_the_columns_it_spans() {
        let cwd = std::path::Path::new("/nonexistent");
        let line = "see (https://x.dev/a) and src/main.rs:12:5 ok";
        assert_eq!(link_in_line(line, 8, cwd), Some((Link::Url("https://x.dev/a".into()), 4..21)));
        assert_eq!(link_in_line(line, 4, cwd).map(|(_, c)| c), Some(4..21), "the first column counts");
        assert_eq!(link_in_line(line, 30, cwd), Some((Link::File("src/main.rs".into(), 12), 26..42)));
        assert_eq!(link_in_line(line, 3, cwd), None, "a space is no link");
        assert_eq!(link_in_line(line, 0, cwd), None, "a plain word");
        assert_eq!(link_in_line(line, 500, cwd), None, "past the end of the line");
        let dir = std::env::temp_dir().join(format!("oskl-term-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.md"), "").unwrap();
        assert_eq!(link_in_line("open notes.md now", 7, &dir), Some((Link::File("notes.md".into(), 1), 5..13)));
        std::fs::remove_dir_all(&dir).ok();
    }

    fn ks(key: &str, m: Modifiers, ch: Option<&str>) -> Keystroke {
        Keystroke { modifiers: m, key: key.into(), key_char: ch.map(String::from) }
    }

    #[test]
    fn maps_common_keys() {
        let none = Modifiers::default();
        let ctrl = Modifiers { control: true, ..Default::default() };
        let alt = Modifiers { alt: true, ..Default::default() };
        assert_eq!(key_bytes(&ks("c", ctrl, None), TermMode::empty(), KeyEvent::Press).unwrap(), vec![3]);
        assert_eq!(key_bytes(&ks("up", none, None), TermMode::empty(), KeyEvent::Press).unwrap(), b"\x1b[A");
        assert_eq!(key_bytes(&ks("up", none, None), TermMode::APP_CURSOR, KeyEvent::Press).unwrap(), b"\x1bOA");
        assert_eq!(key_bytes(&ks("b", alt, Some("∫")), TermMode::empty(), KeyEvent::Press).unwrap(), b"\x1bb");
        assert_eq!(key_bytes(&ks("a", none, Some("A")), TermMode::empty(), KeyEvent::Press).unwrap(), b"A");
        assert_eq!(key_bytes(&ks("backspace", none, None), TermMode::empty(), KeyEvent::Press).unwrap(), vec![0x7f]);
    }

    #[test]
    fn the_kitty_keyboard_protocol_when_the_program_turns_it_on() {
        let none = Modifiers::default();
        let ctrl = Modifiers { control: true, ..Default::default() };
        let shift = Modifiers { shift: true, ..Default::default() };
        let kitty = TermMode::DISAMBIGUATE_ESC_CODES;
        let send = |k: &Keystroke, mode: TermMode, ev: KeyEvent| String::from_utf8(key_bytes(k, mode, ev).unwrap_or_default()).unwrap();
        // ⌃A apart from a plain A, Esc apart from the start of a sequence; text stays text.
        assert_eq!(send(&ks("a", ctrl, None), kitty, KeyEvent::Press), "\x1b[97;5u");
        assert_eq!(send(&ks("escape", none, None), kitty, KeyEvent::Press), "\x1b[27u");
        assert_eq!(send(&ks("a", none, Some("a")), kitty, KeyEvent::Press), "a");
        assert_eq!(send(&ks("a", shift, Some("A")), kitty, KeyEvent::Press), "A");
        assert_eq!(send(&ks("up", ctrl, None), kitty, KeyEvent::Press), "\x1b[1;5A");
        assert_eq!(send(&ks("enter", none, None), kitty, KeyEvent::Press), "\r");
        assert_eq!(send(&ks("enter", shift, None), kitty, KeyEvent::Press), "\x1b[13;2u");
        // Every key as a sequence, held and let go.
        let all = kitty | TermMode::REPORT_ALL_KEYS_AS_ESC | TermMode::REPORT_EVENT_TYPES;
        assert_eq!(send(&ks("a", none, Some("a")), all, KeyEvent::Press), "\x1b[97u");
        assert_eq!(send(&ks("enter", none, None), all, KeyEvent::Press), "\x1b[13u");
        assert_eq!(send(&ks("a", ctrl, None), all, KeyEvent::Repeat), "\x1b[97;5:2u");
        assert_eq!(send(&ks("a", ctrl, None), all, KeyEvent::Release), "\x1b[97;5:3u");
        assert_eq!(send(&ks("up", none, None), all, KeyEvent::Release), "\x1b[1;1:3A");
        // Without the protocol nothing is sent when a key is let go.
        assert_eq!(key_bytes(&ks("a", ctrl, None), TermMode::empty(), KeyEvent::Release), None);
    }

    #[test]
    fn the_program_takes_its_keys_before_the_apps_shortcuts() {
        let m = |control, alt, platform, shift| Modifiers { control, alt, platform, shift, ..Default::default() };
        let full_screen = TermMode::ALT_SCREEN;
        let prompt = TermMode::empty();
        // zellij's ⌥h and ⌃p, tmux's ⌃b: the program's, inside it.
        assert!(takes_first(&ks("h", m(false, true, false, false), None), full_screen));
        assert!(takes_first(&ks("j", m(false, true, false, false), None), full_screen));
        assert!(takes_first(&ks("p", m(true, false, false, false), None), full_screen));
        assert_eq!(takes_first(&ks("g", m(true, false, false, true), None), full_screen), cfg!(target_os = "macos"), "⌃⇧G too; the app's where Ctrl+Shift is");
        // At the prompt the shell gets ⌃R, ⌥B…, and the direction letters stay arrows.
        assert!(takes_first(&ks("r", m(true, false, false, false), None), prompt));
        assert!(takes_first(&ks("b", m(false, true, false, false), None), prompt));
        assert!(!takes_first(&ks("j", m(false, true, false, false), None), prompt));
        // ⌘ is always the app's; keys no terminal can send (⌃1, ⌃`) too, unless the program asked
        // for every key.
        assert!(!takes_first(&ks("p", m(false, false, true, false), None), full_screen));
        assert!(!takes_first(&ks("1", m(true, false, false, false), None), full_screen));
        assert!(!takes_first(&ks("`", m(true, false, false, false), None), full_screen));
        assert!(!takes_first(&ks("tab", m(true, false, false, false), None), full_screen));
        assert!(!takes_first(&ks("g", m(true, false, false, true), None), prompt), "⌃⇧G opens Source Control at the prompt");
        let every = TermMode::ALT_SCREEN | TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_ALL_KEYS_AS_ESC;
        assert!(takes_first(&ks("1", m(true, false, false, false), None), every));
        // Plain typing goes the usual way (the terminal's own key handler).
        assert!(!takes_first(&ks("a", Modifiers::default(), Some("a")), full_screen));
    }

    #[test]
    fn lines_corners_and_powerline_are_shapes() {
        use gpui::px;
        let draw = |c: char| super::sprite(c, px(0.), px(0.), px(8.), px(16.), px(1.)).map(|s| s.len());
        assert_eq!(draw('─'), Some(2), "both arms");
        assert_eq!(draw('┼'), Some(4));
        assert_eq!(draw('╬'), Some(8), "double: two lanes each");
        assert_eq!(draw('╭'), Some(1), "an arc");
        assert_eq!(draw('┄'), Some(3), "three dashes");
        assert_eq!(draw('\u{E0B0}'), Some(1), "Powerline's arrow");
        assert_eq!(draw('a'), None);
        assert!(super::is_icon('\u{F015}') && !super::is_icon('é'));
    }

    #[test]
    fn shell_runs_and_renders_output() {
        use alacritty_terminal::event::Notify;
        use alacritty_terminal::event_loop::Notifier;
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line};
        let dir = std::env::temp_dir();
        let started = super::start(&dir).expect("pty starts");
        Notifier(started.sender.clone()).notify(&b"echo oskl-$((40+2))\r"[..]);
        let mut found = false;
        // (A person's own shell can take seconds to start, more on a busy computer: it ends as soon as it shows.)
        for _ in 0..400 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let term = started.term.lock();
            let text: String = (0..term.grid().screen_lines())
                .flat_map(|l| (0..term.grid().columns()).map(move |c| (l, c)))
                .map(|(l, c)| term.grid()[Line(l as i32)][Column(c)].c)
                .collect();
            if text.contains("oskl-42") {
                found = true;
                break;
            }
        }
        assert!(found, "shell output never appeared in the terminal grid");
    }

    /// A real shell running a program that draws a picture (Kitty graphics, as `kitty icat`
    /// does): it lands in the grid as its placeholder cell.
    #[test]
    fn a_program_draws_a_picture_through_the_pty() {
        use alacritty_terminal::event::Notify;
        use alacritty_terminal::event_loop::Notifier;
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line};
        let started = super::start(&std::env::temp_dir()).expect("pty starts");
        {
            let mut g = started.gfx.lock().unwrap();
            (g.cell_px, g.grid) = ((16., 32.), (100, 30));
        }
        // Two red pixels, raw RGBA.
        let draw = if cfg!(windows) { super::windows_program(r#"[Console]::Write("${e}_Ga=T,f=32,s=2,v=1,q=2;/wAA//8AAP8=${e}\")"#) } else { r"printf '\033_Ga=T,f=32,s=2,v=1,q=2;/wAA//8AAP8=\033\\'".to_string() };
        Notifier(started.sender.clone()).notify((draw + "\r").into_bytes());
        let placed = (0..400).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let term = started.term.lock();
            let grid = term.grid();
            (0..grid.screen_lines()).any(|l| (0..grid.columns()).any(|c| grid[Line(l as i32)][Column(c)].c as u32 == super::term_gfx::PLACEHOLDER))
        });
        assert!(placed, "the picture's cell never appeared in the grid");
        assert_eq!(started.gfx.lock().unwrap().pics.len(), 1);
    }

    #[test]
    fn sextants_decode_like_unicode() {
        use super::block_shape;
        // U+1FB00 = top-left only; U+1FB13 = cells 0+2+4 skipped (that's ▌), so it's 1+2+4+16 = 0b10111? check a few
        assert_eq!(block_shape('\u{1FB00}').unwrap(), vec![(0., 0., 0.5, 1. / 3., 1.)]);
        // U+1FB3B: last sextant = all but bottom-left (value 62 → bits 1..5)
        assert_eq!(block_shape('\u{1FB3B}').unwrap().len(), 5);
        // Left half (value 21) is not a sextant code: U+1FB13 is value 20, U+1FB14 is 22.
        assert_eq!(block_shape('\u{1FB14}').unwrap().len(), 3);
        assert_eq!(block_shape('█').unwrap().len(), 1);
        assert_eq!(block_shape('▄').unwrap(), vec![(0., 0.5, 1., 1., 1.)]);
        assert!(block_shape('a').is_none());
    }

    #[test]
    fn expo_qr_code_is_all_shapes() {
        // The QR code `npx expo start` prints: every non-space char must be drawn as a shape.
        let qr = r#"🬕🬰🬰🬒🬴🬎🬰🬎🬴🬥🬆🬴█🬕🬰🬰🬒▌
▌▌ ▌█🬪🬣🬯🬹🬟🬎🬇🬙▌▌ ▌▌
🬲🬰🬰🬮🬕▌🬣🬥🬲🬱🬄🬴🬱🬲🬰🬰🬮▌
▌🬉🬚🬛🬒🬖🬤🬠🬂🬹🬮🬎🬇🬧🬕🬡🬌▌
🬝🬸🬮🬡🬂🬦🬭🬉🬐🬢🬙🬛🬧🬓🬷🬶🬦▌
🬺🬭🬺🬛🬰🬪🬵🬜🬁▌🬘🬱🬬🬈🬊🬞🬔▌
🬺🬂🬇🬴🬣🬬🬖🬚🬖🬛🬐🬗🬨🬻🬗🬊🬃▌
▌█🬜🬇🬌🬋🬛🬓🬞🬋🬭🬺🬫🬎🬴🬥🬇▌
🬲🬮🬵🬳🬓🬉🬝🬮🬨🬳🬐🬸🬕🬯🬑🬧🬤▌
▌🬚🬋🬓🬝🬟🬆🬮 🬛🬘🬹 🬌🬄🬟🬡▌
▌🬲🬭▌🬛🬖🬤🬡🬵🬛🬐🬗🬞🬫🬆🬎 ▌
🬌🬋🬋🬋🬌🬌🬍🬍🬍🬋🬋🬌🬋🬍🬎🬎🬎🬄"#;
        for ch in qr.chars().filter(|c| !c.is_whitespace()) {
            assert!(super::block_shape(ch).is_some(), "not drawn as a shape: {ch:?} U+{:X}", ch as u32);
        }
    }

    #[test]
    fn render_qr_preview() {
        // Writes a PNG of the QR drawn with the terminal's block shapes (OSKL_QR_PNG=path).
        let Ok(out) = std::env::var("OSKL_QR_PNG") else { return };
        use resvg::tiny_skia::{Color, Paint, Pixmap, Rect, Transform};
        let qr = include_str!("../tests/expo_qr.txt");
        let (cw, lh) = (8.0f32, 16.0f32);
        let rows: Vec<&str> = qr.lines().collect();
        let cols = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
        let mut pm = Pixmap::new((cols as f32 * cw + 32.) as u32, (rows.len() as f32 * lh + 32.) as u32).unwrap();
        pm.fill(Color::from_rgba8(17, 19, 24, 255));
        let mut paint = Paint::default();
        paint.set_color_rgba8(200, 204, 212, 255);
        for (r, line) in rows.iter().enumerate() {
            for (c, ch) in line.chars().enumerate() {
                for (x0, y0, x1, y1, _) in super::block_shape(ch).unwrap_or_default() {
                    let x = 16. + c as f32 * cw;
                    let y = 16. + r as f32 * lh;
                    if let Some(rect) = Rect::from_ltrb(x + x0 * cw, y + y0 * lh, x + x1 * cw, y + y1 * lh) {
                        pm.fill_rect(rect, &paint, Transform::identity(), None);
                    }
                }
            }
        }
        pm.save_png(out).unwrap();
    }
}
