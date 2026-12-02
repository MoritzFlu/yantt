//! The repository map of a vault, from `.notes.toml`.
//!
//! ```toml
//! [[repo]]
//! path = "thesis"        # relative to the vault, no `..`
//! mode = "shared"        # "backup" | "shared"
//! kind = "overleaf"      # "plain" (default) | "overleaf"
//! metadata = "off"       # "full" | "minimal" | "off" (default by mode and kind)
//! ```
//!
//! The vault root is an implicit backup repo iff it has `.git` and backup is enabled.

use crate::VcsError;
use std::path::{Component, Path, PathBuf};

/// How much YANTT metadata is written into a repo's notes.
pub use yantt_config::notes::Metadata;
/// Where a repo comes from.
pub use yantt_config::notes::RepoKind as Kind;
/// How a repo is committed.
pub use yantt_config::notes::RepoMode as Mode;

/// One repository of the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSpec {
    /// Path relative to the vault root; empty for the root itself.
    pub path: PathBuf,
    /// Mode.
    pub mode: Mode,
    /// Kind.
    pub kind: Kind,
    /// The sparse-checkout folders recorded in `.notes.toml` (`None`: all).
    pub folders: Option<Vec<String>>,
    /// The metadata level in effect (the default of mode and kind if unset).
    pub metadata: Metadata,
}

/// All repositories of a vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoMap {
    root: PathBuf,
    repos: Vec<RepoSpec>,
    skipped: Vec<PathBuf>,
}

fn cfg(m: impl Into<String>) -> VcsError {
    VcsError::Config(m.into())
}

/// A repository name as users and the UI give it: `""` and `"."` are the vault
/// itself, a trailing `/` is dropped. This is also the key of a repository
/// ([`RepoSpec::name`]).
pub fn normalize_name(name: &str) -> String {
    let n = name.trim_end_matches('/');
    if n == "." {
        String::new()
    } else {
        n.to_owned()
    }
}

impl RepoSpec {
    /// The repository's name: its path relative to the vault, `""` for the vault.
    pub fn name(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }
}

