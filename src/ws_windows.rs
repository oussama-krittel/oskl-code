//! The windows that are open: which has a folder or a file, and which to open again next time.
//! A child of `workspace`.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

thread_local! {
    pub(super) static WORKSPACES: std::cell::RefCell<Vec<WeakEntity<Workspace>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether a project was open since the app started. When it was only asked to show a file, the
/// windows of the time before are still the ones to open next.
static HAD_PROJECT: AtomicBool = AtomicBool::new(false);

pub(super) fn register(ws: WeakEntity<Workspace>, project: bool) {
    HAD_PROJECT.fetch_or(project, Ordering::Relaxed);
    WORKSPACES.with(|w| w.borrow_mut().push(ws));
}

/// Remembers which projects are open, for the next launch.
pub fn save_windows(cx: &App) {
    let roots = open_project_roots(cx);
    if !roots.is_empty() || HAD_PROJECT.load(Ordering::Relaxed) {
        crate::session::save_windows(&roots);
    }
}

/// The open project windows, back to front (reopening them in this order stacks them the same).
fn open_project_roots(cx: &App) -> Vec<PathBuf> {
    let stack = cx.window_stack().unwrap_or_default();
    let mut roots: Vec<(usize, PathBuf)> = WORKSPACES.with(|w| {
        w.borrow()
            .iter()
            .filter_map(|ws| ws.upgrade())
            .map(|ws| ws.read(cx))
            .filter(|ws| ws.has_project())
            .map(|ws| (stack.iter().position(|h| *h == ws.window_handle).unwrap_or(usize::MAX), ws.repo.read(cx).root.clone()))
            .collect()
    });
    // The stack is front to back; unknown windows go to the back.
    roots.sort_by_key(|(pos, _)| std::cmp::Reverse(*pos));
    roots.into_iter().map(|(_, r)| r).collect()
}

type Shown = gpui::WindowHandle<Workspace>;

/// The windows, the one in front first, with what each shows. (Not one that's being changed.)
fn windows(cx: &App) -> Vec<(Shown, Entity<Workspace>)> {
    let stack = cx.window_stack().unwrap_or_default();
    let front = cx.active_window();
    let mut all: Vec<_> = cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()).filter_map(|w| Some((w, w.entity(cx).ok()?))).collect();
    all.sort_by_key(|(w, _)| {
        let id = w.window_id();
        (front.is_none_or(|f| f.window_id() != id), stack.iter().position(|h| h.window_id() == id).unwrap_or(usize::MAX))
    });
    all
}

/// Whether two paths are one place. (A link may lead there, as macOS's `/tmp`.)
fn same(a: &Path, b: &Path) -> bool {
    a == b || crate::system::canonical(a).is_ok_and(|a| crate::system::canonical(b).is_ok_and(|b| a == b))
}

/// The window of the project at this folder. (One inside a Git repository opens the repository.)
pub fn window_of(root: &Path, cx: &App) -> Option<Shown> {
    // (An empty window is no project, even with its settings folder kept in Git.)
    if !root_is_project(root) || cx.windows().is_empty() {
        return None;
    }
    let find = |root: &Path| windows(cx).into_iter().find(|(_, ws)| ws.read(cx).has_project() && same(&ws.read(cx).root(cx), root)).map(|(w, _)| w);
    find(root).or_else(|| find(&crate::git::repo_root(root)?))
}

/// The window that has this folder: as its project, or added beside it.
pub fn window_with(folder: &Path, cx: &App) -> Option<Shown> {
    window_of(folder, cx).or_else(|| windows(cx).into_iter().find(|(_, ws)| ws.read(cx).has_project() && ws.read(cx).roots(cx).iter().any(|r| same(r, folder))).map(|(w, _)| w))
}

