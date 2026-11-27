//! Open documents and safe saving.

use crate::doc::{DiskState, Doc};
use crate::error::VaultError;
use crate::fs::Fs;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use yantt_core_types::{ContentHash, DocId, DocMeta, VaultPath, detect};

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

/// Result of a save.
#[derive(Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Written.
    Saved {
        /// Saved version.
        version: u64,
        /// Hash of the written bytes.
        hash: ContentHash,
    },
    /// Disk content differs from the base; nothing was written.
    Conflict {
        /// Hash of the current disk content.
        disk: ContentHash,
    },
}

/// The notes folder and its open documents.
pub struct Vault<F: Fs> {
    root: PathBuf,
    fs: F,
    docs: BTreeMap<DocId, Doc>,
    next_id: u32,
    check_symlinks: bool,
}

fn io_err(path: &str, source: std::io::Error) -> VaultError {
    VaultError::Io {
        path: path.to_owned(),
        source,
    }
}

impl<F: Fs> Vault<F> {
    /// Creates a vault rooted at `root`; paths are checked for symlink escapes.
    pub fn new(root: PathBuf, fs: F) -> Self {
        Self {
            root,
            fs,
            docs: BTreeMap::new(),
            next_id: 1,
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

    /// Opens a note; the same path opened twice returns the existing [`DocId`]
    /// with fresh text. Non-UTF-8 files are rejected with `NotUtf8`.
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
        let existing = self
            .docs
            .iter()
            .find(|(_, d)| &d.path == p)
            .map(|(id, _)| *id);
        let id = existing.unwrap_or_else(|| {
            let id = DocId(self.next_id);
            self.next_id += 1;
            id
        });
        let last_version = existing
            .and_then(|id| self.docs.get(&id))
            .map_or(0, |d| d.last_version);
        self.docs.insert(
            id,
            Doc {
                path: p.clone(),
                meta,
                state: DiskState::Synced { base: hash },
                last_version,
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

    /// Saves editor text. `version` must be greater than the last saved version,
    /// else `StaleVersion` (nothing written). The text is written as is (plus the
    /// BOM if the file had one); the editor already uses the file's EOL style.
    ///
    /// If the disk content differs from the base, the state becomes `Conflict`,
    /// nothing is written and `Ok(Conflict)` is returned; further saves also
    /// return `Conflict` until resolved (resolution is M1). If the file was
    /// deleted externally it is written back (recreated).
    ///
    /// The window between the hash check and the rename is not covered in M0
    /// (M1 adds watcher verification).
    pub fn save(&mut self, id: DocId, version: u64, text: &str) -> Result<SaveOutcome, VaultError> {
        let doc = self
            .docs
            .get(&id)
            .ok_or_else(|| VaultError::NotFound(format!("doc {}", id.0)))?;
        let name = doc.path.as_str().to_owned();
        if version <= doc.last_version {
            return Err(VaultError::StaleVersion(name, version, doc.last_version));
        }
        if let DiskState::Conflict { disk, .. } = doc.state {
            return Ok(SaveOutcome::Conflict { disk });
        }
        let DiskState::Synced { base } = doc.state else {
            unreachable!("DiskState has only Synced and Conflict");
        };
        let bom = doc.meta.bom;
        let abs = self.abs(&doc.path)?;
        match self.fs.read(&abs) {
            Ok(cur) => {
                let disk = ContentHash::of(&cur);
                if disk != base {
                    if let Some(d) = self.docs.get_mut(&id) {
                        d.state = DiskState::Conflict { base, disk };
                    }
                    return Ok(SaveOutcome::Conflict { disk });
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(io_err(&name, e)),
        }
        let mut bytes = Vec::with_capacity(text.len() + 3);
        if bom {
            bytes.extend_from_slice(&BOM);
        }
        bytes.extend_from_slice(text.as_bytes());
        self.fs
            .write_atomic(&abs, &bytes)
            .map_err(|e| io_err(&name, e))?;
        let hash = ContentHash::of(&bytes);
        if let Some(d) = self.docs.get_mut(&id) {
            d.state = DiskState::Synced { base: hash };
            d.last_version = version;
            d.meta.final_newline = detect(&bytes).final_newline;
        }
        Ok(SaveOutcome::Saved { version, hash })
    }

    /// Forgets a document.
    pub fn close(&mut self, id: DocId) {
        self.docs.remove(&id);
    }

    /// Disk state of an open document.
    pub fn state(&self, id: DocId) -> Option<&DiskState> {
        self.docs.get(&id).map(|d| &d.state)
    }

    /// Metadata of an open document.
    pub fn meta(&self, id: DocId) -> Option<DocMeta> {
        self.docs.get(&id).map(|d| d.meta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::{Fault, MemFs};

    #[test]
    fn failed_write_changes_nothing_and_retry_works() {
        let fs = MemFs::new();
        fs.write_atomic(Path::new("/a.md"), b"old\n").unwrap();
        let mut v = Vault::new(PathBuf::from("/"), fs).without_symlink_check();
        let p = VaultPath::from_rel("a.md").unwrap();
        let o = v.open(&p).unwrap();
        let before = v.state(o.id).cloned();
        v.fs().inject(Some(Fault::FailWrite));
        assert!(matches!(
            v.save(o.id, 1, "new\n"),
            Err(VaultError::Io { .. })
        ));
        assert_eq!(v.state(o.id).cloned(), before);
        assert_eq!(v.fs().read(Path::new("/a.md")).unwrap(), b"old\n");
        v.fs().inject(None);
        assert!(matches!(
            v.save(o.id, 1, "new\n"),
            Ok(SaveOutcome::Saved { version: 1, .. })
        ));
        assert_eq!(v.fs().read(Path::new("/a.md")).unwrap(), b"new\n");
    }
}
