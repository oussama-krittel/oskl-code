//! An SSH tunnel through the system's `ssh`: `ssh -N -L 127.0.0.1:port:host:port`, a child
//! process that lives as long as the connections that use it. Its arguments are separate argv
//! entries (no shell), and what the user typed may not start with `-`.

use super::{Conn, Kind};
use anyhow::{Result, anyhow};
use std::ops::Range;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

pub struct Tunnel {
    child: Child,
    /// The local end.
    pub port: u16,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

/// The ssh arguments for forwarding `local` to `host:port` on the far side.
pub fn args(conn: &Conn, local: u16, host: &str, port: u16) -> Result<Vec<String>> {
    for (what, v) in [("SSH host", &conn.ssh_host), ("SSH user", &conn.ssh_user), ("SSH key file", &conn.ssh_key), ("host", &host.to_string())] {
        if v.starts_with('-') || v.contains(['\n', '\0']) {
            return Err(anyhow!("The {what} can't start with “-”"));
        }
    }
    let target = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    let mut a: Vec<String> = ["-N", "-L"].map(String::from).into();
    a.push(format!("127.0.0.1:{local}:{target}:{port}"));
    for o in ["ExitOnForwardFailure=yes", "BatchMode=yes", "StrictHostKeyChecking=accept-new", "ConnectTimeout=10", "ServerAliveInterval=30"] {
        a.extend(["-o".into(), o.into()]);
    }
    if conn.ssh_port > 0 {
        a.extend(["-p".into(), conn.ssh_port.to_string()]);
    }
    if !conn.ssh_key.is_empty() {
        a.extend(["-i".into(), conn.ssh_key.clone()]);
    }
    a.push(if conn.ssh_user.is_empty() { conn.ssh_host.clone() } else { format!("{}@{}", conn.ssh_user, conn.ssh_host) });
    Ok(a)
}

// ---------------------------------------------------------------- connection strings

/// Where a connection string points: the part of it that names the server, and that server.
struct Target {
    /// The text to replace with the tunnel's end.
    span: Range<usize>,
    host: String,
    port: u16,
}

fn bad(what: &str) -> anyhow::Error {
    anyhow!("An SSH tunnel needs one server in the connection string: {what}")
}

/// `host`, `host:port` or `[::1]:port`.
fn host_port(s: &str, default: u16) -> Result<(String, u16)> {
    let (host, port) = match s.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((h, rest)) => (h, rest.strip_prefix(':')),
        None => match s.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => (h, Some(p)),
            _ => (s, None),
        },
    };
    if host.is_empty() || host.contains(['/', ',', ' ', '=']) {
        return Err(bad("the host is missing or isn't a plain name"));
    }
    let port = match port {
        None | Some("") => default,
        Some(p) => p.parse().map_err(|_| bad("the port isn't a number"))?,
    };
    Ok((host.to_string(), port))
}

/// The `scheme://user:password@host:port/…` form: where the host and port are.
fn url_target(url: &str, schemes: &[&str], default: u16) -> Result<Target> {
    let lower = url.to_ascii_lowercase();
    let scheme = schemes.iter().find(|s| lower.starts_with(&format!("{s}://"))).ok_or_else(|| bad("it doesn't start with the usual scheme://"))?;
    let start = scheme.len() + 3;
    let end = url[start..].find(['/', '?']).map_or(url.len(), |i| start + i);
    // The password may hold an @: the host follows the last one.
    let at = url[start..end].rfind('@').map_or(start, |i| start + i + 1);
    let hosts = &url[at..end];
    if hosts.contains(',') {
        return Err(bad("it lists several hosts (a replica set); name the one to reach"));
    }
    let (host, port) = host_port(hosts, default)?;
    let rest = url[end..].to_ascii_lowercase();
    if rest.contains("?host=") || rest.contains("&host=") {
        return Err(bad("the host is set in its options"));
    }
    Ok(Target { span: at..end, host, port })
}

/// The `key=value key2='value 2'` form of PostgreSQL: each (key, span of the whole pair).
fn pg_pairs(s: &str) -> Vec<(String, Range<usize>)> {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < b.len() && b[i] != b'=' && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = s[start..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if b.get(i) == Some(&b'\'') {
                i += 1;
                while i < b.len() && b[i] != b'\'' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            } else {
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
            }
        }
        if !key.is_empty() {
            out.push((key, start..i.min(b.len())));
        }
    }
    out
}

