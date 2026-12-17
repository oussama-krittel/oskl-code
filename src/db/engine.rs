//! The thread every database runs on: one small tokio runtime (current-thread), so all
//! connections share one OS thread. A connection opens the first time it's used and closes
//! after `IDLE` without use; the next use opens it again, so nothing waits to be cleaned up.

use super::sql::Structure;
use super::{Conn, Grid, Kind, Node, Page, PageSpec, Scope};
use anyhow::{Result, anyhow};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

/// How long an unused connection stays open.
const IDLE: Duration = Duration::from_secs(10 * 60);
/// How long to wait for a server to answer when connecting.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn runtime() -> &'static tokio::runtime::Handle {
    static RT: OnceLock<tokio::runtime::Handle> = OnceLock::new();
    RT.get_or_init(|| {
        let rt = tokio::runtime::Builder::new_current_thread().enable_io().enable_time().thread_name("oskl-db").build().expect("database runtime");
        let handle = rt.handle().clone();
        std::thread::Builder::new()
            .name("oskl-db".into())
            .stack_size(1 << 20)
            .spawn(move || rt.block_on(close_idle()))
            .expect("database thread");
        handle
    })
}

/// Stops the work when what's waiting for it goes (a newer query, Stop, the tab closed).
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Runs `work` on the database thread; awaitable from GPUI's executor. Dropping the returned
/// future stops the work.
pub fn run<T: Send + 'static>(work: impl Future<Output = Result<T>> + Send + 'static) -> impl Future<Output = Result<T, String>> {
    let task = AbortOnDrop(runtime().spawn(async move { tokio::time::timeout(Duration::from_secs(10 * 60), work).await.map_err(|_| anyhow!("timed out"))? }));
    async move {
        let mut task = task;
        match (&mut task.0).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(clean_error(&format!("{e:#}"))),
            Err(_) => Err("stopped".into()),
        }
    }
}

/// Error text without the drivers' repetition ("error: error: …").
fn clean_error(e: &str) -> String {
    // The MongoDB driver adds its labels, source and the server's raw reply (as hex) to every error.
    let e = e.split(", labels: ").next().unwrap_or(e);
    let mut parts: Vec<&str> = Vec::new();
    for p in e.split(": ") {
        if parts.last() != Some(&p) && !matches!(p, "error" | "Error" | "db error" | "Kind") {
            parts.push(p);
        }
    }
    parts.join(": ")
}

pub(super) enum Client {
    Pg(super::pg::Client),
    Mssql(tokio::sync::Mutex<super::mssql::Client>),
    Mysql(tokio::sync::Mutex<super::mysql::Client>, super::mysql::Kill),
    Sqlite(Arc<super::sqlite::Db>),
    Mongo(mongodb::Client),
    Redis(redis::aio::MultiplexedConnection),
    Rabbit(Arc<super::rabbit::Api>),
}

struct Session {
    client: Arc<Client>,
    used: Instant,
    /// Its SSH tunnel, closed with the last session that uses it.
    _tunnel: Option<Arc<super::ssh::Tunnel>>,
}

/// SSH tunnels by connection id, shared by that connection's sessions.
static TUNNELS: LazyLock<Mutex<HashMap<String, Weak<super::ssh::Tunnel>>>> = LazyLock::new(Default::default);

/// The connection to dial, and its password or connection string: through its SSH tunnel when
/// it has one (a connection string then names the tunnel's local end instead of the server).
pub async fn dial(conn: &Conn, secret: &str) -> Result<(Conn, String, Option<Arc<super::ssh::Tunnel>>)> {
    if conn.ssh_host.trim().is_empty() || conn.kind == Kind::Sqlite {
        return Ok((conn.clone(), secret.to_string(), None));
    }
    let open = TUNNELS.lock().unwrap().get(&conn.id).and_then(Weak::upgrade);
    let tunnel = match open {
        Some(t) => t,
        None => {
            let (host, port) = if conn.use_url { super::ssh::target(conn.kind, secret)? } else { (conn.host.clone(), conn.port) };
            let t = Arc::new(super::ssh::open(conn, &host, port).await?);
            TUNNELS.lock().unwrap().insert(conn.id.clone(), Arc::downgrade(&t));
            t
        }
    };
    let secret = if conn.use_url { super::ssh::through(conn.kind, secret, tunnel.port)? } else { secret.to_string() };
    // MongoDB names its other members as the server's network does: only this one is reachable.
    Ok((Conn { host: "127.0.0.1".into(), port: tunnel.port, direct: conn.direct || conn.kind == Kind::MongoDb, ..conn.clone() }, secret, Some(tunnel)))
}

