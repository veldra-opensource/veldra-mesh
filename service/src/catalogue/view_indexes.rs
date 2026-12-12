//! Catalogue list indexes, built in the background.
//!
//! The columns `adult`, `origin` and `added_at` are stored after `json`,
//! which contains the image: to read them, SQLite goes through the whole listing.
//! The counters and the catalogue list therefore re-read gigabytes
//! (20 s to several minutes on a large database). These indexes serve them
//! alone. Building them re-reads the whole database once (several minutes):
//! it is done on a separate connection, after startup, so as to never
//! block the service. Cut off midway (PC shutdown), it is redone at the
//! next startup.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

const INDEXES: &[(&str, &str)] = &[
    // `size_bytes` is read by the "same file published several times" rule
    // (`copies`) for every listing of the list: without it here, the
    // counters re-read every listing again. Replaces `fiches_vue` (see `OLD`).
    (
        "fiches_vue_taille",
        "CREATE INDEX IF NOT EXISTS fiches_vue_taille
             ON fiches(category, adult, added_at, id, origin, size_bytes)",
    ),
    (
        "fiches_par_id",
        "CREATE INDEX IF NOT EXISTS fiches_par_id ON fiches(id, adult, origin)",
    ),
    // Genres (subcategories): the listings of the genre are found by
    // their id, and sorted or filtered without re-reading the listing (see `search`).
    (
        "fiches_par_id_tri",
        "CREATE INDEX IF NOT EXISTS fiches_par_id_tri
             ON fiches(id, category, adult, added_at, year, size_bytes, title, origin)",
    ),
    // Count of this PC's listings per key (`own_publishers`), redone at the
    // start of each peer sync. Without this index it re-read the whole
    // database (85 s measured on 100,000 listings) while holding the catalogue: the
    // listing server no longer answered, and the relays that came to probe this
    // PC did not appear there in the Mesh.
    (
        "fiches_propres",
        "CREATE INDEX IF NOT EXISTS fiches_propres ON fiches(publisher, origin, demo)",
    ),
];

/// Indexes replaced by a larger one above, dropped once it is built.
const OLD: &[&str] = &["fiches_vue"];

/// Starts building the missing indexes on their own thread.
pub fn build_in_background(path: &Path) {
    let path = path.to_owned();
    let _ = std::thread::Builder::new()
        .name("index-catalogue".into())
        .spawn(move || {
            if let Err(e) = build(&path) {
                eprintln!("catalogue index: {e}");
            }
        });
}

pub(super) fn build(path: &PathBuf) -> rusqlite::Result<()> {
    let db = Connection::open(path)?;
    // The import or a peer may write at the same time: we wait our turn.
    db.busy_timeout(std::time::Duration::from_secs(120))?;
    let mut built = false;
    for (name, sql) in INDEXES {
        let exists: bool = db.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
            [name],
            |r| r.get(0),
        )?;
        if exists {
            continue;
        }
        let start = std::time::Instant::now();
        db.execute_batch(sql)?;
        eprintln!(
            "catalogue index {name} built in {} s",
            start.elapsed().as_secs()
        );
        built = true;
    }
    for name in OLD {
        db.execute_batch(&format!("DROP INDEX IF EXISTS {name}"))?;
    }
    if built {
        // Quick statistics (sample): without them, SQLite does not always choose
        // the new indexes.
        db.execute_batch("PRAGMA analysis_limit = 1000; ANALYZE fiches;")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::Catalogue;

    #[test]
    fn builds_the_indexes_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        build(&path).unwrap();
        build(&path).unwrap();
        let db = Connection::open(&path).unwrap();
        for (name, _) in INDEXES {
            let n: i64 = db
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    [name],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "{name}");
        }
    }

    /// Page of a genre: chosen on the indexes alone, whatever the sort.
    #[test]
    fn genre_page_without_reading_listings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        build(&path).unwrap();
        let db = Connection::open(&path).unwrap();
        for order in [
            "f.added_at DESC, f.rowid DESC",
            "f.title COLLATE NOCASE ASC",
            "f.year IS NULL, f.year DESC, f.title COLLATE NOCASE",
            "f.size_bytes DESC",
        ] {
            let sql = format!(
                "EXPLAIN QUERY PLAN SELECT f.rowid FROM fiches f
                 WHERE f.adult = 0 AND +f.category = 'film'
                   AND f.id IN (SELECT id FROM fiche_genres WHERE genre = 'drame')
                 ORDER BY {order} LIMIT 48 OFFSET 96"
            );
            let plan: Vec<String> = db
                .prepare(&sql)
                .unwrap()
                .query_map([], |r| r.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert!(
                plan.iter()
                    .any(|p| p.contains("COVERING INDEX fiches_par_id_tri")),
                "{order} : {plan:?}"
            );
        }
    }

    /// Counters of the catalogue, and of "Show › Others" with my keys:
    /// counted on the indexes alone. Testing `f.publisher`, or `f.size_bytes`
    /// for the copies, re-read every listing (minutes on a large database).
    #[test]
    fn counters_without_reading_listings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        build(&path).unwrap();
        let db = Connection::open(&path).unwrap();
        // No owner: the catalogue as it opens. "My listings" only reads my
        // few listings (multi-index OR), it is not checked here.
        for owner in [None, Some("autres")] {
            let a = crate::catalogue::filters::Advanced {
                owner: owner.map(Into::into),
                ..Default::default()
            };
            let (mut filters, mut args): (Vec<String>, Vec<rusqlite::types::Value>) = (
                vec![
                    "f.adult = 0".to_owned(),
                    veldra_core::catalogue_sql::HIDE_DEAD.into(),
                    veldra_core::catalogue_sql::hide_lesser(),
                ],
                vec![veldra_core::catalogue_sql::DOUBTFUL.into()],
            );
            crate::catalogue::filters::push_owner(
                &a,
                &["k1".into(), "k2".into()],
                &mut filters,
                &mut args,
            );
            let sql = format!(
                "EXPLAIN QUERY PLAN SELECT f.category, COUNT(*) FROM fiches f
                 WHERE {} GROUP BY f.category",
                filters.join(" AND ")
            );
            let plan: Vec<String> = db
                .prepare(&sql)
                .unwrap()
                .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                    r.get::<_, String>(3)
                })
                .unwrap()
                .map(Result::unwrap)
                .collect();
            // The main loop on `f` (first line) never re-reads the listing.
            assert!(
                plan[0].starts_with("SCAN f USING COVERING INDEX"),
                "{owner:?}: {plan:?}"
            );
        }
    }

    #[test]
    fn count_by_key_without_reading_listings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        build(&path).unwrap();
        let db = Connection::open(&path).unwrap();
        let plan: Vec<String> = db
            .prepare(
                "EXPLAIN QUERY PLAN SELECT publisher, COUNT(*) FROM fiches
                 WHERE origin != 'pair' AND demo = 0 GROUP BY publisher",
            )
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            plan.iter()
                .any(|p| p.contains("COVERING INDEX fiches_propres")),
            "{plan:?}"
        );
    }
}
