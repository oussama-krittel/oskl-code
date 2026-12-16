//! The API sidebar: the environment, the collections (folders of saved requests), and the
//! requests sent last.

use crate::api::{self, Collection, Environment, Folder};
use crate::api_view::{ApiOpen, ApiRequest};
use crate::request::Request;
use crate::list_keys;
use crate::theme;
use crate::ui::{self, px};
use gpui::prelude::*;
use gpui::{AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton, MouseDownEvent, Pixels, Point, SharedString, UniformListScrollHandle, Window, div, uniform_list};
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

/// What the name box in the tree names.
#[derive(Clone, PartialEq)]
enum NameFor {
    NewCollection,
    /// A new collection in a folder picked for it.
    NewCollectionIn(PathBuf),
    /// A new collection fetched from a URL (asked next, with what's sent to fetch it).
    NewRemote,
    /// A new folder in this collection, inside `parent` (a folder, or the collection).
    NewFolder { ci: usize, parent: String },
    Rename { ci: usize, what: Target },
}

#[derive(Clone, PartialEq)]
enum Target {
    Coll,
    Folder(String),
    Req(String),
}

struct Naming {
    what: NameFor,
    input: Entity<crate::editor::Editor>,
    _subs: Vec<gpui::Subscription>,
}

#[derive(Clone)]
enum RowKind {
    /// The name box of something new.
    Naming,
    Coll(usize),
    Folder(usize, String),
    Req(usize, api::Item),
    Info(String),
}

#[derive(Clone)]
struct Row {
    depth: usize,
    kind: RowKind,
    key: String,
}

type Act = Rc<dyn Fn(&mut ApiPanel, &mut Window, &mut Context<ApiPanel>)>;

pub struct ApiPanel {
    focus: FocusHandle,
    roots: Vec<PathBuf>,
    colls: Vec<Collection>,
    /// The requests sent last, newest first.
    history: Vec<api::Visit>,
    /// Recent shows all of `history`, not the last few.
    recent_all: bool,
    envs: Vec<Environment>,
    active_env: Option<String>,
    /// Open collections and folders, by id.
    open: HashSet<String>,
    rows: Vec<Row>,
    selected: Option<String>,
    scroll: UniformListScrollHandle,
    filter: Entity<crate::editor::Editor>,
    menu: Option<ui::PopMenu<ApiPanel>>,
    status: Option<String>,
    /// A collection being fetched from its URL: its id, and how much is done when known.
    refreshing: Option<(String, Option<f32>)>,
    /// Naming a new collection or folder, or renaming one (a box in the tree).
    naming: Option<Naming>,
    /// Running mock servers, by collection id.
    mocks: Vec<(String, api::mock::MockServer)>,
    /// Hits seen at the last look (the panel redraws when there are more).
    mock_seen: usize,
}

/// A request's entry, dragged to another folder.
#[derive(Clone)]
pub struct DraggedRequest {
    coll: String,
    id: String,
    label: String,
}

/// A folder's entry, dragged to another place among its neighbours.
#[derive(Clone)]
pub struct DraggedFolder {
    coll: String,
    id: String,
    label: String,
}

impl EventEmitter<Request> for ApiPanel {}

fn open_req(o: ApiOpen) -> Request {
    Request::Api(ApiRequest::Open(o))
}

