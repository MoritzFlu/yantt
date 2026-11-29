//! Git integration: repository map, status cache, the per-repository operation
//! gate, the scheduler for backup commits and the commands of the UI and socket.
//!
//! Invariants (M4 plan): shared repositories are never committed or pushed
//! automatically (17); a pull never loses user text (18): dirty documents are
//! flushed first, saves that arrive during an operation are queued (the journal
//! holds their text) and replayed afterwards, a conflicting merge leaves markers
//! in the work tree and the local text in the journal; git never runs through a
//! shell nor prompts (19).
//!
//! Operation sequence ([`GitHost::with_gate`]): take the repository (try-lock, a
//! busy repository is refused) → ask the UI to flush dirty documents under it
//! (`flushRequest` / `flushDone`, 5 s) → run git with saves queued and watcher
//! events deferred → replay queued saves → mark conflicted documents → replay
//! deferred watcher events → re-check open documents (origin `git`) → refresh
//! the status.

use crate::state::{AppState, lock};
use crate::watch::WatchEvent;
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use yantt_core_types::{
    ChangeOrigin, Cmd, ContentHash, CoreEvent, DocId, GitRepoState, OriginKind, ReplayOutcome,
    Reply, UiError, UiErrorKind, VaultPath,
};
use yantt_ops::{OpsError, Response};
use yantt_vcs::run::Kind as RunKind;
use yantt_vcs::{Git, Mode, PullOutcome, Repo, RepoMap, RepoSpec, RepoStatus, VcsError};

/// A backup repository is committed after this long without edits.
pub(crate) const IDLE: Duration = Duration::from_secs(5 * 60);
/// Shared repositories are fetched this often.
pub(crate) const FETCH_EVERY: Duration = Duration::from_secs(10 * 60);
/// How long the UI has to answer a `flushRequest`.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(5);
/// Pause between the scheduler's looks at the clock.
const TICK: Duration = Duration::from_secs(15);
/// Quiet time after a watcher batch before the status is refreshed.
const STATUS_DEBOUNCE: Duration = Duration::from_millis(500);

/// Creates the runner for the repository at a path (tests give it an isolated
/// environment).
pub(crate) type GitFactory = Arc<dyn Fn(&Path) -> Git + Send + Sync>;

thread_local! {
    /// Set while queued saves are replayed on this thread.
    static REPLAYING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Free,
    /// The UI is asked to save; saves pass.
    Flush,
    /// git runs on the work tree; saves are queued.
    Run,
    /// A network-only operation (fetch, push): nothing is gated.
    Net,
}

/// A save that arrived while git held the repository.
#[derive(Debug, Clone)]
pub(crate) struct QueuedSave {
    pub id: DocId,
    pub version: u64,
    pub base: ContentHash,
    pub force: bool,
    pub text: String,
}

struct RepoRt {
    spec: RepoSpec,
    status: Option<RepoStatus>,
    error: Option<String>,
    conflicts: Vec<String>,
    merging: bool,
    phase: Phase,
    queue: Vec<QueuedSave>,
    deferred: Vec<WatchEvent>,
    last_fetch: Option<Instant>,
    /// The activity time for which the backup ran (or failed) already.
    synced_for: Option<Instant>,
}

impl RepoRt {
    fn new(spec: RepoSpec) -> Self {
        Self {
            spec,
            status: None,
            error: None,
            conflicts: Vec::new(),
            merging: false,
            phase: Phase::Free,
            queue: Vec::new(),
            deferred: Vec::new(),
            last_fetch: None,
            synced_for: None,
        }
    }

    fn state(&self) -> GitRepoState {
        let empty = RepoStatus::default();
        yantt_ops::git::repo_state(
            &self.spec,
            self.status.as_ref().unwrap_or(&empty),
            self.conflicts.clone(),
            self.merging,
            self.phase != Phase::Free,
            self.error.clone(),
        )
    }
}

#[derive(Default)]
struct HostState {
    root: Option<PathBuf>,
    map: Option<RepoMap>,
    repos: BTreeMap<String, RepoRt>,
    /// git is missing or too old.
    disabled: bool,
    last_emitted: Option<Vec<GitRepoState>>,
    last_map_error: Option<String>,
}

impl HostState {
    /// Key of the innermost repository containing the vault-relative path `p`.
    fn key_for(&self, p: &str) -> Option<String> {
        self.map
            .as_ref()?
            .repo_for(Path::new(p))
            .map(yantt_ops::git::spec_root)
    }

    fn states(&self) -> Vec<GitRepoState> {
        self.repos.values().map(RepoRt::state).collect()
    }
}

/// Git state of the application.
pub struct GitHost {
    st: Mutex<HostState>,
    /// Held by the running operation; operations never wait for each other.
    op_lock: Mutex<()>,
    flushed: Mutex<HashSet<u64>>,
    flushed_cv: Condvar,
    next_flush: AtomicU64,
    flush_timeout: Mutex<Duration>,
    factory: Mutex<Option<GitFactory>>,
    /// Test override of the Overleaf options (helper, URL allowlist).
    overleaf: Mutex<Option<yantt_vcs::overleaf::Opts>>,
    activity: Mutex<Option<Instant>>,
    epoch: AtomicU64,
    status_pending: AtomicBool,
}

