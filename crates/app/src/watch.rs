//! File watcher: turns debounced filesystem events into `DocChanged`, `DocMissing`
//! and `DocMoved` events for open documents.
//!
//! The handler ([`handle`]) is a plain function over simplified [`WatchEvent`]s so
//! it can be tested without `notify`. It runs on the debouncer thread and never
//! holds the state lock while it reads files: it snapshots generation counters
//! under the lock, settles the file outside, and applies the result under the lock
//! only if no generation changed meanwhile (else it retries).

use crate::state::{AppState, lock};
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
use yantt_vault::settle::{RealSleeper, Settled, Sleeper, settle};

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

/// `Changed` hints for the notes behind displaced files in `events`.
///
/// A compare-and-swap write (`Vault::write_path`, `Vault::save`) swaps a temp file
/// with the note by `RENAME_EXCHANGE` and later removes the displaced old content.
/// The debouncer collapses the temp file's short life and the exchange into nothing
/// (observed: only the removal of `.yantt-displaced-<note>-<hash>` is reported), so
/// that removal is the only sign of the write. It points at the note that changed.
fn displaced_hints(events: &[WatchEvent]) -> Vec<WatchEvent> {
    let mut out = Vec::new();
    let mut add = |p: &Path| {
        if let (Some(name), Some(dir)) = (crate::displaced::original_name(p), p.parent()) {
            out.push(WatchEvent::Changed(dir.join(name)));
        }
    };
    for ev in events {
        match ev {
            WatchEvent::Changed(p) | WatchEvent::Removed(p) => add(p),
            WatchEvent::Renamed { from, to } => {
                add(from);
                add(to);
            }
            WatchEvent::Rescan => {}
        }
    }
    out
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
    let sleeper: Arc<dyn Sleeper> = Arc::new(RealSleeper);
    let mut debouncer = new_debouncer(DEBOUNCE, None, move |res: DebounceEventResult| {
        let Some(app) = weak.upgrade() else { return };
        match res {
            Ok(events) => {
                let mut batch: Vec<WatchEvent> =
                    events.iter().flat_map(|e| convert(&e.event)).collect();
                let hints = displaced_hints(&batch);
                batch.extend(hints);
                handle(&app, &sleeper, &batch);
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
/// slot lock is released. Must not be called while `app.inner` is held, and not
/// from the debouncer callback thread either: dropping the old watcher joins that
/// thread, which would then wait for itself.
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
    let old = std::mem::replace(&mut *lock(&app.watcher), new);
    drop(old);
}

fn ignored(rel: &VaultPath) -> bool {
    rel.as_str().split('/').any(|c| {
        c == ".git" || c == ".yantt" || c.starts_with(TMP_PREFIX) || c.starts_with(DISPLACED_PREFIX)
    })
}

/// Vault-relative path of `abs`, unless it is outside `root` or internal.
pub(crate) fn rel(root: &Path, abs: &Path) -> Option<VaultPath> {
    VaultPath::from_abs(root, abs).ok().filter(|p| !ignored(p))
}

fn text_of(bytes: &[u8]) -> Option<String> {
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes);
    String::from_utf8(body.to_vec()).ok()
}

/// Emits `DirChanged` once per directory whose listing may have changed in this
/// batch: the parent of every created, removed, renamed or modified path that
/// is not internal (`None` is the vault root). A rescan reports the root.
fn emit_dir_changes(app: &AppState, root: &Path, events: &[WatchEvent], rescan: bool) {
    let mut dirs: BTreeSet<Option<VaultPath>> = BTreeSet::new();
    let mut add = |p: &Path| {
        if let Some(v) = rel(root, p) {
            dirs.insert(v.parent());
        }
    };
    for ev in events {
        match ev {
            WatchEvent::Changed(p) | WatchEvent::Removed(p) => add(p),
            WatchEvent::Renamed { from, to } => {
                add(from);
                add(to);
            }
            WatchEvent::Rescan => {}
        }
    }
    if rescan {
        dirs.insert(None);
    }
    let emit = app.emitter();
    for dir in dirs {
        emit(CoreEvent::DirChanged { dir });
    }
}

/// Handles one batch of events. Safe to call from any thread without locks held.
pub fn handle(app: &AppState, sleeper: &Arc<dyn Sleeper>, events: &[WatchEvent]) {
    let Some(root) = lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
    else {
        return;
    };
    // The index sees the raw batch before any per-document filtering.
    crate::indexer::tee(app, &root, events);
    crate::git::notify_batch(app);
    // Changes under a repository that git is working on wait for its release.
    let events = &crate::git::defer_events(app, &root, events)[..];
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
    emit_dir_changes(app, &root, events, rescan);

    // A renamed directory moves every open note below it (the event names only the
    // directory): expand it to the notes' own renames.
    let dir_renames: Vec<(VaultPath, VaultPath)> = renames
        .iter()
        .filter(|(_, t)| t.to_path(&root).is_dir())
        .cloned()
        .collect();
    if !dir_renames.is_empty() {
        let open: BTreeSet<VaultPath> = lock(&app.inner)
            .vault
            .as_ref()
            .filter(|v| v.root() == root)
            .map(|v| v.open_paths().into_iter().collect())
            .unwrap_or_default();
        for (f, t) in &dir_renames {
            let prefix = format!("{}/", f.as_str());
            for p in &open {
                let Some(rest) = p.as_str().strip_prefix(&prefix) else {
                    continue;
                };
                let Ok(to) = VaultPath::from_rel(&format!("{}/{rest}", t.as_str())) else {
                    continue;
                };
                if to.to_path(&root).is_file() {
                    renames.push((p.clone(), to));
                }
            }
        }
    }

    // Renames: follow the note, then look at the new path (content may differ).
    if !renames.is_empty() {
        let mut out = Vec::new();
        let mut rekeyed = Vec::new();
        {
            let mut g = lock(&app.inner);
            if let Some(v) = g.vault.as_mut().filter(|v| v.root() == root) {
                for (f, t) in &renames {
                    for id in v.docs_at(f) {
                        v.retarget(id, t.clone());
                        rekeyed.push((f.clone(), t.clone()));
                        out.push(CoreEvent::DocMoved {
                            id,
                            path: t.clone(),
                        });
                    }
                }
            }
        }
        for (f, t) in rekeyed {
            rekey_files(app, &root, &f, &t);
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
    if rescan && let Some(v) = lock(&app.inner).vault.as_ref().filter(|v| v.root() == root) {
        check.extend(v.open_paths());
    }
    if !created.is_empty() {
        // The debouncer reports a note that was created and renamed within one
        // window as a plain create of the new name: no event mentions the old one.
        // Look at open notes whose file vanished.
        let open = lock(&app.inner)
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
        process(app, sleeper, &root, p, &created);
    }
}

/// Hashes the file of every open document (outside the state lock) and feeds a
/// `Changed` event through [`handle`] for each one that differs from what the core
/// last wrote or observed, or whose presence changed. The normal handler then applies
/// its echo rules and emits `DocChanged` / `DocMissing`. Catches writers whose
/// atomic swap the debounced watcher does not report.
pub fn check_open_docs(app: &AppState) {
    let (root, docs) = {
        let g = lock(&app.inner);
        let Some(v) = g.vault.as_ref() else { return };
        let docs: Vec<(VaultPath, ContentHash, bool)> = v
            .open_paths()
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .flat_map(|p| {
                v.docs_at(&p)
                    .into_iter()
                    .filter_map(|id| v.doc(id))
                    .map(|d| {
                        (
                            p.clone(),
                            d.disk(),
                            matches!(d.state, DiskState::Missing { .. }),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        (v.root().to_path_buf(), docs)
    };
    let mut events = BTreeSet::new();
    for (p, disk, missing) in docs {
        let differs = match std::fs::read(p.to_path(&root)) {
            Ok(bytes) => missing || ContentHash::of(&bytes) != disk,
            Err(_) => !missing,
        };
        if differs {
            events.insert(p);
        }
    }
    if events.is_empty() {
        return;
    }
    let events: Vec<WatchEvent> = events
        .into_iter()
        .map(|p| WatchEvent::Changed(p.to_path(&root)))
        .collect();
    let sleeper: Arc<dyn Sleeper> = Arc::new(RealSleeper);
    handle(app, &sleeper, &events);
}

struct DocSnap {
    id: DocId,
    generation: u64,
    disk: ContentHash,
    missing: bool,
    /// The event path is the real file behind this symlinked note, not its path.
    linked: bool,
}

/// Moves the journal file and seen snapshot of a renamed note.
fn rekey_files(app: &AppState, root: &Path, from: &VaultPath, to: &VaultPath) {
    let _io = lock(&app.journal_io);
    crate::journal::rekey(&app.journal_dir(), root, from, to);
    crate::journal::rekey_seen(&crate::journal::seen_dir(&app.state_file), root, from, to);
}

fn snapshot(app: &AppState, root: &Path, p: &VaultPath) -> Vec<DocSnap> {
    let g = lock(&app.inner);
    let Some(v) = g.vault.as_ref().filter(|v| v.root() == root) else {
        return Vec::new();
    };
    v.docs_touching(p)
        .into_iter()
        .filter_map(|id| {
            let d = v.doc(id)?;
            Some(DocSnap {
                id,
                generation: d.generation,
                disk: d.disk(),
                missing: matches!(d.state, DiskState::Missing { .. }),
                linked: d.path != *p,
            })
        })
        .collect()
}

/// Where a vanished note `p` may have gone: the files created in the batch, and for
/// a created directory (a renamed folder is reported as a create of its new name)
/// the files below it that have the note's file name.
fn candidates_for(root: &Path, p: &VaultPath, created: &[VaultPath]) -> Vec<VaultPath> {
    const MAX_SCAN: usize = 2000;
    let name = p.as_str().rsplit('/').next().unwrap_or_default();
    let mut out = Vec::new();
    let mut seen = 0usize;
    for c in created {
        if !c.to_path(root).is_dir() {
            out.push(c.clone());
            continue;
        }
        let mut stack = vec![c.clone()];
        while let Some(d) = stack.pop() {
            let Ok(list) = std::fs::read_dir(d.to_path(root)) else {
                continue;
            };
            for e in list.flatten() {
                seen += 1;
                if seen > MAX_SCAN {
                    return out;
                }
                let n = e.file_name().to_string_lossy().into_owned();
                let Ok(v) = VaultPath::from_rel(&format!("{}/{n}", d.as_str())) else {
                    continue;
                };
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    if !n.starts_with('.') {
                        stack.push(v);
                    }
                } else if n == name {
                    out.push(v);
                }
            }
        }
    }
    out
}

/// Looks at the file at `p` and reports what happened to the documents open there.
fn process(
    app: &AppState,
    sleeper: &Arc<dyn Sleeper>,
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
        let settle_at = |file: &Path| settle(&RealFs, file, sleeper.as_ref(), base_nonempty);
        let mut settled = settle_at(&abs);
        if settled == Settled::Gone {
            // Rename-over appears as remove + create: do not act on a lone remove.
            sleeper.sleep(GONE_WAIT);
            settled = settle_at(&abs);
        }
        if settled == Settled::Unsettled {
            schedule_recheck(app, sleeper, p.clone());
            return;
        }
        // A note that is still gone may have been moved: look for a new file with
        // the same content among the files created in this batch.
        let mut moved: BTreeMap<DocId, VaultPath> = BTreeMap::new();
        if settled == Settled::Gone {
            let candidates = candidates_for(root, p, created);
            for (tried, c) in candidates.iter().filter(|c| *c != p).enumerate() {
                if tried >= MAX_CANDIDATES || moved.len() == snap.len() {
                    break;
                }
                if let Settled::Stable { hash, .. } = settle_at(&c.to_path(root)) {
                    // (a symlinked note keeps its path: only its target went away)
                    for d in snap
                        .iter()
                        .filter(|d| !d.missing && !d.linked && d.disk == hash)
                    {
                        moved.entry(d.id).or_insert_with(|| c.clone());
                    }
                }
            }
        }
        let mut out = Vec::new();
        let mut rekeyed = Vec::new();
        {
            let mut g = lock(&app.inner);
            let Some(v) = g.vault.as_mut().filter(|v| v.root() == root) else {
                return;
            };
            if snap
                .iter()
                .any(|d| v.doc(d.id).map(|x| x.generation) != Some(d.generation))
            {
                continue; // something happened to a document meanwhile: look again
            }
            let mut origin = None;
            for d in &snap {
                match &settled {
                    Settled::Stable { bytes, hash } => {
                        if d.missing || *hash != d.disk {
                            v.observe(d.id, Some(*hash));
                            let origin = origin
                                .get_or_insert_with(|| crate::origin::take(app, p, *hash))
                                .clone();
                            crate::origin::remember(app, p, *hash, &origin);
                            out.push(CoreEvent::DocChanged {
                                id: d.id,
                                hash: *hash,
                                text: text_of(bytes),
                                origin,
                            });
                        }
                    }
                    Settled::Gone => {
                        if let Some(to) = moved.get(&d.id) {
                            if let Some(old) = v.doc(d.id) {
                                rekeyed.push((old.path, to.clone()));
                            }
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
        for (f, t) in rekeyed {
            rekey_files(app, root, &f, &t);
        }
        let emit = app.emitter();
        for e in out {
            emit(e);
        }
        return;
    }
    schedule_recheck(app, sleeper, p.clone());
}

/// Looks at `p` again after [`RECHECK`] (one shot; it re-schedules itself if the
/// file is still changing). At most one re-check is pending per path: further
/// requests while one waits are dropped, since it will look at the file anyway.
fn schedule_recheck(app: &AppState, sleeper: &Arc<dyn Sleeper>, p: VaultPath) {
    let Some(me) = app.self_ref.upgrade() else {
        return;
    };
    let root = lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf());
    let Some(root) = root else { return };
    if !lock(&app.rechecks).insert(p.clone()) {
        return;
    }
    let sleeper = Arc::clone(sleeper);
    std::thread::spawn(move || {
        sleeper.sleep(RECHECK);
        // Free the slot before looking, so that the look may schedule the next one.
        lock(&me.rechecks).remove(&p);
        handle(&me, &sleeper, &[WatchEvent::Changed(p.to_path(&root))]);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::dispatch;
    use std::sync::Mutex;
    use yantt_core_types::{Cmd, Reply};

    fn vp(s: &str) -> VaultPath {
        VaultPath::from_rel(s).unwrap()
    }

    /// Sleeper that never sleeps.
    struct NoSleep;
    impl Sleeper for NoSleep {
        fn sleep(&self, _: Duration) {}
    }

    /// Sleeper that rewrites `file` on every sleep (a writer that never stops), for
    /// the first `n` sleeps.
    struct Churn {
        file: PathBuf,
        left: Mutex<u32>,
    }
    impl Sleeper for Churn {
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
        let app = AppState::isolated(dir.path().join("state/state.json"));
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
        /// Everything emitted so far.
        fn all(&self) -> Vec<CoreEvent> {
            std::mem::take(&mut *self.log.lock().unwrap())
        }
        /// Emitted document events (directory events are checked separately).
        fn events(&self) -> Vec<CoreEvent> {
            self.all()
                .into_iter()
                .filter(|e| !matches!(e, CoreEvent::DirChanged { .. }))
                .collect()
        }
        fn run(&self, evs: &[WatchEvent]) {
            let sleeper: Arc<dyn Sleeper> = Arc::new(NoSleep);
            handle(&self.app, &sleeper, evs);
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
            matches!(&evs[0], CoreEvent::DocChanged { id: i, hash, text, origin }
            if *i == id && *hash == ContentHash::of(b"two\n") && text.as_deref() == Some("two\n")
                && origin.kind == yantt_core_types::OriginKind::External
                && origin.client.is_none() && origin.op.is_none())
        );
        // The same bytes again are now an echo.
        f.run(&[WatchEvent::Changed(p)]);
        assert!(f.events().is_empty());
    }

    #[test]
    fn rename_rekeys_the_journal_file() {
        let f = fx();
        let id = f.open("a.md", "one\n");
        crate::dispatch::dispatch(
            &f.app,
            Cmd::Journal {
                id,
                base: ContentHash::of(b"one\n"),
                text: "typed".into(),
                version: 1,
            },
        )
        .unwrap();
        crate::journal::write_seen_if_synced(
            &crate::journal::seen_dir(&f.app.state_file),
            &f.root,
            &vp("a.md"),
            ContentHash::of(b"one\n"),
        )
        .unwrap();
        std::fs::rename(f.root.join("a.md"), f.root.join("b.md")).unwrap();
        f.run(&[WatchEvent::Renamed {
            from: f.root.join("a.md"),
            to: f.root.join("b.md"),
        }]);
        let seen = crate::journal::seen_dir(&f.app.state_file);
        assert!(crate::journal::read_seen(&seen, &f.root, &vp("b.md")).is_some());
        assert!(crate::journal::read_seen(&seen, &f.root, &vp("a.md")).is_none());
        let dir = f.app.journal_dir();
        assert!(crate::journal::read(&dir, &f.root, &vp("a.md")).is_none());
        let s = crate::journal::read(&dir, &f.root, &vp("b.md")).unwrap();
        assert_eq!((s.text.as_str(), s.path.as_str()), ("typed", "b.md"));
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
    fn directory_rename_moves_the_documents_below_it() {
        let f = fx();
        std::fs::create_dir_all(f.root.join("old/sub")).unwrap();
        std::fs::write(f.root.join("old/sub/n.md"), "x\n").unwrap();
        let id = f.open("old/sub/n.md", "x\n");
        let other = f.open("keep.md", "k\n");
        f.events();
        std::fs::rename(f.root.join("old"), f.root.join("new")).unwrap();
        f.run(&[WatchEvent::Renamed {
            from: f.root.join("old"),
            to: f.root.join("new"),
        }]);
        let evs = f.events();
        assert!(
            matches!(&evs[..], [CoreEvent::DocMoved { id: i, path }]
                if *i == id && path.as_str() == "new/sub/n.md"),
            "{evs:?} {other:?}"
        );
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

    fn dirs_of(evs: Vec<CoreEvent>) -> Vec<Option<String>> {
        evs.into_iter()
            .filter_map(|e| match e {
                CoreEvent::DirChanged { dir } => Some(dir.map(|d| d.as_str().to_owned())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn dir_changed_reports_each_parent_once_and_skips_internal_paths() {
        let f = fx();
        std::fs::create_dir_all(f.root.join("a/b")).unwrap();
        f.events();
        let tmp = format!("{TMP_PREFIX}x");
        f.run(&[
            WatchEvent::Changed(f.root.join("n.md")),
            WatchEvent::Changed(f.root.join("m.md")),
            WatchEvent::Removed(f.root.join("a/x.md")),
            WatchEvent::Renamed {
                from: f.root.join("a/b/y.md"),
                to: f.root.join("a/z.md"),
            },
            WatchEvent::Changed(f.root.join(&tmp)),
            WatchEvent::Changed(f.root.join(".git/index")),
            // A repository being cloned into staging is invisible.
            WatchEvent::Changed(f.root.join(".yantt/staging/repo-1/repo/a.md")),
            WatchEvent::Changed(PathBuf::from("/elsewhere/a.md")),
        ]);
        assert_eq!(
            dirs_of(f.all()),
            vec![None, Some("a".to_owned()), Some("a/b".to_owned())]
        );
        f.run(&[WatchEvent::Changed(f.root.join(&tmp))]);
        assert!(dirs_of(f.all()).is_empty());
        f.run(&[WatchEvent::Rescan]);
        assert_eq!(dirs_of(f.all()), vec![None]);
    }

    #[test]
    fn removal_of_a_displaced_file_hints_at_its_note() {
        let root = Path::new("/v");
        let h = displaced_hints(&[
            WatchEvent::Removed(root.join("d/.yantt-displaced-a.md-0123456789ab")),
            WatchEvent::Changed(root.join("b.md")),
        ]);
        assert_eq!(h, vec![WatchEvent::Changed(root.join("d/a.md"))]);
    }

    #[test]
    fn internal_files_and_foreign_paths_are_ignored() {
        let f = fx();
        f.open("a.md", "one\n");
        f.events();
        let tmp = format!("{TMP_PREFIX}x");
        std::fs::write(f.root.join(&tmp), "t").unwrap();
        f.run(&[
            WatchEvent::Changed(f.root.join(&tmp)),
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
        let sleeper: Arc<dyn Sleeper> = Arc::new(Churn {
            file: p.clone(),
            left: Mutex::new(1000),
        });
        handle(&f.app, &sleeper, &[WatchEvent::Changed(p)]);
        assert!(f.events().is_empty());
    }

    /// Sleeper whose `RECHECK` sleeps block until released and are counted.
    struct Gate {
        rechecks: std::sync::atomic::AtomicUsize,
        open: std::sync::atomic::AtomicBool,
    }
    impl Sleeper for Gate {
        fn sleep(&self, d: Duration) {
            use std::sync::atomic::Ordering::SeqCst;
            if d == RECHECK {
                self.rechecks.fetch_add(1, SeqCst);
                while !self.open.load(SeqCst) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    #[test]
    fn at_most_one_recheck_is_pending_per_path() {
        use std::sync::atomic::Ordering::SeqCst;
        let f = fx();
        f.open("a.md", "one\n");
        f.open("b.md", "one\n");
        let gate = Arc::new(Gate {
            rechecks: 0.into(),
            open: false.into(),
        });
        let sleeper: Arc<dyn Sleeper> = gate.clone();
        let (a, b) = (vp("a.md"), vp("b.md"));
        for _ in 0..100 {
            schedule_recheck(&f.app, &sleeper, a.clone());
        }
        schedule_recheck(&f.app, &sleeper, b.clone());
        assert_eq!(lock(&f.app.rechecks).len(), 2);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while gate.rechecks.load(SeqCst) < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(gate.rechecks.load(SeqCst), 2, "one thread per path");
        gate.open.store(true, SeqCst);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !lock(&f.app.rechecks).is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(lock(&f.app.rechecks).is_empty(), "slots are freed");
    }

    #[test]
    fn continuously_written_file_keeps_one_recheck_thread() {
        use std::sync::atomic::Ordering::SeqCst;
        let f = fx();
        f.open("a.md", "one\n");
        let p = f.root.join("a.md");
        // Writes on every settle step: never settles; the re-check itself blocks.
        struct Busy(PathBuf, Gate, Mutex<u32>);
        impl Sleeper for Busy {
            fn sleep(&self, d: Duration) {
                if d == RECHECK {
                    self.1.sleep(d);
                } else {
                    let mut n = self.2.lock().unwrap();
                    *n += 1;
                    std::fs::write(&self.0, format!("churn {n}\n")).unwrap();
                }
            }
        }
        let busy = Arc::new(Busy(
            p.clone(),
            Gate {
                rechecks: 0.into(),
                open: false.into(),
            },
            Mutex::new(0),
        ));
        let sleeper: Arc<dyn Sleeper> = busy.clone();
        for _ in 0..20 {
            handle(&f.app, &sleeper, &[WatchEvent::Changed(p.clone())]);
        }
        assert_eq!(lock(&f.app.rechecks).len(), 1);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while busy.1.rechecks.load(SeqCst) < 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(busy.1.rechecks.load(SeqCst), 1);
        // The gate stays closed: opening it would let the re-check chain run forever.
        assert!(
            f.events()
                .iter()
                .all(|e| matches!(e, CoreEvent::IndexChanged { .. })),
            "unsettled content is never reported"
        );
    }

    #[test]
    fn symlinked_note_follows_its_target() {
        let f = fx();
        std::fs::create_dir(f.root.join("real")).unwrap();
        std::fs::write(f.root.join("real/x.md"), "one\n").unwrap();
        std::os::unix::fs::symlink("real/x.md", f.root.join("link.md")).unwrap();
        let Reply::Opened { id, hash, .. } = dispatch(
            &f.app,
            Cmd::Open {
                path: vp("link.md"),
            },
        )
        .unwrap() else {
            panic!()
        };
        f.events();
        let real = f.root.join("real/x.md");
        // An external edit of the real file reaches the note that links to it.
        std::fs::write(&real, "two\n").unwrap();
        f.run(&[WatchEvent::Changed(real.clone())]);
        let evs = f.events();
        assert!(
            matches!(&evs[..], [CoreEvent::DocChanged { id: i, text, .. }]
                if *i == id && text.as_deref() == Some("two\n")),
            "{evs:?}"
        );
        // Our own save writes the real file: the event it causes is an echo.
        let base = ContentHash::of(b"two\n");
        let _ = hash;
        let r = dispatch(
            &f.app,
            Cmd::Save {
                id,
                version: 1,
                base,
                force: false,
                text: "mine\n".to_owned(),
            },
        )
        .unwrap();
        assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
        f.run(&[WatchEvent::Changed(real)]);
        assert!(f.events().is_empty());
    }
}
