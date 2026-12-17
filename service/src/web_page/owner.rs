//! Account of the server itself, for the web page.
//!
//! A server set up on its web page, without the application ("standalone"
//! mode), has its own account: an Ed25519 identity kept in
//! `compte-serveur.json` (data folder, readable by the service account only,
//! like its other keys). The web page signs the chat, listing chat and
//! private messages with it, as the application does with its session.
//!
//! When an application links to the server, the user keeps one of the two
//! accounts ("linked" mode): either the application hands over its key
//! (the web page keeps writing under the same name as the application), or
//! the application takes the server's key. The account is then changed only
//! in the application, as before.
//!
//! The forum (#247) is signed the same way: posts, signals (useful, report,
//! "acceptable", appeal, the topic author's tools, public block) and the
//! moderation list, as `app/src-tauri/src/forum.rs` does with its session.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use veldra_core::local_api::{self, ClientError};
use veldra_core::forum::{
    Draft, ModList, Post, Signal, APPEAL, AUTHOR_FOLD, BLOCK, CLOSED, OK, REASONS, REPORT, SLOW,
    SOLVED, USEFUL,
};
use veldra_core::messaging::{is_hex_key, Attachment, ChatMessage, DirectMessage, Presence};
use veldra_core::{fsutil, paths, Identity, NetworkRegistry, PseudoRegistry};

const FILE: &str = "compte-serveur.json";
const NOT_ABLE: &str = "Ce serveur n'a pas la clé du compte : reliez l'application avec un code \
                        (Réglages › Ce serveur › Relier une appli) pour écrire depuis la page web.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// Account created or restored on the web page; changed there.
    #[serde(rename = "autonome")]
    Standalone,
    /// An application is linked: the account is changed in the application.
    #[serde(rename = "relie")]
    Linked,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Owner {
    pub pseudo: String,
    pub public_key: String,
    /// Private key, in hexadecimal.
    secret: String,
    pub created_at: u64,
    pub mode: Mode,
}

impl std::fmt::Debug for Owner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Owner")
            .field("pseudo", &self.pseudo)
            .field("public_key", &self.public_key)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl Owner {
    pub fn new(pseudo: &str, identity: &Identity, created_at: u64, mode: Mode) -> Self {
        Self {
            pseudo: pseudo.to_owned(),
            public_key: identity.public_key_hex(),
            secret: hex::encode(identity.secret_bytes()),
            created_at,
            mode,
        }
    }

    pub fn identity(&self) -> Option<Identity> {
        let bytes: [u8; 32] = hex::decode(&self.secret).ok()?.try_into().ok()?;
        let identity = Identity::from_secret(&bytes);
        (identity.public_key_hex() == self.public_key).then_some(identity)
    }

    pub fn fingerprint(&self) -> String {
        self.identity().map(|i| i.fingerprint()).unwrap_or_default()
    }

    pub fn public(&self) -> Value {
        json!({
            "pseudo": self.pseudo,
            "fingerprint": self.fingerprint(),
            "public_key": self.public_key,
            "mode": self.mode,
            "created_at": self.created_at,
        })
    }

    /// Key and name, for an application that takes this account.
    pub fn export(&self) -> Value {
        json!({ "pseudo": self.pseudo, "secret": self.secret, "created_at": self.created_at })
    }
}

fn path() -> std::path::PathBuf {
    paths::data_dir().join(FILE)
}

pub fn load() -> Option<Owner> {
    let raw = std::fs::read(path()).ok()?;
    serde_json::from_slice::<Owner>(&raw)
        .ok()
        .filter(|o| o.identity().is_some())
}

pub fn save(owner: &Owner) -> Result<(), String> {
    let raw = serde_json::to_vec_pretty(owner).map_err(|e| e.to_string())?;
    fsutil::write_private(&path(), &raw).map_err(|e| format!("Compte du serveur non enregistré : {e}"))
}

pub fn forget() {
    let _ = std::fs::remove_file(path());
}

/// "vide" (no account yet: first start), "autonome" or "relie".
pub fn mode_name() -> &'static str {
    match (super::account(), load()) {
        (None, _) => "vide",
        (Some(_), Some(o)) if o.mode == Mode::Standalone => "autonome",
        _ => "relie",
    }
}

pub fn standalone() -> bool {
    load().is_some_and(|o| o.mode == Mode::Standalone)
}

