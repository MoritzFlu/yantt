//! Starting a process and collecting its output.

use crate::JobSpec;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long to wait for the readers after the process ended (a grandchild may
/// keep the pipes open).
const READER_GRACE: Duration = Duration::from_millis(500);

/// What a finished process left.
#[derive(Debug, PartialEq, Eq, Default)]
pub struct Outcome {
    /// Exit code; `None` if killed (timeout, cancel) or ended by a signal.
    pub status: Option<i32>,
    /// stdout followed by stderr, each capped, plus notes about truncation or a timeout.
    pub output: String,
    /// stdout alone (lossy UTF-8, capped).
    pub stdout: String,
    /// stderr alone (lossy UTF-8, capped).
    pub stderr: String,
    /// Killed because of a cancel request.
    pub cancelled: bool,
}

/// Starts the program of `spec` in its cwd, with piped output and its own process
/// group. No shell. The inherited environment gets `spec.env` added.
///
/// # Errors
/// Fails if the program cannot be started.
pub fn spawn(spec: &JobSpec) -> std::io::Result<Child> {
    let (prog, args) = spec
        .argv
        .split_first()
        .ok_or_else(|| std::io::Error::other("empty command line"))?;
    let mut cmd = Command::new(prog);
    for k in &spec.env_remove {
        cmd.env_remove(k);
    }
    let mut child = cmd
        .args(args)
        .current_dir(&spec.cwd)
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        .stdin(if spec.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Own process group, so a timeout or cancel can kill the grandchildren too.
        .process_group(0)
        .spawn()?;
    if let (Some(data), Some(mut si)) = (spec.stdin.clone(), child.stdin.take()) {
        drop(std::thread::spawn(move || {
            let _ = si.write_all(&data);
        }));
    }
    Ok(child)
}

/// Reads `r` to the end on a thread, keeping at most `cap` bytes; the result
/// (bytes, truncated) arrives on the channel at EOF.
fn drain<R: Read + Send + 'static>(mut r: R, cap: usize) -> mpsc::Receiver<(Vec<u8>, bool)> {
    let (tx, rx) = mpsc::channel();
    drop(std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 8192];
        // Keep reading after the cap so the child never blocks on a full pipe.
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            let room = cap.saturating_sub(kept.len());
            kept.extend_from_slice(&buf[..n.min(room)]);
            truncated |= n > room;
        }
        let _ = tx.send((kept, truncated));
    }));
    rx
}

/// Kills the process group of `child` (which `spawn` made its leader).
fn kill_group(child: &Child) {
    use rustix::process::{Pid, Signal, kill_process_group};
    if let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) {
        let _ = kill_process_group(pid, Signal::KILL);
    }
}

/// Waits for `child` (killing its group after `timeout` or when `cancel` is set)
/// and collects its output.
pub(crate) fn collect(
    mut child: Child,
    timeout: Duration,
    cap: usize,
    cancel: Option<&AtomicBool>,
) -> Outcome {
    let out = child.stdout.take().map(|s| drain(s, cap));
    let errs = child.stderr.take().map(|s| drain(s, cap));
    let deadline = Instant::now() + timeout;
    let (mut timed_out, mut cancelled) = (false, false);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) => {
                let cut = if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                    cancelled = true;
                    true
                } else if Instant::now() >= deadline {
                    timed_out = true;
                    true
                } else {
                    false
                };
                if cut {
                    kill_group(&child);
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => break None,
        }
    };
    let grab = |rx: Option<mpsc::Receiver<(Vec<u8>, bool)>>| {
        rx.and_then(|rx| rx.recv_timeout(READER_GRACE).ok())
            .unwrap_or_default()
    };
    let (o, o_cut) = grab(out);
    let (e, e_cut) = grab(errs);
    let stdout = String::from_utf8_lossy(&o).into_owned();
    let stderr = String::from_utf8_lossy(&e).into_owned();
    let mut output = stdout.clone();
    if !e.is_empty() {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&stderr);
    }
    if o_cut || e_cut {
        output.push_str(&format!("\n[output truncated at {cap} bytes per stream]"));
    }
    if timed_out {
        output.push_str(&format!("\n[killed after {:.1} s]", timeout.as_secs_f64()));
    }
    Outcome {
        status,
        output,
        stdout,
        stderr,
        cancelled,
    }
}

/// Runs `spec` to its end on the calling thread (no queue, no events).
///
/// # Errors
/// Fails if the program cannot be started.
pub fn run_blocking(spec: &JobSpec) -> std::io::Result<Outcome> {
    Ok(collect(spawn(spec)?, spec.timeout, spec.cap, None))
}

/// Whether `prog` names something that can be started: a path to a file, or a
/// name found in a directory of `path_var` (the value of `PATH`); a relative
/// path is taken from `cwd`, as the started process sees it.
#[must_use]
pub fn program_exists(prog: &str, path_var: &std::ffi::OsStr, cwd: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let ok = |p: &std::path::Path| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if prog.contains('/') {
        return ok(&cwd.join(prog));
    }
    std::env::split_paths(path_var).any(|d| ok(&d.join(prog)))
}
