mod api;
mod api_panel;
mod api_view;

mod assets;
mod buffer;
mod colors;
mod commit_view;
mod complete;
mod datafiles;
mod db;
mod db_panel;
mod db_view;
mod definition;
mod dialog;
mod diagnostics;
mod diff_edit;
mod diff_view;
mod docx;
mod editor;
mod emmet;
mod file_tree;
mod findbar;
mod git;
mod git_panel;
mod graph;
mod grow;
mod highlight;
mod icons;
mod java;
mod js_types;
mod keybindings;
mod keymap;
mod live_server;
mod list_keys;
mod lsp;
mod md_export;
mod md_links;
mod md_preview;
mod md_write;
mod merge_view;
mod office;
mod pdf;
mod pdf_text;
mod pinch;
mod pr_inbox;
mod pr_panel;
mod preview;
mod repo;
mod rust_def;
mod request;
mod search;
mod secrets;
mod sel;
mod session;
mod signature;
mod symbols;
mod settings;
mod table;
mod terminal;
mod textcmd;
mod ticks;
mod theme;
mod theme_preview;
mod tools;
mod tserror;
mod ui;
mod util;
mod workspace;

use gpui::prelude::*;
use gpui::*;
use futures::StreamExt;
use std::path::PathBuf;
use workspace::Workspace;

actions!(oskl, [QuitApp, NewWindow, OpenFolderApp]);

/// mimalloc instead of the system allocator: it hands freed memory back to macOS, where the
/// system one keeps big freed blocks (decoded pictures…) counted against the app.
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Freed memory goes back to macOS right away (decommitted, not just marked reusable), so the
/// app's footprint drops when big pictures are freed.
pub fn tune_allocator() {
    // mimalloc v3's mi_option_purge_decommits and mi_option_purge_delay.
    const PURGE_DECOMMITS: libmimalloc_sys::mi_option_t = 5;
    const PURGE_DELAY: libmimalloc_sys::mi_option_t = 15;
    unsafe {
        libmimalloc_sys::mi_option_set(PURGE_DECOMMITS, 1);
        libmimalloc_sys::mi_option_set(PURGE_DELAY, 0);
    }
}

pub fn open_window(root: PathBuf, cx: &mut App) {
    open_window_with(root, None, cx);
}

/// Opens a project window, optionally showing a file right away (`oskl <folder> <file>` / `oskl <file>`).
/// Only that folder: the ones added to it come back when the app reopens its windows by itself.
pub fn open_window_with(root: PathBuf, file: Option<PathBuf>, cx: &mut App) {
    open_project(root, file, false, cx);
}

fn open_project(root: PathBuf, file: Option<PathBuf>, folders: bool, cx: &mut App) {
    // Where this project's window was last time: same display, size, maximized or full screen.
    let place = (root != workspace::no_project_dir()).then(|| session::load(&root)).flatten().and_then(|s| s.window);
    let display = place.as_ref().and_then(|p| p.display.as_ref()).and_then(|uuid| {
        cx.displays().into_iter().find(|d| d.uuid().ok().is_some_and(|u| u.to_string() == *uuid))
    });
    let (window_bounds, display_id) = match (&place, &display) {
        (Some(p), Some(d)) => (p.bounds(), Some(d.id())),
        // That display is unplugged: keep the size, centered on the main one.
        (Some(p), None) => (WindowBounds::Windowed(Bounds::centered(None, size(px(p.w), px(p.h)), cx)), None),
        (None, _) => (WindowBounds::Windowed(Bounds::centered(None, size(px(1400.), px(900.)), cx)), None),
    };
    // The window buttons (16 high) sit in the middle of the toolbar strip (40 at 100% zoom).
    // shortcut: read once per window, so changing the zoom re-centers them on the next launch.
    settings::Settings::load();
    let lights_y = (40. * ui::scale() - 16.) / 2.;
    let options = WindowOptions {
        window_bounds: Some(window_bounds),
        display_id,
        titlebar: Some(TitlebarOptions {
            title: Some("OSKL Code".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.), px(lights_y))),
        }),
        window_min_size: Some(size(px(600.), px(400.))),
        focus: true,
        show: true,
        ..Default::default()
    };
    theme::sync_kit(cx);
    startup_step("opening a window");
    cx.open_window(options, |window, cx| {
        let ws = cx.new(|cx| Workspace::new(root, window, cx));
        startup_step("project read");
        // Bring back this project's splits, files and terminals.
        ws.update(cx, |ws, cx| ws.restore_session_with(folders, window, cx));
        if let Some(file) = file {
            ws.update(cx, |ws, cx| ws.open_file(file, None, false, window, cx));
        }
        startup_step("tabs back");
        // gpui-kit's Root: its menus, dialogs, tooltips and inputs draw their layers there.
        cx.new(|cx| gpui_kit::base::Root::new(ws, window, cx))
    })
        .expect("failed to open window");
    startup_step("window shown");
}

