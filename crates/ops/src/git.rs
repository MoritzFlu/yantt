//! Git operations of the socket protocol, run directly on the repositories
//! (CLI direct mode: no scheduler, no editor to flush, no conflict markers kept).
//!
//! The same rules as in the app apply: shared repositories are only committed on
//! request, a pull never stashes, a diverged pull of a shared repository stays
//! staged until the user commits, identity is never invented.

use crate::{OpsError, Request, Response};
use std::path::Path;
use yantt_core_types::{GitFile, GitFlag, GitKind, GitMode, GitRepoState};
use yantt_vcs::{Flag, Git, Mode, PullOutcome, Repo, RepoMap, RepoSpec, RepoStatus, VcsError};

fn flag(f: &Flag) -> GitFlag {
    match f {
        Flag::Modified => GitFlag::Modified,
        Flag::Added => GitFlag::Added,
        Flag::Deleted => GitFlag::Deleted,
        Flag::Renamed(_) => GitFlag::Renamed,
        Flag::TypeChange => GitFlag::TypeChange,
        Flag::Conflicted => GitFlag::Conflicted,
        Flag::Untracked => GitFlag::Untracked,
        Flag::Ignored => GitFlag::Ignored,
    }
}

/// The wire state of a repository.
pub fn repo_state(
    spec: &RepoSpec,
    st: &RepoStatus,
    conflicts: Vec<String>,
    merging: bool,
    busy: bool,
    error: Option<String>,
) -> GitRepoState {
    GitRepoState {
        root: spec.name(),
        mode: match spec.mode {
            Mode::Backup => GitMode::Backup,
            Mode::Shared => GitMode::Shared,
        },
        metadata: spec.metadata.into(),
        kind: match spec.kind {
            yantt_vcs::Kind::Plain => GitKind::Plain,
            yantt_vcs::Kind::Overleaf => GitKind::Overleaf,
        },
        branch: st.branch.clone(),
        upstream: st.upstream.clone(),
        ahead: st.ahead,
        behind: st.behind,
        files: st
            .files
            .iter()
            .filter(|(_, f)| *f != Flag::Ignored)
            .map(|(p, f)| GitFile {
                path: p.clone(),
                flag: flag(f),
            })
            .collect(),
        folders: spec.folders.clone(),
        busy,
        error,
        conflicts,
        merging,
    }
}

/// Start of every message about a missing git identity (the UI offers a form when it sees it).
pub const IDENTITY_MARK: &str = "Git needs your name and e-mail";

/// How to set the git identity.
pub const IDENTITY_HELP: &str = "Set them in the Git view, or run `git config --global user.name \"Your Name\"` and `git config --global user.email you@example.com` (or set them for this repository without --global)";

/// A message for the user for a failed git operation.
pub fn describe(e: &VcsError) -> String {
    match e {
        VcsError::IdentityMissing(keys) => {
            format!(
                "{IDENTITY_MARK} ({} {} not set).\n\n{IDENTITY_HELP}",
                keys.join(" and "),
                if keys.len() == 1 { "is" } else { "are" }
            )
        }
        // One readable sentence; git's own words follow after a blank line (the UI folds them under "Details").
        VcsError::Git(g) => match g.explain() {
            (sentence, Some(details)) if !sentence.contains(&details) => {
                format!("{sentence}\n\n{details}")
            }
            (sentence, _) => sentence,
        },
        other => other.to_string(),
    }
}

/// Maps a failure to the operations' error type.
pub fn ops_error(e: &VcsError) -> OpsError {
    let msg = describe(e);
    match e {
        VcsError::IdentityMissing(_)
        | VcsError::DirtyTracked(_)
        | VcsError::Unresolved(_)
        | VcsError::PremiumRequired(_)
        | VcsError::Pick(_)
        | VcsError::Blocked(_)
        | VcsError::Config(_) => OpsError::Invalid { msg },
        _ => OpsError::Io { msg },
    }
}

/// The message of a backup commit (`yantt: backup <local ISO time>`), also used
/// when a manual pull commits local edits first.
pub fn backup_message() -> String {
    format!(
        "yantt: backup {}",
        jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S")
    )
}

/// `git` merge/commit message of a merge of `upstream`.
pub fn merge_message(upstream: &str) -> String {
    format!("Merge {upstream}")
}

fn status_of(r: &Repo) -> Result<(RepoStatus, Vec<String>, bool), VcsError> {
    let st = r.status()?;
    let merging = r.merge_in_progress()?;
    let conflicts = if merging {
        r.list_unmerged()?
    } else {
        Vec::new()
    };
    Ok((st, conflicts, merging))
}

fn all_states(map: &RepoMap) -> Result<Vec<GitRepoState>, OpsError> {
    let mut out = Vec::new();
    for spec in map.repos() {
        let r = Repo::new(Git::new(map.abs(spec)));
        let (st, conflicts, merging) = status_of(&r).map_err(|e| ops_error(&e))?;
        out.push(repo_state(spec, &st, conflicts, merging, false, None));
    }
    Ok(out)
}

