//! System keychain (Secret Service, Windows, macOS) behind
//! the `SecretStore` interface.
//! Calls are blocking: they are always made off the main thread.

use crate::paths::APP_ID;
use crate::secrets::{SecretError, SecretStore};

pub struct Keychain;

fn entry(key: &str) -> Result<keyring::Entry, SecretError> {
    keyring::Entry::new(APP_ID, key).map_err(|e| SecretError(e.to_string()))
}

/// Relay on a server (Docker, NAS, Linux service): no desktop keychain,
/// we do not even try to reach it (see `server_file`).
fn relay() -> bool {
    std::env::var_os("VELDRA_RELAIS").is_some()
}

impl SecretStore for Keychain {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        if relay() {
            return server_file::get(key);
        }
        match entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(SecretError(e.to_string())),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        if relay() {
            return server_file::set(key, Some(value));
        }
        entry(key)?
            .set_password(value)
            .map_err(|e| SecretError(e.to_string()))
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        if relay() {
            return server_file::set(key, None);
        }
        match entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(SecretError(e.to_string())),
        }
    }
}

/// A server (Docker, NAS, Linux service) has no desktop keychain: its
/// secrets (API keys typed on its web page, seedbox password) live in a file
/// of its data folder, readable by the service account only, like its other
/// keys (`node-key`, `jeton-direct`).
mod server_file {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use crate::secrets::SecretError;
    use crate::{fsutil, paths};

    const FILE: &str = "secrets-serveur.json";
    static LOCK: Mutex<()> = Mutex::new(());

    fn read() -> BTreeMap<String, String> {
        std::fs::read(paths::data_dir().join(FILE))
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    pub fn get(key: &str) -> Result<Option<String>, SecretError> {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        Ok(read().remove(key))
    }

    pub fn set(key: &str, value: Option<&str>) -> Result<(), SecretError> {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = read();
        match value {
            Some(v) => all.insert(key.to_owned(), v.to_owned()),
            None => all.remove(key),
        };
        let raw = serde_json::to_vec_pretty(&all).map_err(|e| SecretError(e.to_string()))?;
        fsutil::write_private(&paths::data_dir().join(FILE), &raw)
            .map_err(|e| SecretError(e.to_string()))
    }
}
