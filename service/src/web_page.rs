//! Web page of a Docker or NAS server (port 47821, local network only).
//!
//! It is the same interface as the application (app/ui files embedded in
//! the service at build time), plugged into this server's service. One
//! logs in with the application account: nickname and password
//! taken over automatically (see `veldra_core::compte_web`), changed only
//! in the application. The password never goes over the network: the
//! browser proves it knows it by answering a challenge.
//!
//! Turned on or off from the application (Settings › Server), with three
//! accesses (see `relais_reglages::PageWeb`):
//!
//! - "public": HTTPS on all addresses (certificate specific to the
//!   server, created once, fingerprint shown in the application). The
//!   encryption is done by a small TLS relay (`tls`) in front of the internal
//!   HTTP server, which only listens on 127.0.0.1. Shorter sessions,
//!   `Secure` cookie, attempts limited per address and in total.
//! - "reseau": HTTP, local network and Tailscale only (192.168…, 10…,
//!   172.16-31…, 100.64…); any other address is refused.
//! - "tunnel": HTTP on 127.0.0.1 only; the application opens it through
//!   an SSH tunnel (`http://localhost:…` link on the PC).

use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server};

mod media;
pub mod owner;
mod setup;
mod this_server;
mod tls;
use veldra_core::web_account::WebAccount;
use veldra_core::{fsutil, local_api, paths};

mod interface {
    include!(concat!(env!("OUT_DIR"), "/interface.rs"));

    /// Content of an interface file (`js/app.js`…).
    pub fn file(name: &str) -> Option<&'static [u8]> {
        FILES
            .iter()
            .find(|(n, _, _)| *n == name)
            .map(|(_, at, len)| &BLOB[*at..*at + *len])
    }
}

pub const DEFAULT_PORT: u16 = 47_821;
const ACCOUNT_FILE: &str = "compte-web.json";
const COOKIE: &str = "veldra_web";
/// Session: 12 hours, or 30 days with "Stay signed in". Public
/// page: 2 hours, or 7 days.
const SESSION: Duration = Duration::from_secs(12 * 3600);
const SESSION_LONG: Duration = Duration::from_secs(30 * 24 * 3600);
const SESSION_PUBLIC: Duration = Duration::from_secs(2 * 3600);
const SESSION_PUBLIC_LONG: Duration = Duration::from_secs(7 * 24 * 3600);
/// Public page: beyond this many failures in total (all addresses) in
/// 10 minutes, no more attempts are accepted until the pause ends.
const MAX_FAILS_ALL: u32 = 30;
const CHALLENGE_LIFE: Duration = Duration::from_secs(120);
/// Failures allowed per address before a 10-minute pause.
const MAX_FAILS: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(600);
const MAX_BODY: u64 = 8 * 1024 * 1024;
/// Service routes that the web page never opens: files of the PC that
/// serves the page (VPN tunnels), creator key, countersignature.
const DENIED: &[&str] = &[
    "/v1/vpn/wireguard",
    "/v1/maj/createur",
    "/v1/maj/contresigner",
];

/// Port given by `VELDRA_PAGE_WEB` (number, or 1 for 47821, 0 to
/// turn it off), initial setting of a Docker container.
fn env_port() -> Option<u16> {
    let raw = std::env::var("VELDRA_PAGE_WEB").ok()?;
    match raw.trim() {
        "" | "0" | "non" | "no" | "false" => None,
        "1" | "oui" | "yes" | "true" => Some(DEFAULT_PORT),
        p => p.parse().ok().filter(|p| *p >= 1024),
    }
}

/// Access to the web page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Public,
    Network,
    Tunnel,
}

impl Access {
    pub fn name(self) -> &'static str {
        match self {
            Access::Public => "public",
            Access::Network => "reseau",
            Access::Tunnel => "tunnel",
        }
    }
}

