//! Ending the session from outside (SIGTERM, SIGHUP): the UI flushes unsaved notes
//! first, so a logout while the window is hidden to the tray loses nothing (T1).
//!
//! The Rust side only asks (`flushRequested`) and waits for `flushDone`; the flush
//! itself is the one the close button runs.

use crate::state::{AppState, lock};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;
use yantt_core_types::CoreEvent;

/// How long the UI gets to flush: longer than a git flush (5 s) so that a note
/// whose save is slow is journaled rather than abandoned.
pub const FLUSH_TIMEOUT: Duration = Duration::from_secs(6);

/// Pending and answered flush requests of this process.
#[derive(Default)]
pub struct FlushGate {
    next: AtomicU64,
    state: Mutex<Gate>,
    cv: Condvar,
    ending: AtomicBool,
}

#[derive(Default)]
struct Gate {
    pending: BTreeSet<u64>,
    done: BTreeSet<u64>,
}

/// Records the UI's answer to `flushRequested { id }`.
pub fn flush_done(app: &AppState, id: u64) {
    let gate = &app.flush_gate;
    let mut g = lock(&gate.state);
    if g.pending.contains(&id) {
        g.done.insert(id);
        gate.cv.notify_all();
    }
}

/// Asks the UI to flush all open notes and waits for it. Returns false when the
/// UI did not answer in time (the unsaved text is then only in the journal, if
/// the UI got to write it). Starts at most once: a second call while the session
/// is ending returns `None` at once.
pub fn end_session_flush(app: &AppState, timeout: Duration) -> Option<bool> {
    let gate = &app.flush_gate;
    if gate.ending.swap(true, Ordering::SeqCst) {
        return None;
    }
    let id = gate.next.fetch_add(1, Ordering::SeqCst);
    lock(&gate.state).pending.insert(id);
    (app.emitter())(CoreEvent::FlushRequested { id });
    let (mut g, res) = gate
        .cv
        .wait_timeout_while(lock(&gate.state), timeout, |g| !g.done.contains(&id))
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    g.pending.remove(&id);
    g.done.remove(&id);
    drop(g);
    if res.timed_out() {
        eprintln!(
            "yantt: the editor did not confirm the flush within {} s; exiting",
            timeout.as_secs()
        );
        return Some(false);
    }
    Some(true)
}

/// Starts a thread that, on SIGTERM or SIGHUP, flushes through the UI and then
/// calls `exit`. A second signal while the flush runs is ignored (the timeout ends it).
///
/// # Errors
/// The signal handlers could not be installed.
pub fn install_signals(
    app: &std::sync::Arc<AppState>,
    exit: impl Fn() + Send + 'static,
) -> std::io::Result<()> {
    use signal_hook::consts::{SIGHUP, SIGTERM};
    let mut signals = signal_hook::iterator::Signals::new([SIGTERM, SIGHUP])?;
    let weak = std::sync::Arc::downgrade(app);
    std::thread::Builder::new()
        .name("session-signals".to_owned())
        .spawn(move || {
            for _ in signals.forever() {
                let Some(app) = weak.upgrade() else { return };
                if end_session_flush(&app, FLUSH_TIMEOUT).is_some() {
                    exit();
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn state() -> (tempfile::TempDir, Arc<AppState>) {
        let d = tempfile::tempdir().unwrap();
        let st = AppState::isolated(d.path().join("s.json"));
        (d, st)
    }

    #[test]
    fn waits_for_the_ui_answer() {
        let (_d, st) = state();
        let weak = Arc::downgrade(&st);
        st.set_emit(Arc::new(move |e| {
            if let CoreEvent::FlushRequested { id } = e {
                let st = weak.upgrade().unwrap();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(50));
                    flush_done(&st, id);
                });
            }
        }));
        let t = std::time::Instant::now();
        assert_eq!(end_session_flush(&st, Duration::from_secs(5)), Some(true));
        assert!(t.elapsed() >= Duration::from_millis(50));
        assert!(t.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn times_out_when_the_ui_is_silent() {
        let (_d, st) = state();
        assert_eq!(
            end_session_flush(&st, Duration::from_millis(50)),
            Some(false)
        );
    }

    #[test]
    fn a_second_request_does_not_flush_again() {
        let (_d, st) = state();
        let count = Arc::new(Mutex::new(0));
        let c = Arc::clone(&count);
        st.set_emit(Arc::new(move |e| {
            if matches!(e, CoreEvent::FlushRequested { .. }) {
                *lock(&c) += 1;
            }
        }));
        assert!(end_session_flush(&st, Duration::from_millis(10)).is_some());
        assert_eq!(end_session_flush(&st, Duration::from_millis(10)), None);
        assert_eq!(*lock(&count), 1);
    }

    #[test]
    fn an_unknown_answer_is_ignored() {
        let (_d, st) = state();
        flush_done(&st, 99);
        assert!(lock(&st.flush_gate.state).done.is_empty());
    }
}
