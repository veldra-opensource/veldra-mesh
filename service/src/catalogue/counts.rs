//! Counts of the catalogue list, shared by all the read connections.
//!
//! Each connection used to keep its own: fifty people on the same page made
//! every connection count the same listings, and the processor was saturated by
//! it. Here a count is made once, the others wait for it, and an old
//! count is served while a new one is being made.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::COUNTS_STALE_OK;

type Rows = Vec<(String, u32)>;

/// Queries kept at most (each filter and word makes its own).
const KEPT: usize = 512;

/// Longest wait for a count being made elsewhere, before making it here.
const WAIT: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Entry {
    rows: Option<(Instant, Rows)>,
    running: bool,
}

#[derive(Default)]
pub(super) struct SharedCounts {
    entries: Mutex<HashMap<String, Entry>>,
    made: Condvar,
}

/// Announces the end of a count, even if it failed or panicked: those waiting
/// then make it themselves.
struct Running<'a> {
    shared: &'a SharedCounts,
    key: &'a str,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        if let Some(e) = self.shared.entries().get_mut(self.key) {
            e.running = false;
        }
        self.shared.made.notify_all();
    }
}

impl SharedCounts {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn get(
        &self,
        key: &str,
        count: impl FnOnce() -> rusqlite::Result<Rows>,
    ) -> rusqlite::Result<Rows> {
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
        entries.entry(key.to_owned()).or_default().running = true;
        drop(entries);
        let running = Running { shared: self, key };
        let rows = count()?;
        self.entries().entry(key.to_owned()).or_default().rows =
            Some((Instant::now(), rows.clone()));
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
        let shared = SharedCounts::default();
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
        let shared = SharedCounts::default();
        assert!(shared
            .get("x", || Err(rusqlite::Error::InvalidQuery))
            .is_err());
        assert_eq!(shared.get("x", || Ok(Vec::new())).unwrap(), []);
    }

    #[test]
    fn never_grows_without_end() {
        let shared = SharedCounts::default();
        for i in 0..KEPT * 3 {
            shared.get(&i.to_string(), || Ok(Vec::new())).unwrap();
        }
        assert!(shared.entries().len() <= KEPT);
    }
}
