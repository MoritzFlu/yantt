//! Per-repository runtime state, the host and the repository map with its status cache.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Phase {
    Free,
    /// The UI is asked to save; saves pass.
    Flush,
    /// git runs on the work tree; saves are queued.
    Run,
    /// A network-only operation (fetch, push): nothing is gated.
    Net,
}

/// Runtime state of one repository.
pub(super) struct RepoRt {
    pub(super) spec: RepoSpec,
    pub(super) status: Option<RepoStatus>,
    pub(super) error: Option<String>,
    pub(super) conflicts: Vec<String>,
    pub(super) merging: bool,
    pub(super) phase: Phase,
    pub(super) queue: Vec<QueuedSave>,
    pub(super) deferred: Vec<WatchEvent>,
    pub(super) last_fetch: Option<Instant>,
    /// The activity time for which the backup ran (or failed) already.
    pub(super) synced_for: Option<Instant>,
    /// Every file that was conflicted during the running merge (repository
    /// relative); their work-tree text is what an abort would lose.
    pub(super) merge_files: BTreeSet<String>,
    /// Hash of each conflicted file as the merge wrote it (markers, unedited).
    pub(super) produced: BTreeMap<String, ContentHash>,
    /// Files whose journal entry holds text an abort took out of the work tree.
    pub(super) keep: BTreeSet<String>,
}

impl RepoRt {
    pub(super) fn new(spec: RepoSpec) -> Self {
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
            merge_files: BTreeSet::new(),
            produced: BTreeMap::new(),
            keep: BTreeSet::new(),
        }
    }

    pub(super) fn state(&self) -> GitRepoState {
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
pub(super) struct HostState {
    pub(super) root: Option<PathBuf>,
    pub(super) map: Option<RepoMap>,
    pub(super) repos: BTreeMap<String, RepoRt>,
    /// git is missing or too old.
    pub(super) disabled: bool,
    pub(super) last_emitted: Option<Vec<GitRepoState>>,
    pub(super) last_map_error: Option<String>,
}

impl HostState {
    /// Key of the innermost repository containing the vault-relative path `p`.
    pub(super) fn key_for(&self, p: &str) -> Option<String> {
        self.map
            .as_ref()?
            .repo_for(Path::new(p))
            .map(yantt_vcs::RepoSpec::name)
    }

    pub(super) fn states(&self) -> Vec<GitRepoState> {
        self.repos.values().map(RepoRt::state).collect()
    }
}

/// Git state of the application.
pub struct GitHost {
    pub(super) st: Mutex<HostState>,
    /// Held by the running operation; operations never wait for each other.
    pub(super) op_lock: Mutex<()>,
    /// Flush requests that wait for the UI before an operation.
    pub(super) flushes: crate::flush_gate::FlushGate,
    pub(super) flush_timeout: Mutex<Duration>,
    pub(super) factory: Mutex<Option<GitFactory>>,
    /// Test override of the Overleaf options (helper, URL allowlist).
    pub(super) overleaf: Mutex<Option<yantt_vcs::overleaf::Opts>>,
    /// Clones waiting in a staging folder for `repoFinish` (by staging id). They
    /// belong to one vault: [`ensure_map`] clears them when another vault is
    /// opened (the staging folders go with them).
    pub(super) pending: Mutex<std::collections::HashMap<String, super::repo_cmds::Pending>>,
    /// The vault whose leftover staging folders were swept (once per vault, by
    /// [`ensure_map`], before the first repository command of it).
    pub(super) swept: Mutex<Option<PathBuf>>,
    pub(super) activity: Mutex<Option<Instant>>,
    pub(super) epoch: AtomicU64,
    pub(super) status_pending: AtomicBool,
    /// Creation dates from git, per repository and HEAD.
    pub(super) created: Mutex<super::created::CreatedCache>,
}

impl Default for GitHost {
    fn default() -> Self {
        Self {
            st: Mutex::default(),
            op_lock: Mutex::new(()),
            flushes: crate::flush_gate::FlushGate::default(),
            flush_timeout: Mutex::new(FLUSH_TIMEOUT),
            factory: Mutex::default(),
            overleaf: Mutex::default(),
            pending: Mutex::default(),
            swept: Mutex::default(),
            activity: Mutex::default(),
            epoch: AtomicU64::new(0),
            created: Mutex::default(),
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

    pub(super) fn overleaf_opts(&self) -> yantt_vcs::overleaf::Opts {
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

    pub(super) fn runner(&self, path: &Path) -> Git {
        match lock(&self.factory).as_ref() {
            Some(f) => f(path),
            None => Git::new(path),
        }
    }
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
        // A skipped entry stays excluded: its folder is meant to be a repo,
        // not part of the backup.
        let mut nested = map.nested_paths();
        nested.extend(map.skipped().iter().cloned());
        if let Err(e) = yantt_vcs::exclude::update(&root, &nested) {
            eprintln!("yantt: cannot update .git/info/exclude: {e}");
        }
    }
    // Temporary and displaced files stay next to their notes; keep them out of
    // every nested repository's commits too.
    for rel in map.nested_paths() {
        if let Err(e) = yantt_vcs::exclude::update_nested(&root.join(&rel)) {
            eprintln!(
                "yantt: cannot update .git/info/exclude of {}: {e}",
                rel.display()
            );
        }
    }
    let warning = (!map.skipped().is_empty()).then(|| {
        let list: Vec<_> = map
            .skipped()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        format!(
            "Git repositories (.notes.toml): skipped {} (folder missing or no .git)",
            list.join(", ")
        )
    });
    let new_warning = {
        let mut st = lock(&host.st);
        let new = warning.is_some() && st.last_map_error != warning;
        st.last_map_error.clone_from(&warning);
        new
    };
    if let (true, Some(message)) = (new_warning, warning) {
        (app.emitter())(CoreEvent::Toast { message });
    }
    let mut st = lock(&host.st);
    st.root = Some(root);
    let mut repos = BTreeMap::new();
    for spec in map.repos() {
        let key = yantt_vcs::RepoSpec::name(spec);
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

pub(super) fn repo_of(app: &AppState, key: &str) -> Option<(Repo, RepoSpec, PathBuf)> {
    let st = lock(&app.git.st);
    let rt = st.repos.get(key)?;
    let abs = st.map.as_ref()?.abs(&rt.spec);
    Some((Repo::new(app.git.runner(&abs)), rt.spec.clone(), abs))
}

pub(super) fn read_state(r: &Repo) -> Result<(RepoStatus, Vec<String>, bool), VcsError> {
    let st = r.status()?;
    let merging = r.merge_in_progress()?;
    let conflicts = if merging {
        r.list_unmerged()?
    } else {
        Vec::new()
    };
    Ok((st, conflicts, merging))
}

pub(super) fn emit_states(app: &AppState, force: bool) {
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
pub(super) fn ensure_map(app: &AppState) {
    let Some(root) = vault_root(app) else { return };
    let loaded = {
        let st = lock(&app.git.st);
        st.root.as_deref() == Some(root.as_path()) && st.map.is_some()
    };
    if !loaded {
        lock(&app.git.st).root = Some(root.clone());
        reload_map(app);
    }
    // Leftovers of a run that ended in the middle of an add are removed once per
    // vault; clones waiting for the dialog of another vault are dropped.
    let mut swept = lock(&app.git.swept);
    if swept.as_deref() != Some(root.as_path()) {
        lock(&app.git.pending).clear();
        yantt_vcs::staging::sweep_staging(&root);
        *swept = Some(root);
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
