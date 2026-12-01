//! Background jobs: external programs run without a shell, in their own process
//! group, in two lanes.
//!
//! * `General` has two slots (user commands, plots, exports).
//! * `Lint` has one slot, and jobs with the same `key` (a document) are coalesced:
//!   a newer queued job replaces an older queued one.
//!
//! [`Runner::submit_task`] runs a Rust closure instead of a program, with a cancel
//! flag it must watch (clone of a repository, for example).
//!
//! Each lane has a queue cap; submitting beyond it fails. Cancelling kills the whole
//! process group of a running job. Every state change is reported through the
//! notify callback (the app turns it into `CoreEvent::Job`).

mod exec;

pub use exec::{Outcome, program_exists, run_blocking, spawn};

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use yantt_core_types::{JobInfo, JobState};

/// Output kept per stream.
pub const OUTPUT_CAP: usize = 1024 * 1024;
/// Queued jobs allowed per lane.
pub const QUEUE_CAP: usize = 16;
/// Finished jobs remembered for the list.
const KEEP_FINISHED: usize = 20;

/// Which pool a job runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// One slot; jobs with equal keys coalesce.
    Lint,
    /// Two slots.
    General,
}

/// What to run.
#[derive(Debug, Clone)]
pub struct JobSpec {
    /// `command`, `plot`, `export`, `lint`.
    pub kind: String,
    /// Shown in the job list.
    pub title: String,
    /// Program and arguments (no shell).
    pub argv: Vec<String>,
    /// Working directory.
    pub cwd: PathBuf,
    /// Variables added to the inherited environment.
    pub env: Vec<(String, String)>,
    /// Variables removed from the inherited environment.
    pub env_remove: Vec<String>,
    /// Bytes written to stdin (then closed); none means no stdin.
    pub stdin: Option<Vec<u8>>,
    /// Kill after this long.
    pub timeout: Duration,
    /// Output kept per stream.
    pub cap: usize,
    /// Pool.
    pub lane: Lane,
    /// Coalescing key (lint lane).
    pub key: Option<String>,
    /// Checked on the worker immediately before the process is spawned; an `Err`
    /// aborts the job (reported as [`JobEnd::StartFailed`]).
    pub pre_spawn: Option<PreSpawn>,
}

/// See [`JobSpec::pre_spawn`].
#[derive(Clone)]
pub struct PreSpawn(pub Arc<dyn Fn() -> Result<(), String> + Send + Sync>);

impl std::fmt::Debug for PreSpawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PreSpawn")
    }
}

impl JobSpec {
    /// A general-lane job with default timeout 60 s and the standard output cap.
    #[must_use]
    pub fn new(kind: &str, title: &str, argv: Vec<String>, cwd: PathBuf) -> Self {
        Self {
            kind: kind.to_owned(),
            title: title.to_owned(),
            argv,
            cwd,
            env: Vec::new(),
            env_remove: Vec::new(),
            stdin: None,
            timeout: Duration::from_secs(60),
            cap: OUTPUT_CAP,
            lane: Lane::General,
            key: None,
            pre_spawn: None,
        }
    }
}

/// How a job ended.
#[derive(Debug)]
pub enum JobEnd {
    /// The process ran to its end (or was killed by the timeout).
    Finished(Outcome),
    /// Cancelled while queued, superseded by a newer job, or killed on request.
    Cancelled,
    /// The program could not be started.
    StartFailed(String),
}

/// Called once, on a worker thread (or the submitting thread for a coalesced job).
pub type Done = Box<dyn FnOnce(JobEnd) + Send>;

/// Why a job was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueFull;

impl std::fmt::Display for QueueFull {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("too many jobs are waiting; try again later")
    }
}

/// Receives job state changes.
pub type Notify = Arc<dyn Fn(JobInfo) + Send + Sync>;

/// The work of [`Runner::submit_task`]: gets its job id and the cancel flag
/// (raised by [`Runner::cancel`]); an `Err` is the failure shown to the user.
pub type Task = Box<dyn FnOnce(u32, Arc<AtomicBool>) -> Result<(), String> + Send>;

struct Queued {
    id: u32,
    spec: JobSpec,
    done: Done,
    task: Option<Task>,
}

