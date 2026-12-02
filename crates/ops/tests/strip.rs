//! "Strip YANTT metadata": only the app's keys go, a preview writes nothing, and
//! each file is written only if it is still as previewed.

use std::sync::Arc;
use yantt_core_types::{ContentHash, StripKinds, VaultPath};
use yantt_index::Index;
use yantt_ops::{OpsCtx, OpsError, Request, Response, handle};
use yantt_vault::Vault;
use yantt_vault::fs::RealFs;

const NOTE: &str = "---\ntype: note\ntopics: [a, b]\ncreated: 2026-01-02\nauthor: Max # theirs\n---\n\n# Title\n\n- [ ] Ask Max [status:: waiting] [due:: 2026-12-03] [prio:: high] ^t-k3x7ab\n- [x] Done thing [done:: 2026-11-27]\n\n```\n- [ ] not a task [due:: 2026-01-01] ^t-zzzzzz\n```\n";
const PLAIN: &str = "---\ncreated: 2026-01-02\ntype: note\n---\n\n# Only ours\n";
const OUTSIDE: &str = "---\ncreated: 2026-01-02\n---\n# Elsewhere\n";

const ALL: StripKinds = StripKinds {
    frontmatter: true,
    ids: true,
    fields: true,
};

fn setup() -> (tempfile::TempDir, std::path::PathBuf, Vault<RealFs>, Index) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (p, c) in [
        ("shared/a.md", NOTE),
        ("shared/sub/b.md", PLAIN),
        ("other/c.md", OUTSIDE),
    ] {
        let abs = root.join(p);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(abs, c).unwrap();
    }
    let vault = Vault::new(root.clone(), RealFs);
    let index = Index::build(root.clone(), Arc::new(RealFs));
    (dir, root, vault, index)
}

fn vp(s: &str) -> VaultPath {
    VaultPath::from_rel(s).unwrap()
}

#[test]
fn preview_lists_only_the_apps_metadata_and_writes_nothing() {
    let (_d, root, vault, index) = setup();
    let ctx = OpsCtx::new(&vault, &index);
    let Response::StripPreview { files, skipped, .. } = handle(
        &ctx,
        Request::StripPreview {
            scope: "shared".into(),
            kinds: ALL,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert!(skipped.is_empty(), "{skipped:?}");
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["shared/a.md", "shared/sub/b.md"]);
    let a = &files[0];
    let del: Vec<&str> = a
        .lines
        .iter()
        .filter(|l| l.del)
        .map(|l| l.text.as_str())
        .collect();
    assert!(
        del.contains(&"type: note") && del.contains(&"created: 2026-01-02"),
        "{del:?}"
    );
    assert!(!del.iter().any(|l| l.contains("author")));
    let add: Vec<&str> = a
        .lines
        .iter()
        .filter(|l| !l.del)
        .map(|l| l.text.as_str())
        .collect();
    assert!(add.contains(&"- [ ] Ask Max [prio:: high]"), "{add:?}");
    assert!(add.contains(&"- [x] Done thing"), "{add:?}");
    assert_eq!(
        std::fs::read_to_string(root.join("shared/a.md")).unwrap(),
        NOTE
    );
}

#[test]
fn apply_strips_by_compare_and_swap_and_keeps_everything_else() {
    let (_d, root, vault, index) = setup();
    let ctx = OpsCtx::new(&vault, &index);
    let h = |p: &str| ContentHash::of(&std::fs::read(root.join(p)).unwrap());
    let strip = |p: &str, expect, kinds| {
        handle(
            &ctx,
            Request::StripFile {
                path: vp(p),
                expect,
                kinds,
            },
        )
    };
    strip("shared/a.md", h("shared/a.md"), ALL).unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("shared/a.md")).unwrap(),
        "---\nauthor: Max # theirs\n---\n\n# Title\n\n- [ ] Ask Max [prio:: high]\n- [x] Done thing\n\n```\n- [ ] not a task [due:: 2026-01-01] ^t-zzzzzz\n```\n"
    );
    // A block left empty goes, with the blank line after it.
    strip("shared/sub/b.md", h("shared/sub/b.md"), ALL).unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("shared/sub/b.md")).unwrap(),
        "# Only ours\n"
    );
    // A changed file is not written.
    let old = h("other/c.md");
    std::fs::write(root.join("other/c.md"), format!("{OUTSIDE}more\n")).unwrap();
    assert!(matches!(
        strip("other/c.md", old, ALL),
        Err(OpsError::Stale { .. })
    ));
    // Only the kinds asked for.
    let (_d2, root2, vault2, index2) = setup();
    let ctx2 = OpsCtx::new(&vault2, &index2);
    let ids_only = StripKinds {
        frontmatter: false,
        ids: true,
        fields: false,
    };
    handle(
        &ctx2,
        Request::StripFile {
            path: vp("shared/a.md"),
            expect: ContentHash::of(NOTE.as_bytes()),
            kinds: ids_only,
        },
    )
    .unwrap();
    let t = std::fs::read_to_string(root2.join("shared/a.md")).unwrap();
    assert!(t.starts_with("---\ntype: note\n"), "{t}");
    assert!(
        t.contains("- [ ] Ask Max [status:: waiting] [due:: 2026-12-03] [prio:: high]\n"),
        "{t}"
    );
    assert!(!t.contains("^t-k3x7ab") && t.contains("^t-zzzzzz"), "{t}");
}

