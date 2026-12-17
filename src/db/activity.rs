//! What a server is doing: its sessions and the queries they run (PostgreSQL's pg_stat_activity,
//! MySQL's process list, SQL Server's sessions and requests), and the commands that stop one.

use super::{Conn, Grid, Kind, Scope, engine};
use anyhow::{Result, anyhow};

/// A connection to the server and what it is running.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: i64,
    pub user: String,
    pub database: String,
    /// active, idle, idle in transaction, Sleep, running…
    pub state: String,
    /// How long it has been in that state (or running that query).
    pub secs: f64,
    /// The query it runs, or ran last.
    pub query: String,
}

pub fn supported(kind: Kind) -> bool {
    matches!(kind, Kind::Postgres | Kind::MySql | Kind::SqlServer)
}

/// SQL Server can only end a session, not just its query.
pub fn can_cancel(kind: Kind) -> bool {
    matches!(kind, Kind::Postgres | Kind::MySql)
}

fn listing(kind: Kind) -> &'static str {
    match kind {
        Kind::Postgres => {
            "SELECT pid::text, coalesce(usename, ''), coalesce(datname, ''), coalesce(state, ''), \
             coalesce(extract(epoch FROM now() - CASE WHEN state = 'active' THEN query_start ELSE state_change END)::float8::text, '0'), coalesce(query, '') \
             FROM pg_stat_activity WHERE pid <> pg_backend_pid() AND backend_type = 'client backend' \
             ORDER BY (state = 'active') DESC, query_start NULLS LAST"
        }
        // The first statement says which session is ours (left out).
        Kind::MySql => "SELECT CONNECTION_ID(); SHOW FULL PROCESSLIST",
        _ => {
            "SELECT s.session_id, coalesce(s.login_name, ''), coalesce(DB_NAME(s.database_id), ''), coalesce(r.status, s.status), \
             coalesce(r.total_elapsed_time, DATEDIFF(ms, s.last_request_end_time, GETDATE())) / 1000.0, coalesce(t.text, lt.text, '') \
             FROM sys.dm_exec_sessions s \
             LEFT JOIN sys.dm_exec_requests r ON r.session_id = s.session_id \
             LEFT JOIN sys.dm_exec_connections c ON c.session_id = s.session_id \
             OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t \
             OUTER APPLY sys.dm_exec_sql_text(c.most_recent_sql_handle) lt \
             WHERE s.is_user_process = 1 AND s.session_id <> @@SPID ORDER BY CASE WHEN r.session_id IS NULL THEN 1 ELSE 0 END, r.total_elapsed_time DESC"
        }
    }
}

