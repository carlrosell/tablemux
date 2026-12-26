//! The workspace's state and what it does, apart from drawing: tabs, the
//! conversation with the database worker, and the actions the window asks for.

#![allow(dead_code)]

use crate::activity::{self, ActivityTab};
use crate::complete::{self, Catalog};
use crate::db::{self, DataRequest, DbHandle, ForeignKey, Item, ItemKind, QueryResult, Req, Resp, Structure, TableMeta};
use crate::history::History;
use crate::import;
use crate::model::Connection;
use crate::sql::{self, ident, literal, qualified, ColumnDef, Filter, FilterOp, IndexDef};
use crate::ui::grid::{Cell, GridState, Mark};
use crate::wake::Waker;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Welcome {
    pub search: String,
    pub selected: Option<usize>,
    pub form: Option<ConnForm>,
    pub url: Option<(String, Option<String>)>,
    pub ask_password: Option<(Connection, String)>,
    pub confirm_delete: Option<usize>,
    pub error: Option<String>,
}

pub struct ConnForm {
    pub conn: Connection,
    #[allow(dead_code)]
    pub is_new: bool,
    pub test: TestState,
    pub show_bootstrap: bool,
    pub limit_text: String,
    /// False when saved passwords couldn't be read; saving then keeps them as they are.
    pub secrets_read: bool,
}

pub enum TestState {
    Idle,
    Running(Receiver<Result<String, String>>),
    Ok(String),
    Failed(String),
}

#[derive(PartialEq)]
pub enum Status {
    Connecting,
    Ready,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq)]
pub enum TableView {
    Data,
    Structure,
}

#[derive(Clone, Copy, PartialEq)]
pub enum SideMode {
    Items,
    History,
}

pub struct TableTab {
    pub schema: String,
    pub name: String,
    pub kind: ItemKind,
    pub view: TableView,
    pub loading: bool,
    pub error: Option<String>,
    pub result: QueryResult,
    pub meta: TableMeta,
    pub total: Option<i64>,
    pub estimated: bool,
    pub limit: u32,
    pub offset: u64,
    pub sort: Option<(String, bool)>,
    pub filters: Vec<Filter>,
    pub filters_or: bool,
    pub show_filters: bool,
    pub applied_where: String,
    pub edits: HashMap<(usize, usize), Option<String>>,
    pub deleted: BTreeSet<usize>,
    pub new_rows: Vec<Vec<Cell>>,
    pub grid: GridState,
    pub structure: Option<Structure>,
    pub structure_loading: bool,
    pub structure_error: Option<String>,
    pub elapsed_ms: u128,
    pub committing: bool,
    pub paging_open: bool,
    pub paging_text: (String, String),
    /// Rows the details panel buffer was filled from.
    pub details_rows: Vec<usize>,
    pub details_buf: Vec<String>,
    /// The rows an edit in the panel's current fields goes to.
    pub details_live: Vec<usize>,
    /// Select the first row once data arrives (after following a foreign key).
    pub select_first: bool,
    /// Rows and bytes written while a CSV export of the whole table runs.
    pub export: Option<(u64, u64)>,
    /// Rows sent, bytes read and the file's size while a CSV import runs.
    pub import: Option<(u64, u64, u64)>,
    /// The import form, kept while it runs so a failure can reopen it.
    pub import_form: Option<Box<import::Form>>,
}

pub struct QueryTab {
    pub title: String,
    pub sql: String,
    pub cursor: (usize, usize),
    pub results: Vec<QueryResult>,
    pub active_result: usize,
    pub error: Option<String>,
    pub running: bool,
    pub grid: GridState,
    pub loading_def: bool,
    /// The open autocomplete list.
    pub ac: Option<Autocomplete>,
    /// Testing aid: focus the editor and open the list as if Ctrl+Space was pressed.
    pub test_force: bool,
    /// The last plan from Explain, and whether the results panel shows it.
    pub plan: Option<crate::plan::Plan>,
    pub show_plan: bool,
}

pub struct Autocomplete {
    pub comp: complete::Completion,
    pub sel: usize,
    /// Scroll the selected row into view (after ↑/↓).
    pub scroll: bool,
}

pub enum TabKind {
    Table(Box<TableTab>),
    Query(Box<QueryTab>),
    Activity(Box<ActivityTab>),
}

pub struct Tab {
    pub id: u64,
    pub kind: TabKind,
}

impl Tab {
    pub fn title(&self) -> String {
        match &self.kind {
            TabKind::Table(t) => t.name.clone(),
            TabKind::Query(q) => q.title.clone(),
            TabKind::Activity(_) => "Server activity".into(),
        }
    }
}

pub enum Dialog {
    /// `tab` is the table tab the statements change, or 0.
    Confirm { title: String, message: String, statements: Vec<String>, drop_item: Option<(String, String)>, tab: u64 },
    /// Add a column (`orig` is None) or change one.
    Column { tab: u64, schema: String, table: String, orig: Option<ColumnDef>, form: ColumnDef, error: Option<String>, running: bool },
    /// Create an index; `columns` are the table's columns to pick from.
    Index { tab: u64, schema: String, table: String, columns: Vec<String>, form: IndexDef, error: Option<String>, running: bool },
    Preview { sql: String },
    Databases { list: Option<Vec<String>>, filter: String },
    ClearHistory,
    /// Confirm ending a session from the activity tab `tab`.
    Kill { tab: u64, session: db::Session },
    /// Choose how a CSV file goes into the table of tab `tab`.
    Import { tab: u64, schema: String, table: String, form: Box<import::Form>, error: Option<String> },
    OpenAnything { filter: String },
}

pub struct LogLine {
    pub sql: String,
    pub ms: u128,
    pub ok: bool,
}

pub struct Workspace {
    pub conn: Connection,
    pub db: DbHandle,
    pub status: Status,
    pub version: String,
    pub schemas: Vec<String>,
    pub schema: String,
    pub items: Vec<Item>,
    pub items_loading: bool,
    pub items_error: Option<String>,
    pub search: String,
    pub collapsed: HashSet<&'static str>,
    pub side_mode: SideMode,
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
    pub next_id: u64,
    pub log: Vec<LogLine>,
    /// Queries run on this connection, saved across restarts.
    pub history: History,
    pub history_search: String,
    pub show_console: bool,
    pub show_left: bool,
    pub show_right: bool,
    /// Row details was opened after the sidebar, so it's the one to keep when only one fits.
    pub right_last: bool,
    pub dialog: Option<Dialog>,
    pub toast: Option<(String, bool, Instant)>,
    /// A file the toast offers to show in Finder.
    pub toast_file: Option<PathBuf>,
    pub details_search: String,
    pub leave: bool,
    /// Names for the SQL editor's autocomplete.
    pub catalog: Catalog,
    /// Wakes the window when a background thread has news.
    pub waker: Waker,
    /// Text to put on the clipboard (the window does it, as only it can).
    pub clipboard: Option<String>,
}

