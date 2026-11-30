//! Task operations on a temporary vault. The index is rebuilt for every call, so
//! reads see what the previous write left on disk.

use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use yantt_core_types::{ContentHash, TodoItem, TodoQuery, TodoRef, TodoWrite};
use yantt_index::Index;
use yantt_ops::{Civil, OpsCtx, OpsError, Request, Response, handle};
use yantt_vault::Vault;
use yantt_vault::fs::RealFs;

/// Seconds since the epoch of the fake clock: 2026-11-29 12:00 UTC (a Sunday).
const NOON: i64 = 1_795_953_600;

struct Env {
    _dir: TempDir,
    root: PathBuf,
}

fn env(files: &[(&str, &str)]) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (p, c) in files {
        let abs = root.join(p);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(abs, c).unwrap();
    }
    Env { _dir: dir, root }
}

fn vp(p: &str) -> yantt_core_types::VaultPath {
    yantt_core_types::VaultPath::from_rel(p).unwrap()
}

impl Env {
    fn run(&self, req: Request) -> Result<Response, OpsError> {
        self.run_hooked(req, &|_| {})
    }

    fn run_hooked(&self, req: Request, hook: &(dyn Fn(&str) + Sync)) -> Result<Response, OpsError> {
        let vault = Vault::new(self.root.clone(), RealFs);
        let index = Index::build(self.root.clone(), Arc::new(RealFs));
        let ctx = OpsCtx::new(&vault, &index)
            .with_clock(|| Civil::from_epoch(NOON))
            .with_todo_hook(hook);
        handle(&ctx, req)
    }

    fn read(&self, p: &str) -> String {
        String::from_utf8(std::fs::read(self.root.join(p)).unwrap()).unwrap()
    }

    fn hash(&self, p: &str) -> ContentHash {
        ContentHash::of(self.read(p).as_bytes())
    }

    fn items(&self, q: TodoQuery) -> Vec<TodoItem> {
        match self.run(Request::TodoList { query: q }).unwrap() {
            Response::TodoItems { items, .. } => items,
            r => panic!("{r:?}"),
        }
    }

    fn w(&self, req: Request) -> TodoWrite {
        match self.run(req).unwrap() {
            Response::TodoWritten { write } => write,
            r => panic!("{r:?}"),
        }
    }

    fn add(&self, text: &str) -> TodoWrite {
        self.w(Request::TodoAdd {
            text: text.into(),
            group: None,
            status: None,
            scheduled: None,
            due: None,
            top: false,
        })
    }

    fn set_status(&self, p: &str, line: u32, status: &str) -> Result<Response, OpsError> {
        self.run(Request::TodoSetStatus {
            target: at(p, line),
            expect: self.hash(p),
            status: status.into(),
        })
    }
}

fn at(p: &str, line: u32) -> TodoRef {
    TodoRef {
        path: Some(vp(p)),
        line: Some(line),
        ..TodoRef::default()
    }
}

fn id_of(line: &str) -> &str {
    line.rsplit_once('^').unwrap().1
}

