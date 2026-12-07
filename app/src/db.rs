//! Talks to PostgreSQL on a background thread so the window never freezes.

use crate::model::{Connection, SslMode};
use crate::sql::{literal, qualified, regclass};
use crate::tunnel::Tunnel;
use eframe::egui;
use postgres::{Client, Config, NoTls, SimpleQueryMessage};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct QueryResult {
    pub statement: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// Rows returned or affected, from the command tag.
    pub affected: Option<u64>,
    pub elapsed_ms: u128,
}

impl QueryResult {
    pub fn has_rows(&self) -> bool {
        !self.columns.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Table,
    View,
    MatView,
    Function,
    Sequence,
}

impl ItemKind {
    pub fn section(self) -> &'static str {
        match self {
            ItemKind::Table => "Tables",
            ItemKind::View => "Views",
            ItemKind::MatView => "Materialized Views",
            ItemKind::Function => "Functions",
            ItemKind::Sequence => "Sequences",
        }
    }
    pub fn editable(self) -> bool {
        self == ItemKind::Table
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub schema: String,
    pub name: String,
    pub kind: ItemKind,
    pub oid: String,
    pub args: String,
}

#[derive(Clone, Debug, Default)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub not_null: bool,
    pub default: String,
    pub primary: bool,
    /// GENERATED … AS IDENTITY: filled in when left out.
    pub identity: bool,
    /// GENERATED ALWAYS AS (…) STORED: computed, never written.
    pub generated: bool,
}

/// A foreign key seen from one table: `columns` of this table match `other_columns` of
/// `schema.table`. In `TableMeta::references` this table holds the constraint; in
/// `referenced_by` the other table does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForeignKey {
    pub name: String,
    pub columns: Vec<String>,
    pub schema: String,
    pub table: String,
    pub other_columns: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TableMeta {
    pub columns: Vec<ColumnInfo>,
    pub references: Vec<ForeignKey>,
    pub referenced_by: Vec<ForeignKey>,
}

impl TableMeta {
    pub fn pk(&self) -> Vec<String> {
        self.columns.iter().filter(|c| c.primary).map(|c| c.name.clone()).collect()
    }
    pub fn type_of(&self, col: &str) -> &str {
        self.columns.iter().find(|c| c.name == col).map(|c| c.data_type.as_str()).unwrap_or("")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Structure {
    pub columns: QueryResult,
    pub indexes: QueryResult,
    pub constraints: QueryResult,
    pub triggers: QueryResult,
}

pub struct DataRequest {
    pub schema: String,
    pub table: String,
    pub where_sql: String,
    pub order_sql: String,
    pub limit: u32,
    pub offset: u64,
    pub count: bool,
}

pub enum Req {
    Schemas { show_system: bool },
    Items { schema: String },
    Data { tab: u64, req: DataRequest },
    Structure { tab: u64, schema: String, table: String },
    Run { tab: u64, statements: Vec<String> },
    /// Statements run together in one transaction (saving edits, dropping...).
    Batch { tab: u64, statements: Vec<String> },
    FunctionDef { tab: u64, oid: String },
    Databases,
    /// Names for the SQL editor's autocomplete; `schema` is the current schema.
    Catalog { schema: String },
    /// The plan for one statement. With `analyze` the statement runs, inside a
    /// transaction (or savepoint) that is rolled back.
    Explain { tab: u64, sql: String, analyze: bool },
    /// Streams every row of `select` to a CSV file with COPY, so the rows never sit in memory.
    Export { tab: u64, select: String, path: std::path::PathBuf },
    /// Streams a CSV file into a table with COPY, in one statement.
    Import { tab: u64, schema: String, table: String, spec: crate::import::Spec },
    /// The sessions connected to the server (pg_stat_activity), without this one.
    Activity,
    /// Cancel a session's running query, or with `terminate` end the session.
    Signal { pid: i32, terminate: bool },
}

/// One connection to the server, from pg_stat_activity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub pid: i32,
    pub user: String,
    pub database: String,
    pub application: String,
    /// Client address, "socket" for a Unix socket, empty when unknown.
    pub client: String,
    /// active, idle, idle in transaction, idle in transaction (aborted), …
    pub state: String,
    /// "Lock: relation" and so on; empty when not waiting.
    pub wait: String,
    /// Seconds since the current (or last) query started.
    pub query_secs: Option<f64>,
    /// Seconds since the open transaction started.
    pub xact_secs: Option<f64>,
    /// Seconds since the state last changed.
    pub state_secs: Option<f64>,
    /// Sessions this one waits for.
    pub blocked_by: Vec<i32>,
    pub query: String,
    /// "client backend" or "autovacuum worker".
    pub backend: String,
}

impl Session {
    /// Seconds to show: the running query, the open transaction, or the time idle.
    pub fn secs(&self) -> Option<f64> {
        match self.state.as_str() {
            "active" => self.query_secs,
            s if s.starts_with("idle in transaction") => self.xact_secs,
            _ => self.state_secs,
        }
    }
}

const ACTIVITY_SQL: &str = "SELECT pid::text, coalesce(usename, ''), coalesce(datname, ''), coalesce(application_name, ''), \
     coalesce(host(client_addr), CASE WHEN client_port = -1 THEN 'socket' ELSE '' END), coalesce(state, ''), \
     coalesce(wait_event_type || ': ' || wait_event, ''), \
     extract(epoch FROM clock_timestamp() - query_start)::float8::text, \
     extract(epoch FROM clock_timestamp() - xact_start)::float8::text, \
     extract(epoch FROM clock_timestamp() - state_change)::float8::text, \
     array_to_string(pg_blocking_pids(pid), ','), coalesce(query, ''), coalesce(backend_type, '') \
     FROM pg_catalog.pg_stat_activity \
     WHERE pid <> pg_backend_pid() AND backend_type IN ('client backend', 'autovacuum worker')";

fn sessions_from(r: QueryResult) -> Vec<Session> {
    r.rows
        .into_iter()
        .filter_map(|row| {
            let t = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
            let f = |i: usize| row.get(i).cloned().flatten().and_then(|v| v.parse::<f64>().ok()).map(|v| v.max(0.0));
            Some(Session {
                pid: t(0).parse().ok()?,
                user: t(1),
                database: t(2),
                application: t(3),
                client: t(4),
                state: t(5),
                wait: t(6),
                query_secs: f(7),
                xact_secs: f(8),
                state_secs: f(9),
                blocked_by: t(10).split(',').filter_map(|p| p.trim().parse().ok()).collect(),
                query: t(11),
                backend: t(12),
            })
        })
        .collect()
}

pub enum Resp {
    Connected { version: String },
    ConnectFailed(String),
    Schemas(Result<Vec<String>, String>),
    Items { schema: String, items: Result<Vec<Item>, String> },
    Data { tab: u64, result: Result<(QueryResult, TableMeta, Option<i64>, bool), String> },
    Structure { tab: u64, result: Result<Structure, String> },
    Run { tab: u64, results: Vec<QueryResult>, error: Option<String> },
    Batch { tab: u64, result: Result<(), String> },
    FunctionDef { tab: u64, result: Result<String, String> },
    Databases(Result<Vec<String>, String>),
    Catalog(Result<crate::complete::Catalog, String>),
    Explain { tab: u64, result: Result<crate::plan::Plan, String> },
    /// Rows and bytes written so far; sent while an export runs (not an answer to a request).
    ExportProgress { tab: u64, rows: u64, bytes: u64 },
    /// The file and its number of rows.
    Export { tab: u64, result: Result<(std::path::PathBuf, u64), String> },
    /// Rows sent and bytes of the file read; sent while an import runs.
    ImportProgress { tab: u64, rows: u64, bytes: u64 },
    /// The number of rows imported.
    Import { tab: u64, result: Result<u64, String> },
    Activity(Result<Vec<Session>, String>),
    /// `Ok(false)`: the session had already gone (or had nothing to cancel).
    Signal { pid: i32, terminate: bool, result: Result<bool, String> },
    /// Every statement sent to the server, for the console.
    Log { sql: String, ms: u128, ok: bool },
}

type CancelFn = Box<dyn Fn() + Send + Sync>;

pub struct DbHandle {
    tx: Sender<Req>,
    pub rx: Receiver<Resp>,
    cancel: Arc<Mutex<Option<CancelFn>>>,
    pub pending: usize,
    /// The file an export is writing, so closing the workspace can stop it and remove it.
    exporting: Arc<Mutex<Option<std::path::PathBuf>>>,
    /// Set to stop a running import.
    stop: Arc<AtomicBool>,
}

impl Drop for DbHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let file = self.exporting.lock().ok().and_then(|mut g| g.take());
        if let Some(path) = file {
            self.cancel();
            let _ = std::fs::remove_file(path);
        }
    }
}

