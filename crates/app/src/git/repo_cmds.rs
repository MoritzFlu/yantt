//! Commands that add a git repository to the vault and change its folder
//! selection (the repository dialog).

use crate::state::AppState;
use yantt_core_types::{Cmd, Reply, UiError, UiErrorKind};

/// Whether `cmd` is handled here.
pub(super) fn is_repo_cmd(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::RepoPrepare { .. }
            | Cmd::RepoFinish { .. }
            | Cmd::RepoDiscard { .. }
            | Cmd::RepoFolders { .. }
            | Cmd::RepoSetFolders { .. }
    )
}

/// Handles the commands of [`is_repo_cmd`].
pub(super) fn handle(_app: &AppState, _cmd: Cmd) -> Result<Reply, UiError> {
    Err(UiError {
        kind: UiErrorKind::Internal,
        message: "repository commands are not available yet".to_owned(),
    })
}
