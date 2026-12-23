//! A request tab's response card: status, body, headers, tests, timeline, and the live (WebSocket, SSE) log.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

impl ApiView {
    pub(super) fn render_response(&self, t: &ReqTab, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let pane = pane_card().flex_1().p(px(12.)).gap(px(8.));
        if let Some(l) = &t.live {
            return pane.child(self.render_live(t, l, cx)).into_any_element();
        }
        if let Some((started, _, _)) = &t.sending {
            return pane
                .items_center()
                .justify_center()
                .child(div().text_color(theme::fg_dim()).child(format!("Sending…  {:.1} s", started.elapsed().as_secs_f32())))
                .child(button("api-cancel", "Cancel", Some("stop"), false).on_click(cx.listener(|v, _, _, cx| v.cancel(cx))))
                .into_any_element();
        }
        let Some(resp) = &t.resp else {
            return pane
                .items_center()
                .justify_center()
                .gap(px(8.))
                .when_some(t.error.clone(), |d, e| {
                    d.child(div().id("api-error").max_w(px(560.)).max_h(px(400.)).overflow_y_scrollbar().p(px(8.)).rounded(theme::r_md()).bg(theme::bg_input()).text_size(theme::text_md()).text_color(theme::danger()).child(e))
                        .child(button("api-retry", if matches!(t.req.kind, Kind::Http | Kind::Grpc) { "Send again" } else { "Connect again" }, Some("play"), false).on_click(cx.listener(|v, _, _, cx| v.send(cx))))
                })
                .when(t.error.is_none(), |d| {
                    let (what, verb) = if t.req.kind == Kind::Http { ("its response", "send") } else if t.req.kind == Kind::Grpc { ("the reply", "send") } else { ("messages", "connect") };
                    d.child(ui::empty_state("api", "No response yet", format!("Press Send to see {what}.")).flex_none().pb_0().child(div().flex().items_center().gap(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(ui::kbd("⌘")).child(ui::kbd("↵")).child(verb)))
                })
                .into_any_element();
        };
        let r = &resp.r;
        let passed = resp.tests.iter().filter(|x| x.pass).count();
        let failed = resp.tests.len() - passed;
        let cookies: Vec<&str> = r.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).map(|(_, v)| v.as_str()).collect();
        let summary = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(crate::theme::h_header())
            .px(px(12.))
            .border_b_1()
            .border_color(theme::border())
            .whitespace_nowrap()
            .text_size(theme::text_sm())
            .text_color(theme::fg_muted())
            .child(ui::pill(format!("{} {}", r.status, r.reason), status_color(r.status)))
            .child(format!("{} ms", r.ms))
            .child(human_size(r.size))
            .child(r.version.clone())
            .child(div().flex_1())
            .when(!resp.tests.is_empty(), |d| d.child(ui::pill(format!("{passed} of {} tests pass", resp.tests.len()), if failed == 0 { theme::success() } else { theme::danger() })));
        let count = |n: usize| (n > 0).then(|| n.to_string());
        let tabs = [
            (RespSection::Body, "Body", None),
            (RespSection::Headers, "Headers", count(r.headers.len())),
            (RespSection::Cookies, "Cookies", count(cookies.len())),
            (RespSection::Tests, "Tests", (!resp.tests.is_empty()).then(|| format!("{passed}/{}", resp.tests.len()))),
            (RespSection::Timeline, "Timeline", None),
            (RespSection::Console, "Console", count(resp.logs.len())),
            (RespSection::Compare, "Compare", None),
        ];
        let tabs = div().id("api-resp-sections").flex().flex_1().min_w_0().overflow_x_scroll().items_center().gap(px(2.)).px(px(8.)).py(px(6.)).children(tabs.into_iter().map(|(s, name, c)| {
            sub_tab(format!("api-resp-{name}"), name, c, t.resp_section == s).on_click(cx.listener(move |v, _, _, cx| {
                if let Body_::Req(t) = &mut v.body {
                    t.resp_section = s;
                }
                if s == RespSection::Compare {
                    v.refresh_compare(cx);
                }
                cx.notify();
            }))
        }));
        // What can be done with the body, at the end of the tabs' row.
        let tools = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .pr(px(8.))
            .child(icon_btn("api-resp-pretty", "braces", if resp.pretty { "Show it as it came" } else { "Show it indented" }).when(resp.pretty, |d| d.bg(theme::accent_soft())).on_click(cx.listener(|v, _, _, cx| {
                if let Body_::Req(t) = &mut v.body
                    && let Some(r) = &mut t.resp
                {
                    r.pretty = !r.pretty;
                    Self::show_body(&t.resp_body, r, cx);
                }
                v.apply_filter(cx);
                cx.notify();
            })))
            .child(icon_btn("api-resp-copy", "copy", "Copy the body").on_click(cx.listener(|v, _, _, cx| {
                if let Body_::Req(t) = &v.body {
                    cx.write_to_clipboard(ClipboardItem::new_string(t.resp_body.read(cx).text()));
                    v.status = Some(Ok("Response copied.".into()));
                }
                cx.notify();
            })))
            .child(icon_btn("api-resp-save", "arrow-down", "Save to a file…").on_click(cx.listener(|v, _, _, cx| v.save_response(cx))))
            .when(t.hist.is_none(), |d| d.child(icon_btn("api-resp-example", "paperclip", "Keep this response with the request, as an example").on_click(cx.listener(|v, _, _, cx| v.save_example(cx)))));
        // Headers and cookies are text to select, and one button copies them all.
        let copy_meta = |ed: Entity<Editor>| {
            div().flex().flex_none().items_center().pr(px(8.)).child(icon_btn("api-resp-copy-all", "copy", "Copy all of it").on_click(cx.listener(move |v, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(ed.read(cx).text()));
                v.status = Some(Ok("Copied.".into()));
                cx.notify();
            })))
        };
        let tabs = div().flex().flex_none().items_center().child(tabs).map(|d| match t.resp_section {
            RespSection::Body => d.child(tools),
            RespSection::Headers => d.child(copy_meta(t.resp_headers.clone())),
            RespSection::Cookies => d.child(copy_meta(t.resp_cookies.clone())),
            _ => d,
        });
        let kv_list = |rows: Vec<(String, String)>| {
            div().flex().flex_col().children(rows.into_iter().enumerate().map(|(i, (k, v))| {
                div()
                    .id(("api-kv", i))
                    .flex()
                    .gap(px(12.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(theme::border())
                    .text_size(theme::text_md())
                    .child(div().w(gpui::relative(0.32)).max_w(px(200.)).min_w(px(90.)).flex_none().text_color(theme::fg_dim()).child(k))
                    .child(div().flex_1().min_w_0().text_color(theme::fg()).font_family(theme::mono_font()).child(v))
            }))
        };
        let content: AnyElement = match t.resp_section {
            RespSection::Body => {
                let cut = r.body_file.is_some().then(|| ui::hint(format!("Showing the first {} of {}", human_size(api::send::MAX_IN_MEMORY as u64), human_size(r.size))));
                let shown: AnyElement = match &resp.image {
                    Some(p) => div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p(px(8.))
                        .rounded(theme::r_sm())
                        .border_1()
                        .border_color(theme::border())
                        .child(img(p.clone()).max_w_full().max_h_full().object_fit(gpui::ObjectFit::Contain))
                        .into_any_element(),
                    None => div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(code_box(&t.resp_body))
                        .when(resp.json, |d| d.on_mouse_down(MouseButton::Right, cx.listener(|v, ev: &MouseDownEvent, _, cx| v.body_menu(ev.position, cx))))
                        .into_any_element(),
                };
                let filter = resp.json.then(|| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(ui::small_icon("filter", theme::fg_dim()))
                        .child(div().flex_1().min_w(px(80.)).debug_selector(|| "api-resp-filter".into()).child(field(&t.resp_filter)))
                        .children(t.filter_note.clone().map(|n| match n {
                            Ok(n) => div().flex_none().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{n} {}", if n == 1 { "match" } else { "matches" })),
                            Err(e) => div().flex_none().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::warning()).child(e),
                        }))
                });
                div().flex().flex_col().flex_1().min_h_0().gap(px(6.)).children(cut).children(filter).child(shown).into_any_element()
            }
            RespSection::Headers => div().flex().flex_col().flex_1().min_h_0().child(div().flex_1().min_h_0().flex().child(code_box(&t.resp_headers))).into_any_element(),
            RespSection::Cookies => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(px(8.))
                .child(div().flex_1().min_h_0().flex().child(code_box(&t.resp_cookies)))
                .child(div().flex().child(button("api-cookie-jar", "All cookies…", Some("cookie"), false).on_click(cx.listener(|_, _, _, cx| cx.emit(WsRequest::Api(ApiRequest::Open(ApiOpen::Cookies)))))))
                .into_any_element(),
            RespSection::Tests => div()
                .id("api-resp-t")
                .flex_1()
                .overflow_y_scrollbar()
                .flex()
                .flex_col()
                .gap(px(4.))
                .when(resp.tests.is_empty(), |d| d.child(div().text_color(theme::fg_dim()).child("No checks: add some in Tests, or tc.test(…) in Scripts.")))
                .children(resp.tests.iter().map(|x| {
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .py(px(4.))
                        .child(ui::small_icon(if x.pass { "check" } else { "close" }, if x.pass { theme::success() } else { theme::danger() }))
                        .child(div().flex_1().min_w_0().flex().flex_col().child(div().text_color(theme::fg()).child(x.name.clone())).when(!x.detail.is_empty(), |d| d.child(ui::hint(x.detail.clone()))))
                }))
                .into_any_element(),
            RespSection::Timeline => {
                let s = &r.sent;
                let mut lines: Vec<(String, String)> = vec![("Request".into(), format!("{} {}", s.method, s.url))];
                lines.extend(s.headers.iter().map(|(k, v)| (format!("  {k}"), if k.eq_ignore_ascii_case("authorization") && v.len() > 16 { format!("{}…", &v[..v.char_indices().nth(12).map(|(i, _)| i).unwrap_or(v.len())]) } else { v.clone() })));
                if !s.body.is_empty() {
                    lines.push(("Body".into(), s.body.chars().take(2000).collect()));
                }
                for to in &r.redirects {
                    lines.push(("Redirected to".into(), to.clone()));
                }
                lines.push(("Response".into(), format!("{} {} {}", r.version, r.status, r.reason)));
                lines.push(("Headers after".into(), format!("{} ms", r.ttfb_ms)));
                lines.push(("Done after".into(), format!("{} ms", r.ms)));
                lines.push(("Size".into(), human_size(r.size)));
                div().id("api-resp-tl").flex_1().overflow_y_scrollbar().child(kv_list(lines)).into_any_element()
            }
            RespSection::Compare => self.render_compare(t, cx),
            RespSection::Console => div()
                .id("api-resp-con")
                .flex_1()
                .overflow_y_scrollbar()
                .p(px(8.))
                .rounded(theme::r_md())
                .bg(theme::bg_editor())
                .font_family(theme::mono_font())
                .text_size(theme::text_md())
                .when(resp.logs.is_empty(), |d| d.child(div().text_color(theme::fg_muted()).child("console.log(…) from scripts shows here.")))
                .children(resp.logs.iter().map(|l| div().text_color(if l.starts_with('✕') { theme::danger() } else { theme::fg() }).child(l.clone())))
                .into_any_element(),
        };
        pane.p_0().gap_0().child(summary).child(tabs).child(div().flex().flex_col().flex_1().min_h_0().px(px(12.)).pb(px(12.)).child(content)).into_any_element()
    }

    pub(super) fn render_live(&self, t: &ReqTab, l: &Live, cx: &mut Context<Self>) -> AnyElement {
        let ws_kind = t.req.kind == Kind::Websocket;
        let grpc = t.req.kind == Kind::Grpc;
        let state = if l.connected { format!("{}{}", if grpc { "Receiving" } else { "Connected" }, if grpc { String::new() } else { l.status.map(|s| format!(" ({s})")).unwrap_or_default() }) } else if l.events.is_empty() { (if grpc { "Calling…" } else { "Connecting…" }).into() } else if grpc { "Finished".into() } else { "Disconnected".into() };
        let log = div().id("api-live-log").track_scroll(&t.live_scroll).child(crate::ui::scrollbar(&t.live_scroll)).flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.)).children(l.events.iter().enumerate().map(|(i, e)| {
            let (arrow, arrow_color, color, text, meta) = match e {
                ws::Event::Message { text, event, id, ms, .. } => ("↓", theme::success(), theme::fg(), text.clone(), format!("{}{}{}", if event.is_empty() || event == "message" { String::new() } else { format!("{event}  ") }, if id.is_empty() { String::new() } else { format!("id {id}  ") }, format_ms(*ms))),
                ws::Event::Sent { text, ms } => ("↑", theme::fg_dim(), theme::fg(), text.clone(), format_ms(*ms)),
                ws::Event::Open { status, .. } => ("•", theme::success(), theme::success(), format!("Connected ({status})"), String::new()),
                ws::Event::Closed { reason } => ("•", theme::fg_muted(), theme::fg_muted(), format!("Closed: {reason}"), String::new()),
                ws::Event::Error(e) => ("✕", theme::danger(), theme::danger(), e.clone(), String::new()),
            };
            let copy = text.clone();
            div()
                .id(("api-live", i))
                .group("api-live-row")
                .flex()
                .items_start()
                .gap(px(8.))
                .px(px(6.))
                .py(px(4.))
                .rounded(theme::r_sm())
                .hover(|s| s.bg(theme::ghost_hover()))
                .child(div().w(px(12.)).flex_none().text_size(theme::text_sm()).text_color(arrow_color).child(arrow))
                .child(div().flex_1().min_w_0().font_family(theme::mono_font()).text_size(theme::text_md()).text_color(color).child(text))
                .child(ui::count(meta))
                .child(
                    icon_btn(format!("api-live-copy-{i}"), "copy", "Copy").invisible().group_hover("api-live-row", |s| s.visible()).on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    })),
                )
        }));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(ui::small_icon("dot", if l.connected { theme::success() } else { theme::fg_muted() }))
                    .child(div().flex_1().text_color(theme::fg()).child(state))
                    .child(ui::hint(format!("{} messages", l.events.iter().filter(|e| matches!(e, ws::Event::Message { .. } | ws::Event::Sent { .. })).count())))
                    .child(button("api-live-clear", "Clear", Some("trash"), false).on_click(cx.listener(|v, _, _, cx| {
                        if let Body_::Req(t) = &mut v.body
                            && let Some(l) = &mut t.live
                        {
                            l.events.clear();
                        }
                        cx.notify();
                    }))),
            )
            .child(log)
            .when(ws_kind, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .h(px(90.))
                        .child(code_box(&t.ws_msg))
                        .child(div().flex().flex_col().gap(px(6.)).child(button("api-ws-send", "Send", Some("arrow-up"), l.connected).on_click(cx.listener(|v, _, _, cx| v.ws_send(cx)))).child(button("api-ws-ping", "Ping", None, false).on_click(cx.listener(|v, _, _, cx| {
                            if let Body_::Req(t) = &v.body
                                && let Some(l) = &t.live
                            {
                                l.commands.send(ws::Command::Ping).ok();
                            }
                            cx.notify();
                        })))),
                )
            })
            .into_any_element()
    }

    pub(super) fn save_response(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &self.body else { return };
        let Some(resp) = &t.resp else { return };
        let ext = match resp.r.content_type() {
            c if c.contains("json") => "json",
            c if c.contains("html") => "html",
            c if c.contains("xml") => "xml",
            c if c.contains("png") => "png",
            c if c.contains("jpeg") => "jpg",
            c if c.contains("pdf") => "pdf",
            _ => "txt",
        };
        let name = format!("response.{ext}");
        let (body, file) = (if resp.r.body_file.is_some() { Vec::new() } else { resp.r.body.clone() }, resp.r.body_file.clone());
        let dir = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default();
        let ask = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Some(target) = ask.await.ok().and_then(|r| r.ok()).flatten() else { return };
            let r = match file {
                Some(f) => std::fs::copy(f, &target).map(|_| ()),
                None => std::fs::write(&target, body),
            };
            this.update(cx, |v, cx| {
                v.status = Some(r.map(|_| format!("Saved to {}", target.display())).map_err(|e| e.to_string()));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

}

/// JSON indented (so two answers differ where they do), anything else as it is.
fn normalized(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| serde_json::to_string_pretty(&v).ok()).unwrap_or_else(|| text.to_string())
}

/// The answer to this request before the one on screen (or before the visit a history tab
/// shows): what it's called, and its body.
fn previous_send(req_id: &str, current: Option<&str>) -> Result<(String, String), String> {
    let visits = api::history_of(req_id);
    // The newest is the send on screen.
    let from = current.map_or(1, |id| visits.iter().position(|v| v.id == id).map_or(0, |i| i + 1));
    for v in visits.iter().skip(from) {
        if let Some(d) = api::visit_detail(&v.id).filter(|d| d.error.is_none() && d.status > 0 && !d.body_b64) {
            return Ok((format!("the send at {}", local_stamp(v.at)), normalized(&d.body)));
        }
    }
    Err("There's no earlier answer to this request yet. Send it again, or keep one as an example.".into())
}

impl ApiView {
    /// The headers and the cookies as text.
    pub(super) fn show_meta(t: &ReqTab, cx: &mut App) {
        let Some(resp) = &t.resp else { return };
        let headers = resp.r.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n");
        let cookies = resp.r.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).map(|(_, v)| v.as_str()).collect::<Vec<_>>().join("\n");
        t.resp_headers.update(cx, |e, cx| e.set_text(&headers, cx));
        t.resp_cookies.update(cx, |e, cx| {
            e.placeholder = "No cookies were set.".into();
            e.set_text(&cookies, cx)
        });
    }

    /// Shows only what the filter's JSONPath matches (nothing typed: the whole body).
    pub(super) fn apply_filter(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        let query = t.resp_filter.read(cx).text();
        let Some(resp) = &t.resp else { return };
        if query.trim().is_empty() {
            if t.filter_note.take().is_some() {
                Self::show_body(&t.resp_body, resp, cx);
            }
            return cx.notify();
        }
        let Some(json) = resp.r.json() else {
            t.filter_note = Some(Err("The body isn't JSON.".into()));
            return cx.notify();
        };
        match tests::json_path(&json, &query) {
            Ok(found) => {
                let n = found.len();
                let shown = if n == 1 { found.into_iter().next().unwrap_or_default() } else { serde_json::Value::Array(found) };
                let text = serde_json::to_string_pretty(&shown).unwrap_or_default();
                t.resp_body.update(cx, |e, cx| {
                    e.set_language("json", cx);
                    e.set_text(&text, cx);
                    e.go_to(0, 0, cx);
                });
                t.filter_note = Some(Ok(n));
            }
            // Half-typed paths are normal: the last good result stays.
            Err(_) => t.filter_note = Some(Err("Not a JSONPath yet.".into())),
        }
        cx.notify();
    }

    /// The comparison with the send before (or an example), made when its tab is open.
    pub(super) fn refresh_compare(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        t.compare = None;
        let Some(resp) = &t.resp else { return };
        if t.resp_section != RespSection::Compare {
            return;
        }
        let now = normalized(&resp.r.text());
        let against = match t.compare_with {
            Some(i) => t.req.examples.get(i).map(|e| (format!("the example “{}”", e.name), normalized(&e.body))).ok_or_else(|| "That example is gone.".to_string()),
            None => previous_send(&t.req.id, t.hist.as_ref().map(|h| h.0.id.as_str())),
        };
        t.compare = Some(against.map(|(label, old)| (label, api::compare::lines(&old, &now, 3))));
        cx.notify();
    }

    fn render_compare(&self, t: &ReqTab, cx: &mut Context<Self>) -> AnyElement {
        use api::compare::Mark;
        let mut items: Vec<(String, Act)> = vec![("The send before".into(), Rc::new(|v: &mut ApiView, _: &mut Window, cx: &mut Context<ApiView>| v.compare_against(None, cx)) as Act)];
        for (i, e) in t.req.examples.iter().enumerate() {
            items.push((format!("Example: {}", e.name), Rc::new(move |v: &mut ApiView, _: &mut Window, cx: &mut Context<ApiView>| v.compare_against(Some(i), cx))));
        }
        let current = match t.compare_with.and_then(|i| t.req.examples.get(i)) {
            Some(e) => format!("Example: {}", e.name),
            None => "The send before".to_string(),
        };
        let picker = opens(dropdown("api-compare-with", current, None).h(theme::row_h()).px(px(8.)), items, cx);
        let body: AnyElement = match &t.compare {
            None => div().into_any_element(),
            Some(Err(e)) => div().text_color(theme::fg_dim()).child(e.clone()).into_any_element(),
            Some(Ok((label, diff))) => {
                let (added, removed) = api::compare::counts(diff);
                let head = div().flex().items_center().gap(px(8.)).text_size(theme::text_md()).child(div().text_color(theme::fg_dim()).child(format!("Against {label}"))).child(div().text_color(theme::success()).child(format!("+{added}"))).child(div().text_color(theme::danger()).child(format!("−{removed}")));
                let lines = diff.iter().take(3000).enumerate().map(|(i, (mark, text))| {
                    let (sign, fg, bg) = match mark {
                        Mark::Added => ("+", theme::success(), Some(theme::diff_ins_line())),
                        Mark::Removed => ("−", theme::danger(), Some(theme::diff_del_line())),
                        Mark::Same => (" ", theme::fg(), None),
                        Mark::Folded(_) => ("…", theme::fg_muted(), None),
                    };
                    let text = if let Mark::Folded(n) = mark { format!("{n} unchanged lines") } else { text.clone() };
                    div().id(("api-cmp", i)).flex().gap(px(8.)).px(px(6.)).when_some(bg, |d, bg| d.bg(bg)).text_color(fg).child(div().w(px(10.)).flex_none().child(sign)).child(div().flex_1().min_w_0().child(text))
                });
                let note = (diff.is_empty() || (added == 0 && removed == 0)).then(|| div().text_color(theme::fg_dim()).child("Nothing differs."));
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(6.))
                    .child(head)
                    .children(note)
                    .child(div().id("api-cmp-lines").flex_1().min_h_0().overflow_y_scrollbar().font_family(theme::mono_font()).text_size(theme::text_md()).children(lines))
                    .into_any_element()
            }
        };
        div().flex().flex_col().flex_1().min_h_0().gap(px(8.)).child(div().flex().child(picker)).child(body).into_any_element()
    }

    fn compare_against(&mut self, example: Option<usize>, cx: &mut Context<Self>) {
        if let Body_::Req(t) = &mut self.body {
            t.compare_with = example;
        }
        self.refresh_compare(cx);
    }

    /// Keeps the answer on screen with the request (saved with it).
    pub(super) fn save_example(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &mut self.body else { return };
        let Some(resp) = &t.resp else { return };
        let body: String = if resp.image.is_some() { String::new() } else { resp.r.text().chars().take(api::EXAMPLE_BODY_MAX).collect() };
        let name = format!("{} {} · {}", resp.r.status, resp.r.reason, local_stamp(api::now_secs()));
        let example = api::Example { name, status: resp.r.status, reason: resp.r.reason.clone(), headers: resp.r.headers.clone(), body };
        t.req.examples.push(example);
        t.section = Section::Examples;
        t.example_open = Some(t.req.examples.len() - 1);
        self.show_example(cx);
        self.status = Some(Ok(crate::keybindings::text("Kept as an example. Save the request (⌘S) to keep it for good.").into_owned()));
        self.touch(cx);
    }

    /// The open example's headers and body, in its box.
    pub(super) fn show_example(&mut self, cx: &mut Context<Self>) {
        let Body_::Req(t) = &self.body else { return };
        let Some(e) = t.example_open.and_then(|i| t.req.examples.get(i)) else { return };
        let text = format!("{}\n\n{}", e.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n"), normalized(&e.body));
        t.example_body.update(cx, |ed, cx| ed.set_text(&text, cx));
    }

    pub(super) fn delete_example(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Body_::Req(t) = &mut self.body
            && i < t.req.examples.len()
        {
            t.req.examples.remove(i);
            t.example_open = None;
            t.compare_with = None;
        }
        self.touch(cx);
    }

    /// Right-click on the body: what can be done with the value under the pointer.
    fn body_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Body_::Req(t) = &self.body else { return };
        // A filtered body has its own paths: they wouldn't point into the real one.
        if t.filter_note.is_some() || t.resp_filter.read(cx).text().trim() != "" {
            return;
        }
        let viewer = t.resp_body.read(cx);
        let Some(path) = api::tests::path_at(&viewer.text(), viewer.pos_for_point(at)) else { return };
        let (p1, p2) = (path.clone(), path.clone());
        let items: Vec<(String, Act)> = vec![
            ("Save as variable…".into(), Rc::new(move |v: &mut ApiView, w: &mut Window, cx: &mut Context<ApiView>| v.save_as_variable(p1.clone(), w, cx))),
            (
                format!("Copy path {path}"),
                Rc::new(move |v: &mut ApiView, _: &mut Window, cx: &mut Context<ApiView>| {
                    cx.write_to_clipboard(ClipboardItem::new_string(p2.clone()));
                    v.status = Some(Ok("Path copied.".into()));
                }),
            ),
        ];
        self.open_menu(at, items, cx);
    }

    /// A new "Set Vars" row that takes the value at `path` from every answer; its name is next to type.
    fn save_as_variable(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.var_row(&SetVar { path, ..Default::default() }, cx);
        let name = row.var.read(cx).focus_target(cx);
        let Body_::Req(t) = &mut self.body else { return };
        t.vars.push(row);
        t.section = Section::Vars;
        self.touch(cx);
        window.focus(&name, cx);
        // Once it's on screen: focus given to what isn't drawn yet can be lost.
        cx.on_next_frame(window, move |_, window, cx| window.focus(&name, cx));
    }

    /// The request as cURL on the clipboard (what's on screen stays).
    pub(super) fn copy_curl(&mut self, cx: &mut Context<Self>) {
        let (_, env, global) = self.envs();
        let Body_::Req(t) = &self.body else { return };
        let req = Self::gather(t, cx);
        let coll = t.coll.as_ref().and_then(|id| find_coll(&self.roots, id));
        cx.write_to_clipboard(ClipboardItem::new_string(codegen::code_for("cURL", &req, coll.as_ref(), env.as_ref(), global.as_ref())));
        self.status = Some(Ok("Copied as cURL.".into()));
        cx.notify();
    }
}