/// Open connections, by connection id and what they're on (a PostgreSQL database, a Redis
/// database number; empty for the rest).
static SESSIONS: LazyLock<Mutex<HashMap<(String, String), Session>>> = LazyLock::new(Default::default);

async fn close_idle() {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let gone: Vec<Session> = {
            let mut s = SESSIONS.lock().unwrap();
            let old: Vec<_> = s.iter().filter(|(_, v)| v.used.elapsed() > IDLE).map(|(k, _)| k.clone()).collect();
            old.into_iter().filter_map(|k| s.remove(&k)).collect()
        };
        drop(gone);
    }
}

/// Connections the user connected (from the panel). Only these are used: a tab never
/// connects on its own. One that closed while idle opens again when used.
static CONNECTED: LazyLock<Mutex<std::collections::HashSet<String>>> = LazyLock::new(Default::default);

/// The user connected it.
pub fn open(id: &str) {
    CONNECTED.lock().unwrap().insert(id.to_string());
}

/// Closes a connection (it was changed, deleted, or disconnected).
pub fn forget(id: &str) {
    CONNECTED.lock().unwrap().remove(id);
    let gone: Vec<Session> = {
        let mut s = SESSIONS.lock().unwrap();
        let keys: Vec<_> = s.keys().filter(|k| k.0 == id).cloned().collect();
        keys.into_iter().filter_map(|k| s.remove(&k)).collect()
    };
    // Dropped on the database thread: some drivers close politely there.
    if !gone.is_empty() {
        runtime().spawn(async move { drop(gone) });
    }
}

/// A saved password (or connection string), read off the main thread.
pub async fn secret(id: String) -> Result<String> {
    Ok(tokio::task::spawn_blocking(move || super::secret(&id)).await?)
}

/// Whether the user has it connected.
pub fn connected(id: &str) -> bool {
    CONNECTED.lock().unwrap().contains(id)
}

/// Said when a tab needs a connection that isn't connected.
pub const NOT_CONNECTED: &str = "Not connected. Connect from the Databases panel.";

/// The open session for `conn` on `sub`, connecting if there's none (or it broke).
async fn session(conn: &Conn, sub: &str) -> Result<Arc<Client>> {
    if !connected(&conn.id) {
        return Err(anyhow!(NOT_CONNECTED));
    }
    let key = (conn.id.clone(), sub.to_string());
    if let Some(s) = SESSIONS.lock().unwrap().get_mut(&key) {
        let alive = match &*s.client {
            Client::Pg(c) => !c.is_closed(),
            _ => true,
        };
        if alive {
            s.used = Instant::now();
            return Ok(s.client.clone());
        }
    }
    // Off this thread: the Keychain may ask the user first (after an update of the app), and
    // other connections shouldn't wait for that answer.
    let id = conn.id.clone();
    let secret = tokio::task::spawn_blocking(move || super::secret(&id)).await?;
    let (dialed, secret, tunnel) = dial(conn, &secret).await?;
    let client = Arc::new(connect(&dialed, &secret, sub).await?);
    SESSIONS.lock().unwrap().insert(key, Session { client: client.clone(), used: Instant::now(), _tunnel: tunnel });
    Ok(client)
}

async fn connect(conn: &Conn, secret: &str, sub: &str) -> Result<Client> {
    let work = async {
        Ok::<_, anyhow::Error>(match conn.kind {
            Kind::Postgres => Client::Pg(super::pg::connect(conn, secret, sub).await?),
            Kind::SqlServer => Client::Mssql(tokio::sync::Mutex::new(super::mssql::connect(conn, secret).await?)),
            Kind::MongoDb => Client::Mongo(super::mongo::connect(conn, secret).await?),
            Kind::MySql => {
                let (c, kill) = super::mysql::connect(conn, secret).await?;
                Client::Mysql(tokio::sync::Mutex::new(c), kill)
            }
            Kind::Sqlite => Client::Sqlite(Arc::new(super::sqlite::open(conn)?)),
            Kind::Redis => Client::Redis(super::redisdb::connect(conn, secret, sub).await?),
            Kind::RabbitMq => Client::Rabbit(Arc::new(super::rabbit::Api::new(conn, secret)?)),
        })
    };
    // Longer than the drivers' own CONNECT_TIMEOUT (which starts after DNS), so their reason shows, not this.
    let wait = CONNECT_TIMEOUT * 2;
    let target = if conn.use_url { url_host(secret).unwrap_or("the server").to_string() } else { format!("{}:{}", conn.host, conn.port) };
    tokio::time::timeout(wait, work).await.map_err(|_| anyhow!("no answer from {target} in {}s", wait.as_secs()))?
}

