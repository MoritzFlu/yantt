//! First-run setup of a notes folder: standard folders and default files.

use std::path::Path;

use crate::error::VaultError;
use crate::fs::Fs;
use yantt_core_types::VaultPath;

/// Folders created in a notes folder.
const DIRS: [&str; 3] = ["inbox", "assets", "templates"];

/// Default files (relative path, content).
const FILES: [(&str, &str); 5] = [
    ("CLAUDE.md", include_str!("../defaults/CLAUDE.md")),
    (
        "templates/note.md",
        include_str!("../defaults/templates/note.md"),
    ),
    (
        "templates/meeting.md",
        include_str!("../defaults/templates/meeting.md"),
    ),
    (
        "templates/related-work.md",
        include_str!("../defaults/templates/related-work.md"),
    ),
    (
        "templates/daily.md",
        include_str!("../defaults/templates/daily.md"),
    ),
];

/// Result of preparing a notes folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct InitReport {
    /// Relative paths of files that were newly created.
    pub created: Vec<String>,
    /// Relative paths of default files that already existed and were left untouched.
    pub kept: Vec<String>,
}

/// Creates the standard folders and default files in `root`.
///
/// Existing files are never overwritten; they are listed in [`InitReport::kept`].
pub fn init_vault<F: Fs>(fs: &F, root: &Path) -> Result<InitReport, VaultError> {
    init_vault_where(fs, root, &|_| true)
}

/// [`init_vault`], creating only the folders and files whose relative path
/// `wanted` accepts (the others are neither created nor reported).
pub fn init_vault_where<F: Fs>(
    fs: &F,
    root: &Path,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<InitReport, VaultError> {
    let io = |p: &Path, source| VaultError::Io {
        path: p.display().to_string(),
        source,
    };
    for d in DIRS.into_iter().filter(|d| wanted(d)) {
        let p = fs.guard(root, &VaultPath::from_rel(d)?)?;
        fs.create_dir_all(&p).map_err(|e| io(&p, e))?;
    }
    let mut report = InitReport::default();
    for (rel, content) in FILES.into_iter().filter(|(rel, _)| wanted(rel)) {
        let p = fs.guard(root, &VaultPath::from_rel(rel)?)?;
        if fs
            .create_new(&p, content.as_bytes())
            .map_err(|e| io(&p, e))?
        {
            report.created.push(rel.to_string());
        } else {
            report.kept.push(rel.to_string());
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::{MemFs, RealFs};
    use yantt_core_types::PathError;

    fn mem() -> MemFs {
        let fs = MemFs::new();
        fs.create_dir_all(Path::new("/v")).unwrap();
        fs
    }

    #[test]
    fn fresh_folder() {
        let fs = mem();
        let r = init_vault(&fs, Path::new("/v")).unwrap();
        for d in DIRS {
            assert!(fs.exists(&Path::new("/v").join(d)), "{d}");
        }
        for (rel, c) in FILES {
            let got = fs.read(&Path::new("/v").join(rel)).unwrap();
            assert_eq!(got, c.as_bytes());
        }
        assert_eq!(r.created.len(), 5);
        assert!(r.kept.is_empty());
    }

    #[test]
    fn only_wanted_paths_are_created() {
        let fs = mem();
        let r = init_vault_where(&fs, Path::new("/v"), &|p| !p.starts_with("templates")).unwrap();
        assert!(!fs.exists(Path::new("/v/templates")));
        assert!(fs.exists(Path::new("/v/inbox")));
        assert_eq!(r.created, ["CLAUDE.md"]);
    }

    #[test]
    fn second_run_keeps_everything() {
        let fs = mem();
        init_vault(&fs, Path::new("/v")).unwrap();
        let before = fs.files();
        let r = init_vault(&fs, Path::new("/v")).unwrap();
        assert!(r.created.is_empty());
        assert_eq!(r.kept.len(), 5);
        assert_eq!(fs.files(), before);
    }

    #[test]
    fn user_edited_template_is_kept() {
        let fs = mem();
        fs.create_dir_all(Path::new("/v/templates")).unwrap();
        let custom = b"my own template\r\n";
        fs.create_new(Path::new("/v/templates/note.md"), custom)
            .unwrap();
        let r = init_vault(&fs, Path::new("/v")).unwrap();
        assert_eq!(r.kept, vec!["templates/note.md".to_string()]);
        assert_eq!(r.created.len(), 4);
        assert_eq!(fs.read(Path::new("/v/templates/note.md")).unwrap(), custom);
    }

    #[test]
    fn templates_have_frontmatter_and_one_cursor() {
        for (rel, c) in FILES.iter().filter(|(r, _)| r.starts_with("templates/")) {
            assert!(c.starts_with("---\n"), "{rel}");
            assert!(c[3..].contains("\n---\n"), "{rel}");
            assert_eq!(c.matches("{{cursor}}").count(), 1, "{rel}");
        }
    }

    #[test]
    fn real_fs() {
        let dir = tempfile::tempdir().unwrap();
        let r = init_vault(&RealFs, dir.path()).unwrap();
        assert_eq!(r.created.len(), 5);
        assert!(dir.path().join("inbox").is_dir());
        assert!(dir.path().join("templates/daily.md").is_file());
        let r = init_vault(&RealFs, dir.path()).unwrap();
        assert_eq!(r.kept.len(), 5);
    }

    #[cfg(unix)]
    #[test]
    fn templates_symlink_escape_is_rejected() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        let outside = t.path().join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("templates")).unwrap();
        let r = init_vault(&RealFs, &root);
        assert!(matches!(r, Err(VaultError::Path(PathError::Escapes))));
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }
}