/// `text` as `shared/n.md` after stripping `kinds`.
fn strip_one(text: &str, kinds: StripKinds) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("shared")).unwrap();
    std::fs::write(root.join("shared/n.md"), text).unwrap();
    let vault = Vault::new(root.clone(), RealFs);
    let index = Index::build(root.clone(), Arc::new(RealFs));
    let ctx = OpsCtx::new(&vault, &index);
    handle(
        &ctx,
        Request::StripFile {
            path: vp("shared/n.md"),
            expect: ContentHash::of(text.as_bytes()),
            kinds,
        },
    )
    .unwrap();
    std::fs::read_to_string(root.join("shared/n.md")).unwrap()
}

#[test]
fn task_lines_lose_only_the_removed_bytes() {
    let cases = [
        // A foreign field glued to ours, odd spacing and a `*` marker stay as written.
        (
            "*   [ ]   Ask  Max [prio::high][due:: 2026-12-03]   [x:: 1] ^t-k3x7ab\n",
            "*   [ ]   Ask  Max [prio::high]  [x:: 1]\n",
        ),
        (
            "- [ ] a [due:: 2026-12-03][prio:: high]\n",
            "- [ ] a [prio:: high]\n",
        ),
        (
            "- [ ] a  [status:: waiting]  [prio::  high ]\r\n- [x] b [done:: 2026-11-27] ^t-aaaaaa\r\n",
            "- [ ] a   [prio::  high ]\r\n- [x] b\r\n",
        ),
        // No line terminator at the end.
        ("- [ ] last [due:: 2026-01-01] ^t-bbbbbb", "- [ ] last"),
        ("- [ ] ^t-cccccc", "- [ ]"),
    ];
    for (input, want) in cases {
        assert_eq!(strip_one(input, ALL), want, "{input:?}");
    }
}

#[test]
fn referenced_ids_are_kept_and_named_in_the_preview() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("shared")).unwrap();
    let a = "- [ ] linked ^t-aaaaaa\n- [ ] free ^t-bbbbbb\n- [ ] self ^t-cccccc\n\nSee [[#^t-cccccc]].\n";
    std::fs::write(root.join("shared/a.md"), a).unwrap();
    std::fs::write(root.join("b.md"), "![[a#^t-aaaaaa]]\n").unwrap();
    let vault = Vault::new(root.clone(), RealFs);
    let index = Index::build(root.clone(), Arc::new(RealFs));
    let ctx = OpsCtx::new(&vault, &index);
    let Response::StripPreview { kept, .. } = handle(
        &ctx,
        Request::StripPreview {
            scope: "shared".into(),
            kinds: ALL,
        },
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(
        kept,
        [
            "shared/a.md: ^t-aaaaaa kept: referenced by b.md",
            "shared/a.md: ^t-cccccc kept: referenced by shared/a.md",
        ]
    );
    handle(
        &ctx,
        Request::StripFile {
            path: vp("shared/a.md"),
            expect: ContentHash::of(a.as_bytes()),
            kinds: ALL,
        },
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("shared/a.md")).unwrap(),
        "- [ ] linked ^t-aaaaaa\n- [ ] free\n- [ ] self ^t-cccccc\n\nSee [[#^t-cccccc]].\n"
    );
}

#[test]
fn a_block_with_only_a_comment_left_stays() {
    assert_eq!(
        strip_one("---\ntype: note\n# mine\n---\nx\n", ALL),
        "---\n# mine\n---\nx\n"
    );
    assert_eq!(
        strip_one("---\r\ncreated: 2026-01-02\r\n---\r\n\r\nx\r\n", ALL),
        "x\r\n"
    );
}
