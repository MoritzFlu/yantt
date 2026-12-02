//! Moving a nested repository's folder (`Cmd::RepoMove`): data safety first. Every
//! failure leaves the folder, `.notes.toml` and the excludes as they were, and
//! nothing is ever deleted.

use super::*;
use crate::git::repo_move::Fault;
use crate::git::repo_move::fault::set_fault;

fn exclude(fx: &Fx) -> String {
    read(&fx.vault.join(".git/info/exclude"))
}

fn notes(fx: &Fx) -> String {
    read(&fx.vault.join(".notes.toml"))
}

fn mv(fx: &Fx, from: &str, to: &str) -> Result<Reply, UiError> {
    fx.dispatch(Cmd::RepoMove {
        root: from.into(),
        to: to.into(),
    })
}

/// A vault with the shared repository `repos/m` (a.md is the vault's own note).
fn with_repo() -> Fx {
    let (fx, _) = Fx::backup(true);
    fx.add_repo("m.git", "repos/m");
    let text = notes(&fx);
    std::fs::write(fx.vault.join(".notes.toml"), format!("# mine\n{text}")).unwrap();
    fx
}

/// Nothing changed: the folder, the configuration and the excludes.
fn assert_untouched(fx: &Fx, notes_before: &str, exclude_before: &str, to: &str) {
    assert!(fx.vault.join("repos/m/top.md").is_file());
    assert!(fx.vault.join("repos/m/.git").is_dir());
    assert!(!fx.vault.join(to).exists(), "{to} must not exist");
    assert_eq!(notes(fx), notes_before);
    assert_eq!(exclude(fx), exclude_before);
    assert!(fx.repos().iter().any(|r| r.root == "repos/m"));
}

#[test]
fn a_repository_folder_moves_with_its_open_notes_and_configuration() {
    let fx = with_repo();
    let (id, _) = fx.open("repos/m/top.md");
    mv(&fx, "repos/m", "work/proj").unwrap();
    assert!(!fx.vault.join("repos/m").exists());
    assert!(fx.vault.join("work/proj/top.md").is_file());
    assert!(fx.vault.join("work/proj/.git").is_dir());
    let n = notes(&fx);
    assert!(n.starts_with("# mine\n"), "{n}");
    assert!(n.contains("path = \"work/proj\""), "{n}");
    assert!(!n.contains("repos/m"), "{n}");
    let ex = exclude(&fx);
    assert!(
        ex.contains("/work/proj/") && !ex.contains("/repos/m/"),
        "{ex}"
    );
    // The vault's backup does not pick up the moved repository.
    assert!(
        !fx.repo()
            .git()
            .run_text(&["status", "--porcelain"], K::Local)
            .unwrap()
            .contains("work/")
    );
    // The open note follows; the repository is known under its new name.
    let doc = lock(&fx.app.inner).vault.as_ref().unwrap().doc(id).unwrap();
    assert_eq!(doc.path.as_str(), "work/proj/top.md");
    let ev = fx.events();
    assert!(ev.iter().any(
        |e| matches!(e, CoreEvent::DocMoved { id: i, path } if *i == id && path.as_str() == "work/proj/top.md")
    ));
    assert!(ev.iter().any(
        |e| matches!(e, CoreEvent::RepoMoved { from, to } if from == "repos/m" && to == "work/proj")
    ));
    let roots: Vec<String> = fx.repos().into_iter().map(|r| r.root).collect();
    assert!(roots.contains(&"work/proj".to_owned()) && !roots.contains(&"repos/m".to_owned()));
    // The repository still works there.
    assert!(fx.repo_state("work/proj").branch.is_some());
}

#[test]
fn bad_destinations_are_refused_before_anything_changes() {
    let fx = with_repo();
    fx.add_repo("o.git", "repos/o");
    std::fs::create_dir_all(fx.vault.join("taken")).unwrap();
    std::fs::create_dir_all(fx.vault.join("real")).unwrap();
    std::os::unix::fs::symlink(fx.vault.join("real"), fx.vault.join("link")).unwrap();
    // A path the backup tracks but that is gone from disk.
    std::fs::create_dir_all(fx.vault.join("tracked")).unwrap();
    std::fs::write(fx.vault.join("tracked/x.md"), "x\n").unwrap();
    fx.repo().commit_all("tracked", false).unwrap();
    std::fs::remove_dir_all(fx.vault.join("tracked")).unwrap();
    let (nb, eb) = (notes(&fx), exclude(&fx));
    for to in [
        "",
        "repos/m",
        "taken",
        "a.md",
        "repos/m/inner",
        "repos/o/inner",
        "x/.git/y",
        ".trash/m",
        ".yantt/m",
        "x/.yantt-tmp-1",
        "../out",
        "/abs",
        "link/m",
        "tracked",
    ] {
        let e = mv(&fx, "repos/m", to).expect_err(to);
        assert_ne!(e.kind, UiErrorKind::Internal, "{to}: {e:?}");
        assert!(fx.vault.join("repos/m/top.md").is_file(), "{to}");
        assert_eq!(notes(&fx), nb, "{to}");
        assert_eq!(exclude(&fx), eb, "{to}");
    }
    assert!(!fx.vault.join("real/m").exists());
    // The notes folder itself and unknown repositories cannot be moved.
    assert!(mv(&fx, "", "x").is_err());
    assert!(mv(&fx, "nope", "x").is_err());
}