impl ApiPanel {
    pub fn new(roots: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            let mut e = crate::editor::Editor::new(crate::editor::EditorMode::SingleLine, cx);
            e.placeholder = "Filter".into();
            e
        });
        cx.subscribe(&filter, |p: &mut ApiPanel, _, ev: &crate::editor::EditorEvent, cx| {
            if matches!(ev, crate::editor::EditorEvent::Changed) {
                p.rebuild(cx);
                cx.notify();
            }
        })
        .detach();
        let mut p = ApiPanel {
            focus: cx.focus_handle(),
            roots,
            colls: Vec::new(),
            history: Vec::new(),
            recent_all: false,
            envs: Vec::new(),
            active_env: None,
            open: HashSet::new(),
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            filter,
            menu: None,
            status: None,
            refreshing: None,
            naming: None,
            mocks: Vec::new(),
            mock_seen: 0,
        };
        p.reload(cx);
        p.watch_disk(cx);
        p
    }

    /// Collections are files: a git pull or an edit in the code editor changes them under the
    /// panel, so what's on disk is looked at now and then, and the panel reads it again when
    /// it changed (the check is cheap, and runs off the main thread).
    fn watch_disk(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut last: Option<u64> = None;
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                let Ok(roots) = this.update(cx, |p, _| p.roots.clone()) else { break };
                let now = cx.background_executor().spawn(async move { api::fingerprint(&roots) }).await;
                if last.is_some_and(|l| l != now) && this.update(cx, |p, cx| p.reload(cx)).is_err() {
                    break;
                }
                last = Some(now);
            }
        })
        .detach();
    }

    pub fn envs(&self) -> &[Environment] {
        &self.envs
    }

    pub fn history(&self) -> &[api::Visit] {
        &self.history
    }

    /// Every saved request: its collection's id, where it is ("Shop / Orders"), and itself.
    pub fn requests(&self) -> Vec<(String, String, api::Item)> {
        fn walk(coll: &str, f: &Folder, place: &str, out: &mut Vec<(String, String, api::Item)>) {
            out.extend(f.requests.iter().map(|r| (coll.to_string(), place.to_string(), r.clone())));
            for s in &f.folders {
                walk(coll, s, &format!("{place} / {}", s.name), out);
            }
        }
        let mut out = Vec::new();
        for c in &self.colls {
            walk(&c.id, &c.root, c.name(), &mut out);
        }
        out
    }

    pub fn focus_target(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn set_roots(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        if roots != self.roots {
            self.roots = roots;
            self.reload(cx);
        }
    }

    fn project(&self) -> Option<PathBuf> {
        self.roots.first().cloned()
    }

    /// Reads collections, environments and history again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.colls = api::collections(&self.roots);
        // Collections just made into Bruno folders: said once.
        let said = api::take_notices();
        if !said.is_empty() {
            self.status = Some(said.join("\n"));
        }
        self.envs = api::environments(&self.roots);
        self.active_env = api::active_env(self.project().as_deref());
        self.history = api::history();
        self.rebuild(cx);
        cx.notify();
    }

    fn rebuild(&mut self, cx: &App) {
        let q = self.filter.read(cx).text().to_lowercase();
        let mut rows = Vec::new();
        fn matches(f: &Folder, q: &str) -> bool {
            f.name.to_lowercase().contains(q) || f.requests.iter().any(|r| r.name.to_lowercase().contains(q) || r.method.to_lowercase() == q) || f.folders.iter().any(|s| matches(s, q))
        }
        // `np`: the folder a new folder is being named in (its box goes first inside it).
        fn walk(ci: usize, f: &Folder, depth: usize, open: &HashSet<String>, q: &str, np: Option<&str>, rows: &mut Vec<Row>) {
            for sub in &f.folders {
                if !q.is_empty() && !matches(sub, q) {
                    continue;
                }
                rows.push(Row { depth, kind: RowKind::Folder(ci, sub.id.clone()), key: sub.id.clone() });
                if np == Some(sub.id.as_str()) {
                    rows.push(Row { depth: depth + 1, kind: RowKind::Naming, key: "naming".into() });
                }
                if open.contains(&sub.id) || !q.is_empty() {
                    walk(ci, sub, depth + 1, open, q, np, rows);
                }
            }
            for r in &f.requests {
                if !q.is_empty() && !(r.name.to_lowercase().contains(q) || r.method.to_lowercase() == q) && !f.name.to_lowercase().contains(q) {
                    continue;
                }
                rows.push(Row { depth, kind: RowKind::Req(ci, r.clone()), key: r.id.clone() });
            }
        }
        if self.naming.as_ref().is_some_and(|n| matches!(n.what, NameFor::NewCollection | NameFor::NewCollectionIn(_) | NameFor::NewRemote)) {
            rows.push(Row { depth: 0, kind: RowKind::Naming, key: "naming".into() });
        }
        let new_in: Option<(usize, String)> = match self.naming.as_ref().map(|n| &n.what) {
            Some(NameFor::NewFolder { ci, parent }) => Some((*ci, parent.clone())),
            _ => None,
        };
        for (ci, c) in self.colls.iter().enumerate() {
            if !q.is_empty() && !matches(&c.root, &q) {
                continue;
            }
            rows.push(Row { depth: 0, kind: RowKind::Coll(ci), key: c.id.clone() });
            let np = new_in.as_ref().filter(|(i, _)| *i == ci).map(|(_, p)| p.as_str());
            if np == Some(c.id.as_str()) {
                rows.push(Row { depth: 1, kind: RowKind::Naming, key: "naming".into() });
            }
            if self.open.contains(&c.id) || !q.is_empty() {
                walk(ci, &c.root, 1, &self.open, &q, np, &mut rows);
                if c.root.count() == 0 && q.is_empty() && np.is_none() {
                    rows.push(Row { depth: 1, kind: RowKind::Info("No requests yet".into()), key: format!("empty:{}", c.id) });
                }
            }
        }
        self.rows = rows;
    }

    /// A new collection: its name is typed in the tree (Enter keeps it, Esc drops it).
    pub fn new_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_naming(NameFor::NewCollection, "", window, cx);
    }

    /// Named, then its settings open at Remote for the URL (and headers, cookies) to fetch.
    fn new_remote_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_naming(NameFor::NewRemote, "", window, cx);
    }

    /// Fetches a collection's file again from its URL (off the main thread) and brings its
    /// requests in.
    fn refresh_remote(&mut self, cid: String, cx: &mut Context<Self>) {
        if self.refreshing.is_some() {
            return;
        }
        let Some(c) = self.colls.iter().find(|c| c.id == cid).cloned() else { return };
        let Some(r) = api::remote::remote_of(&c) else { return };
        let name = c.name().to_string();
        self.status = Some(format!("{name}: connecting…"));
        self.refreshing = Some((cid, None));
        cx.notify();
        let n2 = name.clone();
        crate::api_view::run_refresh(
            c,
            r,
            self.roots.clone(),
            cx,
            move |p, (text, part), _| {
                p.status = Some(format!("{name}: {}", text.to_lowercase()));
                if let Some(r) = &mut p.refreshing {
                    r.1 = part;
                }
            },
            move |p, out, cx| {
                p.refreshing = None;
                p.status = Some(match out {
                    Ok((o, _)) => format!("{n2}: fetched, {o}."),
                    Err(e) => format!("{n2}: {e}"),
                });
                p.reload(cx);
                cx.emit(Request::Api(ApiRequest::Changed));
            },
        );
    }

    /// A folder is picked, then the collection is named: it's made inside that folder.
    fn new_collection_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Some(dir) = rx.await.ok().and_then(|r| r.ok()).flatten().and_then(|v| v.into_iter().next()) else { return };
            this.update_in(cx, |p, window, cx| p.start_naming(NameFor::NewCollectionIn(dir), "", window, cx)).ok();
        })
        .detach();
    }

    /// Opens a collection folder: one made here, by Bruno, or by someone else in a repository.
    pub fn open_collection(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Open Collection".into()) });
        let project = self.project();
        cx.spawn(async move |this, cx| {
            let Some(paths) = rx.await.ok().and_then(|r| r.ok()).flatten() else { return };
            let said: Vec<String> = paths
                .iter()
                .map(|p| match api::open_collection(p, project.clone()) {
                    Ok(c) => format!("Opened {} ({} requests)", c.name(), c.root.count()),
                    Err(e) => e,
                })
                .collect();
            this.update(cx, |p, cx| {
                p.status = Some(said.join("\n"));
                p.reload(cx);
                cx.emit(Request::Api(ApiRequest::Changed));
            })
            .ok();
        })
        .detach();
    }

    fn new_folder(&mut self, ci: usize, parent: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open.insert(parent.to_string());
        self.start_naming(NameFor::NewFolder { ci, parent: parent.to_string() }, "", window, cx);
    }

    fn rename(&mut self, ci: usize, what: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.colls.get(ci) else { return };
        let now = match &what {
            Target::Coll => c.name().to_string(),
            Target::Folder(f) => c.root.find(f).map(|f| f.name.clone()).unwrap_or_default(),
            Target::Req(r) => find_item(&c.root, r).map(|i| i.name.clone()).unwrap_or_default(),
        };
        self.start_naming(NameFor::Rename { ci, what }, &now, window, cx);
    }

    fn start_naming(&mut self, what: NameFor, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            let mut e = crate::editor::Editor::new(crate::editor::EditorMode::SingleLine, cx);
            e.placeholder = match &what {
                NameFor::NewCollection | NameFor::NewCollectionIn(_) | NameFor::NewRemote => "Collection name",
                NameFor::NewFolder { .. } => "Folder name",
                NameFor::Rename { .. } => "Name",
            }
            .into();
            e.set_text(text, cx);
            e.select_range(0..text.chars().count(), cx);
            e
        });
        let subs = vec![
            cx.subscribe_in(&input, window, |p: &mut ApiPanel, _, ev: &crate::editor::EditorEvent, window, cx| match ev {
                crate::editor::EditorEvent::Submit => p.commit_naming(window, cx),
                crate::editor::EditorEvent::Cancel => p.cancel_naming(window, cx),
                _ => {}
            }),
            // Clicking elsewhere keeps what was typed, like the file tree.
            cx.on_blur(&input.focus_handle(cx), window, |p, window, cx| {
                if p.naming.is_some() {
                    p.commit_naming(window, cx);
                }
            }),
        ];
        self.naming = Some(Naming { what, input: input.clone(), _subs: subs });
        self.rebuild(cx);
        if let Some(ix) = self.rows.iter().position(|r| matches!(r.kind, RowKind::Naming) || self.renaming(&r.key)) {
            self.scroll.scroll_to_item(ix, gpui::ScrollStrategy::Center);
        }
        window.focus(&input.read(cx).focus_target(cx), cx);
        // Again once it's on screen: focus given to something not drawn yet can be lost.
        let again = input.clone();
        cx.on_next_frame(window, move |p, window, cx| {
            if p.naming.as_ref().is_some_and(|n| n.input == again) {
                window.focus(&again.read(cx).focus_target(cx), cx);
            }
        });
        cx.notify();
    }

    /// Whether the row with this key is being renamed.
    fn renaming(&self, key: &str) -> bool {
        match self.naming.as_ref().map(|n| &n.what) {
            Some(NameFor::Rename { ci, what }) => match what {
                Target::Coll => self.colls.get(*ci).is_some_and(|c| c.id == key),
                Target::Folder(f) | Target::Req(f) => f == key,
            },
            _ => false,
        }
    }

    fn cancel_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.naming = None;
        self.rebuild(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn commit_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.naming.take() else { return };
        let name = n.input.read(cx).text().trim().to_string();
        window.focus(&self.focus, cx);
        if name.is_empty() {
            self.rebuild(cx);
            return cx.notify();
        }
        let result = match n.what {
            NameFor::NewCollection | NameFor::NewCollectionIn(_) | NameFor::NewRemote => {
                let parent = match &n.what {
                    NameFor::NewCollectionIn(p) => Some(p.clone()),
                    _ => None,
                };
                let remote = matches!(n.what, NameFor::NewRemote);
                api::new_collection(&name, parent.as_deref(), self.project()).map(|c| {
                    self.open.insert(c.id.clone());
                    self.selected = Some(c.id.clone());
                    if remote {
                        cx.emit(open_req(ApiOpen::Remote { coll: c.id.clone() }));
                    }
                })
            }
            NameFor::NewFolder { ci, parent } => match self.colls.get_mut(ci) {
                Some(c) => {
                    let f = Folder { name, auth: api::Auth::Inherit, ..Default::default() };
                    self.selected = Some(f.id.clone());
                    c.root.folder_or_self(Some(&parent)).folders.push(f);
                    api::save_collection(c)
                }
                None => Ok(()),
            },
            NameFor::Rename { ci, what } => match self.colls.get_mut(ci) {
                Some(c) => match what {
                    Target::Coll => {
                        c.root.name = name;
                        api::save_collection(c)
                    }
                    Target::Folder(f) => {
                        if let Some(f) = c.root.find_mut(&f) {
                            f.name = name;
                        }
                        api::save_collection(c)
                    }
                    Target::Req(id) => match api::load_request(c, &id) {
                        Some(mut r) => {
                            r.name = name;
                            api::save_request(c, &r, None)
                        }
                        None => Ok(()),
                    },
                },
                None => Ok(()),
            },
        };
        if let Err(e) = result {
            self.status = Some(e);
        }
        self.reload(cx);
        cx.emit(Request::Api(ApiRequest::Changed));
    }

    fn new_request(&mut self, coll: Option<String>, folder: Option<String>, cx: &mut Context<Self>) {
        if let Some(f) = &folder {
            self.open.insert(f.clone());
        }
        if let Some(c) = &coll {
            self.open.insert(c.clone());
        }
        cx.emit(open_req(ApiOpen::New { coll, folder, req: None }));
    }

    fn ask(&mut self, title: String, detail: &str, button: &str, then: impl Fn(&mut ApiPanel, &mut Context<ApiPanel>) + 'static, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let then = Rc::new(then);
        cx.emit(Request::Ask(crate::dialog::Ask {
            title,
            detail: detail.into(),
            buttons: vec![button.into()],
            danger: true,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |_, _, cx: &mut App| {
                if let Some(p) = weak.upgrade() {
                    let then = then.clone();
                    p.update(cx, |p, cx| then(p, cx));
                }
            }),
        }));
    }

    /// Takes the collection off the list; its folder and files stay.
    fn close_collection(&mut self, ci: usize, cx: &mut Context<Self>) {
        let Some(c) = self.colls.get(ci).cloned() else { return };
        api::close_collection(&c);
        self.status = Some(format!("Closed {}. Its folder is untouched: Open Collection… brings it back.", c.name()));
        self.reload(cx);
        cx.emit(Request::Api(ApiRequest::Changed));
    }

    fn reveal(&mut self, ci: usize, cx: &mut Context<Self>) {
        if let Some(dir) = self.colls.get(ci).and_then(api::store::coll_dir) {
            cx.reveal_path(&dir);
        }
    }

    fn delete_collection(&mut self, ci: usize, cx: &mut Context<Self>) {
        let Some(c) = self.colls.get(ci).cloned() else { return };
        let dir = api::store::coll_dir(&c).map(|d| d.display().to_string()).unwrap_or_default();
        self.ask(
            format!("Delete the collection “{}”?", c.name()),
            &format!("The folder {dir} and its {} requests are deleted from disk (moved to the Trash). To keep the files, use Close collection instead.", c.root.count()),
            "Delete",
            move |p, cx| {
                api::delete_collection(&c).ok();
                p.reload(cx);
                cx.emit(Request::Api(ApiRequest::Changed));
            },
            cx,
        );
    }

    fn delete_folder(&mut self, ci: usize, fid: String, cx: &mut Context<Self>) {
        let Some(c) = self.colls.get(ci).cloned() else { return };
        let Some(f) = c.root.find(&fid).cloned() else { return };
        self.ask(
            format!("Delete the folder “{}”?", f.name),
            &format!("Its {} requests are deleted too.", f.count()),
            "Delete",
            move |p, cx| {
                let mut c = c.clone();
                api::delete_folder(&mut c, &fid).ok();
                p.reload(cx);
                cx.emit(Request::Api(ApiRequest::Changed));
            },
            cx,
        );
    }

    fn delete_request(&mut self, ci: usize, item: api::Item, cx: &mut Context<Self>) {
        let Some(c) = self.colls.get(ci).cloned() else { return };
        self.ask(
            format!("Delete the request “{}”?", item.name),
            "",
            "Delete",
            move |p, cx| {
                let mut c = c.clone();
                api::delete_request(&mut c, &item.id).ok();
                p.reload(cx);
                cx.emit(Request::Api(ApiRequest::Changed));
            },
            cx,
        );
    }

    /// The request as a cURL command on the clipboard, with the active environment's values.
    fn copy_curl(&mut self, ci: usize, id: &str, cx: &mut Context<Self>) {
        let Some(c) = self.colls.get(ci) else { return };
        let Some(r) = api::load_request(c, id) else { return };
        let env = self.active_env.as_ref().and_then(|a| self.envs.iter().find(|e| &e.id == a && !e.global));
        let global = self.envs.iter().find(|e| e.global);
        cx.write_to_clipboard(ClipboardItem::new_string(api::codegen::code_for("cURL", &r, Some(c), env, global)));
        self.status = Some("Copied as cURL.".into());
        cx.notify();
    }

    fn duplicate(&mut self, ci: usize, id: &str, cx: &mut Context<Self>) {
        if let Some(c) = self.colls.get_mut(ci)
            && let Ok(r) = api::duplicate_request(c, id)
        {
            let cid = c.id.clone();
            self.reload(cx);
            cx.emit(open_req(ApiOpen::Request { coll: cid, id: r.id }));
        }
    }

    fn move_to(&mut self, coll: &str, id: &str, folder: &str, cx: &mut Context<Self>) {
        let Some(c) = self.colls.iter_mut().find(|c| c.id == coll) else { return };
        if c.root.find(folder).is_some_and(|f| f.requests.iter().any(|r| r.id == id)) {
            return;
        }
        api::move_request(c, id, folder).ok();
        self.open.insert(folder.to_string());
        self.reload(cx);
    }

    /// A request dropped on another request: it takes its place (in its folder, moving there first).
    fn drop_on_request(&mut self, coll: &str, id: &str, target: &str, cx: &mut Context<Self>) {
        let Some(c) = self.colls.iter_mut().find(|c| c.id == coll) else { return };
        let Some(folder) = c.root.chain_to(target).last().map(|f| f.id.clone()) else { return };
        if id == target {
            return;
        }
        let result = (|| {
            if !c.root.find(&folder).is_some_and(|f| f.requests.iter().any(|r| r.id == id)) {
                api::move_request(c, id, &folder)?;
            }
            c.root.reorder(id, target);
            api::save_order(c, &folder)
        })();
        if let Err(e) = result {
            self.status = Some(e);
        }
        self.reload(cx);
        cx.emit(Request::Api(ApiRequest::Changed));
    }

    /// A folder dropped on another folder of the same parent: it takes its place.
    fn drop_on_folder(&mut self, coll: &str, id: &str, target: &str, cx: &mut Context<Self>) {
        let Some(c) = self.colls.iter_mut().find(|c| c.id == coll) else { return };
        if id == target {
            return;
        }
        if !c.root.reorder(id, target) {
            self.status = Some("Folders can be moved among the folders next to them.".into());
            return cx.notify();
        }
        if let Err(e) = api::save_collection(c) {
            self.status = Some(e);
        }
        self.reload(cx);
        cx.emit(Request::Api(ApiRequest::Changed));
    }

    fn export(&mut self, ci: usize, openapi: bool, cx: &mut Context<Self>) {
        let Some(c) = self.colls.get(ci).cloned() else { return };
        let name = format!("{}.{}", c.name().replace(['/', ':'], "_"), if openapi { "openapi.json" } else { "postman_collection.json" });
        let dir = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default();
        let ask = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Some(target) = ask.await.ok().and_then(|r| r.ok()).flatten() else { return };
            let v = if openapi { api::import::to_openapi(&c) } else { api::import::to_postman(&c) };
            let r = std::fs::write(&target, serde_json::to_vec_pretty(&v).unwrap_or_default());
            this.update(cx, |p, cx| {
                p.status = Some(match r {
                    Ok(()) => format!("Exported to {}", target.display()),
                    Err(e) => e.to_string(),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Documentation of a collection or one of its folders, written as Markdown or HTML where asked.
    pub fn export_docs(&mut self, coll: &str, folder: &str, html: bool, cx: &mut Context<Self>) {
        let Some(c) = self.colls.iter().find(|c| c.id == coll).cloned() else { return };
        let Some(node) = api::docs::collect(&c, folder) else { return };
        let name = format!("{}.{}", node.name.replace(['/', ':'], "_"), if html { "html" } else { "md" });
        let dir = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default();
        let ask = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Some(target) = ask.await.ok().and_then(|r| r.ok()).flatten() else { return };
            let text = if html { api::docs::html(&node) } else { api::docs::markdown(&node) };
            let r = std::fs::write(&target, text);
            this.update(cx, |p, cx| {
                p.status = Some(match r {
                    Ok(()) => format!("Documentation written to {} (secrets are left out)", target.display()),
                    Err(e) => e.to_string(),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A collection's own folder id (what its docs are written from).
    pub fn collection_root(&self, coll: &str) -> String {
        self.colls.iter().find(|c| c.id == coll).map(|c| c.root.id.clone()).unwrap_or_default()
    }

    /// Collections as (id, name, has a mock server running), for the palette.
    pub fn collection_list(&self) -> Vec<(String, String, bool)> {
        self.colls.iter().map(|c| (c.id.clone(), c.name().to_string(), self.mocks.iter().any(|m| m.0 == c.id))).collect()
    }

    /// Serves the collection's saved examples on a local port.
    pub fn start_mock(&mut self, coll: &str, cx: &mut Context<Self>) {
        let Some(c) = self.colls.iter().find(|c| c.id == coll).cloned() else { return };
        if self.mocks.iter().any(|m| m.0 == coll) {
            return;
        }
        let requests: Vec<api::Request> = c.root.all_requests().iter().filter_map(|id| api::load_request(&c, id)).collect();
        self.status = Some(match api::mock::MockServer::start(&requests) {
            Ok(m) if m.routes.is_empty() => "Nothing to serve: no request here has a saved example yet (Save as example on a response).".to_string(),
            Ok(m) => {
                let msg = format!("Mock server for {} on {}: {} routes", c.name(), m.url(), m.routes.len());
                self.mocks.push((c.id.clone(), m));
                self.watch_mocks(cx);
                msg
            }
            Err(e) => format!("Couldn't start the mock server: {e}"),
        });
        cx.notify();
    }

    pub fn stop_mock(&mut self, coll: &str, cx: &mut Context<Self>) {
        self.mocks.retain(|m| m.0 != coll);
        self.status = Some("Mock server stopped".into());
        cx.notify();
    }

    /// Redraws now and then while mock servers run, so the log of hits keeps up.
    fn watch_mocks(&mut self, cx: &mut Context<Self>) {
        if self.mocks.len() > 1 {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(800)).await;
                let Ok(going) = this.update(cx, |p, cx| {
                    let seen: usize = p.mocks.iter().map(|m| m.1.total()).sum();
                    if seen != p.mock_seen {
                        p.mock_seen = seen;
                        cx.notify();
                    }
                    !p.mocks.is_empty()
                }) else {
                    break;
                };
                if !going {
                    break;
                }
            }
        })
        .detach();
    }

    /// The running mock servers: address, buttons, and the last requests they got.
    fn render_mocks(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.mocks.is_empty() {
            return None;
        }
        let folded = ui::is_folded("api.mocks");
        let caption = self.fold("api.mocks", "Mock server", cx);
        let rows: Vec<_> = self.mocks.iter().enumerate().map(|(i, (id, m))| {
            let name = self.colls.iter().find(|c| &c.id == id).map(|c| c.name().to_string()).unwrap_or_default();
            let (url, id) = (m.url(), id.clone());
            let url2 = url.clone();
            let hits = m.hits();
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .h(theme::row_h())
                        .child(ui::small_icon("dot", theme::success()))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).child(format!("{name}  {url}")))
                        .child(head_button("api-mock-copy", "copy", "Copy URL").id(SharedString::from(format!("api-mock-copy-{i}"))).on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url2.clone())))))
                        .child(head_button("api-mock-stop", "stop", "Stop mock server").id(SharedString::from(format!("api-mock-stop-{i}"))).on_click(cx.listener(move |p, _, _, cx| p.stop_mock(&id, cx)))),
                )
                .when(hits.is_empty(), |d| d.child(div().px(px(8.)).h(theme::row_h()).flex().items_center().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{} routes, no requests yet", m.routes.len()))))
                .children(hits.iter().rev().take(6).map(|h| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .h(theme::row_h())
                        .child(crate::api_view::method_tag(&h.method))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::mono_font()).text_size(theme::text_sm()).child(h.path.clone()))
                        .child(div().flex_none().text_size(theme::text_sm()).text_color(crate::api_view::status_color(h.status)).child(h.status.to_string()))
                        .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(ago(h.at)))
                }))
        }).collect();
        Some(div().flex().flex_col().flex_none().px(px(4.)).child(caption).when(!folded, |d| d.children(rows)).into_any_element())
    }

    /// Import: Postman, Insomnia, OpenAPI (JSON or YAML), a Bruno folder, a .env file.
    pub fn import(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: true, multiple: true, prompt: Some("Import".into()) });
        let project = self.project();
        cx.spawn(async move |this, cx| {
            let Some(paths) = rx.await.ok().and_then(|r| r.ok()).flatten() else { return };
            let mut said = Vec::new();
            for p in paths {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let result: Result<String, String> = (|| {
                    // A Bruno collection stays where it is, and is opened there.
                    if p.is_dir() {
                        let c = api::open_collection(&p, project.clone())?;
                        return Ok(format!("{}: {} requests, opened in place", c.name(), c.root.count()));
                    }
                    if name.starts_with(".env") || name.ends_with(".env") {
                        let mut e = api::import::dotenv_environment(&p);
                        e.project = project.clone();
                        api::save_environment(&e)?;
                        return Ok(format!("{}: an environment", e.name));
                    }
                    let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
                    // A Postman environment file.
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
                        && v.get("values").is_some()
                        && v.get("item").is_none()
                        && let Some(mut e) = api::import::postman_environment(&v)
                    {
                        e.project = project.clone();
                        api::save_environment(&e)?;
                        return Ok(format!("{}: an environment", e.name));
                    }
                    let imp = api::import::import_text(&text, name.split('.').next().unwrap_or("Imported")).map_err(|e| e.to_string())?;
                    let (n, envs) = (imp.requests.len(), imp.environments.len());
                    let c = imp.save(project.clone())?;
                    Ok(format!("{}: {n} requests{}", c.name(), if envs > 0 { format!(", {envs} environments") } else { String::new() }))
                })();
                said.push(match result {
                    Ok(s) => format!("Imported {s}"),
                    Err(e) => format!("{name}: {e}"),
                });
            }
            this.update(cx, |p, cx| {
                p.status = Some(said.join("\n"));
                p.reload(cx);
                cx.emit(Request::Api(ApiRequest::Changed));
            })
            .ok();
        })
        .detach();
    }

    fn new_env(&mut self, cx: &mut Context<Self>) {
        // In the first collection shown, so it's a file next to its requests; else kept by the app.
        let dir = self.colls.first().and_then(api::store::coll_dir);
        let e = Environment { id: api::new_id(), name: format!("Environment {}", self.envs.len()), project: self.project(), dir, ..Default::default() };
        api::save_environment(&e).ok();
        self.reload(cx);
        cx.emit(open_req(ApiOpen::Env(e.id)));
    }

    fn open_menu(&mut self, at: Point<Pixels>, items: Vec<(String, Act)>, cx: &mut Context<Self>) {
        let items = items.into_iter().map(|(label, act)| ui::pop_item(label, "", move |p: &mut Self, w, cx| act(p, w, cx))).collect();
        self.menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }

    fn coll_menu(&self, ci: usize, fid: String) -> Vec<(String, Act)> {
        let Some(c) = self.colls.get(ci) else { return Vec::new() };
        let cid = c.id.clone();
        let is_root = fid == c.root.id;
        let mut items: Vec<(String, Act)> = Vec::new();
        let (c1, f1) = (cid.clone(), fid.clone());
        items.push(("New request".into(), Rc::new(move |p, _, cx| p.new_request(Some(c1.clone()), Some(f1.clone()), cx))));
        let f2 = fid.clone();
        items.push(("New folder".into(), Rc::new(move |p, w, cx| p.new_folder(ci, &f2, w, cx))));
        let (c3, f3) = (cid.clone(), fid.clone());
        items.push(("Run…".into(), Rc::new(move |_, _, cx| cx.emit(open_req(ApiOpen::Runner { coll: c3.clone(), folder: f3.clone() })))));
        let (c4, f4) = (cid.clone(), fid.clone());
        items.push(("Settings…".into(), Rc::new(move |_, _, cx| cx.emit(open_req(ApiOpen::Folder { coll: c4.clone(), folder: f4.clone() })))));
        // Docs exports sit with the other exports, below the everyday items.
        let docs = |items: &mut Vec<(String, Act)>| {
            for (label, html) in [("Export as Markdown…", false), ("Export as HTML…", true)] {
                let (c7, f7) = (cid.clone(), fid.clone());
                items.push((label.into(), Rc::new(move |p, _, cx| p.export_docs(&c7, &f7, html, cx))));
            }
        };
        let f6 = fid.clone();
        items.push(("Rename".into(), Rc::new(move |p, w, cx| p.rename(ci, if is_root { Target::Coll } else { Target::Folder(f6.clone()) }, w, cx))));
        if is_root {
            let c9 = cid.clone();
            if api::remote::remote_of(c).is_some() {
                items.push(("Refresh from remote".into(), Rc::new(move |p, _, cx| p.refresh_remote(c9.clone(), cx))));
            }
            let c10 = cid.clone();
            let label = if api::remote::remote_of(c).is_some() { "Remote URL, headers, cookies…" } else { "Link to a URL…" };
            items.push((label.into(), Rc::new(move |_, _, cx| cx.emit(open_req(ApiOpen::Remote { coll: c10.clone() })))));
            items.push(("Reveal in Finder".into(), Rc::new(move |p, _, cx| p.reveal(ci, cx))));
            let c8 = cid.clone();
            if let Some(m) = self.mocks.iter().find(|m| m.0 == cid) {
                let url = m.1.url();
                items.push(("Copy mock server URL".into(), Rc::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone())))));
                items.push(("Stop mock server".into(), Rc::new(move |p, _, cx| p.stop_mock(&c8, cx))));
            } else {
                items.push(("Start mock server".into(), Rc::new(move |p, _, cx| p.start_mock(&c8, cx))));
            }
            docs(&mut items);
            items.push(("Export as Postman…".into(), Rc::new(move |p, _, cx| p.export(ci, false, cx))));
            items.push(("Export as OpenAPI…".into(), Rc::new(move |p, _, cx| p.export(ci, true, cx))));
            items.push(("Close collection".into(), Rc::new(move |p, _, cx| p.close_collection(ci, cx))));
            items.push(("Delete collection".into(), Rc::new(move |p, _, cx| p.delete_collection(ci, cx))));
        } else {
            docs(&mut items);
            let f5 = fid.clone();
            items.push(("Delete folder".into(), Rc::new(move |p, _, cx| p.delete_folder(ci, f5.clone(), cx))));
        }
        items
    }

    /// A shared list key (`list_keys`), by the name of its default key: ←/→ fold or open a
    /// folder, Enter or Space opens the request or toggles the folder.
    fn list_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.naming.is_some() || self.rows.is_empty() {
            return;
        }
        let cur = self.selected.as_ref().and_then(|s| self.rows.iter().position(|r| &r.key == s));
        let pick = |from: Option<usize>, down: bool| -> Option<usize> {
            let ok = |i: &usize| matches!(self.rows[*i].kind, RowKind::Coll(_) | RowKind::Folder(..) | RowKind::Req(..));
            match (from, down) {
                (None, _) => (0..self.rows.len()).find(ok),
                (Some(i), true) => (i + 1..self.rows.len()).find(ok),
                (Some(i), false) => (0..i).rev().find(ok),
            }
        };
        let folder_id = |ix: usize| match &self.rows[ix].kind {
            RowKind::Coll(ci) => Some(self.colls[*ci].id.clone()),
            RowKind::Folder(_, f) => Some(f.clone()),
            _ => None,
        };
        let mut handled = true;
        match key {
            "down" => self.select_row(pick(cur, true).or(cur), cx),
            "up" => self.select_row(pick(cur, false).or(cur), cx),
            "top" => self.select_row(pick(None, true), cx),
            "bottom" => self.select_row(pick(Some(self.rows.len()), false), cx),
            "right" | "left" => match cur.and_then(folder_id) {
                Some(f) if self.open.contains(&f) == (key == "left") => {
                    if !self.open.remove(&f) {
                        self.open.insert(f);
                    }
                    self.rebuild(cx);
                    cx.notify();
                }
                _ => handled = false,
            },
            "enter" | "space" => match cur.map(|i| (i, self.rows[i].kind.clone())) {
                Some((_, RowKind::Req(ci, item))) => {
                    let open = ApiOpen::Request { coll: self.colls[ci].id.clone(), id: item.id };
                    // Space looks; Enter keeps the tab.
                    cx.emit(if key == "space" { Request::Api(ApiRequest::Preview(open)) } else { open_req(open) });
                }
                Some((i, _)) => {
                    if let Some(f) = folder_id(i)
                        && !self.open.remove(&f)
                    {
                        self.open.insert(f);
                    }
                    self.rebuild(cx);
                    cx.notify();
                }
                None => handled = false,
            },
            _ => handled = false,
        }
        if handled {
            cx.stop_propagation();
        }
    }

    fn select_row(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        if let Some(ix) = ix {
            self.selected = Some(self.rows[ix].key.clone());
            self.scroll.scroll_to_item(ix, gpui::ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn render_row(&self, ix: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let row = self.rows[ix].clone();
        let selected = self.selected.as_deref() == Some(row.key.as_str());
        let base = ui::row(("api-row", ix), selected, focused).group("api-row").relative().w_full().pl(px(8. + row.depth as f32 * 12.)).pr(px(6.));
        let chevron = |open: bool| ui::small_icon(if open { "chevron-down" } else { "chevron-right" }, theme::fg_muted()).size(px(12.));
        let hover_button = |id: String, icon: &'static str, tip: &'static str| {
            let sel = id.clone();
            ui::icon_button(SharedString::from(id), icon).debug_selector(move || sel.clone()).tooltip(ui::tooltip(tip))
        };
        let actions = || ui::hover_actions("api-row", selected, gpui::transparent_black());
        // The buttons sit over the row's end on the sidebar (no patch under them), so the
        // name gives them room while they show, and the count steps aside.
        let reserve = match &row.kind {
            RowKind::Req(..) => px(56.),
            RowKind::Coll(_) | RowKind::Folder(..) => px(104.),
            _ => px(0.),
        };
        let name = |text: String, color: gpui::Hsla| {
            div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(color).when(selected, |d| d.pr(reserve)).group_hover("api-row", move |s| s.pr(reserve)).child(text)
        };
        let badge = |m: &str| crate::api_view::method_tag(m);
        let rk = row.key.clone();
        // The name box (naming something new, or renaming this row).
        let name_box = |input: Entity<crate::editor::Editor>| ui::field(input, true).flex_1().h(theme::row_h()).px(px(4.)).into_any_element();
        let renaming = self.renaming(&row.key).then(|| self.naming.as_ref().map(|n| n.input.clone())).flatten();
        let label = |text: String, color: gpui::Hsla| match renaming.clone() {
            Some(i) => name_box(i),
            None => name(text, color).into_any_element(),
        };
        match row.kind {
            RowKind::Naming => {
                let Some(n) = &self.naming else { return div().into_any_element() };
                let icon = if matches!(n.what, NameFor::NewCollection | NameFor::NewCollectionIn(_) | NameFor::NewRemote) { "collection" } else { "folder" };
                base.cursor_default()
                    .child(ui::small_icon("chevron-right", theme::fg_muted()).size(px(12.)))
                    .child(ui::small_icon(icon, theme::fg_dim()))
                    .child(name_box(n.input.clone()))
                    .into_any_element()
            }
            RowKind::Coll(ci) | RowKind::Folder(ci, _) => {
                let c = &self.colls[ci];
                let (fid, label_text, is_root) = match &row.kind {
                    RowKind::Folder(_, f) => (f.clone(), c.root.find(f).map(|x| x.name.clone()).unwrap_or_default(), false),
                    _ => (c.id.clone(), c.name().to_string(), true),
                };
                let open = self.open.contains(&fid);
                let (f1, f2, cid) = (fid.clone(), fid.clone(), c.id.clone());
                let menu = self.coll_menu(ci, fid.clone());
                let menu2 = menu.clone();
                let cid2 = cid.clone();
                let sel = format!("api-coll-{label_text}");
                base.debug_selector(move || sel.clone())
                    .on_click(cx.listener(move |p, _, w, cx| {
                        p.selected = Some(rk.clone());
                        w.focus(&p.focus, cx);
                        if !p.open.remove(&f1) {
                            p.open.insert(f1.clone());
                        }
                        p.rebuild(cx);
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        p.open_menu(ev.position, menu.clone(), cx);
                    }))
                    .on_drop(cx.listener(move |p, d: &DraggedRequest, _, cx| {
                        if d.coll == cid2 {
                            p.move_to(&d.coll, &d.id, &f2, cx);
                        }
                    }))
                    .drag_over::<DraggedRequest>(|s, _, _, _| s.bg(theme::selected_focused()))
                    .when(!is_root, |d| {
                        let (cid3, f3) = (cid.clone(), fid.clone());
                        let drag = DraggedFolder { coll: cid.clone(), id: fid.clone(), label: label_text.clone() };
                        d.on_drag(drag, |d: &DraggedFolder, _, _, cx| cx.new(|_| ui::DragChip(d.label.clone())))
                            .on_drop(cx.listener(move |p, d: &DraggedFolder, _, cx| {
                                if d.coll == cid3 {
                                    p.drop_on_folder(&d.coll, &d.id, &f3, cx);
                                }
                            }))
                            .drag_over::<DraggedFolder>(|s, _, _, _| s.bg(theme::selected_focused()))
                    })
                    .child(chevron(open))
                    .child(ui::small_icon(if open { "folder-open" } else { "folder" }, theme::fg_dim()))
                    .child(label(label_text, if is_root { theme::fg_bright() } else { theme::fg() }))
                    .when(is_root && c.project.is_some(), |d| d.child(ui::count("workspace").when(selected, |d| d.invisible()).group_hover("api-row", |s| s.invisible())))
                    .when(is_root, |d| d.child(ui::count(c.root.count().to_string()).when(selected, |d| d.invisible()).group_hover("api-row", |s| s.invisible())))
                    .child(
                        actions()
                            .child(hover_button(format!("api-new-req-{ix}"), "plus", "New request").on_click(cx.listener({
                                let (cid, fid) = (cid.clone(), fid.clone());
                                move |p, _, _, cx| {
                                    cx.stop_propagation();
                                    p.new_request(Some(cid.clone()), Some(fid.clone()), cx);
                                }
                            })))
                            .child(hover_button(format!("api-new-folder-{ix}"), "new-folder", "New folder").on_click(cx.listener({
                                let fid = fid.clone();
                                move |p, _, w, cx| {
                                    cx.stop_propagation();
                                    p.new_folder(ci, &fid, w, cx);
                                }
                            })))
                            .child(hover_button(format!("api-run-{ix}"), "play", "Run").on_click(cx.listener({
                                let (cid, fid) = (cid.clone(), fid.clone());
                                move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(open_req(ApiOpen::Runner { coll: cid.clone(), folder: fid.clone() }));
                                }
                            })))
                            .child(hover_button(format!("api-more-{ix}"), "ellipsis", "More").on_mouse_down(MouseButton::Left, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                p.open_menu(ev.position, menu2.clone(), cx);
                            }))),
                    )
                    .into_any_element()
            }
            RowKind::Req(ci, item) => {
                let c = &self.colls[ci];
                let (cid, id) = (c.id.clone(), item.id.clone());
                let (cid2, id2) = (cid.clone(), id.clone());
                let (cid3, id3) = (cid.clone(), id.clone());
                let item2 = item.clone();
                let drag = DraggedRequest { coll: cid.clone(), id: id.clone(), label: item.name.clone() };
                let sel = format!("api-req-{}", item.name);
                base.debug_selector(move || sel.clone())
                    .on_click(cx.listener(move |p, ev: &gpui::ClickEvent, _, cx| {
                        p.selected = Some(rk.clone());
                        let open = ApiOpen::Request { coll: cid.clone(), id: id.clone() };
                        cx.emit(if ev.click_count() >= 2 { open_req(open) } else { Request::Api(ApiRequest::Preview(open)) });
                        cx.notify();
                    }))
                    .on_drag(drag, |d: &DraggedRequest, _, _, cx| cx.new(|_| ui::DragChip(d.label.clone())))
                    // Dropped on a request: it takes its place.
                    .on_drop(cx.listener({
                        let (cid, id) = (cid3, id3);
                        move |p, d: &DraggedRequest, _, cx| {
                            if d.coll == cid {
                                p.drop_on_request(&d.coll, &d.id, &id, cx);
                            }
                        }
                    }))
                    .drag_over::<DraggedRequest>(|s, _, _, _| s.bg(theme::selected_focused()))
                    .on_mouse_down(MouseButton::Right, cx.listener({
                        let (rid, it) = (item.id.clone(), item.clone());
                        move |p, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let (r1, r2, r3, it2) = (rid.clone(), rid.clone(), rid.clone(), it.clone());
                            let items: Vec<(String, Act)> = vec![
                                ("Rename".into(), Rc::new(move |p: &mut ApiPanel, w: &mut Window, cx: &mut Context<ApiPanel>| p.rename(ci, Target::Req(r1.clone()), w, cx))),
                                ("Copy as cURL".into(), Rc::new(move |p: &mut ApiPanel, _: &mut Window, cx: &mut Context<ApiPanel>| p.copy_curl(ci, &r3, cx))),
                                ("Duplicate".into(), Rc::new(move |p: &mut ApiPanel, _: &mut Window, cx: &mut Context<ApiPanel>| p.duplicate(ci, &r2, cx))),
                                ("Delete request".into(), Rc::new(move |p: &mut ApiPanel, _: &mut Window, cx: &mut Context<ApiPanel>| p.delete_request(ci, it2.clone(), cx))),
                            ];
                            p.open_menu(ev.position, items, cx);
                        }
                    }))
                    .child(div().w(px(12.)))
                    .child(badge(&item.method))
                    .child(label(item.name.clone(), theme::fg()))
                    .child(
                        actions()
                            .child(hover_button(format!("api-dup-{ix}"), "copy", "Duplicate").on_click(cx.listener(move |p, _, _, cx| {
                                cx.stop_propagation();
                                let _ = &cid2;
                                p.duplicate(ci, &id2, cx);
                            })))
                            .child(hover_button(format!("api-del-{ix}"), "trash", "Delete").on_click(cx.listener(move |p, _, _, cx| {
                                cx.stop_propagation();
                                p.delete_request(ci, item2.clone(), cx);
                            }))),
                    )
                    .into_any_element()
            }
            RowKind::Info(text) => base.cursor_default().child(div().pl(px(16.)).text_color(theme::fg_muted()).child(text)).into_any_element(),
        }
    }
}

