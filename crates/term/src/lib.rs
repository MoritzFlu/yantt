//! Pseudo-terminals for the integrated terminal.
//!
//! [`Pty`] is what the app needs from a terminal: write, resize, the name of the
//! foreground process, acknowledgement of delivered output, and close. [`spawn`]
//! starts a real one on `portable-pty`.
//!
//! This crate never builds a shell command line: it starts either an argument
//! vector as the PTY's own program or the user's login shell, and passes bytes
//! through unchanged.
//!
//! Output path: a reader thread reads the master into a bounded queue; an emitter
//! thread coalesces chunks (about 8 ms, at most 64 KiB) and hands them to the
//! sink. Backpressure: the emitter stops while more than [`HIGH_WATER`] bytes are
//! unacknowledged; the queue then fills, the reader stops reading, and the kernel
//! blocks the child. The UI acknowledges bytes with [`Pty::ack`].
//!
//! Close: SIGHUP to the process group, SIGKILL after [`KILL_AFTER`], then reap.

mod paste;
pub use paste::{paste_bytes, sanitise_paste};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Largest batch handed to the sink.
pub const MAX_BATCH: usize = 64 * 1024;
/// Size of one read from the PTY.
const READ_CHUNK: usize = 16 * 1024;
/// Chunks the reader may queue before it stops reading.
const QUEUE_CHUNKS: usize = 8;
/// How long the emitter waits for more output before sending a batch.
const COALESCE: Duration = Duration::from_millis(8);
/// Unacknowledged bytes after which the emitter pauses.
pub const HIGH_WATER: usize = 1024 * 1024;
/// How long a process gets to react to SIGHUP before SIGKILL.
pub const KILL_AFTER: Duration = Duration::from_secs(2);
/// After the child exited, how long the output may stay quiet before the exit
/// is reported (a grandchild may keep the terminal open).
const EXIT_QUIET: Duration = Duration::from_millis(200);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the sink receives.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// Output bytes (any split of the byte stream; not necessarily UTF-8).
    Data(Vec<u8>),
    /// The process ended; `None` if it was killed by a signal or is unknown.
    /// Always the last event.
    Exit(Option<i32>),
}

/// Receives output and the exit of a terminal, on an emitter thread of its own.
pub type Sink = Box<dyn FnMut(Event) + Send>;

/// What to start.
#[derive(Debug, Clone)]
pub struct SpawnOpts {
    /// Program and arguments, started directly. `None`: the user's login shell
    /// (`$SHELL`, else `/bin/sh`).
    pub argv: Option<Vec<String>>,
    /// Working directory.
    pub cwd: PathBuf,
    /// Value of `NOTES_VAULT`.
    pub vault: PathBuf,
    /// Terminal size in character cells.
    pub cols: u16,
    /// Terminal size in character cells.
    pub rows: u16,
}

/// A running terminal.
pub trait Pty: Send + Sync {
    /// Queues bytes for the child's input; returns at once, order is kept.
    ///
    /// # Errors
    /// Fails if the terminal is closed.
    fn write(&self, bytes: &[u8]) -> std::io::Result<()>;
    /// Sets the terminal size.
    ///
    /// # Errors
    /// Fails if the size cannot be set.
    fn resize(&self, cols: u16, rows: u16) -> std::io::Result<()>;
    /// Reports that the UI has processed `bytes` of output.
    fn ack(&self, bytes: usize);
    /// Forgets all unacknowledged output (the UI attached a new output channel,
    /// so acknowledgements for the old one will never arrive).
    fn reset_flow(&self);
    /// Writes `bytes` only if the foreground process is named `program`, the
    /// check and the write being atomic with respect to other writes.
    ///
    /// # Errors
    /// Fails if the terminal is closed.
    fn write_if_foreground(&self, program: &str, bytes: &[u8]) -> std::io::Result<bool> {
        if self.foreground_process_name().as_deref() != Some(program) {
            return Ok(false);
        }
        self.write(bytes)?;
        Ok(true)
    }
    /// Name (`/proc/<pid>/comm`) of the foreground process of the terminal.
    fn foreground_process_name(&self) -> Option<String>;
    /// Starts the kill sequence on a thread of its own (idempotent).
    fn close(&self);
    /// Blocks until a started `close` has reaped the child.
    fn wait_closed(&self);
}

/// Backpressure state shared by emitter and `ack`.
#[derive(Default)]
struct Flow {
    inflight: Mutex<usize>,
    cv: Condvar,
}

