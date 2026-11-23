//! The window: connection list, connection form and the workspace.

use crate::db::{self, DataRequest, DbHandle, Item, ItemKind, QueryResult, Req, Resp, Structure, TableMeta};
use crate::grid::{Cell, Grid, GridCol, GridEvent, GridState, Mark};
use crate::model::{Connection, PasswordMode, SslMode, Store, Tag};
use crate::sql::{self, ident, literal, qualified, Filter, FilterOp};
use crate::theme::{self, rgb, tag_color, text_on, Theme};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText,
    Sense, Stroke, TextEdit, Vec2,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::Arc;

// ===================================================================== state

pub struct App {
    theme: Theme,
    store: Store,
    welcome: Welcome,
    ws: Option<Workspace>,
    shot: Option<PathBuf>,
    /// Testing aid: (table to open, SQL to run, view) once connected.
    test_open: Option<(String, String, String)>,
    frame: u64,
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
    details_row: Option<usize>,
    details_buf: Vec<String>,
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
}

enum TabKind {
    Table(Box<TableTab>),
    Query(Box<QueryTab>),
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
        }
    }
}

enum Dialog {
    Confirm { title: String, message: String, statements: Vec<String>, drop_item: Option<(String, String)> },
    Preview { sql: String },
    Databases { list: Option<Vec<String>>, filter: String },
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
    history: Vec<String>,
    show_console: bool,
    show_left: bool,
    show_right: bool,
    dialog: Option<Dialog>,
    toast: Option<(String, bool, f64)>,
    details_search: String,
    leave: bool,
}

enum Act {
    LoadData(u64),
    LoadStructure(u64),
    Run { tab: u64, statements: Vec<String> },
    Commit(u64),
    OpenItem { item: Item, new_tab: bool, view: TableView },
    CloseTab(usize),
    NewQuery(String),
    Dialog(Dialog),
    Toast(String, bool),
    Cancel,
    Schema(String),
    RefreshItems,
    ExportCsv(u64),
    Leave,
    Databases,
    UseDatabase(String),
    Copy(String),
}

// ===================================================================== app

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<PathBuf>) -> App {
        let theme = Theme::default();
        theme::install(&cc.egui_ctx, &theme);
        // Testing aid: TABLECRAFT_TEST_URL connects straight away (used to check the workspace).
        let mut ws = None;
        let mut test_open = None;
        if let Ok(url) = std::env::var("TABLECRAFT_TEST_URL") {
            if let Ok(mut c) = Connection::from_url(&url) {
                c.tag = Tag::Local;
                c.color = [0xDA, 0xEB, 0xC2];
                c.name = "Shop (local)".into();
                ws = Some(Workspace::new(c, &cc.egui_ctx));
                test_open = Some((
                    std::env::var("TABLECRAFT_TEST_OPEN").unwrap_or_default(),
                    std::env::var("TABLECRAFT_TEST_SQL").unwrap_or_default(),
                    std::env::var("TABLECRAFT_TEST_VIEW").unwrap_or_default(),
                ));
            }
        }
        let mut welcome = Welcome::default();
        if std::env::var("TABLECRAFT_TEST_FORM").is_ok() {
            open_new_form(&mut welcome);
        }
        App { theme, store: Store::load(), welcome, ws, shot, test_open, frame: 0 }
    }

    fn connect(&mut self, ctx: &egui::Context, conn: Connection) {
        if conn.password_mode == PasswordMode::AskEveryTime && conn.password.is_empty() {
            self.welcome.ask_password = Some((conn, String::new()));
            return;
        }
        self.ws = Some(Workspace::new(conn, ctx));
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else { return };
        ctx.request_repaint();
        if self.frame == 120 {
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
        } else if self.frame > 900 {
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
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame += 1;
        self.screenshot(ctx);
        let theme = &self.theme;
        if let Some(ws) = &mut self.ws {
            ws.poll(ctx);
            if let Some((table, sql_text, view)) = &self.test_open {
                if let Some(item) = ws.items.iter().find(|i| &i.name == table).cloned() {
                    let v = if view == "structure" { TableView::Structure } else { TableView::Data };
                    ws.open_item(item, true, v);
                    if !sql_text.is_empty() {
                        let id = ws.new_query(sql_text.clone());
                        let st = sql::all_statements(sql_text);
                        ws.apply(ctx, vec![Act::Run { tab: id, statements: st }]);
                    }
                    self.test_open = None;
                } else if table.is_empty() && ws.status == Status::Ready && !sql_text.is_empty() {
                    let id = ws.new_query(sql_text.clone());
                    let st = sql::all_statements(sql_text);
                    ws.apply(ctx, vec![Act::Run { tab: id, statements: st }]);
                    self.test_open = None;
                }
            }
            ws.shortcuts(ctx);
            ws.draw(ctx, theme);
            if ws.leave {
                self.ws = None;
            }
        } else {
            draw_welcome(ctx, theme, &mut self.store, &mut self.welcome);
            if let Some(conn) = take_connect_request(&mut self.welcome) {
                self.connect(ctx, conn);
            }
        }
    }
}

// ===================================================================== welcome

thread_local! {
    static CONNECT_REQUEST: std::cell::RefCell<Option<Connection>> = const { std::cell::RefCell::new(None) };
}

fn request_connect(c: Connection) {
    CONNECT_REQUEST.with(|r| *r.borrow_mut() = Some(c));
}

fn take_connect_request(_w: &mut Welcome) -> Option<Connection> {
    CONNECT_REQUEST.with(|r| r.borrow_mut().take())
}

fn draw_logo(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let r = CornerRadius::same((size * 0.22) as u8);
    // simple gradient: two overlapping rounded squares
    p.rect_filled(rect, r, Color32::from_rgb(0x2B, 0x7B, 0xF0));
    let lower = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.center().y), rect.max);
    p.rect_filled(
        lower,
        CornerRadius { nw: 0, ne: 0, sw: r.sw, se: r.se },
        Color32::from_rgb(0x1D, 0x5F, 0xD6),
    );
    // a little table glyph
    let inner = rect.shrink(size * 0.24);
    let stroke = Stroke::new(size * 0.045, Color32::WHITE);
    p.rect_stroke(inner, CornerRadius::same((size * 0.06) as u8), stroke, egui::StrokeKind::Middle);
    let h = inner.height() / 3.0;
    p.rect_filled(
        egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), h)),
        CornerRadius { nw: (size * 0.06) as u8, ne: (size * 0.06) as u8, sw: 0, se: 0 },
        Color32::WHITE,
    );
    p.hline(inner.x_range(), inner.top() + 2.0 * h, stroke);
    p.vline(inner.center().x, egui::Rangef::new(inner.top() + h, inner.bottom()), stroke);
}

fn badge(ui: &egui::Ui, rect: egui::Rect, color: [u8; 3]) {
    let p = ui.painter();
    let bg = rgb(color);
    p.rect_filled(rect, CornerRadius::same(8), bg);
    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0_f32, Color32::from_black_alpha(28)), egui::StrokeKind::Inside);
    p.text(rect.center(), Align2::CENTER_CENTER, "Pg", egui::FontId::proportional(15.0), text_on(bg));
}

