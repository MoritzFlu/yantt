//! Vault-relative paths.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::path::{Path, PathBuf};

/// A path relative to the notes folder root, stored with `/` separators.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, ts_rs::TS)]
#[ts(export, type = "string")]
pub struct VaultPath(String);

/// Reasons a path is rejected.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PathError {
    /// No segments.
    #[error("path is empty")]
    Empty,
    /// Starts with `/` or a drive letter.
    #[error("path is absolute")]
    Absolute,
    /// Contains a `..` segment.
    #[error("path contains '..'")]
    ParentDir,
    /// Contains a NUL byte.
    #[error("path contains a NUL byte")]
    Nul,
    /// Not valid UTF-8.
    #[error("path is not valid UTF-8")]
    NotUtf8,
    /// First segment is `.git`.
    #[error("path points into .git")]
    GitDir,
    /// Resolves outside the notes folder.
    #[error("path leaves the notes folder")]
    Escapes,
    /// Filesystem error while resolving.
    #[error("I/O error while resolving path: {0}")]
    Io(String),
}

impl VaultPath {
    /// Validates and normalises a relative path (no filesystem access).
    pub fn from_rel(s: &str) -> Result<Self, PathError> {
        if s.contains('\0') {
            return Err(PathError::Nul);
        }
        let b = s.as_bytes();
        if s.starts_with('/') || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
            return Err(PathError::Absolute);
        }
        let segs: Vec<&str> = s
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .collect();
        if segs.is_empty() {
            return Err(PathError::Empty);
        }
        if segs.contains(&"..") {
            return Err(PathError::ParentDir);
        }
        if segs[0] == ".git" {
            return Err(PathError::GitDir);
        }
        Ok(Self(segs.join("/")))
    }

    /// Returns the normalised `/`-separated string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Joins onto `root` without touching the filesystem.
    pub fn to_path(&self, root: &Path) -> PathBuf {
        root.join(&self.0)
    }

    /// Checks against the real filesystem that the path stays inside `root`
    /// (following symlinks) and returns the absolute path.
    pub fn resolve(&self, root: &Path) -> Result<PathBuf, PathError> {
        let io = |e: std::io::Error| PathError::Io(e.to_string());
        let canon_root = root.canonicalize().map_err(io)?;
        let full = self.to_path(root);
        let mut anc: &Path = &full;
        let canon_anc = loop {
            match anc.canonicalize() {
                Ok(c) => break c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    // A dangling symlink must not be treated as missing.
                    if anc.symlink_metadata().is_ok() {
                        return Err(PathError::Escapes);
                    }
                    anc = anc.parent().ok_or(PathError::Escapes)?;
                }
                Err(e) => return Err(io(e)),
            }
        };
        if !canon_anc.starts_with(&canon_root) {
            return Err(PathError::Escapes);
        }
        Ok(full)
    }

    /// Builds a path from an absolute path inside `root` (pure).
    pub fn from_abs(root: &Path, abs: &Path) -> Result<Self, PathError> {
        let rel = abs.strip_prefix(root).map_err(|_| PathError::Escapes)?;
        let s = rel.to_str().ok_or(PathError::NotUtf8)?;
        Self::from_rel(s)
    }

    /// Returns the last component.
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    /// Returns the parent, or `None` for top-level entries.
    pub fn parent(&self) -> Option<VaultPath> {
        self.0
            .rfind('/')
            .map(|i| VaultPath(self.0[..i].to_string()))
    }
}

impl Serialize for VaultPath {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for VaultPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::from_rel(&s).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn from_rel_table() {
        let good = [
            ("a.md", "a.md"),
            ("dir/a.md", "dir/a.md"),
            ("./a.md", "a.md"),
            ("a//b.md", "a/b.md"),
            ("dir/./x.md", "dir/x.md"),
            ("ümlaut/ß.md", "ümlaut/ß.md"),
            (".gitignore", ".gitignore"),
            ("notes/.git-stuff/x.md", "notes/.git-stuff/x.md"),
            ("a/b/", "a/b"),
            ("a\\b.md", "a\\b.md"),
            ("x/.git/y", "x/.git/y"),
            ("...", "..."),
        ];
        for (inp, out) in good {
            assert_eq!(VaultPath::from_rel(inp).unwrap().as_str(), out, "{inp:?}");
        }
        let bad = [
            ("", PathError::Empty),
            ("/", PathError::Absolute),
            ("./", PathError::Empty),
            ("/etc/passwd", PathError::Absolute),
            ("../x", PathError::ParentDir),
            ("a/../../x", PathError::ParentDir),
            ("a/..", PathError::ParentDir),
            ("C:/x", PathError::Absolute),
            ("x\0y", PathError::Nul),
            (".git/config", PathError::GitDir),
            (".git", PathError::GitDir),
            ("./.git/HEAD", PathError::GitDir),
        ];
        for (inp, err) in bad {
            assert_eq!(VaultPath::from_rel(inp), Err(err), "{inp:?}");
        }
    }

