//! Work a command leaves for after the state lock is released: watcher restart,
//! displaced-file jobs, layouts file access and journal/seen file I/O.

use crate::journal;
use crate::state::{AppState, lock};
use std::path::{Path, PathBuf};
use yantt_core_types::{ContentHash, Recovery, Reply, UiError, UiErrorKind, VaultPath};

/// Journal and seen file work of one command.
pub(crate) enum FileWork {
    /// Write a journal file.
    Journal {
        root: PathBuf,
        path: VaultPath,
        base: ContentHash,
        text: String,
        stamp: journal::Stamp,
    },
    /// Delete the journal file of a note.
    Discard { root: PathBuf, path: VaultPath },
    /// A save went through: drop the journal file if it holds the saved text
    /// (and is not newer than the save).
    Saved {
        root: PathBuf,
        path: VaultPath,
        text: String,
        disk: ContentHash,
        stamp: journal::Stamp,
    },
    /// A document was closed: remember what the user had, if it is still on disk.
    Closed {
        root: PathBuf,
        path: VaultPath,
        disk: ContentHash,
    },
    /// A note was opened: attach recovery information to the reply.
    Opened { root: PathBuf, path: VaultPath },
}

/// Work a command leaves for after the state lock is released.
#[derive(Default)]
pub(crate) struct Effects {
    /// A vault was opened: watch this root.
    pub watch_root: Option<PathBuf>,
    /// Displaced files to examine, one job each.
    pub displaced: Vec<crate::displaced::Job>,
    /// Journal files to touch.
    pub files: Vec<FileWork>,
    /// A layouts operation; its reply replaces the command's reply.
    pub layouts: Option<(PathBuf, crate::layouts::Op)>,
    /// A note was saved: lint it (after the lock is released).
    pub lint: Option<crate::lint_host::LintJob>,
}

/// Runs the effects of a command (the state lock must not be held: starting a
/// watcher or a thread may block on it) and returns the final reply.
pub(crate) fn finish(
    app: &AppState,
    fx: Effects,
    mut reply: Result<Reply, UiError>,
) -> Result<Reply, UiError> {
    if let Some(root) = fx.watch_root {
        crate::assets::switch_root(app, &root);
        crate::indexer::switch(app, &root);
        crate::watch::restart(app, &root);
        crate::git::switch(app, &root);
    }
    for job in fx.displaced {
        drop(crate::displaced::spawn_logged(
            job,
            app.conflicts_dir(),
            app.emitter(),
            app.self_ref.clone(),
        ));
    }
    if let Some(job) = fx.lint {
        crate::lint_host::schedule(app, job);
    }
    if let Some((root, op)) = fx.layouts {
        return layouts_reply(app, &root, op, reply);
    }
    after_unlock(app, fx.files, &mut reply);
    reply
}

fn layouts_reply(
    app: &AppState,
    root: &Path,
    op: crate::layouts::Op,
    earlier: Result<Reply, UiError>,
) -> Result<Reply, UiError> {
    earlier?;
    let _io = lock(&app.layouts_io);
    crate::layouts::run(&app.layouts_file(), root, op, &app.emitter())
}

fn err(kind: UiErrorKind, message: impl Into<String>) -> UiError {
    UiError {
        kind,
        message: message.into(),
    }
}

fn snapshot_seen(seen: &Path, root: &Path, path: &VaultPath, disk: ContentHash) {
    if let Err(e) = journal::write_seen_if_synced(seen, root, path, disk) {
        eprintln!(
            "yantt: cannot write seen snapshot for {}: {e}",
            path.as_str()
        );
    }
}

/// Journal and seen I/O of one command. All of it runs under `journal_io`, so
/// the compare-and-write and compare-and-delete steps are atomic.
fn after_unlock(app: &AppState, work: Vec<FileWork>, reply: &mut Result<Reply, UiError>) {
    if work.is_empty() {
        return;
    }
    let dir = app.journal_dir();
    let seen = journal::seen_dir(&app.state_file);
    let _io = lock(&app.journal_io);
    for work in work {
        run_work(app, &dir, &seen, work, reply);
    }
}

fn run_work(
    app: &AppState,
    dir: &Path,
    seen: &Path,
    work: FileWork,
    reply: &mut Result<Reply, UiError>,
) {
    match work {
        FileWork::Journal {
            root,
            path,
            base,
            text,
            stamp,
        } => {
            let key = journal::key(&root, &path);
            if lock(&app.tombstones)
                .get(&key)
                .is_some_and(|t| t.drops(&text, stamp))
            {
                return;
            }
            match journal::write(dir, &root, &path, base, &text, stamp) {
                Ok(true) => {
                    lock(&app.tombstones).remove(&key);
                }
                Ok(false) => {}
                Err(e) => {
                    *reply = Err(err(
                        UiErrorKind::Io,
                        format!("cannot write journal file: {e}"),
                    ));
                }
            }
        }
        FileWork::Discard { root, path } => journal::discard(dir, &root, &path),
        FileWork::Saved {
            root,
            path,
            text,
            disk,
            stamp,
        } => {
            journal::discard_if_saved(dir, &root, &path, &text, stamp);
            lock(&app.tombstones).insert(
                journal::key(&root, &path),
                journal::Tombstone {
                    stamp,
                    hash: ContentHash::of(text.as_bytes()),
                },
            );
            snapshot_seen(seen, &root, &path, disk);
        }
        FileWork::Closed { root, path, disk } => snapshot_seen(seen, &root, &path, disk),
        FileWork::Opened { root, path } => {
            if let Ok(Reply::Opened {
                text,
                hash,
                recovery,
                seen_text,
                seen_origin,
                ..
            }) = reply
            {
                if let Some(s) = journal::read(dir, &root, &path) {
                    if s.text == *text {
                        journal::discard(dir, &root, &path);
                    } else {
                        *recovery = Some(Recovery {
                            text: s.text,
                            base: s.base,
                            base_matches_disk: s.base == *hash,
                            ts: s.ts,
                        });
                    }
                }
                if let Some(s) = journal::read_seen(seen, &root, &path)
                    && s.text != *text
                {
                    *seen_text = Some(s.text);
                    // Only an origin recorded for exactly this disk content counts.
                    *seen_origin = s.origin.filter(|_| s.origin_hash == Some(*hash));
                }
            }
        }
    }
}
