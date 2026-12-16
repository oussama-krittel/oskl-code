use super::*;

impl ApiView {
    // ------------------------------------------------------------ sending

    pub(super) fn send(&mut self, cx: &mut Context<Self>) {
        let roots = self.roots.clone();
        let (_, env, global) = self.envs();
        let Body_::Req(t) = &mut self.body else { return };
        if t.sending.is_some() {
            return;
        }
        let req = Self::gather(t, cx);
        if req.url.is_empty() {
            t.error = Some("Type a URL first.".into());
            cx.notify();
            return;
        }
        match req.kind {
            Kind::Websocket | Kind::Sse | Kind::Grpc => return self.connect_live(cx),
            Kind::Http => {}
        }
        let coll = t.coll.as_ref().and_then(|id| find_coll(&roots, id));
        let env_id = env.as_ref().map(|e| e.id.clone());
        let plan = run::Plan { req: req.clone(), coll, env, global, ..Default::default() };
        let task = crate::db::engine::runtime().spawn(run::execute(plan));
        let abort = task.abort_handle();
        t.error = None;
        let started = Instant::now();
        let gpui_task = cx.spawn(async move |this, cx| {
            let done = task.await;
            let done = match done {
                Ok(d) => d,
                Err(_) => run::Done { error: Some("Cancelled.".into()), ..Default::default() },
            };
            let changes = done.var_changes.clone();
            let roots2 = roots.clone();
            let coll_id = this.update(cx, |v, _| if let Body_::Req(t) = &v.body { t.coll.clone() } else { None }).ok().flatten();
            // Variables a run set are kept (off this thread: secret ones are in the Keychain).
            let kept = cx
                .background_executor()
                .spawn(async move {
                    let mut coll = coll_id.and_then(|id| find_coll(&roots2, &id));
                    run::keep_changes(&changes, &roots2, env_id.as_deref(), coll.as_mut())
                })
                .await;
            this.update(cx, |v, cx| {
                v.finish(req, done, cx);
                if kept {
                    cx.emit(WsRequest::Api(ApiRequest::Changed));
                }
            })
            .ok();
        });
        t.sending = Some((started, abort, gpui_task));
        // A ticking clock while it's on its way.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                let going = this.update(cx, |v, cx| {
                    cx.notify();
                    matches!(&v.body, Body_::Req(t) if t.sending.is_some())
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Body_::Req(t) = &mut self.body {
            if let Some((_, abort, _)) = t.sending.take() {
                abort.abort();
                t.error = Some("Cancelled.".into());
            }
            if let Some(l) = &t.live {
                l.commands.send(ws::Command::Close).ok();
            }
        }
        cx.notify();
    }

    pub(super) fn finish(&mut self, sent: api::Request, done: run::Done, cx: &mut Context<Self>) {
        let env_name = self.envs().1.map(|e| e.name);
        let Body_::Req(t) = &mut self.body else { return };
        t.sending = None;
        // All of it, for history.
        let det = history_detail(&done, env_name);
        let (req_id, coll) = (t.req.id.clone(), t.coll.clone());
        let mut status = 0;
        let (mut ms, mut size) = (0, 0);
        match done.resp {
            None => {
                t.error = Some(done.error.unwrap_or_else(|| "No answer.".into()));
                t.resp = None;
                if !done.logs.is_empty() {
                    t.error = Some(format!("{}\n\n{}", t.error.clone().unwrap_or_default(), done.logs.join("\n")));
                }
            }
            Some(r) => {
                status = r.status;
                ms = r.ms;
                size = r.size;
                let ct = r.content_type();
                let image = if ct.starts_with("image/") && r.body_file.is_none() {
                    let ext = ct.trim_start_matches("image/").split([';', '+']).next().unwrap_or("png").to_string();
                    let p = std::env::temp_dir().join(format!("oskl-image-{}.{ext}", api::new_id()));
                    std::fs::write(&p, &r.body).ok().map(|_| p)
                } else {
                    None
                };
                let json = r.json().is_some();
                let resp = Resp { r, tests: done.tests, logs: done.logs, missing: done.missing, image, pretty: true, json };
                Self::show_body(&t.resp_body, &resp, cx);
                t.resp = Some(resp);
                t.error = None;
                Self::show_meta(t, cx);
            }
        }
        api::add_history_with(&api::Visit { id: api::new_id(), at: api::now_secs(), status, ms, size, request: sent, req_id, coll, detail: false }, Some(&det));
        // What was typed in the filter still applies to the new answer; a comparison starts over.
        self.apply_filter(cx);
        self.refresh_compare(cx);
        cx.emit(WsRequest::Api(ApiRequest::Changed));
        cx.notify();
    }

