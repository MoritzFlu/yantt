//! Socket server for agents (`yantt` CLI): newline-delimited JSON over a Unix
//! socket at [`yantt_ops::wire::socket_path`].
//!
//! Security (invariant 16): the directory `<runtime>/yantt` must be a real directory
//! owned by us with mode 0700 (created if missing, refused otherwise), the socket
//! is 0600, and every connection's `SO_PEERCRED` uid must equal ours.
//!
//! Single owner: the server holds an exclusive non-blocking `flock` on
//! `<hash>.lock` for as long as it runs ("the app works on this vault"). A direct-mode
//! CLI run holds the same lock; if it does, the server retries every 500 ms for up
//! to 10 s and then gives up (the app runs without a socket). A socket file left by
//! a crashed run is removed under the lock before binding.
//!
//! Order at vault switch (see also `indexer`): the lock is taken first, then
//! [`spawn`]'s `after_lock` callback starts the index build (also when the socket
//! cannot start; not when it is stopped meanwhile).
//!
//! Connections run on detached threads and are never joined: stopping the server
//! sets a shared flag and closes the listener; a connection notices the flag within
//! its 1 s read timeout and a blocked write fails after 5 s (`WRITE_TIMEOUT`), so a
//! client that never reads cannot hold up shutdown. A connection that sends no
//! complete line for 5 s before the hello, or 60 s after it, is closed.

use crate::context::{CONTEXT_TIMEOUT, ContextInfo};
use crate::indexer::{IndexHost, to_index_events};
use crate::state::AppState;
use crate::watch::WatchEvent;
use serde_json::{Value, json};
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use yantt_ops::wire::{Hello, ReplyEnvelope, lock_path, negotiate, socket_dir, socket_path};
use yantt_ops::{OpsError, Request, Response};
use yantt_vault::settle::{RealSleeper, Sleeper};

/// Longest accepted request line.
const MAX_LINE: usize = 4 << 20;
/// Longest accepted hello line.
const MAX_HELLO: usize = 4096;
/// Connections served at the same time.
const MAX_CONNS: usize = 32;
/// How long the first build of the index may delay a request.
const INDEX_WAIT: Duration = Duration::from_secs(60);
/// A reply that cannot be written within this time closes the connection.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Time a client may take to send its hello.
const HELLO_IDLE: Duration = Duration::from_secs(5);
/// Time an idle connection stays open after the hello.
const REQUEST_IDLE: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(20);

/// Who sent a request: the operation name and the client name of the connection.
#[derive(Debug, Clone, Default)]
pub struct Caller {
    /// Wire name of the operation (`replace`, `append-section`, ...).
    pub op: String,
    /// Cleaned client name from the hello, if any.
    pub client: Option<String>,
    /// The write is the user's own action in the app (not a socket client).
    pub local: bool,
}

impl Caller {
    /// The user's own action in the app.
    pub fn local() -> Self {
        Self {
            local: true,
            ..Self::default()
        }
    }
}

/// What the server asks of the application.
pub trait Backend: Send + Sync + 'static {
    /// Runs an operation for `caller`.
    fn run(&self, req: Request, caller: &Caller) -> Result<Response, OpsError>;
    /// Active note and selection of the window.
    fn context(&self) -> Result<ContextInfo, OpsError>;
    /// Recent change events at or after `since` (unix ms).
    fn log(&self, since: u64) -> Result<Vec<crate::changelog::LogEntry>, OpsError>;
}

/// The application: operations on the vault's index, context from the UI.
pub struct AppBackend {
    /// Index host of the vault being served.
    pub host: Arc<IndexHost>,
    /// The application.
    pub app: Weak<AppState>,
}

