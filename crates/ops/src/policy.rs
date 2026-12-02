//! Which metadata level applies to a note: the `metadata` of the innermost
//! `[[repo]]` of `.notes.toml` that contains it, `full` outside every repository.
//!
//! The entries are taken as written (no check that the folders exist or have a
//! `.git`), so a repository whose folder is missing for a moment still keeps its
//! level. A `.notes.toml` that cannot be read or parsed makes every path `off`: the
//! operations then write no metadata until the file is fixed, rather than risk
//! writing it into a repository that asked for none.

use crate::OpsCtx;
use crate::error::OpsError;
use std::path::Path;
use yantt_config::notes::Metadata;
use yantt_core_types::VaultPath;
use yantt_vault::fs::Fs;

/// The metadata the app writes on its own, named once for the writers and for
/// "Strip YANTT metadata".
pub mod keys {
    /// Frontmatter: creation date.
    pub const CREATED: &str = "created";
    /// Frontmatter: note type.
    pub const TYPE: &str = "type";
    /// Frontmatter: topics.
    pub const TOPICS: &str = "topics";
    /// The frontmatter keys the app writes.
    pub const FRONTMATTER: [&str; 3] = [CREATED, TYPE, TOPICS];
    /// Task field: status other than the default.
    pub const STATUS: &str = "status";
    /// Task field: scheduled date.
    pub const SCHEDULED: &str = "scheduled";
    /// Task field: due date.
    pub const DUE: &str = "due";
    /// Task field: completion date.
    pub const DONE: &str = "done";
    /// The inline task fields the app writes.
    pub const TASK_FIELDS: [&str; 4] = [STATUS, SCHEDULED, DUE, DONE];
    /// Start of the app's task block ids (`t-` and six base32 letters).
    pub const TASK_ID_PREFIX: &str = "t-";
}

/// Whether vault path `path` is `dir` or inside it (`""`: the root contains all).
#[must_use]
pub fn is_under(path: &str, dir: &str) -> bool {
    dir.is_empty()
        || path
            .strip_prefix(dir)
            .is_some_and(|t| t.is_empty() || t.starts_with('/'))
}

/// The metadata levels of a vault (the default has no repositories: `full`
/// everywhere).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policy {
    /// `(repository path, level)`, in file order.
    repos: Vec<(String, Metadata)>,
    /// Set when `.notes.toml` is broken: this level everywhere.
    all: Option<Metadata>,
}

impl Policy {
    /// Reads `<root>/.notes.toml` (missing: no repositories).
    #[must_use]
    pub fn load(root: &Path) -> Self {
        match yantt_config::notes::load(root) {
            Ok(f) => Self {
                repos: f
                    .repos
                    .iter()
                    .map(|r| (r.path.trim_matches('/').to_owned(), r.metadata_level()))
                    .collect(),
                all: None,
            },
            Err(_) => Self {
                repos: Vec::new(),
                all: Some(Metadata::Off),
            },
        }
    }

    /// A policy with these repositories (tests and callers that have a map).
    #[must_use]
    pub fn from_repos(repos: impl IntoIterator<Item = (String, Metadata)>) -> Self {
        Self {
            repos: repos.into_iter().collect(),
            all: None,
        }
    }

    /// The level for the vault-relative `path` (a repository's own folder counts
    /// as inside it).
    #[must_use]
    pub fn for_path(&self, path: &VaultPath) -> Metadata {
        if let Some(m) = self.all {
            return m;
        }
        let p = path.as_str();
        self.repos
            .iter()
            .filter(|(r, _)| !r.is_empty() && is_under(p, r))
            .max_by_key(|(r, _)| r.len())
            .map_or(Metadata::Full, |(_, m)| *m)
    }
}

/// The frontmatter block of `text`, delimiters included.
fn frontmatter_of(text: &str) -> Option<&str> {
    yantt_index::frontmatter::parse(text)
        .range
        .and_then(|r| text.get(r))
}

/// Why a write is refused in a repository whose metadata is off.
pub(crate) fn off_error(path: &VaultPath, what: &str) -> OpsError {
    OpsError::invalid(format!(
        "{}: YANTT metadata is off in this repository ({what} is not written)",
        path.as_str()
    ))
}

/// Refuses a write of `new` over `old` (`None`: a new file) to `path` if the
/// metadata of `path` is off and the write adds or changes a frontmatter block.
/// Removing a block is not refused: it writes no metadata.
pub(crate) fn check_frontmatter<F: Fs>(
    ctx: &OpsCtx<'_, F>,
    path: &VaultPath,
    old: Option<&str>,
    new: &str,
) -> Result<(), OpsError> {
    if ctx.metadata(path) != Metadata::Off {
        return Ok(());
    }
    match frontmatter_of(new) {
        Some(b) if old.and_then(frontmatter_of) != Some(b) => Err(off_error(path, "frontmatter")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp(s: &str) -> VaultPath {
        VaultPath::from_rel(s).unwrap()
    }

    #[test]
    fn innermost_repository_wins() {
        let p = Policy::from_repos([
            ("shared".to_owned(), Metadata::Minimal),
            ("shared/paper".to_owned(), Metadata::Off),
        ]);
        assert_eq!(p.for_path(&vp("a.md")), Metadata::Full);
        assert_eq!(p.for_path(&vp("shared/a.md")), Metadata::Minimal);
        assert_eq!(p.for_path(&vp("shared")), Metadata::Minimal);
        assert_eq!(p.for_path(&vp("shared/paper/x/a.md")), Metadata::Off);
        // A sibling with the same prefix is not inside.
        assert_eq!(p.for_path(&vp("shared-old/a.md")), Metadata::Full);
        assert_eq!(p.for_path(&vp("shared/paperback.md")), Metadata::Minimal);
    }

    #[test]
    fn loads_defaults_and_broken_files_mean_off() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(Policy::load(d.path()), Policy::default());
        let f = d.path().join(".notes.toml");
        std::fs::write(
            &f,
            "[[repo]]\npath = \"o\"\nmode = \"shared\"\nkind = \"overleaf\"\n[[repo]]\npath = \"s/\"\nmode = \"shared\"\n",
        )
        .unwrap();
        let p = Policy::load(d.path());
        assert_eq!(p.for_path(&vp("o/main.tex")), Metadata::Off);
        assert_eq!(p.for_path(&vp("s/a.md")), Metadata::Minimal);
        assert_eq!(p.for_path(&vp("inbox/a.md")), Metadata::Full);
        std::fs::write(&f, "[[repo]]\npath = 3\n").unwrap();
        assert_eq!(Policy::load(d.path()).for_path(&vp("a.md")), Metadata::Off);
    }

    #[test]
    fn frontmatter_blocks() {
        assert_eq!(
            frontmatter_of("---\na: 1\n---\nx\n"),
            Some("---\na: 1\n---\n")
        );
        assert_eq!(frontmatter_of("# x\n---\na: 1\n---\n"), None);
        assert_eq!(frontmatter_of(""), None);
    }
}
