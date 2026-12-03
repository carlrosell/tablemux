//! Server activity: the sessions connected to the server, refreshed every few seconds on a
//! connection of its own, so it still works while another tab's query is stuck.

use crate::db::{DbHandle, Req, Resp, Session};
use crate::model::Connection;
use crate::theme::{error_box, icon_button_sized, search_field, segmented, text_trunc, Icon, Theme};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Layout, RichText, Sense, Stroke};
use std::collections::HashMap;

/// Seconds between refreshes while the tab is shown.
pub const REFRESH_SECS: f64 = 2.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Show {
    Active,
    All,
}

pub struct ActivityTab {
    db: DbHandle,
    connected: bool,
    pub error: Option<String>,
    pub sessions: Vec<Session>,
    loaded: bool,
    loading: bool,
    /// Context time of the last request.
    last: f64,
    pub paused: bool,
    pub show: Show,
    pub this_db: bool,
    pub search: String,
    pub selected: Option<i32>,
}

/// What a click in the tab asks the workspace to do.
pub enum Action {
    /// Ask before ending this session.
    Kill(Session),
    Open(String),
    Copy(String),
    Toast(String, bool),
}

impl ActivityTab {
    pub fn new(conn: Connection, ctx: &egui::Context) -> ActivityTab {
        ActivityTab {
            db: DbHandle::open(conn, ctx.clone()),
            connected: false,
            error: None,
            sessions: Vec::new(),
            loaded: false,
            loading: false,
            last: f64::NEG_INFINITY,
            paused: false,
            show: Show::Active,
            this_db: false,
            search: String::new(),
            selected: None,
        }
    }

    pub fn selected_session(&self) -> Option<&Session> {
        self.selected.and_then(|pid| self.sessions.iter().find(|s| s.pid == pid))
    }

