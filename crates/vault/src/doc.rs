//! Per-document state kept by the vault.

use yantt_core_types::{ContentHash, DocMeta, VaultPath};

/// What the vault knows about the disk side of an open document.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiskState {
    /// Disk content is what the document was based on.
    Synced {
        /// Hash of the file bytes the document is based on.
        base: ContentHash,
    },
    /// Disk content differs from the base; saving is refused.
    Conflict {
        /// Hash of the file bytes the document is based on.
        base: ContentHash,
        /// Hash of the current disk content.
        disk: ContentHash,
    },
}

#[derive(Debug)]
pub(crate) struct Doc {
    pub(crate) path: VaultPath,
    pub(crate) meta: DocMeta,
    pub(crate) state: DiskState,
    pub(crate) last_version: u64,
}
