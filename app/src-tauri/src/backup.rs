//! Settings > Account > Profile backup: export the account,
//! settings, sources and secrets into an encrypted `.veldra` file,
//! then restore it on another PC (also from the login screen).
//! The rules and the encryption live in `veldra_core::backup`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::State;
use tauri_plugin_dialog::DialogExt;
use veldra_core::backup::{self, Contents};
use veldra_core::backup_auto::{self, AutoBackup};
use veldra_core::backup_lists::{Counts, Lists};
use veldra_core::interface::InterfacePrefs;
use veldra_core::secrets::SecretStore;
use veldra_core::settings::Settings;
use veldra_core::{fsutil, paths};

use crate::commands::{blocking, message, open_session, CommandResult, SessionInfo, LOCKED};
use crate::proxy::service;
use crate::state::AppState;

/// Seedbox configuration, kept by the service next to the settings.
const SEEDBOX_FILE: &str = "seedbox.json";

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Current settings: those of the service, or the file if it is stopped.
async fn current_settings() -> Settings {
    match service("GET", "/v1/settings".into(), None).await {
        Ok(v) => serde_json::from_value(v).unwrap_or_else(|_| Settings::load()),
        Err(_) => Settings::load(),
    }
}

/// Exports the backup. Returns the file path, or nothing if
/// the user closed the save window.
#[tauri::command]
pub async fn backup_export(
    account_password: String,
    backup_password: String,
    display: BTreeMap<String, String>,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> CommandResult<Option<String>> {
    backup::check_password(&backup_password).map_err(text)?;
    let (key, pseudo) = {
        let guard = state.session.lock().map_err(|_| LOCKED)?;
        let s = guard.as_ref().ok_or("Vous n'êtes pas connecté.")?;
        (s.identity.public_key_hex(), s.pseudo.clone())
    };
    let settings = current_settings().await;
    let lists = current_lists().await;
    remember_display(&display);
    let (store, secrets) = (Arc::clone(&state.store), Arc::clone(&state.secrets));
    blocking(move || {
        // The account password confirms that it is really its holder.
        let profile = store.export(&key, &account_password).map_err(message)?;
        let contents = gather(profile, settings, lists, secrets.as_ref(), display);
        let sealed = backup::seal(&contents, &backup_password, Default::default()).map_err(text)?;

        let name = format!("veldra-mesh-{}.{}", safe_name(&pseudo), backup::EXTENSION);
        let Some(target) = app
            .dialog()
            .file()
            .set_file_name(name)
            .add_filter("Veldra Mesh", &[backup::EXTENSION])
            .blocking_save_file()
            .and_then(|p| p.into_path().ok())
        else {
            return Ok(None);
        };
        let target = with_extension(target);
        fsutil::write_private(&target, &sealed)
            .map_err(|_| "Impossible d'écrire le fichier de sauvegarde.".to_owned())?;
        Ok(Some(target.to_string_lossy().into_owned()))
    })
    .await
}

/// Everything a backup carries, around the account itself.
fn gather(
    profile: veldra_core::account::ExportedProfile,
    settings: Settings,
    lists: Option<Lists>,
    secrets: &dyn SecretStore,
    display: BTreeMap<String, String>,
) -> Contents {
    Contents {
        created_at: now(),
        profile: Some(profile),
        settings: Some(settings),
        interface: Some(InterfacePrefs::load(&paths::interface_file())),
        seedbox: std::fs::read(paths::data_dir().join(SEEDBOX_FILE))
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok()),
        secrets: read_secrets(secrets),
        display,
        lists,
    }
    .sanitized()
}

/// One list from a local route of the service; nothing if it does not answer.
async fn read_list<T: serde::de::DeserializeOwned>(path: &str, field: Option<&str>) -> Vec<T> {
    let Ok(value) = service("GET", path.into(), None).await else {
        return Vec::new();
    };
    let list = match field {
        Some(f) => value.get(f).cloned().unwrap_or_default(),
        None => value,
    };
    serde_json::from_value(list).unwrap_or_default()
}

