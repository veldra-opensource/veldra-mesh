//! Purge of dead torrents: a listing whose torrent has had no source at all
//! for `DEAD_AFTER` (7 days, chosen by the maintainer on 23/12) is deleted
//! from the catalogue, and its fingerprint is remembered so that it never
//! comes back, neither from a peer nor from an import. A new torrent (other
//! fingerprint) comes in as usual.
//!
//! "No source" means measured: only probes of this PC count (see `health`),
//! at least `MIN_PROBES` of them, all empty, the first and the last
//! `DEAD_AFTER` apart. A PC that was off or offline has no probe, so it
//! purges nothing. The user's own listings, demo and "prive" listings (never
//! probed) and torrents present in the engine (downloads, shares) are never
//! purged.

use rusqlite::{params, OptionalExtension};

use super::Catalogue;

/// Time without any source before the purge.
pub const DEAD_AFTER: u64 = 7 * 24 * 3600;
/// Empty probes required (a hidden listing is probed twice a day).
const MIN_PROBES: u32 = 3;
/// Listings purged at most per round, every 10 minutes (the first rounds
/// on a big catalogue take a few hours).
const PER_ROUND: u32 = 100;
/// Most of the probed torrents (in %) that may die in one wave before the
/// purge stops.
const MAX_DEAD_SHARE: i64 = 60;
/// Wait after a purge before a peer's "alive" brings a torrent back: right
/// away the first time, then 7, 30 and 90 days.
const REVIVE_AFTER: [u64; 4] = [0, 7 * 24 * 3600, 30 * 24 * 3600, 90 * 24 * 3600];
/// A wave of deaths: torrents that went empty within the last 30 days.
const WAVE: u64 = 30 * 24 * 3600;

