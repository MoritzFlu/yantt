//! Adds a git repository to a vault: clone, register in `.notes.toml`, hide it
//! from the vault's own backup. [`crate::overleaf::add`] is a thin wrapper.
//!
//! The clone goes to a marked staging folder `<vault>/.yantt/staging/repo-<id>/`
//! (never visible to the watcher, the index or the vault's backup). Only when it
//! is complete and excluded from the vault's backup is it renamed to its
//! destination, which is never replaced if it exists. A failure removes the
//! staging folder and nothing else.
//!
//! Never prompts: a token comes from the caller and goes to a credential
//! helper through stdin (see [`crate::cred`]).

use crate::cred::{self, Helper};
use crate::repo::RepoMap;
use crate::run::{Git, Kind as GitKind};
use crate::sparse::{apply_selection, list_folders};
use crate::{Kind, Mode, VcsError, exclude};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use yantt_config::notes::{self, RepoEntry};

/// Options of [`add`]; the default is the production behaviour.
#[derive(Clone)]
pub struct Opts {
    /// Makes the git runner for a directory.
    pub git: Arc<dyn Fn(&Path) -> Git + Send + Sync>,
    /// The credential helper (`None`: detect libsecret, else the store file).
    pub helper: Option<Helper>,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            git: Arc::new(|p: &Path| Git::new(p)),
            helper: None,
        }
    }
}

/// A token and the scope it is valid for.
pub struct Auth<'a> {
    /// Where the credential helper offers the token.
    pub target: cred::Target,
    /// The token (the password for git; never logged).
    pub token: &'a str,
}

/// What to add.
pub struct AddSpec<'a> {
    /// The clone URL.
    pub url: &'a str,
    /// Destination relative to the vault (checked by the caller to be a plain
    /// relative path; [`add`] refuses an existing one).
    pub dest_rel: &'a str,
    /// Optional token for an https remote.
    pub auth: Option<Auth<'a>>,
    /// Mode of the new repository.
    pub mode: Mode,
    /// Kind of the new repository.
    pub kind: Kind,
    /// Folders recorded in `.notes.toml` (`None`: no folder selection).
    pub folders: Option<&'a [String]>,
}

/// How a prepared clone is registered ([`finish`]).
pub struct FinishSpec<'a> {
    /// Destination relative to the vault.
    pub dest_rel: &'a str,
    /// Mode of the new repository.
    pub mode: Mode,
    /// Kind of the new repository.
    pub kind: Kind,
    /// The folders to check out and record (`None` or empty: everything).
    pub folders: Option<&'a [String]>,
}

impl AddSpec<'_> {
    /// The [`FinishSpec`] of this add.
    pub fn finish_spec(&self) -> FinishSpec<'_> {
        FinishSpec {
            dest_rel: self.dest_rel,
            mode: self.mode,
            kind: self.kind,
            folders: self.folders,
        }
    }
}

/// What [`add`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    /// Repo path relative to the vault.
    pub path: String,
    /// Warning to show to the user (plaintext token store).
    pub warning: Option<String>,
}

fn cfg(m: impl Into<String>) -> VcsError {
    VcsError::Config(m.into())
}

/// Whether a failure means "the remote did not accept our credentials".
pub fn is_auth_error(e: &VcsError) -> bool {
    matches!(e, VcsError::Git(g) if {
        let s = g.stderr_tail.to_lowercase();
        s.contains("authentication failed") || s.contains("401")
    })
}

/// Checks a clone URL: `https://`, `http://`, `ssh://`, `git://`, `file://`, an
/// scp-like `user@host:path` or an absolute path. Anything else is refused,
/// notably git's `ext::` and other remote-helper forms (`helper::address`) that
/// can run programs, and anything that could be read as an option.
///
/// # Errors
/// [`VcsError::Config`] saying what is accepted.
pub fn check_url(url: &str) -> Result<(), VcsError> {
    let u = url.trim();
    let scheme = ["https://", "http://", "ssh://", "git://", "file://"]
        .iter()
        .any(|p| u.starts_with(p) && u.len() > p.len());
    let scp = u.split_once(':').is_some_and(|(host, path)| {
        let (user, h) = host.rsplit_once('@').unwrap_or(("git", host));
        !path.is_empty()
            && !path.starts_with(':')
            && !path.starts_with("//")
            && !user.is_empty()
            && !h.is_empty()
            && !h.starts_with('-')
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@'))
    });
    let abs = u.starts_with('/') && u.len() > 1;
    if scheme && has_password(u) {
        return Err(cfg(
            "the address must not contain a password: leave it out and use the token field",
        ));
    }
    if u != url
        || u.contains(|c: char| c.is_control() || c.is_whitespace())
        || u.starts_with('-')
        || !(scheme || scp || abs)
    {
        return Err(cfg(
            "not a git address: use https://host/path, ssh://host/path, user@host:path, file:///path or an absolute path",
        ));
    }
    Ok(())
}