#[test]
fn a_linked_worktree_is_not_moved() {
    let fx = with_repo();
    let m = fx.vault.join("repos/m");
    fx.sb
        .git(&m)
        .run(&["branch", "side"], K::Local, None)
        .unwrap();
    let wt = fx.vault.join("repos/w");
    fx.sb
        .git(&m)
        .run(
            &["worktree", "add", "-q", &wt.display().to_string(), "side"],
            K::Local,
            None,
        )
        .unwrap();
    let t = notes(&fx);
    std::fs::write(
        fx.vault.join(".notes.toml"),
        format!("{t}\n[[repo]]\npath = \"repos/w\"\nmode = \"shared\"\n"),
    )
    .unwrap();
    assert!(fx.repos().iter().any(|r| r.root == "repos/w"));
    let e = mv(&fx, "repos/w", "repos/w2").unwrap_err();
    assert!(e.message.contains("worktree"), "{e:?}");
    assert!(wt.join("top.md").is_file());
}

#[test]
fn a_busy_merging_or_unsaved_repository_is_not_moved() {
    let fx = with_repo();
    let (nb, eb) = (notes(&fx), exclude(&fx));
    // Unsaved text in an open note of the repository.
    let (id, base) = fx.open("repos/m/top.md");
    fx.dispatch(Cmd::Journal {
        id,
        base,
        text: "typed\n".into(),
        version: 1,
    })
    .unwrap();
    let e = mv(&fx, "repos/m", "q").unwrap_err();
    assert!(e.message.contains("unsaved"), "{e:?}");
    assert_untouched(&fx, &nb, &eb, "q");
    fx.dispatch(Cmd::Close { id }).unwrap();
    fx.dispatch(Cmd::DiscardRecovery {
        path: vp("repos/m/top.md"),
    })
    .unwrap();
    // A merge in progress.
    lock(&fx.app.git.st)
        .repos
        .get_mut("repos/m")
        .unwrap()
        .merging = true;
    let e = mv(&fx, "repos/m", "q").unwrap_err();
    assert!(e.message.contains("merge"), "{e:?}");
    assert_untouched(&fx, &nb, &eb, "q");
    lock(&fx.app.git.st)
        .repos
        .get_mut("repos/m")
        .unwrap()
        .merging = false;
    // Another git operation holds the lock.
    let g = fx.app.git.op_lock.lock().unwrap();
    let e = mv(&fx, "repos/m", "q").unwrap_err();
    assert_eq!(e.kind, UiErrorKind::Busy);
    drop(g);
    assert_untouched(&fx, &nb, &eb, "q");
    mv(&fx, "repos/m", "q").unwrap();
}

#[test]
fn a_failed_rename_changes_nothing() {
    let fx = with_repo();
    let (nb, eb) = (notes(&fx), exclude(&fx));
    set_fault(Some(Fault::Rename));
    let e = mv(&fx, "repos/m", "deep/er/q").unwrap_err();
    set_fault(None);
    assert!(e.message.contains("injected"), "{e:?}");
    assert_untouched(&fx, &nb, &eb, "deep/er/q");
    // Parents made for the destination are gone again.
    assert!(!fx.vault.join("deep").exists());
}

#[test]
fn a_notes_file_changed_meanwhile_moves_the_folder_back() {
    let fx = with_repo();
    let (_, eb) = (notes(&fx), exclude(&fx));
    set_fault(Some(Fault::NotesChanged));
    let e = mv(&fx, "repos/m", "q").unwrap_err();
    set_fault(None);
    assert!(e.message.contains("changed"), "{e:?}");
    // The other writer's text stays, the folder is back, the excludes are restored.
    assert!(notes(&fx).ends_with("# someone else\n"));
    assert!(notes(&fx).contains("path = \"repos/m\""));
    assert_untouched(&fx, &notes(&fx), &eb, "q");
}

