//! Open documents and safe saving.

use crate::doc::{DiskState, Doc};
use crate::error::VaultError;
use crate::fs::{DISPLACED_PREFIX, Fs};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use yantt_core_types::{ContentHash, DocId, DocMeta, PathError, VaultPath, detect};

/// Process-wide document id counter: ids are never reused, not even by a new
/// [`Vault`], so a stale id from an earlier folder cannot address another note.
static NEXT_DOC_ID: AtomicU32 = AtomicU32::new(1);

const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// A freshly opened note.
#[derive(Debug, Clone)]
pub struct Opened {
    /// Document id.
    pub id: DocId,
    /// Path of the note.
    pub path: VaultPath,
    /// Text without BOM.
    pub text: String,
    /// Detected metadata.
    pub meta: DocMeta,
    /// Hash of the full file bytes including BOM.
    pub hash: ContentHash,
}

/// A save request from the UI.
#[derive(Debug, Clone, Copy)]
pub struct SaveRequest<'a> {
    /// Must be greater than the last saved version of the document.
    pub version: u64,
    /// Hash of the disk content the UI's text derives from.
    pub base: ContentHash,
    /// Editor text (without BOM).
    pub text: &'a str,
    /// Write even if the disk differs from `base` (or the file is gone).
    pub force: bool,
}

/// Result of a save.
#[derive(Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Written. `displaced`: file holding the bytes that were on disk at the moment of the swap
    /// (caller re-checks it after settling: delete if hash == base, else keep as conflict copy).
    Saved {
        /// Saved version.
        version: u64,
        /// Hash of the written bytes.
        hash: ContentHash,
        /// Sibling file with the replaced bytes, if any.
        displaced: Option<PathBuf>,
    },
    /// Disk differs from `base`; nothing written, disk keeps the external text.
    Conflict {
        /// Hash of the current disk content.
        disk: ContentHash,
        /// The disk text (BOM stripped), `None` if it is not UTF-8.
        disk_text: Option<String>,
        /// Sibling files with earlier external texts that were replaced by newer
        /// ones while the save undid its swap (to be kept as conflict copies).
        displaced: Vec<PathBuf>,
    },
    /// File is gone and state is Missing; save again with force to recreate.
    Missing,
}

/// A copy of what the vault knows about an open document.
///
/// `generation` changes on every save, observe and retarget, so a caller can check
/// that nothing happened to the document while it worked without holding a lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocSnapshot {
    /// Current path of the note.
    pub path: VaultPath,
    /// Canonical vault-relative path of the real file if the note is reached
    /// through a symlink (`None` otherwise).
    pub target: Option<VaultPath>,
    /// Disk state.
    pub state: DiskState,
    /// Generation counter.
    pub generation: u64,
    /// Detected metadata.
    pub meta: DocMeta,
}

impl DocSnapshot {
    /// Hash of the bytes the core last wrote or observed (`Present.disk` or
    /// `Missing.last`).
    pub fn disk(&self) -> ContentHash {
        match self.state {
            DiskState::Present { disk } => disk,
            DiskState::Missing { last } => last,
            DiskState::Markers { base_hash } => base_hash,
        }
    }
}

/// The notes folder and its open documents.
pub struct Vault<F: Fs> {
    root: PathBuf,
    fs: F,
    docs: BTreeMap<DocId, Doc>,
    check_symlinks: bool,
}

enum Swap {
    Saved(Option<PathBuf>),
    Conflict(ContentHash, Option<String>, Vec<PathBuf>),
    Missing,
}

/// Result of [`Vault::write_path`].
#[derive(Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    /// Written. `displaced`: file holding the bytes that were on disk at the moment
    /// of the swap (the caller settles it like the `displaced` file of a save).
    Written {
        /// Hash of the written bytes.
        hash: ContentHash,
        /// Sibling file with the replaced bytes, if any.
        displaced: Option<PathBuf>,
    },
    /// The precondition failed; nothing was written.
    Stale {
        /// Hash of the file now on disk, `None` if it does not exist.
        current: Option<ContentHash>,
        /// Sibling files with earlier external texts that were replaced by newer
        /// ones while the write undid its swap (to be kept as conflict copies).
        displaced: Vec<PathBuf>,
    },
}

/// The precondition of a compare-and-swap write.
#[derive(Clone, Copy)]
struct Cas {
    /// Hash the disk must have; `None`: the file must not exist.
    base: Option<ContentHash>,
    /// The file is known to be gone: do not recreate it (unless `force`).
    is_missing: bool,
    /// Write whatever is on disk.
    force: bool,
}

/// A failed [`Vault::write_cas`]: the error and bytes that must be kept.
struct CasFail {
    err: VaultError,
    kept: Option<(PathBuf, Tmp)>,
}

/// What the temp file of a save holds while the save is running.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tmp {
    /// Our bytes (or nothing worth keeping): it may be deleted.
    Ours,
    /// Bytes taken out of the note by the swap, which the note's new content
    /// replaced: they must not be deleted. `note_is_ours`: the note holds our bytes.
    Displaced { note_is_ours: bool },
    /// Unknown content (after a failed undo step): keep it.
    Unknown,
}

fn disk_text(bytes: &[u8]) -> Option<String> {
    let body = bytes.strip_prefix(&BOM).unwrap_or(bytes);
    String::from_utf8(body.to_vec()).ok()
}

