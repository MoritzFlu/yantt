use super::*;
use std::sync::mpsc::{Receiver, channel};

fn opts(argv: &[&str], cwd: &std::path::Path) -> SpawnOpts {
    SpawnOpts {
        argv: Some(argv.iter().map(|s| (*s).to_owned()).collect()),
        cwd: cwd.to_path_buf(),
        vault: cwd.to_path_buf(),
        cols: 80,
        rows: 24,
    }
}

fn start(argv: &[&str], cwd: &std::path::Path) -> (Arc<dyn Pty>, Receiver<Event>) {
    let (tx, rx) = channel();
    let p = spawn(&opts(argv, cwd), Box::new(move |e| drop(tx.send(e)))).unwrap();
    (p, rx)
}

/// Collects output until `pred` holds on it (acknowledging as it goes) or 10 s pass.
fn read_until(p: &Arc<dyn Pty>, rx: &Receiver<Event>, pred: impl Fn(&str) -> bool) -> String {
    let mut out = Vec::new();
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Event::Data(d)) => {
                p.ack(d.len());
                out.extend_from_slice(&d);
                if pred(&String::from_utf8_lossy(&out)) {
                    break;
                }
            }
            Ok(Event::Exit(_)) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn alive(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|s| !s.rsplit(") ").next().unwrap_or("").starts_with('Z'))
        .unwrap_or(false)
}

#[test]
fn output_and_exit_status() {
    let d = tempfile::tempdir().unwrap();
    let (p, rx) = start(&["printf", "hello\\nworld"], d.path());
    let mut data = Vec::new();
    let code = loop {
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::Data(x) => data.extend(x),
            Event::Exit(c) => break c,
        }
    };
    assert_eq!(String::from_utf8_lossy(&data), "hello\r\nworld");
    assert_eq!(code, Some(0));
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    p.close();
    p.wait_closed();
}

#[test]
fn nonzero_exit_code() {
    let d = tempfile::tempdir().unwrap();
    let (_p, rx) = start(&["sh", "-c", "exit 3"], d.path());
    loop {
        if let Event::Exit(c) = rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            assert_eq!(c, Some(3));
            break;
        }
    }
}

#[test]
fn cwd_and_environment() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let (p, rx) = start(
        &["sh", "-c", "pwd; echo v=$NOTES_VAULT t=$TERM c=$COLORTERM"],
        &root,
    );
    let out = read_until(&p, &rx, |s| s.contains("c=truecolor"));
    let r = root.display();
    assert!(out.contains(&format!("{r}\r\n")), "{out}");
    assert!(
        out.contains(&format!("v={r} t=xterm-256color c=truecolor")),
        "{out}"
    );
}

#[test]
fn input_is_delivered_in_order() {
    let d = tempfile::tempdir().unwrap();
    let (p, rx) = start(&["cat"], d.path());
    for i in 0..50 {
        p.write(format!("l{i}\n").as_bytes()).unwrap();
    }
    let out = read_until(&p, &rx, |s| s.contains("l49"));
    let mut last = 0;
    for i in 0..50 {
        let at = out
            .find(&format!("l{i}\r\n"))
            .unwrap_or_else(|| panic!("l{i} in {out}"));
        assert!(at >= last);
        last = at;
    }
    p.close();
    p.wait_closed();
}

#[test]
fn resize_reaches_the_child() {
    let d = tempfile::tempdir().unwrap();
    let (p, rx) = start(&["sh", "-c", "read x; stty size"], d.path());
    p.resize(100, 30).unwrap();
    p.write(b"\n").unwrap();
    let out = read_until(&p, &rx, |s| s.contains("30 100"));
    assert!(out.contains("30 100"), "{out}");
}

#[test]
fn close_kills_the_whole_group_and_reaps() {
    let d = tempfile::tempdir().unwrap();
    let (p, rx) = start(&["sh", "-c", "sleep 60 & echo pid=$!; wait"], d.path());
    let out = read_until(&p, &rx, |s| s.contains("pid=") && s.contains('\n'));
    let pid: i32 = out
        .split("pid=")
        .nth(1)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(alive(pid));
    let t = Instant::now();
    p.close();
    p.wait_closed();
    assert!(t.elapsed() < Duration::from_secs(5));
    let t = Instant::now();
    while alive(pid) && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(pid), "grandchild {pid} survived close");
    // The exit event arrives, and writing now fails.
    loop {
        if let Event::Exit(_) = rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            break;
        }
    }
    assert!(p.write(b"x").is_err());
}

