//! Integration tests of the git module with temp repositories and bare remotes.
//! Every git runs in the sandbox of `yantt_vcs::test_util` (no user config, no
//! network, fixed identity).

use super::*;
use std::sync::Mutex;
use yantt_core_types::OriginKind;
use yantt_vault::DiskState;
use yantt_vcs::run::Kind as K;
use yantt_vcs::test_util::Sandbox;

type Log = Arc<Mutex<Vec<CoreEvent>>>;

struct Fx {
    sb: Arc<Sandbox>,
    app: Arc<AppState>,
    log: Log,
    vault: PathBuf,
    remote: String,
}

fn vp(s: &str) -> VaultPath {
    VaultPath::from_rel(s).unwrap()
}

fn app_in(sb: &Arc<Sandbox>, respond_to_flush: bool) -> (Arc<AppState>, Log) {
    let app = AppState::isolated(sb.dir.path().join("state/state.json"));
    let log: Log = Arc::default();
    let (l, weak) = (Arc::clone(&log), Arc::downgrade(&app));
    app.set_emit(Arc::new(move |e| {
        if let CoreEvent::GitFlushRequest { id, .. } = &e
            && respond_to_flush
            && let Some(a) = weak.upgrade()
        {
            crate::dispatch::dispatch(&a, Cmd::GitFlushDone { id: *id }).unwrap();
        }
        l.lock().unwrap().push(e);
    }));
    let s = Arc::clone(sb);
    app.git
        .set_factory(Some(Arc::new(move |p: &Path| s.git(p))));
    app.set_runtime_dir(None);
    (app, log)
}

fn commit_push(r: &Repo, file: &str, text: &str, msg: &str) {
    // Catch up with what others pushed (fails harmlessly on an empty remote).
    let _ = r.git().exec(&["pull", "-q", "--ff-only"], K::Network, None);
    std::fs::write(r.git().path().join(file), text).unwrap();
    r.commit_all(msg, false).unwrap().unwrap();
    r.git()
        .run(&["push", "-u", "origin", "HEAD"], K::Network, None)
        .unwrap();
}

impl Fx {
    /// A vault that is a clone of a bare remote holding `a.md`, opened in the app.
    fn backup(respond_to_flush: bool) -> (Self, Repo) {
        let sb = Arc::new(Sandbox::new());
        let remote = sb.bare("remote.git");
        let first = sb.clone_of(&remote, "first");
        commit_push(&first, "a.md", "one\ntwo\nthree\n", "init");
        let vault = sb.dir.path().join("vault");
        sb.git(sb.dir.path())
            .run(
                &["clone", "-q", &remote, &vault.display().to_string()],
                K::Local,
                None,
            )
            .unwrap();
        let r = Repo::new(sb.git(&vault));
        r.git()
            .run(&["config", "user.name", "T"], K::Local, None)
            .unwrap();
        r.git()
            .run(&["config", "user.email", "t@example.com"], K::Local, None)
            .unwrap();
        let (app, log) = app_in(&sb, respond_to_flush);
        let fx = Self {
            vault: vault.canonicalize().unwrap(),
            sb,
            app,
            log,
            remote,
        };
        fx.dispatch(Cmd::OpenVault {
            path: vault.display().to_string(),
        })
        .unwrap();
        fx.dispatch(Cmd::GitEnableBackup).unwrap();
        // The vault's own scaffolding (templates, ...) is not part of these tests.
        r.git().run(&["add", "-A"], K::Local, None).unwrap();
        r.commit_all("scaffolding", false).unwrap();
        r.git().run(&["push"], K::Network, None).unwrap();
        (fx, first)
    }

    fn dispatch(&self, c: Cmd) -> Result<Reply, UiError> {
        crate::dispatch::dispatch(&self.app, c)
    }

    fn repo(&self) -> Repo {
        Repo::new(self.sb.git(&self.vault))
    }

    fn remote_git(&self) -> Git {
        self.sb.git(&self.sb.dir.path().join("remote.git"))
    }

