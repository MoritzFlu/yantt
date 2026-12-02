//! Task operations in repositories whose metadata is `minimal` or `off`: no silent
//! block ids, no automatic `done::`, one-line edits, moves by text.

use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use yantt_core_types::{ContentHash, TodoRef, TodoWrite};
use yantt_index::Index;
use yantt_ops::{Civil, OpsCtx, OpsError, Request, Response, handle};
use yantt_vault::Vault;
use yantt_vault::fs::RealFs;

/// 2026-11-29 12:00 UTC.
const NOON: i64 = 1_795_953_600;

struct Env {
    _dir: TempDir,
    root: PathBuf,
}

/// A vault whose task folder `r/todos` is in a repository with metadata `level`.
fn env(level: &str, files: &[(&str, &str)]) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let notes = format!(
        "[[repo]]\npath = \"r\"\nmode = \"shared\"\nmetadata = \"{level}\"\n\n[todo]\ndir = \"r/todos\"\n"
    );
    let mut all = vec![(".notes.toml", notes.as_str())];
    all.extend_from_slice(files);
    for (p, c) in all {
        let abs = root.join(p);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(abs, c).unwrap();
    }
    Env { _dir: dir, root }
}

fn vp(p: &str) -> yantt_core_types::VaultPath {
    yantt_core_types::VaultPath::from_rel(p).unwrap()
}

const P: &str = "r/todos/p.md";
const Q: &str = "r/todos/q.md";