/// D26: after an operation that wrote, the watcher's handler hears about every
/// written path directly (the debounced filesystem events may miss an exchange
/// write, or the displaced-file hint may not come when that file is kept), and
/// the index applies the same hints before the reply, so the next query sees the
/// new content and an open document is told it changed.
pub(crate) fn after_write(
    app: Option<&AppState>,
    host: &IndexHost,
    index: &yantt_index::Index,
    resp: &Response,
    caller: Option<&Caller>,
) {
    let root = host.root();
    let abs = |p: &yantt_core_types::VaultPath| p.to_path(root);
    let mut events = Vec::new();
    match resp {
        Response::Written { path, changed, .. } if *changed => {
            events.push(WatchEvent::Changed(abs(path)));
        }
        Response::Capture { path, .. } => events.push(WatchEvent::Changed(abs(path))),
        Response::TodoWritten { write } => {
            events.extend(write.removed.iter().map(|p| WatchEvent::Removed(abs(p))));
            events.extend(write.written.iter().map(|p| WatchEvent::Changed(abs(p))));
        }
        Response::Move { moved, updated, .. } => {
            events.push(WatchEvent::Renamed {
                from: abs(&moved.from),
                to: abs(&moved.to),
            });
            events.extend(updated.iter().map(|p| WatchEvent::Changed(abs(p))));
        }
        _ => {}
    }
    after_events(app, host, index, &events, caller);
}

/// Tells the index, the open documents and the provenance tracking about `events` the
/// app itself caused (D94), before the reply.
pub(crate) fn after_events(
    app: Option<&AppState>,
    host: &IndexHost,
    index: &yantt_index::Index,
    events: &[WatchEvent],
    caller: Option<&Caller>,
) {
    let root = host.root();
    if events.is_empty() {
        return;
    }
    let events = events.to_vec();
    let changed = index.apply(to_index_events(root, &events));
    if changed && let Some(app) = app {
        // D94: the indexer thread will find the hints already applied and stay silent, so the
        // UI (note lists, facets, Inbox badge) is told here, before the reply.
        (app.emitter())(yantt_core_types::CoreEvent::IndexChanged {
            generation: index.generation(),
        });
    }
    if let (Some(app), Some(c)) = (app, caller)
        && !c.local
    {
        for e in &events {
            let rel = |p: &std::path::Path| {
                yantt_core_types::VaultPath::from_abs(root, p)
                    .map_or_else(|_| p.display().to_string(), |v| v.as_str().to_owned())
            };
            match e {
                WatchEvent::Changed(p) => crate::changelog::record_write(
                    app,
                    c.client.as_deref(),
                    &c.op,
                    "wrote",
                    &rel(p),
                    String::new(),
                ),
                WatchEvent::Renamed { from, to } => crate::changelog::record_write(
                    app,
                    c.client.as_deref(),
                    &c.op,
                    "moved",
                    &rel(to),
                    format!("from {}", rel(from)),
                ),
                WatchEvent::Removed(p) => crate::changelog::record_write(
                    app,
                    c.client.as_deref(),
                    &c.op,
                    "removed",
                    &rel(p),
                    String::new(),
                ),
                _ => {}
            }
        }
    }
    if let Some(app) = app {
        // Provenance: the watcher's handler consumes the origin of a path when it
        // reports the change; what it did not consume is dropped after the call.
        let paths = crate::origin::written_paths(root, &events);
        if let Some(c) = caller {
            crate::origin::record(app, root, &paths, c);
        }
        let sleeper: Arc<dyn Sleeper> = Arc::new(RealSleeper);
        crate::watch::handle(app, &sleeper, &events);
        crate::origin::forget(app, &paths);
    }
}

impl Backend for AppBackend {
    fn run(&self, req: Request, caller: &Caller) -> Result<Response, OpsError> {
        if req.is_git() {
            let app = self.app.upgrade().ok_or_else(|| OpsError::Io {
                msg: "the app is shutting down".into(),
            })?;
            return crate::git::handle_request(&app, req);
        }
        let index = self
            .host
            .wait_index(INDEX_WAIT)
            .ok_or_else(|| OpsError::Io {
                msg: "indexing: the index is not ready yet, try again".into(),
            })?;
        let resp = self.host.run_op(&index, req)?;
        let app = self.app.upgrade();
        after_write(app.as_deref(), &self.host, &index, &resp, Some(caller));
        Ok(resp)
    }

