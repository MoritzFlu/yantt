//! Folder selection of a sparse (cone mode) checkout: paths as users give them,
//! listing the folders of a repository, applying a selection, and changing the
//! selection of an existing repository without losing local work.

use crate::run::{Git, Kind as GitKind};
use crate::{VcsError, notes_file};
use std::path::Path;

fn cfg(m: impl Into<String>) -> VcsError {
    VcsError::Config(m.into())
}

/// A folder path as the user gives it, checked and normalised: relative, no
/// `..` or `.git`, no control characters, no trailing slash.
///
/// # Errors
/// [`VcsError::Config`] naming the path.
pub fn check_folder(p: &str) -> Result<String, VcsError> {
    let t = p.trim().trim_end_matches('/');
    let t = t.strip_prefix("./").unwrap_or(t);
    let ok = !t.is_empty()
        && !t.contains(|c: char| c.is_control())
        && Path::new(t)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(n) if n != ".git"));
    if !ok || t.contains("//") {
        return Err(cfg(format!(
            "{p:?} is not a folder path inside the repository"
        )));
    }
    Ok(t.to_owned())
}

/// `folders` checked, normalised and deduplicated (order kept).
///
/// # Errors
/// See [`check_folder`].
pub fn check_folders(folders: &[String]) -> Result<Vec<String>, VcsError> {
    let mut out: Vec<String> = Vec::new();
    for f in folders {
        let c = check_folder(f)?;
        if !out.contains(&c) {
            out.push(c);
        }
    }
    Ok(out)
}

/// The same runner with git's pathspec magic off: a folder called `*` or
/// `:(top)x` is just a folder.
pub(crate) fn literal(git: &Git) -> Git {
    git.clone().env("GIT_LITERAL_PATHSPECS", "1")
}

/// The sub-folders of `parent` (`""`: the top level) in `HEAD`, as paths
/// relative to the repository root, sorted. Works in a blobless clone with
/// nothing checked out (only trees are read).
///
/// # Errors
/// The repository has no commit, or git failure.
pub fn list_folders(git: &Git, parent: &str) -> Result<Vec<String>, VcsError> {
    let has_head = git.exec(
        &["rev-parse", "--verify", "-q", "HEAD"],
        GitKind::Local,
        None,
    )?;
    if has_head.code != 0 {
        return Err(cfg(
            "the repository has no commits yet: there is nothing to select",
        ));
    }
    let g = literal(git);
    let prefix = if parent.is_empty() {
        String::new()
    } else {
        format!("{}/", check_folder(parent)?)
    };
    let mut args = vec!["ls-tree", "-d", "--name-only", "-z", "HEAD"];
    if !prefix.is_empty() {
        args.extend(["--", &prefix]);
    }
    let out = g.run(&args, GitKind::Local, None)?;
    let mut v: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    v.sort();
    Ok(v)
}

/// Checks out exactly `folders` (cone mode: also the files at the top level);
/// no folders: everything. The work tree is updated.
///
/// # Errors
/// A folder that is not in the repository (`HEAD`), or git failure.
pub fn apply_selection(git: &Git, folders: &[String]) -> Result<(), VcsError> {
    let folders = check_folders(folders)?;
    let g = literal(git);
    if folders.is_empty() {
        g.run(&["sparse-checkout", "disable"], GitKind::Clone, None)?;
        return Ok(());
    }
    for f in &folders {
        let spec = format!("HEAD:{f}");
        let kind = g.exec(&["cat-file", "-t", &spec], GitKind::Local, None)?;
        if kind.code != 0 || String::from_utf8_lossy(&kind.stdout).trim() != "tree" {
            return Err(cfg(format!("there is no folder {f:?} in the repository")));
        }
    }
    let mut args = vec!["sparse-checkout", "set", "--cone"];
    if folders
        .iter()
        .any(|f| f.contains(['*', '?', '[', ']', '\\']))
    {
        // git refuses what looks like a pattern unless told that it is a name.
        args.push("--skip-checks");
    }
    args.push("--");
    args.extend(folders.iter().map(String::as_str));
    g.run(&args, GitKind::Clone, None)?;
    Ok(())
}

