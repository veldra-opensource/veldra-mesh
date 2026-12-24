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
    // The catalogue list and its counters, read on these indexes alone:
    // every column a list filter or sort tests (`size_bytes` also for the
    // "same file published several times" rule, `copies`). Through a narrow
    // index, SQLite re-read each listing, image included: 20 s to 90 s cold
    // for "Others", "My listings", a size or year range, "My sources" on a
    // 6 GB catalogue (#217). One per order of the list: by category, by
    // date, by title, by size. They replace `OLD`.
    (
        "fiches_liste",
        "CREATE INDEX IF NOT EXISTS fiches_liste
             ON fiches(category, adult, added_at, id, origin, size_bytes, year, has_image, title)",
    ),
    (
        "fiches_liste_date",
        "CREATE INDEX IF NOT EXISTS fiches_liste_date
             ON fiches(added_at, adult, category, id, origin, size_bytes, year, has_image, title)",
    ),
    (
        "fiches_liste_titre",
        "CREATE INDEX IF NOT EXISTS fiches_liste_titre
             ON fiches(title COLLATE NOCASE, adult, category, added_at, id, origin, size_bytes, year, has_image)",
    ),
    (
        "fiches_liste_taille",
        "CREATE INDEX IF NOT EXISTS fiches_liste_taille
             ON fiches(size_bytes, adult, category, added_at, id, origin, year, has_image)",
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

/// Narrow indexes replaced by the list indexes above, dropped once they are
/// built: SQLite chose them for the date order and re-read every listing.
const OLD: &[&str] = &["fiches_vue", "fiches_added", "fiches_category_added"];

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

/// Attempts per index before giving up until the next startup. The service
/// writes all the time (import, peers): a build can lose the write slot to
/// them, so it waits and tries again instead of stopping (#223).
const ATTEMPTS: u32 = 12;

/// Wait between two attempts.
const RETRY_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

pub(super) fn build(path: &PathBuf) -> rusqlite::Result<()> {
    build_with(path, std::time::Duration::from_secs(120), RETRY_WAIT)
}

fn build_with(
    path: &PathBuf,
    busy: std::time::Duration,
    wait: std::time::Duration,
) -> rusqlite::Result<()> {
    let db = Connection::open(path)?;
    // The import or a peer may write at the same time: we wait our turn.
    db.busy_timeout(busy)?;
    let mut built = false;
    let mut missing = 0;
    for (name, sql) in INDEXES {
        if exists(&db, name)? {
            continue;
        }
        let start = std::time::Instant::now();
        let mut attempt = 1;
        loop {
            match db.execute_batch(sql) {
                Ok(()) => {
                    eprintln!(
                        "catalogue index {name} built in {} s",
                        start.elapsed().as_secs()
                    );
                    built = true;
                    break;
                }
                Err(e) if attempt < ATTEMPTS => {
                    eprintln!("catalogue index {name}: attempt {attempt} failed: {e}");
                    attempt += 1;
                    std::thread::sleep(wait);
                }
                Err(e) => {
                    // The next indexes are still worth building.
                    eprintln!("catalogue index {name}: given up until next startup: {e}");
                    missing += 1;
                    break;
                }
            }
        }
    }
    // The old indexes only go once every list order has its own index:
    // without them, the orders still missing would re-read every listing.
    if missing == 0 {
        for name in OLD {
            db.execute_batch(&format!("DROP INDEX IF EXISTS {name}"))?;
        }
    }
    if built || !analysed(&db) {
        // Quick statistics (sample): without them, SQLite does not always choose
        // the new indexes. Also redone when an earlier build stopped before it
        // (#223: old statistics, the planner kept the old indexes).
        db.execute_batch("PRAGMA analysis_limit = 1000; ANALYZE fiches;")?;
    }
    Ok(())
}

/// Whether every list index is there, with its statistics: before them, SQLite
/// may still choose a narrow index and re-read every listing.
pub(super) fn ready(db: &Connection) -> rusqlite::Result<bool> {
    for (name, _) in INDEXES {
        if !exists(db, name)? {
            return Ok(false);
        }
    }
    Ok(analysed(db))
}

fn exists(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
        [name],
        |r| r.get(0),
    )
}

