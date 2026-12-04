//! The window: connection list, connection form and the workspace.

use crate::activity::{self, ActivityTab};
use crate::complete::{self, Catalog};
use crate::db::{self, DataRequest, DbHandle, ForeignKey, Item, ItemKind, QueryResult, Req, Resp, Structure, TableMeta};
use crate::grid::{Cell, Grid, GridCol, GridEvent, GridState, Mark};
use crate::history::{self, History};
use crate::import;
use crate::model::{Connection, PasswordMode, Ssh, SslMode, Store, Tag};
use crate::update::{self, Updater};
use crate::sql::{self, ident, literal, qualified, ColumnDef, Filter, FilterOp, IndexDef};
use crate::theme::{
    self, alpha, button, chip, error_box, text_trunc, truncate, icon_button, icon_button_sized, icon_toggle, paint_icon, rgb, search_field,
    section_label, segmented, tag_color, text_on, Icon, Kind, Theme,
};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText,
    Sense, Stroke, TextEdit, Vec2,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

// ===================================================================== state

pub struct App {
    theme: Theme,
    store: Store,
    welcome: Welcome,
    ws: Option<Workspace>,
    shot: Option<PathBuf>,
    /// Testing aid: (table to open, SQL to run, view) once connected.
    test_open: Option<(String, String, String)>,
    idle_frames: u64,
    updater: Updater,
    /// Testing aid: keys still to press (TABLEMUX_TEST_KEYS), and when the last one was.
    test_keys: std::collections::VecDeque<String>,
    test_key_time: f64,
    frame: u64,
    shot_requested: bool,
}

#[derive(Default)]
struct Welcome {
    search: String,
    selected: Option<usize>,
    form: Option<ConnForm>,
    url: Option<(String, Option<String>)>,
    ask_password: Option<(Connection, String)>,
    confirm_delete: Option<usize>,
    error: Option<String>,
}

struct ConnForm {
    conn: Connection,
    #[allow(dead_code)]
    is_new: bool,
    test: TestState,
    show_bootstrap: bool,
    limit_text: String,
    /// False when saved passwords couldn't be read; saving then keeps them as they are.
    secrets_read: bool,
}

enum TestState {
    Idle,
    Running(Receiver<Result<String, String>>),
    Ok(String),
    Failed(String),
}

#[derive(PartialEq)]
enum Status {
    Connecting,
    Ready,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq)]
enum TableView {
    Data,
    Structure,
}

#[derive(Clone, Copy, PartialEq)]
enum SideMode {
    Items,
    History,
}

struct TableTab {
    schema: String,
    name: String,
    kind: ItemKind,
    view: TableView,
    loading: bool,
    error: Option<String>,
    result: QueryResult,
    meta: TableMeta,
    total: Option<i64>,
    estimated: bool,
    limit: u32,
    offset: u64,
    sort: Option<(String, bool)>,
    filters: Vec<Filter>,
    filters_or: bool,
    show_filters: bool,
    applied_where: String,
    edits: HashMap<(usize, usize), Option<String>>,
    deleted: BTreeSet<usize>,
    new_rows: Vec<Vec<Cell>>,
    grid: GridState,
    structure: Option<Structure>,
    structure_loading: bool,
    structure_error: Option<String>,
    elapsed_ms: u128,
    committing: bool,
    paging_open: bool,
    paging_text: (String, String),
    /// Rows the details panel buffer was filled from.
    details_rows: Vec<usize>,
    details_buf: Vec<String>,
    /// Select the first row once data arrives (after following a foreign key).
    select_first: bool,
    /// Rows and bytes written while a CSV export of the whole table runs.
    export: Option<(u64, u64)>,
    /// Rows sent, bytes read and the file's size while a CSV import runs.
    import: Option<(u64, u64, u64)>,
    /// The import form, kept while it runs so a failure can reopen it.
    import_form: Option<Box<import::Form>>,
}

struct QueryTab {
    title: String,
    sql: String,
    cursor: (usize, usize),
    results: Vec<QueryResult>,
    active_result: usize,
    error: Option<String>,
    running: bool,
    grid: GridState,
    loading_def: bool,
    /// The open autocomplete list.
    ac: Option<Autocomplete>,
    /// Testing aid: focus the editor and open the list as if Ctrl+Space was pressed.
    test_force: bool,
    /// The last plan from Explain, and whether the results panel shows it.
    plan: Option<crate::plan::Plan>,
    show_plan: bool,
}

struct Autocomplete {
    comp: complete::Completion,
    sel: usize,
    /// Where the list was drawn last frame, so clicking it doesn't close it.
    rect: egui::Rect,
    /// Scroll the selected row into view (after ↑/↓).
    scroll: bool,
}

enum TabKind {
    Table(Box<TableTab>),
    Query(Box<QueryTab>),
    Activity(Box<ActivityTab>),
}

struct Tab {
    id: u64,
    kind: TabKind,
}

impl Tab {
    fn title(&self) -> String {
        match &self.kind {
            TabKind::Table(t) => t.name.clone(),
            TabKind::Query(q) => q.title.clone(),
            TabKind::Activity(_) => "Server activity".into(),
        }
    }
}

enum Dialog {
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

struct LogLine {
    sql: String,
    ms: u128,
    ok: bool,
}

struct Workspace {
    conn: Connection,
    db: DbHandle,
    status: Status,
    version: String,
    schemas: Vec<String>,
    schema: String,
    items: Vec<Item>,
    items_loading: bool,
    items_error: Option<String>,
    search: String,
    collapsed: HashSet<&'static str>,
    side_mode: SideMode,
    tabs: Vec<Tab>,
    active: Option<usize>,
    next_id: u64,
    log: Vec<LogLine>,
    /// Queries run on this connection, saved across restarts.
    history: History,
    history_search: String,
    show_console: bool,
    show_left: bool,
    show_right: bool,
    dialog: Option<Dialog>,
    toast: Option<(String, bool, f64)>,
    /// A file the toast offers to show in Finder.
    toast_file: Option<PathBuf>,
    details_search: String,
    leave: bool,
    /// Names for the SQL editor's autocomplete.
    catalog: Catalog,
}

enum Act {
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

// ===================================================================== app

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<PathBuf>) -> App {
        let dark = match std::env::var("TABLEMUX_THEME").as_deref() {
            Ok("light") => false,
            Ok("dark") => true,
            _ => crate::model::load_dark_pref(),
        };
        let theme = if dark { Theme::dark() } else { Theme::light() };
        theme::install(&cc.egui_ctx, &theme);
        // Testing aid: TABLEMUX_TEST_URL connects straight away (used to check the workspace).
        let mut ws = None;
        let mut test_open = None;
        if let Ok(url) = std::env::var("TABLEMUX_TEST_URL") {
            if let Ok(mut c) = Connection::from_url(&url) {
                c.tag = Tag::Local;
                c.color = [0xDA, 0xEB, 0xC2];
                c.name = "Shop (local)".into();
                // a fixed id keeps query history between test runs, only in a test settings folder
                c.id = if std::env::var_os("TABLEMUX_CONFIG_DIR").is_some() { "test-url".into() } else { String::new() };
                // TABLEMUX_TEST_SSH='{"host":"127.0.0.1","port":2222,...}' goes through an SSH tunnel
                if let Some(ssh) = std::env::var("TABLEMUX_TEST_SSH").ok().and_then(|j| serde_json::from_str::<Ssh>(&j).ok()) {
                    c.ssh = Ssh { enabled: true, ..ssh };
                }
                let mut w = Workspace::new(c, &cc.egui_ctx);
                // TABLEMUX_TEST_HISTORY=1 shows the History panel; other text searches it,
                // and "clear" opens the Clear history dialog
                // TABLEMUX_TEST_ACTIVITY=1 opens Server activity; "all" also lists idle
                // sessions, "kill" asks to kill a blocking one
                if let Ok(v) = std::env::var("TABLEMUX_TEST_ACTIVITY") {
                    let mut t = ActivityTab::new(w.conn.clone(), &cc.egui_ctx);
                    if v == "all" || v == "kill" {
                        t.show = activity::Show::All;
                    }
                    w.tabs.push(Tab { id: w.next_id, kind: TabKind::Activity(Box::new(t)) });
                    w.next_id += 1;
                    w.active = Some(w.tabs.len() - 1);
                }
                if let Ok(v) = std::env::var("TABLEMUX_TEST_HISTORY") {
                    w.side_mode = SideMode::History;
                    match v.as_str() {
                        "1" => {}
                        "clear" => w.dialog = Some(Dialog::ClearHistory),
                        _ => w.history_search = v,
                    }
                }
                ws = Some(w);
                test_open = Some((
                    std::env::var("TABLEMUX_TEST_OPEN").unwrap_or_default(),
                    std::env::var("TABLEMUX_TEST_SQL").unwrap_or_default(),
                    std::env::var("TABLEMUX_TEST_VIEW").unwrap_or_default(),
                ));
            }
        }
        let mut welcome = Welcome::default();
        if let Ok(v) = std::env::var("TABLEMUX_TEST_FORM") {
            open_new_form(&mut welcome);
            // TABLEMUX_TEST_FORM=ssh opens the form with the SSH section filled in
            if let (Some(f), "ssh") = (&mut welcome.form, v.as_str()) {
                f.conn.ssh = Ssh { enabled: true, host: "bastion.example.com".into(), user: "deploy".into(), key_file: "~/.ssh/id_ed25519".into(), ..Default::default() };
            }
            if let (Some(f), "ssl") = (&mut welcome.form, v.as_str()) {
                f.conn.ssl_mode = SslMode::VerifyFull;
                f.conn.ssl_root_cert = "~/certs/global-bundle.pem".into();
            }
        }
        App { theme, store: Store::load(), welcome, ws, shot, test_open, frame: 0, shot_requested: false, idle_frames: 0, updater: Updater::new(&cc.egui_ctx),
            test_keys: std::env::var("TABLEMUX_TEST_KEYS").map(|v| v.split(',').map(String::from).collect()).unwrap_or_default(),
            test_key_time: 0.0,
        }
    }

    fn connect(&mut self, ctx: &egui::Context, mut conn: Connection) {
        // A failed read shows up as a login error, which says what to fix.
        let _ = conn.fill_secrets();
        if conn.password_mode == PasswordMode::AskEveryTime && conn.password.is_empty() {
            self.welcome.ask_password = Some((conn, String::new()));
            return;
        }
        self.ws = Some(Workspace::new(conn, ctx));
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else { return };
        ctx.request_repaint();
        // wait for connecting and loading to finish (up to 20 s) so slow setups such
        // as SSH tunnels are captured in their final state
        let busy = self.ws.as_ref().is_some_and(|w| w.status == Status::Connecting || w.db.pending > 0) || self.updater.busy() || !self.test_keys.is_empty();
        // ...and then 40 quiet frames, so dialogs opened by the last response finish fading in
        self.idle_frames = if busy { 0 } else { self.idle_frames + 1 };
        let secs = ctx.input(|i| i.time);
        if !self.shot_requested && self.frame >= 120 && (self.idle_frames >= 40 || secs >= 20.0) {
            self.shot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        let image = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = image {
            if let Err(e) = save_png(&path, &img) {
                eprintln!("could not save screenshot: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if secs > 40.0 {
            eprintln!("screenshot never arrived");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn save_png(path: &std::path::Path, img: &egui::ColorImage) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.size[0] as u32, img.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    let bytes: Vec<u8> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
    w.write_image_data(&bytes).map_err(|e| e.to_string())?;
    Ok(())
}

impl eframe::App for App {
    /// Testing aid: TABLEMUX_TEST_KEYS="ArrowDown,Tab,text:x" presses keys (or types text)
    /// one every 0.3 s, starting 2 s after the workspace is ready.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        let ready = self.ws.as_ref().is_some_and(|w| w.status == Status::Ready && !w.catalog.relations.is_empty());
        let now = raw.time.unwrap_or(0.0);
        if self.test_keys.is_empty() || !ready {
            self.test_key_time = now;
            return;
        }
        if now - self.test_key_time < if self.test_key_time == 0.0 { 2.0 } else { 0.3 } {
            return;
        }
        self.test_key_time = now;
        let Some(k) = self.test_keys.pop_front() else { return };
        if let Some(t) = k.strip_prefix("text:") {
            raw.events.push(egui::Event::Text(t.to_string()));
        } else if let Some(key) = Key::from_name(&k) {
            let ev = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            raw.events.push(ev(true));
            raw.events.push(ev(false));
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame += 1;
        self.screenshot(ctx);
        self.updater.poll(ctx);
        if self.updater.relaunch() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let theme = &self.theme;
        if let Some(ws) = &mut self.ws {
            ws.poll(ctx);
            if let Some((table, sql_text, view)) = &self.test_open {
                if let Some(item) = ws.items.iter().find(|i| &i.name == table).cloned() {
                    let v = if view == "structure" { TableView::Structure } else { TableView::Data };
                    ws.open_item(item, true, v);
                    if !sql_text.is_empty() {
                        let id = ws.new_query(sql_text.clone());
                        ws.apply(ctx, vec![test_run(id, sql_text)]);
                    }
                    self.test_open = None;
                } else if table.is_empty() && ws.status == Status::Ready && !sql_text.is_empty() {
                    let id = ws.new_query(sql_text.clone());
                    ws.apply(ctx, vec![test_run(id, sql_text)]);
                    self.test_open = None;
                }
            }
            ws.shortcuts(ctx);
            ws.draw(ctx, theme);
            if ws.leave {
                self.ws = None;
            }
        } else {
            draw_welcome(ctx, theme, &mut self.store, &mut self.welcome, &mut self.updater);
            if let Some(conn) = take_connect_request(&mut self.welcome) {
                self.connect(ctx, conn);
            }
        }
        if THEME_TOGGLE.with(|t| t.replace(false)) {
            self.theme = if self.theme.dark { Theme::light() } else { Theme::dark() };
            theme::apply_style(ctx, &self.theme);
            crate::model::save_dark_pref(self.theme.dark);
            ctx.request_repaint();
        }
    }
}

// ===================================================================== welcome

thread_local! {
    static CONNECT_REQUEST: std::cell::RefCell<Option<Connection>> = const { std::cell::RefCell::new(None) };
}

thread_local! {
    static THEME_TOGGLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Where an export of `name` goes: Downloads (TABLEMUX_TEST_EXPORT_DIR when testing),
/// named after the table and the time, never over an existing file.
fn export_path(name: &str) -> Result<PathBuf, String> {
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
fn shown_path(p: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|h| p.strip_prefix(h).ok().map(|r| r.to_path_buf())) {
        Some(rel) => format!("~/{}", rel.display()),
        None => p.display().to_string(),
    }
}

/// Testing aid: runs TABLEMUX_TEST_SQL, or explains its first statement when
/// TABLEMUX_TEST_EXPLAIN is "plan" or "analyze".
fn test_run(tab: u64, sql_text: &str) -> Act {
    match std::env::var("TABLEMUX_TEST_EXPLAIN").as_deref() {
        Ok("plan") => Act::Explain { tab, analyze: false },
        Ok("analyze") => Act::Explain { tab, analyze: true },
        _ => Act::Run { tab, statements: sql::all_statements(sql_text) },
    }
}

fn request_theme_toggle() {
    THEME_TOGGLE.with(|t| t.set(true));
}

fn request_connect(c: Connection) {
    CONNECT_REQUEST.with(|r| *r.borrow_mut() = Some(c));
}

fn take_connect_request(_w: &mut Welcome) -> Option<Connection> {
    CONNECT_REQUEST.with(|r| r.borrow_mut().take())
}

fn badge(ui: &egui::Ui, rect: egui::Rect, color: [u8; 3], theme: &Theme) {
    let p = ui.painter();
    let bg = rgb(color);
    p.rect_filled(rect, CornerRadius::same(10), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0_f32, if theme.dark { alpha(Color32::WHITE, 22) } else { Color32::from_black_alpha(22) }),
        egui::StrokeKind::Inside,
    );
    p.text(rect.center(), Align2::CENTER_CENTER, "Pg", egui::FontId::monospace(rect.height() * 0.36), text_on(bg));
}

fn modal(id: &str, theme: &Theme) -> egui::Modal {
    egui::Modal::new(egui::Id::new(id))
        .backdrop_color(Color32::from_black_alpha(if theme.dark { 150 } else { 70 }))
        .frame(
            Frame::new()
                .fill(theme.elevated)
                .stroke(Stroke::new(1.0_f32, theme.grid_line))
                .corner_radius(14)
                .inner_margin(Margin::same(24))
                .shadow(egui::Shadow { offset: [0, 24], blur: 60, spread: 0, color: Color32::from_black_alpha(if theme.dark { 160 } else { 60 }) }),
        )
}

fn modal_title(ui: &mut egui::Ui, theme: &Theme, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(17.0).strong().color(theme.text));
    if !subtitle.is_empty() {
        ui.add_space(2.0);
        ui.label(RichText::new(subtitle).size(12.5).color(theme.muted));
    }
    ui.add_space(14.0);
}

fn draw_welcome(ctx: &egui::Context, theme: &Theme, store: &mut Store, w: &mut Welcome, up: &mut Updater) {
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme.window_bg).inner_margin(Margin { left: 48, right: 48, top: 32, bottom: 24 }))
        .show(ctx, |ui| {
            // header: app mark and title on the left, actions on the right
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    crate::icon::wordmark(ui, 30.0, theme.text);
                    ui.add_space(8.0);
                    let n = store.connections.len();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let servers = if n == 1 { "1 saved PostgreSQL server".to_string() } else { format!("{n} saved PostgreSQL servers") };
                        ui.label(RichText::new(format!("{servers}  ·  Version {}  ·", update::current_version())).size(12.0).color(theme.faint));
                        let check = ui.add_enabled(!up.busy(), egui::Link::new(RichText::new("Check for updates").size(12.0).color(theme.accent)));
                        if check.clicked() {
                            up.check(ui.ctx(), true);
                        }
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if button(ui, theme, Kind::Primary, Some(Icon::Plus), "New Connection", Some("⌘N")).clicked() {
                        open_new_form(w);
                    }
                    if button(ui, theme, Kind::Secondary, Some(Icon::Link), "Import from URL", None).clicked() {
                        w.url = Some((String::new(), None));
                    }
                    if icon_button(ui, theme, if theme.dark { Icon::Sun } else { Icon::Moon }, "Switch light / dark").clicked() {
                        request_theme_toggle();
                    }
                });
            });
            ui.add_space(22.0);
            draw_update_banner(ui, theme, up);
            if !store.connections.is_empty() {
                ui.horizontal(|ui| {
                    search_field(ui, theme, &mut w.search, "Search connections", 320.0);
                    ui.add_space(8.0);
                    ui.label(RichText::new("Double-click a server or press Return to connect").size(12.0).color(theme.faint));
                });
                ui.add_space(14.0);
            }
            if let Some(e) = w.error.clone() {
                error_box(ui, theme, &e);
                if ui.small_button("Dismiss").clicked() {
                    w.error = None;
                }
                ui.add_space(10.0);
            }
            let needle = w.search.to_lowercase();
            let shown: Vec<usize> = (0..store.connections.len())
                .filter(|&i| {
                    let c = &store.connections[i];
                    needle.is_empty()
                        || c.display_name().to_lowercase().contains(&needle)
                        || c.host.to_lowercase().contains(&needle)
                        || (c.ssh.enabled && c.ssh.host.to_lowercase().contains(&needle))
                        || c.database.to_lowercase().contains(&needle)
                })
                .collect();
            if store.connections.is_empty() {
                ui.add_space(90.0);
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(72.0, 72.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 36.0, theme.accent_soft);
                    paint_icon(ui.painter(), egui::Rect::from_center_size(r.center(), Vec2::splat(30.0)), Icon::Database, theme.accent);
                    ui.add_space(18.0);
                    ui.label(RichText::new("No connections yet").size(18.0).strong().color(theme.text));
                    ui.add_space(6.0);
                    ui.label(RichText::new("Add your first PostgreSQL server to start exploring.").color(theme.muted));
                    ui.add_space(18.0);
                    ui.scope(|ui| {
                        ui.set_max_width(170.0);
                        if button(ui, theme, Kind::Primary, Some(Icon::Plus), "New Connection", None).clicked() {
                            open_new_form(w);
                        }
                    });
                });
            } else if shown.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Nothing matches your search").color(theme.muted));
                });
            }
            let mut edit: Option<usize> = None;
            let mut duplicate: Option<usize> = None;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for &i in &shown {
                    let c = &store.connections[i];
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 66.0), Sense::click());
                    let selected = w.selected == Some(i);
                    // The row counts as hovered whenever the pointer is anywhere on it, also over its
                    // own buttons, and while its "⋯" menu is open, so the highlight doesn't flicker.
                    let popup_id = ui.make_persistent_id(("conn_more", &c.id));
                    let menu_open = ui.memory(|m| m.is_popup_open(popup_id));
                    let row_hovered = menu_open || ui.rect_contains_pointer(rect);
                    let p = ui.painter();
                    if selected {
                        p.rect_filled(rect, CornerRadius::same(12), theme.accent_soft);
                        p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0_f32, alpha(theme.accent, 110)), egui::StrokeKind::Inside);
                    } else if row_hovered {
                        p.rect_filled(rect, CornerRadius::same(12), theme.hover);
                    }
                    let b = egui::Rect::from_min_size(rect.min + egui::vec2(14.0, 13.0), egui::vec2(40.0, 40.0));
                    badge(ui, b, c.color, theme);
                    let tx = b.right() + 14.0;
                    // keep clear of the "Connect ›" area on the right
                    let text_right = rect.right() - 170.0;
                    let tag_room = if c.tag == Tag::None { 0.0 } else { 110.0 };
                    let name = text_trunc(
                        p,
                        egui::pos2(tx, rect.top() + 14.0),
                        Align2::LEFT_TOP,
                        c.display_name(),
                        egui::FontId::proportional(14.5),
                        theme.text,
                        text_right - tx - tag_room,
                    );
                    if c.tag != Tag::None {
                        let tc = tag_color(c.tag);
                        chip(p, egui::pos2(name.right() + 10.0, name.center().y), &c.tag.label().to_uppercase(), tc, alpha(tc, 34), 9.5);
                    }
                    text_trunc(
                        p,
                        egui::pos2(tx, rect.top() + 36.0),
                        Align2::LEFT_TOP,
                        format!(
                            "{}@{}:{}  ·  {}",
                            if c.user.is_empty() { "postgres" } else { &c.user },
                            c.host,
                            c.port,
                            c.database_or_default()
                        ) + &if c.ssh.enabled { format!("  ·  via {}", c.ssh.host.trim()) } else { String::new() },
                        egui::FontId::monospace(11.5),
                        theme.muted,
                        text_right - tx,
                    );
                    // Connect button and a menu button, always visible on the right
                    let mut menu_choice: Option<ConnMenu> = None;
                    let controls = egui::Rect::from_min_max(egui::pos2(rect.right() - 160.0, rect.top()), egui::pos2(rect.right() - 12.0, rect.bottom()));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(controls).layout(Layout::right_to_left(Align::Center)), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let more = icon_button_sized(ui, theme, Icon::More, "More actions", 30.0, false);
                        if more.clicked() {
                            ui.memory_mut(|m| m.toggle_popup(popup_id));
                        }
                        egui::popup::popup_below_widget(ui, popup_id, &more, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                            menu_choice = conn_menu(ui, theme);
                        });
                        let kind = if row_hovered || selected { Kind::Primary } else { Kind::Secondary };
                        if button(ui, theme, kind, None, "Connect", None).clicked() {
                            menu_choice = Some(ConnMenu::Connect);
                        }
                    });
                    ui.add_space(4.0);
                    if resp.clicked() {
                        w.selected = Some(i);
                    }
                    if resp.double_clicked() {
                        menu_choice = Some(ConnMenu::Connect);
                    }
                    resp.context_menu(|ui| {
                        if let Some(m) = conn_menu(ui, theme) {
                            menu_choice = Some(m);
                        }
                    });
                    match menu_choice {
                        Some(ConnMenu::Connect) => request_connect(c.clone()),
                        Some(ConnMenu::Edit) => edit = Some(i),
                        Some(ConnMenu::Duplicate) => duplicate = Some(i),
                        Some(ConnMenu::Delete) => w.confirm_delete = Some(i),
                        None => {}
                    }
                }
            });
            if let Some(i) = edit {
                let c = store.connections[i].clone();
                let mut c = c;
                let read = c.fill_secrets();
                w.form = Some(ConnForm {
                    limit_text: limit_text(&c),
                    conn: c,
                    is_new: false,
                    test: read.clone().err().map(TestState::Failed).unwrap_or(TestState::Idle),
                    show_bootstrap: false,
                    secrets_read: read.is_ok(),
                });
            }
            if let Some(i) = duplicate {
                if let Err(e) = store.duplicate(i) {
                    w.error = Some(e);
                }
            }
        });

    // keyboard on the list
    if w.form.is_none() && w.url.is_none() && w.ask_password.is_none() && ctx.memory(|m| m.focused().is_none()) {
        let n = store.connections.len();
        ctx.input(|i| {
            if n > 0 && i.key_pressed(Key::ArrowDown) {
                w.selected = Some(w.selected.map(|s| (s + 1).min(n - 1)).unwrap_or(0));
            }
            if n > 0 && i.key_pressed(Key::ArrowUp) {
                w.selected = Some(w.selected.map(|s| s.saturating_sub(1)).unwrap_or(0));
            }
            if i.key_pressed(Key::Enter) {
                if let Some(c) = w.selected.and_then(|s| store.connections.get(s)) {
                    request_connect(c.clone());
                }
            }
        });
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::N))) {
            open_new_form(w);
        }
    }

    draw_form(ctx, theme, store, w);
    draw_url_import(ctx, theme, w);
    draw_password_prompt(ctx, theme, w);
    if let Some(i) = w.confirm_delete {
        let name = store.connections.get(i).map(|c| c.display_name()).unwrap_or_default();
        let mut close = false;
        modal("confirm_delete", theme).show(ctx, |ui| {
            ui.set_width(380.0);
            modal_title(ui, theme, "Delete connection?", &format!("\"{name}\" will be removed from your list. The database itself is not touched."));
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, theme, Kind::Danger, None, "Delete", None).clicked() {
                        if let Err(e) = store.remove(i) {
                            w.error = Some(e);
                        }
                        w.selected = None;
                        close = true;
                    }
                    if button(ui, theme, Kind::Secondary, None, "Cancel", None).clicked() {
                        close = true;
                    }
                });
            });
        });
        if close {
            w.confirm_delete = None;
        }
    }
}