impl Default for GitHost {
    fn default() -> Self {
        Self {
            st: Mutex::default(),
            op_lock: Mutex::new(()),
            flushed: Mutex::default(),
            flushed_cv: Condvar::new(),
            next_flush: AtomicU64::new(1),
            flush_timeout: Mutex::new(FLUSH_TIMEOUT),
            factory: Mutex::default(),
            overleaf: Mutex::default(),
            activity: Mutex::default(),
            epoch: AtomicU64::new(0),
            status_pending: AtomicBool::new(false),
        }
    }
}

impl GitHost {
    /// Replaces how runners are made (tests: isolated environment).
    #[cfg(test)]
    pub(crate) fn set_factory(&self, f: Option<GitFactory>) {
        *lock(&self.factory) = f;
    }

    /// Replaces the time the UI has to answer a flush request (tests).
    #[cfg(test)]
    pub(crate) fn set_flush_timeout(&self, d: Duration) {
        *lock(&self.flush_timeout) = d;
    }

    /// Replaces the Overleaf options (tests: file:// remote, store helper).
    #[cfg(test)]
    pub(crate) fn set_overleaf_opts(&self, o: Option<yantt_vcs::overleaf::Opts>) {
        *lock(&self.overleaf) = o;
    }

    fn overleaf_opts(&self) -> yantt_vcs::overleaf::Opts {
        if let Some(o) = lock(&self.overleaf).clone() {
            return o;
        }
        let git: GitFactory = lock(&self.factory)
            .clone()
            .unwrap_or_else(|| Arc::new(|p: &Path| Git::new(p)));
        yantt_vcs::overleaf::Opts {
            git,
            ..Default::default()
        }
    }

    fn runner(&self, path: &Path) -> Git {
        match lock(&self.factory).as_ref() {
            Some(f) => f(path),
            None => Git::new(path),
        }
    }
}

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

/// The UI error for a failed git operation.
fn ui_error(e: &VcsError) -> UiError {
    let kind = match e {
        VcsError::IdentityMissing(_) => UiErrorKind::Identity,
        VcsError::Io(_) | VcsError::Spawn(_) => UiErrorKind::Io,
        _ => UiErrorKind::Git,
    };
    err(kind, yantt_ops::git::describe(e))
}

fn vault_root(app: &AppState) -> Option<PathBuf> {
    lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
}

// ---------------------------------------------------------------- map & status

/// Reads `.notes.toml` and the backup opt-in and (re)builds the repository map.
/// A broken configuration keeps the old map and is reported once.
pub(crate) fn reload_map(app: &AppState) {
    let Some(root) = vault_root(app) else { return };
    let backup = lock(&app.inner).persisted.git_backup.contains(&root);
    let host = &app.git;
    let map = match RepoMap::load(&root, backup) {
        Ok(m) => m,
        Err(e) => {
            let msg = format!("Git repositories (.notes.toml): {e}");
            let mut st = lock(&host.st);
            if st.last_map_error.as_deref() != Some(&msg) {
                st.last_map_error = Some(msg.clone());
                drop(st);
                (app.emitter())(CoreEvent::Toast { message: msg });
            }
            return;
        }
    };
    if map.repos().iter().any(|r| r.path.as_os_str().is_empty()) {
        let nested = map.nested_paths();
        if let Err(e) = yantt_vcs::exclude::update(&root, &nested, false) {
            eprintln!("yantt: cannot update .git/info/exclude: {e}");
        }
    }
    let mut st = lock(&host.st);
    st.last_map_error = None;
    st.root = Some(root);
    let mut repos = BTreeMap::new();
    for spec in map.repos() {
        let key = yantt_ops::git::spec_root(spec);
        let mut rt = st
            .repos
            .remove(&key)
            .unwrap_or_else(|| RepoRt::new(spec.clone()));
        rt.spec = spec.clone();
        repos.insert(key, rt);
    }
    st.repos = repos;
    st.map = Some(map);
}

fn repo_of(app: &AppState, key: &str) -> Option<(Repo, RepoSpec, PathBuf)> {
    let st = lock(&app.git.st);
    let rt = st.repos.get(key)?;
    let abs = st.map.as_ref()?.abs(&rt.spec);
    Some((Repo::new(app.git.runner(&abs)), rt.spec.clone(), abs))
}

fn read_state(r: &Repo) -> Result<(RepoStatus, Vec<String>, bool), VcsError> {
    let st = r.status()?;
    let merging = r.merge_in_progress()?;
    let conflicts = if merging {
        r.list_unmerged()?
    } else {
        Vec::new()
    };
    Ok((st, conflicts, merging))
}

fn emit_states(app: &AppState, force: bool) {
    let states = {
        let mut st = lock(&app.git.st);
        let s = st.states();
        // Nothing to tell about a vault without repositories.
        let before = st.last_emitted.as_deref().unwrap_or_default();
        if !force && before == s.as_slice() {
            return;
        }
        st.last_emitted = Some(s.clone());
        s
    };
    (app.emitter())(CoreEvent::GitStatus { repos: states });
}

