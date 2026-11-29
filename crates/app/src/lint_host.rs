//! Lint after a save (D84): never while typing, never at startup.
//!
//! One worker thread (the "lint lane") takes the newest pending job per document, so
//! a burst of saves of one note costs one run. The result is sent as
//! `CoreEvent::Diagnostics` with the version of the save it was computed for; the UI
//! drops it if the editor has moved on. Vale runs through `yantt_lint::LintRunner`
//! (std::process implementation; swap in the shared job runner by replacing
//! `LintHost::runner`).

use crate::state::{AppState, EmitFn, lock};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use yantt_config::lint::LintConfig;
use yantt_core_types::{CoreEvent, DocId};
use yantt_lint::{LintInput, LintRunner, StdRunner};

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

/// Queue, runner and the tool errors already shown.
pub(crate) struct LintHost {
    queue: Mutex<Queue>,
    pub runner: Mutex<Arc<dyn LintRunner>>,
    told: Mutex<HashSet<String>>,
}

impl Default for LintHost {
    fn default() -> Self {
        Self {
            queue: Mutex::default(),
            runner: Mutex::new(Arc::new(StdRunner)),
            told: Mutex::default(),
        }
    }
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

fn run_job(app: &AppState, cfg: &LintConfig, job: &LintJob, emit: &EmitFn) {
    let runner = lock(&app.lint.runner).clone();
    let rep = yantt_lint::lint(
        cfg,
        &LintInput {
            text: &job.text,
            file: &job.file,
            cwd: &job.root,
        },
        runner.as_ref(),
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
    use std::sync::mpsc;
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
}