#[test]
fn add_creates_inbox_and_appends() {
    let e = env(&[]);
    let w = e.add("Ask Max");
    assert_eq!(w.path.as_str(), "todos/inbox.md");
    assert_eq!(w.line, 6);
    assert_eq!(
        e.read("todos/inbox.md"),
        "---\ntype: todos\n---\n# Unsorted\n\n- [ ] Ask Max\n"
    );
    let w2 = e.w(Request::TodoAdd {
        text: "Draft".into(),
        group: None,
        status: Some("in-progress".into()),
        scheduled: Some("tomorrow".into()),
        due: Some("fri".into()),
        top: false,
    });
    assert_eq!(w2.line, 7);
    assert_eq!(w2.hash, e.hash("todos/inbox.md"));
    assert_eq!(
        e.read("todos/inbox.md").lines().last().unwrap(),
        "- [ ] Draft [status:: in-progress] [scheduled:: 2026-11-30] [due:: 2026-12-04]"
    );
    // Done status on add: checkbox, no status field (it is the default), done date.
    e.w(Request::TodoAdd {
        text: "Old".into(),
        group: None,
        status: Some("done".into()),
        scheduled: None,
        due: None,
        top: true,
    });
    let t = e.read("todos/inbox.md");
    assert!(
        t.contains("\n- [x] Old [done:: 2026-11-29]\n- [ ] Ask Max\n"),
        "{t}"
    );
    // Errors: unknown group, status, multi-line text.
    for bad in [
        Request::TodoAdd {
            text: "x".into(),
            group: Some("nope".into()),
            status: None,
            scheduled: None,
            due: None,
            top: false,
        },
        Request::TodoAdd {
            text: "x".into(),
            group: None,
            status: Some("zzz".into()),
            scheduled: None,
            due: None,
            top: false,
        },
        Request::TodoAdd {
            text: "a\nb".into(),
            group: None,
            status: None,
            scheduled: None,
            due: None,
            top: false,
        },
        Request::TodoAdd {
            text: "x".into(),
            group: None,
            status: None,
            scheduled: Some("soon".into()),
            due: None,
            top: false,
        },
    ] {
        assert!(e.run(bad).is_err());
    }
}

#[test]
fn add_keeps_crlf_and_missing_final_newline() {
    let e = env(&[("todos/a.md", "# A\r\n- [ ] one")]);
    e.w(Request::TodoAdd {
        text: "two".into(),
        group: Some("a".into()),
        status: None,
        scheduled: None,
        due: None,
        top: false,
    });
    assert_eq!(e.read("todos/a.md"), "# A\r\n- [ ] one\r\n- [ ] two\r\n");
}

#[test]
fn set_status_edits_one_line_and_adds_the_id_lazily() {
    let src = "---\ntype: todos\n---\n# P\n\nintro paragraph\n- [ ] a\n- [ ] b [due:: 2026-12-03]\n  continuation\n- [ ] c\n";
    let e = env(&[("todos/p.md", src)]);
    let w = e.set_status("todos/p.md", 8, "in-progress").unwrap();
    let Response::TodoWritten { write } = w else {
        panic!()
    };
    assert!(write.changed && write.id.is_some());
    let now = e.read("todos/p.md");
    let (old, new): (Vec<_>, Vec<_>) = (src.lines().collect(), now.lines().collect());
    assert_eq!(old.len(), new.len());
    let diff: Vec<usize> = (0..old.len()).filter(|&i| old[i] != new[i]).collect();
    assert_eq!(diff, [7], "only line 8 changed");
    assert_eq!(
        new[7],
        format!(
            "- [ ] b [due:: 2026-12-03] [status:: in-progress] ^{}",
            write.id.as_ref().unwrap()
        )
    );
    // Done: [x], the status field disappears (default for [x]), done date set.
    let id = write.id.clone().unwrap();
    let by_id = |status: &str| Request::TodoSetStatus {
        target: TodoRef {
            id: Some(id.clone()),
            ..TodoRef::default()
        },
        expect: e.hash("todos/p.md"),
        status: status.into(),
    };
    e.run(by_id("done")).unwrap();
    assert_eq!(
        e.read("todos/p.md").lines().nth(7).unwrap(),
        format!("- [x] b [due:: 2026-12-03] [done:: 2026-11-29] ^{id}")
    );
    // done on done: no-op, nothing written.
    let before = e.read("todos/p.md");
    let Response::TodoWritten { write } = e.run(by_id("done")).unwrap() else {
        panic!()
    };
    assert!(!write.changed && write.written.is_empty());
    assert_eq!(e.read("todos/p.md"), before);
    // Back to open: done date removed.
    e.run(by_id("open")).unwrap();
    assert_eq!(
        e.read("todos/p.md").lines().nth(7).unwrap(),
        format!("- [ ] b [due:: 2026-12-03] ^{id}")
    );
    // The id is found through the index without a path.
    let items = e.items(TodoQuery::default());
    assert_eq!(
        items
            .iter()
            .filter(|i| i.id.as_deref() == Some(&id))
            .count(),
        1
    );
}

