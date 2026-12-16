//! Catalogue side of the network health (#237): how many listings have a
//! source, per category, how many sharers are trusted, what arrived in the
//! last day and what this PC shares alone. Read on a reading connection,
//! a few times an hour (see `crate::network_health`).

use serde::Serialize;

use super::{reputation, Catalogue};

/// A torrent seen with a source less than this ago counts as alive.
pub const ALIVE_FOR: u64 = 7 * 24 * 3600;
const DAY: u64 = 24 * 3600;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct CategoryHealth {
    pub category: String,
    pub total: u64,
    pub alive: u64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct CatalogueHealth {
    pub listings: u64,
    pub alive: u64,
    pub categories: Vec<CategoryHealth>,
    /// Sharers ranked "Reliable" or "Very reliable".
    pub trusted_sharers: u64,
    pub new_day: u64,
    /// Of `new_day`, listings from Archive.org.
    pub new_day_archive: u64,
    /// Listings currently masked by the users' votes (#229).
    pub masked_by_vote: u64,
    /// Listings published from this PC.
    pub mine: u64,
    /// Of `mine`, listings nobody else is seen sharing.
    pub mine_alone: u64,
}

/// "Alive" for a listing `f`: Archive.org (web seed) and this PC's own
/// listings always, the others when a source was seen recently.
const ALIVE_SQL: &str = "(f.origin IN ('archive', 'moi') OR EXISTS (
        SELECT 1 FROM fiche_hashes h JOIN torrent_health t ON t.hash = h.hash
        WHERE h.id = f.id AND t.alive_at >= ?1))";

impl Catalogue {
    pub fn network_health(&self, now: u64) -> rusqlite::Result<CatalogueHealth> {
        let since = now.saturating_sub(ALIVE_FOR) as i64;
        let mut out = CatalogueHealth::default();
        {
            let mut stmt = self.db.prepare(&format!(
                "SELECT f.category, COUNT(*), SUM({ALIVE_SQL})
                 FROM fiches f WHERE f.demo = 0 AND f.adult = 0
                 GROUP BY f.category ORDER BY COUNT(*) DESC"
            ))?;
            let rows = stmt.query_map([since], |r| {
                Ok(CategoryHealth {
                    category: r.get(0)?,
                    total: r.get::<_, i64>(1)? as u64,
                    alive: r.get::<_, Option<i64>>(2)?.unwrap_or(0) as u64,
                })
            })?;
            for row in rows {
                let row = row?;
                out.listings += row.total;
                out.alive += row.alive;
                out.categories.push(row);
            }
        }
        {
            let mut stmt = self
                .db
                .prepare("SELECT score, weight FROM publisher_reputation")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)))?;
            for row in rows {
                let (score, weight) = row?;
                if matches!(reputation::rank(score, weight), "fiable" | "tres_fiable") {
                    out.trusted_sharers += 1;
                }
            }
        }
        let day = now.saturating_sub(DAY) as i64;
        (out.new_day, out.new_day_archive) = self.db.query_row(
            "SELECT COUNT(*), COALESCE(SUM(origin = 'archive'), 0) FROM fiches
             WHERE added_at >= ?1 AND demo = 0",
            [day],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
        )?;
        out.masked_by_vote = self
            .db
            .query_row("SELECT COUNT(*) FROM fiches_removed", [], |r| {
                r.get::<_, i64>(0)
            })? as u64;
        (out.mine, out.mine_alone) = self.db.query_row(
            "SELECT COUNT(*), COALESCE(SUM(NOT EXISTS (
                 SELECT 1 FROM fiche_hashes h JOIN torrent_health t ON t.hash = h.hash
                 WHERE h.id = f.id AND MAX(t.peers, t.reported_peers) > 1)), 0)
             FROM fiches f WHERE f.origin = 'moi'",
            [],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
        )?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_alive_listings_per_category() {
        let c = Catalogue::in_memory().unwrap();
        let seeded = crate::testdata::seed(&c).unwrap() as u64;
        let now = crate::import::text::now();
        let before = c.network_health(now).unwrap();
        assert!(before.listings > 0 && before.listings <= seeded);
        assert_eq!(
            before.categories.iter().map(|c| c.total).sum::<u64>(),
            before.listings
        );

        // A peer listing with a source seen an hour ago becomes alive.
        let (_, sample) = c.since(0, 1).unwrap().remove(0);
        let key = veldra_core::Identity::generate();
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let mut body = sample.body.clone();
        body.title = "Health probe".into();
        body.magnet = Some(format!("magnet:?xt=urn:btih:{hash}"));
        body.publisher = key.public_key_hex();
        c.insert(&body.sign(&key).unwrap(), "pair").unwrap();
        let added = c.network_health(now).unwrap();
        assert_eq!(added.listings, before.listings + 1);
        assert_eq!(added.alive, before.alive);
        assert_eq!(added.new_day, before.new_day + 1);

        c.record_check(hash, 3, now - 3600).unwrap();
        let alive = c.network_health(now).unwrap();
        assert_eq!(alive.alive, before.alive + 1);
        // A source seen long ago no longer counts.
        let later = c.network_health(now + ALIVE_FOR + 3600).unwrap();
        assert_eq!(later.alive, before.alive);
        assert_eq!(later.new_day, 0);
    }
}