struct Shared {
    child: Mutex<Box<dyn Child + Send + Sync>>,
    pid: Option<Pid>,
    /// `Some(code)` once the child was reaped.
    exit: Mutex<Option<Option<i32>>>,
    flow: Flow,
    closed: AtomicBool,
}

impl Shared {
    fn exited(&self) -> Option<Option<i32>> {
        *lock(&self.exit)
    }
}

struct RealPty {
    master: Mutex<Box<dyn MasterPty + Send>>,
    input: Mutex<Option<Sender<Vec<u8>>>>,
    shared: Arc<Shared>,
    closer: Mutex<Option<JoinHandle<()>>>,
}

fn io_err(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

fn login_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| s.starts_with('/'))
        .unwrap_or_else(|| "/bin/sh".to_owned())
}

/// Starts a terminal; output and exit go to `sink`.
///
/// # Errors
/// Fails if the PTY cannot be opened or the program cannot be started.
pub fn spawn(opts: &SpawnOpts, sink: Sink) -> std::io::Result<Arc<dyn Pty>> {
    let size = PtySize {
        rows: opts.rows.max(1),
        cols: opts.cols.max(1),
        pixel_width: 0,
        pixel_height: 0,
    };
    let pair = native_pty_system().openpty(size).map_err(io_err)?;
    let mut cmd = match &opts.argv {
        Some(argv) if !argv.is_empty() => {
            let mut c = CommandBuilder::new(&argv[0]);
            c.args(&argv[1..]);
            c
        }
        _ => {
            let mut c = CommandBuilder::new(login_shell());
            c.arg("-l");
            c
        }
    };
    cmd.cwd(&opts.cwd);
    cmd.env("NOTES_VAULT", &opts.vault);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    let child = pair.slave.spawn_command(cmd).map_err(io_err)?;
    drop(pair.slave);
    let reader = pair.master.try_clone_reader().map_err(io_err)?;
    let writer = pair.master.take_writer().map_err(io_err)?;
    let pid = child
        .process_id()
        .and_then(|p| i32::try_from(p).ok())
        .and_then(Pid::from_raw);
    let shared = Arc::new(Shared {
        child: Mutex::new(child),
        pid,
        exit: Mutex::new(None),
        flow: Flow::default(),
        closed: AtomicBool::new(false),
    });
    let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>();
    drop(std::thread::spawn(move || writer_loop(writer, &in_rx)));
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(QUEUE_CHUNKS);
    drop(std::thread::spawn(move || reader_loop(reader, &tx)));
    let s = Arc::clone(&shared);
    drop(std::thread::spawn(move || reaper_loop(&s)));
    let s = Arc::clone(&shared);
    drop(std::thread::spawn(move || emitter_loop(&rx, &s, sink)));
    Ok(Arc::new(RealPty {
        master: Mutex::new(pair.master),
        input: Mutex::new(Some(in_tx)),
        shared,
        closer: Mutex::new(None),
    }))
}

fn writer_loop(mut w: Box<dyn Write + Send>, rx: &mpsc::Receiver<Vec<u8>>) {
    while let Ok(bytes) = rx.recv() {
        if w.write_all(&bytes).and_then(|()| w.flush()).is_err() {
            break;
        }
    }
}

fn reader_loop(mut r: Box<dyn Read + Send>, tx: &SyncSender<Vec<u8>>) {
    let mut buf = vec![0u8; READ_CHUNK];
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                // A full queue blocks here, which stops reading the PTY.
                if tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // EIO: the last slave end closed.
            Err(_) => break,
        }
    }
}