#[derive(Clone, Copy)]
enum ConnMenu {
    Connect,
    Edit,
    Duplicate,
    Delete,
}

/// The actions for one saved connection (right-click menu and the "⋯" button).
/// What the updater is doing, above the connection list. Nothing while idle.
fn draw_update_banner(ui: &mut egui::Ui, theme: &Theme, up: &mut Updater) {
    use update::State;
    let current = update::current_version();
    let (title, detail, failed) = match &up.state {
        State::Idle => return,
        State::Checking { manual: false } => return,
        State::Checking { manual: true } => ("Checking for updates…".to_string(), String::new(), false),
        State::UpToDate => (format!("TableMux {current} is up to date"), String::new(), false),
        State::Available(r) if update::CAN_INSTALL => (format!("TableMux {} is available", r.version), format!("You have {current}. Installing takes a few seconds and restarts TableMux."), false),
        State::Available(r) => (format!("TableMux {} is available", r.version), format!("You have {current}. Download it and replace your copy of TableMux."), false),
        State::Downloading { release, .. } => (format!("Downloading TableMux {}…", release.version), String::new(), false),
        State::Verifying(r) => (format!("Installing TableMux {}…", r.version), "Checking the developer signature".into(), false),
        State::Installed(_) => ("Restarting…".to_string(), String::new(), false),
        State::Failed { message, .. } => ("The update didn't work".to_string(), message.clone(), true),
    };
    let edge = if failed { theme.error } else { theme.accent };
    let mut dismiss = false;
    Frame::new()
        .fill(alpha(edge, 22))
        .stroke(Stroke::new(1.0_f32, alpha(edge, 110)))
        .corner_radius(12)
        .inner_margin(Margin { left: 16, right: 14, top: 12, bottom: 12 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // The row is as tall as its tallest part was last frame (the icon at least), so the
            // icon, the text and the buttons all center on the same line.
            let h_id = ui.id().with("update-banner-h");
            let last_text_h = ui.data(|d| d.get_temp::<f32>(h_id)).unwrap_or(30.0);
            let h = last_text_h.max(30.0);
            // A column of text starts at the top of the row, so a short one is moved down.
            let pad = ((h - last_text_h) / 2.0).max(0.0);
            let row = ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), h), Layout::left_to_right(Align::Center), |ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 15.0, alpha(edge, 40));
                paint_icon(ui.painter(), r.shrink(8.0), if failed { Icon::Close } else { Icon::Refresh }, edge);
                ui.add_space(6.0);
                // leave room for the buttons on the right; long messages wrap
                let text_w = (ui.available_width() - 560.0).max(260.0);
                let text_h = ui.vertical(|ui| {
                    ui.set_max_width(text_w);
                    ui.add_space(pad);
                    ui.label(RichText::new(&title).size(13.5).strong().color(theme.text));
                    if !detail.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&detail).size(12.0).color(theme.muted)).wrap());
                    }
                    if let State::Downloading { release, done } = &up.state {
                        let got = done.load(std::sync::atomic::Ordering::Relaxed);
                        let frac = if release.zip_size > 0 { (got as f32 / release.zip_size as f32).min(1.0) } else { 0.0 };
                        ui.add_space(4.0);
                        ui.add(egui::ProgressBar::new(frac).desired_width(260.0).desired_height(6.0).fill(theme.accent));
                    }
                })
                .response
                .rect
                .height()
                    - pad;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let page = match &up.state {
                        State::Available(r) => Some(r.page.clone()),
                        State::Failed { release: Some(r), .. } => Some(r.page.clone()),
                        _ => None,
                    };
                    match &up.state {
                        State::Available(_) if update::CAN_INSTALL => {
                            if button(ui, theme, Kind::Primary, None, "Install and restart", None).clicked() {
                                up.install(ui.ctx());
                            }
                        }
                        State::Available(r) => {
                            if button(ui, theme, Kind::Primary, None, "Download", None).clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(&r.page));
                            }
                        }
                        State::UpToDate | State::Failed { .. } => {
                            if icon_button(ui, theme, Icon::Close, "Dismiss").clicked() {
                                dismiss = true;
                            }
                            if matches!(up.state, State::Failed { release: Some(_), .. }) && button(ui, theme, Kind::Secondary, None, "Try again", None).clicked() {
                                up.install(ui.ctx());
                            }
                        }
                        _ => {}
                    }
                    // without the installer, Download already opens the release page
                    let page = page.filter(|_| update::CAN_INSTALL || !matches!(up.state, State::Available(_)));
                    if let Some(p) = page.filter(|p| !p.is_empty()) {
                        let label = if failed { "Download from GitHub" } else { "What's new" };
                        if button(ui, theme, Kind::Ghost, None, label, None).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(p));
                        }
                    }
                    if matches!(up.state, State::UpToDate | State::Available(_) | State::Failed { .. }) {
                        let mut auto = up.auto;
                        if ui.checkbox(&mut auto, RichText::new("Check every day").size(12.0).color(theme.muted)).changed() {
                            up.set_auto(auto);
                        }
                    }
                });
                text_h
            });
            let text_h = row.inner;
            if (text_h - last_text_h).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(h_id, text_h));
                ui.ctx().request_repaint();
            }
        });
    ui.add_space(14.0);
    if dismiss {
        up.state = State::Idle;
    }
}

fn conn_menu(ui: &mut egui::Ui, theme: &Theme) -> Option<ConnMenu> {
    ui.set_min_width(170.0);
    let mut choice = None;
    if ui.button("Connect").clicked() {
        choice = Some(ConnMenu::Connect);
    }
    if ui.button("Edit…").clicked() {
        choice = Some(ConnMenu::Edit);
    }
    if ui.button("Duplicate").clicked() {
        choice = Some(ConnMenu::Duplicate);
    }
    ui.separator();
    if ui.button(RichText::new("Delete…").color(theme.error)).clicked() {
        choice = Some(ConnMenu::Delete);
    }
    if choice.is_some() {
        ui.close_menu();
    }
    choice
}

fn limit_text(c: &Connection) -> String {
    if c.limit_rows == 0 { String::new() } else { c.limit_rows.to_string() }
}

fn open_new_form(w: &mut Welcome) {
    let c = Connection::default();
    w.form = Some(ConnForm { limit_text: String::new(), conn: c, is_new: true, test: TestState::Idle, show_bootstrap: false, secrets_read: true });
}

fn form_row(ui: &mut egui::Ui, theme: &Theme, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(118.0, 30.0), Sense::hover());
        ui.painter().text(
            egui::pos2(r.right() - 12.0, r.center().y),
            Align2::RIGHT_CENTER,
            label,
            egui::FontId::proportional(12.5),
            theme.muted,
        );
        add(ui);
    });
    ui.add_space(4.0);
}

fn field<'a>(text: &'a mut String, hint: &str, width: f32) -> TextEdit<'a> {
    let hint = hint.to_string();
    TextEdit::singleline(text).hint_text(hint).desired_width(width).margin(egui::vec2(9.0, 6.0))
}

fn draw_form(ctx: &egui::Context, theme: &Theme, store: &mut Store, w: &mut Welcome) {
    let Some(form) = &mut w.form else { return };
    if let TestState::Running(rx) = &form.test {
        if let Ok(r) = rx.try_recv() {
            form.test = match r {
                Ok(v) => TestState::Ok(format!("Connected — PostgreSQL {v}")),
                Err(e) => TestState::Failed(e),
            };
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    let mut close = false;
    let mut save = false;
    let mut connect = false;
    modal("conn_form", theme).show(ctx, |ui| {
        ui.set_width(560.0);
        ui.horizontal(|ui| {
            let (b, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), Sense::hover());
            badge(ui, b, form.conn.color, theme);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(if form.is_new { "New PostgreSQL connection" } else { "Edit connection" }).size(17.0).strong().color(theme.text));
                ui.label(RichText::new(saved_where()).size(12.0).color(theme.muted));
            });
        });
        ui.add_space(18.0);
        // The fields scroll in short windows so the buttons stay on screen.
        let max_h = (ctx.screen_rect().height() - 230.0).max(160.0);
        egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
            let c = &mut form.conn;
            let fw = 400.0;
            ui.label(section_label("General", theme));
            ui.add_space(6.0);
            form_row(ui, theme, "Name", |ui| {
                ui.add(field(&mut c.name, "My database", fw));
            });
            form_row(ui, theme, "Color", |ui| {
                for col in theme::STATUS_COLORS {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), Sense::click());
                    let center = rect.center();
                    if c.color == col {
                        ui.painter().circle_stroke(center, 11.5, Stroke::new(2.0_f32, theme.accent));
                    }
                    ui.painter().circle_filled(center, 8.5, rgb(col));
                    ui.painter().circle_stroke(center, 8.5, Stroke::new(1.0_f32, if theme.dark { alpha(Color32::WHITE, 30) } else { Color32::from_black_alpha(30) }));
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        c.color = col;
                    }
                }
                ui.add_space(10.0);
                egui::ComboBox::from_id_salt("tag")
                    .selected_text(RichText::new(c.tag.label()).color(tag_color(c.tag)))
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        for t in Tag::ALL {
                            ui.selectable_value(&mut c.tag, t, RichText::new(t.label()).color(tag_color(t)));
                        }
                    });
            });
            ui.add_space(8.0);
            ui.label(section_label("Server", theme));
            ui.add_space(6.0);
            form_row(ui, theme, "Host / Socket", |ui| {
                ui.add(field(&mut c.host, "127.0.0.1", fw - 98.0 - ui.spacing().item_spacing.x));
                let mut port = c.port.to_string();
                if ui.add(field(&mut port, "5432", 90.0)).on_hover_text("Port").changed() {
                    c.port = port.trim().parse().unwrap_or(if port.trim().is_empty() { 5432 } else { c.port });
                }
            });
            form_row(ui, theme, "User", |ui| {
                ui.add(field(&mut c.user, "postgres", fw));
            });
            form_row(ui, theme, "Password", |ui| {
                let enabled = c.password_mode == PasswordMode::Store;
                ui.add_enabled(enabled, field(&mut c.password, "Password", fw - 160.0).password(true));
                egui::ComboBox::from_id_salt("pwmode").selected_text(c.password_mode.label()).width(150.0).show_ui(ui, |ui| {
                    for m in [PasswordMode::Store, PasswordMode::AskEveryTime, PasswordMode::NoPassword] {
                        ui.selectable_value(&mut c.password_mode, m, m.label());
                    }
                });
            });
            form_row(ui, theme, "Database", |ui| {
                ui.add(field(&mut c.database, "postgres", fw));
            });
            if c.ssh.enabled {
                draw_ssh_fields(ui, theme, &mut c.ssh, fw);
            }
            ui.add_space(8.0);
            ui.label(section_label("Options", theme));
            ui.add_space(6.0);
            form_row(ui, theme, "SSL", |ui| {
                segmented(
                    ui,
                    theme,
                    &mut c.ssl_mode,
                    &[
                        (SslMode::Disable, "Off"),
                        (SslMode::Prefer, "Preferred"),
                        (SslMode::Require, "Required"),
                        (SslMode::VerifyCa, "Verify CA"),
                        (SslMode::VerifyFull, "Verify full"),
                    ],
                );
            });
            if c.ssl_mode.verifies() {
                form_row(ui, theme, "Root certificate", |ui| {
                    ui.add(field(&mut c.ssl_root_cert, if cfg!(target_os = "macos") { "The Mac's trusted certificates" } else { "The system's trusted certificates" }, fw));
                });
                ui.horizontal(|ui| {
                    ui.add_space(118.0 + ui.spacing().item_spacing.x);
                    ui.label(
                        RichText::new(if c.ssl_mode == SslMode::VerifyFull {
                            "Checks the certificate is signed by this CA and lists the host name."
                        } else {
                            "Checks the certificate is signed by this CA. A path like ~/certs/ca.pem."
                        })
                        .size(12.0)
                        .color(theme.muted),
                    );
                });
                ui.add_space(4.0);
            }
            form_row(ui, theme, "Rows per page", |ui| {
                if ui.add(field(&mut form.limit_text, &crate::model::DEFAULT_ROW_LIMIT.to_string(), 90.0)).changed() {
                    c.limit_rows = form.limit_text.trim().parse().unwrap_or(0);
                }
                ui.add_space(8.0);
                ui.checkbox(&mut c.show_system_schemas, RichText::new("Show system schemas").color(theme.muted));
            });
            form_row(ui, theme, "Startup SQL", |ui| {
                if ui
                    .link(RichText::new(if form.show_bootstrap { "Hide" } else { "Add commands to run after connecting…" }).color(theme.accent))
                    .clicked()
                {
                    form.show_bootstrap = !form.show_bootstrap;
                }
            });
            if form.show_bootstrap {
                ui.horizontal(|ui| {
                    ui.add_space(118.0);
                    ui.add(
                        TextEdit::multiline(&mut c.startup_commands)
                            .code_editor()
                            .desired_rows(3)
                            .desired_width(fw)
                            .margin(egui::vec2(9.0, 6.0))
                            .hint_text("SET search_path TO public;"),
                    );
                });
            }
        });
        ui.add_space(10.0);
        let status = match &form.test {
            TestState::Idle => None,
            TestState::Running(_) => Some((theme.muted, "Testing connection…".to_string(), true)),
            TestState::Ok(m) => Some((theme.success, m.clone(), false)),
            TestState::Failed(e) => Some((theme.error, e.clone(), false)),
        };
        if let Some((color, text, spin)) = status {
            Frame::new()
                .fill(alpha(color, 22))
                .stroke(Stroke::new(1.0_f32, alpha(color, 70)))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if spin {
                            ui.spinner();
                        } else {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, color);
                        }
                        ui.label(RichText::new(text).size(12.5).color(color));
                    });
                });
            ui.add_space(6.0);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let ssh = &mut form.conn.ssh;
            if ssh.enabled {
                if button(ui, theme, Kind::Ghost, Some(Icon::Close), "Remove SSH", None).clicked() {
                    ssh.enabled = false;
                }
            } else if button(ui, theme, Kind::Ghost, Some(Icon::Key), "Over SSH", None)
                .on_hover_text("Connect through an SSH server, using your ~/.ssh setup")
                .clicked()
            {
                ssh.enabled = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, theme, Kind::Primary, None, "Connect", Some("↩")).clicked() {
                    connect = true;
                }
                if button(ui, theme, Kind::Secondary, None, "Save", None).clicked() {
                    save = true;
                }
                if button(ui, theme, Kind::Secondary, Some(Icon::Check), "Test", None).clicked() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let c = form.conn.clone();
                    let ctx2 = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(db::test(&c));
                        ctx2.request_repaint();
                    });
                    form.test = TestState::Running(rx);
                }
                if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                    close = true;
                }
            });
        });
    });
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        close = true;
    }
    if ctx.memory(|m| m.focused().is_none()) && ctx.input(|i| i.key_pressed(Key::Enter)) {
        connect = true;
    }
    if save || connect {
        let c = form.conn.clone();
        if let Err(e) = store.upsert(c.clone(), form.secrets_read) {
            // keep the form open so nothing typed is lost
            form.test = TestState::Failed(e);
            return;
        }
        w.selected = store.connections.iter().position(|x| x.id == c.id);
        w.form = None;
        if connect {
            request_connect(c);
        }
    } else if close {
        w.form = None;
    }
}

/// The SSH tunnel part of the connection form.
fn draw_ssh_fields(ui: &mut egui::Ui, theme: &Theme, s: &mut Ssh, fw: f32) {
    ui.add_space(8.0);
    ui.label(section_label("SSH tunnel", theme));
    ui.add_space(6.0);
    form_row(ui, theme, "SSH host", |ui| {
        ui.add(field(&mut s.host, "bastion.example.com or a ~/.ssh/config name", fw - 98.0 - ui.spacing().item_spacing.x));
        let mut port = if s.port == 0 { String::new() } else { s.port.to_string() };
        if ui.add(field(&mut port, "22", 90.0)).on_hover_text("SSH port").changed() {
            s.port = port.trim().parse().unwrap_or(if port.trim().is_empty() { 0 } else { s.port });
        }
    });
    form_row(ui, theme, "SSH user", |ui| {
        let me = std::env::var("USER").unwrap_or_default();
        ui.add(field(&mut s.user, &me, fw));
    });
    form_row(ui, theme, "Key", |ui| {
        ui.add(field(&mut s.key_file, "SSH agent and default keys", fw - 160.0));
        egui::ComboBox::from_id_salt("sshkey").selected_text("Choose…").width(150.0).show_ui(ui, |ui| {
            if ui.selectable_label(s.key_file.is_empty(), "Agent and default keys").clicked() {
                s.key_file.clear();
            }
            for k in crate::tunnel::find_keys() {
                if ui.selectable_label(s.key_file == k, &k).clicked() {
                    s.key_file = k;
                }
            }
        });
    });
    form_row(ui, theme, "SSH password", |ui| {
        ui.add(field(&mut s.password, "Password or key passphrase (optional)", fw).password(true));
    });
    ui.horizontal(|ui| {
        ui.add_space(118.0 + ui.spacing().item_spacing.x);
        ui.label(RichText::new("Host and port under Server are as seen from the SSH server.").size(12.0).color(theme.muted));
    });
    ui.add_space(4.0);
}

fn draw_url_import(ctx: &egui::Context, theme: &Theme, w: &mut Welcome) {
    let Some((text, err)) = &mut w.url else { return };
    let mut close = false;
    let mut parsed = None;
    modal("url_import", theme).show(ctx, |ui| {
        ui.set_width(480.0);
        modal_title(ui, theme, "Import from URL", "Paste a connection address and we'll fill in the form.");
        let r = ui.add(field(text, "postgres://user:password@host:5432/database", f32::INFINITY).font(egui::FontId::monospace(12.0)));
        r.request_focus();
        if let Some(e) = err {
            ui.add_space(6.0);
            ui.label(RichText::new(e.as_str()).color(theme.error).size(12.5));
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, theme, Kind::Primary, None, "Import", Some("↩")).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    match Connection::from_url(text) {
                        Ok(c) => parsed = Some(c),
                        Err(e) => *err = Some(e),
                    }
                }
                if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                    close = true;
                }
            });
        });
    });
    if let Some(c) = parsed {
        w.url = None;
        w.form = Some(ConnForm { limit_text: String::new(), conn: c, is_new: true, test: TestState::Idle, show_bootstrap: false, secrets_read: true });
    } else if close || ctx.input(|i| i.key_pressed(Key::Escape)) {
        w.url = None;
    }
}

fn draw_password_prompt(ctx: &egui::Context, theme: &Theme, w: &mut Welcome) {
    let Some((conn, pw)) = &mut w.ask_password else { return };
    let mut go = false;
    let mut close = false;
    modal("ask_pw", theme).show(ctx, |ui| {
        ui.set_width(380.0);
        modal_title(ui, theme, "Password required", &format!("Enter the password for {}", conn.display_name()));
        let r = ui.add(field(pw, "Password", f32::INFINITY).password(true));
        r.request_focus();
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, theme, Kind::Primary, None, "Connect", Some("↩")).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    go = true;
                }
                if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                    close = true;
                }
            });
        });
    });
    if go {
        let mut c = conn.clone();
        c.password = pw.clone();
        if c.password.is_empty() {
            c.password_mode = PasswordMode::NoPassword;
        }
        w.ask_password = None;
        request_connect(c);
    } else if close {
        w.ask_password = None;
    }
}

// ===================================================================== workspace