impl DbHandle {
    pub fn open(conn: Connection, ctx: egui::Context) -> DbHandle {
        let (tx, worker_rx) = channel::<Req>();
        let (worker_tx, rx) = channel::<Resp>();
        let cancel: Arc<Mutex<Option<CancelFn>>> = Arc::new(Mutex::new(None));
        let cancel2 = cancel.clone();
        let exporting: Arc<Mutex<Option<std::path::PathBuf>>> = Arc::default();
        let exporting2 = exporting.clone();
        let stop: Arc<AtomicBool> = Arc::default();
        let stop2 = stop.clone();
        std::thread::spawn(move || worker(conn, worker_rx, worker_tx, cancel2, exporting2, stop2, ctx));
        DbHandle { tx, rx, cancel, pending: 1, exporting, stop }
    }

    pub fn send(&mut self, r: Req) {
        self.pending += 1;
        let _ = self.tx.send(r);
    }

    /// Stops the running query, export or import.
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(g) = self.cancel.lock() {
            if let Some(f) = g.as_ref() {
                f();
            }
        }
    }
}

/// `tunnel_port`: connect to 127.0.0.1 on that port instead of the host. The host name
/// is still used to check the certificate, so verify-full works through a tunnel.
fn config(c: &Connection, tunnel_port: Option<u16>) -> Config {
    let host = if c.host.trim().is_empty() { "127.0.0.1" } else { c.host.trim() };
    let mut cfg = Config::new();
    match tunnel_port {
        None => {
            cfg.host(host).port(c.port);
        }
        Some(port) if host.starts_with('/') => {
            // a socket on the SSH server: no TLS, so no name to keep
            cfg.host("127.0.0.1").port(port);
        }
        Some(port) => {
            cfg.host(host).hostaddr(std::net::IpAddr::from([127, 0, 0, 1])).port(port);
        }
    }
    cfg.user(if c.user.is_empty() { "postgres" } else { &c.user })
        .dbname(&c.database_or_default())
        .application_name("TableMux")
        .connect_timeout(Duration::from_secs(10));
    if !c.password.is_empty() {
        cfg.password(&c.password);
    }
    cfg
}

/// TLS settings for a connection. Preferred and Required encrypt without checking the
/// certificate, like libpq; the verify modes check it.
fn tls(c: &Connection) -> Result<postgres_native_tls::MakeTlsConnector, String> {
    let mut b = native_tls::TlsConnector::builder();
    if c.ssl_mode.verifies() {
        let path = c.ssl_root_cert.trim();
        if !path.is_empty() {
            for cert in read_certificates(path)? {
                b.add_root_certificate(cert);
            }
            // trust only the given CA, as libpq does with sslrootcert
            b.disable_built_in_roots(true);
        }
        b.danger_accept_invalid_hostnames(c.ssl_mode == SslMode::VerifyCa);
    } else {
        b.danger_accept_invalid_certs(true).danger_accept_invalid_hostnames(true);
    }
    let connector = b.build().map_err(|e| e.to_string())?;
    Ok(postgres_native_tls::MakeTlsConnector::new(connector))
}

/// Certificates from a PEM file (one or many, like a cloud provider's bundle) or a
/// DER file.
fn read_certificates(path: &str) -> Result<Vec<native_tls::Certificate>, String> {
    let full = crate::tunnel::expand_home(path);
    let bytes = std::fs::read(&full).map_err(|e| format!("Couldn't read the root certificate {path}: {e}"))?;
    let bad = |e: native_tls::Error| format!("{path} isn't a certificate file TableMux can read: {e}");
    let text = String::from_utf8_lossy(&bytes);
    if !text.contains("-----BEGIN CERTIFICATE-----") {
        return Ok(vec![native_tls::Certificate::from_der(&bytes).map_err(bad)?]);
    }
    let mut certs = Vec::new();
    for block in pem_blocks(&text) {
        certs.push(native_tls::Certificate::from_pem(block.as_bytes()).map_err(bad)?);
    }
    Ok(certs)
}

fn pem_blocks(text: &str) -> Vec<&str> {
    const END: &str = "-----END CERTIFICATE-----";
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN CERTIFICATE-----") {
        let Some(len) = rest[start..].find(END) else { break };
        out.push(&rest[start..start + len + END.len()]);
        rest = &rest[start + len + END.len()..];
    }
    out
}

pub fn connect(c: &Connection, tunnel_port: Option<u16>) -> Result<(Client, CancelFn), String> {
    let mut cfg = config(c, tunnel_port);
    let client = match c.ssl_mode {
        SslMode::Disable => {
            cfg.ssl_mode(postgres::config::SslMode::Disable);
            cfg.connect(NoTls).map_err(fmt_err)?
        }
        mode => {
            cfg.ssl_mode(if mode == SslMode::Prefer { postgres::config::SslMode::Prefer } else { postgres::config::SslMode::Require });
            cfg.connect(tls(c)?).map_err(|e| tls_hint(c, fmt_err(e)))?
        }
    };
    let token = client.cancel_token();
    let conn = c.clone();
    let cancel: CancelFn = Box::new(move || {
        let t = token.clone();
        let conn = conn.clone();
        std::thread::spawn(move || {
            let _ = match conn.ssl_mode {
                SslMode::Disable => t.cancel_query(NoTls),
                _ => match tls(&conn) {
                    Ok(tls) => t.cancel_query(tls),
                    Err(_) => Ok(()),
                },
            };
        });
    });
    Ok((client, cancel))
}

/// Adds what to do when a certificate check fails.
fn tls_hint(c: &Connection, err: String) -> String {
    let lower = err.to_lowercase();
    if !c.ssl_mode.verifies() || !(lower.contains("certificate") || lower.contains("trust") || lower.contains("tls")) {
        return err;
    }
    let fix = if lower.contains("host name mismatch") || lower.contains("hostname mismatch") {
        format!(
            "The server's certificate isn't for \"{}\". Connect with a host name the certificate lists, or choose Verify CA to skip the name check.",
            c.host.trim()
        )
    } else if c.ssl_root_cert.trim().is_empty() {
        "If the server uses its own CA (as AWS RDS, Azure and many others do), download its CA certificate and choose it under Root certificate.".to_string()
    } else {
        "Check that the root certificate is the CA that signed the server's certificate.".to_string()
    };
    format!("{err}\n{fix}")
}

/// Connects directly, or through an SSH tunnel that has to stay open as long as the
/// client is used.
pub fn open(c: &Connection) -> Result<(Client, CancelFn, Option<Tunnel>), String> {
    if !c.ssh.enabled {
        let (client, cancel) = connect(c, None)?;
        return Ok((client, cancel, None));
    }
    let tunnel = Tunnel::open(&c.ssh, &c.host, c.port)?;
    let (client, cancel) = connect(c, Some(tunnel.port)).map_err(|e| {
        // give ssh a moment to report why the forward failed
        std::thread::sleep(Duration::from_millis(100));
        let host = if c.host.trim().is_empty() { "127.0.0.1" } else { c.host.trim() };
        match tunnel.forward_error() {
            Some(why) => format!("The SSH server {} couldn't reach the database at {host}:{}: {why}.", c.ssh.host.trim(), c.port),
            // the database answered, so the tunnel isn't the problem
            None if e.contains("TLS handshake") || e.starts_with("FATAL") => e,
            None => format!("{e}\n(The SSH tunnel opened, so check the host and port as seen from {}.)", c.ssh.host.trim()),
        }
    })?;
    Ok((client, cancel, Some(tunnel)))
}

/// Test a connection: connect, ask for the version, disconnect.
pub fn test(c: &Connection) -> Result<String, String> {
    let (mut client, _, _tunnel) = open(c)?;
    let v = server_version(&mut client)?;
    Ok(v)
}

fn server_version(client: &mut Client) -> Result<String, String> {
    let r = simple(client, "SHOW server_version")?;
    Ok(r.first()
        .and_then(|r| r.rows.first())
        .and_then(|r| r.first().cloned().flatten())
        .map(|v| v.split_whitespace().next().unwrap_or("").to_string())
        .unwrap_or_default())
}

pub fn fmt_err(e: postgres::Error) -> String {
    fmt_err_ref(&e)
}

fn fmt_err_ref(e: &postgres::Error) -> String {
    if let Some(db) = e.as_db_error() {
        let mut s = format!("{}: {}", db.severity(), db.message());
        if let Some(d) = db.detail() {
            s.push_str(&format!("\nDETAIL: {d}"));
        }
        if let Some(h) = db.hint() {
            s.push_str(&format!("\nHINT: {h}"));
        }
        s
    } else {
        let mut s = e.to_string();
        let mut src = std::error::Error::source(e);
        while let Some(inner) = src {
            s.push_str(&format!(": {inner}"));
            src = inner.source();
        }
        s
    }
}

