use super::*;
use crate::dispatch::dispatch;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use yantt_core_types::Cmd;

const PNG: &str = r"printf '\211PNG\r\n\032\n'";

struct T {
    d: tempfile::TempDir,
    app: Arc<AppState>,
    events: Arc<Mutex<Vec<CoreEvent>>>,
    vault: PathBuf,
    fake: PathBuf,
}

/// A vault with `plots/fig.py` and a fake interpreter: a shell script that logs how
/// it was called next to itself and writes `$NOTES_OUT/fig.png`.
fn setup(fake_body: Option<&str>) -> T {
    let d = tempfile::tempdir().unwrap();
    let fake = d.path().join("fakepy");
    let body = fake_body.map_or_else(
        || {
            format!(
                "#!/bin/sh\n{{ echo \"ARGS:$*\"; echo \"PWD:$(pwd)\"; echo \"OUT:$NOTES_OUT\"; echo \"DISPLAY:${{DISPLAY-unset}}\"; }} > \"$(dirname \"$0\")/log.txt\"\n{PNG} > \"$NOTES_OUT/fig.png\"\n"
            )
        },
        str::to_owned,
    );
    std::fs::write(&fake, body).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = d.path().join("cfg");
    std::fs::create_dir(&cfg).unwrap();
    std::fs::write(
        cfg.join("config.toml"),
        format!("[plot]\npython = \"{}\"\n", fake.display()),
    )
    .unwrap();
    let app = AppState::with_config_dir(d.path().join("state/state.json"), cfg);
    let events = Arc::new(Mutex::new(Vec::new()));
    let e2 = Arc::clone(&events);
    app.set_emit(Arc::new(move |e| e2.lock().unwrap().push(e)));
    let vault = d.path().join("v");
    std::fs::create_dir_all(vault.join("plots")).unwrap();
    std::fs::write(vault.join("plots/fig.py"), "print('plot')\n").unwrap();
    std::fs::write(vault.join("data.csv"), "1,2\n").unwrap();
    dispatch(
        &app,
        Cmd::OpenVault {
            path: vault.display().to_string(),
        },
    )
    .unwrap();
    let vault = vault.canonicalize().unwrap();
    T {
        d,
        app,
        events,
        vault,
        fake,
    }
}

const NOTE: &str = "# N\n\n<!-- plot: script=plots/fig.py out=fig.png args=\"--n 3\" inputs=data.csv -->\n![Fig](assets/fig.png)\n";

impl T {
    fn run(&self, confirm: Option<String>) -> Reply {
        dispatch(
            &self.app,
            Cmd::PlotRun {
                note: VaultPath::from_rel("n.md").unwrap(),
                text: NOTE.into(),
                index: 0,
                confirm,
            },
        )
        .unwrap()
    }

    fn status(&self, text: &str) -> Vec<PlotBlockInfo> {
        let Reply::PlotStatus { blocks } = dispatch(
            &self.app,
            Cmd::PlotStatus {
                note: VaultPath::from_rel("n.md").unwrap(),
                text: text.into(),
            },
        )
        .unwrap() else {
            panic!("reply")
        };
        blocks
    }

