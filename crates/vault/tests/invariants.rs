//! Property test of the save/observe invariants on `Vault` + `MemFs`.
//!
//! Random interleavings of user edits, saves, external writes (also in the middle
//! of a save), deletes, renames and crashes. The model tracks every external text
//! and the oracle checks after each operation that none is silently lost and that
//! the save outcomes and the echo filter are consistent with the disk.

use proptest::prelude::*;
use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use yantt_core_types::{ContentHash, DocId, PathError, VaultPath};
use yantt_vault::fs::{Entry, Fs, Hook, MemFs, Stat};
use yantt_vault::{DiskState, SaveOutcome, SaveRequest, Vault};

/// `MemFs` shared between vault incarnations (a crash drops the vault, not the disk).
struct Shared(Arc<MemFs>);

impl Fs for Shared {
    fn read(&self, p: &Path) -> io::Result<Vec<u8>> {
        self.0.read(p)
    }
    fn write_atomic(&self, p: &Path, d: &[u8]) -> io::Result<()> {
        self.0.write_atomic(p, d)
    }
    fn create_new(&self, p: &Path, d: &[u8]) -> io::Result<bool> {
        self.0.create_new(p, d)
    }
    fn create_dir_all(&self, p: &Path) -> io::Result<()> {
        self.0.create_dir_all(p)
    }
    fn list(&self, d: &Path) -> io::Result<Vec<Entry>> {
        self.0.list(d)
    }
    fn exists(&self, p: &Path) -> bool {
        self.0.exists(p)
    }
    fn guard(&self, r: &Path, p: &VaultPath) -> Result<PathBuf, PathError> {
        self.0.guard(r, p)
    }
    fn write_temp(&self, t: &Path, d: &[u8]) -> io::Result<PathBuf> {
        self.0.write_temp(t, d)
    }
    fn exchange(&self, a: &Path, b: &Path) -> io::Result<()> {
        self.0.exchange(a, b)
    }
    fn rename(&self, f: &Path, t: &Path, n: bool) -> io::Result<()> {
        self.0.rename(f, t, n)
    }
    fn remove(&self, p: &Path) -> io::Result<()> {
        self.0.remove(p)
    }
    fn stat(&self, p: &Path) -> io::Result<Stat> {
        self.0.stat(p)
    }
}

#[derive(Debug, Clone)]
enum Op {
    UserEdit(String),
    Save {
        force: bool,
    },
    ExtWrite {
        text: String,
        noticed: bool,
    },
    /// Save with an external write at `AfterExchange` (else `BeforeExchange`).
    ExtWriteDuringSave {
        text: String,
        after: bool,
        force: bool,
    },
    /// Save with three external writes: before the swap, before the undo and while
    /// the undo's displaced copy is made (the swap-back/copy window).
    ExtWritesDuringSwapBack {
        first: String,
        second: String,
        third: String,
    },
    ExtDelete {
        noticed: bool,
    },
    ExtRecreate {
        text: String,
        noticed: bool,
    },
    ExtRename {
        to: usize,
    },
    Crash,
    AgentWritesOurBytes {
        noticed: bool,
    },
    /// The user adopts the disk text (drops the editor text).
    Reload,
}

const NAMES: [&str; 3] = ["a.md", "b.md", "c.md"];

fn text() -> impl Strategy<Value = String> {
    "[ab]{0,3}"
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => text().prop_map(Op::UserEdit),
        4 => any::<bool>().prop_map(|force| Op::Save { force }),
        4 => (text(), any::<bool>()).prop_map(|(text, noticed)| Op::ExtWrite { text, noticed }),
        3 => (text(), any::<bool>(), any::<bool>())
            .prop_map(|(text, after, force)| Op::ExtWriteDuringSave { text, after, force }),
        2 => (text(), text(), text()).prop_map(|(first, second, third)| {
            Op::ExtWritesDuringSwapBack { first, second, third }
        }),
        1 => any::<bool>().prop_map(|noticed| Op::ExtDelete { noticed }),
        1 => (text(), any::<bool>()).prop_map(|(text, noticed)| Op::ExtRecreate { text, noticed }),
        1 => (0..NAMES.len()).prop_map(|to| Op::ExtRename { to }),
        1 => Just(Op::Crash),
        1 => any::<bool>().prop_map(|noticed| Op::AgentWritesOurBytes { noticed }),
        1 => Just(Op::Reload),
    ]
}

