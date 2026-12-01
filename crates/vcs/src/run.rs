//! The git runner. No shell: argv goes to `std::process::Command`.

use crate::VcsError;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Minimum supported git version (merge-tree --write-tree).
pub const MIN_VERSION: (u32, u32) = (2, 38);
/// Timeout for local commands.
pub const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);
/// Timeout for commands that talk to a remote.
pub const NETWORK_TIMEOUT: Duration = Duration::from_secs(120);
/// Timeout for clones and checkouts that fetch objects on demand: a big
/// repository takes minutes. The user can cancel meanwhile.
pub const CLONE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Minimum git version for `sparse-checkout set --cone`.
pub const SPARSE_MIN_VERSION: (u32, u32) = (2, 35);
const STDOUT_CAP: usize = 64 * 1024 * 1024;
const STDERR_CAP: usize = 256 * 1024;
const TAIL_BYTES: usize = 2000;
const READER_GRACE: Duration = Duration::from_millis(500);

/// A failed git invocation. Holds no argv (it could contain secrets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitError {
    /// Exit code; `None` if killed or ended by a signal.
    pub code: Option<i32>,
    /// Last bytes of stderr.
    pub stderr_tail: String,
    /// Killed because the timeout expired.
    pub timed_out: bool,
    /// The git subcommand (never its arguments).
    pub subcommand: String,
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.explain().0)
    }
}

impl std::error::Error for GitError {}

impl GitError {
    /// One readable sentence for the user and, if there is any, git's own words (the details).
    /// Never contains Rust debug text such as `Some(128)`.
    #[must_use]
    pub fn explain(&self) -> (String, Option<String>) {
        let sub = &self.subcommand;
        if self.timed_out {
            return (
                format!("git {sub} timed out: the remote did not answer in time."),
                None,
            );
        }
        let raw = self.stderr_tail.trim();
        let low = raw.to_ascii_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|n| low.contains(n));
        let sentence = if has(&["non-fast-forward", "fetch first", "[rejected]"]) {
            "The remote has newer commits than yours. Pull first, then push again.".to_owned()
        } else if has(&[
            "could not resolve host",
            "unable to access",
            "connection refused",
            "connection timed out",
            "network is unreachable",
            "could not read from remote",
        ]) && !has(&["permission denied", "authentication failed"])
        {
            "The remote cannot be reached. Check the network connection and the remote's address."
                .to_owned()
        } else if has(&[
            "permission denied",
            "authentication failed",
            "could not read username",
            "terminal prompts disabled",
            "access denied",
        ]) {
            "The remote refused access. Check your credentials or SSH key.".to_owned()
        } else if has(&[
            "does not appear to be a git repository",
            "repository not found",
            "not found",
        ]) && sub != "init"
        {
            "The remote repository was not found. Check its address.".to_owned()
        } else if has(&["no upstream branch"]) {
            "This branch has no upstream yet. Push it once to the remote to create one.".to_owned()
        } else if has(&["not a git repository"]) {
            "This folder is not a git repository.".to_owned()
        } else {
            let line = raw
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("")
                .trim_start_matches("fatal: ")
                .trim_start_matches("error: ")
                .trim_end_matches('.');
            if line.is_empty() {
                format!("git {sub} failed.")
            } else {
                format!("git {sub} failed: {line}.")
            }
        };
        let details = (!raw.is_empty()).then(|| raw.to_owned());
        (sentence, details)
    }
}

/// What a process left behind.
#[derive(Debug)]
pub struct RawOutput {
    /// Exit code; `None` if killed or ended by a signal.
    pub code: Option<i32>,
    /// Captured stdout (capped).
    pub stdout: Vec<u8>,
    /// Captured stderr (capped).
    pub stderr: Vec<u8>,
    /// The timeout expired and the process group was killed.
    pub timed_out: bool,
    /// The cancel flag was raised and the process group was killed.
    pub cancelled: bool,
}

fn drain<R: Read + Send + 'static>(mut r: R, cap: usize) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    drop(std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buf = [0u8; 8192];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            let room = cap.saturating_sub(kept.len());
            kept.extend_from_slice(&buf[..n.min(room)]);
        }
        let _ = tx.send(kept);
    }));
    rx
}

