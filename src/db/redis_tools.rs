//! Redis tools beyond browsing keys: deleting the keys that match a pattern, finding the biggest
//! keys, Pub/Sub and Monitor. Keys are only ever read with SCAN (never KEYS), in chunks, so the server
//! stays answering; the views call a chunk at a time and show their progress between them.

use super::{Conn, engine};
use anyhow::Result;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use redis::aio::MultiplexedConnection;

/// Keys one SCAN step asks for, and one UNLINK takes.
pub const STEP: usize = 1000;
/// Keys listed as a sample before a delete.
pub const SAMPLE: usize = 20;
/// Keys the biggest-keys scan looks at at most (past it the answer is a sample).
pub const MAX_LOOKED_AT: u64 = 200_000;
/// Keys the biggest-keys list holds.
pub const TOP: usize = 50;
/// Lines Pub/Sub and Monitor keep (the oldest go).
pub const KEEP: usize = 1000;

/// What the user typed as a pattern (Redis's glob: `*`, `?`, `[ab]`, `\` to take one literally).
pub fn pattern_of(input: &str) -> Result<String, String> {
    let p = input.trim();
    if p.is_empty() {
        return Err("Type a pattern, like user:* or session:*:token".into());
    }
    Ok(p.to_string())
}

/// A pattern that matches every key.
pub fn matches_everything(pattern: &str) -> bool {
    !pattern.is_empty() && pattern.chars().all(|c| c == '*')
}

/// The pattern for the keys under a prefix (a folder of the tree).
pub fn prefix_pattern(prefix: &str) -> String {
    format!("{}*", super::redisdb::glob_escape(prefix))
}

/// One step of a SCAN: where to go on (`"0"` is the end) and the keys found.
pub async fn scan_step(c: &mut MultiplexedConnection, cursor: &str, pattern: &str, count: usize) -> Result<(String, Vec<String>)> {
    let (next, keys): (String, Vec<Vec<u8>>) = redis::cmd("SCAN").arg(cursor).arg("MATCH").arg(pattern).arg("COUNT").arg(count).query_async(c).await?;
    Ok((next, keys.into_iter().map(|k| String::from_utf8_lossy(&k).into_owned()).collect()))
}

/// Removes the keys without blocking the server (UNLINK frees them in the background); how many there were.
pub async fn unlink(c: &mut MultiplexedConnection, keys: &[String]) -> Result<u64> {
    if keys.is_empty() {
        return Ok(0);
    }
    let mut cmd = redis::cmd("UNLINK");
    for k in keys {
        cmd.arg(k.as_bytes());
    }
    Ok(cmd.query_async(c).await?)
}

pub async fn dbsize(c: &mut MultiplexedConnection) -> Result<u64> {
    Ok(redis::cmd("DBSIZE").query_async(c).await?)
}

/// A key with what the biggest-keys list shows.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyInfo {
    pub key: String,
    pub kind: String,
    /// MEMORY USAGE (None: the server didn't say).
    pub bytes: Option<u64>,
    /// Milliseconds left (None: no expiry).
    pub ttl_ms: Option<i64>,
}

/// A step of the biggest-keys scan: the next cursor and the keys of this step with their sizes.
pub async fn measure_step(c: &mut MultiplexedConnection, cursor: &str) -> Result<(String, Vec<KeyInfo>)> {
    let (next, keys) = scan_step(c, cursor, "*", STEP).await?;
    // A command the server refuses (no MEMORY USAGE) leaves that answer empty instead of failing all.
    let mut pipe = redis::pipe();
    pipe.ignore_errors();
    for k in &keys {
        pipe.cmd("MEMORY").arg("USAGE").arg(k.as_bytes()).arg("SAMPLES").arg(5).cmd("TYPE").arg(k.as_bytes()).cmd("PTTL").arg(k.as_bytes());
    }
    let answers: Vec<redis::Value> = if keys.is_empty() { Vec::new() } else { pipe.query_async(c).await? };
    let infos = keys
        .into_iter()
        .zip(answers.chunks(3))
        .map(|(key, a)| {
            let int = |v: Option<&redis::Value>| match v {
                Some(redis::Value::Int(n)) => Some(*n),
                _ => None,
            };
            let kind = match a.get(1) {
                Some(redis::Value::SimpleString(s)) => s.clone(),
                Some(redis::Value::BulkString(b)) => String::from_utf8_lossy(b).into_owned(),
                _ => String::new(),
            };
            key_info(key, kind, int(a.first()), int(a.get(2)))
        })
        .collect();
    Ok((next, infos))
}