impl Workspace {
    fn new(conn: Connection, ctx: &egui::Context) -> Workspace {
        let db = DbHandle::open(conn.clone(), ctx.clone());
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
            dialog: None,
            toast: None,
            toast_file: None,
            details_search: String::new(),
            leave: false,
            catalog: Catalog::default(),
        }
    }

    /// Testing aid: TABLEMUX_TEST_COMPLETE="SELECT c.| FROM customers c" opens a query tab
    /// with that text, the cursor at "|" and the autocomplete list open.
    fn test_completion(&mut self, ctx: &egui::Context) {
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
        let mut st = egui::text_edit::TextEditState::default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(ci))));
        st.store(ctx, egui::Id::new(("sql", id)));
    }

    fn tab_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>, err: bool) {
        let now = ctx.input(|i| i.time);
        self.toast = Some((msg.into(), err, now + if err { 6.0 } else { 3.0 }));
        self.toast_file = None;
    }

    fn poll(&mut self, ctx: &egui::Context) {
        // activity tabs have connections of their own
        let mut out = Vec::new();
        let mut kill = None;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if let TabKind::Activity(t) = &mut tab.kind {
                t.tick(ctx, self.active == Some(i), &mut out);
                kill = kill.or_else(|| test_kill(t, tab.id));
            }
        }
        if kill.is_some() && self.dialog.is_none() {
            self.dialog = kill;
        }
        for a in out {
            if let activity::Action::Toast(m, e) = a {
                self.toast(ctx, m, e);
            }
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
                        self.apply(ctx, vec![Act::ExportCsv(tab)]);
                    }
                    if let Some(path) = test_import_once() {
                        self.apply(ctx, vec![Act::ImportCsv { tab, path: Some(path) }]);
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
                                self.toast(ctx, "Done", false);
                                self.refresh_items();
                            } else {
                                let mut structure = false;
                                if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                                    t.committing = false;
                                    structure = t.view == TableView::Structure;
                                }
                                self.toast(ctx, if structure { "Table updated" } else { "Changes saved" }, false);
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
                            self.toast(ctx, e, true);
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
                            self.toast(ctx, format!("Exported {} row{} to {shown}", group(rows as i64), if rows == 1 { "" } else { "s" }), false);
                            if let Some(t) = &mut self.toast {
                                t.2 += 5.0; // time to reach the button
                            }
                            self.toast_file = Some(path);
                        }
                        Err(e) => {
                            let stopped = e == "Export stopped.";
                            self.toast(ctx, e, !stopped);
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
                            self.toast(ctx, format!("Imported {} row{} into {name}", group(rows as i64), if rows == 1 { "" } else { "s" }), false);
                            self.apply(ctx, vec![Act::LoadData(tab)]);
                        }
                        Err(e) if e == import::STOPPED => self.toast(ctx, "Import stopped. Nothing was imported.", false),
                        Err(e) => match form {
                            // back to the form, with the reason, to fix and try again
                            Some(form) if self.dialog.is_none() => {
                                let (schema, table) = match self.tab_mut(tab).map(|t| &t.kind) {
                                    Some(TabKind::Table(t)) => (t.schema.clone(), t.name.clone()),
                                    _ => Default::default(),
                                };
                                self.dialog = Some(Dialog::Import { tab, schema, table, form, error: Some(e) });
                            }
                            _ => self.toast(ctx, e, true),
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
                        self.test_completion(ctx);
                    }
                }
                Resp::Databases(r) => {
                    if let Some(Dialog::Databases { list, .. }) = &mut self.dialog {
                        match r {
                            Ok(v) => *list = Some(v),
                            Err(e) => {
                                self.dialog = None;
                                self.toast(ctx, e, true);
                            }
                        }
                    }
                }
            }
        }
        if self.db.pending > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
    }

    fn refresh_items(&mut self) {
        self.items_loading = true;
        self.db.send(Req::Items { schema: self.schema.clone() });
        self.db.send(Req::Catalog { schema: self.schema.clone() });
    }

    fn load_data(&mut self, id: u64) {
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

    fn load_structure(&mut self, id: u64) {
        let Some(Tab { kind: TabKind::Table(t), .. }) = self.tabs.iter_mut().find(|t| t.id == id) else { return };
        t.structure_loading = true;
        let (schema, table) = (t.schema.clone(), t.name.clone());
        self.db.send(Req::Structure { tab: id, schema, table });
    }

    fn new_query(&mut self, sql: String) -> u64 {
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

    fn open_item(&mut self, item: Item, new_tab: bool, view: TableView) {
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
    fn open_filtered(&mut self, from: u64, schema: String, table: String, filters: Vec<Filter>) {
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

    fn commit(&mut self, ctx: &egui::Context, id: u64) {
        let Some(Tab { kind: TabKind::Table(t), .. }) = self.tabs.iter_mut().find(|t| t.id == id) else { return };
        if t.change_count() == 0 {
            return;
        }
        match t.change_statements() {
            Ok(st) => {
                t.committing = true;
                self.db.send(Req::Batch { tab: id, statements: st });
            }
            Err(e) => self.toast(ctx, e, true),
        }
    }

    fn apply(&mut self, ctx: &egui::Context, acts: Vec<Act>) {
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
                Act::Commit(id) => self.commit(ctx, id),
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
                Act::Toast(m, e) => self.toast(ctx, m, e),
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
                            Err(e) => self.toast(ctx, e, true),
                        },
                        None => match self.export_csv(id) {
                            Ok(p) => {
                                self.toast(ctx, format!("Saved {}", shown_path(&p)), false);
                                self.toast_file = Some(p);
                            }
                            Err(e) => self.toast(ctx, e, true),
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
                            self.toast(ctx, e, true);
                            continue;
                        }
                    };
                    let Some(path) = path.or_else(pick_csv) else { continue };
                    match import::Form::open(&path, columns) {
                        Ok(form) => self.dialog = Some(Dialog::Import { tab: id, schema, table, form: Box::new(form), error: None }),
                        Err(e) => self.toast(ctx, e, true),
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
                    *self = Workspace::new(c, ctx);
                    return;
                }
                Act::Copy(s) => {
                    ctx.copy_text(s);
                    self.toast(ctx, "Copied", false);
                }
                Act::Activity => {
                    if let Some(i) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Activity(_))) {
                        self.active = Some(i);
                    } else {
                        let id = self.next_id;
                        self.next_id += 1;
                        let tab = ActivityTab::new(self.conn.clone(), ctx);
                        self.tabs.push(Tab { id, kind: TabKind::Activity(Box::new(tab)) });
                        self.active = Some(self.tabs.len() - 1);
                    }
                }
            }
        }
    }

    /// Writes a query tab's result, which is already all in memory.
    fn export_csv(&self, id: u64) -> Result<PathBuf, String> {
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

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = Modifiers::COMMAND;
        let sc = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        let mut acts = Vec::new();
        let active_id = self.active.map(|a| self.tabs[a].id);
        if sc(cmd | Modifiers::SHIFT, Key::Enter) {
            if let Some(a) = self.active {
                if let TabKind::Query(q) = &self.tabs[a].kind {
                    acts.push(Act::Run { tab: self.tabs[a].id, statements: sql::all_statements(&q.sql) });
                }
            }
        }
        if sc(cmd, Key::Enter) {
            if let Some(a) = self.active {
                if let TabKind::Query(q) = &self.tabs[a].kind {
                    acts.push(Act::Run { tab: self.tabs[a].id, statements: q.current_statements() });
                }
            }
        }
        for (mods, analyze) in [(cmd | Modifiers::SHIFT, true), (cmd, false)] {
            if sc(mods, Key::E) {
                if let Some(a) = self.active {
                    if matches!(self.tabs[a].kind, TabKind::Query(_)) {
                        acts.push(Act::Explain { tab: self.tabs[a].id, analyze });
                    }
                }
            }
        }
        if sc(cmd, Key::S) {
            if let Some(id) = active_id {
                acts.push(Act::Commit(id));
            }
        }
        if sc(cmd, Key::R) {
            match self.active.map(|a| &self.tabs[a].kind) {
                Some(TabKind::Table(t)) => {
                    let id = active_id.unwrap();
                    acts.push(if t.view == TableView::Data { Act::LoadData(id) } else { Act::LoadStructure(id) });
                }
                _ => acts.push(Act::RefreshItems),
            }
        }
        if sc(cmd, Key::T) {
            acts.push(Act::NewQuery(String::new()));
        }
        if sc(cmd, Key::W) {
            if let Some(a) = self.active {
                acts.push(Act::CloseTab(a));
            }
        }
        if sc(cmd, Key::K) {
            acts.push(Act::Databases);
        }
        if sc(cmd, Key::P) {
            self.dialog = Some(Dialog::OpenAnything { filter: String::new() });
        }
        if sc(cmd | Modifiers::SHIFT, Key::C) {
            self.show_console = !self.show_console;
        }
        if sc(cmd, Key::F) {
            if let Some(a) = self.active {
                if let TabKind::Table(t) = &mut self.tabs[a].kind {
                    t.show_filters = !t.show_filters;
                    if t.show_filters && t.filters.is_empty() {
                        t.filters.push(Filter::default());
                    }
                }
            }
        }
        let view_switch = if sc(cmd | Modifiers::CTRL, Key::OpenBracket) {
            Some(TableView::Data)
        } else if sc(cmd | Modifiers::CTRL, Key::CloseBracket) {
            Some(TableView::Structure)
        } else {
            None
        };
        if let (Some(v), Some(a)) = (view_switch, self.active) {
            let id = self.tabs[a].id;
            if let TabKind::Table(t) = &mut self.tabs[a].kind {
                t.view = v;
                if v == TableView::Structure && t.structure.is_none() {
                    acts.push(Act::LoadStructure(id));
                }
            }
        }
        if sc(Modifiers::CTRL, Key::Tab) || sc(cmd | Modifiers::ALT, Key::ArrowRight) {
            if let Some(a) = self.active {
                self.active = Some((a + 1) % self.tabs.len());
            }
        }
        // Esc closes a dialog first; only without one does it shrink a row selection.
        let esc_for_grid = self.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape));
        if self.dialog.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.dialog = None;
        }

        // keys for the grid when nothing else has the keyboard
        if self.dialog.is_none() && ctx.memory(|m| m.focused().is_none()) {
            if let Some(a) = self.active {
                let id = self.tabs[a].id;
                let copy = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
                let select_all = ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::A)));
                match &mut self.tabs[a].kind {
                    TabKind::Table(t) if t.view == TableView::Data => {
                        let n = t.row_count();
                        let nc = t.result.columns.len();
                        grid_nav(ctx, &mut t.grid, n, nc);
                        if select_all {
                            t.grid.select_all(n);
                        }
                        if esc_for_grid {
                            t.grid.collapse();
                        }
                        let multi = t.grid.multi();
                        if copy && multi {
                            acts.push(Act::Copy(t.rows_tsv(&t.grid.selected_rows(n))));
                        }
                        if let (Some(r), Some(c)) = (t.grid.row, t.grid.col) {
                            if ctx.input(|i| i.key_pressed(Key::Enter)) && t.kind.editable() && r < n {
                                let txt = match t.cell(r, c).0 {
                                    Cell::Text(s) => s,
                                    _ => String::new(),
                                };
                                t.grid.start_edit(r, c, txt);
                            }
                            if copy && !multi {
                                acts.push(Act::Copy(cell_text(&t.cell(r, c).0)));
                            }
                        }
                        if ctx.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) && t.kind.editable() {
                            let rows = t.grid.selected_rows(n);
                            if !rows.is_empty() {
                                t.toggle_delete_rows(&rows);
                            }
                        }
                        let _ = id;
                    }
                    TabKind::Query(q) => {
                        if let Some(res) = q.results.get(q.active_result) {
                            grid_nav(ctx, &mut q.grid, res.rows.len(), res.columns.len());
                            if select_all {
                                q.grid.select_all(res.rows.len());
                            }
                            if esc_for_grid {
                                q.grid.collapse();
                            }
                            if copy && q.grid.multi() {
                                acts.push(Act::Copy(result_rows_tsv(res, &q.grid.selected_rows(res.rows.len()))));
                            } else if copy {
                                if let (Some(r), Some(c)) = (q.grid.row, q.grid.col) {
                                    let v = res.rows.get(r).and_then(|row| row.get(c)).cloned().flatten();
                                    acts.push(Act::Copy(v.unwrap_or_else(|| "NULL".into())));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        // a file dropped on the window goes into the open table
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(path) = dropped {
            match active_id {
                Some(tab) if self.dialog.is_none() => acts.push(Act::ImportCsv { tab, path: Some(path) }),
                Some(_) => {} // a dialog is open
                None => acts.push(Act::Toast("Open a table to import a CSV file into it.".into(), true)),
            }
        }
        self.apply(ctx, acts);
    }

    // ------------------------------------------------------------- drawing

    /// While a file is dragged over the window, says where it would go.
    fn draw_drop_hint(&self, ctx: &egui::Context, theme: &Theme) {
        // TABLEMUX_TEST_DROP_HINT shows it without a drag, for testing
        if !ctx.input(|i| !i.raw.hovered_files.is_empty()) && std::env::var_os("TABLEMUX_TEST_DROP_HINT").is_none() {
            return;
        }
        let target = self.active.and_then(|a| match &self.tabs[a].kind {
            TabKind::Table(t) if t.kind == ItemKind::Table => Some(t.name.clone()),
            _ => None,
        });
        let rect = ctx.screen_rect().shrink(10.0);
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop-hint")));
        p.rect_filled(rect, CornerRadius::same(14), alpha(theme.window_bg, 225));
        p.rect_stroke(rect, CornerRadius::same(14), Stroke::new(2.0_f32, theme.accent), egui::StrokeKind::Inside);
        let (title, sub) = match &target {
            Some(t) => (format!("Drop to import into {t}"), "CSV files with or without a header row".to_string()),
            None => ("Open a table first".to_string(), "Then drop the CSV file on it to import its rows".to_string()),
        };
        p.text(rect.center() - egui::vec2(0.0, 12.0), Align2::CENTER_CENTER, title, egui::FontId::proportional(20.0), theme.text);
        p.text(rect.center() + egui::vec2(0.0, 16.0), Align2::CENTER_CENTER, sub, egui::FontId::proportional(13.0), theme.muted);
    }

    fn draw(&mut self, ctx: &egui::Context, theme: &Theme) {
        self.draw_drop_hint(ctx, theme);
        let mut acts: Vec<Act> = Vec::new();
        self.draw_toolbar(ctx, theme, &mut acts);

        if let Status::Failed(e) = &self.status {
            let e = e.clone();
            egui::CentralPanel::default().frame(Frame::new().fill(theme.window_bg)).show(ctx, |ui| {
                ui.add_space(ui.available_height() * 0.22);
                ui.vertical_centered(|ui| {
                    ui.set_max_width(540.0);
                    let (r, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 32.0, theme.error_soft);
                    paint_icon(ui.painter(), egui::Rect::from_center_size(r.center(), Vec2::splat(26.0)), Icon::Database, theme.error);
                    ui.add_space(16.0);
                    ui.label(RichText::new("Couldn't connect").size(20.0).strong().color(theme.text));
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("{} could not be reached.", self.conn.display_name())).color(theme.muted));
                    ui.add_space(14.0);
                    error_box(ui, theme, &e);
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.add_space((ui.available_width() - 270.0).max(0.0) / 2.0);
                        if button(ui, theme, Kind::Secondary, Some(Icon::Back), "Back to connections", None).clicked() {
                            acts.push(Act::Leave);
                        }
                        if button(ui, theme, Kind::Primary, Some(Icon::Refresh), "Try again", None).clicked() {
                            acts.push(Act::UseDatabase(self.conn.database.clone()));
                        }
                    });
                });
            });
            self.apply(ctx, acts);
            return;
        }

        if self.show_console {
            self.draw_console(ctx, theme);
        }
        if self.show_left {
            self.draw_sidebar(ctx, theme, &mut acts);
        }
        if self.show_right {
            self.draw_details(ctx, theme);
        }
        egui::CentralPanel::default().frame(Frame::new().fill(theme.window_bg)).show(ctx, |ui| {
            if self.status == Status::Connecting {
                let rect = ui.available_rect_before_wrap();
                ui.allocate_rect(rect, Sense::hover());
                paint_loading(ui, theme, rect, &format!("Connecting to {}…", self.conn.display_name()), 26.0);
                return;
            }
            self.draw_tab_bar(ui, theme, &mut acts);
            match self.active {
                None => draw_empty_workspace(ui, theme, &mut acts),
                Some(a) => {
                    let id = self.tabs[a].id;
                    let items = &self.items;
                    match &mut self.tabs[a].kind {
                        TabKind::Table(t) => draw_table_tab(ui, theme, t, id, items, &mut acts),
                        TabKind::Query(q) => draw_query_tab(ui, theme, q, id, &self.catalog, &mut acts),
                        TabKind::Activity(t) => {
                            let mut out = Vec::new();
                            activity::draw(ui, theme, t, &self.conn.database_or_default(), &mut out);
                            acts.extend(out.into_iter().map(|a| activity_act(id, a)));
                        }
                    }
                }
            }
        });
        self.draw_dialog(ctx, theme, &mut acts);
        self.draw_toast(ctx, theme);
        self.apply(ctx, acts);
    }

    fn draw_toolbar(&mut self, ctx: &egui::Context, theme: &Theme, acts: &mut Vec<Act>) {
        egui::TopBottomPanel::top("toolbar")
            .exact_height(48.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme.toolbar_bg).inner_margin(Margin::symmetric(12, 9)))
            .show(ctx, |ui| {
                let full = ui.max_rect().expand2(egui::vec2(12.0, 9.0));
                ui.painter().hline(full.x_range(), full.bottom() - 0.5, Stroke::new(1.0_f32, theme.grid_line_soft));
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if button(ui, theme, Kind::Ghost, Some(Icon::Back), "Connections", None)
                        .on_hover_text("Close this connection and go back to the list")
                        .clicked()
                    {
                        acts.push(Act::Leave);
                    }
                    ui.add_space(6.0);
                    let (sep, _) = ui.allocate_exact_size(egui::vec2(1.0, 18.0), Sense::hover());
                    ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(1.0_f32, theme.grid_line));
                    ui.add_space(6.0);
                    if icon_button(ui, theme, Icon::Refresh, "Refresh  ⌘R").clicked() {
                        acts.push(Act::RefreshItems);
                        if let Some(a) = self.active {
                            match &mut self.tabs[a].kind {
                                TabKind::Table(_) => acts.push(Act::LoadData(self.tabs[a].id)),
                                TabKind::Activity(t) => t.refresh(),
                                TabKind::Query(_) => {}
                            }
                        }
                    }
                    if icon_button(ui, theme, Icon::Code, "New SQL query  ⌘T").clicked() {
                        acts.push(Act::NewQuery(String::new()));
                    }
                    if icon_button(ui, theme, Icon::Database, "Switch database  ⌘K").clicked() {
                        acts.push(Act::Databases);
                    }
                    if icon_button(ui, theme, Icon::Search, "Open anything  ⌘P").clicked() {
                        self.dialog = Some(Dialog::OpenAnything { filter: String::new() });
                    }
                    if icon_button(ui, theme, Icon::Activity, "Server activity").clicked() {
                        acts.push(Act::Activity);
                    }
                    if self.db.pending > 0 && icon_button(ui, theme, Icon::Stop, "Cancel running queries").clicked() {
                        acts.push(Act::Cancel);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        icon_toggle(ui, theme, &mut self.show_right, Icon::PanelRight, "Row details");
                        icon_toggle(ui, theme, &mut self.show_console, Icon::PanelBottom, "Console  ⌘⇧C");
                        icon_toggle(ui, theme, &mut self.show_left, Icon::PanelLeft, "Sidebar");
                        ui.add_space(6.0);
                        if icon_button(ui, theme, if theme.dark { Icon::Sun } else { Icon::Moon }, "Switch light / dark").clicked() {
                            request_theme_toggle();
                        }
                    });
                });

                // the connection "omnibar" in the middle
                let w = (full.width() - 560.0).clamp(240.0, 640.0);
                let bar = egui::Rect::from_center_size(full.center(), egui::vec2(w, 30.0));
                let p = ui.painter();
                p.rect_filled(bar, CornerRadius::same(8), theme.input_bg);
                p.rect_stroke(bar, CornerRadius::same(8), Stroke::new(1.0_f32, theme.grid_line), egui::StrokeKind::Inside);
                let mut x = bar.left() + 12.0;
                let status = rgb(self.conn.color);
                p.circle_filled(egui::pos2(x + 4.0, bar.center().y), 4.5, status);
                p.circle_stroke(egui::pos2(x + 4.0, bar.center().y), 4.5, Stroke::new(1.0_f32, if theme.dark { alpha(Color32::WHITE, 40) } else { Color32::from_black_alpha(50) }));
                x += 16.0;
                if self.conn.tag != Tag::None {
                    let tc = tag_color(self.conn.tag);
                    let r = chip(p, egui::pos2(x, bar.center().y), &self.conn.tag.label().to_uppercase(), tc, alpha(tc, 36), 9.5);
                    x = r.right() + 10.0;
                }
                let mut job = egui::text::LayoutJob::default();
                let seg = |job: &mut egui::text::LayoutJob, s: &str, color: Color32, strong: bool| {
                    job.append(
                        s,
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::proportional(if strong { 13.0 } else { 12.5 }),
                            color,
                            ..Default::default()
                        },
                    );
                };
                let sep = |job: &mut egui::text::LayoutJob| {
                    job.append("  /  ", 0.0, egui::TextFormat { font_id: egui::FontId::proportional(12.0), color: theme.null_text, ..Default::default() });
                };
                seg(&mut job, &self.conn.display_name(), theme.text, true);
                sep(&mut job);
                seg(&mut job, &self.conn.database_or_default(), theme.muted, false);
                match self.active.map(|a| &self.tabs[a].kind) {
                    Some(TabKind::Table(t)) => {
                        sep(&mut job);
                        seg(&mut job, &t.schema, theme.muted, false);
                        sep(&mut job);
                        seg(&mut job, &t.name, theme.text, true);
                    }
                    Some(TabKind::Query(q)) => {
                        sep(&mut job);
                        seg(&mut job, &q.title, theme.text, true);
                    }
                    Some(TabKind::Activity(_)) => {
                        sep(&mut job);
                        seg(&mut job, "Server activity", theme.text, true);
                    }
                    None => {
                        if !self.schema.is_empty() {
                            sep(&mut job);
                            seg(&mut job, &self.schema, theme.muted, false);
                        }
                    }
                }
                let right_room = 120.0;
                let room = bar.right() - right_room - x;
                let galley = ui.painter().layout_job(truncate(job, room));
                let gx = (bar.center().x - galley.size().x / 2.0).clamp(x, (x + room - galley.size().x).max(x));
                ui.painter().galley(egui::pos2(gx, bar.center().y - galley.size().y / 2.0), galley, theme.text);
                let busy = self.db.pending > 0 || self.status == Status::Connecting;
                let right_text = if busy {
                    "Working…".to_string()
                } else if self.version.is_empty() {
                    "PostgreSQL".to_string()
                } else {
                    format!("PG {}", self.version)
                };
                let rt = ui.painter().text(
                    egui::pos2(bar.right() - 12.0, bar.center().y),
                    Align2::RIGHT_CENTER,
                    right_text,
                    egui::FontId::monospace(11.0),
                    theme.faint,
                );
                if busy {
                    let r = egui::Rect::from_center_size(egui::pos2(rt.left() - 12.0, bar.center().y), egui::vec2(12.0, 12.0));
                    ui.put(r, egui::Spinner::new().size(11.0).color(theme.accent));
                } else {
                    ui.painter().circle_filled(egui::pos2(rt.left() - 10.0, bar.center().y), 3.0, theme.success);
                }
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context, theme: &Theme, acts: &mut Vec<Act>) {
        egui::SidePanel::left("sidebar")
            .default_width(260.0)
            .width_range(180.0..=520.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme.sidebar_bg).inner_margin(Margin { left: 10, right: 10, top: 12, bottom: 8 }))
            .show(ctx, |ui| {
                let full = ui.max_rect().expand2(egui::vec2(10.0, 12.0));
                ui.painter().vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0_f32, theme.grid_line_soft));
                egui::TopBottomPanel::bottom("side_mode")
                    .show_separator_line(false)
                    .frame(Frame::new().fill(theme.sidebar_bg).inner_margin(Margin::symmetric(0, 8)))
                    .show_inside(ui, |ui| {
                        let w = ui.available_width();
                        theme::segmented_width(ui, theme, &mut self.side_mode, &[(SideMode::Items, "Items"), (SideMode::History, "History")], Some(w));
                    });
                if self.side_mode == SideMode::History {
                    self.draw_history(ui, theme, acts);
                    return;
                }
                let mut schema = self.schema.clone();
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 28.0), Sense::hover());
                    paint_icon(ui.painter(), egui::Rect::from_center_size(r.center(), Vec2::splat(13.0)), Icon::Database, theme.faint);
                    egui::ComboBox::from_id_salt("schema")
                        .selected_text(RichText::new(if schema.is_empty() { "schema" } else { &schema }).strong())
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for s in &self.schemas {
                                ui.selectable_value(&mut schema, s.clone(), s);
                            }
                        });
                });
                if schema != self.schema {
                    acts.push(Act::Schema(schema));
                }
                ui.add_space(4.0);
                search_field(ui, theme, &mut self.search, "Filter items", f32::INFINITY);
                ui.add_space(8.0);
                if let Some(e) = &self.items_error {
                    error_box(ui, theme, e);
                }
                if self.items_loading && self.items.is_empty() {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 90.0), Sense::hover());
                    paint_loading(ui, theme, r, "Loading tables…", 18.0);
                }
                let needle = self.search.to_lowercase();
                let active_item = self.active.and_then(|a| match &self.tabs[a].kind {
                    TabKind::Table(t) => Some((t.schema.clone(), t.name.clone())),
                    _ => None,
                });
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for kind in [ItemKind::Table, ItemKind::View, ItemKind::MatView, ItemKind::Function, ItemKind::Sequence] {
                        let list: Vec<&Item> = self
                            .items
                            .iter()
                            .filter(|i| i.kind == kind && (needle.is_empty() || i.name.to_lowercase().contains(&needle)))
                            .collect();
                        if list.is_empty() {
                            continue;
                        }
                        let section = kind.section();
                        let collapsed = self.collapsed.contains(section);
                        let (hr, head) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::click());
                        paint_icon(
                            ui.painter(),
                            egui::Rect::from_center_size(egui::pos2(hr.left() + 8.0, hr.center().y), Vec2::splat(9.0)),
                            if collapsed { Icon::ChevronRight } else { Icon::ChevronDown },
                            theme.faint,
                        );
                        let lg = ui.painter().layout_no_wrap(
                            section.to_uppercase(),
                            egui::FontId::proportional(10.5),
                            if head.hovered() { theme.muted } else { theme.faint },
                        );
                        ui.painter().galley(egui::pos2(hr.left() + 18.0, hr.center().y - lg.size().y / 2.0), lg, theme.faint);
                        ui.painter().text(
                            egui::pos2(hr.right() - 6.0, hr.center().y),
                            Align2::RIGHT_CENTER,
                            list.len().to_string(),
                            egui::FontId::monospace(10.5),
                            theme.faint,
                        );
                        if head.clicked() {
                            if collapsed {
                                self.collapsed.remove(section);
                            } else {
                                self.collapsed.insert(section);
                            }
                        }
                        if collapsed {
                            ui.add_space(4.0);
                            continue;
                        }
                        for item in list {
                            let selected = active_item.as_ref().is_some_and(|(s, n)| *s == item.schema && *n == item.name);
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::click());
                            if selected {
                                ui.painter().rect_filled(rect, CornerRadius::same(7), theme.accent_soft);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(rect, CornerRadius::same(7), theme.hover);
                            }
                            let fg = if selected { theme.text } else if resp.hovered() { theme.text } else { theme.muted };
                            let (icon, ic) = match kind {
                                ItemKind::Table => (Icon::Table, theme.accent),
                                ItemKind::View | ItemKind::MatView => (Icon::View, Color32::from_rgb(0x3E, 0xC1, 0xC9)),
                                ItemKind::Function => (Icon::Function, theme.warning),
                                ItemKind::Sequence => (Icon::Sequence, Color32::from_rgb(0x8B, 0x98, 0xA9)),
                            };
                            let ic = if selected { theme.accent } else { alpha(ic, 220) };
                            paint_icon(ui.painter(), egui::Rect::from_center_size(egui::pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(13.0)), icon, ic);
                            let mut job = egui::text::LayoutJob::default();
                            job.append(
                                &item.name,
                                0.0,
                                egui::TextFormat { font_id: egui::FontId::proportional(theme.sidebar_font), color: fg, ..Default::default() },
                            );
                            if kind == ItemKind::Function {
                                job.append(
                                    &format!("({})", item.args),
                                    0.0,
                                    egui::TextFormat { font_id: egui::FontId::proportional(theme.sidebar_font - 1.5), color: theme.faint, ..Default::default() },
                                );
                            }
                            let galley = ui.painter().layout_job(truncate(job, rect.right() - 8.0 - (rect.left() + 32.0)));
                            ui.painter().galley(egui::pos2(rect.left() + 32.0, rect.center().y - galley.size().y / 2.0), galley, fg);
                            if resp.double_clicked() {
                                acts.push(Act::OpenItem { item: item.clone(), new_tab: true, view: TableView::Data });
                            } else if resp.clicked() {
                                acts.push(Act::OpenItem { item: item.clone(), new_tab: false, view: TableView::Data });
                            }
                            resp.context_menu(|ui| {
                                ui.set_min_width(200.0);
                                if kind == ItemKind::Function {
                                    if ui.button("Open definition").clicked() {
                                        acts.push(Act::OpenItem { item: item.clone(), new_tab: true, view: TableView::Data });
                                        ui.close_menu();
                                    }
                                } else {
                                    if ui.button("Open in new tab").clicked() {
                                        acts.push(Act::OpenItem { item: item.clone(), new_tab: true, view: TableView::Data });
                                        ui.close_menu();
                                    }
                                    if kind != ItemKind::Sequence && ui.button("Open structure").clicked() {
                                        acts.push(Act::OpenItem { item: item.clone(), new_tab: true, view: TableView::Structure });
                                        ui.close_menu();
                                    }
                                }
                                if ui.button("Copy name").clicked() {
                                    acts.push(Act::Copy(item.name.clone()));
                                    ui.close_menu();
                                }
                                if (kind == ItemKind::Table || kind == ItemKind::View) && ui.button("New query with SELECT").clicked() {
                                    acts.push(Act::NewQuery(format!("SELECT * FROM {} LIMIT 100;", qualified(&item.schema, &item.name))));
                                    ui.close_menu();
                                }
                                ui.separator();
                                let what = qualified(&item.schema, &item.name);
                                if kind == ItemKind::Table && ui.button(RichText::new("Truncate…").color(theme.error)).clicked() {
                                    acts.push(Act::Dialog(Dialog::Confirm {
                                        title: format!("Truncate {}?", item.name),
                                        message: "Every row in this table will be deleted. This can't be undone.".into(),
                                        statements: vec![format!("TRUNCATE TABLE {what}")],
                                        drop_item: None,
                                        tab: 0,
                                    }));
                                    ui.close_menu();
                                }
                                let drop_sql = match kind {
                                    ItemKind::Table => format!("DROP TABLE {what}"),
                                    ItemKind::View => format!("DROP VIEW {what}"),
                                    ItemKind::MatView => format!("DROP MATERIALIZED VIEW {what}"),
                                    ItemKind::Sequence => format!("DROP SEQUENCE {what}"),
                                    ItemKind::Function => format!("DROP FUNCTION {what}({})", item.args),
                                };
                                if ui.button(RichText::new("Drop…").color(theme.error)).clicked() {
                                    acts.push(Act::Dialog(Dialog::Confirm {
                                        title: format!("Drop {}?", item.name),
                                        message: "It will be removed from the database. This can't be undone.".into(),
                                        statements: vec![drop_sql],
                                        drop_item: Some((item.schema.clone(), item.name.clone())),
                                        tab: 0,
                                    }));
                                    ui.close_menu();
                                }
                            });
                        }
                        ui.add_space(10.0);
                    }
                    if !self.items_loading && self.items.is_empty() && self.items_error.is_none() {
                        ui.label(RichText::new("This schema is empty").color(theme.faint));
                    }
                });
            });
    }

    fn draw_details(&mut self, ctx: &egui::Context, theme: &Theme) {
        let mut follow: Option<Result<(String, String, Vec<Filter>), String>> = None;
        let mut from = 0;
        egui::SidePanel::right("details")
            .default_width(290.0)
            .width_range(200.0..=600.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme.sidebar_bg).inner_margin(Margin { left: 14, right: 14, top: 14, bottom: 10 }))
            .show(ctx, |ui| {
                let full = ui.max_rect().expand2(egui::vec2(14.0, 14.0));
                ui.painter().vline(full.left() + 0.5, full.y_range(), Stroke::new(1.0_f32, theme.grid_line_soft));
                let title = match self.active.map(|a| &self.tabs[a].kind) {
                    Some(TabKind::Table(t)) if t.grid.multi() => format!("{} rows selected", group(t.grid.selected_rows(t.row_count()).len() as i64)),
                    _ => "Row details".to_string(),
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(14.0).strong().color(theme.text));
                });
                ui.add_space(8.0);
                search_field(ui, theme, &mut self.details_search, "Find a field", f32::INFINITY);
                ui.add_space(10.0);
                let needle = self.details_search.to_lowercase();
                let empty = |ui: &mut egui::Ui| {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(44.0, 44.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 22.0, theme.hover);
                        paint_icon(ui.painter(), egui::Rect::from_center_size(r.center(), Vec2::splat(18.0)), Icon::Table, theme.faint);
                        ui.add_space(10.0);
                        ui.label(RichText::new("No row selected").color(theme.muted));
                        ui.label(RichText::new("Pick a row to see every field").size(12.0).color(theme.faint));
                    });
                };
                let Some(a) = self.active else {
                    empty(ui);
                    return;
                };
                from = self.tabs[a].id;
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match &mut self.tabs[a].kind {
                    TabKind::Table(t) => {
                        // One row or several: with several, each field shows the shared value
                        // (or "Multiple values") and an edit goes to every selected row.
                        let rows = t.grid.selected_rows(t.row_count());
                        if rows.is_empty() {
                            empty(ui);
                            return;
                        }
                        let nc = t.result.columns.len();
                        let common = |t: &TableTab, c: usize| -> Option<Cell> {
                            let first = t.cell(rows[0], c).0;
                            rows[1..].iter().all(|&r| t.cell(r, c).0 == first).then_some(first)
                        };
                        if t.details_rows != rows || t.details_buf.len() != nc {
                            t.details_buf = (0..nc).map(|c| common(t, c).map(|v| cell_text_raw(&v)).unwrap_or_default()).collect();
                            t.details_rows = rows.clone();
                        }
                        let live: Vec<usize> = rows.iter().copied().filter(|r| !t.deleted.contains(r)).collect();
                        let editable = t.kind.editable() && !live.is_empty();
                        for c in 0..nc {
                            let name = t.result.columns[c].clone();
                            if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                                continue;
                            }
                            let ty = crate::grid::short_type(t.meta.type_of(&name));
                            let is_pk = t.meta.columns.iter().any(|m| m.name == name && m.primary);
                            let value = common(t, c);
                            let modified = rows.iter().any(|&r| t.cell(r, c).1 == Mark::Modified);
                            // A foreign-key field links to the row it points to.
                            let link = match (&value, rows.len()) {
                                (Some(Cell::Text(_)), 1) => t.meta.references.iter().find(|f| f.columns.contains(&name)),
                                _ => None,
                            };
                            ui.horizontal(|ui| {
                                if is_pk {
                                    let (kr, _) = ui.allocate_exact_size(egui::vec2(12.0, 14.0), Sense::hover());
                                    paint_icon(ui.painter(), kr, Icon::Key, theme.warning);
                                }
                                ui.label(RichText::new(&name).size(12.0).strong().color(theme.text));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let Some(fk) = link {
                                        if icon_button_sized(ui, theme, Icon::ArrowRight, &format!("Open the row in {}", fk.table), 20.0, false).clicked() {
                                            follow = Some(match t.link_filters(rows[0], fk) {
                                                Some(f) => Ok((fk.schema.clone(), fk.table.clone(), f)),
                                                None => Err(format!("Part of the key to {} is NULL, so it points to no row", fk.table)),
                                            });
                                        }
                                    }
                                    ui.label(RichText::new(ty).monospace().size(10.5).color(theme.faint));
                                    if modified {
                                        let (dr, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
                                        ui.painter().circle_filled(dr.center(), 3.0, theme.warning);
                                    }
                                });
                            });
                            let hint = match value {
                                None => "Multiple values",
                                Some(Cell::Null) => "NULL",
                                Some(Cell::Default) => "DEFAULT",
                                _ => "",
                            };
                            let multiline = t.details_buf[c].contains('\n') || t.details_buf[c].len() > 48;
                            let te = if multiline {
                                TextEdit::multiline(&mut t.details_buf[c]).desired_rows(3)
                            } else {
                                TextEdit::singleline(&mut t.details_buf[c])
                            }
                            .hint_text(RichText::new(hint).monospace().color(theme.null_text))
                            .desired_width(f32::INFINITY)
                            .margin(egui::vec2(9.0, 6.0))
                            .interactive(editable);
                            let resp = ui.add(te);
                            if resp.changed() {
                                let v = t.details_buf[c].clone();
                                t.set_values(&live, c, Some(v));
                            }
                            if editable && hint != "NULL" {
                                resp.context_menu(|ui| {
                                    let label = if live.len() > 1 { format!("Set NULL in {} rows", live.len()) } else { "Set NULL".to_string() };
                                    if ui.button(label).clicked() {
                                        t.set_values(&live, c, None);
                                        t.details_buf[c].clear();
                                        ui.close_menu();
                                    }
                                });
                            }
                            ui.add_space(10.0);
                        }
                        // Rows of other tables that point at this one (saved rows only).
                        if rows.len() == 1 && rows[0] < t.result.rows.len() && needle.is_empty() && !t.meta.referenced_by.is_empty() {
                            ui.add_space(6.0);
                            ui.label(section_label("Referenced by", theme));
                            ui.add_space(4.0);
                            for fk in &t.meta.referenced_by {
                                let Some(filters) = t.link_filters(rows[0], fk) else { continue };
                                let title = if fk.schema == t.schema { fk.table.clone() } else { format!("{}.{}", fk.schema, fk.table) };
                                let tip = format!("Open the rows of {title} whose {} match this row", fk.other_columns.join(", "));
                                if link_row(ui, theme, &title, &fk.other_columns.join(", ")).on_hover_text(tip).clicked() {
                                    follow = Some(Ok((fk.schema.clone(), fk.table.clone(), filters)));
                                }
                            }
                        }
                    }
                    TabKind::Activity(t) => {
                        let Some(s) = t.selected_session() else {
                            empty(ui);
                            return;
                        };
                        for (name, value) in activity::fields(s) {
                            if !needle.is_empty() && !name.contains(&needle) {
                                continue;
                            }
                            ui.label(RichText::new(name).size(12.0).strong().color(theme.text));
                            let mut v = value;
                            let mono = name == "query";
                            let mut te = TextEdit::multiline(&mut v).desired_rows(1).desired_width(f32::INFINITY).margin(egui::vec2(9.0, 6.0)).interactive(false);
                            if mono {
                                te = te.font(egui::TextStyle::Monospace);
                            }
                            ui.add(te);
                            ui.add_space(10.0);
                        }
                    }
                    TabKind::Query(q) => {
                        let Some(res) = q.results.get(q.active_result) else {
                            empty(ui);
                            return;
                        };
                        let Some(row) = q.grid.row.and_then(|r| res.rows.get(r)) else {
                            empty(ui);
                            return;
                        };
                        for (c, name) in res.columns.iter().enumerate() {
                            if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                                continue;
                            }
                            ui.label(RichText::new(name).size(12.0).strong().color(theme.text));
                            let mut v = row.get(c).cloned().flatten().unwrap_or_default();
                            let null = row.get(c).map(|v| v.is_none()).unwrap_or(true);
                            ui.add(
                                TextEdit::multiline(&mut v)
                                    .desired_rows(1)
                                    .hint_text(RichText::new(if null { "NULL" } else { "" }).monospace().color(theme.null_text))
                                    .desired_width(f32::INFINITY)
                                    .margin(egui::vec2(9.0, 6.0))
                                    .interactive(false),
                            );
                            ui.add_space(10.0);
                        }
                    }
                });
            });
        match follow {
            Some(Ok((schema, table, filters))) => self.open_filtered(from, schema, table, filters),
            Some(Err(e)) => self.toast(ctx, e, true),
            None => {}
        }
    }

    fn draw_console(&mut self, ctx: &egui::Context, theme: &Theme) {
        egui::TopBottomPanel::bottom("console")
            .resizable(true)
            .default_height(190.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme.sidebar_bg).inner_margin(Margin::symmetric(14, 10)))
            .show(ctx, |ui| {
                ui.set_min_height(ui.available_height());
                let full = ui.max_rect().expand2(egui::vec2(14.0, 10.0));
                ui.painter().hline(full.x_range(), full.top() + 0.5, Stroke::new(1.0_f32, theme.grid_line));
                ui.horizontal(|ui| {
                    ui.label(section_label("Console", theme));
                    ui.label(RichText::new(format!("{} statements", self.log.len())).size(11.0).color(theme.faint));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, theme, Kind::Ghost, None, "Clear", None).clicked() {
                            self.log.clear();
                        }
                    });
                });
                ui.add_space(4.0);
                egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    for l in &self.log {
                        ui.horizontal_top(|ui| {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 16.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 3.0, if l.ok { theme.success } else { theme.error });
                            ui.label(RichText::new(format!("{:>5} ms", l.ms)).monospace().size(11.0).color(theme.faint));
                            ui.add(
                                egui::Label::new(RichText::new(&l.sql).monospace().size(11.5).color(if l.ok { theme.sql.text } else { theme.error }))
                                    .wrap(),
                            );
                        });
                    }
                });
            });
    }

    fn draw_tab_bar(&mut self, ui: &mut egui::Ui, theme: &Theme, acts: &mut Vec<Act>) {
        if self.tabs.is_empty() {
            return;
        }
        egui::TopBottomPanel::top("tabbar")
            .exact_height(38.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme.toolbar_bg))
            .show_inside(ui, |ui| {
                let bar = ui.max_rect();
                ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0_f32, theme.grid_line_soft));
                egui::ScrollArea::horizontal().id_salt("tabs_scroll").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.add_space(8.0);
                        let n = self.tabs.len();
                        for i in 0..n {
                            let active = self.active == Some(i);
                            let dirty = match &self.tabs[i].kind {
                                TabKind::Table(t) => t.change_count() > 0,
                                _ => false,
                            };
                            let title = self.tabs[i].title();
                            let g = ui.painter().layout_job(truncate(
                                egui::text::LayoutJob::simple_singleline(
                                    title,
                                    egui::FontId::proportional(12.5),
                                    if active { theme.text } else { theme.muted },
                                ),
                                240.0 - 64.0,
                            ));
                            let w = (g.size().x + 64.0).clamp(120.0, 240.0);
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 38.0), Sense::click());
                            let tab = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.top() + 6.0), rect.max);
                            if active {
                                ui.painter().rect_filled(tab, CornerRadius { nw: 9, ne: 9, sw: 0, se: 0 }, theme.window_bg);
                                ui.painter().rect_stroke(
                                    tab.expand2(egui::vec2(0.0, 1.0)),
                                    CornerRadius { nw: 9, ne: 9, sw: 0, se: 0 },
                                    Stroke::new(1.0_f32, theme.grid_line_soft),
                                    egui::StrokeKind::Inside,
                                );
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_max(egui::pos2(tab.left() + 1.0, tab.bottom() - 1.5), egui::pos2(tab.right() - 1.0, tab.bottom() + 1.0)),
                                    0.0,
                                    theme.window_bg,
                                );
                                ui.painter().hline(
                                    egui::Rangef::new(tab.left() + 10.0, tab.right() - 10.0),
                                    tab.top() + 1.0,
                                    Stroke::new(2.0_f32, theme.accent),
                                );
                            } else if resp.hovered() {
                                ui.painter().rect_filled(tab.shrink2(egui::vec2(0.0, 2.0)), CornerRadius::same(7), theme.hover);
                            }
                            let ir = egui::Rect::from_center_size(egui::pos2(tab.left() + 18.0, tab.center().y), Vec2::splat(13.0));
                            paint_icon(
                                ui.painter(),
                                ir,
                                match self.tabs[i].kind {
                                    TabKind::Table(_) => Icon::Table,
                                    TabKind::Query(_) => Icon::Code,
                                    TabKind::Activity(_) => Icon::Activity,
                                },
                                if active { theme.accent } else { theme.faint },
                            );
                            let tx = tab.left() + 32.0;
                            ui.painter().galley(egui::pos2(tx, tab.center().y - g.size().y / 2.0), g, theme.text);
                            let close = egui::Rect::from_center_size(egui::pos2(tab.right() - 15.0, tab.center().y), egui::vec2(18.0, 18.0));
                            let hovered_close = resp.hover_pos().is_some_and(|p| close.contains(p));
                            if dirty && !hovered_close {
                                ui.painter().circle_filled(close.center(), 3.5, theme.warning);
                            } else if resp.hovered() || active {
                                if hovered_close {
                                    ui.painter().rect_filled(close, CornerRadius::same(5), theme.hover);
                                }
                                paint_icon(ui.painter(), close.shrink(5.0), Icon::Close, if hovered_close { theme.text } else { theme.faint });
                            }
                            if resp.clicked() {
                                if hovered_close {
                                    acts.push(Act::CloseTab(i));
                                } else {
                                    self.active = Some(i);
                                }
                            }
                            if resp.middle_clicked() {
                                acts.push(Act::CloseTab(i));
                            }
                        }
                        ui.add_space(4.0);
                        ui.allocate_ui(egui::vec2(30.0, 38.0), |ui| {
                            ui.add_space(5.0);
                            if icon_button_sized(ui, theme, Icon::Plus, "New SQL query  ⌘T", 26.0, false).clicked() {
                                acts.push(Act::NewQuery(String::new()));
                            }
                        });
                    });
                });
            });
    }

    fn draw_dialog(&mut self, ctx: &egui::Context, theme: &Theme, acts: &mut Vec<Act>) {
        if matches!(self.dialog, Some(Dialog::ClearHistory)) {
            return self.draw_clear_history(ctx, theme);
        }
        if matches!(self.dialog, Some(Dialog::Kill { .. })) {
            return self.draw_kill(ctx, theme);
        }
        if matches!(self.dialog, Some(Dialog::Import { .. })) {
            return self.draw_import(ctx, theme);
        }
        let Some(d) = &mut self.dialog else { return };
        let mut close = false;
        match d {
            Dialog::ClearHistory | Dialog::Kill { .. } | Dialog::Import { .. } => {}
            Dialog::Confirm { title, message, statements, drop_item, tab } => {
                modal("confirm", theme).show(ctx, |ui| {
                    ui.set_width(440.0);
                    modal_title(ui, theme, title.as_str(), message.as_str());
                    Frame::new().fill(theme.input_bg).corner_radius(8).inner_margin(Margin::same(10)).stroke(Stroke::new(1.0_f32, theme.grid_line)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for s in statements.iter() {
                            ui.label(RichText::new(s).monospace().size(12.0).color(theme.sql.text));
                        }
                    });
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, theme, Kind::Danger, None, "Run it", None).clicked() {
                                if let Some((s, n)) = drop_item.take() {
                                    if let Some(i) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Table(tt) if tt.schema == s && tt.name == n)) {
                                        acts.push(Act::CloseTab(i));
                                    }
                                }
                                let st = std::mem::take(statements);
                                let db = self.conn.database_or_default();
                                st.iter().for_each(|s| self.history.add(s, &db));
                                self.db.send(Req::Batch { tab: *tab, statements: st });
                                close = true;
                            }
                            if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                                close = true;
                            }
                        });
                    });
                });
            }
            Dialog::Column { tab, schema, table, orig, form, error, running } => {
                let statements = sql::column_statements(&qualified(schema, table), orig.as_ref(), form);
                modal("column", theme).show(ctx, |ui| {
                    ui.set_width(540.0);
                    let (title, sub) = match orig {
                        None => ("Add column".to_string(), format!("A new column in {table}.")),
                        Some(o) => (format!("Edit column {}", o.name), format!("Changes to {table} run together in one transaction.")),
                    };
                    modal_title(ui, theme, &title, &sub);
                    let fw = 380.0;
                    form_row(ui, theme, "Name", |ui| {
                        let r = ui.add(field(&mut form.name, "column_name", fw));
                        if orig.is_none() && form.name.is_empty() && !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                            r.request_focus();
                        }
                    });
                    form_row(ui, theme, "Type", |ui| {
                        ui.add(field(&mut form.data_type, "text", fw - 108.0));
                        egui::ComboBox::from_id_salt("coltype").selected_text("Common").width(100.0).show_ui(ui, |ui| {
                            for t in sql::COMMON_TYPES {
                                if ui.selectable_label(form.data_type == *t, *t).clicked() {
                                    form.data_type = t.to_string();
                                }
                            }
                        });
                    });
                    form_row(ui, theme, "Default", |ui| {
                        ui.add(field(&mut form.default, "None. SQL, such as 0, now() or 'draft'", fw));
                    });
                    form_row(ui, theme, "", |ui| {
                        ui.checkbox(&mut form.not_null, RichText::new("Required (NOT NULL)").color(theme.muted));
                    });
                    form_row(ui, theme, "Comment", |ui| {
                        ui.add(field(&mut form.comment, "Optional", fw));
                    });
                    ui.add_space(10.0);
                    Frame::new().fill(theme.input_bg).corner_radius(8).inner_margin(Margin::same(10)).stroke(Stroke::new(1.0_f32, theme.grid_line)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| match &statements {
                            Ok(st) if st.is_empty() => {
                                ui.label(RichText::new("No changes yet").size(12.0).color(theme.faint));
                            }
                            Ok(st) => {
                                for s in st {
                                    ui.label(RichText::new(format!("{s};")).monospace().size(12.0).color(theme.sql.text));
                                }
                            }
                            Err(e) => {
                                ui.label(RichText::new(e).size(12.0).color(theme.faint));
                            }
                        });
                    });
                    if let Some(e) = error {
                        ui.add_space(8.0);
                        error_box(ui, theme, e);
                    }
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let ready = matches!(&statements, Ok(st) if !st.is_empty()) && !*running;
                            let label = match (orig.is_none(), *running) {
                                (_, true) => "Saving…",
                                (true, false) => "Add column",
                                (false, false) => "Save changes",
                            };
                            ui.add_enabled_ui(ready, |ui| {
                                if button(ui, theme, Kind::Primary, None, label, None).clicked() {
                                    if let Ok(st) = &statements {
                                        let db = self.conn.database_or_default();
                                        st.iter().for_each(|s| self.history.add(s, &db));
                                        self.db.send(Req::Batch { tab: *tab, statements: st.clone() });
                                        *running = true;
                                        *error = None;
                                    }
                                }
                            });
                            if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                                close = true;
                            }
                        });
                    });
                });
            }
            Dialog::Index { tab, schema, table, columns, form, error, running } => {
                let statement = sql::create_index_statement(schema, table, form);
                modal("index", theme).show(ctx, |ui| {
                    ui.set_width(540.0);
                    modal_title(ui, theme, "Add index", &format!("A new index on {table}."));
                    let fw = 380.0;
                    form_row(ui, theme, "Columns", |ui| {
                        ui.allocate_ui(egui::vec2(fw, 30.0), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for c in columns.iter() {
                                    let pos = form.columns.iter().position(|x| x == c);
                                    let text = match pos {
                                        Some(i) => format!("{}. {c}", i + 1),
                                        None => c.clone(),
                                    };
                                    if ui.selectable_label(pos.is_some(), text).clicked() {
                                        match pos {
                                            Some(i) => {
                                                form.columns.remove(i);
                                            }
                                            None => form.columns.push(c.clone()),
                                        }
                                    }
                                }
                            });
                        });
                    });
                    form_row(ui, theme, "Name", |ui| {
                        let hint = form.suggested_name(table);
                        ui.add(field(&mut form.name, &hint, fw));
                    });
                    form_row(ui, theme, "Method", |ui| {
                        egui::ComboBox::from_id_salt("ixmethod").selected_text(form.method.as_str()).width(120.0).show_ui(ui, |ui| {
                            for m in sql::INDEX_METHODS {
                                if ui.selectable_label(form.method == *m, *m).clicked() {
                                    form.method = m.to_string();
                                }
                            }
                        });
                        ui.add_space(12.0);
                        ui.checkbox(&mut form.unique, RichText::new("Unique").color(theme.muted));
                    });
                    form_row(ui, theme, "Only rows where", |ui| {
                        ui.add(field(&mut form.where_sql, "Optional. SQL, such as deleted_at IS NULL", fw));
                    });
                    form_row(ui, theme, "", |ui| {
                        ui.checkbox(&mut form.concurrently, RichText::new("Build without blocking writes (CONCURRENTLY)").color(theme.muted));
                    });
                    if form.concurrently {
                        form_row(ui, theme, "", |ui| {
                            ui.label(RichText::new("Slower. If it fails, PostgreSQL leaves an invalid index to drop.").size(11.5).color(theme.faint));
                        });
                    }
                    ui.add_space(10.0);
                    Frame::new().fill(theme.input_bg).corner_radius(8).inner_margin(Margin::same(10)).stroke(Stroke::new(1.0_f32, theme.grid_line)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match &statement {
                            Ok(st) => ui.label(RichText::new(format!("{st};")).monospace().size(12.0).color(theme.sql.text)),
                            Err(e) => ui.label(RichText::new(e).size(12.0).color(theme.faint)),
                        };
                    });
                    if let Some(e) = error {
                        ui.add_space(8.0);
                        error_box(ui, theme, e);
                    }
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_enabled_ui(statement.is_ok() && !*running, |ui| {
                                if button(ui, theme, Kind::Primary, None, if *running { "Building…" } else { "Add index" }, None).clicked() {
                                    if let Ok(st) = &statement {
                                        self.history.add(st, &self.conn.database_or_default());
                                        self.db.send(Req::Batch { tab: *tab, statements: vec![st.clone()] });
                                        *running = true;
                                        *error = None;
                                    }
                                }
                            });
                            if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                                close = true;
                            }
                        });
                    });
                });
            }
            Dialog::Preview { sql } => {
                modal("preview", theme).show(ctx, |ui| {
                    ui.set_width(660.0);
                    modal_title(ui, theme, "Review changes", "These statements run together in one transaction when you commit.");
                    Frame::new().fill(theme.input_bg).corner_radius(8).inner_margin(Margin::same(4)).stroke(Stroke::new(1.0_f32, theme.grid_line)).show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                            let mut s = sql.clone();
                            let colors = &theme.sql;
                            let mut layouter = |ui: &egui::Ui, text: &str, wrap: f32| {
                                let mut job = sql::highlight(text, egui::FontId::monospace(12.0), colors);
                                job.wrap.max_width = wrap;
                                ui.fonts(|f| f.layout_job(job))
                            };
                            ui.add(TextEdit::multiline(&mut s).code_editor().frame(false).desired_width(f32::INFINITY).layouter(&mut layouter));
                        });
                    });
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, theme, Kind::Primary, None, "Done", None).clicked() {
                                close = true;
                            }
                            if button(ui, theme, Kind::Secondary, None, "Copy SQL", None).clicked() {
                                ui.ctx().copy_text(sql.clone());
                            }
                        });
                    });
                });
            }
            Dialog::Databases { list, filter } => {
                modal("dbs", theme).show(ctx, |ui| {
                    ui.set_width(400.0);
                    modal_title(ui, theme, "Switch database", "Open another database on this server.");
                    let r = search_field(ui, theme, filter, "Search databases", f32::INFINITY);
                    r.request_focus();
                    ui.add_space(8.0);
                    match list {
                        None => {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 90.0), Sense::hover());
                            paint_loading(ui, theme, r, "Loading databases…", 18.0);
                        }
                        Some(l) => {
                            let f = filter.to_lowercase();
                            let shown: Vec<&String> = l.iter().filter(|d| d.to_lowercase().contains(&f)).collect();
                            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                for d in &shown {
                                    let current = **d == self.conn.database_or_default();
                                    if picker_row(ui, theme, Icon::Database, d.as_str(), if current { "current" } else { "" }, current).clicked() {
                                        acts.push(Act::UseDatabase((*d).clone()));
                                        close = true;
                                    }
                                }
                            });
                            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                if let Some(d) = shown.first() {
                                    acts.push(Act::UseDatabase((*d).clone()));
                                    close = true;
                                }
                            }
                        }
                    }
                });
            }
            Dialog::OpenAnything { filter } => {
                modal("anything", theme).show(ctx, |ui| {
                    ui.set_width(520.0);
                    let r = search_field(ui, theme, filter, "Jump to a table, view or function…", f32::INFINITY);
                    r.request_focus();
                    ui.add_space(10.0);
                    let f = filter.to_lowercase();
                    let shown: Vec<&Item> = self.items.iter().filter(|i| i.name.to_lowercase().contains(&f)).take(50).collect();
                    egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                        for (n, it) in shown.iter().enumerate() {
                            let icon = match it.kind {
                                ItemKind::Table => Icon::Table,
                                ItemKind::View | ItemKind::MatView => Icon::View,
                                ItemKind::Function => Icon::Function,
                                ItemKind::Sequence => Icon::Sequence,
                            };
                            if picker_row(ui, theme, icon, &it.name, it.kind.section(), n == 0).clicked() {
                                acts.push(Act::OpenItem { item: (*it).clone(), new_tab: true, view: TableView::Data });
                                close = true;
                            }
                        }
                        if shown.is_empty() {
                            ui.label(RichText::new("No matches").color(theme.faint));
                        }
                    });
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        if let Some(it) = shown.first() {
                            acts.push(Act::OpenItem { item: (*it).clone(), new_tab: true, view: TableView::Data });
                        }
                        close = true;
                    }
                });
            }
        }
        if close {
            self.dialog = None;
        }
    }

    /// The History side panel: queries run on this connection, newest first, by day.
    fn draw_history(&mut self, ui: &mut egui::Ui, theme: &Theme, acts: &mut Vec<Act>) {
        ui.horizontal(|ui| {
            ui.label(section_label("History", theme));
            if !self.history.entries.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let r = ui.add(egui::Label::new(RichText::new("Clear…").size(11.5).color(theme.faint)).sense(Sense::click()));
                    if r.clicked() {
                        acts.push(Act::Dialog(Dialog::ClearHistory));
                    }
                    r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Forget every query run on this connection");
                });
            }
        });
        ui.add_space(6.0);
        if self.history.entries.is_empty() {
            ui.label(RichText::new("Queries you run on this connection appear here, and stay after you quit.").size(12.0).color(theme.faint));
            return;
        }
        search_field(ui, theme, &mut self.history_search, "Search history", f32::INFINITY);
        ui.add_space(6.0);
        let hits = self.history.search(&self.history_search);
        if hits.is_empty() {
            ui.label(RichText::new("No queries match.").size(12.0).color(theme.faint));
            return;
        }

        enum Row {
            Day(String),
            Entry(usize),
        }
        const DAY_H: f32 = 28.0;
        const ENTRY_H: f32 = 46.0;
        let now = history::now();
        let mut rows = Vec::with_capacity(hits.len() + 8);
        let mut last_day = String::new();
        for &i in &hits {
            let day = history::day_label(self.history.entries[i].at, now);
            if day != last_day {
                rows.push(Row::Day(day.clone()));
                last_day = day;
            }
            rows.push(Row::Entry(i));
        }
        let total: f32 = rows.iter().map(|r| if matches!(r, Row::Day(_)) { DAY_H } else { ENTRY_H }).sum();
        let current_db = self.conn.database_or_default();
        let mut remove = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_viewport(ui, |ui, view| {
            let w = ui.available_width();
            let (area, _) = ui.allocate_exact_size(egui::vec2(w, total), Sense::hover());
            let mut y = 0.0;
            for row in &rows {
                let h = if matches!(row, Row::Day(_)) { DAY_H } else { ENTRY_H };
                let rect = egui::Rect::from_min_size(area.min + egui::vec2(0.0, y), egui::vec2(w, h));
                y += h;
                if rect.max.y < area.min.y + view.min.y || rect.min.y > area.min.y + view.max.y {
                    continue;
                }
                match row {
                    Row::Day(day) => {
                        ui.painter().text(
                            egui::pos2(rect.left() + 8.0, rect.bottom() - 7.0),
                            Align2::LEFT_BOTTOM,
                            day,
                            egui::FontId::proportional(11.5),
                            theme.muted,
                        );
                    }
                    Row::Entry(i) => {
                        let e = &self.history.entries[*i];
                        let resp = ui.interact(rect, egui::Id::new(("history", e.at, *i)), Sense::click());
                        let p = ui.painter();
                        if resp.hovered() || resp.context_menu_opened() {
                            p.rect_filled(rect.shrink2(egui::vec2(0.0, 1.0)), CornerRadius::same(7), theme.hover);
                        }
                        let time = history::time_label(e.at);
                        let time_r = p.text(egui::pos2(rect.right() - 8.0, rect.top() + 7.0), Align2::RIGHT_TOP, &time, egui::FontId::proportional(10.5), theme.faint);
                        let other_db = e.db != current_db && !e.db.is_empty();
                        if other_db {
                            text_trunc(p, egui::pos2(rect.right() - 8.0, time_r.bottom() + 3.0), Align2::RIGHT_TOP, e.db.clone(), egui::FontId::proportional(10.5), theme.faint, 72.0);
                        }
                        let text_w = (rect.width() - 16.0 - if other_db { 80.0 } else { time_r.width() + 8.0 }).max(20.0);
                        let flat: String = e.sql.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
                        let mut job = egui::text::LayoutJob::simple(flat, egui::FontId::monospace(11.0), theme.text, text_w);
                        job.wrap.max_rows = 2;
                        let g = p.layout_job(job);
                        p.galley(rect.min + egui::vec2(8.0, 7.0), g, theme.text);
                        if resp.double_clicked() {
                            acts.push(Act::NewQuery(e.sql.clone()));
                        }
                        let resp = resp.on_hover_ui(|ui| {
                            ui.set_max_width(460.0);
                            let lines: Vec<&str> = e.sql.lines().collect();
                            let mut shown = lines.iter().take(24).copied().collect::<Vec<_>>().join("\n");
                            if lines.len() > 24 {
                                shown.push_str(&format!("\n… {} more lines", lines.len() - 24));
                            }
                            ui.label(RichText::new(shown).monospace().size(11.5).color(theme.text));
                            ui.add_space(4.0);
                            let day = history::day_label(e.at, now);
                            let when = if day == "Today" || day == "Yesterday" { format!("{day} at {time}") } else { format!("{day}, {time}") };
                            ui.label(RichText::new(format!("{when} on {}", e.db)).size(11.5).color(theme.muted));
                            ui.label(RichText::new("Double-click to open in a new query").size(11.5).color(theme.faint));
                        });
                        resp.context_menu(|ui| {
                            if ui.button("Open in new query").clicked() {
                                acts.push(Act::NewQuery(e.sql.clone()));
                                ui.close_menu();
                            }
                            if ui.button("Copy SQL").clicked() {
                                ui.ctx().copy_text(e.sql.clone());
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("Remove from history").clicked() {
                                remove = Some(*i);
                                ui.close_menu();
                            }
                        });
                    }
                }
            }
        });
        if let Some(i) = remove {
            self.history.remove(i);
        }
    }

    fn draw_kill(&mut self, ctx: &egui::Context, theme: &Theme) {
        let Some(Dialog::Kill { tab, session }) = &self.dialog else { return };
        let (tab, s) = (*tab, session.clone());
        let mut close = false;
        let mut kill = false;
        modal("kill", theme).show(ctx, |ui| {
            ui.set_width(460.0);
            modal_title(ui, theme, &format!("Kill session {}?", s.pid), &activity::kill_message(&s));
            if !s.query.is_empty() {
                Frame::new().fill(theme.input_bg).corner_radius(8).inner_margin(Margin::same(10)).stroke(Stroke::new(1.0_f32, theme.grid_line)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let text: String = s.query.lines().take(8).collect::<Vec<_>>().join("\n");
                    ui.label(RichText::new(text).monospace().size(12.0).color(theme.sql.text));
                });
                ui.add_space(18.0);
            }
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, theme, Kind::Danger, None, "Kill session", None).clicked() {
                        kill = true;
                    }
                    if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                        close = true;
                    }
                });
            });
        });
        if kill {
            if let Some(Tab { kind: TabKind::Activity(t), .. }) = self.tabs.iter_mut().find(|t| t.id == tab) {
                t.signal(s.pid, true);
            }
            close = true;
        }
        if close {
            self.dialog = None;
        }
    }

    fn draw_import(&mut self, ctx: &egui::Context, theme: &Theme) {
        let Some(Dialog::Import { tab, schema, table, form, error }) = &mut self.dialog else { return };
        let mut close = false;
        let mut start = std::env::var_os("TABLEMUX_TEST_IMPORT_RUN").is_some() && error.is_none();
        let mut sep_change = None;
        let problems = form.problems();
        modal("import", theme).show(ctx, |ui| {
            ui.set_width(700.0);
            let sub = format!("{} · {}", form.sample.name(), import::size_label(form.sample.size));
            modal_title(ui, theme, &format!("Import into {table}"), &sub);
            ui.horizontal(|ui| {
                let mut sep = form.sample.sep;
                if segmented(ui, theme, &mut sep, &import::SEPARATORS) {
                    sep_change = Some(sep);
                }
                ui.add_space(14.0);
                let mut header = form.header;
                if ui.checkbox(&mut header, RichText::new("First row has column names").color(theme.muted)).changed() {
                    form.set_header(header);
                }
            });

            // each file column, its first value, and where it goes
            ui.add_space(16.0);
            ui.label(section_label("Columns", theme));
            ui.add_space(6.0);
            let names = form.file_columns();
            let first = form.data().first().cloned().unwrap_or_default();
            let targets = form.targets();
            let fixed = |ui: &mut egui::Ui, w: f32, text: RichText| {
                ui.allocate_ui_with_layout(egui::vec2(w, 26.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_width(w);
                    ui.add(egui::Label::new(text).truncate());
                });
            };
            egui::ScrollArea::vertical().id_salt("import-map").max_height(230.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    ui.horizontal(|ui| {
                        fixed(ui, 210.0, RichText::new(name).size(13.0).color(theme.text));
                        let sample = match first.get(i).map(import::Field::text) {
                            Some(Some(v)) => RichText::new(v.replace(['\n', '\r'], " ")).monospace().size(11.5).color(theme.muted),
                            _ => RichText::new("NULL").monospace().size(11.5).italics().color(theme.null_text),
                        };
                        fixed(ui, 190.0, sample);
                        let (r, _) = ui.allocate_exact_size(egui::vec2(28.0, 26.0), Sense::hover());
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, "→", egui::FontId::proportional(14.0), theme.faint);
                        let current = form.map.get(i).copied().flatten();
                        let shown = match current {
                            Some(j) => RichText::new(&form.columns[j].name).color(theme.text),
                            None => RichText::new("Skip").color(theme.faint),
                        };
                        egui::ComboBox::from_id_salt(("import-col", i)).selected_text(shown).width(220.0).height(320.0).show_ui(ui, |ui| {
                            if ui.selectable_label(current.is_none(), "Skip").clicked() {
                                form.map[i] = None;
                            }
                            for &j in &targets {
                                let c = &form.columns[j];
                                let mut job = egui::text::LayoutJob::default();
                                job.append(&c.name, 0.0, egui::TextFormat { font_id: egui::FontId::proportional(13.0), color: theme.text, ..Default::default() });
                                job.append(&format!("  {}", c.data_type), 0.0, egui::TextFormat { font_id: egui::FontId::proportional(11.5), color: theme.faint, ..Default::default() });
                                if ui.selectable_label(current == Some(j), job).clicked() {
                                    form.map[i] = Some(j);
                                }
                            }
                        });
                    });
                }
            });

            // the first rows as they will land
            let cols: Vec<(usize, String)> = form.map.iter().enumerate().filter_map(|(i, m)| m.map(|j| (i, form.columns[j].name.clone()))).collect();
            let rows: Vec<_> = form.data().iter().take(5).cloned().collect();
            if !cols.is_empty() && !rows.is_empty() {
                ui.add_space(16.0);
                ui.label(section_label("Preview", theme));
                ui.add_space(6.0);
                Frame::new().fill(theme.input_bg).corner_radius(8).inner_margin(Margin::symmetric(12, 8)).stroke(Stroke::new(1.0_f32, theme.grid_line)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::horizontal().id_salt("import-preview").show(ui, |ui| {
                        egui::Grid::new("import-preview-grid").striped(false).spacing([22.0, 5.0]).show(ui, |ui| {
                            for (_, c) in &cols {
                                ui.label(RichText::new(c).size(11.5).strong().color(theme.muted));
                            }
                            ui.end_row();
                            for rec in &rows {
                                for (i, _) in &cols {
                                    match rec.get(*i).map(import::Field::text) {
                                        Some(Some(v)) => ui.label(RichText::new(short(&v.replace(['\n', '\r'], " "), 28)).monospace().size(11.5).color(theme.text)),
                                        _ => ui.label(RichText::new("NULL").monospace().size(11.5).italics().color(theme.null_text)),
                                    };
                                }
                                ui.end_row();
                            }
                        });
                    });
                });
            }

            ui.add_space(12.0);
            for p in &problems {
                ui.label(RichText::new(p).size(12.0).color(theme.error));
            }
            if let Some(e) = error.as_ref() {
                ui.add_space(4.0);
                error_box(ui, theme, e);
            }
            if problems.is_empty() && error.is_none() {
                ui.label(RichText::new("The rows go in as one statement: if one fails, nothing is imported.").size(12.0).color(theme.faint));
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(problems.is_empty(), |ui| {
                        if button(ui, theme, Kind::Primary, None, "Import", None).clicked() {
                            start = true;
                        }
                    });
                    if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                        close = true;
                    }
                });
            });
        });
        if let Some(sep) = sep_change {
            match form.set_separator(sep) {
                Ok(()) => *error = None,
                Err(e) => *error = Some(e),
            }
        }
        if start && problems.is_empty() {
            let spec = form.spec();
            let size = spec.size;
            self.db.send(Req::Import { tab: *tab, schema: schema.clone(), table: table.clone(), spec });
            let tab = *tab;
            if let Some(Dialog::Import { form, .. }) = self.dialog.take() {
                if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tabs.iter_mut().find(|t| t.id == tab) {
                    t.import = Some((0, 0, size));
                    t.import_form = Some(form);
                }
            }
            return;
        }
        if close {
            self.dialog = None;
        }
    }

    fn draw_clear_history(&mut self, ctx: &egui::Context, theme: &Theme) {
        let mut close = false;
        let n = self.history.entries.len();
        modal("clear_history", theme).show(ctx, |ui| {
            ui.set_width(400.0);
            let what = if n == 1 { "the 1 query".to_string() } else { format!("the {} queries", group(n as i64)) };
            modal_title(ui, theme, "Clear history?", &format!("This forgets {what} run on {}. It can't be undone.", self.conn.display_name()));
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, theme, Kind::Danger, None, "Clear history", None).clicked() {
                        self.history.clear();
                        self.history_search.clear();
                        close = true;
                    }
                    if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                        close = true;
                    }
                });
            });
        });
        if close {
            self.dialog = None;
        }
    }

    fn draw_toast(&mut self, ctx: &egui::Context, theme: &Theme) {
        let Some((msg, err, until)) = &self.toast else { return };
        let now = ctx.input(|i| i.time);
        if now > *until {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        let mut reveal = false;
        egui::Area::new(egui::Id::new("toast"))
            .anchor(Align2::CENTER_BOTTOM, [0.0, -60.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(theme.elevated)
                    .stroke(Stroke::new(1.0_f32, if *err { alpha(theme.error, 120) } else { theme.grid_line }))
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(14, 10))
                    .shadow(egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(if theme.dark { 140 } else { 45 }) })
                    .show(ui, |ui| {
                        ui.set_max_width(560.0);
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::hover());
                            let color = if *err { theme.error } else { theme.success };
                            ui.painter().circle_filled(r.center(), 8.0, alpha(color, 40));
                            paint_icon(ui.painter(), r.shrink(4.0), if *err { Icon::Close } else { Icon::Check }, color);
                            ui.label(RichText::new(msg.as_str()).size(12.5).color(theme.text));
                            if let Some(path) = &self.toast_file {
                                ui.add_space(6.0);
                                if button(ui, theme, Kind::Secondary, None, if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" }, None).clicked() {
                                    reveal_file(path);
                                    reveal = true;
                                }
                            }
                        });
                    });
            });
        if reveal {
            self.toast = None;
            self.toast_file = None;
        }
    }
}

