//! Moving the folder of a nested repository (`Cmd::RepoMove`), e.g. an Overleaf
//! clone whose folder is the project id.
//!
//! Data safety comes first: everything is checked before anything changes, the
//! destination is excluded from the vault's backup before the folder appears there,
//! and every failure after the rename moves the folder back. If even that fails,
//! the user is told where the files are; nothing is ever deleted. Under the
//! operation lock and the vault lock the steps are: rename, compare-and-swap write
//! of `.notes.toml`, retarget of the open notes.

use super::*;
use std::io;

/// Injected failures (tests only; never set otherwise).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum Fault {
    /// The rename fails.
    Rename,
    /// Someone writes `.notes.toml` between the rename and the write.
    NotesChanged,
    /// Like `NotesChanged`, and the rename back fails too.
    NotesChangedAndRenameBack,
    /// The move takes a while after the rename.
    SlowAfterRename,
}

/// The one seam of the fault injection: always `false` outside tests.
fn fault_is(f: Fault) -> bool {
    #[cfg(test)]
    {
        fault::get() == Some(f)
    }
    #[cfg(not(test))]
    {
        let _ = f;
        false
    }
}

fn bad(m: impl Into<String>) -> UiError {
    err(UiErrorKind::InvalidPath, m)
}

fn injected() -> io::Error {
    io::Error::other("injected failure")
}

/// Checks the destination `to` of repository `key` without changing anything; its
/// normalised vault-relative form.
fn check_dest(
    root: &Path,
    from_abs: &Path,
    key: &str,
    to: &str,
    nested: &[PathBuf],
) -> Result<String, UiError> {
    let to = VaultPath::from_rel(to.trim())
        .map_err(|e| bad(format!("{to:?} is not a folder in the notes folder: {e}")))?
        .as_str()
        .to_owned();
    if to == key {
        return Err(bad(format!("{key} is there already")));
    }
    if to.starts_with(&format!("{key}/")) {
        return Err(bad("a repository cannot move into itself"));
    }
    if to
        .split('/')
        .any(|c| c == ".git" || c == ".trash" || c.starts_with(".yantt"))
    {
        return Err(bad(format!(
            "{to} is inside a folder the app or git keeps for itself"
        )));
    }
    for n in nested {
        let n = n.to_string_lossy();
        if n != key && (to == n || to.starts_with(&format!("{n}/"))) {
            return Err(bad(format!("{to} is inside the repository {n}")));
        }
    }
    let to_abs = root.join(&to);
    if std::fs::symlink_metadata(&to_abs).is_ok() {
        return Err(bad(format!("{to} exists already")));
    }
    // Every existing parent must be a real folder (no symlink leads elsewhere), and
    // the nearest one on the same file system (a rename, never a copy).
    let mut nearest = root.to_path_buf();
    let mut p = root.to_path_buf();
    let parts: Vec<&str> = to.split('/').collect();
    for c in &parts[..parts.len() - 1] {
        p.push(c);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(bad(format!(
                    "{} is a symbolic link; choose a folder without one",
                    p.strip_prefix(root).unwrap_or(&p).display()
                )));
            }
            Ok(m) if !m.is_dir() => {
                return Err(bad(format!(
                    "{} is a file",
                    p.strip_prefix(root).unwrap_or(&p).display()
                )));
            }
            Ok(_) => nearest.clone_from(&p),
            Err(_) => break,
        }
    }
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
    if dev(&nearest) != dev(from_abs) {
        return Err(bad(format!(
            "{to} is on another file system; the folder can only be renamed, not copied"
        )));
    }
    Ok(to)
}

/// Makes the missing parents of `to_abs`; the ones it made, outermost first.
fn make_parents(root: &Path, to_abs: &Path) -> io::Result<Vec<PathBuf>> {
    let mut made = Vec::new();
    let Some(parent) = to_abs.parent() else {
        return Ok(made);
    };
    let mut missing: Vec<&Path> = parent
        .ancestors()
        .take_while(|a| *a != root && !a.exists())
        .collect();
    missing.reverse();
    for d in missing {
        if let Err(e) = std::fs::create_dir(d) {
            remove_made(&made);
            return Err(e);
        }
        made.push(d.to_path_buf());
    }
    Ok(made)
}