/// A key's size and expiry as the commands answer: a size (or none), and PTTL (-1 no expiry, -2 gone).
pub fn key_info(key: String, kind: String, bytes: Option<i64>, pttl: Option<i64>) -> KeyInfo {
    KeyInfo { key, kind, bytes: bytes.filter(|b| *b >= 0).map(|b| b as u64), ttl_ms: pttl.filter(|t| *t >= 0) }
}

/// Keeps the `TOP` biggest of what was and what is new, biggest first (keys of unknown size last).
pub fn merge_top(top: &mut Vec<KeyInfo>, found: Vec<KeyInfo>) {
    top.extend(found);
    top.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.key.cmp(&b.key)));
    // SCAN can return a key twice.
    top.dedup_by(|a, b| a.key == b.key);
    top.truncate(TOP);
}

/// 1536 → "1.5 KB".
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1024. && u < UNITS.len() - 1 {
        v /= 1024.;
        u += 1;
    }
    if u == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[u]) }
}

/// A time to live as people say it: "no expiry", "45 s", "3 h 10 min", "2 d".
pub fn human_ttl(ms: Option<i64>) -> String {
    let Some(ms) = ms else { return "no expiry".into() };
    let s = ms / 1000;
    match s {
        0 => format!("{ms} ms"),
        1..=119 => format!("{s} s"),
        120..=7199 => format!("{} min", s / 60),
        7200..=172_799 => format!("{} h {} min", s / 3600, s % 3600 / 60),
        _ => format!("{} d", s / 86_400),
    }
}

// ---------------------------------------------------------------- live streams

/// What a Pub/Sub or Monitor connection sends up.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A published message: its channel, the pattern it matched (for a pattern subscription), and its text.
    Message { channel: String, pattern: Option<String>, payload: String },
    /// A command the server ran (Monitor).
    Command(MonitorLine),
    /// The connection ended.
    Closed(String),
}

/// A connection of its own, read until it is dropped: dropping it closes the connection.
pub struct Live {
    pub events: UnboundedReceiver<Event>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A client for a connection of its own (through its SSH tunnel when it has one); the tunnel is kept
/// by the returned guard.
async fn own_client(conn: &Conn, db: &str) -> Result<(redis::Client, Option<std::sync::Arc<super::ssh::Tunnel>>)> {
    if !engine::connected(&conn.id) {
        anyhow::bail!(engine::NOT_CONNECTED);
    }
    let secret = engine::secret(conn.id.clone()).await?;
    let (dialed, secret, tunnel) = engine::dial(conn, &secret).await?;
    Ok((super::redisdb::client(&dialed, &secret, db)?, tunnel))
}

/// Subscribes to channels and patterns; their messages arrive as `Event::Message`.
pub async fn subscribe(conn: Conn, db: String, channels: Vec<String>, patterns: Vec<String>) -> Result<Live> {
    let (client, tunnel) = own_client(&conn, &db).await?;
    let mut ps = client.get_async_pubsub().await?;
    for c in &channels {
        ps.subscribe(c.as_str()).await?;
    }
    for p in &patterns {
        ps.psubscribe(p.as_str()).await?;
    }
    let (tx, rx) = unbounded();
    let task = engine::runtime().spawn(async move {
        let _tunnel = tunnel;
        let mut stream = ps.on_message();
        while let Some(m) = stream.next().await {
            let channel = m.get_channel_name().to_string();
            let pattern = if m.from_pattern() { m.get_pattern::<String>().ok() } else { None };
            let payload = String::from_utf8_lossy(m.get_payload_bytes()).into_owned();
            if tx.unbounded_send(Event::Message { channel, pattern, payload }).is_err() {
                return;
            }
        }
        tx.unbounded_send(Event::Closed("The server closed the connection".into())).ok();
    });
    Ok(Live { events: rx, task })
}

/// Publishes a message; how many subscribers got it.
pub async fn publish(c: &mut MultiplexedConnection, channel: &str, message: &str) -> Result<u64> {
    Ok(redis::cmd("PUBLISH").arg(channel).arg(message).query_async(c).await?)
}

/// Starts MONITOR on a connection of its own: every command the server runs arrives as `Event::Command`.
pub async fn monitor(conn: Conn, db: String) -> Result<Live> {
    let (client, tunnel) = own_client(&conn, &db).await?;
    let m = client.get_async_monitor().await?;
    let (tx, rx) = unbounded();
    let task = engine::runtime().spawn(async move {
        let _tunnel = tunnel;
        let mut stream = std::pin::pin!(m.into_on_message::<String>());
        while let Some(line) = stream.next().await {
            if tx.unbounded_send(Event::Command(parse_monitor(&line))).is_err() {
                return;
            }
        }
        tx.unbounded_send(Event::Closed("The server closed the connection".into())).ok();
    });
    Ok(Live { events: rx, task })
}

/// One line of MONITOR: `1339518083.107412 [0 127.0.0.1:60866] "keys" "*"`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MonitorLine {
    /// Seconds since midnight UTC, with fractions (hh:mm:ss.mmm).
    pub time: String,
    pub db: String,
    pub client: String,
    pub command: String,
}

