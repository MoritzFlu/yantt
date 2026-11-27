//! Loading a note for an operation: raw bytes, hash, text and extracted facts.

use crate::OpsCtx;
use crate::error::OpsError;
use std::io::ErrorKind;
use yantt_core_types::{ContentHash, DocMeta, VaultPath, detect};
use yantt_index::extract::{Extractors, NoteFacts};
use yantt_index::note::ParsedNote;
use yantt_vault::fs::Fs;

const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// A note as it is on disk right now.
pub(crate) struct Loaded {
    /// Hash of the whole file (BOM included): the CAS token.
    pub hash: ContentHash,
    pub meta: DocMeta,
    pub note: ParsedNote,
    pub facts: NoteFacts,
}

impl Loaded {
    /// Parses `text` (without BOM) at `path`, with the BOM and EOL of `meta`.
    pub fn from_text(path: &VaultPath, text: &str, meta: DocMeta, hash: ContentHash) -> Self {
        let note = ParsedNote::new(path.clone(), text);
        let facts = Extractors::default().run(&note);
        Self {
            hash,
            meta,
            note,
            facts,
        }
    }

    pub fn text(&self) -> &str {
        &self.note.text
    }

    /// The line separator to use for inserted text.
    pub fn eol(&self) -> &'static str {
        self.meta.eol.separator()
    }

    /// Bytes to write for `text`: the BOM of the file is kept.
    pub fn bytes_for(&self, text: &str) -> Vec<u8> {
        encode(self.meta.bom, text)
    }

    /// Byte offset where 1-based line `n` starts (`text.len()` past the last line).
    pub fn line_start(&self, n: u32) -> usize {
        self.note
            .line_starts
            .get(n as usize - 1)
            .copied()
            .filter(|_| n <= self.note.line_count())
            .unwrap_or(self.note.text.len())
    }

    pub fn line_count(&self) -> u32 {
        self.note.line_count()
    }
}

pub(crate) fn encode(bom: bool, text: &str) -> Vec<u8> {
    let mut b = Vec::with_capacity(text.len() + 3);
    if bom {
        b.extend_from_slice(&BOM);
    }
    b.extend_from_slice(text.as_bytes());
    b
}

/// Rewrites every line ending of `s` (LF, CRLF, CR) to `eol`.
pub(crate) fn normalize_eol(s: &str, eol: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                out.push_str(eol);
            }
            '\n' => out.push_str(eol),
            c => out.push(c),
        }
    }
    out
}

impl<F: Fs> OpsCtx<'_, F> {
    /// Reads the raw bytes of a note.
    pub(crate) fn read_bytes(&self, path: &VaultPath) -> Result<Vec<u8>, OpsError> {
        let fs = self.vault.fs();
        let abs = fs.guard(self.vault.root(), path)?;
        fs.read(&abs).map_err(|e| match e.kind() {
            ErrorKind::NotFound => OpsError::not_found(path.as_str()),
            _ => OpsError::Io {
                msg: format!("{path}: {e}", path = path.as_str()),
            },
        })
    }

    /// Reads and parses a note.
    pub(crate) fn load(&self, path: &VaultPath) -> Result<Loaded, OpsError> {
        let bytes = self.read_bytes(path)?;
        Self::parse_bytes(path, &bytes)
    }

    pub(crate) fn parse_bytes(path: &VaultPath, bytes: &[u8]) -> Result<Loaded, OpsError> {
        let meta = detect(bytes);
        let body = if meta.bom { &bytes[3..] } else { bytes };
        let text = std::str::from_utf8(body)
            .map_err(|_| OpsError::invalid(format!("{}: not valid UTF-8", path.as_str())))?;
        Ok(Loaded::from_text(path, text, meta, ContentHash::of(bytes)))
    }
}