/// Removes folders [`make_parents`] made (only if still empty).
fn remove_made(made: &[PathBuf]) {
    for d in made.iter().rev() {
        let _ = std::fs::remove_dir(d);
    }
}

/// Moves the runtime state of repository `key` to `to` and loads the new map.
fn rekey(app: &AppState, root: &Path, backup: bool, key: &str, to: &str) {
    let map = RepoMap::load(root, backup);
    let mut st = lock(&app.git.st);
    if let Some(mut rt) = st.repos.remove(key) {
        rt.spec.path = PathBuf::from(to);
        // A status read of the old folder in between failed; it says nothing.
        rt.error = None;
        st.repos.insert(to.to_owned(), rt);
    }
    match map {
        Ok(m) => st.map = Some(m),
        Err(e) => eprintln!("yantt: cannot reload .notes.toml after the move: {e}"),
    }
}

/// A checked move of repository `key` to `to`.
struct Move {
    root: PathBuf,
    key: String,
    to: String,
    from_abs: PathBuf,
    to_abs: PathBuf,
    /// The nested repositories before the move.
    nested: Vec<PathBuf>,
    /// The vault has a backup repository (its exclude file names the nested ones).
    backup: bool,
}

/// What the steps before the rename changed, to be undone if the move fails.
struct Undo<'a> {
    m: &'a Move,
    made: Vec<PathBuf>,
}

impl Undo<'_> {
    fn run(&self) {
        remove_made(&self.made);
        if self.m.backup
            && let Err(e) = yantt_vcs::exclude::update(&self.m.root, &self.m.nested)
        {
            eprintln!("yantt: cannot restore .git/info/exclude: {e}");
        }
    }
}

/// Checks everything that needs no lock: the repository, its folder and `to`.
fn plan(app: &AppState, key: &str, to: &str) -> Result<Move, UiError> {
    let root =
        vault_root(app).ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    if key.is_empty() {
        return Err(bad("the notes folder itself cannot be moved here"));
    }
    let (nested, backup) = {
        let st = lock(&app.git.st);
        if st.disabled {
            return Err(err(
                UiErrorKind::Git,
                "git is not available (missing or too old)",
            ));
        }
        let map = st
            .map
            .as_ref()
            .ok_or_else(|| err(UiErrorKind::NotFound, "this vault has no repositories"))?;
        if !st.repos.contains_key(key) {
            return Err(err(
                UiErrorKind::NotFound,
                format!("no repository {key:?} in this vault"),
            ));
        }
        (
            map.nested_paths()
                .into_iter()
                .chain(map.skipped().iter().cloned())
                .collect::<Vec<_>>(),
            map.repos().iter().any(|r| r.path.as_os_str().is_empty()),
        )
    };
    let from_abs = root.join(key);
    match std::fs::symlink_metadata(&from_abs) {
        Ok(m) if m.is_dir() => {}
        _ => return Err(bad(format!("{key} is not a folder"))),
    }
    if !std::fs::symlink_metadata(from_abs.join(".git")).is_ok_and(|m| m.is_dir()) {
        return Err(bad(format!(
            "{key} is a linked worktree or submodule (its .git is a file); move it with git worktree move"
        )));
    }
    let to = check_dest(&root, &from_abs, key, to, &nested)?;
    if backup {
        let tracked = app
            .git
            .runner(&root)
            .run_text(&["ls-files", "--", &to], RunKind::Local)
            .map_err(|e| err(UiErrorKind::Git, e.to_string()))?;
        if !tracked.is_empty() {
            return Err(bad(format!(
                "the notes folder's backup has files under {to}; choose another folder"
            )));
        }
    }
    Ok(Move {
        to_abs: root.join(&to),
        root,
        key: key.to_owned(),
        to,
        from_abs,
        nested,
        backup,
    })
}

