//! Known fingerprints (issue #212, layer 1): the SHA-256 of a program is
//! looked up, and only it leaves this PC, never the file:
//!
//! - VirusTotal (user's own free key: 4 lookups a minute, 500 a day);
//! - MalwareBazaar (user's own free abuse.ch key);
//! - CIRCL hashlookup, which publishes the official lists of known
//!   software (NIST NSRL...) and needs no key.
//!
//! Each user brings their own keys (Settings › Protection): Veldra Mesh is
//! open source and ships none.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const VT: &str = "https://www.virustotal.com/api/v3/files/";
const MB: &str = "https://mb-api.abuse.ch/api/v1/";
const CIRCL: &str = "https://hashlookup.circl.lu/lookup/sha256/";
const WAIT: Duration = Duration::from_secs(20);
/// VirusTotal public key: 4 lookups a minute.
const VT_GAP: Duration = Duration::from_secs(15);
/// Antivirus engines that must flag a file before it counts as a virus
/// (one or two engines alone are often false alarms).
pub const VT_THREAT: u32 = 3;

/// Answer of one service about one fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Answer {
    /// The service knows this file.
    #[serde(rename = "connu")]
    Known {
        /// VirusTotal: engines that flag it / engines that answered.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        malicious: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        engines: Option<u32>,
        /// Name of the threat (VirusTotal label, MalwareBazaar signature),
        /// or of the software for the lists of known software.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// The service says it is malicious.
        bad: bool,
    },
    #[serde(rename = "inconnu")]
    Unknown,
    /// No key entered: not asked.
    #[serde(rename = "sans_cle")]
    NoKey,
    /// Daily quota of the key used up.
    #[serde(rename = "quota")]
    Quota,
    #[serde(rename = "erreur")]
    Error { detail: String },
}

impl Answer {
    pub fn is_bad(&self) -> bool {
        matches!(self, Self::Known { bad: true, .. })
    }

    /// Known and flagged by no engine: one or two detections are below the
    /// block threshold but still give "prudence", never "verifie".
    pub fn is_known_clean(&self) -> bool {
        matches!(
            self,
            Self::Known {
                bad: false,
                malicious: None | Some(0),
                ..
            }
        )
    }
}

pub fn client() -> anyhow::Result<reqwest::Client> {
    Ok(crate::safe_http::client(WAIT)?)
}

fn error(e: impl std::fmt::Display) -> Answer {
    Answer::Error {
        detail: e.to_string(),
    }
}

/// VirusTotal report of a file (`data.attributes`).
pub fn read_virustotal(json: &Value) -> Answer {
    let attrs = &json["data"]["attributes"];
    let stats = &attrs["last_analysis_stats"];
    let count = |k: &str| stats[k].as_u64().unwrap_or(0) as u32;
    let malicious = count("malicious");
    let engines = ["malicious", "suspicious", "undetected", "harmless"]
        .iter()
        .map(|k| count(k))
        .sum::<u32>();
    let label = attrs["popular_threat_classification"]["suggested_threat_label"]
        .as_str()
        .map(str::to_owned);
    Answer::Known {
        malicious: Some(malicious),
        engines: Some(engines),
        bad: malicious >= VT_THREAT,
        label: (malicious > 0).then_some(label).flatten(),
    }
}

fn vt_clock() -> &'static Mutex<(Option<Instant>, u64, u32)> {
    static C: Mutex<(Option<Instant>, u64, u32)> = Mutex::new((None, 0, 0));
    &C
}

/// Waits (blocking) for the next allowed VirusTotal lookup; `false` once
/// the 500 lookups of the day are used. To call before [`virustotal`].
pub fn vt_turn() -> bool {
    let day = crate::import::text::now() / 86_400;
    let wait = {
        let mut c = vt_clock().lock().unwrap_or_else(|e| e.into_inner());
        if c.1 != day {
            *c = (c.0, day, 0);
        }
        if c.2 >= 500 {
            return false;
        }
        c.2 += 1;
        let wait =
            c.0.map_or(Duration::ZERO, |last| VT_GAP.saturating_sub(last.elapsed()));
        c.0 = Some(Instant::now() + wait);
        wait
    };
    std::thread::sleep(wait);
    true
}

/// Lookup on VirusTotal; [`vt_turn`] must have been taken first.
pub async fn virustotal(client: &reqwest::Client, key: &str, sha256: &str) -> Answer {
    let response = match client
        .get(format!("{VT}{sha256}"))
        .header("x-apikey", key)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return error(e),
    };
    match response.status().as_u16() {
        404 => Answer::Unknown,
        429 => Answer::Quota,
        401 | 403 => error("clé VirusTotal refusée"),
        s if !(200..300).contains(&s) => error(format!("VirusTotal : HTTP {s}")),
        _ => match response.bytes().await {
            Ok(b) => serde_json::from_slice(&b).map_or_else(error, |j| read_virustotal(&j)),
            Err(e) => error(e),
        },
    }
}