pub enum Act {
    LoadData(u64),
    LoadStructure(u64),
    Run { tab: u64, statements: Vec<String> },
    /// Show the plan of the statement under the cursor; `analyze` runs it for real timings.
    Explain { tab: u64, analyze: bool },
    Commit(u64),
    OpenItem { item: Item, new_tab: bool, view: TableView },
    /// Open `schema.table` filtered to the rows a foreign key links to, from tab `from`.
    Follow { from: u64, schema: String, table: String, filters: Vec<Filter> },
    CloseTab(usize),
    NewQuery(String),
    Dialog(Dialog),
    Toast(String, bool),
    Cancel,
    Schema(String),
    RefreshItems,
    ExportCsv(u64),
    /// Import a CSV file into the table of tab `tab`; without `path`, ask for one.
    ImportCsv { tab: u64, path: Option<PathBuf> },
    Leave,
    Databases,
    /// Open (or show) the Server activity tab.
    Activity,
    UseDatabase(String),
    Copy(String),
}


/// Where an export of `name` goes: Downloads (TABLEMUX_TEST_EXPORT_DIR when testing),
/// named after the table and the time, never over an existing file.
pub fn export_path(name: &str) -> Result<PathBuf, String> {
    let dir = match std::env::var_os("TABLEMUX_TEST_EXPORT_DIR") {
        Some(d) => PathBuf::from(d),
        None => dirs::download_dir().or_else(dirs::home_dir).ok_or("No Downloads folder")?,
    };
    let safe: String = name.chars().map(|c| if matches!(c, '/' | ':' | '\\') || c.is_control() { '_' } else { c }).collect();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut path = dir.join(format!("{safe}-{stamp}.csv"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{safe}-{stamp}-{n}.csv"));
        n += 1;
    }
    Ok(path)
}

/// A path with the home folder as ~, for messages.
pub fn shown_path(p: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|h| p.strip_prefix(h).ok().map(|r| r.to_path_buf())) {
        Some(rel) => format!("~/{}", rel.display()),
        None => p.display().to_string(),
    }
}

/// Testing aid: runs TABLEMUX_TEST_SQL, or explains its first statement when
/// TABLEMUX_TEST_EXPLAIN is "plan" or "analyze".
pub fn test_run(tab: u64, sql_text: &str) -> Act {
    match std::env::var("TABLEMUX_TEST_EXPLAIN").as_deref() {
        Ok("plan") => Act::Explain { tab, analyze: false },
        Ok("analyze") => Act::Explain { tab, analyze: true },
        _ => Act::Run { tab, statements: sql::all_statements(sql_text) },
    }
}


impl Workspace {
    pub fn new(conn: Connection, waker: Waker) -> Workspace {
        let db = DbHandle::open(conn.clone(), waker.clone());
        let history = History::load(&conn.id);
        Workspace {
            conn,
            db,
            status: Status::Connecting,
            version: String::new(),
            schemas: Vec::new(),
            schema: String::new(),
            items: Vec::new(),
            items_loading: true,
            items_error: None,
            search: String::new(),
            collapsed: HashSet::new(),
            side_mode: SideMode::Items,
            tabs: Vec::new(),
            active: None,
            next_id: 1,
            log: Vec::new(),
            history,
            history_search: String::new(),
            show_console: false,
            show_left: true,
            show_right: true,
            right_last: false,
            dialog: None,
            toast: None,
            toast_file: None,
            details_search: String::new(),
            leave: false,
            catalog: Catalog::default(),
            waker,
            clipboard: None,
        }
    }

    /// Testing aid: TABLEMUX_TEST_COMPLETE="SELECT c.| FROM customers c" opens a query tab
    /// with that text, the cursor at "|" and the autocomplete list open.
    pub fn test_completion(&mut self) {
        static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Ok(v) = std::env::var("TABLEMUX_TEST_COMPLETE") else { return };
        if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let at = v.find('|').unwrap_or(v.len());
        let text = v.replace('|', "");
        let id = self.new_query(text.clone());
        let ci = text[..at].chars().count();
        if let Some(Tab { kind: TabKind::Query(q), .. }) = self.tab_mut(id) {
            q.cursor = (ci, ci);
            q.test_force = true;
        }
    }

    pub fn tab_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn toast(&mut self, msg: impl Into<String>, err: bool) {
        let secs = if err { 6.0 } else { 3.0 };
        self.toast = Some((msg.into(), err, Instant::now() + Duration::from_secs_f64(secs)));
        self.toast_file = None;
    }

