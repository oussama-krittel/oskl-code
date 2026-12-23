//! The connect form: its fields, Test, Save, Delete and Connect.

use gpui_kit::component::scroll::ScrollableElement as _;
use super::*;

impl Form {
    pub(super) fn new(conn: Conn, saved: bool, project: Option<PathBuf>, subs: &mut Vec<Subscription>, window: &mut Window, cx: &mut Context<DbView>) -> Form {
        let password = input("Password", "", cx);
        password.update(cx, |e, _| e.secret = true);
        let f = Form {
            name: input("Connection name", &conn.name, cx),
            group: input("Parent/Sub", &conn.group, cx),
            host: input("Host", &conn.host, cx),
            port: input("Port", &conn.port.to_string(), cx),
            user: input("Username", &conn.user, cx),
            password,
            database: input("", &conn.database, cx),
            url: input("", "", cx),
            ssh_host: input("bastion.example.com", &conn.ssh_host, cx),
            ssh_port: input("22", &if conn.ssh_port > 0 { conn.ssh_port.to_string() } else { String::new() }, cx),
            ssh_user: input("Username", &conn.ssh_user, cx),
            ssh_key: input("Key file (empty: ssh's own)", &conn.ssh_key, cx),
            ca_file: input("CA certificate file (empty: the system's)", &conn.ca_file, cx),
            project: conn.project.clone().or(project),
            conn,
            saved,
            status: None,
            busy: false,
            task: None,
        };
        // Enter in any field connects.
        for e in [&f.name, &f.group, &f.host, &f.port, &f.user, &f.password, &f.database, &f.url, &f.ssh_host, &f.ssh_port, &f.ssh_user, &f.ssh_key, &f.ca_file] {
            subs.push(cx.subscribe_in(e, window, |v: &mut DbView, _, ev: &EditorEvent, window, cx| {
                if matches!(ev, EditorEvent::Submit) {
                    v.connect(window, cx);
                }
            }));
        }
        f
    }

    /// The settings as typed, and the secret (password or connection string; None: unchanged).
    pub(super) fn read(&self, cx: &App) -> Result<(Conn, Option<String>), String> {
        let t = |e: &Entity<Editor>| e.read(cx).text().trim().to_string();
        let mut c = self.conn.clone();
        c.name = t(&self.name);
        c.group = t(&self.group).trim_matches('/').to_string();
        c.host = t(&self.host);
        c.user = t(&self.user);
        c.database = t(&self.database);
        c.port = match t(&self.port).parse::<u16>() {
            Ok(p) if p > 0 => p,
            _ if c.kind == Kind::Sqlite => 0,
            _ => return Err("The port should be a number from 1 to 65535".into()),
        };
        c.ssh_host = t(&self.ssh_host);
        c.ssh_user = t(&self.ssh_user);
        c.ssh_key = t(&self.ssh_key);
        c.ca_file = t(&self.ca_file);
        c.ssh_port = match t(&self.ssh_port).as_str() {
            "" => 0,
            p => p.parse::<u16>().ok().filter(|p| *p > 0).ok_or("The SSH port should be a number from 1 to 65535")?,
        };
        if [&c.ssh_host, &c.ssh_user, &c.ssh_key].iter().any(|v| v.starts_with('-')) {
            return Err("The SSH host, user and key file can't start with “-”".into());
        }
        if c.kind == Kind::Sqlite {
            if c.database.is_empty() {
                return Err("Choose the database file".into());
            }
            c.host.clear();
            c.ssh_host.clear();
        }
        let secret = if c.use_url { self.url.read(cx).text().trim().to_string() } else { self.password.read(cx).text() };
        if c.use_url && secret.is_empty() {
            return Err("Paste the connection string".into());
        }
        // A tunnel needs a server in the string to reach (not mongodb+srv://, a list of hosts, a socket).
        if c.use_url && !c.ssh_host.is_empty() {
            db::ssh::target(c.kind, &secret).map_err(|e| e.to_string())?;
        }
        if !c.use_url && c.host.is_empty() && c.kind != Kind::Sqlite {
            return Err("The host is needed".into());
        }
        if c.kind == Kind::Redis && c.database.parse::<u32>().is_err() {
            return Err("The Redis database is a number (0 to 15 usually)".into());
        }
        // A saved password stays when the box is left empty.
        let secret = if self.saved && secret.is_empty() && !c.use_url { None } else { Some(secret) };
        Ok((c, secret))
    }

