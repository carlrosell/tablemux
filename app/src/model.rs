//! Saved connections and their file on disk.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Rows per page when a connection doesn't set its own limit.
pub const DEFAULT_ROW_LIMIT: u32 = 1000;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tag {
    #[default]
    None,
    Local,
    Development,
    Testing,
    Staging,
    Production,
}

impl Tag {
    pub const ALL: [Tag; 6] = [Tag::None, Tag::Local, Tag::Development, Tag::Testing, Tag::Staging, Tag::Production];
    pub fn label(self) -> &'static str {
        match self {
            Tag::None => "none",
            Tag::Local => "local",
            Tag::Development => "development",
            Tag::Testing => "testing",
            Tag::Staging => "staging",
            Tag::Production => "production",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PasswordMode {
    #[default]
    Store,
    AskEveryTime,
    NoPassword,
}

impl PasswordMode {
    pub fn label(self) -> &'static str {
        match self {
            PasswordMode::Store => "Store password",
            PasswordMode::AskEveryTime => "Ask every time",
            PasswordMode::NoPassword => "No password",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SslMode {
    Disable,
    #[default]
    Prefer,
    Require,
}

impl SslMode {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            SslMode::Disable => "DISABLE",
            SslMode::Prefer => "PREFERRED",
            SslMode::Require => "REQUIRED",
        }
    }
}

/// Reach the database through an SSH server. Empty fields fall back to ~/.ssh/config
/// and ssh's own defaults.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Ssh {
    pub enabled: bool,
    pub host: String,
    /// 0 = ssh's default (22, or the port in ~/.ssh/config).
    pub port: u16,
    pub user: String,
    /// Private key file; empty = the SSH agent and default keys.
    pub key_file: String,
    /// Password, or the key's passphrase; empty = none.
    pub password: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Connection {
    pub id: String,
    pub name: String,
    /// Status colour, RGB.
    pub color: [u8; 3],
    pub tag: Tag,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub password_mode: PasswordMode,
    pub database: String,
    pub ssl_mode: SslMode,
    pub show_system_schemas: bool,
    pub startup_commands: String,
    /// 0 = default (DEFAULT_ROW_LIMIT).
    pub limit_rows: u32,
    pub ssh: Ssh,
}

impl Default for Connection {
    fn default() -> Self {
        Connection {
            id: new_id(),
            name: String::new(),
            color: [0xF8, 0xF8, 0xF8],
            tag: Tag::Local,
            host: "127.0.0.1".into(),
            port: 5432,
            user: String::new(),
            password: String::new(),
            password_mode: PasswordMode::Store,
            database: String::new(),
            ssl_mode: SslMode::Prefer,
            show_system_schemas: false,
            startup_commands: String::new(),
            limit_rows: 0,
            ssh: Ssh::default(),
        }
    }
}

impl Connection {
    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            format!("{}@{}", if self.user.is_empty() { "postgres" } else { &self.user }, self.host)
        } else {
            self.name.clone()
        }
    }
    pub fn row_limit(&self) -> u32 {
        if self.limit_rows == 0 { DEFAULT_ROW_LIMIT } else { self.limit_rows }
    }
    pub fn database_or_default(&self) -> String {
        if !self.database.is_empty() {
            self.database.clone()
        } else if !self.user.is_empty() {
            self.user.clone()
        } else {
            "postgres".into()
        }
    }

    /// Parse `postgres://user:pass@host:port/db?sslmode=require`.
    pub fn from_url(url: &str) -> Result<Connection, String> {
        let url = url.trim();
        let rest = url
            .strip_prefix("postgresql://")
            .or_else(|| url.strip_prefix("postgres://"))
            .ok_or("The address should start with postgres:// or postgresql://")?;
        let (main, query) = match rest.split_once('?') {
            Some((m, q)) => (m, q),
            None => (rest, ""),
        };
        let (auth, hostpart) = match main.rsplit_once('@') {
            Some((a, h)) => (a, h),
            None => ("", main),
        };
        let (hostport, db) = match hostpart.split_once('/') {
            Some((h, d)) => (h, d),
            None => (hostpart, ""),
        };
        let mut c = Connection { tag: Tag::None, ..Default::default() };
        if !auth.is_empty() {
            let (u, p) = auth.split_once(':').unwrap_or((auth, ""));
            c.user = percent_decode(u);
            c.password = percent_decode(p);
        }
        let (h, p) = if let Some(stripped) = hostport.strip_prefix('[') {
            let (h, rest) = stripped.split_once(']').unwrap_or((stripped, ""));
            (h.to_string(), rest.strip_prefix(':').unwrap_or("").to_string())
        } else {
            match hostport.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), p.to_string()),
                None => (hostport.to_string(), String::new()),
            }
        };
        c.host = if h.is_empty() { "127.0.0.1".into() } else { percent_decode(&h) };
        if !p.is_empty() {
            c.port = p.parse().map_err(|_| format!("Port \"{p}\" is not a number"))?;
        }
        c.database = percent_decode(db);
        for kv in query.split('&') {
            if let Some((k, v)) = kv.split_once('=') {
                if k == "sslmode" {
                    c.ssl_mode = match v {
                        "disable" | "allow" => SslMode::Disable,
                        "require" | "verify-ca" | "verify-full" => SslMode::Require,
                        _ => SslMode::Prefer,
                    };
                }
            }
        }
        c.name = if c.database.is_empty() { c.host.clone() } else { c.database.clone() };
        if c.password.is_empty() {
            c.password_mode = PasswordMode::NoPassword;
        }
        Ok(c)
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn new_id() -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:X}", n)
}

/// Settings folder. The app was called Tablecraft before; its folder is moved over once
/// so saved connections and preferences survive the rename.
fn config_dir() -> Option<PathBuf> {
    let base = dirs::config_dir()?;
    let dir = base.join("TableMux");
    let old = base.join("Tablecraft");
    if !dir.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &dir);
    }
    Some(dir)
}

fn prefs_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("prefs.json"))
}

/// Dark appearance unless the person switched to light.
pub fn load_dark_pref() -> bool {
    prefs_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("dark").and_then(|d| d.as_bool()))
        .unwrap_or(true)
}

pub fn save_dark_pref(dark: bool) {
    if let Some(p) = prefs_path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, serde_json::json!({ "dark": dark }).to_string());
    }
}

pub struct Store {
    pub connections: Vec<Connection>,
    path: Option<PathBuf>,
}

impl Store {
    pub fn load() -> Store {
        let path = config_dir().map(|d| d.join("connections.json"));
        let connections = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Store { connections, path }
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let mut list = self.connections.clone();
        for c in &mut list {
            if c.password_mode != PasswordMode::Store {
                c.password.clear();
            }
        }
        let text = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn upsert(&mut self, c: Connection) {
        if let Some(existing) = self.connections.iter_mut().find(|x| x.id == c.id) {
            *existing = c;
        } else {
            self.connections.push(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_url() {
        let c = Connection::from_url("postgres://bob:p%40ss@db.example.com:6543/shop?sslmode=require").unwrap();
        assert_eq!(c.user, "bob");
        assert_eq!(c.password, "p@ss");
        assert_eq!(c.host, "db.example.com");
        assert_eq!(c.port, 6543);
        assert_eq!(c.database, "shop");
        assert_eq!(c.ssl_mode, SslMode::Require);
    }
}
