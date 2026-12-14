//! One-click installation of a container (NAS, Docker): the application
//! prepares the direct-connection token and slips it into the install
//! file (`VELDRA_JETON`), then finds the container by itself
//! on the local network: port 47820 open, and a response signed with this token.
//! Nothing to copy, and another container on the network does not answer.
//!
//! The prepared token stays in the system keychain until the
//! connection is registered; it then becomes this server's token.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
use serde::Serialize;
use serde_json::Value;
use veldra_core::keychain::Keychain;
use veldra_core::secrets::SecretStore;
#[cfg(test)]
use veldra_core::web_account::WebAccount;

use super::{Auth, Config, Kind, NewSecrets};
use crate::direct::DEFAULT_PORT;

const SECRET_PREPARED: &str = "serveur:jeton-prepare";
/// Wait for an answer on port 47820 during the scan.
const KNOCK: Duration = Duration::from_millis(500);
/// Addresses tried at the same time.
const AT_ONCE: usize = 64;

/// Token to slip into the install file (created once, then
/// the same until the connection is registered).
pub fn prepared_token() -> Result<String, String> {
    if let Some(t) = Keychain
        .get(SECRET_PREPARED)
        .map_err(|e| e.to_string())?
        .filter(|t| crate::direct::valid_token(t))
    {
        return Ok(t);
    }
    use rand_core::{OsRng, RngCore};
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let t = hex::encode(bytes);
    Keychain
        .set(SECRET_PREPARED, &t)
        .map_err(|e| e.to_string())?;
    Ok(t)
}

/// A container found on the local network.
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub host: String,
    pub port: u16,
    /// It answers to the prepared token: connection without copying anything.
    pub ready: bool,
    pub platform: String,
    pub version: String,
}

