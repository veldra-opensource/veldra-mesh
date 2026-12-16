//! Requests (Catalogue › Requests): the movies and series that
//! users would like to find. Each request is signed by its
//! author and travels from Veldra to Veldra: each service serves its own and
//! those it has received (`/v1/demandes` of the public server), and collects
//! those of peers with their listings.
//!
//! As soon as a listing of the requested work arrives in the catalogue, the requester
//! is notified by their own software (see `Wishes::fulfilled`).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use veldra_core::wish::{Wish, WishBody};
use veldra_core::Identity;

use crate::catalogue::Catalogue;
use crate::import::text::now;

/// A request expires after 60 days.
const LIFETIME: u64 = 60 * 86_400;
/// Received requests kept, in total and per person.
const TOTAL: usize = 3000;
const PER_REQUESTER: usize = 30;
/// New requests taken from one peer's list at a time (one survey every
/// few minutes): a flood arrives slowly and makes room for itself only.
const NEW_PER_RECEIVE: usize = 300;
/// Clock advance tolerated on the date of a received request.
const MAX_CLOCK_SKEW: u64 = 24 * 3600;
/// Requests in progress per user of this PC.
pub const MAX_MINE: usize = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Mine {
    wish: Wish,
    /// True once the user has been told that the work has arrived.
    #[serde(default)]
    notified: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    mine: Vec<Mine>,
    #[serde(default)]
    received: Vec<Wish>,
}

/// A row of the requests table, grouped by work.
#[derive(Debug, Serialize, PartialEq)]
pub struct Entry {
    pub work: String,
    pub kind: String,
    pub tmdb: u64,
    pub title: String,
    pub year: Option<u16>,
    pub poster_hex: Option<String>,
    /// Nicknames of the requesters (the count sets the ranking).
    pub by: Vec<String>,
    pub mine: bool,
    pub requested_at: u64,
    /// Catalogue listing of this work, if it already exists.
    pub available: Option<String>,
}

pub struct Wishes {
    key: Identity,
    state: Mutex<State>,
    file: Option<PathBuf>,
}

impl Wishes {
    pub fn open(key: Identity, file: PathBuf) -> Self {
        let state = std::fs::read(&file)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        Self {
            key,
            state: Mutex::new(state),
            file: Some(file),
        }
    }