/// What the user sorted on the network (#236), read from the service.
async fn current_lists() -> Option<Lists> {
    let forum = service("GET", "/v1/forum/moderation".into(), None)
        .await
        .ok()
        .and_then(|v| serde_json::from_value(v.get("prefs")?.clone()).ok());
    let lists = Lists {
        blocked: read_list("/v1/messagerie/masques", None).await,
        masked: read_list("/v1/catalogue/masques", None).await,
        channels: read_list("/v1/chaines", Some("items")).await,
        series: read_list("/v1/suivis", Some("items")).await,
        alerts: read_list("/v1/alertes", Some("items")).await,
        forum,
    }
    .sanitized();
    (!lists.is_empty()).then_some(lists)
}

/// Puts the lists back through the service, which checks each entry again.
/// Entries already there stay; returns how many were added or set.
async fn restore_lists(lists: &Lists) -> usize {
    let mut done = 0;
    let mut send = |ok: bool| done += usize::from(ok);
    for p in &lists.blocked {
        let body = serde_json::json!({ "user": p.user, "pseudo": p.pseudo });
        send(
            service("POST", "/v1/messagerie/masques".into(), Some(body))
                .await
                .is_ok(),
        );
    }
    for m in &lists.masked {
        let body = serde_json::json!({ "publisher": m.publisher, "name": m.name });
        send(
            service("POST", "/v1/catalogue/masques".into(), Some(body))
                .await
                .is_ok(),
        );
    }
    for c in &lists.channels {
        let body = serde_json::json!({ "publisher": c.publisher, "name": c.name });
        send(
            service("POST", "/v1/chaines".into(), Some(body))
                .await
                .is_ok(),
        );
    }
    for f in &lists.series {
        let body = serde_json::json!({ "work": f.work, "title": f.title });
        if service("POST", "/v1/suivis".into(), Some(body))
            .await
            .is_ok()
        {
            let set = serde_json::json!({ "quality": f.quality, "auto": f.auto });
            let _ = service("PUT", format!("/v1/suivis/{}", f.work), Some(set)).await;
            send(true);
        }
    }
    let known: Vec<String> =
        read_list::<veldra_core::backup_lists::KeywordAlert>("/v1/alertes", Some("items"))
            .await
            .into_iter()
            .map(|a| a.words.to_lowercase())
            .collect();
    for a in lists
        .alerts
        .iter()
        .filter(|a| !known.contains(&a.words.to_lowercase()))
    {
        send(
            service("POST", "/v1/alertes".into(), serde_json::to_value(a).ok())
                .await
                .is_ok(),
        );
    }
    if let Some(forum) = &lists.forum {
        send(
            service(
                "POST",
                "/v1/forum/moderation".into(),
                serde_json::to_value(forum).ok(),
            )
            .await
            .is_ok(),
        );
        for author in &forum.followed {
            let body = serde_json::json!({ "author": author, "on": true });
            let _ = service("POST", "/v1/forum/follow".into(), Some(body)).await;
        }
    }
    done
}

/// What a backup would carry from the lists, for Settings › Account.
#[tauri::command]
pub async fn backup_lists_counts() -> CommandResult<Counts> {
    Ok(current_lists()
        .await
        .map(|l| l.counts())
        .unwrap_or_default())
}

fn read_secrets(store: &dyn SecretStore) -> BTreeMap<String, String> {
    backup::secret_entries()
        .into_iter()
        .filter_map(|k| store.get(&k).ok().flatten().map(|v| (k, v)))
        .collect()
}

fn safe_name(pseudo: &str) -> String {
    pseudo
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn with_extension(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|e| e == backup::EXTENSION) {
        path
    } else {
        let mut name = path.into_os_string();
        name.push(".");
        name.push(backup::EXTENSION);
        name.into()
    }
}

/// Chooses the backup file to restore.
#[tauri::command]
pub async fn backup_pick(app: tauri::AppHandle) -> CommandResult<Option<String>> {
    blocking(move || {
        Ok(app
            .dialog()
            .file()
            .add_filter("Veldra Mesh", &[backup::EXTENSION])
            .blocking_pick_file()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned()))
    })
    .await
}

/// Parts of the backup to put back in place.
#[derive(Deserialize)]
pub struct Parts {
    account: bool,
    settings: bool,
    secrets: bool,
    display: bool,
    /// Blocked people, masked sharers, follows, alerts, forum filter (#236).
    #[serde(default)]
    lists: bool,
}