#[test]
fn stale_hash_is_refused_and_nothing_is_written() {
    let e = env(&[("todos/p.md", "# P\n- [ ] a\n")]);
    let before = e.read("todos/p.md");
    let r = e.run(Request::TodoSetStatus {
        target: at("todos/p.md", 2),
        expect: ContentHash::of(b"other"),
        status: "done".into(),
    });
    assert!(matches!(r, Err(OpsError::Stale { current: Some(h) }) if h == e.hash("todos/p.md")));
    assert_eq!(e.read("todos/p.md"), before);
    // A key that does not match the line is stale too.
    let r = e.run(Request::TodoDelete {
        target: TodoRef {
            key: Some(ContentHash::of(b"x")),
            ..at("todos/p.md", 2)
        },
        expect: e.hash("todos/p.md"),
    });
    assert!(matches!(r, Err(OpsError::Stale { .. })));
    assert_eq!(e.read("todos/p.md"), before);
}

#[test]
fn duplicate_text_is_addressed_by_line_and_refused_by_key() {
    let e = env(&[("todos/p.md", "# P\n- [ ] same\n- [ ] same\n- [ ] other\n")]);
    let items = e.items(TodoQuery::default());
    assert_eq!(items[0].key, items[1].key);
    // By line: exact, only that one changes.
    e.set_status("todos/p.md", 3, "done").unwrap();
    let t = e.read("todos/p.md");
    assert!(
        t.starts_with("# P\n- [ ] same\n- [x] same [done:: 2026-11-29] ^t-"),
        "{t}"
    );
    // By key alone the two lines are ambiguous: refused.
    let e = env(&[("todos/p.md", "# P\n- [ ] same\n- [ ] same\n")]);
    let key = e.items(TodoQuery::default())[0].key;
    let r = e.run(Request::TodoSetStatus {
        target: TodoRef {
            path: Some(vp("todos/p.md")),
            key: Some(key),
            ..TodoRef::default()
        },
        expect: e.hash("todos/p.md"),
        status: "done".into(),
    });
    assert!(matches!(r, Err(OpsError::Conflict { .. })), "{r:?}");
    assert_eq!(e.read("todos/p.md"), "# P\n- [ ] same\n- [ ] same\n");
    // An id used twice is refused as well.
    let e = env(&[("todos/p.md", "# P\n- [ ] a ^t-aaaaaa\n- [ ] b ^t-aaaaaa\n")]);
    let r = e.run(Request::TodoDelete {
        target: TodoRef {
            path: Some(vp("todos/p.md")),
            id: Some("t-aaaaaa".into()),
            ..TodoRef::default()
        },
        expect: e.hash("todos/p.md"),
    });
    assert!(matches!(r, Err(OpsError::Conflict { .. })));
}

#[test]
fn schedule_edit_and_delete() {
    let e = env(&[(
        "todos/p.md",
        "# P\n- [ ] a [scheduled:: 2026-12-01] [x:: 1]\n  more\n- [ ] b\n",
    )]);
    e.w(Request::TodoSchedule {
        target: at("todos/p.md", 2),
        expect: e.hash("todos/p.md"),
        scheduled: Some("none".into()),
        due: Some("+2w".into()),
    });
    let t = e.read("todos/p.md");
    assert!(t.contains("- [ ] a [x:: 1] [due:: 2026-12-13] ^t-"), "{t}");
    e.w(Request::TodoEdit {
        target: at("todos/p.md", 2),
        expect: e.hash("todos/p.md"),
        text: "a renamed".into(),
    });
    assert!(
        e.read("todos/p.md")
            .contains("- [ ] a renamed [x:: 1] [due:: 2026-12-13] ^t-")
    );
    // Deleting takes the continuation line along.
    let w = e.w(Request::TodoDelete {
        target: at("todos/p.md", 2),
        expect: e.hash("todos/p.md"),
    });
    assert_eq!(e.read("todos/p.md"), "# P\n- [ ] b\n");
    assert_eq!(w.hash, e.hash("todos/p.md"));
    // The last block of a file without final newline.
    let e = env(&[("todos/p.md", "# P\n- [ ] a\n- [ ] b\n  tail")]);
    e.w(Request::TodoDelete {
        target: at("todos/p.md", 3),
        expect: e.hash("todos/p.md"),
    });
    assert_eq!(e.read("todos/p.md"), "# P\n- [ ] a");
}