#[derive(Default)]
struct State {
    next_id: u32,
    lint: VecDeque<Queued>,
    general: VecDeque<Queued>,
    live: BTreeMap<u32, JobInfo>,
    finished: VecDeque<JobInfo>,
    cancel_flags: BTreeMap<u32, Arc<AtomicBool>>,
    shutdown: bool,
}

struct Shared {
    state: Mutex<State>,
    cv: Condvar,
    notify: Notify,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The job runner. Dropping it stops the workers (running jobs finish first).
pub struct Runner {
    shared: Arc<Shared>,
}

impl Runner {
    /// Starts the workers: one for the lint lane, two for the general lane.
    #[must_use]
    pub fn new(notify: Notify) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            cv: Condvar::new(),
            notify,
        });
        for (lane, n) in [(Lane::Lint, 1), (Lane::General, 2)] {
            for _ in 0..n {
                let s = Arc::clone(&shared);
                drop(std::thread::spawn(move || worker(&s, lane)));
            }
        }
        Self { shared }
    }

    /// Queues a job; `done` is called when it ends.
    ///
    /// # Errors
    /// [`QueueFull`] if the lane's queue is at its cap.
    pub fn submit(&self, spec: JobSpec, done: Done) -> Result<u32, QueueFull> {
        self.enqueue(spec, done, None)
    }

    /// Queues a closure on the general lane. It runs on a worker thread and must
    /// stop soon after its cancel flag is raised; its `Err` becomes the job's
    /// failure detail, a raised flag makes the job `Cancelled` whatever it returns.
    ///
    /// # Errors
    /// [`QueueFull`] if the lane's queue is at its cap.
    pub fn submit_task(&self, kind: &str, title: &str, task: Task) -> Result<u32, QueueFull> {
        let spec = JobSpec::new(kind, title, Vec::new(), PathBuf::new());
        self.enqueue(spec, Box::new(|_| {}), Some(task))
    }

    fn enqueue(&self, spec: JobSpec, done: Done, task: Option<Task>) -> Result<u32, QueueFull> {
        let mut superseded = None;
        let (id, info) = {
            let mut st = lock(&self.shared.state);
            let lane = spec.lane;
            if let (Lane::Lint, Some(key)) = (lane, spec.key.as_deref())
                && let Some(at) = st
                    .lint
                    .iter()
                    .position(|q| q.spec.key.as_deref() == Some(key))
            {
                superseded = st.lint.remove(at);
            }
            let queue_len = match lane {
                Lane::Lint => st.lint.len(),
                Lane::General => st.general.len(),
            };
            if queue_len >= QUEUE_CAP {
                // Put the superseded job back: nothing changed.
                if let Some(q) = superseded.take() {
                    st.lint.push_back(q);
                }
                return Err(QueueFull);
            }
            st.next_id += 1;
            let id = st.next_id;
            let info = JobInfo {
                id,
                kind: spec.kind.clone(),
                title: spec.title.clone(),
                state: JobState::Queued,
                detail: None,
            };
            st.live.insert(id, info.clone());
            let q = Queued {
                id,
                spec,
                done,
                task,
            };
            match lane {
                Lane::Lint => st.lint.push_back(q),
                Lane::General => st.general.push_back(q),
            }
            (id, info)
        };
        if let Some(old) = superseded {
            self.finish(&old.id, JobState::Cancelled, Some("superseded".to_owned()));
            (old.done)(JobEnd::Cancelled);
        }
        (self.shared.notify)(info);
        self.shared.cv.notify_all();
        Ok(id)
    }

    fn finish(&self, id: &u32, state: JobState, detail: Option<String>) {
        finish(&self.shared, *id, state, detail);
    }

    /// Cancels a job. A queued job never runs; a running one has its process group
    /// killed. Returns whether the job was known and unfinished.
    pub fn cancel(&self, id: u32) -> bool {
        let queued = {
            let mut st = lock(&self.shared.state);
            if !st.live.contains_key(&id) {
                return false;
            }
            let from_lint = st.lint.iter().position(|q| q.id == id);
            let from_general = st.general.iter().position(|q| q.id == id);
            match (from_lint, from_general) {
                (Some(i), _) => st.lint.remove(i),
                (None, Some(i)) => st.general.remove(i),
                _ => {
                    if let Some(flag) = st.cancel_flags.get(&id) {
                        flag.store(true, Ordering::SeqCst);
                    }
                    None
                }
            }
        };
        if let Some(q) = queued {
            finish(
                &self.shared,
                q.id,
                JobState::Cancelled,
                Some("cancelled".to_owned()),
            );
            (q.done)(JobEnd::Cancelled);
        }
        true
    }

    /// Unfinished jobs, then the most recently finished ones, newest last.
    #[must_use]
    pub fn list(&self) -> Vec<JobInfo> {
        let st = lock(&self.shared.state);
        let mut v: Vec<JobInfo> = st.finished.iter().cloned().collect();
        v.extend(st.live.values().cloned());
        v
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        lock(&self.shared.state).shutdown = true;
        self.shared.cv.notify_all();
    }
}