/// Re-reads the status of every repository that is not busy, and emits it if it
/// changed.
pub(crate) fn refresh_status(app: &AppState) {
    if lock(&app.git.st).disabled {
        return;
    }
    let keys: Vec<String> = lock(&app.git.st).repos.keys().cloned().collect();
    for key in keys {
        let Some((r, _, _)) = repo_of(app, &key) else {
            continue;
        };
        let res = read_state(&r);
        let mut st = lock(&app.git.st);
        let Some(rt) = st.repos.get_mut(&key) else {
            continue;
        };
        if rt.phase != Phase::Free {
            continue;
        }
        match res {
            Ok((s, conflicts, merging)) => {
                rt.status = Some(s);
                rt.conflicts = conflicts;
                rt.merging = merging;
            }
            Err(e) => rt.error = Some(yantt_ops::git::describe(&e)),
        }
    }
    emit_states(app, false);
}

/// A vault was opened: load its repositories and start the scheduler.
pub(crate) fn switch(app: &AppState, root: &Path) {
    {
        let mut st = lock(&app.git.st);
        *st = HostState {
            root: Some(root.to_path_buf()),
            ..HostState::default()
        };
    }
    let epoch = app.git.epoch.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(me) = app.self_ref.upgrade() else {
        return;
    };
    let weak = Arc::downgrade(&me);
    drop(me);
    let _ = std::thread::Builder::new()
        .name("yantt-git".into())
        .spawn(move || {
            if let Some(app) = weak.upgrade() {
                if let Err(e) = yantt_vcs::run::check_version() {
                    lock(&app.git.st).disabled = true;
                    (app.emitter())(CoreEvent::Toast {
                        message: format!("Git features are off: {e}"),
                    });
                    return;
                }
                reload_map(&app);
                refresh_status(&app);
            }
            let mut ticks = 0u32;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some(app) = weak.upgrade() else { return };
                if app.git.epoch.load(Ordering::SeqCst) != epoch {
                    return;
                }
                ticks += 1;
                if ticks >= TICK.as_secs() as u32 {
                    ticks = 0;
                    tick(&app, Instant::now());
                }
            }
        });
}

/// Makes sure the map of the open vault is loaded (commands may arrive first).
fn ensure_map(app: &AppState) {
    let Some(root) = vault_root(app) else { return };
    let loaded = {
        let st = lock(&app.git.st);
        st.root.as_deref() == Some(root.as_path()) && st.map.is_some()
    };
    if !loaded {
        lock(&app.git.st).root = Some(root);
        reload_map(app);
    }
}

/// Reports an edit or save: the idle timer of the backup restarts.
pub(crate) fn note_activity(app: &AppState) {
    *lock(&app.git.activity) = Some(Instant::now());
}

/// A watcher batch happened: the status is refreshed once things are quiet.
pub(crate) fn notify_batch(app: &AppState) {
    if lock(&app.git.st).root.is_none() || app.git.status_pending.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(me) = app.self_ref.upgrade() else {
        app.git.status_pending.store(false, Ordering::SeqCst);
        return;
    };
    let weak = Arc::downgrade(&me);
    drop(me);
    let _ = std::thread::spawn(move || {
        std::thread::sleep(STATUS_DEBOUNCE);
        let Some(app) = weak.upgrade() else { return };
        app.git.status_pending.store(false, Ordering::SeqCst);
        if lock(&app.git.st).map.is_some() {
            reload_map(&app);
            refresh_status(&app);
        }
    });
}

/// Whether the (vault-relative) note has unresolved conflict markers from a merge.
pub(crate) fn is_conflicted(app: &AppState, p: &VaultPath) -> bool {
    let st = lock(&app.git.st);
    let Some(key) = st.key_for(p.as_str()) else {
        return false;
    };
    let Some(rt) = st.repos.get(&key) else {
        return false;
    };
    rt.conflicts
        .iter()
        .any(|c| rt.spec.path.join(c) == Path::new(p.as_str()))
}

// ------------------------------------------------------------------ save gate

/// Queues the save if the repository of `path` is being operated on. The caller
/// journals the text and replies `saveQueued`.
pub(crate) fn queue_save(app: &AppState, path: &VaultPath, q: &QueuedSave) -> bool {
    if REPLAYING.with(Cell::get) {
        return false;
    }
    let mut st = lock(&app.git.st);
    let Some(key) = st.key_for(path.as_str()) else {
        return false;
    };
    let Some(rt) = st.repos.get_mut(&key) else {
        return false;
    };
    if rt.phase != Phase::Run {
        return false;
    }
    rt.queue.retain(|x| x.id != q.id);
    rt.queue.push(q.clone());
    true
}

/// Splits off the watcher events under a repository that is being operated on;
/// they are replayed when it is released. Returns the events to handle now.
pub(crate) fn defer_events(app: &AppState, root: &Path, events: &[WatchEvent]) -> Vec<WatchEvent> {
    let mut st = lock(&app.git.st);
    if st.root.as_deref() != Some(root)
        || st
            .repos
            .values()
            .all(|r| matches!(r.phase, Phase::Free | Phase::Net))
    {
        return events.to_vec();
    }
    let gated = |st: &HostState, abs: &Path| -> Option<String> {
        let rel = abs.strip_prefix(root).ok()?;
        let key = st
            .map
            .as_ref()?
            .repo_for(rel)
            .map(yantt_ops::git::spec_root)?;
        matches!(st.repos.get(&key)?.phase, Phase::Flush | Phase::Run).then_some(key)
    };
    let mut now = Vec::new();
    for ev in events {
        let key = match ev {
            WatchEvent::Changed(p) | WatchEvent::Removed(p) => gated(&st, p),
            WatchEvent::Renamed { from, to } => gated(&st, from).or_else(|| gated(&st, to)),
            WatchEvent::Rescan => st
                .repos
                .iter()
                .find(|(_, r)| matches!(r.phase, Phase::Flush | Phase::Run))
                .map(|(k, _)| k.clone()),
        };
        match key {
            Some(k) => {
                if let Some(rt) = st.repos.get_mut(&k) {
                    rt.deferred.push(ev.clone());
                }
            }
            None => now.push(ev.clone()),
        }
    }
    now
}