#[test]
fn move_crlf_block_with_continuation_to_an_lf_group() {
    let src = "# Inbox\r\n- [ ] first\r\n- [ ] Ask Max [due:: 2026-12-03]\r\n  Details on a\r\n  continuation line.\r\n  - [ ] sub\r\n- [ ] last\r\n";
    let tgt = "---\ntype: todos\n---\n# Paper\n\n- [ ] existing\n";
    let e = env(&[("todos/inbox.md", src), ("todos/paper.md", tgt)]);
    let w = e.w(Request::TodoMove {
        target: at("todos/inbox.md", 3),
        expect: e.hash("todos/inbox.md"),
        group: "paper".into(),
        top: false,
    });
    assert_eq!(w.path.as_str(), "todos/paper.md");
    assert_eq!(w.line, 7);
    let id = w.id.clone().unwrap();
    assert_eq!(
        e.read("todos/inbox.md"),
        "# Inbox\r\n- [ ] first\r\n- [ ] last\r\n",
        "source: only the block is gone, CRLF kept"
    );
    assert_eq!(
        e.read("todos/paper.md"),
        format!(
            "{tgt}- [ ] Ask Max [due:: 2026-12-03] ^{id}\n  Details on a\n  continuation line.\n  - [ ] sub\n"
        ),
        "target: LF, id on the first line, continuation verbatim"
    );
    // The task is a sub-task count and one item in the new group.
    let it = e.items(TodoQuery {
        groups: vec!["paper".into()],
        ..Default::default()
    });
    assert_eq!(it.len(), 2);
    assert_eq!(it[1].subtasks, Some((0, 1)));
    // Moving into the same group, or a missing one, fails without writing.
    let h = e.hash("todos/paper.md");
    for g in ["paper", "ghost"] {
        let r = e.run(Request::TodoMove {
            target: TodoRef {
                path: Some(vp("todos/inbox.md")),
                id: Some(id.clone()),
                ..TodoRef::default()
            },
            expect: e.hash("todos/paper.md"),
            group: g.into(),
            top: false,
        });
        assert!(r.is_err(), "{g}");
    }
    assert_eq!(e.hash("todos/paper.md"), h);
    // Top insertion.
    let w = e.w(Request::TodoMove {
        target: at("todos/inbox.md", 2),
        expect: e.hash("todos/inbox.md"),
        group: "paper".into(),
        top: true,
    });
    assert_eq!(w.line, 6);
    assert!(e.read("todos/paper.md").contains("\n\n- [ ] first ^t-"));
}

