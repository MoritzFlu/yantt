//! Index fed by the watcher, and the socket server end to end with the real CLI.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yantt_app::dispatch::dispatch;
use yantt_app::state::AppState;
use yantt_core_types::{Cmd, CoreEvent, Reply, VaultPath};
use yantt_ops::wire::socket_path;

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    rt: PathBuf,
    app: Arc<AppState>,
    log: Arc<Mutex<Vec<CoreEvent>>>,
}

/// `answer`: whether the fake UI answers `contextRequest` events.
fn fx(files: &[(&str, &str)], answer: bool) -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    for (n, t) in files {
        if let Some(p) = Path::new(n).parent() {
            std::fs::create_dir_all(vault.join(p)).unwrap();
        }
        std::fs::write(vault.join(n), t).unwrap();
    }
    let rt = dir.path().join("rt");
    std::fs::create_dir(&rt).unwrap();
    let app = AppState::isolated(dir.path().join("state/state.json"));
    app.set_runtime_dir(Some(rt.clone()));
    let log = Arc::new(Mutex::new(Vec::new()));
    let (l, weak) = (Arc::clone(&log), Arc::downgrade(&app));
    app.set_emit(Arc::new(move |e| {
        if answer
            && let CoreEvent::ContextRequest { id } = &e
            && let Some(app) = weak.upgrade()
        {
            let id = *id;
            drop(std::thread::spawn(move || {
                dispatch(
                    &app,
                    Cmd::ContextReply {
                        id,
                        path: VaultPath::from_rel("a.md").ok(),
                        selection: Some("picked words".into()),
                        cursor_line: Some(3),
                    },
                )
                .unwrap();
            }));
        }
        l.lock().unwrap().push(e);
    }));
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
        root,
        rt,
        app,
        log,
    }
}

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "timeout waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn paths(app: &AppState, q: &str) -> Vec<String> {
    match dispatch(
        app,
        Cmd::Search {
            query: q.into(),
            limit: 50,
        },
    )
    .unwrap()
    {
        Reply::SearchResults { hits, .. } => {
            hits.iter().map(|h| h.path.as_str().to_owned()).collect()
        }
        r => panic!("{r:?}"),
    }
}

impl Fx {
    fn ready(&self) {
        self.app
            .index_host()
            .unwrap()
            .wait_index(Duration::from_secs(20))
            .expect("index built");
    }

    fn put(&self, name: &str, text: &str) {
        let p = self.root.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn sock(&self) -> PathBuf {
        socket_path(&self.rt, &self.root)
    }
}

#[test]
fn watcher_tee_feeds_the_index_for_closed_notes() {
    let f = fx(&[("old.md", "# Old\n\nalpha\n")], false);
    f.ready();
    assert_eq!(paths(&f.app, "alpha"), ["old.md"]);
    // Create.
    f.put("new.md", "# New\n\nbeta\n");
    wait("create", || paths(&f.app, "beta") == ["new.md"]);
    // Modify.
    f.put("new.md", "# New\n\ngamma\n");
    wait("modify", || {
        paths(&f.app, "gamma") == ["new.md"] && paths(&f.app, "beta").is_empty()
    });
    // Rename.
    std::fs::rename(f.root.join("new.md"), f.root.join("moved.md")).unwrap();
    wait("rename", || paths(&f.app, "gamma") == ["moved.md"]);
    // Directory rename.
    f.put("d/in.md", "# In\n\ndelta\n");
    wait("nested create", || paths(&f.app, "delta") == ["d/in.md"]);
    std::fs::rename(f.root.join("d"), f.root.join("e")).unwrap();
    wait("dir rename", || paths(&f.app, "delta") == ["e/in.md"]);
    // Delete.
    std::fs::remove_file(f.root.join("old.md")).unwrap();
    wait("delete", || paths(&f.app, "alpha").is_empty());
    // The UI is told, debounced.
    wait("indexChanged", || {
        f.log
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, CoreEvent::IndexChanged { .. }))
    });
    // Our own saves reach the index through the watcher too.
    let Reply::Opened { id, hash, .. } = dispatch(
        &f.app,
        Cmd::Open {
            path: VaultPath::from_rel("moved.md").unwrap(),
        },
    )
    .unwrap() else {
        panic!()
    };
    let r = dispatch(
        &f.app,
        Cmd::Save {
            id,
            version: 1,
            base: hash,
            force: false,
            text: "# Saved\n\nepsilon\n".into(),
        },
    )
    .unwrap();
    assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
    wait("own save", || paths(&f.app, "epsilon") == ["moved.md"]);
}