fn simple(client: &mut Client, sql: &str) -> Result<Vec<QueryResult>, String> {
    let msgs = client.simple_query(sql).map_err(fmt_err)?;
    let mut out = Vec::new();
    let mut cur = QueryResult { statement: sql.to_string(), ..Default::default() };
    for m in msgs {
        match m {
            SimpleQueryMessage::RowDescription(cols) => {
                cur.columns = cols.iter().map(|c| c.name().to_string()).collect();
            }
            SimpleQueryMessage::Row(r) => {
                if cur.columns.is_empty() {
                    cur.columns = r.columns().iter().map(|c| c.name().to_string()).collect();
                }
                cur.rows.push((0..r.len()).map(|i| r.get(i).map(|s| s.to_string())).collect());
            }
            SimpleQueryMessage::CommandComplete(n) => {
                cur.affected = Some(n);
                out.push(std::mem::replace(
                    &mut cur,
                    QueryResult { statement: sql.to_string(), ..Default::default() },
                ));
            }
            _ => {}
        }
    }
    if !cur.columns.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// An import's error: the server's message with the row it was about, or "stopped".
fn import_err(e: &postgres::Error) -> String {
    let msg = fmt_err_ref(e);
    if msg.contains("canceling statement due to user request") {
        return crate::import::STOPPED.into();
    }
    // "COPY people, line 41, column email: \"x\"": line n is the nth row sent
    let place = e.as_db_error().and_then(|d| d.where_()).and_then(|w| {
        let rest = w.split(", line ").nth(1)?;
        let (n, after) = rest.split_once(|c: char| !c.is_ascii_digit()).unwrap_or((rest, ""));
        let col = after.strip_prefix(" column ").map(|c| c.split(':').next().unwrap_or(c).to_string());
        Some(match col {
            Some(c) => format!("Row {n} of the file's data, column {c}."),
            None => format!("Row {n} of the file's data."),
        })
    });
    match place {
        Some(p) => format!("{msg}\n{p} Nothing was imported."),
        None => format!("{msg}\nNothing was imported."),
    }
}

/// A COPY stream's read error: the server's message, or "stopped" after a cancel.
fn copy_err(e: std::io::Error) -> String {
    let msg = match e.get_ref().and_then(|inner| inner.downcast_ref::<postgres::Error>()) {
        Some(pe) => fmt_err_ref(pe),
        None => e.to_string(),
    };
    if msg.contains("canceling statement due to user request") {
        "Export stopped.".into()
    } else {
        msg
    }
}

/// The plan from an EXPLAIN (FORMAT JSON) among the results of a statement list.
fn plan_from(results: &[QueryResult], analyzed: bool) -> Result<crate::plan::Plan, String> {
    let json = results
        .iter()
        .find(|r| r.has_rows())
        .and_then(|r| r.rows.first())
        .and_then(|row| row.first().cloned().flatten())
        .ok_or("The server returned no plan.")?;
    crate::plan::Plan::parse(&json, analyzed)
}

struct Worker {
    conn: Connection,
    client: Client,
    /// Kept open for as long as `client` uses it.
    tunnel: Option<Tunnel>,
    cancel: Arc<Mutex<Option<CancelFn>>>,
    exporting: Arc<Mutex<Option<std::path::PathBuf>>>,
    stop: Arc<AtomicBool>,
    /// server_version_num, 0 when unknown.
    server_num: i32,
    tx: Sender<Resp>,
    ctx: egui::Context,
}

impl Worker {
    fn q(&mut self, sql: &str) -> Result<Vec<QueryResult>, String> {
        let t = Instant::now();
        let r = simple(&mut self.client, sql);
        let ms = t.elapsed().as_millis();
        let _ = self.tx.send(Resp::Log { sql: sql.to_string(), ms, ok: r.is_ok() });
        if r.is_err() && self.client.is_closed() {
            // connection dropped: reconnect once (with a new tunnel if that closed too) and retry
            if self.tunnel.as_mut().is_some_and(|t| !t.is_alive()) {
                self.tunnel = None;
            }
            let reconnected = match &self.tunnel {
                Some(t) => connect(&self.conn, Some(t.port)).map(|(c, cancel)| (c, cancel, None)),
                None => open(&self.conn),
            };
            if let Ok((c, cancel, tunnel)) = reconnected {
                self.client = c;
                if tunnel.is_some() {
                    self.tunnel = tunnel;
                }
                if let Ok(mut g) = self.cancel.lock() {
                    *g = Some(cancel);
                }
                return simple(&mut self.client, sql);
            }
        }
        r.map(|mut v| {
            for x in &mut v {
                x.elapsed_ms = ms;
            }
            v
        })
    }

    fn one(&mut self, sql: &str) -> Result<QueryResult, String> {
        Ok(self.q(sql)?.into_iter().next().unwrap_or_default())
    }

    fn handle(&mut self, req: Req) -> Resp {
        match req {
            Req::Schemas { show_system } => {
                let filter = if show_system {
                    ""
                } else {
                    " WHERE nspname NOT IN ('pg_catalog','information_schema') AND nspname NOT LIKE 'pg\\_toast%' AND nspname NOT LIKE 'pg\\_temp\\_%'"
                };
                let sql = format!("SELECT nspname FROM pg_catalog.pg_namespace{filter} ORDER BY nspname");
                Resp::Schemas(self.one(&sql).map(|r| {
                    r.rows.into_iter().filter_map(|row| row.into_iter().next().flatten()).collect()
                }))
            }
            Req::Items { schema } => {
                let s = literal(&schema);
                let sql = format!(
                    "SELECT c.relname, CASE c.relkind WHEN 'v' THEN 'view' WHEN 'm' THEN 'matview' WHEN 'S' THEN 'sequence' ELSE 'table' END, c.oid::text, '' \
                     FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                     WHERE n.nspname = {s} AND c.relkind IN ('r','p','v','m','f','S') \
                     UNION ALL SELECT p.proname, 'function', p.oid::text, pg_catalog.pg_get_function_identity_arguments(p.oid) \
                     FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace WHERE n.nspname = {s} \
                     ORDER BY 1"
                );
                let items = self.one(&sql).map(|r| {
                    r.rows
                        .into_iter()
                        .map(|row| {
                            let g = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
                            Item {
                                schema: schema.clone(),
                                name: g(0),
                                kind: match g(1).as_str() {
                                    "view" => ItemKind::View,
                                    "matview" => ItemKind::MatView,
                                    "sequence" => ItemKind::Sequence,
                                    "function" => ItemKind::Function,
                                    _ => ItemKind::Table,
                                },
                                oid: g(2),
                                args: g(3),
                            }
                        })
                        .collect()
                });
                Resp::Items { schema, items }
            }
            Req::Catalog { schema } => Resp::Catalog(self.catalog(schema)),
            Req::Explain { tab, sql, analyze } => Resp::Explain { tab, result: self.explain(&sql, analyze) },
            Req::Activity => Resp::Activity(self.one(ACTIVITY_SQL).map(sessions_from)),
            Req::Signal { pid, terminate } => {
                let f = if terminate { "pg_terminate_backend" } else { "pg_cancel_backend" };
                let result = self.one(&format!("SELECT pg_catalog.{f}({pid})")).map(|r| {
                    r.rows.first().and_then(|row| row.first().cloned().flatten()).as_deref() == Some("t")
                });
                Resp::Signal { pid, terminate, result }
            }
            Req::Export { tab, select, path } => {
                if let Ok(mut g) = self.exporting.lock() {
                    *g = Some(path.clone());
                }
                let result = self.export(tab, &select, &path).map(|rows| (path.clone(), rows));
                if let Ok(mut g) = self.exporting.lock() {
                    *g = None;
                }
                if result.is_err() {
                    // no half-written files
                    let _ = std::fs::remove_file(&path);
                }
                Resp::Export { tab, result }
            }
            Req::Import { tab, schema, table, spec } => Resp::Import { tab, result: self.import(tab, &schema, &table, &spec) },
            Req::Data { tab, req } => Resp::Data { tab, result: self.data(req) },
            Req::Structure { tab, schema, table } => Resp::Structure { tab, result: self.structure(&schema, &table) },
            Req::Run { tab, statements } => {
                let mut results = Vec::new();
                let mut error = None;
                for st in statements {
                    match self.q(&st) {
                        Ok(mut rs) => {
                            if rs.is_empty() {
                                rs.push(QueryResult { statement: st.clone(), ..Default::default() });
                            }
                            for r in &mut rs {
                                r.statement = st.clone();
                            }
                            results.extend(rs);
                        }
                        Err(e) => {
                            error = Some(format!("{e}\n\nQuery: {st}"));
                            break;
                        }
                    }
                }
                Resp::Run { tab, results, error }
            }
            Req::Batch { tab, statements } => {
                // One statement is atomic on its own, and some (CREATE INDEX CONCURRENTLY)
                // refuse to run inside a transaction block.
                let sql = if let [one] = statements.as_slice() {
                    one.clone()
                } else {
                    let mut sql = String::from("BEGIN;\n");
                    for s in &statements {
                        sql.push_str(s);
                        sql.push_str(";\n");
                    }
                    sql.push_str("COMMIT;");
                    sql
                };
                let result = match self.q(&sql) {
                    Ok(_) => Ok(()),
                    Err(e) => {
                        let _ = simple(&mut self.client, "ROLLBACK");
                        Err(e)
                    }
                };
                Resp::Batch { tab, result }
            }
            Req::FunctionDef { tab, oid } => {
                let sql = format!("SELECT pg_catalog.pg_get_functiondef({}::oid)", literal(&oid));
                Resp::FunctionDef {
                    tab,
                    result: self.one(&sql).map(|r| {
                        r.rows.into_iter().next().and_then(|r| r.into_iter().next().flatten()).unwrap_or_default()
                    }),
                }
            }
            Req::Databases => Resp::Databases(
                self.one("SELECT datname FROM pg_catalog.pg_database WHERE NOT datistemplate ORDER BY datname")
                    .map(|r| r.rows.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect()),
            ),
        }
    }

    fn export(&mut self, tab: u64, select: &str, path: &std::path::Path) -> Result<u64, String> {
        use std::io::{Read, Write};
        let copy = format!("COPY ({select}) TO STDOUT WITH (FORMAT csv, HEADER)");
        let started = Instant::now();
        let file = std::fs::File::create(path).map_err(|e| format!("Couldn't create {}: {e}", path.display()))?;
        let mut out = std::io::BufWriter::with_capacity(1 << 20, file);
        let mut reader = match self.client.copy_out(&copy) {
            Ok(r) => r,
            Err(e) => {
                let _ = self.tx.send(Resp::Log { sql: copy, ms: started.elapsed().as_millis(), ok: false });
                return Err(fmt_err(e));
            }
        };
        let mut buf = vec![0u8; 1 << 16];
        // records end at a newline outside quotes; values may hold newlines of their own
        let (mut records, mut bytes, mut quoted) = (0u64, 0u64, false);
        let mut last = Instant::now();
        let mut failed: Option<String> = None;
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    // after a write error, the cancel's own error isn't the news
                    failed.get_or_insert(copy_err(e));
                    break;
                }
            };
            if failed.is_some() {
                continue; // drain what the server already sent after a write error
            }
            for &b in &buf[..n] {
                match b {
                    b'"' => quoted = !quoted,
                    b'\n' if !quoted => records += 1,
                    _ => {}
                }
            }
            bytes += n as u64;
            if let Err(e) = out.write_all(&buf[..n]) {
                failed = Some(format!("Couldn't write {}: {e}", path.display()));
                // stop the server, then read to the end so the connection stays usable
                if let Ok(g) = self.cancel.lock() {
                    if let Some(f) = g.as_ref() {
                        f();
                    }
                }
                continue;
            }
            if last.elapsed() >= Duration::from_millis(150) {
                last = Instant::now();
                let _ = self.tx.send(Resp::ExportProgress { tab, rows: records.saturating_sub(1), bytes });
                self.ctx.request_repaint();
            }
        }
        drop(reader);
        if failed.is_none() {
            if let Err(e) = out.flush() {
                failed = Some(format!("Couldn't write {}: {e}", path.display()));
            }
        }
        let _ = self.tx.send(Resp::Log { sql: copy, ms: started.elapsed().as_millis(), ok: failed.is_none() });
        match failed {
            Some(e) => Err(e),
            None => Ok(records.saturating_sub(1)),
        }
    }

    fn import(&mut self, tab: u64, schema: &str, table: &str, spec: &crate::import::Spec) -> Result<u64, String> {
        self.stop.store(false, Ordering::Relaxed);
        let copy = spec.copy_sql(schema, table);
        let file = std::fs::File::open(&spec.path).map_err(|e| format!("Couldn't open {}: {e}", spec.path.display()))?;
        let started = Instant::now();
        let (tx, ctx, stop) = (self.tx.clone(), self.ctx.clone(), self.stop.clone());
        let log = |ok: bool| {
            let _ = tx.send(Resp::Log { sql: copy.clone(), ms: started.elapsed().as_millis(), ok });
        };
        let mut writer = match self.client.copy_in(&copy) {
            Ok(w) => w,
            Err(e) => {
                log(false);
                return Err(fmt_err(e));
            }
        };
        let mut last = Instant::now();
        let sent = {
            let mut out = std::io::BufWriter::with_capacity(1 << 16, &mut writer);
            let r = crate::import::stream(spec, std::io::BufReader::new(file), &mut out, &stop, |rows, bytes| {
                if last.elapsed() >= Duration::from_millis(150) {
                    last = Instant::now();
                    let _ = tx.send(Resp::ImportProgress { tab, rows, bytes });
                    ctx.request_repaint();
                }
            });
            r.and_then(|n| std::io::Write::flush(&mut out).map(|()| n).map_err(|e| e.to_string()))
        };
        let result = match sent {
            // finishing is what commits; an error the server raised mid-stream shows up here
            Ok(_) => writer.finish().map_err(|e| import_err(&e)),
            Err(e) => {
                // dropping the writer unfinished aborts the COPY, so nothing is kept
                drop(writer);
                let stopped = stop.load(Ordering::Relaxed);
                // a write error carries the server's reason
                Err(if stopped { crate::import::STOPPED.into() } else { e })
            }
        };
        if result.is_err() && !self.client.is_closed() {
            // make sure no aborted transaction is left behind
            let _ = self.client.simple_query("SELECT 1");
        }
        log(result.is_ok());
        result
    }

    fn explain(&mut self, sql: &str, analyze: bool) -> Result<crate::plan::Plan, String> {
        if !analyze {
            let r = self.q(&format!("EXPLAIN (FORMAT JSON) {sql}"))?;
            return plan_from(&r, false);
        }
        // ANALYZE runs the statement, so its changes are undone. Each attempt is one
        // string, so the reconnect-and-retry in q() can never run it unwrapped.
        let ex = format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {sql}");
        let in_block = match self.client.simple_query("SAVEPOINT tablemux_explain; RELEASE SAVEPOINT tablemux_explain") {
            Ok(_) => true,
            Err(e) if e.code() == Some(&postgres::error::SqlState::NO_ACTIVE_SQL_TRANSACTION) => false,
            // a dropped connection: q() opens a new one, which is never inside a transaction
            Err(_) if self.client.is_closed() => false,
            Err(e) => return Err(fmt_err(e)),
        };
        if in_block {
            // keep the transaction the editor opened, and roll back only to the savepoint
            let undo = "ROLLBACK TO SAVEPOINT tablemux_explain; RELEASE SAVEPOINT tablemux_explain";
            let r = self.q(&format!("SAVEPOINT tablemux_explain; {ex}; {undo}"));
            if r.is_err() {
                let _ = simple(&mut self.client, undo);
            }
            plan_from(&r?, true)
        } else {
            let r = self.q(&format!("BEGIN; {ex}; ROLLBACK"));
            if r.is_err() {
                let _ = simple(&mut self.client, "ROLLBACK");
            }
            plan_from(&r?, true)
        }
    }

    fn meta(&mut self, schema: &str, table: &str) -> Result<TableMeta, String> {
        let rc = regclass(schema, table);
        // identity columns came in PostgreSQL 10, generated ones in 12
        let identity = if self.server_num >= 100000 { "a.attidentity <> ''" } else { "false" };
        let generated = if self.server_num >= 120000 { "a.attgenerated <> ''" } else { "false" };
        let sql = format!(
            "SELECT a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull::text, \
             COALESCE(pg_catalog.pg_get_expr(d.adbin, d.adrelid), ''), \
             EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY(i.indkey))::text, \
             ({identity})::text, ({generated})::text \
             FROM pg_catalog.pg_attribute a LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
             WHERE a.attrelid = {rc} AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum"
        );
        let r = self.one(&sql)?;
        // Links are extras: an old server or a catalog quirk shouldn't stop the table loading.
        let (references, referenced_by) = self.foreign_keys(&rc).unwrap_or_default();
        Ok(TableMeta {
            references,
            referenced_by,
            columns: r
                .rows
                .into_iter()
                .map(|row| {
                    let g = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
                    ColumnInfo {
                        name: g(0),
                        data_type: g(1),
                        not_null: g(2) == "true",
                        default: g(3),
                        primary: g(4) == "true",
                        identity: g(5) == "true",
                        generated: g(6) == "true",
                    }
                })
                .collect(),
        })
    }

    /// Foreign keys from (`references`) and to (`referenced_by`) the table `rc`. Constraints
    /// that partitions inherit are left out, so each one shows once.
    fn foreign_keys(&mut self, rc: &str) -> Result<(Vec<ForeignKey>, Vec<ForeignKey>), String> {
        let names = |key: &str, rel: &str| {
            format!(
                "(SELECT json_agg(a.attname ORDER BY k.i) FROM unnest(c.{key}) WITH ORDINALITY k(n, i) \
                 JOIN pg_catalog.pg_attribute a ON a.attrelid = c.{rel} AND a.attnum = k.n)::text"
            )
        };
        let side = |dir: &str, this: &str, other: &str, this_key: &str, other_key: &str| {
            format!(
                "SELECT '{dir}', c.conname, n.nspname, r.relname, {}, {} FROM pg_catalog.pg_constraint c \
                 JOIN pg_catalog.pg_class r ON r.oid = c.{other} JOIN pg_catalog.pg_namespace n ON n.oid = r.relnamespace \
                 WHERE c.contype = 'f' AND c.conparentid = 0 AND c.{this} = {rc}",
                names(this_key, this),
                names(other_key, other)
            )
        };
        let sql = format!(
            "{} UNION ALL {} ORDER BY 3, 4, 2",
            side("out", "conrelid", "confrelid", "conkey", "confkey"),
            side("in", "confrelid", "conrelid", "confkey", "conkey")
        );
        let r = self.one(&sql)?;
        let (mut out, mut inc) = (Vec::new(), Vec::new());
        for row in r.rows {
            let g = |i: usize| row.get(i).cloned().flatten().unwrap_or_default();
            let list = |i: usize| serde_json::from_str::<Vec<String>>(&g(i)).unwrap_or_default();
            let fk = ForeignKey { name: g(1), schema: g(2), table: g(3), columns: list(4), other_columns: list(5) };
            if fk.columns.is_empty() || fk.columns.len() != fk.other_columns.len() {
                continue;
            }
            if g(0) == "out" {
                out.push(fk);
            } else {
                inc.push(fk);
            }
        }
        Ok((out, inc))
    }

    fn data(&mut self, d: DataRequest) -> Result<(QueryResult, TableMeta, Option<i64>, bool), String> {
        let meta = self.meta(&d.schema, &d.table)?;
        let from = qualified(&d.schema, &d.table);
        let wh = if d.where_sql.is_empty() { String::new() } else { format!(" WHERE {}", d.where_sql) };
        let order = if d.order_sql.is_empty() { String::new() } else { format!(" ORDER BY {}", d.order_sql) };
        let sql = format!("SELECT * FROM {from}{wh}{order} LIMIT {} OFFSET {}", d.limit, d.offset);
        let result = self.one(&sql)?;
        let mut total = None;
        let mut estimated = false;
        if (result.rows.len() as u64) < d.limit as u64 {
            total = Some(d.offset as i64 + result.rows.len() as i64);
        } else if d.count {
            // Large tables without a filter use the planner's estimate.
            if d.where_sql.is_empty() {
                let est = self
                    .one(&format!(
                        "SELECT reltuples::int8 FROM pg_catalog.pg_class WHERE oid = {}",
                        regclass(&d.schema, &d.table)
                    ))
                    .ok()
                    .and_then(|r| r.rows.first().and_then(|r| r.first().cloned().flatten()))
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(-1);
                if est > ESTIMATE_THRESHOLD {
                    total = Some(est);
                    estimated = true;
                }
            }
            if total.is_none() {
                total = self
                    .one(&format!("SELECT count(*) FROM {from}{wh}"))
                    .ok()
                    .and_then(|r| r.rows.first().and_then(|r| r.first().cloned().flatten()))
                    .and_then(|v| v.parse().ok());
            }
        }
        Ok((result, meta, total, estimated))
    }

    /// Schemas, relations, columns and functions outside the system schemas. Capped so a
    /// database with a huge catalog stays quick.
    fn catalog(&mut self, schema: String) -> Result<crate::complete::Catalog, String> {
        use crate::complete::{Catalog, Relation};
        const USER: &str = "n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname NOT LIKE 'pg\\_toast%' AND n.nspname NOT LIKE 'pg\\_temp%'";
        let rows = |r: QueryResult| -> Vec<Vec<String>> { r.rows.into_iter().map(|row| row.into_iter().map(|v| v.unwrap_or_default()).collect()).collect() };
        let schemas = rows(self.one(&format!("SELECT n.nspname FROM pg_catalog.pg_namespace n WHERE {USER} ORDER BY 1"))?);
        let relations = rows(self.one(&format!(
            "SELECT n.nspname, c.relname, c.relkind::text FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             WHERE c.relkind IN ('r','p','v','m','f') AND {USER} ORDER BY 1, 2 LIMIT 5000"
        ))?);
        let columns = rows(self.one(&format!(
            "SELECT n.nspname, c.relname, a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod) \
             FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid = a.attrelid JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             WHERE a.attnum > 0 AND NOT a.attisdropped AND c.relkind IN ('r','p','v','m','f') AND {USER} ORDER BY 1, 2, a.attnum LIMIT 60000"
        ))?);
        let functions = rows(self.one(&format!(
            "SELECT DISTINCT n.nspname, p.proname FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
             WHERE {USER} ORDER BY 1, 2 LIMIT 5000"
        ))?);
        let mut cat = Catalog { schema, ..Default::default() };
        cat.schemas = schemas.into_iter().filter_map(|r| r.into_iter().next()).collect();
        cat.relations = relations
            .into_iter()
            .map(|r| Relation {
                schema: r[0].clone(),
                name: r[1].clone(),
                kind: match r[2].as_str() {
                    "v" => "view",
                    "m" => "materialized view",
                    "f" => "foreign table",
                    _ => "table",
                },
            })
            .collect();
        for r in columns {
            cat.columns.entry((r[0].clone(), r[1].clone())).or_default().push((r[2].clone(), r[3].clone()));
        }
        cat.functions = functions.into_iter().map(|r| (r[0].clone(), r[1].clone())).collect();
        Ok(cat)
    }

    fn structure(&mut self, schema: &str, table: &str) -> Result<Structure, String> {
        let rc = regclass(schema, table);
        let columns = self.one(&format!(
            "SELECT a.attname AS column_name, pg_catalog.format_type(a.atttypid, a.atttypmod) AS data_type, \
             CASE WHEN a.attnotnull THEN 'NO' ELSE 'YES' END AS is_nullable, \
             pg_catalog.pg_get_expr(d.adbin, d.adrelid) AS column_default, \
             CASE WHEN EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY(i.indkey)) THEN 'YES' ELSE '' END AS primary_key, \
             (SELECT string_agg(c.confrelid::regclass::text, ', ') FROM pg_catalog.pg_constraint c WHERE c.conrelid = a.attrelid AND c.contype = 'f' AND a.attnum = ANY(c.conkey)) AS foreign_key, \
             pg_catalog.col_description(a.attrelid, a.attnum) AS comment \
             FROM pg_catalog.pg_attribute a LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
             WHERE a.attrelid = {rc} AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum"
        ))?;
        let indexes = self.one(&format!(
            "SELECT ix.relname AS index_name, upper(am.amname) AS index_algorithm, CASE WHEN i.indisunique THEN 'YES' ELSE '' END AS is_unique, \
             CASE WHEN i.indisprimary THEN 'YES' ELSE '' END AS is_primary, pg_catalog.pg_get_indexdef(i.indexrelid) AS index_definition \
             FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class ix ON ix.oid = i.indexrelid JOIN pg_catalog.pg_am am ON am.oid = ix.relam \
             WHERE i.indrelid = {rc} ORDER BY ix.relname"
        ))?;
        let constraints = self.one(&format!(
            "SELECT conname AS constraint_name, CASE contype WHEN 'p' THEN 'PRIMARY KEY' WHEN 'f' THEN 'FOREIGN KEY' \
             WHEN 'u' THEN 'UNIQUE' WHEN 'c' THEN 'CHECK' WHEN 'x' THEN 'EXCLUDE' ELSE contype::text END AS constraint_type, \
             pg_catalog.pg_get_constraintdef(oid) AS definition FROM pg_catalog.pg_constraint WHERE conrelid = {rc} ORDER BY 2, 1"
        ))?;
        let triggers = self.one(&format!(
            "SELECT trigger_name AS name, event_manipulation AS event, action_timing AS timing, action_statement AS statement \
             FROM information_schema.triggers WHERE event_object_schema = {} AND event_object_table = {} ORDER BY 1",
            literal(schema),
            literal(table)
        ))?;
        Ok(Structure { columns, indexes, constraints, triggers })
    }
}

