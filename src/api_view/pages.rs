//! The tabs that are not a request: an environment, a folder's settings, the collection runner, the cookie jar.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

impl ApiView {
    pub(super) fn render_env(&self, t: &EnvTab, cx: &mut Context<Self>) -> AnyElement {
        let (_, active, _) = self.envs();
        let is_active = active.as_ref().is_some_and(|a| a.id == t.env.id);
        let id = t.env.id.clone();
        div()
            .id("api-env-tab")
            .size_full()
            .overflow_y_scrollbar()
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(900.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(24.))
                    .py(px(24.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(ui::icon("globe", theme::fg_dim()).size(px(20.)))
                            .child(div().w(px(280.)).min_w(px(120.)).max_w_full().child(field(&t.name)))
                            .when(t.env.global, |d| d.child(ui::badge("global", theme::badge())))
                            .when(t.env.project.is_some() && t.env.dir.is_none(), |d| d.child(ui::badge("workspace", theme::badge())))
                            .when_some(t.env.dir.as_ref().and_then(|d| d.file_name()), |d, n| d.child(ui::badge(n.to_string_lossy().to_string(), theme::badge())))
                            .child(div().flex_1())
                            .when(!t.env.global, |d| {
                                d.child(button("api-env-activate", if is_active { "Active" } else { "Use this one" }, Some("check"), false).on_click(cx.listener(move |v, _, _, cx| {
                                    api::set_active_env(v.project().as_deref(), if is_active { None } else { Some(&id) });
                                    cx.emit(WsRequest::Api(ApiRequest::Changed));
                                    cx.notify();
                                })))
                            })
                            .child(button("api-env-save", "Save", Some("check"), true).on_click(cx.listener(|v, _, _, cx| v.save_now(None, cx))))
                            .when(!t.env.global, |d| d.child(button("api-env-delete", "Delete", Some("trash"), false).on_click(cx.listener(|v, _, _, cx| v.ask_delete_env(cx))))),
                    )
                    .child(ui::hint(if t.env.global {
                        "Global variables: seen by every request, under the active environment's."
                    } else {
                        "Use them as {{name}} in URLs, headers, bodies and auth. The lock keeps a value in your Keychain: the file (environments/<name>.bru in the collection) only has its name."
                    }))
                    .child(self.render_kv(&t.vars, cx))
                    .child(div().flex().items_center().gap(px(8.)).child(label(".env file")).child(div().flex_1().child(field(&t.dotenv))))
                    .child(ui::hint("Its KEY=value lines are variables too (read when sending)."))
                    .child(ui::hint(format!("Made fresh each time: {}", api::vars::DYNAMIC.iter().map(|(n, _)| format!("{{{{{n}}}}}")).collect::<Vec<_>>().join("  ")))),
            )
            .into_any_element()
    }

    pub(super) fn ask_delete_env(&mut self, cx: &mut Context<Self>) {
        let Body_::Env(t) = &self.body else { return };
        let env = t.env.clone();
        let weak = cx.entity().downgrade();
        cx.emit(WsRequest::Ask(crate::dialog::Ask {
            title: format!("Delete the environment “{}”?", env.name),
            detail: "Its variables (and secret values in the Keychain) are removed.".into(),
            buttons: vec!["Delete".into()],
            danger: true,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: Rc::new(move |_, _, cx: &mut App| {
                api::delete_environment(&env).ok();
                if let Some(v) = weak.upgrade() {
                    v.update(cx, |_, cx| {
                        cx.emit(WsRequest::Api(ApiRequest::Changed));
                        cx.emit(WsRequest::Api(ApiRequest::Close));
                    });
                }
            }),
        }));
    }

