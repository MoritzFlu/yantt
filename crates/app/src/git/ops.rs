//! The operation runner (gate, flush, run, release), the commands and the scheduler.

use super::*;

/// Ends the operation on `key`: replays queued saves, marks conflicted
/// documents, replays deferred watcher events and re-checks open documents.
pub(super) fn release(
    app: &AppState,
    key: &str,
    spec: &RepoSpec,
    repo: &Repo,
    op: &'static str,
    changed: &[String],
) {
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
    let mut unsaved: HashSet<VaultPath> = HashSet::new();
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
            let path = q.path.clone();
            if replay(app, q) == ReplayOutcome::Saved {
                unsaved.remove(&path);
            } else {
                unsaved.insert(path);
            }
        }
    };
    let (conflicts, merging) = fresh.map(|(_, c, m)| (c, m)).unwrap_or_default();
    sync_markers(app, key, spec, &conflicts);
    let keep = lock(&app.git.st)
        .repos
        .get_mut(key)
        .map(|rt| std::mem::take(&mut rt.keep))
        .unwrap_or_default();
    if let Some(root) = &root {
        note_conflicts(app, key, root, spec, &conflicts, merging);
        // The local text kept for a conflict is not needed once it is over, unless
        // the journal now holds something else worth keeping: text an abort took
        // out of the work tree, or a save that was queued and did not land.
        let dir = app.journal_dir();
        let _io = lock(&app.journal_io);
        for gone in prev_conflicts
            .iter()
            .filter(|c| !conflicts.contains(c) && !keep.contains(*c))
        {
            if let Some(vp) = vault_path(spec, gone)
                && !unsaved.contains(&vp)
            {
                crate::journal::discard(&dir, root, &vp);
            }
        }
    }
    // The origin is recorded before anything looks at the files: the deferred
    // watcher events and the re-check both consume it.
    let root = vault_root(app);
    // Only the files git changed are explained by it.
    let paths: Vec<VaultPath> = changed.iter().filter_map(|f| vault_path(spec, f)).collect();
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

/// The state of a repository before an operation, to tell afterwards which files
/// git changed in the work tree.
struct Before {
    head: Option<String>,
    merge: Option<String>,
    /// Paths with any local state (modified, staged, untracked): git did not
    /// write these (a pull refuses them, a backup commits them first).
    local: BTreeSet<String>,
}

impl Before {
    fn take(r: &Repo) -> Option<Self> {
        Some(Self {
            head: r.head_sha().ok()?,
            merge: r.merge_head_sha().ok()?,
            local: r.status().ok()?.files.into_iter().map(|(p, _)| p).collect(),
        })
    }