/// Whether the authority of a `scheme://` address has `user:password@`.
fn has_password(u: &str) -> bool {
    let rest = u.split_once("://").map_or("", |(_, r)| r);
    let authority = rest.split('/').next().unwrap_or("");
    authority
        .rsplit_once('@')
        .is_some_and(|(info, _)| info.contains(':'))
}

/// A destination folder as the user gives it, checked and normalised: inside the
/// vault, no `..`, no hidden folder (`.git`, `.yantt`, ...).
///
/// # Errors
/// [`VcsError::Config`] naming the problem.
pub fn check_dest_rel(rel: &str) -> Result<String, VcsError> {
    let t = rel.trim().trim_end_matches('/');
    let t = t.strip_prefix("./").unwrap_or(t);
    let ok = !t.is_empty()
        && t.len() <= 240
        && !t.contains(|c: char| c.is_control())
        && Path::new(t).components().all(
            |c| matches!(c, std::path::Component::Normal(n) if !n.to_string_lossy().starts_with('.')),
        )
        && !t.contains("//");
    if !ok {
        return Err(cfg(format!(
            "{rel:?} is not a folder inside the notes folder (no '..', no hidden folders)"
        )));
    }
    Ok(t.to_owned())
}

/// Adds what to do about a failed clone over ssh: without an agent key the
/// login fails (YANTT never asks for a passphrase), an unknown host is refused.
pub fn explain_clone_error(url: &str, e: VcsError) -> VcsError {
    let ssh = url.starts_with("ssh://") || (!url.contains("://") && !url.starts_with('/'));
    let VcsError::Git(g) = &e else { return e };
    if !ssh {
        return e;
    }
    let low = g.stderr_tail.to_lowercase();
    if low.contains("permission denied") {
        return cfg(
            "ssh could not log in: the key is not loaded (run ssh-add in a terminal), or this address needs https with a token",
        );
    }
    if low.contains("host key verification failed") {
        return cfg(
            "ssh does not know this host yet: connect once in a terminal (ssh host) to accept its key, then try again",
        );
    }
    e
}

/// Rewrites `<root>/.notes.toml` with `edit` (old text in, new text out) through
/// a temp file, and checks that the result loads as a repository map; on failure
/// the old text is restored.
pub(crate) fn edit_notes(
    root: &Path,
    edit: impl FnOnce(&str) -> Result<String, String>,
) -> Result<(), VcsError> {
    let file = root.join(".notes.toml");
    let old = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let new = edit(&old).map_err(|e| cfg(format!(".notes.toml: {e}")))?;
    let tmp = root.join(".notes.toml.yantt-tmp");
    std::fs::write(&tmp, &new)?;
    std::fs::rename(&tmp, &file)?;
    if let Err(e) = RepoMap::load(root, false) {
        // Never leave a broken configuration behind.
        if old.is_empty() {
            let _ = std::fs::remove_file(&file);
        } else {
            std::fs::write(&file, old)?;
        }
        return Err(e);
    }
    Ok(())
}

/// Appends a `[[repo]]` table to `<root>/.notes.toml` (see [`edit_notes`]).
pub(crate) fn append_entry(root: &Path, entry: &RepoEntry) -> Result<(), VcsError> {
    edit_notes(root, |t| notes::append_repo(t, entry))
}

/// Records the folder selection of the repository `rel` in `.notes.toml`
/// (`None`: everything; see [`edit_notes`]).
///
/// # Errors
/// No such entry, an unwritable file or a result that does not load.
pub fn set_entry_folders(
    root: &Path,
    rel: &str,
    folders: Option<&[String]>,
) -> Result<(), VcsError> {
    edit_notes(root, |t| notes::set_repo_folders(t, rel, folders))
}

/// Staging folders live below `<vault>/.yantt/staging/`.
pub const STAGING_DIR: &str = ".yantt/staging";
const MARKER: &str = ".yantt-staging";
const CLONE_DIR: &str = "repo";

/// A staging folder of ours: `<vault>/.yantt/staging/repo-<id>/` with a marker
/// file and the clone in `repo/`.
#[derive(Debug)]
pub struct Staging {
    dir: PathBuf,
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{:x}{:x}{:x}",
        t,
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_hexdigit())
}

impl Staging {
    /// Creates a fresh staging folder with its marker.
    ///
    /// # Errors
    /// File system errors.
    pub fn create(vault: &Path) -> Result<Self, VcsError> {
        let base = vault.join(STAGING_DIR);
        std::fs::create_dir_all(&base)?;
        let dir = base.join(format!("repo-{}", new_id()));
        std::fs::create_dir(&dir)?;
        std::fs::write(dir.join(MARKER), "yantt staging folder: safe to delete\n")?;
        Ok(Self { dir })
    }

