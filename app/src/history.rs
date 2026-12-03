//! Query history: the statements run on a connection, kept on disk so they survive a
//! restart. One file per saved connection, one JSON line per run, appended as you go.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

/// Runs kept per connection; older ones drop off.
pub const MAX_ENTRIES: usize = 1000;
/// Statements longer than this (pasted dumps, big scripts) stay in the session only.
const MAX_SAVED_LEN: usize = 64 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub sql: String,
    /// Unix seconds of the last run.
    pub at: u64,
    /// Database it ran on.
    #[serde(default)]
    pub db: String,
}

pub struct History {
    /// None when the connection isn't saved (or there is no settings folder): session only.
    path: Option<PathBuf>,
    /// Oldest first; each statement once, at its latest run.
    pub entries: Vec<Entry>,
}

impl History {
    /// The history of saved connection `conn_id`.
    pub fn load(conn_id: &str) -> History {
        let ok = !conn_id.is_empty() && conn_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let path = if ok { crate::model::config_dir().map(|d| d.join("history").join(format!("{conn_id}.jsonl"))) } else { None };
        History::open(path)
    }

    pub fn open(path: Option<PathBuf>) -> History {
        let mut h = History { path, entries: Vec::new() };
        let Some(text) = h.path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) else { return h };
        let mut lines = 0;
        for line in text.lines() {
            lines += 1;
            if let Ok(e) = serde_json::from_str::<Entry>(line) {
                h.insert(e);
            }
        }
        let extra = h.entries.len().saturating_sub(MAX_ENTRIES);
        h.entries.drain(..extra);
        // repeated runs and dropped entries only ever append; tidy the file when it has grown
        if lines > h.entries.len() + h.entries.len() / 4 + 50 {
            h.rewrite();
        }
        h
    }

    /// Record a run of `sql` on database `db`.
    pub fn add(&mut self, sql: &str, db: &str) {
        let sql = sql.trim();
        if sql.is_empty() {
            return;
        }
        let e = Entry { sql: sql.to_string(), at: now(), db: db.to_string() };
        self.insert(e.clone());
        if self.entries.len() > MAX_ENTRIES {
            self.entries.remove(0);
        }
        if e.sql.len() <= MAX_SAVED_LEN {
            self.append(&e);
        }
    }

    /// Forget the entry at `i`.
    pub fn remove(&mut self, i: usize) {
        if i < self.entries.len() {
            self.entries.remove(i);
            self.rewrite();
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        if let Some(p) = &self.path {
            let _ = std::fs::remove_file(p);
        }
    }

    /// Delete the saved history of a connection that is being removed.
    pub fn delete_saved(conn_id: &str) {
        History::load(conn_id).clear();
    }

    /// Add as the newest entry, dropping an earlier run of the same statement.
    fn insert(&mut self, e: Entry) {
        if let Some(i) = self.entries.iter().rposition(|x| x.sql == e.sql) {
            self.entries.remove(i);
        }
        self.entries.push(e);
    }

    fn append(&self, e: &Entry) {
        let Some(path) = &self.path else { return };
        let Ok(line) = serde_json::to_string(e) else { return };
        let _ = (|| -> std::io::Result<()> {
            let mut f = open_private(path, true)?;
            f.write_all(format!("{line}\n").as_bytes())
        })();
    }

    fn rewrite(&self) {
        let Some(path) = &self.path else { return };
        let mut text = String::new();
        for e in self.entries.iter().filter(|e| e.sql.len() <= MAX_SAVED_LEN) {
            if let Ok(line) = serde_json::to_string(e) {
                text.push_str(&line);
                text.push('\n');
            }
        }
        let tmp = path.with_extension("jsonl.tmp");
        let ok = open_private(&tmp, false).and_then(|mut f| f.write_all(text.as_bytes())).is_ok();
        if ok {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    /// Entries whose text holds every word of `query` (any case), newest first, as indexes
    /// into `entries`.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
        (0..self.entries.len())
            .rev()
            .filter(|&i| {
                if words.is_empty() {
                    return true;
                }
                let s = self.entries[i].sql.to_lowercase();
                words.iter().all(|w| s.contains(w.as_str()))
            })
            .collect()
    }
}

/// Open for writing, readable by this user only (history can hold data values).
fn open_private(path: &std::path::Path, append: bool) -> std::io::Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.create(true);
    if append {
        o.append(true);
    } else {
        o.write(true).truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

// ---------------------------------------------------------------- local time

/// Unix seconds now.
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Local calendar date and time of unix seconds `t`: (year, month 1-12, day, hour, minute).
pub fn local(t: u64) -> (i32, u32, u32, u32, u32) {
    let secs = t as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call; localtime_r is the thread-safe form.
    unsafe { libc::localtime_r(&secs, &mut tm) };
    (tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "Today", "Yesterday", "Nov 30" or "Nov 30, 2025" for the day of `t`, seen at `now`.
pub fn day_label(t: u64, now: u64) -> String {
    let (y, m, d, ..) = local(t);
    if (y, m, d) == { let (y, m, d, ..) = local(now); (y, m, d) } {
        return "Today".into();
    }
    if (y, m, d) == { let (y, m, d, ..) = local(now.saturating_sub(86_400)); (y, m, d) } {
        return "Yesterday".into();
    }
    let month = MONTHS[(m as usize).clamp(1, 12) - 1];
    if y == local(now).0 {
        format!("{month} {d}")
    } else {
        format!("{month} {d}, {y}")
    }
}

/// "2:05 PM".
pub fn time_label(t: u64) -> String {
    let (.., h, min) = local(t);
    let (h12, ampm) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{h12}:{min:02} {ampm}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tablemux-history-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("h.jsonl")
    }

    #[test]
    fn keeps_runs_across_restarts() {
        let path = temp("restart");
        let mut h = History::open(Some(path.clone()));
        h.add("SELECT 1", "app");
        h.add("  SELECT 2;\n", "app");
        h.add("SELECT 1", "other");
        h.add("   ", "app");
        let h = History::open(Some(path.clone()));
        let sql: Vec<&str> = h.entries.iter().map(|e| e.sql.as_str()).collect();
        assert_eq!(sql, ["SELECT 2;", "SELECT 1"], "a repeated run moves to the top, once");
        assert_eq!(h.entries[1].db, "other");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn trims_removes_and_clears() {
        let path = temp("trim");
        let mut h = History::open(Some(path.clone()));
        for i in 0..MAX_ENTRIES + 400 {
            h.add(&format!("SELECT {i}"), "app");
        }
        h.add(&"x".repeat(MAX_SAVED_LEN + 1), "app");
        assert_eq!(h.entries.len(), MAX_ENTRIES);
        let mut h = History::open(Some(path.clone()));
        assert_eq!(h.entries.len(), MAX_ENTRIES, "the huge statement isn't saved");
        assert_eq!(h.entries[0].sql, "SELECT 400");
        let lines = std::fs::read_to_string(&path).unwrap().lines().count();
        assert_eq!(lines, MAX_ENTRIES, "a grown file is tidied on load");

        h.remove(MAX_ENTRIES - 1);
        let mut h = History::open(Some(path.clone()));
        assert_eq!(h.entries.last().unwrap().sql, "SELECT 1398");
        assert_eq!(h.search("select 103").len(), 11, "SELECT 1030..1039 and SELECT 1103 hold the words");
        assert_eq!(h.search("SELECT 1030")[0], h.entries.iter().position(|e| e.sql == "SELECT 1030").unwrap());

        h.clear();
        assert!(!path.exists());
        assert!(History::open(Some(path.clone())).entries.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn labels_days_and_times() {
        let now = 1_764_770_400; // a Wednesday, 2025-12-03 around midday UTC
        assert_eq!(day_label(now, now), "Today");
        assert_eq!(day_label(now - 86_400, now), "Yesterday");
        assert!(day_label(now - 5 * 86_400, now).starts_with("Nov 2"));
        assert!(day_label(now - 400 * 86_400, now).ends_with(", 2024"));
        let t = time_label(now);
        assert!(t.ends_with(" AM") || t.ends_with(" PM"));
    }
}
