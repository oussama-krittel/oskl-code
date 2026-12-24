//! Containers in the window: one in a tab of its own. The list is in the sidebar (`docker`).
//! A child of `workspace`.

use super::*;
use crate::docker::view::ContainerView;

impl Workspace {
    pub(super) fn open_container(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Container(v) if v.read(cx).name == name)) {
            return self.activate(ix, window, cx);
        }
        let font = self.font_size;
        let view = cx.new(|cx| ContainerView::new(name, font, cx));
        let sub = cx.subscribe_in(&view, window, |ws, _, req: &Request, window, cx| ws.handle_request(req, window, cx));
        self.add_tab(TabKind::Container(view), sub, false, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::super::ui_tests::setup_with;
    use super::super::Side;
    #[cfg(unix)]
    use super::super::{FindOn, TabKind};
    use crate::docker::{Down, Starter};
    #[cfg(unix)]
    use crate::docker::{Container, Port, Run};
    #[cfg(unix)]
    use gpui::Modifiers;
    use gpui::{TestAppContext, VisualTestContext};

    fn sel(s: &str) -> &'static str {
        Box::leak(s.to_string().into_boxed_str())
    }

    fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
        cx.run_until_parked();
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        cx.debug_bounds(sel(s)).is_some()
    }

    #[cfg(unix)]
    fn click(cx: &mut VisualTestContext, s: &str) {
        assert!(shown(cx, s), "{s} is on screen");
        let at = cx.debug_bounds(sel(s)).unwrap().center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    #[cfg(unix)]
    fn container(name: &str, project: Option<&str>, run: Run) -> Container {
        let on = run != Run::Stopped;
        Container { id: format!("id{name}"), name: name.into(), image: "redis:8".into(), run, status: if on { "Up 2 hours" } else { "Exited (0) 1 day ago" }.into(), ports: if on { vec![Port { host: "6379".into(), inside: "6379/tcp".into() }] } else { Vec::new() }, project: project.map(Into::into), service: project.map(|_| name.trim_start_matches("shop-").into()) }
    }

    /// A `docker` that writes down what it was asked, and has a log.
    #[cfg(unix)]
    fn fake() -> std::path::PathBuf {
        static ONE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        ONE.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("oskl-docker-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("docker");
            let text = format!("#!/bin/sh\necho \"$*\" >> '{}/asked'\ncase \"$*\" in *logs*) printf 'ready to take orders\\nsecond line\\n';; ps*) printf 'idshop-db\\tshop-db\\tredis:8\\trunning\\tUp 2 hours\\t0.0.0.0:6379->6379/tcp\\tshop\\tdb\\n';; esac\n", dir.display());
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
        let asked = fake();
        let (ws, cx) = setup_with(cx, |_| {});
        ws.update_in(cx, |ws, w, cx| ws.select_side(Side::Docker, w, cx));
        let list = vec![container("shop-db", Some("shop"), Run::Running), container("shop-web", Some("shop"), Run::Stopped), container("lone", None, Run::Paused)];
        let panel = ws.read_with(cx, |ws, _| ws.docker_panel.clone());
        panel.update(cx, |p, cx| p.show(Ok(list.clone()), cx));
        for s in ["docker-group-shop", "docker-row-shop-db", "docker-row-shop-web", "docker-row-lone"] {
            assert!(shown(cx, s), "{s}");
        }
        // Folded, and back.
        click(cx, "docker-group-shop");
        assert!(!shown(cx, "docker-row-shop-db") && shown(cx, "docker-row-lone"));
        click(cx, "docker-group-shop");

        // Its log, in a tab: read-only, and ⌘F searches it.
        click(cx, "docker-row-shop-db");
        let tab = ws.read_with(cx, |ws, _| match &ws.tabs[ws.active.unwrap()].kind {
            TabKind::Container(v) => v.clone(),
            _ => panic!("a container's tab"),
        });
        tab.update(cx, |v, cx| v.show(Ok(Some(list[0].clone())), cx));
        let log = tab.read_with(cx, |v, _| v.log().expect("its log"));
        for _ in 0..100 {
            cx.run_until_parked();
            if log.read_with(cx, |l, _| l.screen_text().contains("second line")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert!(log.read_with(cx, |l, _| l.screen_text().contains("ready to take orders")), "{}", log.read_with(cx, |l, _| l.screen_text()));
        crate::keybindings::press(cx, "cmd-f");
        assert!(ws.read_with(cx, |ws, cx| matches!(ws.find_on, Some((_, FindOn::Terminal(_)))) && ws.find_target(cx).is_some()));
        crate::keybindings::press(cx, "escape");
        // The same container again: the same tab.
        click(cx, "docker-row-shop-db");
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 1);

        // Stop: that one only.
        click(cx, "container-stop");
        for _ in 0..100 {
            cx.run_until_parked();
            if std::fs::read_to_string(&asked).unwrap_or_default().contains("stop") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let all = std::fs::read_to_string(&asked).unwrap();
        assert!(all.lines().any(|l| l.ends_with("stop -- idshop-db")), "{all}");
        assert!(all.lines().any(|l| l.ends_with("logs --follow --tail 2000 idshop-db")), "{all}");
        // Deleting asks first.
        tab.update(cx, |v, cx| v.show(Ok(Some(list[1].clone())), cx));
        click(cx, "container-delete");
        assert!(shown(cx, "dialog-card") && !std::fs::read_to_string(&asked).unwrap().contains("rm -f"));
        crate::keybindings::press(cx, "escape");
        // Gone: the tab says so, and stays.
        tab.update(cx, |v, cx| v.show(Ok(None), cx));
        assert!(!shown(cx, "container-delete"));
    }

    #[gpui::test]
    fn docker_that_is_off_offers_to_start(cx: &mut TestAppContext) {
        let (ws, cx) = setup_with(cx, |_| {});
        crate::keybindings::press(cx, "alt-cmd-7");
        assert!(ws.read_with(cx, |ws, _| ws.side == Side::Docker));
        let panel = ws.read_with(cx, |ws, _| ws.docker_panel.clone());
        panel.update(cx, |p, cx| p.show(Err(Down::Stopped(vec![Starter::Colima("/nowhere/colima".into())])), cx));
        assert!(shown(cx, "docker-down") && shown(cx, "docker-engine-0"));
        panel.update(cx, |p, cx| p.show(Err(Down::Missing), cx));
        assert!(shown(cx, "docker-down") && !shown(cx, "docker-engine-0"));
        panel.update(cx, |p, cx| p.show(Ok(Vec::new()), cx));
        assert!(!shown(cx, "docker-down"));
    }
}