    fn context(&self) -> Result<ContextInfo, OpsError> {
        let app = self.app.upgrade().ok_or_else(|| OpsError::Io {
            msg: "context: the app is shutting down".into(),
        })?;
        let mut info = app.context.request(&app.emitter(), CONTEXT_TIMEOUT)?;
        info.events = app
            .changes
            .latest_overwritten(crate::changelog::CONTEXT_EVENTS);
        Ok(info)
    }

    fn log(&self, since: u64) -> Result<Vec<crate::changelog::LogEntry>, OpsError> {
        let app = self.app.upgrade().ok_or_else(|| OpsError::Io {
            msg: "log: the app is shutting down".into(),
        })?;
        Ok(app.changes.since(since))
    }
}

/// Server settings.
#[derive(Clone)]
pub struct Config {
    /// `$XDG_RUNTIME_DIR` (must exist).
    pub runtime_dir: PathBuf,
    /// Canonical vault root.
    pub root: PathBuf,
    /// Version string sent in the hello.
    pub app_version: String,
    /// Pause between attempts to take the lock.
    pub retry_every: Duration,
    /// Give up taking the lock after this long.
    pub max_wait: Duration,
    /// Uid of this process.
    pub own_uid: u32,
    /// Uid of the peer of a connection (`SO_PEERCRED`); replaceable in tests.
    pub peer_uid: fn(&UnixStream) -> io::Result<u32>,
}

impl Config {
    /// Settings with the production retry policy (500 ms, 10 s).
    pub fn new(runtime_dir: PathBuf, root: PathBuf, app_version: &str) -> Self {
        Self {
            runtime_dir,
            root,
            app_version: app_version.to_owned(),
            retry_every: Duration::from_millis(500),
            max_wait: Duration::from_secs(10),
            own_uid: rustix::process::getuid().as_raw(),
            peer_uid: real_peer_uid,
        }
    }
}

fn real_peer_uid(s: &UnixStream) -> io::Result<u32> {
    Ok(rustix::net::sockopt::socket_peercred(s)?.uid.as_raw())
}

/// Whether a connection from `peer` is served.
pub fn peer_allowed(peer: u32, own: u32) -> bool {
    peer == own
}

/// Why the server did not start.
#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    /// The socket directory is unusable (wrong owner, mode or type).
    Dir(String),
    /// Another process (a direct-mode CLI run, or another app) kept the lock.
    LockHeld,
    /// Stopped while waiting.
    Cancelled,
    /// Other I/O failure.
    Io(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dir(m) => write!(f, "{m}"),
            Self::LockHeld => write!(
                f,
                "another yantt process (CLI or second app) is working on this vault"
            ),
            Self::Cancelled => write!(f, "stopped"),
            Self::Io(m) => write!(f, "{m}"),
        }
    }
}

/// A running (or starting) server. Dropping it stops it: the listener is closed,
/// the socket unlinked and the lock released.
pub struct SocketServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    path: PathBuf,
}

impl SocketServer {
    /// Socket path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stops the server and waits for its thread.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for SocketServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn io_err(what: &str, p: &Path, e: &io::Error) -> StartError {
    StartError::Io(format!("{what} {}: {e}", p.display()))
}