    fn remote_log(&self) -> Vec<String> {
        self.remote_git()
            .run_text(&["log", "--format=%s"], K::Local)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn open(&self, name: &str) -> (DocId, ContentHash) {
        match self.dispatch(Cmd::Open { path: vp(name) }).unwrap() {
            Reply::Opened { id, hash, .. } => (id, hash),
            r => panic!("{r:?}"),
        }
    }

    fn events(&self) -> Vec<CoreEvent> {
        self.log.lock().unwrap().clone()
    }

    fn repos(&self) -> Vec<GitRepoState> {
        match self.dispatch(Cmd::GitStatus).unwrap() {
            Reply::GitStatus { repos } => repos,
            r => panic!("{r:?}"),
        }
    }

    fn state_of(&self, id: DocId) -> DiskState {
        lock(&self.app.inner)
            .vault
            .as_ref()
            .unwrap()
            .doc(id)
            .unwrap()
            .state
    }
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

/// A conflict between the vault's local commit and a remote commit on `a.md`.
fn make_conflict(fx: &Fx, first: &Repo) {
    let r = fx.repo();
    std::fs::write(fx.vault.join("a.md"), "one\nLOCAL\nthree\n").unwrap();
    r.commit_all("local", false).unwrap().unwrap();
    commit_push(first, "a.md", "one\nREMOTE\nthree\n", "remote");
}

#[test]
fn backup_commits_and_pushes_after_idle_only() {
    let (fx, _) = Fx::backup(false);
    std::fs::write(fx.vault.join("a.md"), "one\nchanged\nthree\n").unwrap();
    let before = fx.remote_log();
    let t0 = Instant::now();
    note_activity(&fx.app);
    // Not idle yet: nothing happens.
    tick(&fx.app, t0 + Duration::from_secs(60));
    assert_eq!(fx.remote_log(), before);
    // Idle for more than five minutes (fake clock).
    tick(&fx.app, t0 + IDLE + Duration::from_secs(5));
    let log = fx.remote_log();
    assert_eq!(log.len(), before.len() + 1);
    assert!(log[0].starts_with("yantt: backup 20"), "{}", log[0]);
    let st = fx.repo().status().unwrap();
    assert!(st.is_clean() && st.ahead == 0, "{st:?}");
    // Once per idle period.
    std::fs::write(fx.vault.join("a.md"), "again\n").unwrap();
    tick(&fx.app, t0 + IDLE * 2);
    assert_eq!(fx.remote_log().len(), before.len() + 1);
    note_activity(&fx.app);
    tick(&fx.app, Instant::now() + IDLE + Duration::from_secs(5));
    assert_eq!(fx.remote_log().len(), before.len() + 2);
}

#[test]
fn backup_waits_for_dirty_documents() {
    let (fx, _) = Fx::backup(true);
    let (id, base) = fx.open("a.md");
    fx.dispatch(Cmd::Journal {
        id,
        base,
        text: "typed\n".into(),
        version: 1,
    })
    .unwrap();
    let before = fx.remote_log();
    tick(&fx.app, Instant::now() + IDLE * 2);
    assert_eq!(
        fx.remote_log(),
        before,
        "an unsaved document keeps the backup back"
    );
}

/// Invariant 17: a shared repository is only fetched, never committed or pushed.
#[test]
fn shared_repo_is_never_committed_or_pushed_automatically() {
    let sb = Arc::new(Sandbox::new());
    let remote = sb.bare("remote.git");
    let first = sb.clone_of(&remote, "first");
    commit_push(&first, "f.txt", "x\n", "init");
    let vault = sb.dir.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    let thesis = vault.join("thesis");
    sb.git(sb.dir.path())
        .run(
            &["clone", "-q", &remote, &thesis.display().to_string()],
            K::Local,
            None,
        )
        .unwrap();
    let r = Repo::new(sb.git(&thesis));
    r.git()
        .run(&["config", "user.name", "T"], K::Local, None)
        .unwrap();
    r.git()
        .run(&["config", "user.email", "t@e.x"], K::Local, None)
        .unwrap();
    // One unpushed commit and one uncommitted change.
    std::fs::write(thesis.join("g.txt"), "g\n").unwrap();
    r.commit_all("local", false).unwrap().unwrap();
    std::fs::write(thesis.join("f.txt"), "dirty\n").unwrap();
    std::fs::write(
        vault.join(".notes.toml"),
        "[[repo]]\npath = \"thesis\"\nmode = \"shared\"\n",
    )
    .unwrap();
    let (app, log) = app_in(&sb, false);
    crate::dispatch::dispatch(
        &app,
        Cmd::OpenVault {
            path: vault.display().to_string(),
        },
    )
    .unwrap();
    let head = r.git().run_text(&["rev-parse", "HEAD"], K::Local).unwrap();
    let remote_head = sb
        .git(&sb.dir.path().join("remote.git"))
        .run_text(&["rev-parse", "HEAD"], K::Local)
        .unwrap();
    reload_map(&app);
    note_activity(&app);
    let t0 = Instant::now();
    for i in 0..6u64 {
        tick(&app, t0 + IDLE * 3 + Duration::from_secs(i * 600));
    }
    assert_eq!(
        r.git().run_text(&["rev-parse", "HEAD"], K::Local).unwrap(),
        head
    );
    assert_eq!(
        sb.git(&sb.dir.path().join("remote.git"))
            .run_text(&["rev-parse", "HEAD"], K::Local)
            .unwrap(),
        remote_head
    );
    // The app's temporary and displaced files are excluded in the nested repo.
    std::fs::write(thesis.join(".yantt-displaced-f.txt-0123456789ab"), "old\n").unwrap();
    std::fs::write(thesis.join(".yantt-tmp-1"), "t\n").unwrap();
    refresh_status(&app);
    let st = lock(&app.git.st).states();
    assert!(
        st[0].files.iter().all(|f| !f.path.contains(".yantt-")),
        "{st:?}"
    );
    assert_eq!(st.len(), 1);
    assert_eq!(
        (st[0].mode, st[0].ahead),
        (yantt_core_types::GitMode::Shared, 1)
    );
    assert!(st[0].files.iter().any(|f| f.path == "f.txt"), "{st:?}");
    assert!(
        !log.lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, CoreEvent::GitFlushRequest { .. })),
        "shared repos are not operated on by the scheduler"
    );
}

#[test]
fn ff_pull_updates_an_open_document_with_origin_git() {
    let (fx, first) = Fx::backup(true);
    let (id, _) = fx.open("a.md");
    commit_push(&first, "a.md", "one\nremote\nthree\n", "remote edit");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    assert_eq!(read(&fx.vault.join("a.md")), "one\nremote\nthree\n");
    let ev = fx.events();
    assert!(
        ev.iter()
            .any(|e| matches!(e, CoreEvent::GitFlushRequest { root, .. } if root.is_empty())),
        "dirty documents are flushed first"
    );
    let ch = ev.iter().find_map(|e| match e {
        CoreEvent::DocChanged {
            id: i,
            text,
            origin,
            ..
        } if *i == id => Some((text.clone(), origin.clone())),
        _ => None,
    });
    let (text, origin) = ch.expect("DocChanged");
    assert_eq!(text.as_deref(), Some("one\nremote\nthree\n"));
    assert_eq!(
        (origin.kind, origin.op.as_deref()),
        (OriginKind::Git, Some("pull"))
    );
    assert!(matches!(fx.state_of(id), DiskState::Present { .. }));
    assert!(!fx.repos()[0].busy);
}

#[test]
fn conflicting_pull_marks_documents_journals_and_completes_with_two_parents() {
    let (fx, first) = Fx::backup(true);
    make_conflict(&fx, &first);
    let (id, _) = fx.open("a.md");
    // A manual pull of a backup repo merges (and may stop at conflicts).
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    let disk = read(&fx.vault.join("a.md"));
    assert!(
        disk.contains("<<<<<<<") && disk.contains("|||||||") && disk.contains(">>>>>>>"),
        "{disk}"
    );
    let repos = fx.repos();
    assert_eq!(repos[0].conflicts, ["a.md"]);
    assert!(repos[0].merging);
    assert!(matches!(fx.state_of(id), DiskState::Markers { .. }));
    // The local text survives in the journal; the remote text in the conflicts dir.
    let j = crate::journal::read(&fx.app.journal_dir(), &fx.vault, &vp("a.md")).unwrap();
    assert_eq!(j.text, "one\nLOCAL\nthree\n");
    let theirs: Vec<_> = std::fs::read_dir(fx.app.conflicts_dir())
        .unwrap()
        .flatten()
        .collect();
    assert!(
        theirs
            .iter()
            .any(|e| read(&e.path()) == "one\nREMOTE\nthree\n"),
        "remote text kept"
    );
    let ev = fx.events();
    assert!(ev.iter().any(|e| matches!(e,
        CoreEvent::DocChanged { origin, text, .. }
            if origin.op.as_deref() == Some("merge") && origin.kind == OriginKind::Git
                && text.as_deref().is_some_and(|t| t.contains("<<<<<<<")))));
    // Saves are allowed while markers are present (the user edits them away).
    let hash = ContentHash::of(disk.as_bytes());
    let r = fx
        .dispatch(Cmd::Save {
            id,
            version: 1,
            base: hash,
            force: false,
            text: "one\nBOTH\nthree\n".into(),
        })
        .unwrap();
    assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
    assert!(matches!(fx.state_of(id), DiskState::Markers { .. }));
    // Markers left: refused. Resolved text: accepted.
    std::fs::write(fx.vault.join("a.md"), "<<<<<<< x\nzz\n=======\n").unwrap();
    let e = fx
        .dispatch(Cmd::GitMarkResolved {
            root: String::new(),
            path: "a.md".into(),
        })
        .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::Git);
    assert!(
        e.message.contains("conflict markers remain"),
        "{}",
        e.message
    );
    std::fs::write(fx.vault.join("a.md"), "one\nBOTH\nthree\n").unwrap();
    fx.dispatch(Cmd::GitMarkResolved {
        root: String::new(),
        path: "a.md".into(),
    })
    .unwrap();
    assert!(matches!(fx.state_of(id), DiskState::Present { .. }));
    assert!(fx.repos()[0].conflicts.is_empty());
    fx.dispatch(Cmd::GitCompleteMerge {
        root: String::new(),
        message: "Merge origin/main".into(),
    })
    .unwrap();
    let parents = fx
        .repo()
        .git()
        .run_text(&["rev-list", "--parents", "-n1", "HEAD"], K::Local)
        .unwrap();
    assert_eq!(parents.split(' ').count(), 3, "two parents: {parents}");
    assert_eq!(read(&fx.vault.join("a.md")), "one\nBOTH\nthree\n");
    assert!(!fx.repos()[0].merging);
    // The recovery journal of the conflict is gone.
    assert!(crate::journal::read(&fx.app.journal_dir(), &fx.vault, &vp("a.md")).is_none());
}