/// Account received from an application. `given`: the key the application
/// hands over (the user keeps the application's account). Without it, the
/// server keeps its key only if it is the same account.
pub fn linked(account_fingerprint: &str, given: Option<Owner>) -> Result<(), String> {
    if let Some(mut o) = given {
        o.mode = Mode::Linked;
        return save(&o);
    }
    match load() {
        Some(mut o) if o.fingerprint() == account_fingerprint => {
            o.mode = Mode::Linked;
            save(&o)
        }
        Some(o) if o.mode == Mode::Standalone => Err(
            "Ce serveur a son propre compte : reliez l'application avec un code \
             (page web du serveur, Réglages › Ce serveur › Relier une appli)."
                .into(),
        ),
        // Another account than the one the server held: its key is stale.
        Some(_) => {
            forget();
            Ok(())
        }
        None => Ok(()),
    }
}

/// Places the pseudo reservation and, in standalone mode, the presence of
/// the account, now and then (like the application does at each session).
pub fn start_keeper() {
    let _ = std::thread::Builder::new()
        .name("server-account".into())
        .spawn(|| {
            std::thread::sleep(Duration::from_secs(60));
            let mut round: u64 = 0;
            loop {
                if let Some(o) = load() {
                    if let Some(identity) = o.identity() {
                        if round.is_multiple_of(6) {
                            let normalized = veldra_core::pseudo::normalize(&o.pseudo);
                            let _ = NetworkRegistry.reserve(&normalized, &identity);
                        }
                        if o.mode == Mode::Standalone {
                            let _ = heartbeat_with(&o, &identity, None, false);
                        }
                    }
                }
                round += 1;
                std::thread::sleep(Duration::from_secs(600));
            }
        });
}

// --- Calls to this service --------------------------------------------------

fn service(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let raw = body.map(|b| b.to_string().into_bytes());
    match local_api::request_with_timeout(method, path, raw.as_deref(), Duration::from_secs(30)) {
        Ok((_, bytes)) if bytes.is_empty() => Ok(Value::Null),
        Ok((_, bytes)) => serde_json::from_slice(&bytes).map_err(|_| "Réponse inattendue du service.".into()),
        Err(ClientError::Refused(m)) => Err(m),
        Err(e) => Err(e.to_string()),
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn signer() -> Result<(Owner, Identity), String> {
    let owner = load().ok_or(NOT_ABLE)?;
    let identity = owner.identity().ok_or(NOT_ABLE)?;
    Ok((owner, identity))
}

/// Chat room of a language tag ("fr-CA" → "fr"), as in the application.
fn room_of(locale: Option<&str>) -> String {
    locale
        .filter(|l| !l.is_empty() && l.len() <= 16)
        .map(veldra_core::interface::chat_room)
        .unwrap_or_else(|| "en".into())
}

#[derive(Deserialize)]
pub struct NewAttachment {
    name: String,
    mime: String,
    data: String,
}

fn attachment(new: Option<NewAttachment>) -> Result<Option<Attachment>, String> {
    use base64::Engine;
    let Some(new) = new else { return Ok(None) };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(new.data)
        .map_err(|_| "Fichier illisible.".to_owned())?;
    Attachment::new(&new.name, &new.mime, &bytes)
        .map(Some)
        .map_err(|e| e.to_string())
}

fn heartbeat_with(owner: &Owner, identity: &Identity, locale: Option<&str>, online: bool) -> Result<Value, String> {
    let node = service("GET", "/v1/messagerie/noeud", None)?;
    let node = node["node"].as_str().unwrap_or_default().to_owned();
    let room = room_of(locale);
    let presence = Presence::new(identity, &owner.pseudo, &room, &node, now());
    service(
        "POST",
        "/v1/messagerie/presence",
        Some(json!({ "presence": presence, "online": online })),
    )?;
    Ok(json!({ "room": room, "me": presence.user }))
}

// --- Routes of the web page (`/web/me/…`, session required) ----------------

#[derive(Deserialize)]
struct Send {
    #[serde(default)]
    text: String,
    #[serde(default)]
    reply_to: Option<String>,
    #[serde(default)]
    attachment: Option<NewAttachment>,
    #[serde(default)]
    locale: Option<String>,
    #[serde(default)]
    to: Option<String>,
}

fn listing_room_path(id: &str) -> Result<String, String> {
    if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("/v1/catalogue/fiche/{id}/salon"))
    } else {
        Err("Fiche introuvable.".into())
    }
}

