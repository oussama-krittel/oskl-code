//! Redis tools in a tab: delete the keys that match a pattern, the biggest keys, Pub/Sub and Monitor.
//! Each reads from the server a step at a time (SCAN), so the window and the server keep answering.

use super::*;
use crate::db::redis_tools::{self as rt, Event, KeyInfo, MonitorLine};
use futures::StreamExt;
use gpui::uniform_list;
use gpui_kit::component::scroll::ScrollableElement as _;
use std::ops::Range;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum RedisTool {
    /// Delete the keys matching a pattern (it starts filled in).
    Delete { pattern: String },
    Biggest,
    PubSub,
    Monitor,
}

impl RedisTool {
    fn title(&self) -> &'static str {
        match self {
            RedisTool::Delete { .. } => "Delete keys",
            RedisTool::Biggest => "Biggest keys",
            RedisTool::PubSub => "Pub/Sub",
            RedisTool::Monitor => "Monitor",
        }
    }
}

pub(super) struct RedisTab {
    pub(super) conn: Conn,
    /// The database number.
    pub(super) db: String,
    pub(super) tool: RedisTool,
    error: Option<String>,
    task: Option<Task<()>>,
    // Delete keys
    pattern: Entity<Editor>,
    delete: Delete,
    // Biggest keys
    big: Big,
    // Pub/Sub and Monitor
    live: Live,
    channels: Entity<Editor>,
    patterns: Entity<Editor>,
    send_channel: Entity<Editor>,
    send_message: Entity<Editor>,
    sent: Option<String>,
}

