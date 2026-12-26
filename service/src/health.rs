//! Shared torrent health (see `catalogue::health`).
//!
//! Every `EVERY`, this PC probes a small slice of the catalogue's torrents
//! on the DHT (`BATCH`, the most useful first) and fetches the probes
//! of the other Veldra nodes. Each one probes a small part of the catalogue and
//! everyone benefits: a torrent seen alive by a peer does not need to
//! be probed here. The probes served to others are only those of this
//! PC (never those received), at most `PAGE` per request.

use std::collections::HashMap;
use std::net::SocketAddrV4;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use tiny_http::{Header, Request, Response};
use veldra_core::settings::Settings;

use crate::catalogue::health::Observation;
use crate::catalogue::{Catalogue, Readers};
use crate::import::folder::{self, SharedDht, Sources};
use crate::peers::PeerList;
use crate::torrent::Engine;

const EVERY: Duration = Duration::from_secs(10 * 60);
const FIRST_AFTER: Duration = Duration::from_secs(5 * 60);
/// Torrents probed by this PC on each round.
const BATCH: u32 = 60;
/// Simultaneous DHT probes.
const PARALLEL: usize = 4;
/// Probes served at most per request.
const PAGE: u32 = 5_000;
const MAX_PEERS: usize = 50;
const MAX_BYTES: usize = 2 * 1024 * 1024;

pub fn start(
    rt: &tokio::runtime::Handle,
    catalogue: Arc<Mutex<Catalogue>>,
    settings: Arc<RwLock<Settings>>,
    peers: PeerList,
    dht: mainline::Dht,
    engine: Engine,
    readers: Readers,
) {
    let shared = SharedDht::default();
    let _ = shared.set(dht);
    rt.spawn(run(catalogue, settings, peers, shared, engine, readers));
}

fn now() -> u64 {
    crate::import::text::now()
}

async fn run(
    catalogue: Arc<Mutex<Catalogue>>,
    settings: Arc<RwLock<Settings>>,
    peers: PeerList,
    dht: SharedDht,
    engine: Engine,
    readers: Readers,
) {
    let Ok(client) = crate::safe_http::peer_client(Duration::from_secs(20), Duration::from_secs(5))
    else {
        return;
    };
    let mut cursors: HashMap<SocketAddrV4, u64> = HashMap::new();
    crate::disk_sleep::pause(FIRST_AFTER).await;
    loop {
        if settings.read().map(|s| s.sources.peers).unwrap_or(false) {
            pull_all(&client, &catalogue, &peers, &mut cursors).await;
        }
        check_batch(&catalogue, &dht).await;
        let c = catalogue.clone();
        let _ = tokio::task::spawn_blocking(move || c.lock().map(|c| c.refresh_hidden()).ok())
            .await;
        // A week without any source: deleted for good (see
        // `catalogue::purge`), except what this PC downloads or shares.
        let (r, c, e) = (readers.clone(), catalogue.clone(), engine.clone());
        let _ = tokio::task::spawn_blocking(move || {
            crate::catalogue::purge_in_background(&r, &c, now(), |hash| e.has(hash))
        })
        .await;
        crate::disk_sleep::pause(EVERY).await;
    }
}

/// Witnesses probed when a whole round found no peer.
const WITNESSES: u32 = 3;

/// Probes a slice of the catalogue's torrents on the DHT.
///
/// A round where nothing at all answers is thrown away: with the DHT
/// unreachable, UDP blocked or the VPN cut, every torrent would look dead,
/// and after a week the purge would delete live listings. So nothing is
/// probed while the VPN is cut, and a round whose probes found no peer at
/// all counts only if a witness (a torrent last seen with peers) still has
/// some (`trusted`).
async fn check_batch(catalogue: &Arc<Mutex<Catalogue>>, dht: &SharedDht) {
    if crate::vpn::is_cut() {
        return;
    }
    let c = catalogue.clone();
    let todo = tokio::task::spawn_blocking(move || {
        c.lock()
            .ok()
            .and_then(|c| c.health_todo(now(), BATCH).ok())
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    let limit = Arc::new(tokio::sync::Semaphore::new(PARALLEL));
    let mut tasks = tokio::task::JoinSet::new();
    for hash in todo {
        let (dht, limit) = (dht.clone(), limit.clone());
        tasks.spawn(async move {
            let _permit = limit.acquire().await;
            let found = folder::probe_sources(&dht, &hash).await.ok();
            (hash, found)
        });
    }
    let mut results = Vec::new();
    while let Some(res) = tasks.join_next().await {
        if let Ok((hash, Some(found))) = res {
            results.push((hash, found));
        }
    }
    let answers = results.iter().any(|(_, f)| f.has_peers())
        || (!results.is_empty() && network_answers(catalogue, dht).await);
    let results = trusted(results, answers);
    let c = catalogue.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(c) = c.lock() {
            let now = now();
            for (hash, found) in results {
                let _ = record(&c, &hash, found, now, false);
            }
        }
    })
    .await;
}

