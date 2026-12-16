//! The panel's right-click menus, and what they start: Server activity, Import, Back up and Restore.
//! Backups run the database's own tools (see `db::backup`); their words go to the Output panel.

use super::*;
use crate::db::{backup, sql};
use crate::db_view::RedisTool;

/// A tool the job needs, by what is asked (None: no tool, SQLite's copy).
fn tool_for(kind: db::Kind, restore: bool) -> Option<&'static str> {
    match (kind, restore) {
        (db::Kind::Postgres, false) => Some("pg_dump"),
        (db::Kind::Postgres, true) => Some("pg_restore"),
        (db::Kind::MySql, false) => Some("mysqldump"),
        (db::Kind::MySql, true) => Some("mysql"),
        (db::Kind::MongoDb, false) => Some("mongodump"),
        (db::Kind::MongoDb, true) => Some("mongorestore"),
        _ => None,
    }
}

/// The name a backup file starts with: what is saved, and when.
fn file_name(kind: db::Kind, what: &str) -> String {
    let ext = match kind {
        db::Kind::Postgres => "dump",
        db::Kind::MySql => "sql",
        db::Kind::Sqlite => "db",
        _ => "archive",
    };
    format!("{}-{}.{ext}", what.replace(['/', ':'], "_"), chrono::Local::now().format("%Y-%m-%d"))
}

/// Redis's tools for a database number; `prefix`: the keys under a folder of the tree.
fn redis_items(c: &Conn, db: &str, prefix: Option<&str>, items: &mut Vec<Option<ui::PopItem<DbPanel>>>) {
    let open = |tool: RedisTool, (i, db): (String, String)| move |_: &mut DbPanel, _: &mut gpui::Window, cx: &mut Context<DbPanel>| cx.emit(Request::Db(DbRequest::Open(Open::Redis { conn: i.clone(), db: db.clone(), tool: tool.clone() })));
    let who = || (c.id.clone(), db.to_string());
    if !c.read_only {
        let pattern = prefix.map(db::redis_tools::prefix_pattern).unwrap_or_default();
        items.push(ui::pop_item::<DbPanel>("Delete keys matching…", "", open(RedisTool::Delete { pattern }, who())));
    }
    if prefix.is_none() {
        items.push(ui::pop_item::<DbPanel>("Biggest keys", "", open(RedisTool::Biggest, who())));
        items.push(ui::pop_item::<DbPanel>("Pub/Sub", "", open(RedisTool::PubSub, who())));
        items.push(ui::pop_item::<DbPanel>("Monitor", "", open(RedisTool::Monitor, who())));
    }
}

/// What can be done with a schema (a database, for MySQL and SQLite): make a table.
fn schema_items(c: &Conn, path: &[String], items: &mut Vec<Option<ui::PopItem<DbPanel>>>) {
    let (i, p) = (c.id.clone(), path.to_vec());
    items.push(ui::pop_item::<DbPanel>("Compare structure with…", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Compare { conn: i.clone(), path: p.clone(), structure: true })))));
    let (i, p) = (c.id.clone(), path.to_vec());
    items.push(ui::pop_item::<DbPanel>("Show diagram", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Diagram { conn: i.clone(), path: p.clone() })))));
    if !c.read_only {
        let (i, p) = (c.id.clone(), path.to_vec());
        items.push(ui::pop_item::<DbPanel>("New table…", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::NewTable { conn: i.clone(), path: p.clone() })))));
    }
}

