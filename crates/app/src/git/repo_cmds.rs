//! Commands that add a git repository to the vault and change its folder
//! selection (the repository dialog).
//!
//! Adding is two jobs on the runner. `repoPrepare` clones into a staging folder
//! below `.yantt/` (nothing appears in the vault) and reports the folders;
//! `repoFinish` downloads the chosen folders and places the clone, holding the
//! operation lock only while it is moved into the vault and registered. Both can
//! be cancelled. A clone that waits for the dialog is a [`Pending`] entry;
//! dropping it removes its staging folder.

use super::*;
use yantt_core_types::{GitMetadata, GitMode};
use yantt_vcs::repo_add::{self, AddSpec, Auth, FinishSpec};
use yantt_vcs::{cred, sparse};

/// Clones waiting for `repoFinish` at the same time.
const MAX_PENDING: usize = 4;
/// How long a finishing job waits for another git operation to end.
const LOCK_WAIT: Duration = Duration::from_secs(60);

/// A prepared clone and what it was prepared for.
pub(in crate::git) struct Pending {
    pub(in crate::git) prepared: repo_add::Prepared,
    pub(in crate::git) dest: String,
    pub(in crate::git) root: PathBuf,
}

/// Keeps a prepared clone for `repoFinish`, unless the job was cancelled: then
/// the clone is dropped (its staging folder removed) and `false` returned. The
/// flag is looked at before and after the insert, so a cancel that arrives
/// meanwhile cannot leave a clone nobody knows about.
pub(in crate::git) fn store_pending(
    app: &AppState,
    id: &str,
    pending: Pending,
    cancel: &AtomicBool,
) -> bool {
    if cancel.load(Ordering::SeqCst) {
        return false;
    }
    lock(&app.git.pending).insert(id.to_owned(), pending);
    if cancel.load(Ordering::SeqCst) {
        drop(lock(&app.git.pending).remove(id));
        return false;
    }
    true
}

/// Whether `cmd` is handled here.
pub(super) fn is_repo_cmd(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::RepoPrepare { .. }
            | Cmd::RepoFinish { .. }
            | Cmd::RepoDiscard { .. }
            | Cmd::RepoFolders { .. }
            | Cmd::RepoSetFolders { .. }
            | Cmd::RepoEdit { .. }
            | Cmd::RepoMove { .. }
    )
}

fn ui(kind: UiErrorKind, m: impl Into<String>) -> UiError {
    err(kind, m)
}

/// The message of a failed job.
fn msg(e: VcsError) -> String {
    yantt_ops::git::describe(&e)
}

fn vcs_ui(e: &VcsError) -> UiError {
    let kind = match e {
        VcsError::Io(_) | VcsError::Spawn(_) => UiErrorKind::Io,
        VcsError::Config(_) | VcsError::Blocked(_) | VcsError::GitTooOld { .. } => UiErrorKind::Git,
        _ => UiErrorKind::Git,
    };
    ui(kind, yantt_ops::git::describe(e))
}

/// The options of an add whose git commands stop when `cancel` is raised.
fn add_opts(app: &AppState, cancel: &Arc<AtomicBool>) -> repo_add::Opts {
    let git: GitFactory = lock(&app.git.factory)
        .clone()
        .unwrap_or_else(|| Arc::new(|p: &Path| Git::new(p)));
    let flag = Arc::clone(cancel);
    repo_add::Opts {
        git: Arc::new(move |p: &Path| git(p).cancel_on(Arc::clone(&flag))),
        helper: None,
    }
}

fn check_ready(app: &AppState) -> Result<PathBuf, UiError> {
    let root =
        vault_root(app).ok_or_else(|| ui(UiErrorKind::NoVault, "no notes folder is open"))?;
    if lock(&app.git.st).disabled {
        return Err(ui(
            UiErrorKind::Git,
            "git is not available (missing or too old)",
        ));
    }
    Ok(root)
}

fn submit(
    app: &AppState,
    title: &str,
    task: impl FnOnce(u32, Arc<AtomicBool>) -> Result<(), String> + Send + 'static,
) -> Result<Reply, UiError> {
    let id = app
        .runner
        .submit_task("repo", title, Box::new(task))
        .map_err(|e| ui(UiErrorKind::Busy, e.to_string()))?;
    Ok(Reply::JobStarted { id })
}