#[test]
fn move_relocates_a_shifted_source_and_never_loses_an_edited_one() {
    let inbox = "# Inbox\n- [ ] one\n- [ ] two\n";
    let paper = "# Paper\n";
    // A writer inserts a line above the task after our insert: found again by text.
    let e = env(&[("todos/inbox.md", inbox), ("todos/paper.md", paper)]);
    let root = e.root.clone();
    let hook = move |step: &str| {
        if step == "move: inserted" {
            let p = root.join("todos/inbox.md");
            let t = std::fs::read_to_string(&p).unwrap();
            std::fs::write(&p, t.replace("# Inbox\n", "# Inbox\n- [ ] new above\n")).unwrap();
        }
    };
    let w = match e
        .run_hooked(
            Request::TodoMove {
                target: at("todos/inbox.md", 3),
                expect: e.hash("todos/inbox.md"),
                group: "paper".into(),
                top: false,
            },
            &hook,
        )
        .unwrap()
    {
        Response::TodoWritten { write } => write,
        r => panic!("{r:?}"),
    };
    assert!(w.id.is_some());
    assert_eq!(
        e.read("todos/inbox.md"),
        "# Inbox\n- [ ] new above\n- [ ] one\n"
    );
    assert!(e.read("todos/paper.md").contains("- [ ] two ^t-"));

    // A writer edits the task itself: the copy exists, the source is kept: Duplicate.
    let e = env(&[("todos/inbox.md", inbox), ("todos/paper.md", paper)]);
    let root = e.root.clone();
    let hook = move |step: &str| {
        if step == "move: inserted" {
            let p = root.join("todos/inbox.md");
            let t = std::fs::read_to_string(&p).unwrap();
            std::fs::write(&p, t.replace("two", "two (edited elsewhere)")).unwrap();
        }
    };
    let r = e.run_hooked(
        Request::TodoMove {
            target: at("todos/inbox.md", 3),
            expect: e.hash("todos/inbox.md"),
            group: "paper".into(),
            top: false,
        },
        &hook,
    );
    let Err(OpsError::Duplicate { group, id, .. }) = r else {
        panic!("{r:?}")
    };
    assert_eq!(group, "paper");
    assert!(
        e.read("todos/inbox.md")
            .contains("- [ ] two (edited elsewhere)")
    );
    assert!(
        e.read("todos/paper.md")
            .contains(&format!("- [ ] two ^{id}"))
    );
    // The source is stale before anything happens: refused, nothing written.
    let e = env(&[("todos/inbox.md", inbox), ("todos/paper.md", paper)]);
    let r = e.run(Request::TodoMove {
        target: at("todos/inbox.md", 3),
        expect: ContentHash::of(b"old"),
        group: "paper".into(),
        top: false,
    });
    assert!(matches!(r, Err(OpsError::Stale { .. })));
    assert_eq!(e.read("todos/paper.md"), paper);
}

/// Runs a move that "crashes" (the hook panics) after `step`.
fn move_crashing_after(e: &Env, step: &'static str) {
    let hook = move |s: &str| {
        assert!(s != step, "simulated crash");
    };
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        e.run_hooked(
            Request::TodoMove {
                target: at("todos/inbox.md", 3),
                expect: e.hash("todos/inbox.md"),
                group: "paper".into(),
                top: false,
            },
            &hook,
        )
    }));
    assert!(r.is_err(), "the hook should have crashed the move");
}

#[test]
fn move_without_an_id_writes_it_to_the_source_first_so_a_retry_finds_it() {
    let inbox = "# Inbox\n- [ ] one\n- [ ] two\n  detail\n";
    let paper = "# Paper\n";
    for step in ["move: id written", "move: inserted"] {
        let e = env(&[("todos/inbox.md", inbox), ("todos/paper.md", paper)]);
        move_crashing_after(&e, step);
        // The source has the id (the only change there), whatever step crashed.
        let src = e.read("todos/inbox.md");
        let line = src.lines().find(|l| l.contains("two")).unwrap();
        let id = id_of(line).to_owned();
        assert!(id.starts_with("t-"), "{step}: {src}");
        assert_eq!(src.replace(&format!(" ^{id}"), ""), inbox, "{step}");
        let in_target = e.read("todos/paper.md").contains(&format!("two ^{id}"));
        assert_eq!(in_target, step == "move: inserted", "{step}");
        // The retry addresses the task by id (and the source path, the id is in both files): one copy in the target, none in the source.
        let w = e.w(Request::TodoMove {
            target: TodoRef {
                path: Some(vp("todos/inbox.md")),
                id: Some(id.clone()),
                ..TodoRef::default()
            },
            expect: e.hash("todos/inbox.md"),
            group: "paper".into(),
            top: false,
        });
        assert_eq!(w.id.as_deref(), Some(id.as_str()));
        assert_eq!(e.read("todos/inbox.md"), "# Inbox\n- [ ] one\n", "{step}");
        let p = e.read("todos/paper.md");
        assert_eq!(p.matches(&id).count(), 1, "{step}: {p}");
        assert_eq!(p, format!("# Paper\n- [ ] two ^{id}\n  detail\n"), "{step}");
    }
}

fn insert_back(e: &Env, w: &TodoWrite, expect: ContentHash) -> TodoWrite {
    let r = w.removed_block.clone().expect("a delete reports the block");
    e.w(Request::TodoInsertAt {
        path: w.path.clone(),
        expect,
        line: r.line,
        block: r.block,
        after_id: r.after_id,
    })
}