/// Under the operation lock: refuses while the repository merges or is busy, a job
/// runs or one of its open notes has unsaved changes; saves the others first.
fn check_idle(app: &AppState, m: &Move) -> Result<(), UiError> {
    let key = m.key.as_str();
    {
        let st = lock(&app.git.st);
        let rt = st
            .repos
            .get(key)
            .ok_or_else(|| err(UiErrorKind::NotFound, format!("no repository {key:?}")))?;
        if rt.merging || !rt.conflicts.is_empty() {
            return Err(err(
                UiErrorKind::Git,
                format!("{key} has a merge in progress; complete or abort it first"),
            ));
        }
        if rt.phase != Phase::Free {
            return Err(busy_error());
        }
    }
    if app.runner.list().iter().any(|j| {
        matches!(
            j.state,
            yantt_core_types::JobState::Queued | yantt_core_types::JobState::Running
        )
    }) {
        return Err(err(
            UiErrorKind::Busy,
            "a job is running; move the repository when it has ended",
        ));
    }
    flush(app, key)?;
    let open = open_docs_under(app, key);
    let dir = app.journal_dir();
    let _io = lock(&app.journal_io);
    if let Some((_, p)) = open
        .iter()
        .find(|(_, p)| crate::journal::read(&dir, &m.root, p).is_some())
    {
        return Err(err(
            UiErrorKind::Busy,
            format!("{} has unsaved changes; save or close it first", p.as_str()),
        ));
    }
    Ok(())
}

/// `.notes.toml` as it is and with the new path, checked in memory.
fn notes_texts(m: &Move) -> Result<(String, String), UiError> {
    let old = std::fs::read_to_string(m.root.join(yantt_config::notes::NOTES_FILE))
        .map_err(|e| err(UiErrorKind::Io, format!(".notes.toml: {e}")))?;
    let new = yantt_config::notes::set_repo_path(&old, &m.key, &m.to)
        .and_then(|t| yantt_config::notes::parse(&t).map(|_| t))
        .map_err(|e| err(UiErrorKind::Io, format!(".notes.toml: {e}")))?;
    Ok((old, new))
}

/// Keeps both folders out of the vault's backup and makes the parents of `to`.
fn prepare(m: &Move) -> Result<Undo<'_>, UiError> {
    if m.backup {
        let mut both = m.nested.clone();
        both.push(PathBuf::from(&m.to));
        yantt_vcs::exclude::update(&m.root, &both).map_err(|e| {
            err(
                UiErrorKind::Io,
                format!("cannot update .git/info/exclude: {e}"),
            )
        })?;
    }
    let mut undo = Undo {
        m,
        made: Vec::new(),
    };
    match make_parents(&m.root, &m.to_abs) {
        Ok(made) => undo.made = made,
        Err(e) => {
            undo.run();
            return Err(err(
                UiErrorKind::Io,
                format!("cannot make the folders of {}: {e}", m.to),
            ));
        }
    }
    Ok(undo)
}

/// How [`rename_and_write`] failed.
enum Failed {
    /// The rename failed; nothing moved.
    Rename(io::Error),
    /// `.notes.toml` could not be written (`why`); `back` is the rename back.
    Notes { why: String, back: io::Result<()> },
}

