//! Incremental updates must equal a fresh build (invariant 12).

use proptest::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use yantt_core_types::VaultPath;
use yantt_index::{Index, IndexEvent};
use yantt_vault::fs::RealFs;

const DIRS: [&str; 5] = ["", "a", "b", "a/c", "todos"];
const NAMES: [&str; 4] = ["n0.md", "n1.md", "Ärger.md", "x.txt"];
const CONTENTS: [&[u8]; 11] = [
    b"# Title\nbody word [[n1]]\n",
    b"---\ntype: t\ntopics: [x]\ncreated: 2026-01-01\n---\n- [ ] task @cite\n[l](n1.md)\n",
    b"",
    b"---\ntitle: N2\n---\n\xc3\xbcber Stra\xc3\x9fe [[N2]]\n",
    b"A\xcc\x88rger [[\xc3\x84rger]] [[a/n0]]\n",
    b"\xff\xfe not utf8 \xff",
    b"---\ntitle: n1\ntype: T\ntopics: [x, yes]\n---\n[[N0]] [[\xc3\x84rger]] [x](a/n0.md)\n",
    b"---\ntitle: \xc3\x84rger\ncreated: 2025-05-05\n---\n[[n1]] [[n1]] - [ ] t\n",
    b"[[]] [[#h]] [[a/c/n1]] [[b/n0.md]] word word\n",
    b"---\ntype: todos\ncolor: blue\n---\n# Group\n\n- [ ] one [status:: in-progress] [due:: 2026-12-03] ^t-abcdef\n  continuation\n- [x] two [done:: 2026-11-27]\n  - [ ] sub\n",
    b"# Inbox\r\n- [ ] crlf [scheduled:: 2026-11-29]\r\n- [ ] [[n1]] link last\r\n",
];

#[derive(Clone, Debug)]
enum Op {
    Write(usize, usize, usize),
    Delete(usize, usize),
    Rename((usize, usize), (usize, usize)),
    DirRename(usize, usize),
    Touch(usize, usize),
    Rescan,
    BeginScan,
    FinishScan,
    Flush,
}

fn op() -> impl Strategy<Value = Op> {
    let d = 0..DIRS.len();
    let n = 0..NAMES.len();
    prop_oneof![
        4 => (d.clone(), n.clone(), 0..CONTENTS.len()).prop_map(|(d, n, c)| Op::Write(d, n, c)),
        2 => (d.clone(), n.clone()).prop_map(|(d, n)| Op::Delete(d, n)),
        2 => ((d.clone(), n.clone()), (d.clone(), n.clone())).prop_map(|(a, b)| Op::Rename(a, b)),
        2 => (1usize..3, 0usize..4).prop_map(|(a, b)| Op::DirRename(a, b)),
        1 => (d, n).prop_map(|(d, n)| Op::Touch(d, n)),
        1 => Just(Op::Rescan),
        1 => Just(Op::BeginScan),
        1 => Just(Op::FinishScan),
        2 => Just(Op::Flush),
    ]
}

fn file(root: &Path, d: usize, n: usize) -> PathBuf {
    root.join(DIRS[d]).join(NAMES[n])
}

fn vp(root: &Path, p: &Path) -> VaultPath {
    VaultPath::from_abs(root, p).unwrap()
}

fn dir_vp(d: usize) -> Option<VaultPath> {
    VaultPath::from_rel(DIRS[d]).ok()
}

fn flush(idx: &Index, pending: &mut Vec<IndexEvent>, keys: &[u8]) {
    // Duplicate and shuffle (by sorting on a random key).
    let mut ev: Vec<(u8, IndexEvent)> = Vec::new();
    for (i, e) in pending.drain(..).enumerate() {
        let k = keys.get(i % keys.len().max(1)).copied().unwrap_or(0);
        ev.push((k, e.clone()));
        if k % 3 == 0 {
            ev.push((k.wrapping_mul(7), e));
        }
    }
    ev.sort_by_key(|(k, _)| *k);
    idx.apply(ev.into_iter().map(|(_, e)| e).collect());
}

