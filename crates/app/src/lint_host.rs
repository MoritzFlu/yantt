//! Lint after a save and when a note opens (D84; the editor asks with `LintDoc`): never while typing, never at startup.
//!
//! One worker thread (the "lint lane") takes the newest pending job per document, so
//! a burst of saves of one note costs one run. The result is sent as
//! `CoreEvent::Diagnostics` with the version of the save it was computed for; the UI
//! drops it if the editor has moved on. Vale runs on the
//! shared job runner's lint lane (`LaneRunner`: argv, timeout, output cap and the
//! cancel button are the runner's, the job shows up in the job list).

use crate::state::{AppState, EmitFn, lock};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use yantt_config::lint::LintConfig;
use yantt_core_types::{CoreEvent, DocId};
use yantt_lint::{LintInput, LintRunner, ProcOutput, ProcSpec};
use yantt_runner::{JobEnd, JobSpec, Lane};

/// What to lint.
pub(crate) struct LintJob {
    pub id: DocId,
    pub version: u64,
    pub text: String,
    pub root: PathBuf,
    pub file: PathBuf,
}

#[derive(Default)]
struct Queue {
    pending: HashMap<DocId, LintJob>,
    order: VecDeque<DocId>,
    running: bool,
}

/// Queue and the tool errors already shown.
#[derive(Default)]
pub(crate) struct LintHost {
    queue: Mutex<Queue>,
    told: Mutex<HashSet<String>>,
}

/// Queues a lint of a just-saved note (no-op without rules and tools).
pub(crate) fn schedule(app: &AppState, job: LintJob) {
    let cfg = lock(&app.config).config.lint.clone();
    if !yantt_lint::is_active(&cfg) {
        return;
    }
    let Some(me) = app.self_ref.upgrade() else {
        return;
    };
    let start = {
        let mut q = lock(&app.lint.queue);
        let id = job.id;
        if q.pending.insert(id, job).is_none() {
            q.order.push_back(id);
        }
        !std::mem::replace(&mut q.running, true)
    };
    if start {
        std::thread::spawn(move || worker(&me));
    }
}

fn worker(app: &AppState) {
    loop {
        let job = {
            let mut q = lock(&app.lint.queue);
            let mut next = None;
            while let Some(id) = q.order.pop_front() {
                if let Some(j) = q.pending.remove(&id) {
                    next = Some(j);
                    break;
                }
            }
            let Some(job) = next else {
                q.running = false;
                return;
            };
            job
        };
        let cfg: LintConfig = lock(&app.config).config.lint.clone();
        run_job(app, &cfg, &job, &app.emitter());
    }
}

/// `LintRunner` on the runner crate's lint lane.
struct LaneRunner<'a> {
    app: &'a AppState,
    key: String,
}

impl LintRunner for LaneRunner<'_> {
    fn run(&self, s: &ProcSpec) -> std::io::Result<ProcOutput> {
        let mut argv = vec![s.program.clone()];
        argv.extend(s.args.iter().cloned());
        let mut spec = JobSpec::new("lint", &format!("Lint {}", s.program), argv, s.cwd.clone());
        spec.lane = Lane::Lint;
        spec.key = Some(self.key.clone());
        spec.timeout = s.timeout;
        spec.cap = s.max_output;
        let (tx, rx) = std::sync::mpsc::channel();
        self.app
            .runner
            .submit(
                spec,
                Box::new(move |end| {
                    let _ = tx.send(end);
                }),
            )
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        match rx.recv().map_err(std::io::Error::other)? {
            JobEnd::Finished(o) => Ok(ProcOutput {
                status: o.status,
                stdout: o.stdout.into_bytes(),
                stderr: o.stderr,
                timed_out: o.status.is_none() && !o.cancelled,
                cancelled: o.cancelled,
            }),
            JobEnd::Cancelled => Ok(ProcOutput {
                cancelled: true,
                ..ProcOutput::default()
            }),
            JobEnd::StartFailed(e) => Err(std::io::Error::other(e)),
        }
    }
}

