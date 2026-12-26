//! Request queues of the local API. Each queue has its own threads, started
//! when requests arrive and stopped when they stay idle: a click never waits
//! behind a slow request as long as its queue can still grow, and a small
//! NAS does not keep dozens of threads for nothing.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// An extra thread stops after this long without work.
const IDLE: Duration = Duration::from_secs(30);

/// Size of a queue.
#[derive(Clone, Copy, Debug)]
pub struct Size {
    /// Threads kept ready.
    pub min: usize,
    /// Requests processed at the same time, at most.
    pub max: usize,
    /// Requests waiting beyond which new ones are refused: otherwise the
    /// interface, which asks again, piles up unanswered connections until
    /// the open files run out.
    pub pending: usize,
}

struct State<T> {
    jobs: VecDeque<T>,
    threads: usize,
    idle: usize,
}

struct Shared<T> {
    state: Mutex<State<T>>,
    wake: Condvar,
    size: Size,
    idle_for: Duration,
    work: Box<dyn Fn(T) + Send + Sync>,
}

pub struct Lane<T>(Arc<Shared<T>>);

impl<T> Clone for Lane<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Send + 'static> Lane<T> {
    pub fn new(size: Size, work: impl Fn(T) + Send + Sync + 'static) -> Self {
        Self::with_idle(size, IDLE, work)
    }

    fn with_idle(size: Size, idle_for: Duration, work: impl Fn(T) + Send + Sync + 'static) -> Self {
        let lane = Self(Arc::new(Shared {
            state: Mutex::new(State {
                jobs: VecDeque::new(),
                threads: 0,
                idle: 0,
            }),
            wake: Condvar::new(),
            size,
            idle_for,
            work: Box::new(work),
        }));
        let mut state = lane.0.lock();
        for _ in 0..size.min {
            lane.grow(&mut state);
        }
        drop(state);
        lane
    }

    /// Queues a request; gives it back if too many are already waiting.
    pub fn submit(&self, job: T) -> Result<(), T> {
        let mut state = self.0.lock();
        if state.jobs.len() >= self.0.size.pending {
            return Err(job);
        }
        state.jobs.push_back(job);
        // Woken threads count as idle until they take their request, which
        // then still counts as waiting: the comparison stays right.
        if state.jobs.len() > state.idle && state.threads < self.0.size.max {
            self.grow(&mut state);
        }
        drop(state);
        self.0.wake.notify_one();
        Ok(())
    }

    fn grow(&self, state: &mut State<T>) {
        let shared = self.0.clone();
        let started = std::thread::Builder::new()
            .name("veldra-api".into())
            .spawn(move || shared.run());
        match started {
            Ok(_) => state.threads += 1,
            // The threads already there will take the request.
            Err(e) => eprintln!("local API: thread not started: {e}"),
        }
    }
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn run(&self) {
        let mut state = self.lock();
        loop {
            if let Some(job) = state.jobs.pop_front() {
                drop(state);
                // A request that panics must not cost the queue a thread.
                if catch_unwind(AssertUnwindSafe(|| (self.work)(job))).is_err() {
                    eprintln!("local API: a request failed unexpectedly");
                }
                state = self.lock();
                continue;
            }
            state.idle += 1;
            let (back, waited) = self
                .wake
                .wait_timeout(state, self.idle_for)
                .unwrap_or_else(|e| e.into_inner());
            state = back;
            state.idle -= 1;
            if waited.timed_out() && state.jobs.is_empty() && state.threads > self.size.min {
                state.threads -= 1;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::sync::Barrier;
    use std::time::Instant;

    use super::*;

    const SIZE: Size = Size {
        min: 2,
        max: 50,
        pending: 8,
    };

    #[test]
    fn fifty_requests_run_at_the_same_time() {
        // Each request waits for the 49 others: it only ends if all run together.
        let all = Arc::new(Barrier::new(50));
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let lane = Lane::new(
            Size {
                pending: 50,
                ..SIZE
            },
            move |n: usize| {
                all.wait();
                tx.lock().unwrap().send(n).unwrap();
            },
        );
        for n in 0..50 {
            assert!(lane.submit(n).is_ok());
        }
        let mut done: Vec<usize> = (0..50)
            .map(|_| rx.recv_timeout(Duration::from_secs(20)).unwrap())
            .collect();
        done.sort_unstable();
        assert_eq!(done, (0..50).collect::<Vec<_>>());
    }

    #[test]
    fn refuses_only_when_the_queue_is_full() {
        let (open, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let size = Size {
            min: 1,
            max: 1,
            pending: 3,
        };
        let lane = Lane::new(size, move |_: u8| {
            let _ = gate.lock().unwrap().recv();
        });
        assert!(lane.submit(0).is_ok());
        let start = Instant::now();
        while !lane.0.lock().jobs.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::yield_now();
        }
        for n in 1..=3 {
            assert!(lane.submit(n).is_ok());
        }
        assert_eq!(lane.submit(4), Err(4));
        drop(open);
    }

    #[test]
    fn extra_threads_stop_and_a_panic_costs_none() {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let lane = Lane::with_idle(SIZE, Duration::from_millis(50), move |n: u8| {
            assert!(n != 0, "request made to fail");
            std::thread::sleep(Duration::from_millis(20));
            tx.lock().unwrap().send(n).unwrap();
        });
        for n in 0..8 {
            assert!(lane.submit(n).is_ok());
        }
        for _ in 1..8 {
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        let start = Instant::now();
        while lane.0.lock().threads != SIZE.min {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(lane.submit(9).is_ok());
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), 9);
    }
}
