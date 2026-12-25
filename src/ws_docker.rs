//! Docker in the window: a container, a Compose project, a volume or the dashboard, each in a tab
//! of its own. The list is in the sidebar (`docker`). A child of `workspace`.

use super::*;
use crate::docker::board::{Board, Section};
use crate::docker::browse::{Files, Place};
use crate::docker::compose::Project;
use crate::docker::project::ProjectView;
use crate::docker::store::{Store, StoreEvent};
use crate::docker::view::ContainerView;
use crate::docker::{Open, Volume};
use crate::session::ItemState;

/// What a Docker tab is of.
#[derive(Clone)]
pub(super) enum DockerTab {
    Board(Entity<Board>),
    Container(Entity<ContainerView>),
    Project(Entity<ProjectView>),
    /// A volume's files, and its name.
    Volume(Entity<Files>, String),
}

impl DockerTab {
    pub(super) fn title(&self, cx: &App) -> String {
        match self {
            DockerTab::Board(_) => "Docker".into(),
            DockerTab::Container(v) => v.read(cx).name.clone(),
            DockerTab::Project(v) => v.read(cx).name.clone(),
            DockerTab::Volume(_, name) => Volume { name: name.clone(), driver: String::new(), project: None, created: String::new() }.label(),
        }
    }

    pub(super) fn view(&self) -> AnyElement {
        match self {
            DockerTab::Board(v) => v.clone().into_any_element(),
            DockerTab::Container(v) => v.clone().into_any_element(),
            DockerTab::Project(v) => v.clone().into_any_element(),
            DockerTab::Volume(v, _) => v.clone().into_any_element(),
        }
    }

    pub(super) fn focus_target(&self, cx: &App) -> FocusHandle {
        match self {
            DockerTab::Board(v) => v.read(cx).focus_target(),
            DockerTab::Container(v) => v.read(cx).focus_target(cx),
            DockerTab::Project(v) => v.read(cx).focus_target(cx),
            DockerTab::Volume(v, _) => v.read(cx).focus_target(),
        }
    }

    /// The log ⌘F searches.
    pub(super) fn log(&self, cx: &App) -> Option<Entity<crate::terminal::TerminalView>> {
        match self {
            DockerTab::Container(v) => v.read(cx).log(),
            DockerTab::Project(v) => v.read(cx).log(),
            _ => None,
        }
    }

    pub(super) fn set_font_size(&self, size: f32, cx: &mut App) {
        match self {
            DockerTab::Container(v) => v.update(cx, |v, cx| v.set_font_size(size, cx)),
            DockerTab::Project(v) => v.update(cx, |v, cx| v.set_font_size(size, cx)),
            _ => {}
        }
    }

    /// As a session keeps it.
    pub(super) fn saved(&self, cx: &App) -> ItemState {
        let docker = |what: &str, name: String, file: Option<PathBuf>| ItemState::Docker { what: what.into(), name, file };
        match self {
            DockerTab::Board(v) => docker("board", v.read(cx).section.key().into(), None),
            DockerTab::Container(v) => ItemState::Container { name: v.read(cx).name.clone() },
            DockerTab::Project(v) => docker("project", v.read(cx).name.clone(), v.read(cx).file.clone()),
            DockerTab::Volume(_, name) => docker("volume", name.clone(), None),
        }
    }

    /// What a session's tab was of.
    pub(super) fn of(what: &str, name: &str, file: Option<&PathBuf>) -> Open {
        match (what, file) {
            ("project", Some(f)) if f.is_file() => Open::File(f.clone()),
            ("project", _) => Open::Project(name.into()),
            ("volume", _) => Open::Volume(name.into()),
            _ => Open::Board(Section::of(name)),
        }
    }
}

impl Workspace {
    /// What Docker says (it couldn't, it's done) shows in the status bar of the window in front.
    pub(super) fn hear_docker(window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        let store = Store::global(cx);
        cx.subscribe_in(&store, window, |ws, _, ev: &StoreEvent, window, cx| {
            let StoreEvent::Say(t, err) = ev;
            if window.is_window_active() || *err {
                ws.flash(t.clone(), *err, cx);
            }
        })
    }

