//! File watcher: turns debounced filesystem events into `DocChanged`, `DocMissing`
//! and `DocMoved` events for open documents.
//!
//! The handler ([`handle`]) is a plain function over simplified [`WatchEvent`]s so
//! it can be tested without `notify`. It runs on the debouncer thread and never
//! holds the state lock while it reads files: it snapshots generation counters
//! under the lock, settles the file outside, and applies the result under the lock
//! only if no generation changed meanwhile (else it retries).

use crate::state::AppState;
use notify_debouncer_full::notify::event::{ModifyKind, RenameMode};
use notify_debouncer_full::notify::{EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;
use yantt_core_types::{ContentHash, CoreEvent, DocId, VaultPath};
use yantt_vault::DiskState;
use yantt_vault::fs::{DISPLACED_PREFIX, RealFs, TMP_PREFIX};
use yantt_vault::settle::{Clock, RealClock, Settled, settle};

/// Debounce timeout of the watcher.
const DEBOUNCE: Duration = Duration::from_millis(100);
/// How long a vanished file must stay gone before it counts as missing (rename-over
/// shows up as remove plus create).
const GONE_WAIT: Duration = Duration::from_millis(300);
/// Delay before a file that would not settle is looked at again.
const RECHECK: Duration = Duration::from_secs(2);
/// Attempts per path before giving up until the next event or re-check.
const MAX_TRIES: usize = 5;
/// Created files examined as possible rename targets of a vanished note.
const MAX_CANDIDATES: usize = 8;

/// A simplified filesystem event (absolute paths).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    /// A file was created or modified (or moved in).
    Changed(PathBuf),
    /// A file was removed (or moved out).
    Removed(PathBuf),
    /// A file was renamed within the watched tree.
    Renamed {
        /// Old path.
        from: PathBuf,
        /// New path.
        to: PathBuf,
    },
    /// Events were lost: re-check every open document.
    Rescan,
}

/// Guard that keeps the watcher running; dropping it stops the watcher.
pub struct Watcher {
    _debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
}

/// Converts one `notify` event to a [`WatchEvent`].
fn convert(ev: &notify_debouncer_full::notify::Event) -> Vec<WatchEvent> {
    if ev.need_rescan() {
        return vec![WatchEvent::Rescan];
    }
    let one = |f: fn(PathBuf) -> WatchEvent| ev.paths.iter().cloned().map(f).collect();
    match ev.kind {
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if ev.paths.len() == 2 => {
            vec![WatchEvent::Renamed {
                from: ev.paths[0].clone(),
                to: ev.paths[1].clone(),
            }]
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::From)) | EventKind::Remove(_) => {
            one(WatchEvent::Removed)
        }
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Any => one(WatchEvent::Changed),
        EventKind::Access(_) | EventKind::Other => Vec::new(),
    }
}

/// Starts watching `root` recursively. Events are handled on the debouncer thread.
///
/// The handler only holds a weak reference to `app`, so the watcher stored in the
/// state does not keep it alive.
pub fn start(
    app: Arc<AppState>,
    root: PathBuf,
) -> Result<Watcher, notify_debouncer_full::notify::Error> {
    let weak: Weak<AppState> = Arc::downgrade(&app);
    drop(app);
    let clock: Arc<dyn Clock> = Arc::new(RealClock);
    let mut debouncer = new_debouncer(DEBOUNCE, None, move |res: DebounceEventResult| {
        let Some(app) = weak.upgrade() else { return };
        match res {
            Ok(events) => {
                let batch: Vec<WatchEvent> =
                    events.iter().flat_map(|e| convert(&e.event)).collect();
                handle(&app, &clock, &batch);
            }
            Err(errors) => {
                for e in errors {
                    (app.emitter())(CoreEvent::Toast {
                        message: format!("File watcher error: {e}"),
                    });
                }
            }
        }
    })?;
    debouncer.watch(&root, RecursiveMode::Recursive)?;
    Ok(Watcher {
        _debouncer: debouncer,
    })
}

/// Replaces the watcher of `app` by one for `root`. Failures become a toast; the
/// app keeps working without live updates. The old watcher is dropped after the
/// slot lock is released. Must not be called while `app.inner` is held.
pub fn restart(app: &AppState, root: &Path) {
    let Some(me) = app.self_ref.upgrade() else {
        return;
    };
    let new = match start(me, root.to_path_buf()) {
        Ok(w) => Some(w),
        Err(e) => {
            (app.emitter())(CoreEvent::Toast {
                message: format!("Cannot watch {} for external changes: {e}", root.display()),
            });
            None
        }
    };
    let old = std::mem::replace(
        &mut *app
            .watcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        new,
    );
    drop(old);
}

