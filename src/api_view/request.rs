//! A request tab: its address row, the sections (params, headers, auth, body, tests, scripts…) and the key/value tables.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

impl ApiView {
    pub(super) fn render_kv(&self, kv: &Kv, cx: &mut Context<Self>) -> AnyElement {
        let id = kv.id;
        let n = kv.rows.len();
        let fixed_keys = id == KvId::Path;
        let head = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(theme::row_h())
            .text_size(theme::text_sm())
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::fg_muted())
            .child(div().w(px(14.)))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(match id {
                KvId::Vars | KvId::FolderVars | KvId::ReqVars => "Variable",
                KvId::Headers | KvId::FolderHeaders | KvId::RemoteHeaders => "Header",
                KvId::Path => "Path parameter",
                _ => "Key",
            }))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child("Value"))
            .when(kv.desc, |d| d.child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child("Description")))
            .when(!kv.desc && id != KvId::Path, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("kv-{id:?}-desc")))
                        .debug_selector(move || format!("kv-{id:?}-desc"))
                        .flex_none()
                        .px(px(4.))
                        .rounded(theme::r_sm())
                        .font_weight(FontWeight::NORMAL)
                        .text_color(theme::fg_muted())
                        .hover(|s| s.text_color(theme::fg()).bg(theme::ghost_hover()))
                        .child("+ Description")
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Some(kv) = v.kv_mut(id) {
                                kv.desc = true;
                            }
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_none().w(px(if matches!(id, KvId::Multipart | KvId::Vars) { 74. } else { 22. })));
        let rows = kv.rows.iter().enumerate().map(|(i, r)| {
            let last = i + 1 == n && !fixed_keys;
            let blank = last && Kv::is_blank(r, cx);
            div()
                .group("kv-row")
                .flex()
                .items_center()
                .gap(px(4.))
                .h(theme::h_ctl())
                .child(if blank {
                    div().w(px(14.)).into_any_element()
                } else {
                    check(format!("kv-{id:?}-on-{i}"), r.on)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Some(kv) = v.kv_mut(id)
                                && let Some(r) = kv.rows.get_mut(i)
                            {
                                r.on = !r.on;
                            }
                            v.kv_changed(id, cx);
                        }))
                        .into_any_element()
                })
                .child(div().flex_1().min_w_0().child(if fixed_keys { div().h(theme::h_ctl()).flex().items_center().px(px(8.)).text_color(theme::fg()).child(r.key.read(cx).text()) } else { field(&r.key) }))
                .child(div().flex_1().min_w_0().child(field(&r.value)))
                .when(kv.desc, |d| d.child(div().flex_1().min_w_0().child(field(&r.desc))))
                .when(id == KvId::Multipart, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("kv-file-{i}")))
                            .w(px(46.))
                            .h(theme::row_h())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(theme::text_sm())
                            .rounded(theme::r_sm())
                            .bg(theme::ghost_fill())
                            .text_color(if r.flag { theme::fg() } else { theme::fg_dim() })
                            .hover(|s| s.bg(theme::ghost_hover()))
                            .tooltip(ui::tooltip("Send the value as text, or the file at that path"))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                if let Some(kv) = v.kv_mut(id)
                                    && let Some(r) = kv.rows.get_mut(i)
                                {
                                    r.flag = !r.flag;
                                }
                                v.touch(cx);
                            }))
                            .child(if r.flag { "File" } else { "Text" }),
                    )
                })
                .when(id == KvId::Vars, |d| {
                    let secret = r.flag;
                    d.child(
                        icon_btn(format!("kv-secret-{i}"), "lock", "Secret: kept in the Keychain, hidden here").when(secret, |d| d.bg(theme::accent_soft())).on_click(cx.listener(move |v, _, _, cx| {
                            if let Some(kv) = v.kv_mut(id)
                                && let Some(r) = kv.rows.get_mut(i)
                            {
                                r.flag = !r.flag;
                                let s = r.flag;
                                r.value.update(cx, |e, cx| {
                                    e.secret = s;
                                    cx.notify();
                                });
                            }
                            v.touch(cx);
                        })),
                    )
                })
                .child(if blank || fixed_keys {
                    div().w(theme::row_h()).into_any_element()
                } else {
                    icon_btn(format!("kv-{id:?}-del-{i}"), "trash", "Remove")
                        .invisible()
                        .group_hover("kv-row", |s| s.visible())
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Some(kv) = v.kv_mut(id)
                                && i < kv.rows.len()
                            {
                                kv.rows.remove(i);
                            }
                            v.kv_changed(id, cx);
                        }))
                        .into_any_element()
                })
        });
        div().flex().flex_col().gap(px(4.)).child(head).children(rows).into_any_element()
    }

    pub(super) fn render_auth(&self, a: &AuthEd, owner: AuthOwner, cx: &mut Context<Self>) -> AnyElement {
        let kinds: Vec<&str> = Auth::KINDS.iter().copied().filter(|k| a.allow_inherit || *k != "Inherit").collect();
        let kind_menu = pick(&kinds, move |v, k, cx| {
            if let Some(a) = v.auth_mut(owner) {
                a.kind = Auth::KINDS.iter().copied().find(|x| *x == k).unwrap_or("None");
            }
            v.touch(cx);
        });
        let row = |name: &str, key: &'static str| div().flex().items_center().gap(px(8.)).child(label(name)).child(div().flex_1().max_w(px(520.)).child(field(&a.f[key])));
        let toggle = |id: &'static str, text: &'static str, on: bool, set: fn(&mut AuthEd), cx: &mut Context<Self>| {
            div().flex().items_center().gap(px(8.)).child(label(text)).child(switch(id, on).on_click(cx.listener(move |v, _, _, cx| {
                if let Some(a) = v.auth_mut(owner) {
                    set(a);
                }
                v.touch(cx);
            })))
        };
        let mut body = div().flex().flex_col().gap(px(8.));
        match a.kind {
            "Inherit" => {
                let above = match (&self.body, owner) {
                    (Body_::Req(t), AuthOwner::Req) => self.inherited(t).1,
                    _ => None,
                };
                body = match above {
                    Some((auth, from)) => {
                        // A {{variable}} is shown; a value typed in is a secret.
                        let mask = |v: &str| if v.contains("{{") || v.is_empty() { v.to_string() } else { "••••••".into() };
                        let shown = match &auth {
                            Auth::Bearer { token, prefix } => format!("{prefix} {}", mask(token)),
                            Auth::Basic { user, .. } | Auth::Digest { user, .. } => format!("as {user}"),
                            Auth::Apikey { key, value, .. } => format!("{key}: {}", mask(value)),
                            _ => String::new(),
                        };
                        body.child(div().text_color(theme::fg_dim()).child(format!("Uses {} from {from}.", auth.kind())))
                            .when(!shown.trim().is_empty(), |d| d.child(div().px(px(8.)).py(px(4.)).rounded(theme::r_sm()).bg(theme::ghost_fill()).font_family(theme::mono_font()).text_color(theme::fg_muted()).child(shown)))
                            .child(
                                div().flex().child(
                                    ui::button("override-auth", "Change for this request", None, Btn::Secondary)
                                        .debug_selector(|| "override-auth".into())
                                        .tooltip(ui::tooltip("Start from it, and change it for this request only"))
                                        .on_click(cx.listener(move |v, _, _, cx| v.override_auth(auth.clone(), cx))),
                                ),
                            )
                    }
                    None => body.child(div().text_color(theme::fg_dim()).child(match owner {
                        AuthOwner::Req => "Uses the auth of the folder (or collection) it's in: none is set there.",
                        AuthOwner::Folder => "Uses the auth of the folder (or collection) above.",
                    })),
                };
            }
            "None" => body = body.child(div().text_color(theme::fg_dim()).child("No auth.")),
            "Basic" | "Digest" => body = body.child(row("Username", "user")).child(row("Password", "pass")),
            "Bearer" => body = body.child(row("Token", "token")).child(row("Prefix", "prefix")),
            "API Key" => {
                body = body.child(row("Key", "key")).child(row("Value", "value")).child(toggle("auth-apikey-query", "Send in the query", a.query, |a| a.query = !a.query, cx))
            }
            "AWS Signature" => {
                body = body.child(row("Access key", "access_key")).child(row("Secret key", "secret_key")).child(row("Region", "region")).child(row("Service", "service")).child(row("Session token", "session_token"))
            }
            "OAuth 2.0" => {
                let grants = ["client_credentials", "authorization_code", "password", "refresh_token"];
                let grant_menu = pick(&grants, move |v, g, cx| {
                    if let Some(a) = v.auth_mut(owner) {
                        a.grant = g.to_string();
                    }
                    v.touch(cx);
                });
                let g = a.grant.clone();
                body = body.child(div().flex().items_center().gap(px(8.)).child(label("Grant type")).child(opens(dropdown("auth-grant", g.replace('_', " "), None), grant_menu, cx)));
                if g == "authorization_code" {
                    body = body.child(row("Authorization URL", "auth_url")).child(div().flex().items_center().gap(px(8.)).child(label("Redirect URL")).child(div().flex_1().max_w(px(520.)).child(field(&a.redirect))));
                }
                body = body.child(row("Token URL", "token_url")).child(row("Client ID", "client_id")).child(row("Client secret", "client_secret"));
                if g == "password" {
                    body = body.child(row("Username", "username")).child(row("Password", "password"));
                }
                body = body.child(row("Scope", "scope")).child(row("Audience", "audience")).child(row("Header prefix", "prefix"));
                if g == "authorization_code" {
                    body = body.child(toggle("auth-pkce", "PKCE", a.pkce, |a| a.pkce = !a.pkce, cx));
                }
                body = body.child(toggle("auth-basic", "Client auth in a header", a.basic, |a| a.basic = !a.basic, cx));
                let status = a.token.clone();
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pl(px(160.))
                        .child(button("auth-get-token", if a.task.is_some() { "Getting token…" } else { "Get new token" }, Some("key"), true).on_click(cx.listener(move |v, _, _, cx| v.get_token(owner, cx))))
                        .child(button("auth-forget-token", "Forget token", None, false).on_click(cx.listener(move |v, _, _, cx| {
                            if let Some(a) = v.auth_mut(owner)
                                && let Auth::Oauth2(o) = a.gather(cx)
                            {
                                send::forget_token(&o);
                                a.token = Some(Ok("Forgotten: the next request gets a new one.".into()));
                            }
                            cx.notify();
                        }))),
                );
                if let Some(s) = status {
                    let (ok, text) = match s {
                        Ok(t) => (true, t),
                        Err(e) => (false, e),
                    };
                    body = body.child(div().pl(px(160.)).text_size(theme::text_md()).text_color(if ok { theme::success() } else { theme::danger() }).child(text));
                }
                body = body.child(div().pl(px(160.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(crate::keybindings::shown("Tokens are kept in your Keychain and refreshed when they expire.")));
            }
            _ => {}
        }
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex().items_center().gap(px(8.)).child(label("Type")).child(opens(dropdown("auth-kind", a.kind, None), kind_menu, cx)))
            .child(body)
            .into_any_element()
    }

    pub(super) fn get_token(&mut self, owner: AuthOwner, cx: &mut Context<Self>) {
        let (_, env, global) = self.envs();
        let Some(a) = self.auth_mut(owner) else { return };
        let Auth::Oauth2(o) = a.gather(cx) else { return };
        let env = env.map(|e| api::with_secrets(&e));
        let global = global.map(|g| api::with_secrets(&g));
        let vars = api::vars::Vars::new(&[], env.as_ref(), global.as_ref());
        let fake = api::Request { auth: Auth::Oauth2(o), ..Default::default() };
        let ready = send::prepare(&fake, &[], &vars);
        let Auth::Oauth2(o) = ready.auth else { return };
        let work = crate::db::engine::run(send::fetch_token(o, ready.settings));
        a.token = None;
        a.task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Some(a) = v.auth_mut(owner) {
                    a.task = None;
                    a.token = Some(r.map(|t| {
                        let tail: String = t.access.chars().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect();
                        format!("Got a token (…{tail}){}", if t.expires > 0 { format!(", valid for {} min", t.expires.saturating_sub(api::now_secs()) / 60) } else { String::new() })
                    }));
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn render_request(&self, t: &ReqTab, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let kind = t.req.kind;
        let method = match kind {
            Kind::Http => t.req.method.clone(),
            Kind::Websocket => "WS".into(),
            Kind::Sse => "SSE".into(),
            Kind::Grpc => "gRPC".into(),
        };
        let mut methods: Vec<&str> = api::METHODS.to_vec();
        methods.extend(["WS", "SSE", "gRPC"]);
        let method_menu = pick(&methods, |v, m, cx| {
            if let Body_::Req(t) = &mut v.body {
                match m {
                    "WS" => t.req.kind = Kind::Websocket,
                    "gRPC" => {
                        t.req.kind = Kind::Grpc;
                        t.req.method = "GET".into();
                        t.req.body = t.req.body.switch("JSON");
                        t.section = Section::Grpc;
                    }
                    "SSE" => {
                        t.req.kind = Kind::Sse;
                        t.req.method = "GET".into();
                    }
                    m => {
                        t.req.kind = Kind::Http;
                        t.req.method = m.to_string();
                    }
                }
                t.live = None;
            }
            v.touch(cx);
        });
        let (envs, active, _) = self.envs();
        let mut env_items: Vec<(String, Act)> = vec![(
            "No environment".into(),
            Rc::new(|v: &mut ApiView, _: &mut Window, cx: &mut Context<ApiView>| {
                api::set_active_env(v.project().as_deref(), None);
                cx.emit(WsRequest::Api(ApiRequest::Changed));
                cx.notify();
            }) as Act,
        )];
        for e in envs.iter().filter(|e| !e.global) {
            let id = e.id.clone();
            env_items.push((
                e.name.clone(),
                Rc::new(move |v: &mut ApiView, _: &mut Window, cx: &mut Context<ApiView>| {
                    api::set_active_env(v.project().as_deref(), Some(&id));
                    cx.emit(WsRequest::Api(ApiRequest::Changed));
                    cx.notify();
                }),
            ));
        }
        let live_on = t.live.as_ref().is_some_and(|l| l.connected);
        let (send_label, send_icon) = match (kind, t.sending.is_some(), live_on) {
            (_, true, _) => ("Cancel", "stop"),
            (Kind::Http, false, _) | (Kind::Grpc, false, false) => ("Send", "play"),
            (Kind::Grpc, false, true) => ("Cancel", "stop"),
            (_, false, true) => ("Disconnect", "stop"),
            (_, false, false) => ("Connect", "play"),
        };
        let where_ = t.coll.as_ref().and_then(|id| api::collections(&self.roots).into_iter().find(|c| c.id == *id)).map(|c| {
            let mut path: Vec<String> = c.root.chain_to(&t.req.id).iter().map(|f| f.name.clone()).collect();
            if path.is_empty() {
                path.push(c.name().to_string());
            }
            path.join(" / ")
        });
        let name_focused = t.name.read(cx).is_focused(window);
        let url_focused = t.url.read(cx).is_focused(window);
        let top = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(div().w(px(260.)).min_w(px(120.)).max_w_full().child(ui::field(t.name.clone(), name_focused).when(!name_focused, |d| d.border_color(gpui::transparent_black()).hover(|s| s.border_color(theme::border_input())))))
            .child(div().flex_1().min_w(px(60.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(match &where_ {
                Some(w) => format!("{w}{}", if t.dirty && t.saved { "  •  unsaved changes" } else { "" }),
                None => "Not saved yet".into(),
            }))
            .child(opens(dropdown("api-env", active.as_ref().map(|e| e.name.clone()).unwrap_or_else(|| "No environment".into()), None).h(theme::row_h()).px(px(8.)), env_items, cx))
            .child(self.history_button(&t.req.id, cx))
            .child(icon_btn("api-layout", if t.is_stacked() { "split" } else { "inline" }, if t.is_stacked() { "Response beside the request" } else { "Response below the request" }).on_click(cx.listener(|v, _, _, cx| {
                if let Body_::Req(t) = &mut v.body {
                    t.stacked = !t.stacked;
                }
                cx.notify();
            })));
        // In a narrow tab Send and Save go under the address (it keeps a readable width).
        let url_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(opens(dropdown("api-method", method.clone(), Some(method_color(&method))).h(theme::h_lg()).w(px(96.)).justify_between(), method_menu, cx))
            .child(div().flex_1().min_w(px(200.)).child(ui::field(t.url.clone(), url_focused).h(theme::h_lg())))
            .child(button("api-send", send_label, Some(send_icon), send_label == "Send" || send_label == "Connect").h(theme::h_lg()).child(div().text_size(theme::text_sm()).opacity(0.7).child(crate::keybindings::shown("⌘⏎"))).on_click(cx.listener(move |v, _, _, cx| {
                let busy = matches!(&v.body, Body_::Req(t) if t.sending.is_some() || t.live.as_ref().is_some_and(|l| l.connected));
                if busy { v.cancel(cx) } else { v.send(cx) }
            })))
            .child(
                button("api-save", "Save", Some("check"), false)
                    .h(theme::h_lg())
                    .on_mouse_down(MouseButton::Left, cx.listener(|v, ev: &MouseDownEvent, _, _| v.menu_at = Some(ev.position)))
                    .on_click(cx.listener(|v, _, _, cx| v.save_now(None, cx))),
            )
            .when(kind != Kind::Grpc, |d| d.child(button("api-copy-curl", "cURL", Some("copy"), false).h(theme::h_lg()).tooltip(ui::tooltip("Copy this request as a cURL command")).on_click(cx.listener(|v, _, _, cx| v.copy_curl(cx)))));
        let (top, url_bar) = match &t.hist {
            Some(h) => self.visit_header(&h.0, &h.1, &method, cx),
            None => (top.into_any_element(), url_bar.into_any_element()),
        };
        let count = |n: usize| (n > 0).then(|| n.to_string());
        let sections = [
            (Section::Params, "Params", count(t.params.rows(cx).iter().filter(|r| r.on).count() + t.path.rows.len())),
            (Section::Headers, "Headers", count(t.headers.rows(cx).iter().filter(|r| r.on).count())),
            (Section::Auth, "Auth", (t.auth.kind != "Inherit" && t.auth.kind != "None").then(|| "•".to_string())),
            (Section::Body, "Body", (t.req.body != Body::None).then(|| "•".to_string())),
            (Section::Tests, "Tests", count(t.tests.len())),
            (Section::Vars, "Vars", count(t.vars.len() + t.req_vars.rows(cx).len())),
            (Section::Scripts, "Scripts", (!t.pre.read(cx).text().trim().is_empty() || !t.post.read(cx).text().trim().is_empty()).then(|| "•".to_string())),
            (Section::Settings, "Settings", None),
            (Section::Code, "Code", None),
            (Section::Examples, "Examples", count(t.req.examples.len())),
            (Section::Docs, "Docs", None),
        ];
        // gRPC: the service first, the message and metadata under their own names; no Params, Tests…
        let sections: Vec<_> = if kind == Kind::Grpc {
            let names = |s: Section, n: &'static str| match s {
                Section::Body => "Message",
                Section::Headers => "Metadata",
                _ => n,
            };
            std::iter::once((Section::Grpc, "Service", None)).chain(sections.into_iter().filter(|(s, ..)| matches!(s, Section::Body | Section::Headers | Section::Auth | Section::Settings | Section::Docs)).map(|(s, n, c)| (s, names(s, n), c))).collect()
        } else {
            sections.into_iter().collect()
        };
        let sections: Vec<_> = match &t.hist {
            // History: what went out first, then the request as it was written.
            Some(h) => std::iter::once((Section::Used, "Sent", count(h.1.vars.len()))).chain(sections.into_iter().filter(|(s, ..)| !matches!(s, Section::Code | Section::Examples))).collect(),
            None => sections.into_iter().collect(),
        };
        // Settings, Code, Examples and Docs are used less: they wait under More.
        let more_kinds = [Section::Settings, Section::Code, Section::Examples, Section::Docs];
        let (more, main): (Vec<_>, Vec<_>) = sections.into_iter().partition(|(s, ..)| kind != Kind::Grpc && t.hist.is_none() && more_kinds.contains(s));
        let go = |s: Section, v: &mut ApiView, cx: &mut Context<ApiView>| {
            if let Body_::Req(t) = &mut v.body {
                t.section = s;
            }
            if s == Section::Code {
                v.refresh_code(cx);
            }
            cx.notify();
        };
        let more_tab = (!more.is_empty()).then(|| {
            let current = more.iter().find(|(s, ..)| *s == t.section).map(|(_, n, _)| *n);
            let n_more: usize = more.iter().filter_map(|(_, _, c)| c.as_ref().and_then(|c| c.parse::<usize>().ok())).sum();
            let items: Vec<(String, Act)> = more
                .iter()
                .map(|(s, name, c)| {
                    let s = *s;
                    let label = match c {
                        Some(c) if c != "•" => format!("{name}  {c}"),
                        _ => name.to_string(),
                    };
                    (label, Rc::new(move |v: &mut ApiView, _: &mut Window, cx: &mut Context<ApiView>| go(s, v, cx)) as Act)
                })
                .collect();
            sub_tab("api-sec-more", current.unwrap_or("More"), (current.is_none() && n_more > 0).then(|| n_more.to_string()), current.is_some())
                .child(ui::small_icon("chevron-down", theme::fg_muted()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        v.open_menu(ev.position, items.clone(), cx);
                    }),
                )
        });
        let tabs = div()
            .id("api-sections")
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .px(px(8.))
            .py(px(6.))
            .children(main.into_iter().map(|(s, name, c)| sub_tab(format!("api-sec-{name}"), name, c, t.section == s).on_click(cx.listener(move |v, _, _, cx| go(s, v, cx)))))
            .children(more_tab);
        let section = self.render_section(t, cx);
        let url_vars = if t.hist.is_none() { self.mark_and_chips(t, cx) } else { None };
        let resp_pane = self.render_response(t, window, cx);
        let missing = t.resp.as_ref().map(|r| r.missing.clone()).unwrap_or_default();
        let note = |text: String, color: gpui::Hsla| div().flex_none().px(px(12.)).py(px(4.)).text_size(theme::text_md()).text_color(color).child(text);
        let req_pane = pane_card()
            .flex_none()
            .when(t.is_stacked(), |d| d.h(gpui::relative(t.split)))
            .when(!t.is_stacked(), |d| d.w(gpui::relative(t.split)))
            .children(url_vars)
            .when(!missing.is_empty(), |d| {
                d.child(note(format!("Not set: {} (sent as written). Set them in an environment, the collection, or a script.", missing.iter().map(|m| format!("{{{{{m}}}}}")).collect::<Vec<_>>().join(", ")), theme::warning()))
            })
            .child(tabs)
            .child(div().id("api-sec-body").flex_1().min_h_0().overflow_y_scrollbar().px(px(12.)).pb(px(12.)).child(section));
        div()
            .flex()
            .flex_col()
            .size_full()
            // The name and the address go over both sides: the address is what is read most.
            .child(div().flex_none().min_h(px(38.)).px(px(8.)).py(px(3.)).flex().items_center().child(div().w_full().child(top)))
            .child(div().flex_none().min_h(px(48.)).px(px(8.)).pb(px(10.)).flex().items_center().border_b_1().border_color(theme::border()).child(div().w_full().child(url_bar)))
            .child({
                let stacked = t.is_stacked();
                let area = t.split_area.clone();
                // The divider: drag it to give either side more room.
                let divider = ui::splitter("api-split", !stacked, false)
                    .debug_selector(|| "api-split".into())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if let Body_::Req(t) = &mut v.body {
                                t.split_drag = Some((ev.position, t.split));
                            }
                        }),
                    )
                    .on_click(cx.listener(|v, ev: &gpui::ClickEvent, _, cx| {
                        // Double-click: back to halves.
                        if ev.click_count() >= 2
                            && let Body_::Req(t) = &mut v.body
                        {
                            t.split = 0.5;
                            LAST_SPLIT.store(0.5f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
                            cx.notify();
                        }
                    }));
                div()
                    .id("api-split-area")
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(stacked, |d| d.flex_col())
                    .child(gpui::canvas(move |b, _, _| area.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(req_pane)
                    .child(divider)
                    .child(resp_pane)
                    .on_mouse_move(cx.listener(|v, ev: &gpui::MouseMoveEvent, _, cx| {
                        let Body_::Req(t) = &mut v.body else { return };
                        let Some((p0, f0)) = t.split_drag else { return };
                        if ev.pressed_button != Some(MouseButton::Left) {
                            t.split_drag = None;
                            return;
                        }
                        let b = t.split_area.get();
                        let (moved, total) = if t.is_stacked() { (ev.position.y - p0.y, b.size.height) } else { (ev.position.x - p0.x, b.size.width) };
                        if total > px(1.) {
                            t.split = (f0 + moved / total).clamp(0.15, 0.85);
                            LAST_SPLIT.store(t.split.to_bits(), std::sync::atomic::Ordering::Relaxed);
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|v, _, _, _| {
                            if let Body_::Req(t) = &mut v.body {
                                t.split_drag = None;
                            }
                        }),
                    )
            })
            .into_any_element()
    }

    /// Where the request's variables come from: its collection's folders, the active environment, the global one.
    fn var_ctx(&self, t: &ReqTab, cx: &App) -> VarCtx {
        let (_, env, global) = self.envs();
        let folders = t.coll.as_ref().and_then(|id| find_coll(&self.roots, id)).map(|c| run::chain(&c, &t.req.id).into_iter().cloned().collect::<Vec<_>>()).unwrap_or_default();
        let rows: Vec<&[Row]> = folders.iter().rev().map(|f| f.vars.as_slice()).collect();
        let secret = env.iter().chain(global.iter()).flat_map(|e| e.vars.iter()).filter(|r| r.flag).map(|r| r.key.clone()).collect();
        VarCtx { vars: api::vars::Vars::new(&rows, env.as_ref(), global.as_ref()).with_request(&t.req_vars.rows(cx)), secret }
    }

    /// Marks the `{{variables}}` in an editor: hovering shows the value and where it comes from,
    /// those nothing sets are underlined, and `{{` suggests names. The names are added to `used`.
    fn mark_vars(&self, e: &Entity<Editor>, vc: &VarCtx, suggest: bool, used: &mut Vec<String>, cx: &mut Context<Self>) {
        let text = {
            let ed = e.read(cx);
            // A huge body isn't worth a look on every frame.
            if ed.buf.len() > 200_000 { String::new() } else { ed.text() }
        };
        let mut diags = Vec::new();
        for (row, col, end_col, name) in api::vars::refs(&text) {
            let (severity, message) = match vc.vars.describe(&name, &vc.secret) {
                Some((value, scope)) => (crate::editor::Severity::Info, format!("{{{{{name}}}}} = {value}\nFrom {}. To change it, click it in the row under the address.", scope_text(&scope))),
                None => (crate::editor::Severity::Warning, format!("{{{{{name}}}}} isn't set in the environment or the collection (a script may set it). It is sent as written.")),
            };
            if !used.contains(&name) {
                used.push(name);
            }
            diags.push(crate::editor::Diag { row, col, end_row: row, end_col, severity, message, source: "variable".into() });
        }
        let same = {
            let have = &e.read(cx).diagnostics;
            have.len() == diags.len() && have.iter().zip(&diags).all(|(a, b)| (a.row, a.col, a.end_col, a.severity, &a.message) == (b.row, b.col, b.end_col, b.severity, &b.message))
        };
        if !same {
            e.update(cx, |ed, cx| ed.set_diagnostics(diags, cx));
        }
        if suggest && e.read(cx).suggest.is_none() {
            let s = self.var_suggest.clone();
            e.update(cx, |ed, _| ed.suggest = Some(s));
        }
    }

    /// Marks the variables in every field of the request, and lists them as chips: neutral
    /// when something provides them, amber when nothing does. A chip changes its value.
    fn mark_and_chips(&self, t: &ReqTab, cx: &mut Context<Self>) -> Option<AnyElement> {
        let vc = self.var_ctx(t, cx);
        *self.var_names.borrow_mut() = vc.vars.names();
        let mut used: Vec<String> = Vec::new();
        self.mark_vars(&t.url, &vc, true, &mut used, cx);
        for kv in [&t.params, &t.path, &t.headers, &t.form, &t.multipart, &t.req_vars] {
            for r in &kv.rows {
                self.mark_vars(&r.key, &vc, true, &mut used, cx);
                self.mark_vars(&r.value, &vc, true, &mut used, cx);
            }
        }
        match &t.req.body {
            Body::Json { .. } | Body::Text { .. } => self.mark_vars(&t.body_text, &vc, true, &mut used, cx),
            Body::Xml { .. } | Body::Html { .. } => self.mark_vars(&t.body_text, &vc, false, &mut used, cx),
            Body::Graphql { .. } => {
                self.mark_vars(&t.body_text, &vc, true, &mut used, cx);
                self.mark_vars(&t.gql_vars, &vc, true, &mut used, cx);
            }
            Body::Binary { .. } => self.mark_vars(&t.binary, &vc, true, &mut used, cx),
            _ => {}
        }
        for name in AUTH_FIELDS {
            if let Some(e) = t.auth.f.get(name) {
                self.mark_vars(e, &vc, true, &mut used, cx);
            }
        }
        if used.is_empty() {
            return None;
        }
        let chips = used.into_iter().enumerate().map(|(i, name)| {
            let described = vc.vars.describe(&name, &vc.secret);
            let (color, tip) = match &described {
                Some((_, scope)) => (theme::fg_dim(), format!("From {}. Click to change its value.", scope_text(scope))),
                None => (theme::warning(), "Not set in the environment or the collection (a script may set it). Click to set it.".to_string()),
            };
            let (n, sel) = (name.clone(), format!("api-var-chip-{name}"));
            let shown = match &described {
                Some((value, _)) if value.chars().count() > 36 => format!("{}…", value.chars().take(35).collect::<String>()),
                Some((value, _)) if value.is_empty() => "empty".to_string(),
                Some((value, _)) => value.clone(),
                None => "not set".to_string(),
            };
            ui::pill(name.clone(), color)
                .child(div().font_family(theme::ui_font()).font_weight(FontWeight::NORMAL).text_color(if described.is_some() { theme::fg_muted() } else { theme::warning() }).child(shown))
                .gap(px(6.))
                .id(("api-url-var", i))
                .debug_selector(move || sel.clone())
                .font_family(theme::mono_font())
                .cursor_pointer()
                .tooltip(ui::tooltip_text(tip))
                .on_mouse_down(MouseButton::Left, cx.listener(move |v, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    v.edit_var(n.clone(), ev.position, window, cx);
                }))
        });
        Some(div().flex().flex_none().flex_wrap().items_center().gap(px(6.)).px(px(12.)).py(px(4.)).children(chips).into_any_element())
    }

    /// The box that changes a variable's value, opened from its chip.
    fn edit_var(&mut self, name: String, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Body_::Req(t) = &self.body else { return };
        let vc = self.var_ctx(t, cx);
        let found = vc.vars.get(&name);
        let scope = found.as_ref().map(|(_, s)| s.clone());
        // Only values that are kept in an environment or the collection can be changed here.
        if name.starts_with('$') || name.starts_with("process.env.") || matches!(scope.as_deref(), Some(".env" | "system" | "request")) {
            self.status = Some(Err(format!("{{{{{name}}}}} comes from {}: change it there.", scope_text(scope.as_deref().unwrap_or("dynamic")))));
            return cx.notify();
        }
        let input = input("Value", &found.map(|(v, _)| v).unwrap_or_default(), cx);
        let secret = vc.secret.contains(&name);
        input.update(cx, |e, cx| {
            e.secret = secret;
            e.select_range(0..e.text().chars().count(), cx);
        });
        let sub = cx.subscribe(&input, |v: &mut ApiView, _, ev: &EditorEvent, cx| match ev {
            EditorEvent::Submit => v.save_var_edit(true, cx),
            EditorEvent::Cancel => {
                v.var_edit = None;
                cx.notify();
            }
            _ => {}
        });
        let focus = input.read(cx).focus_target(cx);
        self.var_edit = Some(VarEdit { name, at, input, scope, _sub: sub });
        window.focus(&focus, cx);
        cx.on_next_frame(window, move |_, window, cx| window.focus(&focus, cx));
        cx.notify();
    }

    /// `here`: for this request only (its own variables, saved with it); else where the value
    /// is kept now.
    fn save_var_edit(&mut self, here: bool, cx: &mut Context<Self>) {
        let Some(ed) = self.var_edit.take() else { return };
        let value = ed.input.read(cx).text();
        if here || ed.scope.as_deref() == Some(api::vars::REQUEST_VARS) {
            return self.set_request_var(&ed.name, &value, cx);
        }
        self.status = Some(self.write_var(&ed.name, &value, cx).map(|place| format!("{{{{{}}}}} is now kept in {place}.", ed.name)));
        cx.emit(WsRequest::Api(ApiRequest::Changed));
        cx.notify();
    }

    /// Sets a variable for the open request only (saved with it, ⌘S).
    fn set_request_var(&mut self, name: &str, value: &str, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        let mut rows = t.req_vars.rows(cx);
        match rows.iter_mut().find(|r| r.key == name) {
            Some(r) => (r.value, r.on) = (value.to_string(), true),
            None => rows.push(Row::new(name, value)),
        }
        t.req_vars = make_kv(KvId::ReqVars, &rows, cx);
        self.status = Some(Ok(format!("{{{{{name}}}}} is set for this request only: see Vars.")));
        self.touch(cx);
    }

    /// Puts a value where the variable is set now (a folder, the collection, an environment), or
    /// in the active environment when nothing sets it. Says where.
    fn write_var(&self, name: &str, value: &str, cx: &App) -> Result<String, String> {
        let Body_::Req(t) = &self.body else { return Err("Open a request first.".into()) };
        let (_, env, global) = self.envs();
        let scope = self.var_ctx(t, cx).vars.get(name).map(|(_, s)| s);
        if matches!(scope.as_deref(), Some("collection" | "folder"))
            && let Some(mut c) = t.coll.as_ref().and_then(|id| find_coll(&self.roots, id))
        {
            let ids: Vec<String> = run::chain(&c, &t.req.id).iter().rev().map(|f| f.id.clone()).collect();
            for id in ids {
                if let Some(row) = c.root.find_mut(&id).and_then(|f| f.vars.iter_mut().find(|r| r.on && r.key == name)) {
                    row.value = value.to_string();
                    api::save_collection(&c)?;
                    return Ok("the collection's variables".to_string());
                }
            }
        }
        let target = match scope.as_deref() {
            Some("global") => global,
            Some(s) if env.as_ref().is_some_and(|e| e.name == s) => env,
            _ => env.or(global),
        };
        let target = target.ok_or("There's no environment to keep it in.")?;
        // The secrets are read back first: saving writes every one of them to the Keychain.
        let mut e = api::with_secrets(&target);
        match e.vars.iter_mut().find(|r| r.key == name) {
            Some(r) => r.value = value.to_string(),
            None => e.vars.push(Row::new(name, value)),
        }
        api::save_environment(&e)?;
        Ok(format!("the {} environment", e.name))
    }

    pub(super) fn render_var_edit(&self, ve: &VarEdit, cx: &mut Context<Self>) -> AnyElement {
        let mine = ve.scope.as_deref() == Some(api::vars::REQUEST_VARS);
        let note = match &ve.scope {
            Some(_) if mine => "Set for this request only.".to_string(),
            Some(s) => format!("Now from {}. Change it for this request only, or there for every request.", scope_text(s)),
            None => "Nothing sets it yet. Set it for this request only, or in the environment.".to_string(),
        };
        let there = match ve.scope.as_deref() {
            None => "In the environment".to_string(),
            Some("collection") => "In the collection".to_string(),
            Some("folder") => "In the folder".to_string(),
            Some("global") => "In Global".to_string(),
            Some(env) => format!("In {env}"),
        };
        let panel = ui::menu()
            .id("api-var-edit")
            .occlude()
            .w(px(340.))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.var_edit = None;
                cx.notify();
            }))
            .child(div().font_family(theme::mono_font()).text_color(theme::fg_bright()).child(format!("{{{{{}}}}}", ve.name)))
            .child(ui::hint(note))
            .child(ui::field(ve.input.clone(), true))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(button("api-var-edit-cancel", "Cancel", None, false).on_click(cx.listener(|v, _, _, cx| {
                        v.var_edit = None;
                        cx.notify();
                    })))
                    .when(!mine, |d| {
                        d.child(button("api-var-edit-there", &there, None, false).debug_selector(|| "api-var-edit-there".into()).on_click(cx.listener(|v, _, _, cx| v.save_var_edit(false, cx))))
                    })
                    .child(button("api-var-edit-save", if mine { "Save" } else { "This request only" }, None, true).debug_selector(|| "api-var-edit-save".into()).on_click(cx.listener(|v, _, _, cx| v.save_var_edit(true, cx)))),
            );
        deferred(anchored().position(ve.at).snap_to_window().child(panel)).with_priority(2).into_any_element()
    }

    /// A request's own history, from its clock button.
    pub(super) fn history_button(&self, req_id: &str, cx: &mut Context<Self>) -> AnyElement {
        let req_id = req_id.to_string();
        // No tooltip: it would sit over the list it opens.
        icon_btn("api-history", "clock", "")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let visits = api::history_of(&req_id);
                    let mut items: Vec<(String, Act)> = visits
                        .iter()
                        .take(100)
                        .map(|h| {
                            let id = h.id.clone();
                            let status = if h.status > 0 { h.status.to_string() } else { "—".into() };
                            let label = format!("{status:<4} {:<7} {:<16} {}", h.request.method, local_stamp(h.at), if h.status > 0 { format!("{} ms", h.ms) } else { String::new() });
                            (label, Rc::new(move |_: &mut ApiView, _: &mut Window, cx: &mut Context<ApiView>| cx.emit(WsRequest::Api(ApiRequest::Open(ApiOpen::Visit(id.clone()))))) as Act)
                        })
                        .collect();
                    if items.is_empty() {
                        items.push(("Not sent yet: each send shows here".into(), Rc::new(|_: &mut ApiView, _: &mut Window, _: &mut Context<ApiView>| {}) as Act));
                    }
                    v.open_menu(ev.position, items, cx);
                }),
            )
            .into_any_element()
    }

    /// A history tab's top: what was sent, when, how it went, and where to go from it.
    pub(super) fn visit_header(&self, visit: &api::Visit, det: &api::VisitDetail, method: &str, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let where_ = visit.coll.as_ref().and_then(|id| find_coll(&self.roots, id)).map(|c| {
            let mut path: Vec<String> = c.root.chain_to(&visit.req_id).iter().map(|f| f.name.clone()).collect();
            if path.is_empty() {
                path.push(c.name().to_string());
            }
            path.join(" / ")
        });
        let saved_exists = visit.coll.as_ref().and_then(|id| find_coll(&self.roots, id)).is_some_and(|c| api::load_request(&c, &visit.req_id).is_some());
        let mut bits = vec![format!("Sent {}", local_stamp(visit.at))];
        bits.push(where_.unwrap_or_else(|| "not saved".into()));
        bits.push(match &det.env {
            Some(e) => format!("environment: {e}"),
            None => "no environment".into(),
        });
        let (req, coll, rid) = (visit.request.clone(), visit.coll.clone(), visit.req_id.clone());
        let top = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(ui::pill("History", theme::fg_dim()))
            .child(ui::ellipsis().text_size(theme::text_md()).text_color(theme::fg_muted()).child(bits.join("  ·  ")))
            .when(saved_exists, |d| {
                d.child(button("api-visit-open", "Open request", Some("go-to-file"), false).on_click(cx.listener(move |_, _, _, cx| {
                    if let Some(c) = coll.clone() {
                        cx.emit(WsRequest::Api(ApiRequest::Open(ApiOpen::Request { coll: c, id: rid.clone() })));
                    }
                })))
            })
            .child(button("api-visit-again", "Send again…", Some("play"), false).on_click(cx.listener(move |_, _, _, cx| {
                let mut r = req.clone();
                r.id = api::new_id();
                cx.emit(WsRequest::Api(ApiRequest::Open(ApiOpen::New { coll: None, folder: None, req: Some(Box::new(r)) })));
            })))
            .into_any_element();
        let url = if det.sent_url.is_empty() { visit.request.url.clone() } else { det.sent_url.clone() };
        let m = if det.sent_method.is_empty() { method.to_string() } else { det.sent_method.clone() };
        let line = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(theme::h_lg())
            .px(px(8.))
            .rounded(theme::r_md())
            .bg(theme::bg_input())
            .border_1()
            .border_color(theme::border_input())
            .child(div().flex_none().font_family(theme::mono_font()).font_weight(FontWeight::SEMIBOLD).text_size(theme::text_md()).text_color(method_color(&m)).child(m))
            .child(ui::ellipsis().font_family(theme::mono_font()).text_size(theme::text_md()).text_color(theme::fg()).child(url))
            .when(det.status > 0, |d| d.child(ui::pill(format!("{} {}", det.status, det.reason), status_color(det.status))))
            .when(det.error.is_some(), |d| d.child(ui::pill("failed", theme::danger())))
            .when(det.status > 0, |d| d.child(ui::count(format!("{} ms · {}", det.ms, human_size(det.size)))))
            .into_any_element();
        (top, line)
    }

    /// History's "Sent": the environment, the variables used, and the request as it went out.
    pub(super) fn render_sent(&self, t: &ReqTab, _cx: &mut Context<Self>) -> AnyElement {
        let Some(h) = &t.hist else { return div().into_any_element() };
        let det = &h.1;
        let title = |s: &str| div().text_size(theme::text_sm()).font_weight(FontWeight::MEDIUM).text_color(theme::fg_muted()).child(s.to_string());
        let row = |i: usize, cells: Vec<String>, head: bool| {
            let n = cells.len();
            div()
                .id(SharedString::from(format!("api-sent-{}-{i}", if head { "h" } else { "r" })))
                .flex()
                .gap(px(12.))
                .py(px(4.))
                .border_b_1()
                .border_color(theme::border())
                .text_size(theme::text_md())
                .children(cells.into_iter().enumerate().map(move |(c, v)| {
                    let d = div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap();
                    let d = if c == 0 { d.w(px(170.)).flex_none() } else if c + 1 == n && n > 2 { d.w(px(110.)).flex_none() } else { d.flex_1() };
                    d.when(head, |d| d.text_color(theme::fg_muted()).font_weight(FontWeight::MEDIUM).text_size(theme::text_sm()))
                        .when(!head && c == 1, |d| d.font_family(theme::mono_font()).text_color(theme::fg()))
                        .when(!head && c != 1, |d| d.text_color(theme::fg_dim()))
                        .child(v)
                }))
        };
        let vars: Vec<AnyElement> = if det.vars.is_empty() {
            vec![div().text_size(theme::text_md()).text_color(theme::fg_dim()).child("No {{variables}} in this request.").into_any_element()]
        } else {
            std::iter::once(row(0, vec!["Name".into(), "Value".into(), "From".into()], true).into_any_element())
                .chain(det.vars.iter().enumerate().map(|(i, (k, v, from))| row(i + 1, vec![format!("{{{{{k}}}}}"), if from == "dynamic" { "(made when sent)".into() } else { v.clone() }, from.clone()], false).into_any_element()))
                .collect()
        };
        let headers: Vec<AnyElement> = det.sent_headers.iter().enumerate().map(|(i, (k, v))| row(i, vec![k.clone(), v.clone()], false).into_any_element()).collect();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pr(px(4.))
            .child(title("Environment"))
            .child(div().text_size(theme::text_md()).text_color(theme::fg()).child(det.env.clone().unwrap_or_else(|| "None".into())))
            .child(div().h(px(6.)))
            .child(title("Variables used"))
            .children(vars)
            .when(!det.missing.is_empty(), |d| d.child(div().text_size(theme::text_md()).text_color(theme::warning()).child(format!("Not set (sent as written): {}", det.missing.join(", ")))))
            .child(div().h(px(6.)))
            .child(title("Sent: variables and auth filled in"))
            .child(div().font_family(theme::mono_font()).text_size(theme::text_md()).text_color(theme::fg()).child(format!("{} {}", det.sent_method, det.sent_url)))
            .children(headers)
            .when(!det.sent_body.is_empty(), |d| {
                d.child(title("Body")).child(
                    div()
                        .p(px(8.))
                        .rounded(theme::r_sm())
                        .bg(theme::bg_input())
                        .font_family(theme::mono_font())
                        .text_size(theme::text_md())
                        .text_color(theme::fg())
                        .child(det.sent_body.chars().take(20_000).collect::<String>()),
                )
            })
            .child(div().h(px(6.)))
            .child(ui::hint("The other tabs show the request as it was written then. Tokens are kept short; secret variables aren't kept."))
            .into_any_element()
    }

    pub(super) fn refresh_code(&mut self, cx: &mut Context<Self>) {
        let (_, env, global) = self.envs();
        let roots = self.roots.clone();
        let Body_::Req(t) = &mut self.body else { return };
        let req = Self::gather(t, cx);
        // Secret values stay {{variables}} in code meant to be copied elsewhere.
        let coll = t.coll.as_ref().and_then(|id| find_coll(&roots, id));
        let (lang, ext) = codegen::LANGUAGES[t.code_lang];
        let code = codegen::code_for(lang, &req, coll.as_ref(), env.as_ref(), global.as_ref());
        let hl = match ext {
            "js" => "js",
            "py" => "py",
            "go" => "go",
            "rs" => "rs",
            "sh" => "sh",
            _ => "",
        };
        t.code.update(cx, |e, cx| {
            e.set_language(hl, cx);
            e.set_text(&code, cx);
        });
    }

    pub(super) fn render_section(&self, t: &ReqTab, cx: &mut Context<Self>) -> AnyElement {
        let hint = |text: &str| ui::hint(text.to_string());
        match t.section {
            Section::Used | Section::Remote => self.render_sent(t, cx),
            Section::Grpc => self.render_grpc(t, cx),
            Section::Body if t.req.kind == Kind::Grpc => self.render_grpc_message(t, cx),
            Section::Params => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(div().flex().flex_col().gap(px(4.)).child(div().text_color(theme::fg_dim()).child("Query parameters")).child(self.render_kv(&t.params, cx)))
                .when(!t.path.rows.is_empty(), |d| d.child(div().flex().flex_col().gap(px(4.)).child(div().text_color(theme::fg_dim()).child("Path parameters")).child(self.render_kv(&t.path, cx))))
                .child(hint("Use {{variable}} anywhere. :id or {id} in the URL's path adds a path parameter."))
                .into_any_element(),
            Section::Headers => {
                let (from_above, _) = self.inherited(t);
                let mine: HashSet<String> = t.headers.rows(cx).iter().filter(|r| r.on).map(|r| r.key.to_lowercase()).collect();
                let list: Vec<AnyElement> = from_above
                    .into_iter()
                    .enumerate()
                    .map(|(i, (row, from))| {
                        let changed = mine.contains(&row.key.to_lowercase());
                        div()
                            .id(("inherited-header", i))
                            .debug_selector({
                                let s = format!("inherited-header-{}", row.key);
                                move || s.clone()
                            })
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(theme::row_h())
                            .px(px(6.))
                            .rounded(theme::r_sm())
                            .hover(|s| s.bg(theme::ghost_hover()))
                            .child(div().w(gpui::relative(0.3)).flex_none().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(theme::fg_dim()).when(changed, |d| d.line_through()).child(row.key.clone()))
                            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(theme::fg_muted()).when(changed, |d| d.line_through()).child(row.value.clone()))
                            .child(div().flex_none().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(from))
                            .child(if changed {
                                div().flex_none().text_size(theme::text_sm()).text_color(theme::accent_text()).child("changed here").into_any_element()
                            } else {
                                ui::button(("override-header", i), "Change here", None, Btn::Ghost)
                                    .debug_selector({
                                        let s = format!("override-header-{}", row.key);
                                        move || s.clone()
                                    })
                                    .tooltip(ui::tooltip("Copy it into this request to send another value"))
                                    .on_click(cx.listener(move |v, _, _, cx| v.override_header(row.clone(), cx)))
                                    .into_any_element()
                            })
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.render_kv(&t.headers, cx))
                    .when(list.is_empty(), |d| d.child(hint("Folders' and the collection's headers are sent too (these win).")))
                    .when(!list.is_empty(), |d| {
                        d.child(div().pt(px(6.)).text_color(theme::fg_dim()).child("Also sent, from the folders and collection"))
                            .child(hint("One with the same name above is sent instead. Change here copies it into this request."))
                            .child(div().flex().flex_col().children(list))
                    })
                    .into_any_element()
            }
            Section::Auth => self.render_auth(&t.auth, AuthOwner::Req, cx),
            Section::Body => {
                let current = t.req.body.kind();
                let kinds = ui::segmented().flex_wrap().children(Body::KINDS.iter().map(|k| {
                    let on = *k == current;
                    let k2 = *k;
                    ui::segment(SharedString::from(format!("api-body-{k}")), *k, on)
                        .debug_selector(move || format!("api-body-{k2}"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Body_::Req(t) = &mut v.body {
                                t.req.body = t.req.body.switch(k2);
                                let lang = if matches!(t.req.body, Body::Graphql { .. }) { "" } else { body_lang(&t.req.body) };
                                t.body_text.update(cx, |e, cx| e.set_language(lang, cx));
                                if k2 == "JSON" && !t.headers.rows(cx).iter().any(|h| h.key.eq_ignore_ascii_case("content-type")) {
                                    // The type is sent by itself.
                                }
                            }
                            v.touch(cx);
                        }))
                }));
                let content: AnyElement = match &t.req.body {
                    Body::None => hint("This request has no body.").into_any_element(),
                    Body::Json { .. } | Body::Xml { .. } | Body::Text { .. } | Body::Html { .. } => div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .h(px(420.))
                        .child(code_box(&t.body_text))
                        .when(matches!(t.req.body, Body::Json { .. }), |d| {
                            d.child(div().flex().gap(px(6.)).child(button("api-format", "Format", Some("braces"), false).on_click(cx.listener(|v, _, _, cx| {
                                if let Body_::Req(t) = &mut v.body {
                                    let text = t.body_text.read(cx).text();
                                    match serde_json::from_str::<serde_json::Value>(&text) {
                                        Ok(j) => {
                                            let p = serde_json::to_string_pretty(&j).unwrap_or(text);
                                            t.body_text.update(cx, |e, cx| e.set_text(&p, cx));
                                            v.status = None;
                                        }
                                        Err(e) => v.status = Some(Err(format!("Not valid JSON: {e}"))),
                                    }
                                }
                                cx.notify();
                            }))))
                        })
                        .into_any_element(),
                    Body::Form { .. } => self.render_kv(&t.form, cx),
                    Body::Multipart { .. } => div().flex().flex_col().gap(px(6.)).child(self.render_kv(&t.multipart, cx)).child(hint("“File” sends the file at the path typed as the value.")).into_any_element(),
                    Body::Binary { .. } => div().flex().items_center().gap(px(8.)).child(div().flex_1().child(field(&t.binary))).child(button("api-binary-pick", "Choose…", Some("folder"), false).on_click(cx.listener(|v, _, _, cx| v.pick_file(cx)))).into_any_element(),
                    Body::Graphql { .. } => {
                        let schema = match &t.schema {
                            None if t.schema_task.is_some() => Some(hint("Asking the server for its schema…").into_any_element()),
                            None => None,
                            Some(Err(e)) => Some(div().text_size(theme::text_md()).text_color(theme::danger()).child(e.clone()).into_any_element()),
                            Some(Ok(ed)) => Some(div().flex().flex_col().gap(px(4.)).h(px(300.)).child(div().text_color(theme::fg_dim()).child("Schema")).child(code_box(ed)).into_any_element()),
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().flex().items_center().child(div().flex_1().text_color(theme::fg_dim()).child("Query")).child(button("api-schema", "Load schema", Some("refresh"), false).on_click(cx.listener(|v, _, _, cx| v.fetch_schema(cx)))))
                            .child(div().h(px(260.)).flex().child(code_box(&t.body_text)))
                            .child(div().text_color(theme::fg_dim()).child("Variables (JSON)"))
                            .child(div().h(px(110.)).flex().child(code_box(&t.gql_vars)))
                            .children(schema)
                            .into_any_element()
                    }
                };
                div().flex().flex_col().gap(px(8.)).child(kinds).child(content).into_any_element()
            }
            Section::Tests => {
                let rows = t.tests.iter().enumerate().map(|(i, r)| {
                    let what_menu = pick(&tests::WHATS, move |v, w, cx| {
                        if let Body_::Req(t) = &mut v.body
                            && let Some(r) = t.tests.get_mut(i)
                        {
                            r.what = w.to_string();
                        }
                        v.touch(cx);
                    });
                    let op_menu = pick(&tests::OPS, move |v, o, cx| {
                        if let Body_::Req(t) = &mut v.body
                            && let Some(r) = t.tests.get_mut(i)
                        {
                            r.op = o.to_string();
                        }
                        v.touch(cx);
                    });
                    let needs_path = matches!(r.what.as_str(), "header" | "json");
                    let schema = r.what == "schema";
                    let no_value = matches!(r.op.as_str(), "exists" | "not-exists") && !schema;
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(check(format!("api-test-on-{i}"), r.on).on_click(cx.listener(move |v, _, _, cx| {
                            if let Body_::Req(t) = &mut v.body
                                && let Some(r) = t.tests.get_mut(i)
                            {
                                r.on = !r.on;
                            }
                            v.touch(cx);
                        })))
                        .child(opens(dropdown(format!("api-test-what-{i}"), r.what.clone(), None).w(px(118.)).justify_between(), what_menu, cx))
                        .when(needs_path, |d| d.child(div().flex_1().min_w_0().child(field(&r.path))))
                        .when(!schema, |d| d.child(opens(dropdown(format!("api-test-op-{i}"), r.op.clone(), None).w(px(118.)).justify_between(), op_menu, cx)))
                        .when(!no_value, |d| d.child(div().flex_1().min_w_0().child(field(&r.value))))
                        .child(icon_btn(format!("api-test-del-{i}"), "trash", "Remove").on_click(cx.listener(move |v, _, _, cx| {
                            if let Body_::Req(t) = &mut v.body
                                && i < t.tests.len()
                            {
                                t.tests.remove(i);
                            }
                            v.touch(cx);
                        })))
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(rows)
                    .child(div().flex().child(button("api-test-add", "Add check", Some("plus"), false).on_click(cx.listener(|v, _, _, cx| {
                        let row = v.test_row(&Test::default(), cx);
                        if let Body_::Req(t) = &mut v.body {
                            t.tests.push(row);
                        }
                        v.touch(cx);
                    }))))
                    .child(hint("Checks run on every response, no code needed. json takes a JSONPath ($.items[0].id); schema takes a JSON Schema as its value. For more, write tc.test(…) in Scripts."))
                    .into_any_element()
            }
            Section::Vars => {
                let own = self.render_request_vars(t, cx);
                let rows = t.vars.iter().enumerate().map(|(i, r)| {
                    let from_menu = pick(&["json", "header", "cookie", "status", "body"], move |v, f, cx| {
                        if let Body_::Req(t) = &mut v.body
                            && let Some(r) = t.vars.get_mut(i)
                        {
                            r.from = f.to_string();
                        }
                        v.touch(cx);
                    });
                    let scope_menu = pick(&["environment", "global", "collection"], move |v, s, cx| {
                        if let Body_::Req(t) = &mut v.body
                            && let Some(r) = t.vars.get_mut(i)
                        {
                            r.scope = s.to_string();
                        }
                        v.touch(cx);
                    });
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(check(format!("api-var-on-{i}"), r.on).on_click(cx.listener(move |v, _, _, cx| {
                            if let Body_::Req(t) = &mut v.body
                                && let Some(r) = t.vars.get_mut(i)
                            {
                                r.on = !r.on;
                            }
                            v.touch(cx);
                        })))
                        .child(div().w(px(170.)).child(field(&r.var)))
                        .child(div().text_color(theme::fg_muted()).child("from"))
                        .child(opens(dropdown(format!("api-var-from-{i}"), r.from.clone(), None).w(px(90.)).justify_between(), from_menu, cx))
                        .when(matches!(r.from.as_str(), "json" | "header" | "cookie"), |d| d.child(div().flex_1().min_w_0().child(field(&r.path))))
                        .when(!matches!(r.from.as_str(), "json" | "header" | "cookie"), |d| d.child(div().flex_1()))
                        .child(div().text_color(theme::fg_muted()).child("into"))
                        .child(opens(dropdown(format!("api-var-scope-{i}"), r.scope.clone(), None).w(px(120.)).justify_between(), scope_menu, cx))
                        .child(icon_btn(format!("api-var-del-{i}"), "trash", "Remove").on_click(cx.listener(move |v, _, _, cx| {
                            if let Body_::Req(t) = &mut v.body
                                && i < t.vars.len()
                            {
                                t.vars.remove(i);
                            }
                            v.touch(cx);
                        })))
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(own)
                    .child(section_title("From the response", "Saved after each send, for the requests after it: {{name}}.").pt(px(12.)))
                    .children(rows)
                    .child(div().flex().child(button("api-var-add", "Add variable", Some("plus"), false).on_click(cx.listener(|v, _, _, cx| {
                        let row = v.var_row(&SetVar::default(), cx);
                        if let Body_::Req(t) = &mut v.body {
                            t.vars.push(row);
                        }
                        v.touch(cx);
                    }))))
                    .into_any_element()
            }
            Section::Scripts => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_color(theme::fg_dim()).child("Pre-request (JavaScript)"))
                .child(div().h(px(200.)).flex().child(code_box(&t.pre)))
                .child(div().text_color(theme::fg_dim()).child("Post-response (JavaScript)"))
                .child(div().h(px(220.)).flex().child(code_box(&t.post)))
                .child(hint("tc.request (url, method, headers, setHeader), tc.response (status, headers, json(), text(), time), tc.getVar / setVar / setEnvVar / setGlobalVar, tc.test(name, fn) with expect(x).to.equal(y), console.log. pm.* and Bruno's bru.getVar / setVar / getEnvVar / setEnvVar, req.getUrl / setUrl / setHeader / setBody and res.status / body / getHeader work too. {{process.env.NAME}} reads a .env file or the system. 5 s and 32 MB at most."))
                .into_any_element(),
            Section::Settings => {
                let s = &t.req.settings;
                let toggle = |id: &'static str, text: &'static str, on: bool, set: fn(&mut api::Settings), cx: &mut Context<Self>| {
                    div().flex().items_center().gap(px(8.)).child(label(text)).child(switch(id, on).on_click(cx.listener(move |v, _, _, cx| {
                        if let Body_::Req(t) = &mut v.body {
                            set(&mut t.req.settings);
                        }
                        v.touch(cx);
                    })))
                };
                let row = |name: &str, e: &Entity<Editor>, w: f32| div().flex().items_center().gap(px(8.)).child(label(name)).child(div().w(px(w)).child(field(e)));
                let http_menu = pick(&["auto", "1.1", "2"], |v, h, cx| {
                    if let Body_::Req(t) = &mut v.body {
                        t.req.settings.http = h.to_string();
                    }
                    v.touch(cx);
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(row("Timeout (ms)", &t.s_timeout, 120.))
                    .child(toggle("api-set-redirects", "Follow redirects", s.follow_redirects, |s| s.follow_redirects = !s.follow_redirects, cx))
                    .when(s.follow_redirects, |d| d.child(row("Most redirects", &t.s_max, 120.)))
                    .child(toggle("api-set-tls", "Check certificates", s.verify_tls, |s| s.verify_tls = !s.verify_tls, cx))
                    .child(toggle("api-set-encode", "Encode the URL", s.encode_url, |s| s.encode_url = !s.encode_url, cx))
                    .child(div().flex().items_center().gap(px(8.)).child(label("HTTP version")).child(opens(dropdown("api-set-http", s.http.clone(), None), http_menu, cx)))
                    .child(row("Proxy", &t.s_proxy, 420.))
                    .child(row("No proxy for", &t.s_noproxy, 420.))
                    .child(row("Client certificate", &t.s_cert, 420.))
                    .child(row("Its password", &t.s_cert_pass, 240.))
                    .child(row("Extra CA (PEM)", &t.s_ca, 420.))
                    .into_any_element()
            }
            Section::Code => {
                let langs: Vec<&str> = codegen::LANGUAGES.iter().map(|(l, _)| *l).collect();
                let menu = pick(&langs, |v, l, cx| {
                    if let Body_::Req(t) = &mut v.body {
                        t.code_lang = codegen::LANGUAGES.iter().position(|(x, _)| *x == l).unwrap_or(0);
                    }
                    v.refresh_code(cx);
                    cx.notify();
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(opens(dropdown("api-code-lang", codegen::LANGUAGES[t.code_lang].0, None), menu, cx))
                            .child(button("api-code-refresh", "Refresh", Some("refresh"), false).on_click(cx.listener(|v, _, _, cx| {
                                v.refresh_code(cx);
                                cx.notify();
                            })))
                            .child(button("api-code-copy", "Copy", Some("copy"), false).on_click(cx.listener(|v, _, _, cx| {
                                if let Body_::Req(t) = &v.body {
                                    cx.write_to_clipboard(ClipboardItem::new_string(t.code.read(cx).text()));
                                    v.status = Some(Ok("Copied.".into()));
                                }
                                cx.notify();
                            }))),
                    )
                    .child(div().h(px(420.)).flex().child(code_box(&t.code)))
                    .child(hint("Secret variables stay as {{name}}."))
                    .into_any_element()
            }
            Section::Examples => {
                let rows = t.req.examples.iter().enumerate().map(|(i, e)| {
                    let open = t.example_open == Some(i);
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(ui::pill(e.status.to_string(), status_color(e.status)))
                        .child(div().flex_1().min_w(px(120.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(theme::fg()).child(e.name.clone()))
                        .child(button(format!("api-example-view-{i}"), if open { "Hide" } else { "Show" }, Some("eye"), false).on_click(cx.listener(move |v, _, _, cx| {
                            if let Body_::Req(t) = &mut v.body {
                                t.example_open = if t.example_open == Some(i) { None } else { Some(i) };
                            }
                            v.show_example(cx);
                            cx.notify();
                        })))
                        .child(button(format!("api-example-compare-{i}"), "Compare", None, false).on_click(cx.listener(move |v, _, _, cx| {
                            if let Body_::Req(t) = &mut v.body {
                                t.compare_with = Some(i);
                                t.resp_section = RespSection::Compare;
                            }
                            v.refresh_compare(cx);
                            cx.notify();
                        })))
                        .child(icon_btn(format!("api-example-del-{i}"), "trash", "Remove").on_click(cx.listener(move |v, _, _, cx| v.delete_example(i, cx))))
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(rows)
                    .when(t.req.examples.is_empty(), |d| d.child(hint("None yet. The paperclip above a response keeps it here.")))
                    .when(t.example_open.is_some_and(|i| i < t.req.examples.len()), |d| d.child(div().h(px(320.)).flex().child(code_box(&t.example_body))))
                    .child(hint("Examples are saved with the request. “Compare” sets one against the response on the right."))
                    .into_any_element()
            }
            Section::Docs => div().flex().flex_col().gap(px(6.)).child(div().h(px(420.)).flex().child(code_box(&t.docs))).child(hint("Notes about this request (Markdown).")).into_any_element(),
        }
    }

    pub(super) fn pick_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn(async move |this, cx| {
            let Some(path) = rx.await.ok().and_then(|r| r.ok()).flatten().and_then(|p| p.into_iter().next()) else { return };
            this.update(cx, |v, cx| {
                if let Body_::Req(t) = &mut v.body {
                    t.binary.update(cx, |e, cx| e.set_text(&path.to_string_lossy(), cx));
                }
            })
            .ok();
        })
        .detach();
    }

}

impl ApiView {
    /// What the open request gets from the folders and collection it's in: their headers (the
    /// closest folder's wins), and the auth it inherits, each with where it's set.
    fn inherited(&self, t: &ReqTab) -> (Vec<(Row, String)>, Option<(Auth, String)>) {
        let (headers, auth, _) = self.from_above(t);
        (headers, auth)
    }

    /// The folders' and collection's headers, auth and variables the open request gets (the
    /// closest folder's wins), each with where it's set.
    #[allow(clippy::type_complexity)]
    fn from_above(&self, t: &ReqTab) -> (Vec<(Row, String)>, Option<(Auth, String)>, Vec<(Row, String)>) {
        let Some(c) = t.coll.as_ref().and_then(|id| find_coll(&self.roots, id)) else { return (Vec::new(), None, Vec::new()) };
        let mut chain: Vec<api::Folder> = c.root.chain_to(&t.req.id).into_iter().cloned().collect();
        if chain.is_empty() {
            // Not saved yet: the folders down to the one it's going to.
            fn path_to(f: &api::Folder, id: &str, out: &mut Vec<api::Folder>) -> bool {
                out.push(f.clone());
                if f.id == id || f.folders.iter().any(|s| path_to(s, id, out)) {
                    return true;
                }
                out.pop();
                false
            }
            if !path_to(&c.root, t.folder.as_deref().unwrap_or(&c.root.id), &mut chain) {
                chain = vec![c.root.clone()];
            }
        }
        let name = |f: &api::Folder| if f.id == c.root.id { format!("the collection {}", c.name()) } else { f.name.clone() };
        let (mut headers, mut vars): (Vec<(Row, String)>, Vec<(Row, String)>) = (Vec::new(), Vec::new());
        for f in &chain {
            for h in f.headers.iter().filter(|h| h.on && !h.key.trim().is_empty()) {
                headers.retain(|(r, _)| !r.key.eq_ignore_ascii_case(&h.key));
                headers.push((h.clone(), name(f)));
            }
            for v in f.vars.iter().filter(|v| v.on && !v.key.trim().is_empty()) {
                vars.retain(|(r, _)| r.key != v.key);
                vars.push((v.clone(), name(f)));
            }
        }
        let auth = chain.iter().rev().find(|f| !matches!(f.auth, Auth::Inherit)).map(|f| (f.auth.clone(), name(f)));
        (headers, auth.filter(|(a, _)| !matches!(a, Auth::None)), vars)
    }

    /// The Vars tab's top: the request's own variables, then those it gets from its folders
    /// and collection, each of which can be changed for it alone.
    fn render_request_vars(&self, t: &ReqTab, cx: &mut Context<Self>) -> AnyElement {
        let (_, _, above) = self.from_above(t);
        let mine: HashSet<String> = t.req_vars.rows(cx).iter().filter(|r| r.on).map(|r| r.key.clone()).collect();
        let list: Vec<AnyElement> = above
            .into_iter()
            .enumerate()
            .map(|(i, (row, from))| {
                let from = if from.starts_with("the collection ") { "Collection".to_string() } else { from };
                let changed = mine.contains(&row.key);
                // A secret's value isn't shown here.
                let value = if row.flag { "••••••".to_string() } else { row.value.clone() };
                div()
                    .id(("inherited-var", i))
                    .debug_selector({
                        let s = format!("inherited-var-{}", row.key);
                        move || s.clone()
                    })
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(theme::h_ctl())
                    .pl(px(26.))
                    .rounded(theme::r_sm())
                    .hover(|s| s.bg(theme::ghost_hover()))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().pl(px(8.)).text_color(theme::fg_dim()).when(changed, |d| d.line_through()).child(row.key.clone()))
                    .child(div().flex_1().min_w_0().pl(px(8.)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(theme::fg_muted()).when(changed, |d| d.line_through()).child(value))
                    .child(div().flex_none().max_w(px(140.)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(from))
                    .child(if changed {
                        div().flex_none().text_size(theme::text_sm()).text_color(theme::accent_text()).child("changed here").into_any_element()
                    } else {
                        let (k, val) = (row.key.clone(), if row.flag { String::new() } else { row.value.clone() });
                        ui::button(("override-var", i), "Change here", None, Btn::Ghost)
                            .debug_selector({
                                let s = format!("override-var-{}", row.key);
                                move || s.clone()
                            })
                            .tooltip(ui::tooltip("Set it for this request only"))
                            .on_click(cx.listener(move |v, _, _, cx| v.set_request_var(&k, &val, cx)))
                            .into_any_element()
                    })
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(section_title("This request", "Used instead of the same names set above it."))
            .child(self.render_kv(&t.req_vars, cx))
            .when(!list.is_empty(), |d| d.child(section_title("Inherited", "From its folders and collection. Change one for this request only.").pt(px(12.))).child(div().flex().flex_col().children(list)))
            .into_any_element()
    }

    /// Copies a header from above into the request, to send another value.
    fn override_header(&mut self, row: Row, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        let mut rows = t.headers.rows(cx);
        rows.push(Row { on: true, ..row });
        t.headers = make_kv(KvId::Headers, &rows, cx);
        self.touch(cx);
    }

    /// The request gets its own auth, starting from the one it inherited.
    fn override_auth(&mut self, auth: Auth, cx: &mut Context<Self>) {
        let ed = AuthEd::new(&auth, true, cx);
        let Body_::Req(t) = &mut self.body else { return };
        t.auth = ed;
        self.touch(cx);
    }
}
