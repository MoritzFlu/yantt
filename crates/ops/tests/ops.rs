//! Operations on a temporary notes folder with a real index.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;
use yantt_core_types::{ContentHash, VaultPath};
use yantt_index::Index;
use yantt_ops::{Civil, OpsCtx, OpsError, Request, Response, handle};
use yantt_vault::Vault;
use yantt_vault::fs::RealFs;

struct Env {
    _dir: TempDir,
    root: PathBuf,
    vault: Vault<RealFs>,
    index: Index,
}

fn fixed_clock() -> Civil {
    Civil::from_epoch(1_709_210_096) // 2024-02-29 12:34 UTC, a Thursday
}

fn env(files: &[(&str, &[u8])]) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (p, c) in files {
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
            &OpsCtx::new(&self.vault, &self.index).with_clock(fixed_clock),
            req,
        )
    }
    fn read(&self, p: &str) -> Vec<u8> {
        std::fs::read(self.root.join(p)).unwrap()
    }
    fn hash(&self, p: &str) -> ContentHash {
        ContentHash::of(&self.read(p))
    }
    fn exists(&self, p: &str) -> bool {
        Path::new(&self.root.join(p)).exists()
    }
    fn leftovers(&self) -> Vec<String> {
        let mut v = Vec::new();
        for e in walk(&self.root) {
            let n = e.file_name().unwrap().to_string_lossy().into_owned();
            if n.starts_with(".yantt-") {
                v.push(n);
            }
        }
        v
    }
}