// ------------------------------------------------------------ operation runner

fn busy_error() -> UiError {
    err(UiErrorKind::Busy, "git is busy with another operation")
}

fn open_docs_under(app: &AppState, key: &str) -> Vec<(DocId, VaultPath)> {
    // Never hold the host lock and the state lock together: `Open` takes them in
    // the other order.
    let paths: Vec<VaultPath> = lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.open_paths())
        .unwrap_or_default();
    let mine: Vec<VaultPath> = {
        let st = lock(&app.git.st);
        paths
            .into_iter()
            .filter(|p| st.key_for(p.as_str()).as_deref() == Some(key))
            .collect()
    };
    let g = lock(&app.inner);
    let Some(v) = g.vault.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in mine {
        for id in v.docs_at(&p) {
            if !out.iter().any(|(i, _)| *i == id) {
                out.push((id, p.clone()));
            }
        }
    }
    out
}

fn set_phase(app: &AppState, key: &str, phase: Phase) {
    if let Some(rt) = lock(&app.git.st).repos.get_mut(key) {
        rt.phase = phase;
    }
}

/// Asks the UI to flush the dirty documents under `key` and waits for the answer.
fn flush(app: &AppState, key: &str) -> Result<(), UiError> {
    if open_docs_under(app, key).is_empty() {
        return Ok(());
    }
    let host = &app.git;
    let id = host.next_flush.fetch_add(1, Ordering::SeqCst);
    (app.emitter())(CoreEvent::FlushRequest {
        root: key.to_owned(),
        id,
    });
    let timeout = *lock(&host.flush_timeout);
    let (mut done, res) = host
        .flushed_cv
        .wait_timeout_while(lock(&host.flushed), timeout, |d| !d.contains(&id))
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    done.remove(&id);
    if res.timed_out() {
        return Err(err(
            UiErrorKind::Busy,
            "the editor did not save in time; the git operation was abandoned",
        ));
    }
    Ok(())
}

fn flush_done(app: &AppState, id: u64) {
    lock(&app.git.flushed).insert(id);
    app.git.flushed_cv.notify_all();
}

fn journal_stamp(app: &AppState, id: DocId) -> crate::journal::Stamp {
    crate::journal::Stamp {
        session: app.session,
        doc: u64::from(id.0),
        version: 0,
    }
}

/// Lines of `text` that start a conflict marker (1-based line of the first one).
fn first_marker(text: &str) -> Option<usize> {
    text.lines()
        .position(|l| {
            l.starts_with("<<<<<<<") || l.starts_with("=======") || l.starts_with(">>>>>>>")
        })
        .map(|i| i + 1)
}

/// Keeps both sides of the conflicted files that are open in the editor: the
/// local text goes to the journal (recovered like any unsaved text), the remote
/// text to a file in the conflicts directory.
fn save_sides(app: &AppState, root: &Path, spec: &RepoSpec, repo: &Repo, files: &[String]) {
    for f in files {
        let rel = spec.path.join(f);
        let Some(vp) = rel.to_str().and_then(|s| VaultPath::from_rel(s).ok()) else {
            continue;
        };
        let ids: Vec<DocId> = lock(&app.inner)
            .vault
            .as_ref()
            .map(|v| v.docs_at(&vp))
            .unwrap_or_default();
        if ids.is_empty() {
            continue;
        }
        let show = |stage: u8| {
            let spec = format!(":{stage}:{f}");
            repo.git()
                .exec(&["show", &spec], RunKind::Local, None)
                .ok()
                .filter(|o| o.code == 0)
                .map(|o| o.stdout)
        };
        let base =
            std::fs::read(vp.to_path(root)).map_or(ContentHash::of(b""), |b| ContentHash::of(&b));
        if let Some(ours) = show(2).and_then(|b| String::from_utf8(b).ok()) {
            let _io = lock(&app.journal_io);
            for id in &ids {
                if let Err(e) = crate::journal::write(
                    &app.journal_dir(),
                    root,
                    &vp,
                    base,
                    &ours,
                    journal_stamp(app, *id),
                ) {
                    eprintln!("yantt: cannot journal local text of {}: {e}", vp.as_str());
                }
            }
        }
        if let Some(theirs) = show(3) {
            let dir = app.conflicts_dir();
            let name = format!(
                "git-theirs-{}-{}",
                vp.as_str().replace('/', "_"),
                crate::journal::now_secs()
            );
            if std::fs::create_dir_all(&dir).is_ok()
                && let Err(e) = std::fs::write(dir.join(name), theirs)
            {
                eprintln!("yantt: cannot keep the remote text of {}: {e}", vp.as_str());
            }
        }
    }
}

