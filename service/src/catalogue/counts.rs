//! Counts of the catalogue list, shared by all the read connections.
//!
//! Each connection used to keep its own: fifty people on the same page made
//! every connection count the same listings, and the processor was saturated by
//! it. Here a count is made once, the others wait for it, and an old
//! count is served while a new one is being made.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::COUNTS_STALE_OK;

type Rows = Vec<(String, u32)>;

#[derive(Default)]
pub(super) struct SharedCounts {
    pub counts: Shared<Rows>,
    /// Sets of listings, by row (see `unindexed`).
    pub rows: Shared<Arc<HashSet<i64>>>,
}

/// Queries kept at most (each filter and word makes its own).
const KEPT: usize = 512;

/// Longest wait for a count being made elsewhere, before making it here.
const WAIT: Duration = Duration::from_secs(20);

struct Entry<T> {
    rows: Option<(Instant, T)>,
    running: bool,
}

pub(super) struct Shared<T> {
    entries: Mutex<HashMap<String, Entry<T>>>,
    made: Condvar,
}

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Shared {
            entries: Mutex::default(),
            made: Condvar::new(),
        }
    }
}

/// Announces the end of a count, even if it failed or panicked: those waiting
/// then make it themselves.
struct Running<'a, T: Clone> {
    shared: &'a Shared<T>,
    key: &'a str,
}

impl<T: Clone> Drop for Running<'_, T> {
    fn drop(&mut self) {
        if let Some(e) = self.shared.entries().get_mut(self.key) {
            e.running = false;
        }
        self.shared.made.notify_all();
    }
}

impl<T: Clone> Shared<T> {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry<T>>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn get(
        &self,
        key: &str,
        count: impl FnOnce() -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        let end = Instant::now() + WAIT;
        let mut entries = self.entries();
        loop {
            match entries.get(key) {
                Some(Entry {
                    rows: Some((at, rows)),
                    running,
                }) if *running || at.elapsed() < COUNTS_STALE_OK => return Ok(rows.clone()),
                Some(Entry { running: true, .. }) if Instant::now() < end => {
                    entries = self
                        .made
                        .wait_timeout(entries, Duration::from_secs(1))
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                _ => break,
            }
        }
        if entries.len() >= KEPT {
            entries.retain(|_, e| {
                e.running
                    || e.rows
                        .as_ref()
                        .is_some_and(|(at, _)| at.elapsed() < COUNTS_STALE_OK)
            });
            // All recent: start again rather than grow without end.
            if entries.len() >= KEPT {
                entries.retain(|_, e| e.running);
            }
        }
        entries
            .entry(key.to_owned())
            .or_insert(Entry {
                rows: None,
                running: true,
            })
            .running = true;
        drop(entries);
        let running = Running { shared: self, key };
        let rows = count()?;
        self.entries().insert(
            key.to_owned(),
            Entry {
                rows: Some((Instant::now(), rows.clone())),
                running: true,
            },
        );
        drop(running);
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    #[test]
    fn the_same_count_is_made_once() {
        let shared = Shared::<Rows>::default();
        let made = AtomicU32::new(0);
        std::thread::scope(|s| {
            for _ in 0..20 {
                s.spawn(|| {
                    let rows = shared
                        .get("films", || {
                            made.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(Duration::from_millis(100));
                            Ok(vec![("film".into(), 3)])
                        })
                        .unwrap();
                    assert_eq!(rows, [("film".to_owned(), 3)]);
                });
            }
        });
        assert_eq!(made.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_failed_count_does_not_block_the_next() {
        let shared = Shared::<Rows>::default();
        assert!(shared
            .get("x", || Err(rusqlite::Error::InvalidQuery))
            .is_err());
        assert_eq!(shared.get("x", || Ok(Vec::new())).unwrap(), []);
    }

    #[test]
    fn never_grows_without_end() {
        let shared = Shared::<Rows>::default();
        for i in 0..KEPT * 3 {
            shared.get(&i.to_string(), || Ok(Vec::new())).unwrap();
        }
        assert!(shared.entries().len() <= KEPT);
    }
}