/// Routes `/web/me/<rest>`: what the application does with its session.
pub fn route(method: &str, rest: &[&str], query: &str, body: &[u8]) -> Result<Value, (u16, String)> {
    let bad = |m: String| (400, m);
    let parse = || -> Result<Send, (u16, String)> {
        serde_json::from_slice(body).map_err(|_| (400, "Demande invalide.".to_owned()))
    };
    let param = |name: &str| {
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
            .map(|v| v.to_owned())
    };
    match (method, rest) {
        ("GET", []) => Ok(load().map_or(Value::Null, |o| o.public())),
        ("POST", ["presence"]) => {
            #[derive(Deserialize)]
            struct Up {
                #[serde(default)]
                online: bool,
                #[serde(default)]
                locale: Option<String>,
            }
            let up: Up = serde_json::from_slice(body).unwrap_or(Up { online: true, locale: None });
            // No key here (account given by an app without it): nothing to
            // announce, and the background loop of the page stays quiet.
            let Ok((owner, identity)) = signer() else {
                return Ok(json!({ "room": room_of(up.locale.as_deref()), "me": null }));
            };
            heartbeat_with(&owner, &identity, up.locale.as_deref(), up.online).map_err(bad)
        }
        ("GET", ["chat"]) => {
            let room = room_of(param("locale").as_deref());
            let messages = service("GET", &format!("/v1/messagerie/salon/{room}"), None).map_err(bad)?;
            Ok(json!({ "room": room, "messages": messages }))
        }
        ("POST", ["chat"]) => {
            let ask = parse()?;
            let (owner, identity) = signer().map_err(|e| (409, e))?;
            let room = room_of(ask.locale.as_deref());
            let attachment = attachment(ask.attachment).map_err(bad)?;
            let message = ChatMessage::with_attachment(
                &identity,
                &owner.pseudo,
                &room,
                &ask.text,
                ask.reply_to,
                attachment,
                now(),
            )
            .map_err(|e| bad(e.to_string()))?;
            service("POST", "/v1/messagerie/salon", Some(json!({ "message": message }))).map_err(bad)?;
            Ok(json!(message))
        }
        ("GET", ["listing-chat", id]) => {
            let path = listing_room_path(id).map_err(bad)?;
            let mut reply = service("GET", &path, None).map_err(bad)?;
            reply["me"] = json!(load().map(|o| o.public_key).unwrap_or_default());
            Ok(reply)
        }
        ("POST", ["listing-chat", id]) => {
            let ask = parse()?;
            let path = listing_room_path(id).map_err(bad)?;
            let (owner, identity) = signer().map_err(|e| (409, e))?;
            let current = service("GET", &path, None).map_err(bad)?;
            let room = current["room"].as_str().unwrap_or_default().to_owned();
            let message = ChatMessage::new(&identity, &owner.pseudo, &room, &ask.text, ask.reply_to, now())
                .map_err(|e| bad(e.to_string()))?;
            let mut reply = service("POST", &path, Some(json!({ "message": message }))).map_err(bad)?;
            reply["sent"] = json!(message);
            Ok(reply)
        }
        ("GET", ["direct"]) => {
            let after: i64 = param("after").and_then(|v| v.parse().ok()).unwrap_or(0);
            let Ok((_, identity)) = signer() else {
                return Ok(json!({ "me": null, "last": after, "messages": [] }));
            };
            direct_messages(&identity, after).map_err(bad)
        }
        ("POST", ["direct"]) => {
            let ask = parse()?;
            let to = ask.to.unwrap_or_default();
            if !is_hex_key(&to) {
                return Err(bad("Destinataire inconnu.".into()));
            }
            let (owner, identity) = signer().map_err(|e| (409, e))?;
            let attachment = attachment(ask.attachment).map_err(bad)?;
            let message = DirectMessage::with_attachment(
                &identity,
                &owner.pseudo,
                &to,
                &ask.text,
                ask.reply_to,
                attachment,
                now(),
            )
            .map_err(|e| bad(e.to_string()))?;
            let sealed = message.seal().map_err(|e| bad(e.to_string()))?;
            service(
                "POST",
                "/v1/messagerie/prive",
                Some(json!({
                    "from": message.from,
                    "to": message.to,
                    "for_recipient": hex::encode(&sealed.for_recipient),
                    "for_sender": hex::encode(&sealed.for_sender),
                })),
            )
            .map_err(bad)?;
            Ok(json!(message))
        }
        ("DELETE", ["direct"]) => {
            #[derive(Deserialize)]
            struct Rows {
                rows: Vec<i64>,
            }
            let rows: Rows = serde_json::from_slice(body).map_err(|_| bad("Demande invalide.".into()))?;
            let (_, identity) = signer().map_err(|e| (409, e))?;
            let me = identity.public_key_hex();
            service("DELETE", &format!("/v1/messagerie/boite/{me}"), Some(json!({ "rows": rows.rows })))
                .map_err(bad)
        }
        ("POST", ["forum", "post"]) => {
            let draft: Draft = serde_json::from_slice(body).map_err(|_| bad("Demande invalide.".into()))?;
            let (owner, identity) = signer().map_err(|e| (409, e))?;
            let post = Post::new(&identity, &owner.pseudo, draft, now()).map_err(|e| bad(e.to_string()))?;
            service("POST", "/v1/forum/post", Some(json!({ "post": post }))).map_err(bad)
        }
        ("POST", ["forum", "signal"]) => {
            let ask: SignalAsk = serde_json::from_slice(body).map_err(|_| bad("Demande invalide.".into()))?;
            let (_, identity) = signer().map_err(|e| (409, e))?;
            let (kind, reason) = signal_of(&ask, &identity.public_key_hex()).map_err(bad)?;
            let signal = Signal::new(&identity, kind, &ask.target, &reason, ask.on, now())
                .map_err(|e| bad(e.to_string()))?;
            service("POST", "/v1/forum/signal", Some(json!({ "signal": signal }))).map_err(bad)
        }
        ("POST", ["forum", "list"]) => {
            #[derive(Deserialize)]
            struct NewList {
                name: String,
                #[serde(default)]
                about: String,
                #[serde(default)]
                posts: Vec<String>,
                #[serde(default)]
                authors: Vec<String>,
            }
            let ask: NewList = serde_json::from_slice(body).map_err(|_| bad("Demande invalide.".into()))?;
            let (owner, identity) = signer().map_err(|e| (409, e))?;
            let list = ModList::new(&identity, &owner.pseudo, &ask.name, &ask.about, ask.posts, ask.authors, now())
                .map_err(|e| bad(e.to_string()))?;
            service("POST", "/v1/forum/list", Some(json!({ "list": list }))).map_err(bad)
        }
        _ => Err((404, "Route inconnue.".into())),
    }
}