/// Marks the open documents of conflicted files (and clears the mark of the rest).
fn sync_markers(app: &AppState, key: &str, spec: &RepoSpec, conflicts: &[String]) {
    let docs = open_docs_under(app, key);
    let mut g = lock(&app.inner);
    let Some(v) = g.vault.as_mut() else { return };
    for (id, p) in docs {
        let inside = Path::new(p.as_str()).strip_prefix(&spec.path).ok();
        let conflicted = inside.is_some_and(|i| conflicts.iter().any(|c| Path::new(c) == i));
        v.set_markers(id, conflicted);
    }
}

fn replay(app: &AppState, q: QueuedSave) {
    REPLAYING.with(|r| r.set(true));
    let r = crate::dispatch::dispatch(
        app,
        Cmd::Save {
            id: q.id,
            version: q.version,
            base: q.base,
            force: q.force,
            text: q.text,
        },
    );
    REPLAYING.with(|r| r.set(false));
    let (outcome, hash) = match r {
        Ok(Reply::Saved { hash, .. }) => (ReplayOutcome::Saved, Some(hash)),
        Ok(Reply::Conflict { .. }) => (ReplayOutcome::Conflict, None),
        Ok(Reply::Missing { .. }) => (ReplayOutcome::Missing, None),
        _ => (ReplayOutcome::Failed, None),
    };
    (app.emitter())(CoreEvent::SaveReplayed {
        id: q.id,
        version: q.version,
        outcome,
        hash,
    });
}

/// Ends the operation on `key`: replays queued saves, marks conflicted
/// documents, replays deferred watcher events and re-checks open documents.
fn release(app: &AppState, key: &str, spec: &RepoSpec, repo: &Repo, op: &'static str) {
    let fresh = read_state(repo);
    let root = vault_root(app);
    let prev_conflicts = lock(&app.git.st)
        .repos
        .get(key)
        .map(|r| r.conflicts.clone())
        .unwrap_or_default();
    if let (Ok((_, conflicts, _)), Some(root)) = (&fresh, &root)
        && prev_conflicts.is_empty()
        && !conflicts.is_empty()
    {
        save_sides(app, root, spec, repo, conflicts);
    }
    // Queued saves first; the gate opens when none is left.
    let deferred = loop {
        let batch = {
            let mut st = lock(&app.git.st);
            let Some(rt) = st.repos.get_mut(key) else {
                return;
            };
            if rt.queue.is_empty() {
                rt.phase = Phase::Free;
                if let Ok((s, c, m)) = &fresh {
                    rt.status = Some(s.clone());
                    rt.conflicts = c.clone();
                    rt.merging = *m;
                }
                break std::mem::take(&mut rt.deferred);
            }
            std::mem::take(&mut rt.queue)
        };
        for q in batch {
            replay(app, q);
        }
    };
    let conflicts = fresh.map(|(_, c, _)| c).unwrap_or_default();
    sync_markers(app, key, spec, &conflicts);
    if let Some(root) = root {
        let dir = app.journal_dir();
        let _io = lock(&app.journal_io);
        for gone in prev_conflicts.iter().filter(|c| !conflicts.contains(c)) {
            if let Some(vp) = spec
                .path
                .join(gone)
                .to_str()
                .and_then(|s| VaultPath::from_rel(s).ok())
            {
                crate::journal::discard(&dir, &root, &vp);
            }
        }
    }
    // The origin is recorded before anything looks at the files: the deferred
    // watcher events and the re-check both consume it.
    let root = vault_root(app);
    let paths: Vec<VaultPath> = open_docs_under(app, key)
        .into_iter()
        .map(|(_, p)| p)
        .collect();
    if let Some(root) = &root {
        let origin = ChangeOrigin {
            kind: OriginKind::Git,
            op: Some(op.to_owned()),
            client: None,
            at: crate::origin::now_ms(),
        };
        crate::origin::record_origin(app, root, &paths, &origin);
    }
    if !deferred.is_empty() {
        let sleeper: Arc<dyn yantt_vault::settle::Sleeper> =
            Arc::new(yantt_vault::settle::RealSleeper);
        crate::watch::handle(app, &sleeper, &deferred);
    }
    crate::watch::check_open_docs(app);
    crate::origin::forget(app, &paths);
    emit_states(app, false);
}

type OpName = Cell<&'static str>;

/// Runs `f` on the repository `key` as the only operation on it. `gated`
/// operations touch the work tree: dirty documents are flushed first and saves
/// and watcher events wait for the end (see the module docs).
fn run_op<T>(
    app: &AppState,
    key: &str,
    gated: bool,
    op: &'static str,
    f: impl FnOnce(&Repo, &RepoSpec, &OpName) -> Result<T, VcsError>,
) -> Result<T, UiError> {
    if lock(&app.git.st).disabled {
        return Err(err(
            UiErrorKind::Git,
            "git is not available (missing or too old)",
        ));
    }
    let (repo, spec, _) = repo_of(app, key).ok_or_else(|| {
        err(
            UiErrorKind::NotFound,
            format!("no repository {key:?} in this vault"),
        )
    })?;
    let _guard = match app.git.op_lock.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return Err(busy_error()),
    };
    set_phase(app, key, if gated { Phase::Flush } else { Phase::Net });
    emit_states(app, false);
    if gated && let Err(e) = flush(app, key) {
        set_phase(app, key, Phase::Free);
        record_error(app, key, Some(&e.message));
        emit_states(app, false);
        return Err(e);
    }
    if gated {
        set_phase(app, key, Phase::Run);
    }
    let name = Cell::new(op);
    let res = f(&repo, &spec, &name);
    if gated {
        release(app, key, &spec, &repo, name.get());
    } else {
        set_phase(app, key, Phase::Free);
        refresh_status(app);
    }
    match res {
        Ok(v) => {
            record_error(app, key, None);
            emit_states(app, false);
            Ok(v)
        }
        Err(e) => {
            let m = yantt_ops::git::describe(&e);
            record_error(app, key, Some(&m));
            emit_states(app, false);
            Err(ui_error(&e))
        }
    }
}