/// Creates `dir` (mode 0700) if missing and verifies it: a real directory (no
/// symlink), owned by `uid`, mode exactly 0700.
fn ensure_dir(dir: &Path, uid: u32) -> Result<(), StartError> {
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            match DirBuilder::new().mode(0o700).create(dir) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(io_err("cannot create", dir, &e)),
            }
        }
        Err(e) => return Err(io_err("cannot inspect", dir, &e)),
        Ok(_) => {}
    }
    let md = std::fs::symlink_metadata(dir).map_err(|e| io_err("cannot inspect", dir, &e))?;
    if !md.file_type().is_dir() {
        return Err(StartError::Dir(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    if md.uid() != uid {
        return Err(StartError::Dir(format!(
            "{} is owned by uid {}, not {uid}",
            dir.display(),
            md.uid()
        )));
    }
    if md.mode() & 0o777 != 0o700 {
        return Err(StartError::Dir(format!(
            "{} has mode {:o}, expected 700",
            dir.display(),
            md.mode() & 0o777
        )));
    }
    Ok(())
}

fn sleep_unless(stop: &AtomicBool, total: Duration) -> bool {
    let end = Instant::now() + total;
    while Instant::now() < end {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(POLL.min(total));
    }
    !stop.load(Ordering::Relaxed)
}

fn take_lock(cfg: &Config, stop: &AtomicBool) -> Result<File, StartError> {
    let path = lock_path(&cfg.runtime_dir, &cfg.root);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| io_err("cannot open", &path, &e))?;
    let deadline = Instant::now() + cfg.max_wait;
    loop {
        match rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(file),
            Err(e) if e == rustix::io::Errno::WOULDBLOCK => {
                if Instant::now() >= deadline {
                    return Err(StartError::LockHeld);
                }
                if !sleep_unless(stop, cfg.retry_every) {
                    return Err(StartError::Cancelled);
                }
            }
            Err(e) => return Err(io_err("cannot lock", &path, &io::Error::from(e))),
        }
    }
}

/// Directory check, lock (with retries), stale-socket removal and bind.
fn prepare(cfg: &Config, stop: &AtomicBool) -> Result<(UnixListener, File, PathBuf), StartError> {
    ensure_dir(&socket_dir(&cfg.runtime_dir), cfg.own_uid)?;
    let lock = take_lock(cfg, stop)?;
    let sock = socket_path(&cfg.runtime_dir, &cfg.root);
    // We own the lock, so nobody serves this vault: whatever is at the path is stale.
    match std::fs::remove_file(&sock) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_err("cannot remove stale", &sock, &e)),
    }
    let listener = UnixListener::bind(&sock).map_err(|e| io_err("cannot bind", &sock, &e))?;
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| io_err("cannot chmod", &sock, &e))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| io_err("cannot configure", &sock, &e))?;
    Ok((listener, lock, sock))
}

/// Starts the server on its own thread. Taking the lock may wait (up to
/// `cfg.max_wait`) for a direct-mode CLI run; if the server cannot start,
/// `on_fail` is called once from that thread (not for a stop). `after_lock` is called
/// once from that thread when the lock is held (or the start failed), before the
/// first connection is accepted; it is not called if the server is stopped first.
pub fn spawn(
    cfg: Config,
    backend: Arc<dyn Backend>,
    on_fail: Box<dyn FnOnce(StartError) + Send>,
    after_lock: Box<dyn FnOnce() + Send>,
) -> SocketServer {
    let stop = Arc::new(AtomicBool::new(false));
    let path = socket_path(&cfg.runtime_dir, &cfg.root);
    let st = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name("yantt-socket".into())
        .spawn(move || {
            let (listener, lock, sock) = match prepare(&cfg, &st) {
                Ok(p) => p,
                Err(StartError::Cancelled) => return,
                Err(e) => {
                    on_fail(e);
                    after_lock();
                    return;
                }
            };
            after_lock();
            accept_loop(&listener, &cfg, &backend, &st);
            drop(listener);
            let _ = std::fs::remove_file(&sock);
            drop(lock);
        })
        .ok();
    SocketServer { stop, thread, path }
}