/// A forum signal asked by the web page.
#[derive(Deserialize)]
struct SignalAsk {
    kind: String,
    target: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    on: bool,
}

/// The signal kinds the web page may sign, and the reason to sign, as the
/// application's commands do (`forum_report`, `forum_appeal`, `forum_tool`,
/// `forum_block`): a withdrawal still carries a valid reason; an appeal is
/// one sentence; nobody blocks themselves.
fn signal_of(ask: &SignalAsk, me: &str) -> Result<(&'static str, String), String> {
    let kind = [USEFUL, REPORT, OK, APPEAL, SOLVED, SLOW, CLOSED, AUTHOR_FOLD, BLOCK]
        .into_iter()
        .find(|k| *k == ask.kind)
        .ok_or("Action inconnue.")?;
    let reason = match (kind, ask.on, ask.reason.is_empty()) {
        (REPORT, false, true) => REASONS[0].to_owned(),
        (SLOW, false, true) => "10".to_owned(),
        (AUTHOR_FOLD, false, true) => "offtopic".to_owned(),
        (APPEAL, _, _) => {
            let text: String = ask.reason.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() || text.chars().count() > veldra_core::forum::MAX_APPEAL {
                return Err(format!(
                    "Expliquez en une phrase (au plus {} caractères).",
                    veldra_core::forum::MAX_APPEAL
                ));
            }
            text
        }
        (USEFUL | OK | CLOSED | BLOCK, _, _) => String::new(),
        _ => ask.reason.clone(),
    };
    if kind == BLOCK && (ask.target == me || !is_hex_key(&ask.target)) {
        return Err("Personne inconnue.".into());
    }
    Ok((kind, reason))
}