fn record_error(app: &AppState, key: &str, e: Option<&str>) {
    if let Some(rt) = lock(&app.git.st).repos.get_mut(key) {
        rt.error = e.map(str::to_owned);
    }
}

// -------------------------------------------------------------------- commands

fn do_commit(app: &AppState, key: &str, message: &str) -> Result<String, UiError> {
    if message.trim().is_empty() {
        return Err(err(UiErrorKind::Git, "the commit message is empty"));
    }
    run_op(app, key, true, "commit", |r, _, _| {
        if r.merge_in_progress()? {
            r.complete_merge(message)?;
            return Ok("merge committed".to_owned());
        }
        Ok(match r.commit_all(message, true)? {
            Some(sha) => format!("committed {}", &sha[..sha.len().min(10)]),
            None => "nothing to commit".to_owned(),
        })
    })
}

fn do_pull(app: &AppState, key: &str, message: Option<&str>) -> Result<String, UiError> {
    run_op(app, key, true, "pull", |r, spec, op| {
        Ok(match r.pull()? {
            PullOutcome::UpToDate => "already up to date".to_owned(),
            PullOutcome::FastForwarded => "fast-forwarded".to_owned(),
            PullOutcome::Merging { upstream } => {
                op.set("merge");
                match message {
                    Some(m) => {
                        r.complete_merge(m)?;
                        format!("merged {upstream}")
                    }
                    None if spec.mode == Mode::Backup => {
                        r.complete_merge_auto(&yantt_ops::git::merge_message(&upstream))?;
                        format!("merged {upstream}")
                    }
                    None => format!("merge of {upstream} is staged: commit it to complete"),
                }
            }
            PullOutcome::Conflicts { upstream, files } => {
                op.set("merge");
                format!("merging {upstream}: conflicts in {}", files.join(", "))
            }
        })
    })
}

fn do_push(app: &AppState, key: &str) -> Result<String, UiError> {
    run_op(app, key, false, "push", |r, _, _| {
        r.push()?;
        Ok("pushed".to_owned())
    })
}

fn do_fetch(app: &AppState, key: &str) -> Result<String, UiError> {
    run_op(app, key, false, "fetch", |r, _, _| {
        r.fetch()?;
        Ok("fetched".to_owned())
    })
}

fn do_mark(app: &AppState, key: &str, path: &str) -> Result<String, UiError> {
    run_op(app, key, true, "resolve", |r, _, _| {
        if !r.list_unmerged()?.iter().any(|p| p == path) {
            return Err(VcsError::Config(format!("{path} is not a conflicted file")));
        }
        let bytes = std::fs::read(r.git().path().join(path))?;
        if let Some(n) = first_marker(&String::from_utf8_lossy(&bytes)) {
            return Err(VcsError::Unresolved(vec![format!(
                "{path} (conflict markers remain, line {n})"
            )]));
        }
        r.mark_resolved(path)?;
        Ok(format!("resolved {path}"))
    })
}

fn do_complete(app: &AppState, key: &str, message: &str) -> Result<String, UiError> {
    if message.trim().is_empty() {
        return Err(err(UiErrorKind::Git, "the commit message is empty"));
    }
    run_op(app, key, true, "merge", |r, _, _| {
        if !r.merge_in_progress()? {
            return Err(VcsError::Config("no merge in progress".into()));
        }
        r.complete_merge(message)?;
        Ok("merge committed".to_owned())
    })
}

fn do_abort(app: &AppState, key: &str) -> Result<String, UiError> {
    run_op(app, key, true, "abort", |r, _, _| {
        if !r.merge_in_progress()? {
            return Err(VcsError::Config("no merge in progress".into()));
        }
        r.abort_merge()?;
        Ok("merge aborted".to_owned())
    })
}

/// Clones an Overleaf project. The token is handed to the credential helper and
/// appears in no event, error or log.
fn do_overleaf_add(
    app: &AppState,
    url: &str,
    name: &str,
    token: &yantt_core_types::Secret,
) -> Result<String, UiError> {
    let root =
        vault_root(app).ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    if lock(&app.git.st).disabled {
        return Err(err(
            UiErrorKind::Git,
            "git is not available (missing or too old)",
        ));
    }
    let _guard = match app.git.op_lock.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return Err(busy_error()),
    };
    let opts = app.git.overleaf_opts();
    let added = yantt_vcs::overleaf::add(&root, url, name, token.expose(), &opts)
        .map_err(|e| ui_error(&e))?;
    reload_map(app);
    refresh_status(app);
    if let Some(message) = added.warning {
        (app.emitter())(CoreEvent::Toast { message });
    }
    Ok(format!("added {}", added.path))
}