#[test]
fn close_escalates_to_sigkill() {
    let d = tempfile::tempdir().unwrap();
    // Ignores SIGHUP.
    let (p, rx) = start(
        &[
            "sh",
            "-c",
            "trap '' HUP; echo ready; while :; do sleep 1; done",
        ],
        d.path(),
    );
    read_until(&p, &rx, |s| s.contains("ready"));
    let t = Instant::now();
    p.close();
    p.wait_closed();
    let e = t.elapsed();
    assert!(e >= Duration::from_millis(1900), "{e:?}");
    assert!(e < Duration::from_secs(6), "{e:?}");
    loop {
        if let Event::Exit(c) = rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            assert_eq!(c, None);
            break;
        }
    }
}

#[test]
fn foreground_process_name_of_sleep() {
    let d = tempfile::tempdir().unwrap();
    let (p, _rx) = start(&["sleep", "30"], d.path());
    let t = Instant::now();
    let mut name = None;
    while t.elapsed() < Duration::from_secs(5) {
        name = p.foreground_process_name();
        if name.as_deref() == Some("sleep") {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(name.as_deref(), Some("sleep"));
    p.close();
    p.wait_closed();
}

#[test]
fn unacknowledged_output_stalls_the_child() {
    let d = tempfile::tempdir().unwrap();
    let (tx, rx) = channel();
    let p = spawn(
        &opts(
            &["sh", "-c", "yes y | head -c 8000000; echo DONE"],
            d.path(),
        ),
        Box::new(move |e| drop(tx.send(e))),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let mut got = 0usize;
    while let Ok(Event::Data(d)) = rx.try_recv() {
        got += d.len();
    }
    // Nothing was acknowledged: delivery stops near the high-water mark.
    assert!(got >= HIGH_WATER, "{got}");
    assert!(got <= HIGH_WATER + MAX_BATCH, "{got}");
    // Acknowledging lets the rest through.
    let mut tail = String::new();
    let t = Instant::now();
    p.ack(got);
    while t.elapsed() < Duration::from_secs(30) && !tail.contains("DONE") {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Event::Data(d)) => {
                p.ack(d.len());
                got += d.len();
                tail = format!(
                    "{}{}",
                    &tail[tail.len().saturating_sub(16)..],
                    String::from_utf8_lossy(&d)
                );
            }
            Ok(Event::Exit(_)) => break,
            Err(_) => {}
        }
    }
    assert!(tail.contains("DONE"), "got {got}");
    assert!(got >= 8_000_000);
}

#[test]
fn reset_flow_recovers_from_lost_acks() {
    let d = tempfile::tempdir().unwrap();
    let (tx, rx) = channel();
    let p = spawn(
        &opts(
            &["sh", "-c", "yes y | head -c 5000000; echo DONE"],
            d.path(),
        ),
        Box::new(move |e| drop(tx.send(e))),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let mut got = 0usize;
    while let Ok(Event::Data(d)) = rx.try_recv() {
        got += d.len();
    }
    assert!(got >= HIGH_WATER, "stalled at the high-water mark: {got}");
    // The acknowledgements of the old channel are lost; a re-attach resets the accounting.
    p.reset_flow();
    let mut tail = String::new();
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(20) && !tail.contains("DONE") {
        if let Ok(Event::Data(d)) = rx.recv_timeout(Duration::from_millis(100)) {
            tail = format!(
                "{}{}",
                &tail[tail.len().saturating_sub(16)..],
                String::from_utf8_lossy(&d)
            );
            p.ack(d.len());
        }
    }
    assert!(tail.contains("DONE"));
}

#[test]
fn write_if_foreground_checks_the_program() {
    let d = tempfile::tempdir().unwrap();
    let (tx, rx) = channel();
    let p = spawn(
        &opts(&["cat"], d.path()),
        Box::new(move |e| drop(tx.send(e))),
    )
    .unwrap();
    let t = Instant::now();
    while p.foreground_process_name().as_deref() != Some("cat") {
        assert!(t.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!p.write_if_foreground("claude", b"no\n").unwrap());
    assert!(p.write_if_foreground("cat", b"yes\n").unwrap());
    let got = read_until(&p, &rx, |s| s.contains("yes"));
    assert!(!got.contains("no"), "{got}");
    p.close();
    p.wait_closed();
}

#[test]
fn batches_are_bounded() {
    let d = tempfile::tempdir().unwrap();
    let (p, rx) = start(&["sh", "-c", "head -c 500000 /dev/zero"], d.path());
    let mut total = 0;
    while let Event::Data(x) = rx.recv_timeout(Duration::from_secs(10)).unwrap() {
        assert!(x.len() <= MAX_BATCH);
        total += x.len();
        p.ack(x.len());
    }
    assert_eq!(total, 500_000);
}

#[test]
fn missing_program_is_an_error() {
    let d = tempfile::tempdir().unwrap();
    let r = spawn(
        &opts(&["/nonexistent/yantt-no-such-program"], d.path()),
        Box::new(|_| {}),
    );
    assert!(r.is_err());
}