#[test]
fn abort_restores_the_local_text() {
    let (fx, first) = Fx::backup(true);
    make_conflict(&fx, &first);
    let (id, _) = fx.open("a.md");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    assert!(fx.repos()[0].merging);
    fx.dispatch(Cmd::GitAbortMerge {
        root: String::new(),
    })
    .unwrap();
    assert_eq!(read(&fx.vault.join("a.md")), "one\nLOCAL\nthree\n");
    assert!(!fx.repos()[0].merging);
    assert!(matches!(fx.state_of(id), DiskState::Present { .. }));
    assert!(fx.events().iter().any(|e| matches!(e,
        CoreEvent::DocChanged { text, origin, .. }
            if text.as_deref() == Some("one\nLOCAL\nthree\n") && origin.op.as_deref() == Some("abort"))));
}

#[test]
fn clean_merge_of_a_backup_repo_is_committed_with_two_parents() {
    let (fx, first) = Fx::backup(true);
    std::fs::write(fx.vault.join("b.md"), "b\n").unwrap();
    fx.repo().commit_all("local b", false).unwrap().unwrap();
    commit_push(&first, "c.md", "c\n", "remote c");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    let parents = fx
        .repo()
        .git()
        .run_text(&["rev-list", "--parents", "-n1", "HEAD"], K::Local)
        .unwrap();
    assert_eq!(parents.split(' ').count(), 3);
    assert!(fx.vault.join("c.md").exists() && fx.vault.join("b.md").exists());
}

#[test]
fn save_during_an_operation_is_queued_and_lands_after() {
    let (fx, _) = Fx::backup(true);
    let (id, base) = fx.open("a.md");
    // Hold the repository as an operation does.
    set_phase(&fx.app, "", Phase::Run);
    let r = fx
        .dispatch(Cmd::Save {
            id,
            version: 1,
            base,
            force: false,
            text: "queued text\n".into(),
        })
        .unwrap();
    assert!(matches!(r, Reply::SaveQueued { version: 1, .. }), "{r:?}");
    assert_eq!(
        read(&fx.vault.join("a.md")),
        "one\ntwo\nthree\n",
        "not written yet"
    );
    let j = crate::journal::read(&fx.app.journal_dir(), &fx.vault, &vp("a.md")).unwrap();
    assert_eq!(j.text, "queued text\n", "the journal holds the text");
    // Events under the repository are deferred while it is held.
    let deferred = defer_events(
        &fx.app,
        &fx.vault,
        &[WatchEvent::Changed(fx.vault.join("a.md"))],
    );
    assert!(deferred.is_empty());
    let (repo, spec, _) = repo_of(&fx.app, "").unwrap();
    release(&fx.app, "", &spec, &repo, "pull", &[]);
    assert_eq!(read(&fx.vault.join("a.md")), "queued text\n");
    assert!(fx.events().iter().any(|e| matches!(
        e,
        CoreEvent::SaveReplayed {
            outcome: ReplayOutcome::Saved,
            version: 1,
            ..
        }
    )));
    // The gate is open again.
    let r = fx
        .dispatch(Cmd::Save {
            id,
            version: 2,
            base: ContentHash::of(b"queued text\n"),
            force: false,
            text: "next\n".into(),
        })
        .unwrap();
    assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
}

#[test]
fn queued_save_that_hits_changed_disk_is_a_conflict_and_stays_journaled() {
    let (fx, first) = Fx::backup(true);
    let (id, base) = fx.open("a.md");
    set_phase(&fx.app, "", Phase::Run);
    fx.dispatch(Cmd::Save {
        id,
        version: 1,
        base,
        force: false,
        text: "mine\n".into(),
    })
    .unwrap();
    commit_push(&first, "a.md", "theirs\n", "remote");
    let (repo, spec, _) = repo_of(&fx.app, "").unwrap();
    repo.pull().unwrap();
    release(&fx.app, "", &spec, &repo, "pull", &[]);
    assert_eq!(read(&fx.vault.join("a.md")), "theirs\n");
    assert!(fx.events().iter().any(|e| matches!(
        e,
        CoreEvent::SaveReplayed {
            outcome: ReplayOutcome::Conflict,
            ..
        }
    )));
    let j = crate::journal::read(&fx.app.journal_dir(), &fx.vault, &vp("a.md")).unwrap();
    assert_eq!(j.text, "mine\n");
}

#[test]
fn dirty_shared_repo_refuses_pull_with_commit_first() {
    let sb = Arc::new(Sandbox::new());
    let remote = sb.bare("remote.git");
    let first = sb.clone_of(&remote, "first");
    commit_push(&first, "f.txt", "x\n", "init");
    let vault = sb.dir.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    let thesis = vault.join("thesis");
    sb.git(sb.dir.path())
        .run(
            &["clone", "-q", &remote, &thesis.display().to_string()],
            K::Local,
            None,
        )
        .unwrap();
    std::fs::write(
        vault.join(".notes.toml"),
        "[[repo]]\npath = \"thesis\"\nmode = \"shared\"\n",
    )
    .unwrap();
    commit_push(&first, "f.txt", "remote\n", "remote");
    std::fs::write(thesis.join("f.txt"), "mine\n").unwrap();
    let (app, _) = app_in(&sb, false);
    crate::dispatch::dispatch(
        &app,
        Cmd::OpenVault {
            path: vault.display().to_string(),
        },
    )
    .unwrap();
    let e = crate::dispatch::dispatch(
        &app,
        Cmd::GitPull {
            root: "thesis".into(),
            message: None,
        },
    )
    .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::Git);
    assert!(
        e.message.contains("commit first") && e.message.contains("f.txt"),
        "{}",
        e.message
    );
    assert_eq!(read(&thesis.join("f.txt")), "mine\n");
    assert!(lock(&app.git.st).states()[0].error.is_some());
}

