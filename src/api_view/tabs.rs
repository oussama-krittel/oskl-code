use super::*;

impl ApiView {
    /// A send from history: the request as it was written, the answer as it came, read-only.
    pub(super) fn visit_tab(&mut self, visit: api::Visit, cx: &mut Context<Self>) -> ReqTab {
        let det = if visit.detail { api::visit_detail(&visit.id) } else { None };
        let has_detail = det.is_some();
        let det = det.unwrap_or_else(|| api::VisitDetail { status: visit.status, ms: visit.ms, size: visit.size, sent_method: visit.request.method.clone(), sent_url: visit.request.url.clone(), ..Default::default() });
        let mut t = self.req_tab(visit.coll.clone(), None, visit.request.clone(), true, cx);
        let editors = [&t.name, &t.url, &t.body_text, &t.gql_vars, &t.binary, &t.pre, &t.post, &t.docs, &t.s_timeout, &t.s_max, &t.s_proxy, &t.s_noproxy, &t.s_cert, &t.s_cert_pass, &t.s_ca, &t.ws_msg, &t.grpc_proto, &t.grpc_imports];
        let rows = [&t.params, &t.path, &t.headers, &t.form, &t.multipart].into_iter().flat_map(|k| k.rows.iter()).flat_map(|r| [&r.key, &r.value, &r.desc]);
        let more = t.tests.iter().flat_map(|r| [&r.path, &r.value]).chain(t.vars.iter().flat_map(|r| [&r.var, &r.path]));
        for e in editors.into_iter().chain(rows).chain(more) {
            e.update(cx, |e, _| e.read_only = true);
        }
        t.auth.freeze(cx);
        if has_detail && det.error.is_none() {
            let body = if det.body_b64 { crate::util::unbase64(&det.body).unwrap_or_default() } else { det.body.clone().into_bytes() };
            let r = send::Response {
                status: det.status,
                reason: det.reason.clone(),
                version: det.version.clone(),
                headers: det.headers.clone(),
                body,
                body_file: None,
                size: det.size,
                ms: det.ms,
                ttfb_ms: det.ttfb_ms,
                sent: send::Sent { method: det.sent_method.clone(), url: det.sent_url.clone(), headers: det.sent_headers.clone(), body: det.sent_body.clone() },
                redirects: det.redirects.clone(),
            };
            let ct = r.content_type();
            let image = if ct.starts_with("image/") && !det.truncated {
                let ext = ct.trim_start_matches("image/").split([';', '+']).next().unwrap_or("png").to_string();
                let p = std::env::temp_dir().join(format!("oskl-image-{}.{ext}", api::new_id()));
                std::fs::write(&p, &r.body).ok().map(|_| p)
            } else {
                None
            };
            let tests = det.tests.iter().map(|(name, pass, detail)| tests::Outcome { name: name.clone(), pass: *pass, detail: detail.clone() }).collect();
            let json = r.json().is_some();
            let resp = Resp { r, tests, logs: det.logs.clone(), missing: det.missing.clone(), image, pretty: true, json };
            Self::show_body(&t.resp_body, &resp, cx);
            t.resp = Some(resp);
            Self::show_meta(&t, cx);
        } else if let Some(e) = &det.error {
            t.error = Some(if det.logs.is_empty() { e.clone() } else { format!("{e}\n\n{}", det.logs.join("\n")) });
        } else if !has_detail {
            t.error = Some("Only the request was kept for this send (it's from before history kept answers).".into());
        }
        if has_detail {
            t.section = Section::Used;
        }
        t.hist = Some(Box::new((visit, det)));
        t
    }