    pub(super) fn render_folder(&self, t: &FolderTab, cx: &mut Context<Self>) -> AnyElement {
        let is_root = t.folder == t.coll.root.id;
        let mut sections = vec![(Section::Auth, "Auth"), (Section::Headers, "Headers"), (Section::Vars, "Variables"), (Section::Scripts, "Scripts"), (Section::Params, "Send first")];
        if is_root {
            sections.push((Section::Remote, "Remote"));
        }
        let tabs = div().flex().flex_wrap().items_center().gap(px(2.)).border_b_1().border_color(theme::border()).children(sections.into_iter().map(|(s, name)| {
            sub_tab(format!("api-fsec-{name}"), name, None, t.section == s).on_click(cx.listener(move |v, _, _, cx| {
                if let Body_::Folder(t) = &mut v.body {
                    t.section = s;
                }
                cx.notify();
            }))
        }));
        let hint = |text: &str| ui::hint(text.to_string());
        let content: AnyElement = match t.section {
            Section::Auth => self.render_auth(&t.auth, AuthOwner::Folder, cx),
            Section::Headers => div().flex().flex_col().gap(px(6.)).child(self.render_kv(&t.headers, cx)).child(hint("Sent with every request inside.")).into_any_element(),
            Section::Vars => div().flex().flex_col().gap(px(6.)).child(self.render_kv(&t.vars, cx)).child(hint("Seen by every request inside; nearer folders and environments win.")).into_any_element(),
            Section::Remote => {
                let label = |text: &str| div().text_color(theme::fg_dim()).child(text.to_string());
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(hint("This collection comes from an OpenAPI or Postman file at a URL. Fetching it again updates the requests that came from it and removes those it no longer has; requests you added here stay."))
                    .child(label("URL"))
                    .child(div().debug_selector(|| "api-remote-url".into()).child(field(&t.remote_url)))
                    .child(label("Headers sent to fetch it"))
                    .child(self.render_kv(&t.remote_headers, cx))
                    .child(label("Cookies"))
                    .child(field(&t.remote_cookies))
                    .child(hint(&crate::keybindings::text("Kept in the Keychain, not in the collection's folder: they're often tokens.")))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(button("api-remote-fetch", if t.fetching.is_some() { "Fetching…" } else { "Fetch now" }, Some("refresh"), t.fetching.is_none()).when(t.fetching.is_some(), |d| d.opacity(0.6)).on_click(cx.listener(|v, _, _, cx| {
                                if !matches!(&v.body, Body_::Folder(t) if t.fetching.is_some()) {
                                    v.fetch_remote(cx);
                                }
                            })))
                            .when(t.fetching.is_none(), |d| {
                                d.children(t.remote_note.clone().map(|n| match n {
                                    Ok(m) => div().debug_selector(|| "api-remote-note".into()).text_color(theme::fg_dim()).child(m),
                                    Err(e) => div().debug_selector(|| "api-remote-note".into()).text_color(theme::danger()).child(e),
                                }))
                            }),
                    )
                    .children(t.fetching.clone().map(|(text, part)| {
                        div()
                            .debug_selector(|| "api-remote-progress".into())
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .max_w(px(420.))
                            .child(div().flex().items_center().gap(px(8.)).text_color(theme::fg_dim()).child(crate::pr_panel::spinner("api-remote-spin", 12.)).child(text))
                            .child(super::progress_bar(part))
                    }))
                    .when(t.fetching.is_none(), |d| {
                        d.children(api::remote::last_fetch(&t.coll).map(|(at, what)| hint(&format!("Last fetched {}: {what}.", super::local_stamp(at)))))
                    })
                    .into_any_element()
            }
            Section::Scripts => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_color(theme::fg_dim()).child("Pre-request, for every request inside"))
                .child(div().h(px(200.)).flex().child(code_box(&t.pre)))
                .child(div().text_color(theme::fg_dim()).child("Post-response, for every request inside"))
                .child(div().h(px(200.)).flex().child(code_box(&t.post)))
                .into_any_element(),
            _ => {
                // Requests sent before each one inside (a login, say).
                let mut all: Vec<(String, String, String)> = Vec::new();
                fn walk(f: &api::Folder, out: &mut Vec<(String, String, String)>) {
                    for r in &f.requests {
                        out.push((r.id.clone(), r.method.clone(), r.name.clone()));
                    }
                    for s in &f.folders {
                        walk(s, out);
                    }
                }
                walk(&t.coll.root, &mut all);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(hint("Checked requests are sent first, before each request inside (their Set Vars give it a token, say)."))
                    .children(all.into_iter().enumerate().map(|(i, (id, m, name))| {
                        let on = t.pre_requests.contains(&id);
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(check(format!("api-pre-{i}"), on).on_click(cx.listener(move |v, _, _, cx| {
                                if let Body_::Folder(t) = &mut v.body {
                                    if on {
                                        t.pre_requests.retain(|x| *x != id);
                                    } else {
                                        t.pre_requests.push(id.clone());
                                    }
                                }
                                v.touch(cx);
                            })))
                            .child(method_tag(&m))
                            .child(div().text_color(theme::fg()).child(name))
                    }))
                    .into_any_element()
            }
        };
        let (coll, folder) = (t.coll.id.clone(), t.folder.clone());
        div()
            .id("api-folder-tab")
            .size_full()
            .overflow_y_scrollbar()
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(900.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(24.))
                    .py(px(24.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(ui::icon(if is_root { "collection" } else { "folder" }, theme::fg_dim()).size(px(20.)))
                            .child(div().w(px(300.)).min_w(px(120.)).max_w_full().child(field(&t.name)))
                            .child(ui::hint(if is_root { "Collection" } else { "Folder" }))
                            .child(div().flex_1())
                            .child(button("api-folder-run", "Run", Some("play"), false).on_click(cx.listener(move |_, _, _, cx| cx.emit(WsRequest::Api(ApiRequest::Open(ApiOpen::Runner { coll: coll.clone(), folder: folder.clone() }))))))
                            .child(button("api-folder-save", "Save", Some("check"), true).on_click(cx.listener(|v, _, _, cx| v.save_now(None, cx)))),
                    )
                    .child(tabs)
                    .child(content),
            )
            .into_any_element()
    }

    pub(super) fn render_runner(&self, t: &RunnerTab, cx: &mut Context<Self>) -> AnyElement {
        let Some(folder) = t.coll.root.find(&t.folder) else { return div().into_any_element() };
        let mut reqs: Vec<(String, String, String)> = Vec::new();
        fn walk(f: &api::Folder, out: &mut Vec<(String, String, String)>) {
            for s in &f.folders {
                walk(s, out);
            }
            for r in &f.requests {
                out.push((r.id.clone(), r.method.clone(), r.name.clone()));
            }
        }
        walk(folder, &mut reqs);
        let total_pass: usize = t.rows.iter().map(|r| r.passed).sum();
        let total_fail: usize = t.rows.iter().map(|r| r.failed.len() + r.error.is_some() as usize).sum();
        let running = t.running.is_some();
        div()
            .id("api-runner")
            .size_full()
            .overflow_y_scrollbar()
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(980.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(24.))
                    .py(px(24.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(ui::icon("play", theme::fg_dim()).size(px(20.)))
                            .child(div().flex_1().text_size(theme::text_xl()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(format!("Run {}", folder.name)))
                            .child(button("api-run", if running { "Stop" } else { "Run" }, Some(if running { "stop" } else { "play" }), true).on_click(cx.listener(|v, _, _, cx| v.run_collection(cx)))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().text_color(theme::fg_dim()).child("Iterations"))
                            .child(div().w(px(70.)).child(field(&t.iterations)))
                            .child(div().text_color(theme::fg_dim()).child("Delay (ms)"))
                            .child(div().w(px(80.)).child(field(&t.delay)))
                            .child(div().text_color(theme::fg_dim()).child("Data"))
                            .child(div().flex_1().child(field(&t.data))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(check("api-run-stop-first", t.stop_on_failure).on_click(cx.listener(|v, _, _, cx| {
                                if let Body_::Runner(t) = &mut v.body {
                                    t.stop_on_failure = !t.stop_on_failure;
                                }
                                cx.notify();
                            })))
                            .child(div().text_color(theme::fg_dim()).child("Stop on the first failure")),
                    )
                    .child(
                        div().flex().flex_col().gap(px(2.)).child(div().text_size(theme::text_sm()).font_weight(FontWeight::MEDIUM).text_color(theme::fg_muted()).child("Requests, in order")).children(reqs.into_iter().enumerate().map(|(i, (id, m, name))| {
                            let on = !t.skip.contains(&id);
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .h(theme::row_h())
                                .child(check(format!("api-run-on-{i}"), on).on_click(cx.listener(move |v, _, _, cx| {
                                    if let Body_::Runner(t) = &mut v.body
                                        && !t.skip.remove(&id)
                                    {
                                        t.skip.insert(id.clone());
                                    }
                                    cx.notify();
                                })))
                                .child(method_tag(&m))
                                .child(div().text_color(if on { theme::fg() } else { theme::fg_muted() }).child(name))
                        })),
                    )
                    .when(!t.rows.is_empty(), |d| {
                        d.child(ui::hairline()).child(
                            div()
                                .flex()
                                .gap(px(16.))
                                .text_size(theme::text_md())
                                .child(div().text_color(theme::fg()).child(format!("{} sent", t.rows.len())))
                                .child(div().text_color(theme::success()).child(format!("{total_pass} passed")))
                                .child(div().text_color(if total_fail > 0 { theme::danger() } else { theme::fg_muted() }).child(format!("{total_fail} failed")))
                                .when_some(t.took, |d, ms| d.child(div().text_color(theme::fg_muted()).child(format!("in {}", format_ms(ms))))),
                        )
                    })
                    .children(t.rows.iter().enumerate().map(|(i, r)| {
                        div()
                            .id(("api-run-row", i))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .py(px(6.))
                            .border_b_1()
                            .border_color(theme::border())
                            // A failed one opens what was sent and what came back, like a visit in history.
                            .when_some(r.visit.clone(), |d, id| {
                                d.cursor_pointer().hover(|s| s.bg(theme::ghost_hover())).tooltip(ui::tooltip("See what was sent and what came back")).on_click(cx.listener(move |_, _, _, cx| cx.emit(WsRequest::Api(ApiRequest::Open(ApiOpen::Visit(id.clone()))))))
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(method_tag(&r.method))
                                    .child(div().flex_1().text_color(theme::fg()).child(r.name.clone()))
                                    .child(match r.status {
                                        Some(s) => ui::pill(s.to_string(), status_color(s)),
                                        None => ui::pill("failed", theme::danger()),
                                    })
                                    .child(div().w(px(70.)).text_color(theme::fg_muted()).child(format!("{} ms", r.ms)))
                                    .child(div().w(px(80.)).text_color(if r.failed.is_empty() { theme::success() } else { theme::danger() }).child(if r.passed + r.failed.len() == 0 { String::new() } else { format!("{}/{} ✓", r.passed, r.passed + r.failed.len()) })),
                            )
                            .when_some(r.error.clone(), |d, e| d.child(div().pl(px(44.)).text_size(theme::text_sm()).text_color(theme::danger()).child(e)))
                            .children(r.failed.iter().map(|f| div().pl(px(44.)).text_size(theme::text_sm()).text_color(theme::danger()).child(format!("✕ {f}"))))
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_cookies(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut jar = send::cookies();
        jar.sort_by(|a, b| (a.domain.as_str(), a.name.as_str()).cmp(&(b.domain.as_str(), b.name.as_str())));
        let mut domains: Vec<String> = jar.iter().map(|c| c.domain.clone()).collect();
        domains.dedup();
        div()
            .id("api-cookies")
            .size_full()
            .overflow_y_scrollbar()
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(900.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(24.))
                    .py(px(24.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(ui::icon("cookie", theme::fg_dim()).size(px(20.)))
                            .child(div().flex_1().text_size(theme::text_xl()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child("Cookies"))
                            .child(button("api-cookies-clear", "Delete all", Some("trash"), false).on_click(cx.listener(|_, _, _, cx| {
                                send::delete_cookie(None, None);
                                cx.notify();
                            }))),
                    )
                    .child(ui::hint("Cookies servers set are sent back to them, like a browser does. Session cookies last until the app quits."))
                    .when(jar.is_empty(), |d| d.child(div().text_color(theme::fg_dim()).child("No cookies yet.")))
                    .children(domains.into_iter().enumerate().map(|(di, d)| {
                        let dom = d.clone();
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().flex_1().text_color(theme::fg_bright()).font_weight(FontWeight::MEDIUM).child(d.clone()))
                                    .child(icon_btn(format!("api-cookie-dom-{di}"), "trash", "Delete this site's cookies").on_click(cx.listener(move |_, _, _, cx| {
                                        send::delete_cookie(Some(&dom), None);
                                        cx.notify();
                                    }))),
                            )
                            .children(jar.iter().filter(|c| c.domain == d).enumerate().map(|(ci, c)| {
                                let (dd, nn) = (c.domain.clone(), c.name.clone());
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .pl(px(12.))
                                    .py(px(4.))
                                    .text_size(theme::text_md())
                                    .child(div().w(px(180.)).text_color(theme::fg()).child(c.name.clone()))
                                    .child(ui::ellipsis().font_family(theme::mono_font()).text_color(theme::fg_dim()).child(c.value.clone()))
                                    .child(ui::hint(format!("{}{}{}", c.path, if c.secure { " · secure" } else { "" }, if c.expires == 0 { " · session".to_string() } else { String::new() })))
                                    .child(icon_btn(format!("api-cookie-{di}-{ci}"), "close", "Delete").on_click(cx.listener(move |_, _, _, cx| {
                                        send::delete_cookie(Some(&dd), Some(&nn));
                                        cx.notify();
                                    })))
                            }))
                    })),
            )
            .into_any_element()
    }
}
