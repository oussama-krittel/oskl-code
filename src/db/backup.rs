//! Back up and restore with the databases' own command-line tools (pg_dump and pg_restore,
//! mysqldump and mysql, mongodump and mongorestore), found on the login shell's PATH. Passwords go
//! in environment variables or a private temporary file, never on a command line. SQLite is
//! copied by the driver (`VACUUM INTO`) and a file copy (see the panel).

use crate::util::{url_decode as percent_decode, url_encode as encode};
use super::{Conn, Kind};
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// What to run: the tool, its arguments, and what it needs besides.
#[derive(Debug, Default, PartialEq)]
pub struct Job {
    pub tool: &'static str,
    pub args: Vec<String>,
    /// Environment variables (passwords): never shown.
    pub env: Vec<(String, String)>,
    /// A file fed to the tool's standard input (`mysql < dump.sql`).
    pub stdin: Option<PathBuf>,
    /// A private file the tool reads its password from; removed when it's done.
    pub secret_file: Option<(PathBuf, String)>,
}

/// Whether this kind can be backed up and restored (SQL Server and the key stores have no tool here).
pub fn supported(kind: Kind) -> bool {
    matches!(kind, Kind::Postgres | Kind::MySql | Kind::Sqlite | Kind::MongoDb)
}

/// Where tools live besides the PATH: Homebrew's keg-only client libraries and Postgres.app.
const MORE_DIRS: [&str; 5] = ["/opt/homebrew/bin", "/opt/homebrew/opt/libpq/bin", "/usr/local/opt/libpq/bin", "/Applications/Postgres.app/Contents/Versions/latest/bin", "/usr/local/bin"];

/// What to install when `tool` is missing.
fn install_hint(tool: &str) -> &'static str {
    match tool {
        "pg_dump" | "pg_restore" | "psql" if !cfg!(target_os = "macos") => "Install PostgreSQL's client tools (postgresql-client, or postgresql).",
        "mysqldump" | "mysql" if !cfg!(target_os = "macos") => "Install MySQL's or MariaDB's client tools (mysql-client, or mariadb-client).",
        _ if !cfg!(target_os = "macos") => "Install MongoDB's database tools (mongodb-database-tools).",
        "pg_dump" | "pg_restore" | "psql" => "Install PostgreSQL's client tools (brew install libpq).",
        "mysqldump" | "mysql" => "Install MySQL's client tools (brew install mysql-client).",
        _ => "Install MongoDB's database tools (brew install mongodb-database-tools).",
    }
}

/// Where Windows' installers put these tools, without adding them to PATH: a folder for each version.
fn installed_dirs() -> Vec<PathBuf> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let programs = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_default();
    let versions = |d: &str| std::fs::read_dir(programs.join(d)).into_iter().flatten().flatten().map(|e| e.path().join("bin")).collect::<Vec<_>>();
    let mut dirs: Vec<PathBuf> = ["PostgreSQL", "MySQL", "MongoDB/Tools"].into_iter().flat_map(versions).collect();
    // The newest first.
    dirs.sort_by(|a, b| b.cmp(a));
    dirs
}

/// The full path of `tool`, from the login shell's PATH and the usual places.
pub fn find_tool(tool: &str) -> Result<PathBuf, String> {
    crate::tools::search_path()
        .into_iter()
        .chain(MORE_DIRS.iter().map(PathBuf::from))
        .chain(installed_dirs())
        .find_map(|d| crate::tools::runs_from(&d, tool))
        .ok_or_else(|| format!("{tool} isn't installed (it isn't on your PATH). {}", install_hint(tool)))
}

/// `postgres://user:pass@host/db` as (the URL without the password, the password decoded).
pub fn split_url_password(url: &str) -> (String, Option<String>) {
    let Some((scheme, rest)) = url.split_once("://") else { return (url.to_string(), None) };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let Some(at) = rest[..end].rfind('@') else { return (url.to_string(), None) };
    let Some((user, pass)) = rest[..at].split_once(':') else { return (url.to_string(), None) };
    (format!("{scheme}://{user}@{}", &rest[at + 1..]), Some(percent_decode(pass)))
}

/// `postgres://u@h:5432/old?x=1` with `db` in place of `old`.
fn with_database(url: &str, db: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_string() };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let query = rest.find('?').map_or("", |q| &rest[q..]);
    format!("{scheme}://{}/{}{query}", &rest[..end], encode(db))
}