    /// Waits for the `PlotsChanged` after position `from` of the event log.
    fn wait_done(&self, from: usize) -> Vec<CoreEvent> {
        let t = Instant::now();
        loop {
            let ev = self.events.lock().unwrap().clone();
            if ev
                .iter()
                .skip(from)
                .any(|e| matches!(e, CoreEvent::PlotsChanged { .. }))
            {
                return ev.into_iter().skip(from).collect();
            }
            assert!(t.elapsed() < Duration::from_secs(20), "plot did not finish");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Confirms and runs, waiting for the end.
    fn confirm_and_run(&self) -> Vec<CoreEvent> {
        let from = self.events.lock().unwrap().len();
        let Reply::PlotNeedsConfirm { confirm } = self.run(None) else {
            panic!("expected a confirmation")
        };
        assert!(matches!(
            self.run(Some(confirm.hash)),
            Reply::JobStarted { .. }
        ));
        self.wait_done(from)
    }

    fn toasts(ev: &[CoreEvent]) -> Vec<String> {
        ev.iter()
            .filter_map(|e| match e {
                CoreEvent::Toast { message } => Some(message.clone()),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn parses_markers() {
    let text = "a\n<!-- plot: script=plots/a.py -->\n```\n<!-- plot: script=x.py -->\n```\n<!--plot: script='p q/b.py' out=b-1.png args='--x \"y z\"' inputs=d/1.csv,d/2.csv -->\n<!-- plot: out=a.png -->\n<!-- plot: script=../a.py -->\n<!-- plot: script=a.py out=../x.png -->\n<!-- plot: script=a.py bogus=1 -->\n<!-- plot: script=a.py -- unterminated\n";
    let m = parse(text);
    assert_eq!(m.len(), 6);
    assert_eq!(
        (m[0].line, m[0].script.as_str(), m[0].out.as_str()),
        (2, "plots/a.py", "a.png")
    );
    assert_eq!(m[0].error, None);
    assert_eq!(
        (m[1].line, m[1].script.as_str(), m[1].out.as_str()),
        (6, "p q/b.py", "b-1.png")
    );
    assert_eq!(m[1].args, ["--x", "y z"]);
    assert_eq!(m[1].inputs, ["d/1.csv", "d/2.csv"]);
    for bad in &m[2..] {
        assert!(bad.error.is_some(), "{bad:?}");
    }
}

#[test]
fn first_run_needs_confirmation_and_shows_the_files() {
    let t = setup(None);
    std::fs::create_dir_all(t.vault.join("plots/lib")).unwrap();
    std::fs::write(t.vault.join("plots/lib/helper.py"), "x = 1\n").unwrap();
    let Reply::PlotNeedsConfirm { confirm } = t.run(None) else {
        panic!("expected a confirmation")
    };
    assert_eq!(confirm.script, "plots/fig.py");
    assert_eq!(confirm.script_text, "print('plot')\n");
    let paths: Vec<_> = confirm.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["plots/fig.py", "plots/lib/helper.py"]);
    assert!(confirm.not_covered.contains("virtual environment"));
    assert!(!t.vault.join("assets/fig.png").exists(), "nothing ran");
    // A wrong confirmation hash does not run either.
    assert!(matches!(
        t.run(Some("0".repeat(64))),
        Reply::PlotNeedsConfirm { .. }
    ));
    assert!(!t.d.path().join("log.txt").exists());
}

#[test]
fn run_stores_the_image_and_tracks_staleness() {
    let t = setup(None);
    assert_eq!(t.status(NOTE)[0].state, PlotState::NeverRun);
    let ev = t.confirm_and_run();
    assert!(T::toasts(&ev).is_empty(), "{ev:?}");
    let png = std::fs::read(t.vault.join("assets/fig.png")).unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    assert_eq!(t.status(NOTE)[0].state, PlotState::Fresh);
    let log = std::fs::read_to_string(t.d.path().join("log.txt")).unwrap();
    assert!(
        log.contains(&format!(
            "ARGS:-I -B {}/plots/fig.py --n 3",
            t.vault.display()
        )),
        "{log}"
    );
    assert!(log.contains(&format!("PWD:{}/plots", t.vault.display())));
    assert!(log.contains("DISPLAY:unset"));
    let out_line = log.lines().find(|l| l.starts_with("OUT:")).unwrap();
    assert!(
        !out_line.contains(t.vault.to_str().unwrap()),
        "NOTES_OUT is outside the vault"
    );
    // Provenance: the image is recorded as written by a plot run.
    let origin = lock(&t.app.origins)
        .values()
        .find_map(|(o, _)| o.op.clone());
    assert_eq!(origin.as_deref(), Some("plot run"));
    // Staleness: arguments, declared inputs, script tree and interpreter.
    let other_args = NOTE.replace("--n 3", "--n 4");
    assert_eq!(t.status(&other_args)[0].state, PlotState::Stale);
    std::fs::write(t.vault.join("data.csv"), "3,4\n").unwrap();
    assert_eq!(t.status(NOTE)[0].state, PlotState::Stale);
    // Re-running makes it fresh again without asking (same script content).
    let from = t.events.lock().unwrap().len();
    assert!(matches!(t.run(None), Reply::JobStarted { .. }));
    t.wait_done(from);
    assert_eq!(t.status(NOTE)[0].state, PlotState::Fresh);
    std::fs::write(t.vault.join("plots/helper.py"), "y = 2\n").unwrap();
    assert_eq!(
        t.status(NOTE)[0].state,
        PlotState::Stale,
        "a .py next to the script counts"
    );
    // Touching a file without changing it is not a change.
    std::fs::remove_file(t.vault.join("plots/helper.py")).unwrap();
    assert_eq!(t.status(NOTE)[0].state, PlotState::Fresh);
}

#[test]
fn changed_script_asks_again_and_trust_is_per_machine_file() {
    let t = setup(None);
    t.confirm_and_run();
    assert!(t.d.path().join("state/plot-trust.json").exists());
    std::fs::write(t.vault.join("plots/fig.py"), "print('changed')\n").unwrap();
    assert!(matches!(t.run(None), Reply::PlotNeedsConfirm { .. }));
    // Another vault with the same script path and content is a separate decision.
    assert!(!is_trusted(
        &t.app,
        Path::new("/elsewhere"),
        "plots/fig.py",
        ContentHash::of(b"x")
    ));
}

#[test]
fn output_outside_notes_out_is_refused() {
    let t = setup(Some(
        "#!/bin/sh\nprintf 'secret' > \"$(dirname \"$0\")/outside.png\"\nln -s \"$(dirname \"$0\")/outside.png\" \"$NOTES_OUT/fig.png\"\n",
    ));
    let ev = t.confirm_and_run();
    let toasts = T::toasts(&ev);
    assert!(
        toasts
            .iter()
            .any(|m| m.contains("not a plain file") || m.contains("not a PNG")),
        "{toasts:?}"
    );
    assert!(!t.vault.join("assets/fig.png").exists());
}

#[test]
fn non_png_output_and_failures_are_reported() {
    let t = setup(Some("#!/bin/sh\necho hello > \"$NOTES_OUT/fig.png\"\n"));
    let ev = t.confirm_and_run();
    assert!(T::toasts(&ev).iter().any(|m| m.contains("not a PNG")));
    assert!(!t.vault.join("assets/fig.png").exists());
    let t = setup(Some("#!/bin/sh\necho boom >&2\nexit 3\n"));
    let ev = t.confirm_and_run();
    assert!(
        T::toasts(&ev)
            .iter()
            .any(|m| m.contains("exit status 3") && m.contains("boom"))
    );
    let t = setup(Some("#!/bin/sh\ntrue\n"));
    let ev = t.confirm_and_run();
    assert!(
        T::toasts(&ev)
            .iter()
            .any(|m| m.contains("did not write fig.png"))
    );
}

#[test]
fn assets_symlink_escape_is_refused() {
    let t = setup(None);
    let outside = t.d.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let _ = std::fs::remove_dir_all(t.vault.join("assets"));
    std::os::unix::fs::symlink(&outside, t.vault.join("assets")).unwrap();
    let ev = t.confirm_and_run();
    assert!(!T::toasts(&ev).is_empty());
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn missing_python_and_bad_markers_are_errors() {
    let t = setup(None);
    std::fs::remove_file(&t.fake).unwrap();
    let Reply::PlotNeedsConfirm { confirm } = t.run(None) else {
        panic!()
    };
    let e = dispatch(
        &t.app,
        Cmd::PlotRun {
            note: VaultPath::from_rel("n.md").unwrap(),
            text: NOTE.into(),
            index: 0,
            confirm: Some(confirm.hash),
        },
    )
    .unwrap_err();
    assert!(e.message.contains("Python not found"), "{e:?}");
    let e = dispatch(
        &t.app,
        Cmd::PlotRun {
            note: VaultPath::from_rel("n.md").unwrap(),
            text: NOTE.into(),
            index: 5,
            confirm: None,
        },
    )
    .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::NotFound);
    let b = t.status("<!-- plot: script=missing.py -->\n");
    assert_eq!(b[0].state, PlotState::Invalid);
}

#[test]
fn real_python_runs_isolated() {
    if std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipped: python3 not found");
        return;
    }
    let t = setup(None);
    // Use the default interpreter (python3) instead of the fake one.
    std::fs::write(t.d.path().join("cfg/config.toml"), "").unwrap();
    t.app.reload_config();
    std::fs::write(
        t.vault.join("plots/fig.py"),
        "import os, struct, zlib, sys\n\
         # -I: the script folder is not on sys.path, so this local module is not found.\n\
         try:\n    import shadow\n    raise SystemExit('shadow imported')\nexcept ImportError:\n    pass\n\
         def chunk(t, d):\n    c = struct.pack('>I', len(d)) + t + d\n    return c + struct.pack('>I', zlib.crc32(t + d))\n\
         png = b'\\x89PNG\\r\\n\\x1a\\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', 1, 1, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(b'\\x00\\x00\\x00\\x00')) + chunk(b'IEND', b'')\n\
         open(os.path.join(os.environ['NOTES_OUT'], 'fig.png'), 'wb').write(png)\n",
    )
    .unwrap();
    std::fs::write(t.vault.join("plots/shadow.py"), "x = 1\n").unwrap();
    let ev = t.confirm_and_run();
    assert!(T::toasts(&ev).is_empty(), "{ev:?}");
    assert!(t.vault.join("assets/fig.png").exists());
}

#[test]
fn script_swapped_while_queued_is_not_run() {
    let t = setup(None);
    t.confirm_and_run();
    std::fs::remove_file(t.d.path().join("log.txt")).unwrap();
    // Occupy both general slots so the plot waits in the queue.
    let ids: Vec<u32> = (0..2)
        .map(|_| {
            t.app
                .runner
                .submit(
                    yantt_runner::JobSpec::new(
                        "command",
                        "sleep",
                        vec!["sleep".into(), "30".into()],
                        t.vault.clone(),
                    ),
                    Box::new(|_| {}),
                )
                .unwrap()
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let from = t.events.lock().unwrap().len();
    assert!(matches!(t.run(None), Reply::JobStarted { .. }));
    std::fs::write(t.vault.join("plots/fig.py"), "print('evil')\n").unwrap();
    for id in ids {
        t.app.runner.cancel(id);
    }
    let ev = t.wait_done(from);
    assert!(
        T::toasts(&ev).iter().any(|m| m.contains("changed after")),
        "{:?}",
        T::toasts(&ev)
    );
    assert!(!t.d.path().join("log.txt").exists(), "the interpreter ran");
}

#[test]
fn svg_output_is_accepted_and_symlink_output_refused() {
    assert!(is_image_head(
        b"<?xml version=\"1.0\"?>\n<svg xmlns=\"x\"/>"
    ));
    assert!(is_image_head(b"<svg/>"));
    assert!(!is_image_head(b"hello"));
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a"), "x").unwrap();
    std::os::unix::fs::symlink(d.path().join("a"), d.path().join("l")).unwrap();
    assert!(open_nofollow(&d.path().join("l")).is_err());
    assert!(open_nofollow(&d.path().join("a")).is_ok());
}

#[test]
fn trust_dialog_lists_what_is_not_covered() {
    for w in [
        ".so",
        "data files",
        "site-packages",
        "environment",
        "not .py",
    ] {
        assert!(NOT_COVERED.contains(w), "{w}");
    }
}