/// /24 networks of this PC's cards (private addresses only).
fn subnets() -> Vec<[u8; 3]> {
    let mut out: Vec<[u8; 3]> = NetworkInterface::show()
        .unwrap_or_default()
        .into_iter()
        .flat_map(|card| card.addr)
        .filter_map(|a| match a {
            Addr::V4(v4) if v4.ip.is_private() => {
                let [a, b, c, _] = v4.ip.octets();
                Some([a, b, c])
            }
            _ => None,
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    // Internal Docker networks on this PC: never a NAS.
    out.retain(|n| !(n[0] == 172 && (17..=31).contains(&n[1])));
    out.truncate(4);
    out
}

/// Addresses of the local network where port 47820 answers.
async fn knock_all(subnets: &[[u8; 3]]) -> Vec<Ipv4Addr> {
    use futures::stream::{self, StreamExt};
    let all = subnets
        .iter()
        .flat_map(|[a, b, c]| (1..=254u8).map(move |d| Ipv4Addr::new(*a, *b, *c, d)));
    stream::iter(all)
        .map(|ip| async move {
            let addr = SocketAddr::new(IpAddr::V4(ip), DEFAULT_PORT);
            matches!(
                tokio::time::timeout(KNOCK, tokio::net::TcpStream::connect(addr)).await,
                Ok(Ok(_))
            )
            .then_some(ip)
        })
        .buffer_unordered(AT_ONCE)
        .filter_map(|ip| async move { ip })
        .collect()
        .await
}

fn config_for(host: &str) -> Config {
    Config {
        id: String::new(),
        name: String::new(),
        kind_choice: super::Type::Docker,
        last_ok: None,
        kind: Kind::Direct,
        host: host.to_owned(),
        port: DEFAULT_PORT,
        username: String::new(),
        auth: Auth::Password,
        fingerprint: String::new(),
        installed: true,
    }
}

fn describe(host: &str, state: Option<&Value>) -> Found {
    let version = state
        .and_then(|s| {
            s["maj"]["serveur_version"]
                .as_str()
                .filter(|v| !v.is_empty())
                .or_else(|| s["status"]["version"].as_str())
        })
        .unwrap_or_default();
    Found {
        host: host.to_owned(),
        port: DEFAULT_PORT,
        ready: state.is_some(),
        platform: state
            .and_then(|s| s["platform"].as_str())
            .unwrap_or_default()
            .to_owned(),
        version: version.to_owned(),
    }
}

/// Looks for Veldra Mesh containers on the local network (a few seconds).
pub fn find() -> Result<Vec<Found>, String> {
    let token = prepared_token()?;
    let rt = super::ssh::runtime();
    let open = rt.block_on(knock_all(&subnets()));
    let mut found: Vec<Found> = open
        .into_iter()
        .map(|ip| {
            let host = ip.to_string();
            let state =
                super::direct::call_with_token(rt, &config_for(&host), &token, "GET", "etat", None)
                    .ok();
            describe(&host, state.as_ref())
        })
        .collect();
    found.sort_by_key(|f| (!f.ready, f.host.clone()));
    Ok(found)
}

/// Registers the container found, with the prepared token.
pub fn adopt(host: &str) -> Result<Config, String> {
    let ip: IpAddr = host.parse().map_err(|_| "Adresse invalide.".to_owned())?;
    if !crate::direct::local_address(ip) {
        return Err("Adresse hors du réseau local.".into());
    }
    let token = prepared_token()?;
    let mut config = config_for(&ip.to_string());
    super::direct::call_with_token(super::ssh::runtime(), &config, &token, "GET", "etat", None)?;
    // Already registered (same address, same port): we update this connection.
    if let Some(known) = super::list()
        .connections
        .into_iter()
        .find(|c| c.kind == Kind::Direct && c.host == config.host && c.port == config.port)
    {
        config.id = known.id;
        config.name = known.name;
        config.kind_choice = known.kind_choice;
    } else {
        config.name = super::clean_name("", &config.host);
    }
    let saved = super::save(
        config,
        NewSecrets {
            token: Some(token),
            password: None,
            key: None,
            passphrase: None,
        },
    )?;
    let _ = Keychain.delete(SECRET_PREPARED);
    super::set_active(Some(&saved.id))?;
    super::mark_ok(&saved.id);
    Ok(saved)
}

/// Links a server set up on its web page, with the 6-digit code shown
/// there (Settings › Server › Add › "I have a code"). The server's page
/// (port 47821, local network) hands over its direct connection token; the
/// connection is then registered like a found container. Returns the
/// connection and what the server says of its account, so the application
/// can ask which account to keep.
pub fn link(host: &str, code: &str) -> Result<(Config, serde_json::Value), String> {
    let code = code.trim();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Le code fait 6 chiffres.".into());
    }
    let (name, web_port) = match host.trim().rsplit_once(':') {
        Some((h, p)) if !h.contains(':') || h.ends_with(']') => (
            h.trim_matches(['[', ']']).to_owned(),
            p.parse::<u16>().map_err(|_| "Port invalide.".to_owned())?,
        ),
        _ => (host.trim().trim_matches(['[', ']']).to_owned(), crate::web_page::DEFAULT_PORT),
    };
    if name.is_empty() || name.len() > 253 || name.chars().any(|c| c.is_whitespace() || c == '/') {
        return Err("Adresse invalide.".into());
    }
    let ip = (name.as_str(), web_port)
        .to_socket_addrs_local()
        .ok_or_else(|| {
            "Adresse introuvable ou hors du réseau local : donnez l'adresse locale du serveur \
             (192.168…, 10…, 172.16-31…) ou son adresse Tailscale."
                .to_owned()
        })?;
    let url = format!("http://{}/web/relier", std::net::SocketAddr::new(ip, web_port));
    // The token comes back sealed for this one-time key (web_page/setup.rs).
    let app_key = veldra_core::web_seal::ServerKey::generate();
    let body = serde_json::json!({ "code": code, "key": app_key.public_hex() }).to_string();
    let reply: serde_json::Value = super::ssh::runtime().block_on(async move {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .post(url)
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| {
                format!("Page web du serveur injoignable sur le port {web_port} : est-elle allumée ?")
            })?;
        let ok = resp.status().is_success();
        let value: serde_json::Value = serde_json::from_slice(&resp.bytes().await.map_err(|e| e.to_string())?)
            .map_err(|_| "Ce n'est pas un serveur Veldra Mesh.".to_owned())?;
        if !ok {
            return Err(value["error"].as_str().unwrap_or("Code refusé.").to_owned());
        }
        Ok::<_, String>(value)
    })?;
    let token = serde_json::from_value::<veldra_core::web_seal::Sealed>(reply["sealed"].clone())
        .ok()
        .and_then(|sealed| app_key.open(&sealed))
        .and_then(|plain| String::from_utf8(plain.to_vec()).ok())
        .unwrap_or_default();
    if !crate::direct::valid_token(&token) {
        return Err("Réponse invalide du serveur.".into());
    }
    let mut config = config_for(&ip.to_string());
    if let Some(port) = reply["port"].as_u64().and_then(|p| u16::try_from(p).ok()) {
        config.port = port;
    }
    super::direct::call_with_token(super::ssh::runtime(), &config, &token, "GET", "etat", None)?;
    if let Some(known) = super::list()
        .connections
        .into_iter()
        .find(|c| c.kind == Kind::Direct && c.host == config.host && c.port == config.port)
    {
        config.id = known.id;
        config.name = known.name;
        config.kind_choice = known.kind_choice;
    } else {
        let given = reply["name"].as_str().unwrap_or_default();
        config.name = super::clean_name(given, &config.host);
    }
    let saved = super::save(
        config,
        NewSecrets {
            token: Some(token),
            password: None,
            key: None,
            passphrase: None,
        },
    )?;
    super::set_active(Some(&saved.id))?;
    super::mark_ok(&saved.id);
    Ok((saved, reply))
}

