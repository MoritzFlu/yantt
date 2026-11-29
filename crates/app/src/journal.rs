//! Journal: unsaved editor text kept on disk so that it survives a crash.
//!
//! Files live in `<state dir>/journal/<key>.json`; the key identifies the vault
//! root and the note path, so notes of different vaults never collide.
//!
//! The functions here do not lock; the caller serialises all journal and seen
//! I/O (see `AppState::journal_io`), which makes each compare-and-write or
//! compare-and-delete below atomic.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use yantt_core_types::{ChangeOrigin, ContentHash, VaultPath};
use yantt_vault::fs::{Fs, RealFs};

const VERSION: u32 = 1;

/// Directory of journal files, next to the state file.
pub fn journal_dir(state_file: &Path) -> PathBuf {
    state_file
        .parent()
        .unwrap_or(Path::new("."))
        .join("journal")
}

/// Directory of seen snapshots, next to the state file.
pub fn seen_dir(state_file: &Path) -> PathBuf {
    state_file.parent().unwrap_or(Path::new(".")).join("seen")
}

/// Seen snapshots older than this are pruned.
pub const SEEN_MAX_AGE_SECS: u64 = 30 * 24 * 3600;

/// Current time in Unix seconds.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Current time in Unix nanoseconds (saturating).
pub fn now_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

/// Stable key of a note: blake3 over the length-prefixed root and path bytes, in
/// hex. The prefixes keep `("a", "bc")` and `("ab", "c")` apart.
pub fn key(root: &Path, path: &VaultPath) -> String {
    let root = root.as_os_str().as_encoded_bytes();
    let rel = path.as_str().as_bytes();
    let mut buf = Vec::with_capacity(16 + root.len() + rel.len());
    buf.extend_from_slice(&(root.len() as u64).to_le_bytes());
    buf.extend_from_slice(root);
    buf.extend_from_slice(&(rel.len() as u64).to_le_bytes());
    buf.extend_from_slice(rel);
    ContentHash::of(&buf).to_hex()
}

fn file(dir: &Path, root: &Path, path: &VaultPath) -> PathBuf {
    dir.join(format!("{}.json", key(root, path)))
}

/// Where a journal entry came from: the app run (`session`), the open document
/// and the editor's document `version`. Versions only order entries of the same
/// session and document; an entry of another session or document is unrelated.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stamp {
    pub session: u64,
    pub doc: u64,
    pub version: u64,
}

impl Stamp {
    /// True if `self` is an entry of the same document and session as `other`.
    fn same_doc(self, other: Stamp) -> bool {
        self.session == other.session && self.doc == other.doc
    }
}

/// What the last save of a note left behind: its stamp and the saved text hash.
#[derive(Debug, Clone, Copy)]
pub struct Tombstone {
    pub stamp: Stamp,
    pub hash: ContentHash,
}

impl Tombstone {
    /// True if a journal write of `text` at `stamp` is a late write of the saved
    /// state: the same document at a version not newer than the save, or another
    /// (closed) document holding exactly the saved text.
    pub fn drops(&self, text: &str, stamp: Stamp) -> bool {
        if self.stamp.same_doc(stamp) {
            stamp.version <= self.stamp.version
        } else {
            ContentHash::of(text.as_bytes()) == self.hash
        }
    }
}

/// Content of a journal file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub version: u32,
    pub vault: String,
    pub path: String,
    pub base: ContentHash,
    pub text: String,
    pub ts: u64,
    #[serde(default)]
    pub stamp: Stamp,
}

/// Writes (replaces) the journal file of `path`, fsynced, unless the stored
/// entry is a newer version of the same document (then the write is ignored).
/// Returns whether the file was written.
pub fn write(
    dir: &Path,
    root: &Path,
    path: &VaultPath,
    base: ContentHash,
    text: &str,
    stamp: Stamp,
) -> io::Result<bool> {
    if let Some(old) = read(dir, root, path)
        && old.stamp.same_doc(stamp)
        && old.stamp.version > stamp.version
    {
        return Ok(false);
    }
    store(
        dir,
        root,
        path,
        &Entry {
            version: VERSION,
            vault: root.display().to_string(),
            path: path.as_str().to_owned(),
            base,
            text: text.to_owned(),
            ts: now_secs(),
            stamp,
        },
    )?;
    Ok(true)
}

