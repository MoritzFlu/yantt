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
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec(&File {
        version: VERSION,
        entries: entries.to_vec(),
    })
    .map_err(std::io::Error::other)?;
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}