impl Env {
    fn run(&self, req: Request) -> Result<TodoWrite, OpsError> {
        let vault = Vault::new(self.root.clone(), RealFs);
        let index = Index::build(self.root.clone(), Arc::new(RealFs));
        let ctx = OpsCtx::new(&vault, &index).with_clock(|| Civil::from_epoch(NOON));
        match handle(&ctx, req)? {
            Response::TodoWritten { write } => Ok(write),
            r => panic!("{r:?}"),
        }
    }
    fn read(&self, p: &str) -> String {
        std::fs::read_to_string(self.root.join(p)).unwrap()
    }
    fn exists(&self, p: &str) -> bool {
        self.root.join(p).exists()
    }
    fn hash(&self, p: &str) -> ContentHash {
        ContentHash::of(self.read(p).as_bytes())
    }
    fn status(&self, line: u32, status: &str) -> Result<TodoWrite, OpsError> {
        self.run(Request::TodoSetStatus {
            target: at(P, line),
            expect: self.hash(P),
            status: status.into(),
        })
    }
    fn schedule(&self, line: u32, due: &str) -> Result<TodoWrite, OpsError> {
        self.run(Request::TodoSchedule {
            target: at(P, line),
            expect: self.hash(P),
            scheduled: None,
            due: Some(due.into()),
        })
    }
    fn edit(&self, line: u32, text: &str) -> Result<TodoWrite, OpsError> {
        self.run(Request::TodoEdit {
            target: at(P, line),
            expect: self.hash(P),
            text: text.into(),
        })
    }
    fn mv(&self, line: u32) -> Result<TodoWrite, OpsError> {
        self.run(Request::TodoMove {
            target: at(P, line),
            expect: self.hash(P),
            group: "q".into(),
            top: false,
        })
    }
    fn add(
        &self,
        text: &str,
        group: Option<&str>,
        due: Option<&str>,
    ) -> Result<TodoWrite, OpsError> {
        self.run(Request::TodoAdd {
            text: text.into(),
            group: group.map(str::to_owned),
            status: None,
            scheduled: None,
            due: due.map(str::to_owned),
            top: false,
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

/// Indices of the lines that differ (same number of lines expected).
fn changed_lines(a: &str, b: &str) -> Vec<usize> {
    let (a, b): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
    assert_eq!(a.len(), b.len(), "{b:?}");
    (0..a.len()).filter(|&i| a[i] != b[i]).collect()
}

fn is_off<T: std::fmt::Debug>(r: Result<T, OpsError>) -> bool {
    matches!(&r, Err(OpsError::Invalid { msg }) if msg.contains("metadata is off"))
}

const SRC: &str = "# P\n\n- [ ] a\n- [ ] b\n  more\n- [x] c [done:: 2026-01-01]\n";

#[test]
fn minimal_edits_touch_one_line_and_add_no_id_or_done_date() {
    let e = env("minimal", &[(P, SRC)]);
    let w = e.status(3, "in-progress").unwrap();
    assert_eq!(w.id, None);
    assert_eq!(changed_lines(SRC, &e.read(P)), [2]);
    assert_eq!(
        e.read(P).lines().nth(2),
        Some("- [ ] a [status:: in-progress]")
    );
    e.status(3, "done").unwrap();
    assert_eq!(e.read(P).lines().nth(2), Some("- [x] a"));
    // An existing done date stays when the task is opened again.
    e.status(6, "open").unwrap();
    assert_eq!(
        e.read(P).lines().nth(5),
        Some("- [ ] c [done:: 2026-01-01]")
    );
    // What the user asks for is written.
    e.schedule(4, "2026-12-03").unwrap();
    assert_eq!(e.read(P).lines().nth(3), Some("- [ ] b [due:: 2026-12-03]"));
    e.edit(4, "bee").unwrap();
    assert_eq!(
        e.read(P).lines().nth(3),
        Some("- [ ] bee [due:: 2026-12-03]")
    );
    assert!(!e.read(P).contains('^'));
}

#[test]
fn off_refuses_fields_and_still_toggles_and_edits() {
    let e = env("off", &[(P, SRC)]);
    assert!(is_off(e.status(3, "in-progress")));
    assert!(is_off(e.schedule(3, "2026-12-03")));
    assert!(is_off(e.add("x", Some("p"), Some("2026-12-03"))));
    assert_eq!(e.read(P), SRC);
    e.status(3, "done").unwrap();
    e.edit(4, "bee").unwrap();
    e.add("new", Some("p"), None).unwrap();
    assert_eq!(
        e.read(P),
        "# P\n\n- [x] a\n- [ ] bee\n  more\n- [x] c [done:: 2026-01-01]\n- [ ] new\n"
    );
    // Opening c flips the mark only; its done date stays.
    e.status(6, "open").unwrap();
    assert_eq!(
        e.read(P).lines().nth(5),
        Some("- [ ] c [done:: 2026-01-01]")
    );
}

#[test]
fn new_group_files_have_no_frontmatter() {
    for level in ["minimal", "off"] {
        let e = env(level, &[]);
        e.add("x", None, None).unwrap();
        assert_eq!(
            e.read("r/todos/inbox.md"),
            "# Unsorted\n\n- [ ] x\n",
            "{level}"
        );
        e.run(Request::TodoGroupCreate { name: "Q".into() })
            .unwrap();
        assert_eq!(e.read(Q), "# Q\n\n", "{level}");
    }
}

#[test]
fn moves_go_by_text_without_ids() {
    for level in ["minimal", "off"] {
        let e = env(level, &[(P, SRC), (Q, "# Q\n\n- [ ] z\n")]);
        let w = e.mv(4).unwrap();
        assert_eq!(w.id, None, "{level}");
        assert_eq!(
            e.read(P),
            "# P\n\n- [ ] a\n- [x] c [done:: 2026-01-01]\n",
            "{level}"
        );
        assert_eq!(e.read(Q), "# Q\n\n- [ ] z\n- [ ] b\n  more\n", "{level}");
    }
}

#[test]
fn moves_refuse_identical_tasks_on_either_side() {
    let twins = "# P\n\n- [ ] a\n- [ ] a\n";
    let e = env("minimal", &[(P, twins), (Q, "# Q\n")]);
    assert!(matches!(e.mv(3), Err(OpsError::Conflict { .. })));
    assert_eq!((e.read(P).as_str(), e.read(Q).as_str()), (twins, "# Q\n"));
    let e = env("minimal", &[(P, SRC), (Q, "# Q\n- [ ] a\n")]);
    assert!(matches!(e.mv(3), Err(OpsError::Conflict { .. })));
    assert_eq!(
        (e.read(P).as_str(), e.read(Q).as_str()),
        (SRC, "# Q\n- [ ] a\n")
    );
    assert!(e.exists(Q));
}
