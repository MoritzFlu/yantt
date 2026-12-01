//! "Show in File Manager": the freedesktop `FileManager1` D-Bus interface through
//! `gdbus` (argv only, no shell), falling back to `xdg-open` of the containing folder.

use crate::state::{AppState, lock};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use yantt_core_types::{UiError, UiErrorKind, VaultPath};

/// How long one launcher may run before it is killed.
pub const TIMEOUT: Duration = Duration::from_secs(3);

/// Runs a program with arguments (injectable so tests never launch anything).
pub trait Runner: Send + Sync {
    /// Runs `argv[0]` with the remaining arguments; `Ok` only on exit status 0.
    fn run(&self, argv: &[String], timeout: Duration) -> Result<(), String>;
}

/// Launches real processes. `YANTT_OPENER=none` disables launching (headless tests).
pub struct RealRunner;

impl Runner for RealRunner {
    fn run(&self, argv: &[String], timeout: Duration) -> Result<(), String> {
        if std::env::var("YANTT_OPENER").is_ok_and(|v| v == "none") {
            return Ok(());
        }
        let (prog, args) = argv.split_first().ok_or("empty command")?;
        let mut child = Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{prog}: {e}"))?;
        let start = Instant::now();
        loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(s) if s.success() => return Ok(()),
                Some(s) => return Err(format!("{prog} exited with {s}")),
                None if start.elapsed() >= timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{prog} timed out"));
                }
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
}

/// Percent-encodes `s` as a URI path: unreserved characters and `/` stay.
pub fn percent_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `file://` URI of an absolute path.
pub fn file_uri(abs: &Path) -> String {
    format!("file://{}", percent_encode_path(&abs.to_string_lossy()))
}

/// The `gdbus` command line for the D-Bus call.
pub fn gdbus_argv(abs: &Path, is_dir: bool) -> Vec<String> {
    let method = if is_dir { "ShowFolders" } else { "ShowItems" };
    let s = |x: &str| x.to_owned();
    vec![
        s("gdbus"),
        s("call"),
        s("--session"),
        s("--dest"),
        s("org.freedesktop.FileManager1"),
        s("--object-path"),
        s("/org/freedesktop/FileManager1"),
        s("--method"),
        format!("org.freedesktop.FileManager1.{method}"),
        format!("['{}']", file_uri(abs)),
        s(""),
    ]
}

/// The fallback: `xdg-open` of the folder itself, or of the parent of a file.
pub fn xdg_argv(abs: &Path, is_dir: bool) -> Vec<String> {
    let target = if is_dir {
        abs
    } else {
        abs.parent().unwrap_or(abs)
    };
    vec!["xdg-open".to_owned(), target.to_string_lossy().into_owned()]
}

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

/// Resolves `path` inside `root` for the launchers: an existing absolute path
/// and whether it is a folder.
///
/// # Errors
/// `InvalidPath` for an escape or a path that is not UTF-8 (the launchers take
/// text, a lossy conversion would open the wrong place), `NotFound` if it is gone.
pub fn resolve(root: &Path, path: &VaultPath) -> Result<(std::path::PathBuf, bool), UiError> {
    let abs = path
        .resolve(root)
        .map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))?;
    if abs.to_str().is_none() {
        return Err(err(UiErrorKind::InvalidPath, "path is not UTF-8"));
    }
    if !abs.exists() {
        return Err(err(UiErrorKind::NotFound, path.as_str().to_owned()));
    }
    let is_dir = abs.is_dir();
    Ok((abs, is_dir))
}

/// Starts the file manager (D-Bus first, `xdg-open` as the fallback).
///
/// # Errors
/// `Io` if both launchers fail.
pub fn launch(abs: &Path, is_dir: bool, runner: &dyn Runner) -> Result<(), UiError> {
    if runner.run(&gdbus_argv(abs, is_dir), TIMEOUT).is_ok() {
        return Ok(());
    }
    runner.run(&xdg_argv(abs, is_dir), TIMEOUT).map_err(|e| {
        err(
            UiErrorKind::Io,
            format!("cannot open the file manager: {e}"),
        )
    })
}

/// Reveals `path` (which must resolve inside `root`) in the file manager, waiting
/// for the launcher (tests; the app uses [`handle`], which does not wait).
///
/// # Errors
/// See [`resolve`] and [`launch`].
#[cfg(test)]
pub fn show(root: &Path, path: &VaultPath, runner: &dyn Runner) -> Result<(), UiError> {
    let (abs, is_dir) = resolve(root, path)?;
    launch(&abs, is_dir, runner)
}

