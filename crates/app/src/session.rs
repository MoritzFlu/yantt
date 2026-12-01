//! Ending the session from outside (SIGTERM, SIGHUP): the UI flushes unsaved notes
//! first, so a logout while the window is hidden to the tray loses nothing: every
//! real exit flushes.
//!
//! The Rust side only asks (`flushRequested`) and waits for `flushDone`; the flush
//! itself is the one the close button runs.

use crate::flush_gate::FlushGate;
use crate::state::AppState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use yantt_core_types::CoreEvent;

/// How long the UI gets to flush: longer than a git flush (5 s) so that a note
/// whose save is slow is journaled rather than abandoned.
pub const FLUSH_TIMEOUT: Duration = Duration::from_secs(6);

/// The end-of-session flush of this process. `ending` is never reset: once the
/// session ends, the process exits.
#[derive(Default)]
pub struct Session {
    gate: FlushGate,
    ending: AtomicBool,
}

/// Records the UI's answer to `flushRequested { id }`.
pub fn flush_done(app: &AppState, id: u64) {
    app.session_end.gate.answer(id);
}

/// Asks the UI to flush all open notes and waits for it. Returns false when the
/// UI did not answer in time (the unsaved text is then only in the journal, if
/// the UI got to write it). Starts at most once: a second call while the session
/// is ending returns `None` at once.
pub fn end_session_flush(app: &AppState, timeout: Duration) -> Option<bool> {
    let s = &app.session_end;
    if s.ending.swap(true, Ordering::SeqCst) {
        return None;
    }
    let id = s.gate.request();
    (app.emitter())(CoreEvent::FlushRequested { id });
    if !s.gate.wait(id, timeout) {
        eprintln!(
            "yantt: the editor did not confirm the flush within {} s; exiting",
            timeout.as_secs()
        );
        return Some(false);
    }
    Some(true)
}

/// How long a signal exit waits for the event loop to stop before it exits the
/// process itself: longer than the cleanup in `RunEvent::Exit`, which waits up to
/// 2 s before it kills the terminals' processes.
const EXIT_GRACE: Duration = Duration::from_secs(5);

/// Flushes and exits on SIGTERM and SIGHUP (see [`install_signals`]). Call once in
/// the app's setup.
pub fn install<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &std::sync::Arc<AppState>) {
    let app = app.clone();
    let exit = move || {
        app.exit(0);
        // Should the event loop not stop, do not hang on.
        std::thread::sleep(EXIT_GRACE);
        std::process::exit(0);
    };
    if let Err(e) = install_signals(state, exit) {
        eprintln!("yantt: cannot handle SIGTERM and SIGHUP: {e}");
    }
}

/// Starts a thread that, on SIGTERM or SIGHUP, flushes through the UI and then
/// calls `exit`. A second signal while the flush runs is ignored (the timeout ends it).
///
/// # Errors
/// The signal handlers could not be installed.
fn install_signals(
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
    use crate::state::lock;
    use std::sync::{Arc, Mutex};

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
        assert!(st.session_end.gate.is_idle());
    }
}
