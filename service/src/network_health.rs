//! Network health, seen from this PC (#237): Veldra online, relays, trusted
//! sharers, listings with a source, and a 30-day history kept on this PC.
//! Served on `GET /v1/maillage/sante` for the "Mesh" page (app and server
//! web page). There is no central server: every Veldra computes its own
//! figures from the mesh directory, the DHT probes and its catalogue.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::catalogue::network_health::CatalogueHealth;
use crate::catalogue::Readers;
use crate::messaging::Messaging;

const FIRST_AFTER: Duration = Duration::from_secs(3 * 60);
const EVERY: Duration = Duration::from_secs(15 * 60);
/// Days kept in the history.
const DAYS: usize = 30;
const DAY: u64 = 24 * 3600;
const FILE: &str = "sante-reseau.json";

/// One day of history. Stored in `sante-reseau.json`: names never change.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Day {
    /// Days since 1970-01-01 (UTC).
    pub day: u64,
    /// Most Veldra seen online at once that day, this PC included.
    pub online: u32,
    pub relays: u32,
    pub trusted: u64,
    pub listings: u64,
    pub alive: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Snapshot {
    pub at: u64,
    /// Veldra online right now, this PC included.
    pub online: u32,
    pub relays: u32,
    #[serde(flatten)]
    pub catalogue: CatalogueHealth,
}

#[derive(Default)]
struct Inner {
    last: Option<Snapshot>,
    history: Vec<Day>,
}

pub struct NetworkHealth {
    inner: Mutex<Inner>,
    computing: Mutex<()>,
    file: PathBuf,
    readers: Readers,
    messaging: Arc<Messaging>,
}

impl NetworkHealth {
    pub fn new(readers: Readers, messaging: Arc<Messaging>) -> Arc<Self> {
        let file = veldra_core::paths::data_dir().join(FILE);
        Arc::new(Self {
            inner: Mutex::new(Inner {
                last: None,
                history: load(&file),
            }),
            computing: Mutex::new(()),
            file,
            readers,
            messaging,
        })
    }

    /// Computes the figures a few times an hour, so the history has a point
    /// every day even when nobody opens the "Mesh" page.
    pub fn start(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("network-health".into())
            .spawn(move || {
                crate::disk_sleep::pause_blocking(FIRST_AFTER);
                loop {
                    if let Err(e) = me.refresh() {
                        eprintln!("network health: {e}");
                    }
                    crate::disk_sleep::pause_blocking(EVERY);
                }
            });
    }

    fn refresh(&self) -> Result<Snapshot, String> {
        let _one = self.computing.lock().map_err(|e| e.to_string())?;
        let now = crate::import::text::now();
        let catalogue = self
            .readers
            .heavy()
            .network_health(now)
            .map_err(|e| e.to_string())?;
        let snap = Snapshot {
            at: now,
            online: self.messaging.online_others().saturating_add(1),
            relays: crate::seen_relays::list(now).len() as u32,
            catalogue,
        };
        let mut inner = self.inner.lock().map_err(|e| e.to_string())?;
        record(&mut inner.history, &snap);
        save(&self.file, &inner.history);
        inner.last = Some(snap.clone());
        Ok(snap)
    }

    /// The latest figures (computed now if none yet, or older than `EVERY`)
    /// and the history.
    pub fn view(&self) -> Result<serde_json::Value, String> {
        let now = crate::import::text::now();
        let fresh = self
            .inner
            .lock()
            .map_err(|e| e.to_string())?
            .last
            .clone()
            .filter(|s| now.saturating_sub(s.at) < EVERY.as_secs());
        let mut snap = match fresh {
            Some(s) => s,
            None => self.refresh()?,
        };
        // People come and go: the online count is always current.
        snap.online = self.messaging.online_others().saturating_add(1);
        let history = self
            .inner
            .lock()
            .map_err(|e| e.to_string())?
            .history
            .clone();
        Ok(serde_json::json!({ "now": snap, "history": history, "every": EVERY.as_secs() }))
    }
}

/// Adds the snapshot to its day (peak of online, latest of the rest) and
/// keeps the last `DAYS` days.
fn record(history: &mut Vec<Day>, snap: &Snapshot) {
    let day = snap.at / DAY;
    let point = Day {
        day,
        online: snap.online,
        relays: snap.relays,
        trusted: snap.catalogue.trusted_sharers,
        listings: snap.catalogue.listings,
        alive: snap.catalogue.alive,
    };
    match history.last_mut() {
        Some(last) if last.day == day => {
            let online = last.online.max(point.online);
            *last = Day { online, ..point };
        }
        _ => history.push(point),
    }
    history.retain(|d| d.day + DAYS as u64 > day);
    if history.len() > DAYS {
        history.drain(..history.len() - DAYS);
    }
}

fn load(file: &Path) -> Vec<Day> {
    std::fs::read(file)
        .ok()
        .and_then(|raw| serde_json::from_slice::<Vec<Day>>(&raw).ok())
        .map(|mut days| {
            days.sort_by_key(|d| d.day);
            days.dedup_by_key(|d| d.day);
            days
        })
        .unwrap_or_default()
}

fn save(file: &Path, history: &[Day]) {
    if let Ok(raw) = serde_json::to_vec(history) {
        let tmp = file.with_extension("json.tmp");
        if std::fs::write(&tmp, raw).is_ok() {
            let _ = std::fs::rename(&tmp, file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(at: u64, online: u32, alive: u64) -> Snapshot {
        Snapshot {
            at,
            online,
            relays: 2,
            catalogue: CatalogueHealth {
                listings: 10,
                alive,
                ..Default::default()
            },
        }
    }

    #[test]
    fn one_point_a_day_with_the_peak_of_online() {
        let mut h = Vec::new();
        let start = 20_000 * DAY;
        record(&mut h, &snap(start + 10, 5, 3));
        record(&mut h, &snap(start + 3600, 9, 4));
        record(&mut h, &snap(start + 7200, 2, 6));
        assert_eq!(h.len(), 1);
        assert_eq!((h[0].online, h[0].alive), (9, 6));
        record(&mut h, &snap(start + DAY, 1, 6));
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].online, 1);
    }

    #[test]
    fn keeps_thirty_days() {
        let mut h = Vec::new();
        for d in 0..45 {
            record(&mut h, &snap((20_000 + d) * DAY, 3, 1));
        }
        assert_eq!(h.len(), DAYS);
        assert_eq!(h[0].day, 20_000 + 45 - DAYS as u64);
        // A gap of more than 30 days forgets everything before it.
        record(&mut h, &snap((20_000 + 100) * DAY, 3, 1));
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn history_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("veldra-health-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        let mut h = Vec::new();
        record(&mut h, &snap(20_000 * DAY, 4, 2));
        save(&file, &h);
        assert_eq!(load(&file), h);
        std::fs::write(&file, b"not json").unwrap();
        assert!(load(&file).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
