//! Date of the last opening of each listing (`Catalogue::mark_opened`),
//! written on its own thread: opening a listing never waits for the
//! catalogue write lock, nor for the index build that holds the database.

use std::collections::HashSet;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use crate::catalogue::Catalogue;

/// Notes that listing `id` was just opened, without waiting.
pub fn mark(catalogue: &Arc<Mutex<Catalogue>>, id: &str) {
    static QUEUE: OnceLock<Sender<String>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| start(catalogue.clone()));
    let _ = queue.send(id.to_owned());
}

fn start(catalogue: Arc<Mutex<Catalogue>>) -> Sender<String> {
    let (tx, rx) = channel::<String>();
    let _ = std::thread::Builder::new()
        .name("opened-listings".into())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                let Ok(cat) = catalogue.lock() else { return };
                // Those opened while waiting for the lock, each once.
                let ids: HashSet<String> = std::iter::once(first).chain(rx.try_iter()).collect();
                for id in &ids {
                    cat.mark_opened(id);
                }
            }
        });
    tx
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn never_waits_for_the_write_lock() {
        let catalogue = Arc::new(Mutex::new(Catalogue::in_memory().unwrap()));
        let held = catalogue.lock().unwrap();
        let queue = start(catalogue.clone());
        let begun = Instant::now();
        for n in 0..100 {
            queue.send(n.to_string()).unwrap();
        }
        assert!(begun.elapsed() < Duration::from_secs(1));
        drop(held);
    }
}