    /// Opens the staging folder of an id from [`Staging::id`].
    ///
    /// # Errors
    /// A malformed id, or no such staging folder of ours.
    pub fn open(vault: &Path, id: &str) -> Result<Self, VcsError> {
        if !valid_id(id) {
            return Err(cfg("bad staging id"));
        }
        let dir = vault.join(STAGING_DIR).join(format!("repo-{id}"));
        if !is_ours(&dir) {
            return Err(cfg("no such staging folder"));
        }
        Ok(Self { dir })
    }

    /// The id to hand to the caller (see [`Staging::open`]).
    pub fn id(&self) -> String {
        self.dir
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("repo-"))
            .unwrap_or_default()
            .to_owned()
    }

    /// Where the clone goes.
    pub fn clone_dir(&self) -> PathBuf {
        self.dir.join(CLONE_DIR)
    }

    /// Removes the staging folder, after checking again that it is ours.
    pub fn remove(self) {
        remove_ours(&self.dir);
    }
}

/// A real directory (no symlink) that holds our marker file.
fn is_ours(dir: &Path) -> bool {
    let is_dir = dir
        .symlink_metadata()
        .map(|m| m.file_type().is_dir())
        .unwrap_or(false);
    is_dir
        && dir
            .join(MARKER)
            .symlink_metadata()
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
}

fn remove_ours(dir: &Path) {
    if is_ours(dir) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Removes every staging folder of ours (those with the marker): leftovers of a
/// crashed run. Folders without the marker are left alone.
pub fn sweep_staging(vault: &Path) {
    let base = vault.join(STAGING_DIR);
    let Ok(rd) = std::fs::read_dir(&base) else {
        return;
    };
    for e in rd.flatten() {
        let is_staging = e.file_name().to_string_lossy().starts_with("repo-");
        if is_staging {
            remove_ours(&e.path());
        }
    }
}

/// `rename(from, to)` that never replaces an existing `to`.
fn rename_noreplace(from: &Path, to: &Path) -> Result<(), VcsError> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(rustix::io::Errno::EXIST) => Err(cfg(format!("{} already exists", to.display()))),
        // The file system cannot do it atomically: check, then rename.
        Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS) => {
            if to.symlink_metadata().is_ok() {
                return Err(cfg(format!("{} already exists", to.display())));
            }
            Ok(std::fs::rename(from, to)?)
        }
        Err(e) => Err(std::io::Error::from(e).into()),
    }
}

fn check_dest(vault: &Path, rel: &str) -> Result<PathBuf, VcsError> {
    let dest = vault.join(rel);
    if dest.symlink_metadata().is_ok() {
        return Err(cfg(format!("{rel} already exists")));
    }
    if RepoMap::load(vault, false)?
        .repos()
        .iter()
        .any(|r| r.path == Path::new(rel))
    {
        return Err(cfg(format!("{rel} is already a repository of this vault")));
    }
    Ok(dest)
}

/// Keeps `.yantt/` and the nested repositories (and `extra`) out of the vault's
/// own `git add -A`; a no-op if the vault has no `.git`.
fn update_exclude(vault: &Path, extra: Option<&str>) -> Result<(), VcsError> {
    if !vault.join(".git").is_dir() {
        return Ok(());
    }
    let mut nested = RepoMap::load(vault, true)?.nested_paths();
    if let Some(e) = extra {
        nested.push(PathBuf::from(e));
    }
    exclude::update(vault, &nested)?;
    Ok(())
}

/// Flags of a clone whose folder selection comes later: no file contents until
/// the selection is known, nothing checked out, cone-mode sparse checkout.
const PARTIAL_FLAGS: [&str; 3] = ["--filter=blob:none", "--no-checkout", "--sparse"];

/// A finished clone in a staging folder, not yet in the vault.
#[derive(Debug)]
pub struct Prepared {
    staging: Staging,
    helper: Option<Helper>,
    warning: Option<String>,
    target: Option<cred::Target>,
    partial: bool,
    selected: bool,
}

impl Prepared {
    /// The staging folder.
    pub fn staging(&self) -> &Staging {
        &self.staging
    }

    /// The git runner on the staged clone.
    pub fn git(&self, opts: &Opts) -> Git {
        (opts.git)(&self.staging.clone_dir())
    }

