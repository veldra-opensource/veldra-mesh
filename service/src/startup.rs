//! Supervised startup: each step is recorded. A startup that has not
//! completed after `LIMIT` is stuck (one step is waiting on another): the
//! step is written to the log and the service exits, then restarts
//! (systemd on Linux, the window on Windows). A normal startup takes
//! a few seconds.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(120);

static STEP: Mutex<&str> = Mutex::new("lancement");
static READY: AtomicBool = AtomicBool::new(false);

pub fn step(name: &'static str) {
    if let Ok(mut s) = STEP.lock() {
        *s = name;
    }
}

pub fn done() {
    READY.store(true, Ordering::SeqCst);
}

/// Blocks the calling thread until the startup has completed. Background
/// work that holds the catalogue lock for long (one-off tidy tasks after an
/// update) waits for it, so it never delays a step of the startup.
pub fn wait_ready() {
    while !READY.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn watchdog() {
    let _ = std::thread::Builder::new()
        .name("demarrage".into())
        .spawn(|| {
            std::thread::sleep(LIMIT);
            if !READY.load(Ordering::SeqCst) {
                let step = STEP.lock().map(|s| *s).unwrap_or("?");
                let line = format!(
                    "startup stuck at step \"{step}\" after {}s: the service exits to restart",
                    LIMIT.as_secs()
                );
                eprintln!("{line}");
                // stderr is often lost (scheduled task, service): keep the
                // reason next to the data.
                let _ = std::fs::write(
                    veldra_core::paths::data_dir().join("startup-stuck.txt"),
                    format!("{}\n{line}\n", unix_now()),
                );
                std::process::exit(3);
            }
        });
}