fn draw_welcome(ctx: &egui::Context, theme: &Theme, store: &mut Store, w: &mut Welcome) {
    egui::SidePanel::left("welcome_left")
        .exact_width(280.0)
        .resizable(false)
        .frame(Frame::new().fill(theme.sidebar_bg).inner_margin(Margin::same(24)))
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(48.0);
                draw_logo(ui, 104.0);
                ui.add_space(16.0);
                ui.label(RichText::new("Tablecraft").size(24.0).strong().color(theme.text));
                ui.label(RichText::new("Version 0.1.0").color(theme.muted));
                ui.add_space(2.0);
                ui.label(RichText::new("A friendly PostgreSQL client").color(theme.muted));
            });
            ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                ui.add_space(12.0);
                let bw = egui::vec2(ui.available_width(), 30.0);
                if ui.add(egui::Button::new("Import from URL…").min_size(bw)).clicked() {
                    w.url = Some((String::new(), None));
                }
                let b = egui::Button::new(RichText::new("Create a new connection…").color(Color32::WHITE))
                    .fill(theme.accent)
                    .min_size(bw);
                if ui.add(b).clicked() {
                    open_new_form(w);
                }
            });
        });

    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme.window_bg).inner_margin(Margin::symmetric(18, 16)))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    TextEdit::singleline(&mut w.search)
                        .hint_text("Search for connection…")
                        .desired_width(ui.available_width() - 40.0)
                        .margin(egui::vec2(8.0, 5.0)),
                );
                if ui.button("+").on_hover_text("Create a new connection").clicked() {
                    open_new_form(w);
                }
            });
            ui.add_space(10.0);
            if let Some(e) = &w.error {
                let mut close = false;
                Frame::new()
                    .fill(Color32::from_rgb(0xFD, 0xEC, 0xEA))
                    .corner_radius(6)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(e).color(theme.error));
                            if ui.small_button("✕").clicked() {
                                close = true;
                            }
                        });
                    });
                if close {
                    w.error = None;
                }
                ui.add_space(8.0);
            }
            let needle = w.search.to_lowercase();
            let shown: Vec<usize> = (0..store.connections.len())
                .filter(|&i| {
                    let c = &store.connections[i];
                    needle.is_empty()
                        || c.display_name().to_lowercase().contains(&needle)
                        || c.host.to_lowercase().contains(&needle)
                        || c.database.to_lowercase().contains(&needle)
                })
                .collect();
            if store.connections.is_empty() {
                ui.add_space(80.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("No connections yet").size(17.0).color(theme.text));
                    ui.add_space(4.0);
                    ui.label(RichText::new("Create one to start browsing your PostgreSQL databases.").color(theme.muted));
                    ui.add_space(12.0);
                    if ui.button("Create a new connection…").clicked() {
                        open_new_form(w);
                    }
                });
            }
            let mut edit: Option<usize> = None;
            let mut duplicate: Option<usize> = None;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for &i in &shown {
                    let c = &store.connections[i];
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 54.0), Sense::click());
                    let selected = w.selected == Some(i);
                    if selected {
                        ui.painter().rect_filled(rect, CornerRadius::same(7), theme.accent);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, CornerRadius::same(7), Color32::from_rgb(0xF2, 0xF2, 0xF4));
                    }
                    let b = egui::Rect::from_min_size(rect.min + egui::vec2(10.0, 9.0), egui::vec2(36.0, 36.0));
                    badge(ui, b, c.color);
                    let tx = b.right() + 12.0;
                    let (fg, sub) = if selected {
                        (Color32::WHITE, Color32::from_rgb(0xDC, 0xE8, 0xFC))
                    } else {
                        (theme.text, theme.muted)
                    };
                    let name = ui.painter().text(
                        egui::pos2(tx, rect.top() + 10.0),
                        Align2::LEFT_TOP,
                        c.display_name(),
                        egui::FontId::proportional(14.0),
                        fg,
                    );
                    if c.tag != Tag::None {
                        ui.painter().text(
                            egui::pos2(name.right() + 6.0, rect.top() + 11.0),
                            Align2::LEFT_TOP,
                            format!("({})", c.tag.label()),
                            egui::FontId::proportional(12.5),
                            if selected { Color32::WHITE } else { tag_color(c.tag) },
                        );
                    }
                    ui.painter().text(
                        egui::pos2(tx, rect.top() + 30.0),
                        Align2::LEFT_TOP,
                        format!("{} : {}", c.host, c.database_or_default()),
                        egui::FontId::proportional(12.0),
                        sub,
                    );
                    if resp.clicked() {
                        w.selected = Some(i);
                    }
                    if resp.double_clicked() {
                        request_connect(c.clone());
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Connect").clicked() {
                            request_connect(c.clone());
                            ui.close_menu();
                        }
                        if ui.button("Edit…").clicked() {
                            edit = Some(i);
                            ui.close_menu();
                        }
                        if ui.button("Duplicate").clicked() {
                            duplicate = Some(i);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Delete…").clicked() {
                            w.confirm_delete = Some(i);
                            ui.close_menu();
                        }
                    });
                }
            });
            if let Some(i) = edit {
                let c = store.connections[i].clone();
                w.form = Some(ConnForm { limit_text: limit_text(&c), conn: c, is_new: false, test: TestState::Idle, show_bootstrap: false });
            }
            if let Some(i) = duplicate {
                let mut c = store.connections[i].clone();
                c.id = crate::model::new_id();
                c.name = format!("{} copy", c.display_name());
                store.connections.insert(i + 1, c);
                let _ = store.save();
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
    draw_url_import(ctx, w);
    draw_password_prompt(ctx, w);
    if let Some(i) = w.confirm_delete {
        let name = store.connections.get(i).map(|c| c.display_name()).unwrap_or_default();
        let mut close = false;
        egui::Modal::new(egui::Id::new("confirm_delete")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.label(RichText::new("Delete connection?").strong().size(15.0));
            ui.label(format!("\"{name}\" will be removed from the list. The database itself is not touched."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("Delete").color(Color32::WHITE)).fill(theme.error)).clicked() {
                    if i < store.connections.len() {
                        store.connections.remove(i);
                        let _ = store.save();
                    }
                    w.selected = None;
                    close = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if close {
            w.confirm_delete = None;
        }
    }
}

fn limit_text(c: &Connection) -> String {
    if c.limit_rows == 0 { String::new() } else { c.limit_rows.to_string() }
}

fn open_new_form(w: &mut Welcome) {
    let c = Connection::default();
    w.form = Some(ConnForm { limit_text: String::new(), conn: c, is_new: true, test: TestState::Idle, show_bootstrap: false });
}

fn draw_form(ctx: &egui::Context, theme: &Theme, store: &mut Store, w: &mut Welcome) {
    let Some(form) = &mut w.form else { return };
    if let TestState::Running(rx) = &form.test {
        if let Ok(r) = rx.try_recv() {
            form.test = match r {
                Ok(v) => TestState::Ok(format!("Connection is OK — PostgreSQL {v}")),
                Err(e) => TestState::Failed(e),
            };
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    let mut close = false;
    let mut save = false;
    let mut connect = false;
    egui::Modal::new(egui::Id::new("conn_form")).show(ctx, |ui| {
        ui.set_width(540.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("PostgreSQL Connection").strong().size(15.0));
        });
        ui.add_space(10.0);
        let c = &mut form.conn;
        let field_w = 360.0;
        egui::Grid::new("form_grid").num_columns(2).spacing([12.0, 9.0]).show(ui, |ui| {
            label_r(ui, "Name");
            ui.add(TextEdit::singleline(&mut c.name).hint_text("My database").desired_width(field_w));
            ui.end_row();

            label_r(ui, "Status color");
            ui.horizontal(|ui| {
                for col in theme::STATUS_COLORS {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::click());
                    ui.painter().rect_filled(rect, CornerRadius::same(4), rgb(col));
                    let stroke = if c.color == col {
                        Stroke::new(2.0_f32, theme.accent)
                    } else {
                        Stroke::new(1.0_f32, Color32::from_black_alpha(40))
                    };
                    ui.painter().rect_stroke(rect, CornerRadius::same(4), stroke, egui::StrokeKind::Outside);
                    if resp.clicked() {
                        c.color = col;
                    }
                }
                ui.add_space(8.0);
                ui.label("Tag");
                egui::ComboBox::from_id_salt("tag")
                    .selected_text(RichText::new(c.tag.label()).color(tag_color(c.tag)))
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for t in Tag::ALL {
                            ui.selectable_value(&mut c.tag, t, RichText::new(t.label()).color(tag_color(t)));
                        }
                    });
            });
            ui.end_row();

            label_r(ui, "Host/Socket");
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut c.host).hint_text("127.0.0.1").desired_width(field_w - 110.0));
                ui.label("Port");
                let mut port = c.port.to_string();
                if ui.add(TextEdit::singleline(&mut port).desired_width(60.0)).changed() {
                    c.port = port.trim().parse().unwrap_or(c.port);
                    if port.trim().is_empty() {
                        c.port = 5432;
                    }
                }
            });
            ui.end_row();

            label_r(ui, "User");
            ui.add(TextEdit::singleline(&mut c.user).hint_text("postgres").desired_width(field_w));
            ui.end_row();

            label_r(ui, "Password");
            ui.horizontal(|ui| {
                let enabled = c.password_mode == PasswordMode::Store;
                ui.add_enabled(
                    enabled,
                    TextEdit::singleline(&mut c.password).password(true).hint_text("Password").desired_width(field_w - 150.0),
                );
                egui::ComboBox::from_id_salt("pwmode").selected_text(c.password_mode.label()).width(136.0).show_ui(ui, |ui| {
                    for m in [PasswordMode::Store, PasswordMode::AskEveryTime, PasswordMode::NoPassword] {
                        ui.selectable_value(&mut c.password_mode, m, m.label());
                    }
                });
            });
            ui.end_row();

            label_r(ui, "Database");
            ui.add(TextEdit::singleline(&mut c.database).hint_text("postgres").desired_width(field_w));
            ui.end_row();

            label_r(ui, "SSL mode");
            egui::ComboBox::from_id_salt("ssl").selected_text(c.ssl_mode.label()).width(140.0).show_ui(ui, |ui| {
                for m in [SslMode::Disable, SslMode::Prefer, SslMode::Require] {
                    ui.selectable_value(&mut c.ssl_mode, m, m.label());
                }
            });
            ui.end_row();

            label_r(ui, "Rows per page");
            ui.horizontal(|ui| {
                if ui
                    .add(TextEdit::singleline(&mut form.limit_text).hint_text("1000").desired_width(80.0))
                    .changed()
                {
                    c.limit_rows = form.limit_text.trim().parse().unwrap_or(0);
                }
                ui.checkbox(&mut c.show_system_schemas, "Load system schemas");
            });
            ui.end_row();

            label_r(ui, "");
            if ui.link(if form.show_bootstrap { "Hide bootstrap commands" } else { "Bootstrap commands…" }).clicked() {
                form.show_bootstrap = !form.show_bootstrap;
            }
            ui.end_row();
            if form.show_bootstrap {
                label_r(ui, "");
                ui.vertical(|ui| {
                    ui.label(RichText::new("SQL commands that run right after connecting").small().color(theme.muted));
                    ui.add(
                        TextEdit::multiline(&mut c.startup_commands)
                            .code_editor()
                            .desired_rows(3)
                            .desired_width(field_w)
                            .hint_text("SET search_path TO public;"),
                    );
                });
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        match &form.test {
            TestState::Idle => {}
            TestState::Running(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Testing…");
                });
            }
            TestState::Ok(m) => {
                ui.label(RichText::new(format!("✔ {m}")).color(theme.success));
            }
            TestState::Failed(e) => {
                ui.label(RichText::new(format!("✖ {e}")).color(theme.error));
            }
        }
        ui.add_space(6.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.add_enabled(false, egui::Button::new("Over SSH"))
                .on_disabled_hover_text("SSH tunnels are planned for a later version");
            if ui.button("Cancel").clicked() {
                close = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(egui::Button::new(RichText::new("Connect").color(Color32::WHITE)).fill(theme.accent))
                    .clicked()
                {
                    connect = true;
                }
                if ui.button("Save").clicked() {
                    save = true;
                }
                if ui.button("Test").clicked() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let c = form.conn.clone();
                    let ctx2 = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(db::test(&c));
                        ctx2.request_repaint();
                    });
                    form.test = TestState::Running(rx);
                }
            });
        });
    });
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        close = true;
    }
    if save || connect {
        let c = form.conn.clone();
        store.upsert(c.clone());
        if let Err(e) = store.save() {
            w.error = Some(format!("Couldn't save connections: {e}"));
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

fn label_r(ui: &mut egui::Ui, s: &str) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.label(s);
    });
}

