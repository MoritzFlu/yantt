//! Killing the process during a save leaves the old or the new content, never a partial file.
#![cfg(all(unix, feature = "fault-inject"))]

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_yantt-save-loop");

fn payload(byte: u8, end: &str) -> Vec<u8> {
    let mut v = vec![byte; 1 << 20];
    v.extend_from_slice(end.as_bytes());
    v
}

fn payload_a() -> Vec<u8> {
    payload(b'a', "\nA-END\n")
}

fn payload_b() -> Vec<u8> {
    payload(b'b', "\nB-END\n")
}

#[test]
fn abort_before_rename_keeps_old_content() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.md");
    std::fs::write(&file, payload_a()).unwrap();
    let status = Command::new(BIN)
        .arg(&file)
        .env("YANTT_FAULT_ABORT_BEFORE_RENAME", "1")
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success(), "process should have aborted");
    assert!(
        std::fs::read(&file).unwrap() == payload_a(),
        "content changed"
    );
}

#[test]
fn random_kills_leave_old_or_new() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.md");
    let (a, b) = (payload_a(), payload_b());
    std::fs::write(&file, &a).unwrap();
    let (mut count_a, mut count_b) = (0, 0);
    for i in 0..50u64 {
        let mut child = Command::new(BIN)
            .arg(&file)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let mut one = [0u8; 1];
        assert_eq!(stdout.read(&mut one).unwrap(), 1, "no output from child");
        let mut x = (i + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        std::thread::sleep(Duration::from_millis(x % 31));
        child.kill().unwrap();
        child.wait().unwrap();
        let got = std::fs::read(&file).unwrap();
        if got == a {
            count_a += 1;
        } else if got == b {
            count_b += 1;
        } else {
            panic!(
                "iteration {i}: partial content, {} bytes (A={}, B={})",
                got.len(),
                a.len(),
                b.len()
            );
        }
    }
    eprintln!("kill iterations ended with A: {count_a}, B: {count_b}");
    for e in std::fs::read_dir(dir.path()).unwrap() {
        let name = e.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            name == "note.md" || name.starts_with(".yantt-tmp-"),
            "unexpected entry {name}"
        );
    }
}