/// The host part of a `scheme://user:pass@host/…` connection string, without the credentials.
fn url_host(url: &str) -> Option<&str> {
    let authority = url.split_once("://")?.1.split(['/', '?']).next()?;
    Some(authority.rsplit_once('@').map_or(authority, |(_, h)| h)).filter(|h| !h.is_empty())
}

/// Runs `work` on a SQL Server or MySQL connection. Stopped before its end, the connection is let
/// go (the next query opens another): closing it ends the query on SQL Server, MySQL is told to.
async fn unless_stopped<T>(client: &Arc<Client>, work: impl Future<Output = Result<T>>) -> Result<T> {
    struct LetGo(Option<Arc<Client>>);
    impl Drop for LetGo {
        fn drop(&mut self) {
            if let Some(c) = self.0.take() {
                if let Client::Mysql(_, kill) = &*c {
                    kill.now();
                }
                SESSIONS.lock().unwrap().retain(|_, s| !Arc::ptr_eq(&s.client, &c));
            }
        }
    }
    let mut guard = LetGo(Some(client.clone()));
    let result = work.await;
    guard.0 = None;
    result
}

/// Which session a tree path or scope needs.
fn sub_for(conn: &Conn, first: Option<&str>) -> String {
    match conn.kind {
        Kind::Postgres => first.map(str::to_string).unwrap_or_else(|| conn.database.clone()),
        Kind::Redis => first.and_then(|d| d.strip_prefix("db")).map(str::to_string).unwrap_or_else(|| conn.database.clone()),
        _ => String::new(),
    }
}

/// Connects with settings not saved yet (the form's Test button): the server's version.
pub async fn test(conn: Conn, secret: String) -> Result<String> {
    let sub = sub_for(&conn, None);
    let (dialed, secret, _tunnel) = dial(&conn, &secret).await?;
    let client = connect(&dialed, &secret, &sub).await?;
    match &client {
        Client::Mysql(c, _) => super::mysql::version(&mut *c.lock().await).await,
        Client::Sqlite(db) => super::sqlite::version(db),
        Client::Pg(c) => super::pg::version(c).await,
        Client::Mssql(c) => super::mssql::version(&mut *c.lock().await).await,
        Client::Mongo(c) => super::mongo::version(c).await,
        Client::Redis(c) => super::redisdb::version(&mut c.clone()).await,
        Client::Rabbit(api) => {
            let api = api.clone();
            tokio::task::spawn_blocking(move || api.version()).await?
        }
    }
}

/// What's under `path` in the connection's tree ([] is the connection itself).
pub async fn children(conn: Conn, path: Vec<String>) -> Result<Vec<Node>> {
    let client = session(&conn, &sub_for(&conn, path.first().map(String::as_str))).await?;
    match &*client {
        Client::Pg(c) => super::pg::children(c, &conn, &path).await,
        Client::Mssql(c) => unless_stopped(&client, async { super::mssql::children(&mut *c.lock().await, &path).await }).await,
        Client::Mysql(c, _) => unless_stopped(&client, async { super::mysql::children(&mut *c.lock().await, &path).await }).await,
        Client::Sqlite(db) => blocking(db, move |d| super::sqlite::children(d, &path)).await,
        Client::Mongo(c) => super::mongo::children(c, &path).await,
        Client::Redis(c) => super::redisdb::children(&mut c.clone(), &conn, &path).await,
        Client::Rabbit(api) => {
            let api = api.clone();
            tokio::task::spawn_blocking(move || api.children(&path)).await?
        }
    }
}

