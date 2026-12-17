//! The gRPC part of a request tab: where the services come from (a `.proto` file or the
//! server), which method, TLS, and the message with a template made from the method's input.

use super::*;
use api::grpc::{self, Method};

/// "pkg.Service / Method", what the picker shows for "/pkg.Service/Method".
fn method_label(path: &str) -> String {
    path.trim_start_matches('/').replacen('/', " / ", 1)
}

impl ApiView {
    /// What a relative `.proto` path starts from: the collection's folder, else the project's.
    pub(super) fn grpc_base(t: &ReqTab, roots: &[PathBuf]) -> Option<PathBuf> {
        t.coll.as_ref().and_then(|id| find_coll(roots, id)).and_then(|c| api::store::coll_dir(&c)).or_else(|| roots.first().cloned())
    }

    pub(super) fn render_grpc(&self, t: &ReqTab, cx: &mut Context<Self>) -> AnyElement {
        let hint = |text: &str| ui::hint(text.to_string());
        let row = |name: &str, el: AnyElement| div().flex().items_center().gap(px(8.)).child(label(name)).child(div().flex_1().min_w_0().child(el));
        let tls = grpc::url_tls(&t.url.read(cx).text());
        let tls_seg = ui::segmented()
            .child(ui::segment("api-grpc-plain", "Plain", !tls).on_click(cx.listener(|v, _, _, cx| v.grpc_set_tls(false, cx))))
            .child(ui::segment("api-grpc-tls", "TLS", tls).on_click(cx.listener(|v, _, _, cx| v.grpc_set_tls(true, cx))));
        let proto = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(field(&t.grpc_proto)))
            .child(button("api-grpc-pick", "Choose…", Some("folder"), false).on_click(cx.listener(|v, _, _, cx| v.grpc_choose_proto(cx))));
        let current = t.req.grpc.method.clone();
        let (items, state): (Vec<(String, Act)>, AnyElement) = match (&t.grpc_schema, t.grpc_task.is_some()) {
            (_, true) => (Vec::new(), hint("Reading the services…").into_any_element()),
            (Some(Err(e)), _) => (Vec::new(), div().text_size(theme::text_md()).text_color(theme::danger()).child(e.clone()).into_any_element()),
            (Some(Ok((_, methods))), _) => {
                let items = methods
                    .iter()
                    .map(|m: &Method| {
                        let (path, kind) = (m.path.clone(), m.kind());
                        (format!("{}{}", method_label(&m.path), if kind == "unary" { String::new() } else { format!("  ({kind})") }), Rc::new(move |v: &mut ApiView, _: &mut Window, cx: &mut Context<ApiView>| v.grpc_pick(&path, kind, cx)) as Act)
                    })
                    .collect();
                (items, hint(&format!("{} methods", methods.len())).into_any_element())
            }
            (None, false) => (Vec::new(), hint("Load the services to pick a method.").into_any_element()),
        };
        let kind = t.req.grpc.method_type.as_str();
        let unsupported = kind == "client-streaming" || kind == "bidi-streaming";
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(row("Connection", tls_seg.into_any_element()))
            .child(row("Proto file", proto.into_any_element()))
            .child(row("Import folders", field(&t.grpc_imports).into_any_element()))
            .child(row(
                "Services",
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(button("api-grpc-load", if t.grpc_schema.is_some() { "Reload" } else { "Load" }, Some("refresh"), false).on_click(cx.listener(|v, _, _, cx| v.grpc_load(cx))))
                    .child(state)
                    .into_any_element(),
            ))
            .child(row("Method", opens(dropdown("api-grpc-method", if current.is_empty() { "Pick a method".to_string() } else { method_label(&current) }, None).max_w(px(420.)).justify_between(), items, cx).into_any_element()))
            .when(!kind.is_empty() && kind != "unary", |d| d.child(row("Call", div().text_color(if unsupported { theme::danger() } else { theme::fg() }).child(if unsupported { format!("{kind}: streaming from the client isn't supported") } else { kind.to_string() }).into_any_element())))
            .child(hint("The address above is host:port. TLS rewrites it to grpcs://. With no proto file the server is asked (reflection); a relative path starts from the collection's folder."))
            .into_any_element()
    }

    pub(super) fn render_grpc_message(&self, t: &ReqTab, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .h(px(420.))
            .child(div().flex().items_center().gap(px(6.)).child(div().flex_1().text_color(theme::fg_dim()).child("Message (JSON)")).child(button("api-grpc-fill", "Fill from method", Some("braces"), false).on_click(cx.listener(|v, _, _, cx| v.grpc_fill(cx)))))
            .child(code_box(&t.body_text))
            .child(ui::hint("Sent as protobuf through the method's message type. {{variables}} work. Metadata is under Metadata."))
            .into_any_element()
    }

    fn grpc_set_tls(&mut self, tls: bool, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        let url = grpc::set_tls(&t.url.read(cx).text(), tls);
        t.url.update(cx, |e, cx| e.set_text(&url, cx));
    }

    fn grpc_pick(&mut self, path: &str, kind: &str, cx: &mut Context<Self>) {
        if let Body_::Req(t) = &mut self.body {
            t.req.grpc.method = path.to_string();
            t.req.grpc.method_type = kind.to_string();
        }
        self.touch(cx);
    }

    fn grpc_choose_proto(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose".into()) });
        let base = match &self.body {
            Body_::Req(t) => Self::grpc_base(t, &self.roots),
            _ => None,
        };
        cx.spawn(async move |this, cx| {
            let Some(path) = rx.await.ok().and_then(|r| r.ok()).flatten().and_then(|p| p.into_iter().next()) else { return };
            // Inside the collection's folder it's kept relative, so the file works on another machine.
            let shown = base.as_deref().and_then(|b| path.strip_prefix(b).ok()).unwrap_or(&path).to_string_lossy().to_string();
            this.update(cx, |v, cx| {
                if let Body_::Req(t) = &mut v.body {
                    t.grpc_proto.update(cx, |e, cx| e.set_text(&shown, cx));
                    t.grpc_schema = None;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads the services from the `.proto` file, or asks the server.
    pub(super) fn grpc_load(&mut self, cx: &mut Context<Self>) {
        let (_, env, global) = self.envs();
        let roots = self.roots.clone();
        let Body_::Req(t) = &mut self.body else { return };
        let req = Self::gather(t, cx);
        let coll = t.coll.as_ref().and_then(|id| find_coll(&roots, id));
        let env = env.map(|e| api::with_secrets(&e));
        let global = global.map(|g| api::with_secrets(&g));
        let folders = coll.as_ref().map(|c| run::chain(c, &req.id)).unwrap_or_default();
        let inner: Vec<&api::Folder> = folders.iter().rev().copied().collect();
        let rows: Vec<&[Row]> = inner.iter().map(|f| f.vars.as_slice()).collect();
        let vars = api::vars::Vars::new(&rows, env.as_ref(), global.as_ref()).with_request(&req.bru.pre_vars);
        let ready = send::prepare(&req, &inner, &vars);
        if req.grpc.proto.is_empty() && req.url.is_empty() {
            t.grpc_schema = Some(Err("Type the server's address, or pick a .proto file.".into()));
            cx.notify();
            return;
        }
        let work = crate::db::engine::run(grpc::load(ready, req.grpc.clone(), Self::grpc_base(t, &roots)));
        t.grpc_schema = None;
        t.grpc_task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Body_::Req(t) = &mut v.body {
                    t.grpc_task = None;
                    t.grpc_schema = Some(r.map(|p| {
                        let methods = grpc::methods(&p);
                        (p, methods)
                    }));
                    // One method: nothing to pick.
                    if let Some(Ok((_, m))) = &t.grpc_schema
                        && t.req.grpc.method.is_empty()
                        && m.len() == 1
                    {
                        t.req.grpc.method = m[0].path.clone();
                        t.req.grpc.method_type = m[0].kind().to_string();
                        t.dirty = true;
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Puts a template for the method's message in the editor.
    fn grpc_fill(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        let text = match &t.grpc_schema {
            Some(Ok((pool, _))) => grpc::template_for(pool, &t.req.grpc.method),
            _ => Err("Load the services first (Service tab).".to_string()),
        };
        match text {
            Ok(text) => {
                t.body_text.update(cx, |e, cx| e.set_text(&text, cx));
                self.status = None;
            }
            Err(e) => self.status = Some(Err(e)),
        }
        cx.notify();
    }
}