/// Handles `Cmd::ShowInFileManager`: the path is checked here, the launchers (which
/// may take seconds) run on a thread of their own; a failure is reported as a toast.
pub(crate) fn handle(app: &AppState, path: &VaultPath) -> Result<(), UiError> {
    let root = lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
        .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    let (abs, is_dir) = resolve(&root, path)?;
    let runner = lock(&app.opener).clone();
    let emit = app.emitter();
    std::thread::Builder::new()
        .name("yantt-reveal".into())
        .spawn(move || {
            if let Err(e) = launch(&abs, is_dir, runner.as_ref()) {
                emit(yantt_core_types::CoreEvent::Toast { message: e.message });
            }
        })
        .map_err(|e| err(UiErrorKind::Io, format!("cannot start the launcher: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct Fake {
        calls: Mutex<Vec<Vec<String>>>,
        fail_gdbus: bool,
        fail_all: bool,
    }
    impl Runner for Fake {
        fn run(&self, argv: &[String], _t: Duration) -> Result<(), String> {
            self.calls.lock().unwrap().push(argv.to_vec());
            if self.fail_all || (self.fail_gdbus && argv[0] == "gdbus") {
                Err("boom".into())
            } else {
                Ok(())
            }
        }
    }
    fn fake(fail_gdbus: bool, fail_all: bool) -> Fake {
        Fake {
            calls: Mutex::new(vec![]),
            fail_gdbus,
            fail_all,
        }
    }

    #[test]
    fn uri_encoding() {
        assert_eq!(
            file_uri(Path::new("/a b/ü#%x.md")),
            "file:///a%20b/%C3%BC%23%25x.md"
        );
        assert_eq!(file_uri(Path::new("/p/a'b")), "file:///p/a%27b");
    }

    #[test]
    fn gdbus_argv_shape() {
        let a = gdbus_argv(Path::new("/v/n.md"), false);
        assert_eq!(a[0], "gdbus");
        assert_eq!(a[8], "org.freedesktop.FileManager1.ShowItems");
        assert_eq!(a[9], "['file:///v/n.md']");
        assert_eq!(a[10], "");
        assert!(gdbus_argv(Path::new("/v/d"), true)[8].ends_with("ShowFolders"));
    }

    #[test]
    fn uses_dbus_first() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("n.md"), "x").unwrap();
        let f = fake(false, false);
        show(d.path(), &VaultPath::from_rel("n.md").unwrap(), &f).unwrap();
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0][0], "gdbus");
    }

    #[test]
    fn falls_back_to_xdg_open_of_parent() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("sub/n.md"), "x").unwrap();
        let f = fake(true, false);
        show(d.path(), &VaultPath::from_rel("sub/n.md").unwrap(), &f).unwrap();
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1][0], "xdg-open");
        assert!(calls[1][1].ends_with("/sub"));
    }

    #[test]
    fn folder_opens_itself_and_total_failure_errors() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let f = fake(true, false);
        show(d.path(), &VaultPath::from_rel("sub").unwrap(), &f).unwrap();
        assert!(f.calls.lock().unwrap()[1][1].ends_with("/sub"));
        let f = fake(true, true);
        let e = show(d.path(), &VaultPath::from_rel("sub").unwrap(), &f).unwrap_err();
        assert_eq!(e.kind, UiErrorKind::Io);
    }

    #[test]
    fn a_path_that_is_not_utf8_is_an_error_not_a_wrong_path() {
        use std::os::unix::ffi::OsStrExt;
        let d = tempfile::tempdir().unwrap();
        let bad = d.path().join(std::ffi::OsStr::from_bytes(b"v\xff"));
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("n.md"), "x").unwrap();
        let f = fake(false, false);
        let e = show(&bad, &VaultPath::from_rel("n.md").unwrap(), &f).unwrap_err();
        assert_eq!(e.kind, UiErrorKind::InvalidPath);
        assert_eq!(e.message, "path is not UTF-8");
        assert!(f.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn handle_returns_before_the_launcher_is_done_and_reports_failures_as_a_toast() {
        use std::sync::mpsc;
        struct Slow(Mutex<mpsc::Receiver<()>>);
        impl Runner for Slow {
            fn run(&self, _: &[String], _: Duration) -> Result<(), String> {
                // Waits for the test, then fails.
                let _ = self.0.lock().unwrap().recv();
                Err("boom".into())
            }
        }
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("n.md"), "x").unwrap();
        let app = AppState::isolated(d.path().join("state/state.json"));
        let (tx, rx) = mpsc::channel();
        *lock(&app.opener) = Arc::new(Slow(Mutex::new(rx)));
        let (etx, erx) = mpsc::channel();
        app.set_emit(Arc::new(move |e| {
            let _ = etx.send(e);
        }));
        crate::dispatch::dispatch(
            &app,
            yantt_core_types::Cmd::OpenVault {
                path: d.path().display().to_string(),
            },
        )
        .unwrap();
        // Returns although the launcher is still blocked.
        handle(&app, &VaultPath::from_rel("n.md").unwrap()).unwrap();
        tx.send(()).unwrap();
        tx.send(()).unwrap();
        let msg = loop {
            if let yantt_core_types::CoreEvent::Toast { message } =
                erx.recv_timeout(Duration::from_secs(5)).unwrap()
            {
                break message;
            }
        };
        assert!(msg.contains("cannot open the file manager"), "{msg}");
    }

    #[test]
    fn refuses_escape_and_missing() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), d.path().join("link")).unwrap();
        let f = fake(false, false);
        let e = show(d.path(), &VaultPath::from_rel("link").unwrap(), &f).unwrap_err();
        assert_eq!(e.kind, UiErrorKind::InvalidPath);
        let e = show(d.path(), &VaultPath::from_rel("nope.md").unwrap(), &f).unwrap_err();
        assert_eq!(e.kind, UiErrorKind::NotFound);
        assert!(f.calls.lock().unwrap().is_empty());
    }
}
