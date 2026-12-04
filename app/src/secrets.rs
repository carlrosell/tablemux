//! Saved passwords in the macOS Keychain (or the Linux desktop keyring), one item per
//! secret.
//!
//! Items use the service "TableMux" and the connection id as the account, with
//! "<id>:ssh" for the SSH password. Their label shows the connection name in
//! Keychain Access.

/// Keychain service. TABLEMUX_CONFIG_DIR (a testing aid) also switches the service,
/// so tests never touch the real saved passwords.
fn service() -> &'static str {
    if std::env::var_os("TABLEMUX_CONFIG_DIR").is_some() { "TableMux (test)" } else { "TableMux" }
}

pub fn db_account(id: &str) -> String {
    id.to_string()
}

pub fn ssh_account(id: &str) -> String {
    format!("{id}:ssh")
}

#[cfg(target_os = "macos")]
mod imp {
    use security_framework::passwords::{delete_generic_password, generic_password, set_generic_password_options, PasswordOptions};

    /// errSecItemNotFound
    const NOT_FOUND: i32 = -25300;

    /// The saved secret, `Ok(None)` if there is none, or why it couldn't be read
    /// (for example when access was denied).
    pub fn get(account: &str) -> Result<Option<String>, String> {
        match generic_password(PasswordOptions::new_generic_password(super::service(), account)) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) => Err(format!("Couldn't read a saved password from the Keychain: {e}")),
        }
    }

    pub fn set(account: &str, label: &str, secret: &str) -> Result<(), String> {
        let mut o = PasswordOptions::new_generic_password(super::service(), account);
        o.set_label(label);
        set_generic_password_options(secret.as_bytes(), o).map_err(|e| format!("Couldn't save the password in the Keychain: {e}"))
    }

    pub fn delete(account: &str) -> Result<(), String> {
        match delete_generic_password(super::service(), account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == NOT_FOUND => Ok(()),
            Err(e) => Err(format!("Couldn't remove a password from the Keychain: {e}")),
        }
    }
}

/// The desktop keyring (GNOME Keyring, KWallet, KeePassXC) through the Secret Service.
#[cfg(target_os = "linux")]
mod imp {
    use keyring::{Entry, Error};

    fn entry(account: &str) -> Result<Entry, Error> {
        Entry::new(super::service(), account)
    }

    pub fn get(account: &str) -> Result<Option<String>, String> {
        match entry(account).and_then(|e| e.get_password()) {
            Ok(p) => Ok(Some(p)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("Couldn't read a saved password from the keyring: {e}")),
        }
    }

    pub fn set(account: &str, _label: &str, secret: &str) -> Result<(), String> {
        entry(account).and_then(|e| e.set_password(secret)).map_err(|e| format!("Couldn't save the password in the keyring: {e}"))
    }

    pub fn delete(account: &str) -> Result<(), String> {
        match entry(account).and_then(|e| e.delete_credential()) {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("Couldn't remove a password from the keyring: {e}")),
        }
    }

    /// Whether a keyring answers. Desktops without one keep passwords in the file.
    pub fn available() -> bool {
        static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *OK.get_or_init(|| matches!(entry("availability-check").and_then(|e| e.get_password()), Ok(_) | Err(Error::NoEntry)))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod imp {
    pub fn get(_account: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn set(_account: &str, _label: &str, _secret: &str) -> Result<(), String> {
        Err("No keychain on this system".into())
    }
    pub fn delete(_account: &str) -> Result<(), String> {
        Ok(())
    }
    pub fn available() -> bool {
        false
    }
}

/// Whether passwords go to the system's password store. Otherwise they stay in
/// connections.json, readable only by this user.
pub fn available() -> bool {
    #[cfg(target_os = "macos")]
    return true;
    #[cfg(not(target_os = "macos"))]
    return imp::available();
}

pub use imp::{delete, get, set};
