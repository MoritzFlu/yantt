//! Test helper: endlessly rewrites a file with two alternating payloads.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use yantt_vault::fs::{Fs, RealFs};

fn payload(byte: u8, end: &str) -> Vec<u8> {
    let mut v = vec![byte; 1 << 20];
    v.extend_from_slice(end.as_bytes());
    v
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(file), None) = (args.next(), args.next()) else {
        eprintln!("usage: yantt-save-loop <file>");
        return ExitCode::from(2);
    };
    let file = PathBuf::from(file);
    let a = payload(b'a', "\nA-END\n");
    let b = payload(b'b', "\nB-END\n");
    let mut out = std::io::stdout();
    loop {
        for (letter, data) in [("A", &a), ("B", &b)] {
            if let Err(e) = RealFs.write_atomic(&file, data) {
                eprintln!("write failed: {e}");
                return ExitCode::FAILURE;
            }
            if writeln!(out, "{letter}")
                .and_then(|()| out.flush())
                .is_err()
            {
                return ExitCode::SUCCESS;
            }
        }
    }
}
