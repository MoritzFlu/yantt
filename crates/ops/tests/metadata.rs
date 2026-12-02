//! Metadata levels of repositories (`[[repo]] metadata`): what the operations write
//! into notes of `full`, `minimal` and `off` repositories.

use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use yantt_core_types::{ContentHash, VaultPath};
use yantt_index::Index;
use yantt_ops::{Civil, MetaValue, OpsCtx, OpsError, Request, Response, handle};
use yantt_vault::Vault;
use yantt_vault::fs::RealFs;

const NOTES: &str = "[[repo]]\npath = \"backup\"\nmode = \"backup\"\n\n[[repo]]\npath = \"shared\"\nmode = \"shared\"\n\n[[repo]]\npath = \"paper\"\nmode = \"shared\"\nkind = \"overleaf\"\n";

const NOTE_TPL: &str = "---\ntype: note\ncreated: {{date}}\n---\n\n# {{title}}\n\n{{cursor}}\n";
const MEETING_TPL: &str = "---\ntype: meeting\n---\n# {{title}}\n";

struct Env {
    _dir: TempDir,
    root: PathBuf,
    vault: Vault<RealFs>,
    index: Index,
}

fn env(notes: &str, files: &[(&str, &str)]) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut all = vec![
        (".notes.toml", notes),
        ("templates/note.md", NOTE_TPL),
        ("templates/meeting.md", MEETING_TPL),
    ];
    all.extend_from_slice(files);
    for (p, c) in all {
        let abs = root.join(p);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(abs, c).unwrap();
    }
    let vault = Vault::new(root.clone(), RealFs);
    let index = Index::build(root.clone(), Arc::new(RealFs));
    Env {
        _dir: dir,
        root,
        vault,
        index,
    }
}

impl Env {
    fn run(&self, req: Request) -> Result<Response, OpsError> {
        handle(
            &OpsCtx::new(&self.vault, &self.index).with_clock(|| Civil::from_epoch(1_709_210_096)),
            req,
        )
    }
    fn read(&self, p: &str) -> String {
        std::fs::read_to_string(self.root.join(p)).unwrap()
    }
    fn hash(&self, p: &str) -> ContentHash {
        ContentHash::of(self.read(p).as_bytes())
    }
    fn exists(&self, p: &str) -> bool {
        self.root.join(p).exists()
    }
}

fn vp(s: &str) -> VaultPath {
    VaultPath::from_rel(s).unwrap()
}

fn create(e: &Env, p: &str, template: Option<&str>) -> Result<Response, OpsError> {
    e.run(Request::Create {
        path: vp(p),
        template: template.map(str::to_owned),
        title: Some("T".into()),
    })
}

fn is_refused<T>(r: Result<T, OpsError>) -> bool {
    matches!(r, Err(OpsError::Invalid { msg }) if msg.contains("metadata is off"))
}

#[test]
fn new_notes_get_frontmatter_only_where_metadata_is_full() {
    let e = env(NOTES, &[]);
    for p in ["a.md", "backup/a.md"] {
        create(&e, p, None).unwrap();
        assert!(e.read(p).starts_with("---\ntype: note\n"), "{p}");
    }
    for p in ["shared/a.md", "paper/a.md"] {
        create(&e, p, None).unwrap();
        assert_eq!(e.read(p), "# T\n\n", "{p}");
    }
}

#[test]
fn a_chosen_template_is_written_as_is_in_minimal_and_refused_in_off() {
    let e = env(NOTES, &[]);
    create(&e, "shared/m.md", Some("meeting")).unwrap();
    assert_eq!(e.read("shared/m.md"), "---\ntype: meeting\n---\n# T\n");
    assert!(is_refused(create(&e, "paper/m.md", Some("meeting"))));
    assert!(!e.exists("paper/m.md"));
    // A template without frontmatter is fine everywhere.
    let e = env(NOTES, &[("templates/plain.md", "# {{title}}\n")]);
    create(&e, "paper/p.md", Some("plain")).unwrap();
    assert_eq!(e.read("paper/p.md"), "# T\n");
}

