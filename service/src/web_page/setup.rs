//! First start of a server without the application, and its account.
//!
//! When the server has no account yet, its web page opens a small wizard
//! instead of the sign-in form. The account comes from one of three places:
//!
//! - created on the page (pseudo checked on the network, as in the app);
//! - restored from a `.veldra` backup of the application, with its password;
//! - sent by an application linked with a 6-digit code (valid 10 minutes,
//!   shown on the page; in the app: Settings › Server › Add › "I have a
//!   code").
//!
//! Passwords travel sealed for the server (see `veldra_core::web_seal`),
//! never in clear. The server keeps only the web sign-in key (PBKDF2, as for
//! an account sent by the app) and its own account key (see `owner`).
//!
//! While the account is "standalone", the page also changes the pseudo and
//! the password, and exports a backup. Once an application is linked, the
//! account is changed only there, as before.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use veldra_core::account::ExportedProfile;
use veldra_core::backup::{self, Contents};
use veldra_core::keychain::Keychain;
use veldra_core::secrets::SecretStore;
use veldra_core::settings::Settings;
use veldra_core::web_account::{self, WebAccount};
use veldra_core::web_seal::{Sealed, ServerKey};
use veldra_core::{pseudo, Identity, NetworkRegistry, PseudoRegistry};
use zeroize::Zeroizing;

use super::owner::{self, Mode, Owner};

/// Life of a link code.
const CODE_LIFE: Duration = Duration::from_secs(600);
/// Wrong codes accepted before the code is thrown away.
const CODE_TRIES: u32 = 5;
/// Largest backup accepted from the browser.
pub const MAX_BACKUP: usize = 8 * 1024 * 1024;

type Failure = (u16, String);

fn refused(code: u16, message: &str) -> Failure {
    (code, message.to_owned())
}

/// The server's sealing key, drawn at startup.
pub fn seal_key() -> &'static ServerKey {
    static KEY: OnceLock<ServerKey> = OnceLock::new();
    KEY.get_or_init(ServerKey::generate)
}

fn open<T: serde::de::DeserializeOwned>(body: &Value) -> Result<T, Failure> {
    let sealed: Sealed = serde_json::from_value(body["sealed"].clone())
        .map_err(|_| refused(400, "Demande invalide."))?;
    seal_key()
        .open_json(&sealed)
        .ok_or_else(|| refused(400, "Message chiffré illisible : rechargez la page."))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// --- Link codes ---------------------------------------------------------------

struct Code {
    code: String,
    until: Instant,
    fails: u32,
}

fn codes() -> &'static Mutex<Option<Code>> {
    static C: Mutex<Option<Code>> = Mutex::new(None);
    &C
}

/// New 6-digit code (the previous one stops working).
pub fn new_code() -> Value {
    use rand_core::{OsRng, RngCore};
    let code = format!("{:06}", OsRng.next_u32() % 1_000_000);
    *codes().lock().unwrap_or_else(|e| e.into_inner()) = Some(Code {
        code: code.clone(),
        until: Instant::now() + CODE_LIFE,
        fails: 0,
    });
    json!({ "code": code, "expires_in": CODE_LIFE.as_secs() })
}

/// A code is used only once; too many wrong codes throw it away.
fn take_code(given: &str) -> bool {
    let mut slot = codes().lock().unwrap_or_else(|e| e.into_inner());
    let Some(current) = slot.as_mut() else {
        return false;
    };
    if current.until < Instant::now() {
        *slot = None;
        return false;
    }
    if crate::direct::same(&current.code, given.trim()) {
        *slot = None;
        return true;
    }
    current.fails += 1;
    if current.fails >= CODE_TRIES {
        *slot = None;
    }
    false
}

/// Code shown on the page, if still valid (seconds left).
pub fn code_left() -> Option<u64> {
    let slot = codes().lock().unwrap_or_else(|e| e.into_inner());
    slot.as_ref()
        .and_then(|c| c.until.checked_duration_since(Instant::now()))
        .map(|d| d.as_secs())
}

