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
}