/// Above this many estimated rows the page count uses the estimate instead of COUNT(*).
pub const ESTIMATE_THRESHOLD: i64 = 100_000;

fn worker(
    conn: Connection,
    rx: Receiver<Req>,
    tx: Sender<Resp>,
    cancel: Arc<Mutex<Option<CancelFn>>>,
    exporting: Arc<Mutex<Option<std::path::PathBuf>>>,
    stop: Arc<AtomicBool>,
    ctx: egui::Context,
) {
    let (client, cancel_fn, tunnel) = match open(&conn) {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Resp::ConnectFailed(e));
            ctx.request_repaint();
            return;
        }
    };
    if let Ok(mut g) = cancel.lock() {
        *g = Some(cancel_fn);
    }
    let mut w = Worker { conn: conn.clone(), client, tunnel, cancel, exporting, stop, server_num: 0, tx: tx.clone(), ctx: ctx.clone() };
    if !conn.startup_commands.trim().is_empty() {
        let _ = w.q(&conn.startup_commands);
    }
    w.server_num = simple(&mut w.client, "SHOW server_version_num")
        .ok()
        .and_then(|r| r.into_iter().next()?.rows.into_iter().next()?.into_iter().next()??.parse().ok())
        .unwrap_or(0);
    let version = server_version(&mut w.client).unwrap_or_default();
    let _ = tx.send(Resp::Connected { version });
    w.ctx.request_repaint();
    while let Ok(req) = rx.recv() {
        let resp = w.handle(req);
        if tx.send(resp).is_err() {
            break;
        }
        w.ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pem_bundles_split_into_certificates() {
        let one = "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----";
        let text = format!("# RDS bundle\n{one}\n\n{one}\ntrailing");
        assert_eq!(pem_blocks(&text), vec![one, one]);
        assert!(pem_blocks("no certificates").is_empty());
    }
}