fn draw_url_import(ctx: &egui::Context, w: &mut Welcome) {
    let Some((text, err)) = &mut w.url else { return };
    let mut close = false;
    let mut parsed = None;
    egui::Modal::new(egui::Id::new("url_import")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.label(RichText::new("Import from URL").strong().size(15.0));
        ui.label("Paste a connection address, for example postgres://user:password@host:5432/database");
        let r = ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY).hint_text("postgres://"));
        r.request_focus();
        if let Some(e) = err {
            ui.colored_label(Color32::from_rgb(0xD0, 0x2B, 0x2B), e.as_str());
        }
        ui.horizontal(|ui| {
            if ui.button("Import").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                match Connection::from_url(text) {
                    Ok(c) => parsed = Some(c),
                    Err(e) => *err = Some(e),
                }
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
    });
    if let Some(c) = parsed {
        w.url = None;
        w.form = Some(ConnForm { limit_text: String::new(), conn: c, is_new: true, test: TestState::Idle, show_bootstrap: false });
    } else if close || ctx.input(|i| i.key_pressed(Key::Escape)) {
        w.url = None;
    }
}

fn draw_password_prompt(ctx: &egui::Context, w: &mut Welcome) {
    let Some((conn, pw)) = &mut w.ask_password else { return };
    let mut go = false;
    let mut close = false;
    egui::Modal::new(egui::Id::new("ask_pw")).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(RichText::new(format!("Password for {}", conn.display_name())).strong());
        let r = ui.add(TextEdit::singleline(pw).password(true).desired_width(f32::INFINITY));
        r.request_focus();
        ui.horizontal(|ui| {
            if ui.button("Connect").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                go = true;
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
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
            history: Vec::new(),
            show_console: false,
            show_left: true,
            show_right: true,
            dialog: None,
            toast: None,
            details_search: String::new(),
            leave: false,
        }
    }

    fn tab_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>, err: bool) {
        let now = ctx.input(|i| i.time);
        self.toast = Some((msg.into(), err, now + if err { 6.0 } else { 3.0 }));
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(resp) = self.db.rx.try_recv() {
            if !matches!(resp, Resp::Log { .. }) {
                self.db.pending = self.db.pending.saturating_sub(1);
            }
            match resp {
                Resp::Connected { version } => {
                    self.status = Status::Ready;
                    self.version = version;
                    self.db.send(Req::Schemas { show_system: self.conn.show_system_schemas });
                }
                Resp::ConnectFailed(e) => self.status = Status::Failed(e),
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
                        self.items_loading = true;
                        self.db.send(Req::Items { schema: self.schema.clone() });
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
                                t.details_row = None;
                            }
                            Err(e) => t.error = Some(e),
                        }
                    }
                }
                Resp::Structure { tab, result } => {
                    if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                        t.structure_loading = false;
                        match result {
                            Ok(s) => {
                                t.structure = Some(s);
                                t.structure_error = None;
                            }
                            Err(e) => t.structure_error = Some(e),
                        }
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
                        q.grid.reset();
                    }
                    if refresh {
                        self.refresh_items();
                    }
                }
                Resp::Batch { tab, result } => {
                    match result {
                        Ok(()) => {
                            if tab == 0 {
                                self.toast(ctx, "Done", false);
                                self.refresh_items();
                            } else {
                                if let Some(Tab { kind: TabKind::Table(t), .. }) = self.tab_mut(tab) {
                                    t.committing = false;
                                }
                                self.toast(ctx, "Changes saved", false);
                                self.load_data(tab);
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
                self.history.push(sql.clone());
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

    fn commit(&mut self, ctx: &egui::Context, id: u64) {
        let Some(Tab { kind: TabKind::Table(t), .. }) = self.tabs.iter_mut().find(|t| t.id == id) else { return };
        if t.change_count() == 0 {
            return;
        }
        match t.change_statements() {
            Ok(st) => {
                t.committing = true;
                self.history.extend(st.iter().cloned());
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
                Act::Run { tab, statements } => {
                    if statements.is_empty() {
                        continue;
                    }
                    if let Some(Tab { kind: TabKind::Query(q), .. }) = self.tab_mut(tab) {
                        q.running = true;
                        q.error = None;
                    }
                    for s in &statements {
                        if self.history.last() != Some(s) {
                            self.history.push(s.clone());
                        }
                    }
                    self.db.send(Req::Run { tab, statements });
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
                    let msg = self.export_csv(id);
                    match msg {
                        Ok(p) => self.toast(ctx, format!("Saved {p}"), false),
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
            }
        }
    }

    fn export_csv(&self, id: u64) -> Result<String, String> {
        let tab = self.tabs.iter().find(|t| t.id == id).ok_or("No tab")?;
        let (name, res) = match &tab.kind {
            TabKind::Table(t) => (t.name.clone(), &t.result),
            TabKind::Query(q) => (q.title.replace(' ', "_"), q.results.get(q.active_result).ok_or("No result to export")?),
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
        let dir = dirs::download_dir().or_else(dirs::home_dir).ok_or("No Downloads folder")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!("{name}-{stamp}.csv"));
        std::fs::write(&path, out).map_err(|e| e.to_string())?;
        Ok(path.display().to_string())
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
        if self.dialog.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.dialog = None;
        }

        // keys for the grid when nothing else has the keyboard
        if self.dialog.is_none() && ctx.memory(|m| m.focused().is_none()) {
            if let Some(a) = self.active {
                let id = self.tabs[a].id;
                let copy = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
                match &mut self.tabs[a].kind {
                    TabKind::Table(t) if t.view == TableView::Data => {
                        let n = t.row_count();
                        let nc = t.result.columns.len();
                        grid_nav(ctx, &mut t.grid, n, nc);
                        if let (Some(r), Some(c)) = (t.grid.row, t.grid.col) {
                            if ctx.input(|i| i.key_pressed(Key::Enter)) && t.kind.editable() && r < n {
                                let txt = match t.cell(r, c).0 {
                                    Cell::Text(s) => s,
                                    _ => String::new(),
                                };
                                t.grid.start_edit(r, c, txt);
                            }
                            if copy {
                                acts.push(Act::Copy(cell_text(&t.cell(r, c).0)));
                            }
                        }
                        if let Some(r) = t.grid.row {
                            if ctx.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) && t.kind.editable() {
                                t.toggle_delete(r);
                            }
                        }
                        let _ = id;
                    }
                    TabKind::Query(q) => {
                        if let Some(res) = q.results.get(q.active_result) {
                            grid_nav(ctx, &mut q.grid, res.rows.len(), res.columns.len());
                            if copy {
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
        self.apply(ctx, acts);
    }

    // ------------------------------------------------------------- drawing

    fn draw(&mut self, ctx: &egui::Context, theme: &Theme) {
        let mut acts: Vec<Act> = Vec::new();
        self.draw_toolbar(ctx, theme, &mut acts);

        if let Status::Failed(e) = &self.status {
            let e = e.clone();
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add_space(ui.available_height() * 0.25);
                ui.vertical_centered(|ui| {
                    ui.set_max_width(520.0);
                    ui.label(RichText::new("Couldn't connect").size(20.0).strong());
                    ui.add_space(6.0);
                    ui.label(RichText::new(e).color(theme.error));
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.add_space(150.0);
                        if ui.button("Back to connections").clicked() {
                            acts.push(Act::Leave);
                        }
                        if ui.button("Try again").clicked() {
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
                ui.centered_and_justified(|ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("Connecting to {}…", self.conn.display_name()));
                    });
                });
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
                        TabKind::Query(q) => draw_query_tab(ui, theme, q, id, &mut acts),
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
            .exact_height(40.0)
            .frame(
                Frame::new()
                    .fill(theme.toolbar_bg)
                    .inner_margin(Margin::symmetric(10, 6))
                    .stroke(Stroke::new(1.0_f32, theme.grid_line)),
            )
            .show(ctx, |ui| {
                let full = ui.max_rect();
                ui.horizontal_centered(|ui| {
                    if ui.button("‹ Connections").on_hover_text("Close connection and go back to the list").clicked() {
                        acts.push(Act::Leave);
                    }
                    if ui.button("⟳").on_hover_text("Refresh (⌘R)").clicked() {
                        acts.push(Act::RefreshItems);
                        if let Some(a) = self.active {
                            if let TabKind::Table(_) = self.tabs[a].kind {
                                acts.push(Act::LoadData(self.tabs[a].id));
                            }
                        }
                    }
                    if ui.button("SQL").on_hover_text("New query (⌘T)").clicked() {
                        acts.push(Act::NewQuery(String::new()));
                    }
                    if ui.button("Databases").on_hover_text("Open a database (⌘K)").clicked() {
                        acts.push(Act::Databases);
                    }
                    if self.db.pending > 0 {
                        if ui.button("■").on_hover_text("Cancel running queries").clicked() {
                            acts.push(Act::Cancel);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        toggle(ui, &mut self.show_right, Icon::PanelRight, "Show/hide details");
                        toggle(ui, &mut self.show_console, Icon::PanelBottom, "Show/hide console (⌘⇧C)");
                        toggle(ui, &mut self.show_left, Icon::PanelLeft, "Show/hide sidebar");
                    });
                });
                // the status pill in the middle
                let w = (full.width() - 430.0).clamp(200.0, 620.0);
                let pill = egui::Rect::from_center_size(full.center(), egui::vec2(w, 26.0));
                let bg = rgb(self.conn.color);
                let p = ui.painter();
                p.rect_filled(pill, CornerRadius::same(6), bg);
                p.rect_stroke(pill, CornerRadius::same(6), Stroke::new(1.0_f32, Color32::from_black_alpha(30)), egui::StrokeKind::Inside);
                let fg = text_on(bg);
                let mut x = pill.left() + 10.0;
                if self.conn.tag != Tag::None {
                    let tg = p.text(
                        egui::pos2(x, pill.center().y),
                        Align2::LEFT_CENTER,
                        self.conn.tag.label(),
                        egui::FontId::proportional(11.5),
                        Color32::WHITE,
                    );
                    let chip = tg.expand2(egui::vec2(6.0, 2.0));
                    p.rect_filled(chip, CornerRadius::same(4), tag_color(self.conn.tag));
                    p.text(egui::pos2(x, pill.center().y), Align2::LEFT_CENTER, self.conn.tag.label(), egui::FontId::proportional(11.5), Color32::WHITE);
                    x = chip.right() + 8.0;
                }
                let mut parts = vec![];
                parts.push(if self.version.is_empty() { "PostgreSQL".to_string() } else { format!("PostgreSQL {}", self.version) });
                parts.push(self.conn.display_name());
                parts.push(self.conn.database_or_default());
                match self.active.map(|a| &self.tabs[a].kind) {
                    Some(TabKind::Table(t)) => parts.push(format!("{}.{}", t.schema, t.name)),
                    _ => {
                        if !self.schema.is_empty() {
                            parts.push(self.schema.clone())
                        }
                    }
                }
                let text = parts.join(" : ");
                let galley = ui.painter().layout_no_wrap(text, egui::FontId::proportional(12.5), fg);
                let room = pill.right() - 30.0 - x;
                let pos = egui::pos2(
                    if galley.size().x < room { pill.center().x - galley.size().x / 2.0 } else { x }.max(x),
                    pill.center().y - galley.size().y / 2.0,
                );
                ui.painter().with_clip_rect(pill.shrink(4.0)).galley(pos, galley, fg);
                if self.db.pending > 0 || self.status == Status::Connecting {
                    let r = egui::Rect::from_center_size(egui::pos2(pill.right() - 15.0, pill.center().y), egui::vec2(13.0, 13.0));
                    ui.put(r, egui::Spinner::new().size(12.0).color(fg));
                }
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context, theme: &Theme, acts: &mut Vec<Act>) {
        egui::SidePanel::left("sidebar")
            .default_width(250.0)
            .width_range(160.0..=520.0)
            .frame(Frame::new().fill(theme.sidebar_bg).inner_margin(Margin::symmetric(8, 8)))
            .show(ctx, |ui| {
                // bottom switcher first so the list fills the rest
                egui::TopBottomPanel::bottom("side_mode")
                    .frame(Frame::new().fill(theme.sidebar_bg).inner_margin(Margin::symmetric(0, 6)))
                    .show_inside(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.side_mode, SideMode::Items, "Items");
                            ui.selectable_value(&mut self.side_mode, SideMode::History, "History");
                        });
                    });
                if self.side_mode == SideMode::History {
                    ui.label(RichText::new("Queries run in this session").small().color(theme.muted));
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        for h in self.history.iter().rev() {
                            let first: String = h.lines().next().unwrap_or("").chars().take(80).collect();
                            let r = ui.add(
                                egui::Label::new(RichText::new(first).monospace().size(11.0).color(theme.text))
                                    .truncate()
                                    .sense(Sense::click()),
                            );
                            if r.double_clicked() {
                                acts.push(Act::NewQuery(h.clone()));
                            }
                            r.on_hover_text(format!("{h}\n\nDouble-click to open in a new query"));
                        }
                    });
                    return;
                }
                let mut schema = self.schema.clone();
                egui::ComboBox::from_id_salt("schema")
                    .selected_text(if schema.is_empty() { "schema" } else { &schema })
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for s in &self.schemas {
                            ui.selectable_value(&mut schema, s.clone(), s);
                        }
                    });
                if schema != self.schema {
                    acts.push(Act::Schema(schema));
                }
                ui.add(
                    TextEdit::singleline(&mut self.search)
                        .hint_text("Search for item…")
                        .desired_width(f32::INFINITY)
                        .margin(egui::vec2(6.0, 4.0)),
                );
                ui.add_space(4.0);
                if let Some(e) = &self.items_error {
                    ui.label(RichText::new(e).color(theme.error).small());
                }
                if self.items_loading && self.items.is_empty() {
                    ui.spinner();
                }
                let needle = self.search.to_lowercase();
                let active_item = self.active.and_then(|a| match &self.tabs[a].kind {
                    TabKind::Table(t) => Some((t.schema.clone(), t.name.clone())),
                    _ => None,
                });
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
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
                        let head = ui.add(
                            egui::Label::new(
                                RichText::new(format!("{} {}  ({})", if collapsed { "▸" } else { "▾" }, section, list.len()))
                                    .size(11.5)
                                    .strong()
                                    .color(theme.muted),
                            )
                            .sense(Sense::click()),
                        );
                        if head.clicked() {
                            if collapsed {
                                self.collapsed.remove(section);
                            } else {
                                self.collapsed.insert(section);
                            }
                        }
                        if collapsed {
                            continue;
                        }
                        for item in list {
                            let selected = active_item.as_ref().is_some_and(|(s, n)| *s == item.schema && *n == item.name);
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::click());
                            if selected {
                                ui.painter().rect_filled(rect, CornerRadius::same(5), theme.accent);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(rect, CornerRadius::same(5), Color32::from_black_alpha(12));
                            }
                            let fg = if selected { Color32::WHITE } else { theme.text };
                            let ic = if selected { Color32::WHITE } else { theme.accent };
                            let ir = egui::Rect::from_center_size(egui::pos2(rect.left() + 14.0, rect.center().y), egui::vec2(12.0, 11.0));
                            match kind {
                                ItemKind::Table => paint_icon(ui.painter(), ir, Icon::Table, ic),
                                ItemKind::View | ItemKind::MatView => paint_icon(ui.painter(), ir, Icon::View, ic),
                                ItemKind::Function => {
                                    ui.painter().text(ir.center(), Align2::CENTER_CENTER, "ƒ", egui::FontId::proportional(13.0), ic);
                                }
                                ItemKind::Sequence => {
                                    ui.painter().text(ir.center(), Align2::CENTER_CENTER, "#", egui::FontId::proportional(12.0), ic);
                                }
                            }
                            let label = if kind == ItemKind::Function { format!("{}({})", item.name, item.args) } else { item.name.clone() };
                            let galley = ui.painter().layout_no_wrap(label, egui::FontId::proportional(theme.sidebar_font), fg);
                            ui.painter()
                                .with_clip_rect(rect.shrink2(egui::vec2(4.0, 0.0)))
                                .galley(egui::pos2(rect.left() + 26.0, rect.center().y - galley.size().y / 2.0), galley, fg);
                            if resp.double_clicked() {
                                acts.push(Act::OpenItem { item: item.clone(), new_tab: true, view: TableView::Data });
                            } else if resp.clicked() {
                                acts.push(Act::OpenItem { item: item.clone(), new_tab: false, view: TableView::Data });
                            }
                            resp.context_menu(|ui| {
                                ui.set_min_width(180.0);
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
                                if kind == ItemKind::Table || kind == ItemKind::View {
                                    if ui.button("Insert SELECT into a new query").clicked() {
                                        acts.push(Act::NewQuery(format!(
                                            "SELECT * FROM {} LIMIT 100;",
                                            qualified(&item.schema, &item.name)
                                        )));
                                        ui.close_menu();
                                    }
                                }
                                ui.separator();
                                let what = qualified(&item.schema, &item.name);
                                if kind == ItemKind::Table && ui.button("Truncate…").clicked() {
                                    acts.push(Act::Dialog(Dialog::Confirm {
                                        title: format!("Truncate {}?", item.name),
                                        message: "Every row in this table will be deleted. This can't be undone.".into(),
                                        statements: vec![format!("TRUNCATE TABLE {what}")],
                                        drop_item: None,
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
                                if ui.button("Drop…").clicked() {
                                    acts.push(Act::Dialog(Dialog::Confirm {
                                        title: format!("Drop {}?", item.name),
                                        message: "It will be removed from the database. This can't be undone.".into(),
                                        statements: vec![drop_sql],
                                        drop_item: Some((item.schema.clone(), item.name.clone())),
                                    }));
                                    ui.close_menu();
                                }
                            });
                        }
                        ui.add_space(6.0);
                    }
                    if !self.items_loading && self.items.is_empty() && self.items_error.is_none() {
                        ui.label(RichText::new("This schema is empty").color(theme.muted));
                    }
                });
            });
    }

    fn draw_details(&mut self, ctx: &egui::Context, theme: &Theme) {
        egui::SidePanel::right("details")
            .default_width(270.0)
            .width_range(180.0..=600.0)
            .frame(Frame::new().fill(theme.sidebar_bg).inner_margin(Margin::same(10)))
            .show(ctx, |ui| {
                ui.label(RichText::new("Details").strong());
                ui.add(
                    TextEdit::singleline(&mut self.details_search)
                        .hint_text("Search for field…")
                        .desired_width(f32::INFINITY)
                        .margin(egui::vec2(6.0, 4.0)),
                );
                ui.add_space(6.0);
                let needle = self.details_search.to_lowercase();
                let Some(a) = self.active else {
                    ui.label(RichText::new("No row selected").color(theme.muted));
                    return;
                };
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match &mut self.tabs[a].kind {
                    TabKind::Table(t) => {
                        let Some(r) = t.grid.row.filter(|r| *r < t.row_count()) else {
                            ui.label(RichText::new("No row selected").color(theme.muted));
                            return;
                        };
                        let nc = t.result.columns.len();
                        if t.details_row != Some(r) || t.details_buf.len() != nc {
                            t.details_buf = (0..nc).map(|c| cell_text_raw(&t.cell(r, c).0)).collect();
                            t.details_row = Some(r);
                        }
                        let editable = t.kind.editable() && !t.deleted.contains(&r);
                        for c in 0..nc {
                            let name = t.result.columns[c].clone();
                            if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                                continue;
                            }
                            let ty = t.meta.type_of(&name).to_string();
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&name).strong().size(12.0));
                                ui.label(RichText::new(ty).size(11.0).color(theme.muted));
                            });
                            let value = t.cell(r, c).0;
                            let hint = match value {
                                Cell::Null => "NULL",
                                Cell::Default => "DEFAULT",
                                _ => "",
                            };
                            let multiline = t.details_buf[c].contains('\n') || t.details_buf[c].len() > 60;
                            let te = if multiline {
                                TextEdit::multiline(&mut t.details_buf[c]).desired_rows(3)
                            } else {
                                TextEdit::singleline(&mut t.details_buf[c])
                            }
                            .hint_text(hint)
                            .desired_width(f32::INFINITY)
                            .interactive(editable);
                            let resp = ui.add(te);
                            if resp.changed() {
                                let v = t.details_buf[c].clone();
                                t.set_value(r, c, Some(v));
                            }
                            if editable && hint != "NULL" {
                                resp.context_menu(|ui| {
                                    if ui.button("Set NULL").clicked() {
                                        t.set_value(r, c, None);
                                        t.details_buf[c].clear();
                                        ui.close_menu();
                                    }
                                });
                            }
                            ui.add_space(4.0);
                        }
                    }
                    TabKind::Query(q) => {
                        let Some(res) = q.results.get(q.active_result) else { return };
                        let Some(row) = q.grid.row.and_then(|r| res.rows.get(r)) else {
                            ui.label(RichText::new("No row selected").color(theme.muted));
                            return;
                        };
                        for (c, name) in res.columns.iter().enumerate() {
                            if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                                continue;
                            }
                            ui.label(RichText::new(name).strong().size(12.0));
                            let mut v = row.get(c).cloned().flatten().unwrap_or_default();
                            let null = row.get(c).map(|v| v.is_none()).unwrap_or(true);
                            ui.add(
                                TextEdit::multiline(&mut v)
                                    .desired_rows(1)
                                    .hint_text(if null { "NULL" } else { "" })
                                    .desired_width(f32::INFINITY)
                                    .interactive(false),
                            );
                            ui.add_space(4.0);
                        }
                    }
                });
            });
    }

    fn draw_console(&mut self, ctx: &egui::Context, theme: &Theme) {
        egui::TopBottomPanel::bottom("console")
            .resizable(true)
            .default_height(170.0)
            .frame(Frame::new().fill(Color32::from_rgb(0xFA, 0xFA, 0xFB)).inner_margin(Margin::same(8)).stroke(Stroke::new(1.0_f32, theme.grid_line)))
            .show(ctx, |ui| {
                ui.set_min_height(ui.available_height());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Console").strong());
                    ui.label(RichText::new("every statement sent to the server").small().color(theme.muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Clear").clicked() {
                            self.log.clear();
                        }
                    });
                });
                egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    for l in &self.log {
                        ui.label(
                            RichText::new(format!("-- {} ms{}", l.ms, if l.ok { "" } else { "  ✖ failed" }))
                                .monospace()
                                .size(10.5)
                                .color(if l.ok { theme.muted } else { theme.error }),
                        );
                        ui.label(RichText::new(&l.sql).monospace().size(11.0).color(theme.text));
                    }
                });
            });
    }

    fn draw_tab_bar(&mut self, ui: &mut egui::Ui, theme: &Theme, acts: &mut Vec<Act>) {
        if self.tabs.is_empty() {
            return;
        }
        egui::TopBottomPanel::top("tabbar")
            .exact_height(30.0)
            .frame(Frame::new().fill(theme.header_bg).stroke(Stroke::new(1.0_f32, theme.grid_line)))
            .show_inside(ui, |ui| {
                egui::ScrollArea::horizontal().id_salt("tabs_scroll").show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let n = self.tabs.len();
                        let w = ((ui.available_width() - 34.0) / n as f32).clamp(110.0, 220.0);
                        for i in 0..n {
                            let active = self.active == Some(i);
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 29.0), Sense::click());
                            let bg = if active { Color32::WHITE } else { theme.header_bg };
                            ui.painter().rect_filled(rect, 0.0, bg);
                            ui.painter().vline(rect.right(), rect.y_range(), Stroke::new(1.0_f32, theme.grid_line));
                            if active {
                                ui.painter().hline(rect.x_range(), rect.top() + 1.0, Stroke::new(2.0_f32, theme.accent));
                            }
                            let dirty = match &self.tabs[i].kind {
                                TabKind::Table(t) => t.change_count() > 0,
                                _ => false,
                            };
                            let icon = match &self.tabs[i].kind {
                                TabKind::Table(_) => "",
                                TabKind::Query(_) => "",
                            };
                            let title = format!("{}{}{}", icon, self.tabs[i].title(), if dirty { " •" } else { "" });
                            let galley = ui.painter().layout_no_wrap(
                                title,
                                egui::FontId::proportional(12.5),
                                if active { theme.text } else { theme.muted },
                            );
                            let tr = rect.shrink2(egui::vec2(24.0, 0.0));
                            let pos = egui::pos2(
                                (tr.center().x - galley.size().x / 2.0).max(tr.left()),
                                rect.center().y - galley.size().y / 2.0,
                            );
                            ui.painter().with_clip_rect(tr).galley(pos, galley, theme.text);
                            let close = egui::Rect::from_center_size(egui::pos2(rect.left() + 12.0, rect.center().y), egui::vec2(16.0, 16.0));
                            let hovered_close = resp.hover_pos().is_some_and(|p| close.contains(p));
                            if resp.hovered() || active {
                                ui.painter().text(
                                    close.center(),
                                    Align2::CENTER_CENTER,
                                    "×",
                                    egui::FontId::proportional(14.0),
                                    if hovered_close { theme.text } else { theme.muted },
                                );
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
                        if ui.add_sized([30.0, 29.0], egui::Button::new("+").frame(false)).on_hover_text("New query (⌘T)").clicked() {
                            acts.push(Act::NewQuery(String::new()));
                        }
                    });
                });
            });
    }

    fn draw_dialog(&mut self, ctx: &egui::Context, theme: &Theme, acts: &mut Vec<Act>) {
        let Some(d) = &mut self.dialog else { return };
        let mut close = false;
        match d {
            Dialog::Confirm { title, message, statements, drop_item } => {
                egui::Modal::new(egui::Id::new("confirm")).show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui.label(RichText::new(title.as_str()).strong().size(15.0));
                    ui.label(message.as_str());
                    ui.add_space(4.0);
                    for s in statements.iter() {
                        ui.label(RichText::new(s).monospace().color(theme.muted));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new("OK").color(Color32::WHITE)).fill(theme.error)).clicked() {
                            if let Some((s, n)) = drop_item.take() {
                                if let Some(i) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Table(tt) if tt.schema == s && tt.name == n)) {
                                    acts.push(Act::CloseTab(i));
                                }
                            }
                            let st = std::mem::take(statements);
                            self.history.extend(st.iter().cloned());
                            self.db.send(Req::Batch { tab: 0, statements: st });
                            close = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
            }
            Dialog::Preview { sql } => {
                egui::Modal::new(egui::Id::new("preview")).show(ctx, |ui| {
                    ui.set_width(620.0);
                    ui.label(RichText::new("Changes to be saved").strong().size(15.0));
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        let mut s = sql.clone();
                        ui.add(TextEdit::multiline(&mut s).code_editor().desired_width(f32::INFINITY).interactive(true));
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(sql.clone());
                        }
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                });
            }
            Dialog::Databases { list, filter } => {
                egui::Modal::new(egui::Id::new("dbs")).show(ctx, |ui| {
                    ui.set_width(360.0);
                    ui.label(RichText::new("Open database").strong().size(15.0));
                    let r = ui.add(TextEdit::singleline(filter).hint_text("Search…").desired_width(f32::INFINITY));
                    r.request_focus();
                    match list {
                        None => {
                            ui.spinner();
                        }
                        Some(l) => {
                            let f = filter.to_lowercase();
                            let shown: Vec<&String> = l.iter().filter(|d| d.to_lowercase().contains(&f)).collect();
                            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                                for d in &shown {
                                    let current = **d == self.conn.database_or_default();
                                    if ui.selectable_label(current, d.as_str()).clicked() {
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
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            }
            Dialog::OpenAnything { filter } => {
                egui::Modal::new(egui::Id::new("anything")).show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui.label(RichText::new("Open anything").strong().size(15.0));
                    let r = ui.add(TextEdit::singleline(filter).hint_text("Table, view or function name…").desired_width(f32::INFINITY));
                    r.request_focus();
                    let f = filter.to_lowercase();
                    let shown: Vec<&Item> = self.items.iter().filter(|i| i.name.to_lowercase().contains(&f)).take(50).collect();
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for it in &shown {
                            if ui.selectable_label(false, format!("{}  ·  {}", it.name, it.kind.section())).clicked() {
                                acts.push(Act::OpenItem { item: (*it).clone(), new_tab: true, view: TableView::Data });
                                close = true;
                            }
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

    fn draw_toast(&mut self, ctx: &egui::Context, theme: &Theme) {
        let Some((msg, err, until)) = &self.toast else { return };
        let now = ctx.input(|i| i.time);
        if now > *until {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        egui::Area::new(egui::Id::new("toast"))
            .anchor(Align2::CENTER_BOTTOM, [0.0, -54.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(if *err { Color32::from_rgb(0xFD, 0xEC, 0xEA) } else { Color32::from_rgb(0x2B, 0x2B, 0x2E) })
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(14, 9))
                    .shadow(egui::Shadow { offset: [0, 3], blur: 12, spread: 0, color: Color32::from_black_alpha(40) })
                    .show(ui, |ui| {
                        ui.set_max_width(560.0);
                        ui.label(RichText::new(msg.as_str()).color(if *err { theme.error } else { Color32::WHITE }));
                    });
            });
    }
}

#[derive(Clone, Copy)]
enum Icon {
    PanelLeft,
    PanelRight,
    PanelBottom,
    Table,
    View,
}

/// Small line icons, drawn so they never depend on a font having the symbol.
fn paint_icon(p: &egui::Painter, r: egui::Rect, icon: Icon, color: Color32) {
    let st = Stroke::new(1.2_f32, color);
    let rr = CornerRadius::same(2);
    match icon {
        Icon::PanelLeft | Icon::PanelRight | Icon::PanelBottom => {
            p.rect_stroke(r, rr, st, egui::StrokeKind::Middle);
            let part = match icon {
                Icon::PanelLeft => egui::Rect::from_min_max(r.min, egui::pos2(r.left() + r.width() * 0.33, r.bottom())),
                Icon::PanelRight => egui::Rect::from_min_max(egui::pos2(r.right() - r.width() * 0.33, r.top()), r.max),
                _ => egui::Rect::from_min_max(egui::pos2(r.left(), r.bottom() - r.height() * 0.35), r.max),
            };
            p.rect_filled(part, rr, color);
        }
        Icon::Table => {
            p.rect_stroke(r, rr, st, egui::StrokeKind::Middle);
            let h = r.height() / 3.0;
            p.rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(r.width(), h)), rr, color);
            p.hline(r.x_range(), r.top() + 2.0 * h, st);
            p.vline(r.center().x, egui::Rangef::new(r.top() + h, r.bottom()), st);
        }
        Icon::View => {
            p.rect_stroke(r, rr, st, egui::StrokeKind::Middle);
            let y1 = r.top() + r.height() * 0.38;
            let y2 = r.top() + r.height() * 0.68;
            p.hline(egui::Rangef::new(r.left() + 2.5, r.right() - 2.5), y1, st);
            p.hline(egui::Rangef::new(r.left() + 2.5, r.right() - 5.0), y2, st);
        }
    }
}

fn toggle(ui: &mut egui::Ui, on: &mut bool, icon: Icon, tip: &str) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(30.0, 24.0), Sense::click());
    let bg = if *on {
        Color32::from_rgb(0xD5, 0xD5, 0xDA)
    } else if resp.hovered() {
        Color32::from_rgb(0xDE, 0xDE, 0xE2)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
    let color = if *on { Color32::from_rgb(0x30, 0x30, 0x34) } else { Color32::from_rgb(0x70, 0x70, 0x76) };
    paint_icon(ui.painter(), egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 12.0)), icon, color);
    if resp.on_hover_text(tip).clicked() {
        *on = !*on;
    }
}

fn grid_nav(ctx: &egui::Context, g: &mut GridState, rows: usize, cols: usize) {
    if rows == 0 || g.editing.is_some() {
        return;
    }
    ctx.input(|i| {
        if i.key_pressed(Key::ArrowDown) {
            let r = g.row.map(|r| (r + 1).min(rows - 1)).unwrap_or(0);
            g.row = Some(r);
            g.scroll_to = Some(r);
        }
        if i.key_pressed(Key::ArrowUp) {
            let r = g.row.map(|r| r.saturating_sub(1)).unwrap_or(0);
            g.row = Some(r);
            g.scroll_to = Some(r);
        }
        if cols > 0 && i.key_pressed(Key::ArrowRight) {
            g.col = Some(g.col.map(|c| (c + 1).min(cols - 1)).unwrap_or(0));
            g.row.get_or_insert(0);
        }
        if cols > 0 && i.key_pressed(Key::ArrowLeft) {
            g.col = Some(g.col.map(|c| c.saturating_sub(1)).unwrap_or(0));
            g.row.get_or_insert(0);
        }
    });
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

fn draw_empty_workspace(ui: &mut egui::Ui, theme: &Theme, acts: &mut Vec<Act>) {
    ui.add_space(ui.available_height() * 0.3);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("Pick a table on the left to see its rows").size(16.0).color(theme.text));
        ui.add_space(6.0);
        ui.label(RichText::new("or start writing SQL").color(theme.muted));
        ui.add_space(12.0);
        if ui.button("New SQL query  (⌘T)").clicked() {
            acts.push(Act::NewQuery(String::new()));
        }
        ui.add_space(20.0);
        for (k, d) in [
            ("⌘T", "New SQL query"),
            ("⌘↵", "Run the current statement"),
            ("⌘S", "Save changes"),
            ("⌘R", "Refresh"),
            ("⌘F", "Filter rows"),
            ("⌘P", "Open anything"),
            ("⌘K", "Open a database"),
        ] {
            ui.label(RichText::new(format!("{k}   {d}")).color(theme.muted).size(12.0));
        }
    });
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
            paging_open: false,
            paging_text: (limit.to_string(), "0".into()),
            details_row: None,
            details_buf: Vec::new(),
        }
    }

    fn row_count(&self) -> usize {
        self.result.rows.len() + self.new_rows.len()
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
        if self.details_row == Some(r) {
            self.details_row = None;
        }
    }

    fn toggle_delete(&mut self, r: usize) {
        let n = self.result.rows.len();
        if r < n {
            if !self.deleted.remove(&r) {
                self.deleted.insert(r);
            }
        } else if r - n < self.new_rows.len() {
            self.new_rows.remove(r - n);
            self.grid.row = None;
        }
        self.details_row = None;
    }

    fn add_row(&mut self) {
        let nc = self.result.columns.len();
        self.new_rows.push(vec![Cell::Default; nc]);
        let r = self.row_count() - 1;
        self.grid.row = Some(r);
        self.grid.col = Some(0);
        self.grid.scroll_to = Some(r);
        self.details_row = None;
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
        self.grid.row = Some(nr);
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

fn draw_table_tab(ui: &mut egui::Ui, theme: &Theme, t: &mut TableTab, id: u64, _items: &[Item], acts: &mut Vec<Act>) {
    // bottom bar
    egui::TopBottomPanel::bottom(egui::Id::new(("bottom", id)))
        .exact_height(34.0)
        .frame(Frame::new().fill(theme.header_bg).inner_margin(Margin::symmetric(8, 4)).stroke(Stroke::new(1.0_f32, theme.grid_line)))
        .show_inside(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let mut v = t.view;
                ui.selectable_value(&mut v, TableView::Data, "Data");
                if t.kind != ItemKind::Sequence {
                    ui.selectable_value(&mut v, TableView::Structure, "Structure");
                }
                if v != t.view {
                    t.view = v;
                    if v == TableView::Structure && t.structure.is_none() && !t.structure_loading {
                        acts.push(Act::LoadStructure(id));
                    }
                }
                ui.separator();
                if t.view == TableView::Data {
                    let editable = t.kind.editable();
                    if ui.add_enabled(editable, egui::Button::new("+ Row")).on_hover_text("Add a new row").clicked() {
                        t.add_row();
                    }
                    let can_del = editable && t.grid.row.is_some();
                    if ui.add_enabled(can_del, egui::Button::new("− Row")).on_hover_text("Delete the selected row (⌫)").clicked() {
                        if let Some(r) = t.grid.row {
                            t.toggle_delete(r);
                        }
                    }
                    let n = t.change_count();
                    if n > 0 {
                        ui.separator();
                        ui.label(RichText::new(format!("{n} change{}", if n == 1 { "" } else { "s" })).color(theme.text));
                        if ui.button("Preview").on_hover_text("Show the SQL that will run").clicked() {
                            match t.change_statements() {
                                Ok(st) => acts.push(Act::Dialog(Dialog::Preview { sql: st.join(";\n") + ";" })),
                                Err(e) => acts.push(Act::Toast(e, true)),
                            }
                        }
                        if ui.button("Discard").clicked() {
                            t.edits.clear();
                            t.deleted.clear();
                            t.new_rows.clear();
                            t.details_row = None;
                            t.grid.row = None;
                        }
                        let label = if t.committing { "Saving…" } else { "Commit  ⌘S" };
                        if ui
                            .add_enabled(!t.committing, egui::Button::new(RichText::new(label).color(Color32::WHITE)).fill(theme.accent))
                            .clicked()
                        {
                            acts.push(Act::Commit(id));
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if t.view == TableView::Data {
                        let next_ok = t.result.rows.len() as u64 >= t.limit as u64;
                        if ui.add_enabled(next_ok, egui::Button::new("›")).on_hover_text("Next page").clicked() {
                            t.offset += t.limit as u64;
                            acts.push(Act::LoadData(id));
                        }
                        let first = if t.result.rows.is_empty() { 0 } else { t.offset + 1 };
                        let last = t.offset + t.result.rows.len() as u64;
                        let total = match t.total {
                            Some(n) if t.estimated => format!(" of ~{}", group(n)),
                            Some(n) => format!(" of {}", group(n)),
                            None => String::new(),
                        };
                        let pr = ui
                            .add(egui::Button::new(format!("{}–{}{} rows", group(first as i64), group(last as i64), total)).frame(false))
                            .on_hover_text("Change the page size or offset");
                        if pr.clicked() {
                            t.paging_open = !t.paging_open;
                            t.paging_text = (t.limit.to_string(), t.offset.to_string());
                        }
                        if ui.add_enabled(t.offset > 0, egui::Button::new("‹")).on_hover_text("Previous page").clicked() {
                            t.offset = t.offset.saturating_sub(t.limit as u64);
                            acts.push(Act::LoadData(id));
                        }
                        ui.separator();
                        let ftxt = if t.filters.iter().any(|f| f.enabled) && !t.applied_where.is_empty() { "Filters •" } else { "Filters" };
                        if ui.add(egui::Button::new(ftxt).selected(t.show_filters)).on_hover_text("⌘F").clicked() {
                            t.show_filters = !t.show_filters;
                            if t.show_filters && t.filters.is_empty() {
                                t.filters.push(Filter::default());
                            }
                        }
                        if ui.button("Export").on_hover_text("Save this page as a CSV file in Downloads").clicked() {
                            acts.push(Act::ExportCsv(id));
                        }
                        if ui.button("⟳").on_hover_text("Reload (⌘R)").clicked() {
                            acts.push(Act::LoadData(id));
                        }
                        if t.loading {
                            ui.spinner();
                        } else if t.elapsed_ms > 0 {
                            ui.label(RichText::new(format!("{} ms", t.elapsed_ms)).small().color(theme.muted));
                        }
                        if t.paging_open {
                            egui::Window::new("Paging")
                                .id(egui::Id::new(("paging", id)))
                                .title_bar(false)
                                .resizable(false)
                                .fixed_pos(pr.rect.left_top() - egui::vec2(20.0, 100.0))
                                .show(ui.ctx(), |ui| {
                                    egui::Grid::new(("pg", id)).show(ui, |ui| {
                                        ui.label("Limit");
                                        ui.add(TextEdit::singleline(&mut t.paging_text.0).desired_width(80.0));
                                        ui.end_row();
                                        ui.label("Offset");
                                        ui.add(TextEdit::singleline(&mut t.paging_text.1).desired_width(80.0));
                                        ui.end_row();
                                    });
                                    ui.horizontal(|ui| {
                                        if ui.button("Apply").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                                            t.limit = t.paging_text.0.trim().parse().unwrap_or(t.limit).max(1);
                                            t.offset = t.paging_text.1.trim().parse().unwrap_or(t.offset);
                                            t.paging_open = false;
                                            acts.push(Act::LoadData(id));
                                        }
                                        if ui.button("Cancel").clicked() {
                                            t.paging_open = false;
                                        }
                                    });
                                });
                        }
                    } else if ui.button("⟳").clicked() {
                        acts.push(Act::LoadStructure(id));
                    }
                });
            });
        });

    if t.view == TableView::Structure {
        egui::CentralPanel::default().frame(Frame::new().fill(theme.window_bg)).show_inside(ui, |ui| {
            draw_structure(ui, theme, t, id);
        });
        return;
    }

    if t.show_filters {
        draw_filters(ui, theme, t, id, acts);
    }

    egui::CentralPanel::default().frame(Frame::new().fill(theme.window_bg)).show_inside(ui, |ui| {
        if let Some(e) = &t.error {
            Frame::new().fill(Color32::from_rgb(0xFD, 0xEC, 0xEA)).inner_margin(Margin::same(10)).show(ui, |ui| {
                ui.label(RichText::new(e).color(theme.error));
            });
        }
        if t.result.columns.is_empty() && t.loading {
            ui.centered_and_justified(|ui| {
                ui.spinner();
            });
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
                }
            })
            .collect();
        let grid = Grid {
            id: &format!("table-grid-{id}"),
            columns: &columns,
            n_rows: t.row_count(),
            editable: t.kind.editable(),
            row_numbers: true,
            first_row_number: t.offset,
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
                GridEvent::Commit { row, col, value } => {
                    let current = t.cell(row, col).0;
                    if current != Cell::Text(value.clone()) && !(value.is_empty() && current != Cell::Text(String::new()) && current != Cell::Null && false) {
                        t.set_value(row, col, Some(value));
                    }
                }
                GridEvent::SetNull { row, col } => t.set_value(row, col, None),
                GridEvent::SetEmpty { row, col } => t.set_value(row, col, Some(String::new())),
                GridEvent::DeleteRow(r) => t.toggle_delete(r),
                GridEvent::DuplicateRow(r) => t.duplicate_row(r),
                GridEvent::CopyCell(r, c) => acts.push(Act::Copy(cell_text(&t.cell(r, c).0))),
                GridEvent::CopyRow(r) => {
                    let s: Vec<String> = (0..t.result.columns.len()).map(|c| cell_text(&t.cell(r, c).0)).collect();
                    acts.push(Act::Copy(s.join("\t")));
                }
                GridEvent::CopyRowInsert(r) => acts.push(Act::Copy(t.row_as_insert(r))),
                GridEvent::QuickFilter { col, value } => {
                    let name = t.result.columns[col].clone();
                    t.filters = vec![match value {
                        Cell::Null => Filter { column: name, op: FilterOp::IsNull, ..Default::default() },
                        Cell::Default => Filter { column: name, op: FilterOp::IsNull, ..Default::default() },
                        Cell::Text(v) => Filter { column: name, op: FilterOp::Eq, value: v, ..Default::default() },
                    }];
                    t.show_filters = true;
                    t.offset = 0;
                    acts.push(Act::LoadData(id));
                }
            }
        }
        if t.result.rows.is_empty() && t.new_rows.is_empty() && !t.loading && t.error.is_none() {
            ui.label(RichText::new("No rows").color(theme.muted));
        }
    });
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
        .frame(Frame::new().fill(theme.header_bg).inner_margin(Margin::symmetric(8, 6)).stroke(Stroke::new(1.0_f32, theme.grid_line)))
        .show_inside(ui, |ui| {
            let cols: Vec<String> = if t.meta.columns.is_empty() {
                t.result.columns.clone()
            } else {
                t.meta.columns.iter().map(|c| c.name.clone()).collect()
            };
            let mut apply = false;
            let mut remove = None;
            let mut add_after = None;
            for (i, f) in t.filters.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut f.enabled, "");
                    egui::ComboBox::from_id_salt(("fcol", id, i))
                        .selected_text(if f.column.is_empty() { "Any column" } else { &f.column })
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut f.column, String::new(), "Any column");
                            for c in &cols {
                                ui.selectable_value(&mut f.column, c.clone(), c);
                            }
                        });
                    egui::ComboBox::from_id_salt(("fop", id, i)).selected_text(f.op.label()).width(110.0).show_ui(ui, |ui| {
                        for op in FilterOp::ALL {
                            ui.selectable_value(&mut f.op, op, op.label());
                        }
                    });
                    if f.op.needs_value() {
                        let hint = match f.op {
                            FilterOp::In | FilterOp::NotIn => "a, b, c",
                            FilterOp::Raw => "price > 10 AND …",
                            _ => "EMPTY",
                        };
                        let w = if f.op.needs_second() { 140.0 } else { 260.0 };
                        let r = ui.add(TextEdit::singleline(&mut f.value).hint_text(hint).desired_width(w));
                        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            apply = true;
                        }
                        if f.op.needs_second() {
                            ui.label("and");
                            let r2 = ui.add(TextEdit::singleline(&mut f.value2).desired_width(140.0));
                            if r2.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                apply = true;
                            }
                        }
                    }
                    if ui.small_button("+").on_hover_text("Add a filter").clicked() {
                        add_after = Some(i);
                    }
                    if ui.small_button("−").on_hover_text("Remove this filter").clicked() {
                        remove = Some(i);
                    }
                    if i == 0 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Clear").on_hover_text("Reload without filters").clicked() {
                                remove = Some(usize::MAX);
                            }
                            if ui.add(egui::Button::new(RichText::new("Apply").color(Color32::WHITE)).fill(theme.accent)).clicked() {
                                apply = true;
                            }
                            egui::ComboBox::from_id_salt(("fandor", id))
                                .selected_text(if t.filters_or { "Match any (OR)" } else { "Match all (AND)" })
                                .width(130.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut t.filters_or, false, "Match all (AND)");
                                    ui.selectable_value(&mut t.filters_or, true, "Match any (OR)");
                                });
                        });
                    }
                });
            }
            if let Some(i) = add_after {
                let col = t.filters[i].column.clone();
                t.filters.insert(i + 1, Filter { column: col, ..Default::default() });
            }
            if let Some(i) = remove {
                if i == usize::MAX {
                    t.filters = vec![Filter::default()];
                    apply = true;
                } else {
                    t.filters.remove(i);
                    if t.filters.is_empty() {
                        t.show_filters = false;
                    }
                    apply = true;
                }
            }
            if !t.applied_where.is_empty() {
                ui.label(RichText::new(format!("WHERE {}", t.applied_where)).monospace().size(10.5).color(theme.muted));
            }
            if apply {
                t.offset = 0;
                acts.push(Act::LoadData(id));
            }
        });
}