/// Picks up the mailbox and opens the messages, as the application does
/// (`direct_messages`): messages from a blocked person, arrived after the
/// block, are refused and deleted.
fn direct_messages(identity: &Identity, after: i64) -> Result<Value, String> {
    let me = identity.public_key_hex();
    let key = identity.box_key();
    let raw = service("GET", &format!("/v1/messagerie/boite/{me}?apres={}", after.max(0)), None)?;
    let blocked: std::collections::HashMap<String, i64> = service("GET", "/v1/messagerie/masques", None)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|h| Some((h["user"].as_str()?.to_owned(), h["at"].as_i64().unwrap_or(0))))
        .collect();
    let list = raw.as_array().cloned().unwrap_or_default();
    let last = list.iter().filter_map(|v| v["row"].as_i64()).max().unwrap_or(after);
    let mut refused = Vec::new();
    let opened: Vec<Value> = list
        .iter()
        .filter_map(|v| {
            let row = v["row"].as_i64()?;
            let sealed = hex::decode(v["sealed"].as_str()?).ok()?;
            let message = DirectMessage::open_with(&key, &me, &sealed)?;
            let received = v["received"].as_i64().unwrap_or(0);
            let from_blocked = message.from != me
                && received > 0
                && blocked.get(&message.from).is_some_and(|at| received >= *at);
            if from_blocked {
                refused.push(row);
                return None;
            }
            let mut value = serde_json::to_value(&message).ok()?;
            value["row"] = json!(row);
            Some(value)
        })
        .collect();
    if !refused.is_empty() {
        let _ = service("DELETE", &format!("/v1/messagerie/boite/{me}"), Some(json!({ "rows": refused })));
    }
    Ok(json!({ "me": me, "last": last, "messages": opened }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_keeps_its_key() {
        let identity = Identity::generate();
        let owner = Owner::new("Alice", &identity, 1, Mode::Standalone);
        let raw = serde_json::to_string(&owner).unwrap();
        assert!(raw.contains("\"autonome\""));
        let back: Owner = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.identity().unwrap().public_key_hex(), identity.public_key_hex());
        assert_eq!(back.fingerprint(), identity.fingerprint());
        // The debug output never shows the key.
        assert!(!format!("{back:?}").contains(&back.secret));
        // A key that does not match the public key is refused.
        let mut wrong = back.clone();
        wrong.public_key = Identity::generate().public_key_hex();
        assert!(wrong.identity().is_none());
    }

    #[test]
    fn forum_signals_as_the_app_signs_them() {
        let ask = |kind: &str, target: &str, reason: &str, on: bool| SignalAsk {
            kind: kind.into(),
            target: target.into(),
            reason: reason.into(),
            on,
        };
        let me = "aa".repeat(32);
        let post = "0123456789abcdef0123456789abcdef";
        // Unknown kinds are refused (nothing else is signed with the account).
        assert!(signal_of(&ask("delete", post, "", true), &me).is_err());
        // Withdrawals carry a valid reason.
        assert_eq!(signal_of(&ask(REPORT, post, "", false), &me).unwrap().1, REASONS[0]);
        assert_eq!(signal_of(&ask(SLOW, post, "", false), &me).unwrap().1, "10");
        assert_eq!(signal_of(&ask(AUTHOR_FOLD, post, "", false), &me).unwrap().1, "offtopic");
        // "Useful" and blocks carry no reason, whatever is sent.
        assert_eq!(signal_of(&ask(USEFUL, post, "spam", true), &me).unwrap().1, "");
        // An appeal is one sentence, not too long.
        assert_eq!(signal_of(&ask(APPEAL, post, "  not\n spam ", true), &me).unwrap().1, "not spam");
        assert!(signal_of(&ask(APPEAL, post, " ", true), &me).is_err());
        assert!(signal_of(&ask(APPEAL, post, &"x".repeat(301), true), &me).is_err());
        // Nobody blocks themselves, nor something that is not a key.
        assert!(signal_of(&ask(BLOCK, &me, "", true), &me).is_err());
        assert!(signal_of(&ask(BLOCK, post, "", true), &me).is_err());
        assert!(signal_of(&ask(BLOCK, &"bb".repeat(32), "", true), &me).is_ok());
    }

    #[test]
    fn unknown_forum_route() {
        assert_eq!(route("POST", &["forum", "nope"], "", b"{}").unwrap_err().0, 404);
    }

    #[test]
    fn rooms_follow_the_language() {
        assert_eq!(room_of(Some("fr-CA")), veldra_core::interface::chat_room("fr-CA"));
        assert_eq!(room_of(None), "en");
    }
}