fn reaper_loop(s: &Shared) {
    loop {
        let st = lock(&s.child).try_wait();
        if let Ok(Some(status)) = st {
            let code = if status.signal().is_some() {
                None
            } else {
                i32::try_from(status.exit_code()).ok()
            };
            *lock(&s.exit) = Some(code);
            return;
        }
        if st.is_err() {
            *lock(&s.exit) = Some(None);
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn emit_data(s: &Shared, sink: &mut Sink, batch: Vec<u8>) -> bool {
    {
        let mut inflight = lock(&s.flow.inflight);
        while *inflight >= HIGH_WATER {
            if s.closed.load(Ordering::SeqCst) {
                return false;
            }
            inflight = s
                .flow
                .cv
                .wait_timeout(inflight, Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *inflight += batch.len();
    }
    sink(Event::Data(batch));
    true
}

fn emitter_loop(rx: &mpsc::Receiver<Vec<u8>>, s: &Shared, mut sink: Sink) {
    let mut quiet_since: Option<Instant> = None;
    'outer: loop {
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(first) => {
                quiet_since = None;
                let mut batch = first;
                let deadline = Instant::now() + COALESCE;
                // Chunks are at most READ_CHUNK, so the batch stays <= MAX_BATCH.
                while batch.len() + READ_CHUNK <= MAX_BATCH {
                    let left = deadline.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(left) {
                        Ok(c) => batch.extend_from_slice(&c),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => {
                            emit_data(s, &mut sink, batch);
                            break 'outer;
                        }
                    }
                }
                if !emit_data(s, &mut sink, batch) {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if s.exited().is_some() {
                    let t = *quiet_since.get_or_insert_with(Instant::now);
                    if t.elapsed() >= EXIT_QUIET {
                        break;
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    // The reader is done (or the child is gone); wait for the exit status.
    let t = Instant::now();
    let code = loop {
        if let Some(c) = s.exited() {
            break c;
        }
        if t.elapsed() > KILL_AFTER + Duration::from_secs(2) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    sink(Event::Exit(code));
}

/// The kill sequence: SIGHUP (and SIGCONT, for a stopped group), wait for the
/// group to end, SIGKILL after `KILL_AFTER`, wait for the leader to be reaped.
///
/// PID reuse: once the leader is reaped its pid (and so the group id) may in
/// theory be reused by an unrelated group before we signal it. The window is
/// tiny (the pid space must wrap in milliseconds); we narrow it by signalling
/// the group before the leader is reaped whenever possible, and by skipping
/// `killpg` when the leader is already reaped and the group is empty.
fn kill_sequence(s: &Shared) {
    let group_gone = |pid: Pid| test_kill_process_group(pid).is_err();
    if let Some(pid) = s.pid {
        if s.exited().is_some() && group_gone(pid) {
            return;
        }
        let _ = kill_process_group(pid, Signal::HUP);
        let _ = kill_process_group(pid, Signal::CONT);
        let t = Instant::now();
        while t.elapsed() < KILL_AFTER {
            if s.exited().is_some() && group_gone(pid) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = kill_process_group(pid, Signal::KILL);
    } else {
        let _ = lock(&s.child).kill();
    }
    let t = Instant::now();
    while s.exited().is_none() && t.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

impl Pty for RealPty {
    fn write(&self, bytes: &[u8]) -> std::io::Result<()> {
        let g = lock(&self.input);
        let tx = g
            .as_ref()
            .ok_or_else(|| std::io::Error::other("terminal closed"))?;
        tx.send(bytes.to_vec())
            .map_err(|_| std::io::Error::other("terminal closed"))
    }

    fn resize(&self, cols: u16, rows: u16) -> std::io::Result<()> {
        lock(&self.master)
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(io_err)
    }

    fn ack(&self, bytes: usize) {
        let mut n = lock(&self.shared.flow.inflight);
        *n = n.saturating_sub(bytes);
        self.shared.flow.cv.notify_all();
    }

    fn reset_flow(&self) {
        *lock(&self.shared.flow.inflight) = 0;
        self.shared.flow.cv.notify_all();
    }

    fn write_if_foreground(&self, program: &str, bytes: &[u8]) -> std::io::Result<bool> {
        // The input lock is the write lock: no other write interleaves with the check.
        let g = lock(&self.input);
        let tx = g
            .as_ref()
            .ok_or_else(|| std::io::Error::other("terminal closed"))?;
        if self.foreground_process_name().as_deref() != Some(program) {
            return Ok(false);
        }
        tx.send(bytes.to_vec())
            .map_err(|_| std::io::Error::other("terminal closed"))?;
        Ok(true)
    }

    fn foreground_process_name(&self) -> Option<String> {
        let pid = lock(&self.master).process_group_leader()?;
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        let name = comm.trim_end_matches('\n');
        (!name.is_empty()).then(|| name.to_owned())
    }

    fn close(&self) {
        let mut closer = lock(&self.closer);
        if closer.is_some() {
            return;
        }
        self.shared.closed.store(true, Ordering::SeqCst);
        self.shared.flow.cv.notify_all();
        *lock(&self.input) = None;
        let s = Arc::clone(&self.shared);
        *closer = Some(std::thread::spawn(move || kill_sequence(&s)));
    }

    fn wait_closed(&self) {
        let h = lock(&self.closer).take();
        if let Some(h) = h {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests;
