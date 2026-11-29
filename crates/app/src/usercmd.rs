//! User commands from `config.toml`.
//!
//! Invariant: a user command never runs through a shell. The `run` line is split
//! into arguments (shell-words syntax) first; `{file}`, `{selection}` and `{vault}`
//! are then substituted inside each argument in a single pass, so substituted
//! text is neither re-split nor re-scanned. The program (first argument) is taken
//! literally. The process is started with `std::process::Command` directly, in
//! its own process group (by the job runner, `yantt-runner`), and the whole group is
//! killed on timeout or when the job is cancelled.
//!
//! `output = "terminal"` only changes where the captured output is shown: a
//! read-only tab (xterm with stdin disabled) in the terminal panel. No PTY is
//! involved, so this is not the integrated terminal and nothing can be typed to
//! the command. Shell boundary (invariant 20): YANTT never builds a shell command
//! line. The integrated terminal (`terminal.rs`) is an interactive shell the user
//! drives; YANTT writes no Enter or other control input into it, only sanitised
//! pastes (for "Claude: Send Selection"), and starts programs such as `claude` as
//! the PTY's own argument vector.
//!
//! A selection that starts with `-` would be read as an option by most programs;
//! it is refused as the start of an argument unless the template has `--` before it.

use crate::state::{AppState, lock};
use std::path::PathBuf;
use std::time::Duration;
use yantt_core_types::{CoreEvent, Reply, UiError, UiErrorKind, VaultPath};
use yantt_runner::{JobEnd, JobSpec};

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

/// Splits a `run` line into arguments; the program must be present.
///
/// # Errors
/// Fails on unbalanced quotes or an empty line.
pub fn split_run(run: &str) -> Result<Vec<String>, String> {
    let argv = shell_words::split(run).map_err(|e| e.to_string())?;
    if argv.is_empty() {
        return Err("empty command line".to_owned());
    }
    Ok(argv)
}

/// Values for the placeholders.
pub struct Subst<'a> {
    /// Absolute path of the active note.
    pub file: Option<&'a str>,
    /// Selected text.
    pub selection: &'a str,
    /// Notes folder.
    pub vault: &'a str,
}