/// SQL Server's `Server=tcp:host,1433;…` and `jdbc:sqlserver://host:1433;…`.
fn mssql_target(s: &str) -> Result<Target> {
    if s.to_ascii_lowercase().starts_with("jdbc:sqlserver://") {
        let start = "jdbc:sqlserver://".len();
        let end = s[start..].find(';').map_or(s.len(), |i| start + i);
        let (host, port) = host_port(&s[start..end], 1433)?;
        return Ok(Target { span: start..end, host, port });
    }
    let mut at = 0;
    for part in s.split(';') {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        if matches!(key.trim().to_ascii_lowercase().as_str(), "server" | "data source" | "address" | "addr" | "network address") {
            let from = at + key.len() + 1 + (value.len() - value.trim_start().len());
            let value = value.trim();
            let value = value.get(..4).filter(|p| p.eq_ignore_ascii_case("tcp:")).map_or(value, |_| &value[4..]);
            if value.contains('\\') {
                return Err(bad("a named instance is found through SQL Browser; give the host and port"));
            }
            let (host, port) = match value.rsplit_once(',') {
                Some((h, p)) => (h.trim(), p.trim().parse().map_err(|_| bad("the port isn't a number"))?),
                None => (value, 1433),
            };
            let (host, _) = host_port(host, 0)?;
            return Ok(Target { span: from..at + part.len(), host, port });
        }
        at += part.len() + 1;
    }
    Err(bad("there is no Server= in it"))
}

fn locate(kind: Kind, url: &str) -> Result<Target> {
    let url = url.trim();
    match kind {
        Kind::MongoDb if url.to_ascii_lowercase().starts_with("mongodb+srv://") => {
            Err(anyhow!("A tunnel can't be used with a mongodb+srv:// string: it finds its servers through DNS. Use a mongodb:// string with the host and port"))
        }
        Kind::MongoDb => url_target(url, &["mongodb"], 27017),
        Kind::Postgres if url.contains("://") => url_target(url, &["postgresql", "postgres"], 5432),
        Kind::Postgres => {
            let pairs = pg_pairs(url);
            let find = |k: &str| pairs.iter().find(|(key, _)| key == k);
            let host = find("host").map(|(_, r)| url[r.clone()].split_once('=').map_or("", |(_, v)| v.trim().trim_matches('\'')).to_string()).filter(|h| !h.is_empty() && !h.starts_with('/') && !h.contains(',')).ok_or_else(|| bad("there is no host= (or it is a socket or a list)"))?;
            let port = find("port").map_or(Ok(5432), |(_, r)| url[r.clone()].split_once('=').map_or("", |(_, v)| v.trim().trim_matches('\'')).parse().map_err(|_| bad("the port isn't a number")))?;
            Ok(Target { span: 0..0, host, port })
        }
        Kind::SqlServer => mssql_target(url),
        _ => Err(anyhow!("This connection has no connection string")),
    }
}

/// The server a connection string points to (for the tunnel to reach).
pub fn target(kind: Kind, url: &str) -> Result<(String, u16)> {
    locate(kind, url).map(|t| (t.host, t.port))
}

/// The connection string with its server replaced by the tunnel's local end.
pub fn through(kind: Kind, url: &str, local: u16) -> Result<String> {
    let url = url.trim();
    let t = locate(kind, url)?;
    Ok(match kind {
        Kind::SqlServer if !url.to_ascii_lowercase().starts_with("jdbc:") => format!("{}tcp:127.0.0.1,{local}{}", &url[..t.span.start], &url[t.span.end..]),
        Kind::Postgres if !url.contains("://") => {
            // Its host, hostaddr and port pairs go; the tunnel's come last.
            let mut keep = String::new();
            for (key, r) in pg_pairs(url) {
                if !matches!(key.as_str(), "host" | "hostaddr" | "port") {
                    keep.push_str(&url[r]);
                    keep.push(' ');
                }
            }
            format!("{keep}host=127.0.0.1 port={local}")
        }
        _ => format!("{}127.0.0.1:{local}{}", &url[..t.span.start], &url[t.span.end..]),
    })
}

