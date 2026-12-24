//! Read connections of the interface: search, listings,
//! images and counters go through them, never behind the import or
//! the info sources that hold the write connection.
//!
//! Separate pools: short reads (opening a listing, an
//! image) never queue behind long reads (catalogue list
//! and its counters, background tasks). Each pool opens more connections
//! when several reads arrive together, up to its limit. A long read is also
//! cut after `HEAVY_LIMIT`: it never holds a connection indefinitely.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::counts::SharedCounts;
use super::Catalogue;

/// Connections of a pool: opened at startup, at most, page cache of each one
/// in KiB, and part of the file it maps in memory. Only the long reads map
/// it: each connection counts its own mapping in the memory of the service
/// (1.1 GB measured with every connection of the short reads open).
struct Limits {
    ready: usize,
    max: usize,
    cache_kib: u32,
    mmap: u32,
}

/// Short reads.
const QUICK: Limits = Limits {
    ready: 4,
    max: 24,
    cache_kib: 4_000,
    mmap: 0,
};
/// Thumbnails: a grid asks for dozens
/// at once, they must not delay the opening of a listing.
const IMAGES: Limits = Limits {
    ready: 2,
    max: 8,
    cache_kib: 4_000,
    mmap: 0,
};
/// Long reads.
const HEAVY: Limits = Limits {
    ready: 3,
    max: 6,
    cache_kib: 32_000,
    mmap: 268_435_456,
};
/// Beyond this, a long read is interrupted ("interrupted" error).
pub const HEAVY_LIMIT: Duration = Duration::from_secs(20);
/// Number of SQLite steps between two looks at the clock.
const CHECK_EVERY: i32 = 10_000;

struct Slot {
    db: Catalogue,
    /// Deadline in milliseconds since `epoch` (0: none).
    deadline: Arc<AtomicU64>,
}

struct Free {
    /// The last one returned is taken first: its cache is the warmest.
    slots: Vec<Slot>,
    /// Connections opened, lent ones included.
    opened: usize,
}

struct Pool {
    path: PathBuf,
    epoch: Instant,
    limits: Limits,
    free: Mutex<Free>,
    returned: Condvar,
    counts: Arc<SharedCounts>,
}

impl Pool {
    fn open(path: &Path, limits: Limits, epoch: Instant) -> rusqlite::Result<Self> {
        let counts = Arc::new(SharedCounts::default());
        let slots = (0..limits.ready)
            .map(|_| connect(path, &limits, epoch, &counts))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Self {
            path: path.to_owned(),
            epoch,
            free: Mutex::new(Free {
                opened: slots.len(),
                slots,
            }),
            limits,
            returned: Condvar::new(),
            counts,
        })
    }

    fn free(&self) -> MutexGuard<'_, Free> {
        self.free.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A free connection, a new one if they are all lent, or failing that
    /// the first one returned.
    fn take(&self) -> Slot {
        let mut free = self.free();
        loop {
            if let Some(slot) = free.slots.pop() {
                return slot;
            }
            if free.opened < self.limits.max {
                free.opened += 1;
                drop(free);
                match connect(&self.path, &self.limits, self.epoch, &self.counts) {
                    Ok(slot) => return slot,
                    // Those already open will do (there is always one).
                    Err(e) => eprintln!("catalogue: read connection not opened: {e}"),
                }
                free = self.free();
                free.opened -= 1;
                if let Some(slot) = free.slots.pop() {
                    return slot;
                }
            }
            free = self
                .returned
                .wait_timeout(free, Duration::from_secs(1))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn give_back(&self, slot: Slot) {
        self.free().slots.push(slot);
        self.returned.notify_one();
    }

    fn lend(&self, limit: Option<Duration>) -> Reader<'_> {
        let slot = self.take();
        if let Some(limit) = limit {
            let at = self.epoch.elapsed() + limit;
            slot.deadline
                .store(at.as_millis().max(1) as u64, Ordering::Relaxed);
        }
        Reader {
            pool: self,
            slot: Some(slot),
        }
    }
}

fn connect(
    path: &Path,
    limits: &Limits,
    epoch: Instant,
    counts: &Arc<SharedCounts>,
) -> rusqlite::Result<Slot> {
    let mut cat = Catalogue::open_reader(path)?;
    cat.shared = Some(counts.clone());
    cat.left_out = Some(super::left_out::register(&cat.db)?);
    cat.db.execute_batch(&format!(
        "PRAGMA cache_size = -{}; PRAGMA mmap_size = {};",
        limits.cache_kib, limits.mmap
    ))?;
    let deadline = Arc::new(AtomicU64::new(0));
    let watched = deadline.clone();
    cat.db.progress_handler(
        CHECK_EVERY,
        Some(move || {
            let at = watched.load(Ordering::Relaxed);
            at != 0 && epoch.elapsed().as_millis() as u64 > at
        }),
    )?;
    Ok(Slot { db: cat, deadline })
}