    pub(super) fn req_tab(&mut self, coll: Option<String>, folder: Option<String>, r: api::Request, saved: bool, cx: &mut Context<Self>) -> ReqTab {
        let name = input("Request name", &r.name, cx);
        let url = input("https://api.example.com/items  —  or paste a cURL command", &r.url, cx);
        let (text, vars) = match &r.body {
            Body::Json { text } | Body::Xml { text } | Body::Text { text } | Body::Html { text } => (text.clone(), String::new()),
            Body::Graphql { query, variables } => (query.clone(), variables.clone()),
            _ => (String::new(), String::new()),
        };
        let body_text = code_editor(&text, if matches!(r.body, Body::Graphql { .. }) { "" } else { body_lang(&r.body) }, cx);
        let gql_vars = code_editor(&vars, "json", cx);
        let (form_rows, mp_rows, bin) = match &r.body {
            Body::Form { rows } => (rows.clone(), Vec::new(), String::new()),
            Body::Multipart { rows } => (Vec::new(), rows.clone(), String::new()),
            Body::Binary { path } => (Vec::new(), Vec::new(), path.clone()),
            _ => (Vec::new(), Vec::new(), String::new()),
        };
        let params_rows = if r.params.is_empty() { send::query_rows(&r.url) } else { r.params.clone() };
        let path_rows = {
            let mut rows = r.path_params.clone();
            for n in send::path_param_names(&r.url) {
                if !rows.iter().any(|p| p.key == n) {
                    rows.push(Row::new(&n, ""));
                }
            }
            rows
        };
        let s = r.settings.clone();
        let mut t = ReqTab {
            coll,
            folder,
            saved,
            dirty: false,
            name,
            url,
            params: make_kv(KvId::Params, &params_rows, cx),
            path: Kv { id: KvId::Path, rows: path_rows.iter().map(|p| kv_row(KvId::Path, p, cx)).collect(), desc: false },
            headers: make_kv(KvId::Headers, &r.headers, cx),
            req_vars: make_kv(KvId::ReqVars, &r.bru.pre_vars, cx),
            body_text,
            gql_vars,
            form: make_kv(KvId::Form, &form_rows, cx),
            multipart: make_kv(KvId::Multipart, &mp_rows, cx),
            binary: input("/path/to/file", &bin, cx),
            auth: AuthEd::new(&r.auth, true, cx),
            tests: Vec::new(),
            vars: Vec::new(),
            pre: code_editor(&r.pre_script, "js", cx),
            post: code_editor(&r.post_script, "js", cx),
            docs: cx.new(|cx| {
                let mut e = Editor::new(EditorMode::Full, cx);
                e.set_text(&r.docs, cx);
                e
            }),
            s_timeout: input("30000", &s.timeout_ms.to_string(), cx),
            s_max: input("10", &s.max_redirects.to_string(), cx),
            s_proxy: input("System settings (or http://host:port, socks5://…, none)", &s.proxy, cx),
            s_noproxy: input("localhost, .internal", &s.no_proxy, cx),
            s_cert: input("/path/to/client.p12", &s.client_cert, cx),
            s_cert_pass: input("Certificate password", &s.client_cert_pass, cx),
            s_ca: input("/path/to/ca.pem", &s.ca_cert, cx),
            section: if r.kind == Kind::Grpc { Section::Grpc } else if r.body != Body::None && r.method != "GET" { Section::Body } else { Section::Params },
            code_lang: 0,
            code: code_editor("", "", cx),
            resp: None,
            resp_body: cx.new(|cx| {
                let mut e = Editor::new(EditorMode::Full, cx);
                e.read_only = true;
                e
            }),
            resp_headers: text_view(cx),
            resp_cookies: text_view(cx),
            resp_filter: input("Filter with a JSONPath, like $.items[*].id", "", cx),
            filter_note: None,
            resp_section: RespSection::Body,
            compare_with: None,
            compare: None,
            example_open: None,
            example_body: text_view(cx),
            error: None,
            sending: None,
            live: None,
            ws_msg: code_editor("", "json", cx),
            grpc_proto: input("A .proto file, or empty to ask the server (reflection)", &r.grpc.proto, cx),
            grpc_imports: input("Folders the .proto imports from, separated by commas", &r.grpc.imports.join(", "), cx),
            grpc_schema: None,
            grpc_task: None,
            schema: None,
            schema_task: None,
            stacked: false,
            live_scroll: ScrollHandle::new(),
            split: last_split(),
            split_drag: None,
            split_area: Default::default(),
            req: r.clone(),
            hist: None,
        };
        t.s_cert_pass.update(cx, |e, _| e.secret = true);
        t.code.update(cx, |e, _| e.read_only = true);
        for test in &r.tests {
            let row = self.test_row(test, cx);
            t.tests.push(row);
        }
        for sv in &r.set_vars {
            let row = self.var_row(sv, cx);
            t.vars.push(row);
        }
        // Typing anywhere marks it changed; the URL and Params follow each other.
        let mut subs = Vec::new();
        subs.push(cx.subscribe(&t.url, |v: &mut ApiView, _, ev: &EditorEvent, cx| match ev {
            EditorEvent::Changed => v.url_changed(cx),
            EditorEvent::Submit => v.send(cx),
            _ => {}
        }));
        for e in [&t.name, &t.body_text, &t.gql_vars, &t.binary, &t.pre, &t.post, &t.docs, &t.s_timeout, &t.s_max, &t.s_proxy, &t.s_noproxy, &t.s_cert, &t.s_cert_pass, &t.s_ca, &t.grpc_proto, &t.grpc_imports] {
            subs.push(cx.subscribe(e, |v: &mut ApiView, _, ev: &EditorEvent, cx| {
                if matches!(ev, EditorEvent::Changed) {
                    v.touch(cx);
                }
            }));
        }
        subs.push(cx.subscribe(&t.resp_filter, |v: &mut ApiView, f, ev: &EditorEvent, cx| match ev {
            EditorEvent::Changed => v.apply_filter(cx),
            // Esc empties it.
            EditorEvent::Cancel => f.update(cx, |e, cx| e.set_text("", cx)),
            _ => {}
        }));
        subs.push(cx.subscribe(&t.ws_msg, |v: &mut ApiView, _, ev: &EditorEvent, cx| {
            if matches!(ev, EditorEvent::Submit) {
                v.ws_send(cx);
            }
        }));
        self._subs.extend(subs);
        t
    }