impl Catalogue {
    pub(super) fn init_purge(&self) -> rusqlite::Result<()> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS dead_torrents (
                 hash TEXT PRIMARY KEY,
                 at INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS revived_torrents (
                 hash TEXT PRIMARY KEY,
                 times INTEGER NOT NULL DEFAULT 0
             ) WITHOUT ROWID;",
        )
    }

    /// Was this torrent purged as dead?
    pub fn is_dead_torrent(&self, hash: &str) -> rusqlite::Result<bool> {
        self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM dead_torrents WHERE hash = ?1)",
            [hash.to_lowercase()],
            |r| r.get(0),
        )
    }

    /// The user publishes this torrent themselves: it may come back.
    pub(super) fn forget_dead_torrent(&self, hash: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "DELETE FROM dead_torrents WHERE hash = ?1",
            [hash.to_lowercase()],
        )?;
        self.torrent_alive(hash)
    }

    /// Listings dead for `DEAD_AFTER` (identifier, fingerprint), at most
    /// `PER_ROUND`. A read: call it on a read connection (`Readers::heavy`).
    pub fn dead_listings(&self, now: u64) -> rusqlite::Result<Vec<(String, String)>> {
        let mut stmt = self.db.prepare_cached(&format!(
            "SELECT f.id, h.hash FROM torrent_health t
             JOIN fiche_hashes h ON h.hash = t.hash
             JOIN fiches f ON f.id = h.id
             WHERE {DEAD} AND f.origin NOT IN ('moi', 'archive') AND f.demo = 0
               AND NOT EXISTS (SELECT 1 FROM json_each(f.json, '$.tags')
                               WHERE value = 'prive')
             LIMIT ?4"
        ))?;
        let rows = stmt.query_map(
            params![MIN_PROBES, DEAD_AFTER as i64, now as i64, PER_ROUND],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        rows.collect()
    }

    /// May the purge run? Not if this PC saw no torrent with peers for
    /// `DEAD_AFTER` (its probes say nothing then), nor if most of the
    /// probed torrents died in the same wave (`MAX_DEAD_SHARE` of them went
    /// empty within the last `WAVE`): that is a broken network or a bug, not
    /// a catalogue that died, and the purge waits until they were checked
    /// empty for much longer. Torrents empty for longer than `WAVE` (an old
    /// catalogue) do not count, so they never stop the purge for good.
    pub fn purge_allowed(&self, now: u64) -> rusqlite::Result<bool> {
        let (probed, alive): (i64, i64) = self.db.query_row(
            "SELECT count(*), coalesce(sum(peers > 0 AND checked_at >= ?1), 0)
             FROM torrent_health WHERE checked_at > 0",
            [now.saturating_sub(DEAD_AFTER) as i64],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if alive == 0 {
            eprintln!("catalogue: purge skipped, no torrent seen with peers this week");
            return Ok(false);
        }
        let together: i64 = self.db.query_row(
            &format!(
                "SELECT count(*) FROM torrent_health t
                 WHERE {DEAD} AND t.empty_since >= ?3 - ?4"
            ),
            params![MIN_PROBES, DEAD_AFTER as i64, now as i64, WAVE as i64],
            |r| r.get(0),
        )?;
        if together * 100 > probed * MAX_DEAD_SHARE {
            eprintln!(
                "catalogue: purge skipped, {together} of {probed} torrents went empty in the last 30 days"
            );
            return Ok(false);
        }
        Ok(true)
    }

    /// A peer's own probe saw sources after this torrent was purged: the
    /// purge may have been wrong, so its listings may come back. This PC
    /// probes them again first, and its probe alone decides whether they are
    /// shown (see `health`). The first time right away, then only after a
    /// wait that grows (`REVIVE_AFTER`): a peer lying "alive" right after
    /// each purge can't bring it back again and again, nor use up the
    /// chances of the honest ones. A probe of this PC with sources clears
    /// the count (`torrent_alive`).
    pub(super) fn revive_dead_torrent(&self, hash: &str, seen_at: u64) -> rusqlite::Result<bool> {
        let hash = hash.to_lowercase();
        let times: u32 = self
            .db
            .query_row(
                "SELECT times FROM revived_torrents WHERE hash = ?1",
                [&hash],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let wait = REVIVE_AFTER[(times as usize).min(REVIVE_AFTER.len() - 1)];
        let n = self.db.execute(
            "DELETE FROM dead_torrents WHERE hash = ?1 AND at + ?3 < ?2",
            params![hash, seen_at as i64, wait as i64],
        )?;
        if n > 0 {
            self.db.execute(
                "INSERT INTO revived_torrents (hash, times) VALUES (?1, 1)
                 ON CONFLICT(hash) DO UPDATE SET times = times + 1",
                [&hash],
            )?;
            // The purge deleted its health: without this row the listing
            // would show at once, and would never be probed as long as peers
            // say "alive". Hidden as after a first empty probe, it is among
            // the next ones probed (`health_todo`).
            self.db.execute(
                "INSERT OR IGNORE INTO torrent_health (hash, misses, hidden) VALUES (?1, 1, 1)",
                [&hash],
            )?;
        }
        Ok(n > 0)
    }

    /// This PC saw sources: the torrent is alive, its past returns are
    /// forgotten.
    pub(super) fn torrent_alive(&self, hash: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "DELETE FROM revived_torrents WHERE hash = ?1",
            [hash.to_lowercase()],
        )?;
        Ok(())
    }

    /// Deletes listing `id` and remembers its torrent `hash` as dead, if the
    /// torrent is still dead (a source may have come back since the read).
    /// Returns the number of listings deleted.
    pub fn purge_dead(&self, id: &str, hash: &str, now: u64) -> rusqlite::Result<usize> {
        let still: bool = self.db.query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM torrent_health t WHERE t.hash = ?4 AND {DEAD})"),
            params![MIN_PROBES, DEAD_AFTER as i64, now as i64, hash],
            |r| r.get(0),
        )?;
        if !still {
            return Ok(0);
        }
        self.db.execute(
            "INSERT OR REPLACE INTO dead_torrents (hash, at) VALUES (?1, ?2)",
            params![hash, now as i64],
        )?;
        let n = self.remove_id(id)?;
        // Several listings may carry this torrent: its health stays until the
        // last one is gone, otherwise the others would no longer count as dead
        // and would show again.
        self.db.execute(
            "DELETE FROM torrent_health WHERE hash = ?1
               AND NOT EXISTS (SELECT 1 FROM fiche_hashes WHERE hash = ?1)",
            [hash],
        )?;
        Ok(n)
    }
}

