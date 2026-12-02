//! Git support for yantt: a runner for the `git` CLI (argv only, no shell, no
//! prompts, timeouts), a porcelain v2 status parser, the repository map from
//! `.notes.toml`, the managed `info/exclude` block and the operations the app
//! needs (commit, fetch, push, merge with conflict handling).
//!
//! Credentials never appear in argv, environment or logs; callers hand them to
//! git on stdin ([`run::Git::exec`]).

pub mod cred;
pub mod exclude;
pub mod notes_file;
pub mod ops;
pub mod overleaf;
pub mod repo;
pub mod repo_add;
pub mod run;
pub mod sparse;
pub mod staging;
pub mod status;
#[cfg(any(test, feature = "test-util"))]
pub mod test_util;

pub use ops::{MergeOutcome, PullOutcome, Repo};
pub use repo::{Kind, Metadata, Mode, RepoMap, RepoSpec};
pub use run::{Git, GitError};
pub use status::{Flag, RepoStatus};

/// Everything that can go wrong in this crate.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VcsError {
    /// A git command failed or timed out.
    #[error(transparent)]
    Git(#[from] GitError),
    /// `git` could not be started.
    #[error("cannot run git: {0}")]
    Spawn(String),
    /// git is older than the supported minimum.
    #[error("git {found} is too old, need at least {need}")]
    GitTooOld {
        /// What was found.
        found: String,
        /// What is required.
        need: String,
    },
    /// `user.name` and/or `user.email` are not configured. Never invented.
    #[error("git identity missing: {}", .0.join(", "))]
    IdentityMissing(Vec<&'static str>),
    /// Invalid `.notes.toml` repo table.
    #[error("repo configuration: {0}")]
    Config(String),
    /// A repository was asked for by name (or by kind) and there is not exactly one.
    #[error("{0}")]
    Pick(String),
    /// File system error.
    #[error("io: {0}")]
    Io(String),
    /// Tracked files with local changes would be touched by the incoming change.
    #[error("commit first: local changes in {}", .0.join(", "))]
    DirtyTracked(Vec<String>),
    /// Completing a merge while files are still unmerged.
    #[error("unresolved conflicts: {}", .0.join(", "))]
    Unresolved(Vec<String>),
    /// Overleaf refused access (plan without git integration, or no permission).
    #[error("{0}")]
    PremiumRequired(String),
    /// Dropping folders would leave local work (modified, untracked or ignored
    /// files) outside the work tree; the paths are listed.
    #[error("{}", blocked_message(.0))]
    Blocked(Vec<String>),
    /// The operation was cancelled by the user.
    #[error("cancelled")]
    Cancelled,
    /// Unexpected git output.
    #[error("unexpected git output: {0}")]
    Parse(String),
}

impl From<std::io::Error> for VcsError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

fn blocked_message(paths: &[String]) -> String {
    const SHOWN: usize = 8;
    let mut m = format!(
        "cannot drop folders that contain local files: {}",
        paths
            .iter()
            .take(SHOWN)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    );
    if paths.len() > SHOWN {
        m.push_str(&format!(" and {} more", paths.len() - SHOWN));
    }
    m.push_str(" (commit, move or delete them first)");
    m
}
