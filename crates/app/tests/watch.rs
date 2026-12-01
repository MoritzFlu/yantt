//! Real-filesystem tests of the watcher: real tempdir, real `notify`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yantt_app::dispatch::dispatch;
use yantt_app::state::AppState;
use yantt_core_types::{Cmd, ContentHash, CoreEvent, DocId, Reply, VaultPath};

struct Fx {
    _dir: tempfile::TempDir,
    state_dir: PathBuf,
    root: PathBuf,
    app: Arc<AppState>,
    /// Events with the monotonic time at which the emit closure received them.
    log: Arc<Mutex<Vec<(Instant, CoreEvent)>>>,
}

fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let state_dir = dir.path().join("state");
    let app = AppState::isolated(state_dir.join("state.json"));
    let log = Arc::new(Mutex::new(Vec::new()));
    let l = Arc::clone(&log);
    app.set_emit(Arc::new(move |e| {
        l.lock().unwrap().push((Instant::now(), e))
    }));
    let vault = dir.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    dispatch(
        &app,
        Cmd::OpenVault {
            path: vault.display().to_string(),
        },
    )
    .unwrap();
    let root = vault.canonicalize().unwrap();
    Fx {
        _dir: dir,
        state_dir,
        root,
        app,
        log,
    }
}

fn vp(s: &str) -> VaultPath {
    VaultPath::from_rel(s).unwrap()
}

impl Fx {
    fn open(&self, name: &str) -> (DocId, ContentHash) {
        match dispatch(&self.app, Cmd::Open { path: vp(name) }).unwrap() {
            Reply::Opened { id, hash, .. } => (id, hash),
            r => panic!("unexpected {r:?}"),
        }
    }

    fn save(&self, id: DocId, version: u64, base: ContentHash, text: &str, force: bool) -> Reply {
        dispatch(
            &self.app,
            Cmd::Save {
                id,
                version,
                base,
                force,
                text: text.to_owned(),
            },
        )
        .unwrap()
    }

    fn events(&self) -> Vec<CoreEvent> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|(_, e)| e.clone())
            .collect()
    }

    /// Waits until an event matching `pred` was emitted; returns it.
    fn wait(&self, what: &str, pred: impl Fn(&CoreEvent) -> bool) -> CoreEvent {
        self.wait_stamped(what, pred).1
    }

    /// Like `wait`, with the time the event was emitted.
    fn wait_stamped(&self, what: &str, pred: impl Fn(&CoreEvent) -> bool) -> (Instant, CoreEvent) {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if let Some(e) = self
                .log
                .lock()
                .unwrap()
                .iter()
                .find(|(_, e)| pred(e))
                .cloned()
            {
                return e;
            }
            assert!(
                Instant::now() < deadline,
                "timeout waiting for {what}; events: {:?}",
                self.events()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn changed(&self, id: DocId) -> Vec<(ContentHash, Option<String>)> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                CoreEvent::DocChanged {
                    id: i, hash, text, ..
                } if i == id => Some((hash, text)),
                _ => None,
            })
            .collect()
    }
}

fn write_note(root: &Path, name: &str, text: &str) {
    std::fs::write(root.join(name), text).unwrap();
}

/// Atomic external write: temp file in the same directory, renamed over `name`.
/// Returns the time just before the rename.
fn rename_over(root: &Path, name: &str, text: &str, tmp: &str) -> Instant {
    let t = root.join(tmp);
    std::fs::write(&t, text).unwrap();
    let before = Instant::now();
    std::fs::rename(&t, root.join(name)).unwrap();
    before
}

/// Sleeps until `t`. Negative ("no event") windows are measured against monotonic
/// timestamps taken at the action, not against the length of one `sleep` call.
fn sleep_until(t: Instant) {
    while let Some(left) = t.checked_duration_since(Instant::now()) {
        std::thread::sleep(left);
    }
}