fn walk(d: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(d).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

fn vp(s: &str) -> VaultPath {
    VaultPath::from_rel(s).unwrap()
}

fn written(r: Result<Response, OpsError>) -> (ContentHash, bool) {
    match r.unwrap() {
        Response::Written { hash, changed, .. } => (hash, changed),
        r => panic!("{r:?}"),
    }
}

const NOTE: &str = "---\ntype: note\ntopics: [rust]\ncreated: 2024-01-01\n---\n# Title\n\nintro\n\n## Alpha\none\ntwo\n\n### Sub\nsub text\n\n## Beta Section\nlast\n";

#[test]
fn search_outline_get_backlinks() {
    let e = env(&[
        ("n.md", NOTE.as_bytes()),
        ("other.md", b"# Other\nsee [[n]] and [n](n.md)\n"),
    ]);
    let Response::Search { hits, total, .. } = e
        .run(Request::Search {
            query: "intro".into(),
            limit: None,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!((total, hits[0].path.as_str(), hits[0].line), (1, "n.md", 8));
    assert!(matches!(
        e.run(Request::Search {
            query: "re:/(/".into(),
            limit: None
        }),
        Err(OpsError::Invalid { .. })
    ));

    let Response::Outline { hash, headings } =
        e.run(Request::Outline { path: vp("n.md") }).unwrap()
    else {
        panic!()
    };
    assert_eq!(hash, e.hash("n.md"));
    let h: Vec<_> = headings
        .iter()
        .map(|h| (h.level, h.text.as_str(), h.from_line, h.to_line))
        .collect();
    assert_eq!(
        h,
        [
            (1, "Title", 6, 18),
            (2, "Alpha", 10, 16),
            (3, "Sub", 14, 16),
            (2, "Beta Section", 17, 18)
        ]
    );

    let Response::Backlinks { backlinks } = e.run(Request::Backlinks { path: vp("n.md") }).unwrap()
    else {
        panic!()
    };
    let b: Vec<_> = backlinks
        .iter()
        .map(|b| (b.path.as_str(), b.line, b.kind))
        .collect();
    use yantt_ops::LinkKind::{Link, Wiki};
    assert_eq!(b, [("other.md", 2, Wiki), ("other.md", 2, Link)]);
    assert_eq!(backlinks[0].snippet, "see [[n]] and [n](n.md)");
    assert!(matches!(
        e.run(Request::Backlinks { path: vp("zzz.md") }),
        Err(OpsError::NotFound { .. })
    ));
}

fn get(e: &Env, target: &str) -> Result<(String, u32, u32), OpsError> {
    match e.run(Request::Get {
        target: target.into(),
    })? {
        Response::Get {
            hash,
            text,
            from_line,
            to_line,
        } => {
            assert_eq!(hash, e.hash(target.split(['#', ':']).next().unwrap()));
            Ok((text, from_line, to_line))
        }
        r => panic!("{r:?}"),
    }
}

#[test]
fn get_whole_heading_and_lines() {
    let e = env(&[
        ("n.md", NOTE.as_bytes()),
        ("c.md", b"\xEF\xBB\xBFa\r\nb\r\nc\r\n"),
    ]);
    let (t, a, b) = get(&e, "n.md").unwrap();
    assert_eq!((t.as_str(), a, b), (NOTE, 1, 18));
    let (t, a, b) = get(&e, "n.md#alpha").unwrap();
    assert_eq!(
        (t.as_str(), a, b),
        ("## Alpha\none\ntwo\n\n### Sub\nsub text\n\n", 10, 16)
    );
    assert_eq!(
        get(&e, "n.md#Beta Section").unwrap().0,
        "## Beta Section\nlast\n"
    );
    assert_eq!(get(&e, "n.md#beta-section").unwrap().1, 17);
    assert!(matches!(
        get(&e, "n.md#nope"),
        Err(OpsError::NotFound { .. })
    ));
    assert_eq!(
        get(&e, "n.md:11-12").unwrap(),
        ("one\ntwo\n".into(), 11, 12)
    );
    assert_eq!(get(&e, "n.md:8").unwrap(), ("intro\n".into(), 8, 8));
    assert_eq!(get(&e, "n.md:17-99").unwrap().2, 18);
    assert!(matches!(
        get(&e, "n.md:19-20"),
        Err(OpsError::Invalid { .. })
    ));
    assert!(matches!(get(&e, "n.md:5-3"), Err(OpsError::Invalid { .. })));
    // CRLF text is returned with LF and without BOM.
    assert_eq!(get(&e, "c.md").unwrap().0, "a\nb\nc\n");
    assert!(matches!(get(&e, "gone.md"), Err(OpsError::NotFound { .. })));
    assert!(matches!(get(&e, "../x.md"), Err(OpsError::Invalid { .. })));
}

#[test]
fn replace_keeps_bom_and_eol_and_refuses_stale() {
    let e = env(&[("c.md", b"\xEF\xBB\xBFa\r\nb\r\nc\r\n")]);
    let h0 = e.hash("c.md");
    let (h1, changed) = written(e.run(Request::Replace {
        path: vp("c.md"),
        expect: h0,
        from_line: Some(2),
        to_line: Some(2),
        text: "x\ny".into(),
    }));
    assert!(changed);
    assert_eq!(e.read("c.md"), b"\xEF\xBB\xBFa\r\nx\r\ny\r\nc\r\n");
    assert_eq!(h1, e.hash("c.md"));

    // Stale: nothing is written, the current hash is reported.
    let r = e.run(Request::Replace {
        path: vp("c.md"),
        expect: h0,
        from_line: None,
        to_line: None,
        text: "lost".into(),
    });
    assert_eq!(r, Err(OpsError::Stale { current: Some(h1) }));
    assert_eq!(e.read("c.md"), b"\xEF\xBB\xBFa\r\nx\r\ny\r\nc\r\n");

    // Whole file.
    let (h2, _) = written(e.run(Request::Replace {
        path: vp("c.md"),
        expect: h1,
        from_line: None,
        to_line: None,
        text: "new\n".into(),
    }));
    assert_eq!(e.read("c.md"), b"\xEF\xBB\xBFnew\r\n");
    // The same text again changes nothing.
    let (h3, changed) = written(e.run(Request::Replace {
        path: vp("c.md"),
        expect: h2,
        from_line: None,
        to_line: None,
        text: "new\n".into(),
    }));
    assert_eq!((h3, changed), (h2, false));
    assert!(matches!(
        e.run(Request::Replace {
            path: vp("c.md"),
            expect: h2,
            from_line: Some(1),
            to_line: None,
            text: "x".into()
        }),
        Err(OpsError::Invalid { .. })
    ));
    assert!(matches!(
        e.run(Request::Replace {
            path: vp("missing.md"),
            expect: h2,
            from_line: None,
            to_line: None,
            text: "x".into()
        }),
        Err(OpsError::NotFound { .. })
    ));
    assert_eq!(e.leftovers(), Vec::<String>::new());
}

#[test]
fn stale_after_external_write_between_read_and_write() {
    let e = env(&[("n.md", b"one\n")]);
    let h0 = e.hash("n.md");
    std::fs::write(e.root.join("n.md"), "external\n").unwrap();
    let r = e.run(Request::AppendSection {
        path: vp("n.md"),
        expect: h0,
        heading: "X".into(),
        text: "y".into(),
    });
    assert_eq!(
        r,
        Err(OpsError::Stale {
            current: Some(ContentHash::of(b"external\n"))
        })
    );
    assert_eq!(e.read("n.md"), b"external\n");
}

#[test]
fn append_section_bytes() {
    let e = env(&[("n.md", NOTE.as_bytes())]);
    let (h, _) = written(e.run(Request::AppendSection {
        path: vp("n.md"),
        expect: e.hash("n.md"),
        heading: "Sub".into(),
        text: "three".into(),
    }));
    let expected = NOTE.replace("sub text\n", "sub text\nthree\n");
    assert_eq!(e.read("n.md"), expected.as_bytes());
    written(e.run(Request::AppendSection {
        path: vp("n.md"),
        expect: h,
        heading: "Gamma".into(),
        text: "g".into(),
    }));
    assert_eq!(
        String::from_utf8(e.read("n.md")).unwrap(),
        format!("{expected}\n## Gamma\n\ng\n")
    );
    assert_eq!(e.leftovers(), Vec::<String>::new());
}

fn set_meta(e: &Env, p: &str, key: &str, v: Option<yantt_ops::MetaValue>) -> (ContentHash, bool) {
    written(e.run(Request::SetMeta {
        path: vp(p),
        expect: e.hash(p),
        key: key.into(),
        value: v,
    }))
}

#[test]
fn set_meta_is_a_minimal_textual_edit() {
    use yantt_ops::MetaValue::{List, Str};
    let e = env(&[
        ("n.md", NOTE.as_bytes()),
        (
            "c.md",
            b"\xEF\xBB\xBF---\r\ntype: note\r\n# keep me\r\ntopics:\r\n  - a\r\ncreated: 2024-01-01\r\n---\r\nbody\r\n",
        ),
        ("plain.md", b"# no frontmatter\n"),
    ]);
    set_meta(&e, "n.md", "type", Some(Str("meeting".into())));
    assert_eq!(
        String::from_utf8(e.read("n.md")).unwrap(),
        NOTE.replace("type: note", "type: meeting")
    );
    set_meta(
        &e,
        "c.md",
        "topics",
        Some(List(vec!["x".into(), "y z".into()])),
    );
    assert_eq!(
        e.read("c.md"),
        b"\xEF\xBB\xBF---\r\ntype: note\r\n# keep me\r\ntopics:\r\n  - x\r\n  - y z\r\ncreated: 2024-01-01\r\n---\r\nbody\r\n"
    );
    set_meta(&e, "c.md", "status", Some(Str("open".into())));
    set_meta(&e, "c.md", "type", None);
    assert_eq!(
        e.read("c.md"),
        b"\xEF\xBB\xBF---\r\n# keep me\r\ntopics:\r\n  - x\r\n  - y z\r\ncreated: 2024-01-01\r\nstatus: open\r\n---\r\nbody\r\n"
    );
    set_meta(&e, "plain.md", "type", Some(Str("note".into())));
    assert_eq!(
        e.read("plain.md"),
        b"---\ntype: note\n---\n# no frontmatter\n"
    );
    let (_, changed) = set_meta(&e, "plain.md", "nothing", None);
    assert!(!changed);
    assert_eq!(e.leftovers(), Vec::<String>::new());
}

#[test]
fn move_rewrites_links_and_updates_index() {
    let target = "---\ntitle: My Target\n---\n# Target\nself [me](target.md) and [[target]]\nother [o](other.md)\n";
    let e = env(&[
        ("target.md", target.as_bytes()),
        ("other.md", b"# Other\n"),
        (
            "a.md",
            b"w [[target]] [[Target|the alias]] [[target#Heading|x]] [[My Target]] ![[target.md]]\nm [t](target.md#h) [u](./target.md) <x> [v](<target.md>)\n`[[target]]` and [ext](https://e.com/target.md)\n",
        ),
        (
            "sub/b.md",
            b"\xEF\xBB\xBF[[target]]\r\n[up](../target.md)\r\n",
        ),
        ("sub/dir/target.md", b"# Another target\n"),
    ]);
    let before = e.index.snapshot();
    assert!(before.get(&vp("target.md")).is_some());
    let Response::Move {
        moved,
        updated,
        skipped,
    } = e
        .run(Request::Move {
            from: vp("target.md"),
            to: vp("archive/renamed note.md"),
            expect: None,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(moved.to, vp("archive/renamed note.md"));
    assert!(skipped.is_empty(), "{skipped:?}");
    let mut u: Vec<_> = updated.iter().map(|p| p.as_str()).collect();
    u.sort_unstable();
    assert_eq!(u, ["a.md", "archive/renamed note.md", "sub/b.md"]);
    assert!(!e.exists("target.md"));
    // Wiki-links by stem: renamed, alias and heading kept, title and code untouched.
    // Inline links: relative path rewritten, fragment and ./ kept, spaces encoded.
    assert_eq!(
        String::from_utf8(e.read("a.md")).unwrap(),
        "w [[renamed note]] [[renamed note|the alias]] [[renamed note#Heading|x]] [[My Target]] ![[renamed note.md]]\nm [t](archive/renamed%20note.md#h) [u](./archive/renamed%20note.md) <x> [v](<archive/renamed note.md>)\n`[[target]]` and [ext](https://e.com/target.md)\n"
    );
    assert_eq!(
        e.read("sub/b.md"),
        b"\xEF\xBB\xBF[[renamed note]]\r\n[up](../archive/renamed%20note.md)\r\n"
    );
    // The moved note's own links.
    assert_eq!(
        String::from_utf8(e.read("archive/renamed note.md")).unwrap(),
        "---\ntitle: My Target\n---\n# Target\nself [me](renamed%20note.md) and [[renamed note]]\nother [o](../other.md)\n"
    );
    // The index is current before the reply.
    let snap = e.index.snapshot();
    assert!(snap.get(&vp("target.md")).is_none());
    let moved_entry = snap.get(&vp("archive/renamed note.md")).unwrap();
    assert_eq!(moved_entry.hash, e.hash("archive/renamed note.md"));
    let Response::Backlinks { backlinks } = e
        .run(Request::Backlinks {
            path: vp("archive/renamed note.md"),
        })
        .unwrap()
    else {
        panic!()
    };
    let mut from: Vec<_> = backlinks.iter().map(|b| b.path.as_str()).collect();
    from.sort_unstable();
    from.dedup();
    assert_eq!(from, ["a.md", "sub/b.md"]);
    assert_eq!(e.leftovers(), Vec::<String>::new());
}

#[test]
fn move_same_stem_only_fixes_path_links_and_refuses_conflicts() {
    let e = env(&[
        (
            "n.md", b"# N
",
        ),
        (
            "a.md",
            b"[[n]] [x](n.md)
",
        ),
        ("busy.md", b"busy\n"),
    ]);
    let Response::Move { updated, .. } = e
        .run(Request::Move {
            from: vp("n.md"),
            to: vp("deep/er/n.md"),
            expect: None,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(updated, [vp("a.md")]);
    assert_eq!(e.read("a.md"), b"[[n]] [x](deep/er/n.md)\n");
    assert!(matches!(
        e.run(Request::Move {
            from: vp("a.md"),
            to: vp("busy.md"),
            expect: None
        }),
        Err(OpsError::Conflict { .. })
    ));
    assert!(matches!(
        e.run(Request::Move {
            from: vp("a.md"),
            to: vp("z.md"),
            expect: Some(ContentHash::of(b"nope"))
        }),
        Err(OpsError::Stale { .. })
    ));
    assert!(matches!(
        e.run(Request::Move {
            from: vp("nothing.md"),
            to: vp("z.md"),
            expect: None
        }),
        Err(OpsError::NotFound { .. })
    ));
    assert!(e.exists("a.md") && !e.exists("z.md"));
}

#[test]
fn move_fixes_notes_changed_since_indexed() {
    let e = env(&[
        ("n.md", b"# N\n"),
        ("a.md", b"[[n]]\n"),
        ("b.md", b"[[n]]\n"),
    ]);
    std::fs::write(e.root.join("a.md"), "[[n]] edited\n").unwrap();
    let Response::Move {
        updated, skipped, ..
    } = e
        .run(Request::Move {
            from: vp("n.md"),
            to: vp("m.md"),
            expect: None,
        })
        .unwrap()
    else {
        panic!()
    };
    // The note replaced after indexing is fixed up from the bytes now on disk.
    assert_eq!(updated, [vp("a.md"), vp("b.md")]);
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(e.read("a.md"), b"[[m]] edited\n");
    assert_eq!(e.read("b.md"), b"[[m]]\n");
}

#[test]
fn replace_then_immediate_move_still_fixes_the_replaced_note() {
    let e = env(&[("n.md", b"# N\n"), ("x.md", b"[[n]]\n")]);
    // The op does not touch the index: it still holds the old hash of x.md.
    let (h, _) = written(e.run(Request::Replace {
        path: vp("x.md"),
        expect: e.hash("x.md"),
        from_line: None,
        to_line: None,
        text: "[[n]] and more words\n".into(),
    }));
    assert_eq!(e.hash("x.md"), h);
    let Response::Move {
        updated, skipped, ..
    } = e
        .run(Request::Move {
            from: vp("n.md"),
            to: vp("m.md"),
            expect: None,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(updated, [vp("x.md")]);
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(e.read("x.md"), b"[[m]] and more words\n");
}

#[test]
fn capture_and_template() {
    let e = env(&[(
        "templates/note.md",
        b"---\ntype: note\ntopics: []\ncreated: {{date}}\n---\n\n# {{title}}\n\n{{cursor}}\n\n_{{weekday}} {{time}}_\n",
    )]);
    let cap =
        |title: &str, type_: Option<&str>, topics: Option<Vec<&str>>, body: Option<&str>| match e
            .run(Request::Capture {
                title: title.into(),
                type_: type_.map(Into::into),
                topics: topics.map(|t| t.into_iter().map(Into::into).collect()),
                body: body.map(Into::into),
            })
            .unwrap()
        {
            Response::Capture { path, hash } => {
                assert_eq!(hash, e.hash(path.as_str()));
                path
            }
            r => panic!("{r:?}"),
        };
    let p = cap(
        "Hello, World!",
        Some("idea"),
        Some(vec!["a", "b c"]),
        Some("body line"),
    );
    assert_eq!(p.as_str(), "inbox/2024-02-29-hello-world.md");
    assert_eq!(
        String::from_utf8(e.read(p.as_str())).unwrap(),
        "---\ntype: idea\ntopics: [a, b c]\ncreated: 2024-02-29\n---\n\n# Hello, World!\n\nbody line\n\n\n_Thursday 12:34_\n"
    );
    assert_eq!(
        cap("Hello, World!", None, None, None).as_str(),
        "inbox/2024-02-29-hello-world-2.md"
    );
    assert_eq!(
        cap("hello world", None, None, None).as_str(),
        "inbox/2024-02-29-hello-world-3.md"
    );
    assert_eq!(
        cap("???", None, None, None).as_str(),
        "inbox/2024-02-29-untitled.md"
    );
    assert!(matches!(
        e.run(Request::Capture {
            title: " ".into(),
            type_: None,
            topics: None,
            body: None
        }),
        Err(OpsError::Invalid { .. })
    ));
    let Response::Template { text, cursor } = e
        .run(Request::Template {
            name: "note".into(),
            title: Some("T".into()),
        })
        .unwrap()
    else {
        panic!()
    };
    assert!(text.contains("created: 2024-02-29") && text.contains("# T\n"));
    assert_eq!(&text[cursor.unwrap()..cursor.unwrap() + 1], "\n");
    assert!(matches!(
        e.run(Request::Template {
            name: "../x".into(),
            title: None
        }),
        Err(OpsError::Invalid { .. })
    ));
    assert!(matches!(
        e.run(Request::Template {
            name: "nope".into(),
            title: None
        }),
        Err(OpsError::NotFound { .. })
    ));
}

#[test]
fn capture_without_templates_uses_builtin() {
    let e = env(&[]);
    let Response::Capture { path, .. } = e
        .run(Request::Capture {
            title: "Idea".into(),
            type_: None,
            topics: None,
            body: Some("text".into()),
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        String::from_utf8(e.read(path.as_str())).unwrap(),
        "---\ntype: note\ntopics: []\ncreated: 2024-02-29\n---\n\n# Idea\n\ntext\n\n"
    );
}

#[test]
fn backlink_snippet_is_trimmed_and_cut() {
    let long = format!("  see [[n]] {}  ", "x".repeat(200));
    let e = env(&[
        ("n.md", b"# N\n"),
        ("o.md", format!("# O\n{long}\n").as_bytes()),
    ]);
    let Response::Backlinks { backlinks } = e.run(Request::Backlinks { path: vp("n.md") }).unwrap()
    else {
        panic!()
    };
    let s = &backlinks[0].snippet;
    assert!(s.starts_with("see [[n]] xxx"));
    assert_eq!(s.chars().count(), 121);
    assert!(s.ends_with('\u{2026}'));
}

#[test]
fn create_daily_without_template_uses_builtin() {
    let e = env(&[("daily/notes.md", b"x")]);
    let Response::Capture { path, .. } = e
        .run(Request::Create {
            path: vp("daily/2024-02-29.md"),
            template: Some("daily".into()),
            title: Some("2024-02-29".into()),
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(path.as_str(), "daily/2024-02-29.md");
    assert_eq!(
        String::from_utf8(e.read("daily/2024-02-29.md")).unwrap(),
        "---\ntype: daily\ncreated: 2024-02-29\n---\n\n# 2024-02-29\n\n\n"
    );
    // A missing template with no builtin stays an error.
    let r = e.run(Request::Create {
        path: vp("x.md"),
        template: Some("nope".into()),
        title: None,
    });
    assert!(matches!(r, Err(OpsError::NotFound { .. })));
}

#[test]
fn create_from_template() {
    let e = env(&[
        (
            "templates/daily.md",
            b"---\ntype: daily\ncreated: {{date}}\n---\n# {{title}} {{weekday}}\n",
        ),
        ("a.md", b"x"),
    ]);
    let Response::Capture { path, hash } = e
        .run(Request::Create {
            path: vp("daily/2024-02-29.md"),
            template: Some("daily".into()),
            title: None,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(path.as_str(), "daily/2024-02-29.md");
    assert_eq!(hash, e.hash("daily/2024-02-29.md"));
    assert_eq!(
        String::from_utf8(e.read("daily/2024-02-29.md")).unwrap(),
        "---\ntype: daily\ncreated: 2024-02-29\n---\n# 2024-02-29 Thursday\n"
    );
    // Exists: refused, untouched. Builtin note template, explicit title.
    let again = e.run(Request::Create {
        path: vp("a.md"),
        template: None,
        title: None,
    });
    assert!(matches!(again, Err(OpsError::Conflict { .. })));
    assert_eq!(e.read("a.md"), b"x");
    e.run(Request::Create {
        path: vp("inbox/t.md"),
        template: None,
        title: Some("My Title".into()),
    })
    .unwrap();
    let t = String::from_utf8(e.read("inbox/t.md")).unwrap();
    assert!(t.contains("# My Title") && t.contains("type: note"));
    assert!(matches!(
        e.run(Request::Create {
            path: vp("x.txt"),
            template: None,
            title: None
        }),
        Err(OpsError::Invalid { .. })
    ));
    assert!(matches!(
        e.run(Request::Create {
            path: vp("y.md"),
            template: Some("nope".into()),
            title: None
        }),
        Err(OpsError::NotFound { .. })
    ));
}

#[test]
fn wire_format() {
    let r: Request = serde_json::from_str(
        r#"{"op":"set_meta","path":"a.md","expect":"0000000000000000000000000000000000000000000000000000000000000000","key":"topics","value":["x","y"]}"#,
    )
    .unwrap();
    assert!(matches!(
        r,
        Request::SetMeta {
            value: Some(yantt_ops::MetaValue::List(_)),
            ..
        }
    ));
    let r: Request = serde_json::from_str(r#"{"op":"capture","title":"T","type":"idea"}"#).unwrap();
    assert!(matches!(r, Request::Capture { type_: Some(_), .. }));
    let r: Request = serde_json::from_str(r#"{"op":"search","query":"x"}"#).unwrap();
    assert_eq!(
        r,
        Request::Search {
            query: "x".into(),
            limit: None
        }
    );
    let err = serde_json::to_string(&OpsError::Stale { current: None }).unwrap();
    assert_eq!(err, r#"{"kind":"stale","current":null}"#);
    assert_eq!(yantt_ops::PROTO, 1);
}