#[test]
fn missing_identity_is_a_clear_error() {
    let sb = Arc::new(Sandbox::new());
    let r = sb.init_no_identity("vault");
    let vault = r.git().path().to_path_buf();
    std::fs::write(vault.join("a.md"), "a\n").unwrap();
    let (app, _) = app_in(&sb, false);
    crate::dispatch::dispatch(
        &app,
        Cmd::OpenVault {
            path: vault.display().to_string(),
        },
    )
    .unwrap();
    crate::dispatch::dispatch(&app, Cmd::GitEnableBackup).unwrap();
    let e = crate::dispatch::dispatch(
        &app,
        Cmd::GitCommit {
            root: String::new(),
            message: "m".into(),
        },
    )
    .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::Identity);
    assert!(
        e.message.contains("user.name") && e.message.contains("git config"),
        "{}",
        e.message
    );
    // Nothing was committed.
    assert!(
        r.git()
            .exec(&["rev-parse", "HEAD"], K::Local, None)
            .unwrap()
            .code
            != 0
    );
}

#[test]
fn flush_timeout_abandons_the_operation() {
    let (fx, first) = Fx::backup(false);
    fx.app.git.set_flush_timeout(Duration::from_millis(150));
    fx.open("a.md");
    commit_push(&first, "a.md", "remote\n", "remote");
    let e = fx
        .dispatch(Cmd::GitPull {
            root: String::new(),
            message: None,
        })
        .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::Busy);
    assert_eq!(read(&fx.vault.join("a.md")), "one\ntwo\nthree\n");
    assert!(!fx.repos()[0].busy);
}

#[test]
fn user_commit_and_push_on_a_shared_style_request() {
    let (fx, _) = Fx::backup(true);
    std::fs::write(fx.vault.join("n.md"), "n\n").unwrap();
    fx.dispatch(Cmd::GitCommit {
        root: ".".into(),
        message: "my note".into(),
    })
    .unwrap();
    fx.dispatch(Cmd::GitPush { root: ".".into() }).unwrap();
    assert_eq!(fx.remote_log()[0], "my note");
    let e = fx
        .dispatch(Cmd::GitCommit {
            root: String::new(),
            message: " ".into(),
        })
        .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::Git);
    let e = fx
        .dispatch(Cmd::GitPush {
            root: "nope".into(),
        })
        .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::NotFound);
    let _ = &fx.remote;
}

#[test]
fn overleaf_add_and_push_keep_the_token_out_of_everything() {
    use yantt_core_types::Secret;
    use yantt_vcs::cred::Helper;
    const TOKEN: &str = "olp_APP_SECRET_token_42";
    let (fx, _) = Fx::backup(true);
    // A bare repository stands in for Overleaf.
    let ol = fx.sb.bare("ol.git");
    let seed = fx.sb.clone_of(&ol, "olseed");
    commit_push(&seed, "main.tex", "hello\n", "init");
    let store = fx.sb.dir.path().join("state/yantt/git-credentials");
    let sb = Arc::clone(&fx.sb);
    fx.app
        .git
        .set_overleaf_opts(Some(yantt_vcs::overleaf::Opts {
            git: Arc::new(move |p: &Path| sb.git(p)),
            helper: Some(Helper::Store(store.clone())),
            extra_url_prefixes: vec!["file://".into()],
        }));

    // The real URL form is enforced by the command; the error holds no token.
    let e = fx
        .dispatch(Cmd::OverleafAdd {
            url: "https://example.org/x".into(),
            name: "x".into(),
            token: Secret::new(TOKEN),
        })
        .unwrap_err();
    assert!(!format!("{e:?}").contains(TOKEN));

    let cmd = Cmd::OverleafAdd {
        url: ol.clone(),
        name: "Paper One".into(),
        token: Secret::new(TOKEN),
    };
    assert!(!format!("{cmd:?}").contains(TOKEN), "Debug must redact");
    let reply = fx.dispatch(cmd).unwrap();
    let repos = match reply {
        Reply::GitStatus { repos } => repos,
        r => panic!("{r:?}"),
    };
    let st = repos
        .iter()
        .find(|r| r.root == "overleaf/paper-one")
        .expect("registered");
    assert_eq!(st.mode, yantt_core_types::GitMode::Shared);
    assert_eq!(st.kind, yantt_core_types::GitKind::Overleaf);
    assert!(fx.vault.join("overleaf/paper-one/main.tex").is_file());
    // The plaintext warning is a toast.
    assert!(
        fx.events()
            .iter()
            .any(|e| matches!(e, CoreEvent::Toast { message } if message.contains("plain text")))
    );

    // Export: user message, pulled and pushed.
    let clone = Repo::new(fx.sb.git(&fx.vault.join("overleaf/paper-one")));
    for (k, v) in [("user.name", "T"), ("user.email", "t@example.com")] {
        clone.git().run(&["config", k, v], K::Local, None).unwrap();
    }
    std::fs::write(
        fx.vault.join("overleaf/paper-one/main.tex"),
        "hello\nmore\n",
    )
    .unwrap();
    fx.dispatch(Cmd::OverleafPush {
        root: "overleaf/paper-one".into(),
        message: "export from yantt".into(),
    })
    .unwrap();
    let log = fx
        .sb
        .git(&fx.sb.dir.path().join("ol.git"))
        .run_text(&["log", "-1", "--format=%s"], K::Local)
        .unwrap();
    assert_eq!(log, "export from yantt");

    // A plain repo is not an Overleaf repo.
    assert!(
        fx.dispatch(Cmd::OverleafPush {
            root: ".".into(),
            message: "x".into()
        })
        .is_err()
    );

    // No event, config or note file holds the token (the 0600 store file does).
    assert!(!format!("{:?}", fx.events()).contains(TOKEN));
    for f in [
        fx.vault.join(".notes.toml"),
        fx.vault.join(".git/config"),
        fx.vault.join("overleaf/paper-one/.git/config"),
    ] {
        assert!(!read(&f).contains(TOKEN), "{}", f.display());
    }
    assert!(read(&store).contains(TOKEN));
}

// ---------------------------------------------------------------- review fixes

#[test]
fn marker_check_needs_exact_markers_and_a_started_block() {
    let block = "a\n<<<<<<< HEAD\nm\n=======\nt\n>>>>>>> origin/main\nz\n";
    assert_eq!(first_marker(block), Some(2));
    let diff3 = "<<<<<<< HEAD\nm\n||||||| base\nb\n=======\nt\n>>>>>>> o\n";
    assert_eq!(first_marker(diff3), Some(1));
    // Marker lines may end right after the seven characters.
    assert_eq!(first_marker("<<<<<<<\nm\n=======\n>>>>>>>"), Some(1));
    // A block that lost its closing line is still unresolved.
    assert_eq!(first_marker("<<<<<<< x\nm\n=======\nt\n"), Some(1));
    // A lone `=======` is a setext heading underline, not a conflict.
    assert_eq!(first_marker("Title\n=======\ntext\n"), None);
    // Longer or glued runs are text.
    assert_eq!(first_marker("<<<<<<<< x\n=======\n>>>>>>>> y\n"), None);
    assert_eq!(first_marker("<<<<<<<x\n=======\n>>>>>>>x\n"), None);
    assert_eq!(first_marker("======== x\n"), None);
    // Lone starts, ends and base lines are not blocks.
    assert_eq!(first_marker("<<<<<<< only\ntext\n"), None);
    assert_eq!(first_marker("text\n>>>>>>> quote\n"), None);
    assert_eq!(first_marker("||||||| x\nfoo\n"), None);
}

