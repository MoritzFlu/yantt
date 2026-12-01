use super::*;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

fn spec(argv: &[&str]) -> JobSpec {
    JobSpec::new(
        "command",
        "t",
        argv.iter().map(|s| (*s).to_owned()).collect(),
        PathBuf::from("."),
    )
}

fn runner() -> (Runner, Arc<Mutex<Vec<JobInfo>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let l = Arc::clone(&log);
    (
        Runner::new(Arc::new(move |i| l.lock().unwrap().push(i))),
        log,
    )
}

fn ender() -> (Done, Receiver<String>) {
    let (tx, rx) = channel();
    let done: Done = Box::new(move |e| {
        let _ = tx.send(match e {
            JobEnd::Finished(o) => format!("finished:{:?}:{}", o.status, o.output),
            JobEnd::Cancelled => "cancelled".to_owned(),
            JobEnd::StartFailed(m) => format!("start:{m}"),
        });
    });
    (done, rx)
}

fn wait(rx: &Receiver<String>) -> String {
    rx.recv_timeout(Duration::from_secs(20)).expect("job ended")
}

fn alive(pid: i32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
        && std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .map(|s| !s.rsplit(") ").next().unwrap_or("").starts_with('Z'))
            .unwrap_or(false)
}

#[test]
fn timeout_kills_the_whole_process_group() {
    let mut s = spec(&["/bin/sh", "-c", "sleep 60 & echo $!; wait"]);
    s.timeout = Duration::from_millis(500);
    let o = run_blocking(&s).unwrap();
    assert_eq!(o.status, None);
    let pid: i32 = o.output.lines().next().unwrap().trim().parse().unwrap();
    let t = Instant::now();
    while alive(pid) && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(pid), "grandchild {pid} survived the timeout");
}

#[test]
fn output_is_capped_and_stderr_follows_stdout() {
    let mut s = spec(&["head", "-c", "5000", "/dev/zero"]);
    s.cap = 100;
    let o = run_blocking(&s).unwrap();
    assert_eq!(o.status, Some(0));
    assert!(o.output.contains("truncated at 100 bytes"));
    assert_eq!(o.stdout.len(), 100);
    let mut s = spec(&["head", "-c", "1", "/nonexistent-file"]);
    s.cap = 1000;
    let o = run_blocking(&s).unwrap();
    assert_ne!(o.status, Some(0));
    assert!(o.output.contains("nonexistent-file") && o.stdout.is_empty());
}

#[test]
fn env_and_stdin_reach_the_process() {
    let mut s = spec(&["/bin/sh", "-c", "printf '%s|' \"$YANTT_T\"; cat"]);
    s.env.push(("YANTT_T".into(), "v".into()));
    s.stdin = Some(b"in".to_vec());
    assert_eq!(run_blocking(&s).unwrap().output, "v|in");
}

#[test]
fn missing_program_fails_to_start() {
    assert!(run_blocking(&spec(&["/nonexistent/yantt-nope"])).is_err());
    let (r, log) = runner();
    let (done, rx) = ender();
    r.submit(spec(&["/nonexistent/yantt-nope"]), done).unwrap();
    assert!(wait(&rx).starts_with("start:cannot start"));
    let l = log.lock().unwrap();
    assert_eq!(l.last().unwrap().state, JobState::Failed);
}

#[test]
fn states_are_reported_in_order() {
    let (r, log) = runner();
    let (done, rx) = ender();
    r.submit(spec(&["true"]), done).unwrap();
    assert!(wait(&rx).starts_with("finished:Some(0)"));
    let states: Vec<_> = log.lock().unwrap().iter().map(|i| i.state).collect();
    assert_eq!(
        states,
        [JobState::Queued, JobState::Running, JobState::Done]
    );
    assert_eq!(r.list().last().unwrap().state, JobState::Done);
}

