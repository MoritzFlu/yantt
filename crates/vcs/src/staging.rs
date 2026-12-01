//! Staging folders: where a clone lives until it is complete, excluded from the
//! vault's backup and ready to be moved into place (see [`crate::repo_add`]).

use crate::VcsError;
use std::path::{Path, PathBuf};

fn cfg(m: impl Into<String>) -> VcsError {
    VcsError::Config(m.into())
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
        self.remove_in_place();
    }

    /// [`Staging::remove`] for a holder that is being dropped.
    pub(crate) fn remove_in_place(&self) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_removes_only_marked_staging_folders() {
        let d = tempfile::tempdir().unwrap();
        let vault = d.path();
        let mine = Staging::create(vault).unwrap();
        let theirs = vault.join(STAGING_DIR).join("repo-unmarked");
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join("data"), "x").unwrap();
        let other = vault.join(STAGING_DIR).join("notes");
        std::fs::create_dir_all(&other).unwrap();
        let dir = mine.clone_dir().parent().unwrap().to_path_buf();
        sweep_staging(vault);
        assert!(!dir.exists());
        assert!(theirs.join("data").is_file());
        assert!(other.is_dir());
        assert!(Staging::open(vault, "../x").is_err());
    }
}