#[derive(Serialize)]
pub struct Restored {
    /// Username of the account put back on this PC (to use to log in).
    pseudo: Option<String>,
    settings: bool,
    secrets: usize,
    /// Entries of the lists put back (#236).
    lists: usize,
    /// Display preferences, which the interface puts back itself.
    display: BTreeMap<String, String>,
}

#[tauri::command]
pub async fn backup_restore(
    path: String,
    password: String,
    parts: Parts,
    state: State<'_, AppState>,
) -> CommandResult<Restored> {
    let (store, secrets) = (Arc::clone(&state.store), Arc::clone(&state.secrets));
    let contents =
        blocking(move || backup::read(&PathBuf::from(path), &password).map_err(text)).await?;
    let contents = Arc::new(contents);

    // The account first: a username already taken here stops everything, changing nothing.
    let pseudo = if parts.account {
        let c = Arc::clone(&contents);
        blocking(move || match &c.profile {
            Some(profile) => Ok(Some(store.import(profile).map_err(message)?.pseudo)),
            None => Ok(None),
        })
        .await?
    } else {
        None
    };

    let mut restored_settings = false;
    if parts.settings {
        if let Some(imported) = contents.settings.clone() {
            let settings = backup::adapt_settings(imported, &current_settings().await);
            let value = serde_json::to_value(&settings).map_err(text)?;
            if service("PUT", "/v1/settings".into(), Some(value))
                .await
                .is_err()
            {
                settings
                    .save()
                    .map_err(|_| "Impossible d'enregistrer les réglages.".to_owned())?;
            }
            restored_settings = true;
        }
    }

    let c = Arc::clone(&contents);
    let (with_settings, with_secrets) = (parts.settings, parts.secrets);
    let secrets_count = blocking(move || {
        if with_settings {
            if let Some(prefs) = &c.interface {
                let _ = prefs.save(&paths::interface_file());
            }
            if let Some(seedbox) = &c.seedbox {
                let raw = serde_json::to_vec_pretty(seedbox).map_err(text)?;
                fsutil::write_private(&paths::data_dir().join(SEEDBOX_FILE), &raw).map_err(text)?;
            }
        }
        let mut count = 0;
        if with_secrets {
            for (key, value) in &c.secrets {
                secrets.set(key, value).map_err(text)?;
                count += 1;
            }
        }
        Ok(count)
    })
    .await?;

    let lists = match (&contents.lists, parts.lists) {
        (Some(lists), true) => restore_lists(lists).await,
        _ => 0,
    };

    Ok(Restored {
        pseudo,
        settings: restored_settings,
        secrets: secrets_count,
        lists,
        display: if parts.display {
            contents.display.clone()
        } else {
            BTreeMap::new()
        },
    })
}

// --- Automatic backup (#236) ---

/// Display preferences last sent by the interface: the automatic backup
/// runs in the background and cannot read the window's storage.
static DISPLAY: std::sync::Mutex<Option<BTreeMap<String, String>>> = std::sync::Mutex::new(None);

fn remember_display(display: &BTreeMap<String, String>) {
    if let Ok(mut d) = DISPLAY.lock() {
        *d = Some(display.clone());
    }
}

#[derive(Serialize)]
pub struct AutoView {
    #[serde(flatten)]
    settings: AutoBackup,
    next_at: Option<u64>,
    /// A password is kept in the keychain.
    has_password: bool,
}

fn auto_view(secrets: &dyn SecretStore) -> AutoView {
    let settings = AutoBackup::load(&paths::auto_backup_file());
    AutoView {
        next_at: settings.next_at(),
        has_password: secrets
            .get(backup_auto::SECRET)
            .ok()
            .flatten()
            .is_some_and(|p| !p.is_empty()),
        settings,
    }
}

#[tauri::command]
pub async fn backup_auto(
    display: BTreeMap<String, String>,
    state: State<'_, AppState>,
) -> CommandResult<AutoView> {
    remember_display(&display);
    let secrets = Arc::clone(&state.secrets);
    blocking(move || Ok(auto_view(secrets.as_ref()))).await
}