/// The window to show a file in: one that has it open, else one whose folders it's in, else the
/// one in front.
pub fn window_for(file: &Path, cx: &App) -> Option<Shown> {
    let all = windows(cx);
    let is = |p: &Path| p.file_name() == file.file_name() && same(p, file);
    let open = |ws: &Workspace| {
        ws.tabs.iter().any(|t| match &t.kind {
            TabKind::Editor(e) => e.read(cx).path.as_deref().is_some_and(is),
            TabKind::Preview(v) => is(&v.read(cx).path),
            _ => false,
        })
    };
    let holds = |ws: &Workspace| ws.has_project() && ws.roots(cx).iter().any(|r| file.starts_with(r) || crate::system::canonical(r).is_ok_and(|r| file.starts_with(r)));
    all.iter().find(|(_, ws)| open(ws.read(cx))).or_else(|| all.iter().find(|(_, ws)| holds(ws.read(cx)))).or(all.first()).map(|(w, _)| *w)
}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use super::super::{Tab, TabKind, Workspace};
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use std::path::{Path, PathBuf};

    fn names(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
        ws.read_with(cx, |ws, cx| {
            let path = |t: &Tab| match &t.kind {
                TabKind::Editor(e) => e.read(cx).path.clone(),
                TabKind::Preview(v) => Some(v.read(cx).path.clone()),
                _ => None,
            };
            ws.tabs.iter().filter_map(path).map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
        })
    }

    fn real(p: &Path) -> PathBuf {
        crate::system::canonical(p).unwrap()
    }

    /// Two projects open, `books` and `maps`, and a folder that's in neither.
    #[gpui::test]
    fn a_path_from_the_terminal_goes_to_a_window_that_is_open(cx: &mut TestAppContext) {
        let (books, cx) = setup_with(cx, |dir| {
            std::fs::create_dir_all(dir.join("shelves")).unwrap();
            std::fs::write(dir.join("a.txt"), "a\n").unwrap();
            crate::tools::quick("git").args(["init", "-q"]).current_dir(dir).output().unwrap();
        });
        let root = books.read_with(cx, |ws, cx| ws.root(cx));
        let beside = real(root.parent().unwrap());
        let of = |name: &str| beside.join(format!("{}-{name}", root.file_name().unwrap().to_string_lossy()));
        let (maps_dir, loose) = (of("maps"), of("loose"));
        for (dir, file) in [(&maps_dir, "m.txt"), (&loose, "prices.csv")] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(file), "map,1\n").unwrap();
        }
        let (maps, cx) = cx.add_window_view(|window, cx| Workspace::new(maps_dir.clone(), window, cx));
        cx.run_until_parked();
        let go = |path: PathBuf, cx: &mut VisualTestContext| {
            cx.update(|_, cx| crate::open_path(path, cx));
            cx.run_until_parked();
        };
        let in_front = |cx: &mut VisualTestContext| cx.update(|_, cx| cx.active_window().and_then(|w| w.downcast::<Workspace>()).map(|w| w.window_id()));
        let id = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| Some(ws.read_with(cx, |ws, _| ws.window_handle.window_id()));

        // A project's file: in its window, which comes to the front.
        go(root.join("a.txt"), cx);
        assert_eq!((names(&books, cx), names(&maps, cx)), (vec!["a.txt".to_string()], vec![]));
        assert_eq!(in_front(cx), id(&books, cx));

        // A folder that's open: its window, not another one.
        go(maps_dir.clone(), cx);
        assert_eq!((cx.windows().len(), in_front(cx)), (2, id(&maps, cx)));

        // One inside a repository that's open: the repository's window.
        go(root.join("shelves"), cx);
        assert_eq!((cx.windows().len(), in_front(cx)), (2, id(&books, cx)));
        go(maps_dir.clone(), cx);

        // A file of neither: a tab in the one in front, whose folders stay as they were.
        go(loose.join("prices.csv"), cx);
        assert_eq!((names(&books, cx), names(&maps, cx)), (vec!["a.txt".to_string()], vec!["prices.csv".to_string()]));
        assert_eq!((cx.windows().len(), maps.read_with(cx, |ws, cx| ws.roots(cx).len())), (2, 1));
        // Again, from the other window: where it's open, once.
        go(root.clone(), cx);
        go(loose.join("prices.csv"), cx);
        assert_eq!((names(&maps, cx).len(), in_front(cx)), (1, id(&maps, cx)));

        // A folder added to a window is there; any other gets its own window.
        books.update_in(cx, |ws, window, cx| ws.add_folder(loose.clone(), window, cx));
        cx.run_until_parked();
        go(loose.clone(), cx);
        assert_eq!((cx.windows().len(), in_front(cx)), (2, id(&books, cx)));
        let new = of("new");
        std::fs::create_dir_all(&new).unwrap();
        go(new.clone(), cx);
        assert_eq!(cx.windows().len(), 3);
        go(new, cx);
        assert_eq!(cx.windows().len(), 3);
        // An empty window is always a new one.
        cx.update(|_, cx| crate::open_window(super::super::no_project_dir(), cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 4);
    }

    /// ⌘O, a recent project or `open` in the command box: the window shows the folder picked,
    /// with no crash from looking through the windows while this one is being changed.
    #[gpui::test]
    fn opening_a_folder_in_the_window_replaces_its_project(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |dir| std::fs::write(dir.join("a.txt"), "a\n").unwrap());
        let root = ws.read_with(cx, |ws, cx| ws.root(cx));
        let other = real(root.parent().unwrap()).join(format!("{}-other", root.file_name().unwrap().to_string_lossy()));
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("b.txt"), "b\n").unwrap();
        ws.update_in(cx, |ws, window, cx| ws.switch_project(other.clone(), window, cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1, "the same window");
        let now = cx.update(|window, _| window.root::<Workspace>()).flatten().expect("a workspace in the window");
        assert_eq!(real(&now.read_with(cx, |ws, cx| ws.root(cx))), other);
    }

    /// The project picked has a window: that one comes to the front, and this one stays as it was.
    #[gpui::test]
    fn switching_to_a_project_that_has_a_window_goes_there(cx: &mut TestAppContext) {
        let (books, cx) = setup_with(cx, |_| {});
        let root = books.read_with(cx, |ws, cx| ws.root(cx));
        let maps_dir = real(root.parent().unwrap()).join(format!("{}-maps", root.file_name().unwrap().to_string_lossy()));
        std::fs::create_dir_all(&maps_dir).unwrap();
        let (maps, cx) = cx.add_window_view(|window, cx| Workspace::new(maps_dir.clone(), window, cx));
        cx.run_until_parked();
        let (here, there) = (books.read_with(cx, |ws, _| ws.window_handle), maps.read_with(cx, |ws, _| ws.window_handle));
        cx.update(|_, cx| here.update(cx, |_, window, _| window.activate_window())).unwrap();
        cx.run_until_parked();
        cx.update(|_, cx| here.update(cx, |_, window, cx| books.update(cx, |ws, cx| ws.switch_project(maps_dir.clone(), window, cx)))).unwrap();
        cx.run_until_parked();
        assert_eq!((cx.windows().len(), cx.update(|_, cx| cx.active_window().map(|w| w.window_id()))), (2, Some(there.window_id())));
        assert_eq!(books.read_with(cx, |ws, cx| ws.root(cx)), root);
    }

    #[gpui::test]
    fn a_file_with_no_window_open_gets_an_empty_one(cx: &mut TestAppContext) {
        let file = {
            let (ws, cx) = setup_with(cx, |dir| std::fs::write(dir.join("prices.csv"), "map,1\n").unwrap());
            let file = ws.read_with(cx, |ws, cx| ws.root(cx)).join("prices.csv");
            cx.update(|window, _| window.remove_window());
            cx.run_until_parked();
            file
        };
        assert!(cx.windows().is_empty());
        cx.update(|cx| crate::open_path(file, cx));
        cx.run_until_parked();
        let window = cx.windows()[0].downcast::<Workspace>().unwrap();
        let (ws, cx) = (window.root(cx).unwrap(), &mut VisualTestContext::from_window(window.into(), cx));
        assert_eq!(names(&ws, cx), ["prices.csv"]);
        assert_eq!(ws.read_with(cx, |ws, _| (ws.has_project(), ws.side_visible)), (false, false), "only the file");
    }
}
