//! Edits of the vault's `.notes.toml` that keep the file loadable: append a
//! repository, record its folder selection.

use crate::VcsError;
use crate::repo::RepoMap;
use std::path::Path;
use yantt_config::notes::{self, RepoEntry};

fn cfg(m: impl Into<String>) -> VcsError {
    VcsError::Config(m.into())
}

/// Rewrites `<root>/.notes.toml` with `edit` (old text in, new text out) through
/// a temp file, and checks that the result loads as a repository map; on failure
/// the old text is restored.
pub(crate) fn edit_notes(
    root: &Path,
    edit: impl FnOnce(&str) -> Result<String, String>,
) -> Result<(), VcsError> {
    let file = root.join(".notes.toml");
    let old = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let new = edit(&old).map_err(|e| cfg(format!(".notes.toml: {e}")))?;
    let tmp = root.join(".notes.toml.yantt-tmp");
    std::fs::write(&tmp, &new)?;
    std::fs::rename(&tmp, &file)?;
    if let Err(e) = RepoMap::load(root, false) {
        // Never leave a broken configuration behind.
        if old.is_empty() {
            let _ = std::fs::remove_file(&file);
        } else {
            std::fs::write(&file, old)?;
        }
        return Err(e);
    }
    Ok(())
}

/// Appends a `[[repo]]` table to `<root>/.notes.toml` (see [`edit_notes`]).
pub(crate) fn append_entry(root: &Path, entry: &RepoEntry) -> Result<(), VcsError> {
    edit_notes(root, |t| notes::append_repo(t, entry))
}

/// Records the folder selection of the repository `rel` in `.notes.toml`
/// (`None`: everything; see [`edit_notes`]).
///
/// # Errors
/// No such entry, an unwritable file or a result that does not load.
pub fn set_entry_folders(
    root: &Path,
    rel: &str,
    folders: Option<&[String]>,
) -> Result<(), VcsError> {
    edit_notes(root, |t| notes::set_repo_folders(t, rel, folders))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_notes_edit_restores_the_file_as_it_was() {
        let d = tempfile::tempdir().unwrap();
        let vault = d.path();
        let old = "# mine\n[todo]\ndir = \"t\"\n";
        std::fs::write(vault.join(".notes.toml"), old).unwrap();
        // Valid TOML, but not a repository map: the old text must come back.
        let e = edit_notes(vault, |t| {
            Ok(format!("{t}[[repo]]\npath = \"nope\"\nmode = \"shared\"\n"))
        });
        assert!(e.is_err());
        assert_eq!(
            std::fs::read_to_string(vault.join(".notes.toml")).unwrap(),
            old
        );
        // Without a file before, none remains.
        std::fs::remove_file(vault.join(".notes.toml")).unwrap();
        let e = edit_notes(vault, |t| {
            Ok(format!("{t}[[repo]]\npath = \"nope\"\nmode = \"shared\"\n"))
        });
        assert!(e.is_err());
        assert!(!vault.join(".notes.toml").exists());
    }
}
