//! Server activity: the sessions connected to the server, refreshed every few seconds on a
//! connection of its own, so it still works while another tab's query is stuck.

use crate::db::{DbHandle, Req, Resp, Session};
use crate::model::Connection;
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
    pub connected: bool,
    pub error: Option<String>,
    pub sessions: Vec<Session>,
    pub loaded: bool,
    loading: bool,
    /// When the last request went out.
    last: Option<std::time::Instant>,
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
    pub fn new(conn: Connection, ctx: &crate::wake::Waker) -> ActivityTab {
        ActivityTab {
            db: DbHandle::open(conn, ctx.clone()),
            connected: false,
            error: None,
            sessions: Vec::new(),
            loaded: false,
            loading: false,
            last: None,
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
    pub fn tick(&mut self, shown: bool, out: &mut Vec<Action>) {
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
                    self.last = None;
                }
                _ => {}
            }
        }
        if !shown || !self.connected || self.loading {
            return;
        }
        let due = self.last.is_none_or(|t| t.elapsed().as_secs_f64() >= REFRESH_SECS);
        if !self.loaded || (!self.paused && due) {
            self.db.send(Req::Activity);
            self.loading = true;
            self.last = Some(std::time::Instant::now());
        }
    }

    /// Asks again on the next tick, keeping the list on screen meanwhile.
    pub fn refresh_soon(&mut self) {
        self.last = None;
    }

    pub fn refresh(&mut self) {
        self.last = None;
        self.loaded = false;
    }

    pub fn signal(&mut self, pid: i32, terminate: bool) {
        self.db.send(Req::Signal { pid, terminate });
    }

    /// The sessions to list, in order: lock waits and the sessions holding them up first,
    /// then running queries, open transactions and idle sessions, longest first.
    pub fn visible(&self, current_db: &str) -> Vec<&Session> {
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
pub fn blocking_counts(sessions: &[Session]) -> HashMap<i32, usize> {
    let mut m = HashMap::new();
    for s in sessions {
        for p in &s.blocked_by {
            *m.entry(*p).or_insert(0) += 1;
        }
    }
    m
}

/// A color role, which the window turns into a theme color.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Error,
    Success,
    Warning,
    Muted,
    Faint,
}

/// State color and the text for the Status column.
pub fn status(s: &Session, blocking: usize) -> (Tone, String, Tone) {
    let pids = |v: &[i32]| v.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
    if !s.blocked_by.is_empty() {
        let also = if blocking > 0 { format!(" · blocking {blocking}") } else { String::new() };
        return (Tone::Error, format!("Blocked by {}{also}", pids(&s.blocked_by)), Tone::Error);
    }
    let dot = match s.state.as_str() {
        "active" => Tone::Success,
        x if x.starts_with("idle in transaction") => Tone::Warning,
        _ => Tone::Faint,
    };
    if blocking > 0 {
        let n = if blocking == 1 { "1 session".to_string() } else { format!("{blocking} sessions") };
        return (dot, format!("Blocking {n}"), Tone::Warning);
    }
    match s.state.as_str() {
        "active" if !s.wait.is_empty() => (dot, format!("Waiting · {}", s.wait), Tone::Muted),
        "active" => (dot, "Running".into(), Tone::Muted),
        "idle in transaction" => (dot, "Idle in transaction".into(), Tone::Warning),
        "idle in transaction (aborted)" => (dot, "Idle in failed transaction".into(), Tone::Warning),
        "idle" => (dot, "Idle".into(), Tone::Faint),
        "" => (dot, String::new(), Tone::Faint),
        x => (dot, x.to_string(), Tone::Muted),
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