fn ignored(rel: &VaultPath) -> bool {
    rel.as_str()
        .split('/')
        .any(|c| c == ".git" || c.starts_with(TMP_PREFIX) || c.starts_with(DISPLACED_PREFIX))
}

/// Vault-relative path of `abs`, unless it is outside `root` or internal.
fn rel(root: &Path, abs: &Path) -> Option<VaultPath> {
    VaultPath::from_abs(root, abs).ok().filter(|p| !ignored(p))
}

fn lock(app: &AppState) -> std::sync::MutexGuard<'_, crate::state::Inner> {
    app.inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn text_of(bytes: &[u8]) -> Option<String> {
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes);
    String::from_utf8(body.to_vec()).ok()
}

/// Handles one batch of events. Safe to call from any thread without locks held.
pub fn handle(app: &AppState, clock: &Arc<dyn Clock>, events: &[WatchEvent]) {
    let Some(root) = lock(app).vault.as_ref().map(|v| v.root().to_path_buf()) else {
        return;
    };
    let mut check: BTreeSet<VaultPath> = BTreeSet::new();
    let mut created: Vec<VaultPath> = Vec::new();
    let mut renames: Vec<(VaultPath, VaultPath)> = Vec::new();
    let mut rescan = false;
    for ev in events {
        match ev {
            WatchEvent::Changed(p) => {
                if let Some(v) = rel(&root, p) {
                    created.push(v.clone());
                    check.insert(v);
                }
            }
            WatchEvent::Removed(p) => {
                if let Some(v) = rel(&root, p) {
                    check.insert(v);
                }
            }
            WatchEvent::Renamed { from, to } => match (rel(&root, from), rel(&root, to)) {
                (Some(f), Some(t)) => renames.push((f, t)),
                (None, Some(t)) => {
                    created.push(t.clone());
                    check.insert(t);
                }
                (Some(f), None) => {
                    check.insert(f);
                }
                (None, None) => {}
            },
            WatchEvent::Rescan => rescan = true,
        }
    }

    // Renames: follow the note, then look at the new path (content may differ).
    if !renames.is_empty() {
        let mut out = Vec::new();
        {
            let mut g = lock(app);
            if let Some(v) = g.vault.as_mut().filter(|v| v.root() == root) {
                for (f, t) in &renames {
                    for id in v.docs_at(f) {
                        v.retarget(id, t.clone());
                        out.push(CoreEvent::DocMoved {
                            id,
                            path: t.clone(),
                        });
                    }
                }
            }
        }
        let emit = app.emitter();
        for e in out {
            emit(e);
        }
        for (_, t) in renames {
            created.push(t.clone());
            check.insert(t);
        }
    }
    if rescan && let Some(v) = lock(app).vault.as_ref().filter(|v| v.root() == root) {
        check.extend(v.open_paths());
    }
    if !created.is_empty() {
        // The debouncer reports a note that was created and renamed within one
        // window as a plain create of the new name: no event mentions the old one.
        // Look at open notes whose file vanished.
        let open = lock(app)
            .vault
            .as_ref()
            .filter(|v| v.root() == root)
            .map(|v| v.open_paths())
            .unwrap_or_default();
        for p in open {
            if !p.to_path(&root).exists() && snapshot(app, &root, &p).iter().any(|d| !d.missing) {
                check.insert(p);
            }
        }
    }
    for p in &check {
        process(app, clock, &root, p, &created);
    }
}

struct DocSnap {
    id: DocId,
    generation: u64,
    disk: ContentHash,
    missing: bool,
}

fn snapshot(app: &AppState, root: &Path, p: &VaultPath) -> Vec<DocSnap> {
    let g = lock(app);
    let Some(v) = g.vault.as_ref().filter(|v| v.root() == root) else {
        return Vec::new();
    };
    v.docs_at(p)
        .into_iter()
        .filter_map(|id| {
            Some(DocSnap {
                id,
                generation: v.generation(id)?,
                disk: v.disk(id)?,
                missing: matches!(v.state(id), Some(DiskState::Missing { .. })),
            })
        })
        .collect()
}