/// Settings, connections, sessions… were kept in ~/.config/kite before the app's name became
/// oskl everywhere: moved over once, so nothing is lost.
fn move_old_settings() {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return };
    let (old, new) = (home.join(".config/kite"), home.join(".config/oskl"));
    if old.is_dir() && !new.exists() {
        std::fs::rename(&old, &new).ok();
    }
}

/// With OSKL_DEBUG set: how long after the start each step of opening is reached.
fn startup_step(what: &str) {
    static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    let at = START.elapsed();
    if std::env::var_os("OSKL_DEBUG").is_some() {
        eprintln!("[oskl] {:>5} ms {what}", at.as_millis());
    }
}

fn main() {
    startup_step("main");
    move_old_settings();
    tune_allocator();
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    // `oskl <file>` opens the file's repo (or folder); `oskl <folder> [file]` opens the folder.
    // With no arguments: from a terminal, the current folder; from the Dock/Finder, the
    // project windows that were open last time (or the start screen).
    let launch: Option<(PathBuf, Option<PathBuf>)> = match args.as_slice() {
        [a, ..] if a.is_file() => {
            let file = a.canonicalize().unwrap_or(a.clone());
            let dir = file.parent().map(PathBuf::from).unwrap_or_default();
            Some((git::repo_root(&dir).unwrap_or(dir), Some(file)))
        }
        [a, f, ..] if a.is_dir() => Some((a.clone(), Some(a.join(f)).filter(|p| p.is_file()).or(Some(f.clone()).filter(|p| p.is_file())))),
        [a] if a.is_dir() => Some((a.clone(), None)),
        _ => std::env::current_dir().ok().filter(|p| p != &PathBuf::from("/") && std::env::var_os("TERM").is_some()).map(|cwd| (cwd, None)),
    };
    let launch = launch.map(|(root, file)| (root.canonicalize().unwrap_or(root), file.map(|f| f.canonicalize().unwrap_or(f))));

    // Resolve the login-shell PATH in the background so tools are found when launched from Finder.
    std::thread::spawn(tools::init_shell_path);
    std::thread::spawn(git::program);
    // Diagram pictures left in the temp folder by earlier runs.
    std::thread::spawn(preview::clean_old_temp_files);

    // Folders opened from macOS (Dock recent items, Finder "Open With", `open -a`).
    let (url_tx, mut url_rx) = futures::channel::mpsc::unbounded::<Vec<String>>();
    let opened_from_os = std::rc::Rc::new(std::cell::Cell::new(false));

    let app = gpui_kit::application().with_assets(assets::Assets);
    let opened = opened_from_os.clone();
    app.on_open_urls(move |urls| {
        startup_step("asked to open something");
        opened.set(true);
        let _ = url_tx.unbounded_send(urls);
    });
    app.on_reopen(|cx| {
        // Dock icon clicked with no windows open.
        if cx.windows().is_empty() {
            reopen_last_windows(cx);
        }
    });
    app.run(move |cx: &mut App| {
        startup_step("app ready");
        // The kit lists the fonts as well: side by side, not one after the other.
        let text = cx.text_system().clone();
        let fonts = std::thread::spawn(move || text.all_font_names());
        keybindings::init_kit(cx);
        theme::init_fonts(fonts.join().unwrap_or_default());
        startup_step("widgets and fonts ready");
        editor::bind_keys();
        list_keys::bind_keys();
        workspace::bind_keys();
        file_tree::bind_keys();
        git_panel::bind_keys();
        diff_view::bind_keys();
        commit_view::bind_keys();
        search::bind_keys();
        findbar::bind_keys();
        diff_edit::bind_keys();
        dialog::bind_keys();
        db_view::bind_keys();
        preview::bind_keys();
        git_panel::pr::bind_keys();
        api_view::bind_keys();
        keybindings::apply(cx);
        cx.on_action(|_: &QuitApp, cx| cx.quit());
        cx.on_action(|_: &NewWindow, cx| open_window(workspace::no_project_dir(), cx));
        cx.on_action(|_: &OpenFolderApp, cx| {
            let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Open".into()) });
            cx.spawn(async move |cx| {
                if let Ok(Ok(Some(paths))) = rx.await {
                    cx.update(|cx| {
                        for p in paths {
                            open_window(p.canonicalize().unwrap_or(p), cx);
                        }
                    })
                }
            })
            .detach();
        });
        {
            use workspace as w;
            let menu = |name: &str, items: Vec<MenuItem>| Menu { name: name.to_string().into(), items, disabled: false };
            let sep = MenuItem::separator;
            cx.set_menus(vec![
                menu("OSKL Code", vec![MenuItem::action("Settings…", w::ShowSettings), sep(), MenuItem::action("Quit OSKL Code", QuitApp)]),
                menu("File", vec![
                    MenuItem::action("New File", w::NewUntitled),
                    MenuItem::action("New Window", NewWindow),
                    MenuItem::action("Open Folder…", OpenFolderApp),
                    sep(),
                    MenuItem::action("Save", w::Save),
                    MenuItem::action("Close Tab", w::CloseTab),
                    MenuItem::action("Reopen Closed Tab", w::ReopenClosedTab),
                    MenuItem::action("Close Pane", w::ClosePane),
                    sep(),
                    MenuItem::action("Open in Default App", file_tree::OpenInDefaultApp),
                    MenuItem::action("Export as HTML…", w::ExportHtml),
                    MenuItem::action("Export as PDF…", w::ExportPdf),
                ]),
                menu("Edit", vec![
                    MenuItem::os_action("Undo", editor::Undo, OsAction::Undo),
                    MenuItem::os_action("Redo", editor::Redo, OsAction::Redo),
                    sep(),
                    MenuItem::os_action("Cut", editor::Cut, OsAction::Cut),
                    MenuItem::os_action("Copy", editor::Copy, OsAction::Copy),
                    MenuItem::os_action("Paste", editor::Paste, OsAction::Paste),
                    MenuItem::os_action("Select All", editor::SelectAll, OsAction::SelectAll),
                    sep(),
                    MenuItem::action("Find…", w::FindInFile),
                    MenuItem::action("Find in Files…", w::SearchAll),
                ]),
                menu("View", vec![
                    MenuItem::action("Toggle Sidebar", w::ToggleSidebar),
                    MenuItem::action("Toggle Output Panel", w::ToggleOutput),
                    sep(),
                    MenuItem::action("Explorer", w::ShowFiles),
                    MenuItem::action("Search", w::SearchAll),
                    MenuItem::action("Source Control", w::ShowGit),
                    sep(),
                    MenuItem::action("Split Right", w::SplitRight),
                    MenuItem::action("Split Down", w::SplitDown),
                    MenuItem::action("Zen Mode", w::ToggleZen),
                    MenuItem::action("Focus Mode", w::ToggleFocusMode),
                    sep(),
                    MenuItem::action("Markdown Preview", w::TogglePreview),
                    MenuItem::action("Markdown Preview Beside", w::PreviewToSide),
                    sep(),
                    MenuItem::action("Zoom In", w::UiZoomIn),
                    MenuItem::action("Zoom Out", w::UiZoomOut),
                    MenuItem::action("Word Wrap", w::ToggleWordWrap),
                ]),
                menu("Go", vec![
                    MenuItem::action("Go to File…", w::FindFile),
                    MenuItem::action("Command Line…", w::CommandPalette),
                    MenuItem::action("Go to Symbol…", w::GoToSymbol),
                    sep(),
                    MenuItem::action("Back", w::GoBack),
                    MenuItem::action("Forward", w::GoForward),
                ]),
            ]);
        }
        cx.set_dock_menu(vec![MenuItem::action("New Window", NewWindow), MenuItem::action("Open Folder…", OpenFolderApp)]);
        // Remember which project windows were open, to reopen them next launch.
        cx.on_app_quit(|cx| {
            session::save_windows(&workspace::open_project_roots(cx));
            async {}
        })
        .detach();

        // Trackpad pinches (GPUI doesn't deliver them): to the window they happened in.
        let (pinch_tx, mut pinch_rx) = futures::channel::mpsc::unbounded::<pinch::Pinch>();
        pinch::listen(pinch_tx);
        cx.spawn(async move |cx| {
            while let Some(p) = pinch_rx.next().await {
                cx.update(|cx| {
                    if let Some(w) = cx.active_window() {
                        workspace::update_in_window(w, cx, |ws, window, cx| ws.pinch(p, window, cx));
                    }
                });
            }
        })
        .detach();

        cx.spawn(async move |cx| {
            while let Some(urls) = url_rx.next().await {
                cx.update(|cx| {
                    for url in urls {
                        if let Some(path) = url_to_path(&url) {
                            let path = path.canonicalize().unwrap_or(path);
                            // A window already open takes it: files go to the project they're in
                            // (else the front window), folders to the window showing that folder.
                            if let Some(w) = window_for(&path, cx) {
                                let file = path.is_file().then_some(path);
                                workspace::update_in_window(w, cx, |ws, window, cx| {
                                    if let Some(f) = file {
                                        ws.open_file(f, None, false, window, cx);
                                    }
                                    window.activate_window();
                                });
                                continue;
                            }
                            let (root, file) = if path.is_file() {
                                let dir = path.parent().map(PathBuf::from).unwrap_or_default();
                                (git::repo_root(&dir).unwrap_or(dir), Some(path))
                            } else {
                                (path, None)
                            };
                            open_window_with(root.canonicalize().unwrap_or(root), file, cx);
                        }
                    }
                    cx.activate(true);
                });
            }
        })
        .detach();

        match launch.clone() {
            Some((root, file)) => open_window_with(root, file, cx),
            // Started to open a file or folder: macOS has said so by now, and that opens instead.
            None if opened_from_os.get() => {}
            None => reopen_last_windows(cx),
        }
        cx.activate(true);
    });
}

