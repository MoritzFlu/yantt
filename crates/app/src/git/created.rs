//! Creation dates of notes from git, for notes without a `created:` in their
//! frontmatter (which notes of repositories with minimal or off metadata never
//! get). The date is the author date of the commit that added the file; it is an
//! estimate (a file moved without rename detection counts as added again).
//!
//! One `git log` pass per repository, cached until its HEAD changes. The pass runs
//! in the background: a request never starts git, it reads HEAD from the files
//! under `.git` and gets what the cache has (until the first pass is done, nothing,
//! and the UI shows the modification time). Shallow and sparse repositories give
//! no dates (their history is incomplete or not all there).

use super::*;
use std::collections::HashMap;

/// The dates of one repository at one HEAD: vault-relative path → `YYYY-MM-DD`.
#[derive(Default)]
pub(crate) struct CreatedCache {
    by_repo: HashMap<PathBuf, (String, Arc<HashMap<String, String>>)>,
    /// A background pass is running.
    running: bool,
}

/// A repository whose cached dates are missing or older than its HEAD.
pub(crate) struct Stale {
    abs: PathBuf,
    prefix: String,
    /// HEAD as read by [`head_oid`] when the request saw it; the pass caches its
    /// result under this value, so the next request compares like with like.
    head: String,
}

fn read_trim(p: &Path) -> Option<String> {
    Some(std::fs::read_to_string(p).ok()?.trim().to_owned())
}

/// The commit HEAD of the repository at `abs` points to, read from the files under
/// `.git` (no git process): `None` without commits or when it cannot be read.
pub(crate) fn head_oid(abs: &Path) -> Option<String> {
    let dot = abs.join(".git");
    let gitdir = if dot.is_file() {
        // Linked worktree or submodule: `gitdir: <path>`.
        let g = read_trim(&dot)?;
        let g = PathBuf::from(g.strip_prefix("gitdir:")?.trim());
        if g.is_absolute() { g } else { abs.join(g) }
    } else {
        dot
    };
    let common = match read_trim(&gitdir.join("commondir")) {
        Some(c) if Path::new(&c).is_absolute() => PathBuf::from(c),
        Some(c) => gitdir.join(c),
        None => gitdir.clone(),
    };
    let head = read_trim(&gitdir.join("HEAD"))?;
    let Some(name) = head.strip_prefix("ref:").map(str::trim) else {
        return Some(head); // detached
    };
    for dir in [&gitdir, &common] {
        if let Some(oid) = read_trim(&dir.join(name)) {
            return Some(oid);
        }
    }
    let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
    packed.lines().find_map(|l| {
        let (oid, r) = l.split_once(' ')?;
        (r == name).then(|| oid.to_owned())
    })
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

const LOG_ARGS: [&str; 7] = [
    "-c",
    "core.quotePath=false",
    "log",
    "--diff-filter=A",
    "--no-renames",
    "--name-only",
    "--format=@@%as",
];

/// The dates of the repository at `head`. With `old` (the dates at an earlier
/// HEAD that is an ancestor of `head`), only the commits since then are read, so
/// a backup repository that commits every few minutes does not walk its whole
/// history each time; dates already known stay (they are older). `None` when git
/// fails.
fn repo_dates(
    git: &Git,
    prefix: &str,
    head: &str,
    old: Option<(&str, &HashMap<String, String>)>,
) -> Option<HashMap<String, String>> {
    let shallow = git
        .run_text(&["rev-parse", "--is-shallow-repository"], RunKind::Local)
        .ok()?;
    let sparse = git
        .run_text(&["config", "--bool", "core.sparseCheckout"], RunKind::Local)
        .unwrap_or_default();
    if shallow == "true" || sparse == "true" {
        return Some(HashMap::new());
    }
    let incremental = old.filter(|(o, _)| {
        git.run(
            &["merge-base", "--is-ancestor", o, head],
            RunKind::Local,
            None,
        )
        .is_ok()
    });
    let range = match incremental {
        Some((o, _)) => format!("{o}..{head}"),
        None => head.to_owned(),
    };
    let mut args = LOG_ARGS.to_vec();
    args.push(&range);
    let out = git.run(&args, RunKind::Local, None).ok()?;
    let new = parse_log(&String::from_utf8_lossy(&out.stdout), prefix);
    Some(match incremental {
        Some((_, known)) => {
            let mut d = known.clone();
            for (k, v) in new {
                d.entry(k).or_insert(v);
            }
            d
        }
        None => new,
    })
}

/// Clears the running flag when the pass ends, also by a panic.
struct PassClaim<'a>(&'a GitHost);