#[derive(Deserialize)]
pub struct AutoChange {
    enabled: bool,
    every_days: u32,
    folder: Option<String>,
    keep: u32,
    /// New backup password; empty keeps the one in the keychain.
    #[serde(default)]
    password: String,
    /// Account password: asked to switch the backups on, or to change their
    /// folder or password, so that an unlocked PC is not enough to send the
    /// account somewhere else.
    #[serde(default)]
    account_password: String,
}

#[tauri::command]
pub async fn backup_auto_save(
    change: AutoChange,
    state: State<'_, AppState>,
) -> CommandResult<AutoView> {
    let key = {
        let guard = state.session.lock().map_err(|_| LOCKED)?;
        guard.as_ref().map(|s| s.identity.public_key_hex())
    };
    let secrets = Arc::clone(&state.secrets);
    let store = Arc::clone(&state.store);
    blocking(move || {
        let path = paths::auto_backup_file();
        let mut settings = AutoBackup::load(&path);
        let folder = change
            .folder
            .filter(|f| !f.trim().is_empty())
            .map(PathBuf::from);
        // Another account than the one that set them up confirms too, and
        // becomes their owner.
        let sensitive = change.enabled
            && (!settings.enabled
                || folder != settings.folder
                || !change.password.is_empty()
                || settings.owner != key);
        if sensitive {
            let key = key.as_deref().ok_or("Vous n'êtes pas connecté.")?;
            if change.account_password.is_empty() {
                return Err("Entrez le mot de passe de votre compte pour confirmer.".into());
            }
            store
                .export(key, &change.account_password)
                .map_err(message)?;
        }
        if change.enabled {
            if !folder.as_ref().is_some_and(|d| d.is_dir()) {
                return Err("Choisissez un dossier qui existe pour les sauvegardes.".into());
            }
            // A new owner never inherits the previous owner's backup password:
            // its backups would open with it.
            if settings.owner != key && change.password.is_empty() {
                return Err("Choisissez votre propre mot de passe des sauvegardes.".into());
            }
            if !change.password.is_empty() {
                backup::check_password(&change.password).map_err(text)?;
                secrets
                    .set(backup_auto::SECRET, &change.password)
                    .map_err(|_| {
                        "Le trousseau du système refuse de garder le mot de passe.".to_owned()
                    })?;
            } else if secrets.get(backup_auto::SECRET).ok().flatten().is_none() {
                return Err("Choisissez le mot de passe des sauvegardes.".into());
            }
        }
        let folder_changed = folder != settings.folder;
        settings = AutoBackup {
            enabled: change.enabled,
            every_days: change.every_days,
            folder,
            keep: change.keep,
            // A new folder gets its first backup right away.
            last_at: if folder_changed { 0 } else { settings.last_at },
            last_error: None,
            owner: if change.enabled { key.clone() } else { None },
            ..settings
        }
        .sanitized();
        settings.save(&path).map_err(text)?;
        if !settings.enabled {
            let _ = secrets.delete(backup_auto::SECRET);
        }
        Ok(auto_view(secrets.as_ref()))
    })
    .await
}

#[tauri::command]
pub async fn backup_auto_pick(app: tauri::AppHandle) -> CommandResult<Option<String>> {
    blocking(move || {
        Ok(app
            .dialog()
            .file()
            .blocking_pick_folder()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned()))
    })
    .await
}

