//! Handling of `.yantt-displaced-*` files: the bytes an exchange-save replaced.
//!
//! They may hold an external edit that slipped in just before our save. After
//! the file settles, it is deleted if it equals the expected content, else its
//! bytes are kept as a conflict copy in `$STATE/yantt/conflicts/`.
//!
//! This works on the real filesystem only (the startup scan walks the vault with
//! `std::fs` as well), so there is no [`yantt_vault::fs::Fs`] parameter.

use crate::clock::{Civil, now_local};
use crate::state::EmitFn;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use yantt_core_types::{ContentHash, CoreEvent};
use yantt_vault::fs::{DISPLACED_PREFIX, Fs, RealFs};
use yantt_vault::settle::{RealSleeper, Settled, Sleeper, settle};

/// One displaced file to examine.
#[derive(Debug, Clone, Default)]
pub struct Job {
    /// The displaced file.
    pub path: PathBuf,
    /// Note path shown in messages.
    pub label: String,
    /// The file is deleted without a copy if its stable content has this hash.
    pub unchanged: Option<ContentHash>,
    /// The save that displaced the bytes was forced ("Keep mine").
    pub forced: bool,
    /// Client that wrote the bytes being displaced, when the app knows it.
    pub affected: Option<String>,
}

/// What a settled job did.
pub(crate) struct Outcome {
    /// The toast to show, if any.
    pub toast: Option<CoreEvent>,
    /// The conflict copy that was written, if any.
    pub copy: Option<PathBuf>,
}

/// Directory for conflict copies, next to the state file.
pub fn conflicts_dir(state_file: &Path) -> PathBuf {
    state_file
        .parent()
        .unwrap_or(Path::new("."))
        .join("conflicts")
}

/// Examines the job's file; returns the toast to show, if any.
pub(crate) fn run(
    sleeper: &dyn Sleeper,
    conflicts: &Path,
    job: &Job,
    now: Civil,
) -> Option<CoreEvent> {
    run_full(sleeper, conflicts, job, now).toast
}

/// Like [`run`], also reporting the conflict copy.
pub(crate) fn run_full(sleeper: &dyn Sleeper, conflicts: &Path, job: &Job, now: Civil) -> Outcome {
    let none = |toast| Outcome { toast, copy: None };
    let fs = RealFs;
    let nonempty = job.unchanged != Some(ContentHash::of(b""));
    match settle(&fs, &job.path, sleeper, nonempty) {
        Settled::Gone => none(None),
        Settled::Unsettled => none(Some(toast(format!(
            "An external edit to {} is still changing; it stays in {}",
            job.label,
            job.path.display()
        )))),
        Settled::Stable { bytes, hash } => {
            if job.unchanged == Some(hash) {
                // Nothing external was lost: the bytes equal what we replaced.
                let _ = fs.remove(&job.path);
                return none(None);
            }
            let stem = original_name(&job.path)
                .and_then(|n| {
                    Path::new(&n)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "note".to_owned());
            let (y, mo, d, h, mi, s) = now;
            let name = format!(
                "{stem}-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{}.md",
                &hash.to_hex()[..8]
            );
            let dest = conflicts.join(name);
            let copied = fs
                .create_dir_all(conflicts)
                .and_then(|()| fs.write_atomic(&dest, &bytes));
            match copied {
                Ok(()) => {
                    let _ = fs.remove(&job.path);
                    Outcome {
                        // Keep mine: the window already tells the user, in one toast with Undo.
                        toast: (!job.forced).then(|| {
                            toast(format!(
                                "An external edit to {} was kept in {}",
                                job.label,
                                dest.display()
                            ))
                        }),
                        copy: Some(dest),
                    }
                }
                // Never delete the only copy.
                Err(e) => none(Some(toast(format!(
                    "Could not copy the external edit to {}: {e}; it stays in {}",
                    job.label,
                    job.path.display()
                )))),
            }
        }
    }
}

fn toast(message: String) -> CoreEvent {
    CoreEvent::Toast { message }
}

/// Runs `job` on a new thread with the real sleeper and emits the toast.
#[cfg(test)]
pub fn spawn(job: Job, conflicts: PathBuf, emit: EmitFn) -> JoinHandle<()> {
    spawn_logged(job, conflicts, emit, std::sync::Weak::new())
}

/// Like [`spawn`]; a conflict copy is also entered in the change log of `app`.
pub(crate) fn spawn_logged(
    job: Job,
    conflicts: PathBuf,
    emit: EmitFn,
    app: std::sync::Weak<crate::state::AppState>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let out = run_full(&RealSleeper, &conflicts, &job, now_local());
        if let (Some(copy), Some(app)) = (&out.copy, app.upgrade()) {
            crate::changelog::record_overwritten(&app, &job, copy);
        }
        if let Some(ev) = out.toast {
            emit(ev);
        }
    })
}