/// MalwareBazaar answer (`query_status`, `data[0].signature`).
pub fn read_malwarebazaar(json: &Value) -> Answer {
    match json["query_status"].as_str() {
        Some("ok") => Answer::Known {
            malicious: None,
            engines: None,
            label: json["data"][0]["signature"].as_str().map(str::to_owned),
            // Everything in MalwareBazaar is a malware sample.
            bad: true,
        },
        Some("hash_not_found" | "no_results") => Answer::Unknown,
        Some(other) => error(format!("MalwareBazaar : {other}")),
        None => error("MalwareBazaar : réponse illisible"),
    }
}

pub async fn malwarebazaar(client: &reqwest::Client, key: &str, sha256: &str) -> Answer {
    let response = client
        .post(MB)
        .header("Auth-Key", key)
        .form(&[("query", "get_info"), ("hash", sha256)])
        .send()
        .await;
    let response = match response {
        Ok(r) if r.status().as_u16() == 401 => return error("clé abuse.ch refusée"),
        Ok(r) => r,
        Err(e) => return error(e),
    };
    match response.bytes().await {
        Ok(b) => serde_json::from_slice(&b).map_or_else(error, |j| read_malwarebazaar(&j)),
        Err(e) => error(e),
    }
}

/// CIRCL hashlookup answer: the file is in a list of known software.
pub fn read_known_software(json: &Value) -> Answer {
    let bad = json["KnownMalicious"]
        .as_str()
        .is_some_and(|s| !s.is_empty());
    let label = ["ProductName", "FileName"]
        .iter()
        .find_map(|k| json[*k].as_str())
        .map(str::to_owned);
    Answer::Known {
        malicious: None,
        engines: None,
        label,
        bad,
    }
}

pub async fn known_software(client: &reqwest::Client, sha256: &str) -> Answer {
    let run = async {
        let response = client
            .get(format!("{CIRCL}{sha256}"))
            .header("accept", "application/json")
            .send()
            .await?;
        if response.status().as_u16() == 404 {
            return Ok(Answer::Unknown);
        }
        if !response.status().is_success() {
            return Err(anyhow!("HTTP {}", response.status()));
        }
        let json: Value = serde_json::from_slice(&response.bytes().await?).context("JSON")?;
        Ok(read_known_software(&json))
    };
    run.await
        .unwrap_or_else(|e: anyhow::Error| error(format!("{e:#}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn virustotal_report() {
        let clean = json!({"data": {"attributes": {"last_analysis_stats":
            {"malicious": 0, "suspicious": 0, "undetected": 70, "harmless": 2}}}});
        assert_eq!(
            read_virustotal(&clean),
            Answer::Known {
                malicious: Some(0),
                engines: Some(72),
                label: None,
                bad: false
            }
        );
        let bad = json!({"data": {"attributes": {"last_analysis_stats":
            {"malicious": 41, "suspicious": 1, "undetected": 30, "harmless": 0},
            "popular_threat_classification": {"suggested_threat_label": "trojan.redline/stealer"}}}});
        let answer = read_virustotal(&bad);
        assert!(answer.is_bad());
        assert_eq!(
            answer,
            Answer::Known {
                malicious: Some(41),
                engines: Some(72),
                label: Some("trojan.redline/stealer".into()),
                bad: true
            }
        );
        // Two engines alone: a warning, not a block.
        let two = json!({"data": {"attributes": {"last_analysis_stats": {"malicious": 2, "undetected": 70}}}});
        assert!(!read_virustotal(&two).is_bad());
        assert!(!read_virustotal(&two).is_known_clean());
        assert!(read_virustotal(&clean).is_known_clean());
    }

    #[test]
    fn malwarebazaar_answer() {
        let found = json!({"query_status": "ok", "data": [{"signature": "RedLineStealer"}]});
        assert_eq!(
            read_malwarebazaar(&found),
            Answer::Known {
                malicious: None,
                engines: None,
                label: Some("RedLineStealer".into()),
                bad: true
            }
        );
        assert_eq!(
            read_malwarebazaar(&json!({"query_status": "hash_not_found"})),
            Answer::Unknown
        );
        assert!(matches!(
            read_malwarebazaar(&json!({"query_status": "unknown_auth_key"})),
            Answer::Error { .. }
        ));
    }

    #[test]
    fn known_software_answer() {
        let nsrl = json!({"FileName": "blender.exe", "ProductName": "Blender", "source": "NSRL"});
        assert_eq!(
            read_known_software(&nsrl),
            Answer::Known {
                malicious: None,
                engines: None,
                label: Some("Blender".into()),
                bad: false
            }
        );
        assert!(read_known_software(&json!({"KnownMalicious": "malshare"})).is_bad());
    }

    #[test]
    fn answers_as_the_interface_reads_them() {
        assert_eq!(
            serde_json::to_value(Answer::NoKey).unwrap(),
            json!({"state": "sans_cle"})
        );
        assert_eq!(
            serde_json::to_value(Answer::Unknown).unwrap(),
            json!({"state": "inconnu"})
        );
    }
}
