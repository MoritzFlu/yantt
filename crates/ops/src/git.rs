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

/// The repository name used in messages and as `root` of a state ("" is the vault).
pub fn spec_root(spec: &RepoSpec) -> String {
    spec.path.to_string_lossy().into_owned()
}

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
        root: spec_root(spec),
        mode: match spec.mode {
            Mode::Backup => GitMode::Backup,
            Mode::Shared => GitMode::Shared,
        },
        kind: match spec.kind {
            yantt_vcs::Kind::Plain => GitKind::Plain,
            yantt_vcs::Kind::Overleaf => GitKind::Overleaf,
        },
        branch: st.branch.clone(),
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
        busy,
        error,
        conflicts,
        merging,
    }
}

/// How to set the git identity.
pub const IDENTITY_HELP: &str = "git needs your name and e-mail: run `git config --global user.name \"Your Name\"` and `git config --global user.email you@example.com` (or set them for this repository without --global)";

/// A message for the user for a failed git operation.
pub fn describe(e: &VcsError) -> String {
    match e {
        VcsError::IdentityMissing(keys) => {
            format!("missing {}: {IDENTITY_HELP}", keys.join(" and "))
        }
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
        | VcsError::Config(_) => OpsError::Invalid { msg },
        _ => OpsError::Io { msg },
    }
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

fn pick<'a>(map: &'a RepoMap, repo: Option<&str>) -> Result<&'a RepoSpec, OpsError> {
    let bad = |m: String| OpsError::Invalid { msg: m };
    match repo {
        Some(name) => map
            .repos()
            .iter()
            .find(|s| spec_root(s).trim_end_matches('/') == name.trim_end_matches('/'))
            .ok_or_else(|| bad(format!("no repository {name:?} in this vault"))),
        None => match map.repos() {
            [one] => Ok(one),
            [] => Err(bad("this vault has no git repository".into())),
            many => Err(bad(format!(
                "several repositories ({}): use --repo",
                many.iter().map(spec_root).collect::<Vec<_>>().join(", ")
            ))),
        },
    }
}

/// Runs a git request on the repositories of `root`.
///
/// # Errors
/// Not a git request, or the operation failed.
pub fn direct(root: &Path, req: Request) -> Result<Response, OpsError> {
    direct_with(root, req, &yantt_vcs::overleaf::Opts::default())
}

/// The only Overleaf repository (or the named one, which must be Overleaf).
fn pick_overleaf<'a>(map: &'a RepoMap, repo: Option<&str>) -> Result<&'a RepoSpec, OpsError> {
    let bad = |m: String| OpsError::Invalid { msg: m };
    let spec = match repo {
        Some(_) => pick(map, repo)?,
        None => {
            let mut it = map
                .repos()
                .iter()
                .filter(|s| s.kind == yantt_vcs::Kind::Overleaf);
            match (it.next(), it.next()) {
                (Some(s), None) => s,
                (None, _) => return Err(bad("this vault has no Overleaf repository".into())),
                _ => return Err(bad("several Overleaf repositories: use --repo".into())),
            }
        }
    };
    if spec.kind == yantt_vcs::Kind::Overleaf {
        Ok(spec)
    } else {
        Err(bad(format!(
            "{} is not an Overleaf repository",
            spec_root(spec)
        )))
    }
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
        let mut message = format!("added {}", added.path);
        if let Some(w) = added.warning {
            message.push_str("\nwarning: ");
            message.push_str(&w);
        }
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
            let spec = pick(&map, repo.as_deref())?;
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
            let spec = pick(&map, repo.as_deref())?;
            let r = Repo::new(Git::new(map.abs(spec)));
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
            let spec = pick_overleaf(&map, repo.as_deref())?;
            let r = Repo::new((overleaf.git)(&map.abs(spec)));
            match yantt_vcs::overleaf::push_export(&r, &[], &message) {
                Ok(Some(sha)) => format!("pushed {}", &sha[..sha.len().min(10)]),
                Ok(None) => "pushed".to_owned(),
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
            let spec = pick(&map, repo.as_deref())?;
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
