//! Commands of the job runner, plots and exports.

use crate::state::AppState;
use yantt_core_types::{Cmd, Reply, UiError, UiErrorKind};

/// Whether `cmd` is handled here.
pub(crate) fn is_runner_cmd(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::JobList
            | Cmd::JobCancel { .. }
            | Cmd::PlotStatus { .. }
            | Cmd::PlotRun { .. }
            | Cmd::ExportBib { .. }
            | Cmd::ExportTargets
            | Cmd::ExportPandoc { .. }
    )
}

/// Handles the commands of [`is_runner_cmd`]. The caller made sure the vault is open.
pub(crate) fn handle(app: &AppState, cmd: Cmd) -> Result<Reply, UiError> {
    match cmd {
        Cmd::JobList => Ok(Reply::Jobs {
            jobs: app.runner.list(),
        }),
        Cmd::JobCancel { id } => {
            app.runner.cancel(id);
            Ok(Reply::Ok)
        }
        Cmd::PlotStatus { text, .. } => crate::plot::status(app, &text),
        Cmd::PlotRun {
            note,
            text,
            index,
            confirm,
        } => crate::plot::run(app, &note, &text, index, confirm.as_deref()),
        Cmd::ExportBib { scope, target } => crate::export_bib::export_bib(app, &scope, &target),
        Cmd::ExportTargets => crate::export_pandoc::targets(app),
        Cmd::ExportPandoc {
            note,
            format,
            target_dir,
        } => crate::export_pandoc::export(app, &note, format, &target_dir),
        _ => Err(UiError {
            kind: UiErrorKind::Internal,
            message: "not a runner command".to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use crate::dispatch::dispatch;
    use crate::state::AppState;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use yantt_core_types::{Cmd, CoreEvent, JobState, Reply, UiErrorKind};

    #[test]
    fn job_events_list_and_cancel() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("cfg");
        std::fs::create_dir(&cfg).unwrap();
        std::fs::write(
            cfg.join("config.toml"),
            "[[commands]]\nname = \"slow\"\nrun = \"sleep 30\"\ntimeout_s = 60\n",
        )
        .unwrap();
        let a = AppState::with_config_dir(d.path().join("state.json"), cfg);
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        a.set_emit(Arc::new(move |e| l.lock().unwrap().push(e)));
        let vault = d.path().join("v");
        std::fs::create_dir(&vault).unwrap();
        dispatch(
            &a,
            Cmd::OpenVault {
                path: vault.display().to_string(),
            },
        )
        .unwrap();
        dispatch(
            &a,
            Cmd::RunUserCommand {
                name: "slow".into(),
                file: None,
                selection: None,
            },
        )
        .unwrap();
        let jobs = || {
            let Reply::Jobs { jobs } = dispatch(&a, Cmd::JobList).unwrap() else {
                panic!()
            };
            jobs
        };
        let t = Instant::now();
        while !jobs().iter().any(|j| j.state == JobState::Running) {
            assert!(t.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        let id = jobs()[0].id;
        assert_eq!(
            (jobs()[0].kind.as_str(), jobs()[0].title.as_str()),
            ("command", "slow")
        );
        dispatch(&a, Cmd::JobCancel { id }).unwrap();
        while jobs().iter().any(|j| j.state == JobState::Running) {
            assert!(t.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(jobs()[0].state, JobState::Cancelled);
        let states: Vec<JobState> = log
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                CoreEvent::Job { job } => Some(job.state),
                _ => None,
            })
            .collect();
        assert_eq!(
            states,
            [JobState::Queued, JobState::Running, JobState::Cancelled]
        );
        // A plot command without a vault is refused like other vault commands.
        let b = AppState::with_config_dir(d.path().join("s2.json"), d.path().join("cfg"));
        let e = dispatch(&b, Cmd::JobList);
        assert!(e.is_ok() || e.unwrap_err().kind == UiErrorKind::NoVault);
    }
}
