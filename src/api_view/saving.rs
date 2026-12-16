use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

impl ApiView {
    // ------------------------------------------------------------ saving

    pub(super) fn save(&mut self, _: &SaveRequest, window: &mut Window, cx: &mut Context<Self>) {
        self.save_now(Some(window), cx);
    }

    pub fn save_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_now(Some(window), cx);
    }

    pub(super) fn save_now(&mut self, _window: Option<&mut Window>, cx: &mut Context<Self>) {
        let roots = self.roots.clone();
        let project = self.project();
        match &mut self.body {
            Body_::Req(t) => {
                let req = Self::gather(t, cx);
                let coll = match t.coll.as_ref().and_then(|id| find_coll(&roots, id)) {
                    Some(c) => Some(c),
                    None => {
                        // Not in a collection yet: pick one (or make the first).
                        let all = api::collections(&roots);
                        if all.is_empty() {
                            let c = Collection::new("My Requests", project);
                            api::save_collection(&c).ok();
                            Some(c)
                        } else {
                            self.save_menu(cx);
                            return;
                        }
                    }
                };
                let Some(mut c) = coll else { return };
                let Body_::Req(t) = &mut self.body else { return };
                match api::save_request(&mut c, &req, t.folder.as_deref()) {
                    Ok(()) => {
                        t.coll = Some(c.id.clone());
                        t.saved = true;
                        t.dirty = false;
                        t.req = req.clone();
                        self.open = ApiOpen::Request { coll: c.id.clone(), id: req.id.clone() };
                        self.rewatch();
                        self.status = None;
                        cx.emit(WsRequest::Api(ApiRequest::Changed));
                    }
                    Err(e) => self.status = Some(Err(e)),
                }
            }
            Body_::Env(t) => {
                let mut e = t.env.clone();
                e.name = t.name.read(cx).text();
                e.vars = t.vars.rows(cx);
                e.dotenv = t.dotenv.read(cx).text().trim().to_string();
                match api::save_environment(&e) {
                    Ok(()) => {
                        t.env = e;
                        t.dirty = false;
                        cx.emit(WsRequest::Api(ApiRequest::Changed));
                    }
                    Err(err) => self.status = Some(Err(err)),
                }
            }
            Body_::Folder(t) => {
                let mut c = find_coll(&roots, &t.coll.id).unwrap_or_else(|| t.coll.clone());
                let auth = t.auth.gather(cx);
                let (name, headers, vars, pre, post) = (t.name.read(cx).text(), t.headers.rows(cx), t.vars.rows(cx), t.pre.read(cx).text(), t.post.read(cx).text());
                if let Some(f) = c.root.find_mut(&t.folder) {
                    f.name = if name.trim().is_empty() { "Untitled".into() } else { name };
                    f.auth = auth;
                    f.headers = headers;
                    f.vars = vars;
                    f.pre_script = pre;
                    f.post_script = post;
                    f.pre_requests = t.pre_requests.clone();
                }
                let is_root = t.folder == c.root.id;
                let saved = api::save_collection(&c).and_then(|_| if is_root { api::remote::set_remote(&c, &t.remote(cx)) } else { Ok(()) });
                match saved {
                    Ok(()) => {
                        t.coll = c;
                        t.dirty = false;
                        cx.emit(WsRequest::Api(ApiRequest::Changed));
                    }
                    Err(e) => self.status = Some(Err(e)),
                }
            }
            _ => {}
        }
        if !matches!(self.status, Some(Err(_))) {
            self.rewatch();
        }
        cx.notify();
    }

    /// A collection's settings, Remote: saves the URL and what's sent with it, fetches the file
    /// (off the main thread) and brings its requests in.
    pub(super) fn fetch_remote(&mut self, cx: &mut Context<Self>) {
        self.save_now(None, cx);
        let Body_::Folder(t) = &mut self.body else { return };
        let r = t.remote(cx);
        if r.url.is_empty() {
            t.remote_note = Some(Err("Type the URL of an OpenAPI or Postman file first.".into()));
            return cx.notify();
        }
        let Some(c) = find_coll(&self.roots, &t.coll.id) else {
            t.remote_note = Some(Err("This collection was deleted.".into()));
            return cx.notify();
        };
        t.fetching = Some(("Connecting…".into(), None));
        t.remote_note = None;
        let id = c.id.clone();
        cx.notify();
        // The tab may have been read again from disk meanwhile: it's found by its collection.
        fn this_tab<'a>(v: &'a mut ApiView, id: &str) -> Option<&'a mut FolderTab> {
            match &mut v.body {
                Body_::Folder(t) if t.coll.id == id => Some(t.as_mut()),
                _ => None,
            }
        }
        let id2 = id.clone();
        super::run_refresh(
            c,
            r,
            self.roots.clone(),
            cx,
            move |v, now, _| {
                if let Some(t) = this_tab(v, &id) {
                    t.fetching = Some(now);
                }
            },
            move |v, out, cx| {
                if let Some(t) = this_tab(v, &id2) {
                    t.fetching = None;
                    t.remote_note = Some(out.map(|(o, c)| {
                        t.coll = c;
                        format!("Fetched: {o}.")
                    }));
                }
                cx.emit(WsRequest::Api(ApiRequest::Changed));
            },
        );
    }

    /// "Save request": asks for its name and where it goes.
    pub(super) fn save_menu(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &self.body else { return };
        let name = t.name.read(cx).text();
        let name = input("Request name", &name, cx);
        let search = input("Search collections and folders…", "", cx);
        let first = places(&self.roots).into_iter().next().map(|p| (p.0, p.1));
        let subs = vec![
            cx.subscribe(&name, |v: &mut ApiView, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Submit => v.save_dialog_done(cx),
                EditorEvent::Cancel => v.close_save_dialog(cx),
                _ => {}
            }),
            cx.subscribe(&search, |v: &mut ApiView, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Changed => {
                    if let Some(d) = &mut v.save_dialog {
                        d.list_open = true;
                    }
                    cx.notify();
                }
                // Enter picks the first match.
                EditorEvent::Submit => {
                    let first = v.save_dialog.as_ref().map(|d| d.search.read(cx).text().to_lowercase()).map(|q| places(&v.roots).into_iter().find(|p| p.2.to_lowercase().contains(&q)));
                    if let (Some(Some(p)), Some(d)) = (first, &mut v.save_dialog) {
                        d.choice = Some((p.0, p.1));
                        d.list_open = false;
                    }
                    cx.notify();
                }
                EditorEvent::Cancel => v.close_save_dialog(cx),
                _ => {}
            }),
        ];
        self.save_dialog = Some(SaveDialog { name, search, choice: first, list_open: false, new_name: None, _subs: subs });
        self.menu = None;
        cx.notify();
    }

    pub(super) fn close_save_dialog(&mut self, cx: &mut Context<Self>) {
        self.save_dialog = None;
        cx.notify();
    }

    pub(super) fn save_dialog_done(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.save_dialog.take() else { return };
        let name = d.name.read(cx).text();
        let Some((coll, folder)) = d.choice else {
            self.save_dialog = Some(d);
            return;
        };
        if let Body_::Req(t) = &mut self.body {
            if !name.trim().is_empty() {
                t.name.update(cx, |e, cx| e.set_text(name.trim(), cx));
            }
            t.coll = Some(coll);
            t.folder = folder;
        }
        // After the name change's own event (which marks it changed), so it ends up saved.
        cx.spawn(async move |this, cx| this.update(cx, |v, cx| v.save_now(None, cx)).ok()).detach();
    }

    /// "New collection": a name box in the list, the cursor in it.
    pub(super) fn new_collection_for_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.save_dialog else { return };
        let input = input("Collection name", "", cx);
        let subs = vec![cx.subscribe(&input, |v: &mut ApiView, _, ev: &EditorEvent, cx| match ev {
            EditorEvent::Submit => v.create_collection_for_save(cx),
            EditorEvent::Cancel => {
                if let Some(d) = &mut v.save_dialog {
                    d.new_name = None;
                }
                cx.notify();
            }
            _ => {}
        })];
        window.focus(&input.read(cx).focus_target(cx), cx);
        d.new_name = Some((input, subs));
        cx.notify();
    }

    /// The typed name makes the collection, and it's where the request goes.
    pub(super) fn create_collection_for_save(&mut self, cx: &mut Context<Self>) {
        let project = self.project();
        let Some(d) = &mut self.save_dialog else { return };
        let Some((input, _)) = &d.new_name else { return };
        let name = input.read(cx).text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let c = Collection::new(&name, project);
        api::save_collection(&c).ok();
        d.choice = Some((c.id.clone(), None));
        d.new_name = None;
        d.list_open = false;
        cx.emit(WsRequest::Api(ApiRequest::Changed));
        cx.notify();
    }

    pub(super) fn render_save_dialog(&self, d: &SaveDialog, cx: &mut Context<Self>) -> AnyElement {
        let all = places(&self.roots);
        let chosen = d.choice.as_ref().and_then(|(c, f)| all.iter().find(|p| &p.0 == c && &p.1 == f)).map(|p| p.2.clone());
        let q = d.search.read(cx).text().to_lowercase();
        let shown: Vec<&Place> = all.iter().filter(|p| q.is_empty() || p.2.to_lowercase().contains(&q)).collect();
        let list = d.list_open.then(|| {
            div()
                .flex()
                .flex_col()
                .mt(px(4.))
                .rounded(theme::r_md())
                .border_1()
                .border_color(theme::border())
                .bg(theme::bg_popup())
                .child(div().p(px(6.)).border_b_1().border_color(theme::border()).child(field(&d.search)))
                .child(
                    div()
                        .id("api-save-places")
                        .max_h(px(240.))
                        .overflow_y_scrollbar()
                        .py(px(4.))
                        .when(shown.is_empty(), |el| el.child(div().px(px(12.)).py(px(6.)).text_color(theme::fg_muted()).child("Nothing matches")))
                        .children(shown.iter().enumerate().map(|(i, p)| {
                            let on = d.choice.as_ref().is_some_and(|(c, f)| *c == p.0 && *f == p.1);
                            let pick = (p.0.clone(), p.1.clone());
                            let label = if q.is_empty() { p.2.rsplit(" / ").next().unwrap_or(&p.2).to_string() } else { p.2.clone() };
                            ui::row(("api-save-place", i), on, true)
                                .debug_selector(move || format!("api-save-place-{i}"))
                                .pl(px(8. + if q.is_empty() { p.3 as f32 * 12. } else { 0. }))
                                .mx(px(4.))
                                .on_click(cx.listener(move |v, _, w, cx| {
                                    if let Some(d) = &mut v.save_dialog {
                                        d.choice = Some(pick.clone());
                                        d.list_open = false;
                                        w.focus(&d.name.read(cx).focus_target(cx), cx);
                                    }
                                    cx.notify();
                                }))
                                .child(ui::small_icon(if p.1.is_none() { "collection" } else { "folder" }, theme::fg_dim()))
                                .child(ui::ellipsis().child(label))
                        })),
                )
                .child(match &d.new_name {
                    // Naming it: a box with the cursor in it (Enter makes it, Esc doesn't).
                    Some((input, _)) => div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(6.))
                        .border_t_1()
                        .border_color(theme::border())
                        .child(ui::small_icon("collection", theme::fg_dim()))
                        .child(div().flex_1().min_w_0().child(field(input)))
                        .child(button("api-save-new-coll-ok", "Create", None, false).on_click(cx.listener(|v, _, _, cx| v.create_collection_for_save(cx))))
                        .into_any_element(),
                    None => div()
                        .id("api-save-new-coll")
                        .debug_selector(|| "api-save-new-coll".into())
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(12.))
                        .h(theme::h_bar())
                        .border_t_1()
                        .border_color(theme::border())
                        .text_color(theme::accent_text())
                        .hover(|st| st.bg(theme::ghost_hover()))
                        .on_click(cx.listener(|v, _, w, cx| v.new_collection_for_save(w, cx)))
                        .child(ui::small_icon("plus", theme::accent_text()))
                        .child("New collection")
                        .into_any_element(),
                })
        });
        let card = ui::dialog(460.)
            .id("api-save-dialog")
            .debug_selector(|| "api-save-dialog".into())
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().text_size(theme::text_lg()).text_color(theme::fg_bright()).font_weight(FontWeight::SEMIBOLD).child("Save request"))
            .child(div().flex().flex_col().gap(px(6.)).child(ui::label("Name")).child(field(&d.name)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(ui::label("Save in"))
                    .child(
                        div()
                            .id("api-save-in")
                            .debug_selector(|| "api-save-in".into())
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(theme::h_ctl())
                            .px(px(8.))
                            .rounded(theme::r_md())
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(if d.list_open { theme::focus_border() } else { theme::border_input() })
                            .on_click(cx.listener(|v, _, w, cx| {
                                if let Some(d) = &mut v.save_dialog {
                                    d.list_open = !d.list_open;
                                    if d.list_open {
                                        w.focus(&d.search.read(cx).focus_target(cx), cx);
                                    }
                                }
                                cx.notify();
                            }))
                            .child(ui::small_icon("collection", theme::fg_dim()))
                            .child(ui::ellipsis().text_color(if chosen.is_some() { theme::fg() } else { theme::fg_muted() }).child(chosen.clone().unwrap_or_else(|| "Choose a collection…".into())))
                            .child(ui::small_icon("chevron-down", theme::fg_dim())),
                    )
                    .children(list),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(4.))
                    .child(button("api-save-cancel", "Cancel", None, false).on_click(cx.listener(|v, _, _, cx| v.close_save_dialog(cx))))
                    .child(button("api-save-ok", "Save", Some("check"), true).when(d.choice.is_none(), |el| el.opacity(0.5)).on_click(cx.listener(|v, _, _, cx| v.save_dialog_done(cx)))),
            );
        // Centered over this tab, the rest dimmed (a click outside closes it).
        div()
            .id("api-save-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::scrim())
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, _, cx| v.close_save_dialog(cx)))
            .child(card)
            .into_any_element()
    }
}