#[test]
fn a_failed_move_back_keeps_everything_and_names_both_folders() {
    let fx = with_repo();
    let nb = notes(&fx);
    set_fault(Some(Fault::NotesChangedAndRenameBack));
    let e = mv(&fx, "repos/m", "q").unwrap_err();
    set_fault(None);
    assert!(
        e.message.contains("repos/m") && e.message.contains('q'),
        "{e:?}"
    );
    // Nothing is deleted: the files are at the new place.
    assert!(fx.vault.join("q/top.md").is_file());
    assert!(fx.vault.join("q/.git").is_dir());
    assert!(notes(&fx).starts_with(&nb));
    // Both paths stay excluded from the vault's backup.
    let ex = exclude(&fx);
    assert!(ex.contains("/repos/m/") && ex.contains("/q/"), "{ex}");
    assert!(fx.events().iter().any(|e| matches!(
        e,
        CoreEvent::Toast { message } if message.contains("repos/m") && message.contains("q")
    )));
}

#[test]
fn the_repositorys_runtime_state_moves_with_it() {
    let fx = with_repo();
    let t = std::time::Instant::now();
    {
        let mut st = lock(&fx.app.git.st);
        let rt = st.repos.get_mut("repos/m").unwrap();
        rt.last_fetch = Some(t);
        rt.synced_for = Some(t);
        rt.keep.insert("kept.md".into());
    }
    mv(&fx, "repos/m", "work/proj").unwrap();
    let st = lock(&fx.app.git.st);
    assert!(!st.repos.contains_key("repos/m"));
    let rt = &st.repos["work/proj"];
    assert_eq!(rt.spec.path, PathBuf::from("work/proj"));
    assert_eq!((rt.last_fetch, rt.synced_for), (Some(t), Some(t)));
    assert!(rt.keep.contains("kept.md"));
    assert_eq!(rt.phase, Phase::Free);
    assert_eq!(st.key_for("work/proj/top.md").as_deref(), Some("work/proj"));
}

#[test]
fn the_watchers_own_rename_after_a_move_changes_nothing() {
    let fx = with_repo();
    std::fs::write(fx.vault.join("repos/m/closed.md"), "# Closed\n").unwrap();
    let (id, _) = fx.open("repos/m/top.md");
    mv(&fx, "repos/m", "work/proj").unwrap();
    let logged = fx.app.changes.since(0).len();
    fx.log.lock().unwrap().clear();
    // What the watcher reports for the rename the move made, late.
    let sleeper: Arc<dyn yantt_vault::settle::Sleeper> = Arc::new(yantt_vault::settle::RealSleeper);
    crate::watch::handle(
        &fx.app,
        &sleeper,
        &[
            WatchEvent::Renamed {
                from: fx.vault.join("repos/m"),
                to: fx.vault.join("work/proj"),
            },
            WatchEvent::Changed(fx.vault.join("work/proj/closed.md")),
        ],
    );
    let ev = fx.events();
    assert!(
        !ev.iter().any(|e| matches!(
            e,
            CoreEvent::DocMoved { .. }
                | CoreEvent::DocChanged { .. }
                | CoreEvent::DocMissing { .. }
                | CoreEvent::Toast { .. }
        )),
        "{ev:?}"
    );
    assert_eq!(fx.app.changes.since(0).len(), logged);
    let doc = lock(&fx.app.inner).vault.as_ref().unwrap().doc(id).unwrap();
    assert_eq!(doc.path.as_str(), "work/proj/top.md");
    assert!(!fx.vault.join("repos/m").exists());
}

#[test]
fn an_operation_sent_during_a_move_waits_for_it() {
    let fx = with_repo();
    let host = fx.app.index_host().unwrap();
    let index = host.wait_index(std::time::Duration::from_secs(10)).unwrap();
    let writer = {
        let (host, index) = (Arc::clone(&host), Arc::clone(&index));
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let r = host.run_op(
                &index,
                yantt_ops::Request::Create {
                    path: vp("repos/m/new.md"),
                    template: None,
                    title: None,
                },
            );
            (r.is_ok(), std::time::Instant::now())
        })
    };
    let start = std::time::Instant::now();
    set_fault(Some(Fault::SlowAfterRename));
    mv(&fx, "repos/m", "work/proj").unwrap();
    set_fault(None);
    let (ok, wrote) = writer.join().unwrap();
    assert!(ok);
    // The write waited for the move (300 ms after the rename), never landing
    // in the folder while it moved.
    assert!(wrote >= start + std::time::Duration::from_millis(300));
    assert!(fx.vault.join("work/proj/top.md").is_file());
    assert!(!fx.vault.join("work/proj/new.md").exists());
}
