//! The managed block in `<root>/.git/info/exclude`.
//!
//! It keeps nested repositories, `.yantt/` (staging) and `.trash/` out of the
//! parent's `add -A`. `/.yantt/` and `/.trash/` are always listed, whatever the
//! nested repositories are (D147). Lines outside the block belong to the user and
//! are preserved.
//!
//! Every repository, the vault's and each nested one ([`update_nested`]), also
//! excludes the app's temporary files (`.yantt-tmp-*`) and the files a save
//! displaced (`.yantt-displaced-*`) at any depth: they stay next to their note for
//! recovery, but must never be committed, least of all into a shared repository.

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

/// Patterns of the app's own files next to notes, at any depth.
pub const TEMP_PATTERNS: [&str; 2] = [".yantt-tmp-*", ".yantt-displaced-*"];

/// Returns `existing` with the managed block replaced by one listing `nested`,
/// `.yantt/`, `.trash/` and [`TEMP_PATTERNS`].
pub fn render(existing: &str, nested: &[PathBuf]) -> String {
    let mut lines: Vec<String> = nested.iter().map(|p| pattern(p)).collect();
    lines.sort();
    lines.dedup();
    lines.push("/.yantt/".to_owned());
    // Deleted notes go to the vault's trash (D104); never back them up.
    lines.push("/.trash/".to_owned());
    lines.extend(TEMP_PATTERNS.map(str::to_owned));
    render_block(existing, &lines)
}

/// The managed block of a nested repository: [`TEMP_PATTERNS`] only.
pub fn render_nested(existing: &str) -> String {
    render_block(existing, &TEMP_PATTERNS.map(str::to_owned))
}

fn render_block(existing: &str, lines: &[String]) -> String {
    let mut keep: Vec<&str> = Vec::new();
    let mut inside = false;
    // `lines` takes off a `\r\n` too; a marker with trailing blanks still counts.
    let is = |l: &str, m: &str| l.trim_end() == m;
    for l in existing.lines() {
        if is(l, BEGIN) {
            inside = true;
        } else if is(l, END) && inside {
            inside = false;
        } else if !inside {
            keep.push(l);
        }
    }
    // An unterminated block (hand-edited) swallowed the rest; recover it.
    if inside {
        keep = existing.lines().take_while(|l| !is(l, BEGIN)).collect();
    }
    let mut out = keep.join("\n");
    if !lines.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(BEGIN);
        out.push('\n');
        for l in lines {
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
    write_block(root, |old| render(old, nested))
}

/// Rewrites `<repo>/.git/info/exclude` of a nested repository if its managed block
/// ([`render_nested`]) changed. Returns whether the file was written.
///
/// # Errors
/// As [`update`].
pub fn update_nested(repo: &Path) -> Result<bool, VcsError> {
    write_block(repo, render_nested)
}

fn read_trim(p: &Path) -> Option<String> {
    Some(std::fs::read_to_string(p).ok()?.trim().to_owned())
}

/// The git directory whose `info/exclude` applies to the work tree at `root`:
/// `.git` itself, or for a linked worktree or submodule (`.git` is a file
/// `gitdir: <path>`) the common directory that file leads to.
fn common_dir(root: &Path) -> Result<PathBuf, VcsError> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Ok(dot);
    }
    let bad = || VcsError::Config(format!("{} is not a git directory", dot.display()));
    let line = read_trim(&dot).ok_or_else(bad)?;
    let g = PathBuf::from(line.strip_prefix("gitdir:").ok_or_else(bad)?.trim());
    let gitdir = if g.is_absolute() { g } else { root.join(g) };
    let common = match read_trim(&gitdir.join("commondir")) {
        Some(c) => gitdir.join(c), // an absolute `c` replaces `gitdir`
        None => gitdir,
    };
    if common.is_dir() {
        Ok(common)
    } else {
        Err(bad())
    }
}

fn write_block(root: &Path, render: impl FnOnce(&str) -> String) -> Result<bool, VcsError> {
    let git = common_dir(root)?;
    let file = git.join("info/exclude");
    let old = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let new = render(&old);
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

    #[test]
    fn temp_and_displaced_files_are_excluded_everywhere() {
        for t in [render("", &n(&["t"])), render_nested("")] {
            for p in TEMP_PATTERNS {
                assert!(t.lines().any(|l| l == p), "{t}");
            }
        }
        let nested = render_nested("*.aux\n");
        assert!(nested.starts_with("*.aux\n") && !nested.contains("/.yantt/"));
        assert_eq!(render_nested(&nested), nested);
    }

    #[test]
    fn git_ignores_them_in_a_nested_repository() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(r)
                .output()
                .unwrap()
        };
        assert!(git(&["init", "-q"]).status.success());
        std::fs::create_dir(r.join("sec")).unwrap();
        for f in [
            "main.tex",
            ".yantt-tmp-abc",
            "sec/.yantt-displaced-a.tex-0123456789ab",
        ] {
            std::fs::write(r.join(f), "x").unwrap();
        }
        assert!(update_nested(r).unwrap());
        assert!(!update_nested(r).unwrap());
        let out = git(&["status", "--porcelain", "--untracked-files=all"]);
        let s = String::from_utf8(out.stdout).unwrap();
        assert_eq!(s.trim(), "?? main.tex", "{s}");
    }

    #[test]
    fn crlf_markers_are_recognised() {
        let crlf = "keep\r\n# >>> yantt-managed \r\n/old/\r\n# <<< yantt-managed\r\nafter\r\n";
        let t = render(crlf, &n(&["t"]));
        assert_eq!(t.matches(BEGIN).count(), 1, "{t}");
        assert!(!t.contains("/old/") && t.contains("keep") && t.contains("after"));
        assert_eq!(render(&t, &n(&["t"])), t);
    }

    #[test]
    fn a_linked_worktree_uses_the_common_exclude_file() {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("main");
        std::fs::create_dir_all(&main).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let o = std::process::Command::new("git")
                .args(["-c", "user.name=T", "-c", "user.email=t@e.x"])
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(o.status.success(), "{o:?}");
        };
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "x"]);
        git(&main, &["worktree", "add", "-q", "../wt"]);
        let wt = d.path().join("wt");
        assert!(wt.join(".git").is_file());
        assert!(update_nested(&wt).unwrap());
        let t = std::fs::read_to_string(main.join(".git/info/exclude")).unwrap();
        assert!(t.contains(TEMP_PATTERNS[0]), "{t}");
        assert!(!update_nested(&wt).unwrap());
    }
}