fn accept_loop(
    listener: &UnixListener,
    cfg: &Config,
    backend: &Arc<dyn Backend>,
    stop: &Arc<AtomicBool>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                if active.load(Ordering::Relaxed) >= MAX_CONNS {
                    continue;
                }
                active.fetch_add(1, Ordering::Relaxed);
                let (cfg, backend, stop, active) = (
                    cfg.clone(),
                    Arc::clone(backend),
                    Arc::clone(stop),
                    Arc::clone(&active),
                );
                // Detached: never joined, see the module docs.
                drop(std::thread::spawn(move || {
                    serve(stream, &cfg, backend.as_ref(), &stop);
                    active.fetch_sub(1, Ordering::Relaxed);
                }));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(POLL),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => {
                eprintln!("yantt: socket accept failed: {e}");
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

/// Reads one line (without the terminator) of at most `max` bytes. `Ok(None)` on
/// EOF before any byte or when `stop` is set. Read timeouts (1 s) are used to
/// poll `stop`; `idle_limit` bounds the total waiting time if given.
fn read_line(
    r: &mut BufReader<UnixStream>,
    max: usize,
    stop: &AtomicBool,
    idle_limit: Option<Duration>,
) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let start = Instant::now();
    loop {
        let room = (max + 1).saturating_sub(buf.len()) as u64;
        match r.by_ref().take(room).read_until(b'\n', &mut buf) {
            Ok(0) if buf.is_empty() => return Ok(None),
            Ok(_) if buf.ends_with(b"\n") || buf.len() > max => break,
            Ok(0) => break,
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if stop.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                if idle_limit.is_some_and(|l| start.elapsed() > l) {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "idle"));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    if buf.len() > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
    }
    while buf.last().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
        buf.pop();
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8"))
}

fn send(w: &mut UnixStream, v: &Value) -> io::Result<()> {
    let mut s = v.to_string();
    s.push('\n');
    w.write_all(s.as_bytes())?;
    w.flush()
}

fn serve(stream: UnixStream, cfg: &Config, backend: &dyn Backend, stop: &AtomicBool) {
    // Same uid only. Nothing is sent to anybody else.
    match (cfg.peer_uid)(&stream) {
        Ok(uid) if peer_allowed(uid, cfg.own_uid) => {}
        _ => return,
    }
    if stream.set_nonblocking(false).is_err()
        || stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .is_err()
        || stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err()
    {
        return;
    }
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let Ok(Some(line)) = read_line(&mut reader, MAX_HELLO, stop, Some(HELLO_IDLE)) else {
        return;
    };
    let Ok(theirs) = serde_json::from_str::<Hello>(&line) else {
        return;
    };
    let client = theirs
        .client
        .as_deref()
        .and_then(yantt_ops::wire::clean_client);
    let mine = Hello::current(&cfg.app_version);
    if send(
        &mut writer,
        &serde_json::to_value(&mine).unwrap_or(Value::Null),
    )
    .is_err()
    {
        return;
    }
    let Some(v) = negotiate(&mine, &theirs) else {
        return;
    };
    while let Ok(Some(line)) = read_line(&mut reader, MAX_LINE, stop, Some(REQUEST_IDLE)) {
        if send(&mut writer, &respond(&line, v, backend, client.as_deref())).is_err() {
            return;
        }
    }
}

/// The reply to one request line.
fn respond(line: &str, v: u32, backend: &dyn Backend, client: Option<&str>) -> Value {
    let invalid = |id, msg: String| {
        serde_json::to_value(ReplyEnvelope::new(v, id, Err(OpsError::Invalid { msg })))
            .unwrap_or(Value::Null)
    };
    let Ok(mut raw) = serde_json::from_str::<Value>(line) else {
        return invalid(0, "malformed request line".into());
    };
    let id = raw.get("id").and_then(Value::as_u64).unwrap_or(0);
    if raw.get("v").and_then(Value::as_u64) != Some(u64::from(v)) {
        return invalid(id, format!("expected protocol version {v}"));
    }
    let Some(req) = raw.get_mut("req").map(Value::take) else {
        return invalid(id, "missing req".into());
    };
    if req.get("op").and_then(Value::as_str) == Some("context") {
        return match backend.context() {
            Ok(info) => json!({ "v": v, "id": id, "ok": info }),
            Err(e) => json!({ "v": v, "id": id, "err": e }),
        };
    }
    if req.get("op").and_then(Value::as_str) == Some("log") {
        let since = req.get("since").and_then(Value::as_u64).unwrap_or(0);
        return match backend.log(since) {
            Ok(entries) => json!({ "v": v, "id": id, "ok": { "events": entries } }),
            Err(e) => json!({ "v": v, "id": id, "err": e }),
        };
    }
    let caller = Caller {
        op: req
            .get("op")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        client: client.map(str::to_owned),
        local: false,
    };
    match serde_json::from_value::<Request>(req) {
        Ok(r) => serde_json::to_value(ReplyEnvelope::new(v, id, backend.run(r, &caller)))
            .unwrap_or(Value::Null),
        Err(e) => invalid(id, format!("bad request: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use yantt_core_types::VaultPath;

    struct Fake(Mutex<Vec<Request>>);

    impl Backend for Fake {
        fn run(&self, req: Request, _: &Caller) -> Result<Response, OpsError> {
            self.0.lock().unwrap().push(req.clone());
            match req {
                Request::Search { query, .. } if query == "boom" => {
                    Err(OpsError::Stale { current: None })
                }
                Request::Search { query, .. } if query == "big" => Ok(Response::Get {
                    hash: yantt_core_types::ContentHash::of(b""),
                    text: "x".repeat(1 << 20),
                    from_line: 1,
                    to_line: 1,
                }),
                _ => Ok(Response::Search {
                    hits: vec![],
                    total: 7,
                    partial: false,
                }),
            }
        }

        fn context(&self) -> Result<ContextInfo, OpsError> {
            Ok(ContextInfo {
                path: VaultPath::from_rel("a.md").ok(),
                selection: None,
                cursor_line: Some(2),
                events: vec![],
            })
        }

        fn log(&self, _: u64) -> Result<Vec<crate::changelog::LogEntry>, OpsError> {
            Ok(vec![])
        }
    }

    struct Fx {
        _rt: tempfile::TempDir,
        rt: PathBuf,
        root: PathBuf,
        sock: PathBuf,
    }

    fn fx() -> Fx {
        let t = tempfile::tempdir().unwrap();
        let rt = t.path().canonicalize().unwrap();
        let root = PathBuf::from("/some/vault");
        let sock = socket_path(&rt, &root);
        Fx {
            _rt: t,
            rt,
            root,
            sock,
        }
    }

    fn cfg(f: &Fx) -> Config {
        let mut c = Config::new(f.rt.clone(), f.root.clone(), "9.9.9");
        c.retry_every = Duration::from_millis(50);
        c.max_wait = Duration::from_millis(400);
        c
    }

    type Failures = Arc<Mutex<Vec<StartError>>>;

    fn start(c: Config) -> (SocketServer, Failures) {
        let fails: Failures = Arc::default();
        let f = Arc::clone(&fails);
        let s = spawn(
            c,
            Arc::new(Fake(Mutex::default())),
            Box::new(move |e| f.lock().unwrap().push(e)),
            Box::new(|| {}),
        );
        (s, fails)
    }

    fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !f() {
            assert!(Instant::now() < end, "timeout waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn connect(sock: &Path) -> (BufReader<UnixStream>, UnixStream) {
        wait_for("socket", || UnixStream::connect(sock).is_ok());
        let s = UnixStream::connect(sock).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        (BufReader::new(s.try_clone().unwrap()), s)
    }

    /// The next line; a closed connection (EOF or reset) is the empty string.
    fn line(r: &mut BufReader<UnixStream>) -> String {
        let mut l = String::new();
        let _ = r.read_line(&mut l);
        l
    }

    #[test]
    fn uid_check_with_injected_uids() {
        assert!(peer_allowed(1000, 1000));
        assert!(!peer_allowed(0, 1000));
        assert!(!peer_allowed(1001, 1000));
        // An unauthorised peer is closed without a hello.
        let f = fx();
        let mut c = cfg(&f);
        c.own_uid = 1000;
        c.peer_uid = |_| Ok(1001);
        let (_s, _) = start(c);
        let (mut r, mut w) = connect(&f.sock);
        send(&mut w, &serde_json::to_value(Hello::current("x")).unwrap()).unwrap();
        assert_eq!(line(&mut r), "", "closed without answering");
        // The real peer check accepts our own uid.
        let mut c = cfg(&f);
        c.own_uid = rustix::process::getuid().as_raw();
        let (a, b) = UnixStream::pair().unwrap();
        assert_eq!((c.peer_uid)(&a).unwrap(), c.own_uid);
        drop(b);
    }

    #[test]
    fn hello_mismatch_is_answered_then_closed() {
        let f = fx();
        let (_s, _) = start(cfg(&f));
        let (mut r, mut w) = connect(&f.sock);
        let theirs = Hello {
            proto_min: 99,
            proto_max: 100,
            app_version: "future".into(),
            client: None,
        };
        send(&mut w, &serde_json::to_value(&theirs).unwrap()).unwrap();
        let hello: Hello = serde_json::from_str(&line(&mut r)).unwrap();
        assert_eq!(hello.app_version, "9.9.9");
        assert_eq!(negotiate(&hello, &theirs), None);
        assert_eq!(line(&mut r), "", "connection closed after a mismatch");
    }

    #[test]
    fn request_response_and_errors() {
        let f = fx();
        let (_s, _) = start(cfg(&f));
        let (mut r, mut w) = connect(&f.sock);
        send(&mut w, &serde_json::to_value(Hello::current("c")).unwrap()).unwrap();
        let hello: Hello = serde_json::from_str(&line(&mut r)).unwrap();
        let v = negotiate(&hello, &Hello::current("c")).unwrap();
        let mut ask = |req: Value, v: u32, id: u64| -> Value {
            send(&mut w, &json!({"v": v, "id": id, "req": req})).unwrap();
            serde_json::from_str(&line(&mut r)).unwrap()
        };
        let ok = ask(json!({"op":"search","query":"x"}), v, 5);
        assert_eq!(ok["id"], 5);
        assert_eq!(ok["ok"]["op"], "search");
        assert_eq!(ok["ok"]["total"], 7);
        let stale = ask(json!({"op":"search","query":"boom"}), v, 6);
        assert_eq!(stale["err"]["kind"], "stale");
        assert!(stale.get("ok").is_none());
        let bad = ask(json!({"op":"nope"}), v, 7);
        assert_eq!(bad["err"]["kind"], "invalid");
        assert_eq!(bad["id"], 7);
        let wrong_v = ask(json!({"op":"search","query":"x"}), v + 1, 8);
        assert_eq!(wrong_v["err"]["kind"], "invalid");
        let ctx = ask(json!({"op":"context"}), v, 9);
        assert_eq!(ctx["ok"]["path"], "a.md");
        assert_eq!(ctx["ok"]["cursor_line"], 2);
    }

    #[test]
    fn stop_does_not_wait_for_a_client_that_never_reads() {
        let f = fx();
        let (mut s, _) = start(cfg(&f));
        let (mut r, mut w) = connect(&f.sock);
        send(&mut w, &serde_json::to_value(Hello::current("c")).unwrap()).unwrap();
        let hello: Hello = serde_json::from_str(&line(&mut r)).unwrap();
        let v = negotiate(&hello, &Hello::current("c")).unwrap();
        // Replies of 1 MiB each: the server blocks writing them, we never read.
        for id in 0..4 {
            send(
                &mut w,
                &json!({"v": v, "id": id, "req": {"op":"search","query":"big"}}),
            )
            .unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        s.stop();
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        assert!(!f.sock.exists());
        drop((r, w));
    }

    #[test]
    fn idle_connection_before_the_hello_is_closed() {
        // (the production limit is 5 s: only check that the limit is applied by
        // `read_line` with a short one)
        let (a, b) = UnixStream::pair().unwrap();
        a.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        let mut r = BufReader::new(a);
        let stop = AtomicBool::new(false);
        let e = read_line(&mut r, 10, &stop, Some(Duration::from_millis(100))).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        drop(b);
    }

    #[test]
    fn directory_and_socket_modes_are_enforced() {
        let f = fx();
        let (mut s, fails) = start(cfg(&f));
        wait_for("socket", || f.sock.exists());
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&f.sock), 0o600);
        assert_eq!(mode(&socket_dir(&f.rt)), 0o700);
        s.stop();
        assert!(!f.sock.exists(), "socket unlinked on stop");
        assert!(fails.lock().unwrap().is_empty());
        // A directory with a loose mode is refused.
        std::fs::set_permissions(socket_dir(&f.rt), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let (_s2, fails) = start(cfg(&f));
        wait_for("failure", || !fails.lock().unwrap().is_empty());
        assert!(matches!(fails.lock().unwrap()[0], StartError::Dir(_)));
        assert!(!f.sock.exists());
        // So is a directory owned by somebody else (injected uid).
        std::fs::set_permissions(socket_dir(&f.rt), std::fs::Permissions::from_mode(0o700))
            .unwrap();
        let mut c = cfg(&f);
        c.own_uid += 1;
        let (_s3, fails) = start(c);
        wait_for("failure", || !fails.lock().unwrap().is_empty());
        assert!(matches!(fails.lock().unwrap()[0], StartError::Dir(_)));
    }

    #[test]
    fn stale_socket_is_cleaned_at_startup() {
        let f = fx();
        std::fs::create_dir(socket_dir(&f.rt)).unwrap();
        std::fs::set_permissions(socket_dir(&f.rt), std::fs::Permissions::from_mode(0o700))
            .unwrap();
        // A socket file nobody listens on (as a crashed run leaves it).
        drop(UnixListener::bind(&f.sock).unwrap());
        assert!(UnixStream::connect(&f.sock).is_err());
        let (_s, fails) = start(cfg(&f));
        let (mut r, mut w) = connect(&f.sock);
        send(&mut w, &serde_json::to_value(Hello::current("c")).unwrap()).unwrap();
        assert!(line(&mut r).contains("proto_min"));
        assert!(fails.lock().unwrap().is_empty());
    }

    #[test]
    fn lock_held_elsewhere_retries_then_gives_up_or_succeeds() {
        let f = fx();
        ensure_dir(&socket_dir(&f.rt), cfg(&f).own_uid).unwrap();
        let hold = || {
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(lock_path(&f.rt, &f.root))
                .unwrap();
            rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
            file
        };
        // Held for longer than the patience: give up, no socket.
        let held = hold();
        let t = Instant::now();
        let (_s, fails) = start(cfg(&f));
        wait_for("give up", || !fails.lock().unwrap().is_empty());
        assert_eq!(fails.lock().unwrap()[0], StartError::LockHeld);
        assert!(t.elapsed() >= Duration::from_millis(350), "retried");
        assert!(!f.sock.exists());
        drop(held);
        // Released while the server retries: it takes over.
        let held = hold();
        let mut c = cfg(&f);
        c.max_wait = Duration::from_secs(5);
        let (_s2, fails) = start(c);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!f.sock.exists(), "still waiting for the lock");
        drop(held);
        let (mut r, mut w) = connect(&f.sock);
        send(&mut w, &serde_json::to_value(Hello::current("c")).unwrap()).unwrap();
        assert!(line(&mut r).contains("proto_max"));
        assert!(fails.lock().unwrap().is_empty());
    }
}