fn path_arg(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A tool's command line from its pieces; a value that starts with `-` is refused (it would be read as an option).
fn checked(name: &str, v: &str) -> Result<String, String> {
    if v.starts_with('-') || v.contains(['\n', '\0']) {
        return Err(format!("The {name} can't start with “-”"));
    }
    Ok(v.to_string())
}

/// Backs up (or, with `restore`, restores) `database` of this connection to (from) `file`. `secret` is
/// the password, or the connection string; `conn` is the connection to reach (through a tunnel's end when it has one).
pub fn job(conn: &Conn, secret: &str, database: Option<&str>, file: &Path, restore: bool) -> Result<Job, String> {
    let db = database.map(|d| checked("database name", d)).transpose()?;
    let f = path_arg(file);
    let mut env: Vec<(String, String)> = Vec::new();
    match conn.kind {
        Kind::Postgres => {
            let sql_file = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql"));
            // The target: a connection string (its password moved to the environment) or the fields.
            let mut args: Vec<String> = Vec::new();
            if conn.use_url {
                let (url, pass) = split_url_password(secret);
                env.extend(pass.map(|p| ("PGPASSWORD".to_string(), p)));
                // A connection string names its own database: the one asked for replaces it.
                args.push(format!("--dbname={}", db.as_deref().map_or(url.clone(), |d| with_database(&url, d))));
            } else {
                args.extend(["-h".into(), checked("host", &conn.host)?, "-p".into(), conn.port.to_string(), "-U".into(), checked("user", &conn.user)?]);
                if !secret.is_empty() {
                    env.push(("PGPASSWORD".into(), secret.to_string()));
                }
                args.push(format!("--dbname={}", db.clone().unwrap_or_else(|| conn.database.clone())));
                if conn.tls {
                    env.push(("PGSSLMODE".into(), if conn.ca_file.is_empty() { "require" } else { "verify-ca" }.into()));
                }
                if !conn.ca_file.is_empty() {
                    env.push(("PGSSLROOTCERT".into(), conn.ca_file.clone()));
                }
            }
            args.push("--no-password".into());
            Ok(match (restore, sql_file) {
                (false, _) => {
                    args.extend(["--format=custom".into(), "--verbose".into(), format!("--file={f}")]);
                    Job { tool: "pg_dump", args, env, ..Default::default() }
                }
                // A plain SQL dump runs through psql, all or nothing.
                (true, true) => {
                    args.extend(["--set=ON_ERROR_STOP=1".into(), "--single-transaction".into(), format!("--file={f}")]);
                    Job { tool: "psql", args, env, ..Default::default() }
                }
                (true, false) => {
                    args.extend(["--clean".into(), "--if-exists".into(), "--single-transaction".into(), "--verbose".into(), f]);
                    Job { tool: "pg_restore", args, env, ..Default::default() }
                }
            })
        }
        Kind::MySql => {
            let mut args: Vec<String> = vec!["--protocol=TCP".into(), "-h".into(), checked("host", &conn.host)?, "-P".into(), conn.port.to_string()];
            if !conn.user.is_empty() {
                args.extend(["-u".into(), checked("user", &conn.user)?]);
            }
            if !secret.is_empty() {
                env.push(("MYSQL_PWD".into(), secret.to_string()));
            }
            if conn.tls {
                args.push("--ssl-mode=REQUIRED".into());
                if !conn.ca_file.is_empty() {
                    args.push(format!("--ssl-ca={}", conn.ca_file));
                }
            }
            let name = db.or_else(|| Some(conn.database.clone()).filter(|d| !d.is_empty()));
            if restore {
                args.extend(name);
                Ok(Job { tool: "mysql", args, env, stdin: Some(file.to_path_buf()), ..Default::default() })
            } else {
                args.extend(["--single-transaction".into(), "--routines".into(), "--triggers".into(), "--verbose".into(), format!("--result-file={f}")]);
                args.extend(match name {
                    Some(n) => vec!["--databases".into(), n],
                    None => vec!["--all-databases".into()],
                });
                Ok(Job { tool: "mysqldump", args, env, ..Default::default() })
            }
        }
        Kind::MongoDb => {
            // A private config file holds the password; the connection string on the command line has none.
            let (uri, pass) = if conn.use_url {
                split_url_password(secret)
            } else {
                let auth = if conn.user.is_empty() { String::new() } else { format!("{}@", encode(&conn.user)) };
                let source = if conn.user.is_empty() || conn.database.is_empty() { String::new() } else { format!("&authSource={}", encode(&conn.database)) };
                (format!("mongodb://{auth}{}:{}/?directConnection={}{source}", conn.host, conn.port, conn.direct), (!secret.is_empty() && !conn.user.is_empty()).then(|| secret.to_string()))
            };
            let mut args = vec![format!("--uri={uri}")];
            if !conn.use_url && conn.tls {
                args.push("--ssl".into());
                if !conn.ca_file.is_empty() {
                    args.push(format!("--sslCAFile={}", conn.ca_file));
                }
                if conn.trust_cert {
                    args.push("--sslAllowInvalidCertificates".into());
                }
            }
            if let Some(d) = &db {
                args.push(format!("--db={d}"));
            }
            args.push(format!("--archive={f}"));
            let gzip = !restore || is_gzip(file);
            if gzip {
                args.push("--gzip".into());
            }
            if restore {
                args.push("--drop".into());
            }
            let secret_file = pass.map(|p| (std::env::temp_dir().join(format!("oskl-mongo-{}-{}.yaml", std::process::id(), super::new_id())), format!("password: '{}'\n", p.replace('\'', "''"))));
            if let Some((path, _)) = &secret_file {
                args.push(format!("--config={}", path.display()));
            }
            Ok(Job { tool: if restore { "mongorestore" } else { "mongodump" }, args, env, secret_file, ..Default::default() })
        }
        _ => Err(format!("{} has no backup tool here.", conn.kind.label())),
    }
}

/// Whether a file starts with gzip's two bytes (the archive mongodump writes with --gzip).
fn is_gzip(file: &Path) -> bool {
    use std::io::Read;
    let mut m = [0u8; 2];
    std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut m)).is_ok() && m == [0x1f, 0x8b]
}


