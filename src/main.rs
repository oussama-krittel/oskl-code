// No console window beside the app on Windows.
// (Not optimized, the tests' program is big enough for the linker to remark on it.)
#![cfg_attr(test, allow(linker_messages))]
#![cfg_attr(all(windows, not(test), not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod api_panel;
mod api_view;

mod assets;
mod buffer;
mod charts;
mod colors;
mod commit_view;
mod complete;
mod cfamily;
mod datafiles;
mod db;
mod db_panel;
mod db_view;
mod definition;
mod dialog;
mod docker;
mod dockerfile;
mod composefile;
mod diagnostics;
mod diff_edit;
mod diff_view;
mod docs;
mod docx;
mod editor;
mod emmet;
mod file_tree;
mod findbar;
mod formatted;
mod git;
mod git_panel;
mod graph;
mod grow;
mod headings;
mod highlight;
mod icons;
mod java;
mod js_types;
mod keybindings;
mod keymap;
mod keys_file;
mod live_server;
mod md_preview;
mod md_export;
mod md_links;
mod md_write;
mod merge_view;
#[cfg(target_os = "macos")]
mod native_bar;
#[cfg(not(target_os = "macos"))]
mod window_frame;
mod update;
mod usages;
mod usages_panel;
mod notes;
mod office;
mod pages;
mod pdf;
#[cfg(target_os = "macos")]
mod pdf_mac;
#[cfg(not(target_os = "macos"))]
mod pdf_other;
mod pdf_text;
#[cfg(target_os = "macos")]
mod pdf_text_mac;
#[cfg(not(target_os = "macos"))]
mod pdf_text_other;
mod pinch;
mod pr_panel;
mod pptx;
mod preview;
mod repo;
mod rust_def;
mod request;
mod search;
mod shapes;
mod secrets;
mod sel;
mod session;
mod signature;
mod symbols;
mod sync;
mod system;
mod watch;
mod settings;
mod table;
mod term_gfx;
mod terminal;
mod textcmd;
mod theme;
mod ticks;
mod list_keys;
mod theme_preview;
mod tools;
mod tserror;
mod ui;
mod util;
#[cfg(target_os = "macos")]
mod video_mac;
mod workspace;
mod xlsx;

use gpui::prelude::*;
use gpui::*;
use futures::StreamExt;
use std::path::PathBuf;
use workspace::{Workspace, ws_windows};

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

/// What `oskl <path>`, the Finder and the Dock open. A folder: its project, in the window that has
/// it already, or a new one. A file: only that file, as when it's dropped on a window: in one that's
/// open, or an empty one.
pub fn open_path(path: PathBuf, cx: &mut App) {
    let path = crate::system::canonical(&path).unwrap_or(path);
    // (Once whoever asked is done: windows are looked at.)
    cx.defer(move |cx| {
        if path.is_dir() {
            let there = ws_windows::window_with(&path, cx).is_some_and(|w| w.update(cx, |_, window, _| window.activate_window()).is_ok());
            return if !there { open_window(path, cx) };
        }
        let shown = ws_windows::window_for(&path, cx).is_some_and(|w| {
            w.update(cx, |ws, window, cx| {
                ws.open_file(path.clone(), None, false, window, cx);
                window.activate_window();
            })
            .is_ok()
        });
        if !shown {
            open_window_with(workspace::no_project_dir(), Some(path), cx);
        }
    });
}

/// Opens a project window, optionally showing a file right away (`oskl <folder> <file>`).
///
/// A project that has a window already is shown there: two would write over each other's tabs.
pub fn open_window_with(root: PathBuf, file: Option<PathBuf>, cx: &mut App) {
    // (Once whoever asked is done: it may be a window, and they are looked at.)
    cx.defer(move |cx| {
        let shown = ws_windows::window_of(&root, cx).is_some_and(|w| {
            w.update(cx, |ws, window, cx| {
                if let Some(file) = file.clone() {
                    ws.open_file(file, None, false, window, cx);
                }
                window.activate_window();
            })
            .is_ok()
        });
        if !shown {
            new_window(root, file, cx);
        }
    });
}

fn new_window(root: PathBuf, file: Option<PathBuf>, cx: &mut App) {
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
    let options = WindowOptions {
        window_bounds: Some(window_bounds),
        display_id,
        titlebar: Some(TitlebarOptions {
            title: Some("OSKL Code".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.), px(9.))),
        }),
        // The bar drawn at the top moves the window and takes the double click (`moves_window`).
        app_owns_titlebar_drag: true,
        window_min_size: Some(size(px(600.), px(400.))),
        // Outside macOS the app draws its own frame and buttons (`window_frame`), and the desktop
        // knows it by this name.
        #[cfg(not(target_os = "macos"))]
        window_decorations: Some(gpui::WindowDecorations::Client),
        #[cfg(not(target_os = "macos"))]
        app_id: Some("dev.oskl.code".into()),
        focus: true,
        show: true,
        ..Default::default()
    };
    theme::sync_kit(cx);
    cx.open_window(options, |window, cx| {
        #[cfg(not(target_os = "macos"))]
        window_frame::when_closed(window, cx);
        let ws = cx.new(|cx| Workspace::new(root, window, cx));
        // Bring back this project's splits, files and terminals.
        ws.update(cx, |ws, cx| ws.restore_session(window, cx));
        if let Some(file) = file {
            ws.update(cx, |ws, cx| {
                // Only to look at it: nothing beside it.
                if !ws.has_project() {
                    ws.hide_sidebar(cx);
                }
                ws.open_file(file, None, false, window, cx);
            });
        }
        if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
            ws.update(cx, |ws, cx| ws.show_welcome(window, cx));
        }
        ws
    })
        .expect("failed to open window");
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

