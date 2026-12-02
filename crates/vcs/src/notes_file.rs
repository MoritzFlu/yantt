//! Edits of the vault's `.notes.toml` that keep the file loadable: append a
//! repository, record its folder selection.

use crate::VcsError;
use crate::repo::RepoMap;
use std::path::Path;
use yantt_config::notes::{self, RepoEntry};

fn cfg(m: impl Into<String>) -> VcsError {
    VcsError::Config(m.into())
}

fn read_notes(file: &Path) -> Result<String, VcsError> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

/// Replaces the text of `<root>/.notes.toml` with `new` if it is still `old`
/// (compare and swap through a temp file; empty `old`: no file), and checks that
/// the result loads as a repository map; on failure the old text is restored.
///
/// # Errors
/// The file changed since `old` was read (`VcsError::Config` saying so), an
/// unwritable file or a result that does not load.
pub fn replace_notes(root: &Path, old: &str, new: &str) -> Result<(), VcsError> {
    let file = root.join(".notes.toml");
    let tmp = root.join(".notes.toml.yantt-tmp");
    std::fs::write(&tmp, new)?;
    if read_notes(&file)? != old {
        let _ = std::fs::remove_file(&tmp);
        return Err(cfg(
            ".notes.toml was changed by someone else meanwhile; nothing was written",
        ));
    }
    std::fs::rename(&tmp, &file)?;
    if let Err(e) = RepoMap::load(root, false) {
        // Never leave a broken configuration behind.
        roll_back(root, old, new)?;
        return Err(e);
    }
    Ok(())
}

/// Puts `old` back in place of `new` (no file for an empty `old`), through a temp
/// file and a rename, and only if the file still holds `new`: a change someone
/// made meanwhile is left alone and reported.
fn roll_back(root: &Path, old: &str, new: &str) -> Result<(), VcsError> {
    let file = root.join(".notes.toml");
    if read_notes(&file)? != new {
        return Err(cfg(
            ".notes.toml did not load after the edit and was changed by someone else \
             meanwhile; it was left as it is",
        ));
    }
    if old.is_empty() {
        std::fs::remove_file(&file)?;
    } else {
        let tmp = root.join(".notes.toml.yantt-tmp");
        std::fs::write(&tmp, old)?;
        std::fs::rename(&tmp, &file)?;
    }
    Ok(())
}

/// Rewrites `<root>/.notes.toml` with `edit` (old text in, new text out); see
/// [`replace_notes`].
pub(crate) fn edit_notes(
    root: &Path,
    edit: impl FnOnce(&str) -> Result<String, String>,
) -> Result<(), VcsError> {
    let old = read_notes(&root.join(".notes.toml"))?;
    let new = edit(&old).map_err(|e| cfg(format!(".notes.toml: {e}")))?;
    replace_notes(root, &old, &new)
}

/// Sets the mode and metadata level of the repository `rel` in `.notes.toml`
/// where given (see [`edit_notes`]).
///
/// # Errors
/// No such entry, a concurrent change, an unwritable file or a result that does
/// not load.
pub fn set_entry_config(
    root: &Path,
    rel: &str,
    mode: Option<notes::RepoMode>,
    metadata: Option<notes::Metadata>,
) -> Result<(), VcsError> {
    edit_notes(root, |t| notes::set_repo_config(t, rel, mode, metadata))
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
            Ok(format!(
                "{t}[[repo]]\npath = \"../nope\"\nmode = \"shared\"\n"
            ))
        });
        assert!(e.is_err());
        assert_eq!(
            std::fs::read_to_string(vault.join(".notes.toml")).unwrap(),
            old
        );
        // Without a file before, none remains.
        std::fs::remove_file(vault.join(".notes.toml")).unwrap();
        let e = edit_notes(vault, |t| {
            Ok(format!(
                "{t}[[repo]]\npath = \"../nope\"\nmode = \"shared\"\n"
            ))
        });
        assert!(e.is_err());
        assert!(!vault.join(".notes.toml").exists());
    }

    #[test]
    fn a_notes_file_changed_meanwhile_is_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let vault = d.path();
        std::fs::write(vault.join(".notes.toml"), "# theirs\n").unwrap();
        let e = replace_notes(vault, "# mine\n", "# new\n").unwrap_err();
        assert!(e.to_string().contains("changed"), "{e}");
        assert_eq!(
            std::fs::read_to_string(vault.join(".notes.toml")).unwrap(),
            "# theirs\n"
        );
        assert!(!vault.join(".notes.toml.yantt-tmp").exists());
        replace_notes(vault, "# theirs\n", "# new\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(vault.join(".notes.toml")).unwrap(),
            "# new\n"
        );
    }

    #[test]
    fn a_roll_back_leaves_a_file_changed_meanwhile_alone() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join(".notes.toml");
        std::fs::write(&file, "theirs\n").unwrap();
        let e = roll_back(d.path(), "old\n", "new\n").unwrap_err();
        assert!(e.to_string().contains("left as it is"), "{e}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n");
        std::fs::write(&file, "new\n").unwrap();
        roll_back(d.path(), "old\n", "new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old\n");
        assert!(!d.path().join(".notes.toml.yantt-tmp").exists());
    }
}