/// Original note file name of `.yantt-displaced-<file>-<hex12>[-<n>]`.
pub(crate) fn original_name(displaced: &Path) -> Option<String> {
    let name = displaced.file_name()?.to_str()?;
    let rest = name.strip_prefix(DISPLACED_PREFIX)?;
    let is_hex12 = |s: &str| s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if let Some((file, hex)) = rest.rsplit_once('-')
        && is_hex12(hex)
    {
        return Some(file.to_owned());
    }
    let (head, n) = rest.rsplit_once('-')?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (file, hex) = head.rsplit_once('-')?;
    is_hex12(hex).then(|| file.to_owned())
}

/// Builds the job for a displaced file found at startup. The base is unknown, so
/// the file is kept as a conflict copy unless it equals the note's current content.
fn leftover_job(root: &Path, displaced: &Path) -> Job {
    let note = original_name(displaced).and_then(|n| displaced.parent().map(|d| d.join(n)));
    let unchanged = note
        .as_ref()
        .and_then(|n| std::fs::read(n).ok())
        .map(|b| ContentHash::of(&b));
    let shown = note.as_deref().unwrap_or(displaced);
    let label = shown
        .strip_prefix(root)
        .unwrap_or(shown)
        .display()
        .to_string();
    Job {
        path: displaced.to_path_buf(),
        label,
        unchanged,
        ..Job::default()
    }
}

const SKIP_DIRS: [&str; 2] = [".git", "node_modules"];

/// Whether `p` was last renamed or changed (ctime) no later than `t`.
fn renamed_before(p: &Path, t: std::time::SystemTime) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(m) = std::fs::symlink_metadata(p) else {
        return false;
    };
    let ctime = std::time::UNIX_EPOCH
        + std::time::Duration::new(
            u64::try_from(m.ctime()).unwrap_or(0),
            u32::try_from(m.ctime_nsec()).unwrap_or(0),
        );
    ctime <= t
}

/// Finds `.yantt-displaced-*` files below `root` (not entering hidden directories,
/// `node_modules` or symlinks).
fn find_leftovers(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            if ft.is_dir() {
                if !name.starts_with('.') && !SKIP_DIRS.contains(&name) {
                    stack.push(e.path());
                }
            } else if ft.is_file() && name.starts_with(DISPLACED_PREFIX) {
                found.push(e.path());
            }
        }
    }
    found.sort();
    found
}