fn run_job(app: &AppState, cfg: &LintConfig, job: &LintJob, emit: &EmitFn) {
    let runner = LaneRunner {
        app,
        key: format!("{:?}", job.id),
    };
    let rep = yantt_lint::lint(
        cfg,
        &LintInput {
            text: &job.text,
            file: &job.file,
            cwd: &job.root,
        },
        &runner,
    );
    for e in rep.errors {
        if lock(&app.lint.told).insert(e.clone()) {
            emit(CoreEvent::Toast {
                message: format!("Lint: {e}"),
            });
        }
    }
    emit(CoreEvent::Diagnostics {
        doc: job.id,
        version: job.version,
        items: rep.items,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    #[test]
    fn save_triggers_diagnostics_with_the_saved_version() {
        let dir = tempfile::tempdir().unwrap();
        let cfgdir = dir.path().join("cfg");
        std::fs::create_dir(&cfgdir).unwrap();
        std::fs::write(
            cfgdir.join("config.toml"),
            "[[lint.rule]]\nname = \"todo\"\npattern = \"TODO\"\nmessage = \"later\"\nreplace = \"DONE\"\n",
        )
        .unwrap();
        let vault = dir.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let app = AppState::with_config_dir(dir.path().join("s.json"), cfgdir);
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        app.set_emit(Arc::new(move |e| {
            let _ = lock(&tx).send(e);
        }));
        crate::dispatch::dispatch(
            &app,
            yantt_core_types::Cmd::OpenVault {
                path: vault.display().to_string(),
            },
        )
        .unwrap();
        std::fs::write(vault.join("a.md"), "x\n").unwrap();
        let yantt_core_types::Reply::Opened { id, hash, .. } = crate::dispatch::dispatch(
            &app,
            yantt_core_types::Cmd::Open {
                path: yantt_core_types::VaultPath::from_rel("a.md").unwrap(),
            },
        )
        .unwrap() else {
            panic!("not opened")
        };
        crate::dispatch::dispatch(
            &app,
            yantt_core_types::Cmd::Save {
                id,
                version: 7,
                base: hash,
                force: false,
                text: "\u{1F600} TODO\n".into(),
            },
        )
        .unwrap();
        let ev = loop {
            let e = rx
                .recv_timeout(Duration::from_secs(10))
                .expect("diagnostics event");
            if let CoreEvent::Diagnostics {
                doc,
                version,
                items,
            } = e
            {
                break (doc, version, items);
            }
        };
        assert_eq!((ev.0, ev.1), (id, 7));
        assert_eq!(ev.2.len(), 1);
        assert_eq!((ev.2[0].from, ev.2[0].to), (3, 7));
        assert_eq!(ev.2[0].fixes[0].insert, "DONE");
        drop(lock(&app.watcher).take());
    }

    #[test]
    fn vale_runs_on_the_runner_lint_lane() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fakevale");
        std::fs::write(
            &fake,
            "#!/bin/sh\necho '{\"a.md\":[{\"Span\":[1,3],\"Check\":\"c\",\"Message\":\"m\",\"Severity\":\"error\",\"Match\":\"xyz\",\"Line\":1}]}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cfgdir = dir.path().join("cfg");
        std::fs::create_dir(&cfgdir).unwrap();
        std::fs::write(
            cfgdir.join("config.toml"),
            format!(
                "[[lint.tool]]\nname = \"vale\"\nkind = \"vale\"\ncommand = \"{}\"\n",
                fake.display()
            ),
        )
        .unwrap();
        let app = AppState::with_config_dir(dir.path().join("s.json"), cfgdir);
        let cfg = lock(&app.config).config.lint.clone();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let emit: EmitFn = Arc::new(move |e| {
            let _ = lock(&tx).send(e);
        });
        let job = LintJob {
            id: DocId(1),
            version: 1,
            text: "xyz\n".into(),
            root: dir.path().to_path_buf(),
            file: dir.path().join("a.md"),
        };
        run_job(&app, &cfg, &job, &emit);
        let mut items = None;
        while let Ok(e) = rx.try_recv() {
            if let CoreEvent::Diagnostics { items: i, .. } = e {
                items = Some(i);
            }
        }
        assert_eq!(items.expect("diagnostics").len(), 1);
        assert!(app.runner.list().iter().any(|j| j.kind == "lint"));
    }
}