pub fn parse_monitor(line: &str) -> MonitorLine {
    let Some((stamp, rest)) = line.split_once(' ') else { return MonitorLine { command: line.to_string(), ..Default::default() } };
    let Some(inner) = rest.strip_prefix('[').and_then(|r| r.split_once("] ")) else { return MonitorLine { command: line.to_string(), ..Default::default() } };
    let (src, command) = inner;
    let (db, client) = src.split_once(' ').unwrap_or((src, ""));
    // The command's words without their quotes: "set" "a" "1" → set a 1.
    MonitorLine { time: clock(stamp), db: db.to_string(), client: client.to_string(), command: words(command).join(" ") }
}

/// The quoted words of a monitored command, as Redis writes them (`\"`, `\\`, `\n` escaped).
fn words(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (false, '"') => quoted = true,
            (true, '"') => {
                quoted = false;
                out.push(std::mem::take(&mut cur));
            }
            (true, '\\') => match chars.next() {
                Some('n') => cur.push('\n'),
                Some('r') => cur.push('\r'),
                Some('t') => cur.push('\t'),
                Some(o) => cur.push(o),
                None => {}
            },
            (true, c) => cur.push(c),
            (false, _) => {}
        }
    }
    out
}

/// 1339518083.107412 → "16:21:23.107" (UTC).
fn clock(stamp: &str) -> String {
    let Some((secs, frac)) = stamp.split_once('.') else { return stamp.to_string() };
    let Ok(s) = secs.parse::<u64>() else { return stamp.to_string() };
    let day = s % 86_400;
    format!("{:02}:{:02}:{:02}.{}", day / 3600, day % 3600 / 60, day % 60, frac.chars().take(3).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_are_checked_and_made_from_prefixes() {
        assert!(pattern_of("  ").is_err());
        assert_eq!(pattern_of(" user:* ").unwrap(), "user:*");
        assert!(matches_everything("*") && matches_everything("**") && !matches_everything("a*") && !matches_everything(""));
        assert_eq!(prefix_pattern("cache:page:"), "cache:page:*");
        assert_eq!(prefix_pattern("odd[1]*:"), "odd\\[1\\]\\*:*", "a prefix with glob characters is taken literally");
    }

    #[test]
    fn the_biggest_keys_are_kept_in_order() {
        let k = |name: &str, bytes: Option<i64>| key_info(name.into(), "string".into(), bytes, Some(-1));
        let mut top = Vec::new();
        merge_top(&mut top, vec![k("a", Some(10)), k("b", Some(300)), k("c", None)]);
        merge_top(&mut top, vec![k("d", Some(300)), k("e", Some(5)), k("b", Some(300))]);
        assert_eq!(top.iter().map(|x| x.key.as_str()).collect::<Vec<_>>(), ["b", "d", "a", "e", "c"], "biggest first, ties by name, unknown last");
        merge_top(&mut top, (0..100).map(|i| k(&format!("k{i:03}"), Some(1000 + i))).collect());
        assert_eq!((top.len(), top[0].key.as_str(), top[0].bytes), (TOP, "k099", Some(1099)));
        assert_eq!(key_info("x".into(), "hash".into(), Some(-1), Some(-2)), KeyInfo { key: "x".into(), kind: "hash".into(), bytes: None, ttl_ms: None });
        assert_eq!(key_info("x".into(), "".into(), Some(8), Some(1500)).ttl_ms, Some(1500));
    }

    #[test]
    fn sizes_and_times_read_like_people_say_them() {
        assert_eq!((human_bytes(0).as_str(), human_bytes(1023).as_str(), human_bytes(1536).as_str(), human_bytes(5 * 1024 * 1024).as_str()), ("0 B", "1023 B", "1.5 KB", "5.0 MB"));
        assert_eq!(human_ttl(None), "no expiry");
        assert_eq!((human_ttl(Some(250)).as_str(), human_ttl(Some(45_000)).as_str(), human_ttl(Some(600_000)).as_str(), human_ttl(Some(11_400_000)).as_str(), human_ttl(Some(3 * 86_400_000)).as_str()), ("250 ms", "45 s", "10 min", "3 h 10 min", "3 d"));
    }

    #[test]
    fn monitor_lines_are_split() {
        let l = parse_monitor("1339518083.107412 [0 127.0.0.1:60866] \"set\" \"user:1\" \"say \\\"hi\\\"\"");
        assert_eq!((l.time.as_str(), l.db.as_str(), l.client.as_str(), l.command.as_str()), ("16:21:23.107", "0", "127.0.0.1:60866", "set user:1 say \"hi\""));
        let lua = parse_monitor("1339518083.107412 [0 lua] \"get\" \"a\"");
        assert_eq!((lua.client.as_str(), lua.command.as_str()), ("lua", "get a"));
        assert_eq!(parse_monitor("something else").command, "something else");
        assert_eq!(parse_monitor("OK").command, "OK");
    }

    /// Run by hand against a throwaway server (OSKL_TEST_REDIS=host:port): scanning, deleting, sizes, Pub/Sub and Monitor.
    #[test]
    fn the_tools_work_on_a_real_server() {
        let Ok(addr) = std::env::var("OSKL_TEST_REDIS") else { return };
        let (host, port) = addr.rsplit_once(':').unwrap();
        let mut conn = Conn::new(super::super::Kind::Redis);
        (conn.host, conn.port) = (host.into(), port.parse().unwrap());
        engine::open(&conn.id);
        engine::runtime().block_on(async {
            let conn2 = conn.clone();
            let run = |text: &'static str| engine::query(conn2.clone(), Default::default(), text.into());
            run("FLUSHDB").await.unwrap();
            run("MSET user:1 a user:2 b user:3 c cache:x d").await.unwrap();
            run("RPUSH biglist 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20").await.unwrap();
            run("SETEX shortlived 100 v").await.unwrap();
            // Count the matches a step at a time, then delete them in steps.
            let found = engine::redis(conn.clone(), "0".into(), |mut c| async move {
                let (mut cursor, mut n) = ("0".to_string(), 0);
                loop {
                    let (next, keys) = scan_step(&mut c, &cursor, "user:*", 2).await?;
                    n += keys.len();
                    cursor = next;
                    if cursor == "0" {
                        return Ok(n);
                    }
                }
            })
            .await
            .unwrap();
            assert_eq!(found, 3);
            let gone = engine::redis(conn.clone(), "0".into(), |mut c| async move {
                let (next, keys) = scan_step(&mut c, "0", "user:*", 1000).await?;
                assert_eq!(next, "0");
                unlink(&mut c, &keys).await
            })
            .await
            .unwrap();
            assert_eq!(gone, 3);
            assert_eq!(engine::redis(conn.clone(), "0".into(), |mut c| async move { dbsize(&mut c).await }).await.unwrap(), 3);
            // Sizes: the list is the biggest, the expiring key has a time to live.
            let (_, infos) = engine::redis(conn.clone(), "0".into(), |mut c| async move { measure_step(&mut c, "0").await }).await.unwrap();
            let mut top = Vec::new();
            merge_top(&mut top, infos);
            assert_eq!(top[0].key, "biglist");
            assert_eq!((top[0].kind.as_str(), top[0].bytes.is_some()), ("list", true));
            assert!(top.iter().find(|k| k.key == "shortlived").unwrap().ttl_ms.is_some_and(|t| t > 0 && t <= 100_000));
            // Pub/Sub: a subscriber gets what is published, by channel and by pattern.
            let mut live = subscribe(conn.clone(), "0".into(), vec!["news".into()], vec!["alerts.*".into()]).await.unwrap();
            let n = engine::redis(conn.clone(), "0".into(), |mut c| async move {
                publish(&mut c, "other", "nobody").await?;
                publish(&mut c, "news", "hello").await?;
                publish(&mut c, "alerts.fire", "hot").await
            })
            .await
            .unwrap();
            assert_eq!(n, 1);
            let first = tokio::time::timeout(std::time::Duration::from_secs(5), live.events.next()).await.unwrap().unwrap();
            assert_eq!(first, Event::Message { channel: "news".into(), pattern: None, payload: "hello".into() });
            let second = tokio::time::timeout(std::time::Duration::from_secs(5), live.events.next()).await.unwrap().unwrap();
            assert_eq!(second, Event::Message { channel: "alerts.fire".into(), pattern: Some("alerts.*".into()), payload: "hot".into() });
            drop(live);
            // Monitor: the commands arrive, parsed.
            let mut mon = monitor(conn.clone(), "0".into()).await.unwrap();
            run("SET watched 1").await.unwrap();
            let seen = loop {
                match tokio::time::timeout(std::time::Duration::from_secs(5), mon.events.next()).await.unwrap().unwrap() {
                    Event::Command(l) if l.command == "SET watched 1" || l.command.eq_ignore_ascii_case("set watched 1") => break l,
                    _ => {}
                }
            };
            assert_eq!(seen.db, "0");
            run("FLUSHDB").await.unwrap();
        });
    }
}
