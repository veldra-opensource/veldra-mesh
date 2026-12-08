//! Routes `/v1/serveur` de l'API locale (Réglages › Serveur).
//!
//! - `GET /v1/serveur` : connexions enregistrées (sans secret), celle qu'on
//!   pilote (`active`) et la tâche en cours.
//! - `PUT /v1/serveur` : ajoute (sans `id`) ou modifie une connexion
//!   `{id?, name, type, host, port, username, auth, password?, key?, passphrase?, token?}`.
//!   `type` vaut `linux` (SSH), `docker` ou `nas` (conteneur : `token` au lieu de SSH).
//!   N'établit aucune connexion.
//! - `DELETE /v1/serveur/connexions/{id}` : supprime la connexion et ses secrets (le relais reste).
//! - `POST /v1/serveur/connecter` : `{id}` la pilote désormais, puis teste la connexion.
//! - `POST /v1/serveur/deconnecter` : ne pilote plus aucune connexion.
//! - `POST /v1/serveur/tester` : teste la connexion pilotée (système et empreinte).
//! - `POST /v1/serveur/confiance` : accepte la nouvelle clé du serveur.
//! - `POST /v1/serveur/installer` : installe ou met à jour le relais (tâche).
//! - `POST /v1/serveur/desinstaller` : `{donnees}` (tâche).
//! - `GET /v1/serveur/tache` : avancement de la tâche.
//! - `GET /v1/serveur/etat` : état du relais.
//! - `PUT /v1/serveur/config` : réglages du relais, puis relance.
//! - `GET /v1/serveur/journal` : fin du journal du relais.
//! - `POST /v1/serveur/action` : `{action}` demarrer, arreter, redemarrer.
//! - `POST /v1/serveur/torznab` : `{action}` etat, cle, lan-oui, lan-non (Torznab du relais).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;
use tiny_http::{Method, Request};

use super::{distant, Auth, Config, Kind, NewSecrets, Type};
use crate::api::{body, Reply};
use crate::peers::PeerList;
use crate::relais::RelayConfig;
use crate::update::Updater;

#[derive(Deserialize)]
struct Save {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "type")]
    kind_choice: Type,
    host: String,
    #[serde(default = "ssh_port")]
    port: u16,
    #[serde(default)]
    username: String,
    #[serde(default = "password_auth")]
    auth: Auth,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    passphrase: Option<String>,
}

fn ssh_port() -> u16 {
    22
}

fn password_auth() -> Auth {
    Auth::Password
}

#[derive(Deserialize)]
struct Uninstall {
    #[serde(default)]
    donnees: bool,
}

#[derive(Deserialize)]
struct Choose {
    id: String,
}

#[derive(Deserialize)]
struct Action {
    action: String,
}

pub struct Context<'a> {
    pub rt: &'a tokio::runtime::Handle,
    pub updater: &'a Arc<Updater>,
    pub peers: &'a PeerList,
}

pub fn route(cx: &Context<'_>, request: &mut Request, path: &[&str]) -> Reply {
    let bad = |e: String| (400, e);
    let remote = |e: String| (502, e);
    match (request.method().clone(), path) {
        (Method::Get, [""]) => Ok(list_json()),
        (Method::Put, [""]) => {
            let save: Save = body(request)?;
            if save.port == 0 {
                return Err((400, "Port SSH invalide.".into()));
            }
            let too_long = [&save.password, &save.key, &save.passphrase, &save.token]
                .iter()
                .any(|s| s.as_ref().is_some_and(|s| s.len() > 16 * 1024));
            if too_long {
                return Err((400, "Secret trop long.".into()));
            }
            let kind = save.kind_choice.kind();
            let direct = kind == Kind::Direct;
            let host = super::clean_host(&save.host).map_err(bad)?;
            let config = Config {
                id: save.id.unwrap_or_default(),
                name: super::clean_name(&save.name, &host),
                kind_choice: save.kind_choice,
                kind,
                host,
                port: save.port,
                username: if direct {
                    String::new()
                } else {
                    super::clean_username(&save.username).map_err(bad)?
                },
                auth: save.auth,
                fingerprint: String::new(),
                installed: direct,
                last_ok: None,
            };
            let secrets = if direct {
                // Pas de secret SSH pour un conteneur, seulement le jeton.
                NewSecrets {
                    token: save.token.map(|t| t.trim().to_owned()),
                    password: None,
                    key: None,
                    passphrase: None,
                }
            } else {
                NewSecrets {
                    token: None,
                    password: save.password,
                    key: save
                        .key
                        .map(|k| k.trim().to_owned() + "\n")
                        .filter(|k| k.len() > 1),
                    passphrase: save.passphrase,
                }
            };
            super::save(config, secrets).map_err(bad)?;
            Ok(list_json())
        }
        (Method::Delete, ["connexions", id]) => {
            super::delete(id).map_err(bad)?;
            Ok(list_json())
        }
        (Method::Post, ["connecter"]) => {
            let ask: Choose = body(request)?;
            super::set_active(Some(&ask.id)).map_err(bad)?;
            let test = distant::test().map_err(remote)?;
            super::mark_ok(&ask.id);
            Ok(test)
        }
        (Method::Post, ["deconnecter"]) => {
            super::set_active(None).map_err(bad)?;
            Ok(list_json())
        }
        (Method::Post, ["tester"]) => distant::test().map_err(remote),
        (Method::Post, ["confiance"]) => {
            let mut config = super::load().ok_or((404, "Aucun serveur.".to_owned()))?;
            config.fingerprint.clear();
            super::store(&config).map_err(bad)?;
            distant::test().map_err(remote)
        }
        (Method::Post, ["installer"]) => {
            distant::install(cx.rt.clone(), cx.updater.clone(), cx.peers.clone()).map_err(bad)?;
            Ok(job_json())
        }
        (Method::Post, ["desinstaller"]) => {
            let ask: Uninstall = body(request)?;
            distant::uninstall(ask.donnees).map_err(bad)?;
            Ok(job_json())
        }
        (Method::Get, ["tache"]) => Ok(job_json()),
        (Method::Get, ["etat"]) => distant::state().map_err(remote),
        (Method::Put, ["config"]) => {
            let config: RelayConfig = body(request)?;
            distant::set_config(&config).map_err(remote)?;
            Ok(json!({ "saved": true }))
        }
        (Method::Get, ["journal"]) => {
            let text = distant::journal().map_err(remote)?;
            Ok(json!({ "text": text }))
        }
        (Method::Post, ["action"]) => {
            let ask: Action = body(request)?;
            distant::action(&ask.action).map_err(remote)?;
            Ok(json!({ "done": true }))
        }
        (Method::Post, ["torznab"]) => {
            let ask: Action = body(request)?;
            distant::torznab(&ask.action).map_err(remote)
        }
        _ => Err((404, "Route inconnue.".into())),
    }
}

fn job_json() -> serde_json::Value {
    json!({ "job": distant::job() })
}

fn list_json() -> serde_json::Value {
    let saved = super::list();
    let connections: Vec<_> = saved
        .connections
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "name": c.name,
                "type": c.kind_choice,
                "kind": c.kind,
                "host": c.host,
                "port": c.port,
                "username": c.username,
                "auth": c.auth,
                "fingerprint": c.fingerprint,
                "installed": c.installed,
                "last_ok": c.last_ok,
                "has_secret": super::has_secret(c),
            })
        })
        .collect();
    json!({
        "connections": connections,
        "active": saved.active,
        "job": distant::job(),
    })
}