/// One run of the latency scenario: time from just before the rename to the moment
/// the event reached the emit closure.
fn rename_over_latency() -> Duration {
    let f = fx();
    write_note(&f.root, "a.md", "one\n");
    let (id, _) = f.open("a.md");
    let t0 = rename_over(&f.root, "a.md", "two\n", "a.md.ext");
    let (t1, e) = f.wait_stamped(
        "DocChanged",
        |e| matches!(e, CoreEvent::DocChanged { id: i, .. } if *i == id),
    );
    assert!(matches!(e, CoreEvent::DocChanged { hash, text, .. }
        if hash == ContentHash::of(b"two\n") && text.as_deref() == Some("two\n")));
    t1.duration_since(t0)
}

/// The 1 s bound of invariant 7 is hard. The only allowance: if the first attempt
/// misses it, the whole scenario runs once more with a fresh watcher, because the
/// first debouncer on a loaded machine can start its thread late; the second attempt
/// must meet the bound.
#[test]
fn external_rename_over_is_reported_within_one_second() {
    let bound = Duration::from_secs(1);
    let first = rename_over_latency();
    eprintln!("rename-over to DocChanged: {first:?}");
    if first >= bound {
        let second = rename_over_latency();
        eprintln!("retry: {second:?}");
        assert!(second < bound, "took {first:?}, then {second:?}");
    }
}

#[test]
fn in_place_write_in_chunks_reports_only_the_final_content() {
    let f = fx();
    write_note(&f.root, "a.md", "one\n");
    let (id, _) = f.open("a.md");
    let p = f.root.join("a.md");
    let mut file = std::fs::File::create(&p).unwrap(); // truncates
    for chunk in ["alpha\n", "beta\n", "gamma\n"] {
        file.write_all(chunk.as_bytes()).unwrap();
        file.flush().unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(file);
    let done = Instant::now();
    let fin = "alpha\nbeta\ngamma\n";
    f.wait(
        "DocChanged",
        |e| matches!(e, CoreEvent::DocChanged { id: i, .. } if *i == id),
    );
    // Any further (wrong) report would come within this window after the last write.
    sleep_until(done + Duration::from_millis(600));
    let all = f.changed(id);
    assert!(!all.is_empty());
    for (h, t) in &all {
        assert_eq!(t.as_deref(), Some(fin), "partial content reported");
        assert_eq!(*h, ContentHash::of(fin.as_bytes()));
    }
}

#[test]
fn own_save_is_not_reported() {
    let f = fx();
    write_note(&f.root, "a.md", "one\n");
    let (id, base) = f.open("a.md");
    let r = f.save(id, 1, base, "mine\n", false);
    let saved = Instant::now();
    assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
    sleep_until(saved + Duration::from_millis(1000));
    assert!(f.changed(id).is_empty(), "echo shown: {:?}", f.events());
    assert_eq!(std::fs::read(f.root.join("a.md")).unwrap(), b"mine\n");
}

#[test]
fn external_delete_then_recreate() {
    let f = fx();
    write_note(&f.root, "a.md", "one\n");
    let (id, _) = f.open("a.md");
    std::fs::remove_file(f.root.join("a.md")).unwrap();
    f.wait(
        "DocMissing",
        |e| matches!(e, CoreEvent::DocMissing { id: i } if *i == id),
    );
    write_note(&f.root, "a.md", "back\n");
    let e = f.wait(
        "DocChanged",
        |e| matches!(e, CoreEvent::DocChanged { id: i, .. } if *i == id),
    );
    assert!(matches!(e, CoreEvent::DocChanged { text, .. } if text.as_deref() == Some("back\n")));
}

#[test]
fn rename_to_other_name_moves_and_later_save_writes_new_path() {
    let f = fx();
    write_note(&f.root, "a.md", "one\n");
    let (id, base) = f.open("a.md");
    std::fs::rename(f.root.join("a.md"), f.root.join("b.md")).unwrap();
    let e = f.wait(
        "DocMoved",
        |e| matches!(e, CoreEvent::DocMoved { id: i, .. } if *i == id),
    );
    assert!(matches!(e, CoreEvent::DocMoved { path, .. } if path.as_str() == "b.md"));
    let r = f.save(id, 1, base, "new\n", false);
    assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
    assert_eq!(std::fs::read(f.root.join("b.md")).unwrap(), b"new\n");
    assert!(!f.root.join("a.md").exists());
    assert!(f.changed(id).is_empty());
}

#[test]
fn external_directory_rename_moves_open_notes() {
    let f = fx();
    std::fs::create_dir_all(f.root.join("old")).unwrap();
    write_note(&f.root, "old/a.md", "one\n");
    let (id, base) = f.open("old/a.md");
    std::fs::rename(f.root.join("old"), f.root.join("new")).unwrap();
    let e = f.wait(
        "DocMoved",
        |e| matches!(e, CoreEvent::DocMoved { id: i, .. } if *i == id),
    );
    assert!(matches!(e, CoreEvent::DocMoved { path, .. } if path.as_str() == "new/a.md"));
    let r = f.save(id, 1, base, "new\n", false);
    assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
    assert_eq!(std::fs::read(f.root.join("new/a.md")).unwrap(), b"new\n");
}

#[test]
fn in_app_folder_move_moves_open_notes() {
    let f = fx();
    std::fs::create_dir_all(f.root.join("old")).unwrap();
    write_note(&f.root, "old/a.md", "one\n");
    let (id, _) = f.open("old/a.md");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let r = dispatch(
            &f.app,
            Cmd::MoveDir {
                from: vp("old"),
                to: vp("new"),
            },
        );
        match r {
            Ok(Reply::FolderMoved { .. }) => break,
            Err(e) if Instant::now() < deadline && format!("{e:?}").contains("Busy") => {
                std::thread::sleep(Duration::from_millis(20));
            }
            r => panic!("move failed: {r:?}"),
        }
    }
    let e = f.wait(
        "DocMoved",
        |e| matches!(e, CoreEvent::DocMoved { id: i, .. } if *i == id),
    );
    assert!(matches!(e, CoreEvent::DocMoved { path, .. } if path.as_str() == "new/a.md"));
}