/// Looks at the file at `p` and reports what happened to the documents open there.
fn process(
    app: &AppState,
    clock: &Arc<dyn Clock>,
    root: &Path,
    p: &VaultPath,
    created: &[VaultPath],
) {
    let abs = p.to_path(root);
    let empty = ContentHash::of(b"");
    for _ in 0..MAX_TRIES {
        let snap = snapshot(app, root, p);
        if snap.is_empty() {
            return;
        }
        let base_nonempty = snap.iter().any(|d| d.disk != empty);
        let mut settled = settle(&RealFs, &abs, clock.as_ref(), base_nonempty);
        if settled == Settled::Gone {
            // Rename-over appears as remove + create: do not act on a lone remove.
            clock.sleep(GONE_WAIT);
            settled = settle(&RealFs, &abs, clock.as_ref(), base_nonempty);
        }
        if settled == Settled::Unsettled {
            schedule_recheck(app, clock, p.clone());
            return;
        }
        // A note that is still gone may have been moved: look for a new file with
        // the same content among the files created in this batch.
        let mut moved: BTreeMap<DocId, VaultPath> = BTreeMap::new();
        if settled == Settled::Gone {
            for (tried, c) in created.iter().filter(|c| *c != p).enumerate() {
                if tried >= MAX_CANDIDATES || moved.len() == snap.len() {
                    break;
                }
                if let Settled::Stable { hash, .. } =
                    settle(&RealFs, &c.to_path(root), clock.as_ref(), base_nonempty)
                {
                    for d in snap.iter().filter(|d| !d.missing && d.disk == hash) {
                        moved.entry(d.id).or_insert_with(|| c.clone());
                    }
                }
            }
        }
        let mut out = Vec::new();
        {
            let mut g = lock(app);
            let Some(v) = g.vault.as_mut().filter(|v| v.root() == root) else {
                return;
            };
            if snap
                .iter()
                .any(|d| v.generation(d.id) != Some(d.generation) || v.path(d.id) != Some(p))
            {
                continue; // something happened to a document meanwhile: look again
            }
            for d in &snap {
                match &settled {
                    Settled::Stable { bytes, hash } => {
                        if d.missing || *hash != d.disk {
                            v.observe(d.id, Some(*hash));
                            out.push(CoreEvent::DocChanged {
                                id: d.id,
                                hash: *hash,
                                text: text_of(bytes),
                            });
                        }
                    }
                    Settled::Gone => {
                        if let Some(to) = moved.get(&d.id) {
                            v.retarget(d.id, to.clone());
                            out.push(CoreEvent::DocMoved {
                                id: d.id,
                                path: to.clone(),
                            });
                        } else if !d.missing {
                            v.observe(d.id, None);
                            out.push(CoreEvent::DocMissing { id: d.id });
                        }
                    }
                    Settled::Unsettled => {}
                }
            }
        }
        let emit = app.emitter();
        for e in out {
            emit(e);
        }
        return;
    }
    schedule_recheck(app, clock, p.clone());
}