fn kill_group(child: &Child) {
    use rustix::process::{Pid, Signal, kill_process_group};
    if let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) {
        let _ = kill_process_group(pid, Signal::KILL);
    }
}

/// Runs `cmd` in its own process group; on timeout the whole group is killed.
/// `stdin` is written on a thread (null stdin if `None`).
///
/// # Errors
/// Fails if the process cannot be started.
pub fn run_process(
    cmd: Command,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
) -> std::io::Result<RawOutput> {
    run_process_cancel(cmd, stdin, timeout, None)
}

/// [`run_process`] that also kills the process group once `cancel` is set.
///
/// # Errors
/// Fails if the process cannot be started.
pub fn run_process_cancel(
    mut cmd: Command,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<RawOutput> {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .process_group(0);
    let mut child = cmd.spawn()?;
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        drop(std::thread::spawn(move || {
            let _ = pipe.write_all(&data);
        }));
    }
    let out = child.stdout.take().map(|s| drain(s, STDOUT_CAP));
    let err = child.stderr.take().map(|s| drain(s, STDERR_CAP));
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let mut cancelled = false;
    let code = loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            cancelled = true;
            kill_group(&child);
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if Instant::now() >= deadline => {
                timed_out = true;
                kill_group(&child);
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(2)),
            Err(_) => break None,
        }
    };
    let grab = |rx: Option<mpsc::Receiver<Vec<u8>>>| {
        rx.and_then(|rx| rx.recv_timeout(READER_GRACE).ok())
            .unwrap_or_default()
    };
    Ok(RawOutput {
        code,
        stdout: grab(out),
        stderr: grab(err),
        timed_out,
        cancelled,
    })
}

/// What kind of command this is: picks timeout and environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Local command, 30 s.
    Local,
    /// Talks to a remote, 120 s.
    Network,
    /// `status`: local, and takes no optional locks.
    Status,
    /// A clone or a checkout that may download a lot: [`CLONE_TIMEOUT`].
    Clone,
}

/// Result of [`Git::exec`].
#[derive(Debug)]
pub struct Output {
    /// Exit code (never `None`: a kill is an error).
    pub code: i32,
    /// stdout.
    pub stdout: Vec<u8>,
    /// stderr, lossy UTF-8.
    pub stderr: String,
}

/// A handle on one repository.
#[derive(Clone)]
pub struct Git {
    repo: PathBuf,
    extra_env: Vec<(String, String)>,
    local_timeout: Duration,
    network_timeout: Duration,
    clone_timeout: Duration,
    cancel: Option<Arc<AtomicBool>>,
}

// Deliberately no env: it may carry secrets.
impl std::fmt::Debug for Git {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Git").field("repo", &self.repo).finish()
    }
}

/// The subcommand: first argument after leading `-c key=value` pairs.
fn subcommand_of(args: &[&str]) -> String {
    let mut i = 0;
    while args.get(i) == Some(&"-c") {
        i += 2;
    }
    args.get(i).copied().unwrap_or("").to_owned()
}

fn tail(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    let s = s.trim_end();
    if s.len() <= TAIL_BYTES {
        return s.to_owned();
    }
    let mut start = s.len() - TAIL_BYTES;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    s[start..].to_owned()
}

impl Git {
    /// A runner for the repository at `repo` (the work tree root).
    pub fn new(repo: impl Into<PathBuf>) -> Self {
        Self {
            repo: repo.into(),
            extra_env: Vec::new(),
            local_timeout: LOCAL_TIMEOUT,
            network_timeout: NETWORK_TIMEOUT,
            clone_timeout: CLONE_TIMEOUT,
            cancel: None,
        }
    }

    /// Overrides the timeout of [`Kind::Clone`] commands.
    #[must_use]
    pub fn clone_timeout(mut self, d: Duration) -> Self {
        self.clone_timeout = d;
        self
    }

    /// Kills the running command and fails with [`VcsError::Cancelled`] once
    /// `flag` is set.
    #[must_use]
    pub fn cancel_on(mut self, flag: Arc<AtomicBool>) -> Self {
        self.cancel = Some(flag);
        self
    }