    /// The body into the viewer: JSON indented (unless Raw), highlighted when not huge.
    pub(super) fn show_body(viewer: &Entity<Editor>, resp: &Resp, cx: &mut App) {
        let ct = resp.r.content_type();
        let text = resp.r.text();
        let (shown, lang) = if ct.contains("json") || (text.trim_start().starts_with(['{', '[']) && !ct.contains("html")) {
            let pretty = if resp.pretty { serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| serde_json::to_string_pretty(&v).ok()) } else { None };
            (pretty.unwrap_or(text), "json")
        } else if ct.contains("html") || ct.contains("xml") {
            (text, "html")
        } else if ct.contains("javascript") {
            (text, "js")
        } else if ct.contains("css") {
            (text, "css")
        } else {
            (text, "")
        };
        let lang = if shown.len() > 512 * 1024 { "" } else { lang };
        viewer.update(cx, |e, cx| {
            e.set_language(lang, cx);
            e.set_text(&shown, cx);
            // From the top.
            e.go_to(0, 0, cx);
        });
    }

    // ------------------------------------------------------------ WebSocket and SSE

    pub(super) fn connect_live(&mut self, cx: &mut Context<Self>) {
        let (_, env, global) = self.envs();
        let roots = self.roots.clone();
        let Body_::Req(t) = &mut self.body else { return };
        if let Some(l) = &t.live
            && l.connected
        {
            l.commands.send(ws::Command::Close).ok();
            return;
        }
        let req = Self::gather(t, cx);
        let coll = t.coll.as_ref().and_then(|id| find_coll(&roots, id));
        let env = env.map(|e| api::with_secrets(&e));
        let global = global.map(|g| api::with_secrets(&g));
        let folders = coll.as_ref().map(|c| run::chain(c, &req.id)).unwrap_or_default();
        let inner: Vec<&api::Folder> = folders.iter().rev().copied().collect();
        let rows: Vec<&[Row]> = inner.iter().map(|f| f.vars.as_slice()).collect();
        let vars = api::vars::Vars::new(&rows, env.as_ref(), global.as_ref()).with_request(&req.bru.pre_vars);
        let ready = send::prepare(&req, &inner, &vars);
        let mut live = match req.kind {
            Kind::Websocket => ws::websocket(ready),
            Kind::Grpc => api::grpc::call(ready, req.grpc.clone(), Self::grpc_base(t, &roots)),
            _ => ws::sse(ready),
        };
        let mut events = std::mem::replace(&mut live.events, futures::channel::mpsc::unbounded().1);
        let task = cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(ev) = events.next().await {
                // Whatever else came meanwhile, in one redraw.
                let mut batch = vec![ev];
                while let Ok(more) = events.try_recv() {
                    batch.push(more);
                    if batch.len() > 200 {
                        break;
                    }
                }
                let ok = this.update(cx, |v, cx| {
                    if let Body_::Req(t) = &mut v.body
                        && let Some(l) = &mut t.live
                    {
                        for ev in batch {
                            match &ev {
                                ws::Event::Open { status, .. } => {
                                    l.connected = true;
                                    l.status = Some(*status);
                                }
                                ws::Event::Closed { .. } | ws::Event::Error(_) => l.connected = false,
                                _ => {}
                            }
                            l.events.push(ev);
                        }
                        if l.events.len() > MAX_EVENTS {
                            let extra = l.events.len() - MAX_EVENTS;
                            l.events.drain(..extra);
                        }
                        t.live_scroll.scroll_to_bottom();
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        });
        t.live = Some(Live { commands: live.commands, connected: false, status: None, events: Vec::new(), _task: task });
        t.error = None;
        api::add_history(&api::Visit { id: api::new_id(), at: api::now_secs(), req_id: req.id.clone(), coll: t.coll.clone(), request: req, ..Default::default() });
        cx.notify();
    }

    pub(super) fn ws_send(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        let Some(l) = &t.live else { return };
        if !l.connected {
            return;
        }
        let text = t.ws_msg.read(cx).text();
        if text.is_empty() {
            return;
        }
        l.commands.send(ws::Command::Text(text)).ok();
        cx.notify();
    }

    pub(super) fn fetch_schema(&mut self, cx: &mut Context<Self>) {
        let (_, env, global) = self.envs();
        let Body_::Req(t) = &mut self.body else { return };
        let req = Self::gather(t, cx);
        let env = env.map(|e| api::with_secrets(&e));
        let global = global.map(|g| api::with_secrets(&g));
        let vars = api::vars::Vars::new(&[], env.as_ref(), global.as_ref());
        let ready = send::prepare(&req, &[], &vars);
        let work = crate::db::engine::run(async move { ws::fetch_schema(ready).await });
        t.schema = None;
        t.schema_task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Body_::Req(t) = &mut v.body {
                    t.schema = Some(match r {
                        Ok(s) => {
                            let text = ws::schema_text(&s);
                            let ed = cx.new(|cx| {
                                let mut e = Editor::new(EditorMode::Full, cx);
                                e.read_only = true;
                                e.set_text(&text, cx);
                                e
                            });
                            Ok(ed)
                        }
                        Err(e) => Err(e),
                    });
                    t.schema_task = None;
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}
