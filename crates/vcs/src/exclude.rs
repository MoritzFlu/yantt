//! The managed block in `<root>/.git/info/exclude`.
//!
//! It keeps nested repositories, `.yantt/` (staging) and `.trash/` out of the
//! parent's `add -A`. `/.yantt/` and `/.trash/` are always listed, whatever the
//! nested repositories are (D147). Lines outside the block belong to the user and
//! are preserved.

use crate::VcsError;
use std::path::{Path, PathBuf};

/// First line of the managed block.
pub const BEGIN: &str = "# >>> yantt-managed";
/// Last line of the managed block.
pub const END: &str = "# <<< yantt-managed";

fn pattern(p: &Path) -> String {
    let s = p.to_string_lossy();
    let mut o = String::from("/");
    for (i, c) in s.chars().enumerate() {
        if matches!(c, '*' | '?' | '[' | '\\' | ' ') || (i == 0 && matches!(c, '#' | '!')) {
            o.push('\\');
        }
        o.push(c);
    }
    o.push('/');
    o
}

/// Returns `existing` with the managed block replaced by one listing `nested`,
/// `.yantt/` and `.trash/`.
pub fn render(existing: &str, nested: &[PathBuf]) -> String {
    let mut keep: Vec<&str> = Vec::new();
    let mut inside = false;
    for l in existing.lines() {
        if l == BEGIN {
            inside = true;
        } else if l == END && inside {
            inside = false;
        } else if !inside {
            keep.push(l);
        }
    }
    // An unterminated block (hand-edited) swallowed the rest; recover it.
    if inside {
        keep = existing.lines().take_while(|l| *l != BEGIN).collect();
    }
    let mut lines: Vec<String> = nested.iter().map(|p| pattern(p)).collect();
    lines.sort();
    lines.dedup();
    lines.push("/.yantt/".to_owned());
    // Deleted notes go to the vault's trash (D104); never back them up.
    lines.push("/.trash/".to_owned());
    let mut out = keep.join("\n");
    if !lines.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(BEGIN);
        out.push('\n');
        for l in &lines {
            out.push_str(l);
            out.push('\n');
        }
        out.push_str(END);
        out.push('\n');
    } else if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Rewrites `<root>/.git/info/exclude` if the managed block changed.
/// Returns whether the file was written.
///
/// # Errors
/// `.git` is not a directory, or the file cannot be read or written.
pub fn update(root: &Path, nested: &[PathBuf]) -> Result<bool, VcsError> {
    let git = root.join(".git");
    if !git.is_dir() {
        return Err(VcsError::Config(format!(
            "{} is not a directory",
            git.display()
        )));
    }
    let file = git.join("info/exclude");
    let old = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let new = render(&old, nested);
    if new == old {
        return Ok(false);
    }
    std::fs::create_dir_all(git.join("info"))?;
    // Unique: updates run without the operation lock, possibly at the same time.
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let tmp = git.join(format!("info/exclude.yantt-tmp-{}-{n}", std::process::id()));
    let written = std::fs::write(&tmp, new).and_then(|()| std::fs::rename(&tmp, &file));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(v: &[&str]) -> Vec<PathBuf> {
        v.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn idempotent_and_preserving() {
        let user = "# mine\n*.swp\n";
        let a = render(user, &n(&["thesis", "sub/x"]));
        assert!(a.starts_with(user));
        assert!(a.contains("/thesis/\n"));
        assert!(a.contains("/sub/x/\n"));
        assert!(a.contains("/.yantt/\n"));
        assert_eq!(render(&a, &n(&["sub/x", "thesis"])), a);
        let b = render(&a, &n(&["other"]));
        assert!(b.starts_with(user));
        assert!(b.contains("/other/") && !b.contains("thesis"));
        let c = render(&b, &[]);
        assert!(c.starts_with(user) && c.contains("/.trash/\n") && !c.contains("other"));
    }

    #[test]
    fn empty_stays_empty_and_escapes() {
        // The managed block always lists the vault trash (D104).
        assert!(render("", &[]).contains("/.trash/\n"));
        assert_eq!(render(&render("", &[]), &[]), render("", &[]));
        assert!(render("", &n(&["a b", "#x"])).contains("/a\\ b/\n"));
    }

    #[test]
    fn yantt_dir_is_always_excluded() {
        for nested in [n(&[]), n(&["t"])] {
            let t = render("", &nested);
            assert!(t.lines().any(|l| l == "/.yantt/"), "{t}");
        }
    }

    #[test]
    fn concurrent_updates_do_not_clash() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".git/info")).unwrap();
        let root = d.path();
        std::thread::scope(|s| {
            let hs: Vec<_> = (0..8)
                .map(|i| {
                    s.spawn(move || {
                        for j in 0..25 {
                            update(root, &[PathBuf::from(format!("r{i}-{j}"))]).unwrap();
                        }
                    })
                })
                .collect();
            for h in hs {
                h.join().unwrap();
            }
        });
        let t = std::fs::read_to_string(root.join(".git/info/exclude")).unwrap();
        assert_eq!(t.matches(BEGIN).count(), 1, "{t}");
        let left: Vec<_> = std::fs::read_dir(root.join(".git/info"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["exclude"]);
    }

    #[test]
    fn file_update() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".git/info")).unwrap();
        std::fs::write(d.path().join(".git/info/exclude"), "keep\n").unwrap();
        assert!(update(d.path(), &n(&["t"])).unwrap());
        assert!(!update(d.path(), &n(&["t"])).unwrap());
        let t = std::fs::read_to_string(d.path().join(".git/info/exclude")).unwrap();
        assert!(t.starts_with("keep\n") && t.contains("/t/"));
        assert!(update(tempfile::tempdir().unwrap().path(), &[]).is_err());
    }
}