#[test]
fn core_move_of_open_dirty_note_retargets_rekeys_journal_and_saves_new_path() {
    let f = fx();
    write_note(&f.root, "inbox/a.md", "one\n");
    std::fs::create_dir_all(f.root.join("ideas")).unwrap();
    let (id, base) = f.open("inbox/a.md");
    let r = dispatch(
        &f.app,
        Cmd::Journal {
            id,
            base,
            text: "typed".into(),
            version: 1,
        },
    )
    .unwrap();
    assert!(matches!(r, Reply::Ok), "{r:?}");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let r = dispatch(
            &f.app,
            Cmd::Move {
                from: vp("inbox/a.md"),
                to: vp("ideas/a.md"),
                expect: Some(base),
            },
        );
        match r {
            Ok(Reply::Moved { .. }) => break,
            Err(e) if Instant::now() < deadline && format!("{e:?}").contains("Busy") => {
                std::thread::sleep(Duration::from_millis(20));
            }
            r => panic!("move failed: {r:?}"),
        }
    }
    let e = f.wait(
        "DocMoved",
        |e| matches!(e, CoreEvent::DocMoved { id: i, .. } if *i == id),
    );
    assert!(matches!(e, CoreEvent::DocMoved { path, .. } if path.as_str() == "ideas/a.md"));
    let files: Vec<String> = std::fs::read_dir(f.app.journal_dir())
        .unwrap()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .collect();
    assert_eq!(files.len(), 1, "exactly one journal file after the move");
    assert!(
        files[0].contains("ideas/a.md") && files[0].contains("typed"),
        "{}",
        files[0]
    );
    assert!(!files[0].contains("inbox/a.md"), "{}", files[0]);
    let r = f.save(id, 2, base, "new\n", false);
    assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
    assert_eq!(std::fs::read(f.root.join("ideas/a.md")).unwrap(), b"new\n");
    assert!(!f.root.join("inbox/a.md").exists());
}