#[derive(Default)]
struct Delete {
    /// Scanning for matches, or deleting them.
    busy: Option<Busy>,
    /// What the last scan found: its pattern, the number of keys and a sample.
    found: Option<(String, u64, Vec<String>)>,
    /// Keys deleted so far, or in the end.
    deleted: Option<(u64, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Busy {
    Scanning(u64),
    Deleting(u64),
}

#[derive(Default)]
struct Big {
    top: Vec<KeyInfo>,
    looked_at: u64,
    total: Option<u64>,
    running: bool,
    /// Past the most keys looked at: the answer is of a sample.
    sampled: bool,
    /// The server doesn't say what keys use (no MEMORY USAGE).
    no_sizes: bool,
}

#[derive(Default)]
struct Live {
    running: bool,
    /// Newest first.
    messages: Vec<(String, Event)>,
    count: u64,
}

impl RedisTab {
    pub(super) fn tool_title(&self) -> &'static str {
        self.tool.title()
    }

    pub(super) fn new(conn: Conn, db: String, tool: RedisTool, cx: &mut App) -> RedisTab {
        let start = match &tool {
            RedisTool::Delete { pattern } => pattern.clone(),
            _ => String::new(),
        };
        RedisTab {
            conn,
            db,
            tool,
            error: None,
            task: None,
            pattern: input("Pattern, like user:* or session:*:token", &start, cx),
            delete: Delete::default(),
            big: Big::default(),
            live: Live::default(),
            channels: input("Channels, separated by spaces", "", cx),
            patterns: input("Patterns, like news.*", "", cx),
            send_channel: input("Channel", "", cx),
            send_message: input("Message", "", cx),
            sent: None,
        }
    }
}

/// hh:mm:ss (UTC) of now.
fn now_clock() -> String {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

impl DbView {
    fn redis_mut(&mut self) -> Option<&mut RedisTab> {
        match &mut self.body {
            Body::Redis(r) => Some(r),
            _ => None,
        }
    }

    /// A tool starts by itself when that is all it does (the biggest keys).
    pub(super) fn start_redis_tool(&mut self, cx: &mut Context<Self>) {
        if matches!(self.redis_mut().map(|r| r.tool.clone()), Some(RedisTool::Biggest)) {
            self.scan_biggest(cx);
        }
    }

    pub(super) fn redis_reconnected(&mut self, cx: &mut Context<Self>) {
        if self.redis_mut().is_some_and(|r| r.error.as_deref().is_some_and(|e| e.contains("Not connected"))) {
            self.redis_mut().map(|r| r.error = None);
            self.start_redis_tool(cx);
        }
    }

    fn stop_redis(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.redis_mut() {
            r.task = None;
            r.delete.busy = None;
            r.big.running = false;
            r.live.running = false;
        }
        cx.notify();
    }

    // ------------------------------------------------------------ delete keys

    fn scan_matches(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.redis_mut() else { return };
        let pattern = match rt::pattern_of(&r.pattern.read(cx).text()) {
            Ok(p) => p,
            Err(e) => {
                r.error = Some(e);
                return cx.notify();
            }
        };
        let (conn, db) = (r.conn.clone(), r.db.clone());
        r.error = None;
        r.delete = Delete { busy: Some(Busy::Scanning(0)), ..Default::default() };
        let mut matches = 0u64;
        let mut sample: Vec<String> = Vec::new();
        let mut seen: std::collections::HashSet<String> = Default::default();
        r.task = Some(cx.spawn(async move |this, cx| {
            let mut cursor = "0".to_string();
            loop {
                let (p, cur) = (pattern.clone(), cursor.clone());
                let step = engine::run(engine::redis(conn.clone(), db.clone(), move |mut c| async move { rt::scan_step(&mut c, &cur, &p, rt::STEP * 5).await })).await;
                match step {
                    Ok((next, keys)) => {
                        // SCAN can return a key twice: each is counted once (as far as the memory for that goes).
                        for k in keys {
                            if seen.len() >= 1_000_000 || seen.insert(k.clone()) {
                                matches += 1;
                                if sample.len() < rt::SAMPLE {
                                    sample.push(k);
                                }
                            }
                        }
                        let done = next == "0";
                        cursor = next;
                        let (p, n, s) = (pattern.clone(), matches, sample.clone());
                        let alive = this
                            .update(cx, |v, cx| {
                                if let Some(r) = v.redis_mut() {
                                    r.delete.busy = if done { None } else { Some(Busy::Scanning(n)) };
                                    if done {
                                        r.delete.found = Some((p, n, s));
                                    }
                                }
                                cx.notify();
                            })
                            .is_ok();
                        if done || !alive {
                            break;
                        }
                    }
                    Err(e) => {
                        this.update(cx, |v, cx| {
                            if let Some(r) = v.redis_mut() {
                                r.delete.busy = None;
                                r.error = Some(e);
                            }
                            cx.notify();
                        })
                        .ok();
                        break;
                    }
                }
            }
        }));
        cx.notify();
    }

    /// Asks, then deletes what the last scan found.
    fn ask_delete_keys(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.redis_mut() else { return };
        let Some((pattern, n, _)) = r.delete.found.clone() else { return };
        if r.conn.read_only || n == 0 {
            return;
        }
        let (title, weak) = (r.conn.title(), cx.entity().downgrade());
        let all = if rt::matches_everything(&pattern) { "\n\nThis pattern matches every key in the database." } else { "" };
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: format!("Delete {n} key{}?", if n == 1 { "" } else { "s" }),
            detail: format!("The keys matching {pattern} on {title}, database {}. They are removed with UNLINK, a thousand at a time. This can't be undone.{all}", self.redis_db()),
            buttons: vec![format!("Delete {n} key{}", if n == 1 { "" } else { "s" })],
            danger: true,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
                if let Some(v) = weak.upgrade() {
                    v.update(cx, |v, cx| v.delete_matches(cx));
                }
            }),
        }));
    }

    fn redis_db(&self) -> String {
        match &self.body {
            Body::Redis(r) => r.db.clone(),
            _ => String::new(),
        }
    }

    /// Scans again, a step at a time, and removes each step's keys.
    fn delete_matches(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.redis_mut() else { return };
        let Some((pattern, _, _)) = r.delete.found.clone() else { return };
        if r.conn.read_only || r.delete.busy.is_some() {
            return;
        }
        let (conn, db) = (r.conn.clone(), r.db.clone());
        r.error = None;
        r.delete.busy = Some(Busy::Deleting(0));
        r.delete.deleted = Some((0, false));
        r.task = Some(cx.spawn(async move |this, cx| {
            let (mut cursor, mut gone) = ("0".to_string(), 0u64);
            loop {
                let (p, cur) = (pattern.clone(), cursor.clone());
                let step = engine::run(engine::redis_write(conn.clone(), db.clone(), move |mut c| async move {
                    let (next, keys) = rt::scan_step(&mut c, &cur, &p, rt::STEP).await?;
                    let n = rt::unlink(&mut c, &keys).await?;
                    Ok((next, n))
                }))
                .await;
                match step {
                    Ok((next, n)) => {
                        gone += n;
                        let done = next == "0";
                        cursor = next;
                        let alive = this
                            .update(cx, |v, cx| {
                                if let Some(r) = v.redis_mut() {
                                    r.delete.busy = if done { None } else { Some(Busy::Deleting(gone)) };
                                    r.delete.deleted = Some((gone, done));
                                    if done {
                                        r.delete.found = None;
                                    }
                                }
                                if done {
                                    cx.emit(Request::Message(format!("Deleted {gone} key{}", if gone == 1 { "" } else { "s" })));
                                }
                                cx.notify();
                            })
                            .is_ok();
                        if done || !alive {
                            break;
                        }
                    }
                    Err(e) => {
                        this.update(cx, |v, cx| {
                            if let Some(r) = v.redis_mut() {
                                r.delete.busy = None;
                                r.error = Some(format!("{e} ({gone} deleted before it)"));
                            }
                            cx.notify();
                        })
                        .ok();
                        break;
                    }
                }
            }
        }));
        cx.notify();
    }

    // ------------------------------------------------------------ biggest keys

    fn scan_biggest(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.redis_mut() else { return };
        let (conn, db) = (r.conn.clone(), r.db.clone());
        r.error = None;
        r.big = Big { running: true, ..Default::default() };
        r.task = Some(cx.spawn(async move |this, cx| {
            let total = engine::run(engine::redis(conn.clone(), db.clone(), |mut c| async move { rt::dbsize(&mut c).await })).await.ok();
            this.update(cx, |v, _| {
                if let Some(r) = v.redis_mut() {
                    r.big.total = total;
                }
            })
            .ok();
            let (mut cursor, mut top, mut looked, mut sized) = ("0".to_string(), Vec::<KeyInfo>::new(), 0u64, false);
            loop {
                let cur = cursor.clone();
                let step = engine::run(engine::redis(conn.clone(), db.clone(), move |mut c| async move { rt::measure_step(&mut c, &cur).await })).await;
                match step {
                    Ok((next, found)) => {
                        looked += found.len() as u64;
                        sized |= found.iter().any(|k| k.bytes.is_some());
                        rt::merge_top(&mut top, found);
                        let done = next == "0" || looked >= rt::MAX_LOOKED_AT;
                        cursor = next;
                        let (t, n) = (top.clone(), looked);
                        let alive = this
                            .update(cx, |v, cx| {
                                if let Some(r) = v.redis_mut() {
                                    r.big.top = t;
                                    r.big.looked_at = n;
                                    r.big.running = !done;
                                    r.big.sampled = done && cursor != "0";
                                    r.big.no_sizes = done && !sized && n > 0;
                                }
                                cx.notify();
                            })
                            .is_ok();
                        if done || !alive {
                            break;
                        }
                    }
                    Err(e) => {
                        this.update(cx, |v, cx| {
                            if let Some(r) = v.redis_mut() {
                                r.big.running = false;
                                r.error = Some(e);
                            }
                            cx.notify();
                        })
                        .ok();
                        break;
                    }
                }
            }
        }));
        cx.notify();
    }

    // ------------------------------------------------------------ Pub/Sub and Monitor

    /// Subscribes to the channels and patterns typed (Pub/Sub), or starts MONITOR.
    fn start_live(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.redis_mut() else { return };
        let words = |e: &Entity<Editor>, cx: &App| e.read(cx).text().split_whitespace().map(String::from).collect::<Vec<_>>();
        let (conn, db, monitor) = (r.conn.clone(), r.db.clone(), r.tool == RedisTool::Monitor);
        let (channels, patterns) = (words(&r.channels, cx), words(&r.patterns, cx));
        if !monitor && channels.is_empty() && patterns.is_empty() {
            r.error = Some("Type a channel or a pattern to subscribe to".into());
            return cx.notify();
        }
        r.error = None;
        r.live = Live { running: true, ..Default::default() };
        let work = engine::run(async move { if monitor { rt::monitor(conn, db).await } else { rt::subscribe(conn, db, channels, patterns).await } });
        r.task = Some(cx.spawn(async move |this, cx| {
            // Dropped with this task: the connection closes.
            let mut live = match work.await {
                Ok(l) => l,
                Err(e) => {
                    this.update(cx, |v, cx| {
                        if let Some(r) = v.redis_mut() {
                            r.live.running = false;
                            r.error = Some(e);
                        }
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            while let Some(first) = live.events.next().await {
                let mut batch = vec![first];
                while let Ok(more) = live.events.try_recv() {
                    batch.push(more);
                    if batch.len() >= 500 {
                        break;
                    }
                }
                let ok = this
                    .update(cx, |v, cx| {
                        if let Some(r) = v.redis_mut() {
                            let at = now_clock();
                            for e in batch {
                                match e {
                                    Event::Closed(why) => {
                                        r.live.running = false;
                                        r.error = Some(why);
                                    }
                                    other => {
                                        r.live.count += 1;
                                        r.live.messages.insert(0, (at.clone(), other));
                                    }
                                }
                            }
                            r.live.messages.truncate(rt::KEEP);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !ok {
                    return;
                }
                // Redraws are paced: a busy server can send thousands a second.
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            this.update(cx, |v, cx| {
                if let Some(r) = v.redis_mut() {
                    r.live.running = false;
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn publish_message(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.redis_mut() else { return };
        let (channel, message) = (r.send_channel.read(cx).text().trim().to_string(), r.send_message.read(cx).text());
        if r.conn.read_only {
            r.error = Some("This connection is read-only".into());
            return cx.notify();
        }
        if channel.is_empty() {
            r.error = Some("Type the channel to publish to".into());
            return cx.notify();
        }
        let (conn, db) = (r.conn.clone(), r.db.clone());
        r.error = None;
        let work = engine::run(engine::redis_write(conn, db, move |mut c| async move { rt::publish(&mut c, &channel, &message).await }));
        cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Some(t) = v.redis_mut() {
                    match r {
                        Ok(n) => t.sent = Some(format!("Delivered to {n} subscriber{}", if n == 1 { "" } else { "s" })),
                        Err(e) => t.error = Some(e),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------ drawing

    pub(super) fn render_redis(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Body::Redis(r) = &self.body else { return div().into_any_element() };
        let busy = r.delete.busy.is_some() || r.big.running || r.live.running;
        let head = ui::bar()
            .h(crate::theme::h_header())
            .px(px(12.))
            .gap(px(8.))
            .bg(theme::bg_editor())
            .when_some(r.conn.mark(), |el, c| el.border_t_2().border_color(theme::c(c)))
            .child(ui::small_icon("key", theme::fg_dim()))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::fg()).child(r.tool.title()))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{} · database {}", r.conn.title(), r.db)))
            .when(r.conn.read_only, |el| el.child(ui::badge("Read-only", theme::fg_muted())))
            .when(busy, |el| el.child(button("db-redis-stop", "Stop", Some("stop"), false).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| v.stop_redis(cx)))));
        let error = r.error.clone().map(|e| div().debug_selector(|| "db-redis-error".into()).mx(px(12.)).mt(px(8.)).p(px(8.)).rounded(theme::r_md()).bg(theme::soft(theme::danger())).text_color(theme::fg()).child(e));
        let body = match &r.tool {
            RedisTool::Delete { .. } => self.render_delete(r, window, cx),
            RedisTool::Biggest => self.render_biggest(r, cx),
            RedisTool::PubSub => self.render_live(r, window, cx),
            RedisTool::Monitor => self.render_live(r, window, cx),
        };
        div().flex().flex_col().size_full().text_size(theme::text_md()).child(head).children(error).child(div().flex_1().min_h_0().flex().flex_col().child(body)).into_any_element()
    }

    fn render_delete(&self, r: &RedisTab, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let d = &r.delete;
        let status = match (d.busy, &d.found, d.deleted) {
            (Some(Busy::Scanning(n)), _, _) => Some(format!("Looking for keys… {n} so far")),
            (Some(Busy::Deleting(n)), _, _) => Some(format!("Deleting… {n} deleted so far")),
            (None, _, Some((n, true))) => Some(format!("Deleted {n} key{}.", if n == 1 { "" } else { "s" })),
            _ => None,
        };
        div()
            .id("db-redis-delete")
            .debug_selector(|| "db-redis-delete".into())
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .overflow_y_scrollbar()
            .child(div().text_color(theme::fg_dim()).child("Finds the keys matching a pattern (Redis's glob: * any text, ? one character, [ab] one of them), shows how many and a few of them, and only then deletes."))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(ui::field(r.pattern.clone(), has_focus(&r.pattern, window, cx)).w(px(320.)).debug_selector(|| "db-redis-pattern".into()))
                    .child(button("db-redis-find", "Find keys", Some("search"), true).when(d.busy.is_some(), |b| b.opacity(0.5)).when(d.busy.is_none(), |b| b.on_click(cx.listener(|v, _, _, cx| v.scan_matches(cx))))),
            )
            .children(status.map(|s| div().debug_selector(|| "db-redis-status".into()).text_color(theme::fg()).child(s)))
            .when_some(d.found.clone(), |el, (pattern, n, sample)| {
                let all = rt::matches_everything(&pattern);
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .p(px(10.))
                        .rounded(theme::r_md())
                        .bg(theme::bg_card())
                        .border_1()
                        .border_color(theme::border())
                        .child(div().font_weight(FontWeight::SEMIBOLD).debug_selector(|| "db-redis-found".into()).child(match n {
                            0 => format!("No key matches {pattern}"),
                            1 => format!("1 key matches {pattern}"),
                            n => format!("{n} keys match {pattern}"),
                        }))
                        .when(all && n > 0, |d| d.child(div().text_color(theme::danger()).child("This pattern matches every key in the database.")))
                        .children(sample.iter().map(|k| div().font_family(theme::mono_font()).text_size(theme::text_sm()).overflow_hidden().text_ellipsis().whitespace_nowrap().child(k.clone())))
                        .when(n as usize > sample.len(), |d| d.child(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("… and {} more", n as usize - sample.len()))))
                        .when(n > 0 && !r.conn.read_only, |d| d.child(div().flex().child(ui::button("db-redis-delete-go", format!("Delete {n} key{}…", if n == 1 { "" } else { "s" }), None, ui::Btn::Danger).debug_selector(|| "db-redis-delete-go".into()).on_click(cx.listener(|v, _, _, cx| v.ask_delete_keys(cx))))))
                        .when(n > 0 && r.conn.read_only, |d| d.child(div().text_color(theme::fg_muted()).child("This connection is read-only: keys can't be deleted."))),
                )
            })
            .into_any_element()
    }

    fn render_biggest(&self, r: &RedisTab, cx: &mut Context<Self>) -> gpui::AnyElement {
        let b = &r.big;
        let progress = match (b.running, b.total) {
            (true, Some(t)) => format!("Looking at the keys… {} of {}", group_digits(b.looked_at), group_digits(t)),
            (true, None) => format!("Looking at the keys… {}", group_digits(b.looked_at)),
            (false, _) if b.sampled => format!("Looked at {} of {} keys (a sample: reading stops there so the server isn't kept busy). The biggest of those are listed.", group_digits(b.looked_at), b.total.map_or("?".into(), group_digits)),
            (false, _) => format!("Looked at all {} keys.", group_digits(b.looked_at)),
        };
        let top = Arc::new(b.top.clone());
        let n = top.len();
        let cell = |w: f32, text: String| div().w(px(w)).flex_none().px(px(8.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(text);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(div().flex_1().min_w_0().text_color(theme::fg_dim()).debug_selector(|| "db-redis-progress".into()).child(progress))
                    .when(!b.running, |el| el.child(button("db-redis-rescan", "Scan again", Some("refresh"), false).h(theme::row_h()).px(px(8.)).on_click(cx.listener(|v, _, _, cx| v.scan_biggest(cx))))),
            )
            .when(b.no_sizes, |el| el.child(div().px(px(12.)).pb(px(6.)).text_color(theme::warning()).child("This server doesn't say how much memory a key uses (MEMORY USAGE), so the keys can't be put in order by size.")))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .border_b_1()
                    .border_color(theme::border())
                    .text_size(theme::text_sm())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::fg_dim())
                    .child(cell(90., "Size".into()))
                    .child(cell(90., "Type".into()))
                    .child(cell(120., "Expires in".into()))
                    .child(div().flex_1().px(px(8.)).child("Key (click to open)")),
            )
            .child(
                { let h = crate::ui::list_handle("db-redis-biggest"); crate::ui::scrolled(uniform_list(
                    "db-redis-biggest",
                    n,
                    cx.processor(move |v: &mut DbView, range: Range<usize>, _, cx| {
                        let conn = v.conn_id().unwrap_or_default();
                        let db = v.redis_db();
                        range
                            .map(|i| {
                                let k = top[i].clone();
                                let (c2, path) = (conn.clone(), vec![format!("db{db}"), k.key.clone()]);
                                div()
                                    .id(("db-redis-big", i))
                                    .debug_selector(move || format!("db-redis-big-{i}"))
                                    .flex()
                                    .items_center()
                                    .h(px(24.))
                                    .hover(|d| d.bg(theme::ghost_hover()))
                                    .child(cell(90., k.bytes.map_or("?".into(), rt::human_bytes)).font_family(theme::mono_font()))
                                    .child(cell(90., k.kind.clone()).text_color(theme::fg_dim()))
                                    .child(cell(120., rt::human_ttl(k.ttl_ms)).text_color(theme::fg_dim()))
                                    .child(div().flex_1().min_w_0().px(px(8.)).overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::mono_font()).child(k.key))
                                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Data { conn: c2.clone(), path: path.clone() })))))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&h)
                .flex_1()
                .min_h_0(), &h) },
            )
            .into_any_element()
    }

    /// Pub/Sub (channels, patterns, publish) or Monitor (a warning, then the stream), with the lines under it.
    fn render_live(&self, r: &RedisTab, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let monitor = r.tool == RedisTool::Monitor;
        let running = r.live.running;
        let top: gpui::Div = if monitor {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().p(px(8.)).rounded(theme::r_md()).bg(theme::soft(theme::warning())).text_color(theme::fg()).debug_selector(|| "db-redis-monitor-warning".into()).child("Monitor shows every command the server runs, as it runs. It slows the server down while it is on (a busy server a lot), and what it shows includes values, and passwords sent with AUTH. Stop it when you are done."))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(if running { button("db-redis-live-stop", "Stop monitoring", Some("stop"), true) } else { button("db-redis-live-start", "Start monitoring", Some("play"), true) }.on_click(cx.listener(move |v, _, _, cx| if running { v.stop_redis(cx) } else { v.start_live(cx) })))
                        .child(div().text_color(theme::fg_dim()).child(format!("{} command{} seen · times are UTC", r.live.count, if r.live.count == 1 { "" } else { "s" }))),
                )
        } else {
            let (ch, pa) = (has_focus(&r.channels, window, cx), has_focus(&r.patterns, window, cx));
            let (sc, sm) = (has_focus(&r.send_channel, window, cx), has_focus(&r.send_message, window, cx));
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(ui::field(r.channels.clone(), ch).w(px(240.)).debug_selector(|| "db-redis-channels".into()))
                        .child(ui::field(r.patterns.clone(), pa).w(px(240.)).debug_selector(|| "db-redis-patterns".into()))
                        .child(if running { button("db-redis-live-stop", "Unsubscribe", Some("stop"), false) } else { button("db-redis-live-start", "Subscribe", None, true) }.on_click(cx.listener(move |v, _, _, cx| if running { v.stop_redis(cx) } else { v.start_live(cx) })))
                        .child(div().text_color(theme::fg_dim()).child(format!("{} message{} · times are UTC", r.live.count, if r.live.count == 1 { "" } else { "s" }))),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(ui::field(r.send_channel.clone(), sc).w(px(160.)).debug_selector(|| "db-redis-send-channel".into()))
                        .child(ui::field(r.send_message.clone(), sm).w(px(320.)).debug_selector(|| "db-redis-send-message".into()))
                        .child(button("db-redis-publish", "Publish", None, false).when(r.conn.read_only, |b| b.opacity(0.5)).when(!r.conn.read_only, |b| b.on_click(cx.listener(|v, _, _, cx| v.publish_message(cx)))))
                        .children(r.sent.clone().map(|s| div().text_color(theme::fg_dim()).debug_selector(|| "db-redis-sent".into()).child(s)))
                        .when(r.conn.read_only, |el| el.child(div().text_color(theme::fg_muted()).child("Read-only: nothing can be published"))),
                )
        };
        let lines: Arc<Vec<(String, Event)>> = Arc::new(r.live.messages.clone());
        let n = lines.len();
        let empty = n == 0;
        let list = { let h = crate::ui::list_handle("db-redis-live"); crate::ui::scrolled(uniform_list(
            "db-redis-live",
            n,
            cx.processor(move |_: &mut DbView, range: Range<usize>, _, cx| {
                range
                    .map(|i| {
                        let (at, ev) = lines[i].clone();
                        let (who, what, copy) = match ev {
                            Event::Message { channel, pattern, payload } => (match pattern {
                                Some(p) => format!("{channel}  ({p})"),
                                None => channel,
                            }, payload.replace(['\n', '\r'], " "), payload),
                            Event::Command(MonitorLine { db, client, command, time }) => (format!("{time}  db{db}  {client}"), command.clone(), command),
                            Event::Closed(w) => (String::new(), w.clone(), w),
                        };
                        div()
                            .id(("db-redis-line", i))
                            .debug_selector(move || format!("db-redis-line-{i}"))
                            .flex()
                            .items_center()
                            .h(px(22.))
                            .px(px(12.))
                            .gap(px(10.))
                            .hover(|d| d.bg(theme::ghost_hover()))
                            .child(div().flex_none().w(px(62.)).font_family(theme::mono_font()).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(at))
                            .child(div().flex_none().max_w(px(280.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(theme::text_sm()).text_color(theme::accent_text()).child(who))
                            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().font_family(theme::mono_font()).child(what))
                            .tooltip(ui::tooltip("Click to copy"))
                            .on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&h)
        .flex_1()
        .min_h_0(), &h) };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .child(div().p(px(12.)).pb(px(0.)).child(top))
            .child(if empty { ui::empty_state("key", if running { "Waiting…" } else if monitor { "Not monitoring" } else { "Not subscribed" }, if monitor { "Commands the server runs show here, newest first." } else { "Messages published to the channels show here, newest first (the last 1,000 are kept)." }).into_any_element() } else { list.into_any_element() })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_remembers_its_pattern() {
        let t = RedisTool::Delete { pattern: "user:*".into() };
        assert_eq!((t.title(), RedisTool::Monitor.title()), ("Delete keys", "Monitor"));
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<RedisTool>(&json).unwrap(), t);
        assert_eq!(now_clock().len(), 8);
    }
}
