//! Creation dates of notes from git, for notes without a `created:` in their
//! frontmatter (which notes of repositories with minimal or off metadata never
//! get). The date is the author date of the commit that added the file; it is an
//! estimate (a file moved without rename detection counts as added again).
//!
//! One `git log` pass per repository, cached until its HEAD changes. Shallow and
//! sparse repositories give no dates (their history is incomplete or not all
//! there); their notes keep the modification time as the UI's fallback.

use super::*;
use std::collections::HashMap;

/// The dates of one repository at one HEAD: vault-relative path → `YYYY-MM-DD`.
#[derive(Default)]
pub(crate) struct CreatedCache {
    by_repo: HashMap<PathBuf, (String, Arc<HashMap<String, String>>)>,
}

/// Parses `git log --diff-filter=A --name-only --format=@@%as` (newest first): the
/// oldest addition of each path wins. `prefix` is the repository's path in the vault.
fn parse_log(out: &str, prefix: &str) -> HashMap<String, String> {
    let mut dates = HashMap::new();
    let mut date = "";
    for line in out.lines() {
        if let Some(d) = line.strip_prefix("@@") {
            date = d;
        } else if !line.is_empty() && !line.starts_with('"') && !date.is_empty() {
            // A quoted path has characters git escapes: skipped, not guessed.
            let path = if prefix.is_empty() {
                line.to_owned()
            } else {
                format!("{prefix}/{line}")
            };
            dates.insert(path, date.to_owned());
        }
    }
    dates
}

fn repo_dates(git: &Git, prefix: &str) -> Option<(String, HashMap<String, String>)> {
    let head = git.run_text(&["rev-parse", "HEAD"], RunKind::Local).ok()?;
    let shallow = git
        .run_text(&["rev-parse", "--is-shallow-repository"], RunKind::Local)
        .ok()?;
    let sparse = git
        .run_text(&["config", "--bool", "core.sparseCheckout"], RunKind::Local)
        .unwrap_or_default();
    if shallow == "true" || sparse == "true" {
        return Some((head, HashMap::new()));
    }
    let out = git
        .run(
            &[
                "-c",
                "core.quotePath=false",
                "log",
                "--diff-filter=A",
                "--no-renames",
                "--name-only",
                "--format=@@%as",
                "HEAD",
            ],
            RunKind::Local,
            None,
        )
        .ok()?;
    Some((
        head,
        parse_log(&String::from_utf8_lossy(&out.stdout), prefix),
    ))
}

impl GitHost {
    /// Creation dates from git of the notes in every repository of the vault at
    /// `root` (vault-relative path → `YYYY-MM-DD`). Repositories without commits or
    /// where git fails contribute nothing.
    pub(crate) fn created_dates(&self, root: &Path) -> HashMap<String, String> {
        let Ok(map) = RepoMap::load(root, true) else {
            return HashMap::new();
        };
        let mut all = HashMap::new();
        // Root first: a nested repository's dates override the vault's for its files.
        for spec in map.repos() {
            let abs = map.abs(spec);
            let prefix = spec.name();
            let git = self.runner(&abs);
            let Ok(head) = git.run_text(&["rev-parse", "HEAD"], RunKind::Local) else {
                continue;
            };
            let cached = lock(&self.created)
                .by_repo
                .get(&abs)
                .filter(|(h, _)| *h == head)
                .map(|(_, d)| Arc::clone(d));
            let dates = match cached {
                Some(d) => d,
                None => {
                    let Some((head, d)) = repo_dates(&git, &prefix) else {
                        continue;
                    };
                    let d = Arc::new(d);
                    lock(&self.created)
                        .by_repo
                        .insert(abs.clone(), (head, Arc::clone(&d)));
                    d
                }
            };
            all.extend(dates.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yantt_vcs::test_util::Sandbox;

    #[test]
    fn oldest_addition_wins_and_paths_get_the_prefix() {
        let log = "@@2026-03-01\na.md\n\n@@2026-02-01\nb.md\n\"q\\303.md\"\n@@2026-01-01\na.md\n";
        let d = parse_log(log, "thesis");
        assert_eq!(d.get("thesis/a.md").map(String::as_str), Some("2026-01-01"));
        assert_eq!(d.get("thesis/b.md").map(String::as_str), Some("2026-02-01"));
        assert_eq!(d.len(), 2);
        assert!(parse_log(log, "").contains_key("a.md"));
    }

    #[test]
    fn dates_come_from_the_adding_commit_and_are_cached_by_head() {
        let sb = Arc::new(Sandbox::new());
        let vault = sb.dir.path().join("v");
        std::fs::create_dir_all(vault.join("r")).unwrap();
        let r = Repo::new(sb.git(&vault.join("r")));
        r.git().run(&["init", "-q"], RunKind::Local, None).unwrap();
        for (k, v) in [("user.name", "T"), ("user.email", "t@e.x")] {
            r.git()
                .run(&["config", k, v], RunKind::Local, None)
                .unwrap();
        }
        std::fs::write(vault.join("r/a.md"), "a\n").unwrap();
        let commit = |date: &str| {
            r.git().run(&["add", "-A"], RunKind::Local, None).unwrap();
            let env_date = format!("{date}T12:00:00");
            r.git()
                .run(
                    &["commit", "-q", "-m", "x", &format!("--date={env_date}")],
                    RunKind::Local,
                    None,
                )
                .unwrap();
        };
        commit("2025-05-06");
        std::fs::write(
            vault.join(".notes.toml"),
            "[[repo]]\npath = \"r\"\nmode = \"shared\"\n",
        )
        .unwrap();
        let host = GitHost::default();
        let s = Arc::clone(&sb);
        host.set_factory(Some(Arc::new(move |p: &Path| s.git(p))));
        let d = host.created_dates(&vault);
        assert_eq!(d.get("r/a.md").map(String::as_str), Some("2025-05-06"));
        // A new commit (new HEAD) is picked up; old dates stay.
        std::fs::write(vault.join("r/a.md"), "changed\n").unwrap();
        std::fs::write(vault.join("r/b.md"), "b\n").unwrap();
        commit("2025-07-08");
        let d = host.created_dates(&vault);
        assert_eq!(d.get("r/a.md").map(String::as_str), Some("2025-05-06"));
        assert_eq!(d.get("r/b.md").map(String::as_str), Some("2025-07-08"));
    }
}
