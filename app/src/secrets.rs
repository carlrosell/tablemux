//! Saved passwords in the macOS Keychain, one generic password item per secret.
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

#[cfg(not(target_os = "macos"))]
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
}

/// Whether passwords go to the Keychain. Elsewhere they stay in connections.json.
pub const AVAILABLE: bool = cfg!(target_os = "macos");

pub use imp::{delete, get, set};