    /// The same runner without a cancel flag (for work that must finish, such as
    /// undoing a cancelled change).
    #[must_use]
    pub fn uncancellable(&self) -> Self {
        Self {
            cancel: None,
            ..self.clone()
        }
    }

    /// Adds an environment variable (applied last; used by tests for isolation).
    #[must_use]
    pub fn env(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.extra_env.push((k.into(), v.into()));
        self
    }

    /// Overrides the timeouts.
    #[must_use]
    pub fn timeouts(mut self, local: Duration, network: Duration) -> Self {
        self.local_timeout = local;
        self.network_timeout = network;
        self
    }

    /// The repository directory.
    pub fn path(&self) -> &Path {
        &self.repo
    }

    fn command(&self, args: &[&str], kind: Kind) -> Command {
        let mut c = Command::new("git");
        c.arg("--no-pager")
            .arg("-C")
            .arg(&self.repo)
            .args(["-c", "color.ui=never", "-c", "core.quotepath=off"])
            .args(args);
        for v in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_COMMON_DIR",
            "GIT_PREFIX",
        ] {
            c.env_remove(v);
        }
        c.env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .env("LC_ALL", "C")
            .env("GIT_EDITOR", "true")
            .env("GIT_MERGE_AUTOEDIT", "no")
            .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes");
        if kind == Kind::Status {
            c.env("GIT_OPTIONAL_LOCKS", "0");
        }
        for (k, v) in &self.extra_env {
            c.env(k, v);
        }
        c
    }

    /// Runs git and returns the output whatever the exit code is.
    ///
    /// `args` may start with `-c key=value` pairs. `stdin` is for data such as
    /// commit messages and credentials; never put secrets into `args`.
    ///
    /// # Errors
    /// Fails if git cannot start, was killed on timeout, or died on a signal.
    pub fn exec(
        &self,
        args: &[&str],
        kind: Kind,
        stdin: Option<&[u8]>,
    ) -> Result<Output, VcsError> {
        let subcommand = subcommand_of(args);
        let timeout = match kind {
            Kind::Network => self.network_timeout,
            Kind::Clone => self.clone_timeout,
            Kind::Local | Kind::Status => self.local_timeout,
        };
        let raw = run_process_cancel(
            self.command(args, kind),
            stdin.map(<[u8]>::to_vec),
            timeout,
            self.cancel.as_deref(),
        )
        .map_err(|e| VcsError::Spawn(e.to_string()))?;
        if raw.cancelled {
            return Err(VcsError::Cancelled);
        }
        match raw.code {
            Some(code) if !raw.timed_out => Ok(Output {
                code,
                stdout: raw.stdout,
                stderr: String::from_utf8_lossy(&raw.stderr).into_owned(),
            }),
            code => Err(GitError {
                code,
                stderr_tail: tail(&raw.stderr),
                timed_out: raw.timed_out,
                subcommand,
            }
            .into()),
        }
    }

    /// Like [`Git::exec`] but a non-zero exit is an error.
    ///
    /// # Errors
    /// See [`Git::exec`]; plus [`GitError`] on non-zero exit.
    pub fn run(&self, args: &[&str], kind: Kind, stdin: Option<&[u8]>) -> Result<Output, VcsError> {
        let out = self.exec(args, kind, stdin)?;
        if out.code == 0 {
            Ok(out)
        } else {
            let subcommand = subcommand_of(args);
            Err(GitError {
                code: Some(out.code),
                stderr_tail: tail(out.stderr.as_bytes()),
                timed_out: false,
                subcommand,
            }
            .into())
        }
    }

    /// Runs git and returns trimmed stdout.
    ///
    /// # Errors
    /// See [`Git::run`].
    pub fn run_text(&self, args: &[&str], kind: Kind) -> Result<String, VcsError> {
        let o = self.run(args, kind, None)?;
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
    }
}