#[test]
fn mark_resolved_accepts_a_setext_heading_but_not_a_block() {
    let (fx, first) = Fx::backup(true);
    make_conflict(&fx, &first);
    fx.open("a.md");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    std::fs::write(fx.vault.join("a.md"), "Title\n=======\nBOTH\n").unwrap();
    fx.dispatch(Cmd::GitMarkResolved {
        root: String::new(),
        path: "a.md".into(),
    })
    .unwrap();
    assert!(fx.repos()[0].conflicts.is_empty());
}

#[test]
fn abort_after_edits_keeps_the_edited_text() {
    let (fx, first) = Fx::backup(true);
    make_conflict(&fx, &first);
    let (id, _) = fx.open("a.md");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    let disk = read(&fx.vault.join("a.md"));
    let edited = "one\nMY HARD WORK\nthree\n";
    let r = fx
        .dispatch(Cmd::Save {
            id,
            version: 1,
            base: ContentHash::of(disk.as_bytes()),
            force: false,
            text: edited.into(),
        })
        .unwrap();
    assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
    fx.dispatch(Cmd::GitAbortMerge {
        root: String::new(),
    })
    .unwrap();
    assert_eq!(read(&fx.vault.join("a.md")), "one\nLOCAL\nthree\n");
    // A copy in the conflicts directory ...
    let copy = std::fs::read_dir(fx.app.conflicts_dir())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| read(p) == edited)
        .expect("a copy of the edited text");
    // ... the journal ...
    let j = crate::journal::read(&fx.app.journal_dir(), &fx.vault, &vp("a.md")).unwrap();
    assert_eq!(j.text, edited);
    // ... and a toast that names the copy.
    let name = copy.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        fx.events().iter().any(
            |e| matches!(e, CoreEvent::Toast { message } if message.contains(&name) && message.contains("a.md"))
        ),
        "{:?}",
        fx.events()
    );
}

#[test]
fn abort_without_edits_leaves_no_copy_and_no_journal() {
    let (fx, first) = Fx::backup(true);
    make_conflict(&fx, &first);
    fx.open("a.md");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    fx.dispatch(Cmd::GitAbortMerge {
        root: String::new(),
    })
    .unwrap();
    assert!(crate::journal::read(&fx.app.journal_dir(), &fx.vault, &vp("a.md")).is_none());
    assert!(
        !fx.events()
            .iter()
            .any(|e| matches!(e, CoreEvent::Toast { message } if message.contains("kept")))
    );
}

#[test]
fn a_failed_queued_save_keeps_its_journal_when_the_conflict_ends() {
    let (fx, first) = Fx::backup(true);
    make_conflict(&fx, &first);
    let (id, base) = fx.open("a.md");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    // A save with a stale base arrives while git works; the conflict ends.
    set_phase(&fx.app, "", Phase::Run);
    fx.dispatch(Cmd::Save {
        id,
        version: 5,
        base,
        force: false,
        text: "queued mine\n".into(),
    })
    .unwrap();
    // The tab is closed before the save can be replayed: the replay fails.
    fx.dispatch(Cmd::Close { id }).unwrap();
    let (repo, spec, _) = repo_of(&fx.app, "").unwrap();
    repo.abort_merge().unwrap();
    release(&fx.app, "", &spec, &repo, "abort", &[]);
    assert!(fx.events().iter().any(|e| matches!(
        e,
        CoreEvent::SaveReplayed {
            outcome: ReplayOutcome::Failed,
            ..
        }
    )));
    let j = crate::journal::read(&fx.app.journal_dir(), &fx.vault, &vp("a.md")).unwrap();
    assert_eq!(j.text, "queued mine\n", "the unsaved text is not discarded");
}

fn seen_of(fx: &Fx, name: &str) -> Option<crate::journal::Seen> {
    crate::journal::read_seen(
        &crate::journal::seen_dir(&fx.app.state_file),
        &fx.vault,
        &vp(name),
    )
}

#[test]
fn git_is_named_only_for_the_files_it_changed() {
    let (fx, first) = Fx::backup(true);
    std::fs::write(fx.vault.join("b.md"), "b\n").unwrap();
    fx.repo().commit_all("add b", false).unwrap();
    fx.repo().push().unwrap();
    // Both notes were seen and closed; b.md is then changed by someone else.
    for n in ["a.md", "b.md"] {
        let (id, _) = fx.open(n);
        fx.dispatch(Cmd::Close { id }).unwrap();
    }
    std::fs::write(fx.vault.join("b.md"), "b by someone else\n").unwrap();
    let before_b = seen_of(&fx, "b.md").expect("snapshot of b.md");
    assert!(before_b.origin.is_none());
    commit_push(&first, "a.md", "one\nremote\nthree\n", "remote edit a");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    // a.md was changed by the pull; b.md was not touched by git.
    let a = seen_of(&fx, "a.md").expect("snapshot of a.md");
    assert_eq!(a.origin.map(|o| o.kind), Some(OriginKind::Git));
    assert_eq!(
        seen_of(&fx, "b.md"),
        Some(before_b),
        "the snapshot of an unchanged file is not touched"
    );
}

#[test]
fn closed_notes_changed_by_git_get_the_git_origin() {
    let (fx, first) = Fx::backup(true);
    let (id, _) = fx.open("a.md");
    fx.dispatch(Cmd::Close { id }).unwrap();
    commit_push(&first, "a.md", "one\nremote\nthree\n", "remote edit a");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    let s = seen_of(&fx, "a.md").expect("snapshot");
    assert_eq!(s.text, "one\ntwo\nthree\n");
    let o = s.origin.expect("origin");
    assert_eq!((o.kind, o.op.as_deref()), (OriginKind::Git, Some("pull")));
}

#[test]
fn an_aborted_merge_names_git_for_the_files_it_restored() {
    let (fx, first) = Fx::backup(true);
    make_conflict(&fx, &first);
    let (id, _) = fx.open("a.md");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    fx.dispatch(Cmd::GitAbortMerge {
        root: String::new(),
    })
    .unwrap();
    let ev = fx.events();
    assert!(
        ev.iter().any(|e| matches!(e,
            CoreEvent::DocChanged { id: i, origin, .. }
                if *i == id && origin.kind == OriginKind::Git && origin.op.as_deref() == Some("abort"))),
        "{ev:?}"
    );
}

