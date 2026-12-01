//! A request/answer handshake with the UI: a thread asks the UI to flush and waits
//! for the answer to its id. Used by git operations and by the end of the session.

use crate::state::lock;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Pending and answered flush requests. Only an answer to a pending id counts, so a
/// late answer (after the timeout) is dropped and nothing piles up.
pub(crate) struct FlushGate {
    next: AtomicU64,
    ids: Mutex<Ids>,
    cv: Condvar,
}

#[derive(Default)]
struct Ids {
    pending: HashSet<u64>,
    done: HashSet<u64>,
}

impl Default for FlushGate {
    fn default() -> Self {
        Self {
            next: AtomicU64::new(1),
            ids: Mutex::default(),
            cv: Condvar::new(),
        }
    }
}

impl FlushGate {
    /// Registers a new request; send its id to the UI, then [`Self::wait`] for it.
    pub(crate) fn request(&self) -> u64 {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        lock(&self.ids).pending.insert(id);
        id
    }

    /// Records the UI's answer to `id`; an id that is not pending is ignored.
    pub(crate) fn answer(&self, id: u64) {
        let mut g = lock(&self.ids);
        if g.pending.contains(&id) {
            g.done.insert(id);
            self.cv.notify_all();
        }
    }

    /// Waits up to `timeout` for the answer to `id` and forgets the request.
    /// Returns false on timeout.
    pub(crate) fn wait(&self, id: u64, timeout: Duration) -> bool {
        let (mut g, res) = self
            .cv
            .wait_timeout_while(lock(&self.ids), timeout, |g| !g.done.contains(&id))
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.pending.remove(&id);
        g.done.remove(&id);
        !res.timed_out()
    }

    /// No request is pending or answered.
    #[cfg(test)]
    pub(crate) fn is_idle(&self) -> bool {
        let g = lock(&self.ids);
        g.pending.is_empty() && g.done.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn an_answer_ends_the_wait() {
        let g = Arc::new(FlushGate::default());
        let id = g.request();
        let g2 = Arc::clone(&g);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            g2.answer(id);
        });
        assert!(g.wait(id, Duration::from_secs(5)));
        assert!(g.is_idle());
    }

    #[test]
    fn late_and_unknown_answers_are_dropped() {
        let g = FlushGate::default();
        let id = g.request();
        assert!(!g.wait(id, Duration::from_millis(10)));
        g.answer(id);
        g.answer(4242);
        assert!(g.is_idle());
    }
}