#[derive(Clone)]
pub struct Readers {
    quick: Arc<Pool>,
    images: Arc<Pool>,
    heavy: Arc<Pool>,
}

impl Readers {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let epoch = Instant::now();
        Ok(Self {
            quick: Arc::new(Pool::open(path, QUICK, epoch)?),
            images: Arc::new(Pool::open(path, IMAGES, epoch)?),
            heavy: Arc::new(Pool::open(path, HEAVY, epoch)?),
        })
    }

    /// Short read (a listing, an image, a few rows).
    pub fn get(&self) -> Reader<'_> {
        self.quick.lend(None)
    }

    /// Read of a thumbnail, on its own connections.
    pub fn images(&self) -> Reader<'_> {
        self.images.lend(None)
    }

    /// Long read (catalogue list, counters, background tasks):
    /// on its own connections, cut after `HEAVY_LIMIT`.
    pub fn heavy(&self) -> Reader<'_> {
        self.heavy.lend(Some(HEAVY_LIMIT))
    }

    /// Own connection of a background task that reads the whole catalogue:
    /// no time limit, and nobody waits behind it. Closed at the end.
    pub fn whole(&self) -> rusqlite::Result<Catalogue> {
        Catalogue::open_reader(&self.quick.path)
    }
}

/// Borrowed connection: returned (and its deadline cleared) at the end.
pub struct Reader<'a> {
    pool: &'a Pool,
    /// Always there until `drop`.
    slot: Option<Slot>,
}

impl Deref for Reader<'_> {
    type Target = Catalogue;
    fn deref(&self) -> &Catalogue {
        &self.slot.as_ref().expect("connection already returned").db
    }
}

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            slot.deadline.store(0, Ordering::Relaxed);
            self.pool.give_back(slot);
        }
    }
}

/// Read cut for lack of time (see `HEAVY_LIMIT`).
pub fn is_interrupted(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::OperationInterrupted
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_during_a_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        let writer = Catalogue::open(&path).unwrap();
        let readers = Readers::open(&path).unwrap();
        writer.db.execute_batch("BEGIN IMMEDIATE;").unwrap();
        let found = readers.get().search(&Default::default()).unwrap();
        assert_eq!(found.total, 0);
        let found = readers.heavy().search(&Default::default()).unwrap();
        assert_eq!(found.total, 0);
        writer.db.execute_batch("COMMIT;").unwrap();
    }

    #[test]
    fn long_reads_do_not_take_the_short_connections() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        let readers = Readers::open(&path).unwrap();
        let held: Vec<_> = (0..HEAVY.max).map(|_| readers.heavy()).collect();
        // All the long connections are taken: a short read
        // goes through anyway, without waiting.
        let (tx, rx) = std::sync::mpsc::channel();
        let r = readers.clone();
        std::thread::spawn(move || {
            let n = r.get().search(&Default::default()).unwrap().total;
            tx.send(n).unwrap();
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 0);
        drop(held);
    }

    #[test]
    fn overlong_long_read_is_cut() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        let readers = Readers::open(&path).unwrap();
        let cat = readers.heavy();
        // Deadline already passed: the next query is cut.
        cat.slot
            .as_ref()
            .unwrap()
            .deadline
            .store(1, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(5));
        let err = cat
            .db
            .query_row(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100000000)
                 SELECT count(*) FROM n",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_err();
        assert!(is_interrupted(&err), "{err}");
        drop(cat);
        // Once returned, the connection starts again without a deadline.
        let ok: i64 = readers
            .heavy()
            .db
            .query_row("SELECT 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, 1);
    }

    /// Reads arriving together each get a connection, up to the limit; the
    /// next ones wait for one to come back, and none is lost.
    #[test]
    fn opens_connections_when_reads_arrive_together() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.sqlite3");
        drop(Catalogue::open(&path).unwrap());
        let readers = Readers::open(&path).unwrap();
        assert_eq!(readers.quick.free().opened, QUICK.ready);
        let held: Vec<_> = (0..QUICK.max).map(|_| readers.get()).collect();
        assert_eq!(readers.quick.free().opened, QUICK.max);
        let waiting: Vec<_> = (0..50)
            .map(|_| {
                let r = readers.clone();
                std::thread::spawn(move || r.get().listing_count().unwrap())
            })
            .collect();
        drop(held);
        for w in waiting {
            assert_eq!(w.join().unwrap(), 0);
        }
        let free = readers.quick.free();
        assert_eq!((free.opened, free.slots.len()), (QUICK.max, QUICK.max));
    }
}