#[test]
fn late_flush_answers_are_ignored() {
    let (fx, _) = Fx::backup(false);
    fx.open("a.md");
    fx.app.git.set_flush_timeout(Duration::from_millis(50));
    // Nobody answers: the operation is abandoned.
    let e = fx
        .dispatch(Cmd::GitCommit {
            root: String::new(),
            message: "m".into(),
        })
        .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::Busy);
    let id = fx
        .events()
        .iter()
        .rev()
        .find_map(|e| match e {
            CoreEvent::GitFlushRequest { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap();
    // The answer arrives too late, and an unknown id never was asked for.
    fx.dispatch(Cmd::GitFlushDone { id }).unwrap();
    fx.dispatch(Cmd::GitFlushDone { id: 4242 }).unwrap();
    assert!(fx.app.git.flushes.is_idle());
}

#[test]
fn manual_pull_of_a_backup_repo_commits_local_edits_first() {
    let (fx, first) = Fx::backup(true);
    // A local edit that is not committed, and a remote change elsewhere in the file.
    std::fs::write(fx.vault.join("a.md"), "LOCAL\ntwo\nthree\n").unwrap();
    commit_push(&first, "a.md", "one\ntwo\nREMOTE\n", "remote edit");
    fx.dispatch(Cmd::GitPull {
        root: String::new(),
        message: None,
    })
    .unwrap();
    assert_eq!(read(&fx.vault.join("a.md")), "LOCAL\ntwo\nREMOTE\n");
    let log = fx
        .repo()
        .git()
        .run_text(&["log", "--format=%s", "-n", "4"], K::Local)
        .unwrap();
    assert!(log.contains("yantt: backup 20"), "{log}");
    assert!(log.contains("Merge"), "{log}");
    assert!(fx.repo().status().unwrap().is_clean());
}

/// A vault folder that is not a repository yet, opened in the app (item 2.11).
fn fresh_vault() -> Fx {
    let sb = Arc::new(Sandbox::new());
    let remote = sb.bare("remote.git");
    let vault = sb.dir.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    std::fs::write(vault.join("a.md"), "one\n").unwrap();
    let (app, log) = app_in(&sb, true);
    let fx = Fx {
        vault: vault.canonicalize().unwrap(),
        sb,
        app,
        log,
        remote,
    };
    fx.dispatch(Cmd::OpenVault {
        path: vault.display().to_string(),
    })
    .unwrap();
    fx
}

#[test]
fn first_run_init_remote_identity_and_first_push_sets_the_upstream() {
    let fx = fresh_vault();
    // Enable Backup on a folder without git says what to do instead of "run git init".
    let e = fx.dispatch(Cmd::GitEnableBackup).unwrap_err();
    assert!(e.message.contains("Set up backup"), "{}", e.message);
    fx.dispatch(Cmd::GitInit).unwrap();
    assert!(fx.vault.join(".git").exists());
    fx.dispatch(Cmd::GitEnableBackup).unwrap();
    // Initialising again is harmless.
    fx.dispatch(Cmd::GitInit).unwrap();

    // The sandbox's identity comes from the environment, so check the form's own path on a repository
    // whose identity is missing: the message names the form, the setter fixes it.
    let r = fx.repo();
    let _ = r
        .git()
        .run(&["config", "--unset-all", "user.name"], K::Local, None);
    // Without a remote, a push says so in one sentence.
    std::fs::write(fx.vault.join("n.md"), "n\n").unwrap();
    fx.dispatch(Cmd::GitSetIdentity {
        root: String::new(),
        name: "Test User".into(),
        email: "t@example.com".into(),
    })
    .unwrap();
    assert_eq!(
        r.git()
            .run_text(&["config", "user.name"], K::Local)
            .unwrap(),
        "Test User"
    );
    fx.dispatch(Cmd::GitCommit {
        root: ".".into(),
        message: "first".into(),
    })
    .unwrap();
    let e = fx.dispatch(Cmd::GitPush { root: ".".into() }).unwrap_err();
    assert!(
        e.message.contains("no remote is configured"),
        "{}",
        e.message
    );
    assert!(!e.message.contains("Some("), "{}", e.message);

    // Bad remote addresses are refused without echoing them.
    for bad in ["", "-x", "has space"] {
        assert!(fx.dispatch(Cmd::GitSetRemote { url: bad.into() }).is_err());
    }
    fx.dispatch(Cmd::GitSetRemote {
        url: fx.remote.clone(),
    })
    .unwrap();
    // First push: `push -u origin main` (no "has no upstream branch" error).
    fx.dispatch(Cmd::GitPush { root: ".".into() }).unwrap();
    assert_eq!(fx.remote_log()[0], "first");
    let st = r.status().unwrap();
    assert_eq!(st.upstream.as_deref(), Some("origin/main"));
    // Pointing the remote elsewhere replaces origin instead of failing.
    fx.dispatch(Cmd::GitSetRemote {
        url: fx.remote.clone(),
    })
    .unwrap();
}

#[test]
fn missing_identity_message_leads_with_the_form_marker() {
    let e = yantt_vcs::VcsError::IdentityMissing(vec!["user.name", "user.email"]);
    let m = yantt_ops::git::describe(&e);
    assert!(m.starts_with(yantt_ops::git::IDENTITY_MARK), "{m}");
    // One sentence first, the long how-to under "Details".
    assert!(m.lines().next().unwrap().ends_with("are not set)."), "{m}");
    assert!(m.contains("\n\n") && m.contains("git config"), "{m}");
}

#[test]
fn git_errors_are_sentences_without_debug_text() {
    use yantt_vcs::GitError;
    let g = |tail: &str, timed_out| GitError {
        code: Some(128),
        stderr_tail: tail.to_owned(),
        timed_out,
        subcommand: "push".to_owned(),
    };
    let all = [
        g(
            "fatal: The current branch main has no upstream branch.",
            false,
        ),
        g(
            "fatal: unable to access 'https://x/': Could not resolve host: x",
            false,
        ),
        g("fatal: Authentication failed for 'https://x/'", false),
        g("! [rejected] main -> main (non-fast-forward)", false),
        g(
            "fatal: 'nope' does not appear to be a git repository",
            false,
        ),
        g("", true),
        g("weird unmapped failure", false),
    ];
    for e in all {
        let m = yantt_ops::git::describe(&yantt_vcs::VcsError::Git(e));
        for bad in ["Some(", "timed out: false", "code "] {
            assert!(!m.contains(bad), "{m}");
        }
        let first = m.lines().next().unwrap();
        assert!(first.ends_with('.'), "{m}");
    }
    let m = yantt_ops::git::describe(&yantt_vcs::VcsError::Git(g(
        "! [rejected] main (fetch first)",
        false,
    )));
    assert!(m.starts_with("The remote has newer commits"), "{m}");
    assert!(m.contains("\n\n"), "details follow after a blank line: {m}");
}

#[test]
fn the_first_automatic_backup_pushes_with_upstream() {
    let fx = fresh_vault();
    fx.dispatch(Cmd::GitInit).unwrap();
    fx.dispatch(Cmd::GitSetRemote {
        url: fx.remote.clone(),
    })
    .unwrap();
    fx.dispatch(Cmd::GitEnableBackup).unwrap();
    // Without an identity the backup stops with the message that makes the UI show its form.
    let e = backup(&fx.app, "").map_err(|f| f.ui).unwrap_err();
    assert_eq!(e.kind, UiErrorKind::Identity);
    fx.dispatch(Cmd::GitSetIdentity {
        root: String::new(),
        name: "T".into(),
        email: "t@example.com".into(),
    })
    .unwrap();
    assert_eq!(backup(&fx.app, "").map_err(|f| f.ui).unwrap(), "backed up");
    assert!(fx.remote_log()[0].starts_with("yantt: backup"));
    assert_eq!(
        fx.repo().status().unwrap().upstream.as_deref(),
        Some("origin/main")
    );
}

// ---------------------------------------------------------------- repository dialog

impl Fx {
    /// A bare remote with `a/x.md`, `b/y.md` and `top.md`.
    fn folder_remote(&self, name: &str) -> String {
        let remote = self.sb.bare(name);
        let seed = self.sb.clone_of(&remote, &format!("{name}-seed"));
        for f in ["a/x.md", "b/y.md", "top.md"] {
            let p = seed.git().path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "text\n").unwrap();
        }
        seed.commit_all("init", false).unwrap();
        seed.git()
            .run(&["push", "-u", "origin", "HEAD"], K::Network, None)
            .unwrap();
        remote
    }

    fn job_id(r: Reply) -> u32 {
        match r {
            Reply::JobStarted { id } => id,
            r => panic!("{r:?}"),
        }
    }

    /// Waits for the end of job `id`; its final state and detail.
    fn job_end(&self, id: u32) -> (yantt_core_types::JobState, Option<String>) {
        use yantt_core_types::JobState;
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let found = self.events().into_iter().rev().find_map(|e| match e {
                CoreEvent::Job { job } if job.id == id => Some(job),
                _ => None,
            });
            if let Some(j) = found
                && !matches!(j.state, JobState::Queued | JobState::Running)
            {
                return (j.state, j.detail);
            }
            assert!(Instant::now() < deadline, "job {id} did not end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Prepares a clone of `url` for `dest`; its id and folders.
    fn prepare_clone(&self, url: &str, dest: &str) -> (String, Vec<String>) {
        let id = Self::job_id(
            self.dispatch(Cmd::RepoPrepare {
                url: url.into(),
                dest: dest.into(),
                token: None,
            })
            .unwrap(),
        );
        let (state, detail) = self.job_end(id);
        assert_eq!(state, yantt_core_types::JobState::Done, "{detail:?}");
        self.events()
            .into_iter()
            .find_map(|e| match e {
                CoreEvent::RepoPrepared {
                    job,
                    prepare,
                    folders,
                    ..
                } if job == id => Some((prepare, folders)),
                _ => None,
            })
            .expect("repoPrepared")
    }
}

#[test]
fn the_repository_dialog_adds_a_sparse_clone_and_edits_its_folders() {
    let (fx, _) = Fx::backup(true);
    let url = fx.folder_remote("proj.git");
    let (prepare, folders) = fx.prepare_clone(&url, "repos/proj");
    assert_eq!(folders, ["a", "b"]);
    // Nothing is in the vault yet, and the vault's backup cannot see the clone.
    assert!(!fx.vault.join("repos").exists());
    fx.repo().commit_all("backup", false).unwrap();
    assert!(
        !fx.repo()
            .git()
            .run_text(&["ls-files"], K::Local)
            .unwrap()
            .contains("proj")
    );

    let id = Fx::job_id(
        fx.dispatch(Cmd::RepoFinish {
            prepare: prepare.clone(),
            mode: yantt_core_types::GitMode::Shared,
            folders: vec!["a".into()],
            metadata: Some(yantt_core_types::GitMetadata::Off),
        })
        .unwrap(),
    );
    let (state, detail) = fx.job_end(id);
    assert_eq!(state, yantt_core_types::JobState::Done, "{detail:?}");
    assert!(fx.events().iter().any(
        |e| matches!(e, CoreEvent::RepoAdded { job, path } if *job == id && path == "repos/proj")
    ));
    assert!(fx.vault.join("repos/proj/a/x.md").is_file());
    assert!(!fx.vault.join("repos/proj/b").exists());
    assert!(
        std::fs::read_to_string(fx.vault.join(".notes.toml"))
            .unwrap()
            .contains("folders = [\"a\"]")
    );
    let st = fx
        .repos()
        .into_iter()
        .find(|r| r.root == "repos/proj")
        .expect("registered");
    assert_eq!(st.folders, Some(vec!["a".to_owned()]));
    assert_eq!(st.kind, yantt_core_types::GitKind::Plain);
    assert_eq!(st.metadata, yantt_core_types::GitMetadata::Off);
    // The prepared clone is used up.
    assert_eq!(
        fx.dispatch(Cmd::RepoFinish {
            prepare,
            mode: yantt_core_types::GitMode::Shared,
            folders: vec![],
            metadata: None,
        })
        .unwrap_err()
        .kind,
        UiErrorKind::NotFound
    );

    // The edit dialog's data: all folders, the checked-out ones.
    match fx
        .dispatch(Cmd::RepoFolders {
            root: "repos/proj".into(),
        })
        .unwrap()
    {
        Reply::RepoFolders { folders, selected } => {
            assert_eq!(folders, ["a", "b"]);
            assert_eq!(selected, Some(vec!["a".to_owned()]));
        }
        r => panic!("{r:?}"),
    }

    // Local work in a folder that would be dropped blocks the change.
    std::fs::write(fx.vault.join("repos/proj/a/mine.md"), "mine\n").unwrap();
    let id = Fx::job_id(
        fx.dispatch(Cmd::RepoSetFolders {
            root: "repos/proj".into(),
            folders: vec!["b".into()],
        })
        .unwrap(),
    );
    let (state, detail) = fx.job_end(id);
    assert_eq!(state, yantt_core_types::JobState::Failed);
    assert!(detail.unwrap().contains("a/mine.md"));
    assert!(fx.vault.join("repos/proj/a/mine.md").is_file());
    std::fs::remove_file(fx.vault.join("repos/proj/a/mine.md")).unwrap();

    // Widening works.
    let id = Fx::job_id(
        fx.dispatch(Cmd::RepoSetFolders {
            root: "repos/proj".into(),
            folders: vec!["a".into(), "b".into()],
        })
        .unwrap(),
    );
    let (state, detail) = fx.job_end(id);
    assert_eq!(state, yantt_core_types::JobState::Done, "{detail:?}");
    assert!(fx.vault.join("repos/proj/b/y.md").is_file());
    let st = fx
        .repos()
        .into_iter()
        .find(|r| r.root == "repos/proj")
        .unwrap();
    assert_eq!(st.folders, Some(vec!["a".to_owned(), "b".to_owned()]));
}

impl Fx {
    /// Adds the shared repository `dest` (everything checked out) through the dialog's commands.
    fn add_repo(&self, remote: &str, dest: &str) {
        let url = self.folder_remote(remote);
        let (prepare, _) = self.prepare_clone(&url, dest);
        let id = Self::job_id(
            self.dispatch(Cmd::RepoFinish {
                prepare,
                mode: yantt_core_types::GitMode::Shared,
                folders: vec![],
                metadata: None,
            })
            .unwrap(),
        );
        let (state, detail) = self.job_end(id);
        assert_eq!(state, yantt_core_types::JobState::Done, "{detail:?}");
    }

    fn repo_state(&self, root: &str) -> GitRepoState {
        self.repos()
            .into_iter()
            .find(|r| r.root == root)
            .expect("registered")
    }
}

#[test]
fn edit_repository_changes_mode_and_metadata_in_place() {
    use yantt_core_types::{GitMetadata as Md, GitMode as M};
    let (fx, _) = Fx::backup(true);
    fx.add_repo("e.git", "repos/e");
    let notes = fx.vault.join(".notes.toml");
    let text = std::fs::read_to_string(&notes).unwrap();
    std::fs::write(&notes, format!("# keep me\n{text}")).unwrap();
    let st = fx.repo_state("repos/e");
    assert_eq!((st.mode, st.metadata), (M::Shared, Md::Minimal));
    let edit = |em, ed, m, d| {
        fx.dispatch(Cmd::RepoEdit {
            root: "repos/e".into(),
            expect_mode: em,
            expect_metadata: ed,
            mode: m,
            metadata: d,
        })
    };
    // A new mode keeps the level the dialog showed (not the backup default, full).
    edit(M::Shared, Md::Minimal, M::Backup, Md::Minimal).unwrap();
    let st = fx.repo_state("repos/e");
    assert_eq!((st.mode, st.metadata), (M::Backup, Md::Minimal));
    let text = std::fs::read_to_string(&notes).unwrap();
    assert!(text.starts_with("# keep me\n"), "{text}");
    assert!(text.contains("metadata = \"minimal\""), "{text}");
    // What the dialog saw is stale now: nothing is written.
    let e = edit(M::Shared, Md::Minimal, M::Shared, Md::Off).unwrap_err();
    assert_eq!(e.kind, UiErrorKind::StaleVersion);
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), text);
    edit(M::Backup, Md::Minimal, M::Shared, Md::Off).unwrap();
    let st = fx.repo_state("repos/e");
    assert_eq!((st.mode, st.metadata), (M::Shared, Md::Off));
    // The notes folder's own backup is not edited here.
    let e = fx
        .dispatch(Cmd::RepoEdit {
            root: String::new(),
            expect_mode: M::Backup,
            expect_metadata: Md::Full,
            mode: M::Shared,
            metadata: Md::Full,
        })
        .unwrap_err();
    assert_eq!(e.kind, UiErrorKind::Git);
}

#[test]
fn a_discarded_or_refused_clone_leaves_nothing() {
    let (fx, _) = Fx::backup(true);
    let url = fx.folder_remote("p2.git");
    let (prepare, _) = fx.prepare_clone(&url, "p2");
    let staging = fx.vault.join(".yantt/staging");
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 1);
    fx.dispatch(Cmd::RepoDiscard { prepare }).unwrap();
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);

    // A folder that does not exist: the job fails and cleans up.
    let (prepare, _) = fx.prepare_clone(&url, "p2");
    let id = Fx::job_id(
        fx.dispatch(Cmd::RepoFinish {
            prepare,
            mode: yantt_core_types::GitMode::Shared,
            folders: vec!["nope".into()],
            metadata: None,
        })
        .unwrap(),
    );
    let (state, detail) = fx.job_end(id);
    assert_eq!(state, yantt_core_types::JobState::Failed);
    assert!(detail.unwrap().contains("nope"));
    assert!(!fx.vault.join("p2").exists());
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);

    // Refused at once: bad address, existing destination, token on a non-https
    // address (the error never holds the token).
    const TOKEN: &str = "tok_dialog_SECRET_7";
    let bad = |url: &str, dest: &str, token: Option<&str>| {
        fx.dispatch(Cmd::RepoPrepare {
            url: url.into(),
            dest: dest.into(),
            token: token.map(yantt_core_types::Secret::new),
        })
        .unwrap_err()
    };
    bad("ext::sh -c id", "x", None);
    bad(&url, "../x", None);
    bad(&url, "a.md", None);
    std::fs::create_dir(fx.vault.join("taken")).unwrap();
    bad(&url, "taken", None);
    let e = bad(&url, "y", Some(TOKEN));
    assert!(!format!("{e:?}").contains(TOKEN));
    assert!(!fx.vault.join("y").exists());
}

