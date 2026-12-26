//! Local catalogue: the listings received or published, stored in SQLite with
//! a full-text index (FTS5) for instant offline search.
//!
//! Only listings with a valid signature enter it.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use veldra_core::genres::{genres_of, is_known, rules as genre_rules};
use veldra_core::identity::fingerprint_of;
use veldra_core::listing::{Category, Listing};

#[cfg(test)]
mod abuse_tests;
pub mod alerts;
pub mod bare;
mod by_work;
pub mod channels;
mod complements;
pub mod copies;
mod counts;
mod enrich;
mod filters;
#[cfg(test)]
mod filters_bench;
mod fts;
pub mod hashes;
pub mod health;
pub mod key_trust;
mod left_out;
#[cfg(test)]
mod load;
pub mod masked;
pub mod network_health;
pub mod purge;
pub mod removals;
pub mod reputation;
mod reserved;
pub mod reviews;
pub mod steps;
mod unindexed;
mod view_indexes;
pub use by_work::WorkListing;
mod meta;
mod moves;
mod public;
mod quotas;
mod readers;
mod rescan;
mod stats;
mod suggest;
mod torznab;
mod variant;
mod works;
pub use enrich::Todo;
pub use meta::TRIED_PREFIX as META_TRIED_PREFIX;
pub use readers::{is_interrupted, Readers};
pub use rescan::Progress as RescanProgress;
pub use stats::StatsMemo;
#[cfg(test)]
pub(crate) use torznab::add_for_tests;
pub use torznab::TorznabRow;
pub use view_indexes::build_in_background as build_indexes_in_background;
pub use works::is_valid as is_valid_work;

pub const PAGE_MAX: u32 = 96;

pub struct Catalogue {
    db: Connection,
    /// Counts already computed, valid as long as the database has not changed.
    counts: std::cell::RefCell<CountCache>,
    /// The list indexes are known to be there (see `unindexed`).
    indexed: std::cell::Cell<bool>,
    /// Counts shared by the read connections (see `counts`).
    shared: Option<std::sync::Arc<counts::SharedCounts>>,
    /// Listings left out of every search (see `left_out`), on a read connection.
    left_out: Option<left_out::LeftOut>,
    /// My sharer keys (see `own_keys`), re-read from time to time.
    own: std::cell::RefCell<Option<(std::time::Instant, Vec<String>)>>,
}

/// Count results per query. A write from this connection makes them
/// stale immediately; those from other connections, after `COUNTS_STALE_OK`.
#[derive(Default)]
struct CountCache {
    /// Writes from this connection at the last flush.
    own: u64,
    /// `data_version` (writes from other connections) at the last flush.
    other: u64,
    /// Last flush.
    since: Option<std::time::Instant>,
    entries: std::collections::HashMap<String, Vec<(String, u32)>>,
}

/// Writes from the other connections (import, info sources, peers,
/// torrent health) arrive almost nonstop: without this delay, each
/// click recomputed all the counters (4 s on 130,000 listings). They can
/// therefore lag by at most this delay; the interface re-reads them every 30 s.
const COUNTS_STALE_OK: std::time::Duration = std::time::Duration::from_secs(30);

/// Name of the torrent of `f` (its title without one), in lowercase: enough for
/// the episode and the version. A name in one block ("MySeriesS01E02") is split
/// at its capitals, so it is read in the listing itself.
const NAME_SQL: &str = "coalesce(
    (SELECT s.name FROM fiche_search s WHERE s.id = f.id AND s.name GLOB '*[ ._()-]*'),
    json_extract(f.json, '$.details.torrent'), f.title)";

/// Pages before this rank are read listing by listing (see `search`).
const NEAR_OFFSET: u32 = 5_000;

/// Search request sent by the client.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SearchQuery {
    pub category: Option<String>,
    /// Subcategory (see `veldra_core::genres`), with a category.
    pub genre: Option<String>,
    pub query: String,
    pub year_min: Option<u16>,
    pub year_max: Option<u16>,
    /// "recent", "titre", "annee", "taille".
    pub sort: String,
    pub offset: u32,
    pub limit: u32,
    /// Set by the service from the settings, never by the client.
    #[serde(skip)]
    pub hide_adult: bool,
    /// Hides the listings of sharers whose reputation is at most this
    /// score (see `reputation`). Set by the service, never by the client.
    #[serde(skip)]
    pub hide_publishers: Option<f64>,
    /// All the torrents of a TMDB work ("tv:1403").
    pub work: Option<String>,
    /// Advanced filters of the "Filters" panel.
    #[serde(flatten)]
    pub advanced: filters::Advanced,
    /// Tracking number: progress can be read during the search (see `steps`).
    #[serde(rename = "suivi")]
    pub tracker: Option<String>,
}

/// What the grid shows of a listing.
#[derive(Debug, Serialize)]
pub struct ListingSummary {
    pub id: String,
    pub category: String,
    pub title: String,
    pub year: Option<u16>,
    pub subtitle: Option<String>,
    pub size_bytes: u64,
    pub publisher_name: String,
    pub publisher_fingerprint: String,
    pub has_image: bool,
    /// "archive", "pair", "moi" or the identifier of a personal source.
    pub origin: String,
    /// Series: season, episode or complete series, from the torrent name.
    pub episode: Option<Episode>,
    /// What distinguishes this version from another ("1080p · MULTI").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// Genres of the listing (for the rows of Showcase mode).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    /// Average of the ratings left by the community.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<reviews::Rating>,
    /// Level of the sharer, from the reviews on their listings (see
    /// `reputation::rank`); absent for my own shares.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher_rank: Option<&'static str>,
    /// Same file published several times: number of copies (see `copies`).
    #[serde(skip_serializing_if = "one")]
    pub copies: u32,
    /// The sharer mostly sends bare listings (see `bare`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub publisher_bare_warn: bool,
    /// Masked by removal votes, shown because its exact name was searched
    /// (see `removals`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

fn one(n: &u32) -> bool {
    *n <= 1
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Episode {
    pub season: Option<u16>,
    pub episode: Option<u16>,
    /// Whole season (no episode number) or complete series.
    pub complete: bool,
}

/// Sort key of a torrent name: season, then 0 for the complete season
/// and the episode number after. Without a known season: at the end of the list.
fn episode_sort_key(name: &str) -> i64 {
    let r = crate::release_name::parse(name);
    let season = r.season.map_or(i64::from(u16::MAX), i64::from);
    let episode = r.episode.map_or(0, |e| i64::from(e) + 1);
    season * 100_000 + episode
}

fn register_episode_key(db: &Connection) -> rusqlite::Result<()> {
    use rusqlite::functions::FunctionFlags;
    fts::register(db)?;
    hashes::register(db)?;
    db.create_scalar_function(
        "episode_key",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(episode_sort_key(&ctx.get::<String>(0).unwrap_or_default())),
    )
}

impl Episode {
    pub fn from_name(name: &str) -> Option<Self> {
        let r = crate::release_name::parse(name);
        if !r.series {
            return None;
        }
        Some(Self {
            season: r.season,
            episode: r.episode,
            complete: r.episode.is_none(),
        })
    }
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub total: u32,
    pub counts: Vec<(String, u32)>,
    /// Genres of the chosen category, with their number of listings.
    pub genres: Vec<(String, u32)>,
    pub items: Vec<ListingSummary>,
    /// Nothing found: the title closest to the search ("M3GAN 2.0"
    /// for "Megane 2.0").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ListingDetail {
    pub id: String,
    pub origin: String,
    pub publisher_fingerprint: String,
    pub detail_keys: Vec<&'static str>,
    /// TMDB work ("tv:1403"), to see all its torrents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    /// What distinguishes this version ("1080p · MULTI"), as in the grid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// Genres of the listing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    /// Last DHT probe of its torrent (this PC or a peer).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<health::ListingHealth>,
    /// The sharer's NFO, glued back together from the "nfo.1"... details (see `crate::nfo`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nfo: Option<String>,
    /// Reputation of the sharer (see `reputation`); absent for their
    /// own shares.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reputation: Option<reputation::Reputation>,
    /// No description, picture or details (see `bare`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bare: bool,
    /// Bare listings of the sharer and the warning; absent for my own shares.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher_bare: Option<bare::PublisherBare>,
    #[serde(flatten)]
    #[serde(rename = "fiche")]
    pub listing: Listing,
}

/// Recomputes what is derived from the reviews and votes: once the service
/// has started, after each peer sync and after a review written here. The
/// long part, finding the bare listings, reads on its own connection: the
/// write lock is only taken for the short writes. Run by several threads at
/// once, the later ones wait for the first.
pub fn refresh_in_background(readers: &Readers, catalogue: &std::sync::Mutex<Catalogue>) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let now = crate::import::text::now();
    let write = |what: &str, run: &dyn Fn(&Catalogue) -> rusqlite::Result<()>| {
        if let Err(e) = patiently(catalogue, run) {
            eprintln!("catalogue: {what}: {e}");
        }
    };
    write("reputation", &|c| c.refresh_reputation(now).map(|_| ()));
    write("removal votes", &|c| c.refresh_removed(now).map(|_| ()));
    match readers.whole().and_then(|c| c.bare_plan()) {
        Ok(plan) => write("bare listings", &|c| c.apply_bare(&plan)),
        Err(e) => eprintln!("catalogue: bare listings: {e}"),
    }
}

/// Attempts of a background write before giving up until the next round.
/// Building the indexes of a 6 GB catalogue takes up to 25 minutes.
const WRITE_ATTEMPTS: u32 = 240;

/// Wait between two attempts, without holding the catalogue.
const WRITE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Runs a background write, and again when the database is busy: right after
/// an update, the list indexes are being built on another connection and hold
/// the write slot for minutes on a big catalogue. The work was given up until
/// the next round, hours later.
fn patiently<T>(
    catalogue: &std::sync::Mutex<Catalogue>,
    run: impl Fn(&Catalogue) -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    let mut attempt = 1;
    loop {
        let result = {
            let cat = catalogue.lock().unwrap_or_else(|e| e.into_inner());
            run(&cat)
        };
        match result {
            Err(e)
                if attempt < WRITE_ATTEMPTS
                    && e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) =>
            {
                attempt += 1;
                std::thread::sleep(WRITE_WAIT);
            }
            result => return result,
        }
    }
}

/// Listings forgotten per hold of the catalogue.
const TRIM_BATCH: usize = 200;

/// Keeps the peer listings under `limit_bytes`. The plan is read on a
/// connection of its own and the listings go in small batches: on a big
/// catalogue the whole takes minutes, during which the rest of the service
/// must be able to write. To be called off the network threads.
pub fn trim_in_background(
    readers: &Readers,
    catalogue: &std::sync::Mutex<Catalogue>,
    limit_bytes: u64,
) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let run = || -> rusqlite::Result<usize> {
        let plan = readers.whole()?.trim_plan(limit_bytes)?;
        let mut removed = 0;
        for batch in plan.chunks(TRIM_BATCH) {
            removed += patiently(catalogue, |c| c.forget_peers(batch))?;
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if removed > 0 {
            patiently(catalogue, |c| c.finish_trim())?;
        }
        Ok(removed)
    };
    match run() {
        Ok(0) => {}
        Ok(n) => eprintln!("catalogue: {n} peer listings forgotten (space limit)"),
        Err(e) => eprintln!("catalogue: space limit: {e}"),
    }
}

/// Listings purged per hold of the catalogue (see `purge`).
const PURGE_BATCH: usize = 10;