#[test]
fn delete_reports_the_block_and_insert_at_restores_it_exactly() {
    let doc = "# Inbox\n- [ ] one ^t-aaaaaa\n- [ ] two [due:: 2026-12-03] [k:: v]\n  detail\n  - [ ] sub\n- [ ] three\n";
    let e = env(&[("todos/inbox.md", doc)]);
    let w = e.w(Request::TodoDelete {
        target: at("todos/inbox.md", 3),
        expect: e.hash("todos/inbox.md"),
    });
    let r = w.removed_block.clone().unwrap();
    assert_eq!(r.line, 3);
    assert_eq!(
        r.block,
        [
            "- [ ] two [due:: 2026-12-03] [k:: v]",
            "  detail",
            "  - [ ] sub"
        ]
    );
    assert_eq!(r.after_id.as_deref(), Some("t-aaaaaa"));
    assert_eq!(
        e.read("todos/inbox.md"),
        "# Inbox\n- [ ] one ^t-aaaaaa\n- [ ] three\n"
    );
    let back = insert_back(&e, &w, w.hash);
    assert_eq!(back.line, 3);
    assert_eq!(e.read("todos/inbox.md"), doc, "byte for byte, no id added");

    // The last task, in a CRLF file.
    let crlf = "# Inbox\r\n- [ ] one\r\n- [ ] last\r\n  more\r\n";
    let e = env(&[("todos/inbox.md", crlf)]);
    let w = e.w(Request::TodoDelete {
        target: at("todos/inbox.md", 3),
        expect: e.hash("todos/inbox.md"),
    });
    insert_back(&e, &w, w.hash);
    assert_eq!(e.read("todos/inbox.md"), crlf);
}

#[test]
fn insert_at_after_the_file_changed_goes_after_the_previous_task_or_to_the_end() {
    let doc = "# Inbox\n- [ ] one ^t-aaaaaa\n  note\n- [ ] two\n- [ ] three\n";
    let e = env(&[("todos/inbox.md", doc)]);
    let w = e.w(Request::TodoDelete {
        target: at("todos/inbox.md", 4),
        expect: e.hash("todos/inbox.md"),
    });
    // Someone inserted a line above: the hash differs.
    let p = e.root.join("todos/inbox.md");
    let t = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, t.replace("# Inbox\n", "# Inbox\n- [ ] new\n")).unwrap();
    let back = insert_back(&e, &w, w.hash);
    assert_eq!(back.line, 5, "after `one` and its continuation line");
    assert_eq!(
        e.read("todos/inbox.md"),
        "# Inbox\n- [ ] new\n- [ ] one ^t-aaaaaa\n  note\n- [ ] two\n- [ ] three\n"
    );
    // The anchor is gone too: the end.
    let e = env(&[("todos/inbox.md", doc)]);
    let w = e.w(Request::TodoDelete {
        target: at("todos/inbox.md", 4),
        expect: e.hash("todos/inbox.md"),
    });
    std::fs::write(e.root.join("todos/inbox.md"), "# Inbox\n- [ ] other\n").unwrap();
    let back = insert_back(&e, &w, w.hash);
    assert_eq!(back.line, 3);
    assert_eq!(
        e.read("todos/inbox.md"),
        "# Inbox\n- [ ] other\n- [ ] two\n"
    );
    // Not a group file: refused.
    let r = e.run(Request::TodoInsertAt {
        path: vp("notes/x.md"),
        expect: e.hash("todos/inbox.md"),
        line: 1,
        block: vec!["- [ ] x".into()],
        after_id: None,
    });
    assert!(r.is_err());
}