/// Fill the four corners outside a rounded rectangle with `bg`, so whatever was drawn
/// inside `rect` ends exactly at its rounded edge.
fn paint_corner_masks(p: &egui::Painter, rect: egui::Rect, rad: f32, bg: Color32) {
    let corners = [
        (rect.left_top(), egui::pos2(rect.left() + rad, rect.top() + rad), 180.0_f32),
        (rect.right_top(), egui::pos2(rect.right() - rad, rect.top() + rad), 270.0),
        (rect.right_bottom(), egui::pos2(rect.right() - rad, rect.bottom() - rad), 0.0),
        (rect.left_bottom(), egui::pos2(rect.left() + rad, rect.bottom() - rad), 90.0),
    ];
    for (corner, center, start) in corners {
        // fan from the corner point along the quarter circle
        let mut pts = vec![corner];
        for i in 0..=10 {
            let a = (start + i as f32 * 9.0).to_radians();
            pts.push(center + egui::vec2(a.cos(), a.sin()) * rad);
        }
        let mut mesh = egui::epaint::Mesh::default();
        for pt in &pts {
            mesh.colored_vertex(*pt, bg);
        }
        for i in 1..pts.len() as u32 - 1 {
            mesh.add_triangle(0, i, i + 1);
        }
        p.add(mesh);
    }
}