#[cfg(test)]
mod live_tests {
    //! Runs only when TABLEMUX_TEST_URL points at a scratch database.
    use super::*;

    /// TABLEMUX_TEST_SSL_DIR: a folder with ca.pem, ca.der, other-ca.pem and bundle.pem,
    /// for a server on 127.0.0.1:5499 whose certificate names only "localhost".
    #[test]
    fn live_certificate_checks() {
        let Ok(dir) = std::env::var("TABLEMUX_TEST_SSL_DIR") else { return };
        let check = |host: &str, mode: SslMode, root: &str| {
            let root = if root.is_empty() { String::new() } else { format!("{dir}/{root}") };
            let c = Connection { host: host.into(), port: 5499, user: std::env::var("USER").unwrap_or_default(), database: "postgres".into(), ssl_mode: mode, ssl_root_cert: root, ..Default::default() };
            test(&c)
        };
        let r = check("localhost", SslMode::VerifyFull, "ca.pem");
        assert!(r.is_ok(), "{r:?}");
        assert!(check("localhost", SslMode::VerifyFull, "ca.der").is_ok());
        assert!(check("localhost", SslMode::VerifyFull, "bundle.pem").is_ok());
        assert!(check("127.0.0.1", SslMode::VerifyCa, "ca.pem").is_ok());
        assert!(check("127.0.0.1", SslMode::Require, "").is_ok());
        let wrong_name = check("127.0.0.1", SslMode::VerifyFull, "ca.pem").unwrap_err();
        assert!(wrong_name.contains("isn't for \"127.0.0.1\""), "{wrong_name}");
        let wrong_ca = check("localhost", SslMode::VerifyCa, "other-ca.pem").unwrap_err();
        assert!(wrong_ca.contains("signed the server"), "{wrong_ca}");
        let system = check("localhost", SslMode::VerifyFull, "").unwrap_err();
        assert!(system.contains("Root certificate"), "{system}");
        let missing = check("localhost", SslMode::VerifyFull, "nope.pem").unwrap_err();
        assert!(missing.contains("Couldn't read the root certificate"), "{missing}");
        eprintln!("wrong name: {wrong_name}\nwrong CA: {wrong_ca}\nsystem: {system}");
    }
    use crate::sql::{build_where, column_statements, create_index_statement, drop_column_statement, drop_index_statement, ColumnDef, Filter, FilterOp, IndexDef};

