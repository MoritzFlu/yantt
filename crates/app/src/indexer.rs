//! The index of the open vault.
//!
//! [`IndexHost`] builds the index on a background thread when a vault is opened
//! and then applies the batches the watcher tees to it ([`tee`]).
//!
//! Start order on a vault switch ([`switch`]): the old socket and index are shut
//! down, then the new socket thread takes the vault lock (`<hash>.lock`, waiting up
//! to 10 s for a direct-mode CLI run), and only then does the index build start (also
//! if the lock could not be had: the app then runs without a socket). So no
//! direct-mode write can slip in between the scan and the lock. The watcher is
//! restarted after `switch`; hints that arrive earlier are queued and applied after
//! the build. Without `XDG_RUNTIME_DIR` there is no lock and the build starts at
//! once. Until the first
//! build is done [`IndexHost::index`] is `None`; the UI commands answer with empty
//! results and `indexing: true` (reads) or a `busy` error (capture, templates).
//! The socket server waits for the index instead.

use crate::state::{AppState, lock};
use crate::watch::{WatchEvent, rel};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock, RwLockWriteGuard, Weak};
use std::time::{Duration, Instant};
use yantt_core_types::CoreEvent;
use yantt_index::{Index, IndexEvent};
use yantt_ops::{OpsCtx, OpsError, Request, Response, handle, now_local};
use yantt_vault::Vault;
use yantt_vault::fs::RealFs;

/// Minimum time between two `IndexChanged` events.
const CHANGED_DEBOUNCE: Duration = Duration::from_millis(200);

/// Index of one vault root plus the thread that keeps it current.
pub struct IndexHost {
    root: PathBuf,
    tx: Sender<Vec<IndexEvent>>,
    rx: Mutex<Option<Receiver<Vec<IndexEvent>>>>,
    app: Weak<AppState>,
    ready: Mutex<Option<Arc<Index>>>,
    ready_cv: Condvar,
    cancelled: AtomicBool,
    settle_hook: Mutex<Option<SettleHook>>,
    /// Operations hold it shared; moving a repository's folder holds it alone, so no
    /// socket or UI write lands on the old path while the folder moves.
    writes: RwLock<()>,
}

/// See [`yantt_ops::OpsCtx::with_settle_hook`].
pub type SettleHook = Arc<dyn Fn(&Path) + Send + Sync>;

impl IndexHost {
    /// Creates the host for `root` (canonical); the build starts with [`Self::begin`].
    /// Hints sent before that are queued.
    pub fn new(app: &AppState, root: PathBuf) -> Arc<Self> {
        let (tx, rx) = channel();
        Arc::new(Self {
            root,
            tx,
            rx: Mutex::new(Some(rx)),
            app: app.self_ref.clone(),
            ready: Mutex::new(None),
            ready_cv: Condvar::new(),
            cancelled: AtomicBool::new(false),
            settle_hook: Mutex::new(None),
            writes: RwLock::new(()),
        })
    }

    /// Starts the background build (once; later calls and calls after a cancel do
    /// nothing).
    pub fn begin(self: &Arc<Self>) {
        let Some(rx) = lock(&self.rx).take() else {
            return;
        };
        if self.cancelled.load(Ordering::Relaxed) {
            return;
        }
        let (h, weak) = (Arc::clone(self), self.app.clone());
        drop(
            std::thread::Builder::new()
                .name("yantt-indexer".into())
                .spawn(move || run(&h, &rx, &weak)),
        );
    }

    /// Starts the build for `root` at once.
    pub fn start(app: &AppState, root: PathBuf) -> Arc<Self> {
        let host = Self::new(app, root);
        host.begin();
        host
    }

    /// Root folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The index, `None` while the first build runs.
    pub fn index(&self) -> Option<Arc<Index>> {
        lock(&self.ready).clone()
    }