fn names(dir: &Path, prefix: &str) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(prefix))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn racing_agent_and_saves_never_lose_an_external_text() {
    let f = fx();
    write_note(&f.root, "a.md", "agent-init\n");
    let (id, base0) = f.open("a.md");
    let root = f.root.clone();
    let agent = std::thread::spawn(move || {
        // (text, replaced_by): what the agent found on disk instead of its own last
        // text just before writing the next one, if anything.
        let mut written: Vec<(String, Option<Vec<u8>>)> = vec![("agent-init\n".to_owned(), None)];
        for n in 0..50 {
            let text = format!("agent-{n}\n");
            let cur = std::fs::read(root.join("a.md")).unwrap_or_default();
            if let Some(last) = written.last_mut() {
                last.1 = (cur != last.0.as_bytes()).then_some(cur);
            }
            rename_over(&root, "a.md", &text, ".agent-tmp");
            written.push((text, None));
            std::thread::sleep(Duration::from_millis(2));
        }
        written
    });

    let mut base = base0;
    let mut bases: Vec<ContentHash> = Vec::new();
    let mut saves: Vec<(ContentHash, String)> = Vec::new(); // (base, text) of successful saves
    let mut conflicted: Vec<String> = Vec::new(); // texts of saves answered with Conflict
    for i in 1..=50u64 {
        let text = format!("user-{i}\n");
        match f.save(id, i, base, &text, false) {
            Reply::Saved { hash, .. } => {
                bases.push(base);
                saves.push((base, text));
                base = hash;
            }
            Reply::Conflict { disk, .. } => {
                conflicted.push(text);
                base = disk;
            }
            r => panic!("unexpected {r:?}"),
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let written = agent.join().unwrap();
    eprintln!(
        "race: {} saved, {} conflicts",
        saves.len(),
        50 - saves.len()
    );
    // Let displaced-file jobs and the watcher finish.
    let deadline = Instant::now() + Duration::from_secs(4);
    while !names(&f.root, ".yantt-displaced-").is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(500));

    let disk = std::fs::read(f.root.join("a.md")).unwrap();
    let last_agent = &written.last().unwrap().0;
    let last_hash = ContentHash::of(last_agent.as_bytes());
    let disk_ok = disk == last_agent.as_bytes()
        // Under load our loop outlasts the agent: saves after its last write are fine
        // once one of them was based on that write.
        || (bases.contains(&last_hash)
            && saves.last().is_some_and(|(_, t)| t.as_bytes() == disk.as_slice()));
    assert!(disk_ok, "final disk {:?}", String::from_utf8_lossy(&disk));

    // Invariant 6: an agent text replaced by one of our saves is on disk, was the
    // base of a successful save, or is in a conflict copy. A conflicted save puts our
    // bytes on disk only between its exchange and its undo, which restores the agent's
    // text: if the agent saw such bytes, the text it then overwrote was its own.
    let conflicts = f.state_dir.join("conflicts");
    let copies: Vec<Vec<u8>> = std::fs::read_dir(&conflicts)
        .map(|r| {
            r.flatten()
                .filter_map(|e| std::fs::read(e.path()).ok())
                .collect()
        })
        .unwrap_or_default();
    for (text, replaced_by) in &written {
        let Some(by) = replaced_by else { continue };
        if conflicted.iter().any(|t| t.as_bytes() == by.as_slice()) {
            continue;
        }
        let h = ContentHash::of(text.as_bytes());
        assert!(
            disk == text.as_bytes()
                || bases.contains(&h)
                || copies.iter().any(|c| c == text.as_bytes()),
            "agent text {text:?} was lost"
        );
    }
    // Invariant 7: our own text is never shown as an external change.
    for (_, t) in f.changed(id) {
        assert!(
            !t.as_deref().unwrap_or("").starts_with("user-"),
            "echo reported: {t:?}"
        );
    }
    assert!(
        names(&f.root, ".yantt-tmp-").is_empty(),
        "leftover temp files"
    );
    assert!(names(&f.root, ".agent-tmp").is_empty());
    assert!(names(&f.root, ".yantt-displaced-").is_empty());
}