/// Reopens the project windows from last time, or the start screen if there were none.
fn reopen_last_windows(cx: &mut App) {
    let roots = session::load_windows();
    if roots.is_empty() {
        open_window(workspace::no_project_dir(), cx);
    }
    for root in roots {
        open_project(root, None, true, cx);
    }
}

/// The open window for `path`: the one holding it (below), else the front window for a file.
fn window_for(path: &std::path::Path, cx: &App) -> Option<AnyWindowHandle> {
    window_holding(path, cx).or_else(|| path.is_file().then(|| workspace_windows(cx).first().copied()).flatten())
}

/// The window whose innermost project folder holds the file, or that shows this very folder.
fn window_holding(path: &std::path::Path, cx: &App) -> Option<AnyWindowHandle> {
    let holds = |w: AnyWindowHandle| -> Option<usize> {
        let roots: Vec<PathBuf> = workspace::of_window(w, cx)?.read(cx).roots(cx).into_iter().map(|r| r.canonicalize().unwrap_or(r)).collect();
        if path.is_dir() {
            return roots.first().filter(|r| r.as_path() == path).map(|_| usize::MAX);
        }
        roots.iter().filter(|r| path.starts_with(r)).map(|r| r.components().count()).max()
    };
    workspace_windows(cx).into_iter().filter_map(|w| Some((holds(w)?, w))).max_by_key(|(d, _)| *d).map(|(_, w)| w)
}

/// Project windows, front first.
fn workspace_windows(cx: &App) -> Vec<AnyWindowHandle> {
    cx.window_stack().unwrap_or_else(|| cx.windows()).into_iter().filter(|w| workspace::of_window(*w, cx).is_some()).collect()
}

/// "file:///Users/me/My%20Project/" → /Users/me/My Project
pub(crate) fn url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 3 <= bytes.len()
            && let Some(Ok(b)) = rest.get(i + 1..i + 3).map(|h| u8::from_str_radix(h, 16))
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let path = PathBuf::from(String::from_utf8(out).ok()?);
    path.exists().then_some(path)
}