fn store(dir: &Path, root: &Path, path: &VaultPath, entry: &Entry) -> io::Result<()> {
    RealFs.create_dir_all(dir)?;
    let data = serde_json::to_vec(entry).map_err(io::Error::other)?;
    RealFs.write_atomic(&file(dir, root, path), &data)
}

/// Reads the journal file of `path`; missing or unreadable files give `None`.
pub fn read(dir: &Path, root: &Path, path: &VaultPath) -> Option<Entry> {
    let bytes = std::fs::read(file(dir, root, path)).ok()?;
    let s: Entry = serde_json::from_slice(&bytes).ok()?;
    (s.version == VERSION).then_some(s)
}

/// Deletes the journal file of `path`, if any.
pub fn discard(dir: &Path, root: &Path, path: &VaultPath) {
    let _ = RealFs.remove(&file(dir, root, path));
}

/// Deletes the journal file of `path` after a save of `saved` at `stamp`, if it
/// holds the saved text and is not a newer version of the same document.
pub fn discard_if_saved(dir: &Path, root: &Path, path: &VaultPath, saved: &str, stamp: Stamp) {
    if let Some(s) = read(dir, root, path)
        && ContentHash::of(s.text.as_bytes()) == ContentHash::of(saved.as_bytes())
        && !(s.stamp.same_doc(stamp) && s.stamp.version > stamp.version)
    {
        discard(dir, root, path);
    }
}

/// Moves the journal file of `from` to the key of `to`: the new file is written
/// atomically before the old one goes.
pub fn rekey(dir: &Path, root: &Path, from: &VaultPath, to: &VaultPath) {
    if let Some(mut s) = read(dir, root, from) {
        s.path = to.as_str().to_owned();
        if store(dir, root, to, &s).is_ok() {
            discard(dir, root, from);
        }
    }
}

/// Content of a seen snapshot: the text the user last had in sync with the disk.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Seen {
    pub version: u32,
    pub text: String,
    pub ts: u64,
    /// Origin of the change that left the disk different from `text` (D38). The
    /// previous text of each hunk is `text` itself, which the UI diffs against the
    /// disk. Absent in snapshots of older versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<ChangeOrigin>,
    /// Hash of the disk content `origin` produced: the origin only counts while the
    /// file still has exactly this content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_hash: Option<ContentHash>,
}

fn write_seen_full(dir: &Path, root: &Path, path: &VaultPath, seen: &Seen) -> io::Result<()> {
    RealFs.create_dir_all(dir)?;
    let data = serde_json::to_vec(seen).map_err(io::Error::other)?;
    RealFs.write_atomic(&file(dir, root, path), &data)
}

fn write_seen_at(dir: &Path, root: &Path, path: &VaultPath, text: &str, ts: u64) -> io::Result<()> {
    let seen = Seen {
        version: VERSION,
        text: text.to_owned(),
        ts,
        origin: None,
        origin_hash: None,
    };
    write_seen_full(dir, root, path, &seen)
}

/// Attaches `origin` (which produced disk content `hash`) to the existing seen
/// snapshot of `path`; without a snapshot nothing is written.
pub fn set_seen_origin(
    dir: &Path,
    root: &Path,
    path: &VaultPath,
    origin: &ChangeOrigin,
    hash: ContentHash,
) -> io::Result<()> {
    if let Some(mut s) = read_seen(dir, root, path) {
        s.origin = Some(origin.clone());
        s.origin_hash = Some(hash);
        write_seen_full(dir, root, path, &s)?;
    }
    Ok(())
}