fn finish(shared: &Shared, id: u32, state: JobState, detail: Option<String>) {
    let info = {
        let mut st = lock(&shared.state);
        let Some(mut info) = st.live.remove(&id) else {
            return;
        };
        st.cancel_flags.remove(&id);
        info.state = state;
        info.detail = detail;
        st.finished.push_back(info.clone());
        while st.finished.len() > KEEP_FINISHED {
            st.finished.pop_front();
        }
        info
    };
    (shared.notify)(info);
}

fn worker(shared: &Arc<Shared>, lane: Lane) {
    loop {
        let (job, flag) = {
            let mut st = lock(&shared.state);
            loop {
                if st.shutdown {
                    return;
                }
                let q = match lane {
                    Lane::Lint => st.lint.pop_front(),
                    Lane::General => st.general.pop_front(),
                };
                if let Some(q) = q {
                    let flag = Arc::new(AtomicBool::new(false));
                    st.cancel_flags.insert(q.id, Arc::clone(&flag));
                    if let Some(i) = st.live.get_mut(&q.id) {
                        i.state = JobState::Running;
                        let info = i.clone();
                        // Notify outside the lock below.
                        drop(st);
                        (shared.notify)(info);
                        break (q, flag);
                    }
                    continue;
                }
                st = shared.cv.wait(st).unwrap_or_else(PoisonError::into_inner);
            }
        };
        run_one(shared, job, &flag);
    }
}

fn run_task(shared: &Shared, id: u32, task: Task, flag: &Arc<AtomicBool>) {
    let result = task(id, Arc::clone(flag));
    if flag.load(Ordering::SeqCst) {
        finish(
            shared,
            id,
            JobState::Cancelled,
            Some("cancelled".to_owned()),
        );
        return;
    }
    match result {
        Ok(()) => finish(shared, id, JobState::Done, None),
        Err(e) => finish(shared, id, JobState::Failed, Some(e)),
    }
}

fn run_one(shared: &Shared, job: Queued, flag: &Arc<AtomicBool>) {
    let Queued {
        id,
        spec,
        done,
        task,
    } = job;
    if let Some(task) = task {
        run_task(shared, id, task, flag);
        return;
    }
    if let Some(check) = &spec.pre_spawn
        && let Err(e) = (check.0)()
    {
        finish(shared, id, JobState::Failed, Some(e.clone()));
        done(JobEnd::StartFailed(e));
        return;
    }
    let child = match spawn(&spec) {
        Ok(c) => c,
        Err(e) => {
            let msg = format!(
                "cannot start {}: {e}",
                spec.argv.first().map_or("", String::as_str)
            );
            finish(shared, id, JobState::Failed, Some(msg.clone()));
            done(JobEnd::StartFailed(msg));
            return;
        }
    };
    let outcome = exec::collect(child, spec.timeout, spec.cap, Some(flag.as_ref()));
    if outcome.cancelled {
        finish(
            shared,
            id,
            JobState::Cancelled,
            Some("cancelled".to_owned()),
        );
        done(JobEnd::Cancelled);
        return;
    }
    let (state, detail) = match outcome.status {
        Some(0) => (JobState::Done, None),
        Some(n) => (JobState::Failed, Some(format!("exit status {n}"))),
        None => (JobState::Failed, Some("killed or timed out".to_owned())),
    };
    finish(shared, id, state, detail);
    done(JobEnd::Finished(outcome));
}

#[cfg(test)]
mod tests;