/// Turns a click in the activity tab `tab` into a workspace action.
fn activity_act(tab: u64, a: activity::Action) -> Act {
    match a {
        activity::Action::Kill(session) => Act::Dialog(Dialog::Kill { tab, session }),
        activity::Action::Open(sql) => Act::NewQuery(sql),
        activity::Action::Copy(s) => Act::Copy(s),
        activity::Action::Toast(m, e) => Act::Toast(m, e),
    }
}

/// Testing aid: once the list is loaded, TABLEMUX_TEST_ACTIVITY=kill asks to kill the
/// first blocking session and "select" selects it.
fn test_kill(t: &mut ActivityTab, tab: u64) -> Option<Dialog> {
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

/// A spinner with a short label under it, centered in `rect`.
fn paint_loading(ui: &egui::Ui, theme: &Theme, rect: egui::Rect, label: &str, size: f32) {
    let g = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(12.5), theme.muted);
    let gap = 12.0;
    let total = size + gap + g.size().y;
    let top = rect.center().y - total / 2.0;
    let spin = egui::Rect::from_center_size(egui::pos2(rect.center().x, top + size / 2.0), Vec2::splat(size));
    egui::Spinner::new().size(size).color(theme.accent).paint_at(ui, spin);
    ui.painter().galley(egui::pos2(rect.center().x - g.size().x / 2.0, top + size + gap), g, theme.muted);
    ui.ctx().request_repaint();
}