fn capture(e: &Env, type_: Option<&str>, topics: Option<&[&str]>) -> Result<String, OpsError> {
    match e.run(Request::Capture {
        title: "Idea".into(),
        type_: type_.map(str::to_owned),
        topics: topics.map(|t| t.iter().map(|s| (*s).to_owned()).collect()),
        body: Some("body".into()),
    })? {
        Response::Capture { path, .. } => Ok(e.read(path.as_str())),
        r => panic!("{r:?}"),
    }
}

#[test]
fn capture_follows_the_level_of_the_inbox() {
    let inbox =
        |m: &str| format!("[[repo]]\npath = \"inbox\"\nmode = \"shared\"\nmetadata = \"{m}\"\n");
    let full = env(&inbox("full"), &[]);
    let t = capture(&full, None, None).unwrap();
    assert!(
        t.contains("type: note") && t.contains("created: 2024-02-29"),
        "{t}"
    );

    let min = env(&inbox("minimal"), &[]);
    assert_eq!(capture(&min, None, None).unwrap(), "# Idea\n\nbody\n");
    let t = capture(&min, Some("idea"), Some(&["x"])).unwrap();
    assert!(
        t.starts_with("---\n") && t.contains("type: idea") && t.contains("topics:"),
        "{t}"
    );
    assert!(!t.contains("created"), "{t}");

    let off = env(&inbox("off"), &[]);
    assert_eq!(capture(&off, None, None).unwrap(), "# Idea\n\nbody\n");
    assert!(is_refused(capture(&off, Some("idea"), None)));
    assert!(is_refused(capture(&off, None, Some(&["x"]))));
}

fn set_meta(e: &Env, p: &str, key: &str, v: Option<&str>) -> Result<Response, OpsError> {
    e.run(Request::SetMeta {
        path: vp(p),
        expect: e.hash(p),
        key: key.into(),
        value: v.map(|v| MetaValue::Str(v.into())),
    })
}

#[test]
fn off_refuses_every_frontmatter_write_and_allows_the_rest() {
    let fm = "---\ntype: x\n---\n# A\n";
    let e = env(
        NOTES,
        &[
            ("paper/a.md", "# A\n"),
            ("paper/b.md", fm),
            ("shared/a.md", "# A\n"),
        ],
    );
    // set_meta: user-initiated, so written in minimal; never in off.
    set_meta(&e, "shared/a.md", "type", Some("x")).unwrap();
    assert!(e.read("shared/a.md").starts_with("---\ntype: x\n"));
    assert!(is_refused(set_meta(&e, "paper/a.md", "type", Some("x"))));
    assert!(is_refused(set_meta(&e, "paper/b.md", "type", Some("y"))));
    assert!(is_refused(set_meta(&e, "paper/b.md", "type", None)));
    assert_eq!(e.read("paper/a.md"), "# A\n");
    assert_eq!(e.read("paper/b.md"), fm);

    let replace = |p: &str, text: &str| {
        e.run(Request::Replace {
            path: vp(p),
            expect: e.hash(p),
            from_line: None,
            to_line: None,
            text: text.into(),
        })
    };
    assert!(is_refused(replace("paper/a.md", "---\nk: v\n---\n# A\n")));
    assert_eq!(e.read("paper/a.md"), "# A\n");
    // Text edits that leave the frontmatter alone, or remove it, are fine.
    replace("paper/a.md", "# A\n\nmore\n").unwrap();
    replace("paper/b.md", "---\ntype: x\n---\n# A changed\n").unwrap();
    replace("paper/b.md", "# no frontmatter\n").unwrap();
    assert_eq!(e.read("paper/b.md"), "# no frontmatter\n");
}

#[test]
fn a_broken_notes_file_writes_no_metadata_anywhere() {
    let e = env("[[repo]]\npath = 3\n", &[("a.md", "# A\n")]);
    assert!(is_refused(set_meta(&e, "a.md", "type", Some("x"))));
    create(&e, "n.md", None).unwrap();
    assert_eq!(e.read("n.md"), "# T\n\n");
}