impl Job {
    /// The command as shown in the Output panel (no passwords: they're not in it).
    pub fn command_line(&self) -> String {
        let q = |a: &str| if a.contains([' ', '\'', '"']) { format!("'{}'", a.replace('\'', "'\\''")) } else { a.to_string() };
        let mut line = std::iter::once(self.tool.to_string()).chain(self.args.iter().map(|a| q(a))).collect::<Vec<_>>().join(" ");
        if let Some(f) = &self.stdin {
            line.push_str(&format!(" < {}", q(&f.to_string_lossy())));
        }
        line
    }

    /// Runs it and waits: what it printed (both streams), or why it failed.
    pub fn run(&self) -> Result<String, String> {
        let program = find_tool(self.tool)?;
        if let Some((path, text)) = &self.secret_file {
            use std::io::Write;
            crate::system::private(std::fs::OpenOptions::new().write(true).create_new(true)).open(path).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("Could not write a private file for the password: {e}"))?;
        }
        let result = (|| {
            let mut cmd = crate::tools::command(&program);
            cmd.args(&self.args).envs(self.env.iter().cloned()).stdout(Stdio::piped()).stderr(Stdio::piped());
            cmd.stdin(match &self.stdin {
                Some(f) => Stdio::from(std::fs::File::open(f).map_err(|e| format!("{}: {e}", f.display()))?),
                None => Stdio::null(),
            });
            let out = cmd.output().map_err(|e| format!("{}: {e}", self.tool))?;
            let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            if out.status.success() { Ok(text) } else { Err(format!("{text}\n{} stopped with {}", self.tool, out.status)) }
        })();
        if let Some((path, _)) = &self.secret_file {
            std::fs::remove_file(path).ok();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(kind: Kind) -> Conn {
        let mut c = Conn::new(kind);
        c.host = "db.local".into();
        c.user = "me".into();
        c
    }

    #[test]
    fn passwords_stay_off_the_command_line() {
        let f = Path::new("/tmp/out dump");
        let j = job(&conn(Kind::Postgres), "s3cret", Some("shop"), f, false).unwrap();
        assert_eq!(j.tool, "pg_dump");
        assert!(j.args.contains(&"--dbname=shop".to_string()) && j.args.contains(&"--format=custom".to_string()) && j.args.contains(&"--file=/tmp/out dump".to_string()));
        assert_eq!(j.env, [("PGPASSWORD".to_string(), "s3cret".to_string())]);
        assert!(!j.command_line().contains("s3cret") && j.command_line().contains("'--file=/tmp/out dump'"));
        let r = job(&conn(Kind::Postgres), "s3cret", Some("shop"), Path::new("/tmp/a.dump"), true).unwrap();
        assert_eq!((r.tool, r.args.contains(&"--single-transaction".to_string()), r.args.last().unwrap().as_str()), ("pg_restore", true, "/tmp/a.dump"));
        assert_eq!(job(&conn(Kind::Postgres), "", None, Path::new("/tmp/a.sql"), true).unwrap().tool, "psql");
        // A connection string: the password goes to the environment, the database asked for replaces its own.
        let mut c = conn(Kind::Postgres);
        c.use_url = true;
        let j = job(&c, "postgres://me:p%40ss@db.local:5432/old?sslmode=require", Some("shop"), f, false).unwrap();
        assert!(j.args.contains(&"--dbname=postgres://me@db.local:5432/shop?sslmode=require".to_string()), "{:?}", j.args);
        assert_eq!(j.env, [("PGPASSWORD".to_string(), "p@ss".to_string())]);
        assert!(j.args.iter().all(|a| !a.contains("p%40ss") && !a.contains("p@ss")));
        // MySQL: the dump goes to a result file, the restore reads the file on standard input.
        let j = job(&conn(Kind::MySql), "pw", None, f, false).unwrap();
        assert_eq!((j.tool, j.env.clone()), ("mysqldump", vec![("MYSQL_PWD".to_string(), "pw".to_string())]));
        assert!(j.args.contains(&"--all-databases".to_string()) && !j.args.iter().any(|a| a == "pw"));
        let r = job(&conn(Kind::MySql), "pw", Some("shop"), f, true).unwrap();
        assert_eq!((r.tool, r.stdin.as_deref(), r.args.last().unwrap().as_str()), ("mysql", Some(f), "shop"));
        assert!(r.command_line().ends_with("< '/tmp/out dump'"));
        // MongoDB: a private file for the password.
        let j = job(&conn(Kind::MongoDb), "pw'x", Some("shop"), f, false).unwrap();
        assert_eq!(j.tool, "mongodump");
        assert!(j.args.iter().any(|a| a.starts_with("--uri=mongodb://me@db.local:27017/")) && j.args.contains(&"--gzip".to_string()) && j.args.contains(&"--db=shop".to_string()));
        assert_eq!(j.secret_file.as_ref().unwrap().1, "password: 'pw''x'\n");
        assert!(j.args.iter().all(|a| !a.contains("pw")));
        assert_eq!(job(&conn(Kind::MongoDb), "", None, f, true).unwrap().args.contains(&"--drop".to_string()), true);
        // What can't be taken as a value: refused.
        assert!(job(&conn(Kind::Postgres), "", Some("-oops"), f, false).is_err());
        assert!(job(&conn(Kind::Redis), "", None, f, false).is_err());
    }

    #[test]
    fn a_url_gives_up_its_password() {
        assert_eq!(split_url_password("postgres://me:a%2Fb%40c@h:1/db"), ("postgres://me@h:1/db".to_string(), Some("a/b@c".to_string())));
        assert_eq!(split_url_password("mongodb://u:p:q@h1,h2/db?x=a@b"), ("mongodb://u@h1,h2/db?x=a@b".to_string(), Some("p:q".to_string())));
        assert_eq!(split_url_password("postgres://me@h/db"), ("postgres://me@h/db".to_string(), None));
        assert_eq!(split_url_password("host=h password=x"), ("host=h password=x".to_string(), None));
    }

    #[test]
    fn a_missing_tool_is_named() {
        let e = find_tool("oskl-no-such-tool").unwrap_err();
        assert!(e.starts_with("oskl-no-such-tool isn't installed (it isn't on your PATH)."), "{e}");
        #[cfg(target_os = "macos")]
        assert!(install_hint("pg_restore").contains("libpq") && install_hint("mysqldump").contains("mysql-client") && install_hint("mongorestore").contains("mongodb-database-tools"));
    }

    #[test]
    fn a_database_replaces_the_one_in_a_url() {
        assert_eq!(with_database("postgres://u@h:5432/old?sslmode=require", "new db"), "postgres://u@h:5432/new%20db?sslmode=require");
        assert_eq!(with_database("postgres://u@h", "x"), "postgres://u@h/x");
    }
}
