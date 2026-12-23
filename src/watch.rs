//! Changes in a folder and everything under it, told as they happen (the system's own events, no
//! polling). macOS and Windows watch a whole tree at once. Linux watches each folder by itself, so there
//! the ones whose changes the app passes over anyway (`node_modules`, build output, Git's own
//! objects) are left out, and new folders are added as they come.

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};

/// What to do with the paths of a change.
type Heard = Box<dyn Fn(Vec<PathBuf>) + Send + Sync>;

fn paths(res: notify::Result<notify::Event>) -> Option<Vec<PathBuf>> {
    res.ok().filter(|ev| !matches!(ev.kind, notify::EventKind::Access(_))).map(|ev| ev.paths)
}

#[cfg(not(target_os = "linux"))]
pub struct Watch(RecommendedWatcher);

#[cfg(not(target_os = "linux"))]
impl Watch {
    pub fn new(heard: Heard) -> Option<Watch> {
        notify::recommended_watcher(move |res| {
            if let Some(p) = paths(res) {
                heard(p);
            }
        })
        .ok()
        .map(Watch)
    }

    pub fn add(&mut self, dir: &Path) -> bool {
        self.0.watch(dir, RecursiveMode::Recursive).is_ok()
    }

    pub fn remove(&mut self, dir: &Path) {
        self.0.unwatch(dir).ok();
    }
}

#[cfg(target_os = "linux")]
pub use each::Watch;

#[cfg(target_os = "linux")]
mod each {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Arc;
    use std::sync::mpsc::{Sender, channel};

    enum Do {
        Add(PathBuf),
        Remove(PathBuf),
        End,
        /// Made just now: watched too, and told again, for what was put in it before it was.
        New(Vec<PathBuf>),
    }

    /// Ends its thread when dropped.
    pub struct Watch(Sender<Do>);

    impl Watch {
        pub fn new(heard: Heard) -> Option<Watch> {
            let heard: Arc<Heard> = Arc::new(heard);
            let (tx, rx) = channel::<Do>();
            // The watcher's own thread can't add to it: it hands new folders to the one below.
            let (made_tx, tell) = (tx.clone(), heard.clone());
            let mut watcher: RecommendedWatcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                let made = matches!(&res, Ok(ev) if matches!(ev.kind, notify::EventKind::Create(_) | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))));
                let Some(p) = paths(res) else { return };
                if made {
                    let dirs: Vec<PathBuf> = p.iter().filter(|p| is_dir(p)).cloned().collect();
                    if !dirs.is_empty() {
                        made_tx.send(Do::New(dirs)).ok();
                    }
                }
                tell(p);
            })
            .ok()?;
            std::thread::Builder::new()
                .name("watch-folders".into())
                .spawn(move || {
                    let mut on: HashSet<PathBuf> = HashSet::new();
                    while let Ok(what) = rx.recv() {
                        match what {
                            Do::End => break,
                            Do::Add(dir) => add(&mut watcher, &mut on, &dir, None),
                            Do::Remove(dir) => on.retain(|d| {
                                let keep = !d.starts_with(&dir);
                                if !keep {
                                    watcher.unwatch(d).ok();
                                }
                                keep
                            }),
                            Do::New(dirs) => {
                                let mut found = Vec::new();
                                for d in dirs.iter().filter(|d| !left_out(d)) {
                                    // One of the same name that was deleted isn't watched any more.
                                    on.retain(|o| !o.starts_with(d));
                                    add(&mut watcher, &mut on, d, Some(&mut found));
                                }
                                heard(found);
                            }
                        }
                    }
                })
                .ok()?;
            Some(Watch(tx))
        }

        pub fn add(&mut self, dir: &Path) -> bool {
            self.0.send(Do::Add(dir.to_path_buf())).is_ok()
        }

        pub fn remove(&mut self, dir: &Path) {
            self.0.send(Do::Remove(dir.to_path_buf())).ok();
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            self.0.send(Do::End).ok();
        }
    }

    fn is_dir(p: &Path) -> bool {
        p.symlink_metadata().is_ok_and(|m| m.is_dir())
    }

    /// Folders whose changes are passed over (`Workspace::on_fs_change`).
    pub(super) fn left_out(dir: &Path) -> bool {
        let name = dir.file_name().unwrap_or_default();
        name == "node_modules" || name == "target" || ((name == "objects" || name == "logs") && dir.parent().is_some_and(|p| p.ends_with(".git")))
    }

    /// Watches a folder and those under it. `found` gets all that is in them already: what was
    /// put in a new one, at any depth, before it was watched.
    fn add(watcher: &mut RecommendedWatcher, on: &mut HashSet<PathBuf>, dir: &Path, mut found: Option<&mut Vec<PathBuf>>) {
        let mut next = vec![dir.to_path_buf()];
        while let Some(d) = next.pop() {
            if on.contains(&d) || (d != dir && left_out(&d)) || watcher.watch(&d, RecursiveMode::NonRecursive).is_err() {
                continue;
            }
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    next.push(e.path());
                }
                if let Some(found) = &mut found {
                    found.push(e.path());
                }
            }
            on.insert(d);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn folders_made_later_are_heard_and_passed_over_ones_are_not() {
        let dir = std::env::temp_dir().join(format!("oskl-watch-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/x")).unwrap();
        let dir = crate::system::canonical(&dir).unwrap();
        let (tx, rx) = channel();
        let mut w = each::Watch::new(Box::new(move |p| {
            tx.send(p).ok();
        }))
        .unwrap();
        assert!(w.add(&dir));
        std::thread::sleep(Duration::from_millis(400));
        let heard = |file: &Path| {
            std::fs::write(file, "x").unwrap();
            let end = std::time::Instant::now() + Duration::from_secs(3);
            while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
                match rx.recv_timeout(left) {
                    Ok(p) if p.iter().any(|p| p == file) => return true,
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            false
        };
        assert!(heard(&dir.join("src/deep/a.txt")));
        std::fs::create_dir_all(dir.join("later/on")).unwrap();
        assert!(heard(&dir.join("later/on/b.txt")), "in a folder made after");
        std::thread::sleep(Duration::from_millis(400));
        assert!(heard(&dir.join("later/on/c.txt")), "and once it is watched");
        std::fs::create_dir(dir.join("src/node_modules")).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(!heard(&dir.join("src/node_modules/d.txt")), "one passed over, made after");
        w.remove(&dir);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!heard(&dir.join("src/deep/c.txt")), "no longer watched");
        assert!(each::left_out(&dir.join("node_modules")) && each::left_out(&dir.join(".git/objects")) && !each::left_out(&dir.join("src/objects")));
        drop(w);
        std::fs::remove_dir_all(&dir).ok();
    }
}
