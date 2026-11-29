//! The save gate: saves that arrive while git works on the work tree are queued and
//! replayed after it; watcher events are deferred; the UI is asked to flush first.

use super::*;

thread_local! {
    /// Set while queued saves are replayed on this thread.
    static REPLAYING: Cell<bool> = const { Cell::new(false) };
}

/// A save that arrived while git held the repository.
#[derive(Debug, Clone)]
pub(crate) struct QueuedSave {
    pub id: DocId,
    pub path: VaultPath,
    pub version: u64,
    pub base: ContentHash,
    pub force: bool,
    pub text: String,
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
            .map(yantt_vcs::RepoSpec::name)?;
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

pub(super) fn open_docs_under(app: &AppState, key: &str) -> Vec<(DocId, VaultPath)> {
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

pub(super) fn set_phase(app: &AppState, key: &str, phase: Phase) {
    if let Some(rt) = lock(&app.git.st).repos.get_mut(key) {
        rt.phase = phase;
    }
}

/// Asks the UI to flush the dirty documents under `key` and waits for the answer.
pub(super) fn flush(app: &AppState, key: &str) -> Result<(), UiError> {
    if open_docs_under(app, key).is_empty() {
        return Ok(());
    }
    let host = &app.git;
    let id = host.next_flush.fetch_add(1, Ordering::SeqCst);
    lock(&host.flushed).pending.insert(id);
    (app.emitter())(CoreEvent::GitFlushRequest {
        root: key.to_owned(),
        id,
    });
    let timeout = *lock(&host.flush_timeout);
    let (mut done, res) = host
        .flushed_cv
        .wait_timeout_while(lock(&host.flushed), timeout, |f| !f.done.contains(&id))
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    done.pending.remove(&id);
    done.done.remove(&id);
    drop(done);
    if res.timed_out() {
        return Err(err(
            UiErrorKind::Busy,
            "the editor did not save in time; the git operation was abandoned",
        ));
    }
    Ok(())
}

pub(super) fn flush_done(app: &AppState, id: u64) {
    let mut f = lock(&app.git.flushed);
    if f.pending.contains(&id) {
        f.done.insert(id);
        app.git.flushed_cv.notify_all();
    }
}

pub(super) fn replay(app: &AppState, q: QueuedSave) -> ReplayOutcome {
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
    outcome
}