    pub fn poll(&mut self) {
        // activity tabs have connections of their own
        let mut out = Vec::new();
        let mut kill = None;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if let TabKind::Activity(t) = &mut tab.kind {
                t.tick(self.active == Some(i), &mut out);
                kill = kill.or_else(|| test_kill(t, tab.id));
            }
        }
        if kill.is_some() && self.dialog.is_none() {
            self.dialog = kill;
        }
        for a in out {
            let activity::Action::Toast(m, e) = a;
            self.toast(m, e);
        }
        while let Ok(resp) = self.db.rx.try_recv() {
            if !matches!(resp, Resp::Log { .. } | Resp::ExportProgress { .. }) {
                self.db.pending = self.db.pending.saturating_sub(1);
            }
            match resp {
                Resp::Connected { version } => {
                    self.status = Status::Ready;
                    self.version = version;
                    self.db.send(Req::Schemas { show_system: self.conn.show_system_schemas });
                }
                Resp::ConnectFailed(e) => self.status = Status::Failed(e),
                Resp::Activity(_) | Resp::Signal { .. } => {}
                Resp::Log { sql, ms, ok } => {
                    self.log.push(LogLine { sql, ms, ok });
                    if self.log.len() > 2000 {
                        self.log.remove(0);
                    }
                }
                Resp::Schemas(r) => match r {
                    Ok(list) => {
                        let pick = if list.iter().any(|s| s == "public") {
                            "public".to_string()
                        } else {
                            list.first().cloned().unwrap_or_default()
                        };
                        self.schemas = list;
                        if self.schema.is_empty() || !self.schemas.contains(&self.schema) {
                            self.schema = pick;
                        }
                        self.refresh_items();
                    }
                    Err(e) => self.items_error = Some(e),
                },
                Resp::Items { schema, items } => {
                    if schema == self.schema {
                        self.items_loading = false;
                        match items {
                            Ok(v) => {
                                self.items = v;
                                self.items_error = None;
                            }
                            Err(e) => self.items_error = Some(e),
                        }
                    }
                }
                Resp::Data { tab, result } => {
                    let mut follow = None;
                    if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                        t.loading = false;
                        match result {
                            Ok((res, meta, total, estimated)) => {
                                t.elapsed_ms = res.elapsed_ms;
                                t.result = res;
                                t.meta = meta;
                                t.total = total;
                                t.estimated = estimated;
                                t.error = None;
                                t.edits.clear();
                                t.deleted.clear();
                                t.new_rows.clear();
                                t.grid.reset();
                                t.details_rows.clear();
                                if std::mem::take(&mut t.select_first) && t.row_count() > 0 {
                                    t.grid.select_one(0);
                                }
                                apply_test_selection(t);
                                follow = test_follow(t);
                            }
                            Err(e) => t.error = Some(e),
                        }
                    }
                    if let Some((schema, table, filters)) = follow {
                        self.open_filtered(tab, schema, table, filters);
                    }
                    if test_export_once() {
                        self.apply(vec![Act::ExportCsv(tab)]);
                    }
                    if let Some(path) = test_import_once() {
                        self.apply(vec![Act::ImportCsv { tab, path: Some(path) }]);
                    }
                }
                Resp::Structure { tab, result } => {
                    let mut test_dialog = None;
                    if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                        t.structure_loading = false;
                        match result {
                            Ok(s) => {
                                test_dialog = test_column_dialog(tab, t, &s);
                                t.structure = Some(s);
                                t.structure_error = None;
                            }
                            Err(e) => t.structure_error = Some(e),
                        }
                    }
                    if test_dialog.is_some() {
                        self.dialog = test_dialog;
                    }
                }
                Resp::Run { tab, results, error } => {
                    let mut refresh = false;
                    if let Some(Tab { kind: TabKind::Query(q), .. }) = self.tab_mut(tab) {
                        q.running = false;
                        refresh = results.iter().any(|r| {
                            let s = r.statement.trim_start().to_ascii_uppercase();
                            s.starts_with("CREATE") || s.starts_with("DROP") || s.starts_with("ALTER")
                        });
                        let first_rows = results.iter().position(|r| r.has_rows());
                        q.active_result = first_rows.unwrap_or(results.len().saturating_sub(1));
                        q.results = results;
                        q.error = error;
                        q.show_plan = false;
                        q.grid.reset();
                    }
                    if refresh {
                        self.refresh_items();
                    }
                }
                Resp::Batch { tab, result } => {
                    // The column and index editors stay open while their statements run, to show an error in place.
                    let mut in_dialog = false;
                    if let Some(Dialog::Column { tab: dt, running, error, .. } | Dialog::Index { tab: dt, running, error, .. }) = &mut self.dialog {
                        if *dt == tab && *running {
                            *running = false;
                            in_dialog = true;
                            if let Err(e) = &result {
                                *error = Some(e.clone());
                            }
                        }
                    }
                    if in_dialog {
                        if result.is_err() {
                            continue;
                        }
                        self.dialog = None;
                    }
                    match result {
                        Ok(()) => {
                            if tab == 0 {
                                self.toast("Done", false);
                                self.refresh_items();
                            } else {
                                let mut structure = false;
                                if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                                    t.committing = false;
                                    structure = t.view == TableView::Structure;
                                }
                                self.toast(if structure { "Table updated" } else { "Changes saved" }, false);
                                self.load_data(tab);
                                if structure {
                                    self.load_structure(tab);
                                }
                            }
                        }
                        Err(e) => {
                            if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                                t.committing = false;
                            }
                            self.toast(e, true);
                        }
                    }
                }
                Resp::FunctionDef { tab, result } => {
                    if let Some(Tab { kind: TabKind::Query(q), .. }) = self.tab_mut(tab) {
                        q.loading_def = false;
                        match result {
                            Ok(s) => q.sql = s,
                            Err(e) => q.error = Some(e),
                        }
                    }
                }
                Resp::ExportProgress { tab, rows, bytes } => {
                    if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                        if t.export.is_some() {
                            t.export = Some((rows, bytes));
                        }
                    }
                }
                Resp::Export { tab, result } => {
                    if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                        t.export = None;
                    }
                    match result {
                        Ok((path, rows)) => {
                            let shown = shown_path(&path);
                            self.toast(format!("Exported {} row{} to {shown}", group(rows as i64), if rows == 1 { "" } else { "s" }), false);
                            if let Some(t) = &mut self.toast {
                                t.2 += Duration::from_secs(5); // time to reach the button
                            }
                            self.toast_file = Some(path);
                        }
                        Err(e) => {
                            let stopped = e == "Export stopped.";
                            self.toast(e, !stopped);
                        }
                    }
                }
                Resp::ImportProgress { tab, rows, bytes } => {
                    if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                        if let Some(p) = &mut t.import {
                            *p = (rows, bytes, p.2);
                        }
                    }
                }
                Resp::Import { tab, result } => {
                    let mut name = String::new();
                    let mut form = None;
                    if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                        t.import = None;
                        form = t.import_form.take();
                        name = t.name.clone();
                    }
                    match result {
                        Ok(rows) => {
                            self.toast(format!("Imported {} row{} into {name}", group(rows as i64), if rows == 1 { "" } else { "s" }), false);
                            self.apply(vec![Act::LoadData(tab)]);
                        }
                        Err(e) if e == import::STOPPED => self.toast("Import stopped. Nothing was imported.", false),
                        Err(e) => match form {
                            // back to the form, with the reason, to fix and try again
                            Some(form) if self.dialog.is_none() => {
                                let (schema, table) = match self.tab_mut(tab).map(|t| &t.kind) {
                                    Some(TabKind::Table(t)) => (t.schema.clone(), t.name.clone()),
                                    _ => Default::default(),
                                };
                                self.dialog = Some(Dialog::Import { tab, schema, table, form, error: Some(e) });
                            }
                            _ => self.toast(e, true),
                        },
                    }
                }
                Resp::Explain { tab, result } => {
                    if let Some(Tab { kind: TabKind::Query(q), .. }) = self.tab_mut(tab) {
                        q.running = false;
                        match result {
                            Ok(p) => {
                                q.plan = Some(p);
                                q.show_plan = true;
                            }
                            Err(e) => q.error = Some(e),
                        }
                    }
                }
                // Autocomplete just offers less without it, so a failure stays quiet.
                Resp::Catalog(r) => {
                    if let Ok(c) = r {
                        self.catalog = c;
                        self.test_completion();
                    }
                }
                Resp::Databases(r) => {
                    if let Some(Dialog::Databases { list, .. }) = &mut self.dialog {
                        match r {
                            Ok(v) => *list = Some(v),
                            Err(e) => {
                                self.dialog = None;
                                self.toast(e, true);
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn refresh_items(&mut self) {
        self.items_loading = true;
        self.db.send(Req::Items { schema: self.schema.clone() });
        self.db.send(Req::Catalog { schema: self.schema.clone() });
    }

    pub fn load_data(&mut self, id: u64) {
        let Some(Tab { kind: TabKind::Table(t), .. }) = self.tabs.iter_mut().find(|t| t.id == id) else { return };
        let cols: Vec<String> = if t.meta.columns.is_empty() {
            t.result.columns.clone()
        } else {
            t.meta.columns.iter().map(|c| c.name.clone()).collect()
        };
        t.applied_where = sql::build_where(&t.filters, &cols, t.filters_or);
        let order = t
            .sort
            .as_ref()
            .map(|(c, asc)| format!("{} {}", ident(c), if *asc { "ASC" } else { "DESC" }))
            .unwrap_or_default();
        t.loading = true;
        let req = DataRequest {
            schema: t.schema.clone(),
            table: t.name.clone(),
            where_sql: t.applied_where.clone(),
            order_sql: order,
            limit: t.limit.max(1),
            offset: t.offset,
            count: true,
        };
        self.db.send(Req::Data { tab: id, req });
    }

    pub fn load_structure(&mut self, id: u64) {
        let Some(Tab { kind: TabKind::Table(t), .. }) = self.tabs.iter_mut().find(|t| t.id == id) else { return };
        t.structure_loading = true;
        let (schema, table) = (t.schema.clone(), t.name.clone());
        self.db.send(Req::Structure { tab: id, schema, table });
    }

    pub fn new_query(&mut self, sql: String) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let n = self.tabs.iter().filter(|t| matches!(t.kind, TabKind::Query(_))).count() + 1;
        self.tabs.push(Tab {
            id,
            kind: TabKind::Query(Box::new(QueryTab {
                title: format!("SQL Query {n}"),
                sql,
                cursor: (0, 0),
                results: Vec::new(),
                active_result: 0,
                error: None,
                running: false,
                grid: GridState::default(),
                loading_def: false,
                ac: None,
                test_force: false,
                plan: None,
                show_plan: false,
            })),
        });
        self.active = Some(self.tabs.len() - 1);
        id
    }

    pub fn open_item(&mut self, item: Item, new_tab: bool, view: TableView) {
        match item.kind {
            ItemKind::Function => {
                let id = self.new_query(String::new());
                if let Some(Tab { kind: TabKind::Query(q), .. }) = self.tab_mut(id) {
                    q.title = format!("{}()", item.name);
                    q.loading_def = true;
                }
                self.db.send(Req::FunctionDef { tab: id, oid: item.oid });
                return;
            }
            ItemKind::Sequence => {
                let sql = format!("SELECT * FROM {};", qualified(&item.schema, &item.name));
                let id = self.new_query(sql.clone());
                if let Some(Tab { kind: TabKind::Query(q), .. }) = self.tab_mut(id) {
                    q.title = item.name.clone();
                    q.running = true;
                }
                self.history.add(&sql, &self.conn.database_or_default());
                self.db.send(Req::Run { tab: id, statements: vec![sql.trim_end_matches(';').to_string()] });
                return;
            }
            _ => {}
        }
        if let Some(i) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Table(tt) if tt.schema == item.schema && tt.name == item.name)) {
            self.active = Some(i);
            let id = self.tabs[i].id;
            let mut need_structure = false;
            if let TabKind::Table(t) = &mut self.tabs[i].kind {
                t.view = view;
                need_structure = view == TableView::Structure && t.structure.is_none() && !t.structure_loading;
            }
            if need_structure {
                self.load_structure(id);
            }
            return;
        }
        let t = TableTab::new(&item, view, self.conn.row_limit());
        let id = self.next_id;
        self.next_id += 1;
        let tab = Tab { id, kind: TabKind::Table(Box::new(t)) };
        // Replace the current table tab when it has nothing unsaved, like a preview tab.
        let replace = !new_tab
            && self.active.is_some_and(|a| match &self.tabs[a].kind {
                TabKind::Table(t) => t.edits.is_empty() && t.deleted.is_empty() && t.new_rows.is_empty(),
                _ => false,
            });
        if replace {
            let a = self.active.unwrap();
            self.tabs[a] = tab;
        } else {
            self.tabs.push(tab);
            self.active = Some(self.tabs.len() - 1);
        }
        self.load_data(id);
        if view == TableView::Structure {
            self.load_structure(id);
        }
    }

    /// Shows the rows of `schema.table` that match `filters`, in a tab of their own. A tab
    /// already showing that table is reused unless it has unsaved changes or is `from`, so
    /// following a key never replaces the rows it was followed from.
    pub fn open_filtered(&mut self, from: u64, schema: String, table: String, filters: Vec<Filter>) {
        let reuse = self.tabs.iter().position(|tab| {
            tab.id != from && matches!(&tab.kind, TabKind::Table(t) if t.schema == schema && t.name == table && t.change_count() == 0)
        });
        let id = match reuse {
            Some(i) => {
                self.active = Some(i);
                self.tabs[i].id
            }
            None => {
                let item = self.items.iter().find(|i| i.schema == schema && i.name == table).cloned().unwrap_or(Item {
                    schema,
                    name: table,
                    kind: ItemKind::Table,
                    oid: String::new(),
                    args: String::new(),
                });
                let id = self.next_id;
                self.next_id += 1;
                self.tabs.push(Tab { id, kind: TabKind::Table(Box::new(TableTab::new(&item, TableView::Data, self.conn.row_limit()))) });
                self.active = Some(self.tabs.len() - 1);
                id
            }
        };
        if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(id) {
            t.view = TableView::Data;
            t.filters = filters;
            t.filters_or = false;
            t.show_filters = true;
            t.offset = 0;
            t.select_first = true;
        }
        self.load_data(id);
    }

    pub fn commit(&mut self, id: u64) {
        let Some(Tab { kind: TabKind::Table(t), .. }) = self.tabs.iter_mut().find(|t| t.id == id) else { return };
        if t.change_count() == 0 {
            return;
        }
        match t.change_statements() {
            Ok(st) => {
                t.committing = true;
                self.db.send(Req::Batch { tab: id, statements: st });
            }
            Err(e) => self.toast(e, true),
        }
    }

    pub fn apply(&mut self, acts: Vec<Act>) {
        for a in acts {
            match a {
                Act::LoadData(id) => self.load_data(id),
                Act::LoadStructure(id) => self.load_structure(id),
                Act::Follow { from, schema, table, filters } => self.open_filtered(from, schema, table, filters),
                Act::Run { tab, statements } => {
                    if statements.is_empty() {
                        continue;
                    }
                    if let Some(Tab { kind: TabKind::Query(q), .. }) = self.tab_mut(tab) {
                        q.running = true;
                        q.error = None;
                    }
                    let db = self.conn.database_or_default();
                    for s in &statements {
                        self.history.add(s, &db);
                    }
                    self.db.send(Req::Run { tab, statements });
                }
                Act::Explain { tab, analyze } => {
                    let Some(Tab { kind: TabKind::Query(q), .. }) = self.tab_mut(tab) else { continue };
                    match crate::plan::target_statement(&q.current_statements()) {
                        Ok(sql) => {
                            q.running = true;
                            q.error = None;
                            self.history.add(&sql, &self.conn.database_or_default());
                            self.db.send(Req::Explain { tab, sql, analyze });
                        }
                        Err(e) => q.error = Some(e),
                    }
                }
                Act::Commit(id) => self.commit(id),
                Act::OpenItem { item, new_tab, view } => self.open_item(item, new_tab, view),
                Act::CloseTab(i) => {
                    if i < self.tabs.len() {
                        self.tabs.remove(i);
                        self.active = if self.tabs.is_empty() {
                            None
                        } else {
                            Some(self.active.unwrap_or(0).min(self.tabs.len() - 1))
                        };
                    }
                }
                Act::NewQuery(s) => {
                    self.new_query(s);
                }
                Act::Dialog(d) => {
                    if matches!(d, Dialog::Databases { .. }) {
                        self.db.send(Req::Databases);
                    }
                    self.dialog = Some(d);
                }
                Act::Toast(m, e) => self.toast(m, e),
                Act::Cancel => self.db.cancel(),
                Act::Schema(s) => {
                    self.schema = s;
                    self.items.clear();
                    self.refresh_items();
                }
                Act::RefreshItems => {
                    self.db.send(Req::Schemas { show_system: self.conn.show_system_schemas });
                }
                Act::ExportCsv(id) => {
                    // a table: every matching row, streamed by the server; a query: its result
                    let table = match self.tabs.iter_mut().find(|t| t.id == id).map(|t| &mut t.kind) {
                        Some(TabKind::Table(t)) if t.export.is_none() => {
                            let wh = if t.applied_where.is_empty() { String::new() } else { format!(" WHERE {}", t.applied_where) };
                            let order = t
                                .sort
                                .as_ref()
                                .map(|(c, asc)| format!(" ORDER BY {} {}", ident(c), if *asc { "ASC" } else { "DESC" }))
                                .unwrap_or_default();
                            let select = test_slow_export(format!("SELECT * FROM {}{wh}{order}", qualified(&t.schema, &t.name)));
                            Some((select, t.name.clone()))
                        }
                        Some(TabKind::Table(_)) => continue,
                        _ => None,
                    };
                    match table {
                        Some((select, name)) => match export_path(&name) {
                            Ok(path) => {
                                if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(id) {
                                    t.export = Some((0, 0));
                                }
                                self.db.send(Req::Export { tab: id, select, path });
                            }
                            Err(e) => self.toast(e, true),
                        },
                        None => match self.export_csv(id) {
                            Ok(p) => {
                                self.toast(format!("Saved {}", shown_path(&p)), false);
                                self.toast_file = Some(p);
                            }
                            Err(e) => self.toast(e, true),
                        },
                    }
                }
                Act::ImportCsv { tab: id, path } => {
                    let found = match self.tab_mut(id).map(|t| &t.kind) {
                        Some(TabKind::Table(t)) if t.import.is_some() || t.export.is_some() => continue,
                        Some(TabKind::Table(t)) if t.kind != ItemKind::Table => Err("Only tables take imported rows.".to_string()),
                        Some(TabKind::Table(t)) if t.meta.columns.is_empty() => Err("Wait for the table to load, then try again.".to_string()),
                        Some(TabKind::Table(t)) => Ok((t.schema.clone(), t.name.clone(), t.meta.columns.clone())),
                        _ => Err("Open a table to import a CSV file into it.".to_string()),
                    };
                    let (schema, table, columns) = match found {
                        Ok(x) => x,
                        Err(e) => {
                            self.toast(e, true);
                            continue;
                        }
                    };
                    let Some(path) = path.or_else(pick_csv) else { continue };
                    match import::Form::open(&path, columns) {
                        Ok(form) => self.dialog = Some(Dialog::Import { tab: id, schema, table, form: Box::new(form), error: None }),
                        Err(e) => self.toast(e, true),
                    }
                }
                Act::Leave => self.leave = true,
                Act::Databases => {
                    self.dialog = Some(Dialog::Databases { list: None, filter: String::new() });
                    self.db.send(Req::Databases);
                }
                Act::UseDatabase(name) => {
                    let mut c = self.conn.clone();
                    c.database = name;
                    *self = Workspace::new(c, self.waker.clone());
                    return;
                }
                Act::Copy(s) => {
                    self.clipboard = Some(s);
                    self.toast("Copied", false);
                }
                Act::Activity => {
                    if let Some(i) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Activity(_))) {
                        self.active = Some(i);
                    } else {
                        let id = self.next_id;
                        self.next_id += 1;
                        let tab = ActivityTab::new(self.conn.clone(), &self.waker);
                        self.tabs.push(Tab { id, kind: TabKind::Activity(Box::new(tab)) });
                        self.active = Some(self.tabs.len() - 1);
                    }
                }
            }
        }
    }

    /// Writes a query tab's result, which is already all in memory.
    pub fn export_csv(&self, id: u64) -> Result<PathBuf, String> {
        let tab = self.tabs.iter().find(|t| t.id == id).ok_or("No tab")?;
        let (name, res) = match &tab.kind {
            TabKind::Table(t) => (t.name.clone(), &t.result),
            TabKind::Query(q) => (q.title.replace(' ', "_"), q.results.get(q.active_result).ok_or("No result to export")?),
            TabKind::Activity(_) => return Err("There's no result to export".into()),
        };
        if !res.has_rows() {
            return Err("There's no result to export".into());
        }
        let mut out = String::new();
        out.push_str(&res.columns.iter().map(|c| sql::csv_field(Some(c))).collect::<Vec<_>>().join(","));
        out.push('\n');
        for r in &res.rows {
            out.push_str(&r.iter().map(|v| sql::csv_field(v.as_deref())).collect::<Vec<_>>().join(","));
            out.push('\n');
        }
        let path = export_path(&name)?;
        std::fs::write(&path, out).map_err(|e| e.to_string())?;
        Ok(path)
    }

}