fn io_err(path: &str, source: std::io::Error) -> VaultError {
    VaultError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Canonical vault-relative location of `abs` if it differs from `p`.
fn target_of(root: &Path, p: &VaultPath, abs: &Path) -> Option<VaultPath> {
    let real = abs.canonicalize().ok()?;
    let t = VaultPath::from_abs(&root.canonicalize().ok()?, &real).ok()?;
    (t != *p).then_some(t)
}

impl<F: Fs> Vault<F> {
    /// Creates a vault rooted at `root`; paths are checked for symlink escapes.
    pub fn new(root: PathBuf, fs: F) -> Self {
        Self {
            root,
            fs,
            docs: BTreeMap::new(),
            check_symlinks: true,
        }
    }

    /// Disables the symlink check (needed for in-memory filesystems).
    pub fn without_symlink_check(mut self) -> Self {
        self.check_symlinks = false;
        self
    }

    /// Vault root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The filesystem backend.
    pub fn fs(&self) -> &F {
        &self.fs
    }

    fn abs(&self, p: &VaultPath) -> Result<PathBuf, VaultError> {
        Ok(if self.check_symlinks {
            p.resolve(&self.root)?
        } else {
            p.to_path(&self.root)
        })
    }

    /// Opens a note under a fresh [`DocId`]. Opening the same path twice gives
    /// two independent documents, each with its own base hash and version. Non-UTF-8 files are rejected with `NotUtf8`.
    pub fn open(&mut self, p: &VaultPath) -> Result<Opened, VaultError> {
        let abs = self.abs(p)?;
        let bytes = self.fs.read(&abs).map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                VaultError::NotFound(p.as_str().to_owned())
            } else {
                io_err(p.as_str(), e)
            }
        })?;
        let meta = detect(&bytes);
        let body = if meta.bom { &bytes[3..] } else { &bytes[..] };
        let text = String::from_utf8(body.to_vec())
            .map_err(|_| VaultError::NotUtf8(p.as_str().to_owned()))?;
        let hash = ContentHash::of(&bytes);
        let id = DocId(NEXT_DOC_ID.fetch_add(1, Ordering::Relaxed));
        let target = self.target_for(p, &abs);
        self.docs.insert(
            id,
            Doc {
                path: p.clone(),
                target,
                meta,
                state: DiskState::Present { disk: hash },
                last_version: 0,
                generation: 0,
            },
        );
        Ok(Opened {
            id,
            path: p.clone(),
            text,
            meta,
            hash,
        })
    }

    fn target_for(&self, p: &VaultPath, abs: &Path) -> Option<VaultPath> {
        if self.check_symlinks {
            target_of(&self.root, p, abs)
        } else {
            None
        }
    }

    /// Resolves symlinks of the note itself: a link inside the vault is written
    /// through (the link is kept); a target outside the vault is an error.
    fn write_target(&self, abs: PathBuf) -> Result<PathBuf, VaultError> {
        if !self.check_symlinks {
            return Ok(abs);
        }
        match abs.symlink_metadata() {
            Ok(m) if m.file_type().is_symlink() => {
                let io = |e: std::io::Error| VaultError::Path(PathError::Io(e.to_string()));
                let target = abs.canonicalize().map_err(io)?;
                let root = self.root.canonicalize().map_err(io)?;
                if target.starts_with(&root) {
                    Ok(target)
                } else {
                    Err(PathError::Escapes.into())
                }
            }
            _ => Ok(abs),
        }
    }

    /// Saves editor text without ever overwriting an unseen external change.
    ///
    /// `req.version` must be greater than the last saved version, else
    /// `StaleVersion`. The text is written as is (plus the BOM if the file had
    /// one). The new bytes go to a temp file that is swapped with the note
    /// (`RENAME_EXCHANGE`); the displaced bytes are then compared with `req.base`:
    /// if they differ (an external write slipped in) the swap is undone and
    /// `Conflict` is returned, unless `req.force`. A conflict does not change the
    /// recorded disk hash: the next save must carry an explicit base or force.
    /// On errors the note keeps its content.
    pub fn save(&mut self, id: DocId, req: SaveRequest<'_>) -> Result<SaveOutcome, VaultError> {
        let doc = self
            .docs
            .get(&id)
            .ok_or_else(|| VaultError::NotFound(format!("doc {}", id.0)))?;
        let name = doc.path.as_str().to_owned();
        if req.version <= doc.last_version {
            return Err(VaultError::StaleVersion(
                name,
                req.version,
                doc.last_version,
            ));
        }
        let is_missing = matches!(doc.state, DiskState::Missing { .. });
        let bom = doc.meta.bom;
        let abs = self.abs(&doc.path)?;
        let abs = self.write_target(abs)?;
        let mut bytes = Vec::with_capacity(req.text.len() + 3);
        if bom {
            bytes.extend_from_slice(&BOM);
        }
        bytes.extend_from_slice(req.text.as_bytes());
        let ours = ContentHash::of(&bytes);
        let cas = Cas {
            base: Some(req.base),
            is_missing,
            force: req.force,
        };
        let res = self.write_cas(&abs, &name, &bytes, cas);
        let target = self.target_for(&self.docs[&id].path, &abs);
        let res = match res {
            Ok(r) => r,
            Err(CasFail { err, kept }) => {
                // An error after the swap: the note may hold our bytes, and the
                // watcher may have seen them: record what we know, invalidate.
                if let Some(d) = self.docs.get_mut(&id) {
                    d.generation += 1;
                    if matches!(kept, Some((_, Tmp::Displaced { note_is_ours: true }))) {
                        d.state = DiskState::Present { disk: ours };
                    }
                }
                return Err(match kept {
                    Some((displaced, _)) => VaultError::WithDisplaced {
                        displaced,
                        source: Box::new(err),
                    },
                    None => err,
                });
            }
        };
        match res {
            Swap::Saved(displaced) => {
                if let Some(d) = self.docs.get_mut(&id) {
                    d.state = if matches!(d.state, DiskState::Markers { .. }) {
                        DiskState::Markers { base_hash: ours }
                    } else {
                        DiskState::Present { disk: ours }
                    };
                    d.last_version = req.version;
                    d.generation += 1;
                    d.meta.final_newline = detect(&bytes).final_newline;
                    d.target = target;
                }
                Ok(SaveOutcome::Saved {
                    version: req.version,
                    hash: ours,
                    displaced,
                })
            }
            Swap::Conflict(disk, disk_text, displaced) => {
                // The swap-and-undo briefly showed our bytes on disk: invalidate
                // anything a watcher computed meanwhile.
                if let Some(d) = self.docs.get_mut(&id) {
                    d.generation += 1;
                }
                Ok(SaveOutcome::Conflict {
                    disk,
                    disk_text,
                    displaced,
                })
            }
            Swap::Missing => Ok(SaveOutcome::Missing),
        }
    }

    /// Writes `bytes` to `abs` by the exchange algorithm of [`Vault::save`] (temp file,
    /// swap, compare the displaced bytes with `cas.base`, undo on mismatch).
    fn write_cas(&self, abs: &Path, name: &str, bytes: &[u8], cas: Cas) -> Result<Swap, CasFail> {
        let ours = ContentHash::of(bytes);
        let tmp = self.fs.write_temp(abs, bytes).map_err(|e| CasFail {
            err: io_err(name, e),
            kept: None,
        })?;
        let tmp_state = Cell::new(Tmp::Ours);
        let res = self.swap_in(abs, &tmp, name, cas, ours, &tmp_state);
        // `Saved` consumed the temp file or returned it as `displaced`. Otherwise it
        // may go, unless it holds bytes that exist nowhere else.
        let kept = match (&res, tmp_state.get()) {
            (Ok(Swap::Saved(_)), _) => None,
            (_, Tmp::Ours) => {
                let _ = self.fs.remove(&tmp);
                None
            }
            (_, st) => Some((self.keep_displaced(abs, &tmp, ours), st)),
        };
        res.map_err(|err| CasFail { err, kept })
    }

    /// Compare-and-swap write of `bytes` (exactly as given, no BOM handling) to the
    /// note at `path`, for agent operations. `expect` is the hash of the bytes the
    /// caller based its edit on; `None` means the file must not exist (it is created,
    /// with missing parent folders).
    ///
    /// Uses the exchange algorithm of [`Vault::save`], including symlink target
    /// resolution inside the vault and the fallback for filesystems without
    /// `RENAME_EXCHANGE`. It does not touch the state of any open document: the
    /// watcher reports the write as an external change (an agent write must never
    /// look like the editor's own echo). Writing bytes equal to the disk bytes
    /// succeeds with the same hash; the file is replaced by an identical one and no
    /// content change is to be expected.
    ///
    /// `Stale` is returned when the file differs from `expect`, exists although
    /// `expect` is `None`, or is missing although `expect` is `Some`; nothing is
    /// written then. On an error after the swap the displaced bytes are kept and
    /// reported through [`VaultError::WithDisplaced`].
    pub fn write_path(
        &self,
        path: &VaultPath,
        expect: Option<ContentHash>,
        bytes: &[u8],
    ) -> Result<WriteOutcome, VaultError> {
        let name = path.as_str();
        let abs = self.write_target(self.abs(path)?)?;
        if expect.is_none()
            && let Some(dir) = abs.parent()
        {
            self.fs.create_dir_all(dir).map_err(|e| io_err(name, e))?;
        }
        let cas = Cas {
            base: expect,
            is_missing: expect.is_some(),
            force: false,
        };
        match self.write_cas(&abs, name, bytes, cas) {
            Ok(Swap::Saved(displaced)) => Ok(WriteOutcome::Written {
                hash: ContentHash::of(bytes),
                displaced,
            }),
            Ok(Swap::Conflict(current, _, displaced)) => Ok(WriteOutcome::Stale {
                current: Some(current),
                displaced,
            }),
            Ok(Swap::Missing) => Ok(WriteOutcome::Stale {
                current: None,
                displaced: Vec::new(),
            }),
            Err(CasFail {
                err,
                kept: Some((displaced, _)),
            }) => Err(VaultError::WithDisplaced {
                displaced,
                source: Box::new(err),
            }),
            Err(CasFail { err, kept: None }) => Err(err),
        }
    }

    /// Steps 4-6 of the save algorithm. `tmp` holds our bytes; on `Saved` the
    /// temp file has been consumed (renamed) or is returned as `displaced`.
    /// `tmp_state` tells the caller what `tmp` holds when this returns an error.
    fn swap_in(
        &self,
        abs: &Path,
        tmp: &Path,
        name: &str,
        cas: Cas,
        ours: ContentHash,
        tmp_state: &Cell<Tmp>,
    ) -> Result<Swap, VaultError> {
        let io = |e| io_err(name, e);
        // A few attempts: the file may appear or vanish between our checks.
        for _ in 0..4 {
            if !self.fs.exists(abs) {
                if cas.is_missing && !cas.force {
                    return Ok(Swap::Missing);
                }
                match self.fs.rename(tmp, abs, true) {
                    Ok(()) => return Ok(Swap::Saved(None)),
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(io(e)),
                }
            }
            if cas.base.is_none() && !cas.force {
                // Create-only: the file exists, so there is nothing to swap.
                match self.fs.read(abs) {
                    Ok(cur) => {
                        return Ok(Swap::Conflict(
                            ContentHash::of(&cur),
                            disk_text(&cur),
                            Vec::new(),
                        ));
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(e) => return Err(io(e)),
                }
            }
            match self.fs.exchange(tmp, abs) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) if e.kind() == ErrorKind::Unsupported => {
                    // FALLBACK without RENAME_EXCHANGE: read-compare-rename. An external
                    // write between the read and the rename is overwritten undetected
                    // (documented race window; only on filesystems lacking the flag).
                    let cur = match self.fs.read(abs) {
                        Ok(c) => c,
                        Err(e) if e.kind() == ErrorKind::NotFound => continue,
                        Err(e) => return Err(io(e)),
                    };
                    let dh = ContentHash::of(&cur);
                    if cas.base != Some(dh) && !cas.force {
                        return Ok(Swap::Conflict(dh, disk_text(&cur), Vec::new()));
                    }
                    self.fs.rename(tmp, abs, false).map_err(io)?;
                    return Ok(Swap::Saved(None));
                }
                Err(e) => return Err(io(e)),
            }
            // abs now holds our bytes, tmp the displaced ones.
            tmp_state.set(Tmp::Displaced { note_is_ours: true });
            let dbytes = self.fs.read(tmp).map_err(io)?;
            let dh = ContentHash::of(&dbytes);
            if cas.base == Some(dh) || cas.force {
                let kept = self.keep_displaced(abs, tmp, ours);
                tmp_state.set(Tmp::Ours); // moved away: nothing left to keep
                return Ok(Swap::Saved(Some(kept)));
            }
            // An external change slipped in: undo the swap. If this fails, abs still
            // holds ours and tmp the external text.
            self.fs.exchange(tmp, abs).map_err(io)?;
            tmp_state.set(Tmp::Unknown);
            let back = self.fs.read(tmp).map_err(io)?;
            let mut earlier = Vec::new();
            if ContentHash::of(&back) == ours {
                tmp_state.set(Tmp::Ours);
            } else {
                // Someone wrote again in between: tmp holds the newest external text,
                // abs the first one (`dbytes`). Never leave abs with ours. The first
                // text is saved as a displaced file before the newer one replaces it.
                tmp_state.set(Tmp::Displaced {
                    note_is_ours: false,
                });
                let copy = self.fs.write_temp(abs, &dbytes).map_err(io)?;
                earlier.push(self.keep_displaced(abs, &copy, ContentHash::of(&dbytes)));
                // Put the newest text back with an exchange: a plain rename would
                // overwrite a write that landed on abs since the undo.
                self.fs.exchange(tmp, abs).map_err(io)?;
                tmp_state.set(Tmp::Unknown);
                let seen = self.fs.read(tmp).map_err(io)?;
                if seen == dbytes {
                    // Nothing new: the copy above already keeps these bytes.
                    tmp_state.set(Tmp::Ours);
                } else {
                    tmp_state.set(Tmp::Displaced {
                        note_is_ours: false,
                    });
                    let kept = self.keep_displaced(abs, tmp, ContentHash::of(&seen));
                    tmp_state.set(Tmp::Ours);
                    earlier.push(kept);
                }
            }
            let cur = self.fs.read(abs).map_err(io)?;
            return Ok(Swap::Conflict(
                ContentHash::of(&cur),
                disk_text(&cur),
                earlier,
            ));
        }
        Err(io(std::io::Error::other("file kept changing during save")))
    }

    /// Moves the displaced bytes in `tmp` to a unique sibling file; if that fails the
    /// temp file itself is returned (it still holds the bytes).
    fn keep_displaced(&self, abs: &Path, tmp: &Path, ours: ContentHash) -> PathBuf {
        let file = abs
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let dir = abs.parent().unwrap_or(Path::new("."));
        let hex = &ours.to_hex()[..12];
        for n in 0..100 {
            let suffix = if n == 0 {
                String::new()
            } else {
                format!("-{n}")
            };
            let target = dir.join(format!("{DISPLACED_PREFIX}{file}-{hex}{suffix}"));
            match self.fs.rename(tmp, &target, true) {
                Ok(()) => return target,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(_) => break,
            }
        }
        tmp.to_path_buf()
    }

    /// Forgets the document `id` only.
    pub fn close(&mut self, id: DocId) {
        self.docs.remove(&id);
    }

    /// A snapshot of the open document `id`.
    pub fn doc(&self, id: DocId) -> Option<DocSnapshot> {
        self.docs.get(&id).map(|d| DocSnapshot {
            path: d.path.clone(),
            target: d.target.clone(),
            state: d.state,
            generation: d.generation,
            meta: d.meta,
        })
    }

    /// Records what the watcher saw at the path of `id`: `Some(h)` means the file
    /// has hash `h`, `None` means it is gone (the last known hash is kept).
    pub fn observe(&mut self, id: DocId, now: Option<ContentHash>) {
        let Some(d) = self.docs.get_mut(&id) else {
            return;
        };
        d.generation += 1;
        d.state = match (now, d.state) {
            (Some(h), DiskState::Markers { .. }) => DiskState::Markers { base_hash: h },
            (Some(h), _) => DiskState::Present { disk: h },
            (None, DiskState::Present { disk }) => DiskState::Missing { last: disk },
            (None, DiskState::Markers { base_hash }) => DiskState::Missing { last: base_hash },
            (None, missing @ DiskState::Missing { .. }) => missing,
        };
    }

    /// Marks the document `id` as holding git conflict markers (or not). The
    /// recorded disk hash stays the base of the next save.
    pub fn set_markers(&mut self, id: DocId, markers: bool) {
        let Some(d) = self.docs.get_mut(&id) else {
            return;
        };
        d.state = match (markers, d.state) {
            (true, DiskState::Present { disk }) => DiskState::Markers { base_hash: disk },
            (false, DiskState::Markers { base_hash }) => DiskState::Present { disk: base_hash },
            (_, s) => s,
        };
    }

    /// Paths of all open documents (may contain duplicates).
    pub fn open_paths(&self) -> Vec<VaultPath> {
        self.docs.values().map(|d| d.path.clone()).collect()
    }

    /// All open documents at `p` (several tabs may show the same note).
    pub fn docs_at(&self, p: &VaultPath) -> Vec<DocId> {
        self.docs
            .iter()
            .filter(|(_, d)| d.path == *p)
            .map(|(id, _)| *id)
            .collect()
    }

    /// All open documents that live at `p`: their path is `p`, or `p` is the real
    /// file behind a symlinked note. A watcher event on `p` concerns all of them.
    pub fn docs_touching(&self, p: &VaultPath) -> Vec<DocId> {
        self.docs
            .iter()
            .filter(|(_, d)| d.path == *p || d.target.as_ref() == Some(p))
            .map(|(id, _)| *id)
            .collect()
    }

    /// Points `id` at a new path after the note was renamed or moved.
    pub fn retarget(&mut self, id: DocId, new: VaultPath) {
        let target = self
            .abs(&new)
            .ok()
            .and_then(|abs| self.target_for(&new, &abs));
        if let Some(d) = self.docs.get_mut(&id) {
            d.path = new;
            d.target = target;
            d.generation += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::{Fault, Hook, MemFs, RealFs};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Saves with the last known disk hash as base.
    fn sv<F: Fs>(
        v: &mut Vault<F>,
        id: DocId,
        version: u64,
        text: &str,
    ) -> Result<SaveOutcome, VaultError> {
        let base = v
            .doc(id)
            .map(|d| d.disk())
            .unwrap_or_else(|| ContentHash::of(b""));
        v.save(
            id,
            SaveRequest {
                version,
                base,
                text,
                force: false,
            },
        )
    }

    fn rq(version: u64, base: ContentHash, text: &str, force: bool) -> SaveRequest<'_> {
        SaveRequest {
            version,
            base,
            text,
            force,
        }
    }

    const A: &str = "/a.md";

    fn mem_vault(content: &[u8]) -> (Vault<MemFs>, Opened) {
        let fs = MemFs::new();
        fs.write(Path::new(A), content);
        let mut v = Vault::new(PathBuf::from("/"), fs).without_symlink_check();
        let o = v.open(&VaultPath::from_rel("a.md").unwrap()).unwrap();
        (v, o)
    }

    /// Hook that runs `f` once, at the first call of `at`.
    fn once(at: Hook, f: impl Fn(&MemFs) + Send + 'static) -> Option<crate::fs::HookFn> {
        let done = Arc::new(AtomicBool::new(false));
        Some(Box::new(move |h, fs| {
            if h == at && !done.swap(true, Ordering::SeqCst) {
                f(fs);
            }
        }))
    }

    fn only_a(v: &Vault<MemFs>) {
        let names: Vec<_> = v.fs().files().into_keys().collect();
        assert_eq!(names, vec![PathBuf::from(A)]);
    }

    #[test]
    fn failed_write_changes_nothing_and_retry_works() {
        let fs = MemFs::new();
        fs.write_atomic(Path::new("/a.md"), b"old\n").unwrap();
        let mut v = Vault::new(PathBuf::from("/"), fs).without_symlink_check();
        let p = VaultPath::from_rel("a.md").unwrap();
        let o = v.open(&p).unwrap();
        let before = v.doc(o.id).map(|d| d.state);
        v.fs().inject(Some(Fault::FailWrite));
        assert!(matches!(
            sv(&mut v, o.id, 1, "new\n"),
            Err(VaultError::Io { .. })
        ));
        assert_eq!(v.doc(o.id).map(|d| d.state), before);
        assert_eq!(v.fs().read(Path::new("/a.md")).unwrap(), b"old\n");
        v.fs().inject(None);
        assert!(matches!(
            sv(&mut v, o.id, 1, "new\n"),
            Ok(SaveOutcome::Saved { version: 1, .. })
        ));
        assert_eq!(v.fs().read(Path::new("/a.md")).unwrap(), b"new\n");
    }

    #[test]
    fn observe_and_disk() {
        let fs = MemFs::new();
        fs.write(Path::new("/a.md"), b"old\n");
        let mut v = Vault::new(PathBuf::from("/"), fs).without_symlink_check();
        let o = v.open(&VaultPath::from_rel("a.md").unwrap()).unwrap();
        let h0 = ContentHash::of(b"old\n");
        assert_eq!(
            v.doc(o.id).map(|d| d.state),
            Some(DiskState::Present { disk: h0 })
        );
        assert_eq!(v.doc(o.id).map(|d| d.disk()), Some(h0));
        v.observe(o.id, None);
        assert_eq!(
            v.doc(o.id).map(|d| d.state),
            Some(DiskState::Missing { last: h0 })
        );
        assert_eq!(v.doc(o.id).map(|d| d.disk()), Some(h0));
        v.observe(o.id, None);
        assert_eq!(
            v.doc(o.id).map(|d| d.state),
            Some(DiskState::Missing { last: h0 })
        );
        let h1 = ContentHash::of(b"new\n");
        v.observe(o.id, Some(h1));
        assert_eq!(
            v.doc(o.id).map(|d| d.state),
            Some(DiskState::Present { disk: h1 })
        );
        v.observe(o.id, None);
        assert_eq!(v.doc(o.id).map(|d| d.disk()), Some(h1));
        v.observe(DocId(u32::MAX), None);
        assert_eq!(v.doc(DocId(u32::MAX)), None);
    }

    #[test]
    fn ids_are_unique_across_vaults_and_foreign_id_is_not_found() {
        let d1 = tempfile::tempdir().unwrap();
        let d2 = tempfile::tempdir().unwrap();
        std::fs::write(d1.path().join("a.md"), "a\n").unwrap();
        std::fs::write(d2.path().join("b.md"), "b\n").unwrap();
        let mut v1 = Vault::new(d1.path().canonicalize().unwrap(), crate::fs::RealFs);
        let mut v2 = Vault::new(d2.path().canonicalize().unwrap(), crate::fs::RealFs);
        let a = v1.open(&VaultPath::from_rel("a.md").unwrap()).unwrap();
        let b = v2.open(&VaultPath::from_rel("b.md").unwrap()).unwrap();
        assert_ne!(a.id, b.id);
        assert!(matches!(
            sv(&mut v2, a.id, 1, "evil\n"),
            Err(VaultError::NotFound(_))
        ));
        assert_eq!(std::fs::read(d2.path().join("b.md")).unwrap(), b"b\n");
        assert_eq!(std::fs::read(d1.path().join("a.md")).unwrap(), b"a\n");
    }

    #[test]
    fn same_path_twice_gives_two_independent_docs() {
        let fs = MemFs::new();
        fs.write_atomic(Path::new("/a.md"), b"old\n").unwrap();
        let mut v = Vault::new(PathBuf::from("/"), fs).without_symlink_check();
        let p = VaultPath::from_rel("a.md").unwrap();
        let first = v.open(&p).unwrap();
        let second = v.open(&p).unwrap();
        assert_ne!(first.id, second.id);
        v.close(first.id);
        assert!(matches!(
            sv(&mut v, first.id, 1, "x\n"),
            Err(VaultError::NotFound(_))
        ));
        assert!(matches!(
            sv(&mut v, second.id, 1, "new\n"),
            Ok(SaveOutcome::Saved { version: 1, .. })
        ));
    }

    #[test]
    fn failed_exchange_keeps_note_and_leaves_no_temp() {
        let (mut v, o) = mem_vault(b"old\n");
        v.fs().inject(Some(Fault::FailBeforeRename));
        let e = v.save(o.id, rq(1, o.hash, "new\n", false)).unwrap_err();
        assert!(matches!(e, VaultError::Io { .. }));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"old\n");
        only_a(&v);
        assert_eq!(v.doc(o.id).map(|d| d.disk()), Some(o.hash));
    }

    #[test]
    fn plain_save_leaves_displaced_with_old_bytes() {
        let (mut v, o) = mem_vault(b"old\n");
        let r = v.save(o.id, rq(1, o.hash, "new\n", false)).unwrap();
        let SaveOutcome::Saved {
            hash,
            displaced: Some(d),
            ..
        } = r
        else {
            panic!("{r:?}")
        };
        assert_eq!(hash, ContentHash::of(b"new\n"));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"new\n");
        assert_eq!(v.fs().read(&d).unwrap(), b"old\n");
        assert!(
            d.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(DISPLACED_PREFIX)
        );
        assert_eq!(v.doc(o.id).map(|d| d.disk()), Some(hash));
        // Saving the same text again must not overwrite the first displaced file.
        let r = v.save(o.id, rq(2, hash, "new\n", false)).unwrap();
        let SaveOutcome::Saved {
            displaced: Some(d2),
            ..
        } = r
        else {
            panic!()
        };
        assert_ne!(d, d2);
        assert_eq!(v.fs().read(&d).unwrap(), b"old\n");
    }

    fn vp(s: &str) -> VaultPath {
        VaultPath::from_rel(s).unwrap()
    }

    #[test]
    fn write_path_cas_writes_and_leaves_displaced() {
        let (v, o) = mem_vault(b"old\n");
        let r = v.write_path(&vp("a.md"), Some(o.hash), b"new\n").unwrap();
        let WriteOutcome::Written {
            hash,
            displaced: Some(d),
        } = r
        else {
            panic!("{r:?}")
        };
        assert_eq!(hash, ContentHash::of(b"new\n"));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"new\n");
        assert_eq!(v.fs().read(&d).unwrap(), b"old\n");
    }

    #[test]
    fn write_path_stale_is_refused_with_current_hash() {
        let (v, o) = mem_vault(b"old\n");
        v.fs().write(Path::new(A), b"external\n");
        let r = v.write_path(&vp("a.md"), Some(o.hash), b"mine\n").unwrap();
        assert_eq!(
            r,
            WriteOutcome::Stale {
                current: Some(ContentHash::of(b"external\n")),
                displaced: Vec::new()
            }
        );
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"external\n");
        only_a(&v);
    }

    #[test]
    fn write_path_stale_when_changed_between_check_and_swap() {
        let (v, o) = mem_vault(b"old\n");
        v.fs().set_hook(once(Hook::BeforeExchange, |fs| {
            fs.write(Path::new(A), b"app save")
        }));
        let r = v.write_path(&vp("a.md"), Some(o.hash), b"agent\n").unwrap();
        assert_eq!(
            r,
            WriteOutcome::Stale {
                current: Some(ContentHash::of(b"app save")),
                displaced: Vec::new()
            }
        );
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"app save");
        only_a(&v);
    }

    #[test]
    fn write_path_missing_file_is_stale_unless_expect_none() {
        let fs = MemFs::new();
        let v = Vault::new(PathBuf::from("/"), fs).without_symlink_check();
        let h = ContentHash::of(b"x");
        let r = v.write_path(&vp("n.md"), Some(h), b"y").unwrap();
        assert_eq!(
            r,
            WriteOutcome::Stale {
                current: None,
                displaced: Vec::new()
            }
        );
        assert!(v.fs().files().is_empty());
        // Create, including the missing parent folder.
        let r = v.write_path(&vp("sub/n.md"), None, b"y").unwrap();
        assert_eq!(
            r,
            WriteOutcome::Written {
                hash: ContentHash::of(b"y"),
                displaced: None
            }
        );
        assert_eq!(v.fs().read(Path::new("/sub/n.md")).unwrap(), b"y");
        // Creating over an existing file is refused and keeps it.
        let r = v.write_path(&vp("sub/n.md"), None, b"z").unwrap();
        assert_eq!(
            r,
            WriteOutcome::Stale {
                current: Some(ContentHash::of(b"y")),
                displaced: Vec::new()
            }
        );
        assert_eq!(v.fs().read(Path::new("/sub/n.md")).unwrap(), b"y");
        assert_eq!(v.fs().files().len(), 1);
    }

    #[test]
    fn write_path_create_loses_race_against_new_file() {
        let fs = MemFs::new();
        let v = Vault::new(PathBuf::from("/"), fs).without_symlink_check();
        v.fs().set_hook(once(Hook::BeforeRename, |fs| {
            fs.write(Path::new("/n.md"), b"theirs")
        }));
        let r = v.write_path(&vp("n.md"), None, b"mine").unwrap();
        assert_eq!(
            r,
            WriteOutcome::Stale {
                current: Some(ContentHash::of(b"theirs")),
                displaced: Vec::new()
            }
        );
        assert_eq!(v.fs().read(Path::new("/n.md")).unwrap(), b"theirs");
        assert_eq!(v.fs().files().len(), 1);
    }

    #[test]
    fn write_path_without_exchange_checks_and_replaces() {
        let (v, o) = mem_vault(b"old\n");
        v.fs().set_exchange_supported(false);
        let r = v.write_path(&vp("a.md"), Some(o.hash), b"new\n").unwrap();
        assert!(matches!(r, WriteOutcome::Written { .. }));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"new\n");
        let r = v.write_path(&vp("a.md"), Some(o.hash), b"newer\n").unwrap();
        assert!(matches!(r, WriteOutcome::Stale { .. }));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"new\n");
    }

    #[test]
    fn write_path_equal_bytes_is_written_with_same_hash() {
        let (v, o) = mem_vault(b"same\n");
        let r = v.write_path(&vp("a.md"), Some(o.hash), b"same\n").unwrap();
        let WriteOutcome::Written { hash, .. } = r else {
            panic!("{r:?}")
        };
        assert_eq!(hash, o.hash);
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"same\n");
    }

    #[test]
    fn write_path_does_not_touch_open_doc_state() {
        let (mut v, o) = mem_vault(b"old\n");
        let before = v.doc(o.id).unwrap();
        v.write_path(&vp("a.md"), Some(o.hash), b"agent\n").unwrap();
        // The doc still believes in the old disk content: the watcher must report
        // the agent write as external.
        assert_eq!(v.doc(o.id).unwrap(), before);
        // An app save based on the old hash gets a conflict; both texts survive.
        let r = v.save(o.id, rq(1, o.hash, "mine\n", false)).unwrap();
        let SaveOutcome::Conflict {
            disk, disk_text, ..
        } = r
        else {
            panic!("{r:?}")
        };
        assert_eq!(disk, ContentHash::of(b"agent\n"));
        assert_eq!(disk_text.as_deref(), Some("agent\n"));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"agent\n");
        // Only the agent's displaced file is left next to the note.
        assert_eq!(v.fs().files().len(), 2);
    }

    #[test]
    fn write_path_resolves_symlink_target_inside_vault() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("real.md"), "old\n").unwrap();
        std::os::unix::fs::symlink("real.md", root.join("link.md")).unwrap();
        let v = Vault::new(root.clone(), crate::fs::RealFs);
        let h = ContentHash::of(b"old\n");
        let r = v.write_path(&vp("link.md"), Some(h), b"new\n").unwrap();
        assert!(matches!(r, WriteOutcome::Written { .. }));
        assert!(
            root.join("link.md")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(root.join("real.md")).unwrap(), b"new\n");
        let r = v.write_path(&vp("link.md"), Some(h), b"again\n").unwrap();
        assert!(matches!(r, WriteOutcome::Stale { .. }));
        // A link leaving the vault is refused.
        let out = tempfile::tempdir().unwrap();
        std::fs::write(out.path().join("o.md"), "o\n").unwrap();
        std::os::unix::fs::symlink(out.path().join("o.md"), root.join("bad.md")).unwrap();
        let e = v
            .write_path(&vp("bad.md"), Some(ContentHash::of(b"o\n")), b"x")
            .unwrap_err();
        assert!(matches!(e, VaultError::Path(PathError::Escapes)), "{e:?}");
        assert_eq!(std::fs::read(out.path().join("o.md")).unwrap(), b"o\n");
    }

    #[test]
    fn agent_write_before_exchange_conflicts() {
        let (mut v, o) = mem_vault(b"old\n");
        v.fs().set_hook(once(Hook::BeforeExchange, |fs| {
            fs.write(Path::new(A), b"agent")
        }));
        let r = v.save(o.id, rq(1, o.hash, "mine\n", false)).unwrap();
        let SaveOutcome::Conflict {
            disk, disk_text, ..
        } = r
        else {
            panic!("{r:?}")
        };
        assert_eq!(disk, ContentHash::of(b"agent"));
        assert_eq!(disk_text.as_deref(), Some("agent"));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"agent");
        only_a(&v);
        // Disk knowledge is unchanged: a retry with the old base still conflicts.
        assert_eq!(v.doc(o.id).map(|d| d.disk()), Some(o.hash));
        let r = v.save(o.id, rq(2, o.hash, "mine\n", false)).unwrap();
        assert!(matches!(r, SaveOutcome::Conflict { .. }));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"agent");
        only_a(&v);
    }

    #[test]
    fn agent_write_during_swap_back_is_kept() {
        let (mut v, o) = mem_vault(b"old\n");
        // After the first exchange another write lands on the note (our inode).
        let n = Arc::new(AtomicBool::new(false));
        let n2 = n.clone();
        let first = once(Hook::BeforeExchange, |fs| fs.write(Path::new(A), b"agent1"));
        let mut first = first.unwrap();
        v.fs().set_hook(Some(Box::new(move |h, fs| {
            first(h, fs);
            if h == Hook::AfterExchange && !n2.swap(true, Ordering::SeqCst) {
                fs.write(Path::new(A), b"agent2");
            }
        })));
        let r = v.save(o.id, rq(1, o.hash, "mine\n", false)).unwrap();
        let SaveOutcome::Conflict {
            disk, displaced, ..
        } = r
        else {
            panic!("{r:?}")
        };
        let [d] = displaced.as_slice() else {
            panic!("{displaced:?}")
        };
        let d = d.clone();
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"agent2");
        assert_eq!(disk, ContentHash::of(b"agent2"));
        // The earlier external text is kept for a displaced job, not overwritten.
        assert_eq!(v.fs().read(&d).unwrap(), b"agent1");
        assert!(
            d.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(DISPLACED_PREFIX)
        );
        assert_eq!(v.fs().files().len(), 2);
    }

    #[test]
    fn error_after_swap_keeps_external_text_and_records_ours() {
        let (mut v, o) = mem_vault(b"old\n");
        // An agent write slips in before the swap; then reading the temp file fails.
        v.fs().set_hook(once(Hook::BeforeExchange, |fs| {
            fs.write(Path::new(A), b"agent");
            fs.inject(Some(Fault::FailTempRead));
        }));
        let g0 = v.doc(o.id).map(|d| d.generation).unwrap();
        let e = v.save(o.id, rq(1, o.hash, "mine\n", false)).unwrap_err();
        let d = e
            .displaced()
            .expect("displaced file returned")
            .to_path_buf();
        assert!(matches!(e.inner(), VaultError::Io { .. }), "{e:?}");
        v.fs().inject(None);
        assert_eq!(v.fs().read(&d).unwrap(), b"agent");
        assert!(
            d.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(DISPLACED_PREFIX)
        );
        // The note holds our bytes and the core knows it.
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"mine\n");
        assert_eq!(
            v.doc(o.id).map(|d| d.disk()),
            Some(ContentHash::of(b"mine\n"))
        );
        assert!(v.doc(o.id).map(|d| d.generation).unwrap() > g0);
        assert_eq!(v.fs().files().len(), 2, "no stray temp file");
    }

    #[test]
    fn forced_save_keeps_agent_text_displaced() {
        let (mut v, o) = mem_vault(b"old\n");
        v.fs().set_hook(once(Hook::BeforeExchange, |fs| {
            fs.write(Path::new(A), b"agent")
        }));
        let r = v.save(o.id, rq(1, o.hash, "mine\n", true)).unwrap();
        let SaveOutcome::Saved {
            hash,
            displaced: Some(d),
            ..
        } = r
        else {
            panic!("{r:?}")
        };
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"mine\n");
        assert_eq!(v.fs().read(&d).unwrap(), b"agent");
        assert_eq!(v.doc(o.id).map(|d| d.disk()), Some(hash));
    }

    #[test]
    fn fallback_without_exchange() {
        let (mut v, o) = mem_vault(b"old\n");
        v.fs().set_exchange_supported(false);
        v.fs().write(Path::new(A), b"agent");
        let r = v.save(o.id, rq(1, o.hash, "mine\n", false)).unwrap();
        assert!(matches!(r, SaveOutcome::Conflict { .. }));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"agent");
        only_a(&v);
        v.fs().write(Path::new(A), b"old\n");
        let r = v.save(o.id, rq(1, o.hash, "mine\n", false)).unwrap();
        assert!(matches!(
            r,
            SaveOutcome::Saved {
                displaced: None,
                ..
            }
        ));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"mine\n");
        only_a(&v);
        // Force overrides the fallback conflict.
        v.fs().write(Path::new(A), b"agent");
        let r = v.save(o.id, rq(2, o.hash, "mine2\n", true)).unwrap();
        assert!(matches!(r, SaveOutcome::Saved { .. }));
        only_a(&v);
    }

    #[test]
    fn missing_state_refuses_without_force() {
        let (mut v, o) = mem_vault(b"old\n");
        v.fs().remove(Path::new(A)).unwrap();
        v.observe(o.id, None);
        let r = v.save(o.id, rq(1, o.hash, "mine\n", false)).unwrap();
        assert_eq!(r, SaveOutcome::Missing);
        assert!(v.fs().files().is_empty());
        let r = v.save(o.id, rq(1, o.hash, "mine\n", true)).unwrap();
        assert!(matches!(
            r,
            SaveOutcome::Saved {
                displaced: None,
                ..
            }
        ));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"mine\n");
        only_a(&v);
    }

    #[test]
    fn deleted_but_not_noticed_is_recreated() {
        let (mut v, o) = mem_vault(b"old\n");
        v.fs().remove(Path::new(A)).unwrap();
        let r = v.save(o.id, rq(1, o.hash, "mine\n", false)).unwrap();
        assert!(matches!(
            r,
            SaveOutcome::Saved {
                displaced: None,
                ..
            }
        ));
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"mine\n");
        only_a(&v);
    }

    #[test]
    fn agent_creates_file_during_noreplace_conflicts() {
        let (mut v, o) = mem_vault(b"old\n");
        v.fs().remove(Path::new(A)).unwrap();
        v.fs().set_hook(once(Hook::BeforeRename, |fs| {
            fs.write(Path::new(A), b"agent")
        }));
        let r = v.save(o.id, rq(1, o.hash, "mine\n", false)).unwrap();
        assert!(matches!(r, SaveOutcome::Conflict { .. }), "{r:?}");
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"agent");
        only_a(&v);
    }

    #[test]
    fn bom_is_preserved_and_non_utf8_disk_text_is_none() {
        let (mut v, o) = mem_vault(b"\xEF\xBB\xBFold\n");
        assert!(o.meta.bom);
        sv(&mut v, o.id, 1, "new\n").unwrap();
        assert_eq!(v.fs().read(Path::new(A)).unwrap(), b"\xEF\xBB\xBFnew\n");
        v.fs().write(Path::new(A), &[0xff, 0xfe]);
        let r = sv(&mut v, o.id, 2, "x\n").unwrap();
        assert!(matches!(
            r,
            SaveOutcome::Conflict {
                disk_text: None,
                ..
            }
        ));
    }

    #[test]
    fn symlink_inside_is_written_through_and_outside_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::write(root.join("real.md"), "old\n").unwrap();
        std::os::unix::fs::symlink("real.md", root.join("link.md")).unwrap();
        std::fs::write(out.path().join("o.md"), "outside\n").unwrap();
        let mut v = Vault::new(root.clone(), RealFs);
        let o = v.open(&VaultPath::from_rel("link.md").unwrap()).unwrap();
        let r = sv(&mut v, o.id, 1, "new\n").unwrap();
        assert!(matches!(r, SaveOutcome::Saved { .. }));
        assert!(
            root.join("link.md")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(root.join("real.md")).unwrap(), b"new\n");
        // Retarget the link outside the vault: saving must fail and write nothing.
        std::fs::remove_file(root.join("link.md")).unwrap();
        std::os::unix::fs::symlink(out.path().join("o.md"), root.join("link.md")).unwrap();
        let e = sv(&mut v, o.id, 2, "evil\n").unwrap_err();
        assert!(matches!(e, VaultError::Path(_)), "{e:?}");
        assert_eq!(
            std::fs::read(out.path().join("o.md")).unwrap(),
            b"outside\n"
        );
        assert!(matches!(
            v.open(&VaultPath::from_rel("link.md").unwrap()),
            Err(VaultError::Path(_))
        ));
    }

    #[test]
    fn real_fs_plain_save_and_conflict() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::write(root.join("a.md"), "old\n").unwrap();
        let mut v = Vault::new(root.clone(), RealFs);
        let o = v.open(&VaultPath::from_rel("a.md").unwrap()).unwrap();
        let r = v.save(o.id, rq(1, o.hash, "new\n", false)).unwrap();
        let SaveOutcome::Saved {
            displaced: Some(disp),
            hash,
            ..
        } = r
        else {
            panic!()
        };
        assert_eq!(std::fs::read(&disp).unwrap(), b"old\n");
        assert_eq!(std::fs::read(root.join("a.md")).unwrap(), b"new\n");
        std::fs::write(root.join("a.md"), "agent\n").unwrap();
        let r = v.save(o.id, rq(2, hash, "mine\n", false)).unwrap();
        assert!(matches!(r, SaveOutcome::Conflict { .. }));
        assert_eq!(std::fs::read(root.join("a.md")).unwrap(), b"agent\n");
        let n = std::fs::read_dir(&root).unwrap().count();
        assert_eq!(n, 2, "a.md + displaced only");
    }

    #[test]
    fn generation_bumps_on_save_observe_retarget() {
        let (mut v, o) = mem_vault(b"x");
        let g0 = v.doc(o.id).map(|d| d.generation).unwrap();
        sv(&mut v, o.id, 1, "y").unwrap();
        let g1 = v.doc(o.id).map(|d| d.generation).unwrap();
        assert!(g1 > g0);
        v.observe(o.id, Some(ContentHash::of(b"z")));
        let g2 = v.doc(o.id).map(|d| d.generation).unwrap();
        assert!(g2 > g1);
        v.retarget(o.id, VaultPath::from_rel("b.md").unwrap());
        assert!(v.doc(o.id).map(|d| d.generation).unwrap() > g2);
        assert!(v.doc(DocId(u32::MAX)).is_none());
    }

    #[test]
    fn symlinked_note_is_found_by_its_target() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("real")).unwrap();
        std::fs::write(root.join("real/x.md"), "x\n").unwrap();
        std::os::unix::fs::symlink("real/x.md", root.join("link.md")).unwrap();
        let mut v = Vault::new(root.clone(), RealFs);
        let link = VaultPath::from_rel("link.md").unwrap();
        let real = VaultPath::from_rel("real/x.md").unwrap();
        let a = v.open(&link).unwrap();
        let b = v.open(&real).unwrap();
        assert_eq!(v.doc(a.id).and_then(|d| d.target), Some(real.clone()));
        assert_eq!(v.doc(b.id).and_then(|d| d.target), None);
        assert_eq!(v.docs_touching(&real), vec![a.id, b.id]);
        assert_eq!(v.docs_touching(&link), vec![a.id]);
        assert_eq!(v.docs_at(&real), vec![b.id], "docs_at is by path only");
        v.retarget(a.id, VaultPath::from_rel("other.md").unwrap());
        assert_eq!(v.doc(a.id).and_then(|d| d.target), None);
    }

    #[test]
    fn generation_bumps_on_conflict() {
        let (mut v, o) = mem_vault(b"x");
        v.fs().write(Path::new(A), b"ext");
        let g0 = v.doc(o.id).map(|d| d.generation).unwrap();
        let r = v.save(o.id, rq(1, o.hash, "mine", false)).unwrap();
        assert!(matches!(r, SaveOutcome::Conflict { .. }));
        assert!(v.doc(o.id).map(|d| d.generation).unwrap() > g0);
    }

    #[test]
    fn retarget_and_lookup() {
        let (mut v, o) = mem_vault(b"x");
        let p = VaultPath::from_rel("a.md").unwrap();
        let o2 = v.open(&p).unwrap();
        let mut at = v.docs_at(&p);
        at.sort();
        assert_eq!(at.len(), 2);
        assert_eq!(v.doc(o.id).map(|d| d.path), Some(p.clone()));
        let q = VaultPath::from_rel("sub/b.md").unwrap();
        v.retarget(o.id, q.clone());
        assert_eq!(v.doc(o.id).map(|d| d.path), Some(q.clone()));
        assert_eq!(v.docs_at(&q), vec![o.id]);
        assert_eq!(v.docs_at(&p), vec![o2.id]);
        v.close(o2.id);
        assert!(v.docs_at(&p).is_empty());
        assert_eq!(v.doc(o2.id).map(|d| d.path), None);
    }
}