impl DbPanel {
    /// A right-click on a connection: what can be done with it.
    pub(super) fn conn_menu(&mut self, ci: usize, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let c = self.conns[ci].clone();
        let id = c.id.clone();
        let live = engine::connected(&id) && !self.connecting.contains(&id);
        let mut items: Vec<Option<ui::PopItem<DbPanel>>> = Vec::new();
        if live {
            let i = id.clone();
            items.push(ui::pop_item::<DbPanel>("New query", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Query { conn: i.clone(), path: Vec::new() })))));
            if c.kind == db::Kind::Redis {
                items.push(None);
                redis_items(&c, &c.database, None, &mut items);
            }
            if db::activity::supported(c.kind) {
                let i = id.clone();
                items.push(ui::pop_item::<DbPanel>("Server activity", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Activity { conn: i.clone() })))));
            }
            if backup::supported(c.kind) {
                items.push(None);
                let c1 = c.clone();
                items.push(ui::pop_item::<DbPanel>("Back up…", "", move |p, _, cx| p.back_up(c1.clone(), None, cx)));
                if !c.read_only {
                    let c2 = c.clone();
                    items.push(ui::pop_item::<DbPanel>("Restore…", "", move |p, _, cx| p.restore(c2.clone(), None, cx)));
                }
            }
            items.push(None);
            let i = id.clone();
            items.push(ui::pop_item::<DbPanel>("Refresh", "", move |p, _, cx| p.refresh(&i, Vec::new(), cx)));
            let i = id.clone();
            items.push(ui::pop_item::<DbPanel>("Disconnect", "", move |p, _, cx| p.disconnect(&i, cx)));
        } else {
            let i = id.clone();
            items.push(ui::pop_item::<DbPanel>("Connect", "", move |p, _, cx| p.connect(&i, cx)));
        }
        let i = id.clone();
        items.push(ui::pop_item::<DbPanel>("Edit connection", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Edit(i.clone()))))));
        items.push(ui::pop_item::<DbPanel>("Remove connection…", "", move |p, _, cx| p.delete(ci, cx)));
        self.menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }

    /// A right-click on a database or a table of a connection.
    pub(super) fn node_menu(&mut self, ci: usize, node: Node, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let c = self.conns[ci].clone();
        let mut items: Vec<Option<ui::PopItem<DbPanel>>> = Vec::new();
        let (id, path) = (c.id.clone(), node.path.clone());
        match node.kind {
            db::NodeKind::Table if c.kind.is_sql() => {
                let (i, p) = (id.clone(), path.clone());
                items.push(ui::pop_item::<DbPanel>("Open", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Data { conn: i.clone(), path: p.clone() })))));
                if !c.read_only {
                    let (i, p) = (id.clone(), path.clone());
                    items.push(ui::pop_item::<DbPanel>("Import CSV or JSON…", "", move |_, _, cx| {
                        let open = Open::Data { conn: i.clone(), path: p.clone() };
                        crate::db_view::ask_import(&open);
                        cx.emit(Request::Db(DbRequest::Open(open)));
                    }));
                }
                let (i, p) = (id.clone(), path.clone());
                items.push(ui::pop_item::<DbPanel>("New query", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Query { conn: i.clone(), path: p.clone() })))));
                let (i, p) = (id.clone(), path.clone());
                items.push(ui::pop_item::<DbPanel>("Compare with…", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Compare { conn: i.clone(), path: p.clone(), structure: false })))));
            }
            db::NodeKind::Database if c.kind == db::Kind::Redis => redis_items(&c, node.label.trim_start_matches("db"), None, &mut items),
            db::NodeKind::Folder if c.kind == db::Kind::Redis => redis_items(&c, path[0].trim_start_matches("db"), Some(path.get(1).map_or("", |p| p.trim_start_matches('\u{2}'))), &mut items),
            db::NodeKind::Schema if c.kind.is_sql() => {
                let (i, p) = (id.clone(), path.clone());
                items.push(ui::pop_item::<DbPanel>("New query", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Query { conn: i.clone(), path: p.clone() })))));
                items.push(None);
                schema_items(&c, &path, &mut items);
            }
            db::NodeKind::Database => {
                let (i, p) = (id.clone(), path.clone());
                items.push(ui::pop_item::<DbPanel>("New query", "", move |_, _, cx| cx.emit(Request::Db(DbRequest::Open(Open::Query { conn: i.clone(), path: p.clone() })))));
                // MySQL's and SQLite's databases are what PostgreSQL's schemas are: they hold the tables.
                if matches!(c.kind, db::Kind::MySql | db::Kind::Sqlite) {
                    items.push(None);
                    schema_items(&c, &path, &mut items);
                }
                if backup::supported(c.kind) {
                    items.push(None);
                    let (c1, name) = (c.clone(), node.label.clone());
                    items.push(ui::pop_item::<DbPanel>("Back up…", "", move |p, _, cx| p.back_up(c1.clone(), Some(name.clone()), cx)));
                    if !c.read_only {
                        let (c2, name) = (c.clone(), node.label.clone());
                        items.push(ui::pop_item::<DbPanel>("Restore…", "", move |p, _, cx| p.restore(c2.clone(), Some(name.clone()), cx)));
                    }
                }
            }
            _ => return,
        }
        self.menu = Some(ui::PopMenu::new(at, items));
        cx.notify();
    }

    /// Runs `job` for `conn` (through its SSH tunnel when it has one) and reports in the Output panel.
    fn run_job(&mut self, conn: Conn, database: Option<String>, file: PathBuf, restore: bool, title: String, cx: &mut Context<Self>) {
        self.jobs.push(title.clone());
        cx.emit(Request::Message(format!("{title}…")));
        cx.notify();
        let (id, shown) = (conn.id.clone(), title.clone());
        cx.spawn(async move |this, cx| {
            let secret = engine::run(engine::secret(id)).await.unwrap_or_default();
            let c2 = conn.clone();
            let work = cx.background_executor().spawn(async move {
                // A tunnel for the tool, kept open until it's done.
                let started = engine::run(async move {
                    let (dialed, secret, tunnel) = engine::dial(&c2, &secret).await?;
                    Ok((dialed, secret, tunnel))
                })
                .await?;
                let (dialed, secret, _tunnel) = started;
                let job = backup::job(&dialed, &secret, database.as_deref(), &file, restore)?;
                let line = job.command_line();
                job.run().map(|out| (line.clone(), out)).map_err(|e| format!("$ {line}\n\n{e}"))
            });
            let outcome = work.await;
            this.update(cx, |p, cx| {
                p.jobs.retain(|j| *j != shown);
                match outcome {
                    Ok((line, out)) => {
                        cx.emit(Request::Output { title: shown.clone(), text: format!("$ {line}\n\n{out}\nDone."), err: false });
                        cx.emit(Request::Message(format!("{shown}: done")));
                    }
                    Err(e) => {
                        let first = e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("failed").to_string();
                        cx.emit(Request::Output { title: format!("{shown} failed"), text: e, err: true });
                        cx.emit(Request::Error(format!("{shown} failed: {first}")));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// "Back up…": a file is chosen, then the database's tool writes it.
    pub(super) fn back_up(&mut self, conn: Conn, database: Option<String>, cx: &mut Context<Self>) {
        if let Some(tool) = tool_for(conn.kind, false)
            && let Err(e) = backup::find_tool(tool)
        {
            return cx.emit(Request::Error(e));
        }
        let what = database.clone().or_else(|| Some(conn.database.clone()).filter(|d| !d.is_empty() && conn.kind != db::Kind::Sqlite)).unwrap_or_else(|| conn.title());
        let what = if conn.kind == db::Kind::Sqlite { conn.title() } else { what };
        let dir = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default();
        let ask = cx.prompt_for_new_path(&dir, Some(&file_name(conn.kind, &what)));
        let title = format!("Back up {what}");
        cx.spawn(async move |this, cx| {
            let Some(file) = ask.await.ok().and_then(|r| r.ok()).flatten() else { return };
            this.update(cx, |p, cx| {
                if conn.kind == db::Kind::Sqlite {
                    p.back_up_sqlite(conn, file, title, cx);
                } else {
                    p.run_job(conn, database, file, false, title, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// SQLite: the driver writes a consistent copy (`VACUUM INTO`), even while the file is in use.
    fn back_up_sqlite(&mut self, conn: Conn, file: PathBuf, title: String, cx: &mut Context<Self>) {
        self.jobs.push(title.clone());
        cx.emit(Request::Message(format!("{title}…")));
        let statement = format!("VACUUM INTO {}", sql::lit(db::Kind::Sqlite, &file.to_string_lossy()));
        let work = engine::run(async move {
            // The file dialog already asked about replacing it.
            std::fs::remove_file(&file).ok();
            engine::query(conn, db::Scope::default(), statement).await.map_err(|e| anyhow::anyhow!(e))?;
            Ok(file)
        });
        cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |p, cx| {
                p.jobs.retain(|j| *j != title);
                match r {
                    Ok(file) => cx.emit(Request::Message(format!("{title}: saved to {}", file.display()))),
                    Err(e) => cx.emit(Request::Error(format!("{title} failed: {e}"))),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// "Restore…": a file is chosen, then asked about, then the database's tool reads it.
    pub(super) fn restore(&mut self, conn: Conn, database: Option<String>, cx: &mut Context<Self>) {
        if conn.read_only {
            return cx.emit(Request::Error(format!("{} is read-only: it can't be restored into", conn.title())));
        }
        if let Some(tool) = tool_for(conn.kind, true)
            && let Err(e) = backup::find_tool(tool)
        {
            return cx.emit(Request::Error(e));
        }
        let ask = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Restore".into()) });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |this, cx| {
            let Some(file) = ask.await.ok().and_then(|r| r.ok()).flatten().and_then(|p| p.into_iter().next()) else { return };
            this.update(cx, |p, cx| p.confirm_restore(conn, database, file, weak, cx)).ok();
        })
        .detach();
    }

    fn confirm_restore(&mut self, conn: Conn, database: Option<String>, file: PathBuf, weak: gpui::WeakEntity<DbPanel>, cx: &mut Context<Self>) {
        let target = match conn.kind {
            db::Kind::Sqlite => conn.database.clone(),
            _ => database.clone().unwrap_or_else(|| if conn.database.is_empty() { conn.title() } else { conn.database.clone() }),
        };
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let effect = match conn.kind {
            db::Kind::Sqlite => "The database file is replaced by this copy (its connection is closed and opened again).",
            db::Kind::Postgres => "Objects in the dump replace those with the same names, in one transaction: if anything fails, nothing changes.",
            db::Kind::MySql => "The SQL in the file runs on the database; tables it creates replace those with the same names. MySQL can't undo that if it fails halfway.",
            _ => "Collections in the archive replace those with the same names (they are dropped first).",
        };
        let title = format!("Restore {name} into {target}");
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: format!("Restore {name}?"),
            detail: format!("Into {target} on {}. {effect} This can't be undone here.", conn.title()),
            buttons: vec!["Restore".into()],
            danger: true,
            cancel_default: true,
            cancel_label: None,
            output: None,
            on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
                if let Some(p) = weak.upgrade() {
                    let (conn, database, file, title) = (conn.clone(), database.clone(), file.clone(), title.clone());
                    p.update(cx, |p, cx| {
                        if conn.kind == db::Kind::Sqlite {
                            p.restore_sqlite(conn, file, title, cx);
                        } else {
                            p.run_job(conn, database, file, true, title, cx);
                        }
                    });
                }
            }),
        }));
    }

    /// SQLite: the file is copied over the database's, beside a copy kept of what was there.
    fn restore_sqlite(&mut self, conn: Conn, from: PathBuf, title: String, cx: &mut Context<Self>) {
        let to = PathBuf::from(&conn.database);
        let is_sqlite = {
            use std::io::Read;
            let mut head = [0u8; 16];
            std::fs::File::open(&from).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"SQLite format 3\0"
        };
        if !is_sqlite {
            return cx.emit(Request::Error(format!("{} isn't a SQLite database file", from.display())));
        }
        // Closed first: nothing writes to the file while it's replaced.
        self.disconnect(&conn.id, cx);
        let kept = to.with_extension("before-restore");
        let result = std::fs::copy(&to, &kept).map(|_| ()).or_else(|e| if to.exists() { Err(e) } else { Ok(()) }).and_then(|_| std::fs::copy(&from, &to)).map(|_| {
            for side in ["-wal", "-shm"] {
                std::fs::remove_file(format!("{}{side}", to.display())).ok();
            }
        });
        match result {
            Ok(()) => {
                cx.emit(Request::Output { title, text: format!("Copied {} over {}.\nThe database as it was is kept as {}.", from.display(), to.display(), kept.display()), err: false });
                cx.emit(Request::Db(DbRequest::Changed { expand: Some(conn.id) }));
            }
            Err(e) => cx.emit(Request::Error(format!("Restore failed: {e}"))),
        }
    }

    /// What is being backed up or restored, shown above the connections.
    pub(super) fn render_jobs(&self) -> Option<gpui::Div> {
        (!self.jobs.is_empty()).then(|| div().flex_none().px(px(12.)).py(px(4.)).text_size(theme::text_sm()).text_color(theme::fg_muted()).child(format!("{}…", self.jobs.join(", "))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_files_are_named_by_what_and_when() {
        let n = file_name(db::Kind::Postgres, "shop/prod");
        assert!(n.starts_with("shop_prod-20") && n.ends_with(".dump") && n.len() == "shop_prod-2026-01-02.dump".len(), "{n}");
        assert!(file_name(db::Kind::MongoDb, "x").ends_with(".archive") && file_name(db::Kind::MySql, "x").ends_with(".sql"));
        assert_eq!((tool_for(db::Kind::Postgres, true), tool_for(db::Kind::Sqlite, false), tool_for(db::Kind::MongoDb, false)), (Some("pg_restore"), None, Some("mongodump")));
    }
}