/// Records the current text of `path` as seen, but only if the file still has
/// hash `disk` (what the core knows the user last synced with) and is UTF-8.
pub fn write_seen_if_synced(
    dir: &Path,
    root: &Path,
    path: &VaultPath,
    disk: ContentHash,
) -> io::Result<()> {
    let bytes = std::fs::read(path.to_path(root))?;
    if ContentHash::of(&bytes) != disk {
        return Ok(());
    }
    let body = bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF][..])
        .unwrap_or(&bytes);
    match std::str::from_utf8(body) {
        Ok(text) => write_seen_at(dir, root, path, text, now_secs()),
        Err(_) => Ok(()),
    }
}

/// Reads the seen snapshot of `path`.
pub fn read_seen(dir: &Path, root: &Path, path: &VaultPath) -> Option<Seen> {
    let bytes = std::fs::read(file(dir, root, path)).ok()?;
    let s: Seen = serde_json::from_slice(&bytes).ok()?;
    (s.version == VERSION).then_some(s)
}

/// Moves the seen snapshot of `from` to the key of `to`.
pub fn rekey_seen(dir: &Path, root: &Path, from: &VaultPath, to: &VaultPath) {
    if let Some(s) = read_seen(dir, root, from)
        && write_seen_full(dir, root, to, &s).is_ok()
    {
        let _ = RealFs.remove(&file(dir, root, from));
    }
}