    proptest! {
        #[test]
        fn from_rel_never_escapes(segs in proptest::collection::vec(
            prop_oneof![Just(".."), Just("."), Just(""), Just(".git"), Just("a"), Just("b.md"), Just("ü")],
            0..8,
        )) {
            let s = segs.join("/");
            if let Ok(p) = VaultPath::from_rel(&s) {
                prop_assert!(!p.as_str().split('/').any(|c| c == ".."));
                prop_assert!(!p.as_str().starts_with('/'));
                let mut stack: Vec<&str> = vec!["root"];
                for c in p.as_str().split('/') {
                    match c {
                        "." => {}
                        ".." => { stack.pop(); }
                        c => stack.push(c),
                    }
                    prop_assert!(!stack.is_empty());
                }
                prop_assert!(Path::new("/root").join(p.as_str()).starts_with("/root"));
            }
        }
    }

    #[test]
    fn resolve_existing_and_new() {
        let t = tempfile::TempDir::new().unwrap();
        std::fs::write(t.path().join("a.md"), "x").unwrap();
        let p = VaultPath::from_rel("a.md").unwrap();
        assert_eq!(p.resolve(t.path()).unwrap(), t.path().join("a.md"));
        let n = VaultPath::from_rel("new/deep/b.md").unwrap();
        assert_eq!(n.resolve(t.path()).unwrap(), t.path().join("new/deep/b.md"));
    }

    #[test]
    fn resolve_symlinks() {
        let t = tempfile::TempDir::new().unwrap();
        let root = t.path().join("root");
        let outside = t.path().join("outside");
        std::fs::create_dir_all(root.join("real")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join("bad")).unwrap();
        symlink(root.join("real"), root.join("good")).unwrap();
        symlink(t.path().join("nowhere"), root.join("dangling")).unwrap();

        let bad = VaultPath::from_rel("bad/x.md").unwrap();
        assert_eq!(bad.resolve(&root), Err(PathError::Escapes));
        let good = VaultPath::from_rel("good/x.md").unwrap();
        assert!(good.resolve(&root).is_ok());
        let dang = VaultPath::from_rel("dangling/x.md").unwrap();
        assert_eq!(dang.resolve(&root), Err(PathError::Escapes));
    }

    #[test]
    fn from_abs_cases() {
        let root = Path::new("/r/notes");
        let p = VaultPath::from_abs(root, Path::new("/r/notes/d/a.md")).unwrap();
        assert_eq!(p.as_str(), "d/a.md");
        assert_eq!(
            VaultPath::from_abs(root, Path::new("/r/other/a.md")),
            Err(PathError::Escapes)
        );
        assert_eq!(
            VaultPath::from_abs(root, Path::new("/r/notes")),
            Err(PathError::Empty)
        );
    }

    #[test]
    fn name_and_parent() {
        let p = VaultPath::from_rel("a/b/c.md").unwrap();
        assert_eq!(p.file_name(), "c.md");
        assert_eq!(p.parent().unwrap().as_str(), "a/b");
        assert_eq!(p.parent().unwrap().parent().unwrap().parent(), None);
    }

    #[test]
    fn serde_round_trip() {
        let p = VaultPath::from_rel("a/b.md").unwrap();
        let j = serde_json::to_string(&p).unwrap();
        assert_eq!(j, "\"a/b.md\"");
        assert_eq!(serde_json::from_str::<VaultPath>(&j).unwrap(), p);
        assert!(serde_json::from_str::<VaultPath>("\"../x\"").is_err());
    }
}
