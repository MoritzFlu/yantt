//! Repository operations used by the app.
//!
//! Auto-commits never use hooks or signing; `pull` is fast-forward only, and
//! diverged histories go through [`Repo::merge_no_commit`], whose conflict state
//! (markers in the work tree plus `MERGE_HEAD`) is what persists between runs.
//! Nothing here forces a push or stashes.

use crate::VcsError;
use crate::run::{Git, Kind};
use crate::status::{self, RepoStatus};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Result of starting a merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    /// Merged without conflicts; changes are staged, `MERGE_HEAD` is set, and
    /// [`Repo::complete_merge`] makes the commit.
    Ok,
    /// These paths are unmerged; markers are in the work tree.
    Conflicts(Vec<String>),
}

/// Result of [`Repo::pull`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullOutcome {
    /// Nothing to merge.
    UpToDate,
    /// The branch was fast-forwarded.
    FastForwarded,
    /// Histories had diverged and the merge is staged without conflicts
    /// (`MERGE_HEAD` set; [`Repo::complete_merge`] commits it).
    Merging {
        /// Name of the upstream branch (`origin/main`), for the message.
        upstream: String,
    },
    /// Histories had diverged and these paths conflict; markers are in the work tree.
    Conflicts {
        /// Name of the upstream branch.
        upstream: String,
        /// Unmerged paths.
        files: Vec<String>,
    },
}

/// An existing `index.lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockInfo {
    /// Absolute path of the lock file.
    pub path: PathBuf,
    /// Time since last modification.
    pub age: Duration,
}

/// Operations on one repository.
#[derive(Debug, Clone)]
pub struct Repo {
    git: Git,
}

fn split_nul(b: &[u8]) -> impl Iterator<Item = String> + '_ {
    b.split(|c| *c == 0)
        .filter(|f| !f.is_empty())
        .map(|f| String::from_utf8_lossy(f).into_owned())
}

impl Repo {
    /// Wraps a configured runner.
    pub fn new(git: Git) -> Self {
        Self { git }
    }

    /// The runner.
    pub fn git(&self) -> &Git {
        &self.git
    }