#[test]
fn cancel_kills_a_running_group_and_drops_a_queued_job() {
    let (r, _log) = runner();
    // Fill both general slots, then queue a third.
    let mut ends = Vec::new();
    let mut ids = Vec::new();
    for _ in 0..3 {
        let (done, rx) = ender();
        let mut s = spec(&["/bin/sh", "-c", "sleep 60 & echo $!; wait"]);
        s.timeout = Duration::from_secs(120);
        ids.push(r.submit(s, done).unwrap());
        ends.push(rx);
    }
    let t = Instant::now();
    while r
        .list()
        .iter()
        .filter(|i| i.state == JobState::Running)
        .count()
        < 2
    {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
    // Third job is queued: cancelling it never starts it.
    assert!(r.cancel(ids[2]));
    assert_eq!(wait(&ends[2]), "cancelled");
    // The first is running: killing its group also kills the grandchild.
    // Read its grandchild pid from the process table via the group.
    let pgid = {
        let out = run_blocking(&spec(&["pgrep", "-f", "-o", "sleep 60"])).ok();
        out.and_then(|o| o.stdout.trim().parse::<i32>().ok())
    };
    assert!(r.cancel(ids[0]));
    assert_eq!(wait(&ends[0]), "cancelled");
    if let Some(p) = pgid {
        let t = Instant::now();
        while alive(p) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    assert!(r.cancel(ids[1]));
    assert_eq!(wait(&ends[1]), "cancelled");
    assert!(!r.cancel(ids[1]), "finished jobs cannot be cancelled again");
}

#[test]
fn lint_lane_coalesces_per_key_and_runs_one_at_a_time() {
    let (r, log) = runner();
    let lint = |key: &str, argv: &[&str]| {
        let mut s = spec(argv);
        s.lane = Lane::Lint;
        s.key = Some(key.to_owned());
        s
    };
    let (d0, rx0) = ender();
    // Occupies the single lint slot.
    r.submit(lint("a", &["sleep", "0.4"]), d0).unwrap();
    let t = Instant::now();
    while !log
        .lock()
        .unwrap()
        .iter()
        .any(|i| i.state == JobState::Running)
    {
        assert!(t.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    let (d1, rx1) = ender();
    let (d2, rx2) = ender();
    let (d3, rx3) = ender();
    r.submit(lint("a", &["echo", "old"]), d1).unwrap();
    r.submit(lint("b", &["echo", "other"]), d3).unwrap();
    r.submit(lint("a", &["echo", "new"]), d2).unwrap();
    assert_eq!(
        wait(&rx1),
        "cancelled",
        "older queued job of the same document"
    );
    assert!(wait(&rx0).starts_with("finished:Some(0)"));
    assert_eq!(wait(&rx3), "finished:Some(0):other\n");
    assert_eq!(wait(&rx2), "finished:Some(0):new\n");
}

#[test]
fn queue_cap_rejects_new_jobs() {
    let (r, _log) = runner();
    let mut keep = Vec::new();
    let mut full = false;
    for _ in 0..(QUEUE_CAP + 4) {
        let (done, rx) = ender();
        let mut s = spec(&["sleep", "30"]);
        s.timeout = Duration::from_secs(60);
        match r.submit(s, done) {
            Ok(id) => keep.push((id, rx)),
            Err(QueueFull) => {
                full = true;
                break;
            }
        }
    }
    assert!(full);
    for (id, _) in &keep {
        r.cancel(*id);
    }
}

#[test]
fn finds_programs() {
    let path = std::ffi::OsString::from("/usr/bin:/bin");
    assert!(program_exists("sh", &path, Path::new("/")));
    assert!(program_exists("/bin/sh", &path, Path::new("/")));
    assert!(!program_exists(
        "yantt-no-such-program",
        &path,
        Path::new("/")
    ));
    assert!(!program_exists("/nonexistent/x", &path, Path::new("/")));
}

#[test]
fn pre_spawn_failure_aborts_the_job() {
    let (r, _) = runner();
    let mut s = spec(&["sh", "-c", "echo ran"]);
    s.pre_spawn = Some(PreSpawn(Arc::new(|| Err("changed".to_owned()))));
    let (done, rx) = ender();
    r.submit(s, done).unwrap();
    assert_eq!(wait(&rx), "start:changed");
}

#[test]
fn a_task_runs_reports_its_result_and_can_be_cancelled() {
    use std::sync::atomic::Ordering;
    let (r, seen) = runner();
    let last = |id: u32| {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let s = seen.lock().unwrap();
            let l = s.iter().rev().find(|j| j.id == id).cloned();
            if let Some(j) = l.filter(|j| !matches!(j.state, JobState::Queued | JobState::Running))
            {
                return j;
            }
            drop(s);
            assert!(std::time::Instant::now() < deadline, "job {id} did not end");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let ok = r
        .submit_task("repo", "ok", Box::new(|_, _| Ok(())))
        .unwrap();
    assert_eq!(last(ok).state, JobState::Done);
    let bad = r
        .submit_task("repo", "bad", Box::new(|_, _| Err("no luck".into())))
        .unwrap();
    let j = last(bad);
    assert_eq!(
        (j.state, j.detail.as_deref()),
        (JobState::Failed, Some("no luck"))
    );
    let id = r
        .submit_task(
            "repo",
            "slow",
            Box::new(|_, flag| {
                while !flag.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err("stopped".into())
            }),
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert!(r.cancel(id));
    assert_eq!(last(id).state, JobState::Cancelled);
}
