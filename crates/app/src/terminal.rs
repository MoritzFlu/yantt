//! Integrated terminals: the registry behind the `term_*` Tauri commands.
//!
//! Output travels on a Tauri `Channel` per terminal (raw bytes, ordered); the
//! channel is created by the UI and handed to `term_open`, so it cannot be part
//! of `Cmd`. Input, resize, acknowledgement and close are plain invokes. A
//! terminal's end is reported once as `CoreEvent::TermExited`, after all of its
//! output has been handed to the channel.
//!
//! Invariant 20: YANTT never builds shell command lines and never synthesises
//! Enter or other control input into a user's shell. The terminal is an
//! interactive shell the user drives; the only bytes YANTT writes are the ones
//! the UI sends, which for "Claude: Send Selection" is a sanitised bracketed
//! paste (ESC, C0 except tab and newline, C1 and the paste-end marker removed) that
//! never ends in Enter. A program such as `claude` is started as the PTY's own
//! program (an argument vector), not typed into a shell.

use crate::state::{AppState, lock};
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use yantt_core_types::{CoreEvent, UiError, UiErrorKind};
use yantt_term::{Event, Pty, Sink, SpawnOpts};

/// Starts a PTY (replaceable in tests).
pub type Spawner = dyn Fn(&SpawnOpts, Sink) -> io::Result<Arc<dyn Pty>> + Send + Sync;

/// Receives the raw output bytes of one terminal.
pub type OutputFn = Box<dyn Fn(Vec<u8>) + Send + Sync>;

/// The open terminals.
pub struct Terminals {
    map: Arc<std::sync::Mutex<HashMap<u32, Arc<dyn Pty>>>>,
    next: AtomicU32,
    spawner: std::sync::Mutex<Arc<Spawner>>,
}

impl Default for Terminals {
    fn default() -> Self {
        Self {
            map: Arc::default(),
            next: AtomicU32::new(1),
            spawner: std::sync::Mutex::new(Arc::new(yantt_term::spawn)),
        }
    }
}

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

impl Terminals {
    /// Replaces the PTY starter (tests).
    pub fn set_spawner(&self, s: Arc<Spawner>) {
        *lock(&self.spawner) = s;
    }

    fn get(&self, id: u32) -> Result<Arc<dyn Pty>, UiError> {
        lock(&self.map)
            .get(&id)
            .cloned()
            .ok_or_else(|| err(UiErrorKind::NotFound, format!("no terminal {id}")))
    }

    /// Number of open terminals.
    pub fn len(&self) -> usize {
        lock(&self.map).len()
    }

    /// Whether no terminal is open.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Closes every terminal and waits until their processes are gone (app exit).
    pub fn shutdown(&self) {
        let all: Vec<_> = lock(&self.map).drain().map(|(_, p)| p).collect();
        for p in &all {
            p.close();
        }
        for p in &all {
            p.wait_closed();
        }
    }
}

/// Opens a terminal in the vault folder and returns its id. `argv` is the
/// program to run (directly, no shell); `None` starts the login shell.
///
/// # Errors
/// No vault, empty program name, or the PTY cannot be started.
pub fn open(
    app: &AppState,
    argv: Option<Vec<String>>,
    cols: u16,
    rows: u16,
    out: OutputFn,
) -> Result<u32, UiError> {
    let root: PathBuf = lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
        .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    if argv
        .as_ref()
        .is_some_and(|a| a.is_empty() || a[0].is_empty())
    {
        return Err(err(UiErrorKind::Command, "empty program name"));
    }
    let t = &app.terminals;
    let id = t.next.fetch_add(1, Ordering::SeqCst);
    let emit = app.emitter();
    let map = Arc::clone(&t.map);
    let sink: Sink = Box::new(move |e| match e {
        Event::Data(bytes) => out(bytes),
        Event::Exit(code) => {
            if let Some(p) = lock(&map).remove(&id) {
                p.close();
            }
            emit(CoreEvent::TermExited { id, code });
        }
    });
    let opts = SpawnOpts {
        argv,
        cwd: root.clone(),
        vault: root,
        cols,
        rows,
    };
    let spawner = Arc::clone(&lock(&t.spawner));
    // The map stays locked until the terminal is registered, so an immediate
    // exit (the sink removes the entry) cannot run before the insert.
    let mut map = lock(&t.map);
    let pty = spawner(&opts, sink).map_err(|e| {
        err(
            UiErrorKind::Command,
            format!("cannot start the terminal: {e}"),
        )
    })?;
    map.insert(id, pty);
    Ok(id)
}