/// Checks that `version` supports sparse checkout (cone mode).
///
/// # Errors
/// [`VcsError::GitTooOld`] below [`SPARSE_MIN_VERSION`].
pub fn require_sparse(version: (u32, u32)) -> Result<(), VcsError> {
    if version < SPARSE_MIN_VERSION {
        return Err(VcsError::GitTooOld {
            found: format!("{}.{}", version.0, version.1),
            need: format!("{}.{}", SPARSE_MIN_VERSION.0, SPARSE_MIN_VERSION.1),
        });
    }
    Ok(())
}

/// Parses the output of `git --version` into (major, minor).
///
/// # Errors
/// Fails on unexpected text.
pub fn parse_version(s: &str) -> Result<(u32, u32), VcsError> {
    let v = s
        .trim()
        .strip_prefix("git version ")
        .ok_or_else(|| VcsError::Parse(s.trim().to_owned()))?;
    let mut it = v.split(|c: char| !c.is_ascii_digit());
    let mut num = || it.next().and_then(|n| n.parse::<u32>().ok());
    match (num(), num()) {
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err(VcsError::Parse(s.trim().to_owned())),
    }
}

/// Checks that git runs and is at least [`MIN_VERSION`].
///
/// # Errors
/// [`VcsError::Spawn`] if git is missing, [`VcsError::GitTooOld`] if too old.
pub fn check_version() -> Result<(u32, u32), VcsError> {
    let mut c = Command::new("git");
    c.arg("--version");
    let raw = run_process(c, None, LOCAL_TIMEOUT).map_err(|e| VcsError::Spawn(e.to_string()))?;
    let text = String::from_utf8_lossy(&raw.stdout).into_owned();
    let v = parse_version(&text)?;
    if v < MIN_VERSION {
        return Err(VcsError::GitTooOld {
            found: format!("{}.{}", v.0, v.1),
            need: format!("{}.{}", MIN_VERSION.0, MIN_VERSION.1),
        });
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("git version 2.56.1\n").unwrap(), (2, 56));
        assert_eq!(
            parse_version("git version 2.39.3 (Apple Git-145)").unwrap(),
            (2, 39)
        );
        assert!(parse_version("hello").is_err());
        assert!(check_version().is_ok());
    }

    #[test]
    fn sparse_needs_2_35() {
        assert!(require_sparse((2, 35)).is_ok());
        assert!(require_sparse((3, 0)).is_ok());
        let e = require_sparse((2, 34)).unwrap_err();
        assert_eq!(e.to_string(), "git 2.34 is too old, need at least 2.35");
    }

    #[test]
    fn cancel_kills_the_group() {
        let flag = Arc::new(AtomicBool::new(false));
        let f2 = Arc::clone(&flag);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            f2.store(true, Ordering::Relaxed);
        });
        let mut c = Command::new("sh");
        c.args(["-c", "sleep 30 & sleep 30"]);
        let start = Instant::now();
        let o = run_process_cancel(c, None, Duration::from_secs(20), Some(&flag)).unwrap();
        t.join().unwrap();
        assert!(o.cancelled && !o.timed_out);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn timeout_kills_group() {
        let mut c = Command::new("sh");
        c.args(["-c", "sleep 30 & sleep 30"]);
        let t = Instant::now();
        let o = run_process(c, None, Duration::from_millis(200)).unwrap();
        assert!(o.timed_out);
        assert_eq!(o.code, None);
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn stdin_and_output() {
        let c = Command::new("cat");
        let o = run_process(c, Some(b"secret".to_vec()), Duration::from_secs(5)).unwrap();
        assert_eq!(o.stdout, b"secret");
        assert_eq!(o.code, Some(0));
    }

    #[test]
    fn git_timeout_is_error() {
        let dir = tempfile::tempdir().unwrap();
        let g = Git::new(dir.path());
        let e = g.run(&["--version"], Kind::Local, None).unwrap();
        assert_eq!(e.code, 0);
        let bad = g
            .run(&["rev-parse", "HEAD"], Kind::Local, None)
            .unwrap_err();
        match bad {
            VcsError::Git(ge) => {
                assert_eq!(ge.subcommand, "rev-parse");
                assert!(!ge.timed_out);
            }
            other => panic!("{other:?}"),
        }
        assert!(!format!("{g:?}").contains("GIT_"));
    }
}
