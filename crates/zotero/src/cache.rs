//! The last full result set, kept on disk so completion is instant after a restart.

use crate::model::Entry;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    entries: Vec<Entry>,
}

const VERSION: u32 = 1;

/// `$XDG_CACHE_HOME/yantt/zotero.json`.
#[must_use]
pub fn default_path() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("yantt/zotero.json"))
}

/// Reads the cache; a missing, corrupt or foreign-version file is no cache.
#[must_use]
pub fn load(path: &Path) -> Option<Vec<Entry>> {
    let f: File = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (f.version == VERSION).then_some(f.entries)
}

/// Writes the cache atomically (temp file and rename).
///
/// # Errors
/// Any I/O error.
pub fn store(path: &Path, entries: &[Entry]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec(&File {
        version: VERSION,
        entries: entries.to_vec(),
    })
    .map_err(std::io::Error::other)?;
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(&data)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn cache_file_is_private() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub/zotero.json");
        store(&p, &[]).unwrap();
        let mode = |q: &Path| std::fs::metadata(q).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&p), 0o600);
        assert_eq!(mode(p.parent().unwrap()), 0o700);
        assert_eq!(load(&p).unwrap().len(), 0);
    }
}