fn find_item<'a>(f: &'a Folder, id: &str) -> Option<&'a api::Item> {
    f.requests.iter().find(|r| r.id == id).or_else(|| f.folders.iter().find_map(|s| find_item(s, id)))
}

impl Focusable for ApiPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A request's address without scheme, host or a leading `{{base}}`: what the Recent list shows.
fn path_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = match rest.strip_prefix("{{").and_then(|r| r.split_once("}}")) {
        Some((_, after)) => after,
        None => rest.find('/').map_or("/", |i| &rest[i..]),
    };
    if rest.is_empty() { "/".into() } else { rest.to_string() }
}

/// How long ago, as the history lists it: now, 5m, 3h, 2d.
pub fn ago(at: u64) -> String {
    let s = api::now_secs().saturating_sub(at);
    match s {
        0..60 => "now".into(),
        60..3600 => format!("{}m", s / 60),
        3600..86_400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

/// How many sends Recent shows before "Show all".
const RECENT: usize = 5;

impl ApiPanel {
    pub fn set_env(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        api::set_active_env(self.project().as_deref(), id);
        self.reload(cx);
        cx.emit(Request::Api(ApiRequest::Changed));
    }

    /// The environments to pick from: a segmented control, or a picker when there are many.
    fn render_envs(&self, cx: &mut Context<Self>) -> AnyElement {
        let envs: Vec<&Environment> = self.envs.iter().filter(|e| !e.global).collect();
        let active = self.active_env.as_deref();
        if envs.is_empty() {
            return div().px(px(8.)).h(theme::row_h()).flex().items_center().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("No environments yet").into_any_element();
        }
        if envs.len() > 4 {
            let mut items: Vec<(String, Act)> = vec![("No environment".into(), Rc::new(|p, _, cx| p.set_env(None, cx)))];
            items.extend(envs.iter().map(|e| {
                let id = e.id.clone();
                (e.name.clone(), Rc::new(move |p: &mut ApiPanel, _: &mut Window, cx: &mut Context<ApiPanel>| p.set_env(Some(&id), cx)) as Act)
            }));
            let name = envs.iter().find(|e| active == Some(e.id.as_str())).map_or("No environment".to_string(), |e| e.name.clone());
            return ui::button("api-env-pick", name, None, ui::Btn::Secondary)
                .debug_selector(|| "api-env-pick".into())
                .mx(px(8.))
                .justify_between()
                .child(ui::small_icon("chevron-down", theme::fg_dim()).size(px(12.)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    p.open_menu(ev.position, items.clone(), cx);
                }))
                .into_any_element();
        }
        ui::segmented()
            .mx(px(8.))
            .children(envs.iter().enumerate().map(|(i, e)| {
                let on = active == Some(e.id.as_str());
                let id = e.id.clone();
                ui::segment(("api-env-seg", i), e.name.clone(), on)
                    .debug_selector(move || format!("api-env-seg-{i}"))
                    // Pressing the one in use turns it off.
                    .on_click(cx.listener(move |p, _, _, cx| p.set_env(if on { None } else { Some(&id) }, cx)))
            }))
            .into_any_element()
    }

    /// A section's foldable caption; the panel redraws when it folds.
    fn fold(&self, key: &'static str, title: &'static str, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let weak = cx.entity().downgrade();
        ui::fold_caption(key, title, move |_, cx| {
            weak.update(cx, |_, cx| cx.notify()).ok();
        })
    }

    /// The last sends: method, path and status, newest first; "Show all" lists them all.
    fn render_recent(&self, cx: &mut Context<Self>) -> AnyElement {
        let all = self.recent_all;
        // The filter box narrows the last sends too: by address, or by method.
        let q = self.filter.read(cx).text().to_lowercase();
        let visits: Vec<&api::Visit> = self.history.iter().filter(|v| q.is_empty() || v.request.url.to_lowercase().contains(&q) || v.request.method.to_lowercase() == q).collect();
        let shown = if all || !q.is_empty() { visits.len() } else { visits.len().min(RECENT) };
        let caption = self.fold("api.recent", "Recent", cx);
        let rows = visits[..shown].iter().enumerate().map(|(i, v)| {
            let m = match v.request.kind {
                api::Kind::Http => v.request.method.clone(),
                api::Kind::Websocket => "WS".into(),
                api::Kind::Sse => "SSE".into(),
                api::Kind::Grpc => "gRPC".into(),
            };
            let (vid, vid2) = (v.id.clone(), v.id.clone());
            let selected = self.selected.as_deref() == Some(v.id.as_str());
            let full_url = v.request.url.clone();
            ui::row(("api-recent", i), selected, true)
                .group("api-recent")
                .tooltip(ui::tooltip_text(full_url))
                .relative()
                .w_full()
                .child(crate::api_view::method_tag(&m))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::mono_font()).text_size(theme::text_sm()).child(path_of(&v.request.url)))
                .when(v.status > 0, |d| d.child(div().flex_none().text_size(theme::text_sm()).text_color(crate::api_view::status_color(v.status)).when(selected, |d| d.invisible()).group_hover("api-recent", |s| s.invisible()).child(v.status.to_string())))
                .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).when(selected, |d| d.invisible()).group_hover("api-recent", |s| s.invisible()).child(ago(v.at)))
                .child(ui::hover_actions("api-recent", selected, gpui::transparent_black()).child(
                    ui::icon_button(SharedString::from(format!("api-hist-del-{i}")), "close").tooltip(ui::tooltip("Remove from history")).on_click(cx.listener(move |p, _, _, cx| {
                        cx.stop_propagation();
                        api::delete_history(Some(&vid));
                        p.reload(cx);
                    })),
                ))
                // As it was: what was sent and what came back (read-only).
                .on_click(cx.listener(move |p, _, _, cx| {
                    p.selected = Some(vid2.clone());
                    cx.emit(open_req(ApiOpen::Visit(vid2.clone())));
                    cx.notify();
                }))
        });
        let more = q.is_empty() && self.history.len() > RECENT;
        let folded = ui::is_folded("api.recent");
        div()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(4.))
            .child(
                caption.child(
                    quiet().when(!self.history.is_empty(), |d| {
                        d.child(head_button("api-clear-history", "trash", "Clear history").on_click(cx.listener(|p, _, _, cx| {
                            p.ask("Clear the request history?".into(), "", "Clear", |p, cx| {
                                api::delete_history(None);
                                p.reload(cx);
                            }, cx);
                        })))
                    }),
                ),
            )
            .when(!folded && visits.is_empty(), |d| d.child(div().px(px(8.)).h(theme::row_h()).flex().items_center().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(if self.history.is_empty() { "Requests you send show here (the last 30 days)" } else { "No send matches the filter" })))
            .when(!folded, |d| d.child(div().id("api-recent-list").flex().flex_col().when(all, |d| d.max_h(px(240.)).overflow_y_scroll()).children(rows)))
            .when(more && !folded, |d| {
                d.child(
                    ui::row("api-recent-all", false, false)
                        .text_size(theme::text_sm())
                        .text_color(theme::fg_muted())
                        .child(if all { "Show fewer".to_string() } else { format!("Show all {}", self.history.len()) })
                        .on_click(cx.listener(|p, _, _, cx| {
                            p.recent_all = !p.recent_all;
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }
}

fn head_button(id: &'static str, icon: &'static str, tip: &'static str) -> gpui::Stateful<gpui::Div> {
    // The caption folds on click: a button in it keeps the press to itself.
    ui::icon_button(id, icon).debug_selector(move || id.to_string()).tooltip(ui::tooltip(tip)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A caption's buttons.
fn quiet() -> gpui::Div {
    div().flex().items_center().gap(px(2.))
}

impl Render for ApiPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.contains_focused(window, cx);
        let empty = self.colls.is_empty().then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(16.))
                .pt(px(8.))
                .text_size(theme::text_md())
                .text_color(theme::fg_dim())
                .child("Collections are Bruno folders of .bru files: readable, diffable, and fine in git.")
                .child(ui::button("api-empty-new", "New request", None, ui::Btn::Primary).debug_selector(|| "api-empty-new".into()).on_click(cx.listener(|p, _, _, cx| p.new_request(None, None, cx))))
                .child(ui::button("api-empty-coll", "New collection", None, ui::Btn::Secondary).on_click(cx.listener(|p, _, w, cx| p.new_collection(w, cx))))
                .child(ui::button("api-empty-open", "Open Collection…", None, ui::Btn::Secondary).on_click(cx.listener(|p, _, _, cx| p.open_collection(cx))))
                .child(ui::button("api-empty-remote", "From a URL…", Some("cloud"), ui::Btn::Secondary).tooltip(ui::tooltip("A collection from an OpenAPI or Postman file at a URL, refreshed from it")).on_click(cx.listener(|p, _, w, cx| p.new_remote_collection(w, cx))))
                .child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("Or import one: Postman, Insomnia, OpenAPI, cURL."))
        });
        // Edit an environment (the globals too), or make one.
        let edit_envs = {
            let mut items: Vec<(String, Act)> = self
                .envs
                .iter()
                .map(|e| {
                    let id = e.id.clone();
                    (format!("Edit {} ({} vars{})", e.name, e.vars.len(), if e.dir.is_some() { ", in a collection" } else if e.project.is_some() { ", workspace" } else { "" }), Rc::new(move |_: &mut ApiPanel, _: &mut Window, cx: &mut Context<ApiPanel>| cx.emit(open_req(ApiOpen::Env(id.clone())))) as Act)
                })
                .collect();
            items.push(("New environment".into(), Rc::new(|p, _, cx| p.new_env(cx))));
            items
        };
        let menu = self.menu.as_ref().map(|m| ui::pop_menu(m, |p| &mut p.menu, window, cx));
        let colls_folded = ui::is_folded("api.collections");
        div()
            .key_context(if self.naming.is_some() || self.focus.contains_focused(window, cx) && !self.focus.is_focused(window) { "ApiPanel ListPanel typing" } else { "ApiPanel ListPanel" })
            .track_focus(&self.focus)
            .on_action(cx.listener(|p, _: &list_keys::Down, _, cx| p.list_key("down", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Up, _, cx| p.list_key("up", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Top, _, cx| p.list_key("top", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Bottom, _, cx| p.list_key("bottom", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Open, _, cx| p.list_key("enter", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Preview, _, cx| p.list_key("space", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Expand, _, cx| p.list_key("right", cx)))
            .on_action(cx.listener(|p, _: &list_keys::Collapse, _, cx| p.list_key("left", cx)))
            .size_full()
            .flex()
            .flex_col()
            .px(px(4.))
            .child(
                self.fold("api.environment", "Environment", cx).child(
                    quiet()
                        .child(head_button("api-cookies", "cookie", "Cookies").on_click(cx.listener(|_, _, _, cx| cx.emit(open_req(ApiOpen::Cookies)))))
                        .child(head_button("api-envs", "pencil", "Edit environments").on_mouse_down(MouseButton::Left, cx.listener(move |p, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            p.open_menu(ev.position, edit_envs.clone(), cx);
                        }))),
                ),
            )
            .when(!ui::is_folded("api.environment"), |d| d.child(self.render_envs(cx)))
            .child(
                self.fold("api.collections", "Collections", cx).child(
                    quiet()
                        .child(head_button("api-new", "plus", "New request").on_click(cx.listener(|p, _, _, cx| p.new_request(None, None, cx))))
                        .child(head_button("api-new-coll", "new-folder", "New collection (in the project's bruno folder)").on_click(cx.listener(|p, _, w, cx| p.new_collection(w, cx))))
                        .child(head_button("api-new-coll-in", "folder-open", "New collection in a folder I pick…").on_click(cx.listener(|p, _, w, cx| p.new_collection_in(w, cx))))
                        .child(head_button("api-open-coll", "collection", "Open Collection… (a Bruno folder)").on_click(cx.listener(|p, _, _, cx| p.open_collection(cx))))
                        .child(head_button("api-new-remote", "cloud", "New collection from a URL (OpenAPI or Postman), refreshed from it").on_click(cx.listener(|p, _, w, cx| p.new_remote_collection(w, cx))))
                        .child(head_button("api-import", "arrow-down", "Import: Postman, Insomnia, OpenAPI, Bruno folder, .env…").on_click(cx.listener(|p, _, _, cx| p.import(cx))))
                        .child(head_button("api-collapse", "collapse-all", "Collapse all").on_click(cx.listener(|p, _, _, cx| {
                            p.open.clear();
                            p.rebuild(cx);
                            cx.notify();
                        }))),
                ),
            )
            .when(!colls_folded, |d| d.child(ui::field(self.filter.clone(), self.filter.read(cx).is_focused(window)).mx(px(4.)).mb(px(4.))))
            .when_some(self.status.clone(), |d, s| {
                let busy = self.refreshing.clone();
                d.child(
                    div()
                        .id("api-panel-status")
                        .debug_selector(|| "api-panel-status".into())
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .mx(px(8.))
                        .mb(px(6.))
                        .text_size(theme::text_sm())
                        .text_color(theme::fg_dim())
                        .when(busy.is_none(), |d| {
                            d.on_click(cx.listener(|p, _, _, cx| {
                                p.status = None;
                                cx.notify();
                            }))
                        })
                        .child(div().flex().items_center().gap(px(6.)).when(busy.is_some(), |d| d.child(crate::pr_panel::spinner("api-refresh-spin", 11.))).child(s))
                        .children(busy.map(|(_, part)| crate::api_view::progress_bar(part))),
                )
            })
            .children(empty.filter(|_| !colls_folded))
            .child(if colls_folded {
                // Folded: the spacer keeps Recent at the foot.
                div().flex_1()
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .text_size(theme::text_md())
                    .child(uniform_list("api-tree", self.rows.len(), cx.processor(move |p, range: Range<usize>, _, cx| range.map(|ix| p.render_row(ix, focused, cx)).collect::<Vec<_>>())).track_scroll(&self.scroll).flex_1()).child(crate::ui::scrollbar(&self.scroll))
            })
            .children(self.render_mocks(cx))
            .child(self.render_recent(cx))
            .children(menu)
    }
}