/// Opens the tunnel and waits until its local end accepts connections.
pub async fn open(conn: &Conn, host: &str, port: u16) -> Result<Tunnel> {
    // A free port: bound, read, let go (ssh takes it a moment later).
    let local = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let mut child = crate::system::command(if cfg!(target_os = "macos") { "/usr/bin/ssh" } else { "ssh" }).args(args(conn, local, host, port)?).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| anyhow!("ssh: {e}"))?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            let mut err = String::new();
            if let Some(mut s) = child.stderr.take() {
                std::io::Read::read_to_string(&mut s, &mut err).ok();
            }
            return Err(anyhow!("SSH tunnel failed ({status}): {}", err.trim()));
        }
        if tokio::net::TcpStream::connect(("127.0.0.1", local)).await.is_ok() {
            // Read on, so a full pipe never stops ssh.
            if let Some(mut s) = child.stderr.take() {
                std::thread::spawn(move || std::io::copy(&mut s, &mut std::io::sink()).ok());
            }
            return Ok(Tunnel { child, port: local });
        }
        if start.elapsed() > Duration::from_secs(15) {
            child.kill().ok();
            child.wait().ok();
            return Err(anyhow!("SSH tunnel: no answer in 15 s"));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_built_without_a_shell() {
        let mut c = Conn::new(super::super::Kind::Postgres);
        c.ssh_host = "bastion.example.com".into();
        c.ssh_user = "me".into();
        c.ssh_port = 2222;
        c.ssh_key = "/Users/me/.ssh/id key".into();
        let a = args(&c, 50000, "db.internal", 5432).unwrap();
        assert_eq!(&a[..3], ["-N", "-L", "127.0.0.1:50000:db.internal:5432"]);
        assert!(a.windows(2).any(|w| w == ["-o", "ExitOnForwardFailure=yes"]) && a.windows(2).any(|w| w == ["-i", "/Users/me/.ssh/id key"]));
        assert_eq!(a.last().unwrap(), "me@bastion.example.com");
        c.ssh_host = "-oProxyCommand=evil".into();
        assert!(args(&c, 1, "h", 1).is_err());
        c.ssh_host = "ok".into();
        assert!(args(&c, 1, "-x", 1).is_err());
    }

    #[test]
    fn connection_strings_are_pointed_at_the_tunnel() {
        let t = |kind, url: &str| (target(kind, url).unwrap(), through(kind, url, 50123).unwrap());
        let (pg, mo, ms) = (Kind::Postgres, Kind::MongoDb, Kind::SqlServer);
        assert_eq!(t(pg, "postgres://me:p%40ss@db.internal:6543/shop?sslmode=require"), (("db.internal".into(), 6543), "postgres://me:p%40ss@127.0.0.1:50123/shop?sslmode=require".into()));
        assert_eq!(t(pg, "postgresql://db.internal/shop").0, ("db.internal".into(), 5432));
        assert_eq!(t(pg, "postgres://u:a@b@[::1]/x").1, "postgres://u:a@b@127.0.0.1:50123/x", "an @ in the password, an IPv6 host");
        assert_eq!(t(pg, "host=db.internal port=5433 user=me password='a b' dbname=shop"), (("db.internal".into(), 5433), "user=me password='a b' dbname=shop host=127.0.0.1 port=50123".into()));
        assert_eq!(t(mo, "mongodb://root:secret@mongo.internal:27018/admin?authSource=admin").1, "mongodb://root:secret@127.0.0.1:50123/admin?authSource=admin");
        assert_eq!(t(mo, "mongodb://mongo.internal").0, ("mongo.internal".into(), 27017));
        assert_eq!(t(ms, "Server=tcp:sql.internal,1444;Database=shop;User Id=sa;Password=a;b").1, "Server=tcp:127.0.0.1,50123;Database=shop;User Id=sa;Password=a;b");
        assert_eq!(t(ms, "Data Source=sql.internal;User Id=sa").0, ("sql.internal".into(), 1433));
        assert_eq!(t(ms, "jdbc:sqlserver://sql.internal:1444;databaseName=shop").1, "jdbc:sqlserver://127.0.0.1:50123;databaseName=shop");
        // What can't be tunneled says why.
        let e = |kind, url: &str| through(kind, url, 1).unwrap_err().to_string();
        assert!(e(mo, "mongodb+srv://u:p@cluster0.x.mongodb.net/db").contains("mongodb+srv"));
        assert!(e(mo, "mongodb://a:1,b:2/db?replicaSet=rs").contains("several hosts"));
        assert!(e(pg, "postgres:///shop").contains("host"));
        assert!(e(pg, "postgres://h/x?host=other").contains("options"));
        assert!(e(ms, "Server=sql\\SQLEXPRESS;User Id=sa").contains("named instance"));
        assert!(e(ms, "Database=x").contains("Server="));
    }
}