/// first blocking session and "select" selects it.
pub fn test_kill(t: &mut ActivityTab, tab: u64) -> Option<Dialog> {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mode = std::env::var("TABLEMUX_TEST_ACTIVITY").ok()?;
    if !(mode == "kill" || mode == "select") || t.sessions.is_empty() {
        return None;
    }
    let blocker: Vec<i32> = t.sessions.iter().flat_map(|s| s.blocked_by.iter().copied()).collect();
    let s = t.sessions.iter().find(|s| blocker.contains(&s.pid)).or(t.sessions.first())?.clone();
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    if mode == "select" {
        t.selected = Some(s.pid);
        return None;
    }
    Some(Dialog::Kill { tab, session: s })
}


/// Testing aid: TABLEMUX_TEST_SELECT=<first>-<last> selects those rows (0-based) when a
/// table loads; TABLEMUX_TEST_BULK=<column>=<value> then sets that column in all of them.
/// Testing aid: TABLEMUX_TEST_FOLLOW follows a link from the focused row of the first table
/// that loads, once: a column name follows its foreign key, "<table" opens `table`'s rows
/// that reference this one.
/// Testing aid: TABLEMUX_TEST_EXPORT exports the first table once it loads; "slow"
/// sleeps a little per row so the progress can be seen.
pub fn test_export_once() -> bool {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    std::env::var_os("TABLEMUX_TEST_EXPORT").is_some() && !DONE.swap(true, std::sync::atomic::Ordering::Relaxed)
}

