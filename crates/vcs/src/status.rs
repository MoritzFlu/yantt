//! Parser for `git status --porcelain=v2 -z --branch --untracked-files=all`.

use crate::VcsError;

/// State of one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flag {
    /// Content changed (staged or not).
    Modified,
    /// New in the index.
    Added,
    /// Deleted.
    Deleted,
    /// Renamed or copied; holds the original path.
    Renamed(String),
    /// File type changed.
    TypeChange,
    /// Unmerged (conflict).
    Conflicted,
    /// Not tracked.
    Untracked,
    /// Ignored.
    Ignored,
}

/// Parsed status of one repository.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepoStatus {
    /// Current branch; `None` if detached or unborn without name.
    pub branch: Option<String>,
    /// Upstream branch, if any.
    pub upstream: Option<String>,
    /// Commits ahead of upstream.
    pub ahead: u32,
    /// Commits behind upstream.
    pub behind: u32,
    /// Changed paths with their state.
    pub files: Vec<(String, Flag)>,
}

impl RepoStatus {
    /// No changes at all (ignored files do not count).
    pub fn is_clean(&self) -> bool {
        self.files.iter().all(|(_, f)| *f == Flag::Ignored)
    }

    /// Paths of tracked files with changes (the rename source counts too).
    pub fn dirty_tracked(&self) -> Vec<String> {
        let mut v = Vec::new();
        for (p, f) in &self.files {
            match f {
                Flag::Untracked | Flag::Ignored => {}
                Flag::Renamed(from) => {
                    v.push(from.clone());
                    v.push(p.clone());
                }
                _ => v.push(p.clone()),
            }
        }
        v
    }

    /// Whether there are unmerged paths.
    pub fn has_conflicts(&self) -> bool {
        self.files.iter().any(|(_, f)| *f == Flag::Conflicted)
    }
}

fn flag_of(xy: &str) -> Flag {
    let b = xy.as_bytes();
    let has = |c: u8| b.contains(&c);
    if has(b'A') {
        Flag::Added
    } else if has(b'D') {
        Flag::Deleted
    } else if has(b'T') {
        Flag::TypeChange
    } else {
        Flag::Modified
    }
}

/// Parses the NUL-separated porcelain v2 output.
///
/// # Errors
/// [`VcsError::Parse`] on malformed records.
pub fn parse(out: &[u8]) -> Result<RepoStatus, VcsError> {
    let bad = |r: &str| {
        VcsError::Parse(format!(
            "status record: {}",
            r.chars().take(80).collect::<String>()
        ))
    };
    let mut st = RepoStatus::default();
    let mut fields = out
        .split(|b| *b == 0)
        .map(|f| String::from_utf8_lossy(f).into_owned());
    while let Some(rec) = fields.next() {
        if rec.is_empty() {
            continue;
        }
        if let Some(h) = rec.strip_prefix("# ") {
            if let Some(v) = h.strip_prefix("branch.head ") {
                st.branch = (v != "(detached)").then(|| v.to_owned());
            } else if let Some(v) = h.strip_prefix("branch.upstream ") {
                st.upstream = Some(v.to_owned());
            } else if let Some(v) = h.strip_prefix("branch.ab ") {
                let mut it = v.split(' ');
                let a = it
                    .next()
                    .and_then(|s| s.strip_prefix('+'))
                    .and_then(|s| s.parse().ok());
                let b = it
                    .next()
                    .and_then(|s| s.strip_prefix('-'))
                    .and_then(|s| s.parse().ok());
                (st.ahead, st.behind) = a.zip(b).ok_or_else(|| bad(&rec))?;
            }
            continue;
        }
        let kind = rec.as_bytes()[0];
        match kind {
            b'1' => {
                let p: Vec<&str> = rec.splitn(9, ' ').collect();
                let [_, xy, .., path] = p[..] else {
                    return Err(bad(&rec));
                };
                if p.len() != 9 {
                    return Err(bad(&rec));
                }
                st.files.push((path.to_owned(), flag_of(xy)));
            }
            b'2' => {
                let p: Vec<&str> = rec.splitn(10, ' ').collect();
                if p.len() != 10 {
                    return Err(bad(&rec));
                }
                let orig = fields
                    .next()
                    .filter(|o| !o.is_empty())
                    .ok_or_else(|| bad(&rec))?;
                st.files.push((p[9].to_owned(), Flag::Renamed(orig)));
            }
            b'u' => {
                let p: Vec<&str> = rec.splitn(11, ' ').collect();
                if p.len() != 11 {
                    return Err(bad(&rec));
                }
                st.files.push((p[10].to_owned(), Flag::Conflicted));
            }
            b'?' => st.files.push((rec[2..].to_owned(), Flag::Untracked)),
            b'!' => st.files.push((rec[2..].to_owned(), Flag::Ignored)),
            _ => return Err(bad(&rec)),
        }
    }
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "# branch.oid 1111111111111111111111111111111111111111\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -3\0";

    fn p(s: &str) -> RepoStatus {
        parse(s.as_bytes()).unwrap()
    }

    #[test]
    fn header() {
        let s = p(H);
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
        assert_eq!((s.ahead, s.behind), (2, 3));
        assert!(s.is_clean());
    }

    #[test]
    fn no_upstream_detached_unborn() {
        let s = p("# branch.oid (initial)\0# branch.head (detached)\0");
        assert_eq!(s.branch, None);
        assert_eq!(s.upstream, None);
        assert_eq!((s.ahead, s.behind), (0, 0));
    }

    #[test]
    fn entries() {
        let z = "000000";
        let text = format!(
            "{H}1 .M N... 100644 100644 100644 {z} {z} a b.md\0\
             1 A. N... 000000 100644 100644 {z} {z} new.md\0\
             1 .D N... 100644 100644 000000 {z} {z} gone.md\0\
             2 R. N... 100644 100644 100644 {z} {z} R100 größe/neu.md\0größe/alt.md\0\
             u UU N... 100644 100644 100644 100644 {z} {z} {z} conflict.md\0\
             ? ünï/cødé.md\0\
             ! target/x\0"
        );
        let s = p(&text);
        assert_eq!(
            s.files,
            vec![
                ("a b.md".into(), Flag::Modified),
                ("new.md".into(), Flag::Added),
                ("gone.md".into(), Flag::Deleted),
                ("größe/neu.md".into(), Flag::Renamed("größe/alt.md".into())),
                ("conflict.md".into(), Flag::Conflicted),
                ("ünï/cødé.md".into(), Flag::Untracked),
                ("target/x".into(), Flag::Ignored),
            ]
        );
        assert!(s.has_conflicts());
        assert!(!s.is_clean());
        assert_eq!(
            s.dirty_tracked(),
            [
                "a b.md",
                "new.md",
                "gone.md",
                "größe/alt.md",
                "größe/neu.md",
                "conflict.md"
            ]
        );
    }

    #[test]
    fn malformed() {
        assert!(parse(b"1 .M too short\0").is_err());
        assert!(parse(b"# branch.ab x y\0").is_err());
        assert!(parse(b"X what\0").is_err());
        assert!(parse(b"2 R. N... 1 1 1 a b R100 new\0").is_err());
    }
}
