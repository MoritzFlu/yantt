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
//! (`gitFlushRequest` / `gitFlushDone`, 5 s) → run git with saves queued and watcher
//! events deferred → replay queued saves → mark conflicted documents → replay
//! deferred watcher events → re-check open documents (origin `git`) → refresh
//! the status.

mod conflict;
mod created;
pub(crate) use created::created_dates;
mod ops;
mod queue;
mod repo_cmds;
mod repo_move;
mod state;

#[allow(unused_imports)]
pub(crate) use conflict::*;
#[allow(unused_imports)]
pub(crate) use ops::*;
#[allow(unused_imports)]
pub(crate) use queue::*;
#[allow(unused_imports)]
pub(crate) use state::*;

use crate::state::{AppState, lock};
use crate::watch::WatchEvent;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yantt_core_types::{
    ChangeOrigin, Cmd, ContentHash, CoreEvent, DocId, GitRepoState, OriginKind, ReplayOutcome,
    Reply, UiError, UiErrorKind, VaultPath,
};
use yantt_ops::{OpsError, Response};
use yantt_vcs::repo::normalize_name;
use yantt_vcs::run::Kind as RunKind;
use yantt_vcs::{Git, Mode, PullOutcome, Repo, RepoMap, RepoSpec, RepoStatus, VcsError};

/// A backup repository is committed after this long without edits.
pub(crate) const IDLE: Duration = Duration::from_secs(5 * 60);
/// Shared repositories are fetched this often.
pub(crate) const FETCH_EVERY: Duration = Duration::from_secs(10 * 60);
/// How long the UI has to answer a `gitFlushRequest`.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(5);
/// Pause between the scheduler's looks at the clock.
const TICK: Duration = Duration::from_secs(15);
/// Quiet time after a watcher batch before the status is refreshed.
const STATUS_DEBOUNCE: Duration = Duration::from_millis(500);

/// Creates the runner for the repository at a path (tests give it an isolated
/// environment).
pub(crate) type GitFactory = Arc<dyn Fn(&Path) -> Git + Send + Sync>;

pub(super) fn busy_error() -> UiError {
    err(UiErrorKind::Busy, "git is busy with another operation")
}

pub(super) fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

/// A failed git operation, in the two forms its callers need: the error of the UI
/// commands and the error of the socket (CLI) requests. This is the one place that
/// classifies failures: git and configuration errors through
/// `yantt_ops::git::ops_error` (shared with the CLI's direct mode), the app's own
/// errors by their kind.
pub(super) struct Failure {
    pub(super) ui: UiError,
    pub(super) ops: OpsError,
}

impl From<VcsError> for Failure {
    fn from(e: VcsError) -> Self {
        let kind = match &e {
            VcsError::IdentityMissing(_) => UiErrorKind::Identity,
            VcsError::Io(_) | VcsError::Spawn(_) => UiErrorKind::Io,
            _ => UiErrorKind::Git,
        };
        Self {
            ui: err(kind, yantt_ops::git::describe(&e)),
            ops: yantt_ops::git::ops_error(&e),
        }
    }
}

impl From<UiError> for Failure {
    fn from(ui: UiError) -> Self {
        let msg = ui.message.clone();
        let ops = match ui.kind {
            UiErrorKind::Io | UiErrorKind::Busy | UiErrorKind::Internal => OpsError::Io { msg },
            _ => OpsError::Invalid { msg },
        };
        Self { ui, ops }
    }
}

/// An error of the app itself (no repository, busy, empty message, ...).
pub(super) fn fail(kind: UiErrorKind, message: impl Into<String>) -> Failure {
    err(kind, message).into()
}

pub(super) fn vault_root(app: &AppState) -> Option<PathBuf> {
    lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
}