pub fn test_slow_export(select: String) -> String {
    if std::env::var("TABLEMUX_TEST_EXPORT").as_deref() == Ok("slow") {
        format!("SELECT e.* FROM ({select}) e WHERE pg_sleep(0.0005)::text = ''")
    } else {
        select
    }
}

/// Testing aid: TABLEMUX_TEST_IMPORT=<file> opens the import form for the first table
/// once it loads; TABLEMUX_TEST_IMPORT_RUN=1 also starts it.
pub fn test_import_once() -> Option<PathBuf> {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let path = std::env::var_os("TABLEMUX_TEST_IMPORT")?;
    (!DONE.swap(true, std::sync::atomic::Ordering::Relaxed)).then(|| PathBuf::from(path))
}

/// `s` cut to `n` characters, with an ellipsis when cut.
pub fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

/// Asks for a CSV file to import.
pub fn pick_csv() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TABLEMUX_TEST_IMPORT") {
        return Some(PathBuf::from(p));
    }
    let mut d = rfd::FileDialog::new().set_title("Import a CSV file").add_filter("CSV or text", &["csv", "tsv", "txt"]);
    if let Some(dir) = dirs::download_dir() {
        d = d.set_directory(dir);
    }
    d.pick_file()
}

pub fn test_follow(t: &TableTab) -> Option<(String, String, Vec<Filter>)> {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let spec = std::env::var("TABLEMUX_TEST_FOLLOW").ok()?;
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let row = t.grid.row.unwrap_or(0);
    let fk = match spec.strip_prefix('<') {
        Some(table) => t.meta.referenced_by.iter().find(|f| f.table == table)?,
        None => t.meta.references.iter().find(|f| f.columns.contains(&spec))?,
    };
    Some((fk.schema.clone(), fk.table.clone(), t.link_filters(row, fk)?))
}