/// Writes one automatic backup now if it is due (or `force`).
async fn auto_round(app: &tauri::AppHandle, force: bool) -> Result<bool, String> {
    use tauri::Manager;
    let state = app.state::<AppState>();
    let path = paths::auto_backup_file();
    let mut settings = AutoBackup::load(&path);
    let at = now();
    if !(settings.due(at) || (force && settings.enabled)) {
        return Ok(false);
    }
    let Some((key, pseudo)) = state
        .session
        .lock()
        .map_err(|_| LOCKED)?
        .as_ref()
        .map(|s| (s.identity.public_key_hex(), s.pseudo.clone()))
    else {
        return Ok(false);
    };
    // Only the account that chose the folder and the password: another one
    // signed in on this PC would be sealed with the first one's password (#243).
    if settings.owner.as_deref() != Some(key.as_str()) {
        return Ok(false);
    }
    let settings_now = current_settings().await;
    let lists = current_lists().await;
    let display = DISPLAY
        .lock()
        .ok()
        .and_then(|d| d.clone())
        .unwrap_or_default();
    let (store, secrets) = (Arc::clone(&state.store), Arc::clone(&state.secrets));
    let folder = settings.folder.clone().ok_or("Aucun dossier choisi.")?;
    let keep = settings.keep;
    let written = blocking(move || {
        let password = secrets
            .get(backup_auto::SECRET)
            .ok()
            .flatten()
            .ok_or("Mot de passe des sauvegardes introuvable dans le trousseau.")?;
        let profile = store.export_stored(&key).map_err(message)?;
        let contents = gather(profile, settings_now, lists, secrets.as_ref(), display);
        let sealed = backup::seal(&contents, &password, Default::default()).map_err(text)?;
        if !folder.is_dir() {
            return Err(
                "Le dossier des sauvegardes est introuvable (clé USB débranchée ?).".to_owned(),
            );
        }
        let name = safe_name(&pseudo);
        fsutil::write_private(&folder.join(backup_auto::file_name(&name, at)), &sealed)
            .map_err(|_| "Impossible d'écrire dans le dossier des sauvegardes.".to_owned())?;
        backup_auto::prune(&folder, &name, keep);
        Ok(sealed.len() as u64)
    })
    .await;
    settings.last_try = at;
    match &written {
        Ok(bytes) => {
            settings.last_at = at;
            settings.last_bytes = *bytes;
            settings.last_error = None;
        }
        Err(e) => settings.last_error = Some(e.clone()),
    }
    let _ = settings.save(&path);
    written.map(|_| true)
}

/// "Back up now" with the automatic settings.
#[tauri::command]
pub async fn backup_auto_now(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> CommandResult<AutoView> {
    auto_round(&app, true).await?;
    let secrets = Arc::clone(&state.secrets);
    blocking(move || Ok(auto_view(secrets.as_ref()))).await
}

/// Background round: a look every half hour while the app runs.
pub fn start_auto(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let pause = |secs| {
            tauri::async_runtime::spawn_blocking(move || {
                std::thread::sleep(std::time::Duration::from_secs(secs));
            })
        };
        let _ = pause(120).await;
        loop {
            if let Err(e) = auto_round(&app, false).await {
                eprintln!("automatic backup: {e}");
            }
            let _ = pause(1800).await;
        }
    });
}

// --- Paper key (#236) ---

/// The 24 words of the logged-in account; the account password confirms
/// that it is really its holder.
#[tauri::command]
pub async fn paper_key(password: String, state: State<'_, AppState>) -> CommandResult<Vec<String>> {
    let (key, secret) = {
        let guard = state.session.lock().map_err(|_| LOCKED)?;
        let s = guard.as_ref().ok_or("Vous n'êtes pas connecté.")?;
        (s.identity.public_key_hex(), s.secret())
    };
    let store = Arc::clone(&state.store);
    blocking(move || {
        store.export(&key, &password).map_err(message)?;
        Ok(veldra_core::paper_key::to_words(&secret)
            .into_iter()
            .map(str::to_owned)
            .collect())
    })
    .await
}

/// Creates the account on this PC from its 24 words (login screen).
#[tauri::command]
pub async fn paper_key_restore(
    words: String,
    pseudo: String,
    password: String,
    state: State<'_, AppState>,
) -> CommandResult<SessionInfo> {
    let secret = veldra_core::paper_key::from_words(&words).map_err(text)?;
    let store = Arc::clone(&state.store);
    let registry = Arc::clone(&state.registry);
    let typed = password.clone();
    let session = blocking(move || {
        store
            .register_from_secret(&pseudo, &password, &secret, registry.as_ref())
            .map_err(message)
    })
    .await?;
    let info = open_session(&state, session, false).await?;
    crate::server::sync_web_account(info.pseudo.clone(), info.fingerprint.clone(), typed);
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_file_name() {
        assert_eq!(safe_name("a/b..c"), "a-b--c");
        assert_eq!(
            with_extension(PathBuf::from("/tmp/x")),
            PathBuf::from("/tmp/x.veldra")
        );
        assert_eq!(
            with_extension(PathBuf::from("/tmp/x.veldra")),
            PathBuf::from("/tmp/x.veldra")
        );
    }
}