fn picker_row(ui: &mut egui::Ui, theme: &Theme, icon: Icon, text: &str, right: &str, highlight: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::click());
    if resp.hovered() || highlight {
        ui.painter().rect_filled(rect, CornerRadius::same(8), if resp.hovered() { theme.accent_soft } else { theme.hover });
    }
    paint_icon(ui.painter(), egui::Rect::from_center_size(egui::pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(14.0)), icon, theme.accent);
    ui.painter().text(egui::pos2(rect.left() + 36.0, rect.center().y), Align2::LEFT_CENTER, text, egui::FontId::proportional(13.5), theme.text);
    if !right.is_empty() {
        ui.painter().text(egui::pos2(rect.right() - 12.0, rect.center().y), Align2::RIGHT_CENTER, right, egui::FontId::proportional(11.5), theme.faint);
    }
    resp
}

fn grid_nav(ctx: &egui::Context, g: &mut GridState, rows: usize, cols: usize) {
    if rows == 0 || g.editing.is_some() {
        return;
    }
    ctx.input(|i| {
        // ⇧ with ↑/↓ grows the selection instead of moving it.
        let go = |g: &mut GridState, r: usize| {
            if i.modifiers.shift {
                g.extend_to(r);
            } else {
                g.select_one(r);
            }
            g.scroll_to = Some(r);
        };
        if i.key_pressed(Key::ArrowDown) {
            go(g, g.row.map(|r| (r + 1).min(rows - 1)).unwrap_or(0));
        }
        if i.key_pressed(Key::ArrowUp) {
            go(g, g.row.map(|r| r.saturating_sub(1)).unwrap_or(0));
        }
        if cols > 0 && i.key_pressed(Key::ArrowRight) {
            g.col = Some(g.col.map(|c| (c + 1).min(cols - 1)).unwrap_or(0));
            if g.row.is_none() {
                g.select_one(0);
            }
        }
        if cols > 0 && i.key_pressed(Key::ArrowLeft) {
            g.col = Some(g.col.map(|c| c.saturating_sub(1)).unwrap_or(0));
            if g.row.is_none() {
                g.select_one(0);
            }
        }
    });
}

/// Testing aid: TABLEMUX_TEST_SELECT=<first>-<last> selects those rows (0-based) when a
/// table loads; TABLEMUX_TEST_BULK=<column>=<value> then sets that column in all of them.
/// Testing aid: TABLEMUX_TEST_FOLLOW follows a link from the focused row of the first table
/// that loads, once: a column name follows its foreign key, "<table" opens `table`'s rows
/// that reference this one.
/// Testing aid: TABLEMUX_TEST_EXPORT exports the first table once it loads; "slow"
/// sleeps a little per row so the progress can be seen.
fn test_export_once() -> bool {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    std::env::var_os("TABLEMUX_TEST_EXPORT").is_some() && !DONE.swap(true, std::sync::atomic::Ordering::Relaxed)
}

fn test_slow_export(select: String) -> String {
    if std::env::var("TABLEMUX_TEST_EXPORT").as_deref() == Ok("slow") {
        format!("SELECT e.* FROM ({select}) e WHERE pg_sleep(0.0005)::text = ''")
    } else {
        select
    }
}

/// Testing aid: TABLEMUX_TEST_IMPORT=<file> opens the import form for the first table
/// once it loads; TABLEMUX_TEST_IMPORT_RUN=1 also starts it.
fn test_import_once() -> Option<PathBuf> {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let path = std::env::var_os("TABLEMUX_TEST_IMPORT")?;
    (!DONE.swap(true, std::sync::atomic::Ordering::Relaxed)).then(|| PathBuf::from(path))
}

/// `s` cut to `n` characters, with an ellipsis when cut.
fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

/// Asks for a CSV file to import.
fn pick_csv() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TABLEMUX_TEST_IMPORT") {
        return Some(PathBuf::from(p));
    }
    let mut d = rfd::FileDialog::new().set_title("Import a CSV file").add_filter("CSV or text", &["csv", "tsv", "txt"]);
    if let Some(dir) = dirs::download_dir() {
        d = d.set_directory(dir);
    }
    d.pick_file()
}

fn test_follow(t: &TableTab) -> Option<(String, String, Vec<Filter>)> {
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

fn apply_test_selection(t: &mut TableTab) {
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
fn result_rows_tsv(res: &QueryResult, rows: &[usize]) -> String {
    rows.iter()
        .filter_map(|&r| res.rows.get(r))
        .map(|row| row.iter().map(|v| v.clone().unwrap_or_else(|| "NULL".into())).collect::<Vec<_>>().join("\t"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn cell_text(c: &Cell) -> String {
    match c {
        Cell::Null => "NULL".into(),
        Cell::Default => "DEFAULT".into(),
        Cell::Text(s) => s.clone(),
    }
}

fn cell_text_raw(c: &Cell) -> String {
    match c {
        Cell::Text(s) => s.clone(),
        _ => String::new(),
    }
}

fn is_numeric_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    ["integer", "bigint", "smallint", "numeric", "real", "double", "decimal", "money", "serial", "oid"]
        .iter()
        .any(|k| t.starts_with(k))
}

// ===================================================================== table tab

impl TableTab {
    fn new(item: &Item, view: TableView, limit: u32) -> TableTab {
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
            select_first: false,
            export: None,
            import: None,
            import_form: None,
        }
    }

    fn row_count(&self) -> usize {
        self.result.rows.len() + self.new_rows.len()
    }

    /// Filters on `fk`'s other table that find the rows row `r` links to, or None when part
    /// of the key is NULL (such a row links to nothing).
    fn link_filters(&self, r: usize, fk: &ForeignKey) -> Option<Vec<Filter>> {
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

    fn change_count(&self) -> usize {
        self.edits.len() + self.deleted.len() + self.new_rows.len()
    }

    fn cell(&self, r: usize, c: usize) -> (Cell, Mark) {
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

    fn set_value(&mut self, r: usize, c: usize, v: Option<String>) {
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
    fn set_values(&mut self, rows: &[usize], c: usize, v: Option<String>) {
        for &r in rows {
            if r < self.row_count() && !self.deleted.contains(&r) {
                self.set_value(r, c, v.clone());
            }
        }
    }

    /// Marks the rows for deletion, or restores them when every one is already marked.
    /// New, unsaved rows are simply removed.
    fn toggle_delete_rows(&mut self, rows: &[usize]) {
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

    fn add_row(&mut self) {
        let nc = self.result.columns.len();
        self.new_rows.push(vec![Cell::Default; nc]);
        let r = self.row_count() - 1;
        self.grid.select_one(r);
        self.grid.col = Some(0);
        self.grid.scroll_to = Some(r);
        self.details_rows.clear();
    }

    /// Duplicates each row and selects the copies.
    fn duplicate_rows(&mut self, rows: &[usize]) {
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
    fn rows_tsv(&self, rows: &[usize]) -> String {
        rows.iter()
            .map(|&r| (0..self.result.columns.len()).map(|c| cell_text(&self.cell(r, c).0)).collect::<Vec<_>>().join("\t"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn duplicate_row(&mut self, r: usize) {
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

    fn where_for_row(&self, r: usize) -> Result<String, String> {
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

    fn change_statements(&self) -> Result<Vec<String>, String> {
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

    fn row_as_insert(&self, r: usize) -> String {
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

fn draw_empty_workspace(ui: &mut egui::Ui, theme: &Theme, acts: &mut Vec<Act>) {
    ui.add_space(ui.available_height() * 0.22);
    ui.vertical_centered(|ui| {
        crate::icon::mark(ui, 52.0, theme.faint);
        ui.add_space(18.0);
        ui.label(RichText::new("Pick a table to start").size(19.0).strong().color(theme.text));
        ui.add_space(6.0);
        ui.label(RichText::new("Choose something on the left, or write a query.").color(theme.muted));
        ui.add_space(18.0);
        ui.scope(|ui| {
            ui.set_max_width(180.0);
            if button(ui, theme, Kind::Primary, Some(Icon::Code), "New SQL query", Some("⌘T")).clicked() {
                acts.push(Act::NewQuery(String::new()));
            }
        });
        ui.add_space(30.0);
        let keys = [
            ("⌘ P", "Open anything"),
            ("⌘ ↩", "Run statement"),
            ("⌘ S", "Commit changes"),
            ("⌘ F", "Filter rows"),
            ("⌘ K", "Switch database"),
        ];
        let cap = if cfg!(target_os = "macos") { 52.0 } else { 84.0 };
        for (k, d) in keys {
            let k = crate::theme::keys(k);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 198.0 - cap).max(0.0) / 2.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(cap, 24.0), Sense::hover());
                ui.painter().rect_filled(r.shrink2(egui::vec2(2.0, 1.0)), CornerRadius::same(6), theme.header_bg);
                ui.painter().rect_stroke(r.shrink2(egui::vec2(2.0, 1.0)), CornerRadius::same(6), Stroke::new(1.0_f32, theme.grid_line), egui::StrokeKind::Inside);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, k, egui::FontId::proportional(12.0), theme.muted);
                ui.add_space(8.0);
                ui.label(RichText::new(d).size(12.5).color(theme.muted));
            });
            ui.add_space(2.0);
        }
    });
}

/// Where saved connections and their passwords are kept, for the connection form.
fn saved_where() -> &'static str {
    match (cfg!(target_os = "macos"), crate::secrets::available()) {
        (true, true) => "Saved on this Mac. Passwords go in your Keychain.",
        (true, false) => "Saved on this Mac. Passwords stay in a private file.",
        (false, true) => "Saved on this computer. Passwords go in your keyring.",
        (false, false) => "Saved on this computer. Passwords stay in a private file.",
    }
}

/// Shows `path` in the system's file manager.
fn reveal_file(path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    // xdg-open can't select a file, so it opens the folder holding it
    #[cfg(not(target_os = "macos"))]
    if let Some(dir) = path.parent() {
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

fn bar_frame(theme: &Theme) -> Frame {
    Frame::new().fill(theme.header_bg).inner_margin(Margin::symmetric(10, 5))
}

fn bar_line_top(ui: &egui::Ui, theme: &Theme) {
    let r = ui.max_rect().expand2(egui::vec2(10.0, 5.0));
    ui.painter().hline(r.x_range(), r.top() + 0.5, Stroke::new(1.0_f32, theme.grid_line_soft));
}

fn bar_line_bottom(ui: &egui::Ui, theme: &Theme, pad: egui::Vec2) {
    let r = ui.max_rect().expand2(pad);
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0_f32, theme.grid_line_soft));
}

fn vsep(ui: &mut egui::Ui, theme: &Theme) {
    let (sep, _) = ui.allocate_exact_size(egui::vec2(9.0, 18.0), Sense::hover());
    ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(1.0_f32, theme.grid_line));
}

/// Left group of a table tab's bottom bar: view switch and row buttons.
fn table_bar_left(ui: &mut egui::Ui, theme: &Theme, t: &mut TableTab, id: u64, acts: &mut Vec<Act>) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let mut v = t.view;
    let opts: Vec<(TableView, &str)> = if t.kind == ItemKind::Sequence {
        vec![(TableView::Data, "Data")]
    } else {
        vec![(TableView::Data, "Data"), (TableView::Structure, "Structure")]
    };
    if segmented(ui, theme, &mut v, &opts) {
        t.view = v;
        if v == TableView::Structure && t.structure.is_none() && !t.structure_loading {
            acts.push(Act::LoadStructure(id));
        }
    }
    if t.view == TableView::Data {
        vsep(ui, theme);
        let editable = t.kind.editable();
        ui.add_enabled_ui(editable, |ui| {
            if button(ui, theme, Kind::Ghost, Some(Icon::Plus), "Row", None).on_hover_text("Add a new row").clicked() {
                t.add_row();
            }
        });
        let selected = t.grid.selected_rows(t.row_count());
        ui.add_enabled_ui(editable && !selected.is_empty(), |ui| {
            let tip = if selected.len() > 1 {
                format!("Delete the {} selected rows  ⌫", selected.len())
            } else {
                "Delete the selected row  ⌫".to_string()
            };
            if button(ui, theme, Kind::Ghost, Some(Icon::Minus), "Row", None).on_hover_text(tip).clicked() {
                t.toggle_delete_rows(&selected);
            }
        });
    }
}

/// Right group of a table tab's bottom bar, laid out right to left: paging, filter,
/// export, reload and timing.
fn table_bar_right(ui: &mut egui::Ui, theme: &Theme, t: &mut TableTab, id: u64, acts: &mut Vec<Act>) {
    ui.spacing_mut().item_spacing.x = 2.0;
    if t.view == TableView::Data {
        let next_ok = t.result.rows.len() as u64 >= t.limit as u64;
        ui.add_enabled_ui(next_ok, |ui| {
            if icon_button_sized(ui, theme, Icon::ChevronRight, "Next page", 28.0, false).clicked() {
                t.offset += t.limit as u64;
                acts.push(Act::LoadData(id));
            }
        });
        let first = if t.result.rows.is_empty() { 0 } else { t.offset + 1 };
        let last = t.offset + t.result.rows.len() as u64;
        let total = match t.total {
            Some(n) if t.estimated => format!(" of ~{}", group(n)),
            Some(n) => format!(" of {}", group(n)),
            None => String::new(),
        };
        let text = if t.result.rows.is_empty() && t.offset == 0 {
            "0 rows".to_string()
        } else {
            format!("{}–{}{}", group(first as i64), group(last as i64), total)
        };
        let g = ui.painter().layout_no_wrap(text, egui::FontId::monospace(11.5), theme.muted);
        let (pr, presp) = ui.allocate_exact_size(egui::vec2(g.size().x + 16.0, 28.0), Sense::click());
        if presp.hovered() {
            ui.painter().rect_filled(pr, CornerRadius::same(6), theme.hover);
        }
        ui.painter().galley(egui::pos2(pr.left() + 8.0, pr.center().y - g.size().y / 2.0), g, theme.muted);
        let presp = presp.on_hover_text("Change the page size or offset");
        if presp.clicked() {
            t.paging_open = !t.paging_open;
            t.paging_text = (t.limit.to_string(), t.offset.to_string());
        }
        ui.add_enabled_ui(t.offset > 0, |ui| {
            if icon_button_sized(ui, theme, Icon::ChevronLeft, "Previous page", 28.0, false).clicked() {
                t.offset = t.offset.saturating_sub(t.limit as u64);
                acts.push(Act::LoadData(id));
            }
        });
        vsep(ui, theme);
        let active_filters = t.filters.iter().filter(|f| f.enabled).count();
        let applied = !t.applied_where.is_empty();
        let fresp = icon_button_sized(ui, theme, Icon::Filter, "Filter rows  ⌘F", 28.0, t.show_filters || applied);
        if applied && active_filters > 0 {
            ui.painter().circle_filled(fresp.rect.right_top() + egui::vec2(-6.0, 6.0), 3.5, theme.accent);
        }
        if fresp.clicked() {
            t.show_filters = !t.show_filters;
            if t.show_filters && t.filters.is_empty() {
                t.filters.push(Filter::default());
            }
        }
        if let Some((rows, bytes, size)) = t.import {
            if icon_button_sized(ui, theme, Icon::Stop, "Stop the import", 28.0, false).clicked() {
                acts.push(Act::Cancel);
            }
            ui.add_space(4.0);
            let pct = if size > 0 { (bytes as f64 / size as f64 * 100.0).min(100.0) } else { 0.0 };
            let full = format!("Importing {} rows · {pct:.0}%", group(rows as i64));
            let room = ui.available_width() - 60.0;
            let width = |s: &str| s.chars().count() as f32 * 6.7;
            let text = [full.clone(), format!("{pct:.0}%")].into_iter().find(|t| width(t) <= room);
            if let Some(t) = text {
                ui.label(RichText::new(t).monospace().size(11.0).color(theme.muted)).on_hover_text(&full);
                ui.add_space(4.0);
            }
            ui.add(egui::Spinner::new().size(14.0).color(theme.accent)).on_hover_text(&full);
        } else if let Some((rows, bytes)) = t.export {
            // laid out right to left: stop, progress, spinner
            if icon_button_sized(ui, theme, Icon::Stop, "Stop the export", 28.0, false).clicked() {
                acts.push(Act::Cancel);
            }
            ui.add_space(4.0);
            let mb = bytes as f64 / 1_048_576.0;
            let full = format!("Exporting {} rows · {mb:.1} MB", group(rows as i64));
            // as much as fits next to the pager; the rest on hover
            let room = ui.available_width() - 60.0;
            let width = |s: &str| s.chars().count() as f32 * 6.7;
            let text = [full.clone(), format!("{} rows", group(rows as i64))].into_iter().find(|t| width(t) <= room);
            if let Some(t) = text {
                ui.label(RichText::new(t).monospace().size(11.0).color(theme.muted)).on_hover_text(&full);
                ui.add_space(4.0);
            }
            ui.add(egui::Spinner::new().size(14.0).color(theme.accent)).on_hover_text(&full);
        } else {
            let tip = if t.applied_where.is_empty() {
                "Export every row as CSV to Downloads"
            } else {
                "Export every row that matches the filters as CSV to Downloads"
            };
            if icon_button_sized(ui, theme, Icon::Export, tip, 28.0, false).clicked() {
                acts.push(Act::ExportCsv(id));
            }
            if t.kind == ItemKind::Table && icon_button_sized(ui, theme, Icon::Import, "Import rows from a CSV file (or drop one here)", 28.0, false).clicked() {
                acts.push(Act::ImportCsv { tab: id, path: None });
            }
        }
        if icon_button_sized(ui, theme, Icon::Refresh, "Reload  ⌘R", 28.0, false).clicked() {
            acts.push(Act::LoadData(id));
        }
        if t.loading {
            ui.add(egui::Spinner::new().size(14.0).color(theme.accent));
        } else if t.elapsed_ms > 0 {
            ui.label(RichText::new(format!("{} ms", t.elapsed_ms)).monospace().size(11.0).color(theme.faint));
        }
        if t.paging_open {
            egui::Window::new("Paging")
                .id(egui::Id::new(("paging", id)))
                .title_bar(false)
                .resizable(false)
                .frame(Frame::popup(ui.style()).inner_margin(Margin::same(14)))
                // above the range button, right edges lined up
                .pivot(Align2::RIGHT_BOTTOM)
                .fixed_pos(pr.right_top() - egui::vec2(0.0, 6.0))
                .show(ui.ctx(), |ui| {
                    ui.set_width(196.0);
                    ui.label(section_label("Paging", theme));
                    ui.add_space(8.0);
                    let default_limit = crate::model::DEFAULT_ROW_LIMIT.to_string();
                    let (limit, offset) = &mut t.paging_text;
                    for (label, text, hint) in [("Limit", limit, default_limit.as_str()), ("Offset", offset, "0")] {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).color(theme.muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(field(text, hint, 96.0).horizontal_align(Align::RIGHT));
                            });
                        });
                        ui.add_space(4.0);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, theme, Kind::Primary, None, "Apply", None).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            t.limit = t.paging_text.0.trim().parse().unwrap_or(t.limit).max(1);
                            t.offset = t.paging_text.1.trim().parse().unwrap_or(t.offset);
                            t.paging_open = false;
                            acts.push(Act::LoadData(id));
                        }
                        if button(ui, theme, Kind::Ghost, None, "Cancel", None).clicked() {
                            t.paging_open = false;
                        }
                    }));
                });
        }
    } else if icon_button_sized(ui, theme, Icon::Refresh, "Reload structure", 28.0, false).clicked() {
        acts.push(Act::LoadStructure(id));
    }
}