    /// Read answers, and refresh when `shown` and due.
    pub fn tick(&mut self, ctx: &egui::Context, shown: bool, out: &mut Vec<Action>) {
        while let Ok(resp) = self.db.rx.try_recv() {
            match resp {
                Resp::Log { .. } => {}
                Resp::Connected { .. } => self.connected = true,
                Resp::ConnectFailed(e) => self.error = Some(e),
                Resp::Activity(result) => {
                    self.loading = false;
                    match result {
                        Ok(s) => {
                            self.sessions = s;
                            self.loaded = true;
                            self.error = None;
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                Resp::Signal { pid, terminate, result } => {
                    let msg = match (result, terminate) {
                        (Ok(true), false) => (format!("Cancelled the query of session {pid}"), false),
                        (Ok(true), true) => (format!("Ended session {pid}"), false),
                        (Ok(false), _) => (format!("Session {pid} had nothing to stop"), false),
                        (Err(e), _) => (e, true),
                    };
                    out.push(Action::Toast(msg.0, msg.1));
                    // show the result straight away
                    self.last = f64::NEG_INFINITY;
                }
                _ => {}
            }
        }
        if !shown || !self.connected || self.loading {
            return;
        }
        let now = ctx.input(|i| i.time);
        if !self.loaded || (!self.paused && now - self.last >= REFRESH_SECS) {
            self.db.send(Req::Activity);
            self.loading = true;
            self.last = now;
        } else if !self.paused {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((REFRESH_SECS - (now - self.last)).max(0.05)));
        }
    }

    pub fn refresh(&mut self) {
        self.last = f64::NEG_INFINITY;
        self.loaded = false;
    }

    pub fn signal(&mut self, pid: i32, terminate: bool) {
        self.db.send(Req::Signal { pid, terminate });
    }

    /// The sessions to list, in order: lock waits and the sessions holding them up first,
    /// then running queries, open transactions and idle sessions, longest first.
    fn visible(&self, current_db: &str) -> Vec<&Session> {
        let words: Vec<String> = self.search.split_whitespace().map(|w| w.to_lowercase()).collect();
        let mut v: Vec<&Session> = self
            .sessions
            .iter()
            .filter(|s| self.show == Show::All || s.state != "idle")
            .filter(|s| !self.this_db || s.database == current_db)
            .filter(|s| {
                let hay = format!("{} {} {} {} {} {}", s.pid, s.user, s.database, s.application, s.client, s.query).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .collect();
        let blocking = blocking_counts(&self.sessions);
        v.sort_by(|a, b| rank(a, &blocking).cmp(&rank(b, &blocking)).then(b.secs().unwrap_or(0.0).total_cmp(&a.secs().unwrap_or(0.0))));
        v
    }
}

fn rank(s: &Session, blocking: &HashMap<i32, usize>) -> u8 {
    match s.state.as_str() {
        _ if !s.blocked_by.is_empty() || blocking.contains_key(&s.pid) => 0,
        "active" => 1,
        x if x.starts_with("idle in transaction") => 2,
        "idle" => 4,
        _ => 3,
    }
}

/// "0.4 s", "12 s", "3m 12s", "1h 05m", "2d 3h".
pub fn duration(secs: f64) -> String {
    let s = secs.max(0.0);
    if s < 10.0 {
        return format!("{s:.1} s");
    }
    let s = s as u64;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{}m {:02}s", s / 60, s % 60),
        3600..=86_399 => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
        _ => format!("{}d {}h", s / 86_400, s % 86_400 / 3600),
    }
}

/// How many sessions each pid holds up.
fn blocking_counts(sessions: &[Session]) -> HashMap<i32, usize> {
    let mut m = HashMap::new();
    for s in sessions {
        for p in &s.blocked_by {
            *m.entry(*p).or_insert(0) += 1;
        }
    }
    m
}

/// State color and the text for the Status column.
fn status(theme: &Theme, s: &Session, blocking: usize) -> (Color32, String, Color32) {
    let pids = |v: &[i32]| v.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
    if !s.blocked_by.is_empty() {
        let also = if blocking > 0 { format!(" · blocking {blocking}") } else { String::new() };
        return (theme.error, format!("Blocked by {}{also}", pids(&s.blocked_by)), theme.error);
    }
    let dot = match s.state.as_str() {
        "active" => theme.success,
        x if x.starts_with("idle in transaction") => theme.warning,
        _ => theme.faint,
    };
    if blocking > 0 {
        let n = if blocking == 1 { "1 session".to_string() } else { format!("{blocking} sessions") };
        return (dot, format!("Blocking {n}"), theme.warning);
    }
    match s.state.as_str() {
        "active" if !s.wait.is_empty() => (dot, format!("Waiting · {}", s.wait), theme.muted),
        "active" => (dot, "Running".into(), theme.muted),
        "idle in transaction" => (dot, "Idle in transaction".into(), theme.warning),
        "idle in transaction (aborted)" => (dot, "Idle in failed transaction".into(), theme.warning),
        "idle" => (dot, "Idle".into(), theme.faint),
        "" => (dot, String::new(), theme.faint),
        x => (dot, x.to_string(), theme.muted),
    }
}

/// Every field of a session, for the details panel.
pub fn fields(s: &Session) -> Vec<(&'static str, String)> {
    let secs = |v: Option<f64>| v.map(duration).unwrap_or_default();
    vec![
        ("pid", s.pid.to_string()),
        ("state", s.state.clone()),
        ("user", s.user.clone()),
        ("database", s.database.clone()),
        ("application", s.application.clone()),
        ("client", s.client.clone()),
        ("waiting on", s.wait.clone()),
        ("blocked by", s.blocked_by.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")),
        ("query running for", if s.state == "active" { secs(s.query_secs) } else { String::new() }),
        ("transaction open for", secs(s.xact_secs)),
        ("in this state for", secs(s.state_secs)),
        ("backend", s.backend.clone()),
        ("query", s.query.clone()),
    ]
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme, t: &mut ActivityTab, current_db: &str, out: &mut Vec<Action>) {
    let frame = egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 8 });
    frame.show(ui, |ui| {
        let counts = blocking_counts(&t.sessions);
        // summary, and live / paused
        ui.horizontal(|ui| {
            let active = t.sessions.iter().filter(|s| s.state == "active").count();
            let blocked = t.sessions.iter().filter(|s| !s.blocked_by.is_empty()).count();
            let idle_tx = t.sessions.iter().filter(|s| s.state.starts_with("idle in transaction")).count();
            // the parts that need attention first, so they stay when there's little room
            let mut parts = vec![(format!("{} sessions", t.sessions.len()), theme.text)];
            if blocked > 0 {
                parts.push((format!("{blocked} blocked"), theme.error));
            }
            if idle_tx > 0 {
                parts.push((format!("{idle_tx} idle in transaction"), theme.warning));
            }
            parts.push((format!("{active} running"), theme.muted));
            if t.loaded {
                // as many parts as fit next to Live
                let room = ui.available_width() - 100.0;
                let mut used = 0.0;
                for (i, (text, color)) in parts.into_iter().enumerate() {
                    let tw = ui.painter().layout_no_wrap(text.clone(), FontId::proportional(13.0), color).size().x + if i > 0 { 18.0 } else { 0.0 };
                    if i > 0 && used + tw > room {
                        break;
                    }
                    used += tw;
                    if i > 0 {
                        ui.label(RichText::new("·").color(theme.faint));
                    }
                    ui.label(RichText::new(text).size(13.0).color(color));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (icon, tip) = if t.paused { (Icon::Play, "Resume updates") } else { (Icon::Stop, "Pause updates") };
                if icon_button_sized(ui, theme, icon, tip, 26.0, false).clicked() {
                    t.paused = !t.paused;
                    t.last = f64::NEG_INFINITY;
                }
                let (dot, label) = if t.paused { (theme.faint, "Paused") } else { (theme.success, "Live") };
                ui.label(RichText::new(label).size(12.0).color(theme.muted));
                let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 16.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, dot);
            })
            .response
            .on_hover_text(format!("Updates every {REFRESH_SECS:.0} seconds while this tab is open"));
        });
        ui.add_space(8.0);
        // filters
        // the search moves to a line of its own when there's no room next to the filters
        let narrow = ui.available_width() < 520.0;
        ui.horizontal(|ui| {
            segmented(ui, theme, &mut t.show, &[(Show::Active, "Active"), (Show::All, "All")]);
            ui.add_space(8.0);
            ui.checkbox(&mut t.this_db, RichText::new("Only this database").size(12.5).color(theme.muted))
                .on_hover_text(format!("Hide sessions on other databases than {current_db}"));
            if !narrow {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let w = ui.available_width().clamp(120.0, 240.0) - 36.0;
                    search_field(ui, theme, &mut t.search, "Search sessions", w);
                });
            }
        });
        if narrow {
            ui.add_space(6.0);
            search_field(ui, theme, &mut t.search, "Search sessions", ui.available_width() - 36.0);
        }
        ui.add_space(10.0);

        if let Some(e) = &t.error {
            error_box(ui, theme, e);
            ui.add_space(8.0);
        }
        if !t.loaded {
            if t.error.is_none() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Spinner::new().size(20.0).color(theme.accent));
                    ui.label(RichText::new(if t.connected { "Loading sessions…" } else { "Connecting…" }).color(theme.muted));
                });
            }
            return;
        }
        let rows: Vec<Session> = t.visible(current_db).into_iter().cloned().collect();
        let w = ui.available_width();
        // columns: x offset and width, hidden when there's no room
        let show_user = w >= 620.0;
        let show_db = w >= 900.0 && !t.this_db;
        let show_status = w >= 480.0;
        let pid_w = 86.0;
        let user_w = if show_user { 120.0 } else { 0.0 };
        let db_w = if show_db { 130.0 } else { 0.0 };
        let dur_w = 84.0;
        let status_w = if show_status { (w * 0.2).clamp(150.0, 230.0) } else { 0.0 };
        let query_x = pid_w + user_w + db_w + dur_w + status_w + 12.0;

        let header_h = 26.0;
        let (hr, _) = ui.allocate_exact_size(egui::vec2(w, header_h), Sense::hover());
        let p = ui.painter();
        let hfont = FontId::proportional(11.0);
        let mut x = hr.left() + 10.0;
        let head = |x: f32, s: &str, a: Align2| {
            p.text(egui::pos2(x, hr.center().y), a, s.to_uppercase(), hfont.clone(), theme.faint);
        };
        head(x + 14.0, "pid", Align2::LEFT_CENTER);
        x += pid_w;
        if show_user {
            head(x, "user", Align2::LEFT_CENTER);
            x += user_w;
        }
        if show_db {
            head(x, "database", Align2::LEFT_CENTER);
            x += db_w;
        }
        head(x + dur_w - 14.0, "time", Align2::RIGHT_CENTER);
        x += dur_w;
        if show_status {
            head(x, "status", Align2::LEFT_CENTER);
        }
        head(hr.left() + query_x, "query", Align2::LEFT_CENTER);
        p.hline(hr.x_range(), hr.bottom() - 0.5, Stroke::new(1.0_f32, theme.grid_line_soft));

        if rows.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                let msg = if !t.search.trim().is_empty() {
                    "No sessions match."
                } else if t.show == Show::Active {
                    "Nothing is running. Choose All to see idle sessions too."
                } else {
                    "No other sessions."
                };
                ui.label(RichText::new(msg).color(theme.muted));
            });
            return;
        }

        let row_h = 34.0;
        let mut click = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, rows.len(), |ui, range| {
            for s in &rows[range] {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, row_h), Sense::click());
                let blocking = counts.get(&s.pid).copied().unwrap_or(0);
                let selected = t.selected == Some(s.pid);
                let hovered = ui.rect_contains_pointer(rect);
                let p = ui.painter();
                if selected {
                    p.rect_filled(rect, CornerRadius::same(6), theme.selection);
                } else if hovered || resp.context_menu_opened() {
                    p.rect_filled(rect, CornerRadius::same(6), theme.hover);
                }
                p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0_f32, theme.grid_line_soft));
                let (dot, status_text, status_color) = status(theme, s, blocking);
                let cy = rect.center().y;
                let mono = FontId::monospace(12.0);
                let prop = FontId::proportional(12.5);
                let mut x = rect.left() + 10.0;
                p.circle_filled(egui::pos2(x + 4.0, cy), 4.0, dot);
                p.text(egui::pos2(x + 14.0, cy), Align2::LEFT_CENTER, s.pid.to_string(), mono.clone(), theme.text);
                x += pid_w;
                if show_user {
                    let user = if s.user.is_empty() { s.backend.clone() } else { s.user.clone() };
                    text_trunc(p, egui::pos2(x, cy), Align2::LEFT_CENTER, user, prop.clone(), theme.text, user_w - 10.0);
                    x += user_w;
                }
                if show_db {
                    text_trunc(p, egui::pos2(x, cy), Align2::LEFT_CENTER, s.database.clone(), prop.clone(), theme.muted, db_w - 10.0);
                    x += db_w;
                }
                let secs = s.secs().map(duration).unwrap_or_default();
                p.text(egui::pos2(x + dur_w - 14.0, cy), Align2::RIGHT_CENTER, secs, mono.clone(), theme.muted);
                x += dur_w;
                if show_status {
                    text_trunc(p, egui::pos2(x, cy), Align2::LEFT_CENTER, status_text.clone(), prop.clone(), status_color, status_w - 12.0);
                }
                let flat: String = s.query.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(400).collect();
                let qx = rect.left() + query_x;
                let actions_w = if hovered { if s.state == "active" { 128.0 } else { 64.0 } } else { 0.0 };
                let qcolor = if s.state == "idle" { theme.faint } else { theme.sql.text };
                text_trunc(p, egui::pos2(qx, cy), Align2::LEFT_CENTER, flat, mono.clone(), qcolor, (rect.right() - qx - 10.0 - actions_w).max(20.0));

                // Cancel / Kill on hover
                let mut on_action = false;
                if hovered {
                    let mut right = rect.right() - 6.0;
                    let mut pill = |label: &str, danger: bool, tip: &str| -> bool {
                        let g = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.0), theme.text);
                        let r = egui::Rect::from_min_max(egui::pos2(right - g.size().x - 18.0, cy - 11.0), egui::pos2(right, cy + 11.0));
                        right = r.left() - 6.0;
                        let resp = ui.interact(r, ui.id().with(("act", s.pid, label)), Sense::click());
                        let fg = if danger { theme.error } else { theme.text };
                        let bg = if resp.hovered() { if danger { theme.error_soft } else { theme.elevated } } else { theme.window_bg };
                        ui.painter().rect(r, CornerRadius::same(6), bg, Stroke::new(1.0_f32, theme.grid_line), egui::StrokeKind::Inside);
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(12.0), fg);
                        let clicked = resp.clicked();
                        resp.on_hover_text(tip);
                        clicked
                    };
                    if pill("Kill", true, "End this session: its connection closes and any open transaction rolls back") {
                        out.push(Action::Kill(s.clone()));
                        on_action = true;
                    }
                    if s.state == "active" && pill("Cancel", false, "Stop the running query; the session stays connected") {
                        t.db.send(Req::Signal { pid: s.pid, terminate: false });
                        on_action = true;
                    }
                }
                if resp.clicked() && !on_action {
                    click = Some(s.pid);
                }
                if resp.double_clicked() && !s.query.is_empty() {
                    out.push(Action::Open(s.query.clone()));
                }
                let resp = resp.on_hover_ui(|ui| {
                    ui.set_max_width(480.0);
                    let lines: Vec<&str> = s.query.lines().collect();
                    let mut shown = lines.iter().take(20).copied().collect::<Vec<_>>().join("\n");
                    if lines.len() > 20 {
                        shown.push_str(&format!("\n… {} more lines", lines.len() - 20));
                    }
                    if !shown.is_empty() {
                        ui.label(RichText::new(shown).monospace().size(11.5).color(theme.text));
                        ui.add_space(4.0);
                    }
                    let who = [s.application.as_str(), s.client.as_str()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" · ");
                    if !who.is_empty() {
                        ui.label(RichText::new(who).size(11.5).color(theme.muted));
                    }
                    if let Some(x) = s.xact_secs {
                        ui.label(RichText::new(format!("Transaction open for {}", duration(x))).size(11.5).color(theme.muted));
                    }
                    ui.label(RichText::new("Double-click to open the query · right-click for more").size(11.5).color(theme.faint));
                });
                resp.context_menu(|ui| {
                    if ui.add_enabled(!s.query.is_empty(), egui::Button::new("Open query in new tab")).clicked() {
                        out.push(Action::Open(s.query.clone()));
                        ui.close_menu();
                    }
                    if ui.add_enabled(!s.query.is_empty(), egui::Button::new("Copy query")).clicked() {
                        out.push(Action::Copy(s.query.clone()));
                        ui.close_menu();
                    }
                    if ui.button("Copy pid").clicked() {
                        out.push(Action::Copy(s.pid.to_string()));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.add_enabled(s.state == "active", egui::Button::new("Cancel query")).clicked() {
                        t.db.send(Req::Signal { pid: s.pid, terminate: false });
                        ui.close_menu();
                    }
                    if ui.button("Kill session…").clicked() {
                        out.push(Action::Kill(s.clone()));
                        ui.close_menu();
                    }
                });
            }
        });
        if let Some(pid) = click {
            t.selected = if t.selected == Some(pid) { None } else { Some(pid) };
        }
    });
}

/// The Kill confirmation's text.
pub fn kill_message(s: &Session) -> String {
    let who = if s.user.is_empty() { s.backend.clone() } else { s.user.clone() };
    let mut m = format!("This closes {who}'s connection");
    if !s.application.is_empty() {
        m.push_str(&format!(" from {}", s.application));
    }
    m.push_str(". Any open transaction is rolled back, and the app sees a dropped connection.");
    if s.application == "TableMux" {
        m.push_str(" It's a TableMux connection, maybe this window's: it reconnects on its next query.");
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_well() {
        assert_eq!(duration(0.42), "0.4 s");
        assert_eq!(duration(42.0), "42 s");
        assert_eq!(duration(192.0), "3m 12s");
        assert_eq!(duration(3900.0), "1h 05m");
        assert_eq!(duration(2.0 * 86_400.0 + 3.0 * 3600.0), "2d 3h");
    }
}
