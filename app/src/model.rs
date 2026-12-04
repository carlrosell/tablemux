//! Saved connections and their file on disk.

use crate::secrets;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Rows per page when a connection doesn't set its own limit.
pub const DEFAULT_ROW_LIMIT: u32 = 100;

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
            PasswordMode::Store => if !secrets::available() { "Store password" } else if cfg!(target_os = "macos") { "Save in Keychain" } else { "Save in keyring" },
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
    /// Encrypt and check the certificate was signed by a trusted CA.
    VerifyCa,
    /// Also check the certificate is for the host being connected to.
    VerifyFull,
}

impl SslMode {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            SslMode::Disable => "DISABLE",
            SslMode::Prefer => "PREFERRED",
            SslMode::Require => "REQUIRED",
            SslMode::VerifyCa => "VERIFY-CA",
            SslMode::VerifyFull => "VERIFY-FULL",
        }
    }
    /// Whether the server certificate is checked.
    pub fn verifies(self) -> bool {
        matches!(self, SslMode::VerifyCa | SslMode::VerifyFull)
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
    /// Status color, RGB.
    pub color: [u8; 3],
    pub tag: Tag,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub password_mode: PasswordMode,
    pub database: String,
    pub ssl_mode: SslMode,
    /// CA certificate file (PEM or DER) for the verify modes; empty = the Mac's
    /// trusted certificates.
    pub ssl_root_cert: String,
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
            ssl_root_cert: String::new(),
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
    /// Loads saved passwords that aren't filled in yet. Saved connections keep their
    /// passwords in the Keychain, so call this before connecting or editing.
    pub fn fill_secrets(&mut self) -> Result<(), String> {
        if !secrets::available() {
            return Ok(());
        }
        let mut result = Ok(());
        if self.password_mode == PasswordMode::Store && self.password.is_empty() {
            match secrets::get(&secrets::db_account(&self.id)) {
                Ok(p) => self.password = p.unwrap_or_default(),
                Err(e) => result = Err(e),
            }
        }
        if self.ssh.password.is_empty() && !self.ssh.host.trim().is_empty() {
            match secrets::get(&secrets::ssh_account(&self.id)) {
                Ok(p) => self.ssh.password = p.unwrap_or_default(),
                Err(e) => result = Err(e),
            }
        }
        result
    }

    /// Saves this connection's passwords in the Keychain. With `delete_empty`, an empty
    /// password removes the saved one (the person cleared it); without it, empty ones
    /// are left alone (they may just not have been readable).
    fn save_secrets(&self, delete_empty: bool) -> Result<(), String> {
        let name = self.display_name();
        let db = secrets::db_account(&self.id);
        if self.password_mode == PasswordMode::Store && !self.password.is_empty() {
            secrets::set(&db, &format!("TableMux: {name}"), &self.password)?;
        } else if delete_empty || self.password_mode != PasswordMode::Store {
            secrets::delete(&db)?;
        }
        let ssh = secrets::ssh_account(&self.id);
        if !self.ssh.password.is_empty() {
            secrets::set(&ssh, &format!("TableMux: {name} (SSH)"), &self.ssh.password)?;
        } else if delete_empty {
            secrets::delete(&ssh)?;
        }
        Ok(())
    }

    fn without_secrets(mut self) -> Connection {
        self.password.clear();
        self.ssh.password.clear();
        self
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
                        "require" => SslMode::Require,
                        "verify-ca" => SslMode::VerifyCa,
                        "verify-full" => SslMode::VerifyFull,
                        _ => SslMode::Prefer,
                    };
                } else if k == "sslrootcert" && v != "system" {
                    c.ssl_root_cert = percent_decode(v);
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
pub fn config_dir() -> Option<PathBuf> {
    // Testing aid: keep settings somewhere else (this also switches the Keychain service).
    if let Some(dir) = std::env::var_os("TABLEMUX_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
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

fn prefs() -> serde_json::Map<String, serde_json::Value> {
    prefs_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn pref_bool(key: &str, default: bool) -> bool {
    prefs().get(key).and_then(|v| v.as_bool()).unwrap_or(default)
}

pub fn pref_u64(key: &str) -> Option<u64> {
    prefs().get(key).and_then(|v| v.as_u64())
}

/// Sets one preference, keeping the others.
pub fn set_pref(key: &str, value: serde_json::Value) {
    let Some(p) = prefs_path() else { return };
    let mut all = prefs();
    all.insert(key.to_string(), value);
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(p, serde_json::Value::Object(all).to_string());
}

/// Dark appearance unless the person switched to light.
pub fn load_dark_pref() -> bool {
    pref_bool("dark", true)
}

pub fn save_dark_pref(dark: bool) {
    set_pref("dark", serde_json::json!(dark));
}

/// Saved connections. On macOS the list holds no passwords: they live in the Keychain
/// and `Connection::fill_secrets` loads them when needed.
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
        let mut store = Store { connections, path };
        store.move_passwords_to_keychain();
        store
    }

    /// Versions before 0.4 kept passwords in connections.json. Move them to the
    /// Keychain; one that can't be moved stays in the file so it isn't lost.
    fn move_passwords_to_keychain(&mut self) {
        if !secrets::available() {
            return;
        }
        let mut moved = false;
        for c in &mut self.connections {
            if c.password.is_empty() && c.ssh.password.is_empty() {
                continue;
            }
            if c.save_secrets(false).is_ok() {
                *c = c.clone().without_secrets();
                moved = true;
            }
        }
        if moved {
            let _ = self.save();
        }
    }

    /// Adds or replaces a connection and saves its passwords. `delete_empty`: see
    /// `Connection::save_secrets`.
    pub fn upsert(&mut self, c: Connection, delete_empty: bool) -> Result<(), String> {
        let c = if secrets::available() {
            c.save_secrets(delete_empty)?;
            c.without_secrets()
        } else {
            c
        };
        if let Some(existing) = self.connections.iter_mut().find(|x| x.id == c.id) {
            *existing = c;
        } else {
            self.connections.push(c);
        }
        self.save()
    }

    /// Copies a connection, with its saved passwords, right after the original.
    pub fn duplicate(&mut self, i: usize) -> Result<(), String> {
        let Some(mut c) = self.connections.get(i).cloned() else { return Ok(()) };
        let read = c.fill_secrets();
        c.id = new_id();
        c.name = format!("{} copy", c.display_name());
        if secrets::available() {
            c.save_secrets(false)?;
            c = c.without_secrets();
        }
        self.connections.insert(i + 1, c);
        self.save()?;
        read
    }

    /// Removes a connection and its saved passwords.
    pub fn remove(&mut self, i: usize) -> Result<(), String> {
        if i >= self.connections.len() {
            return Ok(());
        }
        let c = self.connections.remove(i);
        self.save()?;
        crate::history::History::delete_saved(&c.id);
        if secrets::available() {
            secrets::delete(&secrets::db_account(&c.id))?;
            secrets::delete(&secrets::ssh_account(&c.id))?;
        }
        Ok(())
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

}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses the real Keychain (service "TableMux (test)"), so it only runs with
    /// TABLEMUX_TEST_KEYCHAIN=1.
    #[test]
    fn passwords_move_to_the_keychain_and_follow_the_connection() {
        if std::env::var_os("TABLEMUX_TEST_KEYCHAIN").is_none() || !secrets::available() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("tablemux-keychain-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("TABLEMUX_CONFIG_DIR", &dir);
        let file = dir.join("connections.json");
        // a file written by 0.3, with passwords in it
        let mut old = Connection { id: format!("T{}", new_id()), name: "old".into(), password: "db-secret".into(), ..Default::default() };
        old.ssh = Ssh { enabled: true, host: "bastion".into(), password: "ssh-secret".into(), ..Default::default() };
        std::fs::write(&file, serde_json::to_string(&vec![old.clone()]).unwrap()).unwrap();

        let mut store = Store::load();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("db-secret") && !text.contains("ssh-secret"), "file still has passwords: {text}");
        assert!(store.connections[0].password.is_empty());
        let mut c = store.connections[0].clone();
        c.fill_secrets().unwrap();
        assert_eq!((c.password.as_str(), c.ssh.password.as_str()), ("db-secret", "ssh-secret"));

        store.duplicate(0).unwrap();
        let mut copy = store.connections[1].clone();
        copy.fill_secrets().unwrap();
        assert_eq!(copy.password, "db-secret");

        // clearing the password in the form removes it; an unread one is kept
        c.password.clear();
        store.upsert(c.clone(), false).unwrap();
        assert_eq!(secrets::get(&secrets::db_account(&c.id)).unwrap().as_deref(), Some("db-secret"));
        store.upsert(c.clone(), true).unwrap();
        assert_eq!(secrets::get(&secrets::db_account(&c.id)).unwrap(), None);
        // switching to "ask every time" forgets it too
        let mut copy2 = copy.clone();
        copy2.password_mode = PasswordMode::AskEveryTime;
        store.upsert(copy2, false).unwrap();
        assert_eq!(secrets::get(&secrets::db_account(&copy.id)).unwrap(), None);

        store.remove(1).unwrap();
        store.remove(0).unwrap();
        for id in [&c.id, &copy.id] {
            assert_eq!(secrets::get(&secrets::ssh_account(id)).unwrap(), None);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_url() {
        let c = Connection::from_url("postgres://bob:p%40ss@db.example.com:6543/shop?sslmode=require").unwrap();
        assert_eq!(c.user, "bob");
        assert_eq!(c.password, "p@ss");
        assert_eq!(c.host, "db.example.com");
        assert_eq!(c.port, 6543);
        assert_eq!(c.database, "shop");
        assert_eq!(c.ssl_mode, SslMode::Require);
        let c = Connection::from_url("postgresql://h/db?sslmode=verify-full&sslrootcert=%7E/rds.pem").unwrap();
        assert_eq!(c.ssl_mode, SslMode::VerifyFull);
        assert_eq!(c.ssl_root_cert, "~/rds.pem");
        let c = Connection::from_url("postgresql://h/db?sslrootcert=system&sslmode=verify-ca").unwrap();
        assert_eq!((c.ssl_mode, c.ssl_root_cert.as_str()), (SslMode::VerifyCa, ""));
    }
}