/// The folders a repository checks out: `None` if it is not sparse (everything).
///
/// # Errors
/// A sparse checkout that is not in cone mode (set up by hand), or git failure.
pub fn current_selection(git: &Git) -> Result<Option<Vec<String>>, VcsError> {
    let on = git.exec(
        &["config", "--bool", "--get", "core.sparseCheckout"],
        GitKind::Local,
        None,
    )?;
    if String::from_utf8_lossy(&on.stdout).trim() != "true" {
        return Ok(None);
    }
    let cone = git.exec(
        &["config", "--bool", "--get", "core.sparseCheckoutCone"],
        GitKind::Local,
        None,
    )?;
    if String::from_utf8_lossy(&cone.stdout).trim() != "true" {
        return Err(cfg(
            "this repository has a sparse checkout that was not set up in cone mode; change it with git sparse-checkout",
        ));
    }
    let out = git.run(&["sparse-checkout", "list"], GitKind::Local, None)?;
    let mut v: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    v.sort();
    Ok(Some(v))
}

/// Whether a work tree path stays in the work tree under the cone-mode
/// selection `folders`: files at the top level, everything below a selected
/// folder, and the files directly inside the parents of a selected folder.
fn stays(path: &str, folders: &[String]) -> bool {
    let Some((dir, _)) = path.rsplit_once('/') else {
        return true;
    };
    folders.iter().any(|f| {
        path.starts_with(&format!("{f}/")) || f == dir || f.starts_with(&format!("{dir}/"))
    })
}

/// Paths with local work (modified, deleted, untracked or ignored) that would
/// be left outside the work tree by the selection `folders`.
///
/// # Errors
/// git failure.
pub fn blocked_paths(git: &Git, folders: &[String]) -> Result<Vec<String>, VcsError> {
    let out = git.run(
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--ignored",
            "--untracked-files=all",
        ],
        GitKind::Status,
        None,
    )?;
    let mut v: Vec<String> = Vec::new();
    for rec in String::from_utf8_lossy(&out.stdout).split('\0') {
        let Some(p) = rec.get(3..).filter(|p| !p.is_empty()) else {
            continue;
        };
        let p = p.trim_end_matches('/');
        if !stays(p, folders) {
            v.push(p.to_owned());
        }
    }
    v.sort();
    Ok(v)
}