/// Deletes for good the listings without any source for a week (see
/// `purge`), except those whose torrent `keep` says is in use here. Same
/// principle as `trim_in_background`: the list is read on a connection of
/// its own, the deletions go by small batches. To be called off the network
/// threads.
pub fn purge_in_background(
    readers: &Readers,
    catalogue: &std::sync::Mutex<Catalogue>,
    now: u64,
    keep: impl Fn(&str) -> bool,
) {
    let run = || -> rusqlite::Result<usize> {
        let reader = readers.whole()?;
        if !reader.purge_allowed(now)? {
            return Ok(0);
        }
        let found: Vec<_> = reader
            .dead_listings(now)?
            .into_iter()
            .filter(|(_, hash)| !keep(hash))
            .collect();
        let mut removed = 0;
        for batch in found.chunks(PURGE_BATCH) {
            removed += patiently(catalogue, |c| {
                let mut n = 0;
                for (id, hash) in batch {
                    n += c.purge_dead(id, hash, now)?;
                }
                Ok(n)
            })?;
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if removed > 0 {
            patiently(catalogue, |c| c.finish_trim())?;
        }
        Ok(removed)
    };
    match run() {
        Ok(0) => {}
        Ok(n) => eprintln!("catalogue: {n} listings without any source for a week deleted"),
        Err(e) => eprintln!("catalogue: purge of dead torrents: {e}"),
    }
}

impl Catalogue {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Self::init(Connection::open(path)?)
    }

    /// Read-only connection to the same database, for the interface: in
    /// WAL mode, it reads while the import and the info sources write,
    /// without waiting for the catalogue lock.
    pub fn open_reader(path: &Path) -> rusqlite::Result<Self> {
        use rusqlite::OpenFlags;
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        register_episode_key(&db)?;
        db.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -32000;
             PRAGMA mmap_size = 268435456;",
        )?;
        Ok(Self {
            db,
            counts: Default::default(),
            shared: None,
            left_out: None,
            indexed: Default::default(),
            own: Default::default(),
        })
    }

    #[cfg(test)]
    pub fn in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    /// Flushes the WAL log into the database and resets it to zero. Without this, the
    /// interface reads (always in progress) keep it from restarting
    /// from the start: it had reached 4.3 GB on damien's PC, and each
    /// search had to go through it. Waits at most `busy_timeout` for the
    /// reads in progress to finish; otherwise, retry on the next round.
    pub fn checkpoint(&self) -> rusqlite::Result<(i64, i64, i64)> {
        self.db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
    }

    fn init(db: Connection) -> rusqlite::Result<Self> {
        register_episode_key(&db)?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA journal_size_limit = 67108864;
             CREATE TABLE IF NOT EXISTS fiches (
                 id TEXT PRIMARY KEY,
                 category TEXT NOT NULL,
                 title TEXT NOT NULL,
                 year INTEGER,
                 subtitle TEXT,
                 size_bytes INTEGER NOT NULL,
                 publisher TEXT NOT NULL,
                 publisher_name TEXT NOT NULL,
                 published_at INTEGER NOT NULL,
                 has_image INTEGER NOT NULL,
                 demo INTEGER NOT NULL DEFAULT 0,
                 json TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS fiches_category ON fiches(category, published_at);
             CREATE VIRTUAL TABLE IF NOT EXISTS fiches_fts USING fts5(
                 id UNINDEXED, title, body,
                 tokenize = 'unicode61 remove_diacritics 2'
             );",
        )?;
        // Columns added after the first version: error ignored if already present.
        let _ = db.execute("ALTER TABLE fiches ADD COLUMN source TEXT", []);
        let _ = db.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS fiches_source ON fiches(source)",
            [],
        );
        let _ = db.execute(
            "ALTER TABLE fiches ADD COLUMN adult INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = db.execute(
            "ALTER TABLE fiches ADD COLUMN origin TEXT NOT NULL DEFAULT 'pair'",
            [],
        );
        // Date of the listing's last opening, kept on this PC only,
        // to forget the never-opened peer listings first.
        let _ = db.execute(
            "ALTER TABLE fiches ADD COLUMN last_opened INTEGER NOT NULL DEFAULT 0",
            [],
        );
        // Date the listing arrived on this PC (not its publication date):
        // the "Recent additions" sort shows what just arrived first.
        let _ = db.execute("ALTER TABLE fiches ADD COLUMN added_at INTEGER", []);
        // Version 2: each listing has an origin. Earlier listings had
        // none (they came from the old imports): we remove them,
        // the active sources import them again.
        masked::init(&db)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS fiche_genres (id TEXT NOT NULL, genre TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS fiche_genres_genre ON fiche_genres(genre, id);
             CREATE INDEX IF NOT EXISTS fiche_genres_id ON fiche_genres(id);",
        )?;
        // What the advanced filters read, separately: re-reading the whole listing
        // (image included, 80 KB on average) made each filter very slow.
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS fiche_search (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 has_desc INTEGER NOT NULL,
                 licence TEXT NOT NULL
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS fiche_search_name ON fiche_search(name, id);
             CREATE TRIGGER IF NOT EXISTS fiche_search_delete AFTER DELETE ON fiches
             BEGIN DELETE FROM fiche_search WHERE id = old.id; END;",
        )?;
        // Common sorts and filters; read settings for a large catalogue.
        db.execute_batch(
            "CREATE INDEX IF NOT EXISTS fiches_published ON fiches(published_at);
             CREATE INDEX IF NOT EXISTS fiches_year ON fiches(year);
             CREATE INDEX IF NOT EXISTS fiches_size ON fiches(size_bytes);
             CREATE INDEX IF NOT EXISTS fiches_title ON fiches(title COLLATE NOCASE);
             CREATE INDEX IF NOT EXISTS fiches_origin ON fiches(origin, source);
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -32000;
             PRAGMA mmap_size = 268435456;
             PRAGMA optimize = 0x10002;",
        )?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 2 {
            db.execute_batch(
                "DELETE FROM fiches_fts WHERE id IN (SELECT id FROM fiches WHERE origin = 'pair');
                 DELETE FROM fiches WHERE origin = 'pair';
                 PRAGMA user_version = 2;",
            )?;
        }
        let catalogue = Self {
            db,
            counts: Default::default(),
            shared: None,
            left_out: None,
            indexed: Default::default(),
            own: Default::default(),
        };
        catalogue.init_complements()?;
        catalogue.init_reviews()?;
        catalogue.init_removals()?;
        catalogue.init_works()?;
        catalogue.init_hashes()?;
        catalogue.init_health()?;
        catalogue.init_purge()?;
        catalogue.init_moves()?;
        catalogue.init_quotas()?;
        catalogue.init_rescan()?;
        catalogue.init_reputation()?;
        catalogue.init_bare()?;
        // Reputation, bare listings and removal votes are kept in their tables
        // between two runs: recomputed after the startup (`refresh_derived`),
        // never here. Reading every listing took minutes on a big catalogue,
        // past the startup watchdog (#253).
        #[cfg(test)]
        catalogue.refresh_derived(crate::import::text::now())?;
        if version < 3 {
            catalogue.index_all_genres()?;
            catalogue.db.execute_batch("PRAGMA user_version = 3;")?;
        }
        if version < 4 {
            // First .torrent folder listings (peers in the summary,
            // which blocked the TMDB one): they will be re-read.
            catalogue.db.execute_batch(
                "CREATE TABLE IF NOT EXISTS enrich_tried (source TEXT PRIMARY KEY, at INTEGER NOT NULL);
                 DELETE FROM enrich_tried WHERE source LIKE '%:dossier:%';",
            )?;
            catalogue.remove_where_like_source("%:dossier:%")?;
            catalogue.db.execute_batch("PRAGMA user_version = 4;")?;
        }
        if version < 5 {
            // Looser TMDB matching: the old absences of
            // results deserve a new attempt.
            catalogue.db.execute_batch(
                "CREATE TABLE IF NOT EXISTS enrich_tried (source TEXT PRIMARY KEY, at INTEGER NOT NULL);
                 DELETE FROM enrich_tried;
                 PRAGMA user_version = 5;",
            )?;
        }
        if version < 6 {
            // .torrent folder listings are now published, signed
            // by the share key: the old local copies (import
            // key) would be duplicates. The active folders re-read them.
            catalogue
                .db
                .execute_batch("DELETE FROM enrich_tried WHERE source LIKE '%:dossier:%';")?;
            catalogue.remove_where("source LIKE '%:dossier:%' AND origin != ?1", "moi")?;
            catalogue.db.execute_batch("PRAGMA user_version = 6;")?;
        }
        if version < 7 {
            // Redone listings kept the TMDB attempt of their previous
            // version and were never completed again.
            catalogue.db.execute_batch(
                "CREATE TABLE IF NOT EXISTS enrich_tried (source TEXT PRIMARY KEY, at INTEGER NOT NULL);
                 DELETE FROM enrich_tried;
                 PRAGMA user_version = 7;",
            )?;
        }
        if version < 8 {
            // New "XXX" genre for movies and series.
            catalogue.index_all_genres()?;
            catalogue.db.execute_batch("PRAGMA user_version = 8;")?;
        }
        if version < 9 {
            catalogue.db.execute_batch(
                "INSERT OR REPLACE INTO fiche_search (id, name, has_desc, licence)
                 SELECT id,
                        lower(coalesce(json_extract(json, '$.details.torrent'), title)),
                        coalesce(json_extract(json, '$.description'), '') != '',
                        lower(coalesce(json_extract(json, '$.licence'), '') || ' ' ||
                              coalesce((SELECT group_concat(value, ' ')
                                        FROM json_each(json, '$.tags')), ''))
                 FROM fiches;
                 PRAGMA user_version = 9;",
            )?;
        }
        if version < 10 {
            catalogue.index_plain_titles()?;
            catalogue.db.execute_batch("PRAGMA user_version = 10;")?;
        }
        if version < 11 {
            // TMDB work of each listing: "See all the torrents of the series".
            catalogue.index_all_works()?;
            catalogue.db.execute_batch("PRAGMA user_version = 11;")?;
        }
        if version < 12 {
            // Full-text index found by row number (see `fts`).
            fts::renumber(&catalogue.db)?;
            catalogue.db.execute_batch("PRAGMA user_version = 12;")?;
        }
        if version < 13 {
            // Scan tab: the counters are read from this index, without
            // going through the listings (images included).
            catalogue.db.execute_batch(
                "CREATE INDEX IF NOT EXISTS fiches_stats ON fiches(category, has_image, source, id);
                 PRAGMA user_version = 13;",
            )?;
        }
        if version < 14 {
            // Fingerprint of each listing: listing of a download, duplicates,
            // series tracking, without re-reading all the magnet links.
            catalogue.index_all_hashes()?;
            catalogue.db.execute_batch("PRAGMA user_version = 14;")?;
        }
        if version < 15 {
            // The "XXX" genre (tags, TMDB genres) also counts as
            // X content: hidden with the rest.
            catalogue.db.execute_batch(
                "UPDATE fiches SET adult = 1
                 WHERE adult = 0 AND id IN (SELECT id FROM fiche_genres WHERE genre = 'xxx');
                 PRAGMA user_version = 15;",
            )?;
        }
        if version < 16 {
            // Arrival date of listings already there, unknown: the arrival order
            // (rowid) is known, and a listing never arrives before being
            // published. The largest publication date seen so far therefore gives
            // a plausible arrival date, in the right order: a peer
            // listing received after an Archive.org import comes first,
            // even if published earlier.
            catalogue.db.execute_batch(
                "CREATE TEMP TABLE arrivee (r INTEGER PRIMARY KEY, at INTEGER NOT NULL);
                 INSERT INTO arrivee (r, at)
                     SELECT rowid, MAX(published_at) OVER (ORDER BY rowid) FROM fiches;
                 UPDATE fiches SET added_at = (SELECT at FROM arrivee WHERE r = fiches.rowid)
                     WHERE added_at IS NULL;
                 DROP TABLE arrivee;
                 CREATE INDEX IF NOT EXISTS fiches_added ON fiches(added_at);
                 CREATE INDEX IF NOT EXISTS fiches_category_added ON fiches(category, added_at);
                 PRAGMA user_version = 16;",
            )?;
        }
        if version < 17 {
            // Version 17 indexed hyphenated words here: now done
            // in the background (`tidy_once`), the number stays taken.
            catalogue.db.execute_batch("PRAGMA user_version = 17;")?;
        }
        Ok(catalogue)
    }

    /// Adds or replaces a listing. Refuses any badly signed listing.
    ///
    /// `origin` says where the listing comes from on this PC (see `Origin`); it is
    /// never passed on to peers.
    pub fn insert(&self, listing: &Listing, origin: &str) -> Result<(), String> {
        listing.verify().map_err(|e| e.to_string())?;
        if listing.body.published_at > unix_now() + MAX_FUTURE_SECS {
            return Err("Fiche datée dans le futur.".into());
        }
        // A single spelling of the key (lowercase hexadecimal, like
        // `public_key_hex`): the same key in uppercase does not get around a
        // mask.
        if !masked::is_key(&listing.body.publisher) {
            return Err("Clé de partageur invalide.".into());
        }
        if self.is_masked(&listing.body.publisher).unwrap_or(false) {
            return Err("Partageur masqué.".into());
        }
        let b = &listing.body;
        // A peer's listing titled only "Veldra" or "Veldra Mesh": it would
        // borrow the software's name and say nothing of its content.
        if origin == ORIGIN_PEER && reserved::is_name_only(&b.title) {
            return Err("Titre réduit au nom du logiciel.".into());
        }
        // Archive.org is no longer a source of Veldra Mesh (#256): its
        // listings are no longer kept, from this PC's import or from peers.
        if archive_suffix(listing).is_some() {
            return Err("Archive.org n'est plus une source.".into());
        }
        let id = listing.id();
        // A torrent purged after a week without any source never comes back
        // (see `purge`), unless the user publishes it themselves.
        if let Some(hash) = b.magnet.as_deref().and_then(hashes::btih) {
            if origin == "moi" {
                self.forget_dead_torrent(&hash).map_err(|e| e.to_string())?;
            } else if self.is_dead_torrent(&hash).map_err(|e| e.to_string())? {
                return Err("Torrent sans source depuis une semaine.".into());
            }
        }
        // One of my listings coming back from a peer, while this PC already has its
        // own listing of the same torrent (published separately, under another
        // source): it would be a duplicate.
        if origin == ORIGIN_PEER {
            if let Some(hash) = b.magnet.as_deref().and_then(hashes::btih) {
                if self.has_local_copy(&b.publisher, &hash, source_key(listing).as_deref())? {
                    return Err("Déjà sur ce PC.".into());
                }
                // An Archive.org item that this PC has already imported itself.
                if let Some(suffix) = archive_suffix(listing) {
                    if self.has_archive_copy(&hash, &suffix)? {
                        return Err("Déjà sur ce PC (Archive.org).".into());
                    }
                }
            }
        }
        let json = serde_json::to_string(listing).map_err(|e| e.to_string())?;
        let body_text = [
            // "M3GAN" is also found by typing "megan".
            suggest::plain(&b.title),
            b.description.clone(),
            b.tags.join(" "),
            b.details.values().cloned().collect::<Vec<_>>().join(" "),
            b.publisher_name.clone(),
        ]
        .join(" ");
        let tx = self.db.unchecked_transaction().map_err(|e| e.to_string())?;
        // New version of a listing (same source, other fingerprint): its
        // old row will be replaced, its index is removed too.
        tx.execute(
            "DELETE FROM fiches_fts WHERE rowid IN
             (SELECT fts_row(id) FROM fiches WHERE source = ?1 AND id != ?2)",
            params![source_key(listing), id],
        )
        .map_err(|e| e.to_string())?;
        for table in ["fiche_genres", "fiche_search"] {
            tx.execute(
                &format!(
                    "DELETE FROM {table} WHERE id IN
                     (SELECT id FROM fiches WHERE source = ?1 AND id != ?2)"
                ),
                params![source_key(listing), id],
            )
            .map_err(|e| e.to_string())?;
        }
        moves::record(&tx, source_key(listing).as_deref(), &id).map_err(|e| e.to_string())?;
        // New version of a listing already there: it keeps its arrival date,
        // otherwise each update would put it back at the top of the additions.
        let added_at: i64 = tx
            .query_row(
                "SELECT added_at FROM fiches
                 WHERE (id = ?1 OR (?2 IS NOT NULL AND source = ?2)) AND added_at IS NOT NULL
                 ORDER BY added_at LIMIT 1",
                params![id, source_key(listing)],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or(unix_now() as i64);
        let genres = genres_of(b);
        tx.execute(
            "INSERT OR REPLACE INTO fiches (id, category, title, year, subtitle, size_bytes,
                 publisher, publisher_name, published_at, has_image, demo, json, adult, source, origin,
                 added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, ?11, ?12, ?13, ?14, ?15)",
            params![
                id,
                b.category.as_str(),
                b.title.trim(),
                b.year,
                subtitle(listing),
                b.size_bytes as i64,
                b.publisher,
                b.publisher_name,
                b.published_at as i64,
                b.image_hex.is_some(),
                json,
                is_adult(&b.tags) || genres.contains(&ADULT_GENRE),
                source_key(listing),
                origin,
                added_at
            ],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM fiches_fts WHERE rowid = fts_row(?1)", [&id])
            .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO fiches_fts (rowid, id, title, body) VALUES (fts_row(?1), ?1, ?2, ?3)",
            params![id, fts_title(&b.title), body_text],
        )
        .map_err(|e| e.to_string())?;
        set_genres(&tx, &id, &genres).map_err(|e| e.to_string())?;
        if let Some(work) = works::of_body(b) {
            works::set(&tx, &id, Some(&work)).map_err(|e| e.to_string())?;
        }
        hashes::set(&tx, &id, b.magnet.as_deref()).map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT OR REPLACE INTO fiche_search (id, name, has_desc, licence) VALUES (?1, ?2, ?3, ?4)",
            params![
                id,
                b.details.get("torrent").unwrap_or(&b.title).to_lowercase(),
                !b.description.is_empty(),
                format!("{} {}", b.licence, b.tags.join(" ")).to_lowercase()
            ],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        if origin != ORIGIN_PEER {
            // Published here after coming back from a peer: the peer's copy goes away.
            self.drop_own_echoes(Some(&id)).map_err(|e| e.to_string())?;
            if let (Some(suffix), Some(hash)) = (
                archive_suffix(listing),
                b.magnet.as_deref().and_then(hashes::btih),
            ) {
                self.drop_archive_echoes(&hash, &suffix, &id)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// True if this PC imported this Archive.org item itself (`suffix`,
    /// ":archive_org:<identifier>"), with this torrent. A listing received from a
    /// peer does not count: otherwise a peer arriving first, with a fake
    /// description, would keep the others from entering.
    fn has_archive_copy(&self, hash: &str, suffix: &str) -> Result<bool, String> {
        self.db
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM fiche_hashes h JOIN fiches g ON g.id = h.id
                 WHERE h.hash = ?1 AND g.origin != ?2
                   AND substr(g.source, -length(?3)) = ?3)",
                params![hash, ORIGIN_PEER, suffix],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// Imported here: the copies of this Archive.org item, same torrent,
    /// received from peers go away.
    fn drop_archive_echoes(&self, hash: &str, suffix: &str, id: &str) -> rusqlite::Result<usize> {
        let ids: Vec<String> = self
            .db
            .prepare(
                "SELECT g.id FROM fiche_hashes h JOIN fiches g ON g.id = h.id
                 WHERE h.hash = ?1 AND g.id != ?2 AND g.origin = ?3
                   AND substr(g.source, -length(?4)) = ?4",
            )?
            .query_map(params![hash, id, ORIGIN_PEER, suffix], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if ids.is_empty() {
            return Ok(0);
        }
        let ids = serde_json::to_string(&ids).unwrap_or_default();
        self.remove_where("id IN (SELECT value FROM json_each(?1))", &ids)
    }

    /// Tidying of duplicates that arrived before `insert` ruled them out. Removes
    /// my listings that came back from peers (see `drop_own_echoes`), then returns
    /// the Archive.org copies to check: listings received from a peer for an
    /// item that this PC imported itself (row of the copy, row of the
    /// local listing). Reads only the `fiches_origin` index (the source is
    /// stored after the image). The service then passes them to `tidy_batch`
    /// in small batches, in the background.
    pub fn tidy_plan(&self) -> rusqlite::Result<Vec<(i64, i64)>> {
        self.drop_own_echoes(None)?;
        let rows: Vec<(i64, String, String)> = self
            .db
            .prepare(&format!(
                "SELECT rowid, origin, source FROM fiches INDEXED BY fiches_origin
                 WHERE {ARCHIVE_SOURCE_BARE}"
            ))?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let item = |source: &str| {
            source
                .split_once(":archive_org:")
                .map(|(_, i)| i.to_owned())
        };
        let local: HashMap<String, i64> = rows
            .iter()
            .filter(|(_, origin, _)| origin != ORIGIN_PEER)
            .filter_map(|(row, _, source)| Some((item(source)?, *row)))
            .collect();
        Ok(rows
            .iter()
            .filter(|(_, origin, _)| origin == ORIGIN_PEER)
            .filter_map(|(row, _, source)| Some((*row, *local.get(&item(source)?)?)))
            .collect())
    }

    /// Removes the copies of `pairs` (see `tidy_plan`) that do have the same
    /// torrent as the local listing: a listing that merely claims to be
    /// the same item stays.
    pub fn tidy_batch(&self, pairs: &[(i64, i64)]) -> rusqlite::Result<usize> {
        let mut drop = Vec::new();
        {
            let mut same = self.db.prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM fiches p JOIN fiche_hashes hp ON hp.id = p.id
                   JOIN fiches l ON l.rowid = ?2
                   JOIN fiche_hashes hl ON hl.id = l.id AND hl.hash = hp.hash
                 WHERE p.rowid = ?1)",
            )?;
            for (copy, here) in pairs {
                if same.query_row([copy, here], |r| r.get::<_, bool>(0))? {
                    drop.push(*copy);
                }
            }
        }
        if drop.is_empty() {
            return Ok(0);
        }
        let rows = serde_json::to_string(&drop).unwrap_or_default();
        self.remove_where("rowid IN (SELECT value FROM json_each(?1))", &rows)
    }

    /// True if this PC has a listing of its own (not received from a peer), signed by
    /// `publisher`, for the torrent `hash`, under another source.
    fn has_local_copy(
        &self,
        publisher: &str,
        hash: &str,
        source: Option<&str>,
    ) -> Result<bool, String> {
        self.db
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM fiche_hashes h JOIN fiches g ON g.id = h.id
                 WHERE h.hash = ?1 AND g.publisher = ?2 AND g.origin != ?3
                   AND g.source IS NOT ?4)",
                params![hash, publisher, ORIGIN_PEER, source],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// Removes listings received from peers that duplicate a listing of this PC:
    /// same key, same torrent. With `of`, only the duplicates of that
    /// listing. `None` if the big tidy waits for the `fiches_par_id` index
    /// (built in the background, see `view_indexes`): without it, reading
    /// the origin of each listing, stored after the image, would take 20 s.
    fn drop_own_echoes(&self, of: Option<&str>) -> rusqlite::Result<Option<usize>> {
        let indexed: bool = self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = 'fiches_par_id')",
            [],
            |r| r.get(0),
        )?;
        if of.is_none() && !indexed {
            return Ok(None);
        }
        let by = if indexed {
            "INDEXED BY fiches_par_id"
        } else {
            ""
        };
        // Starts from only the torrents shared by several listings.
        let ids: Vec<String> = self
            .db
            .prepare(&format!(
                "SELECT DISTINCT p.id FROM
                   (SELECT hash FROM fiche_hashes WHERE ?2 IS NULL GROUP BY hash HAVING COUNT(*) > 1
                    UNION SELECT hash FROM fiche_hashes WHERE id = ?2) d
                 CROSS JOIN fiche_hashes hg ON hg.hash = d.hash
                 CROSS JOIN fiches g {by} ON g.id = hg.id
                 CROSS JOIN fiche_hashes hp ON hp.hash = d.hash AND hp.id != hg.id
                 CROSS JOIN fiches p {by} ON p.id = hp.id
                 WHERE g.origin != ?1 AND (?2 IS NULL OR g.id = ?2)
                   AND p.origin = ?1 AND p.publisher = g.publisher"
            ))?
            .query_map(params![ORIGIN_PEER, of], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if ids.is_empty() {
            return Ok(Some(0));
        }
        // The tidy of orphan complements and reviews, only once.
        let ids = serde_json::to_string(&ids).unwrap_or_default();
        self.remove_where("id IN (SELECT value FROM json_each(?1))", &ids)
            .map(Some)
    }

    /// True if a listing of this source (see `source_key`) exists.
    pub fn has_source(&self, key: &str) -> rusqlite::Result<bool> {
        self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM fiches WHERE source = ?1)",
            [key],
            |r| r.get(0),
        )
    }

    /// Category of the listing of this source, if it exists.
    pub fn source_category(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.db
            .query_row(
                "SELECT category FROM fiches WHERE source = ?1 LIMIT 1",
                [key],
                |r| r.get(0),
            )
            .optional()
    }

    /// Listings transmissible to peers, after the cursor `after` (SQLite
    /// row number, ascending). Listings of personal sources stay
    /// on this PC.
    pub fn since(&self, after: i64, limit: u32) -> rusqlite::Result<Vec<(i64, Listing)>> {
        let mut stmt = self.db.prepare(
            "SELECT rowid, json FROM fiches
             WHERE demo = 0 AND rowid > ?1
               AND NOT EXISTS (SELECT 1 FROM json_each(fiches.json, '$.tags')
                               WHERE value = 'prive')
             ORDER BY rowid ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![after, limit], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        Ok(rows
            .filter_map(|r| r.ok())
            .filter_map(|(row, json)| Some((row, serde_json::from_str(&json).ok()?)))
            .collect())
    }

    pub fn contains(&self, id: &str) -> rusqlite::Result<bool> {
        self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM fiches WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )
    }

    /// Removes all the listings of an origin (source turned off or deleted).
    pub fn remove_origin(&self, origin: &str) -> rusqlite::Result<usize> {
        self.remove_where("origin = ?1", origin)
    }

    /// Removes the listing of a specific source (share removed).
    pub fn remove_source(&self, key: &str) -> rusqlite::Result<usize> {
        self.remove_where("source = ?1", key)
    }

    /// Forgets the info attempts of the listing of `key`, which is about to be redone
    /// (replaced by `insert`, which keeps the link to the old identifier).
    pub fn forget_tries(&self, key: &str) -> rusqlite::Result<()> {
        self.init_enrich()?;
        self.db.execute(
            "DELETE FROM enrich_tried WHERE source IN (?1, ?2 || ?1)",
            params![key, meta::TRIED_PREFIX],
        )?;
        Ok(())
    }

    /// Listings of this PC (excluding listings received from peers) signed by `publisher`.
    pub fn signed_by(&self, publisher: &str) -> rusqlite::Result<Vec<(Listing, String)>> {
        let mut stmt = self
            .db
            .prepare("SELECT json, origin FROM fiches WHERE publisher = ?1 AND origin != 'pair'")?;
        let rows = stmt.query_map([publisher], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        Ok(rows
            .filter_map(|r| r.ok())
            .filter_map(|(json, origin)| Some((serde_json::from_str(&json).ok()?, origin)))
            .collect())
    }

    /// Removes a listing by its identifier.
    pub fn remove_id(&self, id: &str) -> rusqlite::Result<usize> {
        self.remove_where("id = ?1", id)
    }

    /// Recomputes the genres of all listings (new version of the rules).
    fn index_all_genres(&self) -> rusqlite::Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM fiche_genres", [])?;
        {
            let mut stmt = tx.prepare("SELECT id, json FROM fiches")?;
            let rows: Vec<(String, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (id, json) in rows {
                if let Ok(f) = serde_json::from_str::<Listing>(&json) {
                    set_genres(&tx, &id, &genres_of(&f.body))?;
                }
            }
        }
        tx.commit()
    }

    /// Removes the listings published from `.torrent` folders. The
    /// folders still active republish them on the next read.
    pub fn remove_folder_listings(&self, publisher: &str) -> rusqlite::Result<usize> {
        self.remove_where_like_source(&format!("{publisher}:dossier:%"))
    }

    /// Sources of the listings whose source starts with `prefix` (published
    /// seedbox listings, for example).
    pub fn sources_with_prefix(&self, prefix: &str) -> rusqlite::Result<Vec<String>> {
        let pattern = format!("{}%", prefix.replace(['%', '_'], ""));
        let mut stmt = self
            .db
            .prepare("SELECT source FROM fiches WHERE source LIKE ?1")?;
        let rows = stmt.query_map([pattern], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    /// Removes the listings whose source starts with `prefix`.
    pub fn remove_sources_with_prefix(&self, prefix: &str) -> rusqlite::Result<usize> {
        self.remove_where_like_source(&format!("{}%", prefix.replace(['%', '_'], "")))
    }

    fn remove_where_like_source(&self, pattern: &str) -> rusqlite::Result<usize> {
        self.remove_where("source LIKE ?1", pattern)
    }

    fn remove_where(&self, condition: &str, value: &str) -> rusqlite::Result<usize> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            &format!(
                "DELETE FROM fiches_fts WHERE rowid IN
                 (SELECT fts_row(id) FROM fiches WHERE {condition})"
            ),
            [value],
        )?;
        tx.execute(
            &format!(
                "DELETE FROM fiche_genres WHERE id IN (SELECT id FROM fiches WHERE {condition})"
            ),
            [value],
        )?;
        // A redone listing (reclassified, folder re-read) starts from zero for
        // info: otherwise it would pass for "already searched" and stay empty.
        tx.execute(
            &format!(
                "DELETE FROM enrich_tried WHERE source IN (SELECT source FROM fiches WHERE {condition})
                    OR source IN (SELECT ?2 || source FROM fiches WHERE {condition})"
            ),
            params![value, meta::TRIED_PREFIX],
        )?;
        let n = tx.execute(&format!("DELETE FROM fiches WHERE {condition}"), [value])?;
        tx.commit()?;
        if n > 0 {
            self.drop_orphan_complements()?;
            self.drop_orphan_reviews()?;
            self.drop_orphan_removals()?;
        }
        Ok(n)
    }

    /// Number of listings per origin, for the settings.
    pub fn origin_counts(&self) -> rusqlite::Result<Vec<(String, u32)>> {
        let mut stmt = self
            .db
            .prepare("SELECT origin, COUNT(*) FROM fiches GROUP BY origin")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    pub fn remove_demo(&self) -> rusqlite::Result<usize> {
        self.db.execute(
            "DELETE FROM fiches_fts WHERE rowid IN (SELECT fts_row(id) FROM fiches WHERE demo = 1)",
            [],
        )?;
        self.db.execute("DELETE FROM fiches WHERE demo = 1", [])
    }

    /// Runs a "key, count" query or reuses its last result
    /// if nothing has been written since.
    fn cached_counts(
        &self,
        sql: &str,
        args: &[rusqlite::types::Value],
    ) -> rusqlite::Result<Vec<(String, u32)>> {
        let key = format!("{sql}\u{0}{args:?}");
        if let Some(shared) = &self.shared {
            return shared.counts.get(&key, || self.count_rows(sql, args));
        }
        // Writes from this connection, or from another (read-only).
        let other: u64 = self
            .db
            .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .map_or(0, |v| v.unsigned_abs());
        let own = self.db.total_changes();
        {
            let mut cache = self.counts.borrow_mut();
            let expired =
                cache.other != other && cache.since.is_none_or(|t| t.elapsed() >= COUNTS_STALE_OK);
            if cache.own != own || expired || cache.entries.len() > 256 {
                cache.own = own;
                cache.other = other;
                cache.since = Some(std::time::Instant::now());
                cache.entries.clear();
            }
            if let Some(hit) = cache.entries.get(&key) {
                return Ok(hit.clone());
            }
        }
        let rows = self.count_rows(sql, args)?;
        self.counts.borrow_mut().entries.insert(key, rows.clone());
        Ok(rows)
    }

    fn count_rows(
        &self,
        sql: &str,
        args: &[rusqlite::types::Value],
    ) -> rusqlite::Result<Vec<(String, u32)>> {
        let mut stmt = self.db.prepare_cached(sql)?;
        let rows = stmt.query_map(params_from_iter(args.iter()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
        })?;
        rows.collect()
    }

    /// Keys of this PC's sharers: those of the listings published here. Re-read
    /// at most every 5 minutes (a new key is rare).
    /// On a server, also those of the linked applications (see `owner_keys`).
    fn own_keys(&self) -> rusqlite::Result<Vec<String>> {
        if let Some((at, keys)) = &*self.own.borrow() {
            if at.elapsed() < std::time::Duration::from_secs(300) {
                return Ok(keys.clone());
            }
        }
        let mut keys = self
            .db
            // On two narrow indexes: without `fiches_propres`, SQLite re-read
            // every listing of this PC.
            .prepare_cached(
                "SELECT DISTINCT publisher FROM fiches INDEXED BY fiches_publisher
                 WHERE +rowid IN (SELECT rowid FROM fiches INDEXED BY fiches_origin WHERE origin = 'moi')",
            )?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for key in crate::owner_keys::load() {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        *self.own.borrow_mut() = Some((std::time::Instant::now(), keys.clone()));
        Ok(keys)
    }

    pub fn search(&self, q: &SearchQuery) -> rusqlite::Result<SearchResult> {
        let tracker = steps::StepTracker::new(q.tracker.as_deref());
        let mut filters: Vec<String> = Vec::new();
        let mut args: Vec<rusqlite::types::Value> = Vec::new();

        // A torrent fingerprint (or a magnet link) finds its listings directly.
        let hash = veldra_core::catalogue_sql::query_hash(&q.query);
        let fts = if hash.is_some() {
            None
        } else {
            fts_query(&q.query)
        };
        if let Some(hash) = &hash {
            filters.push("f.id IN (SELECT id FROM fiche_hashes WHERE hash = ?)".into());
            args.push(hash.clone().into());
        }
        if let Some(fts) = &fts {
            filters.push("f.id IN (SELECT id FROM fiches_fts WHERE fiches_fts MATCH ?)".into());
            args.push(fts.clone().into());
        }
        if let Some(min) = q.year_min {
            // `+`: tested on the list index being walked (see `view_indexes`).
            // Through the year index, SQLite re-read every listing of the
            // range (#200, #217).
            filters.push("+f.year >= ?".into());
            args.push(i64::from(min).into());
        }
        if let Some(max) = q.year_max {
            filters.push("+f.year <= ?".into());
            args.push(i64::from(max).into());
        }
        if q.hide_adult {
            filters.push("f.adult = 0".into());
        }
        let unindexed = self.is_unindexed()?;
        // Dead torrents (see `health`), hidden until seen again, and worse
        // copies: the same for every search, worked out once (see `left_out`).
        let left_out = !unindexed && self.refresh_left_out()?;
        if left_out {
            filters.push(left_out::NOT_LEFT_OUT.into());
        } else if unindexed {
            filters.push(veldra_core::catalogue_sql::hide_dead_by_row(
                veldra_core::catalogue_sql::HIDE_DEAD,
            ));
        } else {
            filters.push(veldra_core::catalogue_sql::HIDE_DEAD.into());
        }
        // Masked by removal votes, unless searched by exact name (see `removals`).
        filters.push(veldra_core::catalogue_sql::HIDE_REMOVED.into());
        let exact = veldra_core::catalogue_sql::exact_query(&q.query);
        args.extend([exact.clone().into(), exact.into()]);
        // Same file published several times: a single card (see `copies`).
        // Written for a whole read of the catalogue: see `near` below.
        if unindexed {
            filters.push(veldra_core::catalogue_sql::hide_dead_by_row(
                &copies::hide_lesser_sql(),
            ));
            args.push(copies::doubtful_arg());
        } else if !left_out {
            filters.push(copies::hide_lesser_bulk_sql());
            args.push(copies::doubtful_arg());
        }
        // Badly rated sharers beyond the Settings threshold (see `reputation`).
        if let Some(max) = q.hide_publishers {
            filters.push(format!("NOT {}", reputation::BELOW_SQL));
            args.push(max.into());
        }
        if let Some(work) = q.work.as_deref().filter(|w| works::is_valid(w)) {
            filters.push("f.id IN (SELECT id FROM fiche_works WHERE work = ?)".into());
            args.push(work.to_owned().into());
        }
        filters::push(
            &q.advanced,
            crate::import::text::now(),
            &mut filters,
            &mut args,
        );
        let own = if q.advanced.owner.is_some() {
            self.own_keys()?
        } else {
            Vec::new()
        };
        // A fingerprint or a work already narrow the listings to read.
        if unindexed && hash.is_none() && q.work.is_none() {
            return self.search_unindexed(q, fts.as_deref(), filters, args, &own);
        }
        filters::push_owner(&q.advanced, &own, &mut filters, &mut args);
        let base_where = where_clause(&filters);

        // Counters per category: computed before the category filter,
        // so that the tabs show what each category contains.
        let counts = self.cached_counts(
            &format!("SELECT f.category, COUNT(*) FROM fiches f {base_where} GROUP BY f.category"),
            &args,
        )?;
        tracker.passed(steps::Step::Counters);

        if let Some(cat) = q.category.as_deref().and_then(Category::parse) {
            filters.push("f.category = ?".into());
            args.push(cat.as_str().to_owned().into());
        }
        // Counters per genre: before the genre filter, for the same reason.
        let mut genres = Vec::new();
        let mut genre_chosen = false;
        if let Some(cat) = q.category.as_deref().and_then(Category::parse) {
            let sql = format!(
                "SELECT g.genre, COUNT(*) FROM fiche_genres g JOIN fiches f ON f.id = g.id
                 {} GROUP BY g.genre",
                where_clause(&filters)
            );
            let found: std::collections::HashMap<String, u32> =
                self.cached_counts(&sql, &args)?.into_iter().collect();
            genres = genre_rules(cat)
                .iter()
                .filter_map(|(slug, _)| found.get(*slug).map(|n| ((*slug).to_owned(), *n)))
                .collect();
            if let Some(g) = q.genre.as_deref().filter(|g| is_known(cat, g)) {
                genre_chosen = true;
                filters.push("f.id IN (SELECT id FROM fiche_genres WHERE genre = ?)".into());
                args.push(g.to_owned().into());
                // Listings of the genre found by their id in `fiches_par_id_tri`
                // (see `view_indexes`), which is enough for sorting and filters: without
                // the `+`, SQLite went through the category and re-read each
                // listing in full (24 s cold for Series › Drama).
                if let Some(f) = filters.iter_mut().find(|f| *f == "f.category = ?") {
                    *f = "+f.category = ?".into();
                }
            }
        }
        let full_where = where_clause(&filters);

        let category = q.category.as_deref().and_then(Category::parse);
        let total = if genre_chosen {
            self.cached_counts(
                &format!("SELECT '', COUNT(*) FROM fiches f {full_where}"),
                &args,
            )?
            .first()
            .map_or(0, |(_, n)| *n)
        } else {
            // Already counted above, no need to read the catalogue again.
            counts
                .iter()
                .filter(|(c, _)| category.is_none_or(|cat| cat.as_str() == c))
                .map(|(_, n)| *n)
                .sum()
        };
        tracker.passed(steps::Step::Sharers);

        // Torrents of a series, default order: season then episode, as
        // numbers (S02E3 before S02E12), the complete season at the head of its season.
        let by_episode = q.work.as_deref().is_some_and(|w| w.starts_with("tv:"))
            && matches!(q.sort.as_str(), "" | "recent");
        let episodes = format!("episode_key({NAME_SQL}), f.title COLLATE NOCASE");
        let order = match q.sort.as_str() {
            _ if by_episode => episodes.as_str(),
            "titre" => "f.title COLLATE NOCASE ASC",
            "titre_desc" => "f.title COLLATE NOCASE DESC",
            "annee" => "f.year IS NULL, f.year DESC, f.title COLLATE NOCASE",
            "annee_asc" => "f.year IS NULL, f.year ASC, f.title COLLATE NOCASE",
            "taille" => "f.size_bytes DESC",
            "taille_asc" => "f.size_bytes ASC",
            // Trust of the sharer (#239): rated sharers by score, then
            // Archive.org and this PC, then the unknown ones.
            "confiance" => {
                "coalesce((SELECT CASE WHEN p.weight >= 0.5 THEN p.score END \
                 FROM publisher_reputation p WHERE p.publisher = f.publisher), \
                 CASE WHEN f.origin IN ('archive', 'moi') THEN 0.4 ELSE -0.1 END) DESC, \
                 f.added_at DESC, f.rowid DESC"
            }
            // Arrival date on this PC: an Archive.org import (dated the day
            // of the import) no longer hides the listings received from peers after it.
            // On equal dates (listings from before this date, see migration 16),
            // the arrival order (rowid) breaks the tie.
            "ancien" => "f.added_at ASC, f.rowid ASC",
            _ => "f.added_at DESC, f.rowid DESC",
        };
        // With searched words and the default order, the listings whose
        // TITLE contains all the words come before those that have them
        // only in the description: "One Piece" shows One Piece first.
        let ranked;
        let order = match fts.as_deref().and_then(title_query) {
            Some(title) if matches!(q.sort.as_str(), "" | "recent") && !by_episode => {
                ranked = format!(
                    "f.id IN (SELECT id FROM fiches_fts WHERE fiches_fts MATCH '{title}') DESC, {order}"
                );
                ranked.as_str()
            }
            _ => order,
        };
        let limit = q.limit.clamp(1, PAGE_MAX);
        // The listings of dubious sharers come after all the others
        // (see `reputation`): two lists one after the other, each in
        // the requested order. Without a dubious sharer, a single one.
        // Bare listings (see `bare`) come after the complete ones in the same way.
        let demoted: bool = self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM fiches_reputation WHERE score <= ?1)
                 OR EXISTS (SELECT 1 FROM fiches_bare)",
            [reputation::DOUBTFUL],
            |r| r.get(0),
        )?;
        // The first pages only look at a few listings: comparing these alone
        // is faster than listing the repeated names of the whole catalogue.
        // Searched words are all sorted before the page, whatever its rank.
        let near = q.offset < NEAR_OFFSET && fts.is_none();
        let page_clause = |filters: &[String]| {
            let sql = where_clause(filters);
            if near {
                veldra_core::catalogue_sql::hide_dead_by_row(
                    &sql.replace(&copies::hide_lesser_bulk_sql(), &copies::hide_lesser_sql()),
                )
            } else {
                sql
            }
        };
        let lower = format!("({} OR {})", reputation::BELOW_SQL, bare::IS_BARE_SQL);
        let items = if demoted {
            let mut low = filters.clone();
            low.push(lower.clone());
            let mut low_args = args.clone();
            low_args.push(reputation::DOUBTFUL.into());
            let low_where = where_clause(&low);
            let low_total = self
                .cached_counts(
                    &format!("SELECT '', COUNT(*) FROM fiches f {low_where}"),
                    &low_args,
                )?
                .first()
                .map_or(0, |(_, n)| *n);
            let mut high = filters.clone();
            high.push(format!("NOT {lower}"));
            let mut high_args = args.clone();
            high_args.push(reputation::DOUBTFUL.into());
            let high_total = total.saturating_sub(low_total);
            tracker.passed(steps::Step::Page);
            let mut items = Vec::new();
            if q.offset < high_total {
                items = self.page(&page_clause(&high), &high_args, order, limit, q.offset)?;
            }
            let room = limit.saturating_sub(items.len() as u32);
            if room > 0 && low_total > 0 {
                let skip = q.offset.saturating_sub(high_total);
                items.extend(self.page(&page_clause(&low), &low_args, order, room, skip)?);
            }
            items
        } else {
            tracker.passed(steps::Step::Page);
            self.page(&page_clause(&filters), &args, order, limit, q.offset)?
        };

        let suggestion = if total == 0 && fts.is_some() {
            self.suggest(&q.query, q.hide_adult)?
        } else {
            None
        };
        Ok(SearchResult {
            total,
            counts,
            genres,
            items,
            suggestion,
        })
    }

    /// A page of the grid: listings of `full_where`, in the order `order`.
    /// The page is first chosen on the indexes alone, then only its
    /// listings are read: sorting while reading everything (`json` contains the image)
    /// re-read thousands of listings to show 48. What is stored after the image
    /// (`origin`) comes from the index too, and the torrent name from
    /// `fiche_search`: reading 60 images for each page was most of the work
    /// of a busy service.
    fn page(
        &self,
        full_where: &str,
        args: &[rusqlite::types::Value],
        order: &str,
        limit: u32,
        offset: u32,
    ) -> rusqlite::Result<Vec<ListingSummary>> {
        let chosen: Vec<(i64, String)> = self
            .db
            .prepare(&format!(
                "SELECT f.rowid, f.origin FROM fiches f {full_where}
                 ORDER BY {order} LIMIT {limit} OFFSET {offset}"
            ))?
            .query_map(params_from_iter(args.iter()), |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let rows: Vec<String> = chosen.iter().map(|(row, _)| row.to_string()).collect();
        let sql = format!(
            "SELECT f.id, f.category, f.title, f.year, f.subtitle, f.size_bytes, f.publisher,
                    f.publisher_name,
                    f.has_image OR EXISTS (SELECT 1 FROM complements c WHERE c.fiche_id = f.id
                        AND json_extract(c.json, '$.image_hex') IS NOT NULL),
                    f.rowid, {NAME_SQL},
                    (SELECT group_concat(genre) FROM fiche_genres g WHERE g.id = f.id),
                    {rating},
                    (SELECT printf('%.4f|%.4f', score, weight) FROM publisher_reputation p
                     WHERE p.publisher = f.publisher),
                    {copies},
                    coalesce((SELECT warn FROM publisher_bare b WHERE b.publisher = f.publisher), 0),
                    EXISTS (SELECT 1 FROM fiches_removed x WHERE x.id = f.id)
             FROM fiches f WHERE f.rowid IN ({rows})",
            rating = reviews::RATING_SQL,
            copies = veldra_core::catalogue_sql::hide_dead_by_row(&copies::count_sql()),
            rows = rows.join(","),
        );
        let ranks: HashMap<i64, (usize, String)> = chosen
            .into_iter()
            .enumerate()
            .map(|(rank, (row, origin))| (row, (rank, origin)))
            .collect();
        let mut stmt = self.db.prepare(&sql)?;
        let mut items = stmt
            .query_map([], |r| {
                let publisher: String = r.get(6)?;
                let category: String = r.get(1)?;
                let title: String = r.get(2)?;
                let name: String = r.get(10)?;
                let episode = (category == "serie")
                    .then(|| Episode::from_name(&name))
                    .flatten();
                let variant = variant::of(&name);
                let genres: Option<String> = r.get(11)?;
                let rating = reviews::parse_rating(r.get(12)?);
                let reputation: Option<String> = r.get(13)?;
                let copies: u32 = r.get(14)?;
                let publisher_bare_warn: bool = r.get(15)?;
                let removed: bool = r.get(16)?;
                let (rank, origin) = ranks.get(&r.get(9)?).cloned().unwrap_or_default();
                let summary = ListingSummary {
                    id: r.get(0)?,
                    category,
                    title,
                    year: r.get(3)?,
                    subtitle: r.get(4)?,
                    size_bytes: r.get::<_, i64>(5)? as u64,
                    publisher_fingerprint: fingerprint_hex(&publisher),
                    publisher_name: r.get(7)?,
                    has_image: r.get(8)?,
                    publisher_rank: (origin != crate::shares::ORIGIN)
                        .then(|| reputation::rank_of_row(reputation.as_deref())),
                    origin,
                    episode,
                    variant,
                    genres: genres
                        .map(|g| g.split(',').map(str::to_owned).collect())
                        .unwrap_or_default(),
                    rating,
                    copies,
                    publisher_bare_warn,
                    removed,
                };
                Ok((rank, summary))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        items.sort_by_key(|(rank, _)| *rank);
        Ok(items.into_iter().map(|(_, summary)| summary).collect())
    }

    /// Adds to existing listings the plain form of their title in
    /// the search index (see `suggest::plain`).
    fn index_plain_titles(&self) -> rusqlite::Result<()> {
        let rows: Vec<(String, String)> = {
            let mut stmt = self.db.prepare("SELECT id, title FROM fiches")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let tx = self.db.unchecked_transaction()?;
        for (id, title) in rows {
            let plain = suggest::plain(&title);
            if plain != title.to_lowercase() {
                tx.execute(
                    "UPDATE fiches_fts SET body = ?2 || ' ' || body WHERE id = ?1",
                    rusqlite::params![id, plain],
                )?;
            }
        }
        tx.commit()
    }

    /// Rows of the Archive.org listings to remove (#256): all of them, from
    /// this PC's import or from peers, except my shares and the listings of
    /// a torrent in `keep` (lowercase info hashes being downloaded or seeded).
    pub fn archive_org_plan(&self, keep: &[String]) -> rusqlite::Result<Vec<i64>> {
        let keep = serde_json::to_string(keep).unwrap_or_else(|_| "[]".into());
        self.db
            .prepare(&format!(
                "SELECT rowid FROM fiches f INDEXED BY fiches_origin WHERE {ARCHIVE_SOURCE_BARE}
                   AND origin != ?1
                   AND NOT EXISTS (SELECT 1 FROM fiche_hashes h WHERE h.id = f.id
                       AND lower(h.hash) IN (SELECT value FROM json_each(?2)))"
            ))?
            .query_map(params![crate::shares::ORIGIN, keep], |r| r.get(0))?
            .collect()
    }

    /// Removes the listings of `rows` (see `archive_org_plan`).
    pub fn remove_rows(&self, rows: &[i64]) -> rusqlite::Result<usize> {
        if rows.is_empty() {
            return Ok(0);
        }
        let rows = serde_json::to_string(rows).unwrap_or_default();
        self.remove_where("rowid IN (SELECT value FROM json_each(?1))", &rows)
    }

    /// Recomputes what is derived from the reviews and votes: sharers'
    /// reputation, bare listings and listings masked by removal votes, all on
    /// this connection. The service uses `refresh_in_background`.
    #[cfg(test)]
    pub fn refresh_derived(&self, now: u64) -> rusqlite::Result<()> {
        // Reputation of sharers from the kept reviews (see `reputation`).
        self.refresh_reputation(now)?;
        // Bare listings and their warnings depend on the levels just computed.
        self.apply_bare(&self.bare_plan()?)?;
        // Listings masked by removal votes (see `removals`).
        self.refresh_removed(now)?;
        Ok(())
    }

    /// One-off tidy tasks done in the background after an
    /// update (see `tidy_plan`), rather than a migration that would delay
    /// startup: each only once.
    pub fn tidy_once(&self) -> rusqlite::Result<()> {
        self.db
            .execute_batch("CREATE TABLE IF NOT EXISTS taches_faites (name TEXT PRIMARY KEY)")?;
        let done = |name: &str| -> rusqlite::Result<bool> {
            self.db.query_row(
                "SELECT EXISTS (SELECT 1 FROM taches_faites WHERE name = ?1)",
                [name],
                |r| r.get(0),
            )
        };
        if !done("titres-trait-union")? {
            self.index_joined_titles()?;
            self.db.execute(
                "INSERT OR IGNORE INTO taches_faites (name) VALUES ('titres-trait-union')",
                [],
            )?;
        }
        if !done("titres-nom-logiciel")? {
            let removed = self.remove_name_only_titles()?;
            if removed > 0 {
                eprintln!("catalogue cleanup: {removed} listings titled only \"Veldra\" removed");
            }
            self.db.execute(
                "INSERT OR IGNORE INTO taches_faites (name) VALUES ('titres-nom-logiciel')",
                [],
            )?;
        }
        Ok(())
    }

    /// Removes the peers' listings titled only with the software's name
    /// (see `reserved`), kept before they were refused.
    fn remove_name_only_titles(&self) -> rusqlite::Result<usize> {
        let ids: Vec<String> = {
            let mut stmt = self.db.prepare(
                "SELECT id, title FROM fiches WHERE origin = ?1 AND title LIKE '%v%ldra%'",
            )?;
            let rows = stmt.query_map([ORIGIN_PEER], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            rows.filter_map(Result::ok)
                .filter(|(_, title)| reserved::is_name_only(title))
                .map(|(id, _)| id)
                .collect()
        };
        let mut removed = 0;
        for id in ids {
            removed += self.remove_where("id = ?1", &id)?;
        }
        Ok(removed)
    }

    /// Adds to existing listings their hyphenated words written as
    /// one block (see `fts_title`). Reads the titles index, not the listings.
    fn index_joined_titles(&self) -> rusqlite::Result<()> {
        let rows: Vec<(i64, String)> = {
            let mut stmt = self.db.prepare(
                "SELECT rowid, title FROM fiches INDEXED BY fiches_title WHERE title LIKE '%-%'",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let tx = self.db.unchecked_transaction()?;
        for (row, title) in rows {
            let joined = suggest::joined(&title);
            if !joined.is_empty() {
                tx.execute(
                    "UPDATE fiches_fts SET title = title || ' ' || ?2
                     WHERE rowid = (SELECT fts_row(id) FROM fiches WHERE rowid = ?1)
                       AND title NOT LIKE '% ' || ?2",
                    rusqlite::params![row, joined],
                )?;
            }
        }
        tx.commit()
    }

    /// Title closest to a search that returned nothing.
    fn suggest(&self, query: &str, hide_adult: bool) -> rusqlite::Result<Option<String>> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT DISTINCT title FROM fiches WHERE NOT (?1 AND adult = 1)")?;
        let titles: Vec<String> = stmt
            .query_map([hide_adult], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(suggest::best(query, titles.iter().map(String::as_str)))
    }

    /// Image of a listing (hexadecimal), loaded separately by the grid.
    /// True if the listing is X content (tag or genre).
    pub fn is_adult(&self, id: &str) -> rusqlite::Result<bool> {
        self.db
            .query_row("SELECT adult FROM fiches WHERE id = ?1", [id], |r| r.get(0))
            .optional()
            .map(|a| a.unwrap_or(false))
    }

    pub fn image(&self, id: &str) -> rusqlite::Result<Option<String>> {
        // Only the image is extracted: re-reading and decoding the whole listing
        // (80 KB on average) for each thumbnail slowed down the grid.
        let own: Option<String> = self
            .db
            .query_row(
                "SELECT json_extract(json, '$.image_hex') FROM fiches
                 WHERE id = ?1 AND has_image = 1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        if own.is_some() {
            return Ok(own);
        }
        self.db
            .query_row(
                &format!(
                    "SELECT json_extract(c.json, '$.image_hex') FROM complements c
                     WHERE c.fiche_id = ?1 AND json_extract(c.json, '$.image_hex') IS NOT NULL
                     {} LIMIT 1",
                    complements::CHOICE_ORDER
                ),
                [id],
                |r| r.get(0),
            )
            .optional()
    }

    /// Notes that a listing was just opened (it stays longer
    /// in the peer listings cache).
    /// Genres of a listing (empty if the table is missing or nothing is classified).
    fn genres_of_listing(&self, id: &str) -> Vec<String> {
        let Ok(mut stmt) = self
            .db
            .prepare_cached("SELECT genre FROM fiche_genres WHERE id = ?1 ORDER BY genre")
        else {
            return Vec::new();
        };
        stmt.query_map([id], |r| r.get(0))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn mark_opened(&self, id: &str) {
        let _ = self.db.execute(
            "UPDATE fiches SET last_opened = unixepoch() WHERE id = ?1",
            [id],
        );
    }

    pub fn get(&self, id: &str) -> rusqlite::Result<Option<ListingDetail>> {
        let row: Option<(String, String)> = self
            .db
            .query_row("SELECT json, origin FROM fiches WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let complement = self.complement_for(id)?;
        let work = self.work_of(id)?;
        let health = self.health_of(id);
        let genres = self.genres_of_listing(id);
        Ok(row.and_then(|(json, origin)| {
            let mut listing: Listing = serde_json::from_str(&json).ok()?;
            let theirs = origin != crate::shares::ORIGIN;
            let reputation = theirs
                .then(|| self.reputation_of(&listing.body.publisher).ok())
                .flatten();
            let publisher_bare = theirs
                .then(|| self.publisher_bare(&listing.body.publisher).ok().flatten())
                .flatten();
            let bare = self.is_bare(id).unwrap_or(false);
            // Display only: the signed listing stays intact in the database.
            if let Some(c) = &complement {
                crate::enrich::apply_complement(&mut listing.body, &c.body);
            }
            Some(ListingDetail {
                id: listing.id(),
                origin,
                publisher_fingerprint: fingerprint_hex(&listing.body.publisher),
                detail_keys: listing.body.category.detail_keys().to_vec(),
                work,
                variant: variant::of(
                    listing
                        .body
                        .details
                        .get("torrent")
                        .map_or(&listing.body.title, |t| t),
                ),
                genres,
                health,
                nfo: crate::nfo::from_details(&listing.body.details),
                reputation,
                bare,
                publisher_bare,
                listing,
            })
        }))
    }
}

impl Catalogue {
    /// Peer listings to forget when the listings exceed `limit + 200 MB`:
    /// from least recently opened to most recent, just enough to get back
    /// under the limit. Sources and shares are never concerned. Only reads:
    /// see `trim_in_background`.
    fn trim_plan(&self, limit_bytes: u64) -> rusqlite::Result<Vec<String>> {
        const GRACE: u64 = 200 * 1024 * 1024;
        self.trim_plan_to(limit_bytes, GRACE)
    }

    fn trim_plan_to(&self, limit: u64, grace: u64) -> rusqlite::Result<Vec<String>> {
        // Busy pages overestimate the weight of the listings and are read right
        // away: the exact computation (all listings re-read) is reserved
        // for the case where the limit might be exceeded.
        if self.used_pages_bytes()? <= limit.saturating_add(grace) {
            return Ok(Vec::new());
        }
        let used = self.data_bytes()?;
        if used <= limit.saturating_add(grace) {
            return Ok(Vec::new());
        }
        let excess = used - limit;
        let mut stmt = self.db.prepare(
            "SELECT id, octet_length(json) + COALESCE((SELECT SUM(octet_length(c.json))
                    FROM complements c WHERE c.fiche_id = fiches.id), 0)
             FROM fiches WHERE origin = 'pair'
             ORDER BY last_opened ASC, published_at ASC",
        )?;
        let mut rows = stmt.query([])?;
        let (mut ids, mut freed) = (Vec::new(), 0u64);
        while freed < excess {
            let Some(row) = rows.next()? else { break };
            ids.push(row.get::<_, String>(0)?);
            freed += row.get::<_, i64>(1)?.unsigned_abs();
        }
        Ok(ids)
    }

    /// Forgets a batch of `trim_plan`.
    fn forget_peers(&self, ids: &[String]) -> rusqlite::Result<usize> {
        let tx = self.db.unchecked_transaction()?;
        let mut removed = 0;
        for id in ids {
            let peer: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM fiches WHERE id = ?1 AND origin = 'pair')",
                [id],
                |r| r.get(0),
            )?;
            // Became a listing of this PC since the plan was made.
            if !peer {
                continue;
            }
            tx.execute("DELETE FROM fiches_fts WHERE rowid = fts_row(?1)", [id])?;
            tx.execute("DELETE FROM fiche_genres WHERE id = ?1", [id])?;
            removed += tx.execute("DELETE FROM fiches WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(removed)
    }

    /// After `forget_peers`: what was attached to the listings, then the disk
    /// space. `VACUUM` rewrites everything that is kept, so it only runs when
    /// a quarter of the file is empty: giving back 200 MB must not rewrite
    /// 6 GB. The empty pages are reused by the next listings anyway.
    fn finish_trim(&self) -> rusqlite::Result<()> {
        self.drop_orphan_complements()?;
        self.drop_orphan_reviews()?;
        self.drop_orphan_removals()?;
        let worth_it: bool = self.db.query_row(
            "SELECT f.freelist_count * 4 > p.page_count
             FROM pragma_page_count() p, pragma_freelist_count() f",
            [],
            |r| r.get(0),
        )?;
        if worth_it {
            self.db.execute_batch("VACUUM;")?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn trim_peers_to(&self, limit: u64, grace: u64) -> rusqlite::Result<usize> {
        let removed = self.forget_peers(&self.trim_plan_to(limit, grace)?)?;
        self.finish_trim()?;
        Ok(removed)
    }

    fn used_pages_bytes(&self) -> rusqlite::Result<u64> {
        self.db.query_row(
            "SELECT (p.page_count - f.freelist_count) * s.page_size
             FROM pragma_page_count() p, pragma_freelist_count() f, pragma_page_size() s",
            [],
            |r| r.get::<_, i64>(0).map(|n| n.max(0).unsigned_abs()),
        )
    }

    /// `octet_length` reads the size in the header of each row; `length`
    /// re-read every listing, image included.
    fn data_bytes(&self) -> rusqlite::Result<u64> {
        self.db.query_row(
            "SELECT (SELECT COALESCE(SUM(octet_length(json)), 0) FROM fiches)
                  + (SELECT COALESCE(SUM(octet_length(json)), 0) FROM complements)",
            [],
            |r| r.get::<_, i64>(0).map(|n| n.max(0).unsigned_abs()),
        )
    }
}

fn set_genres(tx: &Connection, id: &str, genres: &[&str]) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM fiche_genres WHERE id = ?1", [id])?;
    for g in genres {
        tx.execute(
            "INSERT INTO fiche_genres (id, genre) VALUES (?1, ?2)",
            params![id, g],
        )?;
    }
    Ok(())
}

fn where_clause(filters: &[String]) -> String {
    if filters.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", filters.join(" AND "))
    }
}

/// Secondary line of the card: the artist for music, the author for a
/// book, the director for a movie...
fn subtitle(listing: &Listing) -> Option<String> {
    [
        "artiste",
        "auteur",
        "realisation",
        "studio",
        "editeur",
        "version",
    ]
    .iter()
    .find_map(|k| listing.body.details.get(*k).cloned())
}

pub(crate) fn fingerprint_hex(publisher: &str) -> String {
    hex::decode(publisher)
        .ok()
        .and_then(|v| <[u8; 32]>::try_from(v).ok())
        .map(|k| fingerprint_of(&k))
        .unwrap_or_default()
}

/// Turns the input into a safe FTS5 query: each word becomes a quoted
/// prefix, all the words must be present.
/// The same work from the same source, by the same publisher, is kept
/// only once.
pub fn source_key(listing: &Listing) -> Option<String> {
    let (name, id) = listing.body.external_ids.iter().next()?;
    Some(format!("{}:{name}:{id}", listing.body.publisher))
}

/// Title stored in the search index: with its hyphenated words
/// written as one block ("spiderman" finds "Spider-Man").
fn fts_title(title: &str) -> String {
    let joined = suggest::joined(title);
    if joined.is_empty() {
        title.to_owned()
    } else {
        format!("{title} {joined}")
    }
}

/// Listings removed per tidy batch (see `tidy_batch`): a few
/// seconds of writing at most, the catalogue reads continue.
pub const TIDY_BATCH: usize = 300;

/// End of the source of a listing imported from Archive.org (see `source_key`):
/// ":archive_org:<identifier>".
fn archive_suffix(listing: &Listing) -> Option<String> {
    let key = source_key(listing)?;
    let (_, item) = key.split_once(":archive_org:")?;
    Some(format!(":archive_org:{item}"))
}

/// SQL condition: listing imported from Archive.org (see `source_key`).
const ARCHIVE_SOURCE_BARE: &str = r"source LIKE '%:archive\_org:%' ESCAPE '\'";

/// Origin of the listings received from peers (see `crate::peers::ORIGIN`).
const ORIGIN_PEER: &str = "pair";

/// Genre of the X content listings (see `veldra_core::genres`).
const ADULT_GENRE: &str = "xxx";

/// Tolerated advance on a listing's date (skewed clocks). Beyond it, the
/// listing would stay at the head of the most recent and cause the others
/// to be erased from the cache first.
const MAX_FUTURE_SECS: u64 = 24 * 3600;

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Tags that signal adult content (local filtering).
fn is_adult(tags: &[String]) -> bool {
    const MARKERS: [&str; 5] = ["adulte", "adult", "nsfw", "xxx", "18+"];
    tags.iter()
        .any(|t| MARKERS.contains(&t.trim().to_lowercase().as_str()))
}

/// Same question as `fts_query`, limited to the title column. The words
/// contain only letters and digits (see `fts_query`): the
/// string can go as is into the SQL query.
fn title_query(fts: &str) -> Option<String> {
    if fts.contains('\'') {
        return None;
    }
    let terms: Vec<String> = fts.split(' ').map(|t| format!("title : {t}")).collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .take(8)
        .map(|t| format!("\"{t}\"*"))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata;

    #[test]
    fn future_dated_listing_is_refused() {
        let c = filled();
        let (_, sample) = c.since(0, 1).unwrap().remove(0);
        let id = veldra_core::Identity::generate();
        let signed_at = |at: u64| {
            let mut body = sample.body.clone();
            body.publisher = id.public_key_hex();
            body.published_at = at;
            body.sign(&id).unwrap()
        };
        assert!(c
            .insert(&signed_at(unix_now() + 2 * 24 * 3600), "pair")
            .is_err());
        assert!(c.insert(&signed_at(i64::MAX as u64), "pair").is_err());
        assert!(c.insert(&signed_at(unix_now() + 60), "pair").is_ok());
    }

    #[test]
    fn recent_additions_by_arrival_date() {
        let c = filled();
        // Everything already there arrived an hour ago.
        c.db.execute(
            "UPDATE fiches SET added_at = ?1",
            [unix_now() as i64 - 3600],
        )
        .unwrap();
        let (_, sample) = c.since(0, 1).unwrap().remove(0);
        let id = veldra_core::Identity::generate();
        let mut body = sample.body.clone();
        body.publisher = id.public_key_hex();
        body.title = "Arrivée tardive".into();
        body.external_ids.clear();
        body.magnet = None;
        // Published a year ago, but received now: at the head of the additions.
        body.published_at = unix_now() - 365 * 24 * 3600;
        let late = body.sign(&id).unwrap();
        c.insert(&late, "pair").unwrap();
        let recent = search(&c, |_| {});
        assert_eq!(recent.items[0].title, "Arrivée tardive");
        let added: i64 =
            c.db.query_row(
                "SELECT added_at FROM fiches WHERE id = ?1",
                [late.id()],
                |r| r.get(0),
            )
            .unwrap();
        // Received again: it keeps its arrival date.
        c.db.execute(
            "UPDATE fiches SET added_at = ?1 WHERE id = ?2",
            params![added - 10, late.id()],
        )
        .unwrap();
        c.insert(&late, "pair").unwrap();
        let kept: i64 =
            c.db.query_row(
                "SELECT added_at FROM fiches WHERE id = ?1",
                [late.id()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, added - 10);
        let oldest = search(&c, |q| {
            q.sort = "ancien".into();
            q.limit = 1000;
        });
        assert_eq!(oldest.items.last().unwrap().title, "Arrivée tardive");
    }

    #[test]
    fn recognizes_adult_labels() {
        let tags = |v: &[&str]| v.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        assert!(is_adult(&tags(&["film", " NSFW "])));
        assert!(is_adult(&tags(&["18+"])));
        assert!(!is_adult(&tags(&["adultes et enfants", "famille"])));
    }

    fn filled() -> Catalogue {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        c
    }

    fn search(c: &Catalogue, f: impl FnOnce(&mut SearchQuery)) -> SearchResult {
        let mut q = SearchQuery {
            limit: 50,
            ..Default::default()
        };
        f(&mut q);
        c.search(&q).unwrap()
    }

    #[test]
    fn search_without_accents_and_by_prefix() {
        let c = filled();
        let r = search(&c, |q| q.query = "miserab".into());
        assert_eq!(r.items.len(), 1);
        assert_eq!(r.items[0].title, "Les Misérables");
        assert_eq!(
            search(&c, |q| q.query = "vingt mille LIEUES".into()).total,
            1
        );
    }

    /// "Others": my listings that came back from peers (same key, origin
    /// "pair") are not in it; "My listings" shows them.
    #[test]
    fn others_without_my_listings_returned_by_peers() {
        let c = Catalogue::in_memory().unwrap();
        let (_, sample) = filled().since(0, 1).unwrap().remove(0);
        let me = veldra_core::Identity::generate();
        let other = veldra_core::Identity::generate();
        let add = |id: &veldra_core::Identity, title: &str, origin: &str| {
            let mut body = sample.body.clone();
            body.publisher = id.public_key_hex();
            body.title = title.into();
            body.external_ids =
                std::collections::BTreeMap::from([("rss".to_owned(), title.to_owned())]);
            // Distinct torrents: otherwise the returned listing would be a duplicate.
            body.magnet = Some(format!("magnet:?xt=urn:btih:{:0>40}", title.len()));
            c.insert(&body.sign(id).unwrap(), origin).unwrap();
        };
        add(&me, "Publiee ici", "moi");
        add(&me, "Revenue des pairs", "pair");
        add(&other, "Fiche d'un autre", "pair");
        let titles = |owner: &str| {
            let mut t: Vec<String> = search(&c, |q| q.advanced.owner = Some(owner.into()))
                .items
                .into_iter()
                .map(|i| i.title)
                .collect();
            t.sort();
            t
        };
        assert_eq!(titles("autres"), ["Fiche d'un autre"]);
        assert_eq!(titles("moi"), ["Publiee ici", "Revenue des pairs"]);
    }

    /// My listing that came back from a peer, published separately for a torrent that this
    /// PC already published: no duplicate, in either direction.
    #[test]
    fn my_returned_listings_are_not_duplicates() {
        let c = Catalogue::in_memory().unwrap();
        let (_, sample) = filled().since(0, 1).unwrap().remove(0);
        let me = veldra_core::Identity::generate();
        let other = veldra_core::Identity::generate();
        let listing = |id: &veldra_core::Identity, source: &str, hash: char| {
            let mut body = sample.body.clone();
            body.publisher = id.public_key_hex();
            body.title = source.into();
            body.magnet = Some(format!(
                "magnet:?xt=urn:btih:{}",
                hash.to_string().repeat(40)
            ));
            body.external_ids =
                std::collections::BTreeMap::from([("essai".to_owned(), source.to_owned())]);
            body.sign(id).unwrap()
        };
        c.insert(&listing(&me, "ici", 'a'), "moi").unwrap();
        assert!(c.insert(&listing(&me, "ailleurs", 'a'), "pair").is_err());
        // Other torrent, or listing from another sharer: they enter.
        c.insert(&listing(&me, "autre-torrent", 'b'), "pair")
            .unwrap();
        c.insert(&listing(&other, "meme-torrent", 'a'), "pair")
            .unwrap();
        // Came back first, published here afterwards: the peer's copy goes away.
        c.insert(&listing(&me, "revenue", 'c'), "pair").unwrap();
        c.insert(&listing(&me, "republiee", 'c'), "moi").unwrap();
        // Duplicate from before the fix: removed by the cleanup.
        c.insert(&listing(&me, "vieux-doublon", 'a'), "moi")
            .unwrap();
        c.db.execute(
            "UPDATE fiches SET origin = 'pair' WHERE title = 'vieux-doublon'",
            [],
        )
        .unwrap();
        assert_eq!(c.drop_own_echoes(None).unwrap(), None);
        c.db.execute_batch("CREATE INDEX fiches_par_id ON fiches(id, adult, origin)")
            .unwrap();
        assert_eq!(c.drop_own_echoes(None).unwrap(), Some(1));
        let mut titles: Vec<String> =
            c.db.prepare("SELECT title FROM fiches")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
        titles.sort();
        assert_eq!(
            titles,
            ["autre-torrent", "ici", "meme-torrent", "republiee"]
        );
    }

    /// Archive.org is no longer a source (#256): its listings are refused,
    /// and the ones already here go, except my shares and the torrents being
    /// downloaded or seeded.
    #[test]
    fn archive_org_listings_refused_then_removed() {
        let c = Catalogue::in_memory().unwrap();
        let (_, sample) = filled().since(0, 1).unwrap().remove(0);
        let listing = |item: &str, hash: char, kind: &str| {
            let id = veldra_core::Identity::generate();
            let mut body = sample.body.clone();
            body.publisher = id.public_key_hex();
            body.title = item.into();
            body.magnet = Some(format!(
                "magnet:?xt=urn:btih:{}",
                hash.to_string().repeat(40)
            ));
            body.external_ids =
                std::collections::BTreeMap::from([(kind.to_owned(), item.to_owned())]);
            body.sign(&id).unwrap()
        };
        assert!(c.insert(&listing("art_of_war", 'a', "archive_org"), "pair").is_err());
        assert!(c.insert(&listing("art_of_war", 'a', "archive_org"), "archive").is_err());
        // Listings kept from before: stored as Archive.org ones by hand.
        for (item, hash, origin) in [
            ("odyssee", 'b', "pair"),
            ("iliade", 'c', "archive"),
            ("eneide", 'd', "archive"),
            ("mine", 'e', crate::shares::ORIGIN),
        ] {
            c.insert(&listing(item, hash, "rss"), origin).unwrap();
        }
        c.insert(&listing("autre", 'f', "rss"), "pair").unwrap();
        c.db.execute_batch(
            "UPDATE fiches SET source = replace(source, ':rss:', ':archive_org:')
             WHERE title != 'autre'",
        )
        .unwrap();
        let downloading = vec!["d".repeat(40)];
        let plan = c.archive_org_plan(&downloading).unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(c.remove_rows(&plan).unwrap(), 2);
        let mut left: Vec<String> = c
            .db
            .prepare("SELECT title FROM fiches")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        left.sort();
        assert_eq!(left, ["autre", "eneide", "mine"]);
    }

    /// "spiderman" finds "Spider-Man", also for a listing from before
    /// (caught up by `tidy_once`).
    #[test]
    fn spiderman_finds_spider_man() {
        let c = Catalogue::in_memory().unwrap();
        let (_, sample) = filled().since(0, 1).unwrap().remove(0);
        let id = veldra_core::Identity::generate();
        let mut body = sample.body.clone();
        body.publisher = id.public_key_hex();
        body.title = "Spider-Man: No Way Home".into();
        body.description = String::new();
        body.external_ids =
            std::collections::BTreeMap::from([("essai".to_owned(), "spider".to_owned())]);
        c.insert(&body.sign(&id).unwrap(), "pair").unwrap();
        let found = |c: &Catalogue| search(c, |q| q.query = "spiderman".into()).total;
        assert_eq!(found(&c), 1);
        c.db.execute_batch("UPDATE fiches_fts SET title = 'Spider-Man: No Way Home'")
            .unwrap();
        assert_eq!(found(&c), 0);
        c.tidy_once().unwrap();
        assert_eq!(found(&c), 1);
    }

    /// A peer's listing titled only "Veldra" is refused; those kept before
    /// go away with `tidy_once`, the other titles stay.
    #[test]
    fn name_only_titles_from_peers_are_dropped() {
        let c = Catalogue::in_memory().unwrap();
        let (_, sample) = filled().since(0, 1).unwrap().remove(0);
        let id = veldra_core::Identity::generate();
        let signed = |title: &str, source: &str| {
            let mut body = sample.body.clone();
            body.publisher = id.public_key_hex();
            body.title = title.into();
            body.external_ids =
                std::collections::BTreeMap::from([("essai".to_owned(), source.to_owned())]);
            body.sign(&id).unwrap()
        };
        assert!(c.insert(&signed("Veldra", "a"), "pair").is_err());
        assert!(c.insert(&signed("Veldra Mesh 1080p", "b"), "pair").is_err());
        c.insert(&signed("Les chroniques de Veldra", "c"), "pair")
            .unwrap();
        // Kept before the rule: received while it did not exist yet.
        c.insert(&signed("VELDRA", "d"), "moi").unwrap();
        c.db.execute_batch("UPDATE fiches SET origin = 'pair'")
            .unwrap();
        let count = |c: &Catalogue| -> i64 {
            c.db.query_row("SELECT COUNT(*) FROM fiches", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count(&c), 2);
        c.tidy_once().unwrap();
        assert_eq!(count(&c), 1);
    }

    /// "One Piece": the listing that has these words in its title comes before
    /// those, more recent, that only have them in their description.
    #[test]
    fn title_ranks_before_description() {
        let c = Catalogue::in_memory().unwrap();
        let (_, sample) = filled().since(0, 1).unwrap().remove(0);
        let id = veldra_core::Identity::generate();
        let add = |title: &str, description: &str, at: i64| {
            let mut body = sample.body.clone();
            body.publisher = id.public_key_hex();
            body.title = title.into();
            body.description = description.into();
            body.external_ids =
                std::collections::BTreeMap::from([("rss".to_owned(), title.to_owned())]);
            let listing = body.sign(&id).unwrap();
            c.insert(&listing, "pair").unwrap();
            c.db.execute(
                "UPDATE fiches SET added_at = ?1 WHERE id = ?2",
                rusqlite::params![at, listing.id()],
            )
            .unwrap();
        };
        add("One Piece Film Red", "", 100);
        add(
            "Ghost Story Collection 001",
            "one story, piece by piece",
            300,
        );
        add("Concert live", "Piece number one", 200);
        let r = search(&c, |q| q.query = "one piece".into());
        assert_eq!(r.total, 3);
        assert_eq!(r.items[0].title, "One Piece Film Red");
        // Then, the most recent first, as without a search.
        assert_eq!(r.items[1].title, "Ghost Story Collection 001");
        // Another chosen sort keeps its order.
        let r = search(&c, |q| {
            q.query = "one piece".into();
            q.sort = "titre".into();
        });
        assert_eq!(r.items[0].title, "Concert live");
    }

    #[test]
    fn filter_by_category_and_count() {
        let c = filled();
        let all = search(&c, |_| {});
        let r = search(&c, |q| q.category = Some("musique".into()));
        assert!(r.items.iter().all(|i| i.category == "musique"));
        assert!(r.total > 0 && r.total < all.total);
        let music = all.counts.iter().find(|(k, _)| k == "musique").unwrap().1;
        assert_eq!(music, r.total);
    }

    #[test]
    fn filter_by_year_and_sort() {
        let c = filled();
        let r = search(&c, |q| {
            q.year_max = Some(1930);
            q.sort = "annee".into();
        });
        assert!(r.items.iter().all(|i| i.year.unwrap() <= 1930));
        assert!(r.items.windows(2).all(|w| w[0].year >= w[1].year));
    }

    #[test]
    fn hostile_input_without_error() {
        let c = filled();
        for q in ["\"", "NEAR(", "a OR", "*", "'; DROP TABLE fiches; --"] {
            search(&c, |s| s.query = q.into());
        }
        assert!(search(&c, |_| {}).total > 0);
    }

    #[test]
    fn subcategories() {
        let c = filled();
        let films = search(&c, |s| s.category = Some("film".into()));
        let horror = films
            .genres
            .iter()
            .find(|(g, _)| g == "horreur")
            .map(|(_, n)| *n);
        assert_eq!(horror, Some(2));
        let r = search(&c, |s| {
            s.category = Some("film".into());
            s.genre = Some("horreur".into());
        });
        assert_eq!(r.total, 2);
        // Unknown genre: ignored, no error.
        let r = search(&c, |s| {
            s.category = Some("film".into());
            s.genre = Some("'; DROP".into());
        });
        assert_eq!(r.total, films.total);
    }

    #[test]
    fn listing_detail() {
        let c = filled();
        let first = &search(&c, |_| {}).items[0];
        let d = c.get(&first.id).unwrap().unwrap();
        assert_eq!(d.origin, "archive");
        assert_eq!(c.remove_demo().unwrap(), 0);
        assert!(search(&c, |_| {}).total > 0);
        assert!(!c.since(0, 10).unwrap().is_empty());
        assert!(c.remove_origin("archive").unwrap() > 0);
        assert_eq!(search(&c, |_| {}).total, 0);
    }

    #[test]
    fn cleanup_only_removes_peer_listings() {
        let c = filled();
        let total = c.data_bytes().unwrap();
        // Half of the listings come from peers; one of them was opened.
        c.db.execute_batch(
            "UPDATE fiches SET origin = 'pair'
             WHERE id IN (SELECT id FROM fiches ORDER BY id LIMIT (SELECT COUNT(*) / 2 FROM fiches));",
        )
        .unwrap();
        let opened: String =
            c.db.query_row(
                "SELECT id FROM fiches WHERE origin = 'pair' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        c.get(&opened).unwrap();
        let others = |c: &Catalogue| -> i64 {
            c.db.query_row(
                "SELECT COUNT(*) FROM fiches WHERE origin != 'pair'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        let before = others(&c);

        // Under the limit (margin included): nothing moves.
        assert_eq!(c.trim_peers_to(total, 0).unwrap(), 0);
        assert_eq!(c.trim_peers_to(0, total).unwrap(), 0);

        // Zero limit: all the peer listings go away, never the others.
        let removed = c.trim_peers_to(0, 0).unwrap();
        assert!(removed > 0);
        assert_eq!(others(&c), before);
        let pairs: i64 =
            c.db.query_row(
                "SELECT COUNT(*) FROM fiches WHERE origin = 'pair'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pairs, 0);
    }

    #[test]
    fn opened_listing_goes_last() {
        let c = filled();
        c.db.execute_batch("UPDATE fiches SET origin = 'pair';")
            .unwrap();
        let ids: Vec<String> = {
            let mut st =
                c.db.prepare("SELECT id FROM fiches ORDER BY published_at")
                    .unwrap();
            let ids = st
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            ids
        };
        // The oldest listing would be removed first, unless it is opened.
        c.mark_opened(&ids[0]);
        let keep: u64 =
            c.db.query_row(
                "SELECT octet_length(json) FROM fiches WHERE id = ?1",
                [&ids[0]],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
            .unsigned_abs();
        c.trim_peers_to(keep, 0).unwrap();
        assert!(c.contains(&ids[0]).unwrap());
    }
}

#[cfg(test)]
mod episode_tests {
    /// The list reads the names in lowercase (see `NAME_SQL`).
    #[test]
    fn episodes_are_read_the_same_in_lowercase() {
        for name in [
            "One.Piece.E1175.VOSTFR.1080p.WEB.x264-TEAM",
            "Lupin S02E03 FRENCH",
            "[Site] Dark - Saison 2 [1080p]",
            "The_Wire_S01_COMPLETE_MULTi",
            "Show 3x07 byPhilou",
            "Breaking-Bad-S05E14-VF",
        ] {
            assert_eq!(
                format!("{:?}", Episode::from_name(name)),
                format!("{:?}", Episode::from_name(&name.to_lowercase())),
                "{name}"
            );
        }
    }

    use super::Episode;

    #[test]
    fn season_episode_or_complete() {
        let e = |name: &str| Episode::from_name(name);
        assert_eq!(
            e("NCIS.S03.FRENCH.1080p.WEB").unwrap(),
            Episode {
                season: Some(3),
                episode: None,
                complete: true
            }
        );
        assert_eq!(
            e("NCIS S03E05 MULTi 720p").unwrap(),
            Episode {
                season: Some(3),
                episode: Some(5),
                complete: false
            }
        );
        assert!(e("NCIS INTEGRALE FRENCH").unwrap().complete);
        assert!(e("Inception.2010.1080p").is_none());
    }

    /// The torrent name is read from the stored listing (no "body" level).
    #[test]
    fn badge_read_from_torrent_name() {
        use std::collections::BTreeMap;
        use veldra_core::listing::{Category, ListingBody, FORMAT_VERSION};
        use veldra_core::Identity;

        let key = Identity::generate();
        let body = ListingBody {
            version: FORMAT_VERSION,
            category: Category::Series,
            title: "NCIS Origins".into(),
            year: Some(2024),
            description: String::new(),
            tags: Vec::new(),
            details: BTreeMap::from([(
                "torrent".to_owned(),
                "NCIS.Origins.S01E12.FRENCH.WEBRip.x264.mp4".to_owned(),
            )]),
            external_ids: BTreeMap::new(),
            size_bytes: 1,
            magnet: None,
            image_hex: None,
            licence: String::new(),
            publisher: key.public_key_hex(),
            publisher_name: "Test".into(),
            published_at: 1,
        };
        let c = super::Catalogue::in_memory().unwrap();
        c.insert(&body.sign(&key).unwrap(), "moi").unwrap();
        let r = c
            .search(&super::SearchQuery {
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            r.items[0].episode,
            Some(Episode {
                season: Some(1),
                episode: Some(12),
                complete: false
            })
        );
    }
}

#[cfg(test)]
mod query_tests {
    use super::*;

    #[test]
    fn trust_sort_runs_and_keeps_every_listing() {
        let c = Catalogue::in_memory().unwrap();
        crate::testdata::seed(&c).unwrap();
        let q = |sort: &str| SearchQuery {
            sort: sort.into(),
            limit: 100,
            ..Default::default()
        };
        let recent = c.search(&q("recent")).unwrap();
        let trust = c.search(&q("confiance")).unwrap();
        assert_eq!(trust.total, recent.total);
        assert_eq!(trust.items.len(), recent.items.len());
    }

    #[test]
    fn full_ui_query() {
        let mut q: SearchQuery = serde_json::from_str(
            r#"{"sort":"recent","year_min":null,"year_max":null,"size_min_mb":null,
                "size_max_mb":null,"added_days":null,"kind":null,"publisher":"","exclude":"",
                "with_image":false,"with_description":false,"quality":[],"language":[],
                "source":[],"codec":[],"audio":[],"hdr":[],"origins":[],"licence":[],
                "category":null,"genre":null,"query":"","offset":0,"limit":50}"#,
        )
        .unwrap();
        assert_eq!(q.limit, 50);
        let c = Catalogue::in_memory().unwrap();
        crate::testdata::seed(&c).unwrap();
        let all = c.search(&q).unwrap().total;
        assert!(all > 0);
        // Filters read in `fiche_search`: one filter narrows, another too.
        q.advanced.with_description = true;
        let with_desc = c.search(&q).unwrap().total;
        assert!(with_desc > 0 && with_desc <= all);
        q.advanced.quality = vec!["2160p".into()];
        assert!(c.search(&q).unwrap().total <= with_desc);
    }
}