fn draw_table_tab(ui: &mut egui::Ui, theme: &Theme, t: &mut TableTab, id: u64, _items: &[Item], acts: &mut Vec<Act>) {
    // Bottom bar. When the two groups don't fit on one line (measured on the previous
    // frame), the paging group moves to a second line instead of overlapping.
    let widths_id = egui::Id::new(("bottom-widths", id));
    let (lw, rw, was_two): (f32, f32, bool) = ui.data(|d| d.get_temp(widths_id)).unwrap_or((0.0, 0.0, false));
    let inner = ui.available_width() - 20.0;
    // a little slack before going back to one line, so a changing timing label can't flip it
    let two_rows = lw + rw + if was_two { 56.0 } else { 16.0 } > inner;
    egui::TopBottomPanel::bottom(egui::Id::new(("bottom", id)))
        .exact_height(if two_rows { 76.0 } else { 42.0 })
        .show_separator_line(false)
        .frame(bar_frame(theme))
        .show_inside(ui, |ui| {
            bar_line_top(ui, theme);
            let (l, r) = if two_rows {
                ui.spacing_mut().item_spacing.y = 4.0;
                let w = ui.available_width();
                let l = ui
                    .allocate_ui_with_layout(egui::vec2(w, 30.0), Layout::left_to_right(Align::Center), |ui| {
                        table_bar_left(ui, theme, t, id, acts);
                        ui.min_rect().width()
                    })
                    .inner;
                let r = ui
                    .allocate_ui_with_layout(egui::vec2(w, 30.0), Layout::right_to_left(Align::Center), |ui| {
                        table_bar_right(ui, theme, t, id, acts);
                        ui.min_rect().width()
                    })
                    .inner;
                (l, r)
            } else {
                ui.horizontal_centered(|ui| {
                    let l = ui
                        .scope(|ui| {
                            table_bar_left(ui, theme, t, id, acts);
                            ui.min_rect().width()
                        })
                        .inner;
                    let r = ui
                        .with_layout(Layout::right_to_left(Align::Center), |ui| {
                            table_bar_right(ui, theme, t, id, acts);
                            ui.min_rect().width()
                        })
                        .inner;
                    (l, r)
                })
                .inner
            };
            if (l - lw).abs() > 0.5 || (r - rw).abs() > 0.5 || two_rows != was_two {
                ui.data_mut(|d| d.insert_temp(widths_id, (l, r, two_rows)));
                ui.ctx().request_repaint();
            }
        });

    // Pending changes get their own bar above the bottom bar, so a long list of bulk
    // changes never squeezes the paging controls.
    let n = t.change_count();
    if t.view == TableView::Data && n > 0 {
        egui::TopBottomPanel::bottom(egui::Id::new(("changes", id)))
            .exact_height(40.0)
            .show_separator_line(false)
            .frame(bar_frame(theme))
            .show_inside(ui, |ui| {
                bar_line_top(ui, theme);
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let label = format!("{n} change{}", if n == 1 { "" } else { "s" });
                    let w = ui.painter().layout_no_wrap(label.clone(), egui::FontId::proportional(11.5), theme.warning).size().x + 24.0;
                    let (r, _) = ui.allocate_exact_size(egui::vec2(w, 24.0), Sense::hover());
                    chip(ui.painter(), egui::pos2(r.left(), r.center().y), &label, theme.warning, alpha(theme.warning, 34), 11.5);
                    // Review + Discard + Commit need about 250 points on the right; in a
                    // narrow window drop the hint text and the shortcut label first.
                    let room = ui.available_width();
                    if room > 360.0 {
                        ui.label(RichText::new("Not saved yet").size(11.5).color(theme.faint));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.add_enabled_ui(!t.committing, |ui| {
                            let label = if t.committing { "Saving…" } else { "Commit" };
                            let hint = if room > 280.0 { Some("⌘S") } else { None };
                            if button(ui, theme, Kind::Primary, Some(Icon::Check), label, hint).on_hover_text(crate::theme::keys("Save all changes  ⌘S")).clicked() {
                                acts.push(Act::Commit(id));
                            }
                        });
                        if button(ui, theme, Kind::Ghost, None, "Discard", None).clicked() {
                            t.edits.clear();
                            t.deleted.clear();
                            t.new_rows.clear();
                            t.details_rows.clear();
                            t.grid.reset();
                        }
                        if button(ui, theme, Kind::Ghost, None, "Review", None).on_hover_text("See the SQL that will run").clicked() {
                            match t.change_statements() {
                                Ok(st) => acts.push(Act::Dialog(Dialog::Preview { sql: st.join(";\n") + ";" })),
                                Err(e) => acts.push(Act::Toast(e, true)),
                            }
                        }
                    });
                });
            });
    }

    if t.view == TableView::Structure {
        egui::CentralPanel::default().frame(Frame::new().fill(theme.window_bg)).show_inside(ui, |ui| {
            draw_structure(ui, theme, t, id, acts);
        });
        return;
    }

    if t.show_filters {
        draw_filters(ui, theme, t, id, acts);
    }

    egui::CentralPanel::default().frame(Frame::new().fill(theme.window_bg)).show_inside(ui, |ui| {
        if let Some(e) = &t.error {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 10.0);
                    error_box(ui, theme, e);
                });
            });
            ui.add_space(6.0);
        }
        if t.result.columns.is_empty() && t.loading {
            let rect = ui.available_rect_before_wrap();
            ui.allocate_rect(rect, Sense::hover());
            paint_loading(ui, theme, rect, &format!("Loading {}…", t.name), 22.0);
            return;
        }
        let columns: Vec<GridCol> = t
            .result
            .columns
            .iter()
            .map(|c| {
                let ty = t.meta.type_of(c).to_string();
                GridCol {
                    name: c.clone(),
                    numeric: is_numeric_type(&ty),
                    type_name: ty,
                    sort: t.sort.as_ref().filter(|(s, _)| s == c).map(|(_, asc)| *asc),
                    link: t.meta.references.iter().find(|f| f.columns.contains(c)).map(|f| f.table.clone()),
                }
            })
            .collect();
        let body = ui.available_rect_before_wrap();
        let grid = Grid {
            id: &format!("table-grid-{id}"),
            columns: &columns,
            n_rows: t.row_count(),
            editable: t.kind.editable(),
            row_numbers: true,
            first_row_number: t.offset,
            row_menu: &[],
        };
        let mut gs = std::mem::take(&mut t.grid);
        let events = grid.show(ui, theme, &mut gs, &|r, c| t.cell(r, c));
        t.grid = gs;
        for ev in events {
            match ev {
                GridEvent::SortBy(c) => {
                    let name = t.result.columns[c].clone();
                    t.sort = match &t.sort {
                        Some((s, true)) if *s == name => Some((name, false)),
                        Some((s, false)) if *s == name => None,
                        _ => Some((name, true)),
                    };
                    t.offset = 0;
                    acts.push(Act::LoadData(id));
                }
                GridEvent::Commit { rows, col, value } => {
                    let rows: Vec<usize> = rows.into_iter().filter(|&r| t.cell(r, col).0 != Cell::Text(value.clone())).collect();
                    t.set_values(&rows, col, Some(value));
                }
                GridEvent::SetNull { row, col } => {
                    let rows = t.grid.targets(row, t.row_count());
                    t.set_values(&rows, col, None);
                }
                GridEvent::SetEmpty { row, col } => {
                    let rows = t.grid.targets(row, t.row_count());
                    t.set_values(&rows, col, Some(String::new()));
                }
                GridEvent::DeleteRow(r) => {
                    let rows = t.grid.targets(r, t.row_count());
                    t.toggle_delete_rows(&rows);
                }
                GridEvent::DuplicateRow(r) => {
                    let rows = t.grid.targets(r, t.row_count());
                    t.duplicate_rows(&rows);
                }
                GridEvent::CopyCell(r, c) => acts.push(Act::Copy(cell_text(&t.cell(r, c).0))),
                GridEvent::CopyRow(r) => acts.push(Act::Copy(t.rows_tsv(&t.grid.targets(r, t.row_count())))),
                GridEvent::CopyRowInsert(r) => {
                    let rows = t.grid.targets(r, t.row_count());
                    acts.push(Act::Copy(rows.iter().map(|&r| t.row_as_insert(r)).collect::<Vec<_>>().join("\n")));
                }
                GridEvent::QuickFilter { col, value } => {
                    let name = t.result.columns[col].clone();
                    t.filters = vec![match value {
                        Cell::Null | Cell::Default => Filter { column: name, op: FilterOp::IsNull, ..Default::default() },
                        Cell::Text(v) => Filter { column: name, op: FilterOp::Eq, value: v, ..Default::default() },
                    }];
                    t.show_filters = true;
                    t.offset = 0;
                    acts.push(Act::LoadData(id));
                }
                GridEvent::Follow { row, col } => {
                    let name = &t.result.columns[col];
                    if let Some(fk) = t.meta.references.iter().find(|f| f.columns.contains(name)) {
                        match t.link_filters(row, fk) {
                            Some(filters) => acts.push(Act::Follow { from: id, schema: fk.schema.clone(), table: fk.table.clone(), filters }),
                            None => acts.push(Act::Toast(format!("Part of the key to {} is NULL, so it points to no row", fk.table), true)),
                        }
                    }
                }
                GridEvent::Activate(_) | GridEvent::RowMenu { .. } => {}
            }
        }
        // The grid fills the panel, so the empty state is painted over its body.
        if t.result.rows.is_empty() && t.new_rows.is_empty() && !t.loading && t.error.is_none() {
            let (title, hint) = if t.offset > 0 {
                ("No more rows", "This page is past the last row. Go back with ‹.")
            } else if !t.applied_where.is_empty() {
                ("No rows match these filters", "Change the filters, or Clear them to see every row.")
            } else if t.kind.editable() {
                ("This table is empty", "Add a row with + Row below.")
            } else {
                ("No rows", "")
            };
            let below_header = body.top() + theme.row_height + 8.0;
            let c = egui::pos2(body.center().x, below_header + ((body.bottom() - below_header) * 0.3).clamp(60.0, 180.0));
            let p = ui.painter();
            p.circle_filled(c, 22.0, theme.hover);
            paint_icon(p, egui::Rect::from_center_size(c, Vec2::splat(18.0)), Icon::Table, theme.faint);
            p.text(c + egui::vec2(0.0, 40.0), Align2::CENTER_CENTER, title, egui::FontId::proportional(14.0), theme.muted);
            if !hint.is_empty() {
                p.text(c + egui::vec2(0.0, 62.0), Align2::CENTER_CENTER, hint, egui::FontId::proportional(12.0), theme.faint);
            }
        }
    });
}

/// A full-width clickable row: a table icon, `title`, `sub` in a fainter color and an arrow.
fn link_row(ui: &mut egui::Ui, theme: &Theme, title: &str, sub: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(6), theme.hover);
    }
    let y = rect.center().y;
    paint_icon(p, egui::Rect::from_center_size(egui::pos2(rect.left() + 14.0, y), Vec2::splat(14.0)), Icon::Table, theme.muted);
    let clip = p.with_clip_rect(rect.with_max_x(rect.right() - 28.0));
    let g = clip.layout_no_wrap(title.to_string(), egui::FontId::proportional(12.5), theme.text);
    let w = g.size().x;
    clip.galley(egui::pos2(rect.left() + 30.0, y - g.size().y / 2.0), g, theme.text);
    clip.text(egui::pos2(rect.left() + 30.0 + w + 8.0, y), Align2::LEFT_CENTER, sub, egui::FontId::proportional(11.5), theme.faint);
    let arrow = if resp.hovered() { theme.accent } else { theme.faint };
    paint_icon(p, egui::Rect::from_center_size(egui::pos2(rect.right() - 14.0, y), Vec2::splat(14.0)), Icon::ArrowRight, arrow);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn group(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn draw_filters(ui: &mut egui::Ui, theme: &Theme, t: &mut TableTab, id: u64, acts: &mut Vec<Act>) {
    egui::TopBottomPanel::top(egui::Id::new(("filters", id)))
        .show_separator_line(false)
        .frame(Frame::new().fill(theme.header_bg).inner_margin(Margin::symmetric(12, 10)))
        .show_inside(ui, |ui| {
            bar_line_bottom(ui, theme, egui::vec2(12.0, 10.0));
            let cols: Vec<String> = if t.meta.columns.is_empty() {
                t.result.columns.clone()
            } else {
                t.meta.columns.iter().map(|c| c.name.clone()).collect()
            };
            let mut apply = false;
            let mut remove = None;
            let mut add_after = None;
            let n = t.filters.len();
            // Match, Clear and Apply sit at the end of the first row, or on a line of their
            // own when the panel is too narrow for both.
            let actions_w = 180.0 + if n > 1 { 170.0 } else { 0.0 };
            let own_line = ui.available_width() < 24.0 + 160.0 + 118.0 + 120.0 + 64.0 + 40.0 + actions_w;
            let actions = |ui: &mut egui::Ui, filters_or: &mut bool, apply: &mut bool, remove: &mut Option<usize>| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, theme, Kind::Primary, None, "Apply", Some("↩")).clicked() {
                        *apply = true;
                    }
                    if button(ui, theme, Kind::Ghost, None, "Clear", None).on_hover_text("Reload without filters").clicked() {
                        *remove = Some(usize::MAX);
                    }
                    if n > 1 {
                        segmented(ui, theme, filters_or, &[(false, "All"), (true, "Any")]);
                        ui.label(RichText::new("Match").color(theme.faint));
                    }
                });
            };
            let mut filters_or = t.filters_or;
            for (i, f) in t.filters.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.checkbox(&mut f.enabled, "");
                    egui::ComboBox::from_id_salt(("fcol", id, i))
                        .selected_text(if f.column.is_empty() { "Any column" } else { &f.column })
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut f.column, String::new(), "Any column");
                            for c in &cols {
                                ui.selectable_value(&mut f.column, c.clone(), c);
                            }
                        });
                    egui::ComboBox::from_id_salt(("fop", id, i)).selected_text(f.op.label()).width(118.0).show_ui(ui, |ui| {
                        for op in FilterOp::ALL {
                            ui.selectable_value(&mut f.op, op, op.label());
                        }
                    });
                    if f.op.needs_value() {
                        let hint = match f.op {
                            FilterOp::In | FilterOp::NotIn => "a, b, c",
                            FilterOp::Raw => "price > 10 AND …",
                            _ => "Value",
                        };
                        // Leave room for + and −, and (on every row, so the fields line up)
                        // for Clear, Apply and the Match switch on the first row.
                        let right = 2.0 * 32.0 + 24.0 + if own_line { 0.0 } else { actions_w };
                        let room = (ui.available_width() - right).clamp(90.0, 280.0);
                        let w = if f.op.needs_second() { ((room - 34.0) / 2.0).max(60.0) } else { room };
                        let r = ui.add(field(&mut f.value, hint, w));
                        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            apply = true;
                        }
                        if f.op.needs_second() {
                            ui.label(RichText::new("and").color(theme.faint));
                            let r2 = ui.add(field(&mut f.value2, "Value", w));
                            if r2.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                apply = true;
                            }
                        }
                    }
                    if icon_button_sized(ui, theme, Icon::Plus, "Add a filter", 26.0, false).clicked() {
                        add_after = Some(i);
                    }
                    if icon_button_sized(ui, theme, Icon::Minus, "Remove this filter", 26.0, false).clicked() {
                        remove = Some(i);
                    }
                    if i == 0 && !own_line {
                        actions(ui, &mut filters_or, &mut apply, &mut remove);
                    }
                });
                ui.add_space(2.0);
            }
            if own_line {
                ui.horizontal(|ui| actions(ui, &mut filters_or, &mut apply, &mut remove));
            }
            t.filters_or = filters_or;
            if let Some(i) = add_after {
                let col = t.filters[i].column.clone();
                t.filters.insert(i + 1, Filter { column: col, ..Default::default() });
            }
            if let Some(i) = remove {
                if i == usize::MAX {
                    t.filters = vec![Filter::default()];
                } else {
                    t.filters.remove(i);
                    if t.filters.is_empty() {
                        t.show_filters = false;
                    }
                }
                apply = true;
            }
            if !t.applied_where.is_empty() {
                ui.add_space(2.0);
                ui.label(RichText::new(format!("WHERE {}", t.applied_where)).monospace().size(11.0).color(theme.faint));
            }
            if apply {
                t.offset = 0;
                acts.push(Act::LoadData(id));
            }
        });
}