/// Whether the statistics know the list index (no `sqlite_stat1` at all
/// counts as not analysed).
fn analysed(db: &Connection) -> bool {
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_stat1 WHERE idx = 'fiches_liste')",
        [],
        |r| r.get(0),
    )
    .unwrap_or(false)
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

    /// An index left out by an earlier, interrupted build is built at the
    /// next run, the old indexes stay until then, and the statistics are
    /// refreshed even when nothing new is built (#223).
    #[test]
    fn finishes_an_interrupted_build() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        build(&path).unwrap();
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch(
                "DROP INDEX fiches_liste_titre;
                 CREATE INDEX fiches_vue ON fiches(category);
                 DELETE FROM sqlite_stat1;
                 INSERT INTO sqlite_stat1 VALUES ('fiches', 'fiches_vue', '18365 2041');",
            )
            .unwrap();
            assert!(!exists(&db, "fiches_liste_titre").unwrap());
        }
        build(&path).unwrap();
        let db = Connection::open(&path).unwrap();
        assert!(exists(&db, "fiches_liste_titre").unwrap());
        assert!(!exists(&db, "fiches_vue").unwrap());
        let stale: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM sqlite_stat1 WHERE stat LIKE '18365%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stale, 0, "old statistics left");
    }

    /// A busy database makes the build wait and try again, not stop.
    #[test]
    fn waits_for_a_busy_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let p = path.clone();
        let builder = std::thread::spawn(move || {
            build_with(
                &p,
                std::time::Duration::from_millis(50),
                std::time::Duration::from_millis(100),
            )
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        writer.execute_batch("COMMIT").unwrap();
        builder.join().unwrap().unwrap();
        let db = Connection::open(&path).unwrap();
        for (name, _) in INDEXES {
            assert!(exists(&db, name).unwrap(), "{name}");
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

    /// The catalogue list and its counters, with each filter that used to
    /// re-read every listing (#217), in each order: walked on a list index
    /// alone, never through the listings themselves.
    #[test]
    fn list_without_reading_listings() {
        use crate::catalogue::filters::{push, push_owner, Advanced};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        build(&path).unwrap();
        let db = Connection::open(&path).unwrap();
        let cases: Vec<(&str, Advanced)> = vec![
            ("none", Advanced::default()),
            (
                "others",
                Advanced {
                    owner: Some("autres".into()),
                    ..Default::default()
                },
            ),
            (
                "mine",
                Advanced {
                    owner: Some("moi".into()),
                    ..Default::default()
                },
            ),
            (
                "my sources",
                Advanced {
                    origins: vec!["perso".into()],
                    ..Default::default()
                },
            ),
            (
                "peers",
                Advanced {
                    origins: vec!["pair".into()],
                    ..Default::default()
                },
            ),
            (
                "2-8 GB",
                Advanced {
                    size_min_mb: Some(2048),
                    size_max_mb: Some(8192),
                    ..Default::default()
                },
            ),
            (
                "with image",
                Advanced {
                    with_image: true,
                    ..Default::default()
                },
            ),
        ];
        let plan = |sql: &str, args: &[rusqlite::types::Value]| -> Vec<String> {
            db.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap()
                .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                    r.get::<_, String>(3)
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        for (name, a) in &cases {
            for years in [false, true] {
                let mut filters = vec![
                    "f.adult = 0".to_owned(),
                    veldra_core::catalogue_sql::HIDE_DEAD.into(),
                    veldra_core::catalogue_sql::hide_lesser(),
                ];
                let mut args: Vec<rusqlite::types::Value> =
                    vec![veldra_core::catalogue_sql::DOUBTFUL.into()];
                push(a, 0, &mut filters, &mut args);
                push_owner(a, &["k1".into(), "k2".into()], &mut filters, &mut args);
                if years {
                    // As `Catalogue::search` writes a year range.
                    filters.push("+f.year >= ?".into());
                    filters.push("+f.year <= ?".into());
                    args.extend([2010.into(), 2019.into()]);
                }
                let w = filters.join(" AND ");
                let mut queries = vec![(
                    "counters".to_owned(),
                    format!(
                        "SELECT f.category, COUNT(*) FROM fiches f WHERE {w} GROUP BY f.category"
                    ),
                )];
                for order in [
                    "f.added_at DESC, f.rowid DESC",
                    "f.title COLLATE NOCASE ASC",
                    "f.size_bytes DESC",
                ] {
                    queries.push((
                        order.to_owned(),
                        format!("SELECT f.rowid FROM fiches f WHERE {w} ORDER BY {order} LIMIT 48"),
                    ));
                }
                for (what, sql) in queries {
                    let p = plan(&sql, &args);
                    // The main loop on `f` (first line) never re-reads the listing.
                    assert!(
                        (p[0].starts_with("SCAN f ") || p[0].starts_with("SEARCH f "))
                            && p[0].contains("USING COVERING INDEX"),
                        "{name} (years {years}), {what}: {p:?}"
                    );
                }
            }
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