/// Waits up to [`LOCK_WAIT`] for the operation lock, giving up when `cancel` is
/// raised. Ordinary git operations fail at once when another one runs; a job
/// that has already done its download may wait for its turn instead.
fn wait_op_lock<'a>(
    app: &'a AppState,
    cancel: &AtomicBool,
) -> Result<std::sync::MutexGuard<'a, ()>, String> {
    let start = Instant::now();
    loop {
        match app.git.op_lock.try_lock() {
            Ok(g) => return Ok(g),
            Err(std::sync::TryLockError::Poisoned(p)) => return Ok(p.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                if cancel.load(Ordering::SeqCst) {
                    return Err("cancelled".to_owned());
                }
                if start.elapsed() > LOCK_WAIT {
                    return Err("git is busy with another operation; try again".to_owned());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Handles the commands of [`is_repo_cmd`].
pub(super) fn handle(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    match cmd {
        Cmd::RepoPrepare { url, dest, token } => prepare(app, url, &dest, token),
        Cmd::RepoFinish {
            prepare,
            mode,
            folders,
            metadata,
        } => finish(app, &prepare, mode, &folders, metadata),
        Cmd::RepoDiscard { prepare } => {
            drop(lock(&app.git.pending).remove(&prepare));
            Ok(Reply::Ok)
        }
        Cmd::RepoFolders { root } => repo_folders(app, &normalize_name(&root)),
        Cmd::RepoSetFolders { root, folders } => set_folders(app, &normalize_name(&root), folders),
        Cmd::RepoMove { root, to } => super::repo_move::repo_move(app, &normalize_name(&root), &to),
        Cmd::RepoEdit {
            root,
            expect_mode,
            expect_metadata,
            mode,
            metadata,
        } => edit(
            app,
            &normalize_name(&root),
            (expect_mode, expect_metadata),
            (mode, metadata),
        ),
        _ => Err(ui(UiErrorKind::Internal, "not a repository command")),
    }
}

fn prepare(
    app: &AppState,
    url: String,
    dest: &str,
    token: Option<yantt_core_types::Secret>,
) -> Result<Reply, UiError> {
    let root = check_ready(app)?;
    repo_add::check_url(&url).map_err(|e| vcs_ui(&e))?;
    let dest = repo_add::check_dest_rel(dest).map_err(|e| vcs_ui(&e))?;
    let target = match &token {
        Some(_) => Some(cred::Target::https(&url).map_err(|e| vcs_ui(&e))?),
        None => None,
    };
    if root.join(&dest).symlink_metadata().is_ok() {
        return Err(ui(UiErrorKind::Git, format!("{dest} already exists")));
    }
    if let Some(map) = lock(&app.git.st).map.as_ref()
        && map
            .repo_for(Path::new(&dest))
            .is_some_and(|r| !r.path.as_os_str().is_empty())
    {
        return Err(ui(
            UiErrorKind::Git,
            format!("{dest} is inside another repository of this vault"),
        ));
    }
    if lock(&app.git.pending).len() >= MAX_PENDING {
        return Err(ui(
            UiErrorKind::Busy,
            "several clones are waiting: finish or close those dialogs first",
        ));
    }
    let Some(me) = app.self_ref.upgrade() else {
        return Err(ui(UiErrorKind::Internal, "the application is closing"));
    };
    let title = format!("Clone {url}");
    submit(app, &title, move |job, cancel| {
        let opts = add_opts(&me, &cancel);
        let spec = AddSpec {
            url: &url,
            dest_rel: &dest,
            auth: token.as_ref().zip(target).map(|(t, target)| Auth {
                target,
                token: t.expose(),
            }),
            mode: Mode::Shared,
            kind: yantt_vcs::Kind::Plain,
            folders: None,
        };
        let prepared = repo_add::prepare(&root, &spec, true, &opts).map_err(msg)?;
        let folders = prepared.folders(&opts).map_err(msg)?;
        let warning = prepared.warning().map(str::to_owned);
        let id = prepared.staging().id();
        let pending = Pending {
            prepared,
            dest,
            root,
        };
        if !store_pending(&me, &id, pending, &cancel) {
            return Err("cancelled".to_owned());
        }
        (me.emitter())(CoreEvent::RepoPrepared {
            job,
            prepare: id,
            folders,
            warning,
        });
        Ok(())
    })
}

fn finish(
    app: &AppState,
    prepare: &str,
    mode: GitMode,
    folders: &[String],
    metadata: Option<GitMetadata>,
) -> Result<Reply, UiError> {
    check_ready(app)?;
    let folders = sparse::check_folders(folders).map_err(|e| vcs_ui(&e))?;
    let Some(me) = app.self_ref.upgrade() else {
        return Err(ui(UiErrorKind::Internal, "the application is closing"));
    };
    let Some(Pending {
        mut prepared,
        dest,
        root,
    }) = lock(&app.git.pending).remove(prepare)
    else {
        return Err(ui(
            UiErrorKind::NotFound,
            "this clone is gone: start adding the repository again",
        ));
    };
    let mode = Mode::from(mode);
    submit(app, &format!("Add {dest}"), move |job, cancel| {
        let opts = add_opts(&me, &cancel);
        let folders = (!folders.is_empty()).then_some(&folders[..]);
        // The download: no lock, the vault is not touched.
        prepared.select(folders, &opts).map_err(msg)?;
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".to_owned());
        }
        let spec = FinishSpec {
            dest_rel: &dest,
            mode,
            kind: yantt_vcs::Kind::Plain,
            folders,
            metadata: metadata.map(Into::into),
        };
        let guard = wait_op_lock(&me, &cancel)?;
        let added = repo_add::finish(&root, prepared, &spec, &opts);
        drop(guard);
        let added = added.map_err(msg)?;
        reload_map(&me);
        refresh_status(&me);
        if let Some(message) = added.warning {
            (me.emitter())(CoreEvent::Toast { message });
        }
        (me.emitter())(CoreEvent::RepoAdded {
            job,
            path: added.path,
        });
        Ok(())
    })
}

fn repo_folders(app: &AppState, key: &str) -> Result<Reply, UiError> {
    check_ready(app)?;
    let (repo, spec, _) = repo_of(app, key).ok_or_else(|| {
        ui(
            UiErrorKind::NotFound,
            format!("no repository {key:?} in this vault"),
        )
    })?;
    if spec.path.as_os_str().is_empty() {
        return Err(ui(
            UiErrorKind::Git,
            "the notes folder itself has no folder selection",
        ));
    }
    let folders = sparse::list_folders(repo.git(), "").map_err(|e| vcs_ui(&e))?;
    let selected = sparse::current_selection(repo.git()).map_err(|e| vcs_ui(&e))?;
    Ok(Reply::RepoFolders { folders, selected })
}

fn set_folders(app: &AppState, key: &str, folders: Vec<String>) -> Result<Reply, UiError> {
    let root = check_ready(app)?;
    let folders = sparse::check_folders(&folders).map_err(|e| vcs_ui(&e))?;
    let Some((_, spec, _)) = repo_of(app, key) else {
        return Err(ui(
            UiErrorKind::NotFound,
            format!("no repository {key:?} in this vault"),
        ));
    };
    if spec.path.as_os_str().is_empty() {
        return Err(ui(
            UiErrorKind::Git,
            "the notes folder itself has no folder selection",
        ));
    }
    let Some(me) = app.self_ref.upgrade() else {
        return Err(ui(UiErrorKind::Internal, "the application is closing"));
    };
    let key = key.to_owned();
    submit(app, &format!("Folders of {key}"), move |_, cancel| {
        let r = run_op(&me, &key, true, "folders", |r, spec, _| {
            let git = r.git().clone().cancel_on(Arc::clone(&cancel));
            sparse::set_sparse(&root, &spec.name(), &git, &folders)
        });
        reload_map(&me);
        emit_states(&me, true);
        r.map_err(|f| f.ui.message)
    })
}

/// Changes mode and metadata level of a nested repository (see `Cmd::RepoEdit`).
fn edit(
    app: &AppState,
    key: &str,
    expect: (GitMode, GitMetadata),
    want: (GitMode, GitMetadata),
) -> Result<Reply, UiError> {
    let root = check_ready(app)?;
    let Some((_, spec, _)) = repo_of(app, key) else {
        return Err(ui(
            UiErrorKind::NotFound,
            format!("no repository {key:?} in this vault"),
        ));
    };
    if spec.path.as_os_str().is_empty() {
        return Err(ui(
            UiErrorKind::Git,
            "the notes folder's own backup is set in Settings → Git",
        ));
    }
    if spec.kind == yantt_vcs::Kind::Overleaf && want.0 == GitMode::Backup {
        return Err(ui(
            UiErrorKind::Git,
            "an Overleaf project is not backed up automatically; push it with Overleaf: Push",
        ));
    }
    let _guard = match app.git.op_lock.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return Err(super::busy_error()),
    };
    // Compare with the file as it is now, not the cached map.
    let now = yantt_config::notes::load(&root)
        .map_err(|e| ui(UiErrorKind::Io, format!(".notes.toml: {e}")))?;
    let entry = now.repos.iter().find(|r| r.path == key).ok_or_else(|| {
        ui(
            UiErrorKind::NotFound,
            format!("no [[repo]] entry for {key:?}"),
        )
    })?;
    let cur = (
        GitMode::from(entry.mode),
        GitMetadata::from(entry.metadata_level()),
    );
    if cur != expect {
        return Err(ui(
            UiErrorKind::StaleVersion,
            format!("the configuration of {key} was changed meanwhile; open the dialog again"),
        ));
    }
    yantt_vcs::notes_file::set_entry_config(
        &root,
        key,
        (want.0 != cur.0).then(|| want.0.into()),
        (want.1 != cur.1 || (entry.metadata.is_none() && want.0 != cur.0)).then(|| want.1.into()),
    )
    .map_err(|e| vcs_ui(&e))?;
    drop(_guard);
    reload_map(app);
    refresh_status(app);
    Ok(Reply::GitStatus {
        repos: lock(&app.git.st).states(),
    })
}
