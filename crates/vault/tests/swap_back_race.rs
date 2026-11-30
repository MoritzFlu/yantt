//! Deterministic reproduction of the loss seen in the app's
//! `racing_agent_and_saves_never_lose_an_external_text` (see
//! .git/claude/plans/ux/race-investigation.md).
//!
//! Interleaving: a save swaps its bytes in (the note held `agent1`), a second
//! agent write (`agent2`) replaces our bytes before the undo, the undo swaps
//! `agent2` into the temp file and `agent1` back, and while the save copies
//! `agent1` to a displaced file a third agent write (`agent3`) lands on the note.
//! The save then moves `agent2` over the note with a plain rename, so `agent3`
//! must survive somewhere; on f10a43d it is overwritten.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use yantt_core_types::VaultPath;
use yantt_vault::fs::{Hook, MemFs};
use yantt_vault::{SaveOutcome, SaveRequest, Vault};

const A: &str = "/a.md";

#[test]
fn third_agent_write_during_swap_back_is_not_lost() {
    let fs = MemFs::new();
    fs.write(Path::new(A), b"old\n");
    let mut v = Vault::new(PathBuf::from("/"), fs).without_symlink_check();
    let o = v.open(&VaultPath::from_rel("a.md").unwrap()).unwrap();

    let exchanges = Arc::new(AtomicUsize::new(0));
    let renames = Arc::new(AtomicUsize::new(0));
    let (e2, r2) = (exchanges.clone(), renames.clone());
    v.fs().set_hook(Some(Box::new(move |h, fs: &MemFs| match h {
        // Before our swap: the agent's first write.
        Hook::BeforeExchange if e2.fetch_add(1, Ordering::SeqCst) == 0 => {
            fs.write(Path::new(A), b"agent1\n");
        }
        // After our swap, before the undo: the second write replaces our bytes.
        Hook::AfterExchange if e2.load(Ordering::SeqCst) == 1 => {
            fs.write(Path::new(A), b"agent2\n");
        }
        // After the undo, before the save puts agent2 back on the note (the first
        // rename keeps the copy of agent1 as a displaced file): the third write.
        Hook::BeforeRename if r2.fetch_add(1, Ordering::SeqCst) == 0 => {
            fs.write(Path::new(A), b"agent3\n");
        }
        _ => {}
    })));

    let r = v
        .save(
            o.id,
            SaveRequest {
                version: 1,
                base: o.hash,
                text: "mine\n",
                force: false,
            },
        )
        .unwrap();
    v.fs().set_hook(None);
    assert!(matches!(r, SaveOutcome::Conflict { .. }), "{r:?}");
    assert!(
        renames.load(Ordering::SeqCst) >= 1,
        "interleaving not reached"
    );

    let all: Vec<Vec<u8>> = v.fs().files().into_values().collect();
    for text in [&b"agent1\n"[..], b"agent2\n", b"agent3\n"] {
        assert!(
            all.iter().any(|b| b == text),
            "{:?} lost; files: {:?}",
            String::from_utf8_lossy(text),
            v.fs()
                .files()
                .into_iter()
                .map(|(p, b)| (p, String::from_utf8_lossy(&b).into_owned()))
                .collect::<Vec<_>>()
        );
    }
}
