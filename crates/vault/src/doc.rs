//! Per-document state kept by the vault.

use yantt_core_types::{ContentHash, DocMeta, VaultPath};

/// What the vault knows about the disk side of an open document.
///
/// The UI owns dirtiness and conflict presentation; the core only tracks the
/// disk. An observed hash equal to `disk` is our own write and is ignored.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskState {
    /// The file exists.
    Present {
        /// Hash of the bytes the core last wrote or last observed at the path.
        disk: ContentHash,
    },
    /// The file is gone (set when the watcher notices).
    Missing {
        /// Hash of the last bytes the core wrote or observed.
        last: ContentHash,
    },
    /// The file holds git conflict markers (a merge in progress). Saves are
    /// allowed: the user edits the markers away in the editor.
    Markers {
        /// Hash of the bytes the core last wrote or observed (the base of the next save).
        base_hash: ContentHash,
    },
}

#[derive(Debug)]
pub(crate) struct Doc {
    pub(crate) path: VaultPath,
    /// Canonical vault-relative path the note really lives at, if that differs
    /// from `path` (the note or a directory above it is a symlink).
    pub(crate) target: Option<VaultPath>,
    pub(crate) meta: DocMeta,
    pub(crate) state: DiskState,
    pub(crate) last_version: u64,
    /// Bumped by every save, observe and retarget; lets slow work detect that the
    /// document changed under it.
    pub(crate) generation: u64,
}