/// Sends input. `binary`: `data` is a "binary string" (one char per byte, from
/// xterm's `onBinary`); otherwise UTF-8 text.
///
/// # Errors
/// Unknown terminal or closed.
pub fn write(app: &AppState, id: u32, data: &str, binary: bool) -> Result<(), UiError> {
    let pty = app.terminals.get(id)?;
    let bytes: Vec<u8> = if binary {
        #[allow(clippy::cast_possible_truncation)]
        data.chars().map(|c| c as u32 as u8).collect()
    } else {
        data.as_bytes().to_vec()
    };
    pty.write(&bytes)
        .map_err(|e| err(UiErrorKind::Command, e.to_string()))
}

/// Resizes a terminal.
///
/// # Errors
/// Unknown terminal or the size cannot be set.
pub fn resize(app: &AppState, id: u32, cols: u16, rows: u16) -> Result<(), UiError> {
    app.terminals
        .get(id)?
        .resize(cols, rows)
        .map_err(|e| err(UiErrorKind::Command, e.to_string()))
}

/// Reports `bytes` of output as processed by the UI (flow control).
///
/// # Errors
/// Unknown terminal.
pub fn ack(app: &AppState, id: u32, bytes: usize) -> Result<(), UiError> {
    app.terminals.get(id)?.ack(bytes);
    Ok(())
}

/// Closes a terminal (SIGHUP, SIGKILL after 2 s); it is gone at once for the UI.
///
/// # Errors
/// Unknown terminal.
pub fn close(app: &AppState, id: u32) -> Result<(), UiError> {
    let p = lock(&app.terminals.map)
        .remove(&id)
        .ok_or_else(|| err(UiErrorKind::NotFound, format!("no terminal {id}")))?;
    p.close();
    Ok(())
}