struct Model {
    fs: Arc<MemFs>,
    vault: Vault<Shared>,
    id: DocId,
    cur: usize,
    version: u64,
    user_text: String,
    user_base: ContentHash,
    /// Every external text ever written.
    ext: Vec<Vec<u8>>,
    /// Every text anybody ever wrote (for "disk holds only written texts").
    written: HashSet<Vec<u8>>,
    /// External texts whose loss is not our doing (the agent overwrote or deleted them,
    /// or a later external write superseded them mid-save).
    excused: HashSet<Vec<u8>>,
}

fn abs(i: usize) -> PathBuf {
    PathBuf::from(format!("/{}", NAMES[i]))
}

fn vp(i: usize) -> VaultPath {
    VaultPath::from_rel(NAMES[i]).unwrap()
}

fn h(b: &[u8]) -> ContentHash {
    ContentHash::of(b)
}

impl Model {
    fn new(initial: &str) -> Self {
        let fs = Arc::new(MemFs::new());
        fs.write(&abs(0), initial.as_bytes());
        let mut vault =
            Vault::new(PathBuf::from("/"), Shared(Arc::clone(&fs))).without_symlink_check();
        let o = vault.open(&vp(0)).unwrap();
        let mut written = HashSet::new();
        written.insert(initial.as_bytes().to_vec());
        Self {
            fs,
            vault,
            id: o.id,
            cur: 0,
            version: 0,
            user_text: initial.to_owned(),
            user_base: o.hash,
            ext: Vec::new(),
            written,
            excused: HashSet::new(),
        }
    }

    fn disk(&self) -> Option<Vec<u8>> {
        self.fs.read(&abs(self.cur)).ok()
    }

    fn ext_write(&mut self, text: &str, noticed: bool) {
        let prev = self.disk();
        self.fs.write(&abs(self.cur), text.as_bytes());
        self.note_ext(text.as_bytes(), prev);
        if noticed {
            self.vault.observe(self.id, Some(h(text.as_bytes())));
        }
    }

    fn note_ext(&mut self, text: &[u8], prev: Option<Vec<u8>>) {
        if let Some(p) = prev {
            self.excused.insert(p);
        }
        self.ext.push(text.to_vec());
        self.written.insert(text.to_vec());
    }