/// Substitutes placeholders in one argument, in a single left-to-right pass.
///
/// # Errors
/// Fails if `{file}` is used but there is no file.
pub fn substitute(arg: &str, v: &Subst<'_>) -> Result<String, String> {
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("{file}") {
            out.push_str(v.file.ok_or("{file} needs an open note")?);
            rest = r;
        } else if let Some(r) = rest.strip_prefix("{selection}") {
            out.push_str(v.selection);
            rest = r;
        } else if let Some(r) = rest.strip_prefix("{vault}") {
            out.push_str(v.vault);
            rest = r;
        } else {
            out.push('{');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// Substitutes all arguments except the program (the first one).
///
/// # Errors
/// See [`substitute`]. Also fails if the selection starts with `-`, an argument
/// of the template starts with `{selection}`, and no earlier argument is
/// exactly `--`.
pub fn expand(argv: &[String], v: &Subst<'_>) -> Result<Vec<String>, String> {
    let mut after_dashes = false;
    let mut out = Vec::with_capacity(argv.len());
    for (i, a) in argv.iter().enumerate() {
        if i == 0 {
            out.push(a.clone());
            continue;
        }
        if a.starts_with("{selection}") && v.selection.starts_with('-') && !after_dashes {
            return Err(
                "selection starts with '-'; add -- before {selection} in the command".to_owned(),
            );
        }
        after_dashes |= a == "--";
        out.push(substitute(a, v)?);
    }
    Ok(out)
}

/// Starts user command `name` and returns at once; the result is emitted as
/// `CommandFinished`. Parse and start errors are returned directly.
///
/// # Errors
/// Unknown command, no vault, bad `run` line or placeholder use, or the program
/// cannot be started.
pub fn run_user_command(
    app: &AppState,
    name: &str,
    file: Option<VaultPath>,
    selection: Option<String>,
) -> Result<Reply, UiError> {
    let cmd = lock(&app.config)
        .command(name)
        .cloned()
        .ok_or_else(|| err(UiErrorKind::NotFound, format!("unknown command: {name}")))?;
    let root: PathBuf = lock(&app.inner)
        .vault
        .as_ref()
        .map(|v| v.root().to_path_buf())
        .ok_or_else(|| err(UiErrorKind::NoVault, "no notes folder is open"))?;
    let template = split_run(&cmd.run)
        .map_err(|e| err(UiErrorKind::Command, format!("{name}: bad run line: {e}")))?;
    let file_abs = match &file {
        Some(f) => Some(
            f.resolve(&root)
                .map_err(|e| err(UiErrorKind::InvalidPath, e.to_string()))?
                .display()
                .to_string(),
        ),
        None => None,
    };
    let vault = root.display().to_string();
    let argv = expand(
        &template,
        &Subst {
            file: file_abs.as_deref(),
            selection: selection.as_deref().unwrap_or(""),
            vault: &vault,
        },
    )
    .map_err(|e| err(UiErrorKind::Command, format!("{name}: {e}")))?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !yantt_runner::program_exists(&argv[0], &path, &root) {
        return Err(err(
            UiErrorKind::Command,
            format!("{name}: cannot start {}: not found", argv[0]),
        ));
    }
    let emit = app.emitter();
    let (name, mode) = (cmd.name, cmd.output);
    let mut spec = JobSpec::new("command", &name, argv, root);
    spec.timeout = Duration::from_secs(cmd.timeout_s.max(1));
    let done_name = name.clone();
    app.runner
        .submit(
            spec,
            Box::new(move |end| {
                let (status, output) = match end {
                    JobEnd::Finished(o) => (o.status, o.output),
                    JobEnd::Cancelled => (None, "[cancelled]".to_owned()),
                    JobEnd::StartFailed(m) => (None, m),
                };
                emit(CoreEvent::CommandFinished {
                    name: done_name,
                    status,
                    output,
                    output_mode: mode,
                });
            }),
        )
        .map_err(|e| err(UiErrorKind::Busy, format!("{name}: {e}")))?;
    Ok(Reply::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::dispatch;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;
    use yantt_core_types::Cmd;
    use yantt_runner::{OUTPUT_CAP, Outcome, run_blocking};

    fn sv<'a>(sel: &'a str) -> Subst<'a> {
        Subst {
            file: Some("/v/a b.md"),
            selection: sel,
            vault: "/v",
        }
    }

    fn run(argv: &[&str], timeout: Duration, cap: usize) -> std::io::Result<Outcome> {
        let argv: Vec<String> = argv.iter().map(|s| (*s).to_owned()).collect();
        let mut spec = JobSpec::new("command", "t", argv, Path::new(".").to_path_buf());
        spec.timeout = timeout;
        spec.cap = cap;
        run_blocking(&spec)
    }

    #[test]
    fn splits_with_quotes() {
        assert_eq!(
            split_run(r#"grep -n "two words" 'it is' {file}"#).unwrap(),
            ["grep", "-n", "two words", "it is", "{file}"]
        );
        assert!(split_run("echo 'open").is_err());
        assert!(split_run("   ").is_err());
    }

    #[test]
    fn substitution_is_single_pass_inside_arguments() {
        assert_eq!(substitute("--f={file}", &sv("")).unwrap(), "--f=/v/a b.md");
        assert_eq!(substitute("{vault}/x{", &sv("")).unwrap(), "/v/x{");
        // Substituted text is not scanned again.
        assert_eq!(substitute("{selection}", &sv("{file}")).unwrap(), "{file}");
        assert!(
            substitute(
                "{file}",
                &Subst {
                    file: None,
                    selection: "",
                    vault: ""
                }
            )
            .is_err()
        );
        // The program is not substituted.
        let argv = expand(&["{selection}".into(), "{selection}".into()], &sv("x")).unwrap();
        assert_eq!(argv, ["{selection}", "x"]);
    }

    #[test]
    fn hostile_selection_stays_one_literal_argument() {
        let sel = "a b 'c' \"d\" $(rm -rf /); `x` | > &";
        let argv = expand(
            &split_run("printf '%s\\n' pre {selection} post").unwrap(),
            &sv(sel),
        )
        .unwrap();
        assert_eq!(argv.len(), 5);
        let o = run(
            &argv.iter().map(String::as_str).collect::<Vec<_>>(),
            Duration::from_secs(10),
            OUTPUT_CAP,
        )
        .unwrap();
        assert_eq!(o.status, Some(0));
        assert_eq!(o.output, format!("pre\n{sel}\npost\n"));
    }

    #[test]
    fn selection_starting_with_dash_needs_double_dash() {
        let t = |run: &str, sel: &str| expand(&split_run(run).unwrap(), &sv(sel));
        let msg = "selection starts with '-'; add -- before {selection} in the command";
        assert_eq!(t("grep {selection} {file}", "-rf x").unwrap_err(), msg);
        assert_eq!(t("grep -e {selection}", "--help").unwrap_err(), msg);
        assert_eq!(
            t("grep -- {selection}", "-x").unwrap(),
            ["grep", "--", "-x"]
        );
        // `--` must come before, and be an argument of its own.
        assert_eq!(t("grep {selection} --", "-x").unwrap_err(), msg);
        assert!(t("grep --x={selection} y", "-x").is_ok());
        assert!(t("grep ---- {selection}", "-x").is_err());
        // Selections that do not start with '-' are fine anywhere.
        assert!(t("grep {selection}", "x-y").is_ok());
        assert!(t("grep {selection}", "").is_ok());
        // Only the start of an argument matters; the program is never substituted.
        assert!(t("grep a{selection}", "-x").is_ok());
        assert!(t("{selection}", "-x").is_ok());
    }

    #[test]
    fn dispatch_refuses_dash_selection_without_double_dash() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        std::fs::write(
            cfg.join("config.toml"),
            "[[commands]]\nname = \"g\"\nrun = \"printf %s {selection}\"\n",
        )
        .unwrap();
        let a = AppState::with_config_dir(d.path().join("state.json"), cfg);
        let vault = d.path().join("v");
        std::fs::create_dir(&vault).unwrap();
        dispatch(
            &a,
            Cmd::OpenVault {
                path: vault.display().to_string(),
            },
        )
        .unwrap();
        let e = dispatch(
            &a,
            Cmd::RunUserCommand {
                name: "g".into(),
                file: None,
                selection: Some("-n".into()),
            },
        )
        .unwrap_err();
        assert_eq!(e.kind, UiErrorKind::Command);
        assert!(
            e.message.contains("selection starts with '-'"),
            "{}",
            e.message
        );
    }

    #[test]
    fn timeout_kills_the_whole_process_group() {
        // /bin/sh only as the program of this fixture, never through our substitution:
        // it starts a sleeping grandchild, prints its pid and waits.
        let o = run(
            &["/bin/sh", "-c", "sleep 60 & echo $!; wait"],
            Duration::from_millis(500),
            OUTPUT_CAP,
        )
        .unwrap();
        assert_eq!(o.status, None);
        let pid: i32 = o.output.lines().next().unwrap().trim().parse().unwrap();
        let alive = |pid: i32| {
            std::path::Path::new(&format!("/proc/{pid}")).exists() && {
                // A zombie (not yet reaped by init) counts as gone.
                std::fs::read_to_string(format!("/proc/{pid}/stat"))
                    .map(|s| !s.rsplit(") ").next().unwrap_or("").starts_with('Z'))
                    .unwrap_or(false)
            }
        };
        let t = Instant::now();
        while alive(pid) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(pid), "grandchild {pid} survived the timeout");
    }

    #[test]
    fn timeout_kills() {
        let t = Instant::now();
        let o = run(&["sleep", "30"], Duration::from_millis(200), OUTPUT_CAP).unwrap();
        assert!(t.elapsed() < Duration::from_secs(10));
        assert_eq!(o.status, None);
        assert!(o.output.contains("killed after"), "{}", o.output);
    }

    #[test]
    fn missing_program_is_an_error() {
        assert!(
            run(
                &["/nonexistent/yantt-no-such-program"],
                Duration::from_secs(1),
                10
            )
            .is_err()
        );
    }

    #[test]
    fn output_is_capped_and_stderr_follows_stdout() {
        let o = run(
            &["head", "-c", "5000", "/dev/zero"],
            Duration::from_secs(10),
            100,
        )
        .unwrap();
        assert_eq!(o.status, Some(0));
        assert!(o.output.starts_with(&"\0".repeat(100)));
        assert!(o.output.contains("truncated at 100 bytes"));
        assert_eq!(
            o.output.len(),
            100 + "\n[output truncated at 100 bytes per stream]".len()
        );
        let o = run(
            &["head", "-c", "1", "/nonexistent-file"],
            Duration::from_secs(10),
            1000,
        )
        .unwrap();
        assert_ne!(o.status, Some(0));
        assert!(o.output.contains("nonexistent-file"));
    }

    #[test]
    fn dispatch_runs_command_and_emits_result() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        std::fs::write(
            cfg.join("config.toml"),
            "[[commands]]\nname = \"show\"\nrun = \"printf '%s|' {selection} {file}\"\noutput = \"buffer\"\n\
             [[commands]]\nname = \"bad\"\nrun = \"printf 'x\"\n\
             [[commands]]\nname = \"gone\"\nrun = \"/nonexistent/yantt-nope\"\n",
        )
        .unwrap();
        let a = AppState::with_config_dir(d.path().join("state.json"), cfg);
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        a.set_emit(Arc::new(move |e| l.lock().unwrap().push(e)));
        let run = |name: &str, sel: Option<&str>| {
            dispatch(
                &a,
                Cmd::RunUserCommand {
                    name: name.into(),
                    file: Some(VaultPath::from_rel("n.md").unwrap()),
                    selection: sel.map(Into::into),
                },
            )
        };
        assert_eq!(run("show", None).unwrap_err().kind, UiErrorKind::NoVault);
        let vault = d.path().join("v");
        std::fs::create_dir(&vault).unwrap();
        dispatch(
            &a,
            Cmd::OpenVault {
                path: vault.display().to_string(),
            },
        )
        .unwrap();
        assert_eq!(run("nope", None).unwrap_err().kind, UiErrorKind::NotFound);
        assert_eq!(run("bad", None).unwrap_err().kind, UiErrorKind::Command);
        assert_eq!(run("gone", None).unwrap_err().kind, UiErrorKind::Command);
        assert!(matches!(run("show", Some("a b; $(x)")), Ok(Reply::Ok)));
        let t = Instant::now();
        let finished = loop {
            let hit = log.lock().unwrap().iter().find_map(|e| match e {
                CoreEvent::CommandFinished {
                    name,
                    status,
                    output,
                    output_mode,
                } => Some((name.clone(), *status, output.clone(), *output_mode)),
                _ => None,
            });
            if let Some(h) = hit {
                break h;
            }
            assert!(t.elapsed() < Duration::from_secs(10), "no CommandFinished");
            std::thread::sleep(Duration::from_millis(10));
        };
        let root = vault.canonicalize().unwrap();
        assert_eq!(finished.0, "show");
        assert_eq!(finished.1, Some(0));
        assert_eq!(
            finished.2,
            format!("a b; $(x)|{}|", root.join("n.md").display())
        );
        assert_eq!(finished.3, yantt_core_types::OutputMode::Buffer);
    }
}