    pub(super) fn test_row(&mut self, t: &Test, cx: &mut Context<Self>) -> TestRow {
        let path = input("$.data.id  or a header's name", &t.path, cx);
        let value = input("Value", &t.value, cx);
        let subs = [&path, &value].iter().map(|e| cx.subscribe(*e, |v: &mut ApiView, _, ev: &EditorEvent, cx| {
            if matches!(ev, EditorEvent::Changed) {
                v.touch(cx);
            }
        })).collect();
        TestRow { on: t.on, what: t.what.clone(), op: t.op.clone(), path, value, _subs: subs }
    }

    pub(super) fn var_row(&mut self, s: &SetVar, cx: &mut Context<Self>) -> VarRow {
        let var = input("Variable", &s.var, cx);
        let path = input("$.token", &s.path, cx);
        let subs = [&var, &path].iter().map(|e| cx.subscribe(*e, |v: &mut ApiView, _, ev: &EditorEvent, cx| {
            if matches!(ev, EditorEvent::Changed) {
                v.touch(cx);
            }
        })).collect();
        VarRow { on: s.on, from: s.from.clone(), scope: s.scope.clone(), var, path, _subs: subs }
    }

    pub(super) fn env_tab(&mut self, e: Environment, cx: &mut Context<Self>) -> EnvTab {
        let full = api::with_secrets(&e);
        let name = input("Environment name", &e.name, cx);
        let dotenv = input("/path/to/.env (optional)", &e.dotenv, cx);
        for ed in [&name, &dotenv] {
            let s = cx.subscribe(ed, |v: &mut ApiView, _, ev: &EditorEvent, cx| {
                if matches!(ev, EditorEvent::Changed) {
                    v.touch(cx);
                }
            });
            self._subs.push(s);
        }
        EnvTab { vars: make_kv(KvId::Vars, &full.vars, cx), env: e, name, dotenv, dirty: false }
    }

    pub(super) fn folder_tab(&mut self, c: Collection, folder: String, cx: &mut Context<Self>) -> FolderTab {
        let f = c.root.find(&folder).cloned().unwrap_or_default();
        let is_root = folder == c.root.id;
        let name = input("Name", &f.name, cx);
        let pre = code_editor(&f.pre_script, "js", cx);
        let post = code_editor(&f.post_script, "js", cx);
        let remote = if is_root { api::remote::remote_of(&c).unwrap_or_default() } else { Default::default() };
        let remote_url = input("https://api.example.com/openapi.json", &remote.url, cx);
        let remote_cookies = input("session=…; other=…", &remote.cookies, cx);
        for ed in [&name, &pre, &post, &remote_url, &remote_cookies] {
            let s = cx.subscribe(ed, |v: &mut ApiView, _, ev: &EditorEvent, cx| {
                if matches!(ev, EditorEvent::Changed) {
                    v.touch(cx);
                }
            });
            self._subs.push(s);
        }
        FolderTab {
            auth: AuthEd::new(&f.auth, !is_root, cx),
            headers: make_kv(KvId::FolderHeaders, &f.headers, cx),
            vars: make_kv(KvId::FolderVars, &f.vars, cx),
            pre_requests: f.pre_requests.clone(),
            coll: c,
            folder,
            name,
            pre,
            post,
            dirty: false,
            section: Section::Auth,
            remote_url,
            remote_headers: make_kv(KvId::RemoteHeaders, &remote.headers, cx),
            remote_cookies,
            fetching: None,
            remote_note: None,
        }
    }
}