/// Changes the folder selection of the repository `rel` of `vault` (`git` runs
/// in it) to `folders` (none: everything) and records it in `.notes.toml`.
/// Widening downloads the new folders; it may take a while.
///
/// # Errors
/// [`VcsError::Blocked`] if a folder that would be dropped holds modified,
/// untracked or ignored files (nothing is changed); a folder that is not in the
/// repository; git too old; git or file system failure.
pub fn set_sparse(vault: &Path, rel: &str, git: &Git, folders: &[String]) -> Result<(), VcsError> {
    crate::run::require_sparse(crate::run::check_version()?)?;
    let folders = check_folders(folders)?;
    let current = current_selection(git)?;
    let record = (!folders.is_empty()).then_some(&folders[..]);
    if current.as_deref().unwrap_or(&[]) == &folders[..] {
        return notes_file::set_entry_folders(vault, rel, record);
    }
    if !folders.is_empty() {
        let blocked = blocked_paths(git, &folders)?;
        if !blocked.is_empty() {
            return Err(VcsError::Blocked(blocked));
        }
    }
    // Going back must not be cancelled again: a half-done change is worse.
    let calm = git.uncancellable();
    let back = || -> Result<(), VcsError> {
        let before = current.as_deref().unwrap_or(&[]);
        apply_selection(&calm, before)?;
        if !before.is_empty() {
            // A change killed half-way can leave files of the new selection
            // checked out while git still lists the old one: bring the work tree
            // in line with the patterns.
            literal(&calm).run(&["sparse-checkout", "reapply"], GitKind::Clone, None)?;
        }
        Ok(())
    };
    if let Err(e) = apply_selection(git, &folders) {
        // Cancelled or failed half-way: git may have changed some of it.
        if e == VcsError::Cancelled {
            // The killed git left its lock files behind (nothing else of ours
            // runs in this repository now).
            for l in [
                "info/sparse-checkout.lock",
                "index.lock",
                "config.worktree.lock",
            ] {
                let _ = std::fs::remove_file(git.path().join(".git").join(l));
            }
        }
        if back().is_err()
            && let Ok(now) = current_selection(&calm)
        {
            // Could not go back: at least record what git has.
            let _ = notes_file::set_entry_folders(vault, rel, now.as_deref());
        }
        return Err(e);
    }
    if let Err(e) = notes_file::set_entry_folders(vault, rel, record) {
        // Keep git and .notes.toml in step: go back to what git had.
        let _ = back();
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::RepoMap;
    use crate::repo_add::{self, AddSpec, Opts};
    use crate::test_util::Sandbox;
    use crate::{Kind, Mode};
    use std::path::PathBuf;
    use std::sync::Arc;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    struct Fx {
        _sb: Arc<Sandbox>,
        vault: PathBuf,
        git: Git,
    }

    /// A vault with the repository `proj` added with the folders `a` and `c`
    /// of a remote that has `a/`, `b/`, `c/` and `top.md`.
    fn fx() -> Fx {
        let sb = Arc::new(Sandbox::new());
        let remote = sb.bare("remote.git");
        let seed = sb.clone_of(&remote, "seed");
        for f in ["a/x.md", "b/y.md", "c/z.md", "top.md"] {
            let p = seed.git().path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "text\n").unwrap();
        }
        seed.commit_all("init", false).unwrap();
        seed.git()
            .run(&["push", "-u", "origin", "HEAD"], GitKind::Network, None)
            .unwrap();
        let vault = sb.dir.path().join("vault");
        sb.init_at(&vault);
        let s2 = Arc::clone(&sb);
        let opts = Opts {
            git: Arc::new(move |p: &Path| s2.git(p)),
            helper: None,
        };
        let folders = strs(&["a", "c"]);
        let spec = AddSpec {
            url: &remote,
            dest_rel: "proj",
            auth: None,
            mode: Mode::Shared,
            kind: Kind::Plain,
            folders: Some(&folders),
        };
        let p = repo_add::prepare(&vault, &spec, true, &opts).unwrap();
        repo_add::finish(&vault, p, &spec.finish_spec(), &opts).unwrap();
        let git = sb.git(&vault.join("proj"));
        Fx {
            _sb: sb,
            vault,
            git,
        }
    }

    fn notes_folders(f: &Fx) -> Option<Vec<String>> {
        RepoMap::load(&f.vault, false).unwrap().repos()[0]
            .folders
            .clone()
    }

    fn present(f: &Fx, p: &str) -> bool {
        f.vault.join("proj").join(p).exists()
    }

    #[test]
    fn selection_is_read_back_from_git() {
        let f = fx();
        assert_eq!(current_selection(&f.git).unwrap(), Some(strs(&["a", "c"])));
        assert!(present(&f, "a/x.md") && present(&f, "c/z.md") && !present(&f, "b"));
    }

    #[test]
    fn widening_and_narrowing_a_clean_repository() {
        let f = fx();
        set_sparse(&f.vault, "proj", &f.git, &strs(&["a", "b", "c"])).unwrap();
        assert!(present(&f, "b/y.md"));
        assert_eq!(notes_folders(&f), Some(strs(&["a", "b", "c"])));
        set_sparse(&f.vault, "proj", &f.git, &strs(&["b"])).unwrap();
        assert!(present(&f, "b/y.md") && present(&f, "top.md"));
        assert!(!present(&f, "a") && !present(&f, "c"));
        assert_eq!(notes_folders(&f), Some(strs(&["b"])));
        // Everything again: no folder list is recorded.
        set_sparse(&f.vault, "proj", &f.git, &[]).unwrap();
        assert!(present(&f, "a/x.md") && present(&f, "c/z.md"));
        assert_eq!(notes_folders(&f), None);
        assert_eq!(current_selection(&f.git).unwrap(), None);
    }

    #[test]
    fn narrowing_never_loses_local_work() {
        let f = fx();
        let root = f.vault.join("proj");
        std::fs::write(root.join(".git/info/exclude"), "*.log\n").unwrap();
        let notes = std::fs::read_to_string(f.vault.join(".notes.toml")).unwrap();
        for (what, setup) in [
            ("modified", ("c/z.md", "changed\n")),
            ("untracked", ("c/new.md", "mine\n")),
            ("ignored", ("c/build.log", "log\n")),
        ] {
            let file = root.join(setup.0);
            let before = std::fs::read(&file).ok();
            std::fs::write(&file, setup.1).unwrap();
            let e = set_sparse(&f.vault, "proj", &f.git, &strs(&["a"])).unwrap_err();
            match &e {
                VcsError::Blocked(p) => assert_eq!(p, &[setup.0.to_owned()], "{what}"),
                other => panic!("{what}: {other:?}"),
            }
            assert!(e.to_string().contains(setup.0));
            // Nothing changed: files intact, same selection, same notes.
            assert_eq!(std::fs::read_to_string(&file).unwrap(), setup.1, "{what}");
            assert!(present(&f, "c/z.md"), "{what}");
            assert_eq!(current_selection(&f.git).unwrap(), Some(strs(&["a", "c"])));
            assert_eq!(
                std::fs::read_to_string(f.vault.join(".notes.toml")).unwrap(),
                notes
            );
            match before {
                Some(b) => std::fs::write(&file, b).unwrap(),
                None => std::fs::remove_file(&file).unwrap(),
            }
        }
    }

    #[test]
    fn an_ignored_folder_inside_a_dropped_folder_blocks() {
        let f = fx();
        set_sparse(&f.vault, "proj", &f.git, &strs(&["a", "b", "c"])).unwrap();
        let root = f.vault.join("proj");
        std::fs::write(root.join(".git/info/exclude"), "build/\n").unwrap();
        std::fs::create_dir_all(root.join("b/build")).unwrap();
        std::fs::write(root.join("b/build/out"), "o\n").unwrap();
        let e = set_sparse(&f.vault, "proj", &f.git, &strs(&["a"])).unwrap_err();
        match &e {
            VcsError::Blocked(p) => assert_eq!(p, &["b/build/out".to_owned()]),
            other => panic!("{other:?}"),
        }
        assert!(root.join("b/build/out").is_file() && present(&f, "b/y.md"));
        assert_eq!(notes_folders(&f), Some(strs(&["a", "b", "c"])));
    }

    #[test]
    fn a_change_cancelled_half_way_is_undone() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicBool, Ordering};
        let f = fx();
        let root = f.vault.join("proj");
        // The first index write of the change hangs until it is cancelled.
        let hook = root.join(".git/hooks/post-index-change");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        let started = f.vault.join("started");
        std::fs::write(
            &hook,
            format!(
                "#!/bin/sh\n[ -e '{0}' ] && exit 0\ntouch '{0}'\nsleep 30\n",
                started.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let git = f.git.clone().cancel_on(Arc::clone(&flag));
        let e = std::thread::scope(|s| {
            let h = s.spawn(|| set_sparse(&f.vault, "proj", &git, &strs(&["a", "b", "c"])));
            while !started.exists() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            flag.store(true, Ordering::SeqCst);
            h.join().unwrap().unwrap_err()
        });
        assert_eq!(e, VcsError::Cancelled);
        // git is back where it was, and so is .notes.toml.
        assert_eq!(current_selection(&f.git).unwrap(), Some(strs(&["a", "c"])));
        assert_eq!(notes_folders(&f), Some(strs(&["a", "c"])));
        assert!(!present(&f, "b") && present(&f, "a/x.md") && present(&f, "c/z.md"));
    }

    #[test]
    fn a_cancelled_change_changes_nothing() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let f = fx();
        let flag = Arc::new(AtomicBool::new(false));
        let git = f.git.clone().cancel_on(Arc::clone(&flag));
        flag.store(true, Ordering::SeqCst);
        let e = set_sparse(&f.vault, "proj", &git, &strs(&["a", "b", "c"])).unwrap_err();
        assert_eq!(e, VcsError::Cancelled);
        assert_eq!(current_selection(&f.git).unwrap(), Some(strs(&["a", "c"])));
        assert_eq!(notes_folders(&f), Some(strs(&["a", "c"])));
        assert!(!present(&f, "b"));
    }

    #[test]
    fn local_work_in_a_kept_folder_does_not_block() {
        let f = fx();
        let root = f.vault.join("proj");
        std::fs::write(root.join("a/x.md"), "edited\n").unwrap();
        std::fs::write(root.join("a/new.md"), "n\n").unwrap();
        std::fs::write(root.join("top.md"), "edited\n").unwrap();
        set_sparse(&f.vault, "proj", &f.git, &strs(&["a"])).unwrap();
        assert!(!present(&f, "c"));
        assert_eq!(
            std::fs::read_to_string(root.join("a/x.md")).unwrap(),
            "edited\n"
        );
        assert_eq!(notes_folders(&f), Some(strs(&["a"])));
    }

    #[test]
    fn bad_folders_and_hand_made_sparse_checkouts_are_refused() {
        let f = fx();
        assert!(set_sparse(&f.vault, "proj", &f.git, &strs(&["nope"])).is_err());
        assert!(set_sparse(&f.vault, "proj", &f.git, &strs(&["../x"])).is_err());
        assert_eq!(current_selection(&f.git).unwrap(), Some(strs(&["a", "c"])));
        f.git
            .run(
                &["config", "--worktree", "core.sparseCheckoutCone", "false"],
                GitKind::Local,
                None,
            )
            .unwrap();
        assert!(set_sparse(&f.vault, "proj", &f.git, &strs(&["a"])).is_err());
    }

    #[test]
    fn cone_rules() {
        let f = strs(&["a/b", "c"]);
        for (p, want) in [
            ("top.md", true),
            ("a/side.md", true),
            ("a/b/x.md", true),
            ("a/b/d/x.md", true),
            ("a/other/x.md", false),
            ("c/x.md", true),
            ("d/x.md", false),
            ("cc/x.md", false),
        ] {
            assert_eq!(stays(p, &f), want, "{p}");
        }
    }
}
