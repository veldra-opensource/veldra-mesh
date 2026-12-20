//! Settings › "This server" on the server's web page: the same tabs as
//! Settings › Server in the application, but the server drives itself.
//!
//! The application drives a container through its direct connection
//! (`crate::direct::listen`); the page calls the same routes here, in the
//! same process, without the token. On top of that: the server's folders
//! (the page has no system file picker), files sent by the browser
//! (.torrent), and the server's own alerts, shown in the page's bell and
//! sent, if wanted, to a webhook (ntfy, Gotify, Discord, Telegram).

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tiny_http::Method;

use crate::server::alerts::{Prefs, Watch};

type Failure = (u16, String);
/// Reply, and whether the service restarts after answering.
pub type Routed = Result<(Value, bool), Failure>;

const ALERTS_FILE: &str = "alertes-ce-serveur.json";
const UPLOADS: &str = "televerses";
const MAX_UPLOAD: usize = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 500;
const EVERY: Duration = Duration::from_secs(5 * 60);
const LINK: &str = "reglages:s-ce-serveur";

/// How the server was installed, as the state reports it ("docker",
/// "linux" for the systemd service of `tools/linux/install-server.sh`).
pub(super) fn install_kind() -> String {
    std::env::var("VELDRA_INSTALL_KIND")
        .ok()
        .filter(|k| matches!(k.as_str(), "docker" | "linux" | "nas"))
        .unwrap_or_else(|| "docker".into())
}

pub fn route(method: &Method, rest: &[&str], query: &str, body: &[u8]) -> Routed {
    let direct = |m: &Method, r: &str| crate::direct::listen::route(m, &format!("{}/{r}", crate::direct::PREFIX), body);
    match (method, rest) {
        (Method::Get, ["etat"]) => {
            let mut state = crate::relay::state_value(&install_kind(), "active");
            state["installed"] = json!(true);
            state["standalone"] = json!(super::owner::standalone());
            Ok((state, false))
        }
        (Method::Put, ["config"] | ["pageweb"]) | (Method::Post, ["action" | "torznab"]) | (Method::Get, ["journal"]) => {
            direct(method, rest[0])
        }
        (Method::Get, ["dossiers"]) => {
            let files = param(query, "fichiers").as_deref() == Some("1");
            Ok((folders(param(query, "chemin").as_deref(), files)?, false))
        }
        (Method::Post, ["televerser"]) => Ok((upload(body)?, false)),
        (Method::Get, ["alertes"]) => Ok((json!(load_alerts()), false)),
        (Method::Put, ["alertes"]) => {
            let mut alerts: SelfAlerts =
                serde_json::from_slice(body).map_err(|_| (400, "Réglage invalide.".to_owned()))?;
            alerts.webhook = alerts.webhook.take().map(Webhook::sanitized).filter(|w| !w.url.is_empty());
            save_alerts(&alerts)?;
            Ok((json!(alerts), false))
        }
        (Method::Post, ["alertes", "essai"]) => {
            let alerts = load_alerts();
            let hook = alerts.webhook.as_ref().ok_or((409, "Aucun webhook réglé.".to_owned()))?;
            let text = alerts
                .texts
                .get("essai")
                .cloned()
                .unwrap_or_else(|| "Veldra Mesh".into());
            send_webhook(hook, &text).map_err(|e| (502, e))?;
            Ok((json!({ "sent": true }), false))
        }
        _ => Err((404, "Route inconnue.".into())),
    }
}

fn param(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == name).then(|| crate::api::decode_query(v))
    })
}

// --- Folders of the server ----------------------------------------------------

/// Starting points offered by the folder picker.
fn roots() -> Vec<PathBuf> {
    let settings = veldra_core::settings::Settings::load();
    let mut out = vec![settings.download_dir.clone()];
    if let Some(root) = crate::direct::listen::share_root() {
        out.push(root);
    }
    for p in ["/partages", "/telechargements", "/mnt", "/media", "/srv", "/home", "/"] {
        let p = PathBuf::from(p);
        if p.is_dir() && !out.contains(&p) {
            out.push(p);
        }
    }
    out.retain(|p| p.is_dir());
    out
}

