//! Error type of the operations.

use serde::{Deserialize, Serialize};
use yantt_core_types::ContentHash;
use yantt_vault::VaultError;

/// Why an operation failed. Serialised with a `kind` tag.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OpsError {
    /// The note (or heading, or line range target) does not exist.
    NotFound {
        /// What was not found.
        msg: String,
    },
    /// The file differs from the expected hash; nothing was written.
    Stale {
        /// Hash of the file now on disk, `None` if it is gone.
        current: Option<ContentHash>,
    },
    /// The request is malformed or cannot be applied to this note.
    Invalid {
        /// Explanation.
        msg: String,
    },
    /// I/O failure.
    Io {
        /// Explanation.
        msg: String,
    },
    /// The target already exists (move, capture).
    Conflict {
        /// Explanation.
        msg: String,
    },
    /// A moved task is in both groups: it was inserted into `group` but could not be
    /// removed from its source (which changed meanwhile).
    Duplicate {
        /// Id of the group that now has the task.
        group: String,
        /// File of that group.
        path: String,
        /// Block id of the task, which both copies carry.
        id: String,
    },
}

impl OpsError {
    pub(crate) fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid { msg: msg.into() }
    }

    pub(crate) fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound { msg: msg.into() }
    }
}

impl std::fmt::Display for OpsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound { msg } => write!(f, "not found: {msg}"),
            Self::Stale { current: Some(h) } => write!(f, "stale: current={h}"),
            Self::Stale { current: None } => write!(f, "stale: file is gone"),
            Self::Invalid { msg } => write!(f, "invalid: {msg}"),
            Self::Io { msg } => write!(f, "io: {msg}"),
            Self::Conflict { msg } => write!(f, "conflict: {msg}"),
            Self::Duplicate { group, id, .. } => write!(
                f,
                "duplicate in {group}: the task ({id}) is in both groups, remove the old copy"
            ),
        }
    }
}

impl std::error::Error for OpsError {}

impl From<VaultError> for OpsError {
    fn from(e: VaultError) -> Self {
        match e.inner() {
            VaultError::NotFound(p) => Self::NotFound { msg: p.clone() },
            VaultError::Path(p) => Self::Invalid { msg: p.to_string() },
            VaultError::NotUtf8(p) => Self::Invalid {
                msg: format!("{p}: not valid UTF-8"),
            },
            VaultError::Conflict(p) => Self::Conflict { msg: p.clone() },
            _ => Self::Io { msg: e.to_string() },
        }
    }
}

impl From<yantt_core_types::PathError> for OpsError {
    fn from(e: yantt_core_types::PathError) -> Self {
        Self::Invalid { msg: e.to_string() }
    }
}