/// "Dead" condition on `torrent_health` (?1 empty probes required, ?2
/// `DEAD_AFTER`, ?3 now).
const DEAD: &str = "t.misses >= ?1 AND t.empty_since > 0
     AND t.checked_at - t.empty_since >= ?2 AND t.checked_at <= ?3";

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 2_000_000_000;
    const DAY: u64 = 24 * 3600;

    fn listing(c: &Catalogue, title: &str, hash: &str, origin: &str) -> veldra_core::listing::Listing {
        let (_, sample) = c.since(0, 1).unwrap().remove(0);
        let key = veldra_core::Identity::generate();
        let mut body = sample.body.clone();
        body.title = title.into();
        body.magnet = Some(format!("magnet:?xt=urn:btih:{hash}"));
        body.publisher = key.public_key_hex();
        let l = body.sign(&key).unwrap();
        c.insert(&l, origin).unwrap();
        l
    }

    fn setup() -> (Catalogue, String, veldra_core::listing::Listing) {
        let c = Catalogue::in_memory().unwrap();
        crate::testdata::seed(&c).unwrap();
        let hash = "0123456789abcdef0123456789abcdef01234567".to_owned();
        let l = listing(&c, "Torrent mort", &hash, "pair");
        (c, hash, l)
    }

    /// Empty probes twice a day from `from` for `days` days.
    fn empty_for(c: &Catalogue, hash: &str, from: u64, days: u64) {
        let mut t = from;
        while t <= from + days * DAY {
            c.record_check(hash, 0, t).unwrap();
            t += DAY / 2;
        }
    }

    /// What the service does every round (see `crate::health`).
    fn purge(c: &Catalogue, now: u64, keep: impl Fn(&str) -> bool) -> usize {
        let found = c.dead_listings(now).unwrap();
        found
            .iter()
            .filter(|(_, h)| !keep(h))
            .map(|(id, h)| c.purge_dead(id, h, now).unwrap())
            .sum()
    }

    #[test]
    fn no_live_torrent_this_week_or_most_dead_at_once_purges_nothing() {
        let (c, hash, _) = setup();
        empty_for(&c, &hash, NOW - 8 * DAY, 8);
        assert_eq!(c.dead_listings(NOW).unwrap().len(), 1);
        // Nothing seen alive by this PC this week: its probes say nothing.
        assert!(!c.purge_allowed(NOW).unwrap());
        // One live torrent next to one dead: half of them, allowed.
        let alive = "1111111111111111111111111111111111111111";
        listing(&c, "Vivant", alive, "pair");
        c.record_check(alive, 3, NOW - DAY).unwrap();
        assert!(c.purge_allowed(NOW).unwrap());
        // Two more dead at once: 3 out of 4, too many.
        for h in ["2222222222222222222222222222222222222222", "3333333333333333333333333333333333333333"] {
            listing(&c, "Mort aussi", h, "pair");
            empty_for(&c, h, NOW - 8 * DAY, 8);
        }
        assert!(!c.purge_allowed(NOW).unwrap());
        // Still stopped days later: the wave must be checked empty much longer.
        c.record_check(alive, 3, NOW + 4 * DAY).unwrap();
        assert!(!c.purge_allowed(NOW + 5 * DAY).unwrap());
        // Empty for over 30 days (an old catalogue): no longer a wave.
        c.record_check(alive, 3, NOW + 22 * DAY).unwrap();
        for h in [hash.as_str(), "2222222222222222222222222222222222222222", "3333333333333333333333333333333333333333"] {
            c.record_check(h, 0, NOW + 22 * DAY).unwrap();
        }
        assert!(c.purge_allowed(NOW + 23 * DAY).unwrap());
    }

    #[test]
    fn a_peer_seeing_sources_after_the_purge_lets_it_back() {
        let (c, hash, l) = setup();
        empty_for(&c, &hash, NOW - 8 * DAY, 8);
        assert_eq!(purge(&c, NOW, |_| false), 1);
        let obs = |n, t| crate::catalogue::health::Observation { h: hash.clone(), n, t };
        // Older news, or "no source": still refused.
        c.record_reports(&[obs(4, NOW - DAY), obs(0, NOW + 60)], NOW + 120).unwrap();
        assert!(c.is_dead_torrent(&hash).unwrap());
        c.record_reports(&[obs(4, NOW + 60)], NOW + 120).unwrap();
        assert!(!c.is_dead_torrent(&hash).unwrap());
        c.insert(&l, "pair").unwrap();
        assert!(c.get(&l.id()).unwrap().is_some());
        // Hidden until this PC has probed it, even if peers keep saying "alive".
        c.record_reports(&[obs(4, NOW + 120)], NOW + 120).unwrap();
        assert!(c.is_hidden(&l.id()).unwrap());
        assert!(c.health_todo(NOW + 120, 100).unwrap().contains(&hash));
        // A liar right after each purge: the second time it waits 7 days.
        empty_for(&c, &hash, NOW + DAY, 8);
        let again = NOW + 10 * DAY;
        assert_eq!(purge(&c, again, |_| false), 1);
        c.record_reports(&[obs(4, again + 60)], again + 120).unwrap();
        assert!(c.is_dead_torrent(&hash).unwrap());
        let later = again + 8 * DAY;
        c.record_reports(&[obs(4, later)], later).unwrap();
        assert!(!c.is_dead_torrent(&hash).unwrap());
        // Sources seen by this PC: the count starts again.
        c.insert(&l, "pair").unwrap();
        assert!(c.is_hidden(&l.id()).unwrap());
        c.record_check(&hash, 3, later + 60).unwrap();
        assert!(!c.is_hidden(&l.id()).unwrap());
        empty_for(&c, &hash, later + DAY, 8);
        let third = later + 10 * DAY;
        assert_eq!(purge(&c, third, |_| false), 1);
        c.record_reports(&[obs(4, third + 60)], third + 120).unwrap();
        assert!(!c.is_dead_torrent(&hash).unwrap(), "de nouveau tout de suite");
    }

    #[test]
    fn dead_for_seven_days_is_purged_and_never_comes_back() {
        let (c, hash, l) = setup();
        let start = NOW - 7 * DAY;
        empty_for(&c, &hash, start, 6);
        assert_eq!(purge(&c, NOW, |_| false), 0, "6 jours : gardée");
        empty_for(&c, &hash, start + 6 * DAY + DAY / 2, 1);
        assert_eq!(purge(&c, NOW + DAY, |_| false), 1);
        assert!(c.get(&l.id()).unwrap().is_none());
        assert!(c.is_dead_torrent(&hash).unwrap());
        // A peer sends it again: refused.
        assert!(c.insert(&l, "pair").is_err());
        assert!(c.get(&l.id()).unwrap().is_none());
        // Another torrent comes in as usual.
        listing(&c, "Nouveau", "89abcdef0123456789abcdef0123456789abcdef", "pair");
    }

    #[test]
    fn every_listing_of_a_dead_torrent_is_purged() {
        let (c, hash, l) = setup();
        let copy = listing(&c, "Même torrent, autre Veldra", &hash, "pair");
        let own = listing(&c, "Mon partage du même torrent", &hash, "moi");
        empty_for(&c, &hash, NOW - 8 * DAY, 8);
        assert_eq!(purge(&c, NOW, |_| false), 2);
        assert!(c.get(&l.id()).unwrap().is_none());
        assert!(c.get(&copy.id()).unwrap().is_none());
        assert!(c.get(&own.id()).unwrap().is_some(), "ma fiche reste");
        assert!(c.is_dead_torrent(&hash).unwrap());
    }

    #[test]
    fn a_source_seen_resets_the_count() {
        let (c, hash, l) = setup();
        let start = NOW - 10 * DAY;
        empty_for(&c, &hash, start, 5);
        c.record_check(&hash, 2, start + 5 * DAY + 3600).unwrap();
        empty_for(&c, &hash, start + 6 * DAY, 4);
        assert_eq!(purge(&c, NOW, |_| false), 0);
        assert!(c.get(&l.id()).unwrap().is_some());
    }

    #[test]
    fn pc_off_or_few_probes_purges_nothing() {
        let (c, hash, l) = setup();
        // Two empty probes 30 days apart (PC off in between): not enough.
        c.record_check(&hash, 0, NOW - 30 * DAY).unwrap();
        c.record_check(&hash, 0, NOW).unwrap();
        assert_eq!(purge(&c, NOW, |_| false), 0);
        // Never probed: nothing.
        let other = "1111111111111111111111111111111111111111";
        let l2 = listing(&c, "Jamais vérifiée", other, "pair");
        assert_eq!(purge(&c, NOW + 30 * DAY, |_| false), 0);
        assert!(c.get(&l.id()).unwrap().is_some());
        assert!(c.get(&l2.id()).unwrap().is_some());
    }

    #[test]
    fn empty_probes_from_before_the_update_never_count() {
        let (c, hash, l) = setup();
        let alive = "1111111111111111111111111111111111111111";
        listing(&c, "Vivant", alive, "pair");
        // A database from 0.3.19: many empty probes, the last one long ago.
        empty_for(&c, &hash, NOW - 60 * DAY, 30);
        c.db.execute_batch("ALTER TABLE torrent_health DROP COLUMN empty_since")
            .unwrap();
        c.init_health().unwrap();
        assert!(c.is_hidden(&l.id()).unwrap(), "stays hidden");
        // The first probes after the update delete nothing…
        for t in [NOW, NOW + DAY / 2, NOW + 6 * DAY] {
            c.record_check(alive, 3, t).unwrap();
            c.record_check(&hash, 0, t).unwrap();
            assert!(c.is_hidden(&l.id()).unwrap());
            assert_eq!(purge(&c, t, |_| false), 0);
        }
        // …a whole week of empty probes does. Opening again changes nothing.
        c.init_health().unwrap();
        c.record_check(&hash, 0, NOW + 7 * DAY).unwrap();
        assert_eq!(purge(&c, NOW + 7 * DAY, |_| false), 1);
    }

    #[test]
    fn downloads_shares_and_own_listings_are_kept() {
        let (c, hash, l) = setup();
        empty_for(&c, &hash, NOW - 8 * DAY, 8);
        assert_eq!(purge(&c, NOW, |h| h == hash), 0, "téléchargé ici");
        assert!(c.get(&l.id()).unwrap().is_some());
        let mine = "2222222222222222222222222222222222222222";
        let own = listing(&c, "Mon partage", mine, "moi");
        empty_for(&c, mine, NOW - 8 * DAY, 8);
        assert_eq!(purge(&c, NOW, |h| h == hash), 0);
        assert!(c.get(&own.id()).unwrap().is_some());
    }

    #[test]
    fn the_user_can_publish_a_purged_torrent_again() {
        let (c, hash, l) = setup();
        empty_for(&c, &hash, NOW - 8 * DAY, 8);
        assert_eq!(purge(&c, NOW, |_| false), 1);
        listing(&c, "Je le repartage", &hash, "moi");
        assert!(!c.is_dead_torrent(&hash).unwrap());
        c.insert(&l, "pair").unwrap();
    }
}