/// Renames the folder and writes `.notes.toml` (compare and swap against `old`);
/// if the write fails the folder moves back. The caller holds the vault lock.
fn rename_and_write(m: &Move, old: &str, new: &str) -> Result<(), Failed> {
    if fault_is(Fault::Rename) {
        return Err(Failed::Rename(injected()));
    }
    std::fs::rename(&m.from_abs, &m.to_abs).map_err(Failed::Rename)?;
    if fault_is(Fault::SlowAfterRename) {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    if fault_is(Fault::NotesChanged) || fault_is(Fault::NotesChangedAndRenameBack) {
        let f = m.root.join(yantt_config::notes::NOTES_FILE);
        let _ = std::fs::write(&f, format!("{old}# someone else\n"));
    }
    let Err(e) = yantt_vcs::notes_file::replace_notes(&m.root, old, new) else {
        return Ok(());
    };
    let back = if fault_is(Fault::NotesChangedAndRenameBack) {
        Err(injected())
    } else {
        std::fs::rename(&m.to_abs, &m.from_abs)
    };
    Err(Failed::Notes {
        why: e.to_string(),
        back,
    })
}

/// Undoes what is left after `f` (the vault lock is released) and says what
/// happened. If even the rename back failed, both paths stay excluded, nothing is
/// deleted and the user is told where the files are.
fn roll_back(app: &AppState, undo: &Undo<'_>, f: Failed) -> UiError {
    let (key, to) = (&undo.m.key, &undo.m.to);
    match f {
        Failed::Rename(e) => {
            undo.run();
            err(UiErrorKind::Io, format!("cannot move {key} to {to}: {e}"))
        }
        Failed::Notes { why, back: Ok(()) } => {
            undo.run();
            err(UiErrorKind::Io, format!("{key} was not moved: {why}"))
        }
        Failed::Notes { why, back: Err(e2) } => {
            let message = format!(
                "Moving {key} to {to} failed and moving it back failed too ({e2}). \
                 The files are in {to}, but .notes.toml still names {key} ({why}). \
                 Nothing was deleted: move the folder back to {key} by hand."
            );
            (app.emitter())(CoreEvent::Toast {
                message: message.clone(),
            });
            err(UiErrorKind::Io, message)
        }
    }
}

/// Points the open notes under the old folder at the new one.
fn retarget_open(g: &mut crate::state::Inner, m: &Move) -> Vec<(DocId, VaultPath, VaultPath)> {
    let prefix = format!("{}/", m.key);
    let mut moved = Vec::new();
    if let Some(v) = g.vault.as_mut().filter(|v| v.root() == m.root) {
        for p in v.open_paths() {
            let Some(rest) = p.as_str().strip_prefix(&prefix) else {
                continue;
            };
            let Ok(np) = VaultPath::from_rel(&format!("{}/{rest}", m.to)) else {
                continue;
            };
            for id in v.docs_at(&p) {
                v.retarget(id, np.clone());
                moved.push((id, p.clone(), np.clone()));
            }
        }
    }
    moved
}

/// Moves repository `key` to `to` (see the module documentation).
pub(super) fn repo_move(app: &AppState, key: &str, to: &str) -> Result<Reply, UiError> {
    let m = plan(app, key, to)?;
    let op = match app.git.op_lock.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return Err(busy_error()),
    };
    check_idle(app, &m)?;
    let (old, new) = notes_texts(&m)?;
    let undo = prepare(&m)?;

    // No socket or UI operation runs until the index and the map know the new place
    // (one queued with the old path would make that folder again).
    let host = app.index_host();
    let pause = host.as_deref().map(crate::indexer::IndexHost::pause_ops);
    // No save may land in the old place between the rename and the retarget.
    let moved = {
        let mut g = lock(&app.inner);
        rename_and_write(&m, &old, &new).map(|()| retarget_open(&mut g, &m))
    }
    .map_err(|f| roll_back(app, &undo, f))?;
    // The repository's runtime state (fetch and backup times, kept files) follows
    // under its new key before the lock is released, so a status refresh or a git
    // command never runs against the old key once the folder has moved.
    rekey(app, &m.root, m.backup, &m.key, &m.to);
    drop(op);

    {
        let dir = app.journal_dir();
        let seen = crate::journal::seen_dir(&app.state_file);
        let _io = lock(&app.journal_io);
        for (_, f, t) in &moved {
            crate::journal::rekey(&dir, &m.root, f, t);
            crate::journal::rekey_seen(&seen, &m.root, f, t);
        }
    }
    let new_paths: Vec<VaultPath> = moved.iter().map(|(_, _, t)| t.clone()).collect();
    crate::origin::record(app, &m.root, &new_paths, &crate::socket::Caller::local());
    if let Some(host) = &host
        && let Some(index) = host.index()
    {
        crate::socket::after_events(
            Some(app),
            host,
            &index,
            &[WatchEvent::Renamed {
                from: m.from_abs.clone(),
                to: m.to_abs.clone(),
            }],
            Some(&crate::socket::Caller::local()),
        );
    }
    reload_map(app);
    drop(pause);
    refresh_status(app);
    let emit = app.emitter();
    for (id, _, path) in moved {
        emit(CoreEvent::DocMoved { id, path });
    }
    emit(CoreEvent::RepoMoved {
        from: m.key.clone(),
        to: m.to.clone(),
    });
    Ok(Reply::GitStatus {
        repos: lock(&app.git.st).states(),
    })
}

#[cfg(test)]
pub(crate) mod fault {
    use super::Fault;
    use std::cell::Cell;

    thread_local! {
        static FAULT: Cell<Option<Fault>> = const { Cell::new(None) };
    }

    pub(crate) fn set_fault(f: Option<Fault>) {
        FAULT.set(f);
    }

    pub(super) fn get() -> Option<Fault> {
        FAULT.get()
    }
}