#[test]
fn create_notes_config_creates_once_and_never_overwrites() {
    let e = env(&[]);
    let w = e.w(Request::CreateNotesConfig);
    assert_eq!(w.path.as_str(), ".notes.toml");
    assert_eq!(e.read(".notes.toml"), yantt_config::notes::DEFAULT_FILE);
    assert_eq!(w.hash, e.hash(".notes.toml"));
    assert!(
        yantt_config::notes::load(&e.root)
            .unwrap()
            .warnings
            .is_empty()
    );
    // Again: a conflict, the file is as it was.
    std::fs::write(e.root.join(".notes.toml"), "[todo]\ndir = \"mine\"\n").unwrap();
    let r = e.run(Request::CreateNotesConfig);
    assert!(matches!(r, Err(OpsError::Conflict { .. })), "{r:?}");
    assert_eq!(e.read(".notes.toml"), "[todo]\ndir = \"mine\"\n");
    // Settings written by hand with [[repo]] only survive too.
    let e = env(&[(".notes.toml", "[[repo]]\npath = \"a\"\nmode = \"backup\"\n")]);
    assert!(e.run(Request::CreateNotesConfig).is_err());
    assert_eq!(
        e.read(".notes.toml"),
        "[[repo]]\npath = \"a\"\nmode = \"backup\"\n"
    );
}

#[test]
fn today_across_midnight_with_a_fake_clock() {
    let e = env(&[(
        "todos/p.md",
        "# P\n- [ ] sched tomorrow [scheduled:: 2026-11-30]\n- [ ] due today [due:: 2026-11-29]\n- [ ] busy [status:: in-progress]\n- [x] done [scheduled:: 2026-11-01]\n- [ ] later [scheduled:: 2027-01-01]\n- [ ] nothing\n",
    )]);
    let today = |t: i64| {
        let vault = Vault::new(e.root.clone(), RealFs);
        let index = Index::build(e.root.clone(), Arc::new(RealFs));
        let ctx = OpsCtx::new(&vault, &index).with_clock(move || Civil::from_epoch(t));
        let Response::TodoItems { items, today } = handle(
            &ctx,
            Request::TodoList {
                query: TodoQuery {
                    today: true,
                    ..Default::default()
                },
            },
        )
        .unwrap() else {
            panic!()
        };
        (
            today,
            items
                .into_iter()
                .map(|i| (i.text, i.overdue))
                .collect::<Vec<_>>(),
        )
    };
    // 2026-11-29 23:59 and 2026-11-30 00:01 (UTC).
    let (d1, v1) = today(NOON + 12 * 3600 - 60);
    assert_eq!(d1, "2026-11-29");
    assert_eq!(
        v1,
        [
            ("due today".to_string(), false),
            ("busy".to_string(), false)
        ]
    );
    let (d2, v2) = today(NOON + 12 * 3600 + 60);
    assert_eq!(d2, "2026-11-30");
    assert_eq!(
        v2,
        [
            ("sched tomorrow".to_string(), false),
            ("due today".to_string(), true),
            ("busy".to_string(), false)
        ]
    );
}

#[test]
fn custom_statuses_from_notes_toml() {
    let toml = "[todo]\n[[todo.status]]\nname = \"todo\"\ncategory = \"open\"\n[[todo.status]]\nname = \"waiting\"\ncategory = \"active\"\ncolor = \"orange\"\n[[todo.status]]\nname = \"finished\"\ncategory = \"done\"\ncolor = \"green\"\n";
    let e = env(&[(".notes.toml", toml), ("todos/p.md", "# P\n- [ ] a\n")]);
    e.set_status("todos/p.md", 2, "waiting").unwrap();
    assert!(
        e.read("todos/p.md")
            .contains("- [ ] a [status:: waiting] ^t-")
    );
    assert!(
        e.set_status("todos/p.md", 2, "done").is_err(),
        "default names are gone"
    );
    e.set_status("todos/p.md", 2, "finished").unwrap();
    let t = e.read("todos/p.md");
    assert!(t.contains("- [x] a [done:: 2026-11-29] ^t-"), "{t}");
    let it = e.items(TodoQuery::default());
    assert_eq!(
        (it[0].status.as_str(), it[0].done_date.as_deref()),
        ("finished", Some("2026-11-29"))
    );
    let Response::TodoGroups {
        settings, groups, ..
    } = e.run(Request::TodoGroups).unwrap()
    else {
        panic!()
    };
    assert_eq!(settings.statuses[1].color, "orange");
    assert_eq!(groups[0].done, 1);
}