/// Name of the foreground process of a terminal.
///
/// # Errors
/// Unknown terminal.
pub fn foreground(app: &AppState, id: u32) -> Result<Option<String>, UiError> {
    Ok(app.terminals.get(id)?.foreground_process_name())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::dispatch;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use yantt_core_types::Cmd;

    #[derive(Default)]
    struct FakePty {
        writes: Mutex<Vec<u8>>,
        size: Mutex<(u16, u16)>,
        acked: Mutex<usize>,
        closed: Mutex<bool>,
        fg: Mutex<Option<String>>,
    }

    impl Pty for FakePty {
        fn write(&self, b: &[u8]) -> io::Result<()> {
            self.writes.lock().unwrap().extend_from_slice(b);
            Ok(())
        }
        fn resize(&self, c: u16, r: u16) -> io::Result<()> {
            *self.size.lock().unwrap() = (c, r);
            Ok(())
        }
        fn ack(&self, n: usize) {
            *self.acked.lock().unwrap() += n;
        }
        fn foreground_process_name(&self) -> Option<String> {
            self.fg.lock().unwrap().clone()
        }
        fn close(&self) {
            *self.closed.lock().unwrap() = true;
        }
        fn wait_closed(&self) {}
    }

    type Sinks = Arc<Mutex<Vec<(SpawnOpts, Sink)>>>;
    type Log = Arc<Mutex<Vec<CoreEvent>>>;
    type Fixture = (Arc<AppState>, Arc<FakePty>, Sinks, Log);

    fn app_with_fake(d: &std::path::Path) -> Fixture {
        let cfg = d.join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        let a = AppState::with_config_dir(d.join("state.json"), cfg);
        let fake = Arc::new(FakePty::default());
        let sinks: Sinks = Arc::default();
        let (f, s) = (Arc::clone(&fake), Arc::clone(&sinks));
        a.terminals.set_spawner(Arc::new(move |o, sink| {
            s.lock().unwrap().push((o.clone(), sink));
            Ok(Arc::clone(&f) as Arc<dyn Pty>)
        }));
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        a.set_emit(Arc::new(move |e| l.lock().unwrap().push(e)));
        (a, fake, sinks, log)
    }

    fn open_vault(a: &AppState, d: &std::path::Path) -> PathBuf {
        let v = d.join("v");
        std::fs::create_dir(&v).unwrap();
        dispatch(
            a,
            Cmd::OpenVault {
                path: v.display().to_string(),
            },
        )
        .unwrap();
        v.canonicalize().unwrap()
    }

    #[test]
    fn open_needs_a_vault_and_a_program() {
        let d = tempfile::tempdir().unwrap();
        let (a, _f, _s, _l) = app_with_fake(d.path());
        let e = open(&a, None, 80, 24, Box::new(|_| {})).unwrap_err();
        assert_eq!(e.kind, UiErrorKind::NoVault);
        open_vault(&a, d.path());
        let e = open(&a, Some(vec![]), 80, 24, Box::new(|_| {})).unwrap_err();
        assert_eq!(e.kind, UiErrorKind::Command);
    }

    #[test]
    fn lifecycle_with_fake_pty() {
        let d = tempfile::tempdir().unwrap();
        let (a, fake, sinks, log) = app_with_fake(d.path());
        let root = open_vault(&a, d.path());
        let got: Arc<Mutex<Vec<u8>>> = Arc::default();
        let g = Arc::clone(&got);
        let id = open(
            &a,
            Some(vec!["claude".into()]),
            100,
            30,
            Box::new(move |b| g.lock().unwrap().extend(b)),
        )
        .unwrap();
        {
            let s = sinks.lock().unwrap();
            assert_eq!(s[0].0.cwd, root);
            assert_eq!(s[0].0.vault, root);
            assert_eq!((s[0].0.cols, s[0].0.rows), (100, 30));
            assert_eq!(s[0].0.argv.as_deref(), Some(&["claude".to_owned()][..]));
        }
        write(&a, id, "ls\r", false).unwrap();
        write(&a, id, "\u{e9}\u{ff}", true).unwrap();
        assert_eq!(*fake.writes.lock().unwrap(), b"ls\r\xe9\xff");
        resize(&a, id, 120, 40).unwrap();
        assert_eq!(*fake.size.lock().unwrap(), (120, 40));
        ack(&a, id, 1000).unwrap();
        assert_eq!(*fake.acked.lock().unwrap(), 1000);
        *fake.fg.lock().unwrap() = Some("claude".into());
        assert_eq!(foreground(&a, id).unwrap().as_deref(), Some("claude"));
        // Output reaches the channel callback.
        (sinks.lock().unwrap().remove(0).1)(Event::Data(b"hi".to_vec()));
        assert_eq!(*got.lock().unwrap(), b"hi");
        assert_eq!(a.terminals.len(), 1);
        close(&a, id).unwrap();
        assert!(*fake.closed.lock().unwrap());
        assert_eq!(
            write(&a, id, "x", false).unwrap_err().kind,
            UiErrorKind::NotFound
        );
        assert_eq!(close(&a, id).unwrap_err().kind, UiErrorKind::NotFound);
        assert!(
            !log.lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, CoreEvent::TermExited { .. }))
        );
    }

    #[test]
    fn exit_is_reported_once_and_forgets_the_terminal() {
        let d = tempfile::tempdir().unwrap();
        let (a, _fake, sinks, log) = app_with_fake(d.path());
        open_vault(&a, d.path());
        let id = open(&a, None, 80, 24, Box::new(|_| {})).unwrap();
        let mut sink = sinks.lock().unwrap().remove(0).1;
        sink(Event::Exit(Some(7)));
        let l = log.lock().unwrap();
        let exits: Vec<_> = l
            .iter()
            .filter(|e| matches!(e, CoreEvent::TermExited { .. }))
            .collect();
        assert!(matches!(exits[..], [CoreEvent::TermExited { id: i, code: Some(7) }] if *i == id));
        assert!(a.terminals.is_empty());
    }

    #[test]
    fn shutdown_closes_everything() {
        let d = tempfile::tempdir().unwrap();
        let (a, fake, _s, _l) = app_with_fake(d.path());
        open_vault(&a, d.path());
        open(&a, None, 80, 24, Box::new(|_| {})).unwrap();
        a.terminals.shutdown();
        assert!(*fake.closed.lock().unwrap());
        assert!(a.terminals.is_empty());
    }

    /// With the real PTY: a program is started directly (argv) in the vault.
    #[test]
    fn real_pty_runs_program_in_the_vault_and_reports_exit() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        let a = AppState::with_config_dir(d.path().join("state.json"), cfg);
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        a.set_emit(Arc::new(move |e| l.lock().unwrap().push(e)));
        let root = open_vault(&a, d.path());
        let got: Arc<Mutex<Vec<u8>>> = Arc::default();
        let g = Arc::clone(&got);
        let id = open(
            &a,
            Some(vec!["pwd".into()]),
            80,
            24,
            Box::new(move |b| g.lock().unwrap().extend(b)),
        )
        .unwrap();
        let exited = |l: &Mutex<Vec<CoreEvent>>| {
            l.lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, CoreEvent::TermExited { code: Some(0), .. }))
        };
        let t = Instant::now();
        while !exited(&log) {
            assert!(t.elapsed() < Duration::from_secs(10), "no exit");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            String::from_utf8_lossy(&got.lock().unwrap()),
            format!("{}\r\n", root.display())
        );
        assert!(write(&a, id, "x", false).is_err());
    }
}