/// Subfolders of `path` (or the starting points), for the folder picker.
/// Subfolders of `path` (starting points when there is none), and its
/// files too with `files` (choosing a file, opening a folder).
fn folders(path: Option<&str>, files: bool) -> Result<Value, Failure> {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        let roots: Vec<String> = roots().iter().map(|p| p.to_string_lossy().into_owned()).collect();
        return Ok(json!({ "path": Value::Null, "parent": Value::Null, "folders": roots }));
    };
    let dir = PathBuf::from(path);
    if !dir.is_absolute() || path.contains('\0') {
        return Err((400, "Chemin invalide.".into()));
    }
    let dir = dir.canonicalize().map_err(|_| (404, "Dossier introuvable.".to_owned()))?;
    let entries = std::fs::read_dir(&dir).map_err(|_| (403, "Dossier illisible par le service.".to_owned()))?;
    let mut list: Vec<String> = Vec::new();
    let mut file_list: Vec<Value> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        match entry.file_type() {
            Ok(t) if t.is_dir() => list.push(name),
            Ok(t) if files && t.is_file() => {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                file_list.push(json!({ "name": name, "size": size }));
            }
            _ => {}
        }
    }
    list.sort_by_key(|n| n.to_lowercase());
    file_list.sort_by_key(|f| f["name"].as_str().unwrap_or_default().to_lowercase());
    let more = list.len() > MAX_ENTRIES || file_list.len() > MAX_ENTRIES;
    list.truncate(MAX_ENTRIES);
    file_list.truncate(MAX_ENTRIES);
    Ok(json!({
        "path": dir.to_string_lossy(),
        "parent": dir.parent().map(|p| p.to_string_lossy().into_owned()),
        "folders": list,
        "files": file_list,
        "more": more,
        "writable": writable(&dir),
    }))
}

fn writable(dir: &Path) -> bool {
    std::fs::metadata(dir).is_ok_and(|m| !m.permissions().readonly())
}

/// A .torrent sent by the browser: kept in the data folder, its path
/// replaces the one a file picker would give.
fn upload(body: &[u8]) -> Result<Value, Failure> {
    #[derive(Deserialize)]
    struct File {
        name: String,
        data: String,
    }
    let file: File = serde_json::from_slice(body).map_err(|_| (400, "Fichier illisible.".to_owned()))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(file.data)
        .map_err(|_| (400, "Fichier illisible.".to_owned()))?;
    if bytes.is_empty() || bytes.len() > MAX_UPLOAD || !file.name.to_lowercase().ends_with(".torrent") || bytes[0] != b'd' {
        return Err((400, "Ce fichier n'est pas un .torrent.".into()));
    }
    let dir = veldra_core::paths::data_dir().join(UPLOADS);
    std::fs::create_dir_all(&dir).map_err(|e| (500, e.to_string()))?;
    let stem: String = file
        .name
        .trim_end_matches(".torrent")
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.()[]".contains(c) { c } else { '_' })
        .take(120)
        .collect();
    let hash = veldra_core::release::sha256_hex(&bytes);
    let target = dir.join(format!("{stem}-{}.torrent", &hash[..8]));
    std::fs::write(&target, &bytes).map_err(|e| (500, e.to_string()))?;
    Ok(json!({ "path": target.to_string_lossy() }))
}

// --- The server's own alerts ------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Webhook {
    /// "ntfy", "gotify", "discord" or "telegram".
    pub kind: String,
    /// Topic or webhook address (ntfy, Gotify, Discord); for Telegram, empty.
    pub url: String,
    /// Gotify application token, or Telegram bot token.
    #[serde(default)]
    pub token: String,
    /// Telegram chat.
    #[serde(default)]
    pub chat: String,
}

