//! What the application does by itself and a server's web page asks of
//! the service: API keys (kept by the service, see `keychain::server_file`
//! on a server), their test with each provider, the weather of the Home
//! page, and the letters to the creator.
//!
//! Same behaviour as the application's `keycheck.rs`, `weather.rs` and
//! `creator.rs`: only the key goes to its own provider, only the typed city
//! to Open-Meteo, and the letter is sealed for the creator before leaving.

use serde::Deserialize;
use serde_json::{json, Value};
use veldra_core::keychain::Keychain;
use veldra_core::secrets::ApiKey;

type Failure = (u16, String);

const OFFLINE: &str = "Service injoignable : vérifiez la connexion du serveur.";
const GEOCODING: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";

fn offline<E>(_: E) -> Failure {
    (502, OFFLINE.to_owned())
}

fn client() -> Result<reqwest::Client, Failure> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .user_agent(concat!("VeldraMesh/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| (500, e.to_string()))
}

// --- API keys -------------------------------------------------------------------

/// Keys entered, with their last four characters only.
pub fn api_keys() -> Value {
    let list: Vec<Value> = ApiKey::ALL
        .into_iter()
        .map(|k| {
            let hint = k.get(&Keychain).ok().flatten().map(|v| {
                let tail: Vec<char> = v.chars().rev().take(4).collect();
                tail.into_iter().rev().collect::<String>()
            });
            json!({ "id": k.id(), "hint": hint })
        })
        .collect();
    json!(list)
}

pub fn api_key_set(body: &Value) -> Result<Value, Failure> {
    let key = ApiKey::parse(body["id"].as_str().unwrap_or_default()).ok_or((400, "Clé inconnue.".to_owned()))?;
    let value = body["value"].as_str().unwrap_or_default();
    if value.len() > 512 || value.chars().any(char::is_control) {
        return Err((400, "Cette clé n'a pas un format valable.".into()));
    }
    key.set(&Keychain, value).map_err(|e| (500, e.to_string()))?;
    Ok(Value::Null)
}

pub async fn api_key_test(id: &str) -> Result<bool, Failure> {
    let key = ApiKey::parse(id).ok_or((400, "Clé inconnue.".to_owned()))?;
    let read = |k: ApiKey| {
        k.get(&Keychain)
            .ok()
            .flatten()
            .ok_or_else(|| (400, "Aucune clé enregistrée.".to_owned()))
    };
    let client = client()?;
    match key {
        ApiKey::Tmdb => {
            let value = read(ApiKey::Tmdb)?;
            let url = "https://api.themoviedb.org/3/authentication";
            let request = if value.starts_with("eyJ") {
                client.get(url).bearer_auth(value)
            } else {
                client.get(url).query(&[("api_key", value)])
            };
            Ok(request.send().await.map_err(offline)?.status().is_success())
        }
        ApiKey::GoogleBooks => {
            let value = read(ApiKey::GoogleBooks)?;
            let status = client
                .get("https://www.googleapis.com/books/v1/volumes")
                .query(&[("q", "isbn:9782070612758"), ("maxResults", "1"), ("key", value.as_str())])
                .send()
                .await
                .map_err(offline)?
                .status();
            Ok(status.is_success())
        }
        ApiKey::OpenSubtitles => {
            let value = read(ApiKey::OpenSubtitles)?;
            let status = client
                .get("https://api.opensubtitles.com/api/v1/infos/formats")
                .header("Api-Key", value)
                .send()
                .await
                .map_err(offline)?
                .status();
            Ok(status.is_success())
        }
        ApiKey::AcoustId => {
            let value = read(ApiKey::AcoustId)?;
            let body = client
                .post("https://api.acoustid.org/v2/lookup")
                .form(&[("client", value.as_str()), ("duration", "1"), ("fingerprint", "AQAA")])
                .send()
                .await
                .map_err(offline)?
                .bytes()
                .await
                .map_err(offline)?;
            let json: Value = serde_json::from_slice(&body).unwrap_or_default();
            Ok(json["error"]["code"] != 4)
        }
        ApiKey::IgdbClientId | ApiKey::IgdbClientSecret => {
            let id = read(ApiKey::IgdbClientId).map_err(|_| (400, "Il manque l'identifiant client IGDB.".to_owned()))?;
            let secret = read(ApiKey::IgdbClientSecret).map_err(|_| (400, "Il manque le secret client IGDB.".to_owned()))?;
            let status = client
                .post("https://id.twitch.tv/oauth2/token")
                .form(&[
                    ("client_id", id.as_str()),
                    ("client_secret", secret.as_str()),
                    ("grant_type", "client_credentials"),
                ])
                .send()
                .await
                .map_err(offline)?
                .status();
            Ok(status.is_success())
        }
        #[allow(unreachable_patterns)]
        _ => Err((400, "Clé inconnue.".into())),
    }
}

// --- Weather ----------------------------------------------------------------------

async fn get_json(client: &reqwest::Client, url: &str, query: &[(&str, &str)]) -> Result<Value, Failure> {
    let body = client
        .get(url)
        .query(query)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| (502, "Service météo injoignable.".to_owned()))?
        .bytes()
        .await
        .map_err(|_| (502, "Service météo injoignable.".to_owned()))?;
    serde_json::from_slice(&body).map_err(|_| (502, "Réponse météo illisible.".to_owned()))
}