    /// Current status.
    ///
    /// # Errors
    /// git failure or unparsable output.
    pub fn status(&self) -> Result<RepoStatus, VcsError> {
        let o = self.git.run(
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--branch",
                "--untracked-files=all",
            ],
            Kind::Status,
            None,
        )?;
        status::parse(&o.stdout)
    }

    /// Checks `user.name` and `user.email`; never invents them.
    ///
    /// # Errors
    /// [`VcsError::IdentityMissing`] naming the missing keys.
    pub fn check_identity(&self) -> Result<(), VcsError> {
        let mut missing = Vec::new();
        for key in ["user.name", "user.email"] {
            let o = self
                .git
                .exec(&["config", "--get", key], Kind::Local, None)?;
            if o.code != 0 || o.stdout.iter().all(u8::is_ascii_whitespace) {
                missing.push(key);
            }
        }
        if missing.is_empty() {
            Ok(())
        } else {
            Err(VcsError::IdentityMissing(missing))
        }
    }

    /// Stages everything (`add -A`) and commits with `message` (read from stdin).
    /// `hooks == false` is for internal auto-commits: no hooks, no signing.
    /// Returns the new commit, or `None` if there was nothing to commit.
    ///
    /// # Errors
    /// Missing identity or git failure.
    pub fn commit_all(&self, message: &str, hooks: bool) -> Result<Option<String>, VcsError> {
        self.check_identity()?;
        // `--sparse`: without it `add -A` fails on an untracked file outside the
        // sparse-checkout cone. It stages no deletion of the files that are not in
        // the work tree (D124); in a repository that is not sparse it does nothing.
        self.git
            .run(&["add", "-A", "--sparse"], Kind::Local, None)?;
        let quiet = self
            .git
            .exec(&["diff", "--cached", "--quiet"], Kind::Local, None)?;
        if quiet.code == 0 && !self.merge_in_progress()? {
            return Ok(None);
        }
        self.commit(message, hooks)?;
        Ok(Some(
            self.git.run_text(&["rev-parse", "HEAD"], Kind::Local)?,
        ))
    }

    fn commit(&self, message: &str, hooks: bool) -> Result<(), VcsError> {
        let mut args = Vec::new();
        if !hooks {
            args.extend([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
            ]);
        }
        args.extend(["commit", "-q", "-F", "-"]);
        self.git.run(&args, Kind::Local, Some(message.as_bytes()))?;
        Ok(())
    }

    /// Fetches from the upstream remote.
    ///
    /// # Errors
    /// git failure or timeout.
    pub fn fetch(&self) -> Result<(), VcsError> {
        self.git.run(&["fetch", "--prune"], Kind::Network, None)?;
        Ok(())
    }

    /// Pushes the current branch. Without an upstream the first push sets it
    /// (`push -u <remote> <branch>`; the remote is `origin`, or the only one).
    /// Never forces.
    ///
    /// # Errors
    /// No remote or no branch ([`VcsError::Config`]), or git failure (including
    /// a rejected non-fast-forward) or timeout.
    pub fn push(&self) -> Result<(), VcsError> {
        if self.head_sha()?.is_none() {
            return Err(VcsError::Config(
                "there is nothing to push yet: no commit exists. Commit your notes first (Git view, Commit)".into(),
            ));
        }
        let st = self.status()?;
        if st.upstream.is_some() {
            self.git.run(&["push"], Kind::Network, None)?;
            return Ok(());
        }
        let branch = st.branch.ok_or_else(|| {
            VcsError::Config("cannot push a detached HEAD: switch to a branch first".into())
        })?;
        let remote = self.default_remote()?.ok_or_else(|| {
            VcsError::Config(
                "no remote is configured: add one in the Git view (Remote address) first".into(),
            )
        })?;
        self.git
            .run(&["push", "-u", &remote, &branch], Kind::Network, None)?;
        Ok(())
    }

    /// The remote a first push goes to: `origin`, else the only remote.
    ///
    /// # Errors
    /// git failure.
    pub fn default_remote(&self) -> Result<Option<String>, VcsError> {
        let names = self.git.run_text(&["remote"], Kind::Local)?;
        let list: Vec<&str> = names
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        Ok(if list.contains(&"origin") {
            Some("origin".to_owned())
        } else if list.len() == 1 {
            Some(list[0].to_owned())
        } else {
            None
        })
    }

    /// Creates the repository in this folder (branch `main`).
    ///
    /// # Errors
    /// git failure.
    pub fn init(&self) -> Result<(), VcsError> {
        self.git
            .run(&["init", "-q", "-b", "main"], Kind::Local, None)?;
        Ok(())
    }

    /// Sets the address of `origin` (adds the remote if there is none). The URL
    /// is checked first; it may carry credentials, so it never appears in an error.
    ///
    /// # Errors
    /// An unusable URL ([`VcsError::Config`]) or git failure.
    pub fn set_remote(&self, url: &str) -> Result<(), VcsError> {
        let url = url.trim();
        if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_whitespace) {
            return Err(VcsError::Config(
                "the remote address is empty or not a valid git URL".into(),
            ));
        }
        let exists = self
            .git
            .exec(&["remote", "get-url", "origin"], Kind::Local, None)?
            .code
            == 0;
        let verb = if exists { "set-url" } else { "add" };
        self.git
            .run(&["remote", verb, "origin", url], Kind::Local, None)?;
        Ok(())
    }

    /// Sets `user.name` and `user.email` for this repository only.
    ///
    /// # Errors
    /// Empty values or git failure.
    pub fn set_identity(&self, name: &str, email: &str) -> Result<(), VcsError> {
        let (name, email) = (name.trim(), email.trim());
        if name.is_empty() || email.is_empty() || !email.contains('@') {
            return Err(VcsError::Config(
                "enter your name and an e-mail address".into(),
            ));
        }
        self.git
            .run(&["config", "user.name", name], Kind::Local, None)?;
        self.git
            .run(&["config", "user.email", email], Kind::Local, None)?;
        Ok(())
    }

    /// The commit the upstream branch points to (after a fetch).
    ///
    /// # Errors
    /// No upstream or git failure.
    pub fn upstream_sha(&self) -> Result<String, VcsError> {
        self.git
            .run_text(&["rev-parse", "--verify", "-q", "@{u}"], Kind::Local)
    }

    /// Fetches, then fast-forwards to the upstream; fails if that is not a
    /// fast-forward.
    ///
    /// # Errors
    /// git failure.
    pub fn pull_ff_only(&self) -> Result<(), VcsError> {
        self.fetch()?;
        self.git
            .run(&["merge", "--ff-only", "-q", "@{u}"], Kind::Local, None)?;
        Ok(())
    }

    fn is_ancestor(&self, a: &str, b: &str) -> Result<bool, VcsError> {
        let o = self
            .git
            .exec(&["merge-base", "--is-ancestor", a, b], Kind::Local, None)?;
        match o.code {
            0 => Ok(true),
            1 => Ok(false),
            code => Err(crate::GitError {
                code: Some(code),
                stderr_tail: o.stderr.trim_end().to_owned(),
                timed_out: false,
                subcommand: "merge-base".to_owned(),
            }
            .into()),
        }
    }

    /// Fetches and brings in the upstream: fast-forward if possible, else a
    /// merge that is started but not committed. Never stashes.
    ///
    /// # Errors
    /// A merge is already in progress, no upstream, tracked files with local
    /// changes that the incoming change touches ([`VcsError::DirtyTracked`]),
    /// or git failure.
    pub fn pull(&self) -> Result<PullOutcome, VcsError> {
        if self.merge_in_progress()? {
            return Err(VcsError::Config(
                "a merge is in progress: complete or abort it first".into(),
            ));
        }
        self.fetch()?;
        let upstream = self.upstream_sha()?;
        let name = self
            .status()?
            .upstream
            .unwrap_or_else(|| "upstream".to_owned());
        if self.is_ancestor(&upstream, "HEAD")? {
            return Ok(PullOutcome::UpToDate);
        }
        let dirty = self.dirty_tracked_files_touched_by(&upstream)?;
        if !dirty.is_empty() {
            return Err(VcsError::DirtyTracked(dirty));
        }
        if self.is_ancestor("HEAD", &upstream)? {
            self.git
                .run(&["merge", "--ff-only", "-q", &upstream], Kind::Local, None)?;
            return Ok(PullOutcome::FastForwarded);
        }
        Ok(match self.merge_no_commit(&upstream)? {
            MergeOutcome::Ok => PullOutcome::Merging { upstream: name },
            MergeOutcome::Conflicts(files) => PullOutcome::Conflicts {
                upstream: name,
                files,
            },
        })
    }

    /// Dry run of merging `upstream` into HEAD; returns the conflicting paths
    /// (empty if clean). Touches neither index nor work tree.
    ///
    /// # Errors
    /// git failure other than "conflicts".
    pub fn will_conflict(&self, upstream: &str) -> Result<Vec<String>, VcsError> {
        let o = self.git.exec(
            &[
                "merge-tree",
                "--write-tree",
                "--name-only",
                "-z",
                "HEAD",
                upstream,
            ],
            Kind::Local,
            None,
        )?;
        match o.code {
            0 => Ok(Vec::new()),
            1 => {
                // <tree> NUL <path> NUL ... NUL <messages>
                let mut parts = o.stdout.split(|c| *c == 0);
                let _tree = parts.next();
                Ok(parts
                    .take_while(|p| !p.is_empty())
                    .map(|p| String::from_utf8_lossy(p).into_owned())
                    .collect())
            }
            code => Err(crate::GitError {
                code: Some(code),
                stderr_tail: o.stderr.trim_end().to_owned(),
                timed_out: false,
                subcommand: "merge-tree".to_owned(),
            }
            .into()),
        }
    }

    /// Tracked files with local changes that the incoming `upstream` changes
    /// too (the "commit first" refusal).
    ///
    /// # Errors
    /// git failure.
    pub fn dirty_tracked_files_touched_by(&self, upstream: &str) -> Result<Vec<String>, VcsError> {
        let dirty = self.status()?.dirty_tracked();
        if dirty.is_empty() {
            return Ok(dirty);
        }
        let range = format!("HEAD...{upstream}");
        let o = self
            .git
            .run(&["diff", "--name-only", "-z", &range], Kind::Local, None)?;
        let incoming: Vec<String> = split_nul(&o.stdout).collect();
        let mut hit: Vec<String> = dirty.into_iter().filter(|d| incoming.contains(d)).collect();
        hit.sort();
        hit.dedup();
        Ok(hit)
    }

    /// Starts `merge --no-ff --no-commit upstream` with diff3 conflict style.
    ///
    /// # Errors
    /// git refuses (e.g. local changes would be overwritten) or fails.
    pub fn merge_no_commit(&self, upstream: &str) -> Result<MergeOutcome, VcsError> {
        let o = self.git.exec(
            &[
                "-c",
                "merge.conflictStyle=diff3",
                "merge",
                "--no-ff",
                "--no-commit",
                upstream,
            ],
            Kind::Local,
            None,
        )?;
        if o.code == 0 {
            return Ok(MergeOutcome::Ok);
        }
        let files = self.list_unmerged()?;
        if o.code == 1 && !files.is_empty() {
            return Ok(MergeOutcome::Conflicts(files));
        }
        Err(crate::GitError {
            code: Some(o.code),
            stderr_tail: o.stderr.trim_end().to_owned(),
            timed_out: false,
            subcommand: "merge".to_owned(),
        }
        .into())
    }

    /// The commit `HEAD` points to; `None` on a branch without commits.
    ///
    /// # Errors
    /// git failure.
    pub fn head_sha(&self) -> Result<Option<String>, VcsError> {
        self.rev("HEAD")
    }

    /// The commit being merged (`MERGE_HEAD`), if a merge is in progress.
    ///
    /// # Errors
    /// git failure.
    pub fn merge_head_sha(&self) -> Result<Option<String>, VcsError> {
        self.rev("MERGE_HEAD")
    }

    fn rev(&self, name: &str) -> Result<Option<String>, VcsError> {
        let o = self
            .git
            .exec(&["rev-parse", "-q", "--verify", name], Kind::Local, None)?;
        Ok((o.code == 0)
            .then(|| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|s| !s.is_empty()))
    }

    /// Paths whose content differs between the commits `a` and `b` (both sides
    /// of a rename are listed).
    ///
    /// # Errors
    /// git failure.
    pub fn changed_between(&self, a: &str, b: &str) -> Result<Vec<String>, VcsError> {
        let o = self.git.run(
            &["diff", "--name-only", "--no-renames", "-z", a, b],
            Kind::Local,
            None,
        )?;
        Ok(split_nul(&o.stdout).collect())
    }

    /// Whether a merge is waiting to be completed or aborted.
    ///
    /// # Errors
    /// git failure.
    pub fn merge_in_progress(&self) -> Result<bool, VcsError> {
        let o = self.git.exec(
            &["rev-parse", "-q", "--verify", "MERGE_HEAD"],
            Kind::Local,
            None,
        )?;
        Ok(o.code == 0)
    }

    /// Unmerged paths, sorted and unique.
    ///
    /// # Errors
    /// git failure.
    pub fn list_unmerged(&self) -> Result<Vec<String>, VcsError> {
        let o = self.git.run(&["ls-files", "-u", "-z"], Kind::Local, None)?;
        let mut v: Vec<String> = split_nul(&o.stdout)
            .filter_map(|rec| rec.split_once('\t').map(|(_, p)| p.to_owned()))
            .collect();
        v.sort();
        v.dedup();
        Ok(v)
    }

    /// Marks `path` (vault-repo relative) as resolved: stages its current state,
    /// including a deletion.
    ///
    /// # Errors
    /// git failure.
    pub fn mark_resolved(&self, path: &str) -> Result<(), VcsError> {
        self.git
            .run(&["add", "-A", "--", path], Kind::Local, None)?;
        Ok(())
    }

    /// Commits the merge with `message`. Hooks run (user-initiated).
    ///
    /// # Errors
    /// [`VcsError::Unresolved`] while paths are unmerged; identity or git failure.
    pub fn complete_merge(&self, message: &str) -> Result<(), VcsError> {
        self.complete_merge_with(message, true)
    }

    /// Like [`Repo::complete_merge`] for the app's own merge commits of backup
    /// repositories: no hooks, no signing.
    ///
    /// # Errors
    /// See [`Repo::complete_merge`].
    pub fn complete_merge_auto(&self, message: &str) -> Result<(), VcsError> {
        self.complete_merge_with(message, false)
    }

    fn complete_merge_with(&self, message: &str, hooks: bool) -> Result<(), VcsError> {
        let left = self.list_unmerged()?;
        if !left.is_empty() {
            return Err(VcsError::Unresolved(left));
        }
        self.check_identity()?;
        self.commit(message, hooks)
    }

    /// Abandons the merge; the work tree returns to the pre-merge state.
    ///
    /// # Errors
    /// git failure.
    pub fn abort_merge(&self) -> Result<(), VcsError> {
        self.git.run(&["merge", "--abort"], Kind::Local, None)?;
        Ok(())
    }

    fn lock_path(&self) -> Result<PathBuf, VcsError> {
        let rel = self
            .git
            .run_text(&["rev-parse", "--git-path", "index.lock"], Kind::Local)?;
        Ok(self.git.path().join(rel))
    }

    /// Reports an existing `index.lock` and its age.
    ///
    /// # Errors
    /// git failure.
    pub fn lock_info(&self) -> Result<Option<LockInfo>, VcsError> {
        let path = self.lock_path()?;
        match std::fs::metadata(&path) {
            Ok(m) => Ok(Some(LockInfo {
                age: m.modified()?.elapsed().unwrap_or_default(),
                path,
            })),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Removes `index.lock` iff it is older than `min_age` and no git process
    /// runs in this repository. Returns whether it was removed.
    ///
    /// # Errors
    /// git or file system failure.
    pub fn remove_stale_lock(&self, min_age: Duration) -> Result<bool, VcsError> {
        let Some(l) = self.lock_info()? else {
            return Ok(false);
        };
        if l.age < min_age || git_running_in(self.git.path()) {
            return Ok(false);
        }
        std::fs::remove_file(&l.path)?;
        Ok(true)
    }
}

/// Whether some `git` process has its working directory inside `repo`
/// (conservatively `true` if `/proc` cannot be read).
pub fn git_running_in(repo: &Path) -> bool {
    let Ok(repo) = repo.canonicalize() else {
        return true;
    };
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return true;
    };
    dir.flatten().any(|e| {
        let p = e.path();
        let is_git =
            std::fs::read_to_string(p.join("comm")).is_ok_and(|c| c.trim().starts_with("git"));
        is_git && std::fs::read_link(p.join("cwd")).is_ok_and(|c| c.starts_with(&repo))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::*;

    fn write(r: &Repo, f: &str, s: &str) {
        std::fs::write(r.git().path().join(f), s).unwrap();
    }
    fn read(r: &Repo, f: &str) -> String {
        std::fs::read_to_string(r.git().path().join(f)).unwrap()
    }
    fn commit(r: &Repo, m: &str) {
        r.commit_all(m, false).unwrap().unwrap();
    }

    /// Two clones of one bare remote, both with `f.txt` committed and pushed.
    fn pair() -> (Sandbox, Repo, Repo) {
        let sb = Sandbox::new();
        let remote = sb.bare("remote.git");
        let a = sb.clone_of(&remote, "a");
        write(&a, "f.txt", "one\ntwo\nthree\n");
        commit(&a, "init");
        a.git()
            .run(&["push", "-u", "origin", "HEAD"], Kind::Network, None)
            .unwrap();
        let b = sb.clone_of(&remote, "b");
        (sb, a, b)
    }

    #[test]
    fn identity_missing_is_error() {
        let sb = Sandbox::new();
        let r = sb.init_no_identity("x");
        write(&r, "a", "a");
        match r.commit_all("m", false) {
            Err(VcsError::IdentityMissing(k)) => assert_eq!(k, ["user.name", "user.email"]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn commit_nothing_and_message() {
        let sb = Sandbox::new();
        let r = sb.init("x");
        assert_eq!(r.commit_all("m", false).unwrap(), None);
        write(&r, "a", "a");
        assert!(
            r.commit_all("hello\n\nbody `$(x)` \"q\"", false)
                .unwrap()
                .is_some()
        );
        let msg = r
            .git()
            .run_text(&["log", "-1", "--format=%B"], Kind::Local)
            .unwrap();
        assert_eq!(msg, "hello\n\nbody `$(x)` \"q\"");
        assert!(r.status().unwrap().is_clean());
    }

    #[test]
    fn auto_commit_skips_hooks_but_user_commit_runs_them() {
        let sb = Sandbox::new();
        let r = sb.init("x");
        let hook = r.git().path().join(".git/hooks/pre-commit");
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        write(&r, "a", "a");
        assert!(r.commit_all("auto", false).unwrap().is_some());
        write(&r, "a", "b");
        assert!(r.commit_all("user", true).is_err());
    }

    #[test]
    fn ff_pull() {
        let (_sb, a, b) = pair();
        write(&a, "g.txt", "new\n");
        commit(&a, "g");
        a.push().unwrap();
        b.pull_ff_only().unwrap();
        assert_eq!(read(&b, "g.txt"), "new\n");
        let s = b.status().unwrap();
        assert_eq!((s.ahead, s.behind), (0, 0));
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
    }

    #[test]
    fn push_before_the_first_commit_says_what_to_do() {
        let sb = Sandbox::new();
        let remote = sb.bare("remote.git");
        let a = sb.clone_of(&remote, "a");
        let e = a.push().unwrap_err().to_string();
        assert!(e.contains("Commit your notes first"), "{e}");
        assert!(!e.contains("refspec"), "{e}");
    }

    #[test]
    fn push_never_forces() {
        let (_sb, a, b) = pair();
        write(&a, "f.txt", "A\ntwo\nthree\n");
        commit(&a, "a");
        a.push().unwrap();
        write(&b, "f.txt", "B\ntwo\nthree\n");
        commit(&b, "b");
        assert!(b.push().is_err());
        assert!(b.pull_ff_only().is_err());
        // remote still has A's commit
        b.fetch().unwrap();
        let u = b.upstream_sha().unwrap();
        let msg = b
            .git()
            .run_text(&["log", "-1", "--format=%s", &u], Kind::Local)
            .unwrap();
        assert_eq!(msg, "a");
    }

    fn diverge(a: &Repo, b: &Repo) -> String {
        write(a, "f.txt", "remote\ntwo\nthree\n");
        write(a, "other.txt", "o\n");
        commit(a, "remote change");
        a.push().unwrap();
        write(b, "f.txt", "local\ntwo\nthree\n");
        commit(b, "local change");
        b.fetch().unwrap();
        b.upstream_sha().unwrap()
    }

    #[test]
    fn heads_and_changed_files() {
        let (_sb, a, b) = pair();
        let before = b.head_sha().unwrap().unwrap();
        assert!(b.merge_head_sha().unwrap().is_none());
        let u = diverge(&a, &b);
        let after = b.head_sha().unwrap().unwrap();
        assert_ne!(before, after);
        assert_eq!(b.changed_between(&before, &after).unwrap(), ["f.txt"]);
        // Upstream differs from the local branch in both files.
        assert_eq!(
            b.changed_between(&after, &u).unwrap(),
            ["f.txt", "other.txt"]
        );
        b.merge_no_commit(&u).unwrap();
        assert_eq!(b.merge_head_sha().unwrap().as_deref(), Some(u.as_str()));
    }

    #[test]
    fn conflicting_merge_resolve_and_complete() {
        let (_sb, a, b) = pair();
        let u = diverge(&a, &b);
        assert_eq!(b.will_conflict(&u).unwrap(), ["f.txt"]);
        assert!(b.dirty_tracked_files_touched_by(&u).unwrap().is_empty());
        assert!(!b.merge_in_progress().unwrap());
        assert_eq!(
            b.merge_no_commit(&u).unwrap(),
            MergeOutcome::Conflicts(vec!["f.txt".into()])
        );
        let t = read(&b, "f.txt");
        assert!(t.contains("<<<<<<<") && t.contains("|||||||") && t.contains(">>>>>>>"));
        assert!(t.contains("local") && t.contains("remote") && t.contains("one"));
        assert!(b.merge_in_progress().unwrap());
        assert!(b.status().unwrap().has_conflicts());
        assert!(matches!(
            b.complete_merge("m"),
            Err(VcsError::Unresolved(_))
        ));
        write(&b, "f.txt", "local+remote\ntwo\nthree\n");
        b.mark_resolved("f.txt").unwrap();
        assert!(b.list_unmerged().unwrap().is_empty());
        b.complete_merge("merge remote").unwrap();
        assert!(!b.merge_in_progress().unwrap());
        let parents = b
            .git()
            .run_text(&["rev-list", "--parents", "-n1", "HEAD"], Kind::Local)
            .unwrap();
        assert_eq!(parents.split(' ').count(), 3);
        assert_eq!(read(&b, "other.txt"), "o\n");
        b.push().unwrap();
    }

    #[test]
    fn abort_restores_local_text() {
        let (_sb, a, b) = pair();
        let u = diverge(&a, &b);
        b.merge_no_commit(&u).unwrap();
        b.abort_merge().unwrap();
        assert!(!b.merge_in_progress().unwrap());
        assert_eq!(read(&b, "f.txt"), "local\ntwo\nthree\n");
        assert!(!b.git().path().join("other.txt").exists());
        assert!(b.status().unwrap().is_clean());
    }

    #[test]
    fn clean_merge_needs_completion() {
        let (_sb, a, b) = pair();
        write(&a, "g.txt", "g\n");
        commit(&a, "g");
        a.push().unwrap();
        write(&b, "h.txt", "h\n");
        commit(&b, "h");
        b.fetch().unwrap();
        let u = b.upstream_sha().unwrap();
        assert!(b.will_conflict(&u).unwrap().is_empty());
        assert_eq!(b.merge_no_commit(&u).unwrap(), MergeOutcome::Ok);
        assert!(b.merge_in_progress().unwrap());
        b.complete_merge("merge").unwrap();
        assert!(b.status().unwrap().is_clean());
    }

    #[test]
    fn dirty_tracked_refusal() {
        let (_sb, a, b) = pair();
        write(&a, "f.txt", "remote\ntwo\nthree\n");
        write(&a, "x.txt", "x\n");
        commit(&a, "r");
        a.push().unwrap();
        b.fetch().unwrap();
        let u = b.upstream_sha().unwrap();
        write(&b, "f.txt", "dirty\n");
        write(&b, "untracked.txt", "u\n");
        assert_eq!(b.dirty_tracked_files_touched_by(&u).unwrap(), ["f.txt"]);
        assert!(b.merge_no_commit(&u).is_err());
        assert_eq!(read(&b, "f.txt"), "dirty\n");
    }

    #[test]
    fn nested_repo_excluded_from_parent_add() {
        let sb = Sandbox::new();
        let root = sb.init("vault");
        let nested = sb.init_at(&root.git().path().join("shared"));
        write(&nested, "n.md", "n\n");
        write(&root, "a.md", "a\n");
        crate::exclude::update(root.git().path(), &[PathBuf::from("shared")]).unwrap();
        commit(&root, "root");
        let files = root.git().run_text(&["ls-files"], Kind::Local).unwrap();
        assert_eq!(files, "a.md");
        // and the nested repo is untouched
        assert!(
            nested
                .status()
                .unwrap()
                .files
                .iter()
                .any(|(p, _)| p == "n.md")
        );
        // the root status does not list it either
        assert!(root.status().unwrap().is_clean());
    }

    /// A clone whose work tree holds only `a/` (cone mode); `b/` is skip-worktree.
    fn sparse_clone() -> (Sandbox, Repo) {
        let sb = Sandbox::new();
        let remote = sb.bare("remote.git");
        let seed = sb.clone_of(&remote, "seed");
        for f in ["a/x.md", "b/y.md", "top.md"] {
            std::fs::create_dir_all(seed.git().path().join(f).parent().unwrap()).unwrap();
            write(&seed, f, "one\n");
        }
        commit(&seed, "init");
        seed.git()
            .run(&["push", "-u", "origin", "HEAD"], Kind::Network, None)
            .unwrap();
        let r = sb.clone_of(&remote, "sparse");
        r.git()
            .run(
                &["sparse-checkout", "set", "--cone", "--", "a"],
                Kind::Local,
                None,
            )
            .unwrap();
        assert!(!r.git().path().join("b").exists());
        (sb, r)
    }

    /// D124 (I3): in a sparse repository the backup commit neither fails on an
    /// untracked file inside an excluded folder, nor stages the deletion of the
    /// excluded folder's files that are not in the work tree.
    #[test]
    fn commit_all_in_a_sparse_repo_keeps_excluded_folders() {
        let (_sb, r) = sparse_clone();
        write(&r, "a/x.md", "edited\n");
        std::fs::create_dir(r.git().path().join("b")).unwrap();
        write(&r, "b/new.md", "new\n");
        commit(&r, "backup");
        let tree = r
            .git()
            .run_text(&["ls-tree", "-r", "--name-only", "HEAD"], Kind::Local)
            .unwrap();
        let mut files: Vec<&str> = tree.lines().collect();
        files.sort_unstable();
        assert_eq!(files, ["a/x.md", "b/new.md", "b/y.md", "top.md"]);
        assert_eq!(read(&r, "b/new.md"), "new\n");
        // Nothing is left over.
        assert!(r.status().unwrap().is_clean());
        // And a second backup has nothing to do.
        assert_eq!(r.commit_all("again", false).unwrap(), None);
    }

    #[test]
    fn stale_lock() {
        let sb = Sandbox::new();
        let r = sb.init("x");
        assert_eq!(r.lock_info().unwrap(), None);
        let lock = r.git().path().join(".git/index.lock");
        std::fs::write(&lock, "").unwrap();
        let info = r.lock_info().unwrap().unwrap();
        assert_eq!(info.path, lock);
        assert!(!r.remove_stale_lock(Duration::from_secs(600)).unwrap());
        assert!(lock.exists());
        assert!(r.remove_stale_lock(Duration::ZERO).unwrap());
        assert!(!lock.exists());
    }
}