pub fn apply_test_selection(t: &mut TableTab) {
    let Ok(spec) = std::env::var("TABLEMUX_TEST_SELECT") else { return };
    let Some((a, b)) = spec.split_once('-').and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))) else {
        return;
    };
    let n = t.row_count();
    if n == 0 {
        return;
    }
    t.grid.select_one(a.min(n - 1));
    t.grid.extend_to(b.min(n - 1));
    if let Some((col, v)) = std::env::var("TABLEMUX_TEST_BULK").ok().as_deref().and_then(|s| s.split_once('=')) {
        if let Some(c) = t.result.columns.iter().position(|x| x == col) {
            let rows = t.grid.selected_rows(n);
            t.set_values(&rows, c, Some(v.to_string()));
            t.grid.col = Some(c);
        }
    }
}

/// Query result rows as tab-separated lines, for the clipboard.
pub fn result_rows_tsv(res: &QueryResult, rows: &[usize]) -> String {
    rows.iter()
        .filter_map(|&r| res.rows.get(r))
        .map(|row| row.iter().map(|v| v.clone().unwrap_or_else(|| "NULL".into())).collect::<Vec<_>>().join("\t"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn cell_text(c: &Cell) -> String {
    match c {
        Cell::Null => "NULL".into(),
        Cell::Default => "DEFAULT".into(),
        Cell::Text(s) => s.clone(),
    }
}

pub fn cell_text_raw(c: &Cell) -> String {
    match c {
        Cell::Text(s) => s.clone(),
        _ => String::new(),
    }
}

pub fn is_numeric_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    ["integer", "bigint", "smallint", "numeric", "real", "double", "decimal", "money", "serial", "oid"]
        .iter()
        .any(|k| t.starts_with(k))
}

// ===================================================================== table tab

impl TableTab {
    pub fn new(item: &Item, view: TableView, limit: u32) -> TableTab {
        TableTab {
            schema: item.schema.clone(),
            name: item.name.clone(),
            kind: item.kind,
            view,
            loading: true,
            error: None,
            result: QueryResult::default(),
            meta: TableMeta::default(),
            total: None,
            estimated: false,
            limit,
            offset: 0,
            sort: None,
            filters: Vec::new(),
            filters_or: false,
            show_filters: false,
            applied_where: String::new(),
            edits: HashMap::new(),
            deleted: BTreeSet::new(),
            new_rows: Vec::new(),
            grid: GridState::default(),
            structure: None,
            structure_loading: false,
            structure_error: None,
            elapsed_ms: 0,
            committing: false,
            // Testing aid: TABLEMUX_TEST_PAGING=1 opens the paging popover.
            paging_open: std::env::var_os("TABLEMUX_TEST_PAGING").is_some(),
            paging_text: (limit.to_string(), "0".into()),
            details_rows: Vec::new(),
            details_buf: Vec::new(),
            details_live: Vec::new(),
            select_first: false,
            export: None,
            import: None,
            import_form: None,
        }
    }

    pub fn row_count(&self) -> usize {
        self.result.rows.len() + self.new_rows.len()
    }

    /// Filters on `fk`'s other table that find the rows row `r` links to, or None when part
    /// of the key is NULL (such a row links to nothing).
    pub fn link_filters(&self, r: usize, fk: &ForeignKey) -> Option<Vec<Filter>> {
        fk.columns
            .iter()
            .zip(&fk.other_columns)
            .map(|(mine, theirs)| {
                let c = self.result.columns.iter().position(|n| n == mine)?;
                match self.cell(r, c).0 {
                    Cell::Text(v) => Some(Filter { column: theirs.clone(), op: FilterOp::Eq, value: v, ..Default::default() }),
                    _ => None,
                }
            })
            .collect()
    }

    pub fn change_count(&self) -> usize {
        self.edits.len() + self.deleted.len() + self.new_rows.len()
    }

    pub fn cell(&self, r: usize, c: usize) -> (Cell, Mark) {
        let n = self.result.rows.len();
        if r < n {
            let deleted = self.deleted.contains(&r);
            let (v, modified) = match self.edits.get(&(r, c)) {
                Some(v) => (v.clone(), true),
                None => (self.result.rows[r].get(c).cloned().flatten(), false),
            };
            let mark = if deleted {
                Mark::Deleted
            } else if modified {
                Mark::Modified
            } else {
                Mark::Normal
            };
            (v.map(Cell::Text).unwrap_or(Cell::Null), mark)
        } else {
            let row = &self.new_rows[r - n];
            (row.get(c).cloned().unwrap_or(Cell::Default), Mark::New)
        }
    }

    pub fn set_value(&mut self, r: usize, c: usize, v: Option<String>) {
        let n = self.result.rows.len();
        if r < n {
            let orig = self.result.rows[r].get(c).cloned().flatten();
            if orig == v {
                self.edits.remove(&(r, c));
            } else {
                self.edits.insert((r, c), v);
            }
        } else if let Some(row) = self.new_rows.get_mut(r - n) {
            row[c] = v.map(Cell::Text).unwrap_or(Cell::Null);
        }
        if self.details_rows.contains(&r) {
            self.details_rows.clear();
        }
    }

    /// Sets column `c` in each row that isn't marked for deletion.
    pub fn set_values(&mut self, rows: &[usize], c: usize, v: Option<String>) {
        for &r in rows {
            if r < self.row_count() && !self.deleted.contains(&r) {
                self.set_value(r, c, v.clone());
            }
        }
    }

    /// Text typed in the details panel's field for column `c`. The panel already shows it, so
    /// its fields stay as they are; refilling them would take the focus away mid-word.
    /// Returns false when the field held this text already.
    pub fn type_in_details(&mut self, rows: &[usize], c: usize, text: String) -> bool {
        if self.details_buf.get(c).is_none_or(|b| *b == text) {
            return false;
        }
        self.details_buf[c] = text.clone();
        let shown = std::mem::take(&mut self.details_rows);
        self.set_values(rows, c, Some(text));
        self.details_rows = shown;
        true
    }

    /// Marks the rows for deletion, or restores them when every one is already marked.
    /// New, unsaved rows are simply removed.
    pub fn toggle_delete_rows(&mut self, rows: &[usize]) {
        let n = self.result.rows.len();
        let existing: Vec<usize> = rows.iter().copied().filter(|r| *r < n).collect();
        let restore = !existing.is_empty() && existing.iter().all(|r| self.deleted.contains(r));
        for r in existing {
            if restore {
                self.deleted.remove(&r);
            } else {
                self.deleted.insert(r);
            }
        }
        let mut new: Vec<usize> = rows.iter().filter(|r| **r >= n && **r - n < self.new_rows.len()).map(|r| r - n).collect();
        if !new.is_empty() {
            new.sort_unstable();
            for i in new.into_iter().rev() {
                self.new_rows.remove(i);
            }
            // indexes after the removed rows moved up
            self.grid.row = None;
            self.grid.sel.clear();
        }
        self.details_rows.clear();
    }

    pub fn add_row(&mut self) {
        let nc = self.result.columns.len();
        self.new_rows.push(vec![Cell::Default; nc]);
        let r = self.row_count() - 1;
        self.grid.select_one(r);
        self.grid.col = Some(0);
        self.grid.scroll_to = Some(r);
        self.details_rows.clear();
    }

    /// Duplicates each row and selects the copies.
    pub fn duplicate_rows(&mut self, rows: &[usize]) {
        let start = self.row_count();
        for &r in rows {
            if r < start {
                self.duplicate_row(r);
            }
        }
        let end = self.row_count();
        if end > start {
            self.grid.select_one(start);
            self.grid.extend_to(end - 1);
            self.grid.scroll_to = Some(end - 1);
        }
    }

    /// Rows as tab-separated lines, for the clipboard.
    pub fn rows_tsv(&self, rows: &[usize]) -> String {
        rows.iter()
            .map(|&r| (0..self.result.columns.len()).map(|c| cell_text(&self.cell(r, c).0)).collect::<Vec<_>>().join("\t"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn duplicate_row(&mut self, r: usize) {
        let nc = self.result.columns.len();
        let pk = self.meta.pk();
        let row: Vec<Cell> = (0..nc)
            .map(|c| {
                let name = &self.result.columns[c];
                let has_default = self.meta.columns.iter().any(|m| &m.name == name && !m.default.is_empty());
                if pk.contains(name) && has_default {
                    Cell::Default
                } else {
                    self.cell(r, c).0
                }
            })
            .collect();
        self.new_rows.push(row);
        let nr = self.row_count() - 1;
        self.grid.select_one(nr);
        self.grid.scroll_to = Some(nr);
    }

    pub fn where_for_row(&self, r: usize) -> Result<String, String> {
        let pk = self.meta.pk();
        if pk.is_empty() {
            return Err(format!(
                "\"{}\" has no primary key, so its rows can't be changed or deleted here. Use a SQL query instead.",
                self.name
            ));
        }
        let mut parts = Vec::new();
        for k in &pk {
            let ci = self.result.columns.iter().position(|c| c == k).ok_or("Primary key column missing")?;
            parts.push(match &self.result.rows[r][ci] {
                Some(v) => format!("{} = {}", ident(k), literal(v)),
                None => format!("{} IS NULL", ident(k)),
            });
        }
        Ok(parts.join(" AND "))
    }

    pub fn change_statements(&self) -> Result<Vec<String>, String> {
        let table = qualified(&self.schema, &self.name);
        let mut out = Vec::new();
        let mut by_row: BTreeMap<usize, Vec<(usize, &Option<String>)>> = BTreeMap::new();
        for ((r, c), v) in &self.edits {
            if !self.deleted.contains(r) {
                by_row.entry(*r).or_default().push((*c, v));
            }
        }
        for (r, mut cols) in by_row {
            cols.sort_by_key(|(c, _)| *c);
            let set: Vec<String> = cols
                .iter()
                .map(|(c, v)| {
                    format!(
                        "{} = {}",
                        ident(&self.result.columns[*c]),
                        v.as_ref().map(|s| literal(s)).unwrap_or_else(|| "NULL".into())
                    )
                })
                .collect();
            out.push(format!("UPDATE {table} SET {} WHERE {}", set.join(", "), self.where_for_row(r)?));
        }
        for r in &self.deleted {
            out.push(format!("DELETE FROM {table} WHERE {}", self.where_for_row(*r)?));
        }
        for row in &self.new_rows {
            let mut cols = Vec::new();
            let mut vals = Vec::new();
            for (c, v) in row.iter().enumerate() {
                match v {
                    Cell::Default => {}
                    Cell::Null => {
                        cols.push(ident(&self.result.columns[c]));
                        vals.push("NULL".to_string());
                    }
                    Cell::Text(s) => {
                        cols.push(ident(&self.result.columns[c]));
                        vals.push(literal(s));
                    }
                }
            }
            if cols.is_empty() {
                out.push(format!("INSERT INTO {table} DEFAULT VALUES"));
            } else {
                out.push(format!("INSERT INTO {table} ({}) VALUES ({})", cols.join(", "), vals.join(", ")));
            }
        }
        Ok(out)
    }

    pub fn row_as_insert(&self, r: usize) -> String {
        let cols: Vec<String> = self.result.columns.iter().map(|c| ident(c)).collect();
        let vals: Vec<String> = (0..self.result.columns.len())
            .map(|c| match self.cell(r, c).0 {
                Cell::Null => "NULL".into(),
                Cell::Default => "DEFAULT".into(),
                Cell::Text(s) => literal(&s),
            })
            .collect();
        format!(
            "INSERT INTO {} ({}) VALUES ({});",
            qualified(&self.schema, &self.name),
            cols.join(", "),
            vals.join(", ")
        )
    }
}


/// Where saved connections and their passwords are kept, for the connection form.
pub fn saved_where() -> &'static str {
    match (cfg!(target_os = "macos"), crate::secrets::available()) {
        (true, true) => "Saved on this Mac. Passwords go in your Keychain.",
        (true, false) => "Saved on this Mac. Passwords stay in a private file.",
        (false, true) => "Saved on this computer. Passwords go in your keyring.",
        (false, false) => "Saved on this computer. Passwords stay in a private file.",
    }
}

/// Shows `path` in the system's file manager.
pub fn reveal_file(path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    // xdg-open can't select a file, so it opens the folder holding it
    #[cfg(not(target_os = "macos"))]
    if let Some(dir) = path.parent() {
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}


pub fn group(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}


pub fn test_column_dialog(tab: u64, t: &TableTab, s: &Structure) -> Option<Dialog> {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let index = std::env::var("TABLEMUX_TEST_INDEX").ok();
    let v = std::env::var("TABLEMUX_TEST_COLUMN").ok();
    if (index.is_none() && v.is_none()) || DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    if let Some(cols) = index {
        let form = IndexDef { columns: cols.split(',').map(String::from).collect(), method: "btree".into(), ..Default::default() };
        return Some(index_dialog(tab, t, s, form));
    }
    let v = v?;
    let (orig, form) = if v == "+" {
        (None, ColumnDef { name: "loyalty_points".into(), data_type: "integer".into(), not_null: true, default: "0".into(), comment: String::new() })
    } else {
        let (name, ty) = v.split_once(':').unwrap_or((&v, ""));
        let r = (0..s.columns.rows.len()).find(|&r| column_def(&s.columns, r).name == name)?;
        let orig = column_def(&s.columns, r);
        let mut form = orig.clone();
        if !ty.is_empty() {
            form.data_type = ty.into();
        }
        (Some(orig), form)
    };
    Some(Dialog::Column { tab, schema: t.schema.clone(), table: t.name.clone(), orig, form, error: None, running: false })
}

pub fn index_dialog(tab: u64, t: &TableTab, s: &Structure, form: IndexDef) -> Dialog {
    let columns = (0..s.columns.rows.len()).map(|r| value_at(&s.columns, r, "column_name")).collect();
    Dialog::Index { tab, schema: t.schema.clone(), table: t.name.clone(), columns, form, error: None, running: false }
}

/// The value of column `name` in row `r`, or "" for NULL.
pub fn value_at(res: &QueryResult, r: usize, name: &str) -> String {
    res.columns.iter().position(|c| c == name).and_then(|i| res.rows[r].get(i).cloned().flatten()).unwrap_or_default()
}

/// The column editor's starting values for row `r` of the structure's column list.
pub fn column_def(res: &QueryResult, r: usize) -> ColumnDef {
    let get = |name: &str| value_at(res, r, name);
    ColumnDef {
        name: get("column_name"),
        data_type: get("data_type"),
        not_null: get("is_nullable") == "NO",
        default: get("column_default"),
        comment: get("comment"),
    }
}


impl QueryTab {
    pub fn byte_index(&self, ci: usize) -> usize {
        self.sql.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(self.sql.len())
    }
    pub fn current_statements(&self) -> Vec<String> {
        let (a, b) = (self.cursor.0.min(self.cursor.1), self.cursor.0.max(self.cursor.1));
        if a != b {
            let (s, e) = (self.byte_index(a), self.byte_index(b));
            return sql::all_statements(&self.sql[s..e]);
        }
        sql::statement_at(&self.sql, self.byte_index(a)).into_iter().collect()
    }
}

/// Opens, refreshes or closes the autocomplete list after the editor handled this frame's input.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ColumnInfo;

    pub fn tab() -> TableTab {
        let item = Item { schema: "public".into(), name: "notes".into(), kind: ItemKind::Table, oid: String::new(), args: String::new() };
        let mut t = TableTab::new(&item, TableView::Data, 1000);
        t.result.columns = vec!["id".into(), "body".into()];
        t.result.rows = vec![vec![Some("1".into()), Some("a".into())], vec![Some("2".into()), None]];
        t.meta.columns = vec![
            ColumnInfo { name: "id".into(), data_type: "integer".into(), primary: true, default: "nextval('x')".into(), ..Default::default() },
            ColumnInfo { name: "body".into(), data_type: "text".into(), ..Default::default() },
        ];
        t
    }

    #[test]
    pub fn builds_change_statements() {
        let mut t = tab();
        t.set_value(0, 1, Some("it's".into()));
        t.toggle_delete_rows(&[1]);
        t.add_row();
        t.set_value(2, 1, Some("new".into()));
        t.duplicate_row(0);
        let st = t.change_statements().unwrap();
        assert_eq!(
            st,
            vec![
                "UPDATE \"public\".\"notes\" SET \"body\" = 'it''s' WHERE \"id\" = '1'",
                "DELETE FROM \"public\".\"notes\" WHERE \"id\" = '2'",
                "INSERT INTO \"public\".\"notes\" (\"body\") VALUES ('new')",
                "INSERT INTO \"public\".\"notes\" (\"body\") VALUES ('it''s')",
            ]
        );
        // setting a value back to the original removes the change
        t.set_value(0, 1, Some("a".into()));
        assert!(!t.edits.contains_key(&(0, 1)));
    }

    #[test]
    pub fn bulk_changes_apply_to_every_selected_row() {
        let mut t = tab();
        t.result.rows.push(vec![Some("3".into()), Some("c".into())]);
        t.grid.select_one(0);
        t.grid.extend_to(2);
        let rows = t.grid.selected_rows(t.row_count());
        assert_eq!(rows, vec![0, 1, 2]);

        // a deleted row in the selection is left alone by edits
        t.toggle_delete_rows(&[1]);
        t.set_values(&rows, 1, Some("x".into()));
        assert_eq!(
            t.change_statements().unwrap(),
            vec![
                "UPDATE \"public\".\"notes\" SET \"body\" = 'x' WHERE \"id\" = '1'",
                "UPDATE \"public\".\"notes\" SET \"body\" = 'x' WHERE \"id\" = '3'",
                "DELETE FROM \"public\".\"notes\" WHERE \"id\" = '2'",
            ]
        );

        // deleting a partly deleted selection deletes all; again restores all
        t.toggle_delete_rows(&rows);
        assert_eq!(t.deleted.len(), 3);
        t.toggle_delete_rows(&rows);
        assert!(t.deleted.is_empty());
    }

    #[test]
    pub fn bulk_delete_removes_new_rows_and_duplicates_select_copies() {
        let mut t = tab();
        t.duplicate_rows(&[0, 1]);
        assert_eq!(t.new_rows.len(), 2);
        assert_eq!(t.grid.selected_rows(t.row_count()), vec![2, 3]);
        t.toggle_delete_rows(&[0, 2, 3]);
        assert!(t.new_rows.is_empty());
        assert!(t.deleted.contains(&0));
        assert!(t.grid.selected_rows(t.row_count()).is_empty());
    }

    #[test]
    pub fn typing_in_the_details_panel_keeps_its_fields() {
        let mut t = tab();
        t.details_rows = vec![0];
        t.details_buf = vec!["1".into(), "a".into()];
        assert!(t.type_in_details(&[0], 1, "a\nb".into()));
        assert_eq!(t.edits.get(&(0, 1)), Some(&Some("a\nb".into())));
        assert_eq!(t.details_rows, vec![0]);
        assert!(!t.type_in_details(&[0], 1, "a\nb".into()));
        // an edit made in the grid does refill the panel
        t.set_value(0, 1, Some("c".into()));
        assert!(t.details_rows.is_empty());
    }

    #[test]
    pub fn no_primary_key_refuses_updates() {
        let mut t = tab();
        for c in &mut t.meta.columns {
            c.primary = false;
        }
        t.set_value(0, 1, Some("x".into()));
        assert!(t.change_statements().is_err());
    }
}