#[test]
fn a_clone_prepared_for_a_cancelled_job_is_not_kept() {
    use std::sync::atomic::AtomicBool;
    let (fx, _) = Fx::backup(true);
    let url = fx.folder_remote("p3.git");
    let opts = yantt_vcs::repo_add::Opts::default();
    let make = |dest: &str| {
        let spec = yantt_vcs::repo_add::AddSpec {
            url: &url,
            dest_rel: dest,
            auth: None,
            mode: yantt_vcs::Mode::Shared,
            kind: yantt_vcs::Kind::Plain,
            folders: None,
        };
        let prepared = yantt_vcs::repo_add::prepare(&fx.vault, &spec, true, &opts).unwrap();
        super::repo_cmds::Pending {
            prepared,
            dest: dest.to_owned(),
            root: fx.vault.clone(),
        }
    };
    let staging = fx.vault.join(".yantt/staging");
    let cancelled = AtomicBool::new(true);
    assert!(!super::repo_cmds::store_pending(
        &fx.app,
        "x",
        make("p3"),
        &cancelled
    ));
    assert!(fx.app.git.pending.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    let live = AtomicBool::new(false);
    assert!(super::repo_cmds::store_pending(
        &fx.app,
        "y",
        make("p4"),
        &live
    ));
    assert_eq!(fx.app.git.pending.lock().unwrap().len(), 1);
}

mod repo_move;

#[test]
fn overleaf_folder_names_the_folder_a_project_goes_into() {
    let (fx, _) = Fx::backup(false);
    let folder = |name: &str| match fx
        .dispatch(Cmd::OverleafFolder { name: name.into() })
        .unwrap()
    {
        Reply::OverleafFolder { folder } => folder,
        r => panic!("{r:?}"),
    };
    assert_eq!(
        folder("Thesis: Ch. 2!").as_deref(),
        Some("overleaf/thesis-ch-2")
    );
    assert_eq!(folder("--Ä--"), None);
}
