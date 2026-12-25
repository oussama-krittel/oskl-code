//! What Docker has, as every view shows it: one for the whole app, so two windows ask once.
//!
//! Views say what they show each time they're drawn (`want`). While something is wanted, the
//! engine's own news (`/events`) says when to read again, and the containers on screen are
//! counted every two seconds. When nothing is drawn any more, all of it stops.

use super::{Act, Container, Count, Disk, Down, Engine, Fail, Image, Info, NewContainer, Network, Rubbish, Starter, Stopper, Volume};
use super::compose::Project;
use gpui::prelude::*;
use gpui::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(2);
/// Read again after this long even when Docker said nothing (some can't be listened to).
const AGAIN: Duration = Duration::from_secs(12);
/// How many counts are kept for the charts: five minutes.
pub const KEPT: usize = 150;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum State {
    /// Not asked yet.
    #[default]
    Asking,
    Up,
    Down(Down),
}

/// What is on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Want {
    Containers,
    Images,
    Volumes,
    Networks,
}

/// A moment of what a container uses.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Percent of one core.
    pub cpu: f64,
    pub memory: u64,
    /// Bytes a second.
    pub received: f64,
    pub sent: f64,
    pub read: f64,
    pub written: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Usage {
    last: Count,
    at: Option<Instant>,
    pub limit: u64,
    pub points: VecDeque<Point>,
}

impl Usage {
    pub fn now(&self) -> Option<Point> {
        self.points.back().copied()
    }

    fn add(&mut self, c: Count, at: Instant) {
        // The first count says nothing of how busy it is: that takes two.
        if let Some(before) = self.at {
            let secs = at.duration_since(before).as_secs_f64().max(0.1);
            let per = |now: u64, was: u64| now.saturating_sub(was) as f64 / secs;
            self.points.push_back(Point { cpu: c.cpu_since(&self.last), memory: c.memory, received: per(c.received, self.last.received), sent: per(c.sent, self.last.sent), read: per(c.read, self.last.read), written: per(c.written, self.last.written) });
            while self.points.len() > KEPT {
                self.points.pop_front();
            }
        }
        (self.limit, self.last, self.at) = (c.limit, c, Some(at));
    }
}

/// Told to stop when it's dropped.
struct Listening(Arc<AtomicBool>);

impl Drop for Listening {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Store {
    pub state: State,
    /// The one used, and the one a person chose.
    pub engine: Option<Engine>,
    picked: Option<Engine>,
    pub engines: Vec<Engine>,
    pub info: Info,
    pub containers: Vec<Container>,
    /// None: not read yet.
    pub images: Option<Vec<Image>>,
    pub volumes: Option<Vec<Volume>>,
    pub networks: Option<Vec<Network>>,
    pub disk: Option<Disk>,
    /// The Compose projects found in the folders that are open, started or not.
    pub projects: Vec<Project>,
    looked: HashMap<Vec<PathBuf>, Instant>,
    /// What all that runs uses together, while all of it is counted.
    pub totals: VecDeque<(f64, u64)>,
    pub measuring: bool,
    pub usage: HashMap<String, Usage>,
    /// Being started, stopped… by id.
    pub busy: HashMap<String, Act>,
    /// Images, volumes and networks being deleted, and what is being cleaned.
    pub going: HashSet<String>,
    pub starting: Option<Starter>,
    /// How the engine used is stopped, when it can be from here; and its name while it's stopping.
    pub stopper: Option<Stopper>,
    pub stopping: Option<String>,
    wanted: HashSet<Want>,
    /// In the last round: what is wanted and wasn't has just come on screen.
    before: HashSet<Want>,
    counted: HashSet<String>,
    /// Rounds nobody wanted anything.
    idle: usize,
    read_at: Option<Instant>,
    /// Docker said something changed.
    news: bool,
    reading: bool,
    counting: bool,
    listening: Option<Listening>,
    _tick: Option<Task<()>>,
    _news: Option<Task<()>>,
}

/// What views tell the window they're in.
pub enum StoreEvent {
    /// A word for the status bar; an error when true.
    Say(String, bool),
}

impl EventEmitter<StoreEvent> for Store {}

struct TheStore(Entity<Store>);
impl Global for TheStore {}

impl Store {
    pub fn global(cx: &mut App) -> Entity<Store> {
        if let Some(s) = cx.try_global::<TheStore>() {
            return s.0.clone();
        }
        let s = cx.new(|_| Store::default());
        cx.set_global(TheStore(s.clone()));
        s
    }