/// Port of the web page, if it is on. The setting chosen in
/// the application takes precedence over the environment. Only on a relay.
pub fn port() -> Option<u16> {
    mode().map(|(port, _)| port)
}

/// Chosen access (nothing if the page is off).
pub fn access() -> Option<&'static str> {
    mode().map(|(_, a)| a.name())
}

/// Port and access, from the application setting, otherwise from
/// the environment (Docker container: local network, as before).
pub fn mode() -> Option<(u16, Access)> {
    let port = env_port().unwrap_or(DEFAULT_PORT);
    match veldra_core::settings::Settings::load().page_web {
        Some(p) if !p.active => None,
        Some(p) => Some((
            port,
            match p.access.as_str() {
                "tunnel" => Access::Tunnel,
                "reseau" => Access::Network,
                _ => Access::Public,
            },
        )),
        None => env_port().map(|port| (port, Access::Network)),
    }
}

/// Access of the running page (fixed at service startup).
fn running() -> &'static OnceLock<Access> {
    static A: OnceLock<Access> = OnceLock::new();
    &A
}

fn public() -> bool {
    running().get() == Some(&Access::Public)
}

/// Setting requested by the application; returns the port and access that
/// follow from it (the service then restarts to take them).
pub fn configure(
    page: veldra_core::relay_settings::PageWeb,
) -> std::io::Result<Option<(u16, Access)>> {
    let mut settings = veldra_core::settings::Settings::load();
    settings.page_web = Some(page.sanitized());
    settings.save()?;
    Ok(mode())
}

/// SHA-256 fingerprint of the HTTPS certificate (public access), so that
/// the user recognizes their server in the browser warning.
pub fn certificate_fingerprint() -> Option<String> {
    tls::fingerprint()
}

// --- Account -----------------------------------------------------------------

fn account_path() -> std::path::PathBuf {
    paths::data_dir().join(ACCOUNT_FILE)
}

pub fn account() -> Option<WebAccount> {
    let raw = std::fs::read(account_path()).ok()?;
    serde_json::from_slice::<WebAccount>(&raw)
        .ok()
        .filter(WebAccount::valid)
}

/// Account sent by the application. Another password or another
/// nickname closes the open sessions.
pub fn set_account(account: &WebAccount) -> Result<(), String> {
    if !account.valid() {
        return Err("Compte de la page web invalide.".into());
    }
    if self::account().as_ref() == Some(account) {
        return Ok(());
    }
    let raw = serde_json::to_vec(account).map_err(|e| e.to_string())?;
    fsutil::write_private(&account_path(), &raw)
        .map_err(|e| format!("Compte de la page web non enregistré : {e}"))?;
    sessions().lock().unwrap_or_else(|e| e.into_inner()).clear();
    eprintln!(
        "page web : compte de {} reçu de l'application",
        account.pseudo
    );
    Ok(())
}

/// Account sent by an application (direct connection or SSH relay): the
/// web sign-in account, and possibly the account key the application hands
/// over (`owner`, the user keeps the application's account when linking).
pub fn account_from_app(raw: &[u8]) -> Result<(), String> {
    #[derive(serde::Deserialize)]
    struct Given {
        pseudo: String,
        secret: String,
        #[serde(default)]
        created_at: u64,
    }
    #[derive(serde::Deserialize)]
    struct FromApp {
        #[serde(flatten)]
        account: WebAccount,
        #[serde(default)]
        owner: Option<Given>,
        /// Public sharing key of the application's PC (see `owner_keys`).
        #[serde(default)]
        share_key: Option<String>,
    }
    let sent: FromApp = serde_json::from_slice(raw).map_err(|_| "Compte illisible.".to_owned())?;
    let given = match sent.owner {
        Some(g) => {
            let bytes: [u8; 32] = hex::decode(&g.secret)
                .ok()
                .and_then(|b| b.try_into().ok())
                .ok_or("Clé du compte illisible.")?;
            let identity = veldra_core::Identity::from_secret(&bytes);
            if identity.fingerprint() != sent.account.fingerprint {
                return Err("La clé ne correspond pas au compte.".into());
            }
            Some(owner::Owner::new(&g.pseudo, &identity, g.created_at, owner::Mode::Linked))
        }
        None => None,
    };
    owner::linked(&sent.account.fingerprint, given)?;
    set_account(&sent.account)?;
    if let Some(key) = &sent.share_key {
        crate::owner_keys::add(key);
    }
    Ok(())
}