impl Webhook {
    fn sanitized(mut self) -> Self {
        if !matches!(self.kind.as_str(), "ntfy" | "gotify" | "discord" | "telegram") {
            self.kind = "ntfy".into();
        }
        if self.kind == "telegram" {
            self.url = "https://api.telegram.org".into();
        }
        self.url = self.url.trim().chars().take(400).collect();
        self.token = self.token.trim().chars().take(200).collect();
        self.chat = self.chat.trim().chars().take(64).collect();
        if !(self.url.starts_with("https://") || self.url.starts_with("http://")) {
            self.url.clear();
        }
        self
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SelfAlerts {
    #[serde(default)]
    pub prefs: Prefs,
    #[serde(default)]
    pub webhook: Option<Webhook>,
    /// Alert texts in the user's language, sent by the page with the
    /// setting ("serveur_disque" → "Server disk almost full: {free} GB free").
    #[serde(default)]
    pub texts: std::collections::BTreeMap<String, String>,
}

fn alerts_path() -> PathBuf {
    veldra_core::paths::data_dir().join(ALERTS_FILE)
}

pub fn load_alerts() -> SelfAlerts {
    std::fs::read(alerts_path())
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

fn save_alerts(alerts: &SelfAlerts) -> Result<(), Failure> {
    let mut alerts = alerts.clone();
    alerts.texts.retain(|k, v| k.len() <= 40 && v.len() <= 300);
    let raw = serde_json::to_vec_pretty(&alerts).map_err(|e| (500, e.to_string()))?;
    veldra_core::fsutil::write_private(&alerts_path(), &raw)
        .map_err(|_| (500, "Impossible d'enregistrer les alertes.".to_owned()))
}

fn fill(template: &str, vars: &[(&str, String)]) -> String {
    vars.iter()
        .fold(template.to_owned(), |text, (k, v)| text.replace(&format!("{{{k}}}"), v))
}

fn send_webhook(hook: &Webhook, text: &str) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let title = "Veldra Mesh";
    let request = match hook.kind.as_str() {
        "gotify" => client
            .post(format!("{}/message", hook.url.trim_end_matches('/')))
            .header("X-Gotify-Key", &hook.token)
            .header("Content-Type", "application/json")
            .body(json!({ "title": title, "message": text, "priority": 5 }).to_string()),
        "discord" => client
            .post(&hook.url)
            .header("Content-Type", "application/json")
            .body(json!({ "content": format!("**{title}** · {text}") }).to_string()),
        "telegram" => client
            .post(format!("https://api.telegram.org/bot{}/sendMessage", hook.token))
            .header("Content-Type", "application/json")
            .body(json!({ "chat_id": hook.chat, "text": format!("{title} · {text}") }).to_string()),
        _ => client.post(&hook.url).header("Title", title).body(text.to_owned()),
    };
    runtime.block_on(async move {
        let resp = request.send().await.map_err(|e| {
            if e.is_timeout() {
                "Le webhook ne répond pas.".to_owned()
            } else {
                "Webhook injoignable : vérifiez l'adresse.".to_owned()
            }
        })?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(format!("Le webhook a refusé l'alerte (erreur {}).", resp.status().as_u16()))
        }
    })
}

/// Watches the server itself, like an application watches its server: the
/// page's bell (Home notifications) and the webhook. Relay only.
pub fn start_alerts() {
    let _ = std::thread::Builder::new()
        .name("own-alerts".into())
        .spawn(|| {
            let mut watch = Watch::default();
            std::thread::sleep(Duration::from_secs(120));
            loop {
                let alerts = load_alerts();
                let state = crate::relay::state_value(&install_kind(), "active");
                let now = crate::import::text::now();
                for (kind, vars) in watch.observe(now, Some(&state), alerts.prefs) {
                    let pairs: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
                    crate::home::notify::push(kind, &pairs, Some(LINK));
                    if let Some(hook) = &alerts.webhook {
                        let text = alerts
                            .texts
                            .get(kind)
                            .map(|t| fill(t, &vars))
                            .unwrap_or_else(|| kind.to_owned());
                        if let Err(e) = send_webhook(hook, &text) {
                            eprintln!("own alerts: webhook: {e}");
                        }
                    }
                }
                std::thread::sleep(EVERY);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values_are_decoded() {
        assert_eq!(param("chemin=%2Fmnt%2FFilms+HD&x=1", "chemin").as_deref(), Some("/mnt/Films HD"));
        assert_eq!(param("x=1", "chemin"), None);
        assert_eq!(crate::api::decode_query("100%"), "100%");
    }

    #[test]
    fn templates_are_filled() {
        assert_eq!(
            fill("Disque : {free} Go libres", &[("free", "9,5".into())]),
            "Disque : 9,5 Go libres"
        );
    }

    #[test]
    fn webhook_cleaned() {
        let w = Webhook { kind: "x".into(), url: " ftp://a ".into(), ..Default::default() }.sanitized();
        assert_eq!((w.kind.as_str(), w.url.as_str()), ("ntfy", ""));
        let t = Webhook { kind: "telegram".into(), token: "1:a".into(), chat: "42".into(), ..Default::default() }.sanitized();
        assert_eq!(t.url, "https://api.telegram.org");
    }

    #[test]
    fn folder_list() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Films")).unwrap();
        std::fs::create_dir(dir.path().join(".cache")).unwrap();
        std::fs::write(dir.path().join("note.txt"), b"x").unwrap();
        let v = folders(Some(dir.path().to_str().unwrap()), false).unwrap();
        assert_eq!(v["folders"], json!(["Films"]));
        assert_eq!(v["files"], json!([]));
        let v = folders(Some(dir.path().to_str().unwrap()), true).unwrap();
        assert_eq!(v["files"], json!([{ "name": "note.txt", "size": 1 }]));
        assert!(folders(Some("relatif"), false).is_err());
        assert!(folders(None, false).unwrap()["folders"].is_array());
    }
}
