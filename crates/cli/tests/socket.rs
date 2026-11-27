//! Transport selection: fake app socket and stale socket files.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Output};
use yantt_ops::wire::{lock_path, socket_dir, socket_path};

fn vault() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a.md"), "# A\n\nwidgets\n").unwrap();
    d
}

fn yantt(vault: &Path, runtime: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_yantt"))
        .env("YANTT_VAULT", vault)
        .env("XDG_RUNTIME_DIR", runtime)
        .args(args)
        .output()
        .unwrap()
}

fn setup() -> (tempfile::TempDir, tempfile::TempDir, std::path::PathBuf) {
    let v = vault();
    let rt = tempfile::tempdir().unwrap();
    let root = v.path().canonicalize().unwrap();
    std::fs::create_dir_all(socket_dir(rt.path())).unwrap();
    let sock = socket_path(rt.path(), &root);
    (v, rt, sock)
}

#[test]
fn incompatible_hello_exits_4() {
    let (v, rt, sock) = setup();
    let l = UnixListener::bind(&sock).unwrap();
    let t = std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        let mut line = String::new();
        BufReader::new(s.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.contains("proto_min"));
        let mut s = s;
        writeln!(
            s,
            r#"{{"proto_min":99,"proto_max":100,"app_version":"9.9.9"}}"#
        )
        .unwrap();
    });
    let o = yantt(v.path(), rt.path(), &["search", "widgets"]);
    t.join().unwrap();
    assert_eq!(o.status.code(), Some(4), "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("restart app or update CLI"), "{err}");
}

#[test]
fn compatible_server_is_used() {
    let (v, rt, sock) = setup();
    let l = UnixListener::bind(&sock).unwrap();
    let t = std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut s = s;
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        writeln!(s, r#"{{"proto_min":1,"proto_max":1,"app_version":"t"}}"#).unwrap();
        line.clear();
        r.read_line(&mut line).unwrap();
        let req: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(req["req"]["op"], "search");
        writeln!(
            s,
            r#"{{"v":1,"id":{},"ok":{{"op":"search","hits":[],"total":0,"partial":false}}}}"#,
            req["id"]
        )
        .unwrap();
    });
    let o = yantt(v.path(), rt.path(), &["search", "widgets"]);
    t.join().unwrap();
    // Empty result from the fake app, not the file's "widgets" hit.
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(o.stdout.is_empty());
}

#[test]
fn stale_socket_file_falls_back_to_direct() {
    let (v, rt, sock) = setup();
    drop(UnixListener::bind(&sock).unwrap()); // file stays, nobody listens
    assert!(sock.exists());
    let o = yantt(v.path(), rt.path(), &["search", "widgets"]);
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("a.md\t"));
}

#[test]
fn held_lock_without_socket_exits_4() {
    let (v, rt, _sock) = setup();
    let root = v.path().canonicalize().unwrap();
    let f = std::fs::File::create(lock_path(rt.path(), &root)).unwrap();
    rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let o = yantt(v.path(), rt.path(), &["search", "widgets"]);
    assert_eq!(o.status.code(), Some(4), "{o:?}");
}