    fn save(&mut self, force: bool, hook: Option<(String, bool)>) {
        self.version += 1;
        let before = self.disk();
        let fired = Arc::new(AtomicBool::new(false));
        let hooked_text = hook.as_ref().map(|(t, _)| t.clone());
        let after = hook.as_ref().is_some_and(|(_, a)| *a);
        let prevs: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
        if let Some((t, after)) = hook {
            let path = abs(self.cur);
            let (fired, prevs) = (Arc::clone(&fired), Arc::clone(&prevs));
            let at = if after {
                Hook::AfterExchange
            } else {
                Hook::BeforeExchange
            };
            self.fs.set_hook(Some(Box::new(move |hk, fs| {
                if hk == at && !fired.swap(true, Ordering::SeqCst) {
                    *prevs.lock().unwrap() = fs.read(&path).ok();
                    fs.write(&path, t.as_bytes());
                }
            })));
        }
        let ours = self.user_text.clone();
        self.written.insert(ours.as_bytes().to_vec());
        let base = self.user_base;
        let out = self
            .vault
            .save(
                self.id,
                SaveRequest {
                    version: self.version,
                    base,
                    text: &ours,
                    force,
                },
            )
            .expect("save must not fail on MemFs");
        self.fs.set_hook(None);
        let fired = fired.load(Ordering::SeqCst);
        if fired {
            let t = hooked_text.unwrap();
            // What was at the path when the agent wrote: ours (after) or the old disk.
            let prev = prevs.lock().unwrap().take();
            self.note_ext(t.as_bytes(), prev);
            if t.as_bytes() == self.user_text.as_bytes() {
                // Identical to the user's text: it cannot be lost to the user.
                self.excused.insert(t.into_bytes());
            }
            // A later external write supersedes what was on disk when the save began.
            if let Some(b) = &before {
                self.excused.insert(b.clone());
            }
        }
        let ours_b = ours.as_bytes();
        let disk = self.disk();
        match out {
            SaveOutcome::Missing => {
                assert!(
                    before.is_none() && !force,
                    "Missing only for a gone file without force"
                );
                assert!(disk.is_none(), "Missing must not write");
            }
            SaveOutcome::Saved { hash, .. } => {
                assert_eq!(hash, h(ours_b));
                match &before {
                    None => {
                        assert!(!fired, "hook cannot fire without a swap");
                        assert_eq!(
                            disk.as_deref(),
                            Some(ours_b),
                            "recreated file holds our text"
                        );
                    }
                    Some(b) => {
                        let at_swap: &[u8] = if fired && !after {
                            hooked_text_of(&self.ext)
                        } else {
                            b
                        };
                        assert!(
                            force || h(at_swap) == base,
                            "Saved over {at_swap:?} although base differs and not forced"
                        );
                        if fired && after {
                            assert_eq!(disk.as_deref(), Some(hooked_text_of(&self.ext)));
                        } else {
                            assert_eq!(
                                disk.as_deref(),
                                Some(ours_b),
                                "after Saved: disk == our bytes"
                            );
                        }
                    }
                }
                self.user_base = hash;
                if !(fired && after) {
                    // Echo: observing the disk right after our save changes nothing.
                    let d = self.disk().expect("saved file exists");
                    assert_eq!(
                        self.vault.doc(self.id).map(|d| d.disk()),
                        Some(h(&d)),
                        "own write would show as external"
                    );
                    assert_eq!(
                        self.vault.doc(self.id).map(|d| d.state),
                        Some(DiskState::Present { disk: h(&d) })
                    );
                }
            }
            SaveOutcome::Conflict {
                disk: dh,
                disk_text,
                displaced,
            } => {
                let b = before.as_ref().expect("conflict needs a file");
                // The external text that a newer one replaced is kept, not lost.
                for d in &displaced {
                    assert_eq!(self.fs.read(d).ok().as_ref(), Some(b));
                    assert!(fired && after);
                }
                // An external write identical to our bytes is taken for ours by the undo.
                let expected: Vec<u8> = if fired && (!after || hooked_text_of(&self.ext) != ours_b)
                {
                    hooked_text_of(&self.ext).to_vec()
                } else {
                    b.clone()
                };
                assert!(!force, "forced saves never conflict");
                let at_swap: &[u8] = if fired && !after {
                    hooked_text_of(&self.ext)
                } else {
                    b
                };
                assert!(
                    h(at_swap) != base,
                    "conflict although the displaced bytes equal base"
                );
                assert_eq!(
                    disk.as_deref(),
                    Some(expected.as_slice()),
                    "after Conflict: disk == latest external text"
                );
                assert_eq!(dh, h(&expected));
                assert_eq!(
                    disk_text.as_deref(),
                    String::from_utf8(expected.clone()).ok().as_deref()
                );
                assert!(expected != ours_b || h(&expected) != base, "unreachable");
            }
        }
    }

    /// A save racing three external writes. Only the generic oracle applies: no
    /// external text may be lost, whatever the interleaving did.
    fn save_swap_back(&mut self, texts: [&str; 3]) {
        let Some(before) = self.disk() else {
            self.save(false, None);
            return;
        };
        self.version += 1;
        let path = abs(self.cur);
        let fired: Arc<Mutex<Vec<String>>> = Arc::default();
        let (exchanges, renames) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let t: Vec<String> = texts.iter().map(|x| (*x).to_owned()).collect();
        let (f2, e2, r2) = (
            Arc::clone(&fired),
            Arc::clone(&exchanges),
            Arc::clone(&renames),
        );
        self.fs.set_hook(Some(Box::new(move |hk, fs| match hk {
            Hook::BeforeExchange if e2.fetch_add(1, Ordering::SeqCst) == 0 => {
                fs.write(&path, t[0].as_bytes());
                f2.lock().unwrap().push(t[0].clone());
            }
            Hook::AfterExchange if e2.load(Ordering::SeqCst) == 1 => {
                fs.write(&path, t[1].as_bytes());
                f2.lock().unwrap().push(t[1].clone());
            }
            Hook::BeforeRename
                if e2.load(Ordering::SeqCst) >= 2 && r2.fetch_add(1, Ordering::SeqCst) == 0 =>
            {
                fs.write(&path, t[2].as_bytes());
                f2.lock().unwrap().push(t[2].clone());
            }
            _ => {}
        })));
        let ours = self.user_text.clone();
        self.written.insert(ours.as_bytes().to_vec());
        let out = self
            .vault
            .save(
                self.id,
                SaveRequest {
                    version: self.version,
                    base: self.user_base,
                    text: &ours,
                    force: false,
                },
            )
            .expect("save must not fail on MemFs");
        self.fs.set_hook(None);
        let fired = fired.lock().unwrap().clone();
        for t in &fired {
            self.note_ext(t.as_bytes(), None);
            if *t == ours {
                self.excused.insert(t.clone().into_bytes());
            }
        }
        if !fired.is_empty() {
            self.excused.insert(before);
        }
        if let SaveOutcome::Saved { hash, .. } = out {
            self.user_base = hash;
        }
    }