/// A page of the table, collection, key or queue at `path`.
pub async fn page(conn: Conn, path: Vec<String>, spec: PageSpec) -> Result<Page> {
    let client = session(&conn, &sub_for(&conn, path.first().map(String::as_str))).await?;
    match &*client {
        Client::Pg(c) => super::pg::page(c, &path, &spec).await,
        Client::Mssql(c) => unless_stopped(&client, async { super::mssql::page(&mut *c.lock().await, &path, &spec).await }).await,
        Client::Mysql(c, _) => unless_stopped(&client, async { super::mysql::page(&mut *c.lock().await, &path, &spec).await }).await,
        Client::Sqlite(db) => blocking(db, move |d| super::sqlite::page(d, &path, &spec)).await,
        Client::Mongo(c) => super::mongo::page(c, &path, &spec).await,
        Client::Redis(c) => super::redisdb::page(&mut c.clone(), &path, &spec).await,
        Client::Rabbit(api) => {
            let api = api.clone();
            tokio::task::spawn_blocking(move || api.page(&path, &spec)).await?
        }
    }
}

/// Runs `work` with a MongoDB connection's client (Compass's tabs).
pub async fn mongo<T, F, Fut>(conn: Conn, work: F) -> Result<T>
where
    F: FnOnce(mongodb::Client) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let client = session(&conn, "").await?;
    match &*client {
        Client::Mongo(c) => work(c.clone()).await,
        _ => Err(anyhow!("not a MongoDB connection")),
    }
}

/// A table's columns, keys and indexes (SQL).
pub async fn structure(conn: Conn, path: Vec<String>) -> Result<Structure> {
    let client = session(&conn, &sub_for(&conn, path.first().map(String::as_str))).await?;
    match &*client {
        Client::Pg(c) => super::pg::structure(c, &path).await,
        Client::Mssql(c) => unless_stopped(&client, async { super::mssql::structure(&mut *c.lock().await, &path).await }).await,
        Client::Mysql(c, _) => unless_stopped(&client, async { super::mysql::structure(&mut *c.lock().await, &path).await }).await,
        Client::Sqlite(db) => blocking(db, move |d| super::sqlite::structure(d, &path)).await,
        _ => Err(anyhow!("not a SQL connection")),
    }
}

/// Runs the statements of edited rows in one transaction: each must change the rows it says (one, or
/// a batch's), else nothing is saved. Never on a read-only connection.
pub async fn save(conn: Conn, path: Vec<String>, statements: Vec<super::sql::Counted>) -> Result<()> {
    if conn.read_only {
        return Err(anyhow!("This connection is read-only"));
    }
    let client = session(&conn, &sub_for(&conn, path.first().map(String::as_str))).await?;
    // On its own task: a tab closed meanwhile must not leave the transaction open.
    runtime()
        .spawn(async move {
            match &*client {
                Client::Pg(c) => super::pg::save_counted(c, &statements).await,
                Client::Mssql(c) => super::mssql::save_counted(&mut *c.lock().await, &statements).await,
                Client::Mysql(c, _) => super::mysql::save_counted(&mut *c.lock().await, &statements).await,
                Client::Sqlite(db) => blocking(db, move |d| super::sqlite::save_counted(d, &statements)).await,
                _ => Err(anyhow!("not a SQL connection")),
            }
        })
        .await?
}

/// Runs DDL (see `ddl`): in one transaction where the engine has them for it, so a failure undoes
/// all; otherwise (MySQL) one by one, and the error says how many went through. Never on a read-only connection.
pub async fn alter(conn: Conn, path: Vec<String>, statements: Vec<String>) -> Result<()> {
    if conn.read_only {
        return Err(anyhow!("This connection is read-only"));
    }
    if conn.kind == Kind::Sqlite {
        let client = session(&conn, "").await?;
        return match &*client {
            Client::Sqlite(db) => blocking(db, move |d| super::sqlite::alter(d, &statements)).await,
            _ => Err(anyhow!("not a SQLite connection")),
        };
    }
    if super::ddl::transactional(conn.kind) {
        return save(conn, path, statements.into_iter().map(|s| (s, 0)).collect()).await;
    }
    let total = statements.len();
    for (i, s) in statements.into_iter().enumerate() {
        if let Err(e) = query(conn.clone(), Scope::default(), s).await {
            return Err(anyhow!("{e}{}", if i == 0 { String::new() } else { format!(" (statement {} of {total}; the {i} before it ran)", i + 1) }));
        }
    }
    Ok(())
}