    /// The warning to show to the user (a token stored as plain text).
    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    /// Sets the staged clone up: the credential helper for later fetches, then
    /// (partial clones) the folder selection and the checkout, which download
    /// the files. Nothing is in the vault yet, and no lock is needed. [`finish`]
    /// does this itself if it has not been done.
    ///
    /// # Errors
    /// A folder that is not in the repository, cancellation, git failure. The
    /// caller then [discards](Prepared::discard) the clone.
    pub fn select(&mut self, folders: Option<&[String]>, opts: &Opts) -> Result<(), VcsError> {
        let clone = self.staging.clone_dir();
        if let (Some(h), Some(t)) = (&self.helper, &self.target) {
            cred::configure(&(opts.git)(&clone), h, t)?;
        }
        if self.partial {
            apply_selection(&(opts.git)(&clone), folders.unwrap_or(&[]))?;
            (opts.git)(&clone).run(&["checkout", "-q"], GitKind::Clone, None)?;
        }
        self.selected = true;
        Ok(())
    }

    /// The top-level folders of a partial clone ([`list_folders`]).
    ///
    /// # Errors
    /// See [`list_folders`].
    pub fn folders(&self, opts: &Opts) -> Result<Vec<String>, VcsError> {
        list_folders(&self.git(opts), "")
    }

    /// Removes the staging folder (so does dropping the value).
    pub fn discard(self) {
        drop(self);
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        remove_ours(&self.staging.dir);
    }
}

/// Clones `spec.url` into a staging folder of `vault`. `partial`: a blobless
/// clone with nothing checked out, so that its folders can be listed
/// ([`Prepared::folders`]) and chosen in [`finish`] (`spec.folders`) before any
/// file content is downloaded; needs git 2.35. Nothing outside
/// `<vault>/.yantt/staging` changes; a failure removes the staging folder.
///
/// # Errors
/// An existing or registered destination, git too old, an empty repository,
/// cancellation, git or file system failure.
pub fn prepare(
    vault: &Path,
    spec: &AddSpec,
    partial: bool,
    opts: &Opts,
) -> Result<Prepared, VcsError> {
    check_dest(vault, spec.dest_rel)?;
    if partial {
        crate::run::require_sparse(crate::run::check_version()?)?;
    }
    let runner = (opts.git)(vault);
    let mut helper = None;
    let mut warning = None;
    if let Some(a) = &spec.auth {
        let h = match &opts.helper {
            Some(h) => h.clone(),
            None => {
                let store = cred::default_store_path()
                    .ok_or_else(|| cfg("cannot find a state directory for the token"))?;
                cred::detect(&runner, store)
            }
        };
        warning = h.is_plaintext().then(|| cred::PLAINTEXT_WARNING.to_owned());
        cred::approve(&runner, &h, &a.target, a.token)?;
        helper = Some(h);
    }
    // `.yantt/` must be excluded before anything is written below it.
    update_exclude(vault, None)?;
    let staging = Staging::create(vault)?;
    let hargs = match (&helper, &spec.auth) {
        (Some(h), Some(a)) => cred::helper_args(h, &a.target),
        _ => Vec::new(),
    };
    let mut args: Vec<&str> = hargs.iter().map(String::as_str).collect();
    let dest_s = staging.clone_dir().display().to_string();
    args.extend(["clone", "-q"]);
    if partial {
        args.extend(PARTIAL_FLAGS);
    }
    args.extend(["--", spec.url, &dest_s]);
    let kind = if partial {
        GitKind::Clone
    } else {
        GitKind::Network
    };
    if let Err(e) = runner.run(&args, kind, None) {
        staging.remove();
        if is_auth_error(&e)
            && let (Some(h), Some(a)) = (&helper, &spec.auth)
        {
            let _ = cred::reject(&runner, h, &a.target);
        }
        return Err(explain_clone_error(spec.url, e));
    }
    let prepared = Prepared {
        staging,
        helper,
        warning,
        target: spec.auth.as_ref().map(|a| a.target.clone()),
        partial,
        selected: false,
    };
    if partial && let Err(e) = list_folders(&prepared.git(opts), "") {
        // An empty repository: nothing to select. Fail early, with the reason.
        prepared.discard();
        return Err(e);
    }
    Ok(prepared)
}