    /// Repository-relative paths git may have written since [`Before::take`]:
    /// the files that differ between the old and the new commit (or the commit
    /// being merged), minus those that had local state; for an abort every file of
    /// the merge. Nothing if the state could not be read.
    fn changed(&self, r: &Repo, merge_files: &BTreeSet<String>) -> Vec<String> {
        let b = self;
        let (Ok(head), Ok(merge)) = (r.head_sha(), r.merge_head_sha()) else {
            return Vec::new();
        };
        let diff = |a: &Option<String>, z: &Option<String>| match (a, z) {
            (Some(a), Some(z)) if a != z => r.changed_between(a, z).unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut out: BTreeSet<String> = BTreeSet::new();
        if b.merge.is_some() && merge.is_none() && head == b.head {
            // Aborted: the work tree went back to HEAD.
            out.extend(diff(&b.head, &b.merge));
            out.extend(merge_files.iter().cloned());
            return out.into_iter().collect();
        }
        if b.merge.is_none() {
            out.extend(diff(&b.head, &head));
            if merge != b.merge {
                out.extend(diff(&b.head, &merge));
            }
        }
        out.into_iter().filter(|f| !b.local.contains(f)).collect()
    }
}

pub(super) type OpName = Cell<&'static str>;

/// Runs `f` on the repository `key` as the only operation on it. `gated`
/// operations touch the work tree: dirty documents are flushed first and saves
/// and watcher events wait for the end (see the module docs).
pub(super) fn run_op<T>(
    app: &AppState,
    key: &str,
    gated: bool,
    op: &'static str,
    f: impl FnOnce(&Repo, &RepoSpec, &OpName) -> Result<T, VcsError>,
) -> Result<T, Failure> {
    if lock(&app.git.st).disabled {
        return Err(fail(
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
        Err(std::sync::TryLockError::WouldBlock) => return Err(busy_error().into()),
    };
    set_phase(app, key, if gated { Phase::Flush } else { Phase::Net });
    emit_states(app, false);
    if gated && let Err(e) = flush(app, key) {
        set_phase(app, key, Phase::Free);
        record_error(app, key, Some(&e.message));
        emit_states(app, false);
        return Err(e.into());
    }
    if gated {
        set_phase(app, key, Phase::Run);
    }
    let name = Cell::new(op);
    let before = gated.then(|| Before::take(&repo)).flatten();
    let res = f(&repo, &spec, &name);
    if gated {
        let merge_files = lock(&app.git.st)
            .repos
            .get(key)
            .map(|rt| rt.merge_files.clone())
            .unwrap_or_default();
        let changed = before.map_or_else(Vec::new, |b| b.changed(&repo, &merge_files));
        release(app, key, &spec, &repo, name.get(), &changed);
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
            Err(e.into())
        }
    }
}

pub(super) fn record_error(app: &AppState, key: &str, e: Option<&str>) {
    if let Some(rt) = lock(&app.git.st).repos.get_mut(key) {
        rt.error = e.map(str::to_owned);
    }
}

// -------------------------------------------------------------------- commands

pub(super) fn do_commit(app: &AppState, key: &str, message: &str) -> Result<String, Failure> {
    if message.trim().is_empty() {
        return Err(fail(UiErrorKind::Git, "the commit message is empty"));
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

pub(super) fn do_pull(app: &AppState, key: &str, message: Option<&str>) -> Result<String, Failure> {
    run_op(app, key, true, "pull", |r, spec, op| {
        // A backup repository is committed like the scheduler does before it pulls,
        // so local edits never block the pull (D41); shared ones refuse ("commit first").
        if spec.mode == Mode::Backup
            && !r.merge_in_progress()?
            && !r.status()?.dirty_tracked().is_empty()
        {
            r.commit_all(&yantt_ops::git::backup_message(), false)?;
        }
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

pub(super) fn do_push(app: &AppState, key: &str) -> Result<String, Failure> {
    run_op(app, key, false, "push", |r, _, _| {
        r.push()?;
        Ok("pushed".to_owned())
    })
}

pub(super) fn do_fetch(app: &AppState, key: &str) -> Result<String, Failure> {
    run_op(app, key, false, "fetch", |r, _, _| {
        r.fetch()?;
        Ok("fetched".to_owned())
    })
}

pub(super) fn do_mark(app: &AppState, key: &str, path: &str) -> Result<String, Failure> {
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

pub(super) fn do_complete(app: &AppState, key: &str, message: &str) -> Result<String, Failure> {
    if message.trim().is_empty() {
        return Err(fail(UiErrorKind::Git, "the commit message is empty"));
    }
    run_op(app, key, true, "merge", |r, _, _| {
        if !r.merge_in_progress()? {
            return Err(VcsError::Config("no merge in progress".into()));
        }
        r.complete_merge(message)?;
        Ok("merge committed".to_owned())
    })
}

pub(super) fn do_abort(app: &AppState, key: &str) -> Result<String, Failure> {
    run_op(app, key, true, "abort", |r, spec, _| {
        if !r.merge_in_progress()? {
            return Err(VcsError::Config("no merge in progress".into()));
        }
        // The abort puts the committed text back: whatever the user wrote in the
        // conflicted files is kept first.
        let kept = vault_root(app)
            .map(|root| keep_edits(app, key, &root, spec, r))
            .unwrap_or_default();
        r.abort_merge()?;
        for (note, copy) in kept {
            (app.emitter())(CoreEvent::Toast {
                message: format!(
                    "Merge aborted. Your edited text of {note} is kept in {} and in the recovery journal.",
                    copy.display()
                ),
            });
        }
        Ok("merge aborted".to_owned())
    })
}

/// Clones an Overleaf project. The token is handed to the credential helper and
/// appears in no event, error or log.
pub(super) fn do_overleaf_add(
    app: &AppState,
    url: &str,
    name: &str,
    token: &yantt_core_types::Secret,
) -> Result<String, Failure> {
    let root =
        vault_root(app).ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    if lock(&app.git.st).disabled {
        return Err(fail(
            UiErrorKind::Git,
            "git is not available (missing or too old)",
        ));
    }
    let _guard = match app.git.op_lock.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return Err(busy_error().into()),
    };
    let opts = app.git.overleaf_opts();
    let added = yantt_vcs::overleaf::add(&root, url, name, token.expose(), &opts)?;
    reload_map(app);
    refresh_status(app);
    if let Some(message) = &added.warning {
        (app.emitter())(CoreEvent::Toast {
            message: message.clone(),
        });
    }
    Ok(added.message())
}

pub(super) fn do_overleaf_push(
    app: &AppState,
    key: &str,
    message: &str,
) -> Result<String, Failure> {
    if message.trim().is_empty() {
        return Err(fail(UiErrorKind::Git, "the commit message is empty"));
    }
    // Only an Overleaf repository can be exported.
    if let Some(map) = lock(&app.git.st).map.as_ref() {
        map.pick(Some(key), Some(yantt_vcs::Kind::Overleaf))?;
    }
    run_op(app, key, true, "export", |r, _, op| {
        match yantt_vcs::overleaf::push_export(r, &[], message) {
            Ok(sha) => Ok(yantt_vcs::overleaf::pushed_message(sha.as_deref())),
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

/// `git init` in the notes folder (nothing happens when it already is a repository).
pub(super) fn do_init(app: &AppState) -> Result<(), Failure> {
    let root =
        vault_root(app).ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    if lock(&app.git.st).disabled {
        return Err(fail(
            UiErrorKind::Git,
            "git is not available (missing or too old)",
        ));
    }
    if !root.join(".git").exists() {
        Repo::new(app.git.runner(&root)).init()?;
    }
    reload_map(app);
    Ok(())
}

/// Sets `origin` of the notes folder's repository.
pub(super) fn do_set_remote(app: &AppState, url: &str) -> Result<(), Failure> {
    let root =
        vault_root(app).ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    if !root.join(".git").exists() {
        return Err(fail(
            UiErrorKind::Git,
            "the notes folder is not a git repository yet: initialise git first",
        ));
    }
    Repo::new(app.git.runner(&root)).set_remote(url)?;
    Ok(())
}

/// Sets the identity for one repository (repository-local config, never global).
pub(super) fn do_set_identity(
    app: &AppState,
    key: &str,
    name: &str,
    email: &str,
) -> Result<(), Failure> {
    let (repo, _, _) = repo_of(app, key).ok_or_else(|| {
        err(
            UiErrorKind::NotFound,
            format!("no repository {key:?} in this vault"),
        )
    })?;
    repo.set_identity(name, email)?;
    record_error(app, key, None);
    Ok(())
}

pub(super) fn enable_backup(app: &AppState) -> Result<(), UiError> {
    let root =
        vault_root(app).ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    // Re-detect: the folder may have been made a repository since the last look.
    reload_map(app);
    if !root.join(".git").exists() {
        return Err(err(
            UiErrorKind::Git,
            "the notes folder is not a git repository yet. Use \"Set up backup\" in the Git view, which creates it",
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

// ------------------------------------------------------------------- scheduler

/// Open documents under `key` with unsaved text (a journal file exists).
pub(super) fn has_dirty_docs(app: &AppState, key: &str) -> bool {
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
pub(super) fn backup(app: &AppState, key: &str) -> Result<String, Failure> {
    run_op(app, key, true, "backup", |r, _, op| {
        if r.merge_in_progress()? {
            // Markers must never be committed.
            return Ok("merge in progress".to_owned());
        }
        r.commit_all(&yantt_ops::git::backup_message(), false)?;
        if r.status()?.upstream.is_none() {
            // The first push sets the upstream (`push -u`); without a remote there is nothing to push to.
            if r.default_remote()?.is_none() || r.head_sha()?.is_none() {
                return Ok("committed".to_owned());
            }
            r.push()?;
            return Ok("backed up".to_owned());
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
pub(super) type DueRepo = (String, Mode, Option<Instant>, Option<Instant>, bool);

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