/// Whether this is the first launch: read once, before anything is saved.
static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn main() {
    system::name_home();
    move_old_settings();
    FIRST.store(workspace::welcome::first_launch(), std::sync::atomic::Ordering::Relaxed);
    tune_allocator();
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    // `oskl <file>` opens only the file; `oskl <folder> [file]` opens the folder.
    // With no arguments: from a terminal, the current folder; from the Dock/Finder, the
    // project windows that were open last time (or the start screen).
    let launch: Option<(PathBuf, Option<PathBuf>)> = match args.as_slice() {
        [a, ..] if a.is_file() => {
            Some((workspace::no_project_dir(), Some(a.clone())))
        }
        [a, f, ..] if a.is_dir() => Some((a.clone(), Some(a.join(f)).filter(|p| p.is_file()).or(Some(f.clone()).filter(|p| p.is_file())))),
        [a] if a.is_dir() => Some((a.clone(), None)),
        _ => std::env::current_dir().ok().filter(|p| p != &PathBuf::from("/") && std::env::var_os("TERM").is_some()).map(|cwd| (cwd, None)),
    };
    let launch = launch.map(|(root, file)| (crate::system::canonical(&root).unwrap_or(root), file.map(|f| crate::system::canonical(&f).unwrap_or(f))));

    // Resolve the login-shell PATH in the background so tools are found when launched from Finder.
    std::thread::spawn(tools::init_shell_path);
    // Diagram pictures left in the temp folder by earlier runs.
    std::thread::spawn(preview::clean_old_temp_files);
    // The program an update replaced: it was running then, so Windows kept it.
    #[cfg(windows)]
    std::thread::spawn(|| {
        if let Some(app) = update::running_app() {
            update::clean(&app);
        }
    });

    // Folders opened from macOS (Dock recent items, Finder "Open With", `open -a`).
    let (url_tx, mut url_rx) = futures::channel::mpsc::unbounded::<Vec<String>>();
    let opened_from_os = std::rc::Rc::new(std::cell::Cell::new(false));

    let app = gpui_kit::application().with_assets(assets::Assets);
    app.on_open_urls(move |urls| {
        let _ = url_tx.unbounded_send(urls);
    });
    app.on_reopen(|cx| {
        // Dock icon clicked with no windows open.
        if cx.windows().is_empty() {
            reopen_last_windows(cx);
        }
    });
    let opened = opened_from_os.clone();
    app.run(move |cx: &mut App| {
        // The installed fonts, so a theme never asks for one this Mac doesn't have.
        let text = cx.text_system().clone();
        let fonts = std::thread::spawn(move || text.all_font_names());
        keybindings::init_kit(cx);
        theme::init_fonts(fonts.join().unwrap_or_default());
        if !theme::load_icon_font(cx) {
            eprintln!("[oskl] the terminal's icon font didn't load");
        }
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
        notes::page::bind_keys();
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
                            open_window(crate::system::canonical(&p).unwrap_or(p), cx);
                        }
                    })
                }
            })
            .detach();
        });
        cx.set_menus(vec![Menu { name: "OSKL Code".into(), items: vec![MenuItem::action("Check for Updates…", update::CheckForUpdates), MenuItem::action("Show Welcome", workspace::ShowWelcome), MenuItem::separator(), MenuItem::action("New Window", NewWindow), MenuItem::action("Open Folder…", OpenFolderApp), MenuItem::separator(), MenuItem::action("Quit OSKL Code", QuitApp)], disabled: false }]);
        update::watch(cx);
        workspace::ws_sync::watch(cx);
        cx.set_dock_menu(vec![MenuItem::action("New Window", NewWindow), MenuItem::action("Open Folder…", OpenFolderApp)]);
        // Remember which project windows were open, to reopen them next launch.
        cx.on_app_quit(|cx| {
            ws_windows::save_windows(cx);
            async {}
        })
        .detach();

        // Trackpad pinches (GPUI doesn't deliver them): to the window they happened in.
        let (pinch_tx, mut pinch_rx) = futures::channel::mpsc::unbounded::<pinch::Pinch>();
        pinch::listen(pinch_tx);
        cx.spawn(async move |cx| {
            while let Some(p) = pinch_rx.next().await {
                cx.update(|cx| {
                    if let Some(ws) = cx.active_window().and_then(|w| w.downcast::<Workspace>()) {
                        ws.update(cx, |ws, window, cx| ws.pinch(p, window, cx)).ok();
                    }
                });
            }
        })
        .detach();

        let opened = opened.clone();
        cx.spawn(async move |cx| {
            while let Some(urls) = url_rx.next().await {
                opened.set(true);
                cx.update(|cx| {
                    for url in urls {
                        if let Some(path) = url_to_path(&url) {
                            open_path(path, cx);
                        }
                    }
                    cx.activate(true);
                });
            }
        })
        .detach();

        match launch.clone() {
            Some((root, file)) => open_window_with(root, file, cx),
            None => {
                // Give a macOS "open this folder" request a moment to arrive first.
                let opened = opened_from_os.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                    if !opened.get() {
                        cx.update(reopen_last_windows);
                    }
                })
                .detach();
            }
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
        open_window(root, cx);
    }
}

/// "file:///Users/me/My%20Project/" → /Users/me/My Project
fn url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&rest[i + 1..i + 3], 16)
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