pub async fn weather(city: &str, language: &str) -> Result<Value, Failure> {
    let city = city.trim();
    if city.is_empty() || city.chars().count() > 80 {
        return Err((400, "Indiquez une ville.".into()));
    }
    let lang: String = language.chars().take(2).filter(char::is_ascii_alphabetic).collect();
    let client = client()?;
    let places = get_json(
        &client,
        GEOCODING,
        &[("name", city), ("count", "1"), ("language", lang.as_str()), ("format", "json")],
    )
    .await?;
    let place = places["results"]
        .get(0)
        .ok_or_else(|| (404, format!("Ville introuvable : {city}")))?;
    let (Some(lat), Some(lon)) = (place["latitude"].as_f64(), place["longitude"].as_f64()) else {
        return Err((404, "Ville introuvable.".into()));
    };
    let forecast = get_json(
        &client,
        FORECAST,
        &[
            ("latitude", lat.to_string().as_str()),
            ("longitude", lon.to_string().as_str()),
            (
                "current",
                "temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m,is_day",
            ),
            (
                "daily",
                "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max",
            ),
            ("timezone", "auto"),
            ("forecast_days", "7"),
        ],
    )
    .await?;
    Ok(json!({
        "place": { "name": place["name"], "region": place["admin1"], "country": place["country"] },
        "current": forecast["current"],
        "daily": forecast["daily"],
    }))
}

// --- Letter to the creator --------------------------------------------------------

#[derive(Deserialize)]
struct NewImage {
    name: String,
    mime: String,
    data: String,
}

/// Seals a letter for the creator (proof of work included: a few seconds).
pub fn creator_letter(body: &Value) -> Result<veldra_core::creator_mail::Letter, Failure> {
    use base64::Engine as _;
    use veldra_core::creator_mail::{Note, MAX_IMAGES};
    let images: Vec<NewImage> = serde_json::from_value(body["images"].clone()).unwrap_or_default();
    if images.len() > MAX_IMAGES {
        return Err((400, "Trois images au plus.".into()));
    }
    let images = images
        .into_iter()
        .map(|i| {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(i.data)
                .map_err(|_| (400, "Fichier illisible.".to_owned()))?;
            veldra_core::messaging::Attachment::new(&i.name, &i.mime, &bytes).map_err(|e| (400, e.to_string()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let note = Note {
        text: body["text"].as_str().unwrap_or_default().trim().to_owned(),
        images,
        version: veldra_core::release::current_build().to_string(),
        at: crate::import::text::now(),
    };
    note.send().map_err(|e| (400, e.to_string()))
}