/// Testing aid: TABLEMUX_TEST_COLUMN opens the column editor once: "+" to add a
/// column, "<name>" to edit one, or "<name>:<type>" to edit one with a new type.
/// TABLEMUX_TEST_INDEX="<col>,<col>" opens the index editor with those columns.
fn test_column_dialog(tab: u64, t: &TableTab, s: &Structure) -> Option<Dialog> {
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

fn index_dialog(tab: u64, t: &TableTab, s: &Structure, form: IndexDef) -> Dialog {
    let columns = (0..s.columns.rows.len()).map(|r| value_at(&s.columns, r, "column_name")).collect();
    Dialog::Index { tab, schema: t.schema.clone(), table: t.name.clone(), columns, form, error: None, running: false }
}

/// The value of column `name` in row `r`, or "" for NULL.
fn value_at(res: &QueryResult, r: usize, name: &str) -> String {
    res.columns.iter().position(|c| c == name).and_then(|i| res.rows[r].get(i).cloned().flatten()).unwrap_or_default()
}

/// The column editor's starting values for row `r` of the structure's column list.
fn column_def(res: &QueryResult, r: usize) -> ColumnDef {
    let get = |name: &str| value_at(res, r, name);
    ColumnDef {
        name: get("column_name"),
        data_type: get("data_type"),
        not_null: get("is_nullable") == "NO",
        default: get("column_default"),
        comment: get("comment"),
    }
}

fn draw_structure(ui: &mut egui::Ui, theme: &Theme, t: &mut TableTab, id: u64, acts: &mut Vec<Act>) {
    if let Some(e) = &t.structure_error {
        error_box(ui, theme, e);
    }
    let Some(s) = &t.structure else {
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, Sense::hover());
        paint_loading(ui, theme, rect, "Loading structure…", 22.0);
        return;
    };
    let is_table = t.kind == ItemKind::Table;
    // Data edits refer to columns by position, so they must be saved or discarded first.
    let pending = t.change_count() > 0;
    let blocked = |acts: &mut Vec<Act>| {
        if pending {
            acts.push(Act::Toast("Commit or discard your data changes first.".into(), true));
        }
        pending
    };
    let column_dialog = |orig: Option<ColumnDef>| Dialog::Column {
        tab: id,
        schema: t.schema.clone(),
        table: t.name.clone(),
        form: orig.clone().unwrap_or_default(),
        orig,
        error: None,
        running: false,
    };
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.add_space(18.0);
        let sections: [(&str, &QueryResult, Icon); 4] = [
            ("Columns", &s.columns, Icon::Table),
            ("Indexes", &s.indexes, Icon::Search),
            ("Constraints", &s.constraints, Icon::Key),
            ("Triggers", &s.triggers, Icon::Refresh),
        ];
        for (title, res, icon) in sections {
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(7), theme.accent_soft);
                paint_icon(ui.painter(), egui::Rect::from_center_size(r.center(), Vec2::splat(13.0)), icon, theme.accent);
                ui.label(RichText::new(title).size(15.0).strong().color(theme.text));
                let (cr, _) = ui.allocate_exact_size(egui::vec2(30.0, 20.0), Sense::hover());
                chip(ui.painter(), egui::pos2(cr.left(), cr.center().y), &res.rows.len().to_string(), theme.muted, theme.hover, 11.0);
                if is_table && title == "Columns" {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(20.0);
                        if button(ui, theme, Kind::Secondary, Some(Icon::Plus), "Add column", None).clicked() && !blocked(acts) {
                            acts.push(Act::Dialog(column_dialog(None)));
                        }
                    });
                }
                if is_table && title == "Indexes" {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(20.0);
                        if button(ui, theme, Kind::Secondary, Some(Icon::Plus), "Add index", None).clicked() {
                            acts.push(Act::Dialog(index_dialog(id, t, s, IndexDef { method: "btree".into(), ..Default::default() })));
                        }
                    });
                }
            });
            ui.add_space(8.0);
            let width = ui.available_width() - 40.0;
            if res.rows.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.label(RichText::new(format!("No {}", title.to_lowercase())).color(theme.faint));
                });
            } else {
                let h = (res.rows.len() as f32) * theme.row_height + theme.row_height + 10.0;
                let edit_columns = is_table && title == "Columns";
                let edit_indexes = is_table && title == "Indexes";
                let mut events = Vec::new();
                let card = Frame::new()
                    .corner_radius(10)
                    .fill(theme.window_bg)
                    .inner_margin(Margin::same(1))
                    .outer_margin(Margin { left: 20, right: 20, top: 0, bottom: 0 })
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.set_height(h);
                        // keep the table inside the card's edge
                        let inner = ui.max_rect();
                        ui.set_clip_rect(ui.clip_rect().intersect(inner));
                        let cols: Vec<GridCol> = res
                            .columns
                            .iter()
                            .map(|c| GridCol { name: c.replace('_', " "), type_name: String::new(), sort: None, numeric: false, link: None })
                            .collect();
                        let mut gs = GridState::default();
                        let row_menu: &[&str] = if edit_columns {
                            &["Edit column…", "!Drop column…"]
                        } else if edit_indexes {
                            &["!Drop index…"]
                        } else {
                            &[]
                        };
                        events = Grid { id: &format!("struct-{title}-{id}"), columns: &cols, n_rows: res.rows.len(), editable: false, row_numbers: false, first_row_number: 0, row_menu }
                            .show(ui, theme, &mut gs, &|r, c| {
                                (res.rows[r].get(c).cloned().flatten().map(Cell::Text).unwrap_or(Cell::Null), Mark::Normal)
                            });
                        inner
                    });
                // round the corners off over the table, then draw the border on top
                let r = card.inner.expand(1.0);
                paint_corner_masks(ui.painter(), r, 10.0, theme.window_bg);
                ui.painter().rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0_f32, theme.grid_line), egui::StrokeKind::Inside);
                for ev in events {
                    match ev {
                        GridEvent::CopyCell(r, c) => acts.push(Act::Copy(res.rows[r].get(c).cloned().flatten().unwrap_or_else(|| "NULL".into()))),
                        GridEvent::Activate(r) | GridEvent::RowMenu { row: r, item: 0 } if edit_columns => {
                            if !blocked(acts) {
                                acts.push(Act::Dialog(column_dialog(Some(column_def(res, r)))));
                            }
                        }
                        GridEvent::RowMenu { row: r, item: 1 } if edit_columns => {
                            let name = column_def(res, r).name;
                            if !blocked(acts) {
                                acts.push(Act::Dialog(Dialog::Confirm {
                                    title: format!("Drop column {name}?"),
                                    message: "Its data is deleted, along with indexes and constraints that use it. This can't be undone.".into(),
                                    statements: vec![sql::drop_column_statement(&qualified(&t.schema, &t.name), &name)],
                                    drop_item: None,
                                    tab: id,
                                }));
                            }
                        }
                        GridEvent::RowMenu { row: r, item: 0 } if edit_indexes => {
                            let name = value_at(res, r, "index_name");
                            // Indexes behind a primary key or unique constraint go with the constraint.
                            let constraint = (0..s.constraints.rows.len())
                                .map(|i| (value_at(&s.constraints, i, "constraint_name"), value_at(&s.constraints, i, "constraint_type")))
                                .find(|(n, _)| *n == name);
                            acts.push(Act::Dialog(match constraint {
                                Some((_, kind)) => Dialog::Confirm {
                                    title: format!("Drop constraint {name}?"),
                                    message: format!("This index belongs to the {kind} constraint of the same name, so the constraint is dropped with it."),
                                    statements: vec![format!("ALTER TABLE {} DROP CONSTRAINT {}", qualified(&t.schema, &t.name), ident(&name))],
                                    drop_item: None,
                                    tab: id,
                                },
                                None => Dialog::Confirm {
                                    title: format!("Drop index {name}?"),
                                    message: "Queries that used it may get slower. You can create it again later.".into(),
                                    statements: vec![sql::drop_index_statement(&t.schema, &name)],
                                    drop_item: None,
                                    tab: id,
                                },
                            }));
                        }
                        _ => {}
                    }
                }
            }
            ui.add_space(26.0);
        }
        if is_table {
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                ui.label(
                    RichText::new("Double-click a column to change it. Right-click a column or index to drop it. Change constraints with a SQL query.")
                        .size(12.0)
                        .color(theme.faint),
                );
            });
        }
        ui.add_space(20.0);
    });
}

// ===================================================================== query tab

impl QueryTab {
    fn byte_index(&self, ci: usize) -> usize {
        self.sql.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(self.sql.len())
    }
    fn current_statements(&self) -> Vec<String> {
        let (a, b) = (self.cursor.0.min(self.cursor.1), self.cursor.0.max(self.cursor.1));
        if a != b {
            let (s, e) = (self.byte_index(a), self.byte_index(b));
            return sql::all_statements(&self.sql[s..e]);
        }
        sql::statement_at(&self.sql, self.byte_index(a)).into_iter().collect()
    }
}

/// Opens, refreshes or closes the autocomplete list after the editor handled this frame's input.
fn update_completion(ui: &egui::Ui, q: &mut QueryTab, catalog: &Catalog, out: &egui::text_edit::TextEditOutput, force: bool) {
    let byte = |ci: usize| q.sql.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(q.sql.len());
    // egui's focus record, not Response::has_focus, which is also false while the window is in the background
    let has_focus = ui.memory(|m| m.has_focus(out.response.id));
    let one_cursor = q.cursor.0 == q.cursor.1;
    // typing a name character or "." opens the list; anything typed refreshes an open one
    let typed = ui.input(|i| {
        i.events.iter().any(|e| matches!(e, egui::Event::Text(t) if t.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.')))
    });
    if has_focus && one_cursor && (force || (out.response.changed() && (typed || q.ac.is_some()))) {
        let at = byte(q.cursor.0);
        let rect = q.ac.as_ref().map(|a| a.rect).unwrap_or(egui::Rect::NOTHING);
        q.ac = complete::complete(&q.sql, at, catalog, force).map(|comp| Autocomplete { comp, sel: 0, rect, scroll: true });
        return;
    }
    if let Some(ac) = &q.ac {
        // the cursor moved away (click, ←/→) or the editor lost focus other than by clicking the list
        let pointer_on_list = ui.input(|i| i.pointer.interact_pos().is_some_and(|p| ac.rect.contains(p)));
        if !one_cursor || byte(q.cursor.0) != ac.comp.end || (!has_focus && !pointer_on_list) {
            q.ac = None;
        }
    }
}

/// The autocomplete list under the cursor; returns the row that was clicked.
fn draw_completion(ui: &egui::Ui, theme: &Theme, q: &mut QueryTab, id: u64, out: &egui::text_edit::TextEditOutput) -> Option<usize> {
    let ac = q.ac.as_mut()?;
    let caret = out.galley.pos_from_ccursor(egui::text::CCursor::new(q.cursor.0));
    let pos = out.galley_pos + caret.left_bottom().to_vec2() + egui::vec2(-6.0, 4.0);
    let mut clicked = None;
    let mono = egui::FontId::monospace(theme.sql_font);
    let area = egui::Area::new(egui::Id::new(("autocomplete", id))).order(egui::Order::Foreground).fixed_pos(pos).constrain(true).show(ui.ctx(), |ui| {
        Frame::new()
            .fill(theme.elevated)
            .stroke(Stroke::new(1.0_f32, theme.grid_line))
            .corner_radius(8)
            .inner_margin(Margin::same(4))
            .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(if theme.dark { 120 } else { 40 }) })
            .show(ui, |ui| {
                ui.set_width(380.0);
                egui::ScrollArea::vertical().max_height(250.0).show(ui, |ui| {
                    for (i, it) in ac.comp.items.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
                        let selected = i == ac.sel;
                        if selected {
                            ui.painter().rect_filled(r, CornerRadius::same(5), theme.accent_soft);
                            if ac.scroll {
                                ui.scroll_to_rect(r, None);
                            }
                        } else if resp.hovered() {
                            ui.painter().rect_filled(r, CornerRadius::same(5), theme.hover);
                        }
                        let (tag, color) = match it.kind {
                            complete::Kind::Column => ("col", theme.sql.ident),
                            complete::Kind::Relation => ("tbl", theme.accent),
                            complete::Kind::Schema => ("sch", theme.muted),
                            complete::Kind::Function => ("fn", theme.sql.function),
                            complete::Kind::Keyword => ("kw", theme.sql.keyword),
                        };
                        let p = ui.painter();
                        p.text(egui::pos2(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, tag, egui::FontId::monospace(9.5), color);
                        let label = text_trunc(p, egui::pos2(r.left() + 36.0, r.center().y), Align2::LEFT_CENTER, &it.label, mono.clone(), theme.text, 210.0);
                        text_trunc(
                            p,
                            egui::pos2(r.right() - 8.0, r.center().y),
                            Align2::RIGHT_CENTER,
                            &it.detail,
                            egui::FontId::proportional(11.0),
                            theme.faint,
                            (r.right() - 16.0 - label.right()).max(0.0),
                        );
                        if resp.clicked() {
                            clicked = Some(i);
                        }
                    }
                });
                ui.add_space(2.0);
                ui.label(RichText::new("↑↓ choose  ·  Tab or ↩ insert  ·  Esc close").size(10.5).color(theme.faint));
            });
    });
    ac.rect = area.response.rect;
    ac.scroll = false;
    clicked
}

/// Replaces the word being typed with suggestion `i` and puts the cursor after it.
fn accept_completion(ctx: &egui::Context, edit_id: egui::Id, q: &mut QueryTab, i: usize) {
    let Some(ac) = q.ac.take() else { return };
    let Some(it) = ac.comp.items.get(i) else { return };
    let (a, b) = (ac.comp.start, ac.comp.end);
    if b > q.sql.len() || !q.sql.is_char_boundary(a) || !q.sql.is_char_boundary(b) {
        return;
    }
    q.sql.replace_range(a..b, &it.insert);
    let end = a + it.insert.len() - it.back;
    let ci = q.sql[..end].chars().count();
    let mut st = TextEdit::load_state(ctx, edit_id).unwrap_or_default();
    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(ci))));
    st.store(ctx, edit_id);
    q.cursor = (ci, ci);
}

fn draw_query_tab(ui: &mut egui::Ui, theme: &Theme, q: &mut QueryTab, id: u64, catalog: &Catalog, acts: &mut Vec<Act>) {
    egui::TopBottomPanel::top(egui::Id::new(("qtool", id)))
        .exact_height(44.0)
        .show_separator_line(false)
        .frame(Frame::new().fill(theme.window_bg).inner_margin(Margin::symmetric(12, 8)))
        .show_inside(ui, |ui| {
            bar_line_bottom(ui, theme, egui::vec2(12.0, 8.0));
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // shortcut hints only where every button fits with them
                let wide = ui.available_width() >= 640.0;
                // too narrow for every button: Run all stays on ⌘⇧↩
                let run_all = ui.available_width() >= 400.0;
                let hint = |h: &'static str| if wide { Some(h) } else { None };
                ui.add_enabled_ui(!q.running, |ui| {
                    if button(ui, theme, Kind::Primary, Some(Icon::Play), "Run", hint("⌘↩"))
                        .on_hover_text("Run the statement under the cursor, or the selection")
                        .clicked()
                    {
                        acts.push(Act::Run { tab: id, statements: q.current_statements() });
                    }
                    if run_all && button(ui, theme, Kind::Secondary, None, "Run all", hint("⌘⇧↩")).clicked() {
                        acts.push(Act::Run { tab: id, statements: sql::all_statements(&q.sql) });
                    }
                    vsep(ui, theme);
                    if button(ui, theme, Kind::Secondary, None, "Explain", hint("⌘E"))
                        .on_hover_text("Show how Postgres would run the statement, without running it")
                        .clicked()
                    {
                        acts.push(Act::Explain { tab: id, analyze: false });
                    }
                    if button(ui, theme, Kind::Secondary, None, "Analyze", hint("⌘⇧E"))
                        .on_hover_text("Run the statement and show where the time went. Its changes are rolled back.")
                        .clicked()
                    {
                        acts.push(Act::Explain { tab: id, analyze: true });
                    }
                });
                if q.running {
                    if button(ui, theme, Kind::Danger, Some(Icon::Stop), "Stop", None).clicked() {
                        acts.push(Act::Cancel);
                    }
                    ui.add(egui::Spinner::new().size(14.0).color(theme.accent));
                }
                // only what fits next to the buttons
                let room = ui.available_width();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if room >= 36.0
                        && icon_button_sized(ui, theme, Icon::Export, "Export the result as CSV to Downloads", 28.0, false).clicked()
                    {
                        acts.push(Act::ExportCsv(id));
                    }
                    if room >= 110.0 && button(ui, theme, Kind::Ghost, None, "Clear", None).clicked() {
                        q.sql.clear();
                    }
                });
            });
        });

    egui::TopBottomPanel::bottom(egui::Id::new(("qres", id)))
        .resizable(true)
        .default_height((ui.available_height() * 0.5).max(240.0))
        .min_height(160.0)
        .show_separator_line(false)
        .frame(Frame::new().fill(theme.window_bg))
        .show_inside(ui, |ui| {
            ui.set_min_height(ui.available_height());
            let full = ui.max_rect();
            ui.painter().hline(full.x_range(), full.top() + 0.5, Stroke::new(1.0_f32, theme.grid_line));
            // results header
            egui::TopBottomPanel::top(egui::Id::new(("qres_head", id)))
                .exact_height(36.0)
                .show_separator_line(false)
                .frame(Frame::new().fill(theme.header_bg).inner_margin(Margin::symmetric(12, 4)))
                .show_inside(ui, |ui| {
                    bar_line_bottom(ui, theme, egui::vec2(12.0, 4.0));
                    ui.horizontal_centered(|ui| {
                        if q.plan.is_some() {
                            let mut v = q.show_plan;
                            if segmented(ui, theme, &mut v, &[(false, "Results"), (true, "Plan")]) {
                                q.show_plan = v;
                            }
                        } else {
                            ui.label(section_label("Results", theme));
                        }
                        ui.add_space(6.0);
                        if let (true, Some(plan)) = (q.show_plan, &q.plan) {
                            // the full summary, or as much of it as fits
                            let room = ui.available_width();
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let mut parts = Vec::new();
                                if let Some(t) = plan.execution_ms {
                                    parts.push(format!("ran in {}", crate::plan::ms(t)));
                                } else {
                                    parts.push(format!("cost {}", crate::plan::compact(plan.total().round())));
                                }
                                if let Some(t) = plan.planning_ms {
                                    parts.push(format!("planned in {}", crate::plan::ms(t)));
                                }
                                let warn = plan.warning_count();
                                let char_w = 6.7;
                                let warn_w = if warn > 0 { 16.0 * char_w } else { 0.0 };
                                while parts.len() > 1 && (parts.join("  ·  ").chars().count() as f32 * char_w + warn_w) > room {
                                    parts.pop();
                                }
                                let text = parts.join("  ·  ");
                                if text.chars().count() as f32 * char_w <= room {
                                    ui.label(RichText::new(text).monospace().size(11.0).color(theme.muted));
                                }
                                if warn > 0 && ui.available_width() >= warn_w {
                                    ui.label(
                                        RichText::new(format!("{warn} warning{}  ·", if warn == 1 { "" } else { "s" }))
                                            .monospace()
                                            .size(11.0)
                                            .color(theme.warning),
                                    );
                                }
                            });
                        } else if q.results.len() > 1 {
                            let mut sel = q.active_result;
                            let labels: Vec<String> = q
                                .results
                                .iter()
                                .enumerate()
                                .map(|(i, r)| if r.has_rows() { format!("Result {}", i + 1) } else { format!("Message {}", i + 1) })
                                .collect();
                            let opts: Vec<(usize, &str)> = labels.iter().enumerate().map(|(i, l)| (i, l.as_str())).collect();
                            if segmented(ui, theme, &mut sel, &opts) {
                                q.active_result = sel;
                                q.grid.reset();
                            }
                        }
                        if let Some(res) = q.results.get(q.active_result.min(q.results.len().saturating_sub(1))).filter(|_| !q.show_plan) {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let msg = if res.has_rows() {
                                    format!("{} row{}  ·  {} ms", group(res.rows.len() as i64), if res.rows.len() == 1 { "" } else { "s" }, res.elapsed_ms)
                                } else {
                                    format!("OK{}  ·  {} ms", res.affected.map(|n| format!(", {n} affected")).unwrap_or_default(), res.elapsed_ms)
                                };
                                ui.label(RichText::new(msg).monospace().size(11.0).color(theme.muted));
                                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
                                ui.painter().circle_filled(r.center(), 3.5, if q.error.is_some() { theme.error } else { theme.success });
                            });
                        }
                    });
                });
            if let Some(e) = &q.error {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - 12.0);
                        error_box(ui, theme, e);
                    });
                });
            }
            if let (true, Some(plan)) = (q.show_plan, &q.plan) {
                if q.error.is_some() {
                    ui.add_space(10.0);
                }
                crate::plan::show(ui, theme, plan, id);
                return;
            }
            if q.results.is_empty() {
                if q.error.is_none() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(if q.running { "Running…" } else { "Run a query to see results here" }).color(theme.faint));
                    });
                }
                return;
            }
            let idx = q.active_result.min(q.results.len() - 1);
            let res = &q.results[idx];
            if res.has_rows() {
                let cols: Vec<GridCol> = res
                    .columns
                    .iter()
                    .map(|c| GridCol { name: c.clone(), type_name: String::new(), sort: None, numeric: false, link: None })
                    .collect();
                let mut gs = std::mem::take(&mut q.grid);
                let events = Grid { id: &format!("q-{id}-{idx}"), columns: &cols, n_rows: res.rows.len(), editable: false, row_numbers: true, first_row_number: 0, row_menu: &[] }
                    .show(ui, theme, &mut gs, &|r, c| {
                        (res.rows[r].get(c).cloned().flatten().map(Cell::Text).unwrap_or(Cell::Null), Mark::Normal)
                    });
                q.grid = gs;
                for ev in events {
                    match ev {
                        GridEvent::CopyCell(r, c) => acts.push(Act::Copy(res.rows[r].get(c).cloned().flatten().unwrap_or_else(|| "NULL".into()))),
                        GridEvent::CopyRow(r) | GridEvent::CopyRowInsert(r) => {
                            acts.push(Act::Copy(result_rows_tsv(res, &q.grid.targets(r, res.rows.len()))))
                        }
                        _ => {}
                    }
                }
            } else {
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 9.0, alpha(theme.success, 40));
                    paint_icon(ui.painter(), r.shrink(5.0), Icon::Check, theme.success);
                    ui.label(RichText::new(&res.statement).monospace().size(12.0).color(theme.sql.text));
                });
            }
        });

    egui::CentralPanel::default().frame(Frame::new().fill(theme.window_bg)).show_inside(ui, |ui| {
        if q.loading_def {
            let rect = ui.max_rect();
            paint_loading(ui, theme, rect, "Loading definition…", 22.0);
        }
        let font = egui::FontId::monospace(theme.sql_font);
        egui::ScrollArea::both().id_salt(("editor", id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let lines = q.sql.split('\n').count().max(1);
                let cur_line = q.sql.chars().take(q.cursor.0).filter(|c| *c == '\n').count() + 1;
                let mut job = egui::text::LayoutJob::default();
                for n in 1..=lines {
                    job.append(
                        &format!("{n:>4}\n"),
                        0.0,
                        egui::TextFormat { font_id: font.clone(), color: if n == cur_line { theme.muted } else { theme.null_text }, ..Default::default() },
                    );
                }
                Frame::new().inner_margin(Margin { left: 6, right: 12, top: 10, bottom: 4 }).show(ui, |ui| {
                    ui.label(job);
                });
                let colors = &theme.sql;
                let font2 = font.clone();
                let mut layouter = |ui: &egui::Ui, text: &str, wrap: f32| {
                    let mut job = sql::highlight(text, font2.clone(), colors);
                    let _ = wrap; // no wrapping, so line numbers stay aligned
                    job.wrap.max_width = f32::INFINITY;
                    ui.fonts(|f| f.layout_job(job))
                };
                let edit_id = egui::Id::new(("sql", id));
                // Autocomplete keys go to the list while it's open, before the editor sees them.
                let focused = ui.memory(|m| m.has_focus(edit_id));
                let mut force = false;
                let mut accept = None;
                if q.test_force {
                    ui.memory_mut(|m| m.request_focus(edit_id));
                }
                if focused {
                    force = ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Space)) || std::mem::take(&mut q.test_force);
                    if let Some(ac) = &mut q.ac {
                        let n = ac.comp.items.len();
                        let mut close = false;
                        ui.input_mut(|i| {
                            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                                ac.sel = (ac.sel + 1) % n;
                                ac.scroll = true;
                            }
                            if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                                ac.sel = (ac.sel + n - 1) % n;
                                ac.scroll = true;
                            }
                            if i.consume_key(Modifiers::NONE, Key::Tab) || i.consume_key(Modifiers::NONE, Key::Enter) {
                                accept = Some(ac.sel);
                            }
                            close = i.consume_key(Modifiers::NONE, Key::Escape);
                        });
                        if close {
                            q.ac = None;
                        }
                    }
                }
                if let Some(i) = accept {
                    accept_completion(ui.ctx(), edit_id, q, i);
                }
                let out = TextEdit::multiline(&mut q.sql)
                    .id(edit_id)
                    .font(font.clone())
                    .code_editor()
                    .frame(false)
                    .lock_focus(true)
                    .desired_width(f32::INFINITY)
                    .desired_rows(18)
                    .margin(egui::Margin { left: 4, right: 8, top: 10, bottom: 4 })
                    .hint_text(RichText::new(crate::theme::keys("-- Write SQL here. ⌘↩ runs the statement under the cursor.")).color(theme.null_text))
                    .layouter(&mut layouter)
                    .show(ui);
                if let Some(cr) = out.cursor_range {
                    q.cursor = (cr.primary.ccursor.index, cr.secondary.ccursor.index);
                }
                update_completion(ui, q, catalog, &out, force);
                // while the autocomplete list is open, Esc closes it and the editor keeps focus
                let filter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: q.ac.is_some() };
                ui.memory_mut(|m| m.set_focus_lock_filter(edit_id, filter));
                if let Some(i) = draw_completion(ui, theme, q, id, &out) {
                    accept_completion(ui.ctx(), edit_id, q, i);
                    ui.memory_mut(|m| m.request_focus(edit_id));
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ColumnInfo;

    fn tab() -> TableTab {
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
    fn builds_change_statements() {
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
    fn bulk_changes_apply_to_every_selected_row() {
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
    fn bulk_delete_removes_new_rows_and_duplicates_select_copies() {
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
    fn no_primary_key_refuses_updates() {
        let mut t = tab();
        for c in &mut t.meta.columns {
            c.primary = false;
        }
        t.set_value(0, 1, Some("x".into()));
        assert!(t.change_statements().is_err());
    }
}