#[test]
fn ui_commands_before_and_after_the_index_is_ready() {
    let f = fx(
        &[
            (
                "inbox/x.md",
                "---\ntype: idea\ntopics: [rust, web]\n---\n# X\n",
            ),
            (
                "y.md",
                "---\ntype: idea\ntopics: [rust]\n---\n# Y\n\nsee [[x]]\n",
            ),
        ],
        false,
    );
    f.ready();
    let Reply::Facets {
        types,
        topics,
        inbox,
        indexing,
    } = dispatch(&f.app, Cmd::Facets).unwrap()
    else {
        panic!()
    };
    assert!(!indexing);
    assert_eq!((types[0].name.as_str(), types[0].count), ("idea", 2));
    assert_eq!((topics[0].name.as_str(), topics[0].count), ("rust", 2));
    assert_eq!(inbox, 1);
    let Reply::Notes { notes, .. } = dispatch(&f.app, Cmd::ListNotes).unwrap() else {
        panic!()
    };
    for want in ["inbox/x.md", "y.md"] {
        assert!(notes.iter().any(|n| n.path.as_str() == want), "{want}");
    }
    assert!(notes.iter().all(|n| n.mtime > 1_000_000_000_000));
    let Reply::Backlinks { backlinks, .. } = dispatch(
        &f.app,
        Cmd::Backlinks {
            path: VaultPath::from_rel("inbox/x.md").unwrap(),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(backlinks.len(), 1);
    assert!(backlinks[0].wiki);
    let Reply::Candidates { items, .. } = dispatch(
        &f.app,
        Cmd::Complete {
            kind: yantt_core_types::CompleteKind::WikiLink,
            prefix: "X".into(),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(items[0].stem, "x");
    f.put("ebpf-notes.md", "# eBPF Notes\n");
    wait("ebpf-notes indexed", || {
        paths(&f.app, "ebpf").contains(&"ebpf-notes.md".to_owned())
    });
    let Reply::Candidates { items, .. } = dispatch(
        &f.app,
        Cmd::Complete {
            kind: yantt_core_types::CompleteKind::WikiLink,
            prefix: "Ebpf No".into(),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(items[0].stem, "ebpf-notes");
    let Reply::Template { text, .. } = dispatch(
        &f.app,
        Cmd::RenderTemplate {
            name: "note".into(),
            title: Some("T".into()),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(text.contains("T"));
    let Reply::Opened { path, text, .. } = dispatch(
        &f.app,
        Cmd::Capture {
            title: "Hello World".into(),
            type_: Some("idea".into()),
            topics: vec!["rust".into()],
            body: Some("captured body".into()),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(path.as_str().starts_with("inbox/"), "{path:?}");
    assert!(text.contains("captured body"));
}

#[test]
fn ui_write_commands_reach_open_documents_and_the_index() {
    let f = fx(
        &[
            ("inbox/n.md", "---\ntype: note\n---\n# N\n"),
            ("o.md", "# O\n\nsee [[Some Note]]\n"),
            ("templates/daily.md", "---\ntype: daily\n---\n# {{date}}\n"),
        ],
        false,
    );
    f.ready();
    let vp = |s: &str| VaultPath::from_rel(s).unwrap();
    let Reply::Opened { id, hash, .. } = dispatch(
        &f.app,
        Cmd::Open {
            path: vp("inbox/n.md"),
        },
    )
    .unwrap() else {
        panic!()
    };
    f.log.lock().unwrap().clear();
    let Reply::Written {
        changed, hash: h2, ..
    } = dispatch(
        &f.app,
        Cmd::SetMeta {
            path: vp("inbox/n.md"),
            expect: hash,
            key: "type".into(),
            value: Some(yantt_core_types::MetaInput::Str("idea".into())),
        },
    )
    .unwrap()
    else {
        panic!()
    };
    assert!(changed);
    assert!(
        std::fs::read_to_string(f.root.join("inbox/n.md"))
            .unwrap()
            .contains("type: idea")
    );
    assert!(
        f.log
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, CoreEvent::DocChanged { id: i, .. } if *i == id))
    );
    assert_eq!(paths(&f.app, "type:idea"), ["inbox/n.md"]);
    // Stale hash refused.
    assert!(
        dispatch(
            &f.app,
            Cmd::SetMeta {
                path: vp("inbox/n.md"),
                expect: hash,
                key: "type".into(),
                value: None
            }
        )
        .is_err()
    );
    let Reply::Moved { to, .. } = dispatch(
        &f.app,
        Cmd::Move {
            from: vp("inbox/n.md"),
            to: vp("ideas/n.md"),
            expect: Some(h2),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(to.as_str(), "ideas/n.md");
    assert!(f.root.join("ideas/n.md").exists() && !f.root.join("inbox/n.md").exists());
    assert_eq!(paths(&f.app, "type:idea"), ["ideas/n.md"]);
    let Reply::Created { path, .. } = dispatch(
        &f.app,
        Cmd::CreateNote {
            path: vp("daily/2030-01-01.md"),
            template: Some("daily".into()),
            title: None,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(path.as_str(), "daily/2030-01-01.md");
    assert!(
        std::fs::read_to_string(f.root.join("daily/2030-01-01.md"))
            .unwrap()
            .contains("type: daily")
    );
    assert!(paths(&f.app, "type:daily").contains(&"daily/2030-01-01.md".to_owned()));
    assert!(
        dispatch(
            &f.app,
            Cmd::CreateNote {
                path: vp("daily/2030-01-01.md"),
                template: None,
                title: None
            }
        )
        .is_err()
    );
}

fn cli_path() -> PathBuf {
    static BIN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BIN.get_or_init(build_cli).clone()
}

fn build_cli() -> PathBuf {
    // `target/tmp/..` is the target directory (the test executable itself may live
    // in a separate build directory).
    let profile = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .unwrap()
        .join(if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        });
    let bin = profile.join("yantt");
    if !bin.exists() {
        let st = Command::new(env!("CARGO"))
            .args(["build", "-p", "yantt-cli", "--locked"])
            .status()
            .unwrap();
        assert!(st.success());
    }
    bin
}

fn yantt(f: &Fx, args: &[&str], stdin: Option<&str>) -> Output {
    let mut c = Command::new(cli_path());
    c.env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("XDG_RUNTIME_DIR", &f.rt)
        .env("YANTT_VAULT", &f.root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c
        .spawn()
        .unwrap_or_else(|e| panic!("{e}: {:?}", cli_path()));
    let mut si = child.stdin.take().unwrap();
    if let Some(t) = stdin {
        si.write_all(t.as_bytes()).unwrap();
    }
    drop(si);
    child.wait_with_output().unwrap()
}

#[test]
fn cli_over_the_socket_search_and_cas_replace_reach_open_documents() {
    let f = fx(
        &[
            ("a.md", "# A\n\nwidgets here\n"),
            ("b.md", "# B\n\nother\n"),
        ],
        false,
    );
    wait("socket", || f.sock().exists());
    let Reply::Opened { id, .. } = dispatch(
        &f.app,
        Cmd::Open {
            path: VaultPath::from_rel("a.md").unwrap(),
        },
    )
    .unwrap() else {
        panic!()
    };

    let o = yantt(&f, &["search", "widgets"], None);
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    assert!(
        String::from_utf8_lossy(&o.stdout).starts_with("a.md\t"),
        "{o:?}"
    );
    let o = yantt(&f, &["search", "nonexistentword"], None);
    assert_eq!(o.status.code(), Some(1), "{o:?}");

    let o = yantt(&f, &["--json", "get", "a.md"], None);
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let hash = v["hash"].as_str().unwrap().to_owned();

    // Stale hash: refused with the current hash, nothing written.
    let wrong = "0".repeat(64);
    let o = yantt(
        &f,
        &["replace", "a.md", "--expect", &wrong],
        Some("# A\n\nnope\n"),
    );
    assert_eq!(o.status.code(), Some(3), "{o:?}");
    assert!(
        String::from_utf8_lossy(&o.stderr).contains(&format!("stale: current={hash}")),
        "{o:?}"
    );
    assert_eq!(
        std::fs::read_to_string(f.root.join("a.md")).unwrap(),
        "# A\n\nwidgets here\n"
    );

    // Correct hash: written, and the open document hears about it (invariant 14).
    let o = yantt(
        &f,
        &["replace", "a.md", "--expect", &hash],
        Some("# A\n\nreplaced text\n"),
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    wait("DocChanged", || {
        f.log.lock().unwrap().iter().any(|e| {
            matches!(e, CoreEvent::DocChanged { id: i, text: Some(t), .. }
                if *i == id && t.contains("replaced text"))
        })
    });
    // The write also reached the index.
    wait("index", || paths(&f.app, "replaced") == ["a.md"]);
}

fn hash_of(f: &Fx, name: &str) -> String {
    let o = yantt(f, &["--json", "get", name], None);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    v["hash"].as_str().unwrap().to_owned()
}

#[test]
fn socket_write_origin_reaches_the_open_doc_and_the_seen_snapshot() {
    use yantt_core_types::OriginKind;
    let f = fx(&[("a.md", "# A\n\none\n"), ("b.md", "# B\n\none\n")], false);
    wait("socket", || f.sock().exists());
    let open = |name: &str| {
        let r = dispatch(
            &f.app,
            Cmd::Open {
                path: VaultPath::from_rel(name).unwrap(),
            },
        )
        .unwrap();
        let Reply::Opened {
            id, seen_origin, ..
        } = r
        else {
            panic!()
        };
        (id, seen_origin)
    };
    // Open document: DocChanged names client and operation.
    let (id, _) = open("a.md");
    let h = hash_of(&f, "a.md");
    let o = yantt(
        &f,
        &["--as", "claude-code", "replace", "a.md", "--expect", &h],
        Some("# A\n\ntwo\n"),
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    wait("DocChanged with origin", || {
        f.log.lock().unwrap().iter().any(|e| {
            matches!(e, CoreEvent::DocChanged { id: i, origin, .. }
                if *i == id && origin.kind == OriginKind::Socket
                    && origin.op.as_deref() == Some("replace")
                    && origin.client.as_deref() == Some("claude-code")
                    && origin.at > 0)
        })
    });
    // Closed note with a seen snapshot: the origin comes back on reopen.
    let (id, _) = open("b.md");
    dispatch(&f.app, Cmd::Close { id }).unwrap();
    let h = hash_of(&f, "b.md");
    let o = yantt(
        &f,
        &["--as", "agent-x", "replace", "b.md", "--expect", &h],
        Some("# B\n\ntwo\n"),
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    let r = dispatch(
        &f.app,
        Cmd::Open {
            path: VaultPath::from_rel("b.md").unwrap(),
        },
    )
    .unwrap();
    let Reply::Opened {
        seen_text,
        seen_origin,
        ..
    } = r
    else {
        panic!()
    };
    assert_eq!(seen_text.as_deref(), Some("# B\n\none\n"));
    let o = seen_origin.expect("origin stored with the seen snapshot");
    assert_eq!(
        (o.kind, o.client.as_deref()),
        (OriginKind::Socket, Some("agent-x"))
    );
}

#[test]
fn socket_write_with_a_kept_displaced_file_still_reaches_the_open_doc_and_index() {
    let f = fx(&[("a.md", "# A\n\nwidgets here\n")], false);
    wait("socket", || f.sock().exists());
    f.ready();
    // No watcher: only the direct call of the handler (D26) can report the write.
    drop(f.app.watcher.lock().unwrap().take());
    // The displaced file gets other bytes before it is settled, so it is kept and
    // its removal (the fallback hint) never happens.
    f.app
        .index_host()
        .unwrap()
        .set_settle_hook(Some(Arc::new(|d: &Path| {
            std::fs::write(d, "someone wrote into the old file\n").unwrap();
        })));
    let Reply::Opened { id, .. } = dispatch(
        &f.app,
        Cmd::Open {
            path: VaultPath::from_rel("a.md").unwrap(),
        },
    )
    .unwrap() else {
        panic!()
    };
    let o = yantt(&f, &["--json", "get", "a.md"], None);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let hash = v["hash"].as_str().unwrap().to_owned();
    f.log.lock().unwrap().clear();
    let o = yantt(
        &f,
        &["replace", "a.md", "--expect", &hash],
        Some("# A\n\nreplaced text\n"),
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    let kept = std::fs::read_dir(&f.root)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".yantt-displaced-")
        })
        .count();
    assert_eq!(kept, 1, "the displaced file was kept");
    // Synchronously, before the reply: no waiting.
    assert!(
        f.log.lock().unwrap().iter().any(|e| {
            matches!(e, CoreEvent::DocChanged { id: i, text: Some(t), .. }
                if *i == id && t.contains("replaced text"))
        }),
        "{:?}",
        f.log.lock().unwrap()
    );
    assert_eq!(paths(&f.app, "replaced"), ["a.md"]);
    assert!(paths(&f.app, "widgets").is_empty());
}

#[test]
fn check_open_docs_finds_an_exchange_write_the_watcher_missed() {
    let f = fx(&[("a.md", "# A\n\none\n")], false);
    f.ready();
    drop(f.app.watcher.lock().unwrap().take());
    let Reply::Opened { id, .. } = dispatch(
        &f.app,
        Cmd::Open {
            path: VaultPath::from_rel("a.md").unwrap(),
        },
    )
    .unwrap() else {
        panic!()
    };
    f.log.lock().unwrap().clear();
    // Nothing changed: no event.
    assert!(matches!(
        dispatch(&f.app, Cmd::CheckOpenDocs),
        Ok(Reply::Ok)
    ));
    assert!(
        !f.log
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, CoreEvent::DocChanged { .. }))
    );
    // An external writer swaps a new file in with RENAME_EXCHANGE.
    let tmp = f.root.join("tmp-writer");
    std::fs::write(&tmp, "# A\n\ntwo\n").unwrap();
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        &tmp,
        rustix::fs::CWD,
        f.root.join("a.md"),
        rustix::fs::RenameFlags::EXCHANGE,
    )
    .unwrap();
    std::fs::remove_file(&tmp).unwrap();
    dispatch(&f.app, Cmd::CheckOpenDocs).unwrap();
    assert!(
        f.log.lock().unwrap().iter().any(|e| {
            matches!(e, CoreEvent::DocChanged { id: i, text: Some(t), .. }
                if *i == id && t.contains("two"))
        }),
        "{:?}",
        f.log.lock().unwrap()
    );
    // Reported once: the core has observed it now.
    f.log.lock().unwrap().clear();
    dispatch(&f.app, Cmd::CheckOpenDocs).unwrap();
    assert!(
        !f.log
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, CoreEvent::DocChanged { .. }))
    );
}

#[test]
fn context_round_trip_over_the_socket() {
    let f = fx(&[("a.md", "# A\n")], true);
    wait("socket", || f.sock().exists());
    let o = yantt(&f, &["context"], None);
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["path"], "a.md");
    assert_eq!(v["selection"], "picked words");
    assert_eq!(v["cursor_line"], 3);
}

#[test]
fn context_without_a_window_is_an_error() {
    let f = fx(&[("a.md", "# A\n")], false);
    wait("socket", || f.sock().exists());
    let t = Instant::now();
    let o = yantt(&f, &["context"], None);
    assert_ne!(o.status.code(), Some(0), "{o:?}");
    assert!(t.elapsed() < Duration::from_secs(8));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("context"),
        "{o:?}"
    );
}

#[test]
fn switching_vaults_closes_the_old_socket() {
    let f = fx(&[("a.md", "# A\n")], false);
    wait("socket", || f.sock().exists());
    let other = f._dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    dispatch(
        &f.app,
        Cmd::OpenVault {
            path: other.display().to_string(),
        },
    )
    .unwrap();
    wait("old socket gone", || !f.sock().exists());
    let new = socket_path(&f.rt, &other.canonicalize().unwrap());
    wait("new socket", || new.exists());
    yantt_app::indexer::shutdown(&f.app);
    assert!(!new.exists(), "socket unlinked on shutdown");
}

fn open_doc(f: &Fx, name: &str) -> (yantt_core_types::DocId, yantt_core_types::ContentHash) {
    let r = dispatch(
        &f.app,
        Cmd::Open {
            path: VaultPath::from_rel(name).unwrap(),
        },
    )
    .unwrap();
    let Reply::Opened { id, hash, .. } = r else {
        panic!()
    };
    (id, hash)
}

#[test]
fn ui_writes_are_local_and_not_listed_as_changes_since_seen() {
    use yantt_core_types::{MetaInput, OriginKind};
    let f = fx(&[("a.md", "# A\n\none\n"), ("b.md", "# B\n\none\n")], false);
    wait("socket", || f.sock().exists());
    f.ready();
    // Open note: the UI's own SetMeta arrives as a local change.
    let (id, hash) = open_doc(&f, "a.md");
    dispatch(
        &f.app,
        Cmd::SetMeta {
            path: VaultPath::from_rel("a.md").unwrap(),
            expect: hash,
            key: "type".into(),
            value: Some(MetaInput::Str("idea".into())),
        },
    )
    .unwrap();
    wait("local DocChanged", || {
        f.log.lock().unwrap().iter().any(|e| {
            matches!(e, CoreEvent::DocChanged { id: i, origin, .. }
                if *i == id && origin.kind == OriginKind::Local && origin.client.is_none())
        })
    });
    // Closed note changed by the UI: not "changed since you looked".
    let (idb, hb) = open_doc(&f, "b.md");
    dispatch(&f.app, Cmd::Close { id: idb }).unwrap();
    dispatch(
        &f.app,
        Cmd::SetMeta {
            path: VaultPath::from_rel("b.md").unwrap(),
            expect: hb,
            key: "type".into(),
            value: Some(MetaInput::Str("idea".into())),
        },
    )
    .unwrap();
    let Reply::ChangedNotes { notes, indexing } = dispatch(&f.app, Cmd::ChangedNotes).unwrap()
    else {
        panic!()
    };
    assert!(!indexing);
    assert!(notes.iter().all(|n| n.path.as_str() != "b.md"), "{notes:?}");
}

#[test]
fn changed_since_seen_lists_closed_notes_with_origin_and_mark_seen_clears_them() {
    use yantt_core_types::OriginKind;
    let f = fx(&[("b.md", "# B\n\none\n"), ("c.md", "# C\n\none\n")], false);
    wait("socket", || f.sock().exists());
    f.ready();
    for n in ["b.md", "c.md"] {
        let (id, _) = open_doc(&f, n);
        dispatch(&f.app, Cmd::Close { id }).unwrap();
    }
    let list = |f: &Fx| {
        let Reply::ChangedNotes { notes, .. } = dispatch(&f.app, Cmd::ChangedNotes).unwrap() else {
            panic!()
        };
        notes
    };
    assert!(list(&f).is_empty());
    let h = hash_of(&f, "b.md");
    let o = yantt(
        &f,
        &["--as", "agent-x", "replace", "b.md", "--expect", &h],
        Some("# B\n\ntwo\n"),
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    // An editor-less write by another process is listed as external.
    f.put("c.md", "# C\n\nchanged by hand\n");
    wait("both listed", || list(&f).len() == 2);
    let notes = list(&f);
    let b = notes.iter().find(|n| n.path.as_str() == "b.md").unwrap();
    assert_eq!(
        (
            b.origin.kind,
            b.origin.client.as_deref(),
            b.line,
            b.snippet.as_str()
        ),
        (OriginKind::Socket, Some("agent-x"), 3, "two")
    );
    assert!(b.at > 0);
    let c = notes.iter().find(|n| n.path.as_str() == "c.md").unwrap();
    assert_eq!(
        (c.origin.kind, c.origin.client.as_deref()),
        (OriginKind::External, None)
    );
    dispatch(
        &f.app,
        Cmd::MarkSeen {
            path: VaultPath::from_rel("b.md").unwrap(),
        },
    )
    .unwrap();
    let left: Vec<_> = list(&f)
        .iter()
        .map(|n| n.path.as_str().to_owned())
        .collect();
    assert_eq!(left, ["c.md"]);
}

#[test]
fn refused_save_names_who_wrote_the_disk() {
    use yantt_core_types::OriginKind;
    let f = fx(&[("a.md", "# A\n\none\n")], false);
    wait("socket", || f.sock().exists());
    f.ready();
    let (id, hash) = open_doc(&f, "a.md");
    let o = yantt(
        &f,
        &[
            "--as",
            "claude-code",
            "replace",
            "a.md",
            "--expect",
            &hash.to_hex(),
        ],
        Some("# A\n\ntwo\n"),
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    wait("DocChanged", || {
        f.log
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, CoreEvent::DocChanged { .. }))
    });
    // The editor still has the old base: the save is refused with the cause.
    let r = dispatch(
        &f.app,
        Cmd::Save {
            id,
            version: 1,
            base: hash,
            force: false,
            text: "# A\n\nmine\n".into(),
        },
    )
    .unwrap();
    let Reply::Conflict { origin, .. } = r else {
        panic!("expected conflict, got {r:?}")
    };
    assert_eq!(
        (origin.kind, origin.client.as_deref(), origin.op.as_deref()),
        (OriginKind::Socket, Some("claude-code"), Some("replace"))
    );
}

#[test]
fn todo_commands_and_cli_share_one_pipeline_with_origins() {
    use yantt_core_types::{OriginKind, TodoQuery, TodoRef};
    let f = fx(
        &[(
            "todos/inbox.md",
            "---\ntype: todos\n---\n# Inbox\n\n- [ ] first\n",
        )],
        false,
    );
    f.ready();
    wait("socket", || f.sock().exists());
    let vp = |s: &str| VaultPath::from_rel(s).unwrap();
    let Reply::Opened { id, .. } = dispatch(
        &f.app,
        Cmd::Open {
            path: vp("todos/inbox.md"),
        },
    )
    .unwrap() else {
        panic!()
    };
    let list = |q: TodoQuery| match dispatch(&f.app, Cmd::TodoList { query: q }).unwrap() {
        Reply::Todos {
            items, indexing, ..
        } => {
            assert!(!indexing);
            items
        }
        r => panic!("{r:?}"),
    };
    let item = list(TodoQuery::default()).remove(0);
    f.log.lock().unwrap().clear();
    // The user's own action: local, never marked.
    let Reply::TodoWritten { write } = dispatch(
        &f.app,
        Cmd::TodoSetStatus {
            target: TodoRef {
                path: Some(item.path.clone()),
                line: Some(item.line),
                ..TodoRef::default()
            },
            expect: item.file_hash,
            status: "in-progress".into(),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(write.id.is_some());
    assert!(f.log.lock().unwrap().iter().any(|e| matches!(
        e,
        CoreEvent::DocChanged { id: i, origin, .. } if *i == id && origin.kind == OriginKind::Local
    )));
    assert_eq!(list(TodoQuery::default())[0].status, "in-progress");
    // An agent through the socket: attributed, and visible in the next query.
    f.log.lock().unwrap().clear();
    let o = yantt(
        &f,
        &[
            "--as",
            "claude-code",
            "todo",
            "add",
            "from the agent",
            "--due",
            "tomorrow",
        ],
        None,
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    wait("DocChanged from the socket", || {
        f.log.lock().unwrap().iter().any(|e| {
            matches!(e, CoreEvent::DocChanged { id: i, origin, .. }
                if *i == id && origin.kind == OriginKind::Socket
                    && origin.op.as_deref() == Some("todo_add")
                    && origin.client.as_deref() == Some("claude-code"))
        })
    });
    let items = list(TodoQuery::default());
    assert_eq!(items.len(), 2);
    assert!(items[1].due.is_some());
    // Groups: create, list, delete through the UI commands.
    assert!(matches!(
        dispatch(
            &f.app,
            Cmd::TodoGroupCreate {
                name: "Paper".into()
            }
        ),
        Ok(Reply::TodoWritten { .. })
    ));
    let e = dispatch(
        &f.app,
        Cmd::TodoGroupDelete {
            group: "inbox".into(),
        },
    )
    .unwrap_err();
    assert_eq!(e.kind, yantt_core_types::UiErrorKind::Command, "{e:?}");
    let Reply::TodoGroups {
        groups, settings, ..
    } = dispatch(&f.app, Cmd::TodoGroups).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["inbox", "paper"]
    );
    assert_eq!(settings.statuses.len(), 3);
    let Reply::TodoDate { date, .. } = dispatch(
        &f.app,
        Cmd::TodoParseDate {
            input: "+1d".into(),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(date.is_some());
}

/// 0.5 (D94): a note the app creates (new note, capture, template, daily, task group file) must
/// reach the UI's note lists at once: the index is updated before the reply and an
/// `IndexChanged` event invalidates the UI's cached lists even though the watcher echo is
/// filtered out (no later event would ever do it).
#[test]
fn app_created_notes_are_announced_to_the_ui_at_once() {
    let f = fx(
        &[("templates/daily.md", "---\ntype: daily\n---\n# {{date}}\n")],
        false,
    );
    f.ready();
    let vp = |s: &str| VaultPath::from_rel(s).unwrap();
    // The build announces itself; let that settle before counting.
    wait("initial IndexChanged", || {
        f.log
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, CoreEvent::IndexChanged { .. }))
    });
    let announced = |f: &Fx| {
        f.log
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, CoreEvent::IndexChanged { .. }))
            .count()
    };
    let list_has = |f: &Fx, path: &str| match dispatch(&f.app, Cmd::ListNotes).unwrap() {
        Reply::Notes { notes, .. } => notes.iter().any(|n| n.path.as_str() == path),
        r => panic!("{r:?}"),
    };
    let mut seen = announced(&f);
    let step = |f: &Fx, seen: &mut usize, what: &str, cmd: Cmd, path: &str| {
        dispatch(&f.app, cmd).unwrap();
        assert!(list_has(f, path), "{what}: {path} is not in the note list");
        let now = announced(f);
        assert!(
            now > *seen,
            "{what}: no IndexChanged after the app created {path}"
        );
        *seen = now;
    };
    step(
        &f,
        &mut seen,
        "new note",
        Cmd::CreateNote {
            path: vp("fresh.md"),
            template: None,
            title: Some("Fresh".into()),
        },
        "fresh.md",
    );
    step(
        &f,
        &mut seen,
        "template/daily",
        Cmd::CreateNote {
            path: vp("daily/2030-01-02.md"),
            template: Some("daily".into()),
            title: None,
        },
        "daily/2030-01-02.md",
    );
    let Reply::Opened { path: captured, .. } = dispatch(
        &f.app,
        Cmd::Capture {
            title: "Captured Thing".into(),
            type_: None,
            topics: vec![],
            body: None,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(
        list_has(&f, captured.as_str()),
        "capture: not in the note list"
    );
    assert!(announced(&f) > seen, "capture: no IndexChanged");
    seen = announced(&f);
    step(
        &f,
        &mut seen,
        "task group file",
        Cmd::TodoGroupCreate {
            name: "Errands".into(),
        },
        "todos/errands.md",
    );
}

#[test]
fn explorer_folder_ops_trash_restore_and_move_fix_links_and_index() {
    let f = fx(
        &[
            ("proj/a.md", "# A\n"),
            ("proj/sub/b.md", "# B\n"),
            ("proj/pic.png", "png"),
            ("other/c.md", "# C\nsee [[a]] and [[proj/sub/b]]\n"),
            ("todos/inbox.md", "---\ntype: todos\n---\n# Inbox\n"),
            (
                "templates/x.md",
                "---\ntype: tpl\ntopics: [zz]\n---\n- [ ] {{t}}\n",
            ),
        ],
        false,
    );
    f.ready();
    let vp = |s: &str| VaultPath::from_rel(s).unwrap();
    let titles = |f: &Fx| match dispatch(&f.app, Cmd::ListNotes).unwrap() {
        Reply::Notes { notes, .. } => notes
            .iter()
            .map(|n| n.path.as_str().to_owned())
            .collect::<Vec<_>>(),
        r => panic!("{r:?}"),
    };
    // Facets leave out task files and templates.
    match dispatch(&f.app, Cmd::Facets).unwrap() {
        Reply::Facets { types, topics, .. } => {
            assert!(types.iter().all(|t| t.name != "todos" && t.name != "tpl"));
            assert!(topics.iter().all(|t| t.name != "zz"));
        }
        r => panic!("{r:?}"),
    }
    // The outline for quick-open `note#heading`.
    let Reply::Headings { headings } = dispatch(
        &f.app,
        Cmd::Headings {
            path: vp("other/c.md"),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!((headings[0].text.as_str(), headings[0].line), ("C", 1));
    // Template placeholders are no tasks of the vault.
    let Reply::Todos { items, .. } = dispatch(
        &f.app,
        Cmd::TodoList {
            query: yantt_core_types::TodoQuery {
                groups: vec![],
                statuses: vec![],
                today: false,
                open: false,
                text: None,
                scheduled_before: None,
                due_before: None,
                include_notes: true,
            },
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(
        items
            .iter()
            .all(|i| !i.path.as_str().starts_with("templates/"))
    );
    // New folder; an existing one is refused.
    dispatch(
        &f.app,
        Cmd::Mkdir {
            path: vp("fresh/inner"),
        },
    )
    .unwrap();
    assert!(f.root.join("fresh/inner").is_dir());
    assert!(dispatch(&f.app, Cmd::Mkdir { path: vp("fresh") }).is_err());
    // Folder move: notes, other files and links follow.
    let Reply::FolderMoved { moved, skipped, .. } = dispatch(
        &f.app,
        Cmd::MoveDir {
            from: vp("proj"),
            to: vp("archive/proj"),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!((moved, skipped.len()), (3, 0), "{skipped:?}");
    assert!(!f.root.join("proj").exists());
    assert!(f.root.join("archive/proj/pic.png").is_file());
    let t = titles(&f);
    assert!(
        t.contains(&"archive/proj/sub/b.md".to_owned()) && !t.contains(&"proj/a.md".to_owned())
    );
    let c = std::fs::read_to_string(f.root.join("other/c.md")).unwrap();
    assert!(c.contains("archive/proj/sub/b"), "{c}");
    assert!(
        dispatch(
            &f.app,
            Cmd::MoveDir {
                from: vp("archive"),
                to: vp("archive/in"),
            }
        )
        .is_err()
    );
    // Trash and restore.
    let Reply::Trashed { trash, .. } = dispatch(
        &f.app,
        Cmd::Trash {
            path: vp("other/c.md"),
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(!f.root.join("other/c.md").exists());
    assert!(!titles(&f).contains(&"other/c.md".to_owned()));
    assert!(f.root.join(".trash").join(&trash).is_file());
    dispatch(
        &f.app,
        Cmd::Restore {
            trash: trash.clone(),
            to: vp("other/c.md"),
        },
    )
    .unwrap();
    assert!(titles(&f).contains(&"other/c.md".to_owned()));
    // The restore leaves no empty folders behind; the Trash view lists what is still in there.
    assert!(
        !f.root
            .join(".trash")
            .join(trash.split('/').next().unwrap())
            .exists()
    );
    let items = |f: &Fx| match dispatch(&f.app, Cmd::TrashList).unwrap() {
        Reply::TrashItems { items } => items,
        r => panic!("{r:?}"),
    };
    assert!(items(&f).is_empty());
    let Reply::Trashed { trash: t1, .. } = dispatch(
        &f.app,
        Cmd::Trash {
            path: vp("other/c.md"),
        },
    )
    .unwrap() else {
        panic!()
    };
    let Reply::Trashed { trash: t2, .. } = dispatch(
        &f.app,
        Cmd::Trash {
            path: vp("archive/proj/sub"),
        },
    )
    .unwrap() else {
        panic!()
    };
    let list = items(&f);
    assert_eq!(list.len(), 2, "{list:?}");
    let sub = list.iter().find(|i| i.path == "archive/proj/sub").unwrap();
    assert!(sub.is_dir);
    assert_eq!(sub.id, t2);
    assert!(!list.iter().find(|i| i.path == "other/c.md").unwrap().is_dir);
    dispatch(&f.app, Cmd::TrashPurge { trash: t2.clone() }).unwrap();
    assert!(!f.root.join(".trash").join(&t2).exists());
    assert_eq!(items(&f).len(), 1);
    assert!(
        dispatch(
            &f.app,
            Cmd::TrashPurge {
                trash: "../x".into()
            }
        )
        .is_err()
    );
    dispatch(
        &f.app,
        Cmd::Restore {
            trash: t1,
            to: vp("other/c.md"),
        },
    )
    .unwrap();
    assert!(
        dispatch(
            &f.app,
            Cmd::Restore {
                trash: "../x".into(),
                to: vp("zz.md"),
            }
        )
        .is_err()
    );
}

#[test]
fn keep_mine_is_reported_to_the_agent_by_log_and_context() {
    let f = fx(&[("a.md", "# A\n\none\n")], true);
    wait("socket", || f.sock().exists());
    f.ready();
    let (id, hash) = open_doc(&f, "a.md");
    let o = yantt(
        &f,
        &[
            "--as",
            "claude-code",
            "replace",
            "a.md",
            "--expect",
            &hash.to_hex(),
        ],
        Some("# A\n\nagent text\n"),
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    wait("DocChanged", || {
        f.log
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, CoreEvent::DocChanged { .. }))
    });
    // The agent's own write is listed.
    let o = yantt(&f, &["log"], None);
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    assert!(out.contains("claude-code\ta.md\twrote"), "{out}");
    // The user keeps their version: a forced save over the agent's text.
    let r = dispatch(
        &f.app,
        Cmd::Save {
            id,
            version: 1,
            base: hash,
            force: true,
            text: "# A\n\nuser text\n".into(),
        },
    )
    .unwrap();
    assert!(matches!(r, Reply::Saved { .. }), "{r:?}");
    wait("overwritten entry", || {
        String::from_utf8_lossy(&yantt(&f, &["log", "--since", "1h"], None).stdout)
            .contains("overwritten")
    });
    let o = yantt(&f, &["log", "--since", "1h"], None);
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        out.contains("user kept their version; your text saved as conflict copy"),
        "{out}"
    );
    let o = yantt(&f, &["--json", "log"], None);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(
        v["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "overwritten" && e["affected"] == "claude-code"),
        "{v}"
    );
    let o = yantt(&f, &["context"], None);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["events"][0]["kind"], "overwritten", "{v}");
    assert!(
        v["events"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("conflict copy")
    );
    // A bad span is a usage error.
    assert_eq!(
        yantt(&f, &["log", "--since", "soon"], None).status.code(),
        Some(2)
    );
}

#[test]
fn strip_apply_names_a_note_changed_since_the_preview() {
    let f = fx(&[("r/a.md", "---\ntype: note\n---\n# A\n")], false);
    f.ready();
    let vp = |s: &str| VaultPath::from_rel(s).unwrap();
    let kinds = yantt_core_types::StripKinds {
        frontmatter: true,
        ids: true,
        fields: true,
    };
    let old = yantt_core_types::ContentHash::of(b"---\ntype: note\n---\n# A\n");
    std::fs::write(f.root.join("r/a.md"), "---\ntype: note\n---\n# A changed\n").unwrap();
    let Reply::StripApplied { written, skipped } = dispatch(
        &f.app,
        Cmd::StripApply {
            files: vec![yantt_core_types::StripTarget {
                path: vp("r/a.md"),
                expect: old,
            }],
            kinds,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(written.is_empty());
    assert_eq!(skipped, ["r/a.md: changed since the preview"]);
}