    #[cfg(test)]
    pub fn in_memory(key: Identity) -> Self {
        Self {
            key,
            state: Mutex::default(),
            file: None,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, state: &State) {
        if let (Some(file), Ok(json)) = (&self.file, serde_json::to_vec(state)) {
            super::write_file(file, &json);
        }
    }

    pub fn add(
        &self,
        kind: &str,
        tmdb: u64,
        title: &str,
        year: Option<u16>,
        poster: Option<Vec<u8>>,
        pseudo: &str,
    ) -> Result<(), String> {
        let wish = WishBody {
            kind: kind.to_owned(),
            tmdb,
            title: title.trim().to_owned(),
            year,
            poster_hex: poster
                .filter(|p| p.len() <= veldra_core::wish::MAX_POSTER_BYTES)
                .map(hex::encode),
            requester: self.key.public_key_hex(),
            requester_name: if pseudo.trim().is_empty() {
                "Anonyme".into()
            } else {
                pseudo
                    .trim()
                    .chars()
                    .take(veldra_core::wish::MAX_NAME)
                    .collect()
            },
            requested_at: now(),
        }
        .sign(&self.key)
        .map_err(str::to_owned)?;
        let mut state = self.lock();
        if state
            .mine
            .iter()
            .any(|m| m.wish.body.work() == wish.body.work())
        {
            return Ok(());
        }
        state.mine.retain(|m| !expired(&m.wish));
        if state.mine.len() >= MAX_MINE {
            return Err("Vous avez déjà 30 demandes en cours.".into());
        }
        state.mine.push(Mine {
            wish,
            notified: false,
        });
        self.save(&state);
        Ok(())
    }

    pub fn withdraw(&self, work: &str) {
        let mut state = self.lock();
        state.mine.retain(|m| m.wish.body.work() != work);
        self.save(&state);
    }

    /// What this PC serves to others: its pending requests and those received.
    pub fn public(&self) -> Vec<Wish> {
        let state = self.lock();
        state
            .mine
            .iter()
            .filter(|m| !m.notified)
            .map(|m| &m.wish)
            .chain(state.received.iter())
            .filter(|w| !expired(w))
            .cloned()
            .collect()
    }

    /// Requests collected from a peer (checked one by one).
    pub fn receive(&self, list: Vec<Wish>) {
        let me = self.key.public_key_hex();
        let mut state = self.lock();
        let mut changed = false;
        let mut added = 0;
        for wish in list.into_iter().take(TOTAL) {
            // Dated in the future: refused, otherwise it would never expire
            // (and would win over every later version).
            let future = wish.body.requested_at > now().saturating_add(MAX_CLOCK_SKEW);
            if wish.body.requester == me || future || expired(&wish) || !wish.verify() {
                continue;
            }
            // Shown to everyone: a real nickname, and no ad in the title.
            if veldra_core::pseudo::validate(&wish.body.requester_name).is_err()
                || crate::catalogue::key_trust::looks_like_ad(&wish.body.title)
            {
                continue;
            }
            let same = |w: &Wish| {
                w.body.requester == wish.body.requester && w.body.work() == wish.body.work()
            };
            if let Some(old) = state.received.iter_mut().find(|w| same(w)) {
                if old.body.requested_at < wish.body.requested_at {
                    *old = wish;
                    changed = true;
                }
                continue;
            }
            let count = state
                .received
                .iter()
                .filter(|w| w.body.requester == wish.body.requester)
                .count();
            if count < PER_REQUESTER && added < NEW_PER_RECEIVE {
                state.received.push(wish);
                added += 1;
                changed = true;
            }
        }
        if changed {
            state.received.retain(|w| !expired(w));
            evict(&mut state.received);
            self.save(&state);
        }
    }

    /// The table: one row per work, the most requested first (by the weight
    /// of the requesters, see `key_trust`), the already available works last.
    /// The title and poster of a row are those most requesters gave, never
    /// just the first one received.
    pub fn board(&self, cat: &Catalogue) -> Vec<Entry> {
        let state = self.lock();
        let now = now();
        let mut weights: HashMap<String, f64> = HashMap::new();
        let mut weight_of = |key: &str| -> f64 {
            *weights.entry(key.to_owned()).or_insert_with(|| {
                cat.key_weight(key, now)
                    .unwrap_or(crate::catalogue::key_trust::NEW)
            })
        };
        // Per work: weight of the requesters, and votes for titles and posters.
        let mut weight: HashMap<String, f64> = HashMap::new();
        let mut titles: HashMap<String, Vec<(String, f64)>> = HashMap::new();
        let mut posters: HashMap<String, Vec<(String, f64)>> = HashMap::new();
        let vote = |votes: &mut Vec<(String, f64)>, value: &str, w: f64| match votes
            .iter_mut()
            .find(|(v, _)| v == value)
        {
            Some(e) => e.1 += w,
            None => votes.push((value.to_owned(), w)),
        };
        let mut by_work: BTreeMap<String, Entry> = BTreeMap::new();
        let mine = state.mine.iter().map(|m| (&m.wish, true));
        let others = state.received.iter().map(|w| (w, false));
        for (wish, is_mine) in mine.chain(others) {
            if expired(wish) {
                continue;
            }
            let b = &wish.body;
            let entry = by_work.entry(b.work()).or_insert_with(|| Entry {
                work: b.work(),
                kind: b.kind.clone(),
                tmdb: b.tmdb,
                title: b.title.clone(),
                year: b.year,
                poster_hex: None,
                by: Vec::new(),
                mine: false,
                requested_at: 0,
                available: None,
            });
            // My own request outweighs everyone's for its title and poster.
            let w = if is_mine {
                1_000.0
            } else {
                weight_of(&b.requester)
            };
            *weight.entry(b.work()).or_default() += w.min(1.0);
            vote(titles.entry(b.work()).or_default(), &b.title, w);
            if let Some(p) = &b.poster_hex {
                vote(posters.entry(b.work()).or_default(), p, w);
            }
            entry.by.push(b.requester_name.clone());
            entry.mine |= is_mine;
            entry.requested_at = entry.requested_at.max(b.requested_at);
        }
        let mut list: Vec<Entry> = by_work
            .into_values()
            .map(|mut e| {
                e.available = cat.work_cover(&e.work).ok().flatten();
                // First best: ties keep the first one seen (mine first).
                let best = |votes: Option<&Vec<(String, f64)>>| {
                    votes.and_then(|v| {
                        v.iter()
                            .fold(None::<&(String, f64)>, |best, x| match best {
                                Some(b) if b.1 >= x.1 => Some(b),
                                _ => Some(x),
                            })
                            .map(|(value, _)| value.clone())
                    })
                };
                if let Some(t) = best(titles.get(&e.work)) {
                    e.title = t;
                }
                e.poster_hex = best(posters.get(&e.work));
                e
            })
            .collect();
        let w = |e: &Entry| weight.get(&e.work).copied().unwrap_or(0.0);
        list.sort_by(|a, b| {
            a.available
                .is_some()
                .cmp(&b.available.is_some())
                .then(w(b).total_cmp(&w(a)))
                .then(b.by.len().cmp(&a.by.len()))
                .then(b.requested_at.cmp(&a.requested_at))
        });
        list
    }

    /// My requests whose work has just arrived in the catalogue: (title, listing).
    /// Each is reported only once.
    pub fn fulfilled(&self, cat: &Catalogue) -> Vec<(String, String)> {
        let mut state = self.lock();
        let mut done = Vec::new();
        for m in state.mine.iter_mut().filter(|m| !m.notified) {
            if let Ok(Some(listing)) = cat.work_cover(&m.wish.body.work()) {
                m.notified = true;
                done.push((m.wish.body.title.clone(), listing));
            }
        }
        if !done.is_empty() {
            self.save(&state);
        }
        done
    }
}

/// Over `TOTAL`: the requests of whoever has the most go first, the most
/// recently received first. Throwaway keys filling the list push out each
/// other, not the few requests of everyone else.
fn evict(received: &mut Vec<Wish>) {
    let excess = received.len().saturating_sub(TOTAL);
    if excess == 0 {
        return;
    }
    let mut count: HashMap<&str, usize> = HashMap::new();
    for w in received.iter() {
        *count.entry(w.body.requester.as_str()).or_default() += 1;
    }
    let mut order: Vec<(usize, usize)> = received
        .iter()
        .enumerate()
        .map(|(i, w)| (count[w.body.requester.as_str()], i))
        .collect();
    // Most requests first, then the latest received.
    order.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let drop: std::collections::HashSet<usize> =
        order.iter().take(excess).map(|(_, i)| *i).collect();
    let mut i = 0;
    received.retain(|_| {
        let keep = !drop.contains(&i);
        i += 1;
        keep
    });
}

fn expired(w: &Wish) -> bool {
    now().saturating_sub(w.body.requested_at) > LIFETIME
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_received_grouped_then_available() {
        let alice = Wishes::in_memory(Identity::generate());
        let bob = Wishes::in_memory(Identity::generate());
        alice
            .add("movie", 603, "Matrix", Some(1999), None, "alice")
            .unwrap();
        bob.add("movie", 603, "Matrix", Some(1999), None, "bob")
            .unwrap();
        // Bob receives Alice's, plus a tampered request.
        let mut list = alice.public();
        let mut forged = list[0].clone();
        forged.body.title = "Autre".into();
        list.push(forged);
        bob.receive(list);
        let cat = Catalogue::in_memory().unwrap();
        let board = bob.board(&cat);
        assert_eq!(board.len(), 1);
        assert_eq!(board[0].by.len(), 2);
        assert!(board[0].mine);
        assert!(board[0].available.is_none());
        assert!(bob.fulfilled(&cat).is_empty());
        // Bob relays Alice's request to others.
        assert_eq!(bob.public().len(), 2);
        bob.withdraw("movie:603");
        assert_eq!(bob.public().len(), 1);
    }
}