    fn wait(h: &DbHandle) -> Resp {
        loop {
            match h.rx.recv_timeout(Duration::from_secs(20)).expect("no answer") {
                Resp::Log { .. } => continue,
                r => return r,
            }
        }
    }

    #[test]
    fn live_activity_finds_blockers_and_stops_them() {
        let Ok(url) = std::env::var("TABLEMUX_TEST_URL") else { return };
        let c = Connection::from_url(&url).unwrap();
        let (mut setup, _) = connect(&c, None).unwrap();
        setup.batch_execute("DROP TABLE IF EXISTS tc_activity; CREATE TABLE tc_activity (id int PRIMARY KEY, n int); INSERT INTO tc_activity VALUES (1, 0)").unwrap();
        // a holds the row lock and sits idle in its transaction; b waits for it
        let (mut a, _) = connect(&c, None).unwrap();
        a.batch_execute("SET application_name = 'tc-holder'; BEGIN; UPDATE tc_activity SET n = 1 WHERE id = 1").unwrap();
        let a_pid: i32 = setup.query_one("SELECT pid FROM pg_stat_activity WHERE application_name = 'tc-holder'", &[]).unwrap().get(0);
        let c2 = c.clone();
        let waiter = std::thread::spawn(move || {
            let (mut b, _) = connect(&c2, None).unwrap();
            b.batch_execute("SET application_name = 'tc-waiter'").unwrap();
            b.batch_execute("UPDATE tc_activity SET n = 2 WHERE id = 1").map_err(|e| fmt_err(e))
        });

        let mut h = DbHandle::open(c.clone(), egui::Context::default());
        assert!(matches!(wait(&h), Resp::Connected { .. }));
        let find = |h: &mut DbHandle| -> Vec<Session> {
            h.send(Req::Activity);
            match wait(h) {
                Resp::Activity(r) => r.unwrap(),
                _ => panic!("expected sessions"),
            }
        };
        let (holder, waiting) = (0..50)
            .find_map(|_| {
                let list = find(&mut h);
                let w = list.iter().find(|s| s.application == "tc-waiter" && !s.blocked_by.is_empty()).cloned();
                let a = list.iter().find(|s| s.pid == a_pid).cloned();
                if w.is_none() {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Some((a?, w?))
            })
            .expect("the waiter shows up as blocked");
        assert_eq!(waiting.blocked_by, vec![a_pid]);
        assert_eq!(waiting.state, "active");
        assert!(waiting.wait.starts_with("Lock"), "{}", waiting.wait);
        assert!(waiting.query.contains("SET n = 2"));
        assert_eq!(holder.state, "idle in transaction");
        assert!(holder.xact_secs.is_some());

        h.send(Req::Signal { pid: waiting.pid, terminate: false });
        assert!(matches!(wait(&h), Resp::Signal { result: Ok(true), terminate: false, .. }));
        let e = waiter.join().unwrap().unwrap_err();
        assert!(e.contains("cancel"), "{e}");

        h.send(Req::Signal { pid: a_pid, terminate: true });
        assert!(matches!(wait(&h), Resp::Signal { result: Ok(true), terminate: true, .. }));
        assert!(a.batch_execute("SELECT 1").is_err(), "the holder's connection is closed");
        // ending a session is asynchronous: it leaves the list shortly after
        assert!((0..30).any(|_| {
            let gone = find(&mut h).iter().all(|s| s.pid != a_pid);
            if !gone {
                std::thread::sleep(Duration::from_millis(100));
            }
            gone
        }));

        h.send(Req::Signal { pid: 999_999, terminate: false });
        assert!(matches!(wait(&h), Resp::Signal { result: Ok(false), .. }));
        setup.batch_execute("DROP TABLE tc_activity").unwrap();
    }

    #[test]
    fn live_export_streams_every_row() {
        let Ok(url) = std::env::var("TABLEMUX_TEST_URL") else { return };
        let mut h = DbHandle::open(Connection::from_url(&url).unwrap(), egui::Context::default());
        assert!(matches!(wait(&h), Resp::Connected { .. }));
        h.send(Req::Batch {
            tab: 1,
            statements: vec![
                "DROP TABLE IF EXISTS tc_export".into(),
                // every 1000th value has a comma, a quote and a line break in it
                "CREATE TABLE tc_export AS SELECT g AS n, CASE WHEN g % 1000 = 0 THEN E'a, \"b\"\nc' ELSE 'x' || g END AS body FROM generate_series(1, 200000) g".into(),
            ],
        });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        let dir = std::env::temp_dir().join(format!("tc-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("all.csv");
        h.send(Req::Export { tab: 1, select: "SELECT * FROM tc_export WHERE n > 100 ORDER BY n DESC".into(), path: path.clone() });
        let mut progress = 0;
        let rows = loop {
            match h.rx.recv_timeout(Duration::from_secs(30)).expect("no answer") {
                Resp::ExportProgress { .. } => progress += 1,
                Resp::Export { result, .. } => break result.unwrap().1,
                _ => {}
            }
        };
        assert_eq!(rows, 199_900);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("n,body\n200000,\"a, \"\"b\"\"\nc\"\n199999,x199999\n"), "{}", &text[..60]);
        eprintln!("export: {} bytes, {progress} progress messages", text.len());

        // stopping halfway leaves no file behind
        let slow = dir.join("slow.csv");
        h.send(Req::Export { tab: 1, select: "SELECT n, pg_sleep(0.0002) FROM tc_export".into(), path: slow.clone() });
        let err = loop {
            match h.rx.recv_timeout(Duration::from_secs(30)).expect("no answer") {
                Resp::ExportProgress { rows, .. } if rows > 0 => h.cancel(),
                Resp::Export { result, .. } => break result.unwrap_err(),
                _ => {}
            }
        };
        assert_eq!(err, "Export stopped.");
        assert!(!slow.exists());
        // the connection still works, and errors come back as messages
        h.send(Req::Export { tab: 1, select: "SELECT nope FROM tc_export".into(), path: dir.join("bad.csv") });
        match wait(&h) {
            Resp::Export { result, .. } => assert!(result.unwrap_err().contains("nope"), "column error"),
            _ => panic!(),
        }
        assert!(!dir.join("bad.csv").exists());
        h.send(Req::Batch { tab: 1, statements: vec!["DROP TABLE tc_export".into()] });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn live_import_streams_and_keeps_nothing_on_failure() {
        let Ok(url) = std::env::var("TABLEMUX_TEST_URL") else { return };
        let mut h = DbHandle::open(Connection::from_url(&url).unwrap(), egui::Context::default());
        assert!(matches!(wait(&h), Resp::Connected { .. }));
        let query = |h: &mut DbHandle, sql: &str| -> Vec<Option<String>> {
            h.send(Req::Run { tab: 1, statements: vec![sql.into()] });
            match wait(h) {
                Resp::Run { results, error: None, .. } => results[0].rows[0].clone(),
                Resp::Run { error, .. } => panic!("{error:?}"),
                _ => panic!(),
            }
        };
        h.send(Req::Batch {
            tab: 1,
            statements: vec![
                "DROP TABLE IF EXISTS tc_import".into(),
                "DROP FUNCTION IF EXISTS tc_import_hold()".into(),
                "CREATE TABLE tc_import (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, email text NOT NULL, note text, n int, twice int GENERATED ALWAYS AS (n * 2) STORED)".into(),
            ],
        });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        h.send(Req::Data { tab: 1, req: DataRequest { schema: "public".into(), table: "tc_import".into(), where_sql: String::new(), order_sql: String::new(), limit: 1, offset: 0, count: false } });
        let columns = match wait(&h) {
            Resp::Data { result: Ok((_, m, ..)), .. } => m.columns,
            _ => panic!("no table"),
        };
        let flags: Vec<(bool, bool)> = columns.iter().map(|c| (c.identity, c.generated)).collect();
        assert_eq!(flags, [(true, false), (false, false), (false, false), (false, false), (false, true)]);

        // 200,000 rows: semicolons, a header in another order, NULLs, empty text and line breaks
        let dir = std::env::temp_dir().join(format!("tc-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.csv");
        let mut text = String::from("N;Note;E-mail;ignored\n");
        for i in 1..=200_000 {
            let note = match i % 4 {
                0 => String::new(),
                1 => "\"\"".into(),
                2 => format!("\"line\nbreak; \"\"{i}\"\"\""),
                _ => format!("note {i}"),
            };
            text.push_str(&format!("{i};{note};user{i}@example.com;x\n"));
        }
        std::fs::write(&good, &text).unwrap();
        let form = crate::import::Form::open(&good, columns.clone()).unwrap();
        assert!(form.problems().is_empty(), "{:?}", form.problems());
        let started = Instant::now();
        h.send(Req::Import { tab: 1, schema: "public".into(), table: "tc_import".into(), spec: form.spec() });
        let mut progress = 0;
        let rows = loop {
            match h.rx.recv_timeout(Duration::from_secs(60)).expect("no answer") {
                Resp::ImportProgress { .. } => progress += 1,
                Resp::Import { result, .. } => break result.unwrap(),
                _ => {}
            }
        };
        eprintln!("import: {} bytes in {:?}, {progress} progress messages", text.len(), started.elapsed());
        assert_eq!(rows, 200_000);
        let counts = query(&mut h, "SELECT count(*), count(note), count(*) FILTER (WHERE note = ''), sum(twice), max(id) FROM tc_import");
        let counts: Vec<String> = counts.into_iter().map(|v| v.unwrap_or_default()).collect();
        assert_eq!(counts, ["200000", "150000", "50000", "40000200000", "200000"]);
        let row = query(&mut h, "SELECT note, email FROM tc_import WHERE n = 6");
        assert_eq!(row, [Some("line\nbreak; \"6\"".into()), Some("user6@example.com".into())]);

        // a bad value: its row is named and nothing goes in
        let bad = dir.join("bad.csv");
        std::fs::write(&bad, "n,email\n1,a@x\n2,b@x\nthree,c@x\n4,d@x\n").unwrap();
        let form = crate::import::Form::open(&bad, columns.clone()).unwrap();
        h.send(Req::Import { tab: 1, schema: "public".into(), table: "tc_import".into(), spec: form.spec() });
        let err = loop {
            if let Resp::Import { result, .. } = wait(&h) {
                break result.unwrap_err();
            }
        };
        assert!(err.contains("three") && err.contains("Row 3 of the file's data, column n.") && err.contains("Nothing was imported."), "{err}");
        assert_eq!(query(&mut h, "SELECT count(*) FROM tc_import")[0].as_deref(), Some("200000"));

        // stopping halfway keeps nothing either, and the connection carries on. A trigger
        // holds the server at row 1000, so Stop lands mid-import however fast the machine is.
        h.send(Req::Batch {
            tab: 1,
            statements: vec![
                "CREATE FUNCTION tc_import_hold() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.n = 1000 THEN PERFORM pg_sleep(20); END IF; RETURN NEW; END $$".into(),
                "CREATE TRIGGER tc_import_hold BEFORE INSERT ON tc_import FOR EACH ROW EXECUTE FUNCTION tc_import_hold()".into(),
            ],
        });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        let form = crate::import::Form::open(&good, columns).unwrap();
        h.send(Req::Import { tab: 1, schema: "public".into(), table: "tc_import".into(), spec: form.spec() });
        let started = Instant::now();
        let mut stopped = false;
        let err = loop {
            if !stopped && started.elapsed() >= Duration::from_millis(500) {
                h.cancel();
                stopped = true;
            }
            match h.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Resp::Import { result, .. }) => break result.unwrap_err(),
                _ => assert!(started.elapsed() < Duration::from_secs(60), "no answer"),
            }
        };
        assert_eq!(err, crate::import::STOPPED);
        assert_eq!(query(&mut h, "SELECT count(*) FROM tc_import")[0].as_deref(), Some("200000"));

        h.send(Req::Batch { tab: 1, statements: vec!["DROP TABLE tc_import".into(), "DROP FUNCTION tc_import_hold()".into()] });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn live_explain_rolls_back() {
        let Ok(url) = std::env::var("TABLEMUX_TEST_URL") else { return };
        let mut h = DbHandle::open(Connection::from_url(&url).unwrap(), egui::Context::default());
        assert!(matches!(wait(&h), Resp::Connected { .. }));
        let run = |h: &mut DbHandle, st: &str| {
            h.send(Req::Run { tab: 1, statements: vec![st.into()] });
            match wait(h) {
                Resp::Run { results, error: None, .. } => results.into_iter().find(|r| r.has_rows()).and_then(|r| r.rows[0][0].clone()),
                Resp::Run { error, .. } => panic!("{st}: {error:?}"),
                _ => panic!(),
            }
        };
        run(&mut h, "DROP TABLE IF EXISTS tc_explain");
        run(&mut h, "CREATE TABLE tc_explain AS SELECT g AS n FROM generate_series(1, 5000) g");
        let explain = |h: &mut DbHandle, sql: &str, analyze: bool| {
            h.send(Req::Explain { tab: 1, sql: sql.into(), analyze });
            match wait(h) {
                Resp::Explain { result, .. } => result,
                _ => panic!(),
            }
        };
        // outside a transaction
        let p = explain(&mut h, "DELETE FROM tc_explain WHERE n > 10", true).unwrap();
        assert!(p.analyzed && p.execution_ms.is_some());
        assert_eq!(p.nodes[0].title, "Delete");
        assert_eq!(p.nodes[1].rows, Some(4990.0));
        assert_eq!(run(&mut h, "SELECT count(*) FROM tc_explain").as_deref(), Some("5000"));
        // inside one: only the explained statement is undone, and the transaction goes on
        run(&mut h, "BEGIN");
        run(&mut h, "DELETE FROM tc_explain WHERE n = 1");
        explain(&mut h, "DELETE FROM tc_explain", true).unwrap();
        assert!(explain(&mut h, "SELECT 1/0", true).unwrap_err().contains("division by zero"));
        assert_eq!(run(&mut h, "SELECT count(*) FROM tc_explain").as_deref(), Some("4999"));
        run(&mut h, "ROLLBACK");
        assert_eq!(run(&mut h, "SELECT count(*) FROM tc_explain").as_deref(), Some("5000"));
        // a plain EXPLAIN doesn't run anything and has no timings
        let p = explain(&mut h, "SELECT * FROM tc_explain WHERE n = 3", false).unwrap();
        assert!(!p.analyzed && p.nodes[0].rows.is_none() && p.nodes[0].title.contains("Seq Scan"));
        run(&mut h, "DROP TABLE tc_explain");
    }

    #[test]
    fn live_foreign_keys() {
        let Ok(url) = std::env::var("TABLEMUX_TEST_URL") else { return };
        let mut h = DbHandle::open(Connection::from_url(&url).unwrap(), egui::Context::default());
        assert!(matches!(wait(&h), Resp::Connected { .. }));
        let setup = vec![
            "DROP TABLE IF EXISTS tc_fk_line, tc_fk_order".into(),
            "CREATE TABLE tc_fk_order (id int, part text, \"Note\" text, PRIMARY KEY (id, part))".into(),
            "CREATE TABLE tc_fk_line (n int, oid int, opart text, parent_id int, parent_part text, \
             FOREIGN KEY (oid, opart) REFERENCES tc_fk_order (id, part), \
             FOREIGN KEY (parent_part, parent_id) REFERENCES tc_fk_order (part, id))"
                .into(),
        ];
        h.send(Req::Batch { tab: 1, statements: setup });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        let load = |h: &mut DbHandle, table: &str| {
            h.send(Req::Data { tab: 1, req: DataRequest { schema: "public".into(), table: table.into(), where_sql: String::new(), order_sql: String::new(), limit: 1, offset: 0, count: false } });
            match wait(h) {
                Resp::Data { result: Ok((_, meta, _, _)), .. } => meta,
                _ => panic!("data failed"),
            }
        };
        let line = load(&mut h, "tc_fk_line");
        let cols = |f: &ForeignKey| (f.columns.join(","), f.table.clone(), f.other_columns.join(","));
        let mut out: Vec<_> = line.references.iter().map(cols).collect();
        out.sort();
        // key order is kept, even when it differs from the column order
        assert_eq!(out, vec![("oid,opart".into(), "tc_fk_order".into(), "id,part".into()), ("parent_part,parent_id".into(), "tc_fk_order".into(), "part,id".into())]);
        assert!(line.referenced_by.is_empty());
        let order = load(&mut h, "tc_fk_order");
        assert!(order.references.is_empty());
        let mut inc: Vec<_> = order.referenced_by.iter().map(cols).collect();
        inc.sort();
        assert_eq!(inc, vec![("id,part".into(), "tc_fk_line".into(), "oid,opart".into()), ("part,id".into(), "tc_fk_line".into(), "parent_part,parent_id".into())]);
        h.send(Req::Batch { tab: 1, statements: vec!["DROP TABLE tc_fk_line, tc_fk_order".into()] });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
    }

    #[test]
    fn live_roundtrip() {
        let Ok(url) = std::env::var("TABLEMUX_TEST_URL") else { return };
        let conn = Connection::from_url(&url).unwrap();
        let mut h = DbHandle::open(conn, egui::Context::default());
        assert!(matches!(wait(&h), Resp::Connected { .. }));
        h.send(Req::Batch {
            tab: 1,
            statements: vec![
                "DROP TABLE IF EXISTS tc_test".into(),
                "CREATE TABLE tc_test (id serial PRIMARY KEY, body text, n int)".into(),
                "INSERT INTO tc_test (body, n) SELECT 'row ' || g, g FROM generate_series(1, 50) g".into(),
            ],
        });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        let f = vec![Filter { column: "body".into(), op: FilterOp::Contains, value: "ROW 1".into(), ..Default::default() }];
        let where_sql = build_where(&f, &[], false);
        h.send(Req::Data {
            tab: 1,
            req: DataRequest { schema: "public".into(), table: "tc_test".into(), where_sql, order_sql: "\"n\" DESC".into(), limit: 5, offset: 0, count: true },
        });
        match wait(&h) {
            Resp::Data { result: Ok((r, meta, total, est)), .. } => {
                assert_eq!(r.rows.len(), 5);
                assert_eq!(r.rows[0][2].as_deref(), Some("19"));
                assert_eq!(total, Some(11)); // 1, 10..19
                assert!(!est);
                assert_eq!(meta.pk(), vec!["id".to_string()]);
            }
            _ => panic!("data failed"),
        }
        h.send(Req::Batch {
            tab: 1,
            statements: vec![
                "UPDATE \"public\".\"tc_test\" SET \"body\" = 'it''s' WHERE \"id\" = '1'".into(),
                "DELETE FROM \"public\".\"tc_test\" WHERE \"id\" = '2'".into(),
                "INSERT INTO \"public\".\"tc_test\" (\"n\") VALUES ('99')".into(),
            ],
        });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        // a failing batch rolls back completely
        h.send(Req::Batch { tab: 1, statements: vec!["DELETE FROM tc_test".into(), "SELECT 1/0".into()] });
        assert!(matches!(wait(&h), Resp::Batch { result: Err(_), .. }));
        h.send(Req::Run { tab: 2, statements: vec!["SELECT count(*), max(n), (SELECT body FROM tc_test WHERE id = 1) FROM tc_test".into()] });
        match wait(&h) {
            Resp::Run { results, error: None, .. } => {
                assert_eq!(results[0].rows[0], vec![Some("50".into()), Some("99".into()), Some("it's".into())]);
            }
            _ => panic!("run failed"),
        }
        h.send(Req::Structure { tab: 1, schema: "public".into(), table: "tc_test".into() });
        assert!(matches!(wait(&h), Resp::Structure { result: Ok(_), .. }));

        // column changes from the structure editor
        let t = crate::sql::qualified("public", "tc_test");
        let add = ColumnDef { name: "label".into(), data_type: "varchar(20)".into(), not_null: true, default: "'x'".into(), comment: "shown".into() };
        h.send(Req::Batch { tab: 1, statements: column_statements(&t, None, &add).unwrap() });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        // 'row 1' isn't a number, so the type change fails and the rename rolls back with it
        let body = ColumnDef { name: "body".into(), data_type: "text".into(), ..Default::default() };
        let body_n = ColumnDef { name: "body_n".into(), data_type: "integer".into(), ..Default::default() };
        h.send(Req::Batch { tab: 1, statements: column_statements(&t, Some(&body), &body_n).unwrap() });
        assert!(matches!(wait(&h), Resp::Batch { result: Err(_), .. }));
        let n = ColumnDef { name: "n".into(), data_type: "integer".into(), ..Default::default() };
        let amount = ColumnDef { name: "amount".into(), data_type: "numeric(12,2)".into(), not_null: true, default: "0".into(), ..Default::default() };
        h.send(Req::Batch { tab: 1, statements: column_statements(&t, Some(&n), &amount).unwrap() });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        h.send(Req::Batch { tab: 1, statements: vec![drop_column_statement(&t, "body")] });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        h.send(Req::Run {
            tab: 2,
            statements: vec!["SELECT string_agg(column_name || ' ' || data_type || ' ' || is_nullable || ' ' || coalesce(column_default, '-'), ', ' ORDER BY ordinal_position) \
                FROM information_schema.columns WHERE table_name = 'tc_test'"
                .into()],
        });
        match wait(&h) {
            Resp::Run { results, error: None, .. } => assert_eq!(
                results[0].rows[0][0].as_deref(),
                Some("id integer NO nextval('tc_test_id_seq'::regclass), amount numeric NO 0, label character varying NO 'x'::character varying")
            ),
            _ => panic!("columns query failed"),
        }

        // indexes: CONCURRENTLY works because a single statement skips BEGIN/COMMIT
        let ix = IndexDef { columns: vec!["label".into(), "amount".into()], concurrently: true, where_sql: "amount > 0".into(), ..Default::default() };
        let create = create_index_statement("public", "tc_test", &ix).unwrap();
        h.send(Req::Batch { tab: 1, statements: vec![create.clone()] });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        h.send(Req::Batch { tab: 1, statements: vec![create] });
        assert!(matches!(wait(&h), Resp::Batch { result: Err(_), .. }));
        h.send(Req::Batch { tab: 1, statements: vec![drop_index_statement("public", "tc_test_label_amount_idx")] });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
        h.send(Req::Run { tab: 2, statements: vec!["SELECT count(*) FROM pg_indexes WHERE tablename = 'tc_test'".into()] });
        match wait(&h) {
            Resp::Run { results, error: None, .. } => assert_eq!(results[0].rows[0][0].as_deref(), Some("1")),
            _ => panic!("index query failed"),
        }

        h.send(Req::Batch { tab: 1, statements: vec!["DROP TABLE tc_test".into()] });
        assert!(matches!(wait(&h), Resp::Batch { result: Ok(()), .. }));
    }
}