fn draw_structure(ui: &mut egui::Ui, theme: &Theme, t: &mut TableTab, id: u64) {
    if let Some(e) = &t.structure_error {
        ui.label(RichText::new(e).color(theme.error));
    }
    let Some(s) = &t.structure else {
        ui.centered_and_justified(|ui| {
            ui.spinner();
        });
        return;
    };
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let sections: [(&str, &QueryResult); 4] = [
            ("Columns", &s.columns),
            ("Indexes", &s.indexes),
            ("Constraints", &s.constraints),
            ("Triggers", &s.triggers),
        ];
        for (title, res) in sections {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(title).strong().size(13.5));
                ui.label(RichText::new(format!("{}", res.rows.len())).color(theme.muted));
            });
            if res.rows.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new("None").color(theme.muted));
                });
                continue;
            }
            let h = (res.rows.len() as f32 + 1.0) * (theme.row_height + 1.0) + 8.0;
            ui.allocate_ui(egui::vec2(ui.available_width(), h), |ui| {
                let cols: Vec<GridCol> = res
                    .columns
                    .iter()
                    .map(|c| GridCol { name: c.clone(), type_name: String::new(), sort: None, numeric: false })
                    .collect();
                let mut gs = GridState::default();
                Grid {
                    id: &format!("struct-{title}-{id}"),
                    columns: &cols,
                    n_rows: res.rows.len(),
                    editable: false,
                    row_numbers: false,
                    first_row_number: 0,
                }
                .show(ui, theme, &mut gs, &|r, c| {
                    (res.rows[r].get(c).cloned().flatten().map(Cell::Text).unwrap_or(Cell::Null), Mark::Normal)
                });
            });
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(
                RichText::new("Changing columns and indexes from here comes in a later version; use a SQL query for now.")
                    .small()
                    .color(theme.muted),
            );
        });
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