/// Moves the staged clone to its destination and registers it: folders
/// selected and checked out ([`Prepared::select`], unless done), destination
/// excluded from the vault's backup, renamed (never replacing anything),
/// `.notes.toml` entry appended. On failure everything is undone and the
/// staging folder removed. Callers that need a lock take it around this call;
/// the long download is in [`Prepared::select`].
///
/// # Errors
/// An existing or registered destination, a bad folder, git or file system
/// failure.
pub fn finish(
    vault: &Path,
    mut prepared: Prepared,
    spec: &FinishSpec,
    opts: &Opts,
) -> Result<Added, VcsError> {
    let rel = spec.dest_rel;
    if !prepared.selected
        && let Err(e) = prepared.select(spec.folders, opts)
    {
        prepared.discard();
        return Err(e);
    }
    let warning = prepared.warning.clone();
    let clone = prepared.staging.clone_dir();
    let mut made: Vec<PathBuf> = Vec::new();
    let mut moved = false;
    let mut excluded = false;
    let mut step = || -> Result<(), VcsError> {
        let dest = check_dest(vault, rel)?;
        // Exclude first: the folder must never show up unexcluded in the vault.
        excluded = true;
        update_exclude(vault, Some(rel))?;
        let mut missing = Vec::new();
        let mut cur = dest.parent();
        while let Some(p) = cur {
            if p == vault || p.exists() {
                break;
            }
            missing.push(p.to_path_buf());
            cur = p.parent();
        }
        missing.reverse();
        // Recorded first: a create_dir_all that fails half-way leaves some of them.
        made = missing;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        rename_noreplace(&clone, &dest)?;
        moved = true;
        append_entry(
            vault,
            &RepoEntry {
                path: rel.to_owned(),
                mode: spec.mode,
                kind: spec.kind,
                folders: spec.folders.map(<[String]>::to_vec),
            },
        )?;
        Ok(())
    };
    let result = step();
    if let Err(e) = result {
        if moved {
            // Our own clone goes back to staging; if that fails it stays where it is.
            // The exclude entry stays too: the folder is still there, and without
            // the entry the vault's backup would commit a nested repository.
            if std::fs::rename(vault.join(rel), &clone).is_err() {
                return Err(e);
            }
        }
        if excluded {
            let _ = update_exclude(vault, None);
        }
        for d in made.iter().rev() {
            let _ = std::fs::remove_dir(d);
        }
        return Err(e);
    }
    Ok(Added {
        path: rel.to_owned(),
        warning,
    })
}