/// `POST /web/relier`, called by the service of an application's PC with
/// the code typed by the user: the direct connection's token, and what the
/// application needs to choose the account to keep.
pub fn link(body: &Value) -> Result<Value, Failure> {
    // Checked first: the code is kept for when the direct connection is on.
    let Some(port) = crate::direct::listen::port() else {
        return Err(refused(
            409,
            "La connexion directe de ce serveur est coupée (VELDRA_CONNEXION_DIRECTE).",
        ));
    };
    // The app's ephemeral X25519 key: the token goes back sealed for it,
    // never readable by someone listening on the network.
    let app_key: [u8; 32] = body["key"]
        .as_str()
        .and_then(|k| hex::decode(k).ok())
        .and_then(|k| k.try_into().ok())
        .ok_or_else(|| refused(400, "Mettez à jour l'appli pour relier ce serveur."))?;
    let code = body["code"].as_str().unwrap_or_default();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) || !take_code(code) {
        return Err(refused(401, "Code invalide ou expiré : affichez-en un nouveau sur la page web du serveur."));
    }
    let token = crate::direct::listen::link_token().map_err(|e| (500, e.to_string()))?;
    eprintln!("web page: an application was linked with a code");
    Ok(json!({
        "sealed": veldra_core::web_seal::seal(&app_key, token.as_bytes()),
        "port": port,
        "name": super::server_name(),
        "mode": owner::mode_name(),
        "account": owner::load().map(|o| o.public()),
        "build": veldra_core::release::current_build(),
    }))
}

// --- Pseudo and password ----------------------------------------------------------

/// Pseudo valid and free on the network, as when signing up in the app.
fn check_pseudo(name: &str, own_key: Option<&str>) -> Result<(), Failure> {
    pseudo::validate(name).map_err(|e| (400, e.to_string()))?;
    if own_key.is_some() {
        // Renaming: the network reservation of the same key is ours.
        return Ok(());
    }
    match NetworkRegistry.is_taken(&pseudo::normalize(name)) {
        Ok(true) => Err(refused(409, "Ce pseudo est déjà utilisé.")),
        _ => Ok(()),
    }
}

fn check_password(password: &str) -> Result<(), Failure> {
    if password.chars().count() < veldra_core::profile::MIN_PASSWORD_LEN {
        return Err((
            400,
            format!(
                "Le mot de passe doit contenir au moins {} caractères.",
                veldra_core::profile::MIN_PASSWORD_LEN
            ),
        ));
    }
    Ok(())
}

/// Checks a password against the web sign-in key.
fn password_matches(password: &str) -> bool {
    let Some(account) = super::account() else {
        return false;
    };
    let (Ok(salt), Ok(key)) = (hex::decode(&account.salt), hex::decode(&account.key)) else {
        return false;
    };
    let given = web_account::pbkdf2(password.as_bytes(), &salt, account.iterations);
    crate::direct::same(&hex::encode(given), &hex::encode(key))
}

fn set_account(owner: &Owner, password: &str) -> Result<(), Failure> {
    owner::save(owner).map_err(|e| (500, e))?;
    let fingerprint = owner.fingerprint();
    let account = WebAccount::new(&owner.pseudo, &fingerprint, password, now());
    super::set_account(&account).map_err(|e| (500, e))
}

// --- Routes -----------------------------------------------------------------

/// What a route asks of the page: a reply, and whether to open a session.
pub struct Outcome {
    pub value: Value,
    pub sign_in: bool,
}

fn reply(value: Value) -> Result<Outcome, Failure> {
    Ok(Outcome { value, sign_in: false })
}

#[derive(Deserialize, Default)]
struct Passwords {
    #[serde(default)]
    password: String,
    #[serde(default)]
    account_password: String,
    #[serde(default)]
    current: String,
}

impl Drop for Passwords {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
        self.account_password.zeroize();
        self.current.zeroize();
    }
}