fn draw_query_tab(ui: &mut egui::Ui, theme: &Theme, q: &mut QueryTab, id: u64, acts: &mut Vec<Act>) {
    egui::TopBottomPanel::top(egui::Id::new(("qtool", id)))
        .exact_height(34.0)
        .frame(Frame::new().fill(theme.header_bg).inner_margin(Margin::symmetric(8, 4)).stroke(Stroke::new(1.0_f32, theme.grid_line)))
        .show_inside(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let run = egui::Button::new(RichText::new("▶ Run Current").color(Color32::WHITE)).fill(theme.accent);
                if ui.add_enabled(!q.running, run).on_hover_text("Run the statement under the cursor, or the selection (⌘↵)").clicked() {
                    acts.push(Act::Run { tab: id, statements: q.current_statements() });
                }
                if ui.add_enabled(!q.running, egui::Button::new("Run All")).on_hover_text("⌘⇧↵").clicked() {
                    acts.push(Act::Run { tab: id, statements: sql::all_statements(&q.sql) });
                }
                if q.running {
                    if ui.button("■ Stop").clicked() {
                        acts.push(Act::Cancel);
                    }
                    ui.spinner();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Export").on_hover_text("Save the result as a CSV file in Downloads").clicked() {
                        acts.push(Act::ExportCsv(id));
                    }
                    if ui.button("Clear").clicked() {
                        q.sql.clear();
                    }
                });
            });
        });

    egui::TopBottomPanel::bottom(egui::Id::new(("qres", id)))
        .resizable(true)
        .default_height((ui.available_height() * 0.5).max(240.0))
        .min_height(160.0)
        .frame(Frame::new().fill(theme.window_bg).stroke(Stroke::new(1.0_f32, theme.grid_line)))
        .show_inside(ui, |ui| {
            ui.set_min_height(ui.available_height());
            if let Some(e) = &q.error {
                Frame::new().fill(Color32::from_rgb(0xFD, 0xEC, 0xEA)).inner_margin(Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(e).color(theme.error).monospace().size(11.5));
                });
            }
            if q.results.is_empty() {
                if q.error.is_none() {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(if q.running { "Running…" } else { "Results appear here" }).color(theme.muted));
                    });
                }
                return;
            }
            if q.results.len() > 1 {
                ui.horizontal(|ui| {
                    for (i, r) in q.results.iter().enumerate() {
                        let label = if r.has_rows() { format!("Result {}", i + 1) } else { format!("Message {}", i + 1) };
                        if ui.selectable_label(q.active_result == i, label).clicked() {
                            q.active_result = i;
                            q.grid.reset();
                        }
                    }
                });
            }
            let idx = q.active_result.min(q.results.len() - 1);
            let res = &q.results[idx];
            egui::TopBottomPanel::bottom(egui::Id::new(("qstatus", id)))
                .exact_height(24.0)
                .frame(Frame::new().fill(theme.header_bg).inner_margin(Margin::symmetric(8, 3)))
                .show_inside(ui, |ui| {
                    let first: String = res.statement.lines().next().unwrap_or("").chars().take(120).collect();
                    let msg = if res.has_rows() {
                        format!("{} row{} · {} ms", group(res.rows.len() as i64), if res.rows.len() == 1 { "" } else { "s" }, res.elapsed_ms)
                    } else {
                        format!("Query OK{} · {} ms", res.affected.map(|n| format!(", {n} rows affected")).unwrap_or_default(), res.elapsed_ms)
                    };
                    ui.horizontal_centered(|ui| {
                        ui.label(RichText::new(msg).size(11.5).color(theme.text));
                        ui.label(RichText::new(first).monospace().size(10.5).color(theme.muted));
                    });
                });
            if res.has_rows() {
                let cols: Vec<GridCol> = res
                    .columns
                    .iter()
                    .map(|c| GridCol { name: c.clone(), type_name: String::new(), sort: None, numeric: false })
                    .collect();
                let mut gs = std::mem::take(&mut q.grid);
                let events = Grid {
                    id: &format!("q-{id}-{idx}"),
                    columns: &cols,
                    n_rows: res.rows.len(),
                    editable: false,
                    row_numbers: true,
                    first_row_number: 0,
                }
                .show(ui, theme, &mut gs, &|r, c| {
                    (res.rows[r].get(c).cloned().flatten().map(Cell::Text).unwrap_or(Cell::Null), Mark::Normal)
                });
                q.grid = gs;
                for ev in events {
                    match ev {
                        GridEvent::CopyCell(r, c) => acts.push(Act::Copy(
                            res.rows[r].get(c).cloned().flatten().unwrap_or_else(|| "NULL".into()),
                        )),
                        GridEvent::CopyRow(r) | GridEvent::CopyRowInsert(r) => acts.push(Act::Copy(
                            res.rows[r].iter().map(|v| v.clone().unwrap_or_else(|| "NULL".into())).collect::<Vec<_>>().join("\t"),
                        )),
                        _ => {}
                    }
                }
            } else {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    ui.label(RichText::new(&res.statement).monospace().color(theme.text));
                });
            }
        });

    egui::CentralPanel::default().frame(Frame::new().fill(Color32::WHITE)).show_inside(ui, |ui| {
        if q.loading_def {
            ui.spinner();
        }
        let font = egui::FontId::monospace(theme.sql_font);
        egui::ScrollArea::both().id_salt(("editor", id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let lines = q.sql.split('\n').count().max(1);
                let nums: String = (1..=lines).map(|n| format!("{n:>3}\n")).collect();
                Frame::new().fill(Color32::from_rgb(0xF7, 0xF7, 0xF8)).inner_margin(Margin { left: 6, right: 6, top: 4, bottom: 4 }).show(ui, |ui| {
                    ui.label(RichText::new(nums.trim_end()).font(font.clone()).color(theme.null_text));
                });
                let colors = &theme.sql;
                let font2 = font.clone();
                let mut layouter = |ui: &egui::Ui, text: &str, wrap: f32| {
                    let mut job = sql::highlight(text, font2.clone(), colors);
                    let _ = wrap; // no wrapping, so line numbers stay aligned
                    job.wrap.max_width = f32::INFINITY;
                    ui.fonts(|f| f.layout_job(job))
                };
                let out = TextEdit::multiline(&mut q.sql)
                    .id(egui::Id::new(("sql", id)))
                    .font(font.clone())
                    .code_editor()
                    .frame(false)
                    .lock_focus(true)
                    .desired_width(f32::INFINITY)
                    .desired_rows(18)
                    .margin(egui::vec2(8.0, 4.0))
                    .hint_text("-- Write SQL here, then press ⌘↵ to run the statement under the cursor")
                    .layouter(&mut layouter)
                    .show(ui);
                if let Some(cr) = out.cursor_range {
                    q.cursor = (cr.primary.ccursor.index, cr.secondary.ccursor.index);
                }
            });
        });
    });
    let _ = Arc::new(0);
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
        t.toggle_delete(1);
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
    fn no_primary_key_refuses_updates() {
        let mut t = tab();
        for c in &mut t.meta.columns {
            c.primary = false;
        }
        t.set_value(0, 1, Some("x".into()));
        assert!(t.change_statements().is_err());
    }
}