/// Clones `spec.url` into `<vault>/<spec.dest_rel>` and registers it in
/// `.notes.toml` ([`prepare`], then [`finish`]).
///
/// # Errors
/// An existing or registered path, git or file system failure. Overleaf
/// repositories map a refused access to [`VcsError::PremiumRequired`]. A failed
/// clone leaves nothing behind.
pub fn add(vault: &Path, spec: &AddSpec, opts: &Opts) -> Result<Added, VcsError> {
    let prepared = prepare(vault, spec, false, opts)?;
    finish(vault, prepared, &spec.finish_spec(), opts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::Repo;
    use crate::test_util::Sandbox;

    struct Fx {
        sb: Arc<Sandbox>,
        vault: PathBuf,
        remote: String,
        root: Repo,
        opts: Opts,
    }

    /// A vault that is a backup repository, and a bare remote with `a/x.md`,
    /// `b/y.md` and `top.md`.
    fn fx() -> Fx {
        let sb = Arc::new(Sandbox::new());
        let remote = sb.bare("remote.git");
        let seed = sb.clone_of(&remote, "seed");
        for f in ["a/x.md", "b/y.md", "top.md"] {
            let p = seed.git().path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "text\n").unwrap();
        }
        seed.commit_all("init", false).unwrap();
        seed.git()
            .run(&["push", "-u", "origin", "HEAD"], GitKind::Network, None)
            .unwrap();
        let vault = sb.dir.path().join("vault");
        let root = sb.init_at(&vault);
        std::fs::write(vault.join("note.md"), "n\n").unwrap();
        let s2 = Arc::clone(&sb);
        let opts = Opts {
            git: Arc::new(move |p: &Path| s2.git(p)),
            helper: None,
        };
        Fx {
            sb,
            vault,
            remote,
            root,
            opts,
        }
    }

    fn spec<'a>(url: &'a str, rel: &'a str) -> AddSpec<'a> {
        AddSpec {
            url,
            dest_rel: rel,
            auth: None,
            mode: Mode::Shared,
            kind: Kind::Plain,
            folders: None,
        }
    }

    fn tracked(r: &Repo) -> Vec<String> {
        r.git()
            .run_text(&["ls-files"], GitKind::Local)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn add_registers_and_the_backup_never_sees_it() {
        let f = fx();
        let added = add(&f.vault, &spec(&f.remote, "repos/proj"), &f.opts).unwrap();
        assert_eq!(added.path, "repos/proj");
        assert!(f.vault.join("repos/proj/a/x.md").is_file());
        assert!(f.vault.join("repos/proj/.git").is_dir());
        let map = RepoMap::load(&f.vault, true).unwrap();
        assert!(
            map.repos()
                .iter()
                .any(|r| r.path == Path::new("repos/proj") && r.mode == Mode::Shared)
        );
        // I2: the vault's own backup commits the note, not the nested repository.
        f.root.commit_all("backup", false).unwrap();
        assert_eq!(tracked(&f.root), [".notes.toml", "note.md"]);
        // The staging folder is gone.
        let left = std::fs::read_dir(f.vault.join(STAGING_DIR))
            .unwrap()
            .count();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_staged_clone_is_invisible_to_the_backup() {
        let f = fx();
        let p = prepare(&f.vault, &spec(&f.remote, "proj"), false, &f.opts).unwrap();
        assert!(p.staging().clone_dir().join("a/x.md").is_file());
        f.root.commit_all("backup", false).unwrap();
        assert_eq!(tracked(&f.root), ["note.md"]);
        assert!(!f.vault.join("proj").exists());
        let id = p.staging().id();
        assert!(Staging::open(&f.vault, &id).is_ok());
        p.discard();
        assert!(Staging::open(&f.vault, &id).is_err());
        assert!(!f.vault.join(".notes.toml").exists());
    }

    #[test]
    fn an_existing_destination_is_never_touched() {
        let f = fx();
        std::fs::create_dir(f.vault.join("proj")).unwrap();
        std::fs::write(f.vault.join("proj/mine.txt"), "keep\n").unwrap();
        assert!(add(&f.vault, &spec(&f.remote, "proj"), &f.opts).is_err());
        assert_eq!(
            std::fs::read_to_string(f.vault.join("proj/mine.txt")).unwrap(),
            "keep\n"
        );
        // The destination appears between prepare and finish: refused, intact.
        let s = spec(&f.remote, "late");
        let p = prepare(&f.vault, &s, false, &f.opts).unwrap();
        std::fs::create_dir(f.vault.join("late")).unwrap();
        std::fs::write(f.vault.join("late/mine.txt"), "keep\n").unwrap();
        assert!(finish(&f.vault, p, &s.finish_spec(), &f.opts).is_err());
        assert_eq!(
            std::fs::read_to_string(f.vault.join("late/mine.txt")).unwrap(),
            "keep\n"
        );
        assert!(!f.vault.join("late/.git").exists());
        assert!(!f.vault.join(".notes.toml").exists());
        assert_eq!(
            std::fs::read_dir(f.vault.join(STAGING_DIR))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn a_failed_clone_leaves_nothing_behind() {
        let f = fx();
        let bad = format!("{}-missing", f.remote);
        assert!(add(&f.vault, &spec(&bad, "deep/er/proj"), &f.opts).is_err());
        assert!(!f.vault.join("deep").exists());
        assert!(!f.vault.join(".notes.toml").exists());
        assert_eq!(
            std::fs::read_dir(f.vault.join(STAGING_DIR))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn a_failed_registration_is_undone() {
        let f = fx();
        // `.notes.toml.yantt-tmp` is a directory: appending the entry fails.
        std::fs::create_dir(f.vault.join(".notes.toml.yantt-tmp")).unwrap();
        let e = add(&f.vault, &spec(&f.remote, "deep/proj"), &f.opts);
        assert!(e.is_err());
        assert!(!f.vault.join("deep").exists());
        assert_eq!(
            std::fs::read_dir(f.vault.join(STAGING_DIR))
                .unwrap()
                .count(),
            0
        );
        let ex = std::fs::read_to_string(f.vault.join(".git/info/exclude")).unwrap();
        assert!(!ex.contains("/deep/proj/"), "{ex}");
    }

    #[test]
    fn sweep_removes_only_marked_staging_folders() {
        let f = fx();
        let mine = Staging::create(&f.vault).unwrap();
        let theirs = f.vault.join(STAGING_DIR).join("repo-unmarked");
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join("data"), "x").unwrap();
        let other = f.vault.join(STAGING_DIR).join("notes");
        std::fs::create_dir_all(&other).unwrap();
        let dir = mine.clone_dir().parent().unwrap().to_path_buf();
        sweep_staging(&f.vault);
        assert!(!dir.exists());
        assert!(theirs.join("data").is_file());
        assert!(other.is_dir());
        assert!(Staging::open(&f.vault, "../x").is_err());
        let _ = &f.sb;
    }

    #[test]
    fn folders_are_recorded_and_changed_with_comments_kept() {
        let f = fx();
        std::fs::write(f.vault.join(".notes.toml"), "# mine\n").unwrap();
        let folders = vec!["a".to_owned(), "we\"ird".to_owned()];
        let mut s = spec(&f.remote, "proj");
        s.folders = Some(&folders);
        add(&f.vault, &s, &f.opts).unwrap();
        let text = std::fs::read_to_string(f.vault.join(".notes.toml")).unwrap();
        assert!(text.starts_with("# mine\n"), "{text}");
        let map = RepoMap::load(&f.vault, false).unwrap();
        assert_eq!(map.repos()[0].folders.as_deref(), Some(&folders[..]));
        set_entry_folders(&f.vault, "proj", None).unwrap();
        let text = std::fs::read_to_string(f.vault.join(".notes.toml")).unwrap();
        assert!(text.starts_with("# mine\n") && !text.contains("folders"));
        // An unknown entry: refused, file unchanged.
        assert!(set_entry_folders(&f.vault, "nope", Some(&folders)).is_err());
        assert_eq!(
            std::fs::read_to_string(f.vault.join(".notes.toml")).unwrap(),
            text
        );
    }

    fn partial_spec<'a>(f: &'a Fx, folders: &'a [String]) -> AddSpec<'a> {
        let mut s = spec(&f.remote, "repos/proj");
        s.folders = Some(folders);
        s
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_partial_clone_lists_folders_and_checks_out_only_the_chosen_ones() {
        let f = fx();
        let folders = strs(&["a"]);
        let s = partial_spec(&f, &folders);
        let p = prepare(&f.vault, &s, true, &f.opts).unwrap();
        // Nothing checked out yet, but the folders are known.
        assert_eq!(p.folders(&f.opts).unwrap(), ["a", "b"]);
        assert!(!p.staging().clone_dir().join("a").exists());
        let added = finish(&f.vault, p, &s.finish_spec(), &f.opts).unwrap();
        assert_eq!(added.path, "repos/proj");
        let dest = f.vault.join("repos/proj");
        assert!(dest.join("a/x.md").is_file() && dest.join("top.md").is_file());
        assert!(!dest.join("b").exists());
        let map = RepoMap::load(&f.vault, true).unwrap();
        assert_eq!(
            map.repos().last().unwrap().folders.as_deref(),
            Some(&folders[..])
        );
        // The repository itself is clean and the vault's backup ignores it.
        let r = Repo::new((f.opts.git)(&dest));
        assert!(r.status().unwrap().is_clean());
        f.root.commit_all("backup", false).unwrap();
        assert_eq!(tracked(&f.root), [".notes.toml", "note.md"]);
    }

    #[test]
    fn no_selection_checks_everything_out() {
        let f = fx();
        for folders in [Some(Vec::new()), None] {
            let rel = if folders.is_some() { "p1" } else { "p2" };
            let mut s = spec(&f.remote, rel);
            s.folders = folders.as_deref();
            let p = prepare(&f.vault, &s, true, &f.opts).unwrap();
            finish(&f.vault, p, &s.finish_spec(), &f.opts).unwrap();
            assert!(f.vault.join(rel).join("b/y.md").is_file(), "{rel}");
            assert!(f.vault.join(rel).join("a/x.md").is_file(), "{rel}");
        }
    }

    #[test]
    fn a_bad_selection_fails_and_leaves_nothing() {
        let f = fx();
        for bad in [
            strs(&["nope"]),
            strs(&["../x"]),
            strs(&[".git"]),
            strs(&["/abs"]),
            strs(&["a//b"]),
            strs(&["a", ""]),
            // A file is not a folder.
            strs(&["top.md"]),
        ] {
            let s = partial_spec(&f, &bad);
            let p = prepare(&f.vault, &s, true, &f.opts).unwrap();
            assert!(
                finish(&f.vault, p, &s.finish_spec(), &f.opts).is_err(),
                "{bad:?}"
            );
            assert!(!f.vault.join("repos").exists(), "{bad:?}");
            assert!(!f.vault.join(".notes.toml").exists(), "{bad:?}");
            assert_eq!(
                std::fs::read_dir(f.vault.join(STAGING_DIR))
                    .unwrap()
                    .count(),
                0
            );
        }
    }

    #[test]
    fn folder_names_are_literal() {
        let f = fx();
        let seed = f.sb.clone_of(&f.remote, "seed2");
        std::fs::create_dir_all(seed.git().path().join("q*")).unwrap();
        std::fs::write(seed.git().path().join("q*/z.md"), "z\n").unwrap();
        std::fs::create_dir_all(seed.git().path().join("qq")).unwrap();
        std::fs::write(seed.git().path().join("qq/w.md"), "w\n").unwrap();
        seed.commit_all("more", false).unwrap();
        seed.git().run(&["push"], GitKind::Network, None).unwrap();
        let folders = strs(&["q*"]);
        let s = partial_spec(&f, &folders);
        let p = prepare(&f.vault, &s, true, &f.opts).unwrap();
        finish(&f.vault, p, &s.finish_spec(), &f.opts).unwrap();
        assert!(f.vault.join("repos/proj/q*/z.md").is_file());
        assert!(!f.vault.join("repos/proj/qq").exists());
    }

    #[test]
    fn an_empty_repository_is_reported_not_cloned() {
        let f = fx();
        let empty = f.sb.bare("empty.git");
        let e = prepare(&f.vault, &spec(&empty, "p"), true, &f.opts).unwrap_err();
        assert!(e.to_string().contains("no commits"), "{e}");
        assert_eq!(
            std::fs::read_dir(f.vault.join(STAGING_DIR))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn cancelling_leaves_nothing() {
        use std::sync::atomic::AtomicBool;
        let f = fx();
        let flag = Arc::new(AtomicBool::new(true));
        let s2 = Arc::clone(&f.sb);
        let opts = Opts {
            git: Arc::new(move |p: &Path| s2.git(p).cancel_on(Arc::clone(&flag))),
            helper: None,
        };
        let e = add(&f.vault, &spec(&f.remote, "deep/p"), &opts).unwrap_err();
        assert_eq!(e, VcsError::Cancelled);
        assert!(!f.vault.join("deep").exists());
        assert!(!f.vault.join(".notes.toml").exists());
        assert_eq!(
            std::fs::read_dir(f.vault.join(STAGING_DIR))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn urls_are_checked() {
        for ok in [
            "https://github.com/u/r.git",
            "http://h/x",
            "ssh://git@h/x",
            "git@github.com:u/r.git",
            "git@h:/srv/x.git",
            "https://user@h/x",
            "h:path/x",
            "file:///tmp/x",
            "/srv/git/x.git",
        ] {
            assert!(check_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "ext::sh -c touch /tmp/x",
            "ext::sh",
            "-oProxyCommand=x",
            "--upload-pack=x",
            "https://h/x y",
            " https://h/x",
            "https://",
            "fd::3",
            "rel/path",
            "x",
            "a@b:",
            "a\nb@h:x",
            "transport::addr",
            // A password in the address would end up in .git/config and in logs.
            "https://user:secret@h/x",
            "http://:secret@h/x",
            "ssh://u:p@h/x",
            "h:",
            "@h:x",
            "git@:x",
            "-h:path",
            "a@-h:path",
            "h:://x",
            "ext::",
            "https://h/x\0",
        ] {
            assert!(check_url(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_password_in_the_address_points_to_the_token_field() {
        let e = check_url("https://u:p@h/x").unwrap_err().to_string();
        assert!(e.contains("token"), "{e}");
    }

    #[test]
    fn a_failure_while_making_parents_removes_the_ones_made() {
        let f = fx();
        let s = spec(&f.remote, "x/placeholder");
        let p = prepare(&f.vault, &s, false, &f.opts).unwrap();
        // `x` can be made, the next component is too long for the file system.
        let rel = format!("x/{}/z", "y".repeat(300));
        let spec = FinishSpec {
            dest_rel: &rel,
            mode: Mode::Shared,
            kind: Kind::Plain,
            folders: None,
        };
        assert!(finish(&f.vault, p, &spec, &f.opts).is_err());
        assert!(!f.vault.join("x").exists());
        assert!(!f.vault.join(".notes.toml").exists());
    }

    #[test]
    fn a_failed_notes_edit_restores_the_file_as_it_was() {
        let f = fx();
        let old = "# mine\n[todo]\ndir = \"t\"\n";
        std::fs::write(f.vault.join(".notes.toml"), old).unwrap();
        // Valid TOML, but not a repository map: the old text must come back.
        let e = edit_notes(&f.vault, |t| {
            Ok(format!("{t}[[repo]]\npath = \"nope\"\nmode = \"shared\"\n"))
        });
        assert!(e.is_err());
        assert_eq!(
            std::fs::read_to_string(f.vault.join(".notes.toml")).unwrap(),
            old
        );
        // Without a file before, none remains.
        std::fs::remove_file(f.vault.join(".notes.toml")).unwrap();
        let e = edit_notes(&f.vault, |t| {
            Ok(format!("{t}[[repo]]\npath = \"nope\"\nmode = \"shared\"\n"))
        });
        assert!(e.is_err());
        assert!(!f.vault.join(".notes.toml").exists());
    }

    #[test]
    fn destinations_are_checked() {
        assert_eq!(check_dest_rel(" repos/a/ ").unwrap(), "repos/a");
        assert_eq!(check_dest_rel("./x").unwrap(), "x");
        for bad in [
            "",
            ".",
            "..",
            "../x",
            "/abs",
            ".git",
            "a/.yantt/b",
            "a//b",
            ".hidden",
            "a/../b",
        ] {
            assert!(check_dest_rel(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ssh_failures_say_what_to_do() {
        let g = |s: &str| {
            VcsError::Git(crate::GitError {
                code: Some(128),
                stderr_tail: s.into(),
                timed_out: false,
                subcommand: "clone".into(),
            })
        };
        let e = explain_clone_error("git@h:x", g("git@h: Permission denied (publickey)."));
        assert!(e.to_string().contains("ssh-add"), "{e}");
        let e = explain_clone_error("ssh://h/x", g("Host key verification failed."));
        assert!(e.to_string().contains("accept its key"), "{e}");
        // https and unrelated failures stay as they are.
        let e = explain_clone_error("https://h/x", g("Permission denied"));
        assert!(matches!(e, VcsError::Git(_)));
        let e = explain_clone_error("git@h:x", g("fatal: repository not found"));
        assert!(matches!(e, VcsError::Git(_)));
    }
}