    /// A view that is drawn needs this. `active`: its window is the one in front; what is behind
    /// others keeps what it showed.
    pub fn want(&mut self, what: Want, active: bool, cx: &mut Context<Self>) {
        if !active && self.state != State::Asking {
            return;
        }
        let new = self.wanted.insert(what) && !self.before.contains(&what);
        let missing = match what {
            Want::Containers => self.state == State::Asking,
            Want::Images => self.images.is_none(),
            Want::Volumes => self.volumes.is_none(),
            Want::Networks => self.networks.is_none(),
        };
        self.idle = 0;
        // (Tests give it what it shows.)
        if super::off_stage() {
            return;
        }
        if new && (missing || self.read_at.is_none_or(|t| t.elapsed() > TICK)) {
            self.read(cx);
        }
        self.run(cx);
    }

    /// A container whose use is on screen.
    pub fn want_usage(&mut self, id: &str, active: bool) {
        if active {
            self.counted.insert(id.to_string());
        }
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if self._tick.is_some() {
            return;
        }
        self._tick = Some(cx.spawn(async move |s, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let on = s.update(cx, |s, cx| s.round(cx)).unwrap_or(false);
                if !on {
                    return;
                }
            }
        }));
    }

    /// Every two seconds; false when there's nothing to do any more.
    fn round(&mut self, cx: &mut Context<Self>) -> bool {
        let wanted = !self.wanted.is_empty();
        self.idle = if wanted { 0 } else { self.idle + 1 };
        if self.idle > 3 {
            (self._tick, self.listening, self._news) = (None, None, None);
            return false;
        }
        if wanted {
            if self.news || self.read_at.is_none_or(|t| t.elapsed() > AGAIN) || self.state != State::Up {
                self.read(cx);
            }
            self.count(cx);
            self.listen(cx);
        }
        // They say again what they show, if they still do.
        if !self.reading {
            self.before = std::mem::take(&mut self.wanted);
        }
        cx.notify();
        true
    }

    pub fn pick(&mut self, e: Engine, cx: &mut Context<Self>) {
        let (engines, projects) = (std::mem::take(&mut self.engines), std::mem::take(&mut self.projects));
        let wanted = std::mem::take(&mut self.wanted);
        let tick = self._tick.take();
        *self = Store { picked: Some(e), engines, projects, wanted, _tick: tick, ..Store::default() };
        self.read(cx);
        self.run(cx);
        cx.notify();
    }

    /// Reads what is wanted. `again`: all of it, even the engines there are.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.engines.clear();
        self.looked.clear();
        self.wanted.insert(Want::Containers);
        self.read(cx);
        self.run(cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading || self.stopping.is_some() {
            self.news = true;
            return;
        }
        (self.reading, self.news, self.read_at) = (true, false, Some(Instant::now()));
        let (engine, picked, first) = (self.engine.clone().filter(|_| self.state == State::Up), self.picked.clone(), self.engines.is_empty());
        let has = |w: Want| self.wanted.contains(&w);
        let (images, volumes, networks) = (has(Want::Images) || self.images.is_some(), has(Want::Volumes) || self.volumes.is_some(), has(Want::Networks) || self.networks.is_some());
        cx.spawn(async move |s, cx| {
            let read = cx.background_spawn(async move {
                let (engine, met) = match engine {
                    Some(e) => (e, None),
                    None => {
                        let e = super::choose(picked.as_ref())?;
                        let met = (super::info(&e).ok(), super::stopper(&e));
                        (e, Some(met))
                    }
                };
                let bad = |f: Fail| match f {
                    Fail::NotAllowed => Down::NotAllowed,
                    f => Down::Other(f.say()),
                };
                let all = super::containers(&engine).map_err(bad)?;
                let get = |on: bool| on.then_some(&engine);
                Ok((all, get(images).map(super::images), get(volumes).map(super::volumes), get(networks).map(super::networks), met, engine.clone()))
            });
            let read: Result<_, Down> = read.await;
            let engines = if first { cx.background_spawn(async { super::engine::engines() }).await } else { Vec::new() };
            s.update(cx, |s, cx| {
                s.reading = false;
                // Being stopped: what it said meanwhile doesn't matter.
                if s.stopping.is_some() {
                    return;
                }
                if first {
                    s.engines = engines;
                }
                match read {
                    Ok((all, images, volumes, networks, met, engine)) => {
                        s.usage.retain(|id, _| all.iter().any(|c| c.id == *id && c.on()));
                        (s.state, s.containers, s.engine, s.starting) = (State::Up, all, Some(engine), None);
                        if let Some((info, stopper)) = met {
                            s.info = info.unwrap_or_default();
                            s.stopper = stopper;
                        }
                        // (One that couldn't be read this time stays as it was.)
                        s.images = images.and_then(Result::ok).or(s.images.take());
                        s.volumes = volumes.and_then(Result::ok).or(s.volumes.take());
                        s.networks = networks.and_then(Result::ok).or(s.networks.take());
                    }
                    Err(d) => {
                        // It answered a moment ago: looked for again before saying it's off.
                        if s.state == State::Up && matches!(d, Down::Other(_)) {
                            (s.state, s.news) = (State::Asking, true);
                            s.wanted.insert(Want::Containers);
                            return s.read(cx);
                        }
                        (s.state, s.listening) = (State::Down(d), None);
                        s.usage.clear();
                    }
                }
                if s.news {
                    s.read(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Counts what the containers on screen use.
    fn count(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = std::mem::take(&mut self.counted).into_iter().filter(|id| self.containers.iter().any(|c| c.id == *id && c.run == super::Run::Running)).collect();
        let Some(engine) = self.engine.clone().filter(|_| !self.counting && !ids.is_empty()) else { return };
        self.counting = true;
        let all = self.containers.iter().filter(|c| c.run == super::Run::Running).all(|c| ids.contains(&c.id));
        cx.spawn(async move |s, cx| {
            let counts = cx
                .background_spawn(async move {
                    // A few at a time: each is a question of its own.
                    let per = ids.len().div_ceil(6).max(1);
                    std::thread::scope(|t| {
                        let all: Vec<_> = ids.chunks(per).map(|some| t.spawn(|| some.iter().filter_map(|id| Some((id.clone(), super::count(&engine, id).ok()?, Instant::now()))).collect::<Vec<_>>())).collect();
                        all.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect::<Vec<_>>()
                    })
                })
                .await;
            s.update(cx, |s, cx| {
                s.counting = false;
                for (id, c, at) in counts {
                    s.usage.entry(id).or_default().add(c, at);
                }
                if all && s.usage.values().any(|u| !u.points.is_empty()) {
                    s.totals.push_back(s.total());
                    while s.totals.len() > KEPT {
                        s.totals.pop_front();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Hears what happens in the engine: it's read again at once when something does.
    fn listen(&mut self, cx: &mut Context<Self>) {
        if self.listening.is_some() || self.state != State::Up {
            return;
        }
        let Some(engine) = self.engine.clone() else { return };
        let stop = Arc::new(AtomicBool::new(false));
        self.listening = Some(Listening(stop.clone()));
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        std::thread::spawn(move || {
            let path = format!("/events?filters={}", super::engine::enc(r#"{"type":["container","image","volume","network"]}"#));
            let Ok(mut answer) = engine.ask("GET", &path, None, Duration::from_secs(20)) else { return };
            // (Where reading can't be told to give up, this couldn't be stopped: read every so often instead.)
            if !answer.patience(Duration::from_secs(1)) {
                return;
            }
            let mut b = [0u8; 4096];
            while !stop.load(Ordering::Relaxed) {
                match answer.raw(&mut b) {
                    Ok(0) => return,
                    Ok(_) => {
                        if tx.unbounded_send(()).is_err() {
                            return;
                        }
                    }
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {}
                    Err(_) => return,
                }
            }
        });
        self._news = Some(cx.spawn(async move |s, cx| {
            use futures::StreamExt as _;
            while rx.next().await.is_some() {
                // What follows at once belongs to it: a project's containers start together.
                cx.background_executor().timer(Duration::from_millis(250)).await;
                while rx.try_recv().is_ok() {}
                if s.update(cx, |s, cx| s.read(cx)).is_err() {
                    return;
                }
            }
        }));
    }

    // ------------------------------------------------------------ doing

    fn say(&self, what: String, err: bool, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::Say(what, err));
    }

    pub fn act(&mut self, what: Act, ids: Vec<String>, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        for id in &ids {
            self.busy.insert(id.clone(), what);
        }
        cx.notify();
        cx.spawn(async move |s, cx| {
            let of = ids.clone();
            let how = cx.background_spawn(async move { super::act(&engine, what, &of) }).await;
            s.update(cx, |s, cx| {
                for id in &ids {
                    s.busy.remove(id);
                }
                if let Err(e) = how {
                    s.say(e.say(), true, cx);
                }
                s.wanted.insert(Want::Containers);
                s.read(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Something that takes a while, shown as going until it's done.
    pub fn work<T: Send + 'static>(&mut self, key: String, f: impl FnOnce(&Engine) -> Result<T, Fail> + Send + 'static, done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        self.going.insert(key.clone());
        cx.notify();
        cx.spawn(async move |s, cx| {
            let how = cx.background_spawn(async move { f(&engine) }).await;
            s.update(cx, |s, cx| {
                s.going.remove(&key);
                match how {
                    Ok(v) => done(s, v, cx),
                    Err(e) => s.say(e.say(), true, cx),
                }
                s.read(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn remove_images(&mut self, all: Vec<Image>, cx: &mut Context<Self>) {
        for i in all {
            self.work(i.id.clone(), move |e| super::remove_image(e, &i), |_, _, _| {}, cx);
        }
    }

    pub fn remove_volume(&mut self, name: String, cx: &mut Context<Self>) {
        self.work(name.clone(), move |e| super::remove_volume(e, &name), |_, _, _| {}, cx);
    }

    pub fn remove_network(&mut self, id: String, cx: &mut Context<Self>) {
        self.work(id.clone(), move |e| super::remove_network(e, &id), |_, _, _| {}, cx);
    }

    pub fn run_image(&mut self, new: NewContainer, done: impl FnOnce(&mut Self, String, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        self.work("run".into(), move |e| super::run_image(e, &new), done, cx);
    }

    /// How much everything takes: slow, only when it's asked for.
    pub fn measure(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone().filter(|_| !self.measuring) else { return };
        self.measuring = true;
        cx.notify();
        cx.spawn(async move |s, cx| {
            let d = cx.background_spawn(async move { super::disk(&engine) }).await;
            s.update(cx, |s, cx| {
                s.measuring = false;
                match d {
                    Ok(d) => s.disk = Some(d),
                    Err(e) => s.say(e.say(), true, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// What nothing uses: stopped containers, and images, volumes and networks without one.
    pub fn unused(&self) -> Rubbish {
        let all = &self.containers;
        Rubbish {
            containers: all.iter().filter(|c| c.run == super::Run::Stopped).cloned().collect(),
            images: self.images.iter().flatten().filter(|i| i.used_by(all).is_empty()).cloned().collect(),
            volumes: self.volumes.iter().flatten().filter(|v| v.used_by(all).is_empty()).cloned().collect(),
            networks: self.networks.iter().flatten().filter(|n| !n.built_in() && n.used_by(all).is_empty()).cloned().collect(),
            cache: true,
        }
    }

    /// Takes these away, then measures again.
    pub fn clean(&mut self, what: Rubbish, cx: &mut Context<Self>) {
        let had = self.disk.as_ref().map(Disk::total);
        self.work(
            "clean".into(),
            move |e| {
                let kept = super::clean(e, &what)?;
                Ok((kept, super::disk(e).ok()))
            },
            move |s, (kept, disk), cx| {
                let free = had.zip(disk.as_ref()).map_or(0, |(had, d)| had.saturating_sub(d.total()));
                if disk.is_some() {
                    s.disk = disk;
                }
                let some = if kept > 0 { format!("; {kept} stayed, in use again") } else { String::new() };
                s.say(if free > 0 { format!("Cleaned up: {} free again{some}", super::size(free)) } else { format!("Cleaned up{some}") }, false, cx);
            },
            cx,
        );
    }

    /// Looks for Compose projects in these folders, not more than twice a minute.
    pub fn look_for(&mut self, roots: &[PathBuf], cx: &mut Context<Self>) {
        if self.looked.get(roots).is_some_and(|t| t.elapsed() < Duration::from_secs(30)) || roots.is_empty() || super::off_stage() {
            return;
        }
        self.looked.insert(roots.to_vec(), Instant::now());
        let roots = roots.to_vec();
        cx.spawn(async move |s, cx| {
            let of = roots.clone();
            let found = cx.background_spawn(async move { super::compose::find(&of) }).await;
            s.update(cx, |s, cx| {
                s.projects.retain(|p| !roots.iter().any(|r| p.folder.as_ref().is_some_and(|f| f.starts_with(r))));
                for p in found {
                    if !s.projects.iter().any(|o| o.name == p.name) {
                        s.projects.push(p);
                    }
                }
                s.projects.sort_by(|a, b| a.name.cmp(&b.name));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The projects found that have no container.
    pub fn not_started(&self, words: &[String]) -> Vec<Project> {
        self.projects.iter().filter(|p| !self.containers.iter().any(|c| c.project.as_ref() == Some(&p.name)) && words.iter().all(|w| p.name.to_lowercase().contains(w))).cloned().collect()
    }

    pub fn start_engine(&mut self, with: Starter, cx: &mut Context<Self>) {
        self.starting = Some(with.clone());
        cx.notify();
        cx.spawn(async move |s, cx| {
            let w = with.clone();
            let how = cx.background_spawn(async move { w.start() }).await;
            s.update(cx, |s, cx| {
                if let Err(e) = how {
                    s.starting = None;
                    s.say(format!("{} didn't start: {e}", with.name()), true, cx);
                }
                // (An app goes on starting after it's opened: asked until it answers.)
                s.refresh(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Stops the engine used, and with it all that runs in it.
    pub fn stop_engine(&mut self, cx: &mut Context<Self>) {
        let Some(with) = self.stopper.clone().filter(|_| self.stopping.is_none()) else { return };
        self.stopping = Some(with.name.clone());
        self.listening = None;
        let engine = self.engine.clone();
        cx.notify();
        cx.spawn(async move |s, cx| {
            let w = with.clone();
            let how = cx.background_spawn(async move { w.stop(engine.as_ref()) }).await;
            s.update(cx, |s, cx| {
                s.stopping = None;
                match how {
                    Ok(()) => {
                        // What it had is gone with it.
                        (s.state, s.engine, s.stopper) = (State::Asking, None, None);
                        (s.images, s.volumes, s.networks, s.disk) = (None, None, None, None);
                        s.containers.clear();
                        s.usage.clear();
                        s.totals.clear();
                        s.say(format!("{} is stopped", with.name), false, cx);
                    }
                    Err(e) => s.say(format!("{} didn't stop: {e}", with.name), true, cx),
                }
                if !super::off_stage() {
                    s.refresh(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------ asking

    pub fn one(&self, name: &str) -> Option<&Container> {
        self.containers.iter().find(|c| c.name == name)
    }

    pub fn of_project(&self, project: &str) -> Vec<Container> {
        self.containers.iter().filter(|c| c.project.as_deref() == Some(project)).cloned().collect()
    }

    /// What all the counted containers use together: percent of a core, bytes.
    pub fn total(&self) -> (f64, u64) {
        self.containers.iter().filter_map(|c| self.usage.get(&c.id)?.now()).fold((0., 0), |t, p| (t.0 + p.cpu, t.1 + p.memory))
    }
}

#[cfg(test)]
impl Store {
    /// Shows these, without an engine.
    pub fn show(&mut self, containers: Result<Vec<Container>, Down>, cx: &mut Context<Self>) {
        match containers {
            Ok(c) => (self.state, self.containers) = (State::Up, c),
            Err(d) => self.state = State::Down(d),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    // (Not all of it: gpui has a `test` of its own.)
    use super::{KEPT, Usage};
    use std::time::{Duration, Instant};

    #[test]
    fn how_busy_it_is_comes_from_two_counts() {
        let count = |cpu: u64, system: u64, rx: u64| super::super::read_count(&serde_json::json!({
            "cpu_stats": {"cpu_usage": {"total_usage": cpu}, "system_cpu_usage": system, "online_cpus": 4},
            "memory_stats": {"usage": 300, "limit": 1000, "stats": {"inactive_file": 100}},
            "networks": {"eth0": {"rx_bytes": rx, "tx_bytes": 0}, "eth1": {"rx_bytes": 5, "tx_bytes": 1}},
            "blkio_stats": {"io_service_bytes_recursive": [{"op": "read", "value": 7}, {"op": "Write", "value": 9}]}
        }));
        let mut u = Usage::default();
        let t = Instant::now();
        u.add(count(1_000, 10_000, 100), t);
        assert_eq!(u.now(), None, "one count isn't enough");
        u.add(count(2_000, 14_000, 300), t + Duration::from_secs(2));
        let p = u.now().unwrap();
        assert_eq!((p.cpu, p.memory, p.received), (100., 200, 100.), "a quarter of four cores is one core");
        for i in 0..400 {
            u.add(count(2_000, 14_000 + i, 300), t + Duration::from_secs(4 + i));
        }
        assert_eq!(u.points.len(), KEPT);
    }
}