// --- Sessions, challenges, failures ----------------------------------------

fn sessions() -> &'static Mutex<HashMap<String, Instant>> {
    static S: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

fn challenges() -> &'static Mutex<HashMap<String, Instant>> {
    static C: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    C.get_or_init(Mutex::default)
}

fn fails() -> &'static Mutex<HashMap<IpAddr, (u32, Instant)>> {
    static F: OnceLock<Mutex<HashMap<IpAddr, (u32, Instant)>>> = OnceLock::new();
    F.get_or_init(Mutex::default)
}

fn random_hex() -> String {
    use rand_core::{OsRng, RngCore};
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

fn new_challenge() -> String {
    let c = random_hex();
    let mut all = challenges().lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    all.retain(|_, at| now.duration_since(*at) < CHALLENGE_LIFE);
    if all.len() > 200 {
        all.clear();
    }
    all.insert(c.clone(), now);
    c
}

/// A challenge is used only once.
fn take_challenge(c: &str) -> bool {
    challenges()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(c)
        .is_some_and(|at| at.elapsed() < CHALLENGE_LIFE)
}

fn locked_out(ip: IpAddr) -> bool {
    let mut all = fails().lock().unwrap_or_else(|e| e.into_inner());
    if public() {
        let now = Instant::now();
        let recent: u32 = all
            .values()
            .filter(|(_, at)| now.duration_since(*at) < LOCKOUT)
            .map(|(n, _)| *n)
            .sum();
        if recent >= MAX_FAILS_ALL {
            return true;
        }
    }
    match all.get(&ip) {
        Some((n, at)) if at.elapsed() >= LOCKOUT => {
            let _ = n;
            all.remove(&ip);
            false
        }
        Some((n, _)) => *n >= MAX_FAILS,
        None => false,
    }
}

fn record_fail(ip: IpAddr) {
    let mut all = fails().lock().unwrap_or_else(|e| e.into_inner());
    if all.len() > 10_000 {
        all.retain(|_, (_, at)| at.elapsed() < LOCKOUT);
    }
    let entry = all.entry(ip).or_insert((0, Instant::now()));
    entry.0 += 1;
    entry.1 = Instant::now();
}

/// Key of a session's Shop plugin files (`/web/plugin/<key>/…`): their
/// sandboxed iframe sends no cookie, so the address carries this key instead.
/// Derived from the session, it ends with it and never shows the cookie.
fn plugin_key(session: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(format!("veldra-plugin:{session}"))[..16])
}

/// Is `key` the plugin key of a live session?
fn plugin_key_ok(key: &str) -> bool {
    if key.len() != 32 {
        return false;
    }
    let mut all = sessions().lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    all.retain(|_, until| *until > now);
    all.keys().any(|id| veldra_core::local_api::constant_time_eq(&plugin_key(id), key))
}

fn session_of(request: &Request) -> Option<String> {
    let cookies = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Cookie"))?
        .value
        .as_str()
        .to_owned();
    let id = cookies
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_owned())?;
    let mut all = sessions().lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    all.retain(|_, until| *until > now);
    all.contains_key(&id).then_some(id)
}

// --- Server ------------------------------------------------------------------

