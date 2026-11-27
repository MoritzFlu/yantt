//! The index of the open vault.
//!
//! [`IndexHost`] builds the index on a background thread when a vault is opened
//! and then applies the batches the watcher tees to it ([`tee`]). Until the first
//! build is done [`IndexHost::index`] is `None`; the UI commands answer with empty
//! results and `indexing: true` (reads) or a `busy` error (capture, templates).
//! The socket server waits for the index instead.

use crate::state::{AppState, lock};
use crate::watch::{WatchEvent, rel};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, Weak};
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
    ready: Mutex<Option<Arc<Index>>>,
    ready_cv: Condvar,
    cancelled: AtomicBool,
}

impl IndexHost {
    /// Starts the background build for `root` (canonical).
    pub fn start(app: &AppState, root: PathBuf) -> Arc<Self> {
        let (tx, rx) = channel();
        let host = Arc::new(Self {
            root,
            tx,
            ready: Mutex::new(None),
            ready_cv: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });
        let h = Arc::clone(&host);
        let weak = app.self_ref.clone();
        drop(
            std::thread::Builder::new()
                .name("yantt-indexer".into())
                .spawn(move || run(&h, &rx, &weak)),
        );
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
        let vault = Vault::new(self.root.clone(), RealFs);
        handle(&OpsCtx::new(&vault, index).with_clock(now_local), req)
    }

    fn set_ready(&self, i: Arc<Index>) {
        *lock(&self.ready) = Some(i);
        self.ready_cv.notify_all();
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.ready_cv.notify_all();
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
    let host = IndexHost::start(app, root.to_path_buf());
    *lock(&app.index) = Some(Arc::clone(&host));
    let Some(rt) = app.runtime_dir() else {
        eprintln!("yantt: XDG_RUNTIME_DIR is not set: no agent socket");
        return;
    };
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
    );
    *lock(&app.socket) = Some(server);
}

/// Stops the socket server (unlinks the socket, releases the lock) and drops the
/// index. Call when the app exits and before another vault is opened.
pub fn shutdown(app: &AppState) {
    let socket = lock(&app.socket).take();
    drop(socket);
    let index = lock(&app.index).take();
    drop(index);
}