/// Deletes snapshots in `dir` older than [`SEEN_MAX_AGE_SECS`] at `now`
/// (by their `ts`; files that cannot be parsed are left alone).
pub fn prune_seen(dir: &Path, now: u64) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let ts = std::fs::read(&p)
            .ok()
            .and_then(|b| serde_json::from_slice::<Seen>(&b).ok())
            .map(|s| s.ts);
        if ts.is_some_and(|t| now.saturating_sub(t) > SEEN_MAX_AGE_SECS) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp(s: &str) -> VaultPath {
        VaultPath::from_rel(s).unwrap()
    }

    #[test]
    fn key_is_stable_and_unambiguous() {
        assert_eq!(
            key(Path::new("/v"), &vp("a.md")),
            key(Path::new("/v"), &vp("a.md"))
        );
        assert_ne!(
            key(Path::new("a"), &vp("bc")),
            key(Path::new("ab"), &vp("c"))
        );
        assert_ne!(
            key(Path::new("/v"), &vp("a.md")),
            key(Path::new("/w"), &vp("a.md"))
        );
    }

    fn st(version: u64) -> Stamp {
        Stamp {
            session: 1,
            doc: 1,
            version,
        }
    }

    #[test]
    fn write_read_discard_rekey() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("journal");
        let root = Path::new("/v");
        let h = ContentHash::of(b"b");
        assert!(write(&dir, root, &vp("a.md"), h, "hello", st(1)).unwrap());
        let s = read(&dir, root, &vp("a.md")).unwrap();
        assert_eq!(
            (s.text.as_str(), s.base, s.path.as_str()),
            ("hello", h, "a.md")
        );
        discard_if_saved(&dir, root, &vp("a.md"), "other", st(1));
        assert!(read(&dir, root, &vp("a.md")).is_some());
        rekey(&dir, root, &vp("a.md"), &vp("b/c.md"));
        assert!(read(&dir, root, &vp("a.md")).is_none());
        assert_eq!(read(&dir, root, &vp("b/c.md")).unwrap().path, "b/c.md");
        discard_if_saved(&dir, root, &vp("b/c.md"), "hello", st(1));
        assert!(read(&dir, root, &vp("b/c.md")).is_none());
    }

    #[test]
    fn older_version_does_not_replace_newer() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("journal");
        let root = Path::new("/v");
        let h = ContentHash::of(b"b");
        let a = vp("a.md");
        assert!(write(&dir, root, &a, h, "v5", st(5)).unwrap());
        assert!(!write(&dir, root, &a, h, "v3", st(3)).unwrap());
        assert_eq!(read(&dir, root, &a).unwrap().text, "v5");
        assert!(write(&dir, root, &a, h, "v6", st(6)).unwrap());
        // Another document or session is not ordered against the stored entry.
        let other = Stamp { doc: 2, ..st(1) };
        assert!(write(&dir, root, &a, h, "other doc", other).unwrap());
        assert_eq!(read(&dir, root, &a).unwrap().text, "other doc");
        // A save of an older version leaves a newer entry alone, even with equal text.
        assert!(write(&dir, root, &a, h, "same", st(9)).unwrap());
        discard_if_saved(&dir, root, &a, "same", st(8));
        assert!(read(&dir, root, &a).is_some());
        discard_if_saved(&dir, root, &a, "same", st(9));
        assert!(read(&dir, root, &a).is_none());
    }

    #[test]
    fn seen_write_read_rekey_prune() {
        let d = tempfile::tempdir().unwrap();
        let (dir, root) = (d.path().join("seen"), d.path().join("v"));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("a.md"), "hi\n").unwrap();
        // A disk hash that does not match writes nothing.
        write_seen_if_synced(&dir, &root, &vp("a.md"), ContentHash::of(b"x")).unwrap();
        assert!(read_seen(&dir, &root, &vp("a.md")).is_none());
        write_seen_if_synced(&dir, &root, &vp("a.md"), ContentHash::of(b"hi\n")).unwrap();
        assert_eq!(read_seen(&dir, &root, &vp("a.md")).unwrap().text, "hi\n");
        rekey_seen(&dir, &root, &vp("a.md"), &vp("b.md"));
        assert!(read_seen(&dir, &root, &vp("a.md")).is_none());
        assert_eq!(read_seen(&dir, &root, &vp("b.md")).unwrap().text, "hi\n");
        write_seen_at(&dir, &root, &vp("old.md"), "o", 1000).unwrap();
        prune_seen(&dir, 1000 + SEEN_MAX_AGE_SECS + 1);
        assert!(read_seen(&dir, &root, &vp("old.md")).is_none());
        // b.md was written "now", so it is far younger than the fake clock's gap.
        assert!(read_seen(&dir, &root, &vp("b.md")).is_some());
    }

    #[test]
    fn seen_origin_round_trip_and_old_files_parse() {
        let d = tempfile::tempdir().unwrap();
        let (dir, root) = (d.path().join("seen"), d.path().join("v"));
        let a = vp("a.md");
        // No snapshot: nothing is written.
        let o = ChangeOrigin {
            kind: yantt_core_types::OriginKind::Socket,
            op: Some("replace".into()),
            client: Some("claude-code".into()),
            at: 1234,
        };
        let h = ContentHash::of(b"new");
        set_seen_origin(&dir, &root, &a, &o, h).unwrap();
        assert!(read_seen(&dir, &root, &a).is_none());
        write_seen_at(&dir, &root, &a, "old\n", 5).unwrap();
        set_seen_origin(&dir, &root, &a, &o, h).unwrap();
        let s = read_seen(&dir, &root, &a).unwrap();
        assert_eq!(
            (s.text.as_str(), s.origin.as_ref(), s.origin_hash),
            ("old\n", Some(&o), Some(h))
        );
        rekey_seen(&dir, &root, &a, &vp("b.md"));
        assert_eq!(read_seen(&dir, &root, &vp("b.md")).unwrap().origin, Some(o));
        // A file of the previous format has no origin fields.
        std::fs::write(
            file(&dir, &root, &vp("c.md")),
            r#"{"version":1,"text":"t","ts":9}"#,
        )
        .unwrap();
        let s = read_seen(&dir, &root, &vp("c.md")).unwrap();
        assert_eq!((s.origin, s.origin_hash), (None, None));
    }

    #[test]
    fn seen_skips_non_utf8() {
        let d = tempfile::tempdir().unwrap();
        let (dir, root) = (d.path().join("seen"), d.path().to_path_buf());
        std::fs::write(root.join("a.md"), [0xFF, 0xFE, 0x00]).unwrap();
        let h = ContentHash::of(&[0xFF, 0xFE, 0x00]);
        write_seen_if_synced(&dir, &root, &vp("a.md"), h).unwrap();
        assert!(read_seen(&dir, &root, &vp("a.md")).is_none());
    }
}
