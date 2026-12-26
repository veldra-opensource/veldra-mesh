//! Listings left out of every search: dead torrents (`health`) and worse copies
//! of another listing (`copies`).
//!
//! Each count worked them out again, whatever the filter: on 55,000 listings
//! with 20,000 dead torrents, 80 of its 85 ms. With fifty people browsing, the
//! processor did little else (#260). Here the read connections share the set of
//! their rows, made at most every `COUNTS_STALE_OK`, and SQLite asks it
//! through the function `left_out(rowid)`.
//!
//! A listing that has just died, or a copy that has just arrived, can
//! thus stay on screen for that long, like the counts.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use rusqlite::functions::FunctionFlags;
use rusqlite::Connection;

use super::{copies, Catalogue};

/// Condition of a search on a connection where `refresh_left_out` is true.
pub(super) const NOT_LEFT_OUT: &str = "NOT left_out(f.rowid)";

/// The set the function `left_out` of one connection reads.
pub(super) type LeftOut = Arc<Mutex<Arc<HashSet<i64>>>>;

/// Adds the function `left_out(rowid)` to a read connection.
pub(super) fn register(db: &Connection) -> rusqlite::Result<LeftOut> {
    let set = LeftOut::default();
    let read = set.clone();
    db.create_scalar_function("left_out", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let row = ctx.get::<i64>(0)?;
        Ok(read
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&row))
    })?;
    Ok(set)
}

impl Catalogue {
    /// Brings the set of this connection up to date. False when there is none
    /// (not a read connection): the search then uses the conditions themselves.
    pub(super) fn refresh_left_out(&self) -> rusqlite::Result<bool> {
        let (Some(set), Some(shared)) = (&self.left_out, &self.shared) else {
            return Ok(false);
        };
        let rows = shared.rows.get("left_out", || {
            self.db
                .prepare(&format!(
                    "SELECT f.rowid FROM fiches f WHERE NOT ({} AND {})",
                    veldra_core::catalogue_sql::HIDE_DEAD,
                    copies::hide_lesser_bulk_sql()
                ))?
                .query_map([copies::doubtful_arg()], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()
                .map(Arc::new)
        })?;
        *set.lock().unwrap_or_else(|e| e.into_inner()) = rows;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::SearchQuery;
    use crate::testdata;

    #[test]
    fn a_reader_shows_the_same_listings() {
        let mut c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        // A dead torrent, and a copy of another listing with fewer sources.
        c.db.execute_batch(
            "UPDATE fiches SET origin = 'pair';
             INSERT OR REPLACE INTO torrent_health (hash, alive_at, checked_at, peers, misses, hidden)
             SELECT id, 0, 1, 0, 9, 1 FROM fiches ORDER BY id LIMIT 1;
             INSERT INTO fiche_hashes (hash, id) SELECT hash, hash FROM torrent_health;
             UPDATE fiches SET size_bytes = 1234 WHERE id IN (SELECT id FROM fiches ORDER BY id DESC LIMIT 2);
             UPDATE fiche_search SET name = 'same' WHERE id IN (SELECT id FROM fiches ORDER BY id DESC LIMIT 2);",
        )
        .unwrap();
        let found = |c: &Catalogue, query: &str| {
            let q = SearchQuery {
                query: query.into(),
                limit: 96,
                ..Default::default()
            };
            let r = c.search(&q).unwrap();
            let ids: Vec<String> = r.items.into_iter().map(|i| i.id).collect();
            (ids, r.total, r.counts)
        };
        let all: u32 =
            c.db.query_row("SELECT COUNT(*) FROM fiches", [], |r| r.get(0))
                .unwrap();
        assert!(!c.refresh_left_out().unwrap());
        let usual = found(&c, "");
        assert_eq!(usual.1, all - 2);
        c.shared = Some(Arc::default());
        c.left_out = Some(register(&c.db).unwrap());
        assert!(c.refresh_left_out().unwrap());
        assert_eq!(found(&c, ""), usual);
    }
}