    pub(super) fn set_kind(&mut self, kind: Kind, cx: &mut App) {
        let old = self.conn.kind;
        if old == kind {
            return;
        }
        // Fields still at the old type's defaults take the new one's.
        let swap = |e: &Entity<Editor>, from: &str, to: &str, cx: &mut App| {
            if e.read(cx).text().trim() == from {
                e.update(cx, |e, cx| e.set_text(to, cx));
            }
        };
        swap(&self.port, &old.default_port().to_string(), &kind.default_port().to_string(), cx);
        swap(&self.user, old.default_user(), kind.default_user(), cx);
        swap(&self.database, old.default_database(), kind.default_database(), cx);
        self.conn.kind = kind;
        if !matches!(kind, Kind::Postgres | Kind::SqlServer | Kind::MongoDb) {
            self.conn.use_url = false;
        }
        if kind == Kind::Sqlite && self.host.read(cx).text().trim().is_empty() {
            self.host.update(cx, |e, cx| e.set_text("127.0.0.1", cx));
        }
        self.status = None;
    }
}

impl DbView {
    pub(super) fn form_mut(&mut self) -> Option<&mut Form> {
        match &mut self.body {
            Body::Form(f) => Some(f),
            _ => None,
        }
    }

    pub(super) fn test(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.form_mut() else { return };
        let (conn, secret) = match f.read(cx) {
            Ok(v) => v,
            Err(e) => {
                f.status = Some(Err(e));
                return cx.notify();
            }
        };
        f.busy = true;
        f.status = None;
        let work = engine::run(async move {
            let secret = match secret {
                Some(s) => s,
                None => engine::secret(conn.id.clone()).await?,
            };
            engine::test(conn, secret).await
        });
        f.task = Some(cx.spawn(async move |this, cx| {
            let r = work.await;
            this.update(cx, |v, cx| {
                if let Some(f) = v.form_mut() {
                    f.busy = false;
                    f.status = Some(r.map(|v| format!("Connected · {v}")));
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Saves; Some(id) when it did.
    pub(super) fn save(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let f = self.form_mut()?;
        let (conn, secret) = match f.read(cx) {
            Ok(v) => v,
            Err(e) => {
                f.status = Some(Err(e));
                cx.notify();
                return None;
            }
        };
        match db::save(&conn, secret.as_deref()) {
            Ok(()) => {
                f.conn = conn.clone();
                f.saved = true;
                f.status = Some(Ok("Saved".into()));
                self.open = Open::Edit(conn.id.clone());
                cx.emit(Request::Db(DbRequest::Changed { expand: None }));
                cx.notify();
                Some(conn.id)
            }
            Err(e) => {
                f.status = Some(Err(e));
                cx.notify();
                None
            }
        }
    }

    /// Deletes the saved connection (asking first), then closes the form.
    pub(super) fn ask_delete(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.form_mut() else { return };
        let (id, name) = (f.conn.id.clone(), f.conn.title());
        let weak = cx.entity().downgrade();
        cx.emit(Request::Ask(crate::dialog::Ask {
            title: format!("Delete the connection “{name}”?"),
            detail: "Its saved settings and password are removed. The database itself isn't touched.".into(),
            buttons: vec!["Delete".into()],
            danger: true,
            cancel_default: false,
            cancel_label: None,
            output: None,
            on_answer: std::rc::Rc::new(move |_, _, cx: &mut App| {
                db::delete(&id).ok();
                if let Some(v) = weak.upgrade() {
                    v.update(cx, |_, cx| {
                        cx.emit(Request::Db(DbRequest::Changed { expand: None }));
                        cx.emit(Request::Db(DbRequest::Close));
                    });
                }
            }),
        }));
    }

    /// Saves, opens it in the panel, and closes the form.
    pub(super) fn connect(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.save(cx) {
            cx.emit(Request::Db(DbRequest::Changed { expand: Some(id) }));
            cx.emit(Request::Db(DbRequest::Close));
        }
    }
}

impl DbView {
    pub(super) fn render_form(&self, f: &Form, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let kind = f.conn.kind;
        // In a narrow form a row's fields go onto the next line (they aren't squeezed).
        let row = || div().flex().flex_wrap().items_end().gap(px(12.));
        // A caption above its field.
        let cell = |caption: &str, el: gpui::Div| div().flex().flex_col().gap(px(4.)).child(label(caption)).child(el);
        let types = div().flex().flex_wrap().gap(px(6.)).children(Kind::ALL.map(|k| {
            let on = k == kind;
            let id = format!("db-type-{}", k.id());
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id.clone())
                .flex()
                .items_center()
                .gap(px(6.))
                .h(theme::h_ctl())
                .px(px(12.))
                .rounded(theme::r_md())
                .when(on, |d| d.bg(theme::accent_soft()).text_color(theme::accent_text()))
                .when(!on, |d| d.bg(theme::ghost_fill()).text_color(theme::fg()).hover(|s| s.bg(theme::fg().opacity(0.16))))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(f) = v.form_mut() {
                        f.set_kind(k, cx);
                    }
                    cx.notify();
                }))
                .child(kind_badge(k))
                .child(k.label())
        }));
        let scope_choice = |id: &'static str, text: &'static str, on: bool, enabled: bool, workspace: bool, cx: &mut Context<Self>| {
            ui::segment(id, text, on)
                .debug_selector(move || id.to_string())
                .when(!enabled, |d| d.text_color(theme::fg_muted()))
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(f) = v.form_mut() {
                            f.conn.project = if workspace { f.project.clone() } else { None };
                        }
                        cx.notify();
                    }))
                })
        };
        let workspace = f.conn.project.is_some();
        let toggle = |id: &'static str, text: &'static str, on: bool, set: fn(&mut Conn, bool), cx: &mut Context<Self>| {
            div().flex().items_center().gap(px(8.)).child(div().text_color(theme::fg()).child(text)).child(switch(id, on).on_click(cx.listener(move |v, _, _, cx| {
                if let Some(f) = v.form_mut() {
                    set(&mut f.conn, !on);
                    f.status = None;
                }
                cx.notify();
            })))
        };
        let url_ok = matches!(kind, Kind::Postgres | Kind::SqlServer | Kind::MongoDb);
        let (db_label, db_hint) = match kind {
            Kind::Postgres => ("Database", "postgres"),
            Kind::SqlServer => ("Database", "master"),
            Kind::MongoDb => ("Auth database", "admin"),
            Kind::Redis => ("Database number", "0"),
            Kind::RabbitMq => ("Virtual host", "/"),
            Kind::MySql => ("Database (optional)", ""),
            Kind::Sqlite => ("Database file", "/path/to/file.db"),
        };
        f.database.update(cx, |e, _| e.placeholder = db_hint.into());
        let url_hint = match kind {
            Kind::Postgres => "postgresql://user:password@host:5432/database?sslmode=require",
            Kind::SqlServer => "Server=tcp:host,1433;Database=db;User Id=sa;Password=…;Encrypt=true",
            _ => "mongodb+srv://user:password@cluster.example.net/?retryWrites=true",
        };
        f.url.update(cx, |e, _| e.placeholder = url_hint.into());
        let note: Option<&str> = match kind {
            Kind::SqlServer => Some("Signs in with a SQL Server login (user name and password). Windows (NTLM) and Microsoft Entra sign-in aren't supported."),
            Kind::RabbitMq => Some("Uses RabbitMQ's management plugin (its HTTP API, port 15672 by default). If nothing answers, enable it on the server: rabbitmq-plugins enable rabbitmq_management"),
            Kind::MongoDb => Some("Queries are written like in mongosh: db.users.find({age: {$gt: 30}}), updateOne, aggregate([…])…"),
            Kind::Redis => Some("Leave Username empty unless the server uses ACL users. Queries are commands, one per line."),
            Kind::MySql => Some("MySQL and MariaDB. A script's statements run one after another, each with its own result."),
            Kind::Sqlite => Some("A SQLite file. “main” in the tree is the file itself. Read-only opens it read-only."),
            Kind::Postgres => None,
        };
        let status = f.status.clone();
        let tls_label = match kind {
            Kind::SqlServer => "Encrypt",
            Kind::RabbitMq => "HTTPS",
            Kind::Postgres => "SSL",
            _ => "TLS",
        };
        let foc = [&f.name, &f.group, &f.host, &f.port, &f.user, &f.password, &f.database, &f.url, &f.ssh_host, &f.ssh_port, &f.ssh_user, &f.ssh_key, &f.ca_file].map(|e| has_focus(e, window, cx));
        let ff = |i: usize, e: &Entity<Editor>, w: f32| field_box(e, w, foc[i]);
        // A file chosen in the system's panel goes into the field.
        let choose = |id: &'static str, target: Entity<Editor>, cx: &mut Context<Self>| {
            button(id, "Choose…", None, false).on_click(cx.listener(move |_, _, window, cx| {
                let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose".into()) });
                let target = target.clone();
                cx.spawn_in(window, async move |_, cx| {
                    if let Ok(Ok(Some(paths))) = rx.await
                        && let Some(p) = paths.first()
                    {
                        cx.update(|_, cx| target.update(cx, |e, cx| e.set_text(&p.to_string_lossy(), cx))).ok();
                    }
                })
                .detach();
            }))
        };
        let fields = if kind == Kind::Sqlite {
            div().flex().flex_col().gap(px(16.)).child(row().child(cell(db_label, ff(6, &f.database, 400.))).child(choose("db-choose-file", f.database.clone(), cx)))
        } else if f.conn.use_url && url_ok {
            div().flex().flex_col().gap(px(16.)).child(cell("Connection string", ff(7, &f.url, 560.))).child(indented(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(crate::keybindings::shown("Kept in your Keychain, like passwords."))))
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(row().child(cell("Host", ff(2, &f.host, 360.))).child(cell(if kind == Kind::RabbitMq { "API port" } else { "Port" }, ff(3, &f.port, 96.))))
                .child(row().child(cell("Username", ff(4, &f.user, 260.))).child(cell("Password", ff(5, &f.password, 260.))))
                .when(f.saved, |d| d.child(indented(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(crate::keybindings::shown("Password saved in your Keychain: leave it empty to keep it")))))
                .child(cell(db_label, ff(6, &f.database, 260.)))
        };
        let options = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(24.))
            .when(!(f.conn.use_url && url_ok) && kind != Kind::Sqlite, |d| {
                d.child(toggle("db-tls", tls_label, f.conn.tls, |c, on| c.tls = on, cx))
                    .when(f.conn.tls || kind == Kind::SqlServer, |d| d.child(toggle("db-trust", "Trust server certificate", f.conn.trust_cert, |c, on| c.trust_cert = on, cx)))
            })
            // Also with a connection string: a replica set's members are named as its own network sees them.
            .when(kind == Kind::MongoDb, |d| d.child(toggle("db-direct", "Direct connection", f.conn.direct, |c, on| c.direct = on, cx)))
            .when(url_ok, |d| d.child(toggle("db-url", "Use connection string", f.conn.use_url, |c, on| c.use_url = on, cx)))
            .child(toggle("db-read-only", "Read-only", f.conn.read_only, |c, on| c.read_only = on, cx));
        // A color for the tab and header, red for production.
        let swatch = |color: &'static str, rgb: Option<u32>, cx: &mut Context<Self>| {
            let on = f.conn.color == color;
            let id = format!("db-color-{}", if color.is_empty() { "none" } else { color });
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id.clone())
                .flex_none()
                .size(px(18.))
                .rounded_full()
                .border_2()
                .border_color(if on { theme::fg() } else { gpui::transparent_black() })
                .bg(rgb.map_or(theme::ghost_fill(), theme::c))
                .tooltip(ui::tooltip_text(if color.is_empty() { "No color".to_string() } else { color.to_string() }))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(f) = v.form_mut() {
                        f.conn.color = color.to_string();
                    }
                    cx.notify();
                }))
        };
        let colors = div().flex().items_center().gap(px(6.)).child(swatch("", None, cx)).children(db::COLORS.map(|(name, rgb)| swatch(name, Some(rgb), cx)));
        let ssh = (kind != Kind::Sqlite).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(label("SSH tunnel (through the system's ssh; leave the host empty for none)"))
                .when(f.conn.use_url, |d| d.child(indented(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child("The connection string's host and port are reached through the tunnel (one host; not mongodb+srv://)."))))
                .child(row().child(cell("SSH host", ff(8, &f.ssh_host, 260.))).child(cell("Port", ff(9, &f.ssh_port, 70.))).child(cell("Username", ff(10, &f.ssh_user, 140.))))
                .child(row().child(cell("Key file", ff(11, &f.ssh_key, 360.))).child(choose("db-choose-key", f.ssh_key.clone(), cx)))
        });
        let ca = (f.conn.tls && matches!(kind, Kind::Postgres | Kind::MySql | Kind::SqlServer | Kind::MongoDb) && !(f.conn.use_url && url_ok)).then(|| row().child(cell("CA certificate", ff(12, &f.ca_file, 360.))).child(choose("db-choose-ca", f.ca_file.clone(), cx)));
        div()
            .id("db-form")
            .size_full()
            .overflow_y_scrollbar()
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(560.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(24.))
                    .py(px(24.))
                    .text_size(theme::text_md())
                    .child(div().flex().items_center().gap(px(8.)).child(ui::icon("database", theme::fg_dim())).child(div().text_size(theme::text_xl()).font_weight(FontWeight::SEMIBOLD).text_color(theme::fg_bright()).child(if f.saved { "Edit connection" } else { "Connect to server" })))
                    .child(
                        row()
                            .child(cell("Name", ff(0, &f.name, 200.)))
                            .child(cell("Group", ff(1, &f.group, 140.)))
                            .child(cell("Scope", ui::segmented().child(scope_choice("db-scope-global", "Global", !workspace, true, false, cx)).child(scope_choice("db-scope-workspace", "Workspace", workspace, f.project.is_some(), true, cx)))),
                    )
                    .child(indented(div().text_size(theme::text_sm()).text_color(theme::fg_muted()).child(if workspace {
                        format!("Shown only in this workspace ({}).", f.project.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
                    } else {
                        "Shown in every window.".to_string()
                    })))
                    .child(ui::hairline())
                    .child(cell("Server type", types))
                    .child(fields)
                    .child(indented(options))
                    .children(ca.map(indented))
                    .children(ssh.map(indented))
                    .child(indented(cell("Color", colors)))
                    .when_some(note, |d, n| d.child(indented(div().p(px(8.)).rounded(theme::r_md()).bg(theme::ghost_hover()).text_size(theme::text_sm()).text_color(theme::fg_dim()).child(n))))
                    .child(indented(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(button("db-test", if f.busy { "Testing…" } else { "Test" }, Some("sync"), false).on_click(cx.listener(|v, _, _, cx| v.test(cx))))
                            .child(button("db-save", "Save", Some("check"), false).on_click(cx.listener(|v, _, _, cx| {
                                v.save(cx);
                            })))
                            .child(button("db-connect", "Connect", Some("plus"), true).on_click(cx.listener(|v, _, w, cx| v.connect(w, cx))))
                            .child(ui::button("db-close", "Close", Some("close"), ui::Btn::Ghost).debug_selector(|| "db-close".into()).on_click(cx.listener(|_, _, _, cx| cx.emit(Request::Db(DbRequest::Close)))))
                            .when(f.saved, |el| el.child(div().flex_1()).child(button("db-delete", "Delete", Some("trash"), false).text_color(theme::danger()).on_click(cx.listener(|v, _, _, cx| v.ask_delete(cx))))),
                    ))
                    .when_some(status, |d, s| {
                        let (ok, text) = match s {
                            Ok(t) => (true, t),
                            Err(e) => (false, e),
                        };
                        d.child(indented(
                            div()
                                .debug_selector(|| "db-form-status".into())
                                .flex()
                                .gap(px(6.))
                                .items_start()
                                .text_color(theme::fg())
                                .when(!ok, |d| d.p(px(8.)).rounded(theme::r_md()).bg(theme::soft(theme::danger())))
                                .child(ui::small_icon(if ok { "check" } else { "error" }, if ok { theme::success() } else { theme::danger() }))
                                // Long errors wrap, within the form.
                                .child(div().flex_1().min_w_0().child(text)),
                        ))
                    }),
            )
            .into_any_element()
    }
}