/// First-start routes (`/web/setup/…`): only while the server has no account.
pub fn first_start(path: &str, body: &Value) -> Result<Outcome, Failure> {
    if super::account().is_some() {
        return Err(refused(409, "Ce serveur a déjà un compte : connectez-vous."));
    }
    match path {
        "pseudo" => {
            check_pseudo(body["pseudo"].as_str().unwrap_or_default().trim(), None)?;
            reply(json!({ "free": true }))
        }
        "create" => {
            let name = body["pseudo"].as_str().unwrap_or_default().trim().to_owned();
            check_pseudo(&name, None)?;
            let secrets: Passwords = open(body)?;
            check_password(&secrets.password)?;
            let identity = Identity::generate();
            let _ = NetworkRegistry.reserve(&pseudo::normalize(&name), &identity);
            let owner = Owner::new(&name, &identity, now(), Mode::Standalone);
            set_account(&owner, &secrets.password)?;
            eprintln!("web page: account {name} created on the page (standalone server)");
            Ok(Outcome { value: owner.public(), sign_in: true })
        }
        "restore" => restore(body),
        "code" => reply(new_code()),
        _ => Err(refused(404, "Route inconnue.")),
    }
}

/// Restores the account (and the settings, API keys) of a `.veldra` backup.
fn restore(body: &Value) -> Result<Outcome, Failure> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(body["file"].as_str().unwrap_or_default())
        .map_err(|_| refused(400, "Fichier illisible."))?;
    if raw.is_empty() || raw.len() > MAX_BACKUP {
        return Err(refused(400, "Ce fichier n'est pas une sauvegarde de Veldra Mesh."));
    }
    let secrets: Passwords = open(body)?;
    let contents = backup::open(&raw, &secrets.password).map_err(|e| (400, e.to_string()))?;
    let profile = contents
        .profile
        .as_ref()
        .ok_or_else(|| refused(400, "Cette sauvegarde ne contient pas de compte."))?;
    // The account key is encrypted by the account password, often the same.
    let account_password = if secrets.account_password.is_empty() {
        secrets.password.clone()
    } else {
        secrets.account_password.clone()
    };
    let account_password = Zeroizing::new(account_password);
    let session = profile.unlock(&account_password).map_err(|_| {
        refused(
            401,
            "Mot de passe du compte incorrect : donnez celui du compte, s'il est différent de celui de la sauvegarde.",
        )
    })?;
    let _ = NetworkRegistry.reserve(&pseudo::normalize(&session.pseudo), &session.identity);
    let owner = Owner::new(&session.pseudo, &session.identity, profile.created_at(), Mode::Standalone);
    set_account(&owner, &account_password)?;
    apply_backup(&contents);
    eprintln!("web page: account {} restored from a backup (standalone server)", owner.pseudo);
    let mut value = owner.public();
    value["display"] = json!(contents.display);
    value["interface"] = json!(contents.interface);
    Ok(Outcome { value, sign_in: true })
}

/// Settings (adapted to this server) and keys of a backup.
fn apply_backup(contents: &Contents) {
    if let Some(imported) = contents.settings.clone() {
        let settings = backup::adapt_settings(imported, &Settings::load());
        let body = serde_json::to_vec(&settings).unwrap_or_default();
        if veldra_core::local_api::request("PUT", "/v1/settings", Some(&body)).is_err() {
            let _ = settings.save();
        }
    }
    for (key, value) in &contents.secrets {
        let _ = Keychain.set(key, value);
    }
}

/// Account routes of a signed-in session (`/web/compte/…`).
pub fn account(path: &str, body: &Value) -> Result<Outcome, Failure> {
    match path {
        "code" => reply(new_code()),
        "etat" => reply(json!({
            "mode": owner::mode_name(),
            "account": owner::load().map(|o| o.public()),
            "code_left": code_left(),
        })),
        "pseudo" | "mot-de-passe" | "sauvegarde" | "verifier-pseudo" => {
            let owner = owner::load()
                .filter(|o| o.mode == Mode::Standalone)
                .ok_or_else(|| refused(409, "Le compte de ce serveur se change dans l'application qui y est reliée."))?;
            standalone_change(path, body, owner)
        }
        _ => Err(refused(404, "Route inconnue.")),
    }
}

