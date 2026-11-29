//! Running an external program for a lint tool.
//!
//! `LintRunner` is the seam to the shared job runner (crates/runner); the app
//! implements it on the runner's lint lane. `StdRunner` (plain `std::process`) is kept
//! for the tests of this crate.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A program to run (argv, never a shell).
#[derive(Debug, Clone)]
pub struct ProcSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub timeout: Duration,
    /// Output beyond this many bytes is dropped.
    pub max_output: usize,
}

/// What a program did.
#[derive(Debug, Clone, Default)]
pub struct ProcOutput {
    /// Exit code; `None` if it was killed.
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub timed_out: bool,
    /// Cancelled (or superseded) before it finished.
    pub cancelled: bool,
}

/// Runs programs for lint tools.
pub trait LintRunner: Send + Sync {
    /// # Errors
    /// The program could not be started.
    fn run(&self, spec: &ProcSpec) -> std::io::Result<ProcOutput>;
}

/// `std::process` implementation.
#[derive(Debug, Default, Clone, Copy)]
pub struct StdRunner;

fn drain<R: Read + Send + 'static>(mut r: R, cap: usize) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            if out.len() < cap {
                out.extend_from_slice(&buf[..n.min(cap - out.len())]);
            }
        }
        out
    })
}

impl LintRunner for StdRunner {
    fn run(&self, s: &ProcSpec) -> std::io::Result<ProcOutput> {
        let mut child = Command::new(&s.program)
            .args(&s.args)
            .current_dir(&s.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let out = drain(child.stdout.take().expect("piped"), s.max_output);
        let err = drain(child.stderr.take().expect("piped"), 64 * 1024);
        let start = Instant::now();
        let (status, timed_out) = loop {
            if let Some(st) = child.try_wait()? {
                break (st.code(), false);
            }
            if start.elapsed() >= s.timeout {
                let _ = child.kill();
                let _ = child.wait();
                break (None, true);
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        Ok(ProcOutput {
            status,
            stdout: out.join().unwrap_or_default(),
            stderr: String::from_utf8_lossy(&err.join().unwrap_or_default()).into_owned(),
            timed_out,
            cancelled: false,
        })
    }
}