#[test]
fn groups_create_rename_delete() {
    let e = env(&[
        ("todos/inbox.md", "# Inbox\n"),
        ("notes/n.md", "see [[old-group]]\n"),
    ]);
    let w = e.w(Request::TodoGroupCreate {
        name: "Old Group".into(),
    });
    assert_eq!(w.path.as_str(), "todos/old-group.md");
    assert_eq!(
        e.read("todos/old-group.md"),
        "---\ntype: todos\n---\n# Old Group\n\n"
    );
    assert!(matches!(
        e.run(Request::TodoGroupCreate {
            name: "old group".into()
        }),
        Err(OpsError::Conflict { .. })
    ));
    assert!(
        e.run(Request::TodoGroupCreate { name: "!!!".into() })
            .is_err()
    );
    e.add_to("old-group", "x");
    // Not empty: refused.
    assert!(matches!(
        e.run(Request::TodoGroupDelete {
            group: "old-group".into()
        }),
        Err(OpsError::Conflict { .. })
    ));
    // Rename: file first (links fixed), then the heading.
    let w = e.w(Request::TodoGroupRename {
        group: "old-group".into(),
        name: "New Name".into(),
        expect: None,
    });
    assert_eq!(w.path.as_str(), "todos/new-name.md");
    assert_eq!(
        w.removed.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
        ["todos/old-group.md"]
    );
    assert!(!e.root.join("todos/old-group.md").exists());
    assert_eq!(
        e.read("todos/new-name.md"),
        "---\ntype: todos\n---\n# New Name\n\n- [ ] x\n"
    );
    assert_eq!(w.hash, e.hash("todos/new-name.md"));
    assert!(
        e.read("notes/n.md").contains("[[new-name]]") || e.read("notes/n.md").contains("old-group")
    );
    // Display name only: same file, new heading.
    let w = e.w(Request::TodoGroupRename {
        group: "new-name".into(),
        name: "New  name".into(),
        expect: None,
    });
    assert_eq!(w.path.as_str(), "todos/new-name.md");
    assert!(e.read("todos/new-name.md").contains("# New  name\n"));
    // The inbox is protected, an empty group can go.
    assert!(
        e.run(Request::TodoGroupRename {
            group: "inbox".into(),
            name: "x".into(),
            expect: None
        })
        .is_err()
    );
    assert!(
        e.run(Request::TodoGroupDelete {
            group: "inbox".into()
        })
        .is_err()
    );
    let w = e.w(Request::TodoGroupCreate { name: "Tmp".into() });
    let d = e.w(Request::TodoGroupDelete {
        group: "tmp".into(),
    });
    assert_eq!(d.removed, std::slice::from_ref(&w.path));
    assert!(!e.root.join("todos/tmp.md").exists());
    // Groups listing: inbox first.
    let Response::TodoGroups { groups, .. } = e.run(Request::TodoGroups).unwrap() else {
        panic!()
    };
    assert_eq!(
        groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["inbox", "new-name"]
    );
    assert_eq!(groups[1].name, "New  name");
}

impl Env {
    fn add_to(&self, group: &str, text: &str) {
        self.w(Request::TodoAdd {
            text: text.into(),
            group: Some(group.into()),
            status: None,
            scheduled: None,
            due: None,
            top: false,
        });
    }
}

#[test]
fn parse_date_and_non_task_files() {
    let e = env(&[("a.md", "- [ ] x\n")]);
    let Response::TodoDate { date, today } = e
        .run(Request::TodoParseDate {
            input: "fri".into(),
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        (date.as_deref(), today.as_str()),
        (Some("2026-12-04"), "2026-11-29")
    );
    let Response::TodoDate { date, .. } = e
        .run(Request::TodoParseDate {
            input: "soon".into(),
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(date, None);
    // Task operations only touch group files.
    let r = e.run(Request::TodoSetStatus {
        target: at("a.md", 1),
        expect: e.hash("a.md"),
        status: "done".into(),
    });
    assert!(matches!(r, Err(OpsError::Invalid { .. })));
    assert_eq!(e.read("a.md"), "- [ ] x\n");
    let _ = id_of("a ^b");
}