impl Drop for PassClaim<'_> {
    fn drop(&mut self) {
        lock(&self.0.created).running = false;
    }
}

impl GitHost {
    /// Creation dates from git of the notes in every repository of the vault at
    /// `root` (vault-relative path → `YYYY-MM-DD`), as far as the cache has them,
    /// and the repositories whose dates are missing or stale. Runs no git process.
    pub(crate) fn cached_created_dates(
        &self,
        root: &Path,
    ) -> (HashMap<String, String>, Vec<Stale>) {
        let Ok(map) = RepoMap::load(root, true) else {
            return (HashMap::new(), Vec::new());
        };
        let mut all = HashMap::new();
        let mut stale = Vec::new();
        let cache = lock(&self.created);
        // Root first: a nested repository's dates override the vault's for its files.
        for spec in map.repos() {
            let abs = map.abs(spec);
            let Some(head) = head_oid(&abs) else {
                continue;
            };
            match cache.by_repo.get(&abs) {
                Some((h, d)) => {
                    // Stale dates are still better than none until the pass is done.
                    all.extend(d.iter().map(|(k, v)| (k.clone(), v.clone())));
                    if *h != head {
                        stale.push(Stale {
                            abs,
                            prefix: spec.name(),
                            head,
                        });
                    }
                }
                None => stale.push(Stale {
                    abs,
                    prefix: spec.name(),
                    head,
                }),
            }
        }
        (all, stale)
    }

    /// Claims the background pass; false while one runs.
    pub(crate) fn begin_created_pass(&self) -> bool {
        !std::mem::replace(&mut lock(&self.created).running, true)
    }

    /// The `git log` pass for `stale` (blocking); releases the claim. Each
    /// repository is tried once per HEAD: when git fails, the dates it had stay
    /// (none for a new one) and are filed under the new HEAD, so requests do not
    /// start pass after pass. True when any repository's dates changed.
    pub(crate) fn run_created_pass(&self, stale: Vec<Stale>) -> bool {
        let _claim = PassClaim(self);
        let mut changed = false;
        for s in stale {
            let old = lock(&self.created).by_repo.get(&s.abs).cloned();
            let git = self.runner(&s.abs);
            let dates = repo_dates(
                &git,
                &s.prefix,
                &s.head,
                old.as_ref().map(|(h, d)| (h.as_str(), &**d)),
            );
            let dates = match (dates, &old) {
                (Some(d), _) => Arc::new(d),
                (None, Some((_, d))) => Arc::clone(d),
                (None, None) => Arc::default(),
            };
            // No dates before counts as empty: a failed first pass changes nothing.
            changed |= old
                .as_ref()
                .map_or(!dates.is_empty(), |(_, d)| **d != *dates);
            lock(&self.created).by_repo.insert(s.abs, (s.head, dates));
        }
        changed
    }
}

