//! The repository map of a vault, from `.notes.toml`.
//!
//! ```toml
//! [[repo]]
//! path = "thesis"        # relative to the vault, no `..`
//! mode = "shared"        # "backup" | "shared"
//! kind = "overleaf"      # "plain" (default) | "overleaf"
//! ```
//!
//! The vault root is an implicit backup repo iff it has `.git` and backup is enabled.

use crate::VcsError;
use serde::Deserialize;
use std::path::{Component, Path, PathBuf};

/// How a repo is committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Auto-committed and pushed.
    Backup,
    /// Never committed or pushed automatically.
    Shared,
}

/// Where a repo comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// An ordinary repository.
    #[default]
    Plain,
    /// An Overleaf git-bridge clone.
    Overleaf,
}

/// One repository of the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSpec {
    /// Path relative to the vault root; empty for the root itself.
    pub path: PathBuf,
    /// Mode.
    pub mode: Mode,
    /// Kind.
    pub kind: Kind,
}

#[derive(Deserialize)]
struct RawRepo {
    path: String,
    mode: Mode,
    #[serde(default)]
    kind: Kind,
}

#[derive(Deserialize, Default)]
struct RawFile {
    #[serde(default)]
    repo: Vec<RawRepo>,
}

/// All repositories of a vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoMap {
    root: PathBuf,
    repos: Vec<RepoSpec>,
}

fn cfg(m: impl Into<String>) -> VcsError {
    VcsError::Config(m.into())
}

impl RepoMap {
    /// Builds the map from the text of `.notes.toml` (empty text = no repos).
    ///
    /// # Errors
    /// Bad TOML, or a repo path that is absolute, contains `..`, is outside the
    /// vault (also via symlinks), is duplicated, or has no `.git`.
    pub fn parse(root: &Path, toml_text: &str, backup_enabled: bool) -> Result<Self, VcsError> {
        let raw: RawFile = toml::from_str(toml_text).map_err(|e| cfg(e.to_string()))?;
        let canon_root = root.canonicalize()?;
        let mut repos = Vec::new();
        if backup_enabled && root.join(".git").exists() {
            repos.push(RepoSpec {
                path: PathBuf::new(),
                mode: Mode::Backup,
                kind: Kind::Plain,
            });
        }
        for r in raw.repo {
            let rel = PathBuf::from(&r.path);
            let ok = !r.path.is_empty()
                && rel.is_relative()
                && rel.components().all(|c| matches!(c, Component::Normal(_)));
            if !ok {
                return Err(cfg(format!(
                    "repo path {:?} must be relative, inside the vault, without '.' or '..'",
                    r.path
                )));
            }
            let abs = root.join(&rel);
            if !abs.join(".git").exists() {
                return Err(cfg(format!("repo {:?} has no .git", r.path)));
            }
            if !abs.canonicalize()?.starts_with(&canon_root) {
                return Err(cfg(format!("repo {:?} resolves outside the vault", r.path)));
            }
            if repos.iter().any(|x: &RepoSpec| x.path == rel) {
                return Err(cfg(format!("repo {:?} listed twice", r.path)));
            }
            repos.push(RepoSpec {
                path: rel,
                mode: r.mode,
                kind: r.kind,
            });
        }
        Ok(Self {
            root: root.to_path_buf(),
            repos,
        })
    }

    /// Reads `<root>/.notes.toml` (a missing file means no repos).
    ///
    /// # Errors
    /// See [`RepoMap::parse`]; unreadable file.
    pub fn load(root: &Path, backup_enabled: bool) -> Result<Self, VcsError> {
        let text = match std::fs::read_to_string(root.join(".notes.toml")) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        Self::parse(root, &text, backup_enabled)
    }

    /// The vault root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// All repos (root first, if present).
    pub fn repos(&self) -> &[RepoSpec] {
        &self.repos
    }

    /// Absolute path of a repo.
    pub fn abs(&self, spec: &RepoSpec) -> PathBuf {
        self.root.join(&spec.path)
    }

    /// Relative paths of the nested (non-root) repos.
    pub fn nested_paths(&self) -> Vec<PathBuf> {
        self.repos
            .iter()
            .filter(|r| !r.path.as_os_str().is_empty())
            .map(|r| r.path.clone())
            .collect()
    }

    /// The innermost repo containing the vault-relative path `p`.
    pub fn repo_for(&self, p: &Path) -> Option<&RepoSpec> {
        self.repos
            .iter()
            .filter(|r| p.starts_with(&r.path))
            .max_by_key(|r| r.path.components().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("thesis/.git")).unwrap();
        std::fs::create_dir_all(d.path().join("plain/.git")).unwrap();
        std::fs::create_dir_all(d.path().join("nogit")).unwrap();
        d
    }

    #[test]
    fn parses_and_looks_up() {
        let d = vault();
        std::fs::create_dir(d.path().join(".git")).unwrap();
        let m = RepoMap::parse(
            d.path(),
            "title = \"x\"\n[[repo]]\npath = \"thesis\"\nmode = \"shared\"\nkind = \"overleaf\"\n[[repo]]\npath = \"plain\"\nmode = \"backup\"\n",
            true,
        )
        .unwrap();
        assert_eq!(m.repos().len(), 3);
        assert_eq!(m.repos()[0].path, PathBuf::new());
        assert_eq!(m.repos()[1].kind, Kind::Overleaf);
        assert_eq!(m.repos()[2].kind, Kind::Plain);
        assert_eq!(m.nested_paths(), [PathBuf::from("thesis"), "plain".into()]);
        assert_eq!(
            m.repo_for(Path::new("thesis/a.md")).unwrap().mode,
            Mode::Shared
        );
        assert_eq!(m.repo_for(Path::new("x.md")).unwrap().mode, Mode::Backup);
        let off = RepoMap::parse(d.path(), "", false).unwrap();
        assert!(off.repos().is_empty());
        assert!(off.repo_for(Path::new("x.md")).is_none());
    }

    #[test]
    fn rejects_bad_paths() {
        let d = vault();
        for (path, why) in [
            ("../x", "dotdot"),
            ("/abs", "abs"),
            ("a/../thesis", "dotdot inside"),
            (".", "dot"),
            ("", "empty"),
            ("nogit", "no .git"),
            ("missing", "missing"),
        ] {
            let t = format!("[[repo]]\npath = {path:?}\nmode = \"backup\"\n");
            assert!(RepoMap::parse(d.path(), &t, false).is_err(), "{why}");
        }
        let dup = "[[repo]]\npath=\"thesis\"\nmode=\"backup\"\n[[repo]]\npath=\"thesis\"\nmode=\"shared\"\n";
        assert!(RepoMap::parse(d.path(), dup, false).is_err());
        assert!(
            RepoMap::parse(
                d.path(),
                "[[repo]]\npath=\"thesis\"\nmode=\"weird\"\n",
                false
            )
            .is_err()
        );
    }

    #[test]
    fn symlink_escape_rejected() {
        let d = vault();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(outside.path().join(".git")).unwrap();
        std::os::unix::fs::symlink(outside.path(), d.path().join("link")).unwrap();
        let t = "[[repo]]\npath=\"link\"\nmode=\"backup\"\n";
        assert!(RepoMap::parse(d.path(), t, false).is_err());
    }

    #[test]
    fn missing_file_ok() {
        let d = vault();
        assert!(RepoMap::load(d.path(), false).unwrap().repos().is_empty());
    }
}