fn do_overleaf_push(app: &AppState, key: &str, message: &str) -> Result<String, UiError> {
    if message.trim().is_empty() {
        return Err(err(UiErrorKind::Git, "the commit message is empty"));
    }
    match repo_of(app, key) {
        Some((_, spec, _)) if spec.kind != yantt_vcs::Kind::Overleaf => {
            return Err(err(
                UiErrorKind::Git,
                format!("{key} is not an Overleaf repository"),
            ));
        }
        _ => {}
    }
    run_op(app, key, true, "export", |r, _, op| {
        match yantt_vcs::overleaf::push_export(r, &[], message) {
            Ok(Some(sha)) => Ok(format!("pushed {}", &sha[..sha.len().min(10)])),
            Ok(None) => Ok("pushed".to_owned()),
            Err(e) => {
                if matches!(e, VcsError::Unresolved(_)) {
                    // The merge stays: the markers are shown like after a pull.
                    op.set("merge");
                }
                Err(e)
            }
        }
    })
}

fn enable_backup(app: &AppState) -> Result<(), UiError> {
    let root =
        vault_root(app).ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    if !root.join(".git").exists() {
        return Err(err(
            UiErrorKind::Git,
            "the notes folder is not a git repository: run `git init` there (and add a remote) first",
        ));
    }
    {
        let mut g = lock(&app.inner);
        if !g.persisted.git_backup.contains(&root) {
            g.persisted.git_backup.push(root);
            if let Err(e) = crate::state::store(&app.state_file, &g.persisted) {
                eprintln!("yantt: cannot write {}: {e}", app.state_file.display());
            }
        }
    }
    reload_map(app);
    Ok(())
}

/// A repository name as the UI gives it: "" and "." are the vault itself.
fn norm(root: &str) -> String {
    let r = root.trim_end_matches('/');
    if r == "." {
        String::new()
    } else {
        r.to_owned()
    }
}

/// Commands of the UI.
pub(crate) fn handle_cmd(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    if let Cmd::FlushDone { id } = cmd {
        flush_done(app, id);
        return Ok(Reply::Ok);
    }
    if vault_root(app).is_none() {
        return Err(err(UiErrorKind::NoVault, "no notes folder is open"));
    }
    ensure_map(app);
    match cmd {
        Cmd::GitStatus => {
            reload_map(app);
            refresh_status(app);
        }
        Cmd::GitEnableBackup => {
            enable_backup(app)?;
            refresh_status(app);
        }
        Cmd::GitCommit { root, message } => drop(do_commit(app, &norm(&root), &message)?),
        Cmd::GitPull { root, message } => drop(do_pull(app, &norm(&root), message.as_deref())?),
        Cmd::GitPush { root } => drop(do_push(app, &norm(&root))?),
        Cmd::GitFetch { root } => drop(do_fetch(app, &norm(&root))?),
        Cmd::GitMarkResolved { root, path } => drop(do_mark(app, &norm(&root), &path)?),
        Cmd::GitCompleteMerge { root, message } => drop(do_complete(app, &norm(&root), &message)?),
        Cmd::GitAbortMerge { root } => drop(do_abort(app, &norm(&root))?),
        Cmd::OverleafAdd { url, name, token } => {
            drop(do_overleaf_add(app, &url, &name, &token)?);
        }
        Cmd::OverleafPush { root, message } => {
            drop(do_overleaf_push(app, &norm(&root), &message)?);
        }
        _ => return Err(err(UiErrorKind::Internal, "not a git command")),
    }
    Ok(Reply::GitStatus {
        repos: lock(&app.git.st).states(),
    })
}

fn pick_repo(app: &AppState, repo: Option<&str>) -> Result<String, OpsError> {
    let st = lock(&app.git.st);
    let bad = |msg: String| OpsError::Invalid { msg };
    match repo {
        Some(r) => {
            let k = norm(r);
            if st.repos.contains_key(&k) {
                Ok(k)
            } else {
                Err(bad(format!("no repository {r:?} in this vault")))
            }
        }
        None => {
            let mut keys = st.repos.keys();
            match (keys.next(), keys.next()) {
                (Some(k), None) => Ok(k.clone()),
                (None, _) => Err(bad("this vault has no git repository".into())),
                _ => Err(bad(format!(
                    "several repositories ({}): use --repo",
                    st.repos
                        .keys()
                        .map(|k| if k.is_empty() { "." } else { k })
                        .collect::<Vec<_>>()
                        .join(", ")
                ))),
            }
        }
    }
}

fn ops_err(e: &UiError) -> OpsError {
    match e.kind {
        UiErrorKind::Io | UiErrorKind::Busy | UiErrorKind::Internal => OpsError::Io {
            msg: e.message.clone(),
        },
        _ => OpsError::Invalid {
            msg: e.message.clone(),
        },
    }
}

