//! Vault error type.

/// Errors from vault operations.
#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    /// I/O failure on `path`.
    #[error("{path}: {source}")]
    Io {
        /// Path involved.
        path: String,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// Invalid vault path.
    #[error(transparent)]
    Path(#[from] yantt_core_types::PathError),
    /// File content is not UTF-8.
    #[error("{0}: not valid UTF-8")]
    NotUtf8(String),
    /// File changed on disk since it was opened.
    #[error("{0}: changed on disk since it was opened")]
    Conflict(String),
    /// Save with a version not newer than the last one.
    #[error("{0}: stale save (version {1} after {2})")]
    StaleVersion(String, u64, u64),
    /// File does not exist.
    #[error("{0}: not found")]
    NotFound(String),
    /// A save failed after it had swapped the new bytes in, so the bytes it displaced
    /// (possibly an external edit) were moved to `displaced`. The caller must look
    /// at that file like at the `displaced` file of a successful save.
    #[error("{source}; the replaced file content is kept in {}", displaced.display())]
    WithDisplaced {
        /// Sibling file holding the displaced bytes.
        displaced: std::path::PathBuf,
        /// The failure.
        #[source]
        source: Box<VaultError>,
    },
}

impl VaultError {
    /// The displaced file kept by a failed save, if any.
    pub fn displaced(&self) -> Option<&std::path::Path> {
        match self {
            Self::WithDisplaced { displaced, .. } => Some(displaced),
            _ => None,
        }
    }

    /// The underlying error without the `WithDisplaced` wrapper.
    pub fn inner(&self) -> &Self {
        match self {
            Self::WithDisplaced { source, .. } => source.inner(),
            e => e,
        }
    }
}