/// Handles displaced files left over from an earlier run, on a new thread.
pub fn spawn_startup_scan(root: PathBuf, conflicts: PathBuf, emit: EmitFn) -> JoinHandle<()> {
    let started = std::time::SystemTime::now();
    std::thread::spawn(move || {
        // Skip files renamed after the scan started (rename updates ctime):
        // those belong to saves in flight, which clean up after themselves.
        for p in find_leftovers(&root)
            .into_iter()
            .filter(|p| renamed_before(p, started))
        {
            let job = leftover_job(&root, &p);
            if let Some(ev) = run(&RealSleeper, &conflicts, &job, now_local()) {
                emit(ev);
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn capture() -> (EmitFn, Arc<Mutex<Vec<CoreEvent>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&log);
        (Arc::new(move |e| l.lock().unwrap().push(e)), log)
    }

    fn toasts(log: &Mutex<Vec<CoreEvent>>) -> Vec<String> {
        log.lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                CoreEvent::Toast { message } => Some(message.clone()),
                _ => None,
            })
            .collect()
    }

    fn copies(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .map(|r| r.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    const DISP: &str = ".yantt-displaced-a.md-0123456789ab";

    #[test]
    fn displaced_equal_to_base_is_deleted_without_copy() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(DISP);
        std::fs::write(&p, "base\n").unwrap();
        let conflicts = d.path().join("state/conflicts");
        let (emit, log) = capture();
        let job = Job {
            path: p.clone(),
            label: "a.md".into(),
            unchanged: Some(ContentHash::of(b"base\n")),
            ..Job::default()
        };
        spawn(job, conflicts.clone(), emit).join().unwrap();
        assert!(!p.exists());
        assert!(copies(&conflicts).is_empty());
        assert!(toasts(&log).is_empty());
    }

    #[test]
    fn displaced_differing_from_base_is_copied_then_deleted() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(DISP);
        std::fs::write(&p, "external\n").unwrap();
        let conflicts = d.path().join("state/conflicts");
        let (emit, log) = capture();
        let job = Job {
            path: p.clone(),
            label: "a.md".into(),
            unchanged: Some(ContentHash::of(b"base\n")),
            ..Job::default()
        };
        spawn(job, conflicts.clone(), emit).join().unwrap();
        assert!(!p.exists());
        let c = copies(&conflicts);
        assert_eq!(c.len(), 1);
        assert_eq!(std::fs::read_to_string(&c[0]).unwrap(), "external\n");
        let name = c[0].file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("a-") && name.ends_with(".md"), "{name}");
        let t = toasts(&log);
        assert_eq!(t.len(), 1);
        assert!(t[0].starts_with("An external edit to a.md was kept in "));
        assert!(t[0].contains(name));
    }

    #[test]
    fn gone_does_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (emit, log) = capture();
        let job = Job {
            path: d.path().join(DISP),
            label: "a.md".into(),
            unchanged: None,
            ..Job::default()
        };
        spawn(job, d.path().join("c"), emit).join().unwrap();
        assert!(log.lock().unwrap().is_empty());
        assert!(copies(&d.path().join("c")).is_empty());
    }

    #[test]
    fn unsettled_keeps_file_and_toasts() {
        use std::sync::atomic::{AtomicU64, Ordering};
        struct Writer<'a>(&'a Path, AtomicU64);
        impl Sleeper for Writer<'_> {
            fn sleep(&self, _: std::time::Duration) {
                let n = self.1.fetch_add(1, Ordering::SeqCst);
                std::fs::write(self.0, format!("v{n}")).unwrap();
            }
        }
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(DISP);
        std::fs::write(&p, "v").unwrap();
        let job = Job {
            path: p.clone(),
            label: "a.md".into(),
            unchanged: None,
            ..Job::default()
        };
        let ev = run(
            &Writer(&p, AtomicU64::new(0)),
            &d.path().join("c"),
            &job,
            (2026, 1, 2, 3, 4, 5),
        );
        assert!(p.exists());
        assert!(matches!(ev, Some(CoreEvent::Toast { .. })));
        assert!(copies(&d.path().join("c")).is_empty());
    }

    #[test]
    fn copy_name_has_stem_timestamp_and_hash() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(".yantt-displaced-my note.md-0123456789ab-2");
        std::fs::write(&p, "x").unwrap();
        let job = Job {
            path: p,
            label: "my note.md".into(),
            unchanged: None,
            ..Job::default()
        };
        run(
            &yantt_vault::settle::RealSleeper,
            &d.path().join("c"),
            &job,
            (2026, 1, 2, 3, 4, 5),
        );
        let c = copies(&d.path().join("c"));
        let hex = &ContentHash::of(b"x").to_hex()[..8];
        assert_eq!(
            c[0].file_name().unwrap().to_str().unwrap(),
            format!("my note-20260102-030405-{hex}.md")
        );
    }

    #[test]
    fn original_name_parsing() {
        let n = |s: &str| original_name(Path::new(s));
        assert_eq!(
            n(".yantt-displaced-a.md-0123456789ab").as_deref(),
            Some("a.md")
        );
        assert_eq!(
            n(".yantt-displaced-a-b.md-0123456789ab-3").as_deref(),
            Some("a-b.md")
        );
        assert_eq!(n(".yantt-displaced-a.md-xyz"), None);
        assert_eq!(n("plain.md"), None);
    }

    #[test]
    fn startup_scan_handles_leftovers() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("vault");
        std::fs::create_dir_all(v.join("sub")).unwrap();
        std::fs::create_dir_all(v.join(".git")).unwrap();
        std::fs::create_dir_all(v.join("node_modules")).unwrap();
        // Equal to the note's current content: deleted silently.
        std::fs::write(v.join("sub/a.md"), "same").unwrap();
        let same = v.join("sub/.yantt-displaced-a.md-0123456789ab");
        std::fs::write(&same, "same").unwrap();
        // Differs: conflict copy.
        std::fs::write(v.join("b.md"), "current").unwrap();
        let diff = v.join(".yantt-displaced-b.md-0123456789ab");
        std::fs::write(&diff, "lost edit").unwrap();
        // Unparsable name: conflict copy.
        let odd = v.join(".yantt-displaced-weird");
        std::fs::write(&odd, "odd").unwrap();
        // Skipped locations.
        let git = v.join(".git/.yantt-displaced-c.md-0123456789ab");
        std::fs::write(&git, "g").unwrap();
        let nm = v.join("node_modules/.yantt-displaced-c.md-0123456789ab");
        std::fs::write(&nm, "n").unwrap();
        let conflicts = d.path().join("state/conflicts");
        let (emit, log) = capture();
        spawn_startup_scan(v.clone(), conflicts.clone(), emit)
            .join()
            .unwrap();
        assert!(!same.exists() && !diff.exists() && !odd.exists());
        assert!(git.exists() && nm.exists());
        let mut contents: Vec<String> = copies(&conflicts)
            .iter()
            .map(|c| std::fs::read_to_string(c).unwrap())
            .collect();
        contents.sort();
        assert_eq!(contents, ["lost edit", "odd"]);
        let t = toasts(&log);
        assert_eq!(t.len(), 2);
        assert!(
            t.iter()
                .any(|m| m.contains("An external edit to b.md was kept in"))
        );
    }
}