fn run(ops: Vec<Op>, keys: Vec<u8>) {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().to_path_buf();
    for d in DIRS {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let idx = Index::build(&root, Arc::new(RealFs));
    let mut pending: Vec<IndexEvent> = Vec::new();
    let mut scan = None;
    for op in ops {
        match op {
            Op::Write(d, n, c) => {
                let p = file(&root, d, n);
                if std::fs::write(&p, CONTENTS[c]).is_ok() {
                    pending.push(IndexEvent::Changed(vp(&root, &p)));
                }
            }
            Op::Touch(d, n) => {
                let p = file(&root, d, n);
                if let Ok(b) = std::fs::read(&p) {
                    std::fs::write(&p, b).unwrap();
                    pending.push(IndexEvent::Changed(vp(&root, &p)));
                }
            }
            Op::Delete(d, n) => {
                let p = file(&root, d, n);
                if std::fs::remove_file(&p).is_ok() {
                    pending.push(IndexEvent::Removed(vp(&root, &p)));
                }
            }
            Op::Rename(a, b) => {
                let (pa, pb) = (file(&root, a.0, a.1), file(&root, b.0, b.1));
                if pa != pb && pa.is_file() && std::fs::rename(&pa, &pb).is_ok() {
                    pending.push(IndexEvent::Renamed {
                        from: vp(&root, &pa),
                        to: vp(&root, &pb),
                    });
                }
            }
            Op::DirRename(a, b) => {
                // Directories "a" and "b" to "a", "b", "a/c", or a new name.
                let (pa, pb) = (root.join(DIRS[a]), root.join(["a", "b", "z", "a/q"][b]));
                if pa != pb
                    && pa.is_dir()
                    && !pb.starts_with(&pa)
                    && std::fs::rename(&pa, &pb).is_ok()
                {
                    pending.push(IndexEvent::DirRenamed {
                        from: dir_vp(a).unwrap(),
                        to: vp(&root, &pb),
                    });
                    // Recreate the original dirs so later writes have a place.
                    for d in DIRS {
                        let _ = std::fs::create_dir_all(root.join(d));
                    }
                }
            }
            Op::Rescan => pending.push(IndexEvent::Rescan),
            Op::BeginScan => {
                if scan.is_none() {
                    let t = idx.begin_rescan();
                    let r = idx.scan(&t);
                    scan = Some((t, r));
                }
            }
            Op::FinishScan => {
                if let Some((t, r)) = scan.take() {
                    idx.finish_rescan(t, r);
                }
            }
            Op::Flush => flush(&idx, &mut pending, &keys),
        }
    }
    flush(&idx, &mut pending, &keys);
    if let Some((t, r)) = scan.take() {
        idx.finish_rescan(t, r);
    }
    let fresh = Index::build(&root, Arc::new(RealFs));
    let (a, b) = (idx.snapshot().dump(), fresh.snapshot().dump());
    assert_eq!(a, b, "incremental index differs from a fresh build");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    #[test]
    fn incremental_equals_rebuild(
        ops in proptest::collection::vec(op(), 1..40),
        keys in proptest::collection::vec(any::<u8>(), 1..16),
    ) {
        run(ops, keys);
    }
}

#[test]
fn scan_started_before_newer_updates_keeps_them() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path();
    std::fs::write(root.join("a.md"), "one").unwrap();
    let idx = Index::build(root, Arc::new(RealFs));
    let t = idx.begin_rescan();
    let r = idx.scan(&t);
    std::fs::write(root.join("a.md"), "two").unwrap();
    idx.apply(vec![IndexEvent::Changed(
        VaultPath::from_rel("a.md").unwrap(),
    )]);
    idx.finish_rescan(t, r);
    let s = idx.snapshot();
    assert_eq!(&*s.notes[0].text, "two");
}