/// Runs a git request on the repositories of `root`.
///
/// # Errors
/// Not a git request, or the operation failed.
pub fn direct(root: &Path, req: Request) -> Result<Response, OpsError> {
    direct_with(root, req, &yantt_vcs::overleaf::Opts::default())
}

/// [`direct`] with options for the Overleaf operations (tests).
///
/// # Errors
/// Not a git request, or the operation failed.
pub fn direct_with(
    root: &Path,
    req: Request,
    overleaf: &yantt_vcs::overleaf::Opts,
) -> Result<Response, OpsError> {
    if let Request::OverleafAdd { url, name, token } = &req {
        let added = yantt_vcs::overleaf::add(
            root,
            url,
            name.as_deref().unwrap_or(""),
            token.expose(),
            overleaf,
        )
        .map_err(|e| ops_error(&e))?;
        let message = added.message();
        let map = RepoMap::load(root, true).map_err(|e| ops_error(&e))?;
        return Ok(Response::Git {
            message,
            repos: all_states(&map)?,
        });
    }
    let map = RepoMap::load(root, true).map_err(|e| ops_error(&e))?;
    let message = match req {
        Request::GitStatus => String::new(),
        Request::GitCommit { repo, message } => {
            let spec = map.pick(repo.as_deref(), None).map_err(|e| ops_error(&e))?;
            let r = Repo::new(Git::new(map.abs(spec)));
            if r.merge_in_progress().map_err(|e| ops_error(&e))? {
                r.complete_merge(&message).map_err(|e| ops_error(&e))?;
                "merge committed".to_owned()
            } else {
                match r.commit_all(&message, true).map_err(|e| ops_error(&e))? {
                    Some(sha) => format!("committed {}", &sha[..sha.len().min(10)]),
                    None => "nothing to commit".to_owned(),
                }
            }
        }
        Request::GitPull { repo } => {
            let spec = map.pick(repo.as_deref(), None).map_err(|e| ops_error(&e))?;
            let r = Repo::new(Git::new(map.abs(spec)));
            // Like the app: local edits of a backup repository are committed first.
            if spec.mode == Mode::Backup
                && !r.merge_in_progress().map_err(|e| ops_error(&e))?
                && !r
                    .status()
                    .map_err(|e| ops_error(&e))?
                    .dirty_tracked()
                    .is_empty()
            {
                r.commit_all(&backup_message(), false)
                    .map_err(|e| ops_error(&e))?;
            }
            match r.pull().map_err(|e| ops_error(&e))? {
                PullOutcome::UpToDate => "already up to date".to_owned(),
                PullOutcome::FastForwarded => "fast-forwarded".to_owned(),
                PullOutcome::Merging { upstream } => {
                    if spec.mode == Mode::Backup {
                        r.complete_merge_auto(&merge_message(&upstream))
                            .map_err(|e| ops_error(&e))?;
                        format!("merged {upstream}")
                    } else {
                        format!(
                            "merge of {upstream} is staged: commit it with `yantt git commit -m <message>`"
                        )
                    }
                }
                PullOutcome::Conflicts { files, .. } => {
                    // Nothing can show the markers here: put everything back.
                    r.abort_merge().map_err(|e| ops_error(&e))?;
                    return Err(OpsError::Conflict {
                        msg: format!(
                            "conflicts in {}: resolve them in the app (nothing was changed)",
                            files.join(", ")
                        ),
                    });
                }
            }
        }
        Request::OverleafPush { repo, message } => {
            let spec = map
                .pick(repo.as_deref(), Some(yantt_vcs::Kind::Overleaf))
                .map_err(|e| ops_error(&e))?;
            let r = Repo::new((overleaf.git)(&map.abs(spec)));
            match yantt_vcs::overleaf::push_export(&r, &[], &message) {
                Ok(sha) => yantt_vcs::overleaf::pushed_message(sha.as_deref()),
                Err(VcsError::Unresolved(files)) => {
                    // Nothing can show the markers here: put everything back.
                    r.abort_merge().map_err(|e| ops_error(&e))?;
                    return Err(OpsError::Conflict {
                        msg: format!(
                            "conflicts in {}: resolve them in the app (nothing was changed)",
                            files.join(", ")
                        ),
                    });
                }
                Err(e) => return Err(ops_error(&e)),
            }
        }
        Request::GitPush { repo } => {
            let spec = map.pick(repo.as_deref(), None).map_err(|e| ops_error(&e))?;
            let r = Repo::new(Git::new(map.abs(spec)));
            r.push().map_err(|e| ops_error(&e))?;
            "pushed".to_owned()
        }
        _ => {
            return Err(OpsError::Invalid {
                msg: "not a git operation".into(),
            });
        }
    };
    Ok(Response::Git {
        message,
        repos: all_states(&map)?,
    })
}