/// The dates of [`GitHost::cached_created_dates`]; stale repositories are refreshed
/// on a background thread that calls `done` afterwards if any dates changed (the
/// caller tells the UI to ask again).
pub(crate) fn created_dates(
    app: &AppState,
    root: &Path,
    done: impl FnOnce(&AppState) + Send + 'static,
) -> HashMap<String, String> {
    let (dates, stale) = app.git.cached_created_dates(root);
    if stale.is_empty() || !app.git.begin_created_pass() {
        return dates;
    }
    let weak = app.self_ref.clone();
    let _ = std::thread::spawn(move || {
        let Some(app) = weak.upgrade() else { return };
        if app.git.run_created_pass(stale) {
            done(&app);
        }
    });
    dates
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
    fn head_is_read_from_loose_and_packed_refs() {
        let t = tempfile::tempdir().unwrap();
        let g = t.path().join(".git");
        std::fs::create_dir_all(g.join("refs/heads")).unwrap();
        std::fs::write(g.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(head_oid(t.path()), None, "unborn");
        std::fs::write(g.join("packed-refs"), "# pack-refs\nabc refs/heads/main\n").unwrap();
        assert_eq!(head_oid(t.path()).as_deref(), Some("abc"));
        std::fs::write(g.join("refs/heads/main"), "def\n").unwrap();
        assert_eq!(head_oid(t.path()).as_deref(), Some("def"));
        std::fs::write(g.join("HEAD"), "123\n").unwrap();
        assert_eq!(head_oid(t.path()).as_deref(), Some("123"));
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
        let pass = |host: &GitHost| {
            let (d, stale) = host.cached_created_dates(&vault);
            if !stale.is_empty() {
                assert!(host.begin_created_pass());
                assert!(!host.begin_created_pass(), "one pass at a time");
                host.run_created_pass(stale);
            }
            d
        };
        // The first request has nothing yet (the UI falls back to the mtime).
        assert!(pass(&host).is_empty());
        let (d, stale) = host.cached_created_dates(&vault);
        assert!(stale.is_empty());
        assert_eq!(d.get("r/a.md").map(String::as_str), Some("2025-05-06"));
        // A new commit (new HEAD) is picked up; old dates stay.
        std::fs::write(vault.join("r/a.md"), "changed\n").unwrap();
        std::fs::write(vault.join("r/b.md"), "b\n").unwrap();
        commit("2025-07-08");
        let (d, stale) = host.cached_created_dates(&vault);
        assert_eq!(stale.len(), 1, "new HEAD is seen without git");
        assert_eq!(d.get("r/a.md").map(String::as_str), Some("2025-05-06"));
        pass(&host);
        let (d, _) = host.cached_created_dates(&vault);
        assert_eq!(d.get("r/a.md").map(String::as_str), Some("2025-05-06"));
        assert_eq!(d.get("r/b.md").map(String::as_str), Some("2025-07-08"));
    }

    #[test]
    fn a_failing_git_is_tried_once_per_head_and_a_panic_frees_the_pass() {
        let sb = Arc::new(Sandbox::new());
        let vault = sb.dir.path().join("v");
        let r = vault.join("r");
        std::fs::create_dir_all(&r).unwrap();
        let g = Repo::new(sb.git(&r));
        g.git().run(&["init", "-q"], RunKind::Local, None).unwrap();
        g.git()
            .run(
                &[
                    "-c",
                    "user.name=T",
                    "-c",
                    "user.email=t@e.x",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "x",
                ],
                RunKind::Local,
                None,
            )
            .unwrap();
        std::fs::write(
            vault.join(".notes.toml"),
            "[[repo]]\npath = \"r\"\nmode = \"shared\"\n",
        )
        .unwrap();
        let host = GitHost::default();
        // Every git command fails: it runs in a folder that does not exist.
        let s = Arc::clone(&sb);
        let missing = sb.dir.path().join("missing");
        host.set_factory(Some(Arc::new(move |_: &Path| s.git(&missing))));
        let (_, stale) = host.cached_created_dates(&vault);
        assert_eq!(stale.len(), 1);
        assert!(host.begin_created_pass());
        assert!(!host.run_created_pass(stale), "nothing changed: no refresh");
        let (d, stale) = host.cached_created_dates(&vault);
        assert!(d.is_empty());
        assert!(stale.is_empty(), "tried once for this HEAD");

        // A panicking pass still releases the claim.
        std::fs::write(r.join(".git/HEAD"), "0123\n").unwrap();
        host.set_factory(Some(Arc::new(|_: &Path| panic!("injected"))));
        let (_, stale) = host.cached_created_dates(&vault);
        assert!(host.begin_created_pass());
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            host.run_created_pass(stale)
        }));
        assert!(res.is_err());
        assert!(host.begin_created_pass(), "claim released by the panic");
    }
}