fn standalone_change(path: &str, body: &Value, mut owner: Owner) -> Result<Outcome, Failure> {
    if path == "verifier-pseudo" {
        let name = body["pseudo"].as_str().unwrap_or_default().trim();
        if pseudo::normalize(name) == pseudo::normalize(&owner.pseudo) {
            return Err(refused(400, "C'est déjà votre pseudo."));
        }
        check_pseudo(name, None)?;
        return reply(json!({ "free": true }));
    }
    let secrets: Passwords = open(body)?;
    if !password_matches(&secrets.current) {
        return Err(refused(401, "Mot de passe actuel incorrect."));
    }
    let identity = owner.identity().ok_or_else(|| refused(500, "Clé du compte illisible."))?;
    match path {
        "pseudo" => {
            let name = body["pseudo"].as_str().unwrap_or_default().trim().to_owned();
            if pseudo::normalize(&name) == pseudo::normalize(&owner.pseudo) {
                return Err(refused(400, "C'est déjà votre pseudo."));
            }
            check_pseudo(&name, None)?;
            let _ = NetworkRegistry.reserve(&pseudo::normalize(&name), &identity);
            owner.pseudo = name;
            set_account(&owner, &secrets.current)?;
            Ok(Outcome { value: owner.public(), sign_in: true })
        }
        "mot-de-passe" => {
            check_password(&secrets.password)?;
            set_account(&owner, &secrets.password)?;
            Ok(Outcome { value: json!({ "done": true }), sign_in: true })
        }
        "sauvegarde" => {
            check_password(&secrets.password)?;
            let profile = ExportedProfile::from_identity(
                &owner.pseudo,
                &identity,
                &secrets.current,
                owner.created_at,
                Default::default(),
            )
            .map_err(|e| (400, e.to_string()))?;
            let mut contents = Contents {
                created_at: now(),
                profile: Some(profile),
                settings: Some(Settings::load()),
                ..Default::default()
            };
            for key in backup::secret_entries() {
                if let Ok(Some(value)) = Keychain.get(&key) {
                    contents.secrets.insert(key, value);
                }
            }
            if let Some(display) = body["display"].as_object() {
                for (k, v) in display {
                    if let Some(v) = v.as_str() {
                        contents.display.insert(k.clone(), v.to_owned());
                    }
                }
            }
            let contents = contents.sanitized();
            let sealed = backup::seal(&contents, &secrets.password, Default::default())
                .map_err(|e| (400, e.to_string()))?;
            reply(json!({
                "name": format!("veldra-{}.veldra", owner.pseudo),
                "data": base64::engine::general_purpose::STANDARD.encode(sealed),
            }))
        }
        _ => Err(refused(404, "Route inconnue.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_codes() {
        // Single use.
        let code = new_code()["code"].as_str().unwrap().to_owned();
        assert_eq!(code.len(), 6);
        assert!(code_left().is_some());
        assert!(take_code(&code));
        assert!(!take_code(&code));
        // Thrown away after too many wrong tries.
        let code = new_code()["code"].as_str().unwrap().to_owned();
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..CODE_TRIES {
            assert!(!take_code(wrong));
        }
        assert!(!take_code(&code));
    }

    #[test]
    fn sealed_passwords_open() {
        let sealed = veldra_core::web_seal::seal(
            &seal_key().public(),
            br#"{"password":"un mot de passe long"}"#,
        );
        let body = json!({ "sealed": sealed });
        let p: Passwords = open(&body).unwrap();
        assert_eq!(p.password, "un mot de passe long");
        assert!(open::<Passwords>(&json!({ "sealed": { "key": "00" } })).is_err());
    }
}