/// Starts the web page, if it is requested (relay only).
pub fn start() {
    let Some((port, access)) = mode() else { return };
    let _ = running().set(access);
    // Public access: the HTTP server only listens on 127.0.0.1 (port
    // chosen by the system), behind the TLS relay.
    let inner = match access {
        Access::Public | Access::Tunnel => SocketAddr::new(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            if access == Access::Tunnel { port } else { 0 },
        ),
        Access::Network => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
    };
    let server = match Server::http(inner) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("web page: port {port} unavailable: {e}");
            return;
        }
    };
    if access == Access::Public {
        let Some(inner) = server.server_addr().to_ip() else {
            return;
        };
        if let Err(e) = tls::start(port, inner) {
            eprintln!("web page: HTTPS impossible on port {port}: {e}");
            return;
        }
    }
    eprintln!(
        "page web : {}{}",
        match access {
            Access::Public => format!(
                "https://<adresse du serveur>:{port} (publique, certificat {})",
                tls::fingerprint().unwrap_or_default()
            ),
            Access::Tunnel => format!("127.0.0.1:{port}, ouverte par l'application (tunnel SSH)"),
            Access::Network =>
                format!("http://<adresse locale du serveur>:{port} (réseau local seulement)"),
        },
        if interface::FILES.is_empty() {
            " — interface absente de cette compilation"
        } else {
            ""
        }
    );
    let server = std::sync::Arc::new(server);
    for i in 0..4 {
        let server = server.clone();
        let _ = std::thread::Builder::new()
            .name(format!("page-web-{i}"))
            .spawn(move || {
                for request in server.incoming_requests() {
                    handle(request);
                }
            });
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn send(request: Request, status: u16, kind: &str, body: Vec<u8>, extra: Vec<Header>) {
    let mut resp = Response::from_data(body)
        .with_status_code(status)
        .with_header(header("Content-Type", kind))
        .with_header(header("X-Frame-Options", "DENY"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Referrer-Policy", "no-referrer"))
        .with_header(header("Cache-Control", "no-store"));
    for h in extra {
        resp = resp.with_header(h);
    }
    let _ = request.respond(resp);
}

fn send_json(request: Request, status: u16, value: &Value, extra: Vec<Header>) {
    send(
        request,
        status,
        "application/json",
        value.to_string().into_bytes(),
        extra,
    );
}

/// True if the request says its body is JSON.
fn is_json(request: &Request) -> bool {
    request.headers().iter().any(|h| {
        h.field.equiv("Content-Type")
            && h.value
                .as_str()
                .split(';')
                .next()
                .is_some_and(|t| t.trim().eq_ignore_ascii_case("application/json"))
    })
}

/// `SERVICE_BUSY` in `app/ui/js/api.js`, which recognizes it.
const CATALOGUE_BUSY: &str = "Le catalogue est très occupé…";

fn error(request: Request, status: u16, message: &str) {
    send_json(request, status, &json!({ "error": message }), Vec::new());
}

fn handle(mut request: Request) {
    let from = request.remote_addr().copied();
    let ip = match from {
        // Public access: the connection comes from the TLS relay, which noted
        // the browser's real address.
        Some(a) if public() => match tls::client_of(a) {
            Some(ip) => ip,
            None => return error(request, 403, "Passez par https://."),
        },
        Some(a) => a.ip(),
        None => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    };
    if !public() && !crate::direct::local_address(ip) {
        return error(request, 403, "Page web réservée au réseau local.");
    }
    let url = request.url().to_owned();
    let path = url.split('?').next().unwrap_or("/").to_owned();
    let method = request.method().clone();
    if path.starts_with("/web/") {
        return web_route(request, &method, &path, ip);
    }
    if path.starts_with("/v1/") {
        if session_of(&request).is_none() {
            return error(request, 401, "Session expirée : reconnectez-vous.");
        }
        if DENIED.iter().any(|d| path.starts_with(d)) {
            return error(request, 403, "Pas disponible sur la page web du serveur.");
        }
        let mut body = Vec::new();
        let _ = request.as_reader().take(MAX_BODY).read_to_end(&mut body);
        // A search waits for the peers; sending to a TV wakes it first.
        let timeout = Duration::from_secs(if path.contains("/recherche") || path.starts_with("/v1/tele/envoyer") {
            120
        } else {
            30
        });
        return match local_api::request_with_timeout(
            method.as_str(),
            &url,
            (!body.is_empty()).then_some(body.as_slice()),
            timeout,
        ) {
            Ok((kind, raw)) => {
                let kind = if kind.is_empty() {
                    "application/json".to_owned()
                } else {
                    kind
                };
                send(request, 200, &kind, raw, Vec::new());
            }
            // Read cut by the service, queue still full or no answer in time:
            // the page waits and asks again, as the app does.
            Err(local_api::ClientError::Refused(m)) if m.contains("très occupé") => {
                error(request, 503, CATALOGUE_BUSY)
            }
            Err(local_api::ClientError::Refused(m)) => error(request, 400, &m),
            Err(local_api::ClientError::Busy) => error(request, 503, CATALOGUE_BUSY),
            Err(_) => error(request, 503, "Le service Veldra redémarre…"),
        };
    }
    static_file(request, &path);
}

/// Opens a session for this browser; returns its cookie.
fn open_session(long: bool) -> Header {
    let life = match (public(), long) {
        (true, true) => SESSION_PUBLIC_LONG,
        (true, false) => SESSION_PUBLIC,
        (false, true) => SESSION_LONG,
        (false, false) => SESSION,
    };
    let id = random_hex();
    sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.clone(), Instant::now() + life);
    let cookie = format!(
        "{COOKIE}={id}; Path=/; HttpOnly; SameSite=Strict{}{}",
        if public() { "; Secure" } else { "" },
        if long {
            format!("; Max-Age={}", life.as_secs())
        } else {
            String::new()
        }
    );
    header("Set-Cookie", &cookie)
}

fn read_body(request: &mut Request, limit: u64) -> Vec<u8> {
    let mut body = Vec::new();
    let _ = request.as_reader().take(limit).read_to_end(&mut body);
    body
}

/// What the page needs before signing in: account, mode, versions.
fn page_state(session: Option<&str>) -> Value {
    let acc = account();
    let connected = session.is_some();
    json!({
        "plugins": session.map(plugin_key),
        "compte": acc.as_ref().map(WebAccount::public),
        "connecte": connected,
        "nom": server_name(),
        "acces": running().get().map(|a| a.name()),
        "mode": owner::mode_name(),
        "signe": owner::load().is_some(),
        "cle": setup::seal_key().public_hex(),
        "type": this_server::install_kind(),
        "version": veldra_core::release::VERSION,
        "server_version": veldra_core::release::SERVER_VERSION,
        "build": veldra_core::release::current_build(),
        "commit": veldra_core::release::COMMIT,
        "platform": veldra_core::release::platform(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "direct": crate::direct::listen::port().is_some(),
    })
}

fn web_route(mut request: Request, method: &Method, path: &str, ip: IpAddr) {
    let session = session_of(&request);
    let connected = session.is_some();
    let rest = path.trim_start_matches("/web/");
    let (head, tail) = rest.split_once('/').unwrap_or((rest, ""));
    match (method, head) {
        (Method::Get, "etat") => send_json(request, 200, &page_state(session.as_deref()), Vec::new()),
        (Method::Get, "defi") => {
            let Some(acc) = account() else {
                return error(
                    request,
                    409,
                    "Ce serveur n'a pas encore de compte : créez-le sur cette page.",
                );
            };
            send_json(
                request,
                200,
                &json!({ "salt": acc.salt, "iterations": acc.iterations, "challenge": new_challenge() }),
                Vec::new(),
            );
        }
        (Method::Post, "connexion") => {
            if locked_out(ip) {
                return error(request, 429, "Trop d'essais : réessayez dans 10 minutes.");
            }
            let body = read_body(&mut request, 4096);
            let value: Value = serde_json::from_slice(&body).unwrap_or_default();
            let challenge = value["challenge"].as_str().unwrap_or_default();
            let proof = value["proof"].as_str().unwrap_or_default();
            let pseudo = value["pseudo"].as_str().unwrap_or_default();
            let Some(acc) = account() else {
                return error(request, 409, "Ce serveur n'a pas encore de compte.");
            };
            let same_pseudo = pseudo.to_lowercase() == acc.pseudo.to_lowercase();
            if !take_challenge(challenge) || !same_pseudo || !acc.check(challenge, proof) {
                record_fail(ip);
                return error(request, 401, "Pseudo ou mot de passe incorrect.");
            }
            fails()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&ip);
            let cookie = open_session(value["remember"].as_bool() == Some(true));
            send_json(
                request,
                200,
                &json!({ "pseudo": acc.pseudo, "fingerprint": acc.fingerprint }),
                vec![cookie],
            );
        }
        (Method::Post, "deconnexion") => {
            if let Some(id) = session_of(&request) {
                sessions()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
            }
            let cookie = format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0");
            send_json(
                request,
                200,
                &json!({ "done": true }),
                vec![header("Set-Cookie", &cookie)],
            );
        }
        // First start and linking hand out the server: only from the local
        // network, under a local name (no DNS rebinding through a web page
        // of another site).
        (Method::Post, "setup" | "relier") if !local_caller(&request, ip) => error(
            request,
            403,
            "Premier démarrage et liaison : seulement depuis le réseau local, par l'adresse du serveur.",
        ),
        // First start: no account yet (each route checks it).
        (Method::Post, "setup") => {
            if locked_out(ip) {
                return error(request, 429, "Trop d'essais : réessayez dans 10 minutes.");
            }
            let limit = if tail == "restore" { (setup::MAX_BACKUP as u64) * 2 } else { 64 * 1024 };
            let body: Value = serde_json::from_slice(&read_body(&mut request, limit)).unwrap_or_default();
            match setup::first_start(tail, &body) {
                Ok(out) => {
                    let extra = if out.sign_in { vec![open_session(false)] } else { Vec::new() };
                    send_json(request, 200, &out.value, extra);
                }
                Err((code, message)) => {
                    if code == 401 {
                        record_fail(ip);
                    }
                    error(request, code, &message)
                }
            }
        }
        // An application's PC links itself with the code shown on the page.
        (Method::Post, "relier") => {
            if locked_out(ip) {
                return error(request, 429, "Trop d'essais : réessayez dans 10 minutes.");
            }
            let body: Value = serde_json::from_slice(&read_body(&mut request, 4096)).unwrap_or_default();
            match setup::link(&body) {
                Ok(value) => send_json(request, 200, &value, Vec::new()),
                Err((code, message)) => {
                    if code == 401 {
                        record_fail(ip);
                    }
                    error(request, code, &message)
                }
            }
        }
        // Shop plugin files: their sandboxed iframe sends no cookie, the
        // address carries the session's plugin key (media.rs).
        (Method::Get, "plugin") => match tail.split_once('/') {
            Some((key, file)) if plugin_key_ok(key) => media::plugin(request, key, file),
            _ => error(request, 404, "Introuvable."),
        },
        _ if !connected => error(request, 401, "Session expirée : reconnectez-vous."),
        (Method::Post, "compte") => {
            if locked_out(ip) {
                return error(request, 429, "Trop d'essais : réessayez dans 10 minutes.");
            }
            let body: Value = serde_json::from_slice(&read_body(&mut request, 64 * 1024)).unwrap_or_default();
            match setup::account(tail, &body) {
                Ok(out) => {
                    let extra = if out.sign_in { vec![open_session(false)] } else { Vec::new() };
                    send_json(request, 200, &out.value, extra);
                }
                Err((code, message)) => {
                    if code == 401 {
                        record_fail(ip);
                    }
                    error(request, code, &message)
                }
            }
        }
        // The built-in viewer and the shop's backgrounds (the app's own schemes).
        (Method::Get, "media" | "boutique") => media::respond(request, rest),
        // What the page signs with the account (chat, messages, forum) is
        // sent as JSON only: a form posted from another page of the same
        // site cannot set that type without a CORS preflight, which this
        // server never grants.
        (m, "me") if *m != Method::Get && !is_json(&request) => {
            error(request, 415, "Demande invalide.")
        }
        (_, "me") => {
            let url = request.url().to_owned();
            let query = url.split_once('?').map_or("", |(_, q)| q).to_owned();
            let body = read_body(&mut request, MAX_BODY);
            let parts: Vec<&str> = tail.split('/').filter(|p| !p.is_empty()).collect();
            match owner::route(method.as_str(), &parts, &query, &body) {
                Ok(value) => send_json(request, 200, &value, Vec::new()),
                Err((code, message)) => error(request, code, &message),
            }
        }
        (_, "server") => {
            let url = request.url().to_owned();
            let query = url.split_once('?').map_or("", |(_, q)| q).to_owned();
            let body = read_body(&mut request, MAX_BODY);
            let parts: Vec<&str> = tail.split('/').filter(|p| !p.is_empty()).collect();
            match this_server::route(method, &parts, &query, &body) {
                Ok((value, restart)) => {
                    send_json(request, 200, &value, Vec::new());
                    if restart {
                        crate::update::restart_in_place();
                    }
                }
                Err((code, message)) => error(request, code, &message),
            }
        }
        _ => error(request, 404, "Route inconnue."),
    }
}

/// A caller on the local network that names the server by a local address
/// or name. A page of another site that points its own name at this server
/// (DNS rebinding) sends that name as `Host` and is refused.
fn local_caller(request: &Request, ip: IpAddr) -> bool {
    let host = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Host"))
        .map(|h| h.value.as_str().to_ascii_lowercase())
        .unwrap_or_default();
    crate::direct::local_address(ip) && local_host(&host)
}

/// `Host` value naming this server locally: an address, `localhost`, a name
/// without a dot, a local suffix, or the server's own name.
fn local_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    };
    if name.is_empty() {
        return false;
    }
    name.parse::<IpAddr>().is_ok()
        || name == "localhost"
        || !name.contains('.')
        || [".local", ".lan", ".home", ".internal", ".home.arpa", ".localhost", ".ts.net"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        || name.eq_ignore_ascii_case(&server_name())
}

/// Background work of the page on a relay: the server account's network
/// presence and the server's own alerts.
pub fn start_background() {
    owner::start_keeper();
    this_server::start_alerts();
}

/// Name of the server shown on the page (variable `VELDRA_NOM`, otherwise name of
/// the machine).
pub(crate) fn server_name() -> String {
    std::env::var("VELDRA_NOM")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|n| n.trim().chars().take(40).collect::<String>())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Veldra Mesh".into())
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        Some("json") => "application/json",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

const FAVICONS: &str = "    <link rel=\"icon\" href=\"/favicon.ico\" sizes=\"any\">\n    \
    <link rel=\"icon\" type=\"image/png\" sizes=\"32x32\" href=\"/icons/32x32.png\">\n    \
    <link rel=\"apple-touch-icon\" href=\"/icons/apple-touch-icon.png\">\n</head>";

fn static_file(request: Request, path: &str) {
    let rel = path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    let Some(data) = interface::file(rel) else {
        return error(request, 404, "Fichier introuvable.");
    };
    if rel == "index.html" {
        // Marks the page: the interface then goes through this server.
        let html = String::from_utf8_lossy(data)
            .replacen("<html", "<html data-web=\"1\"", 1)
            // The app's icon in the browser tab (embedded by build.rs).
            .replacen("</head>", FAVICONS, 1);
        return send(
            request,
            200,
            content_type(rel),
            html.into_bytes(),
            Vec::new(),
        );
    }
    send(request, 200, content_type(rel), data.to_vec(), Vec::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_only_once() {
        let c = new_challenge();
        assert!(take_challenge(&c));
        assert!(!take_challenge(&c));
        assert!(!take_challenge("inconnu"));
    }

    #[test]
    fn lockout_after_five_failures() {
        let ip: IpAddr = "192.168.1.77".parse().unwrap();
        for _ in 0..MAX_FAILS {
            assert!(!locked_out(ip));
            record_fail(ip);
        }
        assert!(locked_out(ip));
    }

    #[test]
    fn embedded_interface() {
        assert!(interface::file("index.html").is_some_and(|f| f.starts_with(b"<!")));
        assert!(interface::file("js/app.js").is_some());
        assert!(interface::file("favicon.ico").is_some());
        assert!(interface::file("icons/apple-touch-icon.png").is_some_and(|f| f.starts_with(b"\x89PNG")));
        assert_eq!(content_type("favicon.ico"), "image/x-icon");
        assert!(!interface::FILES
            .iter()
            .any(|(n, _, _)| n.starts_with("vendor/")));
    }

    /// Every stylesheet keeps its blocks: a lost brace silently drops or
    /// applies a whole `@media`/`@keyframes` block (the right panel vanished
    /// in 0.3.x after the comment translation stripped them).
    #[test]
    fn stylesheets_keep_their_blocks() {
        let mut checked = 0;
        for (name, _, _) in interface::FILES
            .iter()
            .filter(|(n, _, _)| n.ends_with(".css"))
        {
            let css = String::from_utf8_lossy(interface::file(name).unwrap()).into_owned();
            let mut code = String::new();
            let mut rest = css.as_str();
            while let Some(start) = rest.find("/*") {
                code.push_str(&rest[..start]);
                rest = rest[start + 2..].split_once("*/").map_or("", |(_, r)| r);
            }
            code.push_str(rest);
            let mut depth = 0i32;
            for c in code.chars() {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                assert!(depth >= 0, "{name}: unexpected '}}'");
            }
            assert_eq!(depth, 0, "{name}: unclosed '{{'");
            for at in ["@media", "@keyframes", "@supports"] {
                for (i, _) in code.match_indices(at) {
                    // The block of an at-rule holds rules or keyframes,
                    // never bare declarations.
                    let prelude = &code[i..];
                    let brace = prelude.find('{').unwrap_or(prelude.len());
                    let mut depth = 0;
                    let mut nested = false;
                    for c in prelude[brace..].chars() {
                        match c {
                            '{' => {
                                depth += 1;
                                nested |= depth > 1;
                            }
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    assert!(
                        nested,
                        "{name}: {at} without its block: {}",
                        prelude.lines().next().unwrap_or("")
                    );
                }
            }
            checked += 1;
        }
        assert!(checked > 10, "stylesheets not embedded");
    }

    #[test]
    fn plugin_keys() {
        let key = plugin_key("abc");
        assert_eq!(key.len(), 32);
        assert_ne!(key, plugin_key("abd"));
        assert!(!plugin_key_ok(&key));
        assert!(!plugin_key_ok("short"));
    }

    #[test]
    fn local_names_only() {
        for host in ["192.168.1.30:47821", "[fd00::1]:47821", "localhost:47821", "nas", "nas.local:47821", "box.home.arpa"] {
            assert!(local_host(host), "{host}");
        }
        for host in ["", "evil.example.com", "evil.example.com:47821", "192.168.1.30.evil.com"] {
            assert!(!local_host(host), "{host}");
        }
    }

    #[test]
    fn file_types() {
        assert_eq!(content_type("js/app.js"), "text/javascript; charset=utf-8");
        assert_eq!(content_type("index.html"), "text/html; charset=utf-8");
    }
}