    /// Waits up to `timeout` for the first build; `None` on timeout or shutdown.
    pub fn wait_index(&self, timeout: Duration) -> Option<Arc<Index>> {
        let deadline = Instant::now() + timeout;
        let mut g = lock(&self.ready);
        loop {
            if let Some(i) = g.as_ref() {
                return Some(Arc::clone(i));
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            if self.cancelled.load(Ordering::Relaxed) {
                return None;
            }
            g = self
                .ready_cv
                .wait_timeout(g, left.min(Duration::from_millis(100)))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    /// Queues a batch of hints for the indexer thread.
    pub fn send(&self, events: Vec<IndexEvent>) {
        let _ = self.tx.send(events);
    }

    /// Runs one operation on this vault with local time. Same code path as the CLI.
    /// The operation uses its own [`Vault`] value (no open documents): writes are
    /// compare-and-swap on the file, so the watcher reports them as external changes.
    pub fn run_op(&self, index: &Index, req: Request) -> Result<Response, OpsError> {
        let _writes = self.writes.read().unwrap_or_else(PoisonError::into_inner);
        let vault = Vault::new(self.root.clone(), RealFs);
        let hook = lock(&self.settle_hook).clone();
        let mut ctx = OpsCtx::new(&vault, index).with_clock(now_local);
        if let Some(h) = hook.as_deref() {
            ctx = ctx.with_settle_hook(h);
        }
        handle(&ctx, req)
    }

    /// Holds back every operation until the guard is dropped (see `writes`).
    pub(crate) fn pause_ops(&self) -> RwLockWriteGuard<'_, ()> {
        self.writes.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Installs a hook called before each displaced file is settled (tests).
    pub fn set_settle_hook(&self, hook: Option<SettleHook>) {
        *lock(&self.settle_hook) = hook;
    }

    fn set_ready(&self, i: Arc<Index>) {
        *lock(&self.ready) = Some(i);
        self.ready_cv.notify_all();
    }

    /// Stops the indexer thread and wakes waiters.
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.ready_cv.notify_all();
        // Wake the thread (it holds an `Arc` of this host, so `Drop` cannot do it).
        let _ = self.tx.send(Vec::new());
    }
}

impl Drop for IndexHost {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn run(host: &Arc<IndexHost>, rx: &Receiver<Vec<IndexEvent>>, app: &Weak<AppState>) {
    let index = Arc::new(Index::build(host.root.clone(), Arc::new(RealFs)));
    host.set_ready(Arc::clone(&index));
    let emit = |index: &Index| {
        if host.cancelled.load(Ordering::Relaxed) {
            return;
        }
        if let Some(app) = app.upgrade() {
            (app.emitter())(CoreEvent::IndexChanged {
                generation: index.generation(),
            });
        }
    };
    emit(&index);
    let mut last = Instant::now();
    let mut pending = false;
    loop {
        let wait = if pending {
            CHANGED_DEBOUNCE.saturating_sub(last.elapsed())
        } else {
            Duration::from_secs(3600)
        };
        match rx.recv_timeout(wait) {
            Ok(mut batch) => {
                while let Ok(more) = rx.try_recv() {
                    batch.extend(more);
                }
                if host.cancelled.load(Ordering::Relaxed) {
                    return;
                }
                pending |= index.apply(batch);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if pending && last.elapsed() >= CHANGED_DEBOUNCE {
            emit(&index);
            last = Instant::now();
            pending = false;
        }
    }
}

/// Converts raw watcher events to index hints. Paths outside `root` and internal
/// files are dropped.
pub(crate) fn to_index_events(root: &Path, events: &[WatchEvent]) -> Vec<IndexEvent> {
    let mut out = Vec::new();
    for ev in events {
        match ev {
            WatchEvent::Changed(p) => out.extend(rel(root, p).map(IndexEvent::Changed)),
            WatchEvent::Removed(p) => out.extend(rel(root, p).map(IndexEvent::Removed)),
            WatchEvent::Renamed { from, to } => match (rel(root, from), rel(root, to)) {
                (Some(f), Some(t)) => out.push(if to.is_dir() {
                    IndexEvent::DirRenamed { from: f, to: t }
                } else {
                    IndexEvent::Renamed { from: f, to: t }
                }),
                (None, Some(t)) => out.push(IndexEvent::Changed(t)),
                (Some(f), None) => out.push(IndexEvent::Removed(f)),
                (None, None) => {}
            },
            WatchEvent::Rescan => out.push(IndexEvent::Rescan),
        }
    }
    out
}

/// Feeds the raw watcher batch to the indexer. Runs before the per-document
/// filtering of the watcher, so notes that are not open reach the index too.
pub(crate) fn tee(app: &AppState, root: &Path, events: &[WatchEvent]) {
    let Some(host) = app.index_host().filter(|h| h.root == root) else {
        return;
    };
    let batch = to_index_events(root, events);
    if !batch.is_empty() {
        host.send(batch);
    }
}

/// Replaces index and socket by those of `root`. Must not be called with
/// `app.inner` held. Call before the watcher is restarted so no event is missed
/// (hints that arrive during the build are queued and applied after it).
pub(crate) fn switch(app: &AppState, root: &Path) {
    shutdown(app);
    let host = IndexHost::new(app, root.to_path_buf());
    *lock(&app.index) = Some(Arc::clone(&host));
    let Some(rt) = app.runtime_dir() else {
        eprintln!("yantt: XDG_RUNTIME_DIR is not set: no agent socket");
        host.begin();
        return;
    };
    let build = Arc::clone(&host);
    let backend = Arc::new(crate::socket::AppBackend {
        host,
        app: app.self_ref.clone(),
    });
    let emit_app = app.self_ref.clone();
    let cfg = crate::socket::Config::new(rt, root.to_path_buf(), env!("CARGO_PKG_VERSION"));
    let server = crate::socket::spawn(
        cfg,
        backend,
        Box::new(move |e| {
            eprintln!("yantt: no agent socket: {e}");
            if let Some(app) = emit_app.upgrade() {
                (app.emitter())(CoreEvent::Toast {
                    message: format!("Agent socket unavailable ({e}); running without it"),
                });
            }
        }),
        Box::new(move || build.begin()),
    );
    *lock(&app.socket) = Some(server);
}

/// Stops the socket server (unlinks the socket, releases the lock) and drops the
/// index. Call when the app exits and before another vault is opened.
pub fn shutdown(app: &AppState) {
    let socket = lock(&app.socket).take();
    drop(socket);
    let index = lock(&app.index).take();
    if let Some(h) = &index {
        h.cancel();
    }
    drop(index);
}