/// Runs `work` with a Redis connection's client on database `db` (a number), for the Redis tools.
pub async fn redis<T, F, Fut>(conn: Conn, db: String, work: F) -> Result<T>
where
    F: FnOnce(redis::aio::MultiplexedConnection) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let client = session(&conn, &db).await?;
    match &*client {
        Client::Redis(c) => work(c.clone()).await,
        _ => Err(anyhow!("not a Redis connection")),
    }
}

/// `redis` for work that writes (UNLINK, PUBLISH): refused on a read-only connection.
pub async fn redis_write<T, F, Fut>(conn: Conn, db: String, work: F) -> Result<T>
where
    F: FnOnce(redis::aio::MultiplexedConnection) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    if conn.read_only {
        return Err(anyhow!("This connection is read-only"));
    }
    redis(conn, db, work).await
}

/// Runs blocking SQLite work off the database thread. Dropped before its end, the statement is interrupted.
async fn blocking<T: Send + 'static>(db: &Arc<super::sqlite::Db>, work: impl FnOnce(&super::sqlite::Db) -> Result<T> + Send + 'static) -> Result<T> {
    struct Interrupt(Option<Arc<super::sqlite::Db>>);
    impl Drop for Interrupt {
        fn drop(&mut self) {
            if let Some(d) = &self.0 {
                d.interrupt.interrupt();
            }
        }
    }
    let mut guard = Interrupt(Some(db.clone()));
    let d = db.clone();
    let result = tokio::task::spawn_blocking(move || work(&d)).await?;
    guard.0 = None;
    result
}

/// `mongo` for work that writes: refused on a read-only connection.
pub async fn mongo_write<T, F, Fut>(conn: Conn, work: F) -> Result<T>
where
    F: FnOnce(mongodb::Client) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    if conn.read_only {
        return Err(anyhow!("This connection is read-only"));
    }
    mongo(conn, work).await
}

/// Runs a query (SQL, a MongoDB shell command, Redis commands, RabbitMQ API calls): one
/// result per statement.
pub async fn query(conn: Conn, scope: Scope, text: String) -> Result<Vec<Grid>> {
    let client = session(&conn, &sub_for(&conn, scope.database.as_deref())).await?;
    match &*client {
        Client::Pg(c) => super::pg::query(c, &text).await,
        Client::Mssql(c) => unless_stopped(&client, async { super::mssql::query(&mut *c.lock().await, scope.database.as_deref(), &text).await }).await,
        Client::Mysql(c, _) => unless_stopped(&client, async { super::mysql::query(&mut *c.lock().await, scope.database.as_deref(), &text).await }).await,
        Client::Sqlite(db) => blocking(db, move |d| super::sqlite::query(d, &text)).await,
        Client::Mongo(c) => super::mongo::query(c, &scope, &text).await,
        Client::Redis(c) => super::redisdb::query(&mut c.clone(), &text).await,
        Client::Rabbit(api) => {
            let api = api.clone();
            tokio::task::spawn_blocking(move || api.query(&text)).await?
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dropped_work_stops() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static DONE: AtomicBool = AtomicBool::new(false);
        let work = super::run(async {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            DONE.store(true, Ordering::SeqCst);
            Ok(())
        });
        drop(work);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!DONE.load(Ordering::SeqCst), "stopped when nobody waits for it");
    }

    #[test]
    fn url_host_hides_credentials() {
        assert_eq!(super::url_host("mongodb+srv://u:p@x.mongodb.net/db?a=1"), Some("x.mongodb.net"));
        assert_eq!(super::url_host("postgres://h1:5432,h2:5432"), Some("h1:5432,h2:5432"));
        assert_eq!(super::url_host("Server=tcp:h,1433;User Id=u"), None);
    }

    #[test]
    fn driver_errors_read_cleanly() {
        assert_eq!(super::clean_error("db error: error: relation \"x\" does not exist"), "relation \"x\" does not exist");
        assert_eq!(
            super::clean_error("Kind: Command failed: Error code 13 (Unauthorized): Command listDatabases requires authentication, labels: {}, source: None, server response: Some(RawDocumentBuf { data: \"7000\" })"),
            "Command failed: Error code 13 (Unauthorized): Command listDatabases requires authentication"
        );
    }
}