/// Looks at `p` again after [`RECHECK`] (one shot; it re-schedules itself if the
/// file is still changing).
fn schedule_recheck(app: &AppState, clock: &Arc<dyn Clock>, p: VaultPath) {
    let Some(me) = app.self_ref.upgrade() else {
        return;
    };
    let root = lock(app).vault.as_ref().map(|v| v.root().to_path_buf());
    let Some(root) = root else { return };
    let clock = Arc::clone(clock);
    std::thread::spawn(move || {
        clock.sleep(RECHECK);
        handle(&me, &clock, &[WatchEvent::Changed(p.to_path(&root))]);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use yantt_core_types::Cmd;

    /// Clock that never sleeps.
    struct NoSleep;
    impl Clock for NoSleep {
        fn sleep(&self, _: Duration) {}
    }

    /// Clock that rewrites `file` on every sleep (a writer that never stops), for
    /// the first `n` sleeps.
    struct Churn {
        file: PathBuf,
        left: Mutex<u32>,
    }
    impl Clock for Churn {
        fn sleep(&self, _: Duration) {
            let mut left = self.left.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                std::fs::write(&self.file, format!("churn {}\n", *left)).unwrap();
            }
        }
    }

    struct Fx {
        _dir: tempfile::TempDir,
        root: PathBuf,
        app: Arc<AppState>,
        log: Arc<Mutex<Vec<CoreEvent>>>,
    }

    fn fx() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let app = AppState::new(dir.path().join("state/state.json"));
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        app.set_emit(Arc::new(move |e| l.lock().unwrap().push(e)));
        let vault = dir.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        crate::dispatch::dispatch(
            &app,
            Cmd::OpenVault {
                path: vault.display().to_string(),
            },
        )
        .unwrap();
        // Unit tests drive the handler by hand.
        drop(app.watcher.lock().unwrap().take());
        let root = vault.canonicalize().unwrap();
        Fx {
            _dir: dir,
            root,
            app,
            log,
        }
    }

    impl Fx {
        fn open(&self, name: &str, text: &str) -> DocId {
            std::fs::write(self.root.join(name), text).unwrap();
            let r = crate::dispatch::dispatch(
                &self.app,
                Cmd::Open {
                    path: VaultPath::from_rel(name).unwrap(),
                },
            )
            .unwrap();
            let yantt_core_types::Reply::Opened { id, .. } = r else {
                panic!("not opened")
            };
            id
        }
        fn events(&self) -> Vec<CoreEvent> {
            std::mem::take(&mut *self.log.lock().unwrap())
        }
        fn run(&self, evs: &[WatchEvent]) {
            let clock: Arc<dyn Clock> = Arc::new(NoSleep);
            handle(&self.app, &clock, evs);
        }
    }

    #[test]
    fn changed_content_is_reported_and_echo_is_not() {
        let f = fx();
        let id = f.open("a.md", "one\n");
        f.events();
        let p = f.root.join("a.md");
        f.run(&[WatchEvent::Changed(p.clone())]);
        assert!(f.events().is_empty(), "unchanged bytes are an echo");
        std::fs::write(&p, "two\n").unwrap();
        f.run(&[WatchEvent::Changed(p.clone())]);
        let evs = f.events();
        assert_eq!(evs.len(), 1);
        assert!(
            matches!(&evs[0], CoreEvent::DocChanged { id: i, hash, text }
            if *i == id && *hash == ContentHash::of(b"two\n") && text.as_deref() == Some("two\n"))
        );
        // The same bytes again are now an echo.
        f.run(&[WatchEvent::Changed(p)]);
        assert!(f.events().is_empty());
    }

    #[test]
    fn rename_event_moves_the_document() {
        let f = fx();
        let id = f.open("a.md", "one\n");
        f.events();
        std::fs::rename(f.root.join("a.md"), f.root.join("b.md")).unwrap();
        f.run(&[WatchEvent::Renamed {
            from: f.root.join("a.md"),
            to: f.root.join("b.md"),
        }]);
        let evs = f.events();
        assert_eq!(evs.len(), 1);
        assert!(matches!(&evs[0], CoreEvent::DocMoved { id: i, path }
            if *i == id && path.as_str() == "b.md"));
    }

    #[test]
    fn remove_then_create_with_same_content_is_a_move_else_missing() {
        let f = fx();
        let id = f.open("a.md", "one\n");
        f.events();
        std::fs::rename(f.root.join("a.md"), f.root.join("b.md")).unwrap();
        f.run(&[
            WatchEvent::Removed(f.root.join("a.md")),
            WatchEvent::Changed(f.root.join("b.md")),
        ]);
        let evs = f.events();
        assert!(matches!(&evs[..], [CoreEvent::DocMoved { id: i, path }]
            if *i == id && path.as_str() == "b.md"));
        // Now b.md is deleted for good.
        std::fs::remove_file(f.root.join("b.md")).unwrap();
        f.run(&[WatchEvent::Removed(f.root.join("b.md"))]);
        assert!(matches!(&f.events()[..], [CoreEvent::DocMissing { id: i }] if *i == id));
        // A repeated remove does not repeat the event.
        f.run(&[WatchEvent::Removed(f.root.join("b.md"))]);
        assert!(f.events().is_empty());
        // Reappearing with the old content is still reported (leaves Missing).
        std::fs::write(f.root.join("b.md"), "one\n").unwrap();
        f.run(&[WatchEvent::Changed(f.root.join("b.md"))]);
        assert!(matches!(&f.events()[..], [CoreEvent::DocChanged { id: i, .. }] if *i == id));
    }

    #[test]
    fn internal_files_and_foreign_paths_are_ignored() {
        let f = fx();
        f.open("a.md", "one\n");
        f.events();
        std::fs::write(f.root.join(".yantt-tmp-x"), "t").unwrap();
        f.run(&[
            WatchEvent::Changed(f.root.join(".yantt-tmp-x")),
            WatchEvent::Removed(f.root.join(".yantt-displaced-a.md-0123456789ab")),
            WatchEvent::Changed(f.root.join(".git/index")),
            WatchEvent::Changed(PathBuf::from("/elsewhere/a.md")),
        ]);
        assert!(f.events().is_empty());
    }

    #[test]
    fn unsettled_file_is_never_reported() {
        let f = fx();
        f.open("a.md", "one\n");
        f.events();
        let p = f.root.join("a.md");
        let clock: Arc<dyn Clock> = Arc::new(Churn {
            file: p.clone(),
            left: Mutex::new(1000),
        });
        handle(&f.app, &clock, &[WatchEvent::Changed(p)]);
        assert!(f.events().is_empty());
    }
}