    fn reopen_after_crash(&mut self) {
        if self.disk().is_none() {
            return; // nothing to reopen
        }
        self.vault =
            Vault::new(PathBuf::from("/"), Shared(Arc::clone(&self.fs))).without_symlink_check();
        self.id = self.vault.open(&vp(self.cur)).expect("reopen").id;
    }

    fn apply(&mut self, op: &Op) {
        match op {
            Op::UserEdit(t) => self.user_text.clone_from(t),
            Op::Save { force } => self.save(*force, None),
            Op::ExtWrite { text, noticed } => self.ext_write(text, *noticed),
            Op::ExtWriteDuringSave { text, after, force } => {
                self.save(*force, Some((text.clone(), *after)));
            }
            Op::ExtWritesDuringSwapBack {
                first,
                second,
                third,
            } => self.save_swap_back([first, second, third]),
            Op::ExtDelete { noticed } => {
                if let Some(prev) = self.disk() {
                    self.fs.remove(&abs(self.cur)).unwrap();
                    self.excused.insert(prev);
                    if *noticed {
                        self.vault.observe(self.id, None);
                    }
                }
            }
            Op::ExtRecreate { text, noticed } => {
                if self.disk().is_none() {
                    self.ext_write(text, *noticed);
                }
            }
            Op::ExtRename { to } => {
                if *to != self.cur && self.disk().is_some() && !self.fs.exists(&abs(*to)) {
                    self.fs.rename(&abs(self.cur), &abs(*to), true).unwrap();
                    self.cur = *to;
                    // What the watcher does for a rename event.
                    self.vault.retarget(self.id, vp(*to));
                }
            }
            Op::Crash => self.reopen_after_crash(),
            Op::AgentWritesOurBytes { noticed } => {
                let t = self.user_text.clone();
                self.ext_write(&t, *noticed);
            }
            Op::Reload => {
                if let Some(d) = self.disk()
                    && let Ok(t) = String::from_utf8(d.clone())
                {
                    self.user_text = t;
                    self.user_base = h(&d);
                    self.vault.observe(self.id, Some(h(&d)));
                }
            }
        }
    }

    /// Invariants that must hold after every operation.
    fn oracle(&self) {
        let files = self.fs.files();
        // No external text silently lost.
        for t in &self.ext {
            if self.excused.contains(t) {
                continue;
            }
            assert!(
                files.values().any(|c| c == t),
                "external text {:?} was lost; files: {files:?}",
                String::from_utf8_lossy(t)
            );
        }
        // The note only ever holds a text somebody wrote.
        if let Some(d) = self.disk() {
            assert!(
                self.written.contains(&d) || d == self.user_text.as_bytes(),
                "disk holds unknown bytes {d:?}"
            );
        }
        // No temp files left behind.
        assert!(
            files.keys().all(|p| !p
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".yantt-tmp-")),
            "temp file leaked: {:?}",
            files.keys()
        );
    }
}

/// The most recent external text (the one a hook wrote last).
fn hooked_text_of(ext: &[Vec<u8>]) -> &[u8] {
    ext.last().expect("hook wrote a text")
}

#[test]
fn save_and_watch_invariants_hold_under_any_interleaving() {
    let config = Config {
        cases: 256,
        failure_persistence: None,
        ..Config::default()
    };
    let mut runner =
        TestRunner::new_with_rng(config, TestRng::deterministic_rng(RngAlgorithm::ChaCha));
    let strat = (text(), prop::collection::vec(op(), 1..24));
    let result = runner.run(&strat, |(initial, ops)| {
        let mut m = Model::new(&initial);
        for o in &ops {
            m.apply(o);
            m.oracle();
        }
        Ok(())
    });
    if let Err(e) = result {
        panic!("{e}");
    }
}