/// Resolves a host to an address of the local network only.
trait LocalAddress {
    fn to_socket_addrs_local(&self) -> Option<IpAddr>;
}

impl LocalAddress for (&str, u16) {
    fn to_socket_addrs_local(&self) -> Option<IpAddr> {
        use std::net::ToSocketAddrs;
        self.to_socket_addrs()
            .ok()?
            .map(|a| a.ip())
            .find(|ip| crate::direct::local_address(*ip))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn container_description() {
        let s = json!({ "platform": "linux-aarch64", "maj": { "serveur_version": "1.4.0" } });
        let f = describe("192.168.1.20", Some(&s));
        assert!(f.ready);
        assert_eq!(
            (f.platform.as_str(), f.version.as_str()),
            ("linux-aarch64", "1.4.0")
        );
        let other = describe("192.168.1.21", None);
        assert!(!other.ready);
    }
}

/// Real trial against a local container (`VELDRA_TEST_JETON`, port 47820):
/// the container is found, then receives the web page account.
#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore = "demande un conteneur lancé sur ce PC"]
    fn account_sent_to_the_container() {
        let token = std::env::var("VELDRA_TEST_JETON").expect("VELDRA_TEST_JETON");
        let password =
            std::env::var("VELDRA_TEST_MDP").unwrap_or_else(|_| "un mot de passe".into());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let config = config_for("127.0.0.1");
        let state = super::super::direct::call_with_token(
            rt.handle(),
            &config,
            &token,
            "GET",
            "etat",
            None,
        )
        .expect("container state");
        assert_eq!(state["page_web"], 47821);
        let account = WebAccount::new("damien", "7F3A·C2D9", &password, 1);
        let json = serde_json::to_vec(&account).unwrap();
        let sealed = veldra_core::server_key::seal_bytes_for_transport(&json, &token).unwrap();
        let body = serde_json::to_vec(&sealed).unwrap();
        super::super::direct::call_with_token(
            rt.handle(),
            &config,
            &token,
            "PUT",
            "compte",
            Some(&body),
        )
        .expect("account received");
        let state = super::super::direct::call_with_token(
            rt.handle(),
            &config,
            &token,
            "GET",
            "etat",
            None,
        )
        .unwrap();
        assert_eq!(state["compte_web"]["pseudo"], "damien");
        assert!(state["compte_web"].get("key").is_none());
    }
}
