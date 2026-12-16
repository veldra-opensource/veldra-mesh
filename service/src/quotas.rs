//! Listing quotas per publishing key.
//!
//! A properly signed listing is no longer enough to enter the catalogue: each key
//! is entitled to a number of listings in total and per day. A key without proof of
//! work (brand new, or from an older version of Veldra Mesh) gets a
//! small quota; a key that presents a stamp (see
//! `veldra_core::key_work`) gets a quota that doubles with each bit. Publishing
//! a lot remains possible, but costs computation once per key: making
//! thousands of keys to flood the network is no longer free.
//!
//! This PC computes the stamp of its own keys itself, in proportion to what
//! it publishes, and attaches it to the listing pages it serves.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::catalogue::Catalogue;

/// Bits of the smallest recognized stamp, and the quotas it gives.
const BASE_BITS: u32 = if cfg!(test) { 6 } else { 20 };
/// Beyond that, no additional quota (10 million listings).
const MAX_BITS: u32 = if cfg!(test) { 10 } else { 30 };
/// Key without a stamp: total and per day.
const FREE_TOTAL: u64 = if cfg!(test) { 5 } else { 2_000 };
const FREE_DAILY: u64 = if cfg!(test) { 3 } else { 500 };
/// Key with a stamp of `BASE_BITS`: total, doubled for each additional bit.
const BASE_TOTAL: u64 = if cfg!(test) { 10 } else { 10_000 };
/// Brand-new unstamped keys accepted per day from one origin (address
/// block of the peer): a peer cannot bring a thousand made-up keys at once.
/// Not on a fresh install (no listing from peers yet), which receives the
/// whole catalogue on its first day.
const NEW_KEYS_PER_ORIGIN: u64 = if cfg!(test) { 5 } else { 100 };
/// A fresh install takes every key from its first peers for this long
/// (the whole catalogue arrives at once), then counts them per origin.
const COLD_WINDOW: u64 = 3600;
const DAY: u64 = 24 * 3600;

/// True if a key has paid at least the smallest recognized stamp.
pub fn stamped(bits: u32) -> bool {
    bits >= BASE_BITS
}

/// Listings a key can have on this PC, according to the bits of its stamp.
pub fn total(bits: u32) -> u64 {
    if bits < BASE_BITS {
        FREE_TOTAL
    } else {
        BASE_TOTAL << (bits.min(MAX_BITS) - BASE_BITS)
    }
}

/// New listings accepted per day for a key. Half of the total:
/// a newcomer gets in one day everything that a key of this PC publishes (`bits_for`
/// aims for double).
pub fn daily(bits: u32) -> u64 {
    if bits < BASE_BITS {
        FREE_DAILY
    } else {
        (total(bits) / 2).max(FREE_DAILY)
    }
}

/// Bits to aim for for a key of this PC that publishes `count` listings: enough to
/// publish at least twice as many before having to recompute.
pub fn bits_for(count: u64) -> u32 {
    let wanted = count.saturating_mul(2);
    (BASE_BITS..=MAX_BITS)
        .find(|b| total(*b) >= wanted)
        .unwrap_or(MAX_BITS)
}

/// Listings accepted today, per key (kept in memory: a restart
/// resets the day's counters, the total quota, however, stays).
#[derive(Default)]
pub struct Daily {
    seen: Mutex<HashMap<String, (u64, u64)>>,
    /// New keys brought today by each origin: (day, count).
    origins: Mutex<HashMap<String, (u64, u64)>>,
    /// Until when new keys are not counted per origin: the first
    /// `COLD_WINDOW` seconds of a fresh install (no peer listing yet when
    /// this service started receiving), 0 otherwise.
    cold_until: std::sync::OnceLock<u64>,
}

impl Daily {
    /// True if a new listing from `publisher` can enter the catalogue.
    /// To be called just before `insert`, then `accepted` if it went in.
    /// `origin`: who brought the listing (see `origin_of_addr`).
    pub fn admits(&self, cat: &Catalogue, publisher: &str, origin: &str, now: u64) -> bool {
        let bits = cat.key_work(publisher).ok().flatten().map_or(0, |(_, b)| b);
        let today = self.today(publisher, now);
        let Ok(held) = cat.count_by_publisher(publisher) else {
            return false;
        };
        if today >= daily(bits) || held >= total(bits) {
            return false;
        }
        if stamped(bits) {
            return true;
        }
        let cold_until = *self.cold_until.get_or_init(|| {
            if cat.has_peer_listings().unwrap_or(true) {
                0
            } else {
                now + COLD_WINDOW
            }
        });
        if held == 0 && now >= cold_until {
            return self.take_new_key(origin, now);
        }
        true
    }