/// The sessions in the answers of `listing`.
pub fn parse(kind: Kind, grids: &[Grid]) -> Result<Vec<Session>> {
    let text = |r: &[Option<String>], i: usize| r.get(i).cloned().flatten().unwrap_or_default();
    let mut out = Vec::new();
    match kind {
        Kind::MySql => {
            let own = grids.first().and_then(|g| g.rows.first()).map(|r| text(r, 0)).unwrap_or_default();
            let list = grids.get(1).ok_or_else(|| anyhow!("The server gave no process list"))?;
            // Id, User, Host, db, Command, Time, State, Info
            for r in &list.rows {
                let id = text(r, 0);
                if id == own {
                    continue;
                }
                let command = text(r, 4);
                let state = if command == "Sleep" { "idle".to_string() } else { [command, text(r, 6)].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ") };
                out.push(Session { id: id.parse()?, user: text(r, 1), database: text(r, 3), state, secs: text(r, 5).parse().unwrap_or(0.), query: text(r, 7) });
            }
        }
        _ => {
            let list = grids.iter().find(|g| !g.columns.is_empty()).ok_or_else(|| anyhow!("The server gave no sessions"))?;
            for r in &list.rows {
                out.push(Session { id: text(r, 0).parse()?, user: text(r, 1), database: text(r, 2), state: text(r, 3), secs: text(r, 4).parse().unwrap_or(0.), query: text(r, 5) });
            }
        }
    }
    Ok(out)
}

pub async fn list(conn: Conn) -> Result<Vec<Session>> {
    let kind = conn.kind;
    if !supported(kind) {
        return Err(anyhow!("{} has no session list here", kind.label()));
    }
    parse(kind, &engine::query(conn, Scope::default(), listing(kind).into()).await?)
}

/// The statement that stops a session's query (`terminate`: the whole session).
pub fn stop_statement(kind: Kind, id: i64, terminate: bool) -> Result<String> {
    Ok(match (kind, terminate) {
        (Kind::Postgres, false) => format!("SELECT pg_cancel_backend({id})"),
        (Kind::Postgres, true) => format!("SELECT pg_terminate_backend({id})"),
        (Kind::MySql, false) => format!("KILL QUERY {id}"),
        (Kind::MySql, true) => format!("KILL {id}"),
        (Kind::SqlServer, true) => format!("KILL {id}"),
        (Kind::SqlServer, false) => return Err(anyhow!("SQL Server can't cancel just a query: terminate the session")),
        _ => return Err(anyhow!("{} has no sessions to stop", kind.label())),
    })
}

pub async fn stop(conn: Conn, id: i64, terminate: bool) -> Result<()> {
    let statement = stop_statement(conn.kind, id, terminate)?;
    engine::query(conn, Scope::default(), statement).await?;
    Ok(())
}

/// A duration as "2 s", "3 min 4 s", "1 h 5 min".
pub fn duration(secs: f64) -> String {
    let s = secs.max(0.) as u64;
    match s {
        0..60 if secs < 1. => "< 1 s".into(),
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        3600..86_400 => format!("{} h {} min", s / 3600, s / 60 % 60),
        _ => format!("{} d {} h", s / 86_400, s / 3600 % 24),
    }
}

/// The query on one line for a table cell.
pub fn one_line(q: &str) -> String {
    q.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(columns: &[&str], rows: &[&[&str]]) -> Grid {
        Grid { columns: columns.iter().map(|c| c.to_string()).collect(), rows: rows.iter().map(|r| r.iter().map(|v| Some(v.to_string())).collect()).collect(), ..Default::default() }
    }

    #[test]
    fn sessions_are_read_from_each_servers_answer() {
        let pg = parse(Kind::Postgres, &[grid(&["pid"; 6], &[&["42", "ann", "shop", "active", "3.5", "SELECT pg_sleep(9)"], &["43", "bob", "", "idle", "120", ""]])]).unwrap();
        assert_eq!((pg[0].id, pg[0].user.as_str(), pg[0].state.as_str(), pg[0].secs, pg[1].database.as_str()), (42, "ann", "active", 3.5, ""));
        // MySQL: our own session (the first answer) isn't listed; Sleep is idle.
        let my = parse(
            Kind::MySql,
            &[grid(&["id"], &[&["7"]]), grid(&["Id", "User", "Host", "db", "Command", "Time", "State", "Info"], &[&["7", "me", "h", "shop", "Query", "0", "starting", "SHOW FULL PROCESSLIST"], &["8", "app", "h", "shop", "Sleep", "30", "", ""], &["9", "app", "h", "shop", "Query", "5", "Sending data", "SELECT 1"]])],
        )
        .unwrap();
        assert_eq!(my.iter().map(|s| (s.id, s.state.as_str(), s.secs)).collect::<Vec<_>>(), [(8, "idle", 30.), (9, "Query · Sending data", 5.)]);
        let ms = parse(Kind::SqlServer, &[grid(&["session_id"; 6], &[&["55", "sa", "master", "running", "0.25", "SELECT 1"]])]).unwrap();
        assert_eq!((ms[0].id, ms[0].secs, ms[0].query.as_str()), (55, 0.25, "SELECT 1"));
        assert!(parse(Kind::Postgres, &[Grid::note("Done")]).is_err());
    }

    #[test]
    fn sessions_are_stopped_by_number_only() {
        assert_eq!(stop_statement(Kind::Postgres, 42, false).unwrap(), "SELECT pg_cancel_backend(42)");
        assert_eq!(stop_statement(Kind::Postgres, 42, true).unwrap(), "SELECT pg_terminate_backend(42)");
        assert_eq!(stop_statement(Kind::MySql, 9, false).unwrap(), "KILL QUERY 9");
        assert_eq!(stop_statement(Kind::MySql, 9, true).unwrap(), "KILL 9");
        assert_eq!(stop_statement(Kind::SqlServer, 55, true).unwrap(), "KILL 55");
        assert!(stop_statement(Kind::SqlServer, 55, false).is_err() && !can_cancel(Kind::SqlServer));
        assert!(stop_statement(Kind::Redis, 1, true).is_err());
    }

    #[test]
    fn durations_read_easily() {
        assert_eq!([0.2, 5.0, 64.0, 3900.0, 90_000.0].map(duration), ["< 1 s", "5 s", "1 min 4 s", "1 h 5 min", "1 d 1 h"]);
        assert_eq!(one_line("SELECT  a,\n   b\tFROM t"), "SELECT a, b FROM t");
    }
}