/// Commands of the UI.
pub(crate) fn handle_cmd(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    if let Cmd::GitFlushDone { id } = cmd {
        flush_done(app, id);
        return Ok(Reply::Ok);
    }
    if let Cmd::OverleafFolder { name } = cmd {
        return Ok(Reply::OverleafFolder {
            folder: yantt_vcs::overleaf::folder_for(&name),
        });
    }
    if vault_root(app).is_none() {
        return Err(err(UiErrorKind::NoVault, "no notes folder is open"));
    }
    ensure_map(app);
    if repo_cmds::is_repo_cmd(&cmd) {
        return repo_cmds::handle(app, cmd);
    }
    match cmd {
        Cmd::GitStatus => {
            reload_map(app);
            refresh_status(app);
        }
        Cmd::GitEnableBackup => {
            enable_backup(app)?;
            refresh_status(app);
        }
        Cmd::GitInit => {
            do_init(app).map_err(|f| f.ui)?;
            refresh_status(app);
        }
        Cmd::GitSetRemote { url } => {
            do_set_remote(app, &url).map_err(|f| f.ui)?;
            refresh_status(app);
        }
        Cmd::GitSetIdentity { root, name, email } => {
            do_set_identity(app, &normalize_name(&root), &name, &email).map_err(|f| f.ui)?;
            refresh_status(app);
        }
        Cmd::GitCommit { root, message } => {
            drop(do_commit(app, &normalize_name(&root), &message).map_err(|f| f.ui)?)
        }
        Cmd::GitPull { root, message } => {
            drop(do_pull(app, &normalize_name(&root), message.as_deref()).map_err(|f| f.ui)?)
        }
        Cmd::GitPush { root } => drop(do_push(app, &normalize_name(&root)).map_err(|f| f.ui)?),
        Cmd::GitFetch { root } => drop(do_fetch(app, &normalize_name(&root)).map_err(|f| f.ui)?),
        Cmd::GitMarkResolved { root, path } => {
            drop(do_mark(app, &normalize_name(&root), &path).map_err(|f| f.ui)?)
        }
        Cmd::GitCompleteMerge { root, message } => {
            drop(do_complete(app, &normalize_name(&root), &message).map_err(|f| f.ui)?)
        }
        Cmd::GitAbortMerge { root } => {
            drop(do_abort(app, &normalize_name(&root)).map_err(|f| f.ui)?)
        }
        Cmd::OverleafAdd { url, name, token } => {
            drop(do_overleaf_add(app, &url, &name, &token).map_err(|f| f.ui)?);
        }
        Cmd::OverleafPush { root, message } => {
            drop(do_overleaf_push(app, &normalize_name(&root), &message).map_err(|f| f.ui)?);
        }
        _ => return Err(err(UiErrorKind::Internal, "not a git command")),
    }
    Ok(Reply::GitStatus {
        repos: lock(&app.git.st).states(),
    })
}

/// The repository a request names (or the only one, or the only one of `kind`);
/// the repository map decides, like in the CLI's direct mode.
fn pick_repo(
    app: &AppState,
    repo: Option<&str>,
    kind: Option<yantt_vcs::Kind>,
) -> Result<String, Failure> {
    let st = lock(&app.git.st);
    let map = st
        .map
        .as_ref()
        .ok_or_else(|| fail(UiErrorKind::NoVault, "this vault has no git repository"))?;
    Ok(map.pick(repo, kind)?.name())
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
            let k = pick_repo(app, repo.as_deref(), None).map_err(|f| f.ops)?;
            do_commit(app, &k, &message).map_err(|f| f.ops)?
        }
        R::GitPull { repo } => {
            let k = pick_repo(app, repo.as_deref(), None).map_err(|f| f.ops)?;
            do_pull(app, &k, None).map_err(|f| f.ops)?
        }
        R::GitPush { repo } => {
            let k = pick_repo(app, repo.as_deref(), None).map_err(|f| f.ops)?;
            do_push(app, &k).map_err(|f| f.ops)?
        }
        R::OverleafAdd { url, name, token } => {
            do_overleaf_add(app, &url, name.as_deref().unwrap_or(""), &token).map_err(|f| f.ops)?
        }
        R::OverleafPush { repo, message } => {
            let k = pick_repo(app, repo.as_deref(), Some(yantt_vcs::Kind::Overleaf))
                .map_err(|f| f.ops)?;
            do_overleaf_push(app, &k, &message).map_err(|f| f.ops)?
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

#[cfg(test)]
mod tests;