/// Git requests of the socket (the CLI), served by the same code as the UI.
pub(crate) fn handle_request(
    app: &AppState,
    req: yantt_ops::Request,
) -> Result<Response, OpsError> {
    use yantt_ops::Request as R;
    if vault_root(app).is_none() {
        return Err(OpsError::Io {
            msg: "no notes folder is open".into(),
        });
    }
    ensure_map(app);
    let message = match req {
        R::GitStatus => {
            reload_map(app);
            refresh_status(app);
            String::new()
        }
        R::GitCommit { repo, message } => {
            let k = pick_repo(app, repo.as_deref())?;
            do_commit(app, &k, &message).map_err(|e| ops_err(&e))?
        }
        R::GitPull { repo } => {
            let k = pick_repo(app, repo.as_deref())?;
            do_pull(app, &k, None).map_err(|e| ops_err(&e))?
        }
        R::GitPush { repo } => {
            let k = pick_repo(app, repo.as_deref())?;
            do_push(app, &k).map_err(|e| ops_err(&e))?
        }
        R::OverleafAdd { url, name, token } => {
            do_overleaf_add(app, &url, name.as_deref().unwrap_or(""), &token)
                .map_err(|e| ops_err(&e))?
        }
        R::OverleafPush { repo, message } => {
            let k = match repo.as_deref() {
                Some(r) => pick_repo(app, Some(r))?,
                None => {
                    let st = lock(&app.git.st);
                    let mut ks = st
                        .repos
                        .iter()
                        .filter(|(_, r)| r.spec.kind == yantt_vcs::Kind::Overleaf)
                        .map(|(k, _)| k.clone());
                    match (ks.next(), ks.next()) {
                        (Some(k), None) => k,
                        (None, _) => {
                            return Err(OpsError::Invalid {
                                msg: "this vault has no Overleaf repository".into(),
                            });
                        }
                        _ => {
                            return Err(OpsError::Invalid {
                                msg: "several Overleaf repositories: use --repo".into(),
                            });
                        }
                    }
                }
            };
            do_overleaf_push(app, &k, &message).map_err(|e| ops_err(&e))?
        }
        _ => {
            return Err(OpsError::Invalid {
                msg: "not a git operation".into(),
            });
        }
    };
    Ok(Response::Git {
        message,
        repos: lock(&app.git.st).states(),
    })
}

// ------------------------------------------------------------------- scheduler

fn local_iso() -> String {
    let (y, mo, d, h, mi, s) = crate::clock::now_local();
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}")
}

/// Open documents under `key` with unsaved text (a journal file exists).
fn has_dirty_docs(app: &AppState, key: &str) -> bool {
    let Some(root) = vault_root(app) else {
        return false;
    };
    let dir = app.journal_dir();
    let docs = open_docs_under(app, key);
    let _io = lock(&app.journal_io);
    docs.iter()
        .any(|(_, p)| crate::journal::read(&dir, &root, p).is_some())
}

/// Commit, then bring in the upstream and push. Never for shared repositories.
fn backup(app: &AppState, key: &str) -> Result<String, UiError> {
    run_op(app, key, true, "backup", |r, _, op| {
        if r.merge_in_progress()? {
            // Markers must never be committed.
            return Ok("merge in progress".to_owned());
        }
        r.commit_all(&format!("yantt: backup {}", local_iso()), false)?;
        if r.status()?.upstream.is_none() {
            return Ok("committed".to_owned());
        }
        match r.pull()? {
            PullOutcome::UpToDate | PullOutcome::FastForwarded => {}
            PullOutcome::Merging { upstream } => {
                op.set("merge");
                r.complete_merge_auto(&yantt_ops::git::merge_message(&upstream))?;
            }
            PullOutcome::Conflicts { files, .. } => {
                // D32: no push after a failed pull; the user resolves in the editor.
                op.set("merge");
                return Err(VcsError::Unresolved(files));
            }
        }
        if r.status()?.ahead > 0 {
            r.push()?;
        }
        Ok("backed up".to_owned())
    })
}

/// Key, mode, last fetch, backup done for activity, merge in progress.
type DueRepo = (String, Mode, Option<Instant>, Option<Instant>, bool);

/// One look at the clock: backup repositories that were idle for [`IDLE`] are
/// backed up once per idle period; shared repositories are only fetched, every
/// [`FETCH_EVERY`]. Shared repositories are never committed or pushed here.
pub(crate) fn tick(app: &AppState, now: Instant) {
    let activity = lock(&app.git.activity).unwrap_or(app.started);
    let idle = now.saturating_duration_since(activity) >= IDLE;
    let todo: Vec<DueRepo> = lock(&app.git.st)
        .repos
        .iter()
        .filter(|(_, r)| r.phase == Phase::Free)
        .map(|(k, r)| {
            (
                k.clone(),
                r.spec.mode,
                r.last_fetch,
                r.synced_for,
                r.merging,
            )
        })
        .collect();
    for (key, mode, last_fetch, synced_for, merging) in todo {
        match mode {
            Mode::Shared => {
                if last_fetch.is_none_or(|t| now.saturating_duration_since(t) >= FETCH_EVERY) {
                    if let Some(rt) = lock(&app.git.st).repos.get_mut(&key) {
                        rt.last_fetch = Some(now);
                    }
                    let _ = do_fetch(app, &key);
                }
            }
            Mode::Backup => {
                if !idle || synced_for == Some(activity) || merging || has_dirty_docs(app, &key) {
                    continue;
                }
                if let Some(rt) = lock(&app.git.st).repos.get_mut(&key) {
                    rt.synced_for = Some(activity);
                }
                let _ = backup(app, &key);
            }
        }
    }
}

#[cfg(test)]
mod tests;
