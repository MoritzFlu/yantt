//! Swap journal: unsaved editor text kept on disk so that it survives a crash.
//!
//! Files live in `<state dir>/swap/<key>.json`; the key identifies the vault root
//! and the note path, so notes of different vaults never collide.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use yantt_core_types::{ContentHash, VaultPath};
use yantt_vault::fs::{Fs, RealFs};

const VERSION: u32 = 1;

/// Directory of swap files, next to the state file.
pub fn swap_dir(state_file: &Path) -> PathBuf {
    state_file.parent().unwrap_or(Path::new(".")).join("swap")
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

/// Content of a swap file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Swap {
    pub version: u32,
    pub vault: String,
    pub path: String,
    pub base: ContentHash,
    pub text: String,
    pub ts: u64,
}

/// Writes (replaces) the swap file of `path`, fsynced.
pub fn write(
    dir: &Path,
    root: &Path,
    path: &VaultPath,
    base: ContentHash,
    text: &str,
) -> io::Result<()> {
    store(
        dir,
        root,
        path,
        &Swap {
            version: VERSION,
            vault: root.display().to_string(),
            path: path.as_str().to_owned(),
            base,
            text: text.to_owned(),
            ts: now_secs(),
        },
    )
}

fn store(dir: &Path, root: &Path, path: &VaultPath, swap: &Swap) -> io::Result<()> {
    RealFs.create_dir_all(dir)?;
    let data = serde_json::to_vec(swap).map_err(io::Error::other)?;
    RealFs.write_atomic(&file(dir, root, path), &data)
}

/// Reads the swap file of `path`; missing or unreadable files give `None`.
pub fn read(dir: &Path, root: &Path, path: &VaultPath) -> Option<Swap> {
    let bytes = std::fs::read(file(dir, root, path)).ok()?;
    let s: Swap = serde_json::from_slice(&bytes).ok()?;
    (s.version == VERSION).then_some(s)
}

/// Deletes the swap file of `path`, if any.
pub fn discard(dir: &Path, root: &Path, path: &VaultPath) {
    let _ = RealFs.remove(&file(dir, root, path));
}

/// Deletes the swap file of `path` if its text hashes like `saved`.
pub fn discard_if_text(dir: &Path, root: &Path, path: &VaultPath, saved: &str) {
    if let Some(s) = read(dir, root, path)
        && ContentHash::of(s.text.as_bytes()) == ContentHash::of(saved.as_bytes())
    {
        discard(dir, root, path);
    }
}

/// Moves the swap file of `from` to the key of `to`: the new file is written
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
}

fn write_seen_at(dir: &Path, root: &Path, path: &VaultPath, text: &str, ts: u64) -> io::Result<()> {
    RealFs.create_dir_all(dir)?;
    let data = serde_json::to_vec(&Seen {
        version: VERSION,
        text: text.to_owned(),
        ts,
    })
    .map_err(io::Error::other)?;
    RealFs.write_atomic(&file(dir, root, path), &data)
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
        && write_seen_at(dir, root, to, &s.text, s.ts).is_ok()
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

    #[test]
    fn write_read_discard_rekey() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("swap");
        let root = Path::new("/v");
        let h = ContentHash::of(b"b");
        write(&dir, root, &vp("a.md"), h, "hello").unwrap();
        let s = read(&dir, root, &vp("a.md")).unwrap();
        assert_eq!(
            (s.text.as_str(), s.base, s.path.as_str()),
            ("hello", h, "a.md")
        );
        discard_if_text(&dir, root, &vp("a.md"), "other");
        assert!(read(&dir, root, &vp("a.md")).is_some());
        rekey(&dir, root, &vp("a.md"), &vp("b/c.md"));
        assert!(read(&dir, root, &vp("a.md")).is_none());
        assert_eq!(read(&dir, root, &vp("b/c.md")).unwrap().path, "b/c.md");
        discard_if_text(&dir, root, &vp("b/c.md"), "hello");
        assert!(read(&dir, root, &vp("b/c.md")).is_none());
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
    fn seen_skips_non_utf8() {
        let d = tempfile::tempdir().unwrap();
        let (dir, root) = (d.path().join("seen"), d.path().to_path_buf());
        std::fs::write(root.join("a.md"), [0xFF, 0xFE, 0x00]).unwrap();
        let h = ContentHash::of(&[0xFF, 0xFE, 0x00]);
        write_seen_if_synced(&dir, &root, &vp("a.md"), h).unwrap();
        assert!(read_seen(&dir, &root, &vp("a.md")).is_none());
    }
}