    pub(super) fn open_docker(&mut self, what: Open, window: &mut Window, cx: &mut Context<Self>) {
        let at = |ws: &Self, f: &dyn Fn(&DockerTab) -> bool| ws.tabs.iter().position(|t| matches!(&t.kind, TabKind::Docker(d) if f(d)));
        let font = self.font_size;
        let (project, file) = match &what {
            Open::File(f) => (Some(Project::of_file(f).name), Some(f.clone())),
            Open::Project(n) => (Some(n.clone()), None),
            _ => (None, None),
        };
        // The same thing again: its tab.
        let had = match &what {
            Open::Board(_) | Open::Run(_) => at(self, &|d| matches!(d, DockerTab::Board(_))),
            Open::Container(n) => at(self, &|d| matches!(d, DockerTab::Container(v) if v.read(cx).name == *n)),
            Open::Project(_) | Open::File(_) => at(self, &|d| matches!(d, DockerTab::Project(v) if Some(&v.read(cx).name) == project.as_ref())),
            Open::Volume(n) => at(self, &|d| matches!(d, DockerTab::Volume(_, v) if v == n)),
        };
        if let Some(ix) = had {
            self.activate(ix, window, cx);
        } else {
            let (tab, sub) = match &what {
                Open::Board(_) | Open::Run(_) => {
                    let v = cx.new(|cx| Board::new(Section::Containers, cx));
                    let sub = cx.subscribe_in(&v, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
                    (DockerTab::Board(v), sub)
                }
                Open::Container(n) => {
                    let v = cx.new(|cx| ContainerView::new(n.clone(), font, cx));
                    let sub = cx.subscribe_in(&v, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
                    (DockerTab::Container(v), sub)
                }
                Open::Project(_) | Open::File(_) => {
                    let v = cx.new(|cx| ProjectView::new(project.unwrap_or_default(), file, font, cx));
                    let sub = cx.subscribe_in(&v, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
                    (DockerTab::Project(v), sub)
                }
                Open::Volume(n) => {
                    let v = cx.new(|cx| Files::new(Place::Volume(n.clone()), Store::global(cx), cx));
                    let sub = cx.subscribe_in(&v, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
                    (DockerTab::Volume(v, n.clone()), sub)
                }
            };
            self.add_tab(TabKind::Docker(tab), sub, false, window, cx);
        }
        // The dashboard, where it was asked for.
        if let Some(TabKind::Docker(DockerTab::Board(b))) = self.active.map(|a| &self.tabs[a].kind) {
            b.clone().update(cx, |b, cx| match what {
                Open::Board(s) => b.go(s, cx),
                Open::Run(i) => b.run(i, window, cx),
                _ => {}
            });
        }
        cx.notify();
    }

    /// A copy of a file that is elsewhere: only to read, as it is there now.
    pub(super) fn open_copy(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // An older copy open already is closed: this one has what's there now.
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Editor(e) if e.read(cx).path.as_ref() == Some(&path))) {
            self.close_tab(ix, true, window, cx);
        }
        self.open_file(path, None, false, window, cx);
        if let Some(e) = self.active_editor() {
            e.update(cx, |e, _| e.read_only = true);
        }
        cx.notify();
    }

    /// Builds a Dockerfile's image, in a terminal.
    pub(super) fn build_dockerfile(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let line = crate::docker::build_line(Store::global(cx).read(cx).engine.as_ref(), file);
        self.open_terminal_view(Some(line), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use super::super::{Side, TabKind};
    #[cfg(unix)]
    use super::super::FindOn;
    use super::DockerTab;
    use crate::docker::board::Section;
    use crate::docker::files::{Entry, Kind};
    use crate::docker::store::Store;
    use crate::docker::{Container, Down, Image, Network, Open, Port, Run, Starter, Volume};
    use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};

    fn sel(s: &str) -> &'static str {
        Box::leak(s.to_string().into_boxed_str())
    }

    fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
        cx.run_until_parked();
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        cx.debug_bounds(sel(s)).is_some()
    }

    #[track_caller]
    fn click(cx: &mut VisualTestContext, s: &str) {
        assert!(shown(cx, s), "{s} is on screen");
        let at = cx.debug_bounds(sel(s)).unwrap().center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    fn container(name: &str, project: Option<&str>, run: Run) -> Container {
        let on = run != Run::Stopped;
        Container {
            id: format!("id{name}"),
            name: name.into(),
            image: "redis:8".into(),
            image_id: "sha256:redis".into(),
            run,
            status: if on { "Up 2 hours" } else { "Exited (0) 1 day ago" }.into(),
            ports: if on { vec![Port { host: "6379".into(), inside: "6379/tcp".into() }] } else { Vec::new() },
            project: project.map(Into::into),
            service: project.map(|_| name.trim_start_matches("shop-").into()),
            folder: None,
            files: Vec::new(),
            volumes: if name == "shop-db" { vec!["shop_data".into()] } else { Vec::new() },
            networks: vec![("shop_default".into(), "172.18.0.2".into())],
        }
    }

    fn three() -> Vec<Container> {
        vec![container("shop-db", Some("shop"), Run::Running), container("shop-web", Some("shop"), Run::Stopped), container("lone", None, Run::Paused)]
    }

    fn store(cx: &mut VisualTestContext) -> Entity<Store> {
        cx.update(|_, cx| Store::global(cx))
    }

    /// All that Docker has, as if it was read.
    fn fill(cx: &mut VisualTestContext) -> Entity<Store> {
        let store = store(cx);
        store.update(cx, |s, cx| {
            let image = |id: &str, tag: &str, size: u64| Image { id: id.into(), tags: vec![tag.into()], size, created: 1_700_000_000 };
            let volume = |n: &str| Volume { name: n.into(), driver: "local".into(), project: None, created: String::new() };
            let network = |n: &str| Network { id: format!("net-{n}"), name: n.into(), driver: "bridge".into(), subnet: "172.18.0.0/16".into(), project: None };
            s.images = Some(vec![image("sha256:redis", "redis:8", 4000), image("sha256:old", "shop-web:1", 9000)]);
            s.volumes = Some(vec![volume("shop_data"), volume("forgotten")]);
            s.networks = Some(vec![network("shop_default"), network("lost"), network("bridge")]);
            s.show(Ok(three()), cx);
        });
        store
    }

    /// A `docker` that only has a log (it goes on, as a running container's does), and writes down
    /// what it was asked.
    #[cfg(unix)]
    fn fake() -> std::path::PathBuf {
        static ONE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        ONE.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("oskl-docker-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("docker");
            let text = format!("#!/bin/sh\necho \"$*\" >> '{}/asked'\ncase \"$*\" in *logs*) printf 'ready to take orders\\nsecond line\\n'; exec sleep 20;; esac\n", dir.display());
            // By another program: written from here, on Linux it couldn't be run while one that a
            // test beside this one was starting still had it open.
            assert!(crate::tools::quick("sh").args(["-c", "printf %s \"$1\" > \"$2\" && chmod +x \"$2\"", "sh"]).arg(&text).arg(&p).status().unwrap().success());
            unsafe { std::env::set_var("OSKL_DOCKER", &p) };
            dir.join("asked")
        })
        .clone()
    }

    #[cfg(unix)]
    #[gpui::test]
    fn containers_are_listed_opened_and_stopped(cx: &mut TestAppContext) {
        use crate::docker::engine::tests::{ok, pretend};
        let asked = fake();
        let (ws, cx) = setup_with(cx, |_| {});
        let store = fill(cx);
        // An engine that stops it, then is asked what there is.
        let after = r#"[{"Id":"idshop-db","Names":["/shop-db"],"Image":"redis:8","State":"exited","Status":"Exited (0) now","Ports":[],"Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"db"}}]"#;
        let (engine, told) = pretend(vec!["HTTP/1.1 204 No Content\r\n\r\n".into(), ok(after), ok("[]"), ok("{}"), ok("[]")]);
        store.update(cx, |s, _| s.engine = Some(engine));
        ws.update_in(cx, |ws, w, cx| ws.select_side(Side::Docker, w, cx));
        for s in ["docker-section-containers", "docker-section-images", "docker-group-shop", "docker-row-shop-db", "docker-row-shop-web", "docker-row-lone"] {
            assert!(shown(cx, s), "{s}");
        }
        // Folded, and back.
        click(cx, "docker-fold-shop");
        assert!(!shown(cx, "docker-row-shop-db") && shown(cx, "docker-row-lone"));
        click(cx, "docker-fold-shop");

        // Its log, in a tab: read-only, and ⌘F searches it.
        click(cx, "docker-row-shop-db");
        let tab = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
            TabKind::Docker(DockerTab::Container(v)) => v.clone(),
            _ => panic!("a container's tab"),
        });
        assert!(shown(cx, "container-logs"));
        let log = tab.read_with(cx, |v, _| v.log().expect("its log"));
        for _ in 0..100 {
            cx.run_until_parked();
            if log.read_with(cx, |l, _| l.screen_text().contains("second line")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert!(log.read_with(cx, |l, _| l.screen_text().contains("ready to take orders")), "{}", log.read_with(cx, |l, _| l.screen_text()));
        assert!(std::fs::read_to_string(&asked).unwrap().lines().any(|l| l.starts_with("--host unix://") && l.ends_with("logs --follow --tail 2000 idshop-db")));
        crate::keybindings::press(cx, "cmd-f");
        assert!(ws.read_with(cx, |ws, cx| matches!(ws.find_on, Some((_, FindOn::Terminal(_)))) && ws.find_target(cx).is_some()));
        crate::keybindings::press(cx, "escape");
        // The same container again: the same tab.
        click(cx, "docker-row-shop-db");
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 1);

        // Stop: that one only, and it shows as stopped.
        click(cx, "container-stop-shop-db");
        for _ in 0..100 {
            cx.run_until_parked();
            if store.read_with(cx, |s, _| !s.containers[0].on()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert!(told.lock().unwrap()[0].starts_with("POST /containers/idshop-db/stop"), "{:?}", told.lock().unwrap());
        assert!(shown(cx, "container-start-shop-db"));
        // Deleting asks first.
        click(cx, "container-delete");
        assert!(shown(cx, "dialog-card") && !told.lock().unwrap().iter().any(|l| l.starts_with("DELETE")));
        crate::keybindings::press(cx, "escape");
        // Gone: the tab says so, and stays.
        store.update(cx, |s, cx| s.show(Ok(Vec::new()), cx));
        assert!(!shown(cx, "container-delete"));
    }

    #[gpui::test]
    fn docker_that_is_off_offers_to_start(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        let store = store(cx);
        ws.update_in(cx, |ws, w, cx| ws.select_side(Side::Docker, w, cx));
        store.update(cx, |s, cx| s.show(Err(Down::Stopped(vec![Starter::Colima("/nowhere/colima".into())])), cx));
        assert!(shown(cx, "docker-down") && shown(cx, "docker-engine-0"));
        store.update(cx, |s, cx| s.show(Err(Down::Missing), cx));
        assert!(shown(cx, "docker-down") && !shown(cx, "docker-engine-0"));
        store.update(cx, |s, cx| s.show(Ok(Vec::new()), cx));
        assert!(!shown(cx, "docker-down"));
    }

    #[cfg(unix)]
    #[gpui::test]
    fn stopping_the_engine_asks_when_something_runs(cx: &mut TestAppContext) {
        use crate::docker::Stopper;
        use crate::docker::store::State;
        let (ws, cx) = setup_with(cx, |dir| std::fs::write(dir.join("a.txt"), "").unwrap());
        let stopped = ws.read_with(cx, |ws, cx| ws.root(cx)).join("stopped");
        let store = fill(cx);
        ws.update_in(cx, |ws, w, cx| ws.select_side(Side::Docker, w, cx));
        assert!(!shown(cx, "docker-stop-engine"), "one that can't be stopped from here has no button");
        store.update(cx, |s, cx| {
            s.stopper = Some(Stopper::pretend("Colima", &format!("echo done > '{}'", stopped.display())));
            cx.notify();
        });
        // Two run (one is paused): it says which, and does nothing yet.
        click(cx, "docker-stop-engine");
        assert!(shown(cx, "dialog-card"));
        let said = ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| (a.ask.title.clone(), a.ask.detail.clone()))).unwrap();
        assert_eq!(said.0, "Stop Colima?");
        assert!(said.1.starts_with("2 containers are still running") && said.1.contains("shop-db, lone") && !said.1.contains("shop-web"), "{}", said.1);
        crate::keybindings::press(cx, "escape");
        assert!(!shown(cx, "dialog-card") && !stopped.exists());
        // Nothing runs: at once.
        store.update(cx, |s, cx| s.show(Ok(vec![container("shop-web", Some("shop"), Run::Stopped)]), cx));
        click(cx, "docker-stop-engine");
        for _ in 0..100 {
            cx.run_until_parked();
            if store.read_with(cx, |s, _| s.stopping.is_none()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(stopped.exists() && !shown(cx, "dialog-card"));
        assert!(store.read_with(cx, |s, _| s.state == State::Asking && s.containers.is_empty() && s.stopper.is_none()));
        // One that wouldn't: its reason, and everything is still there.
        store.update(cx, |s, cx| {
            s.show(Ok(vec![container("shop-web", Some("shop"), Run::Stopped)]), cx);
            s.stopper = Some(Stopper::pretend("Colima", "echo 'level=fatal msg=\"it is busy\"' >&2; exit 1"));
        });
        click(cx, "docker-stop-engine");
        for _ in 0..100 {
            cx.run_until_parked();
            if store.read_with(cx, |s, _| s.stopping.is_none()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(ws.read_with(cx, |ws, _| ws.message.clone()), Some(("Colima didn't stop: it is busy".into(), true)));
        assert!(shown(cx, "docker-stop-engine") && store.read_with(cx, |s, _| s.containers.len() == 1));
    }

    #[gpui::test]
    fn the_dashboard_has_every_section_and_a_clean_up_that_asks(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        let store = fill(cx);
        crate::keybindings::press(cx, "alt-cmd-7");
        assert!(ws.read_with(cx, |ws, _| ws.side == Side::Docker), "the list beside it");
        for s in ["board-row-shop-db", "board-group-shop", "board-row-lone"] {
            assert!(shown(cx, s), "{s}");
        }
        click(cx, "board-running");
        assert!(!shown(cx, "board-row-shop-web") && shown(cx, "board-row-shop-db"));
        click(cx, "board-running");
        click(cx, "board-images");
        assert!(shown(cx, "board-image-redis:8") && !shown(cx, "board-row-lone"));
        // Running an image: its form.
        let at = cx.debug_bounds(sel("board-image-redis:8")).unwrap().center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        click(cx, "board-run-redis:8");
        assert!(shown(cx, "docker-run-form"));
        crate::keybindings::press(cx, "escape");
        assert!(!shown(cx, "docker-run-form"));
        click(cx, "board-volumes");
        assert!(shown(cx, "board-volume-forgotten"));
        click(cx, "board-networks");
        assert!(shown(cx, "board-network-lost"));

        // The clean-up: only what nothing uses, and volumes not unless they're picked.
        let gone = store.read_with(cx, |s, _| s.unused());
        assert_eq!(gone.containers.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["shop-web"]);
        assert_eq!(gone.images.iter().map(|i| i.name()).collect::<Vec<_>>(), ["shop-web:1"]);
        assert_eq!(gone.volumes.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["forgotten"]);
        assert_eq!(gone.networks.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["lost"], "not Docker's own, nor one that's used");
        click(cx, "board-clean");
        assert!(shown(cx, "junk-Volumes"));
        click(cx, "clean-go");
        let said = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.ask.as_ref().map(|a| a.ask.detail.clone())).expect("it asks");
        assert!(shown(cx, "dialog-card"));
        let first = said(cx);
        assert!(first.contains("shop-web:1") && first.contains("lost") && !first.contains("forgotten"), "{first}");
        crate::keybindings::press(cx, "escape");
        click(cx, "junk-Volumes");
        click(cx, "clean-go");
        let then = said(cx);
        assert!(then.contains("forgotten") && then.contains("lost for good"), "{then}");
        crate::keybindings::press(cx, "escape");
    }

    #[gpui::test]
    fn a_project_shows_its_services_and_a_volume_its_files(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        fill(cx);
        let dir = std::env::temp_dir().join(format!("oskl-ws-compose-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("compose.yaml");
        std::fs::write(&file, "name: shop\nservices:\n  db:\n    image: redis:8\n  web:\n    image: shop-web\n  mail:\n    image: mail\n").unwrap();
        // From its Compose file: the project's tab, whatever opens it.
        ws.update_in(cx, |ws, w, cx| ws.open_docker(Open::File(file.clone()), w, cx));
        for s in ["project-service-db", "project-service-web", "project-said", "project-up", "project-stop", "project-down"] {
            assert!(shown(cx, s), "{s}");
        }
        ws.update_in(cx, |ws, w, cx| ws.open_docker(Open::Project("shop".into()), w, cx));
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 1);
        click(cx, "project-down");
        assert!(shown(cx, "dialog-card"));
        crate::keybindings::press(cx, "escape");
        // A service: its container.
        click(cx, "project-service-db");
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 2);

        ws.update_in(cx, |ws, w, cx| ws.open_docker(Open::Volume("shop_data".into()), w, cx));
        let files = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
            TabKind::Docker(DockerTab::Volume(v, _)) => v.clone(),
            _ => panic!("the volume's tab"),
        });
        let one = |name: &str, kind: Kind| Entry { name: name.into(), kind, size: 12, modified: 1_700_000_000 };
        files.update(cx, |f, cx| f.show("/logs", vec![one("old", Kind::Folder), one("today.txt", Kind::File)], cx));
        assert!(shown(cx, "docker-file-old") && shown(cx, "docker-file-today.txt") && shown(cx, "file-crumb-1"));
        ws.update_in(cx, |ws, w, cx| ws.open_docker(Open::Board(Section::Volumes), w, cx));

        // All of them come back with the session.
        let saved = ws.read_with(cx, |ws, cx| ws.tabs.iter().filter_map(|t| if let TabKind::Docker(d) = &t.kind { Some(d.saved(cx)) } else { None }).collect::<Vec<_>>());
        let text = serde_json::to_string(&saved).unwrap();
        for part in [r#""what":"project","name":"shop","file":"#, r#""Container":{"name":"shop-db"}"#, r#""what":"volume","name":"shop_data""#, r#""what":"board","name":"volumes""#] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert_eq!(DockerTab::of("project", "shop", Some(&file)), Open::File(file.clone()));
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(DockerTab::of("project", "shop", Some(&file)), Open::Project("shop".into()), "its file is gone: its containers may not be");
        assert_eq!(DockerTab::of("board", "volumes", None), Open::Board(Section::Volumes));
    }

    #[gpui::test]
    fn a_right_click_has_the_rest(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        fill(cx);
        ws.update_in(cx, |ws, w, cx| ws.select_side(Side::Docker, w, cx));
        // The sections open, each with its own.
        click(cx, "docker-section-volumes");
        click(cx, "docker-section-networks");
        click(cx, "docker-section-images");
        for s in ["docker-volume-forgotten", "docker-network-lost", "docker-image-redis:8", "docker-row-lone"] {
            assert!(shown(cx, s), "{s}");
            let at = cx.debug_bounds(sel(s)).unwrap().center();
            cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
            cx.run_until_parked();
            assert!(shown(cx, "menu-item-0"), "{s} has a menu");
            crate::keybindings::press(cx, "escape");
        }
    }
}
