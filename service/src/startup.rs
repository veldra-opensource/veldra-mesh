//! Supervised startup: each step is recorded. A step that has not
//! completed after `LIMIT` is stuck (it is waiting on another): it
//! is written to the log and the service exits, then restarts
//! (systemd on Linux, the window on Windows). A normal startup takes
//! a few seconds.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(120);

/// Current step and when it began. The limit is per step: a big catalogue on a
/// slow disk makes each one longer without anything being stuck, and exiting
/// would only start the same reads again.
static STEP: Mutex<(&str, Option<Instant>)> = Mutex::new(("lancement", None));
static READY: AtomicBool = AtomicBool::new(false);

pub fn step(name: &'static str) {
    if let Ok(mut s) = STEP.lock() {
        *s = (name, Some(Instant::now()));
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
            let launch = Instant::now();
            while !READY.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(1));
                let (step, since) = STEP.lock().map(|s| *s).unwrap_or(("?", None));
                if READY.load(Ordering::SeqCst) || since.unwrap_or(launch).elapsed() < LIMIT {
                    continue;
                }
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