/// The probes of a round worth recording: all of them if the network
/// answered, otherwise none ("no peer" from a silent network means nothing).
fn trusted(results: Vec<(String, Sources)>, answers: bool) -> Vec<(String, Sources)> {
    if answers {
        results
    } else {
        Vec::new()
    }
}

/// Does the DHT still find peers for the torrents this PC last saw alive?
pub async fn network_answers(catalogue: &Arc<Mutex<Catalogue>>, dht: &SharedDht) -> bool {
    let c = catalogue.clone();
    let witnesses = tokio::task::spawn_blocking(move || {
        c.lock()
            .ok()
            .and_then(|c| c.health_witnesses(WITNESSES).ok())
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    let mut tasks = tokio::task::JoinSet::new();
    for hash in witnesses {
        let dht = dht.clone();
        tasks.spawn(async move { folder::peers(&dht, &hash).await.unwrap_or(0) });
    }
    while let Some(res) = tasks.join_next().await {
        if res.unwrap_or(0) > 0 {
            return true;
        }
    }
    false
}

/// Records a probe of this PC (`manual`: asked from the listing).
pub fn record(
    c: &Catalogue,
    hash: &str,
    found: Sources,
    now: u64,
    manual: bool,
) -> rusqlite::Result<()> {
    match found {
        Sources::Incomplete(_) => c.record_incomplete(hash, now, manual),
        _ => {
            let shown = found.shown().min(u32::MAX as usize) as u32;
            if manual {
                c.record_manual_check(hash, shown, now)
            } else {
                c.record_check(hash, shown, now)
            }
        }
    }
}

/// Fetches the probes of the other Veldra nodes.
async fn pull_all(
    client: &reqwest::Client,
    catalogue: &Arc<Mutex<Catalogue>>,
    peers: &PeerList,
    cursors: &mut HashMap<SocketAddrV4, u64>,
) {
    let mut tasks = tokio::task::JoinSet::new();
    for peer in crate::peers::usable(peers).into_iter().take(MAX_PEERS) {
        let after = cursors.get(&peer).copied().unwrap_or(0);
        let client = client.clone();
        tasks.spawn(async move {
            let url = format!("http://{peer}/v1/sante?apres={after}");
            (peer, fetch(&client, &url).await.ok())
        });
    }
    while let Some(Ok((peer, list))) = tasks.join_next().await {
        let Some(list) = list else { continue };
        let now = now();
        // The cursor follows the peer's dates, never beyond now.
        if let Some(last) = list.iter().map(|o| o.t.min(now)).max() {
            cursors.insert(peer, last);
        }
        let c = catalogue.clone();
        let _ = tokio::task::spawn_blocking(move || {
            c.lock().map(|c| c.record_reports(&list, now)).ok()
        })
        .await;
    }
}

async fn fetch(client: &reqwest::Client, url: &str) -> anyhow::Result<Vec<Observation>> {
    let mut resp = client.get(url).send().await?.error_for_status()?;
    let mut raw = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        raw.extend_from_slice(&chunk);
        anyhow::ensure!(raw.len() <= MAX_BYTES, "réponse trop lourde");
    }
    let mut list: Vec<Observation> = serde_json::from_slice(&raw)?;
    list.truncate(PAGE as usize);
    Ok(list)
}

/// Serves the probes of this PC (`/v1/sante?apres=<date>`); returns the request
/// if it does not concern them.
pub fn handle(request: Request, enabled: bool) -> Option<Request> {
    let Some(after) = request.url().strip_prefix("/v1/sante?apres=") else {
        return Some(request);
    };
    let json = Header::from_bytes("Content-Type", "application/json").expect("valid header");
    let list = after
        .parse::<u64>()
        .ok()
        .filter(|_| enabled)
        .and_then(|after| {
            let readers = crate::peer_search::readers()?;
            let cat = readers.heavy();
            cat.own_checks_since(after, PAGE).ok()
        });
    let response = match list {
        Some(list) => Response::from_string(serde_json::to_string(&list).unwrap_or_default()),
        None => Response::from_string("[]").with_status_code(404),
    };
    let _ = request.respond(response.with_header(json));
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 2_000_000_000;
    const DAY: u64 = 24 * 3600;

    /// A catalogue with `n` listings from a peer, one torrent each.
    fn catalogue(n: usize) -> (Catalogue, Vec<String>) {
        let c = Catalogue::in_memory().unwrap();
        crate::testdata::seed(&c).unwrap();
        let (_, sample) = c.since(0, 1).unwrap().remove(0);
        let mut hashes = Vec::new();
        for i in 0..n {
            let hash = format!("{i:040x}");
            let key = veldra_core::Identity::generate();
            let mut body = sample.body.clone();
            body.title = format!("Torrent {i}");
            body.magnet = Some(format!("magnet:?xt=urn:btih:{hash}"));
            body.publisher = key.public_key_hex();
            c.insert(&body.sign(&key).unwrap(), "pair").unwrap();
            hashes.push(hash);
        }
        (c, hashes)
    }

    fn round(hashes: &[&str], found: Sources) -> Vec<(String, Sources)> {
        hashes.iter().map(|h| (h.to_string(), found)).collect()
    }

    #[test]
    fn a_silent_network_for_eight_days_hides_and_deletes_nothing() {
        let (c, hashes) = catalogue(5);
        let names: Vec<&str> = hashes.iter().map(String::as_str).collect();
        // Every probe of every round finds no peer, and no witness answers.
        let mut t = NOW;
        while t <= NOW + 8 * DAY {
            for (hash, found) in trusted(round(&names, Sources::NoPeer), false) {
                record(&c, &hash, found, t, false).unwrap();
            }
            t += 600;
        }
        let end = NOW + 8 * DAY;
        c.refresh_hidden().unwrap();
        assert!(c.dead_listings(end).unwrap().is_empty());
        for h in &hashes {
            assert!(!c.is_dead_torrent(h).unwrap());
        }
        assert_eq!(c.hidden_count().unwrap(), 0);
        assert!(c.health_witnesses(3).unwrap().is_empty());
    }

    #[test]
    fn incomplete_torrents_are_checked_twice_a_day_not_every_hour() {
        let (c, mut hashes) = catalogue(1);
        let hash = hashes.remove(0);
        for i in 0..3 {
            record(&c, &hash, Sources::Incomplete(4), NOW + i * DAY / 2, false).unwrap();
        }
        let last = NOW + DAY;
        let todo = |t| c.health_todo(t, 1000).unwrap();
        assert!(!todo(last + 2 * 3600).contains(&hash));
        assert!(todo(last + DAY / 2 + 1).contains(&hash));
        // No peer at all: confirmed after an hour, as for any torrent.
        record(&c, &hash, Sources::NoPeer, last + DAY, false).unwrap();
        assert!(todo(last + DAY + 3601).contains(&hash));
    }

    #[test]
    fn incomplete_peers_hide_but_never_delete() {
        let (c, mut hashes) = catalogue(1);
        let hash = hashes.remove(0);
        let mut t = NOW;
        while t <= NOW + 10 * DAY {
            record(&c, &hash, Sources::Incomplete(4), t, false).unwrap();
            t += DAY / 2;
        }
        c.refresh_hidden().unwrap();
        assert!(c.hidden_count().unwrap() > 0, "masquée");
        assert!(c.dead_listings(NOW + 10 * DAY).unwrap().is_empty());
        // The peers leave: the week starts from the first probe without
        // any, and so does the count of empty probes (the incomplete ones
        // don't count): two probes a week apart are not enough.
        let gone = NOW + 10 * DAY + DAY / 2;
        record(&c, &hash, Sources::NoPeer, gone, false).unwrap();
        record(&c, &hash, Sources::NoPeer, gone + 7 * DAY, false).unwrap();
        assert!(c.dead_listings(gone + 7 * DAY).unwrap().is_empty());
        let mut t = gone;
        while t <= gone + 7 * DAY {
            record(&c, &hash, Sources::NoPeer, t, false).unwrap();
            t += DAY / 2;
        }
        assert!(!c.dead_listings(gone + 7 * DAY).unwrap().is_empty());
    }
}