impl RepoMap {
    /// Builds the map from the text of `.notes.toml` (empty text = no repos).
    ///
    /// # Errors
    /// Bad TOML, or a repo path that is absolute, contains `..`, is outside the
    /// vault (also via symlinks), or is duplicated. An entry whose folder is
    /// missing or has no `.git` is skipped (see [`RepoMap::skipped`]) so one
    /// moved or deleted folder does not hide every other repo.
    pub fn parse(root: &Path, toml_text: &str, backup_enabled: bool) -> Result<Self, VcsError> {
        let raw = yantt_config::notes::parse(toml_text).map_err(cfg)?;
        let canon_root = root.canonicalize()?;
        let mut repos = Vec::new();
        let mut skipped = Vec::new();
        if backup_enabled && root.join(".git").exists() {
            repos.push(RepoSpec {
                path: PathBuf::new(),
                mode: Mode::Backup,
                kind: Kind::Plain,
                folders: None,
                metadata: Metadata::Full,
            });
        }
        for r in raw.repos {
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
                skipped.push(rel);
                continue;
            }
            if !abs.canonicalize()?.starts_with(&canon_root) {
                return Err(cfg(format!("repo {:?} resolves outside the vault", r.path)));
            }
            if repos.iter().any(|x: &RepoSpec| x.path == rel) {
                return Err(cfg(format!("repo {:?} listed twice", r.path)));
            }
            let metadata = r.metadata_level();
            repos.push(RepoSpec {
                metadata,
                path: rel,
                mode: r.mode,
                kind: r.kind,
                folders: r.folders,
            });
        }
        Ok(Self {
            root: root.to_path_buf(),
            repos,
            skipped,
        })
    }

    /// Reads `<root>/.notes.toml` (a missing file means no repos).
    ///
    /// # Errors
    /// See [`RepoMap::parse`]; unreadable file.
    pub fn load(root: &Path, backup_enabled: bool) -> Result<Self, VcsError> {
        let text = match std::fs::read_to_string(root.join(yantt_config::notes::NOTES_FILE)) {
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

    /// Entries skipped because their folder is missing or has no `.git`.
    pub fn skipped(&self) -> &[PathBuf] {
        &self.skipped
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

    /// The repository `name` (see [`normalize_name`]), or, without a name, the
    /// only repository of the map; with `kind`, only repositories of that kind
    /// count (a named repository of another kind is refused).
    ///
    /// # Errors
    /// [`VcsError::Pick`]: unknown name, wrong kind, none, or several (then the
    /// message lists them and asks for `--repo`).
    pub fn pick(&self, name: Option<&str>, kind: Option<Kind>) -> Result<&RepoSpec, VcsError> {
        let bad = |m: String| Err(VcsError::Pick(m));
        let shown = |n: String| if n.is_empty() { ".".to_owned() } else { n };
        let (label, plural) = match kind {
            Some(Kind::Overleaf) => ("Overleaf repository", "Overleaf repositories"),
            Some(Kind::Plain) => ("plain repository", "plain repositories"),
            None => ("git repository", "repositories"),
        };
        if let Some(given) = name {
            let want = normalize_name(given);
            let Some(spec) = self.repos.iter().find(|s| s.name() == want) else {
                return bad(format!("no repository {given:?} in this vault"));
            };
            return match kind {
                Some(k) if spec.kind != k => bad(format!("{} is not an {label}", shown(want))),
                _ => Ok(spec),
            };
        }
        let mut hits = self
            .repos
            .iter()
            .filter(|s| kind.is_none_or(|k| s.kind == k));
        match (hits.next(), hits.next()) {
            (Some(one), None) => Ok(one),
            (None, _) => bad(format!("this vault has no {label}")),
            _ => {
                let names: Vec<String> = self
                    .repos
                    .iter()
                    .filter(|s| kind.is_none_or(|k| s.kind == k))
                    .map(|s| shown(s.name()))
                    .collect();
                bad(format!(
                    "several {plural} ({}): use --repo",
                    names.join(", ")
                ))
            }
        }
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
    fn metadata_levels_and_load_leaves_the_file_alone() {
        let d = vault();
        std::fs::create_dir(d.path().join(".git")).unwrap();
        let text = "[[repo]]\npath = \"thesis\"\nmode = \"shared\"\nkind = \"overleaf\"\n[[repo]]\npath = \"plain\"\nmode = \"shared\"\nmetadata = \"full\"\n";
        let file = d.path().join(yantt_config::notes::NOTES_FILE);
        std::fs::write(&file, text).unwrap();
        let m = RepoMap::load(d.path(), true).unwrap();
        let got: Vec<_> = m.repos().iter().map(|r| r.metadata).collect();
        assert_eq!(got, [Metadata::Full, Metadata::Off, Metadata::Full]);
        assert_eq!(std::fs::read(&file).unwrap(), text.as_bytes());
    }

    #[test]
    fn todo_and_unknown_tables_do_not_change_the_repo_map() {
        let d = vault();
        let repos = "[[repo]]\npath = \"thesis\"\nmode = \"shared\"\nkind = \"overleaf\"\n[[repo]]\npath = \"plain\"\nmode = \"backup\"\n";
        let plain = RepoMap::parse(d.path(), repos, false).unwrap();
        let extra = format!(
            "{repos}\n[todo]\ndir = \"tasks\"\n[[todo.status]]\nname = \"waiting\"\ncategory = \"active\"\n\n[something-else]\na = 1\n"
        );
        let with = RepoMap::parse(d.path(), &extra, false).unwrap();
        assert_eq!(with.repos(), plain.repos());
        assert_eq!(with.repos().len(), 2);
        // A broken todo table never breaks git: it only warns in the config crate.
        let bad = format!("{repos}\n[todo]\nstatus = 3\n");
        assert_eq!(
            RepoMap::parse(d.path(), &bad, false).unwrap().repos(),
            plain.repos()
        );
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
    fn an_entry_without_git_is_skipped_and_the_others_stay() {
        let d = vault();
        let t = "[[repo]]\npath=\"missing\"\nmode=\"shared\"\nkind=\"overleaf\"\n[[repo]]\npath=\"thesis\"\nmode=\"shared\"\n[[repo]]\npath=\"nogit\"\nmode=\"backup\"\n";
        let m = RepoMap::parse(d.path(), t, false).unwrap();
        assert_eq!(m.nested_paths(), [PathBuf::from("thesis")]);
        assert_eq!(m.skipped(), [PathBuf::from("missing"), "nogit".into()]);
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
    fn pick_by_name_kind_or_the_only_one() {
        let d = vault();
        std::fs::create_dir(d.path().join(".git")).unwrap();
        let toml = "[[repo]]\npath = \"thesis\"\nmode = \"shared\"\nkind = \"overleaf\"\n[[repo]]\npath = \"plain\"\nmode = \"backup\"\n";
        let all = RepoMap::parse(d.path(), toml, true).unwrap();
        let msg = |r: Result<&RepoSpec, VcsError>| r.unwrap_err().to_string();
        assert_eq!(all.pick(Some("plain/"), None).unwrap().name(), "plain");
        assert_eq!(all.pick(Some("."), None).unwrap().name(), "");
        assert_eq!(all.pick(Some(""), None).unwrap().name(), "");
        assert_eq!(
            msg(all.pick(Some("nope"), None)),
            "no repository \"nope\" in this vault"
        );
        assert_eq!(
            msg(all.pick(None, None)),
            "several repositories (., thesis, plain): use --repo"
        );
        // By kind: the only Overleaf repository is found without a name.
        assert_eq!(
            all.pick(None, Some(Kind::Overleaf)).unwrap().name(),
            "thesis"
        );
        assert_eq!(
            msg(all.pick(Some("plain"), Some(Kind::Overleaf))),
            "plain is not an Overleaf repository"
        );
        let none = RepoMap::parse(d.path(), "", false).unwrap();
        assert_eq!(
            msg(none.pick(None, None)),
            "this vault has no git repository"
        );
        assert_eq!(
            msg(none.pick(None, Some(Kind::Overleaf))),
            "this vault has no Overleaf repository"
        );
        let two =
            format!("{toml}[[repo]]\npath = \"nogit2\"\nmode = \"shared\"\nkind = \"overleaf\"\n");
        std::fs::create_dir_all(d.path().join("nogit2/.git")).unwrap();
        let m2 = RepoMap::parse(d.path(), &two, true).unwrap();
        assert_eq!(
            msg(m2.pick(None, Some(Kind::Overleaf))),
            "several Overleaf repositories (thesis, nogit2): use --repo"
        );
        assert_eq!(normalize_name("a/b/"), "a/b");
    }

    #[test]
    fn missing_file_ok() {
        let d = vault();
        assert!(RepoMap::load(d.path(), false).unwrap().repos().is_empty());
    }
}