    /// Counts a brand-new key brought by `origin`; false over the day's limit.
    fn take_new_key(&self, origin: &str, now: u64) -> bool {
        let Ok(mut origins) = self.origins.lock() else {
            return false;
        };
        let day = now / DAY;
        let entry = origins.entry(origin.to_owned()).or_insert((day, 0));
        if entry.0 != day {
            *entry = (day, 0);
        }
        if entry.1 >= NEW_KEYS_PER_ORIGIN {
            return false;
        }
        entry.1 += 1;
        if origins.len() > 10_000 {
            origins.retain(|_, (d, _)| *d == day);
        }
        true
    }

    pub fn accepted(&self, publisher: &str, now: u64) {
        if let Ok(mut seen) = self.seen.lock() {
            let day = now / DAY;
            let entry = seen.entry(publisher.to_owned()).or_insert((day, 0));
            if entry.0 != day {
                *entry = (day, 0);
            }
            entry.1 += 1;
            // No endless growth: we forget past days.
            if seen.len() > 100_000 {
                seen.retain(|_, (d, _)| *d == day);
            }
        }
    }

    fn today(&self, publisher: &str, now: u64) -> u64 {
        self.seen
            .lock()
            .ok()
            .and_then(|s| s.get(publisher).copied())
            .filter(|(day, _)| *day == now / DAY)
            .map_or(0, |(_, n)| n)
    }
}

/// Origin of a peer for the quotas: its /24 address block (a few
/// addresses of the same box or provider count as one).
/// Origin of a peer address: the Iroh node behind a local alias (all
/// aliases are on 127.0.0.1), otherwise the /24 block of its IP.
pub fn origin_of_addr(addr: std::net::SocketAddrV4) -> String {
    match crate::quic::alias_id(addr) {
        Some(id) => format!("iroh:{id}"),
        None => origin_of(*addr.ip()),
    }
}

pub fn origin_of(ip: std::net::Ipv4Addr) -> String {
    let [a, b, c, _] = ip.octets();
    format!("{a}.{b}.{c}")
}

/// Computes (outside the catalogue lock) the stamps that are missing for the keys of
/// this PC. A few seconds for a small sharer, a minute or two for
/// hundreds of thousands of listings, only once per tier.
pub fn refresh_own(catalogue: &Mutex<Catalogue>) {
    let todo: Vec<(String, u32)> = {
        let Ok(cat) = catalogue.lock() else { return };
        cat.own_publishers()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(publisher, count)| {
                let want = bits_for(count);
                let have = cat
                    .key_work(&publisher)
                    .ok()
                    .flatten()
                    .map_or(0, |(_, b)| b);
                (have < want).then_some((publisher, want))
            })
            .collect()
    };
    for (publisher, bits) in todo {
        if let Some(nonce) = veldra_core::key_work::mine(&publisher, bits) {
            if let Ok(cat) = catalogue.lock() {
                let _ = cat.record_key_work(&publisher, nonce);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_install_counts_new_keys_after_the_first_hour() {
        let cat = Catalogue::in_memory().unwrap();
        let daily = Daily::default();
        let t = 1_800_000_000;
        let key = |i: u32| format!("{i:064x}");
        // First hour of a fresh install: every new key is taken.
        assert!((0..20).all(|i| daily.admits(&cat, &key(i), "203.0.113", t)));
        // Afterwards, even with no peer listing yet, they are counted.
        let later = t + COLD_WINDOW;
        let taken = (100..120)
            .filter(|i| daily.admits(&cat, &key(*i), "203.0.113", later))
            .count();
        assert_eq!(taken as u64, NEW_KEYS_PER_ORIGIN);
    }

    #[test]
    fn quota_doubles_with_each_bit() {
        assert_eq!(total(0), FREE_TOTAL);
        assert_eq!(total(BASE_BITS - 1), FREE_TOTAL);
        assert_eq!(total(BASE_BITS), BASE_TOTAL);
        assert_eq!(total(BASE_BITS + 3), BASE_TOTAL * 8);
        assert_eq!(total(64), total(MAX_BITS));
        assert!(daily(0) < daily(BASE_BITS + 2));
    }

    #[test]
    fn target_tier_for_own_keys() {
        assert_eq!(bits_for(0), BASE_BITS);
        assert_eq!(bits_for(BASE_TOTAL / 2), BASE_BITS);
        assert_eq!(bits_for(BASE_TOTAL / 2 + 1), BASE_BITS + 1);
        assert_eq!(bits_for(u64::MAX), MAX_BITS);
    }

    #[test]
    fn daily_counter() {
        let d = Daily::default();
        let now = 10 * DAY + 5;
        for _ in 0..3 {
            d.accepted("k", now);
        }
        assert_eq!(d.today("k", now), 3);
        assert_eq!(d.today("k", now + DAY), 0);
        assert_eq!(d.today("autre", now), 0);
    }
}
